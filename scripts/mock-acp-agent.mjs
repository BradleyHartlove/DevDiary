#!/usr/bin/env node
// A tiny scripted ACP agent, for tests and for trying the UI without an LLM.
//
//   Settings → Agents → command: node, args: <path to this file>
//
// It understands a few prompts:
//   "add task: <text>"  reads today's task file, asks permission, appends a task
//   "map <slug>"        writes a sample layout diagram for that repo
//   "slow"              streams until cancelled
//   anything else       echoes back, word by word
import { createInterface } from "node:readline";

let nextId = 1000;
const waiting = new Map();
const cancelled = new Set();
let cwd = process.cwd();

const send = (msg) => process.stdout.write(JSON.stringify({ jsonrpc: "2.0", ...msg }) + "\n");
const notify = (sessionId, update) => send({ method: "session/update", params: { sessionId, update } });
const say = (sessionId, text) => notify(sessionId, { sessionUpdate: "agent_message_chunk", content: { type: "text", text } });
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

function request(method, params) {
  const id = nextId++;
  send({ id, method, params });
  return new Promise((resolve, reject) => waiting.set(id, { resolve, reject }));
}

async function prompt(sessionId, blocks) {
  const all = blocks.map((b) => b.text ?? "").join("\n");
  const text = (blocks.at(-1)?.text ?? "").trim();
  const context = blocks.length > 1 ? all : "";
  process.stderr.write(`mock agent got prompt: ${text}\n`);

  if (text.toLowerCase().startsWith("add task:")) {
    const task = text.slice("add task:".length).trim();
    const m = context.match(/today's task list is `([^`]+)`/);
    const today = new Date().toISOString().slice(0, 10);
    const file = m ? m[1] : `${cwd}/tasks/${today}.md`;
    say(sessionId, "Let me look at today's tasks. ");
    notify(sessionId, { sessionUpdate: "tool_call", toolCallId: "read-1", title: "Read today's tasks", kind: "read", status: "in_progress", locations: [{ path: file }] });
    let content = "";
    try {
      content = (await request("fs/read_text_file", { sessionId, path: file })).content;
    } catch {
      content = `# Tasks\n\n`;
    }
    notify(sessionId, { sessionUpdate: "tool_call_update", toolCallId: "read-1", status: "completed" });
    const toolCall = { toolCallId: "write-1", title: `Add “${task}” to today's tasks`, kind: "edit", status: "pending", locations: [{ path: file }] };
    notify(sessionId, { sessionUpdate: "tool_call", ...toolCall });
    const answer = await request("session/request_permission", {
      sessionId,
      toolCall,
      options: [
        { optionId: "allow", name: "Allow", kind: "allow_once" },
        { optionId: "reject", name: "Reject", kind: "reject_once" },
      ],
    });
    if (answer.outcome.outcome === "cancelled") return "cancelled";
    if (answer.outcome.optionId !== "allow") {
      notify(sessionId, { sessionUpdate: "tool_call_update", toolCallId: "write-1", status: "failed" });
      say(sessionId, "OK, I left your tasks alone.");
      return "end_turn";
    }
    const lines = content.split("\n");
    let last = -1;
    lines.forEach((l, i) => { if (/^\s*[-*] \[[ xX]\]/.test(l)) last = i; });
    if (last === -1) lines.push(`- [ ] ${task}`);
    else lines.splice(last + 1, 0, `- [ ] ${task}`);
    await request("fs/write_text_file", { sessionId, path: file, content: lines.join("\n") });
    notify(sessionId, { sessionUpdate: "tool_call_update", toolCallId: "write-1", status: "completed" });
    say(sessionId, `Added **${task}** to today's list.`);
    return "end_turn";
  }

  if (text.toLowerCase().startsWith("map ")) {
    const slug = text.slice(4).trim();
    const file = `${cwd}/repos/${slug}/layout.md`;
    notify(sessionId, { sessionUpdate: "plan", entries: [
      { content: "Read the file list", status: "completed", priority: "medium" },
      { content: "Write layout.md", status: "in_progress", priority: "medium" },
    ] });
    await request("fs/write_text_file", {
      sessionId,
      path: file,
      content: `# ${slug} layout\n\n_Updated ${new Date().toISOString().slice(0, 10)}. A sample diagram from the mock agent._\n\n\`\`\`mermaid\nflowchart LR\n  ui["src/ (React UI)"] -->|invoke| core["src-tauri/ (Rust)"]\n  core --> vault[(vault.json)]\n  core --> ws[(workspace/)]\n  core <-->|ACP over stdio| agent([Agent])\n\`\`\`\n\n## Components\n- **ui** (\`src/\`): the screens.\n- **core** (\`src-tauri/\`): storage, vault, ACP client.\n`,
    });
    say(sessionId, `I mapped **${slug}**: see its Layout tab.`);
    return "end_turn";
  }

  if (text.toLowerCase() === "slow") {
    for (let i = 0; i < 600; i++) {
      if (cancelled.has(sessionId)) return "cancelled";
      say(sessionId, `${i} `);
      await sleep(50);
    }
    return "end_turn";
  }

  for (const word of `You said: ${text}`.split(/(\s+)/)) {
    say(sessionId, word);
    await sleep(5);
  }
  return "end_turn";
}

async function handle(msg) {
  if (msg.id !== undefined && !msg.method) {
    const w = waiting.get(msg.id);
    waiting.delete(msg.id);
    if (!w) return;
    if (msg.error) w.reject(new Error(msg.error.message));
    else w.resolve(msg.result);
    return;
  }
  const { id, method, params } = msg;
  try {
    switch (method) {
      case "initialize":
        return send({ id, result: {
          protocolVersion: 1,
          agentCapabilities: { loadSession: false, promptCapabilities: { image: false, audio: false, embeddedContext: false } },
          authMethods: [],
          agentInfo: { name: "mock-agent", title: "Mock agent", version: "0.1.0" },
        } });
      case "session/new":
        cwd = params.cwd;
        return send({ id, result: { sessionId: `mock-${nextId++}` } });
      case "session/prompt": {
        cancelled.delete(params.sessionId);
        const stopReason = await prompt(params.sessionId, params.prompt);
        return send({ id, result: { stopReason } });
      }
      case "session/cancel":
        cancelled.add(params.sessionId);
        return;
      default:
        if (id !== undefined) send({ id, error: { code: -32601, message: `mock agent: no ${method}` } });
    }
  } catch (e) {
    if (id !== undefined) send({ id, error: { code: -32603, message: String(e?.message ?? e) } });
  }
}

createInterface({ input: process.stdin }).on("line", (line) => {
  if (line.trim()) handle(JSON.parse(line));
});
