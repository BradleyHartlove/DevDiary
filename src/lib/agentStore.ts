// The agent connection and the current chat, shared by the chat dock and the
// "ask the agent" buttons around the app.
import { useSyncExternalStore } from "react";
import {
  api,
  errorText,
  onAgentEvent,
  type AgentEvent,
  type AgentInfo,
  type SessionModes,
} from "./api";
import { applyUpdate, chatTitle, newId, type Item } from "./transcript";

export type Status = "disconnected" | "connecting" | "ready" | "error";

export interface AgentState {
  status: Status;
  error: string | null;
  info: AgentInfo | null;
  profileId: string | null;
  open: boolean;
  chatId: string;
  chatCreatedAt: string;
  items: Item[];
  /** The agent's session for this chat (may be from an earlier run). */
  sessionId: string | null;
  /** Whether `sessionId` is live on the current connection. */
  sessionLive: boolean;
  /** Whether the current connection has had a session. A remote agent allows one per connection. */
  connectionUsed: boolean;
  guideSent: boolean;
  busy: boolean;
  needsAuth: boolean;
  modes: SessionModes | null;
  commands: { name: string; description: string }[];
  log: string[];
  focusRepo: string | null;
  draft: string;
}

const fresh = (): Pick<AgentState, "chatId" | "chatCreatedAt" | "items" | "sessionId" | "sessionLive" | "guideSent" | "modes" | "commands"> => ({
  chatId: crypto.randomUUID(),
  chatCreatedAt: new Date().toISOString(),
  items: [],
  sessionId: null,
  sessionLive: false,
  guideSent: false,
  modes: null,
  commands: [],
});

let state: AgentState = {
  status: "disconnected",
  error: null,
  info: null,
  profileId: null,
  open: false,
  busy: false,
  needsAuth: false,
  connectionUsed: false,
  log: [],
  focusRepo: null,
  draft: "",
  ...fresh(),
};

const listeners = new Set<() => void>();
function set(patch: Partial<AgentState> | ((s: AgentState) => Partial<AgentState>)) {
  state = { ...state, ...(typeof patch === "function" ? patch(state) : patch) };
  listeners.forEach((l) => l());
}
const subscribe = (l: () => void) => {
  listeners.add(l);
  return () => listeners.delete(l);
};

export function useAgent<T>(select: (s: AgentState) => T): T {
  return useSyncExternalStore(subscribe, () => select(state));
}
export const getAgent = () => state;

const chatListeners = new Set<() => void>();
export const onChatsChanged = (l: () => void) => {
  chatListeners.add(l);
  return () => {
    chatListeners.delete(l);
  };
};

function push(item: Item) {
  set((s) => ({ items: [...s.items, item] }));
}
function notice(text: string, tone: "info" | "error" = "info") {
  push({ kind: "notice", id: newId(), tone, text });
}

// While `session/load` replays history we already have, ignore the replay.
let loadingSession = false;

function handleEvent(e: AgentEvent) {
  switch (e.type) {
    case "update": {
      if (loadingSession || e.sessionId !== state.sessionId) return;
      const u = e.update;
      if (u.sessionUpdate === "available_commands_update") {
        set({ commands: (u as { availableCommands: AgentState["commands"] }).availableCommands ?? [] });
      } else if (u.sessionUpdate === "current_mode_update") {
        const id = (u as { currentModeId: string }).currentModeId;
        set((s) => ({ modes: s.modes ? { ...s.modes, currentModeId: id } : s.modes }));
      } else {
        set((s) => ({ items: applyUpdate(s.items, u) }));
      }
      return;
    }
    case "permission":
      push({
        kind: "permission",
        id: newId(),
        requestId: e.requestId,
        title: e.toolCall?.title || "The agent wants to use a tool",
        options: e.options ?? [],
      });
      set({ open: true });
      return;
    case "permissionCancelled":
      set((s) => ({
        items: s.items.map((i) => (i.kind === "permission" && i.requestId === e.requestId && !i.answer ? { ...i, answer: "Cancelled" } : i)),
      }));
      return;
    case "fileAccess":
      if (loadingSession) return;
      push({ kind: "file", id: newId(), path: e.path, write: e.write, error: e.error });
      return;
    case "log":
      set((s) => ({ log: [...s.log.slice(-299), e.line] }));
      return;
    case "exited":
      // An earlier connection we replaced or closed on purpose.
      if (e.connectionId !== state.info?.connectionId) return;
      if (state.status === "ready" || state.status === "connecting") {
        if (state.busy) notice(e.reason ?? "The agent process stopped in the middle of a reply.", "error");
        set({
          status: "error",
          error: e.reason ?? `The agent process exited${e.code != null ? ` (code ${e.code})` : ""}. Check the log, or reconnect.`,
          sessionLive: false,
          busy: false,
        });
      }
      return;
  }
}

let initialized = false;
export function initAgent() {
  if (initialized) return;
  initialized = true;
  onAgentEvent(handleEvent);
  api.agent.info().then((info) => {
    if (info) set({ info, status: "ready" });
  });
}

export function setOpen(open: boolean) {
  set({ open });
}
export function setFocusRepo(focusRepo: string | null) {
  set({ focusRepo });
}
export function setDraft(draft: string) {
  set({ draft });
}

export async function connect(profileId?: string) {
  let id = profileId ?? state.profileId;
  if (!id) {
    const s = await api.settings.get();
    id = s.defaultAgent ?? s.agents[0]?.id ?? null;
  }
  if (!id) {
    set({ status: "error", error: "Add an agent in Settings → Agents first." });
    return false;
  }
  const prev = { status: state.status, info: state.info, profileId: state.profileId };
  set({ status: "connecting", error: null, profileId: id, needsAuth: false });
  try {
    const info = await api.agent.connect(id);
    set({ status: "ready", info, sessionLive: false, connectionUsed: false, guideSent: false, error: null });
    return true;
  } catch (e) {
    // A failed switch leaves the previous agent running.
    if (prev.status === "ready") set({ ...prev, error: errorText(e) });
    else set({ status: "error", error: errorText(e), info: null });
    return false;
  }
}

export async function disconnect() {
  await api.agent.disconnect();
  set({ status: "disconnected", info: null, sessionLive: false, busy: false });
}

async function ensureSession(): Promise<string> {
  if (state.sessionId && state.sessionLive) return state.sessionId;
  // A remote agent's connection carries one session: open a fresh one for another chat.
  if (state.info?.remote && state.connectionUsed && !(await connect())) {
    throw new Error(state.error ?? "Couldn't reconnect to the agent.");
  }
  if (state.sessionId && state.info?.loadSession) {
    loadingSession = true;
    try {
      const r = await api.agent.loadSession(state.sessionId);
      set({ sessionLive: true, connectionUsed: true, guideSent: true, modes: r?.modes ?? null });
      return state.sessionId;
    } catch {
      // Fall through to a fresh session.
    } finally {
      loadingSession = false;
    }
  }
  if (state.sessionId) {
    notice("Started a new agent session. The agent doesn't remember the earlier messages in this chat.");
  }
  try {
    const r = await api.agent.newSession();
    set({ sessionId: r.sessionId, sessionLive: true, connectionUsed: true, guideSent: false, modes: r.modes ?? null });
    return r.sessionId;
  } catch (e) {
    if (errorText(e).includes("AUTH_REQUIRED")) {
      set({ needsAuth: true });
      throw new Error("Sign in to the agent to continue.");
    }
    throw e;
  }
}

let pendingRetry: { text: string; repo: string | null } | null = null;

/** Sends a message, connecting and starting a session first if needed. */
export async function send(text: string, repo: string | null = state.focusRepo) {
  text = text.trim();
  if (!text || state.busy) return;
  push({ kind: "user", id: newId(), text, repo });
  await runTurn(text, repo);
}

async function runTurn(text: string, repo: string | null) {
  set({ open: true, busy: true, draft: "" });
  try {
    if (state.status !== "ready" && !(await connect())) {
      notice(state.error ?? "Couldn't connect to the agent.", "error");
      return;
    }
    let sessionId: string;
    try {
      sessionId = await ensureSession();
    } catch (e) {
      if (state.needsAuth) pendingRetry = { text, repo };
      notice(errorText(e), "error");
      return;
    }
    const includeGuide = !state.guideSent;
    set({ guideSent: true });
    const stop = await api.agent.prompt(sessionId, text, { includeGuide, repo });
    if (stop === "cancelled") notice("Stopped.");
    else if (stop === "max_tokens") notice("The agent hit its output limit.", "error");
    else if (stop === "refusal") notice("The agent declined to answer.", "error");
  } catch (e) {
    notice(errorText(e), "error");
  } finally {
    set({ busy: false });
    await saveChat();
  }
}

export async function authenticate(methodId: string) {
  try {
    await api.agent.authenticate(methodId);
    set({ needsAuth: false });
    notice("Signed in.");
    const retry = pendingRetry;
    pendingRetry = null;
    if (retry) await runTurn(retry.text, retry.repo);
  } catch (e) {
    notice(errorText(e), "error");
  }
}

export async function cancel() {
  if (state.sessionId) await api.agent.cancel(state.sessionId).catch(() => {});
}

export async function answerPermission(requestId: number, optionId: string | null, label: string) {
  set((s) => ({
    items: s.items.map((i) => (i.kind === "permission" && i.requestId === requestId ? { ...i, answer: label } : i)),
  }));
  await api.agent.answerPermission(requestId, optionId).catch(() => {});
}

export async function setMode(modeId: string) {
  if (!state.sessionId) return;
  await api.agent.setMode(state.sessionId, modeId);
  set((s) => ({ modes: s.modes ? { ...s.modes, currentModeId: modeId } : s.modes }));
}

export async function saveChat() {
  if (!state.items.some((i) => i.kind === "user")) return;
  await api.chats
    .save<Item>({
      id: state.chatId,
      title: chatTitle(state.items),
      profileId: state.profileId,
      sessionId: state.sessionId,
      createdAt: state.chatCreatedAt,
      updatedAt: new Date().toISOString(),
      // Unanswered permission prompts can't be answered after a restart.
      items: state.items.map((i) => (i.kind === "permission" && !i.answer ? { ...i, answer: "Not answered" } : i)),
    })
    .catch(() => {});
  chatListeners.forEach((l) => l());
}

export function newChat() {
  if (state.busy) return;
  set({ ...fresh(), open: true });
}

export async function openChat(id: string) {
  if (state.busy) return;
  const chat = await api.chats.get<Item>(id);
  set({
    ...fresh(),
    chatId: chat.id,
    chatCreatedAt: chat.createdAt,
    items: chat.items,
    sessionId: chat.sessionId,
    open: true,
  });
}

export async function deleteChat(id: string) {
  await api.chats.remove(id);
  if (state.chatId === id) newChat();
  chatListeners.forEach((l) => l());
}

/** Opens the dock and sends a message: used by buttons around the app. */
export function ask(text: string, repo: string | null = null) {
  if (state.busy) {
    set({ open: true, draft: text });
    return;
  }
  void send(text, repo);
}
