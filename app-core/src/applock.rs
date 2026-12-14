//! App lock: a PIN stored only as an Argon2id hash, and a limit on wrong
//! guesses.
//!
//! The lock hides the app's content on screen and in notifications. It is
//! not encryption: the database key stays in the OS keychain either way.

use argon2::{Algorithm, Argon2, Params, Version};
use std::time::{Duration, Instant};

pub const MIN_PIN_LEN: usize = 4;
pub const MAX_PIN_LEN: usize = 32;
/// Wrong PINs allowed before a pause.
pub const FREE_ATTEMPTS: u32 = 5;
/// Pause after too many wrong PINs; doubles with each further miss.
pub const BASE_DELAY: Duration = Duration::from_secs(30);

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum LockError {
    #[error("the PIN must be {MIN_PIN_LEN}-{MAX_PIN_LEN} digits")]
    BadPin,
    #[error("too many wrong PINs; try again in {0} s")]
    Wait(u64),
    #[error("wrong PIN")]
    Wrong,
    #[error("stored PIN hash is unreadable")]
    Corrupt,
    #[error("random number generator failed")]
    Random,
}

fn kdf(pin: &str, salt: &[u8; 16]) -> Result<[u8; 32], LockError> {
    let params = Params::new(19 * 1024, 2, 1, Some(32)).map_err(|_| LockError::Corrupt)?;
    let mut out = [0u8; 32];
    Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
        .hash_password_into(pin.as_bytes(), salt, &mut out)
        .map_err(|_| LockError::Corrupt)?;
    Ok(out)
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

fn unhex<const N: usize>(s: &str) -> Option<[u8; N]> {
    if s.len() != N * 2 {
        return None;
    }
    let mut out = [0u8; N];
    for (i, o) in out.iter_mut().enumerate() {
        *o = u8::from_str_radix(s.get(i * 2..i * 2 + 2)?, 16).ok()?;
    }
    Some(out)
}

/// Hash a new PIN for storage: `v1$<salt hex>$<hash hex>`.
pub fn hash_pin(pin: &str) -> Result<String, LockError> {
    if !(MIN_PIN_LEN..=MAX_PIN_LEN).contains(&pin.len()) || !pin.bytes().all(|b| b.is_ascii_digit())
    {
        return Err(LockError::BadPin);
    }
    let mut salt = [0u8; 16];
    getrandom::fill(&mut salt).map_err(|_| LockError::Random)?;
    Ok(format!("v1${}${}", hex(&salt), hex(&kdf(pin, &salt)?)))
}

fn check(pin: &str, stored: &str) -> Result<bool, LockError> {
    let mut parts = stored.split('$');
    let (Some("v1"), Some(salt), Some(hash), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return Err(LockError::Corrupt);
    };
    let salt = unhex::<16>(salt).ok_or(LockError::Corrupt)?;
    let want = unhex::<32>(hash).ok_or(LockError::Corrupt)?;
    let got = kdf(pin, &salt)?;
    // Constant time: fold every byte.
    Ok(got.iter().zip(want).fold(0u8, |acc, (a, b)| acc | (a ^ b)) == 0)
}

/// Counts wrong guesses and makes the user wait after too many.
#[derive(Debug, Default)]
pub struct Attempts {
    misses: u32,
    blocked_until: Option<Instant>,
}

impl Attempts {
    /// Check `pin` against `stored` unless the user has to wait.
    pub fn try_unlock(&mut self, pin: &str, stored: &str, now: Instant) -> Result<(), LockError> {
        if let Some(until) = self.blocked_until
            && now < until
        {
            return Err(LockError::Wait((until - now).as_secs().max(1)));
        }
        if check(pin, stored)? {
            *self = Self::default();
            return Ok(());
        }
        self.misses += 1;
        if self.misses >= FREE_ATTEMPTS {
            let extra = (self.misses - FREE_ATTEMPTS).min(6);
            self.blocked_until = Some(now + BASE_DELAY * 2u32.pow(extra));
        }
        Err(LockError::Wrong)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_right_pin_unlocks_and_a_wrong_one_does_not() {
        let stored = hash_pin("2468").unwrap();
        assert!(!stored.contains("2468"));
        let mut a = Attempts::default();
        assert_eq!(
            a.try_unlock("1357", &stored, Instant::now()),
            Err(LockError::Wrong)
        );
        assert_eq!(a.try_unlock("2468", &stored, Instant::now()), Ok(()));
        // Same PIN, different salt.
        assert_ne!(hash_pin("2468").unwrap(), stored);
    }

    #[test]
    fn weak_or_odd_pins_are_refused() {
        for bad in ["", "123", "12a4", "١٢٣٤", &"9".repeat(33)] {
            assert_eq!(hash_pin(bad), Err(LockError::BadPin), "{bad}");
        }
    }

    #[test]
    fn guessing_is_slowed_down() {
        let stored = hash_pin("0000").unwrap();
        let mut a = Attempts::default();
        let t = Instant::now();
        for _ in 0..FREE_ATTEMPTS {
            assert_eq!(a.try_unlock("1111", &stored, t), Err(LockError::Wrong));
        }
        // Even the right PIN must wait now.
        assert!(matches!(
            a.try_unlock("0000", &stored, t),
            Err(LockError::Wait(30))
        ));
        assert_eq!(a.try_unlock("0000", &stored, t + BASE_DELAY), Ok(()));
    }

    #[test]
    fn a_damaged_hash_is_reported() {
        let mut a = Attempts::default();
        for bad in ["", "v1$00$00", "v2$aa$bb", "v1$zz$zz$zz"] {
            assert_eq!(
                a.try_unlock("1234", bad, Instant::now()),
                Err(LockError::Corrupt)
            );
        }
    }
}
