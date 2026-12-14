//! Burn-after-read messages, held in memory only.
//!
//! The receiver sees a blurred bubble; while the user holds it, the text is
//! revealed and a timer runs. Once it has been visible for [`READ_TIME`] in
//! total, the message is wiped here and the sender is told (`secret_opened`)
//! so it wipes its copy too. The text sits in zeroizing buffers, so it is
//! cleared from memory when dropped.

use crate::db::MessageId;
use crate::trust::ContactId;
use std::collections::HashMap;
use std::time::{Duration, Instant};
use zeroize::Zeroizing;

pub const READ_TIME: Duration = Duration::from_secs(10);

struct Incoming {
    contact: ContactId,
    body: Zeroizing<String>,
    viewed: Duration,
    showing_since: Option<Instant>,
}

impl Incoming {
    fn total(&self, now: Instant) -> Duration {
        self.viewed
            + self
                .showing_since
                .map_or(Duration::ZERO, |s| now.saturating_duration_since(s))
    }
}

#[derive(Default)]
pub struct SecretStore {
    incoming: HashMap<MessageId, Incoming>,
    outgoing: HashMap<MessageId, (ContactId, Zeroizing<String>)>,
}

impl SecretStore {
    /// Returns `false` for a duplicate delivery.
    pub fn add_incoming(&mut self, id: MessageId, contact: ContactId, body: String) -> bool {
        if self.incoming.contains_key(&id) {
            return false;
        }
        self.incoming.insert(
            id,
            Incoming {
                contact,
                body: Zeroizing::new(body),
                viewed: Duration::ZERO,
                showing_since: None,
            },
        );
        true
    }

    pub fn add_outgoing(&mut self, id: MessageId, contact: ContactId, body: String) {
        self.outgoing.insert(id, (contact, Zeroizing::new(body)));
    }

    /// The user is holding the bubble: show the text, run the timer.
    pub fn reveal(&mut self, id: &MessageId, now: Instant) -> Option<Zeroizing<String>> {
        let m = self.incoming.get_mut(id)?;
        if m.showing_since.is_none() {
            m.showing_since = Some(now);
        }
        Some(m.body.clone())
    }

    /// The user let go: blur again, pause the timer.
    pub fn hide(&mut self, id: &MessageId, now: Instant) {
        if let Some(m) = self.incoming.get_mut(id) {
            m.viewed = m.total(now);
            m.showing_since = None;
        }
    }

    /// Remove and return every incoming secret read for [`READ_TIME`].
    pub fn due(&mut self, now: Instant) -> Vec<(MessageId, ContactId)> {
        let done: Vec<_> = self
            .incoming
            .iter()
            .filter(|(_, m)| m.total(now) >= READ_TIME)
            .map(|(id, m)| (*id, m.contact))
            .collect();
        for (id, _) in &done {
            self.incoming.remove(id);
        }
        done
    }

    /// The receiver opened our secret: wipe our copy. Only the contact we
    /// sent it to can do this.
    pub fn opened(&mut self, id: &MessageId, by: ContactId) -> bool {
        match self.outgoing.get(id) {
            Some((to, _)) if *to == by => {
                self.outgoing.remove(id);
                true
            }
            _ => false,
        }
    }

    pub fn has_incoming(&self, id: &MessageId) -> bool {
        self.incoming.contains_key(id)
    }

    pub fn has_outgoing(&self, id: &MessageId) -> bool {
        self.outgoing.contains_key(id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const C: ContactId = ContactId(1);

    #[test]
    fn burns_after_ten_seconds_of_holding_in_total() {
        let mut s = SecretStore::default();
        let id = MessageId([1; 16]);
        assert!(s.add_incoming(id, C, "secret".into()));
        assert!(!s.add_incoming(id, C, "secret".into()));
        let t0 = Instant::now();

        // Not opened: never burns.
        assert!(s.due(t0 + Duration::from_secs(60)).is_empty());

        // Hold 6 s, let go, wait, hold 4 s more.
        assert_eq!(s.reveal(&id, t0).unwrap().as_str(), "secret");
        s.hide(&id, t0 + Duration::from_secs(6));
        assert!(s.due(t0 + Duration::from_secs(100)).is_empty());
        s.reveal(&id, t0 + Duration::from_secs(100));
        assert!(s.due(t0 + Duration::from_millis(103_900)).is_empty());
        assert_eq!(s.due(t0 + Duration::from_secs(104)), [(id, C)]);
        assert!(!s.has_incoming(&id));
        assert!(s.reveal(&id, t0).is_none());
    }

    #[test]
    fn only_the_recipient_can_wipe_the_senders_copy() {
        let mut s = SecretStore::default();
        let id = MessageId([2; 16]);
        s.add_outgoing(id, C, "x".into());
        assert!(!s.opened(&id, ContactId(9)));
        assert!(s.has_outgoing(&id));
        assert!(s.opened(&id, C));
        assert!(!s.has_outgoing(&id));
    }
}
