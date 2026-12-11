import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { open, save } from "@tauri-apps/plugin-dialog";
import {
  Copy,
  Dices,
  Download,
  ExternalLink,
  Eye,
  EyeOff,
  FileKey,
  KeyRound,
  Lock,
  Pencil,
  Plus,
  Search,
  ShieldCheck,
  Star,
  StickyNote,
  Trash2,
  UserRound,
  Ticket,
} from "lucide-react";
import { api, errorText, onVaultLocked, type EntryInput, type EntryKind, type EntrySummary, type VaultStatus } from "../lib/api";
import { modKey, relativeTime } from "../lib/util";
import { Empty, confirmAction, toast } from "../components/ui";

// The recovery key of a vault created in this session, until the user has
// confirmed saving it. Kept outside the component so leaving the Vault page
// mid-setup doesn't lose a key that is shown only once.
let pendingRecoveryKey: string | null = null;

export function VaultView() {
  const [status, setStatus] = useState<VaultStatus | null>(null);
  const [justCreatedKey, setJustCreatedKeyState] = useState<string | null>(pendingRecoveryKey);
  const setJustCreatedKey = (k: string | null) => {
    pendingRecoveryKey = k;
    setJustCreatedKeyState(k);
  };

  const refresh = useCallback(() => {
    api.vault.status().then(setStatus);
  }, []);
  useEffect(() => {
    refresh();
    const off = onVaultLocked(refresh);
    return () => {
      off.then((f) => f());
    };
  }, [refresh]);

  if (!status) return <div className="page" />;
  if (justCreatedKey) {
    return (
      <RecoveryKeyStep
        recoveryKey={justCreatedKey}
        onDone={() => {
          setJustCreatedKey(null);
          refresh();
        }}
      />
    );
  }
  if (!status.exists) return <SetupVault onCreated={setJustCreatedKey} onImported={refresh} />;
  if (!status.unlocked) return <UnlockVault onUnlocked={refresh} />;
  return <VaultBrowser onLocked={refresh} />;
}

// ---- password inputs -------------------------------------------------------

function strength(pw: string): { score: 0 | 1 | 2 | 3; label: string } {
  if (pw.length < 8) return { score: 0, label: "Too short" };
  const classes = [/[a-z]/, /[A-Z]/, /[0-9]/, /[^a-zA-Z0-9]/].filter((r) => r.test(pw)).length;
  const words = pw.trim().split(/\s+/).length;
  if (pw.length >= 16 || (words >= 4 && pw.length >= 14)) return { score: 3, label: "Strong" };
  if (pw.length >= 12 && classes >= 2) return { score: 2, label: "Good" };
  return { score: 1, label: "Weak: try a longer passphrase" };
}

function PasswordField({
  value,
  onChange,
  placeholder,
  autoFocus,
  onEnter,
}: {
  value: string;
  onChange: (v: string) => void;
  placeholder?: string;
  autoFocus?: boolean;
  onEnter?: () => void;
}) {
  const [show, setShow] = useState(false);
  return (
    <div className="pw-field">
      <input
        type={show ? "text" : "password"}
        value={value}
        placeholder={placeholder}
        autoFocus={autoFocus}
        autoComplete="off"
        spellCheck={false}
        onChange={(e) => onChange(e.target.value)}
        onKeyDown={(e) => e.key === "Enter" && onEnter?.()}
      />
      <button type="button" className="icon-btn" onClick={() => setShow(!show)} aria-label={show ? "Hide" : "Show"} tabIndex={-1}>
        {show ? <EyeOff size={15} /> : <Eye size={15} />}
      </button>
    </div>
  );
}

export function NewPasswordFields({
  password,
  confirm,
  onPassword,
  onConfirm,
  onEnter,
  autoFocus,
  label = "Master password",
}: {
  password: string;
  confirm: string;
  onPassword: (v: string) => void;
  onConfirm: (v: string) => void;
  onEnter?: () => void;
  autoFocus?: boolean;
  label?: string;
}) {
  const s = strength(password);
  return (
    <>
      <label className="field">
        <span>{label}</span>
        <PasswordField value={password} onChange={onPassword} autoFocus={autoFocus} placeholder="At least 8 characters" />
        {password && (
          <div className="strength">
            <div className={`strength-bar s${s.score}`} />
            <span className="muted small">{s.label}</span>
          </div>
        )}
      </label>
      <label className="field">
        <span>Confirm password</span>
        <PasswordField value={confirm} onChange={onConfirm} onEnter={onEnter} />
        {confirm && confirm !== password && <span className="error small">The passwords don't match</span>}
      </label>
    </>
  );
}

export const newPasswordOk = (pw: string, confirm: string) => pw.length >= 8 && pw === confirm;

// ---- setup ---------------------------------------------------------------

function SetupVault({ onCreated, onImported }: { onCreated: (key: string) => void; onImported: () => void }) {
  const [pw, setPw] = useState("");
  const [confirm, setConfirm] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const create = async () => {
    if (!newPasswordOk(pw, confirm) || busy) return;
    setBusy(true);
    setError(null);
    try {
      onCreated(await api.vault.create(pw));
    } catch (e) {
      setError(errorText(e));
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className="page center">
      <div className="auth-card">
        <div className="auth-icon">
          <ShieldCheck size={30} />
        </div>
        <h1>Set up your vault</h1>
        <p className="muted">
          Keep tokens, API keys, passwords and secret notes here instead of in plain-text notes. Everything is encrypted on this computer with
          your master password. The assistant can never see the vault.
        </p>
        <NewPasswordFields password={pw} confirm={confirm} onPassword={setPw} onConfirm={setConfirm} onEnter={create} autoFocus />
        {error && <div className="error">{error}</div>}
        <button className="btn primary block" disabled={!newPasswordOk(pw, confirm) || busy} onClick={create}>
          {busy ? "Creating…" : "Create vault"}
        </button>
        <p className="muted small">Next you'll get a recovery key, so a forgotten password never locks you out.</p>
        <ImportBackupButton onImported={onImported} label="I have a vault backup to restore" />
      </div>
    </div>
  );
}

function ImportBackupButton({ onImported, label }: { onImported: () => void; label: string }) {
  const doImport = async () => {
    const path = await open({ title: "Choose a Dev Diary vault backup", filters: [{ name: "Vault", extensions: ["json"] }] });
    if (typeof path !== "string") return;
    try {
      await api.vault.importFrom(path);
      toast("Backup restored. Unlock it with its password or recovery key.");
      onImported();
    } catch (e) {
      toast(errorText(e), "error");
    }
  };
  return (
    <button className="link-btn small" onClick={doImport}>
      <Download size={13} /> {label}
    </button>
  );
}

export function RecoveryKeyDisplay({ recoveryKey }: { recoveryKey: string }) {
  const saveKit = async () => {
    const path = await save({ title: "Save recovery kit", defaultPath: "Dev Diary Recovery Kit.txt" });
    if (!path) return;
    try {
      await api.vault.saveRecoveryKit(path, recoveryKey);
      toast("Recovery kit saved");
    } catch (e) {
      toast(errorText(e), "error");
    }
  };
  return (
    <div className="recovery">
      <div className="recovery-key mono" aria-label="Recovery key">
        {recoveryKey.split("-").map((g, i) => (
          <span key={i}>{g}</span>
        ))}
      </div>
      <div className="row center">
        <button
          className="btn"
          onClick={() => api.copyText(recoveryKey, true).then(() => toast("Copied. Paste it somewhere safe; the clipboard clears in a minute."))}
        >
          <Copy size={14} /> Copy
        </button>
        <button className="btn" onClick={saveKit}>
          <FileKey size={14} /> Save recovery kit…
        </button>
      </div>
    </div>
  );
}

function RecoveryKeyStep({ recoveryKey, onDone }: { recoveryKey: string; onDone: () => void }) {
  const [step, setStep] = useState<"show" | "check">("show");
  const [saved, setSaved] = useState(false);
  const [check, setCheck] = useState("");
  const groups = recoveryKey.split("-");
  const lastGroup = groups[groups.length - 1];
  const ok = check.trim().toUpperCase().replace(/O/g, "0") === lastGroup;

  return (
    <div className="page center">
      <div className="auth-card wide">
        <div className="auth-icon">
          <KeyRound size={30} />
        </div>
        {step === "show" ? (
          <>
            <h1>Save your recovery key</h1>
            <p className="muted">
              If you ever forget your master password, this key lets you back in and set a new one. It's shown <b>only now</b>. Put it in a
              password manager or save the recovery kit somewhere safe.
            </p>
            <RecoveryKeyDisplay recoveryKey={recoveryKey} />
            <label className="check-label">
              <input type="checkbox" checked={saved} onChange={(e) => setSaved(e.target.checked)} />
              I've saved my recovery key somewhere safe
            </label>
            <button className="btn primary block" disabled={!saved} onClick={() => setStep("check")}>
              Continue
            </button>
          </>
        ) : (
          <>
            <h1>Quick check</h1>
            <p className="muted">To make sure you have it, type the last group of your recovery key.</p>
            <div className="recovery-check mono">
              {groups.slice(0, -1).map((_, i) => (
                <span key={i}>••••</span>
              ))}
              <input autoFocus maxLength={4} value={check} onChange={(e) => setCheck(e.target.value)} onKeyDown={(e) => e.key === "Enter" && ok && onDone()} />
            </div>
            <button className="btn primary block" disabled={!ok} onClick={onDone}>
              Open my vault
            </button>
            <button className="link-btn small" onClick={() => setStep("show")}>
              Show the key again
            </button>
          </>
        )}
      </div>
    </div>
  );
}

// ---- unlock & recover -----------------------------------------------------

function UnlockVault({ onUnlocked }: { onUnlocked: () => void }) {
  const [mode, setMode] = useState<"unlock" | "recover">("unlock");
  const [pw, setPw] = useState("");
  const [key, setKey] = useState("");
  const [newPw, setNewPw] = useState("");
  const [confirm, setConfirm] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const unlock = async () => {
    if (!pw || busy) return;
    setBusy(true);
    setError(null);
    try {
      await api.vault.unlock(pw);
      onUnlocked();
    } catch (e) {
      setError(errorText(e));
      setPw("");
    } finally {
      setBusy(false);
    }
  };

  const recover = async () => {
    if (!key.trim() || !newPasswordOk(newPw, confirm) || busy) return;
    setBusy(true);
    setError(null);
    try {
      await api.vault.recover(key, newPw);
      toast("Your password has been reset. Your recovery key still works.");
      onUnlocked();
    } catch (e) {
      setError(errorText(e));
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className="page center">
      <div className="auth-card">
        <div className="auth-icon">
          <Lock size={28} />
        </div>
        {mode === "unlock" ? (
          <>
            <h1>Vault locked</h1>
            <label className="field">
              <span>Master password</span>
              <PasswordField value={pw} onChange={(v) => (setPw(v), setError(null))} autoFocus onEnter={unlock} />
            </label>
            {error && <div className="error">{error}</div>}
            <button className="btn primary block" disabled={!pw || busy} onClick={unlock}>
              {busy ? "Unlocking…" : "Unlock"}
            </button>
            <button
              className="link-btn small"
              onClick={() => {
                setMode("recover");
                setError(null);
              }}
            >
              Forgot your password?
            </button>
          </>
        ) : (
          <>
            <h1>Recover your vault</h1>
            <p className="muted">Enter the recovery key you saved when you set up the vault, then choose a new master password.</p>
            <label className="field">
              <span>Recovery key</span>
              <textarea
                className="mono recovery-input"
                rows={2}
                autoFocus
                spellCheck={false}
                placeholder="XXXX-XXXX-XXXX-XXXX-XXXX-XXXX-XXXX-XXXX"
                value={key}
                onChange={(e) => (setKey(e.target.value), setError(null))}
              />
            </label>
            <NewPasswordFields
              label="New master password"
              password={newPw}
              confirm={confirm}
              onPassword={(v) => (setNewPw(v), setError(null))}
              onConfirm={(v) => (setConfirm(v), setError(null))}
              onEnter={recover}
            />
            {error && <div className="error">{error}</div>}
            <button className="btn primary block" disabled={!key.trim() || !newPasswordOk(newPw, confirm) || busy} onClick={recover}>
              {busy ? "Recovering…" : "Reset password and unlock"}
            </button>
            <button
              className="link-btn small"
              onClick={() => {
                setMode("unlock");
                setError(null);
              }}
            >
              Back to unlock
            </button>
          </>
        )}
        <ImportBackupButton onImported={onUnlocked} label="Restore a different vault from a backup" />
      </div>
    </div>
  );
}

// ---- browsing --------------------------------------------------------------

const KINDS: { kind: EntryKind; label: string; plural: string; secretLabel: string; icon: React.ReactNode }[] = [
  { kind: "login", label: "Login", plural: "Logins", secretLabel: "Password", icon: <UserRound size={15} /> },
  { kind: "token", label: "Token", plural: "Tokens", secretLabel: "Token", icon: <Ticket size={15} /> },
  { kind: "secret", label: "Secret", plural: "Secrets", secretLabel: "Secret", icon: <KeyRound size={15} /> },
  { kind: "note", label: "Secure note", plural: "Notes", secretLabel: "Note", icon: <StickyNote size={15} /> },
];
const kindInfo = (k: EntryKind) => KINDS.find((x) => x.kind === k)!;

type Filter = "all" | "favorites" | EntryKind;

function VaultBrowser({ onLocked }: { onLocked: () => void }) {
  const [entries, setEntries] = useState<EntrySummary[]>([]);
  const [query, setQuery] = useState("");
  const [filter, setFilter] = useState<Filter>("all");
  const [selected, setSelected] = useState<string | null>(null);
  const [editing, setEditing] = useState<EntrySummary | "new" | null>(null);
  const searchRef = useRef<HTMLInputElement>(null);

  const load = useCallback(async () => {
    try {
      const list = await api.vault.list();
      setEntries(list);
      setSelected((s) => s ?? list[0]?.id ?? null);
    } catch (e) {
      if (errorText(e).includes("locked")) onLocked();
      else toast(errorText(e), "error");
    }
  }, [onLocked]);
  useEffect(() => {
    load();
  }, [load]);

  // Using the vault counts as activity for the auto-lock timer.
  useEffect(() => {
    let last = 0;
    const touch = () => {
      if (Date.now() - last > 20_000) {
        last = Date.now();
        api.vault.touch();
      }
    };
    window.addEventListener("mousemove", touch);
    window.addEventListener("keydown", touch);
    return () => {
      window.removeEventListener("mousemove", touch);
      window.removeEventListener("keydown", touch);
    };
  }, []);

  const shown = useMemo(() => {
    const q = query.trim().toLowerCase();
    return entries.filter(
      (e) =>
        (filter === "all" || (filter === "favorites" ? e.favorite : e.kind === filter)) &&
        (!q || [e.title, e.username, e.url, e.tags.join(" ")].some((f) => f.toLowerCase().includes(q))),
    );
  }, [entries, query, filter]);

  const current = entries.find((e) => e.id === selected) ?? null;

  // ⌘/Ctrl+F searches; ⌘/Ctrl+C with nothing selected copies the secret; ⌘/Ctrl+N adds.
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (!(e.metaKey || e.ctrlKey) || editing) return;
      const k = e.key.toLowerCase();
      const inField = (e.target as HTMLElement)?.closest("input, textarea");
      if (k === "f") {
        e.preventDefault();
        searchRef.current?.focus();
      } else if (k === "n") {
        e.preventDefault();
        setEditing("new");
      } else if (k === "c" && !inField && !window.getSelection()?.toString() && current?.hasSecret) {
        e.preventDefault();
        copySecret(current);
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [current, editing]);

  const lock = async () => {
    await api.vault.lock();
    onLocked();
  };

  return (
    <div className="page vault">
      <div className="vault-list">
        <div className="vault-list-head">
          <div className="search">
            <Search size={14} />
            <input ref={searchRef} placeholder="Search vault" value={query} onChange={(e) => setQuery(e.target.value)} />
          </div>
          <button className="icon-btn" onClick={lock} title="Lock vault">
            <Lock size={15} />
          </button>
        </div>
        <div className="filters">
          {(["all", "favorites", ...KINDS.map((k) => k.kind)] as Filter[]).map((f) => (
            <button key={f} className={`filter ${filter === f ? "active" : ""}`} onClick={() => setFilter(f)}>
              {f === "all" ? "All" : f === "favorites" ? "★" : kindInfo(f).plural}
            </button>
          ))}
        </div>
        <ul>
          {shown.map((e) => (
            <li key={e.id}>
              <button
                className={`vault-item ${selected === e.id ? "active" : ""}`}
                onClick={() => setSelected(e.id)}
                onDoubleClick={() => e.hasSecret && copySecret(e)}
                title="Double-click to copy"
              >
                <span className={`kind-icon ${e.kind}`}>{kindInfo(e.kind).icon}</span>
                <span className="min0">
                  <span className="truncate block">
                    {e.title} {e.favorite && <Star size={11} className="star" />}
                  </span>
                  <span className="muted small truncate block">{e.username || e.url || kindInfo(e.kind).label}</span>
                </span>
              </button>
            </li>
          ))}
          {shown.length === 0 && entries.length > 0 && <li className="muted small pad">Nothing matches.</li>}
        </ul>
        <button className="btn primary block" onClick={() => setEditing("new")}>
          <Plus size={14} /> New entry
        </button>
      </div>

      <div className="vault-detail">
        {editing ? (
          <EntryEditor
            entry={editing === "new" ? null : editing}
            defaultKind={filter !== "all" && filter !== "favorites" ? filter : "login"}
            onCancel={() => setEditing(null)}
            onSaved={(e) => {
              setEditing(null);
              setSelected(e.id);
              load();
            }}
          />
        ) : current ? (
          <EntryDetail
            key={current.id}
            entry={current}
            onEdit={() => setEditing(current)}
            onChanged={load}
            onDeleted={() => {
              setSelected(null);
              load();
            }}
          />
        ) : (
          <Empty icon={<ShieldCheck size={36} />} title={entries.length ? "Pick an entry" : "Your vault is empty"}>
            {entries.length === 0 && (
              <>
                <p>Add the tokens, keys and passwords you'd otherwise paste into notes.</p>
                <button className="btn primary" onClick={() => setEditing("new")}>
                  <Plus size={14} /> Add your first entry
                </button>
              </>
            )}
          </Empty>
        )}
      </div>
    </div>
  );
}

async function copySecret(e: EntrySummary) {
  try {
    await api.vault.copy(e.id);
    const s = await api.settings.get();
    toast(`${kindInfo(e.kind).secretLabel} copied${s.clipboardClearSeconds ? `; the clipboard clears in ${s.clipboardClearSeconds}s` : ""}`);
  } catch (err) {
    toast(errorText(err), "error");
  }
}

function Field({ label, children, actions }: { label: string; children: React.ReactNode; actions?: React.ReactNode }) {
  return (
    <div className="entry-field">
      <div className="entry-label">{label}</div>
      <div className="entry-value">
        <div className="min0 grow">{children}</div>
        {actions && <div className="entry-actions">{actions}</div>}
      </div>
    </div>
  );
}

function EntryDetail({
  entry,
  onEdit,
  onChanged,
  onDeleted,
}: {
  entry: EntrySummary;
  onEdit: () => void;
  onChanged: () => void;
  onDeleted: () => void;
}) {
  const [revealed, setRevealed] = useState<string | null>(null);
  const info = kindInfo(entry.kind);

  // Hide a revealed secret again after 30 seconds.
  useEffect(() => {
    if (revealed === null) return;
    const t = setTimeout(() => setRevealed(null), 30_000);
    return () => clearTimeout(t);
  }, [revealed]);

  const toggleReveal = async () => {
    if (revealed !== null) return setRevealed(null);
    try {
      setRevealed(await api.vault.reveal(entry.id));
    } catch (e) {
      toast(errorText(e), "error");
    }
  };

  const toggleFavorite = async () => {
    await api.vault.upsert({ ...entry, secret: undefined, favorite: !entry.favorite });
    onChanged();
  };

  const remove = async () => {
    if (await confirmAction(`Delete “${entry.title}” from the vault? This can't be undone.`)) {
      await api.vault.remove(entry.id);
      toast("Deleted");
      onDeleted();
    }
  };

  return (
    <div className="entry">
      <div className="entry-head">
        <span className={`kind-icon big ${entry.kind}`}>{info.icon}</span>
        <div className="min0 grow">
          <h2 className="truncate">{entry.title}</h2>
          <div className="muted small">
            {info.label} · updated {relativeTime(entry.updatedAt)}
          </div>
        </div>
        <button className={`icon-btn ${entry.favorite ? "starred" : ""}`} onClick={toggleFavorite} title={entry.favorite ? "Unfavorite" : "Favorite"}>
          <Star size={16} />
        </button>
        <button className="icon-btn" onClick={onEdit} title="Edit">
          <Pencil size={15} />
        </button>
        <button className="icon-btn" onClick={remove} title="Delete">
          <Trash2 size={15} />
        </button>
      </div>

      {entry.username && (
        <Field
          label={entry.kind === "login" ? "Username" : "Account / ID"}
          actions={
            <button className="icon-btn" onClick={() => api.copyText(entry.username).then(() => toast("Copied"))} title="Copy">
              <Copy size={14} />
            </button>
          }
        >
          <span className="mono selectable">{entry.username}</span>
        </Field>
      )}

      {entry.hasSecret && (
        <Field
          label={info.secretLabel}
          actions={
            <>
              <button className="icon-btn" onClick={toggleReveal} title={revealed !== null ? "Hide" : "Reveal"}>
                {revealed !== null ? <EyeOff size={14} /> : <Eye size={14} />}
              </button>
              <button className="icon-btn" onClick={() => copySecret(entry)} title="Copy">
                <Copy size={14} />
              </button>
            </>
          }
        >
          {revealed !== null ? (
            <pre className={`secret-value selectable ${entry.kind === "note" ? "" : "mono"}`}>{revealed}</pre>
          ) : (
            <span className="mono masked" onClick={toggleReveal}>
              ••••••••••••
            </span>
          )}
        </Field>
      )}

      {entry.url && (
        <Field
          label="Website"
          actions={
            /^https?:\/\//i.test(entry.url) && (
              <button className="icon-btn" onClick={() => api.openUrl(entry.url)} title="Open">
                <ExternalLink size={14} />
              </button>
            )
          }
        >
          <span className="selectable truncate block">{entry.url}</span>
        </Field>
      )}

      {entry.tags.length > 0 && (
        <Field label="Tags">
          <div className="row wrap">
            {entry.tags.map((t) => (
              <span key={t} className="chip">
                {t}
              </span>
            ))}
          </div>
        </Field>
      )}

      {entry.notes && (
        <Field label="Notes">
          <div className="entry-notes selectable">{entry.notes}</div>
        </Field>
      )}

      <div className="muted small hint">
        Tip: double-click an entry in the list, or press {modKey}+C here, to copy its {info.secretLabel.toLowerCase()}.
      </div>
    </div>
  );
}

function EntryEditor({
  entry,
  defaultKind,
  onCancel,
  onSaved,
}: {
  entry: EntrySummary | null;
  defaultKind: EntryKind;
  onCancel: () => void;
  onSaved: (e: EntrySummary) => void;
}) {
  const [kind, setKind] = useState<EntryKind>(entry?.kind ?? defaultKind);
  const [title, setTitle] = useState(entry?.title ?? "");
  const [username, setUsername] = useState(entry?.username ?? "");
  const [secret, setSecret] = useState<string>("");
  const [secretTouched, setSecretTouched] = useState(false);
  const [showSecret, setShowSecret] = useState(!entry);
  const [url, setUrl] = useState(entry?.url ?? "");
  const [tags, setTags] = useState(entry?.tags.join(", ") ?? "");
  const [notes, setNotes] = useState(entry?.notes ?? "");
  const [busy, setBusy] = useState(false);
  const info = kindInfo(kind);

  // Editing: load the current secret so it can be changed in place.
  useEffect(() => {
    if (entry?.hasSecret) api.vault.reveal(entry.id).then(setSecret);
  }, [entry]);

  const generate = async () => {
    setSecret(await api.vault.generatePassword(kind === "login" ? 20 : 32, kind === "login"));
    setSecretTouched(true);
    setShowSecret(true);
  };

  const submit = async () => {
    if (!title.trim() || busy) return;
    setBusy(true);
    const input: EntryInput = {
      id: entry?.id,
      kind,
      title,
      username,
      secret: !entry || secretTouched ? secret : undefined,
      url,
      notes,
      tags: tags.split(",").map((t) => t.trim()).filter(Boolean),
      favorite: entry?.favorite ?? false,
    };
    try {
      onSaved(await api.vault.upsert(input));
      toast(entry ? "Saved" : "Added to vault");
    } catch (e) {
      toast(errorText(e), "error");
    } finally {
      setBusy(false);
    }
  };

  return (
    <form
      className="entry editor"
      onSubmit={(e) => {
        e.preventDefault();
        submit();
      }}
      onKeyDown={(e) => {
        if (e.key === "Escape") onCancel();
        if (e.key === "Enter" && (e.metaKey || e.ctrlKey)) submit();
      }}
    >
      <h2>{entry ? `Edit ${entry.title}` : "New entry"}</h2>
      <div className="segmented kinds">
        {KINDS.map((k) => (
          <button type="button" key={k.kind} className={kind === k.kind ? "active" : ""} onClick={() => setKind(k.kind)}>
            {k.icon} {k.label}
          </button>
        ))}
      </div>
      <label className="field">
        <span>Title</span>
        <input
          autoFocus
          value={title}
          onChange={(e) => setTitle(e.target.value)}
          placeholder={kind === "token" ? "GitHub PAT (repo scope)" : kind === "login" ? "AWS console" : kind === "secret" ? "Stripe live secret key" : "Staging DB notes"}
        />
      </label>
      {kind !== "note" && (
        <label className="field">
          <span>{kind === "login" ? "Username or email" : "Account / key ID (optional)"}</span>
          <input value={username} onChange={(e) => setUsername(e.target.value)} spellCheck={false} />
        </label>
      )}
      <label className="field">
        <span>{info.secretLabel}</span>
        {kind === "note" ? (
          <textarea
            rows={8}
            value={secret}
            onChange={(e) => {
              setSecret(e.target.value);
              setSecretTouched(true);
            }}
            placeholder="Anything sensitive: connection strings, recovery codes, setup steps…"
          />
        ) : (
          <div className="pw-field">
            <input
              type={showSecret ? "text" : "password"}
              className="mono"
              value={secret}
              spellCheck={false}
              autoComplete="off"
              onChange={(e) => {
                setSecret(e.target.value);
                setSecretTouched(true);
              }}
              placeholder={kind === "token" ? "Paste the token" : ""}
            />
            <button type="button" className="icon-btn" onClick={() => setShowSecret(!showSecret)} tabIndex={-1} aria-label="Show">
              {showSecret ? <EyeOff size={15} /> : <Eye size={15} />}
            </button>
            {kind !== "token" && (
              <button type="button" className="icon-btn" onClick={generate} title="Generate">
                <Dices size={15} />
              </button>
            )}
          </div>
        )}
      </label>
      {kind !== "note" && (
        <label className="field">
          <span>Website (optional)</span>
          <input value={url} onChange={(e) => setUrl(e.target.value)} placeholder="https://" spellCheck={false} />
        </label>
      )}
      <label className="field">
        <span>Tags (comma-separated)</span>
        <input value={tags} onChange={(e) => setTags(e.target.value)} placeholder="work, prod" />
      </label>
      {kind !== "note" && (
        <label className="field">
          <span>Notes</span>
          <textarea rows={3} value={notes} onChange={(e) => setNotes(e.target.value)} placeholder="Scopes, expiry date, where it's used…" />
        </label>
      )}
      <div className="row end">
        <button type="button" className="btn" onClick={onCancel}>
          Cancel
        </button>
        <button type="submit" className="btn primary" disabled={!title.trim() || busy}>
          {entry ? "Save" : "Add to vault"}
        </button>
      </div>
    </form>
  );
}
