//! User-added IPs and subnets, probed with unicast hellos.
//!
//! Limits keep this from turning into a network scanner: IPv4 only, nothing
//! larger than a /22 (1024 addresses), and probes are paced to at most
//! [`DEFAULT_PROBE_RATE`] packets a second.

use std::fmt;
use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4};
use std::str::FromStr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// Shortest prefix accepted: a /22.
pub const MAX_SUBNET_PREFIX: u8 = 22;
/// Probe packets per second.
pub const DEFAULT_PROBE_RATE: u32 = 50;

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum TargetError {
    #[error("not an IPv4 address or CIDR subnet")]
    Parse,
    #[error("only IPv4 subnets can be added")]
    Ipv6,
    #[error("subnet too large: the largest allowed is /{max}")]
    TooLarge { max: u8 },
}

/// An IPv4 address (`/32`) or subnet the user added.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Target {
    network: Ipv4Addr,
    prefix: u8,
}

impl Target {
    pub fn network(&self) -> Ipv4Addr {
        self.network
    }

    pub fn prefix(&self) -> u8 {
        self.prefix
    }

    /// Addresses to probe. For /30 and larger subnets the network and
    /// broadcast addresses are skipped.
    pub fn hosts(&self) -> impl Iterator<Item = Ipv4Addr> + use<> {
        let base = u32::from(self.network);
        let size = 1u64 << (32 - self.prefix);
        let (first, last) = if self.prefix <= 30 {
            (1, size - 2)
        } else {
            (0, size - 1)
        };
        (first..=last).map(move |i| Ipv4Addr::from(base + i as u32))
    }
}

impl FromStr for Target {
    type Err = TargetError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let s = s.trim();
        let (ip, prefix) = match s.split_once('/') {
            Some((ip, p)) => (ip, p.parse::<u8>().map_err(|_| TargetError::Parse)?),
            None => (s, 32),
        };
        let ip: Ipv4Addr = match ip.parse() {
            Ok(ip) => ip,
            Err(_) if ip.parse::<std::net::Ipv6Addr>().is_ok() => return Err(TargetError::Ipv6),
            Err(_) => return Err(TargetError::Parse),
        };
        if prefix > 32 {
            return Err(TargetError::Parse);
        }
        if prefix < MAX_SUBNET_PREFIX {
            return Err(TargetError::TooLarge {
                max: MAX_SUBNET_PREFIX,
            });
        }
        let mask = u32::MAX << (32 - prefix);
        Ok(Self {
            network: Ipv4Addr::from(u32::from(ip) & mask),
            prefix,
        })
    }
}

impl fmt::Display for Target {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.prefix == 32 {
            write!(f, "{}", self.network)
        } else {
            write!(f, "{}/{}", self.network, self.prefix)
        }
    }
}

/// Spaces packets out evenly: at most `rate` in any one-second window.
#[derive(Debug)]
pub struct Pacer {
    interval: Duration,
    next: Option<Instant>,
}

impl Pacer {
    pub fn per_second(rate: u32) -> Self {
        Self {
            interval: Duration::from_secs(1) / rate.max(1),
            next: None,
        }
    }

    /// Take a slot if one is free at `now`.
    pub fn try_take(&mut self, now: Instant) -> bool {
        match self.next {
            Some(next) if now < next => false,
            _ => {
                self.next = Some(now + self.interval);
                true
            }
        }
    }

    /// How long until the next slot is free.
    pub fn wait(&self, now: Instant) -> Duration {
        self.next
            .map_or(Duration::ZERO, |n| n.saturating_duration_since(now))
    }
}

/// Send one probe to every host of every target on `port`, paced by
/// `pacer`. Stops early when `stop` is set. Returns how many were sent.
pub fn probe(
    targets: &[Target],
    port: u16,
    pacer: &mut Pacer,
    stop: &AtomicBool,
    mut send: impl FnMut(SocketAddr),
) -> usize {
    let mut sent = 0;
    for host in targets.iter().flat_map(Target::hosts) {
        loop {
            if stop.load(Ordering::Relaxed) {
                return sent;
            }
            let now = Instant::now();
            if pacer.try_take(now) {
                break;
            }
            std::thread::sleep(pacer.wait(now));
        }
        send(SocketAddr::V4(SocketAddrV4::new(host, port)));
        sent += 1;
    }
    sent
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_subnets_and_single_ips() {
        let t: Target = "10.20.3.0/24".parse().unwrap();
        assert_eq!(t.to_string(), "10.20.3.0/24");
        assert_eq!(t.hosts().count(), 254);
        let one: Target = " 10.20.3.7 ".parse().unwrap();
        assert_eq!(
            one.hosts().collect::<Vec<_>>(),
            [Ipv4Addr::new(10, 20, 3, 7)]
        );
        // Host bits are masked off.
        assert_eq!(
            "10.20.3.77/24".parse::<Target>().unwrap().to_string(),
            "10.20.3.0/24"
        );
    }

    #[test]
    fn a_22_is_the_largest_accepted() {
        let t: Target = "10.20.0.0/22".parse().unwrap();
        assert_eq!(t.hosts().count(), 1022);
        assert_eq!(
            "10.20.0.0/21".parse::<Target>(),
            Err(TargetError::TooLarge { max: 22 })
        );
        assert_eq!(
            "0.0.0.0/0".parse::<Target>(),
            Err(TargetError::TooLarge { max: 22 })
        );
        assert_eq!(
            TargetError::TooLarge { max: 22 }.to_string(),
            "subnet too large: the largest allowed is /22"
        );
    }

    #[test]
    fn junk_and_ipv6_are_rejected() {
        for s in ["", "abc", "10.0.0.0/", "10.0.0.0/33", "10.0.0.256/24"] {
            assert_eq!(s.parse::<Target>(), Err(TargetError::Parse), "{s}");
        }
        assert_eq!("fe80::1".parse::<Target>(), Err(TargetError::Ipv6));
    }

    #[test]
    fn pacer_allows_at_most_rate_per_second_on_a_fake_clock() {
        let mut p = Pacer::per_second(DEFAULT_PROBE_RATE);
        let start = Instant::now();
        let taken = (0..2000)
            .filter(|ms| p.try_take(start + Duration::from_millis(*ms)))
            .count();
        // 2 seconds at 50/s.
        assert_eq!(taken, 100);
    }

    #[test]
    fn real_probe_rate_is_limited() {
        // 61 probes at 50/s take at least 1.2 s of wall time.
        let target: Target = "192.0.2.0/26".parse().unwrap(); // TEST-NET-1, 62 hosts
        let mut pacer = Pacer::per_second(DEFAULT_PROBE_RATE);
        let stop = AtomicBool::new(false);
        let mut times = Vec::new();
        let start = Instant::now();
        let sent = probe(&[target], 47800, &mut pacer, &stop, |_| {
            times.push(Instant::now());
        });
        assert_eq!(sent, 62);
        assert!(start.elapsed() >= Duration::from_millis(1200));
        // No one-second window holds more than 50.
        for (i, t) in times.iter().enumerate() {
            let in_window = times[i..]
                .iter()
                .take_while(|u| u.duration_since(*t) < Duration::from_secs(1))
                .count();
            assert!(in_window <= 50, "{in_window} probes within one second");
        }
    }

    #[test]
    fn probing_stops_when_asked() {
        let target: Target = "192.0.2.0/24".parse().unwrap();
        let stop = AtomicBool::new(false);
        let mut pacer = Pacer::per_second(1000);
        let sent = probe(&[target], 1, &mut pacer, &stop, |_| {
            stop.store(true, Ordering::Relaxed)
        });
        assert_eq!(sent, 1);
    }
}
