//! Finding other my-message machines on the LAN without a server.
//!
//! * [`announce`]: what we announce (mDNS TXT and UDP hello).
//! * [`presence`]: online / away / offline, keyed by public key.
//! * [`subnet`]: user-added subnets, size limit and probe pacing.
//! * [`service`]: the running service that ties them together.

pub mod announce;
pub mod presence;
pub mod service;
pub mod subnet;

pub use announce::{Announcement, Hello, HelloKind};
pub use presence::{OFFLINE_AFTER, Presence, PresenceEvent, PresenceTracker};
pub use service::{
    Discovery, DiscoveryConfig, DiscoveryError, NetInterface, list_interfaces, may_connect,
};
pub use subnet::{MAX_SUBNET_PREFIX, Target, TargetError};

/// mDNS service type.
pub const SERVICE_TYPE: &str = "_mymsg._tcp.local.";
/// Default app port (TCP for the channel, UDP for hellos).
pub const DEFAULT_PORT: u16 = 47800;
