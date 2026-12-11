import { useCallback, useEffect, useRef, useState } from "react";
import {
  Eye,
  FileText,
  FolderOpen,
  GitBranch,
  Network,
  Pencil,
  Plus,
  RefreshCw,
  Sparkles,
  Trash2,
  Activity as ActivityIcon,
} from "lucide-react";
import { api, errorText, type Note, type NoteMeta, type Repo } from "../lib/api";
import { ask } from "../lib/agentStore";
import { relativeTime, useDebounced, useWorkspaceChanged } from "../lib/util";
import { Markdown } from "../components/Markdown";
import { MarkdownEditor } from "../components/MarkdownEditor";
import { Empty, confirmAction, toast } from "../components/ui";

type Tab = "notes" | "layout" | "activity";

export function RepoView({
  slug,
  initialTab,
  onRemoved,
  onChanged,
}: {
  slug: string;
  initialTab?: Tab;
  onRemoved: () => void;
  onChanged: () => void;
}) {
  const [repo, setRepo] = useState<Repo | null>(null);
  const [tab, setTab] = useState<Tab>(initialTab ?? "notes");
  const [renaming, setRenaming] = useState(false);

  const load = useCallback(() => {
    api.repos
      .list()
      .then((all) => setRepo(all.find((r) => r.slug === slug) ?? null))
      .catch((e) => toast(errorText(e), "error"));
  }, [slug]);
  useEffect(load, [load]);

  if (!repo) return <div className="page" />;

  const remove = async () => {
    if (await confirmAction(`Stop tracking ${repo.name}? Its notes and layout in Dev Diary are deleted. The repository on disk isn't touched.`, "Remove repo", "Remove")) {
      await api.repos.remove(slug);
      onRemoved();
    }
  };

  const refresh = async () => {
    try {
      setRepo(await api.repos.refresh(slug));
      toast("Refreshed");
    } catch (e) {
      toast(errorText(e), "error");
    }
  };

  return (
    <div className="page repo-page">
      <div className="page-main wide">
        <header className="page-head">
          <div className="min0">
            {renaming ? (
              <input
                className="title-input"
                autoFocus
                defaultValue={repo.name}
                onBlur={async (e) => {
                  setRenaming(false);
                  if (e.target.value.trim() && e.target.value !== repo.name) {
                    await api.repos.rename(slug, e.target.value);
                    load();
                    onChanged();
                  }
                }}
                onKeyDown={(e) => e.key === "Enter" && (e.target as HTMLInputElement).blur()}
              />
            ) : (
              <h1 onDoubleClick={() => setRenaming(true)} title="Double-click to rename">
                {repo.name}
              </h1>
            )}
            <div className="repo-meta">
              <button className="link-btn small" onClick={() => api.openPath(repo.path)} title="Open folder">
                <FolderOpen size={13} /> {repo.path}
              </button>
              {repo.branch && (
                <span className="chip">
                  <GitBranch size={11} /> {repo.branch}
                </span>
              )}
              {repo.remote && <span className="muted small truncate">{repo.remote}</span>}
              {!repo.exists && <span className="chip warn">folder not found</span>}
            </div>
          </div>
          <div className="row">
            <button className="icon-btn" onClick={refresh} title="Refresh file list and git activity">
              <RefreshCw size={15} />
            </button>
            <button className="icon-btn" onClick={remove} title="Remove repo">
              <Trash2 size={15} />
            </button>
          </div>
        </header>

        <div className="tabs">
          <button className={tab === "notes" ? "active" : ""} onClick={() => setTab("notes")}>
            <FileText size={14} /> Notes
          </button>
          <button className={tab === "layout" ? "active" : ""} onClick={() => setTab("layout")}>
            <Network size={14} /> Layout
          </button>
          <button className={tab === "activity" ? "active" : ""} onClick={() => setTab("activity")}>
            <ActivityIcon size={14} /> Activity
          </button>
        </div>

        {tab === "notes" && <NotesPane repo={repo} onChanged={onChanged} />}
        {tab === "layout" && <LayoutPane repo={repo} />}
        {tab === "activity" && <ActivityPane repo={repo} />}
      </div>
    </div>
  );
}

// ---- notes ---------------------------------------------------------------

function NotesPane({ repo, onChanged }: { repo: Repo; onChanged: () => void }) {
  const slug = repo.slug;
  const [notes, setNotes] = useState<NoteMeta[]>([]);
  const [current, setCurrent] = useState<string | null>(null);
  const [filter, setFilter] = useState("");
  const [creating, setCreating] = useState(false);
  const [topic, setTopic] = useState("");

  const loadList = useCallback(() => {
    api.notes.list(slug).then((n) => {
      setNotes(n);
      setCurrent((c) => (c && n.some((x) => x.file === c) ? c : (n[0]?.file ?? null)));
    });
  }, [slug]);
  useEffect(loadList, [loadList]);
  useWorkspaceChanged(`repos/${slug}/notes/`, loadList);

  const create = async (title: string) => {
    setCreating(false);
    if (!title.trim()) return;
    const file = await api.notes.create(slug, title.trim());
    loadList();
    onChanged();
    setCurrent(file);
  };

  const askForNote = () => {
    if (!topic.trim()) return;
    ask(
      `Write a note for the repo \`${slug}\` about: ${topic.trim()}\n\nRead the relevant code first. Put it in repos/${slug}/notes/ (or add to an existing note on the same topic).`,
      slug,
    );
    setTopic("");
  };

  const shown = notes.filter((n) => n.title.toLowerCase().includes(filter.toLowerCase()));

  return (
    <div className="notes-pane">
      <div className="notes-list">
        <div className="notes-list-head">
          <input placeholder="Filter notes" value={filter} onChange={(e) => setFilter(e.target.value)} />
          <button className="icon-btn" onClick={() => setCreating(true)} title="New note">
            <Plus size={16} />
          </button>
        </div>
        {creating && (
          <input
            className="new-note-input"
            autoFocus
            placeholder="Note title, then Enter"
            onBlur={(e) => create(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === "Enter") (e.target as HTMLInputElement).blur();
              if (e.key === "Escape") setCreating(false);
            }}
          />
        )}
        <ul>
          {shown.map((n) => (
            <li key={n.file}>
              <button className={`note-item ${current === n.file ? "active" : ""}`} onClick={() => setCurrent(n.file)}>
                <span className="truncate">{n.title}</span>
                <span className="muted small">{relativeTime(n.modified)}</span>
              </button>
            </li>
          ))}
        </ul>
        <div className="ask-note">
          <div className="muted small">
            <Sparkles size={12} /> Ask the assistant for a note
          </div>
          <input
            placeholder="e.g. how auth works"
            value={topic}
            onChange={(e) => setTopic(e.target.value)}
            onKeyDown={(e) => e.key === "Enter" && askForNote()}
          />
        </div>
      </div>
      <div className="note-body">
        {current ? (
          <NoteEditor
            key={current}
            slug={slug}
            file={current}
            onDeleted={() => {
              loadList();
              onChanged();
            }}
          />
        ) : (
          <Empty icon={<FileText size={32} />} title="No notes yet">
            <p>Keep how-tos, gotchas, setup steps and decisions for {repo.name} here.</p>
            <button className="btn primary" onClick={() => setCreating(true)}>
              <Plus size={14} /> New note
            </button>
          </Empty>
        )}
      </div>
    </div>
  );
}

function NoteEditor({ slug, file, onDeleted }: { slug: string; file: string; onDeleted: () => void }) {
  const [note, setNote] = useState<Note | null>(null);
  const [text, setText] = useState("");
  const [mode, setMode] = useState<"edit" | "preview">("preview");
  const [status, setStatus] = useState<"saved" | "saving" | "dirty">("saved");
  const [changedOnDisk, setChangedOnDisk] = useState(false);
  const statusRef = useRef(status);
  statusRef.current = status;
  const lastSaved = useRef("");

  const load = useCallback(async () => {
    const n = await api.notes.read(slug, file);
    setNote(n);
    setText(n.content);
    lastSaved.current = n.content;
    setChangedOnDisk(false);
    return n;
  }, [slug, file]);

  useEffect(() => {
    load().then((n) => {
      // New, nearly empty notes open in the editor.
      if (n.content.trim().split("\n").length <= 2) setMode("edit");
    });
  }, [load]);

  useWorkspaceChanged(`repos/${slug}/notes/${file}`, async () => {
    const n = await api.notes.read(slug, file).catch(() => null);
    if (!n || n.content === lastSaved.current) return;
    if (statusRef.current === "saved") {
      setNote(n);
      setText(n.content);
      lastSaved.current = n.content;
    } else {
      setChangedOnDisk(true);
    }
  });

  const save = useDebounced((content: string) => {
    setStatus("saving");
    lastSaved.current = content;
    api.notes
      .save(slug, file, content)
      .then(() => setStatus("saved"))
      .catch((e) => {
        setStatus("dirty");
        toast(errorText(e), "error");
      });
  }, 500);

  const remove = async () => {
    if (await confirmAction(`Delete “${note?.file}”?`)) {
      await api.notes.remove(slug, file);
      onDeleted();
    }
  };

  if (!note) return null;
  return (
    <div className="note-editor">
      <div className="note-toolbar">
        <div className="segmented">
          <button className={mode === "edit" ? "active" : ""} onClick={() => setMode("edit")}>
            <Pencil size={13} /> Edit
          </button>
          <button
            className={mode === "preview" ? "active" : ""}
            onClick={() => {
              save.flush();
              setMode("preview");
            }}
          >
            <Eye size={13} /> Preview
          </button>
        </div>
        <span className="muted small">{status === "saving" ? "Saving…" : status === "dirty" ? "Unsaved" : "Saved"}</span>
        <span className="spacer" />
        <span className="muted small mono">{file}</span>
        <button className="icon-btn" onClick={remove} title="Delete note">
          <Trash2 size={14} />
        </button>
      </div>
      {changedOnDisk && (
        <div className="banner">
          This note was changed outside the editor (perhaps by the assistant).
          <button className="btn small" onClick={load}>
            Load their version
          </button>
          <button className="btn small" onClick={() => setChangedOnDisk(false)}>
            Keep mine
          </button>
        </div>
      )}
      {mode === "edit" ? (
        <MarkdownEditor
          value={text}
          autoFocus
          onChange={(v) => {
            setText(v);
            setStatus("dirty");
            save(v);
          }}
        />
      ) : (
        <div className="note-preview" onDoubleClick={() => setMode("edit")}>
          <Markdown text={text} />
        </div>
      )}
    </div>
  );
}

// ---- layout --------------------------------------------------------------

export const mapRepoPrompt = (slug: string, exists: boolean) =>
  `${exists ? "Update" : "Create"} the layout diagram for the repo \`${slug}\` in repos/${slug}/layout.md, following the format in AGENTS.md. ` +
  `Start from repos/${slug}/context/files.txt, then read the key files (README, package manifests, entry points, main modules) to understand how the parts fit together.` +
  (exists ? " Keep what's still right and fix what has changed." : "");

function LayoutPane({ repo }: { repo: Repo }) {
  const slug = repo.slug;
  const [layout, setLayout] = useState<Note | null | undefined>(undefined);
  const [editing, setEditing] = useState(false);
  const [draft, setDraft] = useState("");

  const load = useCallback(() => {
    api.layout.get(slug).then(setLayout);
  }, [slug]);
  useEffect(load, [load]);
  useWorkspaceChanged(`repos/${slug}/layout.md`, () => !editing && load());

  if (layout === undefined) return null;

  const startEdit = () => {
    setDraft(layout?.content ?? `# ${repo.name} layout\n\n\`\`\`mermaid\nflowchart LR\n  A --> B\n\`\`\`\n`);
    setEditing(true);
  };

  const save = async () => {
    await api.layout.save(slug, draft);
    setEditing(false);
    load();
  };

  return (
    <div className="layout-pane">
      <div className="note-toolbar">
        {layout && !editing && <span className="muted small">Updated {relativeTime(layout.modified)}</span>}
        <span className="spacer" />
        {editing ? (
          <>
            <button className="btn small" onClick={() => setEditing(false)}>
              Cancel
            </button>
            <button className="btn small primary" onClick={save}>
              Save
            </button>
          </>
        ) : (
          <>
            <button className="btn small" onClick={startEdit}>
              <Pencil size={13} /> Edit source
            </button>
            <button className="btn small primary" onClick={() => ask(mapRepoPrompt(slug, !!layout), slug)}>
              <Sparkles size={13} /> {layout ? "Update with assistant" : "Map with assistant"}
            </button>
          </>
        )}
      </div>
      {editing ? (
        <div className="layout-edit">
          <MarkdownEditor value={draft} onChange={setDraft} autoFocus />
          <div className="note-preview">
            <Markdown text={draft} />
          </div>
        </div>
      ) : layout ? (
        <div className="note-preview layout-view">
          <Markdown text={layout.content} />
        </div>
      ) : (
        <Empty icon={<Network size={36} />} title="No layout map yet">
          <p>The assistant can read {repo.name} and draw a diagram of how it's laid out: the main parts, how they depend on each other, and how data flows. It keeps the map up to date when you ask.</p>
          <button className="btn primary" onClick={() => ask(mapRepoPrompt(slug, false), slug)}>
            <Sparkles size={14} /> Map this repo
          </button>
          <button className="link-btn" onClick={startEdit}>
            or write one yourself
          </button>
        </Empty>
      )}
    </div>
  );
}

// ---- activity ------------------------------------------------------------

function ActivityPane({ repo }: { repo: Repo }) {
  const [text, setText] = useState<string | null>(null);
  const load = useCallback(() => {
    setText(null);
    api.repos.activity(repo.slug).then(setText).catch((e) => setText(`Couldn't read git activity: ${errorText(e)}`));
  }, [repo.slug]);
  useEffect(load, [load]);

  return (
    <div className="layout-pane">
      <div className="note-toolbar">
        <span className="spacer" />
        <button className="btn small" onClick={load}>
          <RefreshCw size={13} /> Refresh
        </button>
        <button
          className="btn small primary"
          onClick={() => ask(`Read repos/${repo.slug}/context/activity.md and tell me what I've been working on in ${repo.name} lately, and what looks unfinished.`, repo.slug)}
        >
          <Sparkles size={13} /> What have I been doing here?
        </button>
      </div>
      <div className="note-preview">{text === null ? <div className="muted">Reading git…</div> : <Markdown text={text} />}</div>
    </div>
  );
}
