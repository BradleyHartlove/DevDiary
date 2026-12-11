use serde::Serialize;

#[derive(Debug, thiserror::Error)]
pub enum AppError {
    #[error("{0}")]
    Io(#[from] std::io::Error),
    #[error("{0}")]
    Json(#[from] serde_json::Error),
    #[error("The vault is locked")]
    VaultLocked,
    #[error("No vault has been set up yet")]
    VaultMissing,
    #[error("A vault already exists")]
    VaultExists,
    #[error("Wrong password")]
    WrongPassword,
    #[error("That recovery key doesn't match this vault")]
    WrongRecoveryKey,
    #[error("The vault file is damaged or was written by a newer version")]
    VaultCorrupt,
    #[error("Not found: {0}")]
    NotFound(String),
    #[error("{0}")]
    Invalid(String),
    #[error("{0}")]
    Agent(String),
}

pub type AppResult<T> = Result<T, AppError>;

/// Tauri commands return errors to the frontend as a plain message string.
impl Serialize for AppError {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&self.to_string())
    }
}
