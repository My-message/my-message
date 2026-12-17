//! Do not disturb and muted contacts: when a notification stays quiet.
//! Kept as settings on this device only; nothing is sent to anyone.

use serde_json::{Value, json};

/// The setting for do not disturb (the whole app).
pub const DND: &str = "dnd.until";
/// Longest timed quiet the app accepts (ms): a week.
pub const MAX_AHEAD_MS: i64 = 7 * 24 * 60 * 60 * 1000;
const FOREVER: &str = "forever";

/// The setting that mutes contact `id`.
pub fn mute_key(id: u64) -> String {
    format!("mute.{id}")
}

/// Whether notifications are kept quiet, and until when.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Quiet {
    Off,
    /// Until this time (ms, by this device's clock).
    Until(i64),
    Forever,
}

impl Quiet {
    /// A stored value as it stands at `now`. Missing, ended or unreadable
    /// values are `Off`.
    pub fn parse(v: Option<&str>, now: i64) -> Self {
        match v {
            Some(FOREVER) => Quiet::Forever,
            Some(t) => match t.parse::<i64>() {
                Ok(t) if t > now => Quiet::Until(t),
                _ => Quiet::Off,
            },
            None => Quiet::Off,
        }
    }

    /// What to store for a request, or why it is refused. `None` turns it
    /// off.
    pub fn request(until: Option<i64>, forever: bool, now: i64) -> Result<Option<String>, String> {
        match (forever, until) {
            (true, _) => Ok(Some(FOREVER.into())),
            (false, None) => Ok(None),
            (false, Some(t)) if t <= now => Err("เวลานี้ผ่านไปแล้ว".into()),
            (false, Some(t)) if t - now > MAX_AHEAD_MS => {
                Err("ตั้งได้ไม่เกิน 7 วัน ถ้านานกว่านั้นเลือก จนกว่าจะปิดเอง".into())
            }
            (false, Some(t)) => Ok(Some(t.to_string())),
        }
    }

    pub fn is_on(self) -> bool {
        self != Quiet::Off
    }

    /// For the UI: `null`, a time in ms, or `"forever"`.
    pub fn json(self) -> Value {
        match self {
            Quiet::Off => Value::Null,
            Quiet::Until(t) => json!(t),
            Quiet::Forever => json!(FOREVER),
        }
    }
}

/// A notification shows only when neither do not disturb nor a mute of the
/// person it is about is on.
pub fn should_notify(dnd: Quiet, mute: Quiet) -> bool {
    !dnd.is_on() && !mute.is_on()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_ended_or_garbled_values_are_off() {
        assert_eq!(Quiet::parse(None, 10), Quiet::Off);
        assert_eq!(Quiet::parse(Some("10"), 10), Quiet::Off);
        assert_eq!(Quiet::parse(Some("5"), 10), Quiet::Off);
        assert_eq!(Quiet::parse(Some("soon"), 10), Quiet::Off);
        assert_eq!(Quiet::parse(Some(""), 10), Quiet::Off);
        assert_eq!(Quiet::parse(Some("11"), 10), Quiet::Until(11));
        assert_eq!(Quiet::parse(Some("forever"), 10), Quiet::Forever);
    }

    #[test]
    fn do_not_disturb_or_a_mute_keeps_it_quiet() {
        let (off, on) = (Quiet::Off, Quiet::Until(99));
        assert!(should_notify(off, off));
        assert!(!should_notify(on, off));
        assert!(!should_notify(off, Quiet::Forever));
        assert!(!should_notify(Quiet::Forever, off));
        // Someone new on the LAN has no mute: only do not disturb counts.
        assert!(!should_notify(on, Quiet::Off));
    }

    #[test]
    fn requests_in_the_past_or_too_far_ahead_are_refused() {
        let now = 1_000;
        assert_eq!(Quiet::request(None, false, now), Ok(None));
        assert_eq!(Quiet::request(None, true, now), Ok(Some("forever".into())));
        assert_eq!(
            Quiet::request(Some(2_000), false, now),
            Ok(Some("2000".into()))
        );
        assert!(Quiet::request(Some(now), false, now).is_err());
        assert!(Quiet::request(Some(now + MAX_AHEAD_MS + 1), false, now).is_err());
        assert!(Quiet::request(Some(now + MAX_AHEAD_MS), false, now).is_ok());
    }

    #[test]
    fn the_ui_gets_null_a_time_or_forever() {
        assert_eq!(Quiet::Off.json(), Value::Null);
        assert_eq!(Quiet::Until(5).json(), json!(5));
        assert_eq!(Quiet::Forever.json(), json!("forever"));
    }
}
