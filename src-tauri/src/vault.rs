//! The secrets vault.
//!
//! Design (deliberately simple, see docs/ARCHITECTURE.md):
//! - A random 256-bit data key (DEK) encrypts the entries with XChaCha20-Poly1305.
//! - The DEK is stored twice, wrapped by two key-encryption keys:
//!   - one derived from the master password with Argon2id,
//!   - one derived from the recovery key with HKDF-SHA256 (the recovery key is
//!     128 random bits, so it needs no slow KDF).
//! - Either one unlocks the vault. Recovering with the recovery key lets the
//!   user pick a new password; the DEK, and so the entries, never change.
//! - The whole vault is a single JSON file that can be copied to another
//!   machine and opened there with the password or the recovery key.

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use argon2::{Algorithm, Argon2, Params, Version};
use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine;
use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use chrono::{DateTime, Utc};
use hkdf::Hkdf;
use rand::rngs::OsRng;
use rand::RngCore;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use zeroize::{Zeroize, Zeroizing};

use crate::error::{AppError, AppResult};

const FORMAT_VERSION: u32 = 1;
const AAD_DATA: &[u8] = b"devdiary/v1/data";
const AAD_PASSWORD_WRAP: &[u8] = b"devdiary/v1/dek/password";
const AAD_RECOVERY_WRAP: &[u8] = b"devdiary/v1/dek/recovery";
const HKDF_INFO_RECOVERY: &[u8] = b"devdiary/v1/recovery-kek";

// ---------------------------------------------------------------------------
// File format

#[derive(Clone, Serialize, Deserialize)]
struct Sealed {
    nonce: String,
    ct: String,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct KdfParams {
    alg: String,
    m_cost_kib: u32,
    t_cost: u32,
    p_cost: u32,
    salt: String,
}

impl KdfParams {
    fn new(m_cost_kib: u32, t_cost: u32) -> Self {
        KdfParams {
            alg: "argon2id".into(),
            m_cost_kib,
            t_cost,
            p_cost: 1,
            salt: B64.encode(random_bytes::<16>()),
        }
    }

    /// The defaults for real vaults: 64 MiB, 3 passes. About half a second on a laptop.
    pub fn standard() -> Self {
        Self::new(64 * 1024, 3)
    }

    /// Cheap parameters, for tests only.
    #[cfg(test)]
    pub fn insecure_fast() -> Self {
        Self::new(256, 1)
    }
}

#[derive(Clone, Serialize, Deserialize)]
struct RecoveryWrap {
    salt: String,
    sealed: Sealed,
}

#[derive(Clone, Serialize, Deserialize)]
struct VaultFile {
    format: String,
    version: u32,
    kdf: KdfParams,
    password_wrap: Sealed,
    recovery_wrap: RecoveryWrap,
    data: Sealed,
    created_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
}

// ---------------------------------------------------------------------------
// Entries

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum EntryKind {
    Login,
    Token,
    Secret,
    Note,
}

#[derive(Clone, Serialize, Deserialize, Zeroize)]
#[zeroize(drop)]
pub struct Entry {
    #[zeroize(skip)]
    pub id: String,
    #[zeroize(skip)]
    pub kind: EntryKind,
    pub title: String,
    pub username: String,
    pub secret: String,
    pub url: String,
    pub notes: String,
    pub tags: Vec<String>,
    #[zeroize(skip)]
    pub favorite: bool,
    #[zeroize(skip)]
    pub created_at: DateTime<Utc>,
    #[zeroize(skip)]
    pub updated_at: DateTime<Utc>,
}

/// What the UI gets when it lists entries: everything except the secret.
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EntrySummary {
    pub id: String,
    pub kind: EntryKind,
    pub title: String,
    pub username: String,
    pub url: String,
    pub notes: String,
    pub tags: Vec<String>,
    pub favorite: bool,
    pub has_secret: bool,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

impl From<&Entry> for EntrySummary {
    fn from(e: &Entry) -> Self {
        EntrySummary {
            id: e.id.clone(),
            kind: e.kind,
            title: e.title.clone(),
            username: e.username.clone(),
            url: e.url.clone(),
            notes: e.notes.clone(),
            tags: e.tags.clone(),
            favorite: e.favorite,
            has_secret: !e.secret.is_empty(),
            created_at: e.created_at,
            updated_at: e.updated_at,
        }
    }
}

/// An entry as the UI sends it to create or update. `secret: None` on an
/// update keeps the stored secret, so the UI never has to read it back.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EntryInput {
    pub id: Option<String>,
    pub kind: EntryKind,
    pub title: String,
    #[serde(default)]
    pub username: String,
    pub secret: Option<String>,
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub notes: String,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub favorite: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VaultStatus {
    pub exists: bool,
    pub unlocked: bool,
    pub entry_count: Option<usize>,
}

// ---------------------------------------------------------------------------
// The vault

#[allow(clippy::large_enum_variant)] // one instance, lives for the whole session
enum State {
    Locked,
    Unlocked {
        dek: Zeroizing<[u8; 32]>,
        file: VaultFile,
        entries: Vec<Entry>,
        last_used: Instant,
    },
}

pub struct Vault {
    path: PathBuf,
    state: Mutex<State>,
}

impl Vault {
    pub fn new(path: PathBuf) -> Self {
        Vault {
            path,
            state: Mutex::new(State::Locked),
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn status(&self) -> VaultStatus {
        let st = self.state.lock().unwrap();
        match &*st {
            State::Locked => VaultStatus {
                exists: self.path.exists(),
                unlocked: false,
                entry_count: None,
            },
            State::Unlocked { entries, .. } => VaultStatus {
                exists: true,
                unlocked: true,
                entry_count: Some(entries.len()),
            },
        }
    }

    /// Creates a new, empty vault and leaves it unlocked. Returns the recovery key,
    /// which is shown to the user once and never stored.
    pub fn create(&self, password: &str, kdf: KdfParams) -> AppResult<String> {
        if self.path.exists() {
            return Err(AppError::VaultExists);
        }
        check_password(password)?;
        let dek = Zeroizing::new(random_bytes::<32>());
        let (recovery_key, recovery_wrap) = new_recovery_wrap(&dek)?;
        let password_kek = derive_password_kek(password, &kdf)?;
        let now = Utc::now();
        let file = VaultFile {
            format: "dev-diary-vault".into(),
            version: FORMAT_VERSION,
            password_wrap: seal(&password_kek, &dek[..], AAD_PASSWORD_WRAP)?,
            kdf,
            recovery_wrap,
            data: seal(&dek, b"[]", AAD_DATA)?,
            created_at: now,
            updated_at: now,
        };
        write_atomic(&self.path, &serde_json::to_vec_pretty(&file)?)?;
        *self.state.lock().unwrap() = State::Unlocked {
            dek,
            file,
            entries: Vec::new(),
            last_used: Instant::now(),
        };
        Ok(recovery_key)
    }

    pub fn unlock(&self, password: &str) -> AppResult<()> {
        let file = self.read_file()?;
        let kek = derive_password_kek(password, &file.kdf)?;
        let dek = open_dek(&kek, &file.password_wrap, AAD_PASSWORD_WRAP)
            .map_err(|_| AppError::WrongPassword)?;
        self.finish_unlock(dek, file)
    }

    /// Opens the vault with the recovery key and replaces the master password.
    pub fn recover(&self, recovery_key: &str, new_password: &str, kdf: KdfParams) -> AppResult<()> {
        check_password(new_password)?;
        let file = self.read_file()?;
        let secret = parse_recovery_key(recovery_key)?;
        let kek = derive_recovery_kek(&secret[..], &file.recovery_wrap.salt)?;
        let dek = open_dek(&kek, &file.recovery_wrap.sealed, AAD_RECOVERY_WRAP)
            .map_err(|_| AppError::WrongRecoveryKey)?;
        self.finish_unlock(dek, file)?;
        self.set_password(new_password, kdf)
    }

    fn finish_unlock(&self, dek: Zeroizing<[u8; 32]>, file: VaultFile) -> AppResult<()> {
        let mut plain =
            Zeroizing::new(open(&dek, &file.data, AAD_DATA).map_err(|_| AppError::VaultCorrupt)?);
        let entries: Vec<Entry> =
            serde_json::from_slice(&plain).map_err(|_| AppError::VaultCorrupt)?;
        plain.zeroize();
        *self.state.lock().unwrap() = State::Unlocked {
            dek,
            file,
            entries,
            last_used: Instant::now(),
        };
        Ok(())
    }

    pub fn lock(&self) {
        *self.state.lock().unwrap() = State::Locked;
    }

    /// Locks the vault if it has not been used for `idle`. Returns true if it locked.
    pub fn lock_if_idle(&self, idle: Duration) -> bool {
        let mut st = self.state.lock().unwrap();
        if let State::Unlocked { last_used, .. } = &*st {
            if last_used.elapsed() >= idle {
                *st = State::Locked;
                return true;
            }
        }
        false
    }

    pub fn touch(&self) {
        if let State::Unlocked { last_used, .. } = &mut *self.state.lock().unwrap() {
            *last_used = Instant::now();
        }
    }

    pub fn list(&self) -> AppResult<Vec<EntrySummary>> {
        self.with_unlocked(|_, _, entries| {
            let mut out: Vec<EntrySummary> = entries.iter().map(EntrySummary::from).collect();
            out.sort_by(|a, b| {
                b.favorite
                    .cmp(&a.favorite)
                    .then_with(|| a.title.to_lowercase().cmp(&b.title.to_lowercase()))
            });
            Ok(out)
        })
    }

    pub fn secret(&self, id: &str) -> AppResult<Zeroizing<String>> {
        self.with_unlocked(|_, _, entries| {
            entries
                .iter()
                .find(|e| e.id == id)
                .map(|e| Zeroizing::new(e.secret.clone()))
                .ok_or_else(|| AppError::NotFound("entry".into()))
        })
    }

    pub fn upsert(&self, input: EntryInput) -> AppResult<EntrySummary> {
        if input.title.trim().is_empty() {
            return Err(AppError::Invalid("Give the entry a title".into()));
        }
        let now = Utc::now();
        let summary = self.with_unlocked(|_, _, entries| {
            let tags: Vec<String> = input
                .tags
                .iter()
                .map(|t| t.trim().to_string())
                .filter(|t| !t.is_empty())
                .collect();
            if let Some(id) = &input.id {
                let e = entries
                    .iter_mut()
                    .find(|e| &e.id == id)
                    .ok_or_else(|| AppError::NotFound("entry".into()))?;
                e.kind = input.kind;
                e.title = input.title.trim().to_string();
                e.username = input.username.clone();
                if let Some(s) = &input.secret {
                    e.secret = s.clone();
                }
                e.url = input.url.clone();
                e.notes = input.notes.clone();
                e.tags = tags;
                e.favorite = input.favorite;
                e.updated_at = now;
                Ok(EntrySummary::from(&*e))
            } else {
                let e = Entry {
                    id: uuid::Uuid::new_v4().to_string(),
                    kind: input.kind,
                    title: input.title.trim().to_string(),
                    username: input.username.clone(),
                    secret: input.secret.clone().unwrap_or_default(),
                    url: input.url.clone(),
                    notes: input.notes.clone(),
                    tags,
                    favorite: input.favorite,
                    created_at: now,
                    updated_at: now,
                };
                let s = EntrySummary::from(&e);
                entries.push(e);
                Ok(s)
            }
        })?;
        self.save()?;
        Ok(summary)
    }

    pub fn delete(&self, id: &str) -> AppResult<()> {
        self.with_unlocked(|_, _, entries| {
            let before = entries.len();
            entries.retain(|e| e.id != id);
            if entries.len() == before {
                return Err(AppError::NotFound("entry".into()));
            }
            Ok(())
        })?;
        self.save()
    }

    pub fn change_password(
        &self,
        current: &str,
        new_password: &str,
        kdf: KdfParams,
    ) -> AppResult<()> {
        check_password(new_password)?;
        self.verify_password(current)?;
        self.set_password(new_password, kdf)
    }

    /// Issues a new recovery key; the old one stops working.
    pub fn regenerate_recovery_key(&self, password: &str) -> AppResult<String> {
        self.verify_password(password)?;
        let key = self.with_unlocked(|dek, file, _| {
            let (key, wrap) = new_recovery_wrap(dek)?;
            file.recovery_wrap = wrap;
            Ok(key)
        })?;
        self.save()?;
        Ok(key)
    }

    /// Copies the encrypted vault file somewhere else (a backup).
    pub fn export_to(&self, dest: &Path) -> AppResult<()> {
        if !self.path.exists() {
            return Err(AppError::VaultMissing);
        }
        std::fs::copy(&self.path, dest)?;
        Ok(())
    }

    /// Replaces the vault with a backup file. The current vault, if any, is kept
    /// next to it as `vault.replaced-<time>.json`.
    pub fn import_from(&self, src: &Path) -> AppResult<()> {
        let bytes = std::fs::read(src)?;
        let file: VaultFile = serde_json::from_slice(&bytes).map_err(|_| AppError::VaultCorrupt)?;
        if file.format != "dev-diary-vault" || file.version > FORMAT_VERSION {
            return Err(AppError::VaultCorrupt);
        }
        if self.path.exists() {
            let stamp = Utc::now().format("%Y%m%d-%H%M%S");
            let keep = self
                .path
                .with_file_name(format!("vault.replaced-{stamp}.json"));
            std::fs::rename(&self.path, keep)?;
        }
        write_atomic(&self.path, &bytes)?;
        self.lock();
        Ok(())
    }

    // -- internals --

    fn verify_password(&self, password: &str) -> AppResult<()> {
        let file = self.with_unlocked(|_, file, _| Ok(file.clone()))?;
        let kek = derive_password_kek(password, &file.kdf)?;
        open_dek(&kek, &file.password_wrap, AAD_PASSWORD_WRAP)
            .map_err(|_| AppError::WrongPassword)?;
        Ok(())
    }

    fn set_password(&self, password: &str, kdf: KdfParams) -> AppResult<()> {
        let kek = derive_password_kek(password, &kdf)?;
        self.with_unlocked(|dek, file, _| {
            file.password_wrap = seal(&kek, &dek[..], AAD_PASSWORD_WRAP)?;
            file.kdf = kdf.clone();
            Ok(())
        })?;
        self.save()
    }

    fn with_unlocked<T>(
        &self,
        f: impl FnOnce(&Zeroizing<[u8; 32]>, &mut VaultFile, &mut Vec<Entry>) -> AppResult<T>,
    ) -> AppResult<T> {
        let mut st = self.state.lock().unwrap();
        match &mut *st {
            State::Locked => Err(AppError::VaultLocked),
            State::Unlocked {
                dek,
                file,
                entries,
                last_used,
            } => {
                *last_used = Instant::now();
                f(dek, file, entries)
            }
        }
    }

    fn save(&self) -> AppResult<()> {
        let bytes = self.with_unlocked(|dek, file, entries| {
            let plain = Zeroizing::new(serde_json::to_vec(entries)?);
            file.data = seal(dek, &plain, AAD_DATA)?;
            file.updated_at = Utc::now();
            Ok(serde_json::to_vec_pretty(file)?)
        })?;
        write_atomic(&self.path, &bytes)
    }

    fn read_file(&self) -> AppResult<VaultFile> {
        if !self.path.exists() {
            return Err(AppError::VaultMissing);
        }
        let bytes = std::fs::read(&self.path)?;
        let file: VaultFile = serde_json::from_slice(&bytes).map_err(|_| AppError::VaultCorrupt)?;
        if file.version > FORMAT_VERSION {
            return Err(AppError::VaultCorrupt);
        }
        Ok(file)
    }
}

// ---------------------------------------------------------------------------
// Crypto helpers

fn check_password(p: &str) -> AppResult<()> {
    if p.chars().count() < 8 {
        return Err(AppError::Invalid(
            "Use at least 8 characters for the master password".into(),
        ));
    }
    Ok(())
}

fn random_bytes<const N: usize>() -> [u8; N] {
    let mut b = [0u8; N];
    OsRng.fill_bytes(&mut b);
    b
}

fn derive_password_kek(password: &str, kdf: &KdfParams) -> AppResult<Zeroizing<[u8; 32]>> {
    if kdf.alg != "argon2id" {
        return Err(AppError::VaultCorrupt);
    }
    let salt = B64.decode(&kdf.salt).map_err(|_| AppError::VaultCorrupt)?;
    let params = Params::new(kdf.m_cost_kib, kdf.t_cost, kdf.p_cost, Some(32))
        .map_err(|_| AppError::VaultCorrupt)?;
    let mut out = Zeroizing::new([0u8; 32]);
    Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
        .hash_password_into(password.as_bytes(), &salt, &mut out[..])
        .map_err(|_| AppError::VaultCorrupt)?;
    Ok(out)
}

fn derive_recovery_kek(secret: &[u8], salt_b64: &str) -> AppResult<Zeroizing<[u8; 32]>> {
    let salt = B64.decode(salt_b64).map_err(|_| AppError::VaultCorrupt)?;
    let mut out = Zeroizing::new([0u8; 32]);
    Hkdf::<Sha256>::new(Some(&salt), secret)
        .expand(HKDF_INFO_RECOVERY, &mut out[..])
        .map_err(|_| AppError::VaultCorrupt)?;
    Ok(out)
}

fn new_recovery_wrap(dek: &[u8; 32]) -> AppResult<(String, RecoveryWrap)> {
    let secret = Zeroizing::new(random_bytes::<16>());
    let salt = B64.encode(random_bytes::<16>());
    let kek = derive_recovery_kek(&secret[..], &salt)?;
    let sealed = seal(&kek, &dek[..], AAD_RECOVERY_WRAP)?;
    Ok((format_recovery_key(&secret), RecoveryWrap { salt, sealed }))
}

fn seal(key: &[u8; 32], plain: &[u8], aad: &[u8]) -> AppResult<Sealed> {
    let cipher = XChaCha20Poly1305::new(key.into());
    let nonce = random_bytes::<24>();
    let ct = cipher
        .encrypt(XNonce::from_slice(&nonce), Payload { msg: plain, aad })
        .map_err(|_| AppError::Invalid("encryption failed".into()))?;
    Ok(Sealed {
        nonce: B64.encode(nonce),
        ct: B64.encode(ct),
    })
}

fn open(key: &[u8; 32], sealed: &Sealed, aad: &[u8]) -> Result<Vec<u8>, ()> {
    let nonce = B64.decode(&sealed.nonce).map_err(|_| ())?;
    let ct = B64.decode(&sealed.ct).map_err(|_| ())?;
    if nonce.len() != 24 {
        return Err(());
    }
    XChaCha20Poly1305::new(key.into())
        .decrypt(XNonce::from_slice(&nonce), Payload { msg: &ct, aad })
        .map_err(|_| ())
}

fn open_dek(kek: &[u8; 32], sealed: &Sealed, aad: &[u8]) -> Result<Zeroizing<[u8; 32]>, ()> {
    let plain = Zeroizing::new(open(kek, sealed, aad)?);
    let arr: [u8; 32] = plain.as_slice().try_into().map_err(|_| ())?;
    Ok(Zeroizing::new(arr))
}

fn write_atomic(path: &Path, bytes: &[u8]) -> AppResult<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, bytes)?;
    std::fs::rename(&tmp, path)?;
    Ok(())
}

// ---------------------------------------------------------------------------
// Recovery key encoding
//
// 16 random bytes plus a 4-byte SHA-256 checksum = 160 bits, written as 32
// Crockford base32 characters in 8 groups of 4. The checksum lets us tell a
// typo ("check the key") apart from a key for a different vault.

const CROCKFORD: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";

fn format_recovery_key(secret: &[u8; 16]) -> String {
    let mut bytes = [0u8; 20];
    bytes[..16].copy_from_slice(secret);
    bytes[16..].copy_from_slice(&Sha256::digest(secret)[..4]);
    let mut chars = String::with_capacity(39);
    let mut buffer: u64 = 0;
    let mut bits = 0;
    let mut n = 0;
    for b in bytes {
        buffer = (buffer << 8) | b as u64;
        bits += 8;
        while bits >= 5 {
            bits -= 5;
            if n > 0 && n % 4 == 0 {
                chars.push('-');
            }
            chars.push(CROCKFORD[((buffer >> bits) & 31) as usize] as char);
            n += 1;
        }
    }
    bytes.zeroize();
    chars
}

fn parse_recovery_key(input: &str) -> AppResult<Zeroizing<[u8; 16]>> {
    let mut buffer: u64 = 0;
    let mut bits = 0;
    let mut out = Zeroizing::new(Vec::with_capacity(20));
    for c in input.chars() {
        let c = match c.to_ascii_uppercase() {
            '-' | ' ' | '\n' | '\r' | '\t' => continue,
            'O' => '0',
            'I' | 'L' => '1',
            c => c,
        };
        let v = CROCKFORD
            .iter()
            .position(|&x| x as char == c)
            .ok_or_else(|| AppError::Invalid(format!("'{c}' can't appear in a recovery key")))?;
        buffer = (buffer << 5) | v as u64;
        bits += 5;
        if bits >= 8 {
            bits -= 8;
            out.push(((buffer >> bits) & 0xff) as u8);
        }
    }
    if out.len() != 20 {
        return Err(AppError::Invalid(
            "A recovery key has 32 characters (8 groups of 4) — check it's complete".into(),
        ));
    }
    if Sha256::digest(&out[..16])[..4] != out[16..] {
        return Err(AppError::Invalid(
            "That recovery key has a typo in it — check each group".into(),
        ));
    }
    let mut secret = Zeroizing::new([0u8; 16]);
    secret.copy_from_slice(&out[..16]);
    Ok(secret)
}

// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    fn fresh() -> (tempfile::TempDir, Vault) {
        let dir = tempfile::tempdir().unwrap();
        let v = Vault::new(dir.path().join("vault.json"));
        (dir, v)
    }

    fn login(title: &str, secret: &str) -> EntryInput {
        EntryInput {
            id: None,
            kind: EntryKind::Login,
            title: title.into(),
            username: "me".into(),
            secret: Some(secret.into()),
            url: String::new(),
            notes: String::new(),
            tags: vec![],
            favorite: false,
        }
    }

    #[test]
    fn create_lock_unlock_roundtrip() {
        let (_d, v) = fresh();
        v.create("correct horse", KdfParams::insecure_fast())
            .unwrap();
        let e = v.upsert(login("GitHub", "ghp_123")).unwrap();
        v.lock();
        assert!(matches!(v.list(), Err(AppError::VaultLocked)));
        assert!(matches!(
            v.unlock("wrong password"),
            Err(AppError::WrongPassword)
        ));
        v.unlock("correct horse").unwrap();
        assert_eq!(&*v.secret(&e.id).unwrap(), "ghp_123");
        let raw = std::fs::read_to_string(v.path()).unwrap();
        assert!(
            !raw.contains("ghp_123"),
            "secrets must not be stored in the clear"
        );
        assert!(!raw.contains("GitHub"), "titles are encrypted too");
    }

    #[test]
    fn recovery_resets_password_and_keeps_entries() {
        let (_d, v) = fresh();
        let key = v
            .create("first password", KdfParams::insecure_fast())
            .unwrap();
        let e = v.upsert(login("AWS", "AKIA...")).unwrap();
        v.lock();
        // Users type keys sloppily: lowercase, spaces, O for 0.
        let sloppy = key.to_lowercase().replace('-', " ").replace('0', "o");
        v.recover(&sloppy, "second password", KdfParams::insecure_fast())
            .unwrap();
        v.lock();
        assert!(matches!(
            v.unlock("first password"),
            Err(AppError::WrongPassword)
        ));
        v.unlock("second password").unwrap();
        assert_eq!(&*v.secret(&e.id).unwrap(), "AKIA...");
    }

    #[test]
    fn recovery_key_typos_and_wrong_keys_are_told_apart() {
        let (_d, v) = fresh();
        let key = v
            .create("first password", KdfParams::insecure_fast())
            .unwrap();
        v.lock();
        let mut typo: Vec<char> = key.chars().collect();
        typo[0] = if typo[0] == 'A' { 'B' } else { 'A' };
        let typo: String = typo.into_iter().collect();
        match v.recover(&typo, "another password", KdfParams::insecure_fast()) {
            Err(AppError::Invalid(m)) => assert!(m.contains("typo")),
            other => panic!("expected a typo error, got {:?}", other.err()),
        }
        let (_d2, other_vault) = fresh();
        let other_key = other_vault
            .create("x-password", KdfParams::insecure_fast())
            .unwrap();
        assert!(matches!(
            v.recover(&other_key, "another password", KdfParams::insecure_fast()),
            Err(AppError::WrongRecoveryKey)
        ));
        assert!(matches!(
            v.recover("ABCD", "another password", KdfParams::insecure_fast()),
            Err(AppError::Invalid(_))
        ));
    }

    #[test]
    fn regenerating_the_recovery_key_revokes_the_old_one() {
        let (_d, v) = fresh();
        let old = v
            .create("password one", KdfParams::insecure_fast())
            .unwrap();
        let new = v.regenerate_recovery_key("password one").unwrap();
        assert_ne!(old, new);
        v.lock();
        assert!(matches!(
            v.recover(&old, "password two", KdfParams::insecure_fast()),
            Err(AppError::WrongRecoveryKey)
        ));
        v.recover(&new, "password two", KdfParams::insecure_fast())
            .unwrap();
    }

    #[test]
    fn update_without_secret_keeps_it() {
        let (_d, v) = fresh();
        v.create("password one", KdfParams::insecure_fast())
            .unwrap();
        let e = v.upsert(login("Stripe", "sk_live_x")).unwrap();
        let mut edit = login("Stripe (prod)", "");
        edit.id = Some(e.id.clone());
        edit.secret = None;
        v.upsert(edit).unwrap();
        assert_eq!(&*v.secret(&e.id).unwrap(), "sk_live_x");
        assert_eq!(v.list().unwrap()[0].title, "Stripe (prod)");
    }

    #[test]
    fn export_and_import_move_a_vault_between_machines() {
        let (_d, v) = fresh();
        let key = v
            .create("password one", KdfParams::insecure_fast())
            .unwrap();
        let e = v.upsert(login("npm", "npm_tok")).unwrap();
        let (d2, other) = fresh();
        let backup = d2.path().join("backup.json");
        v.export_to(&backup).unwrap();
        other.import_from(&backup).unwrap();
        other
            .recover(&key, "new machine pw", KdfParams::insecure_fast())
            .unwrap();
        assert_eq!(&*other.secret(&e.id).unwrap(), "npm_tok");
    }

    #[test]
    fn idle_lock() {
        let (_d, v) = fresh();
        v.create("password one", KdfParams::insecure_fast())
            .unwrap();
        assert!(!v.lock_if_idle(Duration::from_secs(60)));
        assert!(v.lock_if_idle(Duration::ZERO));
        assert!(!v.status().unlocked);
    }
}
