# Architecture

Dev Diary is a [Tauri 2](https://v2.tauri.app) app: a Rust backend (`src-tauri/`) and a React + TypeScript UI
(`src/`) in the system webview (WKWebView on macOS, WebView2 on Windows).

```mermaid
flowchart LR
  subgraph ui["src/ (React UI)"]
    views["views/: Today, Repos, Vault, Settings, AgentDock"]
    store["lib/agentStore.ts + transcript.ts"]
  end
  subgraph core["src-tauri/src/ (Rust)"]
    cmds["lib.rs: commands, file watcher, auto-lock"]
    vault["vault.rs"]
    ws["workspace.rs: agent access rules"]
    tasks["tasks.rs"]
    repos["repos.rs"]
    acp["acp.rs: ACP client"]
    agent["agent.rs: Host + prompt context"]
  end
  views -->|invoke| cmds
  cmds -->|events| views
  cmds --> vault & tasks & repos & acp
  acp <-->|"JSON-RPC over stdio"| proc(["agent process"])
  acp --> agent --> ws
  vault --> vf[("vault.json")]
  tasks & repos --> wsdir[("workspace/*.md")]
```

## Backend modules

| File | What it does |
| --- | --- |
| `lib.rs` | App state, every Tauri command, the workspace file watcher (`workspace-changed` events) and the vault auto-lock timer. |
| `vault.rs` | Encrypted vault: create, unlock, recover, entries, password change, recovery key rotation, backup/restore. |
| `tasks.rs` | Daily task files (`tasks/YYYY-MM-DD.md`): parse/render the Markdown checklist, rollover. |
| `repos.rs` | Tracked repos, their notes and layout, and the generated agent context (`files.txt`, `activity.md`). |
| `workspace.rs` | The workspace folder, the `AGENTS.md` guide, and what the agent may read and write. |
| `acp.rs` | The ACP client: spawns the agent, JSON-RPC plumbing, serves `fs/*` and permission requests. |
| `agent.rs` | Connects `acp.rs` to the app (events, file access through the workspace rules) and builds prompt context. |
| `chats.rs` | Chat transcripts (JSON, one file per chat). |
| `settings.rs` | Settings and agent profiles (command or remote). |
| `tokens.rs` | Remote agents' access tokens in the system keychain. |
| `platform.rs` | macOS/Windows differences: login-shell `PATH` on macOS, hidden console windows on Windows, finding `npx.cmd`. |

## Storage

Everything is plain files under the OS app data folder (`~/Library/Application Support/io.devdiary.desktop` on
macOS, `%APPDATA%\io.devdiary.desktop` on Windows):

```text
settings.json
vault.json                      encrypted (see below)
chats/<id>.json
workspace/                      the agent's working directory
  AGENTS.md                     guide for the agent, rewritten by the app on start
  tasks/2026-12-11.md
  repos/<slug>/repo.json        { name, path, addedAt }
  repos/<slug>/notes/*.md
  repos/<slug>/layout.md
  repos/<slug>/context/files.txt, activity.md   generated
```

Markdown files are the source of truth, not a cache of a database. The UI, the agent and the user (in any editor)
can all change them. A file watcher tells the UI to reload, so an edit by the agent shows up at once.

Task lines keep their metadata in a trailing HTML comment, which Obsidian and other previews hide:

```markdown
- [ ] Write the migration <!-- id:4f2a9c repo:billing-api carried:2026-12-10 -->
```

## Vault security model

The goal is "secure, not paranoid": strong encryption at rest, simple recovery, no cloud.

- A random 256-bit **data key** encrypts the entries (XChaCha20-Poly1305, with a fresh nonce on every save).
  Everything in an entry is encrypted, titles included.
- The data key is stored **wrapped twice**:
  - by a key derived from the **master password** with Argon2id (64 MiB, 3 passes; about half a second),
  - by a key derived from the **recovery key** with HKDF-SHA256. The recovery key is 128 random bits plus a 32-bit
    checksum, written as 32 Crockford base32 characters. Typos (O/0, I/1, case, spaces, dashes) are forgiven, and
    a mistyped key is reported as a typo rather than "wrong key".
- Recovery unwraps the data key with the recovery key and re-wraps it under the new password, so entries never need
  re-encrypting. The recovery key keeps working. **New recovery key** replaces the recovery wrap, and the old key
  stops working.
- The vault is a single JSON file, written atomically (temp file + rename). A backup is a copy of it.
- While unlocked, the data key and entries live in backend memory (zeroized on lock). The UI gets entry *summaries*.
  A secret crosses into the webview only when you reveal or edit it. Copying happens in the backend.
- Auto-lock after N idle minutes (default 15), and lock on quit. Copied secrets are cleared from the clipboard after
  30 s if still there.
- The agent has no route to the vault: it is outside the workspace, and no command or ACP method exposes it.

Out of scope, on purpose: protection against malware running as you while the vault is unlocked, and OS keychain
or biometric unlock (a possible later addition).

## Agent integration (ACP)

See [AGENT.md](AGENT.md) for the user-facing description. In short:

- Dev Diary is an **ACP client** over one of two links (`acp.rs`; the protocol code is shared):
  - **command**: it starts the configured command and speaks newline-delimited JSON-RPC 2.0 over its stdin/stdout.
    This is the same contract a zip-ties bridge uses for `ZB_ACP_ARGV` children.
  - **remote**: a WebSocket, one JSON-RPC message per text frame, with `Authorization: Bearer <token>` (the token
    from the system keychain, `tokens.rs`). A zip-ties deployment serves this at `/api/v1/deployments/<id>/acp`; each
    socket is one session, so the UI opens a new socket per chat. Close codes 4401/4403/4404/4409/4503 become
    readable errors (4401: the token was refused or expired).
- It advertises `fs.readTextFile` and `fs.writeTextFile` (no terminal). The agent's tools work on files:
  - **tasks**: edit `tasks/<today>.md`
  - **notes**: write `repos/<slug>/notes/*.md`
  - **layout maps**: write `repos/<slug>/layout.md` (Mermaid + commentary)
  - **chat about your work**: read tasks, notes and `context/activity.md` (git log, status), and read code in
    tracked repos.
- Because file access goes through ACP (`fs/read_text_file`, `fs/write_text_file`), it works whether the agent runs
  on this machine or in a remote pod that can't see the disk. An agent on this machine may also touch the files
  directly. The watcher picks that up too.
- A remote agent can only reach paths under the session's `cwd` (the workspace): the zip-ties gateway refuses others.
  So for remote agents the prompt context names each repo as `<workspace>/sources/<slug>`, a folder that exists only
  in `check_agent_read`, which maps it to the repo on disk (same credential-file rules; never writable).
- `Workspace::check_agent_read` / `check_agent_write` enforce what the agent may touch:
  - read: anything in the workspace, plus files inside tracked repos, but not `.git/`, `.env*`, keys and similar
    credential files;
  - write: `.md` files inside the workspace only (not `AGENTS.md`, not `repo.json`, not your repos).
- The first prompt of each session carries a `<dev-diary-context>` block with today's date, the workspace path, the
  tracked repos and the `AGENTS.md` guide. A prompt "about" a repo refreshes that repo's `context/` files first.
- `session/request_permission` shows Allow/Reject buttons in the chat. `session/cancel` is sent on Stop, and any
  open permission prompts are answered "cancelled".

## Frontend

- `lib/api.ts`: typed wrappers for every command, plus event subscriptions.
- `lib/agentStore.ts`: connection, session, transcript and permissions, as a small external store used by the dock
  and by the "ask the assistant" buttons around the app.
- `lib/transcript.ts`: pure reducer from ACP `session/update`s to transcript items (unit-tested).
- `components/Markdown.tsx`: GFM rendering, with ```` ```mermaid ```` blocks drawn by Mermaid (loaded lazily).

## Testing

- `cargo test` (in `src-tauri/`): vault crypto and recovery, task parsing and rollover, repo notes, agent access
  rules, and an end-to-end ACP test that drives `scripts/mock-acp-agent.mjs` through a handshake, streaming,
  permission, file write, refused write and cancellation.
- `npm test`: the transcript reducer.
- `scripts/mock-acp-agent.mjs` also works as an agent in the app, to try the UI without an LLM.
