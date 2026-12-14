//! The running discovery service: mDNS announce + browse, the UDP hello
//! socket (subnet probes and heartbeats), and the offline timeout.
//!
//! Three threads feed one [`PresenceTracker`]; its events come out of
//! [`Discovery::events`].
//!
//! * **mDNS** finds peers on the local segment and hears their goodbyes.
//! * **Heartbeats**: every [`DiscoveryConfig::heartbeat_every`] a `Beat`
//!   hello goes to each online peer. mDNS alone only reports changes, so the
//!   beats are what keep a live peer from timing out after 30 s, and they
//!   carry the away bit.
//! * **Probes** go to user-added subnets on request; anyone running the app
//!   there answers with a `Reply`.
//!
//! Hidden mode: no mDNS registration, probes are neither sent nor answered,
//! and beats go only to verified contacts. Other peers are still seen.
//!
//! Known limit: the key inside a hello is not authenticated (the Noise
//! handshake is what proves a key). Someone who knows a verified contact's
//! public key and sends hellos with it can learn that a hidden user is online.
//! Messages stay safe, because the handshake still fails for them.

use super::announce::{Announcement, Hello, HelloKind, MAX_HELLO_BYTES};
use super::presence::{OFFLINE_AFTER, Presence, PresenceEvent, PresenceTracker};
use super::subnet::{self, DEFAULT_PROBE_RATE, Pacer, Target, TargetError};
use super::{DEFAULT_PORT, SERVICE_TYPE};
use crate::identity::PublicId;
use mdns_sd::{IfKind, ServiceDaemon, ServiceEvent, ServiceInfo};
use std::collections::HashSet;
use std::net::{IpAddr, Ipv4Addr, SocketAddr, UdpSocket};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

const POLL: Duration = Duration::from_millis(200);

#[derive(Clone, Debug)]
pub struct DiscoveryConfig {
    /// UDP port for hellos; the same number is announced for TCP. 0 picks one.
    pub port: u16,
    /// Port probed in user-added subnets (other machines' app port).
    pub probe_port: u16,
    /// Network interface to announce on (`None`: all).
    pub interface: Option<String>,
    pub hidden: bool,
    /// Turn mDNS off (tests, or networks where it is blocked).
    pub use_mdns: bool,
    pub offline_after: Duration,
    pub heartbeat_every: Duration,
    pub probe_rate: u32,
}

impl Default for DiscoveryConfig {
    fn default() -> Self {
        Self {
            port: DEFAULT_PORT,
            probe_port: DEFAULT_PORT,
            interface: None,
            hidden: false,
            use_mdns: true,
            offline_after: OFFLINE_AFTER,
            heartbeat_every: Duration::from_secs(10),
            probe_rate: DEFAULT_PROBE_RATE,
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum DiscoveryError {
    #[error(transparent)]
    Io(#[from] std::io::Error),
    #[error("mDNS: {0}")]
    Mdns(#[from] mdns_sd::Error),
}

/// Whether an incoming connection from a peer may be accepted. In hidden
/// mode only verified contacts get through; group 5 calls this right after
/// the handshake has proven the peer's key.
pub fn may_connect(hidden: bool, peer_is_verified: bool) -> bool {
    !hidden || peer_is_verified
}

/// A network interface the user can pick.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NetInterface {
    pub name: String,
    pub addrs: Vec<IpAddr>,
}

/// Non-loopback interfaces with their addresses, for the settings screen.
pub fn list_interfaces() -> std::io::Result<Vec<NetInterface>> {
    let mut out: Vec<NetInterface> = Vec::new();
    for i in if_addrs::get_if_addrs()? {
        if i.is_loopback() {
            continue;
        }
        match out.iter_mut().find(|n| n.name == i.name) {
            Some(n) => n.addrs.push(i.ip()),
            None => out.push(NetInterface {
                name: i.name.clone(),
                addrs: vec![i.ip()],
            }),
        }
    }
    Ok(out)
}

struct State {
    me: Announcement,
    away: bool,
    hidden: bool,
    interface: Option<String>,
    verified: HashSet<PublicId>,
    tracker: PresenceTracker,
    targets: Vec<Target>,
    registered: Option<String>,
    reply_pacer: Pacer,
}

struct Shared {
    state: Mutex<State>,
    socket: UdpSocket,
    port: u16,
    daemon: Option<ServiceDaemon>,
    stop: AtomicBool,
    probing: AtomicBool,
    events: Sender<PresenceEvent>,
    config: DiscoveryConfig,
}

impl Shared {
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn emit(&self, events: Vec<PresenceEvent>) {
        for e in events {
            // The receiver is owned by `Discovery`; if it is gone we are
            // shutting down anyway.
            let _ = self.events.send(e);
        }
    }

    fn send_hello(&self, kind: HelloKind, to: SocketAddr, st: &State) {
        let pkt = Hello {
            kind,
            away: st.away,
            announcement: st.me.clone(),
        }
        .encode();
        // UDP is best effort: an unreachable peer simply times out.
        let _ = self.socket.send_to(&pkt, to);
    }

    fn register(&self, st: &mut State) -> Result<(), DiscoveryError> {
        let Some(daemon) = &self.daemon else {
            return Ok(());
        };
        if st.hidden {
            return Ok(());
        }
        let instance = st.me.instance_name();
        let txt = st.me.txt();
        let info = ServiceInfo::new(
            SERVICE_TYPE,
            &instance,
            &format!("{instance}.local."),
            "",
            self.port,
            &txt[..],
        )?
        .enable_addr_auto();
        st.registered = Some(info.get_fullname().to_owned());
        daemon.register(info)?;
        Ok(())
    }

    fn unregister(&self, st: &mut State) {
        if let (Some(daemon), Some(name)) = (&self.daemon, st.registered.take())
            && let Ok(rx) = daemon.unregister(&name)
        {
            // Wait briefly so the goodbye packet goes out before we move on.
            let _ = rx.recv_timeout(Duration::from_secs(1));
        }
    }

    fn beat(&self, st: &State) {
        let mut sent = HashSet::new();
        for (key, addr) in st.tracker.online() {
            if !st.hidden || st.verified.contains(&key) {
                self.send_hello(HelloKind::Beat, addr, st);
                sent.insert(key);
            }
        }
        if st.hidden {
            // Let verified contacts know we are back, at their last address.
            for (key, addr) in st.tracker.known() {
                if st.verified.contains(&key) && !sent.contains(&key) {
                    self.send_hello(HelloKind::Beat, addr, st);
                }
            }
        }
    }
}

pub struct Discovery {
    shared: Arc<Shared>,
    /// Behind a mutex so `Discovery` can be shared between threads.
    events: Mutex<Receiver<PresenceEvent>>,
    threads: Vec<JoinHandle<()>>,
}

impl std::fmt::Debug for Discovery {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Discovery")
            .field("port", &self.shared.port)
            .finish_non_exhaustive()
    }
}

impl Discovery {
    pub fn start(me: Announcement, config: DiscoveryConfig) -> Result<Self, DiscoveryError> {
        let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, config.port))?;
        socket.set_read_timeout(Some(POLL))?;
        let port = socket.local_addr()?.port();

        let (daemon, browse) = if config.use_mdns {
            let d = ServiceDaemon::new()?;
            let rx = d.browse(SERVICE_TYPE)?;
            (Some(d), Some(rx))
        } else {
            (None, None)
        };

        let (tx, rx) = channel();
        let shared = Arc::new(Shared {
            state: Mutex::new(State {
                me,
                away: false,
                hidden: config.hidden,
                interface: None,
                verified: HashSet::new(),
                tracker: PresenceTracker::new(config.offline_after),
                targets: Vec::new(),
                registered: None,
                reply_pacer: Pacer::per_second(config.probe_rate),
            }),
            socket,
            port,
            daemon,
            stop: AtomicBool::new(false),
            probing: AtomicBool::new(false),
            events: tx,
            config: config.clone(),
        });

        let mut d = Self {
            shared: shared.clone(),
            events: Mutex::new(rx),
            threads: Vec::new(),
        };
        d.set_interface(config.interface.clone())?;

        if let Some(browse) = browse {
            let s = shared.clone();
            d.threads
                .push(std::thread::spawn(move || mdns_loop(&s, &browse)));
        }
        let s = shared.clone();
        d.threads.push(std::thread::spawn(move || udp_loop(&s)));
        let s = shared;
        d.threads.push(std::thread::spawn(move || tick_loop(&s)));
        Ok(d)
    }

    /// The UDP (and announced TCP) port actually in use.
    pub fn port(&self) -> u16 {
        self.shared.port
    }

    /// Presence events. Lock it from one consumer thread.
    pub fn events(&self) -> MutexGuard<'_, Receiver<PresenceEvent>> {
        self.events.lock().unwrap_or_else(|p| p.into_inner())
    }

    pub fn presence(&self, key: &PublicId) -> Presence {
        self.shared.state().tracker.presence(key)
    }

    pub fn is_online(&self, key: &PublicId) -> bool {
        self.shared.state().tracker.is_online(key)
    }

    pub fn address(&self, key: &PublicId) -> Option<SocketAddr> {
        self.shared.state().tracker.address(key)
    }

    /// What `key` last announced (name, avatar hash, versions).
    pub fn announcement(&self, key: &PublicId) -> Option<Announcement> {
        self.shared.state().tracker.announcement(key).cloned()
    }

    pub fn online(&self) -> Vec<(PublicId, SocketAddr)> {
        self.shared.state().tracker.online()
    }

    pub fn is_hidden(&self) -> bool {
        self.shared.state().hidden
    }

    /// Change what is announced (new name, avatar or profile version).
    pub fn update_announcement(&self, me: Announcement) -> Result<(), DiscoveryError> {
        let mut st = self.shared.state();
        self.shared.unregister(&mut st);
        st.me = me;
        self.shared.register(&mut st)?;
        self.shared.beat(&st);
        Ok(())
    }

    /// Set "away"; peers learn it from the next heartbeat, sent right now.
    pub fn set_away(&self, away: bool) {
        let mut st = self.shared.state();
        st.away = away;
        self.shared.beat(&st);
    }

    pub fn set_hidden(&self, hidden: bool) -> Result<(), DiscoveryError> {
        let mut st = self.shared.state();
        if st.hidden == hidden {
            return Ok(());
        }
        st.hidden = hidden;
        if hidden {
            self.shared.unregister(&mut st);
        } else {
            self.shared.register(&mut st)?;
        }
        Ok(())
    }

    /// Keys of verified contacts (from the trust book), used in hidden mode.
    pub fn set_verified(&self, keys: impl IntoIterator<Item = PublicId>) {
        self.shared.state().verified = keys.into_iter().collect();
    }

    /// Announce and browse only on `name` (`None`: every interface).
    pub fn set_interface(&self, name: Option<String>) -> Result<(), DiscoveryError> {
        let mut st = self.shared.state();
        if let Some(daemon) = &self.shared.daemon {
            self.shared.unregister(&mut st);
            match &name {
                Some(n) => {
                    daemon.disable_interface(IfKind::All)?;
                    daemon.enable_interface(IfKind::Name(n.clone()))?;
                }
                None => daemon.enable_interface(IfKind::All)?,
            }
        }
        st.interface = name;
        self.shared.register(&mut st)
    }

    pub fn interface(&self) -> Option<String> {
        self.shared.state().interface.clone()
    }

    /// Add an IP or subnet to probe. Subnets larger than /22 are refused.
    pub fn add_target(&self, s: &str) -> Result<Target, TargetError> {
        let t: Target = s.parse()?;
        let mut st = self.shared.state();
        if !st.targets.contains(&t) {
            st.targets.push(t);
        }
        Ok(t)
    }

    pub fn remove_target(&self, t: &Target) {
        self.shared.state().targets.retain(|x| x != t);
    }

    pub fn targets(&self) -> Vec<Target> {
        self.shared.state().targets.clone()
    }

    /// Probe every added target once, in the background, paced. Does
    /// nothing in hidden mode or while a round is still running.
    pub fn probe_now(&self) {
        let (targets, hidden) = {
            let st = self.shared.state();
            (st.targets.clone(), st.hidden)
        };
        if hidden || targets.is_empty() || self.shared.probing.swap(true, Ordering::SeqCst) {
            return;
        }
        let s = self.shared.clone();
        std::thread::spawn(move || {
            let mut pacer = Pacer::per_second(s.config.probe_rate);
            subnet::probe(&targets, s.config.probe_port, &mut pacer, &s.stop, |to| {
                let st = s.state();
                s.send_hello(HelloKind::Probe, to, &st);
            });
            s.probing.store(false, Ordering::SeqCst);
        });
    }

    /// Say goodbye on mDNS and stop every thread.
    pub fn shutdown(mut self) {
        self.stop_all();
    }

    fn stop_all(&mut self) {
        if self.shared.stop.swap(true, Ordering::SeqCst) {
            return;
        }
        {
            let mut st = self.shared.state();
            self.shared.unregister(&mut st);
        }
        if let Some(d) = &self.shared.daemon
            && let Ok(rx) = d.shutdown()
        {
            let _ = rx.recv_timeout(Duration::from_secs(1));
        }
        for t in self.threads.drain(..) {
            let _ = t.join();
        }
    }
}

impl Drop for Discovery {
    fn drop(&mut self) {
        self.stop_all();
    }
}

fn pick_addr(addrs: impl Iterator<Item = IpAddr>) -> Option<IpAddr> {
    let all: Vec<IpAddr> = addrs.collect();
    let score = |ip: &IpAddr| match ip {
        IpAddr::V4(v4) if !v4.is_loopback() && !v4.is_link_local() => 0,
        IpAddr::V4(v4) if !v4.is_loopback() => 1,
        IpAddr::V6(_) => 2,
        IpAddr::V4(_) => 3,
    };
    all.into_iter().min_by_key(score)
}

fn mdns_loop(s: &Shared, browse: &mdns_sd::Receiver<ServiceEvent>) {
    let suffix = format!(".{SERVICE_TYPE}");
    while !s.stop.load(Ordering::Relaxed) {
        let Ok(event) = browse.recv_timeout(POLL) else {
            continue;
        };
        match event {
            ServiceEvent::ServiceResolved(rs) => {
                let Ok(ann) = Announcement::from_txt(|k| rs.txt_properties.get_property_val_str(k))
                else {
                    continue;
                };
                // The instance name must match the announced key, so one
                // peer cannot remove another's entry by name.
                if rs.fullname != format!("{}{suffix}", ann.instance_name()) {
                    continue;
                }
                let Some(ip) = pick_addr(rs.addresses.iter().map(|a| a.to_ip_addr())) else {
                    continue;
                };
                let mut st = s.state();
                if ann.key == st.me.key {
                    continue;
                }
                let ev = st
                    .tracker
                    .seen(ann, SocketAddr::new(ip, rs.port), None, Instant::now());
                // Answer a newcomer at once so it sees us before the next beat.
                if ev.iter().any(|e| matches!(e, PresenceEvent::Up { .. })) {
                    s.beat(&st);
                }
                drop(st);
                s.emit(ev);
            }
            ServiceEvent::ServiceRemoved(_, fullname) => {
                let Some(instance) = fullname.strip_suffix(&suffix) else {
                    continue;
                };
                let mut st = s.state();
                let ev = st
                    .tracker
                    .key_for_instance(instance)
                    .and_then(|k| st.tracker.goodbye(&k));
                drop(st);
                s.emit(ev.into_iter().collect());
            }
            _ => {}
        }
    }
}

fn udp_loop(s: &Shared) {
    let mut buf = [0u8; MAX_HELLO_BYTES + 1];
    while !s.stop.load(Ordering::Relaxed) {
        let (n, from) = match s.socket.recv_from(&mut buf) {
            Ok(r) => r,
            // Timeouts, and on Windows ICMP "port unreachable" from earlier
            // sends, show up here; neither is fatal.
            Err(_) => continue,
        };
        let Ok(hello) = Hello::decode(&buf[..n]) else {
            continue;
        };
        let mut st = s.state();
        if hello.announcement.key == st.me.key {
            continue;
        }
        let away = (hello.kind == HelloKind::Beat).then_some(hello.away);
        let ev = st
            .tracker
            .seen(hello.announcement, from, away, Instant::now());
        if hello.kind == HelloKind::Probe && !st.hidden && st.reply_pacer.try_take(Instant::now()) {
            s.send_hello(HelloKind::Reply, from, &st);
        }
        drop(st);
        s.emit(ev);
    }
}

fn tick_loop(s: &Shared) {
    let mut last_beat = Instant::now();
    while !s.stop.load(Ordering::Relaxed) {
        std::thread::sleep(POLL);
        let now = Instant::now();
        let mut st = s.state();
        let ev = st.tracker.expire(now);
        if now.duration_since(last_beat) >= s.config.heartbeat_every {
            last_beat = now;
            s.beat(&st);
        }
        drop(st);
        s.emit(ev);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hidden_mode_only_lets_verified_peers_connect() {
        assert!(may_connect(false, false));
        assert!(may_connect(false, true));
        assert!(may_connect(true, true));
        assert!(!may_connect(true, false));
    }

    #[test]
    fn prefers_a_routable_ipv4_address() {
        let addrs: Vec<IpAddr> = ["127.0.0.1", "fe80::1", "169.254.3.3", "192.168.1.20"]
            .iter()
            .map(|s| s.parse().unwrap())
            .collect();
        assert_eq!(
            pick_addr(addrs.into_iter()),
            Some("192.168.1.20".parse().unwrap())
        );
    }

    #[test]
    fn interfaces_can_be_listed() {
        let list = list_interfaces().unwrap();
        assert!(list.iter().all(|i| !i.addrs.is_empty()));
    }
}
