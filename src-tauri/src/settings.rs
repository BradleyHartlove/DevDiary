use std::path::PathBuf;
use std::sync::Mutex;

use serde::{Deserialize, Serialize};

use crate::error::AppResult;

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct AgentProfile {
    pub id: String,
    pub name: String,
    pub kind: AgentKind,
    /// `Command`: the program that speaks ACP over stdin/stdout.
    pub command: String,
    pub args: Vec<String>,
    pub env: Vec<EnvVar>,
    /// `Remote`: the agent's ACP WebSocket (`wss://…/api/v1/deployments/<id>/acp`).
    /// Its token is kept in the system keychain (see `tokens`), not here.
    pub url: String,
}

/// How Dev Diary reaches the agent.
#[derive(Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum AgentKind {
    /// A program on this machine, spoken to over stdin/stdout.
    #[default]
    Command,
    /// An agent behind a WebSocket, such as a zip-ties deployment.
    Remote,
}

impl Default for AgentProfile {
    fn default() -> Self {
        AgentProfile {
            id: uuid::Uuid::new_v4().to_string(),
            name: "New agent".into(),
            kind: AgentKind::Command,
            command: String::new(),
            args: vec![],
            env: vec![],
            url: String::new(),
        }
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub struct EnvVar {
    pub name: String,
    pub value: String,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Settings {
    /// Lock the vault after this many idle minutes (0 = never).
    pub auto_lock_minutes: u32,
    /// Clear a copied secret from the clipboard after this many seconds (0 = never).
    pub clipboard_clear_seconds: u32,
    pub theme: String,
    pub agents: Vec<AgentProfile>,
    pub default_agent: Option<String>,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            auto_lock_minutes: 15,
            clipboard_clear_seconds: 30,
            theme: "system".into(),
            agents: vec![
                AgentProfile {
                    id: "claude-agent-acp".into(),
                    name: "Claude (claude-agent-acp)".into(),
                    command: "claude-agent-acp".into(),
                    ..Default::default()
                },
                AgentProfile {
                    id: "gemini-cli".into(),
                    name: "Gemini CLI".into(),
                    command: "gemini".into(),
                    args: vec!["--experimental-acp".into()],
                    ..Default::default()
                },
            ],
            default_agent: Some("claude-agent-acp".into()),
        }
    }
}

pub struct SettingsStore {
    path: PathBuf,
    current: Mutex<Settings>,
}

impl SettingsStore {
    pub fn load(path: PathBuf) -> Self {
        let current = std::fs::read(&path)
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        SettingsStore {
            path,
            current: Mutex::new(current),
        }
    }

    pub fn get(&self) -> Settings {
        self.current.lock().unwrap().clone()
    }

    pub fn set(&self, s: Settings) -> AppResult<()> {
        std::fs::write(&self.path, serde_json::to_vec_pretty(&s)?)?;
        *self.current.lock().unwrap() = s;
        Ok(())
    }
}
