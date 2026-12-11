import { useCallback, useEffect, useState } from "react";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import { Bot, CalendarCheck, FolderGit2, KeyRound, Plus, Settings as SettingsIcon } from "lucide-react";
import { api, errorText, type Repo, type Settings } from "./lib/api";
import { initAgent, setOpen, useAgent } from "./lib/agentStore";
import { modKey, useWorkspaceChanged } from "./lib/util";
import { Toasts, toast } from "./components/ui";
import { TodayView } from "./views/TodayView";
import { ReposView, pickAndAddRepo } from "./views/ReposView";
import { RepoView } from "./views/RepoView";
import { VaultView } from "./views/VaultView";
import { SettingsView } from "./views/SettingsView";
import { AgentDock } from "./views/AgentDock";

export type Route =
  | { view: "today" }
  | { view: "repos" }
  | { view: "repo"; slug: string; tab?: "notes" | "layout" | "activity"; note?: string }
  | { view: "vault" }
  | { view: "settings"; section?: string };

function applyTheme(theme: Settings["theme"]) {
  const dark = theme === "dark" || (theme === "system" && window.matchMedia("(prefers-color-scheme: dark)").matches);
  document.documentElement.dataset.theme = dark ? "dark" : "light";
}

export default function App() {
  const [route, setRoute] = useState<Route>({ view: "today" });
  const [repos, setRepos] = useState<Repo[]>([]);
  const [theme, setTheme] = useState<Settings["theme"]>("system");
  const dockOpen = useAgent((s) => s.open);
  const agentStatus = useAgent((s) => s.status);
  const agentBusy = useAgent((s) => s.busy);

  const reloadRepos = useCallback(() => {
    api.repos.list().then(setRepos).catch((e) => toast(errorText(e), "error"));
  }, []);

  useEffect(() => {
    initAgent();
    reloadRepos();
    api.settings.get().then((s) => setTheme(s.theme));
  }, [reloadRepos]);

  useWorkspaceChanged("repos/", (paths) => {
    if (paths.some((p) => p.endsWith("repo.json") || p.split("/").length <= 3)) reloadRepos();
  });

  useEffect(() => {
    applyTheme(theme);
    const mq = window.matchMedia("(prefers-color-scheme: dark)");
    const onChange = () => applyTheme(theme);
    mq.addEventListener("change", onChange);
    return () => mq.removeEventListener("change", onChange);
  }, [theme]);

  // Dropping folders on the window adds them as repos.
  useEffect(() => {
    const p = getCurrentWebview().onDragDropEvent(async (e) => {
      if (e.payload.type !== "drop") return;
      for (const path of e.payload.paths) {
        try {
          const r = await api.repos.add(path);
          toast(`Added ${r.name}`);
          setRoute({ view: "repo", slug: r.slug });
        } catch (err) {
          toast(errorText(err), "error");
        }
      }
      reloadRepos();
    });
    return () => {
      p.then((off) => off());
    };
  }, [reloadRepos]);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (!(e.metaKey || e.ctrlKey) || e.altKey) return;
      const k = e.key.toLowerCase();
      if (k === "1") setRoute({ view: "today" });
      else if (k === "2") setRoute({ view: "repos" });
      else if (k === "3") setRoute({ view: "vault" });
      else if (k === ",") setRoute({ view: "settings" });
      else if (k === "j") setOpen(!dockOpen);
      else if (k === "l" && e.shiftKey) api.vault.lock();
      else return;
      e.preventDefault();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [dockOpen]);

  const addRepo = async () => {
    const r = await pickAndAddRepo();
    if (r) {
      reloadRepos();
      setRoute({ view: "repo", slug: r.slug });
    }
  };

  const nav = (r: Route, label: string, icon: React.ReactNode, hint?: string) => {
    const active = route.view === r.view && (r.view !== "repo" || (route.view === "repo" && route.slug === r.slug));
    return (
      <button className={`nav-item ${active ? "active" : ""}`} onClick={() => setRoute(r)} title={hint}>
        {icon}
        <span>{label}</span>
      </button>
    );
  };

  return (
    <div className={`app ${dockOpen ? "dock-open" : ""}`}>
      <aside className="sidebar">
        <div className="brand">Dev Diary</div>
        <nav>
          {nav({ view: "today" }, "Today", <CalendarCheck size={16} />, `${modKey}1`)}
          {nav({ view: "repos" }, "Repos", <FolderGit2 size={16} />, `${modKey}2`)}
          <div className="nav-repos">
            {repos.map((r) => (
              <button
                key={r.slug}
                className={`nav-sub ${route.view === "repo" && route.slug === r.slug ? "active" : ""}`}
                onClick={() => setRoute({ view: "repo", slug: r.slug })}
                title={r.path}
              >
                <span className="truncate">{r.name}</span>
                {r.branch && <span className="nav-branch truncate">{r.branch}</span>}
              </button>
            ))}
            <button className="nav-sub add" onClick={addRepo}>
              <Plus size={13} /> Add repo
            </button>
          </div>
          {nav({ view: "vault" }, "Vault", <KeyRound size={16} />, `${modKey}3`)}
        </nav>
        <div className="sidebar-foot">
          <button className={`nav-item ${dockOpen ? "active" : ""}`} onClick={() => setOpen(!dockOpen)} title={`${modKey}J`}>
            <Bot size={16} />
            <span>Assistant</span>
            <span className={`dot ${agentBusy ? "busy" : agentStatus}`} />
          </button>
          {nav({ view: "settings" }, "Settings", <SettingsIcon size={16} />, `${modKey},`)}
        </div>
      </aside>

      <main className="main">
        {route.view === "today" && <TodayView repos={repos} />}
        {route.view === "repos" && <ReposView repos={repos} onAdd={addRepo} onOpen={(slug) => setRoute({ view: "repo", slug })} />}
        {route.view === "repo" && (
          <RepoView
            key={route.slug}
            slug={route.slug}
            initialTab={route.tab}
            onRemoved={() => {
              reloadRepos();
              setRoute({ view: "repos" });
            }}
            onChanged={reloadRepos}
          />
        )}
        {route.view === "vault" && <VaultView />}
        {route.view === "settings" && <SettingsView onTheme={setTheme} />}
      </main>

      {dockOpen && <AgentDock repos={repos} />}
      <Toasts />
    </div>
  );
}
