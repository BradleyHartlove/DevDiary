import { useEffect, useRef, useState } from "react";
import {
  AlertCircle,
  Bot,
  Check,
  ChevronDown,
  CircleDashed,
  FilePen,
  FileText,
  History,
  Loader2,
  MessageSquarePlus,
  Power,
  Send,
  Square,
  Terminal,
  Trash2,
  X,
} from "lucide-react";
import { api, type ChatSummary, type Repo, type Settings } from "../lib/api";
import {
  answerPermission,
  authenticate,
  cancel,
  connect,
  deleteChat,
  disconnect,
  newChat,
  onChatsChanged,
  openChat,
  send,
  setDraft,
  setFocusRepo,
  setMode,
  setOpen,
  useAgent,
} from "../lib/agentStore";
import { fileOutcome, stripFence, type FileOutcome, type Item } from "../lib/transcript";
import { relativeTime } from "../lib/util";
import { Markdown } from "../components/Markdown";

let workspaceDir = "";
api.appInfo().then((i) => (workspaceDir = i.workspaceDir)).catch(() => {});

/** Paths inside the workspace are shown relative to it. */
function shortPath(p: string) {
  if (workspaceDir && p.startsWith(workspaceDir)) return p.slice(workspaceDir.length).replace(/^[\\/]/, "");
  return p;
}

export function AgentDock({ repos }: { repos: Repo[] }) {
  const s = useAgent((x) => x);
  const [showHistory, setShowHistory] = useState(false);
  const [showLog, setShowLog] = useState(false);
  const [settings, setSettings] = useState<Settings | null>(null);
  const scroller = useRef<HTMLDivElement>(null);
  const stick = useRef(true);

  useEffect(() => {
    api.settings.get().then(setSettings);
  }, [s.status]);

  useEffect(() => {
    const el = scroller.current;
    if (el && stick.current) el.scrollTop = el.scrollHeight;
  }, [s.items, s.busy]);

  const profileName = settings?.agents.find((a) => a.id === (s.profileId ?? settings.defaultAgent))?.name;

  return (
    <aside className="dock">
      <div className="dock-head">
        <div className="dock-title min0">
          <span className={`dot ${s.busy ? "busy" : s.status}`} />
          <span className="truncate">{s.info?.name ?? profileName ?? "Assistant"}</span>
        </div>
        <button className={`icon-btn ${showHistory ? "active" : ""}`} onClick={() => setShowHistory(!showHistory)} title="Chat history">
          <History size={15} />
        </button>
        <button className="icon-btn" onClick={() => (newChat(), setShowHistory(false))} title="New chat" disabled={s.busy}>
          <MessageSquarePlus size={15} />
        </button>
        {s.status === "ready" ? (
          <button className="icon-btn" onClick={disconnect} title="Disconnect agent">
            <Power size={15} />
          </button>
        ) : null}
        <button className="icon-btn" onClick={() => setOpen(false)} title="Close">
          <X size={15} />
        </button>
      </div>

      {showHistory ? (
        <ChatHistory onPick={() => setShowHistory(false)} currentId={s.chatId} />
      ) : (
        <>
          {s.status !== "ready" && (
            <ConnectBar settings={settings} status={s.status} error={s.error} profileId={s.profileId} />
          )}
          {s.modes && s.modes.availableModes.length > 1 && (
            <div className="dock-modes">
              <span className="muted small">Mode</span>
              <select value={s.modes.currentModeId} onChange={(e) => setMode(e.target.value)}>
                {s.modes.availableModes.map((m) => (
                  <option key={m.id} value={m.id} title={m.description ?? ""}>
                    {m.name}
                  </option>
                ))}
              </select>
            </div>
          )}
          <div
            className="transcript"
            ref={scroller}
            onScroll={(e) => {
              const el = e.currentTarget;
              stick.current = el.scrollHeight - el.scrollTop - el.clientHeight < 40;
            }}
          >
            {s.items.length === 0 && <Welcome />}
            {s.items.map((item) => (
              <TranscriptItem key={item.id} item={item} repos={repos} />
            ))}
            {s.needsAuth && s.info && (
              <div className="permission">
                <div className="permission-title">{s.info.name} needs you to sign in.</div>
                <div className="row wrap">
                  {s.info.authMethods.map((m) => (
                    <button key={m.id} className="btn small primary" onClick={() => authenticate(m.id)} title={m.description ?? ""}>
                      {m.name}
                    </button>
                  ))}
                </div>
              </div>
            )}
            {s.busy && !s.items.some((i) => i.kind === "permission" && !i.answer) && (
              <div className="thinking">
                <Loader2 size={14} className="spin" /> Working…
              </div>
            )}
          </div>
          <Composer repos={repos} />
          <div className="dock-foot">
            <button className="link-btn small" onClick={() => setShowLog(!showLog)}>
              <Terminal size={12} /> Agent log {s.log.length > 0 && `(${s.log.length})`}
            </button>
          </div>
          {showLog && (
            <pre className="agent-log">{s.log.length ? s.log.slice(-200).join("\n") : "Nothing logged yet."}</pre>
          )}
        </>
      )}
    </aside>
  );
}

function Welcome() {
  const ex = ["What's on my plate today?", "Add a task to review the auth PR", "Map the layout of one of my repos", "What did I work on this week?"];
  return (
    <div className="welcome">
      <Bot size={28} />
      <p>
        I can manage your tasks, write repo notes, map how your repos are laid out, and talk through what you've been working on. I can't see
        your vault.
      </p>
      <div className="examples">
        {ex.map((e) => (
          <button key={e} className="example" onClick={() => send(e)}>
            {e}
          </button>
        ))}
      </div>
    </div>
  );
}

function ConnectBar({
  settings,
  status,
  error,
  profileId,
}: {
  settings: Settings | null;
  status: string;
  error: string | null;
  profileId: string | null;
}) {
  const [pick, setPick] = useState<string>("");
  const agents = settings?.agents ?? [];
  const value = pick || profileId || settings?.defaultAgent || agents[0]?.id || "";
  return (
    <div className="connect-bar">
      {status === "error" && error && (
        <div className="error small">
          <AlertCircle size={13} /> {error}
        </div>
      )}
      <div className="row">
        <select value={value} onChange={(e) => setPick(e.target.value)} disabled={status === "connecting"}>
          {agents.map((a) => (
            <option key={a.id} value={a.id}>
              {a.name}
            </option>
          ))}
        </select>
        <button className="btn small primary" disabled={!value || status === "connecting"} onClick={() => connect(value)}>
          {status === "connecting" ? "Connecting…" : "Connect"}
        </button>
      </div>
      {status === "disconnected" && <div className="muted small">Or just send a message: Dev Diary connects first.</div>}
    </div>
  );
}

function Composer({ repos }: { repos: Repo[] }) {
  const draft = useAgent((s) => s.draft);
  const busy = useAgent((s) => s.busy);
  const focusRepo = useAgent((s) => s.focusRepo);
  const ref = useRef<HTMLTextAreaElement>(null);

  useEffect(() => {
    const el = ref.current;
    if (!el) return;
    el.style.height = "auto";
    el.style.height = Math.min(el.scrollHeight, 200) + "px";
  }, [draft]);

  useEffect(() => {
    ref.current?.focus();
  }, []);

  return (
    <div className="composer">
      <textarea
        ref={ref}
        rows={1}
        value={draft}
        placeholder={busy ? "The assistant is working…" : "Ask anything, or tell it what to do"}
        onChange={(e) => setDraft(e.target.value)}
        onKeyDown={(e) => {
          if (e.key === "Enter" && !e.shiftKey && !e.nativeEvent.isComposing) {
            e.preventDefault();
            if (!busy) send(draft);
          }
        }}
      />
      <div className="composer-bar">
        <select value={focusRepo ?? ""} onChange={(e) => setFocusRepo(e.target.value || null)} title="Which repo this is about">
          <option value="">Any repo</option>
          {repos.map((r) => (
            <option key={r.slug} value={r.slug}>
              About {r.name}
            </option>
          ))}
        </select>
        <span className="spacer" />
        {busy ? (
          <button className="btn small" onClick={cancel} title="Stop">
            <Square size={12} /> Stop
          </button>
        ) : (
          <button className="btn small primary" onClick={() => send(draft)} disabled={!draft.trim()} title="Send (Enter)">
            <Send size={12} /> Send
          </button>
        )}
      </div>
    </div>
  );
}

function TranscriptItem({ item, repos }: { item: Item; repos: Repo[] }) {
  switch (item.kind) {
    case "user":
      return (
        <div className="msg user">
          {item.repo && <span className="chip">{repos.find((r) => r.slug === item.repo)?.name ?? item.repo}</span>}
          <div className="bubble">{item.text}</div>
        </div>
      );
    case "agent":
      return (
        <div className="msg agent">
          <Markdown text={item.text} />
        </div>
      );
    case "thought":
      return (
        <details className="thought">
          <summary>
            <ChevronDown size={12} /> Thinking
          </summary>
          <div className="muted small pre-wrap">{item.text}</div>
        </details>
      );
    case "tool": {
      const icon =
        item.status === "completed" ? (
          <Check size={13} className="ok" />
        ) : item.status === "failed" ? (
          <X size={13} className="bad" />
        ) : item.status === "in_progress" ? (
          <Loader2 size={13} className="spin" />
        ) : (
          <CircleDashed size={13} />
        );
      return (
        <div className="tool">
          {icon}
          <div className="min0">
            <div className="truncate" title={item.title}>
              {item.title}
            </div>
            {item.paths.length > 0 && <div className="muted small truncate mono">{item.paths.map(shortPath).join(", ")}</div>}
            {item.detail && item.status === "failed" && <div className="small bad tool-error">{stripFence(item.detail).slice(0, 400)}</div>}
          </div>
        </div>
      );
    }
    case "plan":
      return (
        <div className="plan">
          {item.entries.map((e, i) => (
            <div key={i} className={`plan-entry ${e.status}`}>
              {e.status === "completed" ? <Check size={12} /> : e.status === "in_progress" ? <Loader2 size={12} className="spin" /> : <CircleDashed size={12} />}
              <span>{e.content}</span>
            </div>
          ))}
        </div>
      );
    case "permission":
      return (
        <div className={`permission ${item.answer ? "answered" : ""}`}>
          <div className="permission-title">{item.title}</div>
          {item.answer ? (
            <div className="muted small">{item.answer}</div>
          ) : (
            <div className="row wrap">
              {item.options.map((o) => (
                <button
                  key={o.optionId}
                  className={`btn small ${o.kind.startsWith("allow") ? "primary" : ""}`}
                  onClick={() => answerPermission(item.requestId, o.optionId, o.name)}
                >
                  {o.name}
                </button>
              ))}
              {item.options.length === 0 && (
                <button className="btn small" onClick={() => answerPermission(item.requestId, null, "Dismissed")}>
                  Dismiss
                </button>
              )}
            </div>
          )}
        </div>
      );
    case "file": {
      const outcome = fileOutcome(item);
      return (
        <div className={`file-access ${outcome === "blocked" || outcome === "failed" ? "bad" : ""}`} title={item.error ?? item.path}>
          {item.write ? <FilePen size={12} /> : <FileText size={12} />}
          <span className="truncate mono">
            {FILE_LABELS[outcome][item.write ? 1 : 0]}
            {shortPath(item.path)}
          </span>
        </div>
      );
    }
    case "notice":
      return <div className={`notice ${item.tone}`}>{item.text}</div>;
  }
}

/** File row labels as [read, write]. */
const FILE_LABELS: Record<FileOutcome, [string, string]> = {
  read: ["Read ", "Read "],
  wrote: ["Wrote ", "Wrote "],
  missing: ["No file at ", "No file at "],
  blocked: ["Blocked ", "Blocked "],
  failed: ["Couldn't read ", "Couldn't write "],
};

function ChatHistory({ onPick, currentId }: { onPick: () => void; currentId: string }) {
  const [chats, setChats] = useState<ChatSummary[]>([]);
  useEffect(() => {
    const load = () => api.chats.list().then(setChats);
    load();
    return onChatsChanged(load);
  }, []);
  return (
    <div className="chat-history">
      {chats.length === 0 && <div className="muted small pad">No earlier chats.</div>}
      {chats.map((c) => (
        <div key={c.id} className={`chat-row ${c.id === currentId ? "active" : ""}`}>
          <button className="chat-open min0" onClick={() => openChat(c.id).then(onPick)}>
            <span className="truncate block">{c.title}</span>
            <span className="muted small">{relativeTime(c.updatedAt)}</span>
          </button>
          <button className="icon-btn row-action" onClick={() => deleteChat(c.id)} title="Delete chat">
            <Trash2 size={13} />
          </button>
        </div>
      ))}
    </div>
  );
}
