//! A ladder game's upload (moved from the game's `ladder_client.rs`; site `ladder/upload.rs`): the queued game
//! ([`Job`]) and its on-disk spool, the retry schedule, what an answer means for the job, and the signed request
//! (`POST /ladder/api/games` with the install key's Ed25519 signature over the file's SHA-256, the set, the game number,
//! the time, a nonce, the opponent and how the game ended). Pure, but for the spool's files and [`crate::api::upload`].
use crate::auth::{self, InstallKey};
use std::time::{Duration, Instant};

/// A finished ladder game waiting for its upload.
pub struct Job {
    pub set_id: i64,
    pub slp: Vec<u8>,
    pub opp_uid: String,
    pub opp_code: String,
    /// `game`, `left` (the opponent disconnected) or `desync`
    pub end: &'static str,
    /// The game's number in its set, fixed when it was queued (signed as is).
    pub game_no: i64,
    /// Failed tries so far (none is ever the last: [`retry_after`]).
    pub tries: u32,
    /// Not tried again before this (None: due now; a job loaded from the spool at boot is due at once).
    pub next_at: Option<Instant>,
}

/// The spool: every queued game is kept on disk until the site took it or refused it for good, so a quit, a crash or
/// an offline spell does not lose it. One file per game (`job-<set>-<game>.slp`: a text header, a blank line, the
/// .slp bytes) in `ladder-spool` beside the account file, and `counts.txt` with the games queued per set.
pub mod spool {
    use super::Job;
    use std::path::{Path, PathBuf};

    const MAGIC: &str = "MLSPOOL1";
    /// Sets whose game counts are kept.
    const KEEP_SETS: usize = 16;

    /// `ladder-spool` beside the account file ([`crate::auth::account_path`]).
    pub fn dir() -> Option<PathBuf> {
        Some(dir_beside(&crate::auth::account_path()?))
    }

    /// `ladder-spool` beside the account file `account`.
    pub fn dir_beside(account: &Path) -> PathBuf {
        account.with_file_name("ladder-spool")
    }

    fn file(dir: &Path, set_id: i64, game_no: i64) -> PathBuf {
        dir.join(format!("job-{set_id}-{game_no}.slp"))
    }

    fn field(s: &str) -> String {
        s.chars().filter(|c| !c.is_control()).collect()
    }

    pub fn write(dir: &Path, j: &Job) -> Result<(), String> {
        std::fs::create_dir_all(dir).map_err(|e| e.kind().to_string())?;
        let mut b = format!("{MAGIC}\n{}\n{}\n{}\n{}\n{}\n\n", j.set_id, j.game_no, j.end, field(&j.opp_uid), field(&j.opp_code)).into_bytes();
        b.extend_from_slice(&j.slp);
        let p = file(dir, j.set_id, j.game_no);
        let tmp = p.with_extension("tmp");
        std::fs::write(&tmp, &b).map_err(|e| e.kind().to_string())?;
        std::fs::rename(&tmp, &p).map_err(|e| e.kind().to_string())
    }

    pub fn remove(dir: &Path, set_id: i64, game_no: i64) {
        let _ = std::fs::remove_file(file(dir, set_id, game_no));
    }

    /// Not used by sign-out any more (the spool survives it); kept for an explicit clean-up.
    pub fn remove_all(dir: &Path) {
        let _ = std::fs::remove_dir_all(dir);
    }

    fn parse(b: &[u8]) -> Option<Job> {
        let mut at = 0;
        let mut line = || {
            let n = b[at..].iter().position(|&c| c == b'\n')?;
            let l = std::str::from_utf8(&b[at..at + n]).ok()?;
            at += n + 1;
            Some(l)
        };
        if line()? != MAGIC {
            return None;
        }
        let set_id = line()?.parse().ok()?;
        let game_no = line()?.parse().ok()?;
        let end = match line()? {
            "game" => "game",
            "left" => "left",
            "desync" => "desync",
            _ => return None,
        };
        let opp_uid = line()?.to_string();
        let opp_code = line()?.to_string();
        if !line()?.is_empty() {
            return None;
        }
        Some(Job { set_id, slp: b[at..].to_vec(), opp_uid, opp_code, end, game_no, tries: 0, next_at: None })
    }

    /// Every readable job, oldest set and game first. Damaged files are deleted.
    pub fn load(dir: &Path) -> Vec<Job> {
        let mut v = Vec::new();
        let Ok(rd) = std::fs::read_dir(dir) else { return v };
        for e in rd.flatten() {
            let p = e.path();
            if p.extension().and_then(|x| x.to_str()) != Some("slp") {
                continue;
            }
            match std::fs::read(&p).ok().and_then(|b| parse(&b)) {
                Some(j) => v.push(j),
                None => {
                    let _ = std::fs::remove_file(&p);
                }
            }
        }
        v.sort_by_key(|j| (j.set_id, j.game_no));
        v
    }

    pub fn load_counts(dir: &Path) -> Vec<(i64, i64)> {
        let t = std::fs::read_to_string(dir.join("counts.txt")).unwrap_or_default();
        t.lines().filter_map(|l| l.split_once(' ')).filter_map(|(a, b)| Some((a.parse().ok()?, b.parse().ok()?))).collect()
    }

    /// The next game number of `set_id`, counted and kept.
    pub fn next_no(dir: &Path, counts: &mut Vec<(i64, i64)>, set_id: i64) -> i64 {
        let n = match counts.iter_mut().find(|c| c.0 == set_id) {
            Some(c) => {
                c.1 += 1;
                c.1
            }
            None => {
                counts.push((set_id, 1));
                1
            }
        };
        if counts.len() > KEEP_SETS {
            counts.remove(0);
        }
        let t: String = counts.iter().map(|(a, b)| format!("{a} {b}\n")).collect();
        let _ = std::fs::create_dir_all(dir);
        let _ = std::fs::write(dir.join("counts.txt"), t);
        n
    }
}

/// The wait before try `tries + 1` of a failed upload (pure, tested): 10 s, 30 s, 60 s, then every 2 minutes, never
/// given up on (Dec 8: a job kept after a timeout was never tried again until a restart).
pub fn retry_after(tries: u32) -> Duration {
    Duration::from_secs(match tries {
        0 | 1 => 10,
        2 => 30,
        3 => 60,
        _ => 120,
    })
}

/// A failed try: the job comes due again after [`retry_after`].
pub fn retry_later(j: &mut Job, now: Instant) {
    j.tries += 1;
    j.next_at = Some(now + retry_after(j.tries));
}

pub fn job_due(j: &Job, now: Instant) -> bool {
    j.next_at.is_none_or(|t| t <= now)
}

/// How long until the next queued job is due (None: nothing queued).
pub fn next_due_in(jobs: &[Job], now: Instant) -> Option<Duration> {
    jobs.iter().map(|j| j.next_at.map_or(Duration::ZERO, |t| t.saturating_duration_since(now))).min()
}

/// What an upload's answer means for its job (pure, tested).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UpOutcome {
    /// Taken (2xx): the job is done.
    Done,
    /// Refused for good (a 4xx with its reason): the job is dropped, the body logged.
    Refused,
    /// The site does not know this install's key: a new key, then again.
    NewKey,
    /// Not an answer about the game (5xx, a timeout, a rate limit, a sign-in to refresh): kept, tried again.
    Retry,
}

pub fn upload_outcome(status: u16, code: Option<&str>) -> UpOutcome {
    match (status, code) {
        (200..=299, _) => UpOutcome::Done,
        (_, Some("unknown_key" | "revoked_key")) => UpOutcome::NewKey,
        // a 401 with no code is the bearer token (refreshed next time); 408/425/429 are the server's "later"
        (401, None) | (408 | 425 | 429, _) => UpOutcome::Retry,
        (400..=499, _) => UpOutcome::Refused,
        _ => UpOutcome::Retry,
    }
}

/// An answer's body for the log: one line, control characters dropped, at most 300 characters.
pub fn body_for_log(b: &[u8]) -> String {
    let t: String = String::from_utf8_lossy(b).chars().filter(|c| !c.is_control()).take(300).collect();
    if t.is_empty() {
        "(empty)".into()
    } else {
        t
    }
}

/// Uploads wait only for a fight itself (no network reads then); between the games of a set they go.
pub fn upload_due(in_match: bool, pending: bool) -> bool {
    !in_match && pending
}

/// A match flag change: does it start an upload (the fight just ended)?
pub fn match_ended(was: bool, now: bool) -> bool {
    was && !now
}

/// The upload's path.
pub const GAMES_PATH: &str = "/ladder/api/games";

/// The body of the install key's registration (`POST /ladder/api/keys`): its public half and a label (the game's is
/// `melee-rs`).
pub fn key_body(public_hex: &str, label: &str) -> String {
    format!("{{\"public_key\":\"{public_hex}\",\"label\":{}}}", crate::json::quote(label))
}

/// The SHA-256 of `b` in lower-case hex (what the upload signs).
pub fn sha256_hex(b: &[u8]) -> String {
    auth::hex(ring::digest::digest(&ring::digest::SHA256, b).as_ref())
}

/// The signed upload's request headers (besides the bearer token and the content type, which [`crate::api::upload`]
/// adds), in the order sent: the registered key's id, the set, the game number, `time` (unix seconds), `nonce`
/// ([`auth::nonce`]), the opponent, how the game ended, and the signature over [`auth::upload_message`] with `sha`, the
/// file's [`sha256_hex`] (taken before the time, as the game always did).
#[allow(clippy::too_many_arguments)]
pub fn signed_headers(key: &InstallKey, key_id: i64, sha: &str, set_id: i64, game_no: i64, time: i64, nonce: String, opp_uid: String, opp_code: String, end: &str) -> Vec<(&'static str, String)> {
    let msg = auth::upload_message(sha, set_id, game_no, time, &nonce, &opp_uid, &opp_code, end);
    vec![
        ("X-Ladder-Key", key_id.to_string()),
        ("X-Ladder-Set", set_id.to_string()),
        ("X-Ladder-Game", game_no.to_string()),
        ("X-Ladder-Time", time.to_string()),
        ("X-Ladder-Nonce", nonce),
        ("X-Ladder-Opponent-Uid", opp_uid),
        ("X-Ladder-Opponent-Code", opp_code),
        ("X-Ladder-End", end.to_string()),
        ("X-Ladder-Signature", key.sign_hex(msg.as_bytes())),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmpdir(n: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("melee-spool-test-{n}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    fn job(set_id: i64, game_no: i64, end: &'static str) -> Job {
        Job { set_id, slp: vec![0, 10, 255, b'\n', 7], opp_uid: "uid1".into(), opp_code: "ZEST#2".into(), end, game_no, tries: 0, next_at: None }
    }

    #[test]
    fn spool_write_reload_delete() {
        let d = tmpdir("a");
        spool::write(&d, &job(7, 1, "game")).unwrap();
        spool::write(&d, &job(7, 2, "left")).unwrap();
        let v = spool::load(&d);
        assert_eq!(v.len(), 2);
        assert_eq!((v[0].set_id, v[0].game_no, v[0].end, v[0].opp_code.as_str(), v[0].opp_uid.as_str()), (7, 1, "game", "ZEST#2", "uid1"));
        assert_eq!(v[0].slp, vec![0, 10, 255, b'\n', 7]);
        assert_eq!((v[1].game_no, v[1].end), (2, "left"));
        // a success or a permanent refusal deletes the file (spool::remove, via job_gone)
        spool::remove(&d, 7, 1);
        let v = spool::load(&d);
        assert_eq!(v.len(), 1);
        assert_eq!(v[0].game_no, 2);
        // a damaged file is dropped
        std::fs::write(d.join("job-9-1.slp"), b"junk").unwrap();
        assert_eq!(spool::load(&d).len(), 1);
        assert!(!d.join("job-9-1.slp").exists());
        spool::remove(&d, 7, 2);
        assert!(spool::load(&d).is_empty());
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Dec 8: after one upload timed out, `job-<set>-<game>.slp` sat for 30+ minutes ("not uploaded yet (kept)") and
    /// was never tried again. A failed upload comes due again after 10 s, 30 s, 60 s, then every 2 minutes.
    #[test]
    fn spool_retry_backoff() {
        assert_eq!(retry_after(1), Duration::from_secs(10));
        assert_eq!(retry_after(2), Duration::from_secs(30));
        assert_eq!(retry_after(3), Duration::from_secs(60));
        assert_eq!(retry_after(4), Duration::from_secs(120));
        assert_eq!(retry_after(40), Duration::from_secs(120));
        let t0 = Instant::now();
        let mut j = job(7, 1, "left");
        assert!(job_due(&j, t0), "a new job (or one loaded from the spool at boot) is due at once");
        for (n, secs) in [(1, 10), (2, 30), (3, 60), (4, 120), (5, 120), (6, 120)] {
            retry_later(&mut j, t0);
            assert_eq!(j.tries, n);
            assert!(!job_due(&j, t0 + Duration::from_secs(secs - 1)));
            assert!(job_due(&j, t0 + Duration::from_secs(secs)), "try {n} comes due again: never given up on");
        }
        // the worker wakes for the next due job, not only on its poll (the soonest one; a new job is due at once)
        let mut far = job(7, 2, "game");
        retry_later(&mut far, t0);
        assert_eq!(next_due_in(&[j, far], t0), Some(Duration::from_secs(10)));
        assert_eq!(next_due_in(&[job(9, 1, "game")], t0), Some(Duration::ZERO));
        let mut a = job(8, 1, "game");
        retry_later(&mut a, t0);
        assert_eq!(next_due_in(&[a], t0 + Duration::from_secs(4)), Some(Duration::from_secs(6)));
        assert_eq!(next_due_in(&[], t0), None);
    }

    /// A job leaves the spool only on a definitive answer: a 2xx, or a 4xx refusal (logged with its body). A 5xx, a
    /// timeout, a rate limit or a sign-in to refresh keep it for the next try.
    #[test]
    fn upload_outcomes() {
        assert_eq!(upload_outcome(200, None), UpOutcome::Done);
        assert_eq!(upload_outcome(201, None), UpOutcome::Done);
        assert_eq!(upload_outcome(400, Some("bad_replay")), UpOutcome::Refused);
        assert_eq!(upload_outcome(413, None), UpOutcome::Refused);
        assert_eq!(upload_outcome(409, Some("not_in_set")), UpOutcome::Refused);
        assert_eq!(upload_outcome(401, Some("bad_signature")), UpOutcome::Refused);
        assert_eq!(upload_outcome(401, None), UpOutcome::Retry);
        assert_eq!(upload_outcome(401, Some("unknown_key")), UpOutcome::NewKey);
        assert_eq!(upload_outcome(403, Some("revoked_key")), UpOutcome::NewKey);
        assert_eq!(upload_outcome(408, None), UpOutcome::Retry);
        assert_eq!(upload_outcome(429, None), UpOutcome::Retry);
        for s in [500, 502, 503, 504, 301, 100] {
            assert_eq!(upload_outcome(s, None), UpOutcome::Retry, "{s}");
        }
        // a refusal's body as the log shows it: one line, capped
        assert_eq!(body_for_log(b"{\"code\":\"bad_replay\",\n\"error\":\"x\"}"), "{\"code\":\"bad_replay\",\"error\":\"x\"}");
        assert_eq!(body_for_log(&[b'a'; 1000]).chars().count(), 300);
        assert_eq!(body_for_log(b""), "(empty)");
    }

    #[test]
    fn spool_game_numbers_survive_restart() {
        let d = tmpdir("b");
        let mut c = Vec::new();
        assert_eq!(spool::next_no(&d, &mut c, 5), 1);
        assert_eq!(spool::next_no(&d, &mut c, 5), 2);
        assert_eq!(spool::next_no(&d, &mut c, 6), 1);
        let mut again = spool::load_counts(&d);
        assert_eq!(spool::next_no(&d, &mut again, 5), 3);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn uploads_hold_only_for_a_fight() {
        assert!(!upload_due(true, true));
        assert!(upload_due(false, true));
        assert!(!upload_due(false, false));
        assert!(match_ended(true, false));
        assert!(!match_ended(false, true) && !match_ended(false, false) && !match_ended(true, true));
    }

    /// The signed upload's headers: their order and values, and a signature the key's public half verifies over the
    /// site's message (the file's SHA-256, the set, the game, the time, the nonce, the opponent, the end).
    #[test]
    fn signed_upload_headers() {
        let k = InstallKey::generate().unwrap();
        let slp = b"abc".to_vec();
        let h = signed_headers(&k, 42, &sha256_hex(&slp), 7, 2, 1000, "n0nce".into(), "uid1".into(), "ZEST#2".into(), "left");
        let names: Vec<&str> = h.iter().map(|(n, _)| *n).collect();
        assert_eq!(names, ["X-Ladder-Key", "X-Ladder-Set", "X-Ladder-Game", "X-Ladder-Time", "X-Ladder-Nonce", "X-Ladder-Opponent-Uid", "X-Ladder-Opponent-Code", "X-Ladder-End", "X-Ladder-Signature"]);
        assert_eq!(h[..8].iter().map(|(_, v)| v.as_str()).collect::<Vec<_>>(), ["42", "7", "2", "1000", "n0nce", "uid1", "ZEST#2", "left"]);
        let sha = sha256_hex(&slp);
        assert_eq!(sha, "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
        let msg = auth::upload_message(&sha, 7, 2, 1000, "n0nce", "uid1", "ZEST#2", "left");
        let unhex = |s: &str| (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap()).collect::<Vec<u8>>();
        let (pk, sig) = (unhex(&k.public_hex()), unhex(&h[8].1));
        ring::signature::UnparsedPublicKey::new(&ring::signature::ED25519, pk).verify(msg.as_bytes(), &sig).unwrap();
        assert_eq!(key_body("ab12", "melee-rs"), r#"{"public_key":"ab12","label":"melee-rs"}"#);
    }
}
