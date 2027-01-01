//! YouGame's side of an online search in the game, and Hero's blend of it with Slippi's (his `find_match` with a
//! `claim`, driven by `yougame::blend::Coordinator`): the ticket from the app (`mpTicket`), YouGame's queue, the match
//! room (`melee_net::yougame_room`) and the opponent's address, handed to the online select as a Slippi link
//! ([`crate::slippi_np::Paired`]), the same as a Slippi match.
//!
//! Unranked with a Slippi login is the blend: both pools search, the first opponent wins and the other search is
//! cancelled (a YouGame room that comes too late is declined: opened and left). Without a login it is YouGame's queue
//! alone. Agent and scripted runs reach only loopback servers (`Target::Loopback`): a local fake rooms service, and
//! for the Slippi side the local mock (`slippi_np::pair` refuses any other without `--mm-real`, never passed here).

use crate::slippi_np::Paired;
use melee_net::transport::Addr;
use melee_net::yougame_room as yr;
use melee_platform::yougame_mm as ym;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::Duration;

/// How long a cancelled search waits for its searches to end (see `pair`).
const CANCEL_WAIT: Duration = Duration::from_secs(6); // past join_to's 5 s connect: a search mid-connect still ends inside it

/// What a YouGame-side search found: the link and the room it keeps (begin / finish go through it).
pub struct Found {
    pub paired: Paired,
    pub side: ym::Side,
    pub room: Option<(yr::Joined, yr::WsOpener)>,
    /// The punch failed and both seats agreed: the match's datagrams go through the room (the keeper drives it).
    pub relay: Option<melee_net::yougame_relay::Relay>,
}

pub fn compat() -> &'static str {
    // YouGame's lobby rule: [A-Za-z0-9._:-] only (a `/` got every public search refused)
    concat!("gd-melee-rust:", env!("CARGO_PKG_VERSION"))
}

fn log(s: &str) {
    eprintln!("{s}");
}

/// The rooms URL as a WebSocket URL. The app's `mpTicket` answer carries the rooms server's `url` as the web SDK
/// reads it; Hero's client (`parse_url`) takes `https://` / `http://` as well as `wss://` / `ws://` and opens the
/// upgrade on that host, so the same two are mapped here (`Ws::connect_to` knows only ws and wss). A bare host gets
/// `wss://`. Anything else is refused by scheme alone (the URL can carry a token, so it is never put in a message).
pub fn rooms_url(url: &str) -> Result<String, String> {
    let u = url.trim();
    let lower = u.to_ascii_lowercase();
    for (from, to) in [("wss://", "wss://"), ("ws://", "ws://"), ("https://", "wss://"), ("http://", "ws://")] {
        if lower.starts_with(from) {
            return Ok(format!("{to}{}", &u[from.len()..]));
        }
    }
    match u.split_once("://") {
        Some((scheme, _)) => Err(format!("the rooms URL has an unsupported scheme ({})", scheme.chars().take(12).collect::<String>())),
        None if !u.is_empty() && !u.starts_with('/') => Ok(format!("wss://{u}")),
        None => Err("the rooms URL has no host".into()),
    }
}

/// MELEE_YOUGAME_STAGING=1: an agent run's opt-in to YouGame's staging service (rooms-staging.yougame.co only).
pub fn staging_optin() -> bool {
    std::env::var("MELEE_YOUGAME_STAGING").is_ok_and(|v| v == "1")
}

/// `wss://rooms-staging.yougame.co[:port][/...]` exactly: the one remote rooms host an agent run may reach.
fn staging_host(url: &str) -> bool {
    url.strip_prefix("wss://").and_then(|r| r.split([':', '/']).next()).is_some_and(|h| h.eq_ignore_ascii_case("rooms-staging.yougame.co"))
}

/// The rooms URL is reachable here: always in a normal run; only loopback in an agent or scripted one.
fn target(url: &str, agent: bool) -> Result<melee_net::slippi_mm::Target, String> {
    use melee_net::slippi_mm::Target;
    let loopback = url.strip_prefix("ws://").and_then(|r| r.split([':', '/']).next()).and_then(|h| h.parse::<std::net::Ipv4Addr>().ok()).is_some_and(|ip| ip.is_loopback());
    if loopback {
        Ok(Target::Loopback)
    } else if agent && staging_optin() && staging_host(url) {
        // MELEE_YOUGAME_STAGING=1: an agent run may play YouGame's staging rooms (owner, Dec 11: queue tests on
        // staging.yougame.co, never yougame.co), over TLS only
        Ok(Target::Real)
    } else if agent {
        Err("an agent run reaches only a local rooms service".into())
    } else if !url.starts_with("wss://") {
        // the URL carries the ticket: a remote rooms service only over TLS (security audit L8)
        Err("the rooms URL must be wss:// or https://".into())
    } else {
        Ok(Target::Real)
    }
}

/// YouGame's half: ticket -> queue -> room -> the opponent's candidate. `claim` is the blend's say before a room is
/// taken; `waiting` hears the queue's count.
pub fn yougame_side(
    bridge: &mut dyn ym::Bridge,
    mode: i32,
    friends: Option<&str>,
    port: u16,
    code: &str,
    agent: bool,
    cancel: &AtomicBool,
    claim: &mut dyn FnMut() -> bool,
    waiting: &mut dyn FnMut(i32),
) -> Result<Found, String> {
    let t = match friends {
        Some(room) => ym::friend_ticket(bridge, room)?,
        None => ym::request_ticket(bridge, mode, compat(), None)?,
    };
    if friends == Some("") && !cancel.load(Ordering::SeqCst) {
        let answer = bridge.request("mpInvite", "", Duration::from_secs(10));
        if !answer.as_deref().is_some_and(|a| a.split_whitespace().collect::<String>().contains(r#""opened":true"#)) {
            return Err("YouGame could not open the friend picker".into());
        }
    }
    if cancel.load(Ordering::SeqCst) {
        return Err("Cancelled".into());
    }
    let rooms = rooms_url(&t.url)?;
    log(&format!("yougame: rooms url scheme {}", t.url.split("://").next().filter(|_| t.url.contains("://")).unwrap_or("(none)").chars().take(12).collect::<String>()));
    let t = ym::Ticket { url: rooms, ..t };
    let tgt = target(&t.url, agent)?;
    let loopback = matches!(tgt, melee_net::slippi_mm::Target::Loopback);
    let mut opener = yr::WsOpener { url: t.url.clone(), target: tgt };
    let mut ticket = t.ticket.clone();
    let cancelled = || cancel.load(Ordering::SeqCst);
    let mut renew = || {
        if let Some(room) = t.room.as_deref().filter(|_| friends.is_some()) {
            ym::friend_ticket(bridge, room)
        } else {
            ym::request_ticket(bridge, mode, compat(), None)
        }.ok().map(|t| t.ticket)
    };
    let mut say = |s: &str| log(s);
    let mut h = yr::Hooks { cancelled: &cancelled, claim, searching: waiting, renew: &mut renew, now: &yr::now_ms, log: &mut say };
    let (room, pass) = match t.room.clone() {
        Some(r) => {
            if !(h.claim)() {
                yr::decline(&mut opener, &r, &ticket);
                return Err("Cancelled".into());
            }
            (r, ticket.clone())
        }
        None => match yr::queue(&mut opener, &mut ticket, &mut h) {
            yr::QueueEnd::Matched { room, ticket: fresh } => (room, fresh.unwrap_or(ticket.clone())),
            yr::QueueEnd::Cancelled { declined } => {
                if let Some(r) = declined {
                    log(&format!("yougame: declined room {r}"));
                }
                return Err("Cancelled".into());
            }
            yr::QueueEnd::Failed(e) => return Err(e),
        },
    };
    log(&format!("yougame: matched into room {room}"));
    // where the opponent reaches this seat's netplay port (Hero's own-UDP path, melee_net::yougame_punch): `lan`
    // (loopback for a local service, else this machine's address towards the rooms server) and `ext`, the netplay
    // port's address as STUN sees it; then a punch from that port to both of the opponent's, the first that
    // answers (and acks ours) is the match's peer.
    let ip = if loopback {
        std::net::Ipv4Addr::LOCALHOST
    } else {
        use std::net::ToSocketAddrs;
        let host = t.url.split("://").nth(1).and_then(|r| r.split('/').next()).unwrap_or("");
        let host = if host.contains(':') { host.to_string() } else { format!("{host}:443") };
        host.to_socket_addrs().ok().and_then(|mut a| a.next()).and_then(melee_net::slippi_mm::local_ip_towards).unwrap_or(std::net::Ipv4Addr::UNSPECIFIED)
    };
    // the blend's Slippi search (cancelled by the claim just now) can still hold the port for a moment: retry 3 s
    let bind_at = (if loopback { std::net::Ipv4Addr::LOCALHOST } else { std::net::Ipv4Addr::UNSPECIFIED }, port);
    let t_bind = std::time::Instant::now();
    let udp = loop {
        match std::net::UdpSocket::bind(bind_at) {
            Ok(u) => break u,
            Err(e) if port == 0 || t_bind.elapsed() > Duration::from_secs(3) || cancelled() => return Err(format!("netplay port {port}: {e}")),
            Err(_) => std::thread::sleep(Duration::from_millis(10)),
        }
    };
    if t_bind.elapsed() > Duration::from_millis(20) {
        log(&format!("yougame: netplay port free after {} ms (the Slippi search let it go)", t_bind.elapsed().as_millis()));
    }
    let port = udp.local_addr().map(|a| a.port()).unwrap_or(port);
    let stun_list = stun_servers(agent);
    let ext = melee_net::yougame_punch::stun(&udp, &stun_list, &cancelled);
    log(&format!("yougame: STUN {}", if ext.is_some() { "answered" } else if stun_list.is_empty() { "not asked" } else { "did not answer" }));
    // test hook (agent runs only): publish a dead `lan` so only `ext` can work, as behind a NAT
    // MELEE_YOUGAME_TEST_DEAD_DIRECT=1 (agent runs): both published addresses dead, so only the room relay works
    let dead_direct = std::env::var("MELEE_YOUGAME_TEST_DEAD_DIRECT").is_ok_and(|v| v == "1") && agent;
    let dead_lan = dead_direct || std::env::var("MELEE_YOUGAME_TEST_DEAD_LAN").is_ok_and(|v| v == "1") && agent;
    let lan = if dead_lan { "127.0.0.1:9".to_string() } else { format!("{ip}:{port}") };
    let ext_pub = if dead_direct { "127.0.0.2:9".to_string() } else { ext.map(|a| a.to_string()).unwrap_or_default() };
    let token = yr::now_ms() ^ ((std::process::id() as u64) << 32) | 1;
    let me = yr::Candidate { compat: compat().into(), code: code.into(), lan, ext: ext_pub, token: format!("{token:x}") };
    let mut j = yr::join(&mut opener, &room, pass, &me, &mut h, 15_000)?;
    log(&format!("yougame: room {}: seat {}, opponent seat {}, host {}, revision {}", j.code, j.seat, j.opp_seat, j.room.is_host(), j.room.revision));
    let mut cands = Vec::new();
    if let Some(a) = j.opp_lan {
        cands.push((a, "lan"));
    }
    if let Some(a) = j.opp_ext.filter(|e| Some(*e) != j.opp_lan) {
        cands.push((a, "ext"));
    }
    let theirs = u64::from_str_radix(&j.opp_token, 16).unwrap_or(0);
    let mut peers = [melee_net::yougame_punch::Peer::new(j.opp_seat + 1, token, theirs, cands)];
    let mut say2 = |s: &str| log(s);
    let mut relay = None;
    if !melee_net::yougame_punch::punch(&udp, j.seat + 1, &mut peers, Duration::from_secs(8), &cancelled, &mut say2) {
        // Hero's own_udp_relay: every seat says so and waits for the others; only then the room relay
        log(&format!("yougame: connect failed (own UDP): my STUN {}", if ext.is_some() { "ok" } else { "none" }));
        if cancelled() || !relay_agreed(&mut j, &cancelled) {
            j.socket.send(r#"{"t":"leave"}"#);
            return Err(if cancelled() { "Cancelled".into() } else { "Could not reach the opponent".into() });
        }
        let r = melee_net::yougame_relay::Relay::new(j.seat + 1, &[j.opp_seat + 1], port).map_err(|e| format!("room relay: {e}"))?;
        log(&format!("yougame: own UDP failed: every seat agreed, this match uses the room relay (seat {})", j.seat + 1));
        peers[0].chosen = r.stand_in(j.opp_seat + 1);
        peers[0].via = "relay";
        relay = Some(r);
    }
    drop(udp); // the match binds the same port again: the NAT mapping the punch opened
    let p = peers[0].chosen.unwrap_or(j.peer);
    log(&format!("yougame: the opponent answered via {}", peers[0].via));
    let paired = Paired {
        hold: None,
        decider: j.seat == 0,
        local_port: j.seat,
        remote_port: j.opp_seat,
        peer: Addr::new(u32::from(*p.ip()), p.port()),
        fallback: None,
        bind_ip: if loopback { 0x7F00_0001 } else { 0 },
        opp_code: j.opp_code.clone(),
    };
    Ok(Found { paired, side: ym::Side::YouGame, room: Some((j, opener)), relay })
}

/// Hero's relay agreement: send `mu-relay-ok` and wait up to 5 s for the opponent's (its leave ends it).
fn relay_agreed(j: &mut yr::Joined, cancelled: &dyn Fn() -> bool) -> bool {
    use melee_net::yougame_relay as rl;
    j.socket.send(&rl::agree_msg(compat()));
    let until = yr::now_ms() + rl::AGREE_MS;
    while yr::now_ms() < until && !cancelled() {
        match j.socket.next(Duration::from_millis(100)) {
            yr::Next::Closed(_) => return false,
            yr::Next::Idle => {}
            yr::Next::Msg(t) => {
                let Some(m) = melee_net::slippi_mm::Json::parse(&t) else { continue };
                let leave = m.get("t").and_then(|v| v.str()) == Some("leave");
                match j.room.receive(&m, yr::now_ms()) {
                    yr::Event::Message { from, d } if rl::is_agree(&d, compat()) && from != j.room.me => {
                        log("yougame: the opponent agreed to the room relay");
                        return true;
                    }
                    yr::Event::Ended(_) => return false,
                    _ => {}
                }
                if leave && j.room.seated().count() < 2 {
                    return false;
                }
            }
        }
    }
    log("yougame: room relay not agreed (0 of 1 seats)");
    false
}

/// STUN servers: MELEE_YOUGAME_STUN (host:port list; in an agent run loopback ones only), else Hero's in a real run,
/// none in an agent run.
fn stun_servers(agent: bool) -> Vec<std::net::SocketAddr> {
    match std::env::var("MELEE_YOUGAME_STUN").ok().filter(|v| !v.is_empty()) {
        Some(v) => v.split(',').filter_map(|a| a.trim().parse::<std::net::SocketAddr>().ok()).filter(|a| !agent || a.ip().is_loopback()).collect(),
        None if agent => Vec::new(),
        None => melee_net::yougame_punch::resolve(&melee_net::yougame_punch::STUN_SERVERS),
    }
}

/// Pair for the online select by `route`: YouGame's queue alone, Slippi's (`slippi_np::pair` with `sub`), or the
/// blend. `cancel` is the select's cancel (polled); `status` tells the screen which pools search.
pub fn pair(route: ym::Route, mode: i32, sub: &[String], max_s: u64, agent: bool, cancel: &dyn Fn() -> bool, status: &dyn Fn(&str)) -> Result<Found, String> {
    let port: u16 = crate::slippi_np::arg_value(sub, "--port").and_then(|v| v.parse().ok()).unwrap_or(0);
    let code = crate::slippi_np::arg_value(sub, "--code").unwrap_or_default();
    let friends = crate::slippi_np::arg_value(sub, "--friends");
    let stop = Arc::new(AtomicBool::new(false));
    // the Slippi search's own stop: also set the moment YouGame's claim commits (its netplay port is the same one)
    let sstop = Arc::new(AtomicBool::new(false));
    let coord = Arc::new(Mutex::new(ym::Coordinator::new(yr::now_ms())));
    let (tx, rx) = mpsc::channel::<(ym::Side, Result<Found, String>)>();
    let blend = route == ym::Route::Blend;
    let flush = |c: &mut ym::Coordinator| c.take_log().iter().for_each(|l| log(l));
    if route == ym::Route::Slippi {
        coord.lock().unwrap().failed(ym::Side::YouGame, yr::now_ms());
    }
    // YouGame's side, on its own thread (the ticket alone can take 30 s)
    if matches!(route, ym::Route::YouGame | ym::Route::Blend) {
        status(if blend { ym::SEARCH_BOTH } else { ym::SEARCH_YOUGAME_ONLY });
        let (tx, stop, coord, code, sstop) = (tx.clone(), stop.clone(), coord.clone(), code.clone(), sstop.clone());
        std::thread::spawn(move || {
            let mut claim = || {
                let won = !blend || coord.lock().unwrap().matched(ym::Side::YouGame, yr::now_ms());
                if won {
                    sstop.store(true, Ordering::SeqCst);
                }
                won
            };
            let mut waiting = |w: i32| {
                if blend {
                    coord.lock().unwrap().searching(w, yr::now_ms());
                }
            };
            let r = yougame_side(&mut ym::StdioBridge, mode, friends.as_deref(), port, &code, agent, &stop, &mut claim, &mut waiting);
            let _ = tx.send((ym::Side::YouGame, r));
        });
    }
    let mut slippi_started = false;
    let start_slippi = |_: &Arc<AtomicBool>| {
        let (tx, sub, stop) = (tx.clone(), sub.to_vec(), sstop.clone());
        std::thread::spawn(move || {
            let r = crate::slippi_np::pair_cancellable(&sub, max_s, &stop).map_err(|(_, m)| m).map(|paired| Found { paired, side: ym::Side::Slippi, room: None, relay: None });
            let _ = tx.send((ym::Side::Slippi, r));
        });
    };
    if route == ym::Route::Slippi {
        coord.lock().unwrap().stop(); // the coordinator is not used: Slippi alone
        start_slippi(&stop);
        slippi_started = true;
    }
    let t0 = std::time::Instant::now();
    let mut pending = 1;
    let mut last_err = String::from("no opponent found");
    loop {
        if cancel() {
            { stop.store(true, Ordering::SeqCst); sstop.store(true, Ordering::SeqCst); }
            coord.lock().unwrap().stop();
            // wait for the searches to end (each leaves its queue and lets go of the netplay port: the matchmaking
            // loops ask `leave` every LEAVE_POLL), so a Start right after the cancel searches on a free port and is
            // the only search queued (Nov 29 review). Capped: a search stuck past it ends on its own later, and it
            // releases only its own port hold.
            let t = std::time::Instant::now();
            let mut left = pending;
            while left > 0 && t.elapsed() < CANCEL_WAIT {
                if rx.recv_timeout(Duration::from_millis(20)).is_ok() {
                    left -= 1;
                }
            }
            log(&format!("online search: cancelled ({} of {pending} searches ended in {} ms)", pending - left, t.elapsed().as_millis()));
            return Err("Cancelled".into());
        }
        if blend {
            let mut c = coord.lock().unwrap();
            c.tick(yr::now_ms());
            if c.take_start_slippi() && !slippi_started {
                slippi_started = true;
                pending += 1;
                start_slippi(&stop);
            }
            flush(&mut c);
        }
        match rx.recv_timeout(Duration::from_millis(20)) {
            Ok((side, Ok(found))) => {
                // YouGame's claim already committed it; a Slippi match commits here (or is late and dropped)
                let won = match (side, blend) {
                    (ym::Side::Slippi, true) => coord.lock().unwrap().matched(ym::Side::Slippi, yr::now_ms()),
                    _ => true,
                };
                flush(&mut coord.lock().unwrap());
                if won {
                    { stop.store(true, Ordering::SeqCst); sstop.store(true, Ordering::SeqCst); }
                    log(&format!("online search: matched on {}", side.name()));
                    return Ok(found);
                }
                pending -= 1;
            }
            // the netplay port is busy: no side can play on it (the blend's YouGame side binds the same port), so the
            // whole search fails with the reason on the panel (review, Dec 7)
            Ok((_, Err(e))) if crate::slippi_np::port_busy(&e) => {
                { stop.store(true, Ordering::SeqCst); sstop.store(true, Ordering::SeqCst); }
                coord.lock().unwrap().stop();
                log(&format!("online search: {e}"));
                return Err(e);
            }
            Ok((side, Err(e))) => {
                pending -= 1;
                if e != "Cancelled" {
                    log(&format!("online search: {} side ended: {e}", side.name()));
                    last_err = e;
                }
                if blend {
                    let mut c = coord.lock().unwrap();
                    c.failed(side, yr::now_ms());
                    if c.take_start_slippi() && !slippi_started {
                        slippi_started = true;
                        pending += 1;
                        start_slippi(&stop);
                    }
                    flush(&mut c);
                }
                if pending <= 0 {
                    return Err(last_err);
                }
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(_) => return Err(last_err),
        }
        if t0.elapsed().as_secs() > max_s {
            { stop.store(true, Ordering::SeqCst); sstop.store(true, Ordering::SeqCst); }
            return Err("timed out".into());
        }
    }
}

#[cfg(test)]
mod url_tests {
    use super::{rooms_url, staging_host, target};

    #[test]
    fn app_urls_become_websocket_urls() {
        assert_eq!(rooms_url("https://rooms.example.test").unwrap(), "wss://rooms.example.test");
        assert_eq!(rooms_url("http://127.0.0.1:8123/x").unwrap(), "ws://127.0.0.1:8123/x");
        assert_eq!(rooms_url("HTTPS://Rooms.Example.test/a").unwrap(), "wss://Rooms.Example.test/a");
        assert_eq!(rooms_url("wss://r.example.test").unwrap(), "wss://r.example.test");
        assert_eq!(rooms_url("ws://127.0.0.1:1").unwrap(), "ws://127.0.0.1:1");
        assert_eq!(rooms_url("rooms.example.test").unwrap(), "wss://rooms.example.test");
    }

    #[test]
    fn bad_urls_are_refused_without_echoing_them() {
        let e = rooms_url("ftp://h/?ticket=SECRET").unwrap_err();
        assert!(e.contains("ftp") && !e.contains("SECRET"));
        assert!(rooms_url("").is_err());
        assert!(rooms_url("/relative").is_err());
    }

    #[test]
    fn agent_runs_still_reach_only_loopback() {
        let l = rooms_url("http://127.0.0.1:9000").unwrap();
        assert!(target(&l, true).is_ok());
        assert!(target(&rooms_url("https://rooms.example.test").unwrap(), true).is_err());
        assert!(target(&rooms_url("https://rooms.example.test").unwrap(), false).is_ok());
        assert!(target(&rooms_url("http://rooms.example.test").unwrap(), false).is_err());
        assert!(target(&rooms_url("ws://10.0.0.2:9000").unwrap(), false).is_err());
    }

    #[test]
    fn the_staging_opt_in_names_one_host_over_tls() {
        assert!(staging_host("wss://rooms-staging.yougame.co"));
        assert!(staging_host("wss://Rooms-Staging.YouGame.co:443/r"));
        assert!(!staging_host("ws://rooms-staging.yougame.co"));
        assert!(!staging_host("wss://rooms.yougame.co"));
        assert!(!staging_host("wss://rooms-staging.yougame.co.evil.test"));
        assert!(!staging_host("wss://evil.test/rooms-staging.yougame.co"));
    }
}
