//! Chat transcripts, one JSON file per chat in `<app data>/chats/`.
//!
//! The UI builds the transcript from the agent's updates and saves it here;
//! the backend only stores it. Kept outside the workspace: it's the app's
//! record of the conversation, not something the agent edits.

use std::path::PathBuf;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::error::{AppError, AppResult};

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Chat {
    pub id: String,
    pub title: String,
    pub profile_id: Option<String>,
    /// The agent's session id, used to resume with `session/load`.
    pub session_id: Option<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    /// Transcript items, in the UI's own format.
    pub items: Vec<Value>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatSummary {
    pub id: String,
    pub title: String,
    pub profile_id: Option<String>,
    pub session_id: Option<String>,
    pub updated_at: DateTime<Utc>,
}

pub struct Chats {
    dir: PathBuf,
}

impl Chats {
    pub fn new(dir: PathBuf) -> Self {
        Chats { dir }
    }

    fn file(&self, id: &str) -> AppResult<PathBuf> {
        if id.is_empty() || !id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
            return Err(AppError::Invalid("bad chat id".into()));
        }
        Ok(self.dir.join(format!("{id}.json")))
    }

    pub fn list(&self) -> AppResult<Vec<ChatSummary>> {
        let mut out = Vec::new();
        if !self.dir.exists() {
            return Ok(out);
        }
        for entry in std::fs::read_dir(&self.dir)? {
            let path = entry?.path();
            if path.extension().and_then(|e| e.to_str()) != Some("json") {
                continue;
            }
            if let Ok(chat) = serde_json::from_slice::<Chat>(&std::fs::read(&path)?) {
                out.push(ChatSummary {
                    id: chat.id,
                    title: chat.title,
                    profile_id: chat.profile_id,
                    session_id: chat.session_id,
                    updated_at: chat.updated_at,
                });
            }
        }
        out.sort_by_key(|c| std::cmp::Reverse(c.updated_at));
        Ok(out)
    }

    pub fn get(&self, id: &str) -> AppResult<Chat> {
        let bytes = std::fs::read(self.file(id)?).map_err(|_| AppError::NotFound("chat".into()))?;
        Ok(serde_json::from_slice(&bytes)?)
    }

    pub fn save(&self, chat: &Chat) -> AppResult<()> {
        std::fs::create_dir_all(&self.dir)?;
        std::fs::write(self.file(&chat.id)?, serde_json::to_vec(chat)?)?;
        Ok(())
    }

    pub fn delete(&self, id: &str) -> AppResult<()> {
        let f = self.file(id)?;
        if f.exists() {
            std::fs::remove_file(f)?;
        }
        Ok(())
    }
}
