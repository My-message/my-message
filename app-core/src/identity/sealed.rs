//! Password-sealed blobs: Argon2id turns the password into a key, then
//! XChaCha20-Poly1305 encrypts the payload.
//!
//! Used for key backup files and for the Linux fallback when no Secret
//! Service is running. Layout (all integers little-endian):
//!
//! ```text
//! magic "MMSEAL01" | m_cost u32 | t_cost u32 | p_cost u32 | salt[16] | nonce[24] | ciphertext+tag
//! ```
//!
//! Everything before the ciphertext is bound as associated data, so the KDF
//! parameters cannot be weakened without the decryption failing.

use argon2::{Algorithm, Argon2, Params, Version};
use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{Key, XChaCha20Poly1305, XNonce};
use zeroize::Zeroizing;

const MAGIC: &[u8; 8] = b"MMSEAL01";
const SALT_LEN: usize = 16;
const NONCE_LEN: usize = 24;
const HEADER_LEN: usize = MAGIC.len() + 12 + SALT_LEN + NONCE_LEN;

/// Argon2id cost settings stored in each blob.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct KdfParams {
    /// Memory in KiB.
    pub m_cost: u32,
    pub t_cost: u32,
    pub p_cost: u32,
}

impl KdfParams {
    /// 64 MiB, 3 passes: about a second on an office laptop.
    pub const DEFAULT: Self = Self {
        m_cost: 64 * 1024,
        t_cost: 3,
        p_cost: 1,
    };

    /// Upper bounds accepted when opening a blob, so a crafted file cannot
    /// make us allocate gigabytes or spin for minutes.
    const MAX: Self = Self {
        m_cost: 1024 * 1024,
        t_cost: 16,
        p_cost: 16,
    };
}

#[derive(Debug, thiserror::Error)]
pub enum SealedError {
    #[error("not a my-message sealed file")]
    BadFormat,
    #[error("wrong password, or the file was modified")]
    WrongPasswordOrTampered,
    #[error("password must not be empty")]
    EmptyPassword,
    #[error("key derivation settings out of range")]
    BadParams,
    #[error("random number generator failed: {0}")]
    Random(String),
}

pub fn seal(payload: &[u8], password: &str, params: KdfParams) -> Result<Vec<u8>, SealedError> {
    if password.is_empty() {
        return Err(SealedError::EmptyPassword);
    }
    let mut salt = [0u8; SALT_LEN];
    let mut nonce = [0u8; NONCE_LEN];
    getrandom::fill(&mut salt).map_err(|e| SealedError::Random(e.to_string()))?;
    getrandom::fill(&mut nonce).map_err(|e| SealedError::Random(e.to_string()))?;

    let mut out = Vec::with_capacity(HEADER_LEN + payload.len() + 16);
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(&params.m_cost.to_le_bytes());
    out.extend_from_slice(&params.t_cost.to_le_bytes());
    out.extend_from_slice(&params.p_cost.to_le_bytes());
    out.extend_from_slice(&salt);
    out.extend_from_slice(&nonce);

    let key = derive_key(password, &salt, params)?;
    let cipher = XChaCha20Poly1305::new(&Key::from(*key));
    let ciphertext = cipher
        .encrypt(
            &XNonce::from(nonce),
            Payload {
                msg: payload,
                aad: &out,
            },
        )
        .map_err(|_| SealedError::BadFormat)?;
    out.extend_from_slice(&ciphertext);
    Ok(out)
}

pub fn open(blob: &[u8], password: &str) -> Result<Zeroizing<Vec<u8>>, SealedError> {
    if blob.len() < HEADER_LEN + 16 || &blob[..MAGIC.len()] != MAGIC {
        return Err(SealedError::BadFormat);
    }
    let (header, ciphertext) = blob.split_at(HEADER_LEN);
    let u32_at = |i: usize| u32::from_le_bytes(header[i..i + 4].try_into().expect("4 bytes"));
    let params = KdfParams {
        m_cost: u32_at(8),
        t_cost: u32_at(12),
        p_cost: u32_at(16),
    };
    if params.m_cost > KdfParams::MAX.m_cost
        || params.t_cost > KdfParams::MAX.t_cost
        || params.p_cost > KdfParams::MAX.p_cost
    {
        return Err(SealedError::BadParams);
    }
    let salt: [u8; SALT_LEN] = header[20..36].try_into().expect("salt");
    let nonce: [u8; NONCE_LEN] = header[36..60].try_into().expect("nonce");

    let key = derive_key(password, &salt, params)?;
    let cipher = XChaCha20Poly1305::new(&Key::from(*key));
    cipher
        .decrypt(
            &XNonce::from(nonce),
            Payload {
                msg: ciphertext,
                aad: header,
            },
        )
        .map(Zeroizing::new)
        .map_err(|_| SealedError::WrongPasswordOrTampered)
}

fn derive_key(
    password: &str,
    salt: &[u8; SALT_LEN],
    p: KdfParams,
) -> Result<Zeroizing<[u8; 32]>, SealedError> {
    let params =
        Params::new(p.m_cost, p.t_cost, p.p_cost, Some(32)).map_err(|_| SealedError::BadParams)?;
    let mut key = Zeroizing::new([0u8; 32]);
    Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
        .hash_password_into(password.as_bytes(), salt, key.as_mut())
        .map_err(|_| SealedError::BadParams)?;
    Ok(key)
}

#[cfg(test)]
pub(crate) const TEST_PARAMS: KdfParams = KdfParams {
    m_cost: 64,
    t_cost: 1,
    p_cost: 1,
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip() {
        let blob = seal(b"hello", "correct horse", TEST_PARAMS).unwrap();
        assert_eq!(&*open(&blob, "correct horse").unwrap(), b"hello");
        assert!(!blob.windows(5).any(|w| w == b"hello"));
    }

    #[test]
    fn wrong_password_fails() {
        let blob = seal(b"hello", "correct horse", TEST_PARAMS).unwrap();
        assert!(matches!(
            open(&blob, "battery staple"),
            Err(SealedError::WrongPasswordOrTampered)
        ));
    }

    #[test]
    fn tampered_params_or_ciphertext_fail() {
        let blob = seal(b"hello", "pw", TEST_PARAMS).unwrap();
        let mut weaker = blob.clone();
        weaker[12] ^= 1; // t_cost
        assert!(open(&weaker, "pw").is_err());
        let mut flipped = blob.clone();
        *flipped.last_mut().unwrap() ^= 1;
        assert!(open(&flipped, "pw").is_err());
    }

    #[test]
    fn rejects_garbage_and_huge_params() {
        assert!(matches!(open(b"nope", "pw"), Err(SealedError::BadFormat)));
        let mut blob = seal(b"hello", "pw", TEST_PARAMS).unwrap();
        blob[8..12].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(matches!(open(&blob, "pw"), Err(SealedError::BadParams)));
    }

    #[test]
    fn empty_password_is_refused() {
        assert!(matches!(
            seal(b"x", "", TEST_PARAMS),
            Err(SealedError::EmptyPassword)
        ));
    }
}
