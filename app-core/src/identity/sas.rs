//! The 6-digit code two people compare to verify each other.

use super::PublicId;

/// Code for the pair `a`, `b`, shown as three groups of two digits (`"12 34 56"`).
///
/// Keys are sorted before hashing, so both machines show the same code no
/// matter who is "a". A man-in-the-middle has to present a different key to
/// each side, which changes the code each side sees.
pub fn verification_code(a: &PublicId, b: &PublicId) -> String {
    let (lo, hi) = if a.as_bytes() <= b.as_bytes() {
        (a, b)
    } else {
        (b, a)
    };
    let mut input = [0u8; 64];
    input[..32].copy_from_slice(lo.as_bytes());
    input[32..].copy_from_slice(hi.as_bytes());
    let digest = blake3::derive_key("my-message verification code v1", &input);
    // 64 bits mod 10^6: the bias is below 10^-13, irrelevant here.
    let n = u64::from_le_bytes(digest[..8].try_into().expect("8 bytes")) % 1_000_000;
    let digits = format!("{n:06}");
    format!("{} {} {}", &digits[0..2], &digits[2..4], &digits[4..6])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::identity::Identity;

    #[test]
    fn both_sides_see_the_same_code() {
        let a = Identity::generate().unwrap().public();
        let b = Identity::generate().unwrap().public();
        assert_eq!(verification_code(&a, &b), verification_code(&b, &a));
    }

    #[test]
    fn code_is_three_pairs_of_digits() {
        let a = Identity::from_secret(&[3u8; 32]).public();
        let b = Identity::from_secret(&[4u8; 32]).public();
        let code = verification_code(&a, &b);
        let groups: Vec<&str> = code.split(' ').collect();
        assert_eq!(groups.len(), 3);
        assert!(
            groups
                .iter()
                .all(|g| g.len() == 2 && g.bytes().all(|c| c.is_ascii_digit()))
        );
    }

    #[test]
    fn a_substituted_key_changes_the_code() {
        let a = Identity::generate().unwrap().public();
        let b = Identity::generate().unwrap().public();
        let mallory = Identity::generate().unwrap().public();
        // A sees (a, mallory), B sees (mallory, b): the codes differ.
        assert_ne!(
            verification_code(&a, &mallory),
            verification_code(&mallory, &b)
        );
        assert_ne!(verification_code(&a, &b), verification_code(&a, &mallory));
    }
}
