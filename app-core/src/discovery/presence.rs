//! Who is online, keyed by public key (never by IP or name).
//!
//! Pure bookkeeping: the caller passes the time in, so the 30-second timeout
//! is tested without waiting.

use super::announce::Announcement;
use crate::identity::PublicId;
use std::collections::HashMap;
use std::net::SocketAddr;
use std::time::{Duration, Instant};

/// A peer that has sent nothing for this long is offline.
pub const OFFLINE_AFTER: Duration = Duration::from_secs(30);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Presence {
    Online,
    Away,
    Offline,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PresenceEvent {
    /// Came online (first time, or back after being offline).
    Up {
        announcement: Announcement,
        addr: SocketAddr,
        away: bool,
    },
    /// Still online, but its name, avatar, versions or address changed.
    /// A new address is the same person: the key did not change.
    Changed {
        announcement: Announcement,
        addr: SocketAddr,
    },
    Away {
        key: PublicId,
        away: bool,
    },
    Down {
        key: PublicId,
    },
}

#[derive(Clone, Debug)]
struct Entry {
    announcement: Announcement,
    addr: SocketAddr,
    last_seen: Instant,
    away: bool,
    online: bool,
}

#[derive(Debug)]
pub struct PresenceTracker {
    offline_after: Duration,
    peers: HashMap<PublicId, Entry>,
}

impl Default for PresenceTracker {
    fn default() -> Self {
        Self::new(OFFLINE_AFTER)
    }
}

impl PresenceTracker {
    pub fn new(offline_after: Duration) -> Self {
        Self {
            offline_after,
            peers: HashMap::new(),
        }
    }

    /// A peer announced itself from `addr`. `away` is `Some` only when the
    /// sighting carries the away bit (heartbeats).
    pub fn seen(
        &mut self,
        announcement: Announcement,
        addr: SocketAddr,
        away: Option<bool>,
        now: Instant,
    ) -> Vec<PresenceEvent> {
        let key = announcement.key;
        match self.peers.get_mut(&key) {
            Some(e) if e.online => {
                let mut out = Vec::new();
                e.last_seen = now;
                if e.announcement != announcement || e.addr != addr {
                    e.announcement = announcement.clone();
                    e.addr = addr;
                    out.push(PresenceEvent::Changed { announcement, addr });
                }
                if let Some(a) = away.filter(|a| *a != e.away) {
                    e.away = a;
                    out.push(PresenceEvent::Away { key, away: a });
                }
                out
            }
            _ => {
                let away = away.unwrap_or(false);
                self.peers.insert(
                    key,
                    Entry {
                        announcement: announcement.clone(),
                        addr,
                        last_seen: now,
                        away,
                        online: true,
                    },
                );
                vec![PresenceEvent::Up {
                    announcement,
                    addr,
                    away,
                }]
            }
        }
    }

    /// The peer said goodbye (mDNS removal): offline now, not in 30 s.
    pub fn goodbye(&mut self, key: &PublicId) -> Option<PresenceEvent> {
        let e = self.peers.get_mut(key).filter(|e| e.online)?;
        e.online = false;
        e.away = false;
        Some(PresenceEvent::Down { key: *key })
    }

    /// Mark every peer silent for longer than the timeout as offline.
    pub fn expire(&mut self, now: Instant) -> Vec<PresenceEvent> {
        let mut out = Vec::new();
        for (key, e) in &mut self.peers {
            if e.online && now.saturating_duration_since(e.last_seen) >= self.offline_after {
                e.online = false;
                e.away = false;
                out.push(PresenceEvent::Down { key: *key });
            }
        }
        out
    }

    pub fn presence(&self, key: &PublicId) -> Presence {
        match self.peers.get(key) {
            Some(e) if e.online && e.away => Presence::Away,
            Some(e) if e.online => Presence::Online,
            _ => Presence::Offline,
        }
    }

    pub fn is_online(&self, key: &PublicId) -> bool {
        self.presence(key) != Presence::Offline
    }

    /// Last known address, kept after going offline (hidden-mode peers
    /// send heartbeats to verified contacts at their last address).
    pub fn address(&self, key: &PublicId) -> Option<SocketAddr> {
        self.peers.get(key).map(|e| e.addr)
    }

    pub fn announcement(&self, key: &PublicId) -> Option<&Announcement> {
        self.peers.get(key).map(|e| &e.announcement)
    }

    /// Key of the peer whose mDNS instance name is `instance`.
    pub fn key_for_instance(&self, instance: &str) -> Option<PublicId> {
        self.peers
            .values()
            .find(|e| e.announcement.instance_name() == instance)
            .map(|e| e.announcement.key)
    }

    pub fn online(&self) -> Vec<(PublicId, SocketAddr)> {
        self.peers
            .values()
            .filter(|e| e.online)
            .map(|e| (e.announcement.key, e.addr))
            .collect()
    }

    /// Every peer ever seen, with its last address.
    pub fn known(&self) -> Vec<(PublicId, SocketAddr)> {
        self.peers
            .values()
            .map(|e| (e.announcement.key, e.addr))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::identity::Identity;

    fn ann(name: &str) -> Announcement {
        Announcement::new(Identity::generate().unwrap().public(), name, None, 1)
    }

    fn addr(s: &str) -> SocketAddr {
        s.parse().unwrap()
    }

    #[test]
    fn new_ip_is_still_the_same_person() {
        let mut t = PresenceTracker::default();
        let now = Instant::now();
        let a = ann("Somchai");
        t.seen(a.clone(), addr("192.168.1.10:47800"), None, now);
        let ev = t.seen(a.clone(), addr("192.168.1.77:47800"), None, now);
        assert_eq!(
            ev,
            [PresenceEvent::Changed {
                announcement: a.clone(),
                addr: addr("192.168.1.77:47800")
            }]
        );
        assert_eq!(t.online().len(), 1);
        assert_eq!(t.address(&a.key), Some(addr("192.168.1.77:47800")));

        // Offline, then back on yet another IP: one person, "Up" again.
        t.goodbye(&a.key);
        let ev = t.seen(a.clone(), addr("10.0.0.5:47800"), None, now);
        assert!(matches!(ev[..], [PresenceEvent::Up { .. }]));
        assert_eq!(t.known().len(), 1);
    }

    #[test]
    fn two_peers_with_the_same_name_stay_separate() {
        let mut t = PresenceTracker::default();
        let now = Instant::now();
        t.seen(ann("Somchai"), addr("192.168.1.10:1"), None, now);
        t.seen(ann("Somchai"), addr("192.168.1.10:2"), None, now);
        assert_eq!(t.online().len(), 2);
    }

    #[test]
    fn silent_for_30_seconds_means_offline() {
        let mut t = PresenceTracker::default();
        let start = Instant::now();
        let a = ann("a");
        t.seen(a.clone(), addr("10.0.0.1:1"), None, start);

        assert!(t.expire(start + Duration::from_secs(29)).is_empty());
        assert_eq!(t.presence(&a.key), Presence::Online);

        // A heartbeat at 20 s pushes the deadline to 50 s.
        t.seen(
            a.clone(),
            addr("10.0.0.1:1"),
            None,
            start + Duration::from_secs(20),
        );
        assert!(t.expire(start + Duration::from_secs(49)).is_empty());
        assert_eq!(
            t.expire(start + Duration::from_secs(50)),
            [PresenceEvent::Down { key: a.key }]
        );
        assert_eq!(t.presence(&a.key), Presence::Offline);
        // Reported once.
        assert!(t.expire(start + Duration::from_secs(90)).is_empty());
    }

    #[test]
    fn goodbye_is_immediate_and_reported_once() {
        let mut t = PresenceTracker::default();
        let a = ann("a");
        t.seen(a.clone(), addr("10.0.0.1:1"), None, Instant::now());
        assert_eq!(t.goodbye(&a.key), Some(PresenceEvent::Down { key: a.key }));
        assert_eq!(t.goodbye(&a.key), None);
        assert_eq!(t.presence(&a.key), Presence::Offline);
    }

    #[test]
    fn away_is_reported_on_change_only() {
        let mut t = PresenceTracker::default();
        let now = Instant::now();
        let a = ann("a");
        let at = addr("10.0.0.1:1");
        t.seen(a.clone(), at, None, now);
        let ev = t.seen(a.clone(), at, Some(true), now);
        assert_eq!(
            ev,
            [PresenceEvent::Away {
                key: a.key,
                away: true
            }]
        );
        assert_eq!(t.presence(&a.key), Presence::Away);
        assert!(t.seen(a.clone(), at, Some(true), now).is_empty());
        // An mDNS sighting (no away bit) does not clear it.
        assert!(t.seen(a.clone(), at, None, now).is_empty());
        assert_eq!(t.presence(&a.key), Presence::Away);
        t.seen(a.clone(), at, Some(false), now);
        assert_eq!(t.presence(&a.key), Presence::Online);
    }

    #[test]
    fn instance_lookup_finds_the_key() {
        let mut t = PresenceTracker::default();
        let a = ann("a");
        t.seen(a.clone(), addr("10.0.0.1:1"), None, Instant::now());
        assert_eq!(t.key_for_instance(&a.instance_name()), Some(a.key));
        assert_eq!(t.key_for_instance("nope"), None);
    }
}
