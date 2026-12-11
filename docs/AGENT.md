# The assistant

Dev Diary's assistant is any AI agent that speaks the
[Agent Client Protocol](https://agentclientprotocol.com) (ACP). Dev Diary is the client: it starts the agent's
command and exchanges JSON-RPC messages with it, one per line, over stdin/stdout.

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

**Settings → Assistant → Add agent**, then fill in:

- **Command**: a program on your `PATH` or a full path (on Windows, `npx` finds `npx.cmd`).
- **Arguments**: one per line.
- **Environment variables**: for example an API key the agent needs. These are stored in `settings.json`, not the
  vault.

Click **Connect** to check it works. If the agent needs a sign-in, the chat shows its sign-in options.

### zip-ties agents

A zip-ties agent runs in a pod behind the zip-ties gateway. The pod's bridge (`zt-agent bridge`) starts one agent
process (`ZB_ACP_ARGV`, e.g. `claude-agent-acp`) per ACP stream and joins its stdin/stdout to the stream. Dev Diary
sits where an editor does: it needs a local command that speaks ACP on stdio and relays to the gateway (the same
relay an editor uses through the acp-bridge). Put that command in the agent profile.

For the agent's tasks/notes/layout tools to work from a remote pod, the gateway must relay the agent's
`fs/read_text_file`, `fs/write_text_file` and `session/request_permission` requests back to Dev Diary. File paths
are absolute paths on *your* machine, as given in the prompt context. A pod can't read them from its own disk.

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
