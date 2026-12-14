//! Keyprint: a 7×7 left-right mirrored pattern plus a hue, drawn from a public key.
//!
//! It helps people notice at a glance that a key is not the one they know.
//! It is not the security check itself: the pattern carries 28 bits plus the
//! hue, so someone could grind keys until one looks similar. The 6-digit
//! verification code and the text fingerprint are what verification relies on.

use super::PublicId;

/// Cells per side.
pub const KEYPRINT_SIZE: usize = 7;

/// Columns that carry information; the rest mirror them.
const HALF: usize = KEYPRINT_SIZE.div_ceil(2);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Keyprint {
    /// `cells[row][col]`, `true` = filled.
    pub cells: [[bool; KEYPRINT_SIZE]; KEYPRINT_SIZE],
    /// Hue in degrees, 0..360. The UI picks saturation and lightness from the theme.
    pub hue: u16,
}

impl Keyprint {
    /// Built from the key alone: names and photos never change the pattern.
    pub fn from_public(id: &PublicId) -> Self {
        let digest = blake3::derive_key("my-message keyprint v1", id.as_bytes());
        let bits = u32::from_le_bytes([digest[0], digest[1], digest[2], digest[3]]);

        let mut cells = [[false; KEYPRINT_SIZE]; KEYPRINT_SIZE];
        for (row, line) in cells.iter_mut().enumerate() {
            for col in 0..HALF {
                let filled = bits >> (row * HALF + col) & 1 == 1;
                line[col] = filled;
                line[KEYPRINT_SIZE - 1 - col] = filled;
            }
        }
        let hue = u16::from_le_bytes([digest[4], digest[5]]) % 360;
        Self { cells, hue }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::identity::Identity;
    use std::collections::HashSet;

    #[test]
    fn same_key_same_keyprint() {
        let id = Identity::from_secret(&[1u8; 32]).public();
        assert_eq!(id.keyprint(), id.keyprint());
        // Rebuilt from bytes, as a second machine would.
        let again = PublicId::from_bytes(id.as_bytes()).unwrap();
        assert_eq!(id.keyprint(), again.keyprint());
    }

    #[test]
    fn pattern_is_mirrored() {
        let kp = Identity::from_secret(&[2u8; 32]).public().keyprint();
        for row in kp.cells {
            for col in 0..KEYPRINT_SIZE {
                assert_eq!(row[col], row[KEYPRINT_SIZE - 1 - col]);
            }
        }
        assert!(kp.hue < 360);
    }

    #[test]
    fn different_keys_give_different_keyprints() {
        let mut seen = HashSet::new();
        for _ in 0..2000 {
            let kp = Identity::generate().unwrap().public().keyprint();
            assert!(
                seen.insert(kp),
                "two random keys produced the same Keyprint"
            );
        }
    }

    #[test]
    fn known_vector_stays_fixed() {
        // Guards against accidental changes to the derivation: every installed
        // copy must draw the same Keyprint for the same key.
        let kp = Identity::from_secret(&[0u8; 32]).public().keyprint();
        let rows: Vec<String> = kp
            .cells
            .iter()
            .map(|r| r.iter().map(|&c| if c { '#' } else { '.' }).collect())
            .collect();
        assert_eq!(
            rows.join("/"),
            ".#...#./###.###/..###../###.###/.#.#.#./#.###.#/###.###"
        );
        assert_eq!(kp.hue, 327);
    }
}
