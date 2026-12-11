//! Access tokens for remote agents, kept in the system keychain (macOS
//! Keychain, Windows Credential Manager) rather than in `settings.json`.
//! One entry per agent profile, keyed by the profile id.

use zeroize::Zeroizing;

use crate::error::{AppError, AppResult};

const SERVICE: &str = "io.devdiary.desktop.agent-token";

/// Tests keep tokens in memory instead of the real keychain.
#[cfg(test)]
pub static TEST_TOKENS: std::sync::Mutex<Vec<(String, String)>> = std::sync::Mutex::new(Vec::new());

fn entry(profile_id: &str) -> AppResult<keyring::Entry> {
    keyring::Entry::new(SERVICE, profile_id).map_err(keychain_err)
}

fn keychain_err(e: keyring::Error) -> AppError {
    AppError::Invalid(format!("Couldn't use the system keychain: {e}"))
}

/// The profile's token, if one is saved.
pub fn get(profile_id: &str) -> AppResult<Option<Zeroizing<String>>> {
    #[cfg(test)]
    if let Some((_, t)) = TEST_TOKENS
        .lock()
        .unwrap()
        .iter()
        .find(|(id, _)| id == profile_id)
    {
        return Ok(Some(Zeroizing::new(t.clone())));
    }
    match entry(profile_id)?.get_password() {
        Ok(t) => Ok(Some(Zeroizing::new(t))),
        Err(keyring::Error::NoEntry) => Ok(None),
        Err(e) => Err(keychain_err(e)),
    }
}

/// Saves the profile's token, or removes it when `token` is empty.
pub fn set(profile_id: &str, token: &str) -> AppResult<()> {
    let token = token.trim();
    if token.is_empty() {
        return remove(profile_id);
    }
    entry(profile_id)?.set_password(token).map_err(keychain_err)
}

pub fn remove(profile_id: &str) -> AppResult<()> {
    match entry(profile_id)?.delete_credential() {
        Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
        Err(e) => Err(keychain_err(e)),
    }
}
