//! Early inputs over the Slippi wire (Melee Unlocked's 0xE1), between two clients on real loopback UDP: who announces
//! them, that the sampler thread's off-thread datagrams arrive next to the game thread's own unsequenced pads (one
//! shared group counter: none dropped as a duplicate), and that a peer that did not announce them gets none.
use melee_net::slippi::{Client, Note, Selections, Status, PAD_WIRE};
use melee_net::transport::{Addr, Transport, UdpTransport};
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::sync::Arc;
use std::time::{Duration, Instant};

fn pair(early_a: bool, early_b: bool) -> (Client, Client) {
    let a = UdpTransport::open(0x7F000001, 0).unwrap();
    let b = UdpTransport::open(0x7F000001, 0).unwrap();
    let (pa, pb) = (a.local_port(), b.local_port());
    let mut ca = Client::new(Box::new(a), 1, Addr::new(0x7F000001, pb), 0);
    let mut cb = Client::new(Box::new(b), 0, Addr::new(0x7F000001, pa), 1);
    ca.early_local = early_a;
    cb.early_local = early_b;
    let (t0, mut locked) = (Instant::now(), false);
    // each side's selections in, as before every match's pads, and so its hello (reliable, right after the link is up)
    while ca.remote_selections().is_none() || cb.remote_selections().is_none() {
        ca.poll();
        cb.poll();
        if !locked && ca.status == Status::Connected && cb.status == Status::Connected {
            locked = true;
            let s = Selections { character_id: 2, is_character_selected: true, ..Default::default() };
            ca.set_match_selections(s);
            cb.set_match_selections(s);
        }
        assert!(t0.elapsed() < Duration::from_secs(10), "connect timed out");
        std::thread::sleep(Duration::from_millis(1));
    }
    (ca, cb)
}

#[test]
fn early_pads_cross_between_our_builds() {
    let (mut ca, mut cb) = pair(true, true);
    assert!(ca.early_both() && cb.early_both(), "both announced early inputs in the hello");
    // no build message between our builds: neither looks like Melee Unlocked to the other
    assert!(ca.remote_build().is_none() && cb.remote_build().is_none());
    let tx = ca.early_tx().expect("a thread send path on a UDP link");
    // the sampler thread sends 200 early pads while this thread sends 200 pads, all unsequenced on the same link (a client
    // keeps 64 of them between two calls, which is little on a busy machine: it waits for this thread)
    let taken = Arc::new(AtomicUsize::new(0));
    let t = taken.clone();
    let h = std::thread::spawn(move || {
        for i in 0..200 {
            while i as usize >= t.load(Relaxed) + 60 {
                std::thread::yield_now();
            }
            assert!(tx.send(1000 + i, &[i as u8, 0, 1, 2, 3, 4, 5, 6]));
            std::thread::sleep(Duration::from_micros(300));
        }
    });
    let (mut early, mut pads) = (Vec::new(), 0);
    for f in 1..=200 {
        ca.send_pad(f, [f as u8; PAD_WIRE], 0, 0);
        ca.flush();
        // the peer acks as it goes (the pad queue is the unacked pads)
        ca.poll();
        cb.poll();
        early.extend(cb.take_early_pads());
        taken.store(early.len(), Relaxed);
        while let Some(n) = cb.next_note() {
            pads += matches!(n, Note::Pad { .. }) as i32;
        }
        std::thread::sleep(Duration::from_micros(300));
    }
    let t0 = Instant::now();
    while (early.len() < 200 || pads < 200) && t0.elapsed() < Duration::from_secs(5) {
        ca.poll();
        cb.poll();
        early.extend(cb.take_early_pads());
        taken.store(early.len(), Relaxed);
        while let Some(n) = cb.next_note() {
            pads += matches!(n, Note::Pad { .. }) as i32;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    assert_eq!(pads, 200, "every pad in (none dropped as a duplicate unsequenced group)");
    assert_eq!(early.len(), 200, "every early pad in");
    assert!(early.iter().enumerate().all(|(i, &(port, t, p))| port == 1 && t == 1000 + i as i32 && p[0] == i as u8 && p[7] == 6));
    assert_eq!(cb.early_dropped, 0);
    h.join().unwrap();
}

#[test]
fn no_early_pads_to_a_peer_that_did_not_announce_them() {
    // B has early inputs off: its hello has no early bit, so A has no send path and B would drop any it got
    let (ca, mut cb) = pair(true, false);
    assert!(!ca.peer_takes_early() && ca.early_tx().is_none());
    assert!(cb.peer_takes_early() && !cb.early_both() && cb.early_tx().is_none());
    // a 0xE1 forced onto the link anyway is dropped by B (this side has them off)
    let mut ca = ca;
    let p = melee_net::slippi::encode_early_pad(1, 5, &[1; 8]);
    ca.host.send(ca.host.peers.iter().position(|p| p.connected()).unwrap(), 1, &p, false);
    ca.flush();
    let t0 = Instant::now();
    while cb.early_dropped == 0 && t0.elapsed() < Duration::from_secs(2) {
        cb.poll();
        std::thread::sleep(Duration::from_millis(1));
    }
    assert_eq!(cb.early_dropped, 1);
    assert_eq!(cb.take_early_pads().count(), 0);
}
