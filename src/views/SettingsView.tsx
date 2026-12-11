import { useEffect, useState } from "react";
import { open, save } from "@tauri-apps/plugin-dialog";
import { Bot, FolderOpen, KeyRound, Palette, Plug, Plus, Trash2, HardDrive } from "lucide-react";
import { api, errorText, type AgentInfo, type AgentProfile, type AppInfo, type Settings } from "../lib/api";
import { connect, getAgent } from "../lib/agentStore";
import { Modal, confirmAction, toast } from "../components/ui";
import { NewPasswordFields, RecoveryKeyDisplay, newPasswordOk } from "./VaultView";

export function SettingsView({ onTheme }: { onTheme: (t: Settings["theme"]) => void }) {
  const [settings, setSettings] = useState<Settings | null>(null);
  const [info, setInfo] = useState<AppInfo | null>(null);

  useEffect(() => {
    api.settings.get().then(setSettings);
    api.appInfo().then(setInfo);
  }, []);

  if (!settings) return <div className="page" />;

  const update = async (patch: Partial<Settings>) => {
    const next = { ...settings, ...patch };
    setSettings(next);
    try {
      await api.settings.set(next);
    } catch (e) {
      toast(errorText(e), "error");
    }
  };

  return (
    <div className="page">
      <div className="page-main settings">
        <header className="page-head">
          <h1>Settings</h1>
        </header>

        <AgentSettings settings={settings} update={update} />

        <section className="settings-section">
          <h2>
            <KeyRound size={16} /> Vault
          </h2>
          <div className="setting-row">
            <div>
              <div>Lock automatically</div>
              <div className="muted small">After this long without using the vault.</div>
            </div>
            <select value={settings.autoLockMinutes} onChange={(e) => update({ autoLockMinutes: Number(e.target.value) })}>
              {[1, 5, 15, 30, 60, 240].map((m) => (
                <option key={m} value={m}>
                  {m < 60 ? `${m} min` : `${m / 60} h`}
                </option>
              ))}
              <option value={0}>Only when I lock it or quit</option>
            </select>
          </div>
          <div className="setting-row">
            <div>
              <div>Clear copied secrets</div>
              <div className="muted small">Removes a copied password or token from the clipboard, unless you've copied something else since.</div>
            </div>
            <select value={settings.clipboardClearSeconds} onChange={(e) => update({ clipboardClearSeconds: Number(e.target.value) })}>
              {[15, 30, 60, 120].map((s) => (
                <option key={s} value={s}>
                  after {s} s
                </option>
              ))}
              <option value={0}>Never</option>
            </select>
          </div>
          <VaultSecurity vaultFile={info?.vaultFile} />
        </section>

        <section className="settings-section">
          <h2>
            <Palette size={16} /> Appearance
          </h2>
          <div className="setting-row">
            <div>Theme</div>
            <select
              value={settings.theme}
              onChange={(e) => {
                const theme = e.target.value as Settings["theme"];
                update({ theme });
                onTheme(theme);
              }}
            >
              <option value="system">Match system</option>
              <option value="light">Light</option>
              <option value="dark">Dark</option>
            </select>
          </div>
        </section>

        {info && (
          <section className="settings-section">
            <h2>
              <HardDrive size={16} /> Storage
            </h2>
            <div className="setting-row">
              <div className="min0">
                <div>Workspace</div>
                <div className="muted small">Tasks, repo notes and layouts as Markdown. Open it in Obsidian or any editor if you like.</div>
                <div className="mono small truncate">{info.workspaceDir}</div>
              </div>
              <button className="btn" onClick={() => api.openPath(info.workspaceDir)}>
                <FolderOpen size={14} /> Open
              </button>
            </div>
            <div className="setting-row">
              <div className="min0">
                <div>App data</div>
                <div className="muted small">Settings, chat history and the encrypted vault.</div>
                <div className="mono small truncate">{info.dataDir}</div>
              </div>
              <button className="btn" onClick={() => api.openPath(info.dataDir)}>
                <FolderOpen size={14} /> Open
              </button>
            </div>
            <div className="muted small">Dev Diary {info.version}</div>
          </section>
        )}
      </div>
    </div>
  );
}

// ---- agents ----------------------------------------------------------------

function AgentSettings({ settings, update }: { settings: Settings; update: (p: Partial<Settings>) => Promise<void> }) {
  const [selected, setSelected] = useState(settings.defaultAgent ?? settings.agents[0]?.id ?? null);
  const [testing, setTesting] = useState(false);
  const [result, setResult] = useState<{ ok: boolean; text: string; info?: AgentInfo } | null>(null);
  const profile = settings.agents.find((a) => a.id === selected) ?? null;

  const setProfile = (patch: Partial<AgentProfile>) => {
    if (!profile) return;
    setResult(null);
    update({ agents: settings.agents.map((a) => (a.id === profile.id ? { ...a, ...patch } : a)) });
  };

  const add = () => {
    const p: AgentProfile = { id: crypto.randomUUID(), name: "New agent", command: "", args: [], env: [] };
    update({ agents: [...settings.agents, p], defaultAgent: settings.defaultAgent ?? p.id });
    setSelected(p.id);
  };

  const remove = async () => {
    if (!profile || !(await confirmAction(`Remove the agent “${profile.name}”?`, "Remove agent", "Remove"))) return;
    const agents = settings.agents.filter((a) => a.id !== profile.id);
    update({ agents, defaultAgent: settings.defaultAgent === profile.id ? (agents[0]?.id ?? null) : settings.defaultAgent });
    setSelected(agents[0]?.id ?? null);
  };

  const test = async () => {
    if (!profile) return;
    if (getAgent().busy) return toast("Wait for the assistant to finish first.", "error");
    setTesting(true);
    setResult(null);
    const ok = await connect(profile.id);
    const s = getAgent();
    setResult(
      ok && s.info
        ? { ok: true, text: `Connected to ${s.info.name}${s.info.version ? ` ${s.info.version}` : ""} (ACP v${s.info.protocolVersion}).`, info: s.info }
        : { ok: false, text: s.error ?? "Couldn't connect." },
    );
    setTesting(false);
  };

  return (
    <section className="settings-section">
      <h2>
        <Bot size={16} /> Assistant
      </h2>
      <p className="muted small">
        The assistant is any agent that speaks the Agent Client Protocol (ACP) over stdin/stdout. Dev Diary starts the command below and gives
        the agent its workspace (tasks, notes, layouts) and read-only access to your tracked repos. It never gets the vault. For a zip-ties agent,
        use the command that bridges ACP to it.
      </p>
      <div className="agent-settings">
        <ul className="agent-list">
          {settings.agents.map((a) => (
            <li key={a.id}>
              <button className={`note-item ${selected === a.id ? "active" : ""}`} onClick={() => (setSelected(a.id), setResult(null))}>
                <span className="truncate">{a.name}</span>
                {settings.defaultAgent === a.id && <span className="chip">default</span>}
              </button>
            </li>
          ))}
          <li>
            <button className="link-btn small" onClick={add}>
              <Plus size={13} /> Add agent
            </button>
          </li>
        </ul>
        {profile && (
          <div className="agent-form">
            <label className="field">
              <span>Name</span>
              <input value={profile.name} onChange={(e) => setProfile({ name: e.target.value })} />
            </label>
            <label className="field">
              <span>Command</span>
              <input
                className="mono"
                value={profile.command}
                spellCheck={false}
                placeholder="claude-agent-acp"
                onChange={(e) => setProfile({ command: e.target.value })}
              />
              <span className="muted small">A program on your PATH, or its full path.</span>
            </label>
            <label className="field">
              <span>Arguments (one per line)</span>
              <textarea
                className="mono"
                rows={3}
                spellCheck={false}
                value={profile.args.join("\n")}
                onChange={(e) => setProfile({ args: e.target.value.split("\n") })}
                onBlur={() => setProfile({ args: profile.args.map((a) => a.trim()).filter(Boolean) })}
              />
            </label>
            <div className="field">
              <span>Environment variables</span>
              {profile.env.map((v, i) => (
                <div className="env-row" key={i}>
                  <input
                    className="mono"
                    placeholder="NAME"
                    value={v.name}
                    spellCheck={false}
                    onChange={(e) => setProfile({ env: profile.env.map((x, n) => (n === i ? { ...x, name: e.target.value } : x)) })}
                  />
                  <input
                    className="mono"
                    placeholder="value"
                    type={/key|token|secret|password/i.test(v.name) ? "password" : "text"}
                    value={v.value}
                    spellCheck={false}
                    onChange={(e) => setProfile({ env: profile.env.map((x, n) => (n === i ? { ...x, value: e.target.value } : x)) })}
                  />
                  <button className="icon-btn" onClick={() => setProfile({ env: profile.env.filter((_, n) => n !== i) })} aria-label="Remove">
                    <Trash2 size={14} />
                  </button>
                </div>
              ))}
              <button className="link-btn small" onClick={() => setProfile({ env: [...profile.env, { name: "", value: "" }] })}>
                <Plus size={13} /> Add variable
              </button>
            </div>
            <div className="row">
              <button className="btn primary" onClick={test} disabled={testing || !profile.command.trim()}>
                <Plug size={14} /> {testing ? "Connecting…" : "Connect"}
              </button>
              {settings.defaultAgent !== profile.id && (
                <button className="btn" onClick={() => update({ defaultAgent: profile.id })}>
                  Make default
                </button>
              )}
              <span className="spacer" />
              <button className="icon-btn" onClick={remove} title="Remove agent">
                <Trash2 size={15} />
              </button>
            </div>
            {result && (
              <div className={`banner ${result.ok ? "ok" : "bad"}`}>
                {result.text}
                {result.info && result.info.authMethods.length > 0 && (
                  <div className="small">This agent may ask you to sign in ({result.info.authMethods.map((m) => m.name).join(", ")}).</div>
                )}
              </div>
            )}
          </div>
        )}
      </div>
    </section>
  );
}

// ---- vault security ----------------------------------------------------------

function VaultSecurity({ vaultFile }: { vaultFile?: string }) {
  const [dialog, setDialog] = useState<"password" | "recovery" | null>(null);

  const backup = async () => {
    const stamp = new Date().toISOString().slice(0, 10);
    const path = await save({ title: "Back up vault", defaultPath: `dev-diary-vault-${stamp}.json` });
    if (!path) return;
    try {
      await api.vault.exportTo(path);
      toast("Backup saved. It's encrypted: you'll need your password or recovery key to open it.");
    } catch (e) {
      toast(errorText(e), "error");
    }
  };

  const restore = async () => {
    const path = await open({ title: "Choose a vault backup", filters: [{ name: "Vault", extensions: ["json"] }] });
    if (typeof path !== "string") return;
    if (!(await confirmAction("Replace your current vault with this backup? Your current vault file is kept next to it, renamed.", "Restore backup", "Restore"))) return;
    try {
      await api.vault.importFrom(path);
      toast("Restored. Unlock the vault with the backup's password or recovery key.");
    } catch (e) {
      toast(errorText(e), "error");
    }
  };

  return (
    <>
      <div className="setting-row">
        <div>
          <div>Master password and recovery key</div>
          <div className="muted small">The vault must be unlocked to change these.</div>
        </div>
        <div className="row">
          <button className="btn" onClick={() => setDialog("password")}>
            Change password
          </button>
          <button className="btn" onClick={() => setDialog("recovery")}>
            New recovery key
          </button>
        </div>
      </div>
      <div className="setting-row">
        <div className="min0">
          <div>Backups</div>
          <div className="muted small">A backup is a copy of the encrypted vault file. Restore it on any computer with your password or recovery key.</div>
          {vaultFile && <div className="mono small truncate">{vaultFile}</div>}
        </div>
        <div className="row">
          <button className="btn" onClick={backup}>
            Back up…
          </button>
          <button className="btn" onClick={restore}>
            Restore…
          </button>
        </div>
      </div>
      {dialog === "password" && <ChangePassword onClose={() => setDialog(null)} />}
      {dialog === "recovery" && <NewRecoveryKey onClose={() => setDialog(null)} />}
    </>
  );
}

function ChangePassword({ onClose }: { onClose: () => void }) {
  const [current, setCurrent] = useState("");
  const [pw, setPw] = useState("");
  const [confirm, setConfirm] = useState("");
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const submit = async () => {
    if (!current || !newPasswordOk(pw, confirm) || busy) return;
    setBusy(true);
    try {
      await api.vault.changePassword(current, pw);
      toast("Password changed");
      onClose();
    } catch (e) {
      setError(errorText(e));
    } finally {
      setBusy(false);
    }
  };
  return (
    <Modal title="Change master password" onClose={onClose}>
      <label className="field">
        <span>Current password</span>
        <input type="password" autoFocus value={current} onChange={(e) => setCurrent(e.target.value)} />
      </label>
      <NewPasswordFields password={pw} confirm={confirm} onPassword={setPw} onConfirm={setConfirm} onEnter={submit} />
      {error && <div className="error">{error}</div>}
      <p className="muted small">Your recovery key keeps working.</p>
      <div className="row end">
        <button className="btn" onClick={onClose}>
          Cancel
        </button>
        <button className="btn primary" disabled={!current || !newPasswordOk(pw, confirm) || busy} onClick={submit}>
          {busy ? "Changing…" : "Change password"}
        </button>
      </div>
    </Modal>
  );
}

function NewRecoveryKey({ onClose }: { onClose: () => void }) {
  const [pw, setPw] = useState("");
  const [key, setKey] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const submit = async () => {
    if (!pw || busy) return;
    setBusy(true);
    try {
      setKey(await api.vault.newRecoveryKey(pw));
    } catch (e) {
      setError(errorText(e));
    } finally {
      setBusy(false);
    }
  };
  return (
    <Modal title="New recovery key" onClose={onClose} wide={!!key}>
      {key ? (
        <>
          <p>This is your new recovery key. The old one no longer works. Save it now: it won't be shown again.</p>
          <RecoveryKeyDisplay recoveryKey={key} />
          <div className="row end">
            <button className="btn primary" onClick={onClose}>
              I've saved it
            </button>
          </div>
        </>
      ) : (
        <>
          <p className="muted">Get a new key if you've lost the old one or think someone else has seen it. The old key stops working.</p>
          <label className="field">
            <span>Master password</span>
            <input type="password" autoFocus value={pw} onChange={(e) => setPw(e.target.value)} onKeyDown={(e) => e.key === "Enter" && submit()} />
          </label>
          {error && <div className="error">{error}</div>}
          <div className="row end">
            <button className="btn" onClick={onClose}>
              Cancel
            </button>
            <button className="btn primary" disabled={!pw || busy} onClick={submit}>
              Create new key
            </button>
          </div>
        </>
      )}
    </Modal>
  );
}
