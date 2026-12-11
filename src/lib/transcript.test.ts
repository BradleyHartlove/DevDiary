import { describe, expect, it } from "vitest";
import { applyUpdate, chatTitle, type Item } from "./transcript";
import type { SessionUpdate } from "./api";

const run = (updates: SessionUpdate[], start: Item[] = []) => updates.reduce(applyUpdate, start);
const chunk = (text: string): SessionUpdate => ({ sessionUpdate: "agent_message_chunk", content: { type: "text", text } });

describe("applyUpdate", () => {
  it("joins consecutive message chunks", () => {
    const items = run([chunk("Hel"), chunk("lo"), { sessionUpdate: "agent_thought_chunk", content: { type: "text", text: "hmm" } }, chunk("!")]);
    expect(items.map((i) => [i.kind, "text" in i ? i.text : ""])).toEqual([
      ["agent", "Hello"],
      ["thought", "hmm"],
      ["agent", "!"],
    ]);
  });

  it("merges tool call updates into the original call", () => {
    const items = run([
      { sessionUpdate: "tool_call", toolCallId: "t1", title: "Read file", kind: "read", status: "pending", locations: [{ path: "/a.md" }] },
      chunk("working"),
      { sessionUpdate: "tool_call_update", toolCallId: "t1", status: "completed", content: [{ type: "content", content: { type: "text", text: "3 lines" } }] },
    ]);
    expect(items).toHaveLength(2);
    expect(items[0]).toMatchObject({ kind: "tool", title: "Read file", status: "completed", paths: ["/a.md"], detail: "3 lines" });
  });

  it("replaces the plan within a turn but not across turns", () => {
    const plan = (s: string): SessionUpdate => ({ sessionUpdate: "plan", entries: [{ content: "step", status: s }] });
    let items = run([plan("pending"), chunk("x"), plan("completed")]);
    expect(items.filter((i) => i.kind === "plan")).toHaveLength(1);
    items = [...items, { kind: "user", id: "u", text: "again" }];
    items = run([plan("pending")], items);
    expect(items.filter((i) => i.kind === "plan")).toHaveLength(2);
  });

  it("ignores updates it doesn't know", () => {
    const items = run([{ sessionUpdate: "something_new", x: 1 }]);
    expect(items).toEqual([]);
  });
});

describe("chatTitle", () => {
  it("uses the first user message", () => {
    expect(chatTitle([])).toBe("New chat");
    expect(chatTitle([{ kind: "user", id: "1", text: "  Plan\nmy day " }])).toBe("Plan my day");
    expect(chatTitle([{ kind: "user", id: "1", text: "x".repeat(100) }])).toHaveLength(58);
  });
});
