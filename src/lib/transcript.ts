// Turns the agent's stream of ACP updates into chat transcript items.
import type { PermissionOption, SessionUpdate, ToolCallInfo } from "./api";

export type Item =
  | { kind: "user"; id: string; text: string; repo?: string | null }
  | { kind: "agent"; id: string; text: string }
  | { kind: "thought"; id: string; text: string }
  | {
      kind: "tool";
      id: string;
      title: string;
      toolKind?: string;
      status?: string;
      paths: string[];
      detail?: string;
    }
  | { kind: "plan"; id: string; entries: { content: string; status: string }[] }
  | {
      kind: "permission";
      id: string;
      requestId: number;
      title: string;
      options: PermissionOption[];
      answer?: string;
    }
  | { kind: "file"; id: string; path: string; write: boolean; error?: string | null }
  | { kind: "notice"; id: string; tone: "info" | "error"; text: string };

let counter = 0;
export const newId = () => `${Date.now().toString(36)}-${(counter++).toString(36)}`;

function textOf(content: unknown): string {
  if (!content || typeof content !== "object") return "";
  const c = content as { type?: string; text?: string; resource?: { text?: string; uri?: string }; uri?: string };
  if (c.type === "text") return c.text ?? "";
  if (c.type === "resource_link") return c.uri ? `[${c.uri}]` : "";
  if (c.type === "resource") return c.resource?.text ?? "";
  return "";
}

/** Text from a tool call's `content` array (diffs show their path). */
function toolDetail(content: unknown[] | undefined): string | undefined {
  if (!content?.length) return undefined;
  const parts = content
    .map((c) => {
      const x = c as { type?: string; content?: unknown; path?: string };
      if (x.type === "content") return textOf(x.content);
      if (x.type === "diff") return `Edited ${x.path ?? "a file"}`;
      return "";
    })
    .filter(Boolean);
  return parts.length ? parts.join("\n") : undefined;
}

function toolTitle(t: ToolCallInfo): string {
  return t.title?.trim() || t.kind || "Tool call";
}

/** Drops the ``` lines some agents wrap around a whole tool result. */
export function stripFence(text: string): string {
  const m = text.trim().match(/^```[^\n]*\n([\s\S]*?)\n?```$/);
  return m ? m[1] : text;
}

export type FileOutcome = "read" | "wrote" | "missing" | "blocked" | "failed";

/** What happened to a file request. Keyed off the messages in src-tauri/src/workspace.rs and error.rs. */
export function fileOutcome(item: { write: boolean; error?: string | null }): FileOutcome {
  if (!item.error) return item.write ? "wrote" : "read";
  if (item.error.startsWith("Not found:")) return "missing";
  if (item.error.startsWith("Dev Diary refused access")) return "blocked";
  return "failed";
}

/** Applies one session/update to the transcript. Returns a new array. */
export function applyUpdate(items: Item[], u: SessionUpdate): Item[] {
  const last = items[items.length - 1];
  switch (u.sessionUpdate) {
    case "agent_message_chunk":
    case "agent_thought_chunk":
    case "user_message_chunk": {
      const text = textOf((u as { content: unknown }).content);
      if (!text) return items;
      const kind = u.sessionUpdate === "agent_message_chunk" ? "agent" : u.sessionUpdate === "agent_thought_chunk" ? "thought" : "user";
      if (last && last.kind === kind) {
        return [...items.slice(0, -1), { ...last, text: last.text + text }];
      }
      return [...items, { kind, id: newId(), text } as Item];
    }
    case "tool_call":
    case "tool_call_update": {
      const t = u as unknown as ToolCallInfo;
      const idx = items.findIndex((i) => i.kind === "tool" && i.id === t.toolCallId);
      const paths = t.locations?.map((l) => l.path);
      const detail = toolDetail(t.content);
      if (idx === -1) {
        return [
          ...items,
          { kind: "tool", id: t.toolCallId, title: toolTitle(t), toolKind: t.kind, status: t.status ?? "pending", paths: paths ?? [], detail },
        ];
      }
      const prev = items[idx] as Extract<Item, { kind: "tool" }>;
      const next: Item = {
        ...prev,
        title: t.title ? t.title : prev.title,
        toolKind: t.kind ?? prev.toolKind,
        status: t.status ?? prev.status,
        paths: paths ?? prev.paths,
        detail: detail ?? prev.detail,
      };
      return items.map((i, n) => (n === idx ? next : i));
    }
    case "plan": {
      const entries = (u as { entries: { content: string; status: string }[] }).entries ?? [];
      // One plan per turn: replace the latest plan if no user message came since.
      for (let i = items.length - 1; i >= 0; i--) {
        if (items[i].kind === "user") break;
        if (items[i].kind === "plan") {
          return items.map((it, n) => (n === i ? { ...it, entries } as Item : it));
        }
      }
      return [...items, { kind: "plan", id: newId(), entries }];
    }
    default:
      return items;
  }
}

/** A short title for a chat, from its first user message. */
export function chatTitle(items: Item[]): string {
  const first = items.find((i) => i.kind === "user");
  if (!first || first.kind !== "user") return "New chat";
  const t = first.text.replace(/\s+/g, " ").trim();
  return t.length > 60 ? t.slice(0, 57) + "…" : t;
}
