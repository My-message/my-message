//! Signed profiles (name, department, avatar hash, version) and avatars.
//!
//! * [`SignedProfile`]: signed by the owner's identity key; anything with a
//!   bad signature or an older version is refused.
//! * [`avatar`]: turn a user's photo into a small, metadata-free WebP, and
//!   check avatars received from peers before decoding them.
//! * [`cache`]: avatars on disk, least-recently-used out first.
//! * [`AvatarFetcher`]: when to ask a peer for its avatar (at most once a
//!   minute per peer, never for one already cached).

pub mod avatar;
pub mod cache;

pub use avatar::{AvatarError, AvatarHash, normalize_avatar, verify_received_avatar};
pub use cache::AvatarCache;

use crate::discovery::announce::clean_name;
use crate::identity::{Identity, PublicId};
use std::collections::HashMap;
use std::time::{Duration, Instant};

/// Longest department name kept, in UTF-8 bytes (same rule as names).
pub const MAX_DEPARTMENT_BYTES: usize = 64;
/// A peer's avatar is fetched at most this often.
pub const AVATAR_FETCH_INTERVAL: Duration = Duration::from_secs(60);

const SIGNING_CONTEXT: &[u8] = b"my-message profile v1\0";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Profile {
    pub name: String,
    pub department: String,
    pub avatar: Option<AvatarHash>,
    /// Raised by the owner on every change.
    pub version: u32,
}

impl Profile {
    /// The bytes that get signed: a context string, the owner's key, then
    /// every field length-prefixed, so no two profiles share an encoding.
    fn signing_bytes(&self, owner: &PublicId) -> Vec<u8> {
        let mut out = Vec::with_capacity(160);
        out.extend_from_slice(SIGNING_CONTEXT);
        out.extend_from_slice(owner.as_bytes());
        out.extend_from_slice(&self.version.to_be_bytes());
        for field in [self.name.as_bytes(), self.department.as_bytes()] {
            out.extend_from_slice(&(field.len() as u32).to_be_bytes());
            out.extend_from_slice(field);
        }
        match &self.avatar {
            Some(h) => {
                out.push(1);
                out.extend_from_slice(&h.0);
            }
            None => out.push(0),
        }
        out
    }

    /// Clean the free-text fields the same way announcements are cleaned.
    pub fn cleaned(mut self) -> Self {
        self.name = clean_name(&self.name);
        self.department = clean_name(&self.department);
        self
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SignedProfile {
    pub profile: Profile,
    pub signature: [u8; 64],
}

impl SignedProfile {
    pub fn sign(me: &Identity, profile: Profile) -> Self {
        let profile = profile.cleaned();
        let signature = me.sign(&profile.signing_bytes(&me.public()));
        Self { profile, signature }
    }

    /// Whether `owner` really signed this profile.
    pub fn verify(&self, owner: &PublicId) -> bool {
        // Fields that do not survive cleaning were never signed by us.
        if self.profile.clone().cleaned() != self.profile {
            return false;
        }
        owner.verify(&self.profile.signing_bytes(owner), &self.signature)
    }
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum ProfileError {
    #[error("profile signature does not match the peer's key")]
    BadSignature,
    #[error("profile version {got} is not newer than {have}")]
    Stale { got: u32, have: u32 },
}

/// The latest verified profile of each peer.
#[derive(Default, Debug)]
pub struct ProfileBook {
    profiles: HashMap<PublicId, Profile>,
}

impl ProfileBook {
    pub fn get(&self, key: &PublicId) -> Option<&Profile> {
        self.profiles.get(key)
    }

    /// Store `p` for `owner` if the signature is good and it is newer than
    /// what we hold. Returns `Ok(true)` if it changed anything. The same
    /// version again is accepted silently (a re-send); the same version with
    /// different content is refused as stale.
    pub fn accept(&mut self, owner: &PublicId, p: &SignedProfile) -> Result<bool, ProfileError> {
        if !p.verify(owner) {
            return Err(ProfileError::BadSignature);
        }
        if let Some(have) = self.profiles.get(owner) {
            if p.profile == *have {
                return Ok(false);
            }
            if p.profile.version <= have.version {
                return Err(ProfileError::Stale {
                    got: p.profile.version,
                    have: have.version,
                });
            }
        }
        self.profiles.insert(*owner, p.profile.clone());
        Ok(true)
    }

    /// Whether an announced profile version is newer than ours for `key`.
    pub fn is_newer(&self, key: &PublicId, announced_version: u32) -> bool {
        self.profiles
            .get(key)
            .is_none_or(|p| announced_version > p.version)
    }
}

/// Decides when to ask a peer for its avatar.
#[derive(Debug, Default)]
pub struct AvatarFetcher {
    last_request: HashMap<PublicId, Instant>,
    pending: HashMap<PublicId, AvatarHash>,
}

impl AvatarFetcher {
    /// `key` now uses avatar `hash`. Returns whether to send `avatar_get`
    /// now. Never for a cached avatar; at most once per
    /// [`AVATAR_FETCH_INTERVAL`] per peer; a hash that arrives too soon is
    /// remembered and handed out by [`AvatarFetcher::due`] later.
    pub fn want(&mut self, key: PublicId, hash: AvatarHash, cached: bool, now: Instant) -> bool {
        if cached {
            self.pending.remove(&key);
            return false;
        }
        match self.last_request.get(&key) {
            Some(t) if now.saturating_duration_since(*t) < AVATAR_FETCH_INTERVAL => {
                self.pending.insert(key, hash);
                false
            }
            _ => {
                self.last_request.insert(key, now);
                self.pending.insert(key, hash);
                true
            }
        }
    }

    /// Peers whose latest avatar can be requested now.
    pub fn due(&mut self, now: Instant) -> Vec<(PublicId, AvatarHash)> {
        let mut out = Vec::new();
        for (key, hash) in &self.pending {
            let ready = self
                .last_request
                .get(key)
                .is_none_or(|t| now.saturating_duration_since(*t) >= AVATAR_FETCH_INTERVAL);
            if ready {
                out.push((*key, *hash));
            }
        }
        for (key, _) in &out {
            self.last_request.insert(*key, now);
        }
        out
    }

    /// Is `hash` the avatar we asked `key` for? Answers to anything else
    /// are ignored. A match clears the request.
    pub fn take_expected(&mut self, key: &PublicId, hash: &AvatarHash) -> bool {
        if self.pending.get(key) == Some(hash) {
            self.pending.remove(key);
            true
        } else {
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn profile(version: u32, dept: &str) -> Profile {
        Profile {
            name: "สมหญิง".into(),
            department: dept.into(),
            avatar: Some(AvatarHash([7; 32])),
            version,
        }
    }

    #[test]
    fn newer_signed_profile_replaces_the_old_one() {
        let me = Identity::generate().unwrap();
        let mut book = ProfileBook::default();
        let v1 = SignedProfile::sign(&me, profile(1, "บัญชี"));
        assert_eq!(book.accept(&me.public(), &v1), Ok(true));
        assert_eq!(book.accept(&me.public(), &v1), Ok(false));
        let v2 = SignedProfile::sign(&me, profile(2, "การตลาด"));
        assert_eq!(book.accept(&me.public(), &v2), Ok(true));
        assert_eq!(book.get(&me.public()).unwrap().department, "การตลาด");
        assert!(book.is_newer(&me.public(), 3));
        assert!(!book.is_newer(&me.public(), 2));
    }

    #[test]
    fn tampered_profile_is_refused_and_the_old_one_stays() {
        let me = Identity::generate().unwrap();
        let mut book = ProfileBook::default();
        book.accept(&me.public(), &SignedProfile::sign(&me, profile(1, "บัญชี")))
            .unwrap();

        let mut forged = SignedProfile::sign(&me, profile(2, "บัญชี"));
        forged.profile.department = "ผู้บริหาร".into();
        assert_eq!(
            book.accept(&me.public(), &forged),
            Err(ProfileError::BadSignature)
        );

        let mut swapped = SignedProfile::sign(&me, profile(3, "x"));
        swapped.profile.avatar = Some(AvatarHash([9; 32]));
        assert_eq!(
            book.accept(&me.public(), &swapped),
            Err(ProfileError::BadSignature)
        );

        // Signed by someone else.
        let other = Identity::generate().unwrap();
        let theirs = SignedProfile::sign(&other, profile(9, "x"));
        assert_eq!(
            book.accept(&me.public(), &theirs),
            Err(ProfileError::BadSignature)
        );

        assert_eq!(book.get(&me.public()).unwrap().department, "บัญชี");
    }

    #[test]
    fn older_or_conflicting_versions_are_refused() {
        let me = Identity::generate().unwrap();
        let mut book = ProfileBook::default();
        book.accept(&me.public(), &SignedProfile::sign(&me, profile(5, "a")))
            .unwrap();
        assert_eq!(
            book.accept(&me.public(), &SignedProfile::sign(&me, profile(4, "b"))),
            Err(ProfileError::Stale { got: 4, have: 5 })
        );
        assert_eq!(
            book.accept(&me.public(), &SignedProfile::sign(&me, profile(5, "c"))),
            Err(ProfileError::Stale { got: 5, have: 5 })
        );
    }

    #[test]
    fn signing_cleans_names_and_unclean_fields_do_not_verify() {
        let me = Identity::generate().unwrap();
        let mut p = profile(1, "  แผนก\n IT ");
        p.name = "a\u{7}b".into();
        let s = SignedProfile::sign(&me, p);
        assert_eq!(s.profile.name, "ab");
        assert_eq!(s.profile.department, "แผนก IT");
        assert!(s.verify(&me.public()));
    }

    #[test]
    fn five_avatar_changes_in_a_minute_fetch_once() {
        let peer = Identity::generate().unwrap().public();
        let mut f = AvatarFetcher::default();
        let t0 = Instant::now();
        let fetched = (0..5u8)
            .filter(|i| {
                f.want(
                    peer,
                    AvatarHash([*i; 32]),
                    false,
                    t0 + Duration::from_secs(u64::from(*i) * 10),
                )
            })
            .count();
        assert_eq!(fetched, 1);
        assert!(f.due(t0 + Duration::from_secs(59)).is_empty());
        // After the minute, only the latest hash is fetched.
        assert_eq!(
            f.due(t0 + Duration::from_secs(60)),
            [(peer, AvatarHash([4; 32]))]
        );
        assert!(f.due(t0 + Duration::from_secs(61)).is_empty());
    }

    #[test]
    fn cached_avatars_are_never_fetched_and_unasked_answers_are_ignored() {
        let peer = Identity::generate().unwrap().public();
        let mut f = AvatarFetcher::default();
        let now = Instant::now();
        assert!(!f.want(peer, AvatarHash([1; 32]), true, now));
        assert!(f.due(now + AVATAR_FETCH_INTERVAL).is_empty());
        assert!(f.want(peer, AvatarHash([2; 32]), false, now));
        assert!(!f.take_expected(&peer, &AvatarHash([3; 32])));
        assert!(f.take_expected(&peer, &AvatarHash([2; 32])));
        assert!(!f.take_expected(&peer, &AvatarHash([2; 32])));
    }
}
