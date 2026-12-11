// Typed wrappers around the Rust commands (src-tauri/src/lib.rs).
import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";

// ---- types ---------------------------------------------------------------

export type EntryKind = "login" | "token" | "secret" | "note";

export interface EntrySummary {
  id: string;
  kind: EntryKind;
  title: string;
  username: string;
  url: string;
  notes: string;
  tags: string[];
  favorite: boolean;
  hasSecret: boolean;
  createdAt: string;
  updatedAt: string;
}

export interface EntryInput {
  id?: string;
  kind: EntryKind;
  title: string;
  username: string;
  /** Omit to keep the stored secret when editing. */
  secret?: string;
  url: string;
  notes: string;
  tags: string[];
  favorite: boolean;
}

export interface VaultStatus {
  exists: boolean;
  unlocked: boolean;
  entryCount: number | null;
}

export interface Task {
  id: string;
  text: string;
  done: boolean;
  repo: string | null;
  carriedFrom: string | null;
}

export interface Day {
  date: string;
  tasks: Task[];
  notes: string;
}

export interface DaySummary {
  date: string;
  total: number;
  done: number;
}

export interface Repo {
  slug: string;
  name: string;
  path: string;
  addedAt: string;
  exists: boolean;
  isGit: boolean;
  branch: string | null;
  remote: string | null;
  noteCount: number;
  hasLayout: boolean;
}

export interface NoteMeta {
  file: string;
  title: string;
  modified: string;
  size: number;
}

export interface Note {
  file: string;
  content: string;
  modified: string;
}

export interface EnvVar {
  name: string;
  value: string;
}

export interface AgentProfile {
  id: string;
  name: string;
  /** "command": a local program over stdin/stdout. "remote": a WebSocket URL plus a token kept in the keychain. */
  kind: "command" | "remote";
  command: string;
  args: string[];
  env: EnvVar[];
  url: string;
}

export interface Settings {
  autoLockMinutes: number;
  clipboardClearSeconds: number;
  theme: "system" | "light" | "dark";
  agents: AgentProfile[];
  defaultAgent: string | null;
}

export interface AppInfo {
  version: string;
  dataDir: string;
  workspaceDir: string;
  vaultFile: string;
}

export interface AuthMethod {
  id: string;
  name: string;
  description?: string | null;
}

export interface AgentInfo {
  connectionId: number;
  name: string;
  version: string | null;
  protocolVersion: number;
  loadSession: boolean;
  embeddedContext: boolean;
  image: boolean;
  authMethods: AuthMethod[];
  /** Reached over a WebSocket: one session per connection. */
  remote: boolean;
}

export interface ChatSummary {
  id: string;
  title: string;
  profileId: string | null;
  sessionId: string | null;
  updatedAt: string;
}

export interface Chat<Item = unknown> extends ChatSummary {
  createdAt: string;
  items: Item[];
}

export type AgentEvent =
  | { type: "update"; sessionId: string; update: SessionUpdate }
  | { type: "permission"; requestId: number; sessionId: string; toolCall: ToolCallInfo; options: PermissionOption[] }
  | { type: "permissionCancelled"; requestId: number }
  | { type: "fileAccess"; path: string; write: boolean; error: string | null }
  | { type: "log"; line: string }
  | { type: "exited"; connectionId: number; code: number | null; reason: string | null };

// The parts of ACP's session/update we render. Anything else is ignored.
export type ContentBlock = { type: "text"; text: string } | { type: string; [k: string]: unknown };

export interface ToolCallInfo {
  toolCallId: string;
  title?: string;
  kind?: string;
  status?: "pending" | "in_progress" | "completed" | "failed";
  content?: unknown[];
  locations?: { path: string; line?: number }[];
  rawInput?: unknown;
}

export interface PermissionOption {
  optionId: string;
  name: string;
  kind: "allow_once" | "allow_always" | "reject_once" | "reject_always";
}

export type SessionUpdate =
  | { sessionUpdate: "agent_message_chunk"; content: ContentBlock }
  | { sessionUpdate: "user_message_chunk"; content: ContentBlock }
  | { sessionUpdate: "agent_thought_chunk"; content: ContentBlock }
  | ({ sessionUpdate: "tool_call" } & ToolCallInfo)
  | ({ sessionUpdate: "tool_call_update" } & ToolCallInfo)
  | { sessionUpdate: "plan"; entries: { content: string; status: string; priority?: string }[] }
  | { sessionUpdate: "available_commands_update"; availableCommands: { name: string; description: string }[] }
  | { sessionUpdate: "current_mode_update"; currentModeId: string }
  | { sessionUpdate: string; [k: string]: unknown };

export interface SessionModes {
  currentModeId: string;
  availableModes: { id: string; name: string; description?: string }[];
}

export interface NewSessionResult {
  sessionId: string;
  modes?: SessionModes | null;
}

// ---- commands ------------------------------------------------------------

export const api = {
  vault: {
    status: () => invoke<VaultStatus>("vault_status"),
    create: (password: string) => invoke<string>("vault_create", { password }),
    unlock: (password: string) => invoke<void>("vault_unlock", { password }),
    recover: (recoveryKey: string, newPassword: string) =>
      invoke<void>("vault_recover", { recoveryKey, newPassword }),
    lock: () => invoke<void>("vault_lock"),
    touch: () => invoke<void>("vault_touch"),
    list: () => invoke<EntrySummary[]>("vault_list"),
    reveal: (id: string) => invoke<string>("vault_reveal", { id }),
    copy: (id: string) => invoke<void>("vault_copy", { id }),
    upsert: (entry: EntryInput) => invoke<EntrySummary>("vault_upsert", { entry }),
    remove: (id: string) => invoke<void>("vault_delete", { id }),
    changePassword: (current: string, newPassword: string) =>
      invoke<void>("vault_change_password", { current, newPassword }),
    newRecoveryKey: (password: string) => invoke<string>("vault_new_recovery_key", { password }),
    exportTo: (path: string) => invoke<void>("vault_export", { path }),
    importFrom: (path: string) => invoke<void>("vault_import", { path }),
    saveRecoveryKit: (path: string, recoveryKey: string) =>
      invoke<void>("save_recovery_kit", { path, recoveryKey }),
    generatePassword: (length: number, symbols: boolean) =>
      invoke<string>("generate_password", { length, symbols }),
  },
  copyText: (text: string, sensitive = false) => invoke<void>("copy_text", { text, sensitive }),
  tasks: {
    day: (date: string) => invoke<Day>("tasks_day", { date }),
    rollOver: (today: string) => invoke<number>("tasks_roll_over", { today }),
    add: (date: string, text: string, repo?: string | null) => invoke<Task>("tasks_add", { date, text, repo }),
    update: (date: string, id: string, patch: { text?: string; done?: boolean; repo?: string }) =>
      invoke<Task>("tasks_update", { date, id, patch }),
    remove: (date: string, id: string) => invoke<void>("tasks_delete", { date, id }),
    reorder: (date: string, ids: string[]) => invoke<void>("tasks_reorder", { date, ids }),
    setNotes: (date: string, notes: string) => invoke<void>("tasks_set_notes", { date, notes }),
    history: (limit: number) => invoke<DaySummary[]>("tasks_history", { limit }),
  },
  repos: {
    list: () => invoke<Repo[]>("repos_list"),
    add: (path: string) => invoke<Repo>("repos_add", { path }),
    remove: (slug: string) => invoke<void>("repos_remove", { slug }),
    rename: (slug: string, name: string) => invoke<void>("repos_rename", { slug, name }),
    refresh: (slug: string) => invoke<Repo>("repos_refresh", { slug }),
    activity: (slug: string) => invoke<string>("repos_activity", { slug }),
  },
  notes: {
    list: (slug: string) => invoke<NoteMeta[]>("notes_list", { slug }),
    read: (slug: string, file: string) => invoke<Note>("note_read", { slug, file }),
    create: (slug: string, title: string) => invoke<string>("note_create", { slug, title }),
    save: (slug: string, file: string, content: string) => invoke<void>("note_save", { slug, file, content }),
    remove: (slug: string, file: string) => invoke<void>("note_delete", { slug, file }),
  },
  layout: {
    get: (slug: string) => invoke<Note | null>("layout_get", { slug }),
    save: (slug: string, content: string) => invoke<void>("layout_save", { slug, content }),
  },
  openPath: (path: string) => invoke<void>("open_path", { path }),
  openUrl: (url: string) => invoke<void>("open_url", { url }),
  appInfo: () => invoke<AppInfo>("app_info"),
  settings: {
    get: () => invoke<Settings>("settings_get"),
    set: (settings: Settings) => invoke<void>("settings_set", { settings }),
  },
  agent: {
    connect: (profileId: string) => invoke<AgentInfo>("agent_connect", { profileId }),
    disconnect: () => invoke<void>("agent_disconnect"),
    info: () => invoke<AgentInfo | null>("agent_info"),
    hasToken: (profileId: string) => invoke<boolean>("agent_token_status", { profileId }),
    setToken: (profileId: string, token: string) => invoke<void>("agent_token_set", { profileId, token }),
    newSession: () => invoke<NewSessionResult>("agent_new_session"),
    loadSession: (sessionId: string) => invoke<{ modes?: SessionModes | null }>("agent_load_session", { sessionId }),
    authenticate: (methodId: string) => invoke<void>("agent_authenticate", { methodId }),
    prompt: (sessionId: string, text: string, context: { includeGuide: boolean; repo?: string | null }) =>
      invoke<string>("agent_prompt", { sessionId, text, context }),
    cancel: (sessionId: string) => invoke<void>("agent_cancel", { sessionId }),
    answerPermission: (requestId: number, optionId: string | null) =>
      invoke<void>("agent_permission", { requestId, optionId }),
    setMode: (sessionId: string, modeId: string) => invoke<void>("agent_set_mode", { sessionId, modeId }),
  },
  chats: {
    list: () => invoke<ChatSummary[]>("chats_list"),
    get: <Item>(id: string) => invoke<Chat<Item>>("chat_get", { id }),
    save: <Item>(chat: Chat<Item>) => invoke<void>("chat_save", { chat }),
    remove: (id: string) => invoke<void>("chat_delete", { id }),
  },
};

export function onAgentEvent(cb: (e: AgentEvent) => void): Promise<UnlistenFn> {
  return listen<AgentEvent>("agent-event", (e) => cb(e.payload));
}

export function onWorkspaceChanged(cb: (paths: string[]) => void): Promise<UnlistenFn> {
  return listen<string[]>("workspace-changed", (e) => cb(e.payload));
}

export function onVaultLocked(cb: () => void): Promise<UnlistenFn> {
  return listen("vault-locked", () => cb());
}

/** Errors from commands arrive as plain strings. */
export function errorText(e: unknown): string {
  if (typeof e === "string") return e;
  if (e instanceof Error) return e.message;
  return String(e);
}
