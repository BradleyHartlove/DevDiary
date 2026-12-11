import { open } from "@tauri-apps/plugin-dialog";
import { FileText, FolderGit2, GitBranch, Network, Plus } from "lucide-react";
import { api, errorText, type Repo } from "../lib/api";
import { relativeTime } from "../lib/util";
import { Empty, toast } from "../components/ui";

export async function pickAndAddRepo(): Promise<Repo | null> {
  const path = await open({ directory: true, title: "Choose a repository folder" });
  if (typeof path !== "string") return null;
  try {
    const r = await api.repos.add(path);
    toast(`Added ${r.name}`);
    return r;
  } catch (e) {
    toast(errorText(e), "error");
    return null;
  }
}

export function ReposView({ repos, onAdd, onOpen }: { repos: Repo[]; onAdd: () => void; onOpen: (slug: string) => void }) {
  return (
    <div className="page">
      <div className="page-main wide">
        <header className="page-head">
          <div>
            <h1>Repos</h1>
            <div className="muted">Notes and a layout map for each repository you work in. Nothing is written into the repos themselves.</div>
          </div>
          <button className="btn primary" onClick={onAdd}>
            <Plus size={14} /> Add repo
          </button>
        </header>
        {repos.length === 0 ? (
          <Empty icon={<FolderGit2 size={36} />} title="No repos yet">
            <p>Add a git repository from your disk, or drag its folder onto this window.</p>
            <button className="btn primary" onClick={onAdd}>
              <Plus size={14} /> Add repo
            </button>
          </Empty>
        ) : (
          <div className="repo-grid">
            {repos.map((r) => (
              <button key={r.slug} className="repo-card" onClick={() => onOpen(r.slug)}>
                <div className="repo-card-title">
                  <FolderGit2 size={16} />
                  <span className="truncate">{r.name}</span>
                </div>
                <div className="muted small truncate" title={r.path}>
                  {r.path}
                </div>
                <div className="repo-card-meta">
                  {!r.exists && <span className="chip warn">folder missing</span>}
                  {r.branch && (
                    <span className="chip">
                      <GitBranch size={11} /> {r.branch}
                    </span>
                  )}
                  <span className="chip">
                    <FileText size={11} /> {r.noteCount} note{r.noteCount === 1 ? "" : "s"}
                  </span>
                  {r.hasLayout && (
                    <span className="chip">
                      <Network size={11} /> layout
                    </span>
                  )}
                </div>
                <div className="muted small">Added {relativeTime(r.addedAt)}</div>
              </button>
            ))}
          </div>
        )}
      </div>
    </div>
  );
}
