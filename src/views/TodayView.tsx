import { useCallback, useEffect, useRef, useState } from "react";
import { ArrowLeft, Check, GripVertical, History, Sparkles, Trash2 } from "lucide-react";
import { api, errorText, type Day, type DaySummary, type Repo, type Task } from "../lib/api";
import { ask } from "../lib/agentStore";
import { isoDate, longDate, shortDay, useDebounced, useWorkspaceChanged } from "../lib/util";
import { toast } from "../components/ui";

export function TodayView({ repos }: { repos: Repo[] }) {
  const [today, setToday] = useState(isoDate);
  const [date, setDate] = useState(today);
  const [day, setDay] = useState<Day | null>(null);
  const [history, setHistory] = useState<DaySummary[]>([]);
  const [text, setText] = useState("");
  const [repo, setRepo] = useState("");
  const [hideDone, setHideDone] = useState(false);
  const [notes, setNotes] = useState("");
  const notesDirty = useRef(false);
  const isToday = date === today;

  const load = useCallback(async () => {
    try {
      const d = await api.tasks.day(date);
      setDay(d);
      if (!notesDirty.current) setNotes(d.notes);
      setHistory(await api.tasks.history(30));
    } catch (e) {
      toast(errorText(e), "error");
    }
  }, [date]);

  // Carry unfinished tasks over, now and when the date changes at midnight.
  useEffect(() => {
    api.tasks.rollOver(today).then((n) => {
      if (n > 0) toast(`Carried over ${n} unfinished task${n > 1 ? "s" : ""}`);
      load();
    });
    const t = setInterval(() => {
      const now = isoDate();
      if (now !== today) {
        setToday(now);
        setDate((d) => (d === today ? now : d));
      }
    }, 60_000);
    return () => clearInterval(t);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [today]);

  useEffect(() => {
    notesDirty.current = false;
    load();
  }, [load]);

  useWorkspaceChanged("tasks/", load);

  const saveNotes = useDebounced((d: string, n: string) => {
    api.tasks
      .setNotes(d, n)
      .then(() => (notesDirty.current = false))
      .catch((e) => toast(errorText(e), "error"));
  }, 600);

  const mutate = async (f: () => Promise<unknown>) => {
    try {
      await f();
    } catch (e) {
      toast(errorText(e), "error");
    }
    load();
  };

  const add = () => {
    const t = text.trim();
    if (!t) return;
    setText("");
    mutate(() => api.tasks.add(date, t, repo || null));
  };

  const toggle = (task: Task) => {
    setDay((d) => d && { ...d, tasks: d.tasks.map((t) => (t.id === task.id ? { ...t, done: !t.done } : t)) });
    mutate(() => api.tasks.update(date, task.id, { done: !task.done }));
  };

  // Drag to reorder.
  const dragId = useRef<string | null>(null);
  const [dropTarget, setDropTarget] = useState<string | null>(null);
  const onDrop = (targetId: string) => {
    const from = dragId.current;
    dragId.current = null;
    setDropTarget(null);
    if (!day || !from || from === targetId) return;
    const ids = day.tasks.map((t) => t.id).filter((id) => id !== from);
    ids.splice(ids.indexOf(targetId), 0, from);
    setDay({ ...day, tasks: ids.map((id) => day.tasks.find((t) => t.id === id)!) });
    mutate(() => api.tasks.reorder(date, ids));
  };

  const tasks = day?.tasks ?? [];
  const done = tasks.filter((t) => t.done).length;
  const shown = hideDone ? tasks.filter((t) => !t.done) : tasks;
  const repoName = (slug: string) => repos.find((r) => r.slug === slug)?.name ?? slug;

  return (
    <div className="page today">
      <div className="page-main">
        <header className="page-head">
          <div>
            {!isToday && (
              <button className="link-btn" onClick={() => setDate(today)}>
                <ArrowLeft size={14} /> Back to today
              </button>
            )}
            <h1>{isToday ? "Today" : longDate(date)}</h1>
            <div className="muted">{isToday ? longDate(date) : `${shortDay(date)} · past day`}</div>
          </div>
          <div className="progress-wrap" title={`${done} of ${tasks.length} done`}>
            <div className="progress-label">
              {done}/{tasks.length}
            </div>
            <div className="progress">
              <div className="progress-bar" style={{ width: tasks.length ? `${(done / tasks.length) * 100}%` : 0 }} />
            </div>
          </div>
        </header>

        <div className="add-task">
          <input
            autoFocus
            placeholder={isToday ? "Add a task and press Enter" : "Add a task to this day"}
            value={text}
            onChange={(e) => setText(e.target.value)}
            onKeyDown={(e) => e.key === "Enter" && add()}
          />
          {repos.length > 0 && (
            <select value={repo} onChange={(e) => setRepo(e.target.value)} title="Link to a repo">
              <option value="">No repo</option>
              {repos.map((r) => (
                <option key={r.slug} value={r.slug}>
                  {r.name}
                </option>
              ))}
            </select>
          )}
          <button className="btn primary" onClick={add} disabled={!text.trim()}>
            Add
          </button>
        </div>

        <ul className="task-list">
          {shown.map((t) => (
            <TaskRow
              key={t.id}
              task={t}
              repos={repos}
              repoName={repoName}
              dropping={dropTarget === t.id}
              onToggle={() => toggle(t)}
              onSave={(patch) => mutate(() => api.tasks.update(date, t.id, patch))}
              onDelete={() => mutate(() => api.tasks.remove(date, t.id))}
              onDragStart={() => (dragId.current = t.id)}
              onDragOver={() => setDropTarget(t.id)}
              onDrop={() => onDrop(t.id)}
            />
          ))}
        </ul>
        {tasks.length === 0 && day && (
          <div className="empty-inline muted">
            {isToday ? "Nothing on your list yet. Add a task above, or ask the assistant to plan your day." : "No tasks on this day."}
          </div>
        )}
        {done > 0 && (
          <button className="link-btn small" onClick={() => setHideDone(!hideDone)}>
            {hideDone ? `Show ${done} done` : "Hide done"}
          </button>
        )}

        <section className="day-notes">
          <h3>Notes for the day</h3>
          <textarea
            placeholder="Scratch space: links, thoughts, what you got stuck on…"
            value={notes}
            onChange={(e) => {
              notesDirty.current = true;
              setNotes(e.target.value);
              saveNotes(date, e.target.value);
            }}
          />
        </section>
      </div>

      <aside className="page-side">
        <div className="card">
          <h3>
            <Sparkles size={14} /> Assistant
          </h3>
          <div className="quick-actions">
            <button className="btn" onClick={() => ask("Look at my task list for today and the recent activity in my repos. Suggest an order to work in, and point out anything that looks stale or missing. Don't change the file unless I ask.")}>
              Plan my day
            </button>
            <button className="btn" onClick={() => ask("Summarize what I've done today, using my finished tasks, today's notes and the recent commits in my repos. Keep it short enough for a stand-up update.")}>
              Write my stand-up
            </button>
            <button className="btn" onClick={() => ask("Look at my unfinished tasks. Are any too vague to act on? Rewrite those into concrete next steps in today's task file.")}>
              Sharpen my tasks
            </button>
          </div>
        </div>
        <div className="card">
          <h3>
            <History size={14} /> Recent days
          </h3>
          <ul className="history">
            {history.map((h) => (
              <li key={h.date}>
                <button className={`history-item ${h.date === date ? "active" : ""}`} onClick={() => setDate(h.date)}>
                  <span>{h.date === today ? "Today" : shortDay(h.date)}</span>
                  <span className="muted small">
                    {h.done}/{h.total}
                  </span>
                </button>
              </li>
            ))}
            {history.length === 0 && <li className="muted small">Your past days show up here.</li>}
          </ul>
        </div>
      </aside>
    </div>
  );
}

function TaskRow(props: {
  task: Task;
  repos: Repo[];
  repoName: (slug: string) => string;
  dropping: boolean;
  onToggle: () => void;
  onSave: (patch: { text?: string; repo?: string }) => void;
  onDelete: () => void;
  onDragStart: () => void;
  onDragOver: () => void;
  onDrop: () => void;
}) {
  const { task: t } = props;
  const [editing, setEditing] = useState(false);
  const [text, setText] = useState(t.text);
  const [repo, setRepo] = useState(t.repo ?? "");

  const save = () => {
    setEditing(false);
    if (text.trim() && (text.trim() !== t.text || repo !== (t.repo ?? ""))) {
      props.onSave({ text: text.trim(), repo });
    }
  };

  return (
    <li
      className={`task ${t.done ? "done" : ""} ${props.dropping ? "drop" : ""}`}
      draggable={!editing}
      onDragStart={(e) => {
        e.dataTransfer.effectAllowed = "move";
        props.onDragStart();
      }}
      onDragOver={(e) => {
        e.preventDefault();
        props.onDragOver();
      }}
      onDrop={(e) => {
        e.preventDefault();
        props.onDrop();
      }}
    >
      <span className="grip">
        <GripVertical size={14} />
      </span>
      <button className={`check ${t.done ? "on" : ""}`} onClick={props.onToggle} aria-label={t.done ? "Mark not done" : "Mark done"}>
        {t.done && <Check size={12} strokeWidth={3} />}
      </button>
      {editing ? (
        <div className="task-edit">
          <input
            autoFocus
            value={text}
            onChange={(e) => setText(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === "Enter") save();
              if (e.key === "Escape") {
                setText(t.text);
                setRepo(t.repo ?? "");
                setEditing(false);
              }
            }}
          />
          {props.repos.length > 0 && (
            <select value={repo} onChange={(e) => setRepo(e.target.value)}>
              <option value="">No repo</option>
              {props.repos.map((r) => (
                <option key={r.slug} value={r.slug}>
                  {r.name}
                </option>
              ))}
            </select>
          )}
          <button className="btn small" onClick={save}>
            Save
          </button>
        </div>
      ) : (
        <span className="task-text" onDoubleClick={() => {
            setText(t.text);
            setRepo(t.repo ?? "");
            setEditing(true);
          }} title="Double-click to edit">
          {t.text}
        </span>
      )}
      {!editing && t.repo && <span className="chip">{props.repoName(t.repo)}</span>}
      {!editing && t.carriedFrom && (
        <span className="chip carried" title={`First added ${t.carriedFrom}`}>
          from {shortDay(t.carriedFrom)}
        </span>
      )}
      {!editing && (
        <button className="icon-btn row-action" onClick={props.onDelete} aria-label="Delete task" title="Delete">
          <Trash2 size={14} />
        </button>
      )}
    </li>
  );
}
