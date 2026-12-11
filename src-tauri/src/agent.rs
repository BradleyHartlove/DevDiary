//! Glue between the ACP connection and the rest of the app: the `Host` that
//! serves the agent's file requests, and the context sent with prompts.

use std::sync::Arc;

use chrono::Local;
use serde::Deserialize;
use serde_json::{json, Value};
use tauri::{AppHandle, Emitter};

use crate::acp::{AgentEvent, Host};
use crate::error::AppResult;
use crate::workspace::{Workspace, AGENT_GUIDE};

pub struct AppHost {
    pub app: AppHandle,
    pub workspace: Arc<Workspace>,
}

impl Host for AppHost {
    fn emit(&self, event: AgentEvent) {
        let _ = self.app.emit("agent-event", event);
    }

    fn read_text_file(&self, path: &str) -> AppResult<String> {
        let p = self.workspace.check_agent_read(path)?;
        let bytes = std::fs::read(&p)?;
        if bytes.len() > 2 * 1024 * 1024 {
            return Err(crate::error::AppError::Invalid(format!(
                "{path} is larger than 2 MB; read a smaller file"
            )));
        }
        Ok(String::from_utf8_lossy(&bytes).into_owned())
    }

    fn write_text_file(&self, path: &str, content: &str) -> AppResult<()> {
        let p = self.workspace.check_agent_write(path)?;
        if let Some(dir) = p.parent() {
            std::fs::create_dir_all(dir)?;
        }
        std::fs::write(&p, content)?;
        Ok(())
    }
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct PromptContext {
    /// First prompt of a session: include the workspace guide.
    #[serde(default)]
    pub include_guide: bool,
    /// The repo the user is asking about, if they picked one.
    pub repo: Option<String>,
}

/// Builds the content blocks for a prompt: an automatic context block (when
/// there is something to say) followed by what the user typed.
///
/// `remote`: the agent reaches files only through the workspace folder, so
/// repos are given as `sources/<slug>` (see `Workspace::sources_dir`).
pub fn prompt_blocks(ws: &Workspace, text: &str, ctx: &PromptContext, remote: bool) -> Vec<Value> {
    let files_at = |slug: &str, path: &std::path::Path| {
        if remote {
            ws.sources_dir(slug)
        } else {
            path.to_path_buf()
        }
    };
    let mut blocks = Vec::new();
    let mut c = String::new();
    if ctx.include_guide {
        let today = Local::now();
        c.push_str(&format!(
            "Today is {} ({}). The Dev Diary workspace is at `{}`; today's task list is `{}`.\n\n",
            today.format("%A %-d %B %Y"),
            today.format("%Y-%m-%d"),
            ws.root.display(),
            ws.tasks
                .file_for(&today.format("%Y-%m-%d").to_string())
                .display(),
        ));
        if remote {
            c.push_str(
                "These paths are on the user's computer, not yours: read and write them through the \
                 client's file access (ACP `fs/read_text_file` / `fs/write_text_file`, or your editor \
                 tools), using the absolute paths given here.\n\n",
            );
        }
        c.push_str("Tracked repositories:\n");
        let repos = ws.repos.list().unwrap_or_default();
        if repos.is_empty() {
            c.push_str("- (none yet; the user can add one from the Repos page)\n");
        }
        for r in &repos {
            let _ = ws.repos.refresh_context(&r.slug);
            c.push_str(&format!(
                "- `{}`: {}, files at `{}`{}{}\n",
                r.slug,
                r.name,
                files_at(&r.slug, &r.path).display(),
                r.branch
                    .as_ref()
                    .map(|b| format!(", on branch `{b}`"))
                    .unwrap_or_default(),
                if r.has_layout {
                    ", has a layout diagram"
                } else {
                    ""
                },
            ));
        }
        c.push_str("\n<workspace-guide file=\"AGENTS.md\">\n");
        c.push_str(AGENT_GUIDE);
        c.push_str("</workspace-guide>\n");
    }
    if let Some(slug) = ctx.repo.as_deref().filter(|s| !s.is_empty()) {
        if let Ok(r) = ws.repos.get(slug) {
            let _ = ws.repos.refresh_context(slug);
            let dir = ws.root.join("repos").join(slug);
            c.push_str(&format!(
                "\nThis message is about the repo `{}` ({}, files at `{}`). Its notes are in `{}`, its layout diagram is `{}`, and the app just refreshed `{}` and `{}`.\n",
                slug,
                r.name,
                files_at(slug, &r.path).display(),
                dir.join("notes").display(),
                dir.join("layout.md").display(),
                dir.join("context").join("files.txt").display(),
                dir.join("context").join("activity.md").display(),
            ));
        }
    }
    if !c.is_empty() {
        blocks.push(json!({
            "type": "text",
            "text": format!("<dev-diary-context>\n{}\n</dev-diary-context>", c.trim_end())
        }));
    }
    blocks.push(json!({ "type": "text", "text": text }));
    blocks
}
