mod acp;
mod agent;
mod chats;
mod error;
mod platform;
mod repos;
mod settings;
mod tasks;
mod tokens;
mod vault;
mod workspace;

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde::Serialize;
use serde_json::Value;
use tauri::{AppHandle, Emitter, Manager, State};
use tauri_plugin_clipboard_manager::ClipboardExt;
use tauri_plugin_opener::OpenerExt;
use zeroize::Zeroizing;

use acp::{AgentInfo, Connection, Host, AUTH_REQUIRED};
use error::{AppError, AppResult};
use settings::{Settings, SettingsStore};
use vault::{EntryInput, EntrySummary, KdfParams, Vault, VaultStatus};
use workspace::Workspace;

pub struct AppState {
    data_dir: PathBuf,
    vault: Vault,
    ws: Arc<Workspace>,
    settings: SettingsStore,
    chats: chats::Chats,
    agent: Mutex<Option<Arc<Connection>>>,
    host: Arc<dyn Host>,
    _watcher: Mutex<Option<notify::RecommendedWatcher>>,
}

type S<'a> = State<'a, Arc<AppState>>;

/// Runs blocking work (Argon2, git, disk) off the UI thread.
async fn blocking<T: Send + 'static>(
    state: &Arc<AppState>,
    f: impl FnOnce(&AppState) -> AppResult<T> + Send + 'static,
) -> AppResult<T> {
    let st = state.clone();
    tauri::async_runtime::spawn_blocking(move || f(&st))
        .await
        .map_err(|e| AppError::Invalid(e.to_string()))?
}

// ---------------------------------------------------------------------------
// Vault

#[tauri::command]
fn vault_status(state: S) -> VaultStatus {
    state.vault.status()
}

#[tauri::command]
async fn vault_create(state: S<'_>, password: String) -> AppResult<String> {
    let password = Zeroizing::new(password);
    blocking(&state, move |s| {
        s.vault.create(&password, KdfParams::standard())
    })
    .await
}

#[tauri::command]
async fn vault_unlock(state: S<'_>, password: String) -> AppResult<()> {
    let password = Zeroizing::new(password);
    blocking(&state, move |s| s.vault.unlock(&password)).await
}

#[tauri::command]
async fn vault_recover(state: S<'_>, recovery_key: String, new_password: String) -> AppResult<()> {
    let (key, pw) = (Zeroizing::new(recovery_key), Zeroizing::new(new_password));
    blocking(&state, move |s| {
        s.vault.recover(&key, &pw, KdfParams::standard())
    })
    .await
}

#[tauri::command]
fn vault_lock(state: S, app: AppHandle) {
    state.vault.lock();
    let _ = app.emit("vault-locked", ());
}

#[tauri::command]
fn vault_touch(state: S) {
    state.vault.touch();
}

#[tauri::command]
fn vault_list(state: S) -> AppResult<Vec<EntrySummary>> {
    state.vault.list()
}

#[tauri::command]
fn vault_reveal(state: S, id: String) -> AppResult<String> {
    Ok(state.vault.secret(&id)?.to_string())
}

#[tauri::command]
fn vault_copy(state: S, app: AppHandle, id: String) -> AppResult<()> {
    let secret = state.vault.secret(&id)?;
    copy_with_clear(&app, secret, state.settings.get().clipboard_clear_seconds)
}

#[tauri::command]
fn vault_upsert(state: S, entry: EntryInput) -> AppResult<EntrySummary> {
    state.vault.upsert(entry)
}

#[tauri::command]
fn vault_delete(state: S, id: String) -> AppResult<()> {
    state.vault.delete(&id)
}

#[tauri::command]
async fn vault_change_password(
    state: S<'_>,
    current: String,
    new_password: String,
) -> AppResult<()> {
    let (cur, new) = (Zeroizing::new(current), Zeroizing::new(new_password));
    blocking(&state, move |s| {
        s.vault.change_password(&cur, &new, KdfParams::standard())
    })
    .await
}

#[tauri::command]
async fn vault_new_recovery_key(state: S<'_>, password: String) -> AppResult<String> {
    let pw = Zeroizing::new(password);
    blocking(&state, move |s| s.vault.regenerate_recovery_key(&pw)).await
}

#[tauri::command]
fn vault_export(state: S, path: String) -> AppResult<()> {
    state.vault.export_to(&PathBuf::from(path))
}

#[tauri::command]
fn vault_import(state: S, path: String) -> AppResult<()> {
    state.vault.import_from(&PathBuf::from(path))
}

/// Writes the recovery kit: a small text file with the recovery key and what to do with it.
#[tauri::command]
fn save_recovery_kit(state: S, path: String, recovery_key: String) -> AppResult<()> {
    let recovery_key = Zeroizing::new(recovery_key);
    let kit = Zeroizing::new(format!(
        "DEV DIARY — VAULT RECOVERY KIT\n\
         ==============================\n\n\
         Created: {}\n\n\
         Recovery key:\n\n    {}\n\n\
         If you forget your master password, open Dev Diary, go to the Vault,\n\
         choose \"Forgot your password?\" and enter this key. You'll pick a new\n\
         password and keep all your entries.\n\n\
         To move your vault to a new computer, copy the vault file (or a backup\n\
         from Settings → Vault) and use \"Restore a backup\" on the new machine.\n\
         Your vault file is at:\n\n    {}\n\n\
         Keep this kit somewhere safe and private: a password manager, an\n\
         encrypted drive, or printed and filed away. Anyone with this key and\n\
         your vault file can read your secrets.\n",
        chrono::Local::now().format("%A %-d %B %Y"),
        recovery_key.as_str(),
        state.vault.path().display(),
    ));
    std::fs::write(path, kit.as_bytes())?;
    Ok(())
}

#[tauri::command]
fn generate_password(length: usize, symbols: bool) -> String {
    use rand::seq::SliceRandom;
    use rand::Rng;
    const LETTERS: &[u8] = b"abcdefghijkmnopqrstuvwxyzABCDEFGHJKLMNPQRSTUVWXYZ23456789";
    const SYMBOLS: &[u8] = b"!@#$%^&*-_=+?";
    let length = length.clamp(8, 128);
    let mut rng = rand::rngs::OsRng;
    let mut pool = LETTERS.to_vec();
    if symbols {
        pool.extend_from_slice(SYMBOLS);
    }
    let mut out: Vec<u8> = (0..length)
        .map(|_| pool[rng.gen_range(0..pool.len())])
        .collect();
    if symbols && !out.iter().any(|c| SYMBOLS.contains(c)) {
        out[0] = *SYMBOLS.choose(&mut rng).unwrap();
        out.shuffle(&mut rng);
    }
    String::from_utf8(out).unwrap()
}

/// Copies text to the clipboard. Secrets are cleared again after a while,
/// unless the user has copied something else in the meantime.
fn copy_with_clear(
    app: &AppHandle,
    text: Zeroizing<String>,
    clear_after_secs: u32,
) -> AppResult<()> {
    app.clipboard()
        .write_text(text.as_str())
        .map_err(|e| AppError::Invalid(format!("couldn't use the clipboard: {e}")))?;
    if clear_after_secs > 0 {
        let app = app.clone();
        tauri::async_runtime::spawn(async move {
            tokio::time::sleep(Duration::from_secs(clear_after_secs as u64)).await;
            if app.clipboard().read_text().ok().as_deref() == Some(text.as_str()) {
                let _ = app.clipboard().write_text("");
            }
        });
    }
    Ok(())
}

#[tauri::command]
fn copy_text(app: AppHandle, text: String, sensitive: bool, state: S) -> AppResult<()> {
    let clear = if sensitive {
        state.settings.get().clipboard_clear_seconds.max(60)
    } else {
        0
    };
    copy_with_clear(&app, Zeroizing::new(text), clear)
}

// ---------------------------------------------------------------------------
// Tasks

#[tauri::command]
fn tasks_day(state: S, date: String) -> AppResult<tasks::Day> {
    state.ws.tasks.day(&date)
}

#[tauri::command]
fn tasks_roll_over(state: S, today: String) -> AppResult<usize> {
    state.ws.tasks.roll_over(&today)
}

#[tauri::command]
fn tasks_add(state: S, date: String, text: String, repo: Option<String>) -> AppResult<tasks::Task> {
    state.ws.tasks.add(&date, &text, repo)
}

#[tauri::command]
fn tasks_update(
    state: S,
    date: String,
    id: String,
    patch: tasks::TaskPatch,
) -> AppResult<tasks::Task> {
    state.ws.tasks.update(&date, &id, patch)
}

#[tauri::command]
fn tasks_delete(state: S, date: String, id: String) -> AppResult<()> {
    state.ws.tasks.delete(&date, &id)
}

#[tauri::command]
fn tasks_reorder(state: S, date: String, ids: Vec<String>) -> AppResult<()> {
    state.ws.tasks.reorder(&date, &ids)
}

#[tauri::command]
fn tasks_set_notes(state: S, date: String, notes: String) -> AppResult<()> {
    state.ws.tasks.set_notes(&date, &notes)
}

#[tauri::command]
fn tasks_history(state: S, limit: usize) -> AppResult<Vec<tasks::DaySummary>> {
    state.ws.tasks.history(limit)
}

// ---------------------------------------------------------------------------
// Repos, notes, layouts

#[tauri::command]
async fn repos_list(state: S<'_>) -> AppResult<Vec<repos::Repo>> {
    blocking(&state, |s| s.ws.repos.list()).await
}

#[tauri::command]
async fn repos_add(state: S<'_>, path: String) -> AppResult<repos::Repo> {
    blocking(&state, move |s| s.ws.repos.add(&PathBuf::from(path))).await
}

#[tauri::command]
fn repos_remove(state: S, slug: String) -> AppResult<()> {
    state.ws.repos.remove(&slug)
}

#[tauri::command]
fn repos_rename(state: S, slug: String, name: String) -> AppResult<()> {
    state.ws.repos.rename(&slug, &name)
}

#[tauri::command]
async fn repos_refresh(state: S<'_>, slug: String) -> AppResult<repos::Repo> {
    blocking(&state, move |s| {
        s.ws.repos.refresh_context(&slug)?;
        s.ws.repos.get(&slug)
    })
    .await
}

/// Recent git activity for a repo (refreshed first), as Markdown.
#[tauri::command]
async fn repos_activity(state: S<'_>, slug: String) -> AppResult<String> {
    blocking(&state, move |s| {
        s.ws.repos.refresh_context(&slug)?;
        let file =
            s.ws.repos
                .dir_for(&slug)?
                .join("context")
                .join("activity.md");
        Ok(std::fs::read_to_string(file).unwrap_or_default())
    })
    .await
}

#[tauri::command]
fn notes_list(state: S, slug: String) -> AppResult<Vec<repos::NoteMeta>> {
    state.ws.repos.notes(&slug)
}

#[tauri::command]
fn note_read(state: S, slug: String, file: String) -> AppResult<repos::Note> {
    state.ws.repos.read_note(&slug, &file)
}

#[tauri::command]
fn note_create(state: S, slug: String, title: String) -> AppResult<String> {
    state.ws.repos.create_note(&slug, &title, "")
}

#[tauri::command]
fn note_save(state: S, slug: String, file: String, content: String) -> AppResult<()> {
    state.ws.repos.save_note(&slug, &file, &content)
}

#[tauri::command]
fn note_delete(state: S, slug: String, file: String) -> AppResult<()> {
    state.ws.repos.delete_note(&slug, &file)
}

#[tauri::command]
fn layout_get(state: S, slug: String) -> AppResult<Option<repos::Note>> {
    state.ws.repos.layout(&slug)
}

#[tauri::command]
fn layout_save(state: S, slug: String, content: String) -> AppResult<()> {
    state.ws.repos.save_layout(&slug, &content)
}

#[tauri::command]
fn open_path(app: AppHandle, path: String) -> AppResult<()> {
    app.opener()
        .open_path(path, None::<&str>)
        .map_err(|e| AppError::Invalid(e.to_string()))
}

#[tauri::command]
fn open_url(app: AppHandle, url: String) -> AppResult<()> {
    let lower = url.to_lowercase();
    if !(lower.starts_with("https://")
        || lower.starts_with("http://")
        || lower.starts_with("mailto:"))
    {
        return Err(AppError::Invalid("only web links can be opened".into()));
    }
    app.opener()
        .open_url(url, None::<&str>)
        .map_err(|e| AppError::Invalid(e.to_string()))
}

// ---------------------------------------------------------------------------
// Settings

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct AppInfo {
    version: String,
    data_dir: PathBuf,
    workspace_dir: PathBuf,
    vault_file: PathBuf,
}

#[tauri::command]
fn app_info(state: S) -> AppInfo {
    AppInfo {
        version: env!("CARGO_PKG_VERSION").into(),
        data_dir: state.data_dir.clone(),
        workspace_dir: state.ws.root.clone(),
        vault_file: state.vault.path().to_path_buf(),
    }
}

#[tauri::command]
fn settings_get(state: S) -> Settings {
    state.settings.get()
}

#[tauri::command]
fn settings_set(state: S, settings: Settings) -> AppResult<()> {
    let gone: Vec<String> = state
        .settings
        .get()
        .agents
        .into_iter()
        .filter(|old| !settings.agents.iter().any(|a| a.id == old.id))
        .map(|old| old.id)
        .collect();
    state.settings.set(settings)?;
    // A deleted agent's token shouldn't linger in the keychain.
    for id in gone {
        let _ = tokens::remove(&id);
    }
    Ok(())
}

/// Whether a remote agent profile has a token saved. The token itself never
/// goes back to the UI.
#[tauri::command]
async fn agent_token_status(profile_id: String) -> AppResult<bool> {
    tauri::async_runtime::spawn_blocking(move || Ok(tokens::get(&profile_id)?.is_some()))
        .await
        .map_err(|e| AppError::Invalid(e.to_string()))?
}

/// Saves a remote agent's token in the keychain (an empty token removes it).
#[tauri::command]
async fn agent_token_set(profile_id: String, token: String) -> AppResult<()> {
    let token = Zeroizing::new(token);
    tauri::async_runtime::spawn_blocking(move || tokens::set(&profile_id, &token))
        .await
        .map_err(|e| AppError::Invalid(e.to_string()))?
}

// ---------------------------------------------------------------------------
// Agent

#[tauri::command]
async fn agent_connect(state: S<'_>, profile_id: String) -> AppResult<AgentInfo> {
    let profile = state
        .settings
        .get()
        .agents
        .into_iter()
        .find(|a| a.id == profile_id)
        .ok_or_else(|| AppError::NotFound("agent profile".into()))?;
    // Start the new agent first, so a failed switch keeps the working one.
    let conn = Connection::start(&profile, &state.ws.root, state.host.clone()).await?;
    let info = conn.agent_info().unwrap();
    if let Some(old) = state.agent.lock().unwrap().replace(conn) {
        old.shutdown();
    }
    Ok(info)
}

#[tauri::command]
fn agent_disconnect(state: S) {
    if let Some(c) = state.agent.lock().unwrap().take() {
        c.shutdown();
    }
}

#[tauri::command]
fn agent_info(state: S) -> Option<AgentInfo> {
    state
        .agent
        .lock()
        .unwrap()
        .as_ref()
        .and_then(|c| c.agent_info())
}

fn connection(state: &AppState) -> AppResult<Arc<Connection>> {
    state
        .agent
        .lock()
        .unwrap()
        .clone()
        .ok_or_else(|| AppError::Agent("not connected".into()))
}

fn agent_err(e: acp::RpcError) -> AppError {
    if e.code == AUTH_REQUIRED {
        AppError::Agent("AUTH_REQUIRED".into())
    } else {
        e.into()
    }
}

#[tauri::command]
async fn agent_new_session(state: S<'_>) -> AppResult<Value> {
    let conn = connection(&state)?;
    conn.new_session(&state.ws.root.to_string_lossy())
        .await
        .map_err(agent_err)
}

#[tauri::command]
async fn agent_load_session(state: S<'_>, session_id: String) -> AppResult<Value> {
    let conn = connection(&state)?;
    conn.load_session(&session_id, &state.ws.root.to_string_lossy())
        .await
        .map_err(agent_err)
}

#[tauri::command]
async fn agent_authenticate(state: S<'_>, method_id: String) -> AppResult<()> {
    let conn = connection(&state)?;
    conn.authenticate(&method_id).await.map_err(agent_err)?;
    Ok(())
}

#[tauri::command]
async fn agent_prompt(
    state: S<'_>,
    session_id: String,
    text: String,
    context: agent::PromptContext,
) -> AppResult<String> {
    let conn = connection(&state)?;
    let remote = conn.remote;
    let blocks = blocking(&state, move |s| {
        Ok(agent::prompt_blocks(&s.ws, &text, &context, remote))
    })
    .await?;
    conn.prompt(&session_id, blocks).await.map_err(agent_err)
}

#[tauri::command]
async fn agent_cancel(state: S<'_>, session_id: String) -> AppResult<()> {
    let conn = connection(&state)?;
    conn.cancel(&session_id, &state.host).await;
    Ok(())
}

#[tauri::command]
fn agent_permission(state: S, request_id: u64, option_id: Option<String>) -> AppResult<()> {
    connection(&state)?.answer_permission(request_id, option_id);
    Ok(())
}

#[tauri::command]
async fn agent_set_mode(state: S<'_>, session_id: String, mode_id: String) -> AppResult<()> {
    let conn = connection(&state)?;
    conn.set_mode(&session_id, &mode_id)
        .await
        .map_err(agent_err)?;
    Ok(())
}

#[tauri::command]
fn chats_list(state: S) -> AppResult<Vec<chats::ChatSummary>> {
    state.chats.list()
}

#[tauri::command]
fn chat_get(state: S, id: String) -> AppResult<chats::Chat> {
    state.chats.get(&id)
}

#[tauri::command]
fn chat_save(state: S, chat: chats::Chat) -> AppResult<()> {
    state.chats.save(&chat)
}

#[tauri::command]
fn chat_delete(state: S, id: String) -> AppResult<()> {
    state.chats.delete(&id)
}

// ---------------------------------------------------------------------------
// Background jobs

/// Tells the UI when files in the workspace change, whoever changed them
/// (the app, an agent on this machine, or the user in another editor).
fn watch_workspace(app: AppHandle, root: PathBuf) -> Option<notify::RecommendedWatcher> {
    use notify::{RecursiveMode, Watcher};
    let (tx, rx) = std::sync::mpsc::channel::<PathBuf>();
    let mut watcher = notify::recommended_watcher(move |res: notify::Result<notify::Event>| {
        if let Ok(ev) = res {
            if matches!(ev.kind, notify::EventKind::Access(_)) {
                return;
            }
            for p in ev.paths {
                let _ = tx.send(p);
            }
        }
    })
    .ok()?;
    watcher.watch(&root, RecursiveMode::Recursive).ok()?;
    std::thread::spawn(move || {
        // Batch changes for 250 ms so a burst of writes is one refresh.
        while let Ok(first) = rx.recv() {
            let mut paths = vec![first];
            while let Ok(p) = rx.recv_timeout(Duration::from_millis(250)) {
                paths.push(p);
            }
            let mut rel: Vec<String> = paths
                .iter()
                .filter(|p| !p.to_string_lossy().ends_with(".tmp"))
                .filter_map(|p| p.strip_prefix(&root).ok())
                .map(|p| p.to_string_lossy().replace('\\', "/"))
                .collect();
            rel.sort();
            rel.dedup();
            if !rel.is_empty() {
                let _ = app.emit("workspace-changed", rel);
            }
        }
    });
    Some(watcher)
}

fn auto_lock(app: AppHandle, state: Arc<AppState>) {
    tauri::async_runtime::spawn(async move {
        loop {
            tokio::time::sleep(Duration::from_secs(10)).await;
            let minutes = state.settings.get().auto_lock_minutes;
            if minutes > 0
                && state
                    .vault
                    .lock_if_idle(Duration::from_secs(minutes as u64 * 60))
            {
                let _ = app.emit("vault-locked", ());
            }
        }
    });
}

// ---------------------------------------------------------------------------

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    platform::fix_path_env();
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_clipboard_manager::init())
        .plugin(tauri_plugin_opener::init())
        .setup(|app| {
            let data_dir = app.path().app_data_dir()?;
            std::fs::create_dir_all(&data_dir)?;
            let ws = Arc::new(Workspace::open(data_dir.join("workspace"))?);
            let host: Arc<dyn Host> = Arc::new(agent::AppHost {
                app: app.handle().clone(),
                workspace: ws.clone(),
            });
            let state = Arc::new(AppState {
                vault: Vault::new(data_dir.join("vault.json")),
                settings: SettingsStore::load(data_dir.join("settings.json")),
                chats: chats::Chats::new(data_dir.join("chats")),
                agent: Mutex::new(None),
                _watcher: Mutex::new(watch_workspace(app.handle().clone(), ws.root.clone())),
                host,
                ws,
                data_dir,
            });
            auto_lock(app.handle().clone(), state.clone());
            app.manage(state);
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            vault_status,
            vault_create,
            vault_unlock,
            vault_recover,
            vault_lock,
            vault_touch,
            vault_list,
            vault_reveal,
            vault_copy,
            vault_upsert,
            vault_delete,
            vault_change_password,
            vault_new_recovery_key,
            vault_export,
            vault_import,
            generate_password,
            save_recovery_kit,
            copy_text,
            tasks_day,
            tasks_roll_over,
            tasks_add,
            tasks_update,
            tasks_delete,
            tasks_reorder,
            tasks_set_notes,
            tasks_history,
            repos_list,
            repos_add,
            repos_remove,
            repos_rename,
            repos_refresh,
            repos_activity,
            notes_list,
            note_read,
            note_create,
            note_save,
            note_delete,
            layout_get,
            layout_save,
            open_path,
            open_url,
            app_info,
            settings_get,
            settings_set,
            agent_token_status,
            agent_token_set,
            agent_connect,
            agent_disconnect,
            agent_info,
            agent_new_session,
            agent_load_session,
            agent_authenticate,
            agent_prompt,
            agent_cancel,
            agent_permission,
            agent_set_mode,
            chats_list,
            chat_get,
            chat_save,
            chat_delete,
        ])
        .build(tauri::generate_context!())
        .expect("error while building Dev Diary")
        .run(|app, event| {
            if let tauri::RunEvent::Exit = event {
                if let Some(state) = app.try_state::<Arc<AppState>>() {
                    if let Some(c) = state.agent.lock().unwrap().take() {
                        c.shutdown();
                    }
                    state.vault.lock();
                }
            }
        });
}
