//! The workspace: the folder of plain files shared by the app and the agent.
//!
//! ```text
//! <app data>/
//!   settings.json
//!   vault.json            encrypted; outside the workspace, never shown to the agent
//!   chats/                chat transcripts
//!   workspace/            the agent's working directory
//!     AGENTS.md           how the agent should use this folder
//!     tasks/YYYY-MM-DD.md
//!     repos/<slug>/...
//! ```
//!
//! The agent reaches these files either directly (an agent running on this
//! machine) or through ACP's `fs/read_text_file` / `fs/write_text_file`
//! requests, which the app serves (an agent running elsewhere, such as a
//! zip-ties pod). `check_agent_read` / `check_agent_write` decide what it may touch.

use std::path::{Component, Path, PathBuf};

use crate::error::{AppError, AppResult};
use crate::repos::{dunce_canonicalize, Repos};
use crate::tasks::{write_if_changed, Tasks};

pub struct Workspace {
    pub root: PathBuf,
    pub tasks: Tasks,
    pub repos: Repos,
}

impl Workspace {
    pub fn open(root: PathBuf) -> AppResult<Self> {
        std::fs::create_dir_all(root.join("tasks"))?;
        std::fs::create_dir_all(root.join("repos"))?;
        let root = dunce_canonicalize(&root)?;
        let ws = Workspace {
            tasks: Tasks::new(root.join("tasks")),
            repos: Repos::new(root.join("repos")),
            root,
        };
        write_if_changed(&ws.root.join("AGENTS.md"), AGENT_GUIDE)?;
        Ok(ws)
    }

    /// May the agent read this file? Returns the resolved path.
    ///
    /// Allowed: anything in the workspace, and files inside tracked repos,
    /// except git internals and files that usually hold credentials.
    pub fn check_agent_read(&self, path: &str) -> AppResult<PathBuf> {
        let p = absolute(path)?;
        if let Some(real) = self.source_path(&normalize(&p))? {
            return self.check_repo_read(path, &real);
        }
        self.check_repo_read(path, &p)
    }

    fn check_repo_read(&self, path: &str, p: &Path) -> AppResult<PathBuf> {
        let p = dunce_canonicalize(p).map_err(|_| AppError::NotFound(path.into()))?;
        if p.starts_with(&self.root) {
            return Ok(p);
        }
        for repo in self.repos.list()? {
            if let Ok(root) = dunce_canonicalize(&repo.path) {
                if let Ok(rel) = p.strip_prefix(&root) {
                    if looks_secret(rel) {
                        return Err(denied(path, "it may contain credentials"));
                    }
                    return Ok(p);
                }
            }
        }
        Err(denied(
            path,
            "it is outside the Dev Diary workspace and your tracked repos",
        ))
    }

    /// Where an agent that can only reach the workspace folder (a remote one:
    /// zip-ties only relays paths under the folder a session starts in) reads
    /// a tracked repo: `<workspace>/sources/<slug>/<path in the repo>`. Nothing
    /// is on disk there; `check_agent_read` maps it to the repo.
    pub fn sources_dir(&self, slug: &str) -> PathBuf {
        self.root.join(SOURCES).join(slug)
    }

    /// `<workspace>/sources/<slug>/rest` → `<repo path>/rest`; `None` for any other path.
    fn source_path(&self, p: &Path) -> AppResult<Option<PathBuf>> {
        let Ok(rel) = p.strip_prefix(self.root.join(SOURCES)) else {
            return Ok(None);
        };
        let mut parts = rel.components();
        let Some(Component::Normal(slug)) = parts.next() else {
            return Err(AppError::NotFound(p.display().to_string()));
        };
        let repo = self
            .repos
            .get(&slug.to_string_lossy())
            .map_err(|_| AppError::NotFound(p.display().to_string()))?;
        Ok(Some(repo.path.join(parts.as_path())))
    }

    /// May the agent write this file? Only Markdown inside the workspace.
    pub fn check_agent_write(&self, path: &str) -> AppResult<PathBuf> {
        let p = normalize(&absolute(path)?);
        if !p.starts_with(&self.root) {
            return Err(denied(
                path,
                "the agent can only write inside the Dev Diary workspace",
            ));
        }
        if p.extension().and_then(|e| e.to_str()) != Some("md") {
            return Err(denied(
                path,
                "the agent can only write Markdown (.md) files",
            ));
        }
        if p.starts_with(self.root.join(SOURCES)) {
            return Err(denied(path, "repository files are read-only"));
        }
        if p == self.root.join("AGENTS.md") {
            return Err(denied(path, "AGENTS.md is maintained by the app"));
        }
        // Follow symlinks in the part that already exists.
        let mut existing = p.as_path();
        while !existing.exists() {
            existing = existing.parent().ok_or_else(|| denied(path, "bad path"))?;
        }
        if !dunce_canonicalize(existing)?.starts_with(&self.root) {
            return Err(denied(path, "it resolves outside the workspace"));
        }
        Ok(p)
    }
}

/// The workspace folder through which repos are served (see `sources_dir`).
const SOURCES: &str = "sources";

fn denied(path: &str, why: &str) -> AppError {
    AppError::Invalid(format!("Dev Diary refused access to {path}: {why}"))
}

fn absolute(path: &str) -> AppResult<PathBuf> {
    let p = PathBuf::from(path);
    if !p.is_absolute() {
        return Err(AppError::Invalid(format!("paths must be absolute: {path}")));
    }
    Ok(p)
}

/// Resolves `.` and `..` without touching the disk.
fn normalize(p: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for c in p.components() {
        match c {
            Component::ParentDir => {
                out.pop();
            }
            Component::CurDir => {}
            c => out.push(c),
        }
    }
    out
}

fn looks_secret(rel: &Path) -> bool {
    for c in rel.components() {
        if let Component::Normal(name) = c {
            let n = name.to_string_lossy().to_lowercase();
            if n == ".git" || n == ".ssh" || n == ".aws" || n == ".gnupg" {
                return true;
            }
        }
    }
    let name = rel
        .file_name()
        .map(|n| n.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    name.starts_with(".env")
        || name.starts_with("id_rsa")
        || name.starts_with("id_ed25519")
        || name.starts_with("id_ecdsa")
        || matches!(
            name.as_str(),
            ".npmrc"
                | ".pypirc"
                | ".netrc"
                | ".git-credentials"
                | "credentials"
                | "credentials.json"
                | "secrets.json"
        )
        || [".pem", ".key", ".p12", ".pfx", ".keystore", ".jks", ".kdbx"]
            .iter()
            .any(|ext| name.ends_with(ext))
}

pub const AGENT_GUIDE: &str = r#"# Dev Diary workspace

You are the assistant inside Dev Diary, a developer's desktop notebook. This
folder holds the user's daily tasks, notes about their repositories, and repo
layout diagrams, all as plain Markdown. Read and edit these files to help.

The user's secrets vault is not here and you cannot access it. Never ask the
user to paste passwords or tokens into the chat.

## Files

- `tasks/YYYY-MM-DD.md`: the task list for one day. Today's list is the
  one to manage. Each task is one line:

      - [ ] Write the migration <!-- id:4f2a9c repo:billing-api -->
      - [x] Review PR #88 <!-- id:a01b22 -->

  To add a task, add a line `- [ ] text`; you may add `<!-- repo:<slug> -->`
  to link it to a repo. The app gives new tasks an id, so don't invent ids,
  and keep the existing `<!-- ... -->` comments as they are. Mark a task
  done with `[x]`. Text after the task list is the day's free-form notes.
  Unfinished tasks are carried over to the next day by the app (they get
  `carried:<date>`), so don't copy them yourself.

- `repos/<slug>/repo.json`: where the repository is on the user's disk
  (`path`). Read-only for you.
- `repos/<slug>/notes/*.md`: notes about that repo. Start each note with a
  `# Title`. Prefer adding to an existing note on the same topic over
  creating near-duplicates. Use kebab-case file names.
- `repos/<slug>/layout.md`: a visual map of how the repo is laid out (see below).
- `repos/<slug>/context/files.txt`: every file in the repo (relative paths),
  regenerated by the app. Use it to find files to read, since you may not be
  able to list directories.
- `repos/<slug>/context/activity.md`: the current branch, uncommitted changes
  and recent commits, regenerated by the app. Use it to see what the user has
  been working on.

You can read files inside the repositories themselves; you cannot write to
them. Read them by absolute path under the folder the context block gives for
each repo: either the repo on disk (`<path from repo.json>/<relative path>`)
or `sources/<slug>/<relative path>` in this workspace. `sources/` isn't a
real folder: Dev Diary serves each file from the repo when you read it, so
you can't list it or see it on disk. Use `context/files.txt` to find files.
Files that usually hold credentials (`.env`, keys, `.git/`) are blocked.

## The layout diagram (`repos/<slug>/layout.md`)

Keep it in this shape so the app can render it:

    # <Repo name> layout

    _Updated YYYY-MM-DD. One-paragraph summary of what the repo is._

    ```mermaid
    flowchart LR
      ...modules/packages as nodes, grouped with subgraphs by top-level folder,
      edges for "calls"/"imports"/"reads from"...
    ```

    ## Components
    - **name** (`path/`): what it does, entry points, key files.

    ## How data flows
    A short walk-through of the main request/data paths.

Use `flowchart LR` or `flowchart TD`, at most about 30 nodes, short labels,
and quote labels that contain punctuation: `A["api/ (HTTP)"]`. Update the
diagram rather than rewriting it from scratch when the repo changes.

## Style

Be concise. Write notes for a developer who will come back to this in six
months. When you change a file, say briefly in the chat what you changed.
"#;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn agent_access_rules() {
        let data = tempfile::tempdir().unwrap();
        let code = tempfile::tempdir().unwrap();
        std::fs::write(code.path().join("main.rs"), "").unwrap();
        std::fs::write(code.path().join(".env"), "SECRET=1").unwrap();
        std::fs::create_dir(code.path().join(".git")).unwrap();
        std::fs::write(code.path().join(".git/config"), "").unwrap();
        std::fs::write(data.path().join("vault.json"), "{}").unwrap();
        let ws = Workspace::open(data.path().join("workspace")).unwrap();
        let repo = ws.repos.add(code.path()).unwrap();
        let s = |p: PathBuf| p.to_string_lossy().to_string();

        assert!(ws.check_agent_read(&s(ws.root.join("AGENTS.md"))).is_ok());
        assert!(ws.check_agent_read(&s(code.path().join("main.rs"))).is_ok());
        assert!(ws.check_agent_read(&s(code.path().join(".env"))).is_err());
        assert!(ws
            .check_agent_read(&s(code.path().join(".git/config")))
            .is_err());
        assert!(ws
            .check_agent_read(&s(data.path().join("vault.json")))
            .is_err());
        assert!(ws
            .check_agent_read(&s(ws.root.join("../vault.json")))
            .is_err());
        assert!(ws.check_agent_read("relative/path.md").is_err());

        let notes = ws.root.join("repos").join(&repo.slug).join("notes");
        assert!(ws.check_agent_write(&s(notes.join("new.md"))).is_ok());
        assert!(ws
            .check_agent_write(&s(ws.root.join("tasks/2026-12-11.md")))
            .is_ok());
        assert!(ws
            .check_agent_write(&s(ws.root.join("repos").join(&repo.slug).join("repo.json")))
            .is_err());
        assert!(ws.check_agent_write(&s(ws.root.join("AGENTS.md"))).is_err());
        assert!(ws
            .check_agent_write(&s(code.path().join("README.md")))
            .is_err());
        assert!(ws
            .check_agent_write(&s(notes.join("../../../../vault.md")))
            .is_err());

        // The same repo, seen through `sources/` as a remote agent sees it.
        let src = ws.sources_dir(&repo.slug);
        assert_eq!(
            ws.check_agent_read(&s(src.join("main.rs"))).unwrap(),
            dunce_canonicalize(&code.path().join("main.rs")).unwrap()
        );
        assert!(ws.check_agent_read(&s(src.join(".env"))).is_err());
        assert!(ws.check_agent_read(&s(src.join(".git/config"))).is_err());
        assert!(ws
            .check_agent_read(&s(src.join("../../../vault.json")))
            .is_err());
        assert!(ws
            .check_agent_read(&s(ws.sources_dir("no-such-repo").join("main.rs")))
            .is_err());
        assert!(ws.check_agent_write(&s(src.join("NOTES.md"))).is_err());
    }
}
