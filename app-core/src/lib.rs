//! Core of my-message: discovery, identity, encrypted channel, storage.
//!
//! This crate has no dependency on Tauri so it can be tested headless and
//! driven by more than one instance in integration tests.

pub mod applock;
pub mod channel;
pub mod db;
pub mod discovery;
pub mod identity;
pub mod messaging;
pub mod profile;
pub mod transfer;
pub mod trust;

/// Version of the wire protocol this build speaks (`v` in the mDNS TXT record).
pub const PROTOCOL_VERSION: u16 = 1;

/// Version of this crate, shown in the UI's About section.
pub fn version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_matches_manifest() {
        assert_eq!(version(), "0.1.1");
        assert_eq!(PROTOCOL_VERSION, 1);
    }
}
