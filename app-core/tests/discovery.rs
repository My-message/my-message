//! Two or three discovery instances in one process, talking over the real
//! network stack.
//!
//! The UDP tests (probe, heartbeat, away, hidden) run everywhere. The mDNS
//! tests need multicast on a real interface, so they are `#[ignore]`d and run
//! by hand: `cargo test -p app-core --test discovery -- --include-ignored`.

use app_core::discovery::{
    Announcement, Discovery, DiscoveryConfig, Presence, PresenceEvent, may_connect,
};
use app_core::identity::{Identity, PublicId};
use std::time::{Duration, Instant};

fn me(name: &str) -> Announcement {
    Announcement::new(Identity::generate().unwrap().public(), name, None, 1)
}

/// Fast timings and no mDNS, so the tests are quick and need no multicast.
fn udp_only(probe_port: u16) -> DiscoveryConfig {
    DiscoveryConfig {
        port: 0,
        probe_port,
        use_mdns: false,
        offline_after: Duration::from_millis(1500),
        heartbeat_every: Duration::from_millis(300),
        ..DiscoveryConfig::default()
    }
}

fn mdns() -> DiscoveryConfig {
    DiscoveryConfig {
        port: 0,
        ..DiscoveryConfig::default()
    }
}

/// Wait up to `within` for an event about `key` that matches `pred`.
fn wait_for(
    d: &Discovery,
    key: PublicId,
    within: Duration,
    pred: impl Fn(&PresenceEvent) -> bool,
) -> Option<Duration> {
    let start = Instant::now();
    while let Some(left) = within.checked_sub(start.elapsed()) {
        match d.events().recv_timeout(left) {
            Ok(e) if about(&e) == key && pred(&e) => return Some(start.elapsed()),
            Ok(_) => {}
            Err(_) => return None,
        }
    }
    None
}

fn about(e: &PresenceEvent) -> PublicId {
    match e {
        PresenceEvent::Up { announcement, .. } | PresenceEvent::Changed { announcement, .. } => {
            announcement.key
        }
        PresenceEvent::Away { key, .. } | PresenceEvent::Down { key } => *key,
    }
}

fn is_up(e: &PresenceEvent) -> bool {
    matches!(e, PresenceEvent::Up { .. })
}

fn is_down(e: &PresenceEvent) -> bool {
    matches!(e, PresenceEvent::Down { .. })
}

#[test]
fn probing_a_subnet_finds_the_peer_both_ways() {
    let (a_me, b_me) = (me("A"), me("B"));
    let b = Discovery::start(b_me.clone(), udp_only(0)).unwrap();
    let a = Discovery::start(a_me.clone(), udp_only(b.port())).unwrap();

    a.add_target("127.0.0.1/32").unwrap();
    assert!(a.add_target("10.0.0.0/21").is_err());
    a.probe_now();

    assert!(wait_for(&b, a_me.key, Duration::from_secs(3), is_up).is_some());
    assert!(wait_for(&a, b_me.key, Duration::from_secs(3), is_up).is_some());
    assert_eq!(a.presence(&b_me.key), Presence::Online);
}

#[test]
fn heartbeats_keep_peers_online_and_silence_takes_them_offline() {
    let (a_me, b_me) = (me("A"), me("B"));
    let b = Discovery::start(b_me.clone(), udp_only(0)).unwrap();
    let a = Discovery::start(a_me.clone(), udp_only(b.port())).unwrap();
    a.add_target("127.0.0.1").unwrap();
    a.probe_now();
    assert!(wait_for(&a, b_me.key, Duration::from_secs(3), is_up).is_some());

    // Longer than the 1.5 s timeout, and still online thanks to heartbeats.
    assert!(wait_for(&a, b_me.key, Duration::from_secs(3), is_down).is_none());
    assert_eq!(a.presence(&b_me.key), Presence::Online);

    // B vanishes without saying goodbye (no mDNS here): offline after the timeout.
    drop(b);
    let took = wait_for(&a, b_me.key, Duration::from_secs(4), is_down).expect("went offline");
    assert!(took >= Duration::from_millis(1000), "too early: {took:?}");
    assert_eq!(a.presence(&b_me.key), Presence::Offline);
}

#[test]
fn away_status_reaches_the_other_side() {
    let (a_me, b_me) = (me("A"), me("B"));
    let b = Discovery::start(b_me.clone(), udp_only(0)).unwrap();
    let a = Discovery::start(a_me.clone(), udp_only(b.port())).unwrap();
    a.add_target("127.0.0.1").unwrap();
    a.probe_now();
    assert!(wait_for(&b, a_me.key, Duration::from_secs(3), is_up).is_some());
    assert!(wait_for(&a, b_me.key, Duration::from_secs(3), is_up).is_some());

    b.set_away(true);
    let away = |e: &PresenceEvent| matches!(e, PresenceEvent::Away { away: true, .. });
    assert!(wait_for(&a, b_me.key, Duration::from_secs(2), away).is_some());
    assert_eq!(a.presence(&b_me.key), Presence::Away);
    // Away is still reachable.
    assert!(a.address(&b_me.key).is_some());
}

#[test]
fn hidden_user_is_invisible_to_unverified_but_reaches_verified() {
    let hidden_me = me("Hidden");
    let mut cfg = udp_only(0);
    cfg.hidden = true;
    let hidden = Discovery::start(hidden_me.clone(), cfg).unwrap();

    let (stranger_me, friend_me) = (me("Stranger"), me("Friend"));
    hidden.set_verified([friend_me.key]);
    let stranger = Discovery::start(stranger_me.clone(), udp_only(hidden.port())).unwrap();
    let friend = Discovery::start(friend_me.clone(), udp_only(hidden.port())).unwrap();

    stranger.add_target("127.0.0.1").unwrap();
    friend.add_target("127.0.0.1").unwrap();
    stranger.probe_now();
    friend.probe_now();

    // The verified friend gets the hidden user's heartbeat...
    assert!(wait_for(&friend, hidden_me.key, Duration::from_secs(3), is_up).is_some());
    // ...the stranger never hears back.
    assert!(wait_for(&stranger, hidden_me.key, Duration::from_secs(2), is_up).is_none());
    assert_eq!(stranger.presence(&hidden_me.key), Presence::Offline);

    // And only the friend's connection would be accepted.
    assert!(may_connect(hidden.is_hidden(), true));
    assert!(!may_connect(hidden.is_hidden(), false));
}

#[test]
#[ignore = "needs mDNS multicast on a real interface"]
fn two_instances_see_each_other_over_mdns_within_5_seconds() {
    let (a_me, b_me) = (me("A"), me("B"));
    let a = Discovery::start(a_me.clone(), mdns()).unwrap();
    let b = Discovery::start(b_me.clone(), mdns()).unwrap();

    let ab = wait_for(&a, b_me.key, Duration::from_secs(5), is_up).expect("A saw B");
    let ba = wait_for(&b, a_me.key, Duration::from_secs(5), is_up).expect("B saw A");
    eprintln!("A saw B after {ab:?}, B saw A after {ba:?}");

    // B quits normally: A sees it go offline within 5 seconds.
    b.shutdown();
    let down = wait_for(&a, b_me.key, Duration::from_secs(5), is_down).expect("B went offline");
    eprintln!("goodbye seen after {down:?}");
}

#[test]
#[ignore = "needs mDNS multicast on a real interface"]
fn hidden_instance_is_not_on_the_radar_over_mdns() {
    let hidden_me = me("Hidden");
    let mut cfg = mdns();
    cfg.hidden = true;
    let _hidden = Discovery::start(hidden_me.clone(), cfg).unwrap();
    let watcher = Discovery::start(me("Watcher"), mdns()).unwrap();
    assert!(wait_for(&watcher, hidden_me.key, Duration::from_secs(5), is_up).is_none());
}
