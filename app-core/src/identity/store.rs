//! Where my identity secret is kept between launches.
//!
//! * [`KeychainStore`]: the OS store (Windows Credential Manager, macOS
//!   Keychain, Linux Secret Service). The default.
//! * [`SealedFileStore`]: a password-sealed file, for Linux machines with no
//!   Secret Service. The UI must warn the user when this one is in use.
//! * [`MemoryStore`]: tests only.

use super::KEY_LEN;
use super::sealed::{self, KdfParams, SealedError};
use std::path::PathBuf;
use std::sync::Mutex;
use zeroize::Zeroizing;

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("OS keychain unavailable: {0}")]
    KeychainUnavailable(String),
    #[error("OS keychain error: {0}")]
    Keychain(String),
    #[error("stored key is corrupt")]
    Corrupt,
    #[error(transparent)]
    Sealed(#[from] SealedError),
    #[error(transparent)]
    Io(#[from] std::io::Error),
    #[error("random number generator failed: {0}")]
    Random(String),
}

pub trait KeyStore {
    /// The saved secret, or `None` if nothing has been saved yet.
    fn load(&self) -> Result<Option<Zeroizing<[u8; KEY_LEN]>>, StoreError>;
    fn save(&self, secret: &[u8; KEY_LEN]) -> Result<(), StoreError>;
}

fn to_key(bytes: &[u8]) -> Result<Zeroizing<[u8; KEY_LEN]>, StoreError> {
    let array: [u8; KEY_LEN] = bytes.try_into().map_err(|_| StoreError::Corrupt)?;
    Ok(Zeroizing::new(array))
}

/// The OS credential store.
pub struct KeychainStore {
    service: String,
    account: String,
}

impl Default for KeychainStore {
    fn default() -> Self {
        Self::new("my-message", "identity-ed25519")
    }
}

impl KeychainStore {
    pub fn new(service: &str, account: &str) -> Self {
        Self {
            service: service.into(),
            account: account.into(),
        }
    }

    fn entry(&self) -> Result<keyring::Entry, StoreError> {
        keyring::Entry::new(&self.service, &self.account).map_err(classify)
    }

    /// Whether the OS store can be used at all. On Linux without a running
    /// Secret Service this is `false`, and the app falls back to
    /// [`SealedFileStore`].
    pub fn is_available(&self) -> bool {
        match self.entry().and_then(|e| e.get_secret().map_err(classify)) {
            Ok(_) => true,
            Err(StoreError::KeychainUnavailable(_)) => false,
            // Nothing saved yet, or a readable but odd entry: the store works.
            Err(_) => true,
        }
    }

    /// Remove the saved secret. Used by tests and by "reset identity".
    pub fn delete(&self) -> Result<(), StoreError> {
        match self.entry()?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(e) => Err(classify(e)),
        }
    }
}

fn classify(e: keyring::Error) -> StoreError {
    match e {
        keyring::Error::NoStorageAccess(_) | keyring::Error::NoDefaultStore => {
            StoreError::KeychainUnavailable(e.to_string())
        }
        keyring::Error::PlatformFailure(_) => StoreError::KeychainUnavailable(e.to_string()),
        other => StoreError::Keychain(other.to_string()),
    }
}

impl KeyStore for KeychainStore {
    fn load(&self) -> Result<Option<Zeroizing<[u8; KEY_LEN]>>, StoreError> {
        match self.entry()?.get_secret() {
            Ok(bytes) => to_key(&Zeroizing::new(bytes)).map(Some),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(e) => Err(classify(e)),
        }
    }

    fn save(&self, secret: &[u8; KEY_LEN]) -> Result<(), StoreError> {
        self.entry()?.set_secret(secret).map_err(classify)
    }
}

/// A password-sealed file (Linux fallback).
pub struct SealedFileStore {
    path: PathBuf,
    password: Zeroizing<String>,
    params: KdfParams,
}

impl SealedFileStore {
    pub fn new(path: impl Into<PathBuf>, password: &str) -> Self {
        Self::with_params(path, password, KdfParams::DEFAULT)
    }

    pub fn with_params(path: impl Into<PathBuf>, password: &str, params: KdfParams) -> Self {
        Self {
            path: path.into(),
            password: Zeroizing::new(password.to_owned()),
            params,
        }
    }
}

impl KeyStore for SealedFileStore {
    fn load(&self) -> Result<Option<Zeroizing<[u8; KEY_LEN]>>, StoreError> {
        let blob = match std::fs::read(&self.path) {
            Ok(b) => b,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e.into()),
        };
        let plain = sealed::open(&blob, &self.password)?;
        to_key(&plain).map(Some)
    }

    fn save(&self, secret: &[u8; KEY_LEN]) -> Result<(), StoreError> {
        let blob = sealed::seal(secret, &self.password, self.params)?;
        if let Some(dir) = self.path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        // Write then rename, so a crash never leaves a half-written key file.
        let tmp = self.path.with_extension("tmp");
        write_private(&tmp, &blob)?;
        std::fs::rename(&tmp, &self.path)?;
        Ok(())
    }
}

#[cfg(unix)]
fn write_private(path: &std::path::Path, data: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    let mut f = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(path)?;
    f.write_all(data)?;
    f.sync_all()
}

#[cfg(not(unix))]
fn write_private(path: &std::path::Path, data: &[u8]) -> std::io::Result<()> {
    std::fs::write(path, data)
}

/// In-memory store for tests.
#[derive(Default)]
pub struct MemoryStore(Mutex<Option<[u8; KEY_LEN]>>);

impl KeyStore for MemoryStore {
    fn load(&self) -> Result<Option<Zeroizing<[u8; KEY_LEN]>>, StoreError> {
        Ok(self.0.lock().expect("poisoned").map(Zeroizing::new))
    }

    fn save(&self, secret: &[u8; KEY_LEN]) -> Result<(), StoreError> {
        *self.0.lock().expect("poisoned") = Some(*secret);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::identity::{load_or_create, sealed::TEST_PARAMS};

    fn temp_path(name: &str) -> PathBuf {
        std::env::temp_dir()
            .join(format!("mymsg-test-{}-{name}", std::process::id()))
            .join("identity.sealed")
    }

    #[test]
    fn sealed_file_keeps_the_same_key_across_launches() {
        let path = temp_path("sealed");
        let _ = std::fs::remove_file(&path);
        let store = SealedFileStore::with_params(&path, "pw", TEST_PARAMS);
        let (first, created) = load_or_create(&store).unwrap();
        assert!(created);

        let reopened = SealedFileStore::with_params(&path, "pw", TEST_PARAMS);
        let (second, created) = load_or_create(&reopened).unwrap();
        assert!(!created);
        assert_eq!(first.public(), second.public());

        let wrong = SealedFileStore::with_params(&path, "nope", TEST_PARAMS);
        assert!(
            load_or_create(&wrong).is_err(),
            "wrong password must not create a new key"
        );
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    /// Talks to the real OS keychain, so it is not run by default
    /// (CI on Linux has no Secret Service). Run with `--ignored`.
    #[test]
    #[ignore = "uses the real OS keychain"]
    fn os_keychain_keeps_the_same_key_across_launches() {
        let account = format!("test-{}", std::process::id());
        let store = KeychainStore::new("my-message-test", &account);
        assert!(store.is_available());
        store.delete().unwrap();

        let (first, created) = load_or_create(&store).unwrap();
        assert!(created);
        let again = KeychainStore::new("my-message-test", &account);
        let (second, created) = load_or_create(&again).unwrap();
        assert!(!created);
        assert_eq!(first.public(), second.public());
        store.delete().unwrap();
        assert!(store.load().unwrap().is_none());
    }
}
