//! Who I am, and how I recognise who someone else is.
//!
//! * [`Identity`]: my Ed25519 key pair. The secret half lives in a [`KeyStore`].
//! * [`PublicId`]: anyone's public key, with the things the UI shows for it:
//!   [`Keyprint`] and [`PublicId::fingerprint`].
//! * [`verification_code`]: the 6-digit code two people compare out loud.
//!
//! The Noise static key is X25519 derived from the same Ed25519 secret (the
//! standard birational map), so the `pk` a peer announces over mDNS is enough
//! to check the static key it presents during the handshake.

mod keyprint;
mod sas;
pub mod sealed;
mod store;

pub use keyprint::{KEYPRINT_SIZE, Keyprint};
pub use sas::verification_code;
pub use store::{KeyStore, KeychainStore, MemoryStore, SealedFileStore, StoreError};

use ed25519_dalek::{Signature, Signer, SigningKey, Verifier, VerifyingKey};
use zeroize::Zeroizing;

/// Length of an Ed25519 secret or public key, in bytes.
pub const KEY_LEN: usize = 32;

/// My identity: an Ed25519 signing key.
///
/// `Debug` prints only the public key, so the secret cannot end up in logs.
pub struct Identity {
    signing: SigningKey,
}

impl Identity {
    /// Create a fresh identity from the OS random number generator.
    pub fn generate() -> Result<Self, getrandom::Error> {
        let mut secret = Zeroizing::new([0u8; KEY_LEN]);
        getrandom::fill(secret.as_mut())?;
        Ok(Self::from_secret(&secret))
    }

    /// Rebuild an identity from its 32-byte secret.
    pub fn from_secret(secret: &[u8; KEY_LEN]) -> Self {
        Self {
            signing: SigningKey::from_bytes(secret),
        }
    }

    /// The 32-byte secret, wiped from memory when the returned value drops.
    pub fn secret(&self) -> Zeroizing<[u8; KEY_LEN]> {
        Zeroizing::new(self.signing.to_bytes())
    }

    pub fn public(&self) -> PublicId {
        PublicId(self.signing.verifying_key())
    }

    pub fn sign(&self, message: &[u8]) -> [u8; 64] {
        self.signing.sign(message).to_bytes()
    }

    /// X25519 secret for the Noise handshake, derived from the Ed25519 secret
    /// (same conversion as libsodium's `crypto_sign_ed25519_sk_to_curve25519`).
    pub fn noise_static_secret(&self) -> Zeroizing<[u8; KEY_LEN]> {
        Zeroizing::new(self.signing.to_scalar_bytes())
    }
}

impl std::fmt::Debug for Identity {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Identity")
            .field("public", &self.public())
            .finish_non_exhaustive()
    }
}

/// Someone's public identity key. Peers are told apart by this, never by name or IP.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct PublicId(VerifyingKey);

/// The bytes were not a valid Ed25519 public key.
#[derive(Debug, thiserror::Error)]
#[error("invalid public key")]
pub struct InvalidPublicKey;

impl PublicId {
    pub fn from_bytes(bytes: &[u8; KEY_LEN]) -> Result<Self, InvalidPublicKey> {
        VerifyingKey::from_bytes(bytes)
            .map(Self)
            .map_err(|_| InvalidPublicKey)
    }

    pub fn as_bytes(&self) -> &[u8; KEY_LEN] {
        self.0.as_bytes()
    }

    pub fn verify(&self, message: &[u8], signature: &[u8; 64]) -> bool {
        self.0
            .verify(message, &Signature::from_bytes(signature))
            .is_ok()
    }

    /// X25519 public key this peer must present as its Noise static key.
    pub fn noise_static_public(&self) -> [u8; KEY_LEN] {
        self.0.to_montgomery().to_bytes()
    }

    /// Text fingerprint: 128 bits of a domain-separated BLAKE3 hash of the key,
    /// as 8 groups of 4 hex digits, e.g. `3F9A 0C21 …`.
    pub fn fingerprint(&self) -> String {
        let digest = blake3::derive_key("my-message identity fingerprint v1", self.as_bytes());
        digest[..16]
            .chunks(2)
            .map(|pair| format!("{:02X}{:02X}", pair[0], pair[1]))
            .collect::<Vec<_>>()
            .join(" ")
    }

    pub fn keyprint(&self) -> Keyprint {
        Keyprint::from_public(self)
    }
}

impl std::fmt::Debug for PublicId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "PublicId({})", self.fingerprint())
    }
}

/// Load my identity from `store`, or create and save one on first run.
///
/// Returns the identity and whether it was just created (the UI then shows
/// the first-run screens).
pub fn load_or_create(store: &dyn KeyStore) -> Result<(Identity, bool), StoreError> {
    if let Some(secret) = store.load()? {
        return Ok((Identity::from_secret(&secret), false));
    }
    let identity = Identity::generate().map_err(|e| StoreError::Random(e.to_string()))?;
    store.save(&identity.secret())?;
    Ok((identity, true))
}

/// Marks the payload of a backup file, so another sealed blob cannot be
/// restored as an identity by mistake.
const BACKUP_TAG: &[u8; 8] = b"MMKEYv1\0";

impl Identity {
    /// Backup file contents: the secret sealed with `password`.
    pub fn export_backup(&self, password: &str) -> Result<Vec<u8>, sealed::SealedError> {
        self.export_backup_with(password, sealed::KdfParams::DEFAULT)
    }

    fn export_backup_with(
        &self,
        password: &str,
        params: sealed::KdfParams,
    ) -> Result<Vec<u8>, sealed::SealedError> {
        let mut payload = Zeroizing::new(Vec::with_capacity(BACKUP_TAG.len() + KEY_LEN));
        payload.extend_from_slice(BACKUP_TAG);
        payload.extend_from_slice(self.secret().as_ref());
        sealed::seal(&payload, password, params)
    }

    /// Restore from a backup file. The caller saves the result to its [`KeyStore`].
    pub fn import_backup(blob: &[u8], password: &str) -> Result<Self, sealed::SealedError> {
        let payload = sealed::open(blob, password)?;
        let secret = payload
            .strip_prefix(BACKUP_TAG.as_slice())
            .and_then(|s| <&[u8; KEY_LEN]>::try_from(s).ok())
            .ok_or(sealed::SealedError::BadFormat)?;
        Ok(Self::from_secret(secret))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use curve25519_dalek::MontgomeryPoint;

    #[test]
    fn backup_then_restore_gives_the_same_public_key() {
        let me = Identity::generate().unwrap();
        let file = me
            .export_backup_with("long passphrase", sealed::TEST_PARAMS)
            .unwrap();
        assert!(!file.windows(KEY_LEN).any(|w| w == me.secret().as_ref()));

        let restored = Identity::import_backup(&file, "long passphrase").unwrap();
        assert_eq!(restored.public(), me.public());
        assert!(Identity::import_backup(&file, "wrong").is_err());
    }

    #[test]
    fn a_sealed_blob_that_is_not_a_backup_is_refused() {
        let other = sealed::seal(&[0u8; 40], "pw", sealed::TEST_PARAMS).unwrap();
        assert!(matches!(
            Identity::import_backup(&other, "pw"),
            Err(sealed::SealedError::BadFormat)
        ));
    }

    #[test]
    fn default_backup_params_work() {
        // One run with the real cost settings, to catch bad defaults.
        let me = Identity::generate().unwrap();
        let file = me.export_backup("pw").unwrap();
        assert_eq!(
            Identity::import_backup(&file, "pw").unwrap().public(),
            me.public()
        );
    }

    #[test]
    fn second_launch_returns_the_same_key() {
        let store = MemoryStore::default();
        let (first, created) = load_or_create(&store).unwrap();
        assert!(created);
        let (second, created) = load_or_create(&store).unwrap();
        assert!(!created);
        assert_eq!(first.public(), second.public());
    }

    #[test]
    fn signatures_verify_only_with_the_right_key() {
        let me = Identity::generate().unwrap();
        let other = Identity::generate().unwrap();
        let sig = me.sign(b"profile v1");
        assert!(me.public().verify(b"profile v1", &sig));
        assert!(!me.public().verify(b"profile v2", &sig));
        assert!(!other.public().verify(b"profile v1", &sig));
    }

    #[test]
    fn noise_static_key_matches_announced_identity() {
        let me = Identity::generate().unwrap();
        let derived = MontgomeryPoint::mul_base_clamped(*me.noise_static_secret()).to_bytes();
        assert_eq!(derived, me.public().noise_static_public());
    }

    #[test]
    fn fingerprint_is_stable_and_formatted() {
        let me = Identity::from_secret(&[7u8; KEY_LEN]);
        let fp = me.public().fingerprint();
        assert_eq!(fp, me.public().fingerprint());
        assert_eq!(fp.len(), 8 * 4 + 7);
        assert!(fp.split(' ').all(|g| {
            g.len() == 4
                && g.chars()
                    .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_lowercase())
        }));
        let other = Identity::from_secret(&[8u8; KEY_LEN]);
        assert_ne!(fp, other.public().fingerprint());
    }

    #[test]
    fn debug_output_does_not_contain_the_secret() {
        let me = Identity::from_secret(&[0xAB; KEY_LEN]);
        let shown = format!("{me:?}");
        assert!(!shown.to_lowercase().contains("abab"));
    }
}
