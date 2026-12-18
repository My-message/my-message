//! Pinned messages: kept per chat as a setting on this device only.

use std::collections::BTreeMap;

/// Most pins in one chat.
pub const MAX: usize = 10;
pub const TOO_MANY: &str = "ปักหมุดได้ไม่เกิน 10 ข้อความต่อแชท เลิกปักหมุดข้อความเก่าก่อน";

/// The setting that holds the pins of contact `id`.
pub fn key(id: u64) -> String {
    format!("pins.{id}")
}

/// Message id (ULID text) → when it was pinned (ms).
pub type Pins = BTreeMap<String, i64>;

/// The stored pins; anything unreadable counts as none.
pub fn parse(v: Option<&str>) -> Pins {
    v.and_then(|s| serde_json::from_str(s).ok())
        .unwrap_or_default()
}

pub fn encode(p: &Pins) -> String {
    serde_json::to_string(p).unwrap_or_else(|_| "{}".into())
}

/// Only the pins whose message is still there (and not unsent).
pub fn live(p: Pins, exists: impl Fn(&str) -> bool) -> Pins {
    p.into_iter().filter(|(id, _)| exists(id)).collect()
}

/// Pin (`on`) or unpin message `id` at `now`. Pinning again keeps the
/// first time; an eleventh pin is refused.
pub fn set(mut p: Pins, id: &str, on: bool, now: i64) -> Result<Pins, &'static str> {
    if !on {
        p.remove(id);
    } else if !p.contains_key(id) {
        if p.len() >= MAX {
            return Err(TOO_MANY);
        }
        p.insert(id.to_owned(), now);
    }
    Ok(p)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn garbled_values_are_no_pins() {
        assert!(parse(None).is_empty());
        assert!(parse(Some("not json")).is_empty());
        assert!(parse(Some("[1,2]")).is_empty());
        let p = parse(Some(r#"{"A":5}"#));
        assert_eq!(p.get("A"), Some(&5));
        assert_eq!(parse(Some(&encode(&p))), p);
    }

    #[test]
    fn pin_again_unpin_and_the_limit() {
        let p = set(Pins::new(), "A", true, 1).unwrap();
        let p = set(p, "A", true, 9).unwrap();
        assert_eq!(p.get("A"), Some(&1), "pinning again keeps the first time");
        let p = set(p, "A", false, 2).unwrap();
        assert!(p.is_empty());
        let p = set(p, "gone", false, 2).unwrap();
        assert!(p.is_empty());

        let mut full = Pins::new();
        for i in 0..MAX {
            full = set(full, &format!("m{i}"), true, i as i64).unwrap();
        }
        assert_eq!(set(full.clone(), "m11", true, 99), Err(TOO_MANY));
        // Already pinned, or taking one off, still works when full.
        assert!(set(full.clone(), "m0", true, 99).is_ok());
        assert_eq!(set(full, "m0", false, 99).unwrap().len(), MAX - 1);
    }

    #[test]
    fn pins_of_messages_that_are_gone_do_not_count() {
        let mut full = Pins::new();
        for i in 0..MAX {
            full.insert(format!("m{i}"), i as i64);
        }
        let kept = live(full, |id| id != "m3");
        assert_eq!(kept.len(), MAX - 1);
        assert!(set(kept, "new", true, 50).is_ok());
    }
}
