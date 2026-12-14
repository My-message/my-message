//! Trust states of the people I know, and the rules that move between them.
//!
//! ```text
//!   New --first contact--> Unverified --codes match--> Verified
//!                              ^                          |
//!                              |   same name, new key,    |
//!                   accept     |   old key offline        |
//!                   new key    |                          v
//!                              +------------------- KeyChanged
//! ```
//!
//! How a new key using a known person's name is read (design decision A):
//!
//! * the known person's key is **offline** -> it is probably them on a new
//!   install: the contact goes to [`TrustState::KeyChanged`] and sending stops
//!   until the user accepts the new key;
//! * the known person's key is **online at the same moment** -> two people
//!   exist: the newcomer is a separate contact, and if the known person is
//!   verified, the newcomer carries a name-collision warning.
//!
//! If the old key shows up again while a contact is `KeyChanged`, the two were
//! different people after all: the contact goes back to its previous state and
//! the new key becomes a separate contact (with the collision warning).
//!
//! This module only holds state. Persisting it is the database's job, and the
//! "is this key online" answer comes from discovery.

use crate::identity::PublicId;

/// Stable id of a contact in this book.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ContactId(pub u64);

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TrustState {
    /// Seen on the radar, never talked to.
    New,
    /// Key remembered on first contact (TOFU), not yet verified by code.
    Unverified,
    /// The user compared the 6-digit code and confirmed it.
    Verified,
    /// Someone using this contact's name presented a different key while the
    /// remembered key was offline. Nothing is sent until the user decides.
    /// Boxed because two keys make it much larger than the other variants.
    KeyChanged(Box<KeyChange>),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeyChange {
    pub old_key: PublicId,
    pub new_key: PublicId,
    /// State to return to if the old key turns out to still be in use.
    pub previous: TrustState,
}

#[derive(Clone, Debug)]
pub struct Contact {
    pub id: ContactId,
    pub name: String,
    /// The key messages go to. While `KeyChanged`, still the old key.
    pub key: PublicId,
    pub state: TrustState,
}

impl Contact {
    /// Whether messages and files may be sent to this contact.
    pub fn can_send(&self) -> bool {
        !matches!(self.state, TrustState::KeyChanged(_))
    }

    /// Whether to send to this contact over a channel whose handshake
    /// proved `proven`: sending must be allowed and the key must be theirs.
    pub fn can_send_over(&self, proven: &PublicId) -> bool {
        self.can_send() && self.key == *proven
    }

    /// Has the user ever talked to this person (so we hold a TOFU record)?
    fn is_known(&self) -> bool {
        matches!(
            self.state,
            TrustState::Unverified | TrustState::Verified | TrustState::KeyChanged(_)
        )
    }
}

/// What [`TrustBook::observe`] concluded about a key it was shown.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Observation {
    /// Already-known key (the name may have been updated).
    Known(ContactId),
    /// A key never seen before: a new contact in state `New`.
    NewContact(ContactId),
    /// The key is a new key for this existing contact, now `KeyChanged`.
    KeyChanged(ContactId),
    /// The old key of a `KeyChanged` contact came back: the contact was
    /// restored and the new key split off as `newcomer`.
    KeyChangeReverted {
        contact: ContactId,
        newcomer: ContactId,
    },
}

/// Result of comparing the key a handshake proved with the contact we dialled.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HandshakeCheck {
    /// The proven key is the contact's key.
    Match,
    /// Another key answered, but the contact's own key is online elsewhere
    /// (or we never talked to it): we dialled a stale address. Nothing changes.
    WrongAddress,
    /// Another key answered while the contact's key is offline: the contact
    /// is now (or still) `KeyChanged`, and nothing is sent.
    KeyChanged,
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum TrustError {
    #[error("no such contact")]
    UnknownContact,
    #[error("not allowed from the current state")]
    InvalidTransition,
}

#[derive(Default, Debug)]
pub struct TrustBook {
    contacts: Vec<Contact>,
    next_id: u64,
}

/// Names compare equal after trimming, collapsing whitespace and lowercasing.
fn same_name(a: &str, b: &str) -> bool {
    fn norm(s: &str) -> String {
        s.split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .to_lowercase()
    }
    let a = norm(a);
    !a.is_empty() && a == norm(b)
}

impl TrustBook {
    /// Rebuild the book from contacts loaded from the database. New ids
    /// continue after the highest loaded one.
    pub fn from_contacts(contacts: Vec<Contact>) -> Self {
        let next_id = contacts.iter().map(|c| c.id.0).max().unwrap_or(0);
        Self { contacts, next_id }
    }

    pub fn get(&self, id: ContactId) -> Option<&Contact> {
        self.contacts.iter().find(|c| c.id == id)
    }

    pub fn contacts(&self) -> &[Contact] {
        &self.contacts
    }

    fn get_mut(&mut self, id: ContactId) -> Result<&mut Contact, TrustError> {
        self.contacts
            .iter_mut()
            .find(|c| c.id == id)
            .ok_or(TrustError::UnknownContact)
    }

    fn add(&mut self, key: PublicId, name: &str) -> ContactId {
        self.next_id += 1;
        let id = ContactId(self.next_id);
        self.contacts.push(Contact {
            id,
            name: name.to_owned(),
            key,
            state: TrustState::New,
        });
        id
    }

    /// A peer announced `key` with display name `name`. `is_online` tells
    /// whether a given key is currently reachable (from discovery).
    pub fn observe(
        &mut self,
        key: PublicId,
        name: &str,
        is_online: impl Fn(&PublicId) -> bool,
    ) -> Observation {
        // The old key of a KeyChanged contact is back: two different people.
        if let Some(c) = self
            .contacts
            .iter_mut()
            .find(|c| matches!(&c.state, TrustState::KeyChanged(kc) if kc.old_key == key))
        {
            let TrustState::KeyChanged(kc) = std::mem::replace(&mut c.state, TrustState::New)
            else {
                unreachable!("matched KeyChanged above")
            };
            let KeyChange {
                new_key, previous, ..
            } = *kc;
            c.state = previous;
            let contact = c.id;
            let newcomer_name = c.name.clone();
            let newcomer = self.add(new_key, &newcomer_name);
            return Observation::KeyChangeReverted { contact, newcomer };
        }

        // Current key, or the pending new key of a KeyChanged contact.
        if let Some(c) = self.contacts.iter_mut().find(|c| {
            c.key == key || matches!(&c.state, TrustState::KeyChanged(kc) if kc.new_key == key)
        }) {
            if !matches!(c.state, TrustState::KeyChanged(_)) {
                c.name = name.to_owned();
            }
            return Observation::Known(c.id);
        }

        // Unknown key using the name of someone I know whose key is offline:
        // treat it as that person's new key. Prefer a verified match.
        let candidate = self
            .contacts
            .iter_mut()
            .filter(|c| {
                c.is_known()
                    && !matches!(c.state, TrustState::KeyChanged(_))
                    && same_name(&c.name, name)
                    && !is_online(&c.key)
            })
            .max_by_key(|c| matches!(c.state, TrustState::Verified));
        if let Some(c) = candidate {
            let previous = std::mem::replace(&mut c.state, TrustState::New);
            c.state = TrustState::KeyChanged(Box::new(KeyChange {
                old_key: c.key,
                new_key: key,
                previous,
            }));
            return Observation::KeyChanged(c.id);
        }

        Observation::NewContact(self.add(key, name))
    }

    /// We dialled contact `id` and the handshake proved `actual`. Applies
    /// rule A: a different key while the contact's key is offline puts the
    /// contact in `KeyChanged`; while it is online, we just reached the
    /// wrong address.
    pub fn check_handshake(
        &mut self,
        id: ContactId,
        actual: PublicId,
        old_key_online: bool,
    ) -> Result<HandshakeCheck, TrustError> {
        let c = self.get_mut(id)?;
        if c.key == actual {
            return Ok(HandshakeCheck::Match);
        }
        if let TrustState::KeyChanged(kc) = &c.state {
            return Ok(if kc.new_key == actual {
                HandshakeCheck::KeyChanged
            } else {
                HandshakeCheck::WrongAddress
            });
        }
        if !c.is_known() || old_key_online {
            return Ok(HandshakeCheck::WrongAddress);
        }
        let previous = std::mem::replace(&mut c.state, TrustState::New);
        c.state = TrustState::KeyChanged(Box::new(KeyChange {
            old_key: c.key,
            new_key: actual,
            previous,
        }));
        Ok(HandshakeCheck::KeyChanged)
    }

    /// The user started talking to a `New` contact: remember its key (TOFU).
    /// Does nothing for contacts already past `New`.
    pub fn first_contact(&mut self, id: ContactId) -> Result<(), TrustError> {
        let c = self.get_mut(id)?;
        if c.state == TrustState::New {
            c.state = TrustState::Unverified;
        }
        Ok(())
    }

    /// Both sides saw the same 6-digit code and the user pressed "match".
    pub fn codes_match(&mut self, id: ContactId) -> Result<(), TrustError> {
        let c = self.get_mut(id)?;
        match c.state {
            TrustState::Unverified | TrustState::Verified => {
                c.state = TrustState::Verified;
                Ok(())
            }
            _ => Err(TrustError::InvalidTransition),
        }
    }

    /// The user pressed "does not match". The state stays as it was; the UI
    /// suggests checking with the person another way.
    pub fn codes_mismatch(&mut self, id: ContactId) -> Result<(), TrustError> {
        self.get_mut(id).map(|_| ())
    }

    /// The user accepted the new key of a `KeyChanged` contact. The contact
    /// becomes `Unverified` with the new key, and sending works again.
    pub fn accept_new_key(&mut self, id: ContactId) -> Result<(), TrustError> {
        let c = self.get_mut(id)?;
        let TrustState::KeyChanged(kc) = &c.state else {
            return Err(TrustError::InvalidTransition);
        };
        c.key = kc.new_key;
        c.state = TrustState::Unverified;
        Ok(())
    }

    /// For a contact that is not verified: the verified contact whose display
    /// name it shares, if any. The UI shows a red warning on it.
    pub fn name_collision(&self, id: ContactId) -> Option<ContactId> {
        let c = self.get(id)?;
        if matches!(c.state, TrustState::Verified) {
            return None;
        }
        self.contacts
            .iter()
            .find(|o| o.id != id && o.state == TrustState::Verified && same_name(&o.name, &c.name))
            .map(|o| o.id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::identity::Identity;
    use std::collections::HashSet;

    fn key() -> PublicId {
        Identity::generate().unwrap().public()
    }

    fn online(keys: &[PublicId]) -> impl Fn(&PublicId) -> bool {
        let set: HashSet<PublicId> = keys.iter().copied().collect();
        move |k| set.contains(k)
    }

    const NOBODY: fn(&PublicId) -> bool = |_| false;

    #[test]
    fn handshake_with_a_different_key_blocks_sending() {
        let mut book = TrustBook::default();
        let (bob, bob_key) = verified(&mut book, "Bob");
        let mallory = key();
        assert_eq!(
            book.check_handshake(bob, bob_key, false),
            Ok(HandshakeCheck::Match)
        );
        assert!(book.get(bob).unwrap().can_send_over(&bob_key));

        assert_eq!(
            book.check_handshake(bob, mallory, false),
            Ok(HandshakeCheck::KeyChanged)
        );
        let c = book.get(bob).unwrap();
        assert!(!c.can_send());
        assert!(!c.can_send_over(&mallory));
        assert!(!c.can_send_over(&bob_key));
        // Same key again: still blocked, still KeyChanged.
        assert_eq!(
            book.check_handshake(bob, mallory, false),
            Ok(HandshakeCheck::KeyChanged)
        );
    }

    #[test]
    fn handshake_mismatch_while_the_real_key_is_online_is_a_wrong_address() {
        let mut book = TrustBook::default();
        let (bob, bob_key) = verified(&mut book, "Bob");
        assert_eq!(
            book.check_handshake(bob, key(), true),
            Ok(HandshakeCheck::WrongAddress)
        );
        let c = book.get(bob).unwrap();
        assert_eq!(c.state, TrustState::Verified);
        assert!(c.can_send_over(&bob_key));
    }

    #[test]
    fn handshake_mismatch_for_a_radar_entry_changes_nothing() {
        let mut book = TrustBook::default();
        let k = key();
        let Observation::NewContact(id) = book.observe(k, "x", NOBODY) else {
            panic!()
        };
        assert_eq!(
            book.check_handshake(id, key(), false),
            Ok(HandshakeCheck::WrongAddress)
        );
        assert_eq!(book.get(id).unwrap().state, TrustState::New);
        // A key that is not the contact's never passes can_send_over.
        assert!(!book.get(id).unwrap().can_send_over(&key()));
    }

    /// A verified contact named `name`, as in the spec's GIVEN clauses.
    fn verified(book: &mut TrustBook, name: &str) -> (ContactId, PublicId) {
        let k = key();
        let Observation::NewContact(id) = book.observe(k, name, NOBODY) else {
            panic!("expected a new contact")
        };
        book.first_contact(id).unwrap();
        book.codes_match(id).unwrap();
        (id, k)
    }

    #[test]
    fn first_contact_remembers_the_key_as_unverified() {
        let mut book = TrustBook::default();
        let k = key();
        let Observation::NewContact(id) = book.observe(k, "Piya", NOBODY) else {
            panic!()
        };
        assert_eq!(book.get(id).unwrap().state, TrustState::New);
        book.first_contact(id).unwrap();
        let c = book.get(id).unwrap();
        assert_eq!(c.state, TrustState::Unverified);
        assert_eq!(c.key, k);
        assert!(c.can_send(), "unverified peers can still be messaged");
        // Seen again: same contact.
        assert_eq!(book.observe(k, "Piya", NOBODY), Observation::Known(id));
    }

    #[test]
    fn matching_codes_verify_and_mismatch_keeps_unverified() {
        let mut book = TrustBook::default();
        let Observation::NewContact(id) = book.observe(key(), "Piya", NOBODY) else {
            panic!()
        };
        assert_eq!(book.codes_match(id), Err(TrustError::InvalidTransition));
        book.first_contact(id).unwrap();
        book.codes_mismatch(id).unwrap();
        assert_eq!(book.get(id).unwrap().state, TrustState::Unverified);
        book.codes_match(id).unwrap();
        assert_eq!(book.get(id).unwrap().state, TrustState::Verified);
    }

    #[test]
    fn known_peer_with_new_key_while_old_key_offline_is_key_changed() {
        let mut book = TrustBook::default();
        let (piya, old) = verified(&mut book, "Piya");
        let new = key();

        assert_eq!(
            book.observe(new, "Piya", NOBODY),
            Observation::KeyChanged(piya)
        );
        let c = book.get(piya).unwrap();
        assert!(!c.can_send(), "sending must stop until the user accepts");
        assert_eq!(c.key, old, "messages would still go to the old key");
        assert!(matches!(
            &c.state,
            TrustState::KeyChanged(kc) if kc.old_key == old && kc.new_key == new
        ));
        assert_eq!(book.contacts().len(), 1);
        // The new key keeps mapping to the same contact.
        assert_eq!(book.observe(new, "Piya", NOBODY), Observation::Known(piya));
    }

    #[test]
    fn accepting_the_new_key_makes_it_unverified_and_sendable() {
        let mut book = TrustBook::default();
        let (piya, _) = verified(&mut book, "Piya");
        let new = key();
        book.observe(new, "Piya", NOBODY);

        book.accept_new_key(piya).unwrap();
        let c = book.get(piya).unwrap();
        assert_eq!(c.state, TrustState::Unverified);
        assert_eq!(c.key, new);
        assert!(c.can_send());
        assert_eq!(
            book.accept_new_key(piya),
            Err(TrustError::InvalidTransition)
        );
        assert_eq!(
            book.codes_match(piya),
            Ok(()),
            "can be verified again with the new key"
        );
    }

    #[test]
    fn key_changed_contact_cannot_be_verified_before_accepting() {
        let mut book = TrustBook::default();
        let (piya, _) = verified(&mut book, "Piya");
        book.observe(key(), "Piya", NOBODY);
        assert_eq!(book.codes_match(piya), Err(TrustError::InvalidTransition));
    }

    #[test]
    fn same_name_while_old_key_online_is_a_separate_person_with_warning() {
        let mut book = TrustBook::default();
        let (somying, old) = verified(&mut book, "สมหญิง ใจดี");
        let Observation::NewContact(impostor) = book.observe(key(), "สมหญิง ใจดี", online(&[old]))
        else {
            panic!("expected a separate contact")
        };
        assert_eq!(book.get(somying).unwrap().state, TrustState::Verified);
        assert!(book.get(somying).unwrap().can_send());
        assert_eq!(book.name_collision(impostor), Some(somying));
        assert_eq!(book.name_collision(somying), None);
    }

    #[test]
    fn old_key_returning_reverts_the_key_change() {
        let mut book = TrustBook::default();
        let (piya, old) = verified(&mut book, "Piya");
        let new = key();
        book.observe(new, "Piya", NOBODY);

        let Observation::KeyChangeReverted { contact, newcomer } =
            book.observe(old, "Piya", online(&[old, new]))
        else {
            panic!("expected the key change to be reverted")
        };
        assert_eq!(contact, piya);
        let c = book.get(piya).unwrap();
        assert_eq!(c.state, TrustState::Verified);
        assert_eq!(c.key, old);
        assert!(c.can_send());
        let n = book.get(newcomer).unwrap();
        assert_eq!((n.key, &n.state), (new, &TrustState::New));
        assert_eq!(book.name_collision(newcomer), Some(piya));
    }

    #[test]
    fn name_collision_ignores_spacing_and_case() {
        let mut book = TrustBook::default();
        let (anna, old) = verified(&mut book, "Anna  Lee");
        let Observation::NewContact(other) = book.observe(key(), " anna lee ", online(&[old]))
        else {
            panic!()
        };
        assert_eq!(book.name_collision(other), Some(anna));
    }

    #[test]
    fn collision_only_warns_against_verified_contacts() {
        let mut book = TrustBook::default();
        let a = key();
        let Observation::NewContact(first) = book.observe(a, "Mana", NOBODY) else {
            panic!()
        };
        book.first_contact(first).unwrap();
        let Observation::NewContact(second) = book.observe(key(), "Mana", online(&[a])) else {
            panic!()
        };
        assert_eq!(
            book.name_collision(second),
            None,
            "first one is not verified"
        );
        book.codes_match(first).unwrap();
        assert_eq!(book.name_collision(second), Some(first));
    }

    #[test]
    fn new_radar_entries_never_become_key_changed() {
        // Never talked to => no TOFU record => a second key with the same
        // name is simply another radar entry.
        let mut book = TrustBook::default();
        book.observe(key(), "Dao", NOBODY);
        assert!(matches!(
            book.observe(key(), "Dao", NOBODY),
            Observation::NewContact(_)
        ));
    }

    #[test]
    fn known_peer_renaming_into_a_verified_name_is_flagged() {
        let mut book = TrustBook::default();
        let (somchai, old) = verified(&mut book, "Somchai");
        let k = key();
        let Observation::NewContact(other) = book.observe(k, "Bee", online(&[old])) else {
            panic!()
        };
        assert_eq!(book.name_collision(other), None);
        assert_eq!(
            book.observe(k, "Somchai", online(&[old])),
            Observation::Known(other)
        );
        assert_eq!(book.name_collision(other), Some(somchai));
    }

    #[test]
    fn unknown_contact_ids_are_errors() {
        let mut book = TrustBook::default();
        let bogus = ContactId(99);
        assert_eq!(book.first_contact(bogus), Err(TrustError::UnknownContact));
        assert_eq!(book.codes_match(bogus), Err(TrustError::UnknownContact));
        assert_eq!(book.accept_new_key(bogus), Err(TrustError::UnknownContact));
        assert_eq!(book.name_collision(bogus), None);
    }
}
