# The assistant

Dev Diary's assistant is any AI agent that speaks the
[Agent Client Protocol](https://agentclientprotocol.com) (ACP). Dev Diary is the client. It either starts the
agent's command and exchanges JSON-RPC messages with it, one per line, over stdin/stdout, or connects to a remote
agent's WebSocket, one message per text frame.

## What it can do

| You ask… | The agent… |
| --- | --- |
| "Add a task to review the auth PR" | edits today's task file (`tasks/YYYY-MM-DD.md`) |
| "Plan my day" | reads your tasks and recent repo activity and suggests an order |
| "Write a note on how deploys work in billing-api" | reads the code and writes `repos/billing-api/notes/deploys.md` |
| "Map this repo" (Layout tab) | reads the file list and key files and writes `repos/<slug>/layout.md` with a Mermaid diagram |
| "What did I work on this week?" | reads your task history, notes and git activity |

Changes show up in the app as soon as the agent writes them.

## What it can't do

- **See the vault.** The vault file is outside the agent's workspace, and nothing exposes it to the agent.
- **Change your code.** It can read files in tracked repos, but can only write Markdown inside Dev Diary's workspace.
- **Read credential files**, even in tracked repos: `.env*`, `.git/`, SSH keys, `*.pem`, `*.key`, `.npmrc` and similar
  are refused.
- **Run commands.** Dev Diary doesn't offer ACP's terminal capability.

The **Agent log** link under the chat shows the agent's stderr, and file reads and writes appear in the chat.

## Setting up an agent

**Settings → Assistant → Add agent**, then choose how to reach it.

**Command on this computer**:

- **Command**: a program on your `PATH` or a full path (on Windows, `npx` finds `npx.cmd`).
- **Arguments**: one per line.
- **Environment variables**: for example an API key the agent needs. These are stored in `settings.json`, not the
  vault.

**Remote (URL and token)**:

- **URL**: the agent's ACP WebSocket, `wss://…` (an `https://…` address is converted).
- **Access token**: sent as `Authorization: Bearer <token>`. It's saved in the macOS Keychain (Windows Credential
  Manager on Windows), never in `settings.json`, and isn't shown again; use **Replace…** to change it. Removing the
  agent removes its token.

Click **Connect** to check it works. If the agent needs a sign-in, the chat shows its sign-in options.

### zip-ties agents

Use a **Remote** profile:

- **URL**: `wss://<zip-ties host>/api/v1/deployments/<agent id>/acp`
- **Access token**: a token for that agent. zip-ties creates one with `POST /api/v1/access-tokens`
  (`{"deployment_id": "<agent id>", "ttl_h": <hours>}`).

Each connection is one zip-ties session, so Dev Diary reconnects when you start another chat. When the token expires
or is revoked, zip-ties closes the connection (code 4401) and the chat says so: paste a new token in Settings.
(Alternatively, a command profile running `zip-ties-client acp serve --server https://<host> --agent <id>` still
works.)

The agent runs in a pod, so it reaches your files through Dev Diary (`fs/read_text_file`, `fs/write_text_file`),
and zip-ties only relays paths inside the folder the session started in, which is Dev Diary's workspace. Tasks,
notes and layouts live there already. For repos, Dev Diary tells a remote agent to read
`<workspace>/sources/<slug>/<file>`: that folder isn't on disk, and Dev Diary serves each read from the repo
itself, with the same rules as above (read-only, credential files refused). So "map this repo" and questions
about the code work without any zip-ties change.

### Trying it without an LLM

`scripts/mock-acp-agent.mjs` is a scripted agent: command `node`, argument the path to the script. It understands
`add task: <text>`, `map <repo-slug>` and `slow` (stream until you press Stop), and echoes anything else.

## Protocol details

- `initialize` with `protocolVersion: 1` and `clientCapabilities: { fs: { readTextFile, writeTextFile }, terminal: false }`
- `session/new` with `cwd` = the workspace folder and no MCP servers. `session/load` is used to resume a saved chat
  if the agent supports it; otherwise a new session starts and the chat says so.
- `authenticate` when `session/new` returns `auth_required` (-32000)
- `session/prompt` with text blocks. The first prompt of a session is preceded by a `<dev-diary-context>` block.
- `session/update`: message, thought, tool call, plan, mode and command updates are rendered.
- `session/request_permission`: shown as buttons. Unanswered prompts are cancelled on Stop.
- `session/set_mode` from the mode picker when the agent offers modes.
- `session/cancel` on Stop.
