# Dev Diary

A desktop notebook for developers, for macOS and Windows. It replaces the pile of tokens, repo notes and to-dos that
otherwise ends up pasted into Obsidian:

- **Vault**: an encrypted store for tokens, API keys, logins and secret notes, with a recovery key so a forgotten
  password never locks you out.
- **Repos**: point Dev Diary at git repositories on disk and keep Markdown notes for each one, plus a
  layout map (a Mermaid diagram) of how the repo is put together.
- **Today**: a daily task list. Unfinished tasks carry over to the next day, and past days stay browsable.
- **Assistant**: connect any AI agent that speaks the [Agent Client Protocol](https://agentclientprotocol.com)
  (ACP), such as Patapsco zip-ties agents, `claude-agent-acp` or `gemini --experimental-acp`. It can manage
  your tasks, write repo notes, draw and maintain repo layout maps, and talk through what you've been working on.
  It can never see the vault.

![Today, with the assistant adding a task](docs/screenshots/today-and-assistant.png)

| Repo layout map | Vault | Notes (dark) |
| --- | --- | --- |
| ![](docs/screenshots/repo-layout.png) | ![](docs/screenshots/vault.png) | ![](docs/screenshots/notes-dark.png) |

## Install

CI builds installers for every push once the workflow is enabled (see [ci/README.md](ci/README.md)):

- macOS: `.dmg` for Apple silicon and Intel (macOS 11 or later)
- Windows: `.exe` (NSIS) and `.msi` installers (Windows 10 or later; WebView2 is installed if missing)

The builds are unsigned until signing secrets are added to the repository (see `ci/github-actions-ci.yml`). On
macOS, right-click the app and choose **Open** the first time.

## Using it

### Vault

The first time you open **Vault** you choose a master password. Dev Diary then shows a **recovery key**
(32 characters, in groups like `873C-NFC1-…`). Save it in a password manager or use **Save recovery kit…**. If you
forget your password, choose **Forgot your password?** on the lock screen, enter the key and pick a new password.
Your entries are kept.

- The vault locks after 15 idle minutes (configurable), when you click the lock icon, and when you quit.
- Copying a secret clears it from the clipboard after 30 seconds, unless you've copied something else since.
- **Settings → Vault → Back up…** saves the encrypted vault file. Restore it on any machine with your password
  or recovery key.

### Repos and notes

Click **Add repo** (or drag a folder onto the window). Each repo gets:

- **Notes**: Markdown notes with live preview. Double-click the preview to edit.
- **Layout**: a Mermaid diagram plus commentary. Click **Map with assistant** to have the agent draw it,
  or write one yourself.
- **Activity**: current branch, uncommitted changes and recent commits.

Nothing is ever written into your repositories.

### Today

Type a task and press Enter. Double-click a task to edit it or link it to a repo, and drag to reorder. Each day also has
a free-form notes area. Tasks left unfinished move to the next day with a "from Tue" badge.

### Assistant

Open it with the **Assistant** button or `⌘J` / `Ctrl+J`. Set up agents in **Settings → Assistant**. An agent is
either a **command on this computer** that speaks ACP over stdin/stdout (with arguments and environment variables):

| Agent | Command | Arguments |
| --- | --- | --- |
| Claude | `claude-agent-acp` | |
| Gemini CLI | `gemini` | `--experimental-acp` |
| Try it without an LLM | `node` | `<repo>/scripts/mock-acp-agent.mjs` |

or a **remote** agent reached by URL and access token, such as a zip-ties deployment
(`wss://<zip-ties host>/api/v1/deployments/<agent id>/acp`). The token is kept in the macOS Keychain (Windows
Credential Manager on Windows), not in `settings.json`.

See [docs/AGENT.md](docs/AGENT.md) for what the agent can and can't do and how it reaches your files.

### Your data

All data stays on your computer, in the app data folder (**Settings → Storage** shows where):

- `vault.json`: the encrypted vault
- `workspace/`: tasks, repo notes and layouts as plain Markdown, which you can also open in Obsidian or any editor
- `chats/`: assistant chat history
- `settings.json`

## Shortcuts

| | macOS | Windows |
| --- | --- | --- |
| Today / Repos / Vault | `⌘1` `⌘2` `⌘3` | `Ctrl+1` `Ctrl+2` `Ctrl+3` |
| Settings | `⌘,` | `Ctrl+,` |
| Toggle assistant | `⌘J` | `Ctrl+J` |
| Lock vault | `⌘⇧L` | `Ctrl+Shift+L` |
| Vault: search / new / copy secret | `⌘F` / `⌘N` / `⌘C` | `Ctrl+F` / `Ctrl+N` / `Ctrl+C` |

## Development

Requirements: Node 20+, Rust (stable), and the [Tauri prerequisites](https://v2.tauri.app/start/prerequisites/)
for your OS.

```sh
npm install
npm run tauri dev        # run the app with hot reload
npm test                 # frontend unit tests (vitest)
(cd src-tauri && cargo test)   # backend tests, including an end-to-end ACP test (needs node)
npm run tauri build      # installers for the current OS
```

The code is laid out in [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md).

## License

Apache-2.0
