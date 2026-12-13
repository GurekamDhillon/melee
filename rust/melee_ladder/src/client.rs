//! A small blocking ladder client for a worker thread (a plugin's; the game's own ladder thread, `melee`'s
//! `ladder_client.rs`, keeps its own state machine on the same pieces). One [`Client`] holds the site, the native app
//! and the signed-in account; every method does its network work on the caller's thread and returns.
//!
//! It follows the game's thread: the token is refreshed [`auth::REFRESH_MARGIN`] before it expires and saved; a
//! refresh the provider refuses for good (`invalid_grant`) deletes the stored sign-in; a failed refresh keeps using an
//! unexpired token; a 401 refreshes once and asks again. Nothing here logs a token, a code or an answer body.
use crate::api::{self, Base, Uploaded};
use crate::auth::{self, Account, InstallKey, Oidc, TokenErr};
use crate::json::Json;
use crate::queue::{parse_queue, Queue};
use crate::upload::{self, Job};
use std::path::{Path, PathBuf};

/// Why a call did not give what was asked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// Not signed in (or the sign-in was revoked: sign in again).
    SignedOut,
    /// No answer: the network, TLS, a timeout (the reason, never a token).
    Offline(String),
    /// The site answered with this status and its refusal `code` (`{"error", "code"}`), if any.
    Status(u16, Option<String>),
    /// A 2xx the client does not understand.
    BadAnswer,
}

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Refusal::SignedOut => f.write_str("signed out"),
            Refusal::Offline(e) => f.write_str(e),
            Refusal::Status(s, c) => write!(f, "HTTP {s} {}", c.as_deref().unwrap_or("-")),
            Refusal::BadAnswer => f.write_str("the answer is not understood"),
        }
    }
}

/// `GET /ladder/api/me`: who the site says this sign-in is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Me {
    pub account_id: i64,
    /// Shown text: control characters dropped, at most 24 characters.
    pub name: String,
    /// The linked Slippi connect code, if any.
    pub code: Option<String>,
    pub queue: Queue,
}

/// A refusal's `code` from an answer.
pub fn refusal_code(j: Option<&Json>) -> Option<String> {
    j.and_then(|j| j.get("code")).and_then(Json::str).map(str::to_string)
}

fn status(r: Result<(u16, Option<Json>), String>) -> Result<(u16, Option<Json>), Refusal> {
    r.map_err(|e| if e == "signed out" { Refusal::SignedOut } else { Refusal::Offline(e) })
}

fn want(r: Result<(u16, Option<Json>), String>, ok: u16) -> Result<Option<Json>, Refusal> {
    match status(r)? {
        (s, j) if s == ok => Ok(j),
        (s, j) => Err(Refusal::Status(s, refusal_code(j.as_ref()))),
    }
}

pub struct Client {
    pub base: Base,
    /// The native app to sign in with and refresh against (`None`: no sign-in configured; a stored account's token is
    /// still used until it expires).
    pub oidc: Option<Oidc>,
    /// The account file; the install key is kept beside it ([`auth::key_path_beside`]).
    account_file: PathBuf,
    acc: Option<Account>,
}

impl Client {
    /// A client for `base`, signed in when `account_file` holds an account.
    pub fn new(base: Base, oidc: Option<Oidc>, account_file: PathBuf) -> Client {
        let acc = auth::load_at(&account_file);
        Client { base, oidc, account_file, acc }
    }

    /// The game's own setup: [`api::base`], [`Oidc::configured_with`] (no settings file) and [`auth::account_path`].
    /// `None` without a per-user config dir.
    pub fn from_env() -> Option<Client> {
        Some(Client::new(api::base(), Oidc::configured_with(&|_| None).ok(), auth::account_path()?))
    }

    pub fn account_file(&self) -> &Path {
        &self.account_file
    }

    /// `ladder-key.json` beside the account file.
    pub fn key_file(&self) -> PathBuf {
        auth::key_path_beside(&self.account_file)
    }

    pub fn signed_in(&self) -> bool {
        self.acc.is_some()
    }

    pub fn account(&self) -> Option<&Account> {
        self.acc.as_ref()
    }

    /// Hold `acc` and save it (atomically, 0600 on Unix).
    pub fn set_account(&mut self, acc: Account) -> Result<(), String> {
        let r = auth::save_at(&self.account_file, &acc);
        self.acc = Some(acc);
        r
    }

    /// The browser sign-in: [`auth::begin`], `open(url)` (the system browser: [`auth::open_browser`], or the host's
    /// own), the loopback redirect within [`auth::SIGN_IN_WITHIN`] (`cancelled()` ends it early), the code traded for
    /// tokens, the account saved. The error is the sign-in's words (no secret in it).
    pub fn sign_in(&mut self, open: &dyn Fn(&str) -> Result<(), String>, cancelled: &dyn Fn() -> bool) -> Result<(), String> {
        let oidc = self.oidc.clone().ok_or("no ladder issuer configured")?;
        let p = auth::begin(&oidc)?;
        open(&p.url)?;
        let code = p.wait(auth::SIGN_IN_WITHIN, cancelled)?;
        let acc = p.finish(&oidc, &code)?;
        self.set_account(acc)
    }

    /// Sign out: the install key is revoked on the site (when it was registered and the token still works) and both
    /// files are deleted.
    pub fn sign_out(&mut self) {
        if let Some(id) = auth::load_key_at(&self.key_file()).and_then(|k| k.id) {
            let _ = self.call("DELETE", &format!("/ladder/api/keys/{id}"), None);
        }
        let _ = std::fs::remove_file(self.key_file());
        let _ = std::fs::remove_file(&self.account_file);
        self.acc = None;
    }

    /// The bearer token, refreshed (and saved) when due. `Revoked`: the stored sign-in is gone (deleted here).
    pub fn token(&mut self) -> Result<String, TokenErr> {
        let acc = self.acc.clone().ok_or(TokenErr::Revoked)?;
        if acc.needs_refresh(auth::now_unix()) {
            let Some(oidc) = self.oidc.clone() else {
                return acc.bearer().filter(|_| acc.expires_at > auth::now_unix()).map(str::to_string).ok_or(TokenErr::Failed("no ladder issuer configured".into()));
            };
            match auth::refresh(&oidc, &acc) {
                Ok(n) => {
                    let _ = auth::save_at(&self.account_file, &n);
                    self.acc = Some(n);
                }
                Err(TokenErr::Revoked) => {
                    let _ = std::fs::remove_file(&self.account_file);
                    self.acc = None;
                    return Err(TokenErr::Revoked);
                }
                // an unexpired token may still work
                Err(TokenErr::Failed(e)) if acc.expires_at <= auth::now_unix() => return Err(TokenErr::Failed(e)),
                Err(TokenErr::Failed(_)) => {}
            }
        }
        self.acc.as_ref().and_then(Account::bearer).map(str::to_string).ok_or(TokenErr::Revoked)
    }

    fn bearer(&mut self) -> Result<String, String> {
        self.token().map_err(|e| match e {
            TokenErr::Revoked => "signed out".to_string(),
            TokenErr::Failed(e) => e,
        })
    }

    /// One API call with the token (a JSON `body`, or none); a 401 refreshes once and asks again.
    pub fn call(&mut self, method: &str, path: &str, body: Option<&str>) -> Result<(u16, Option<Json>), String> {
        self.call_h(method, path, body, &[])
    }

    /// [`Self::call`] with extra request headers (a procedure's `X-Procedure-Steps`).
    pub fn call_h(&mut self, method: &str, path: &str, body: Option<&str>, headers: &[(&str, String)]) -> Result<(u16, Option<Json>), String> {
        let b = body.unwrap_or("");
        let ctype = if b.is_empty() { "" } else { "application/json" };
        let t = self.bearer()?;
        let r = api::call_raw(&self.base, method, path, &t, ctype, headers, b.as_bytes())?;
        if r.0 != 401 {
            return Ok(r);
        }
        if let Some(a) = self.acc.as_mut() {
            a.expires_at = 0;
        }
        let t = self.bearer()?;
        api::call_raw(&self.base, method, path, &t, ctype, headers, b.as_bytes())
    }

    /// `GET /ladder/api/me`.
    pub fn me(&mut self) -> Result<Me, Refusal> {
        let j = want(self.call("GET", "/ladder/api/me", None), 200)?.ok_or(Refusal::BadAnswer)?;
        let account_id = j.get("account_id").and_then(Json::num).ok_or(Refusal::BadAnswer)? as i64;
        Ok(Me {
            account_id,
            name: j.get("name").and_then(Json::str).map(|s| api::clean(s, 24)).unwrap_or_default(),
            code: j.get("code").and_then(Json::str).map(str::to_string),
            queue: j.get("queue").and_then(parse_queue).unwrap_or(Queue::Idle),
        })
    }

    /// `POST /ladder/api/link`: link this Slippi connect code to the account (204).
    pub fn link_code(&mut self, code: &str) -> Result<(), Refusal> {
        let body = format!("{{\"code\":{}}}", crate::json::quote(code));
        want(self.call("POST", "/ladder/api/link", Some(&body)), 204).map(drop)
    }

    /// `POST /ladder/api/me/save-replays`: the account's "Save my replays" (204).
    pub fn set_save_replays(&mut self, on: bool) -> Result<(), Refusal> {
        want(self.call("POST", api::save_replays_path(), Some(&api::save_replays_body(on))), 204).map(drop)
    }

    /// `POST /ladder/api/queue`: join the queue (204).
    pub fn join(&mut self) -> Result<(), Refusal> {
        want(self.call("POST", "/ladder/api/queue", None), 204).map(drop)
    }

    /// `DELETE /ladder/api/queue`: leave it (204).
    pub fn leave(&mut self) -> Result<(), Refusal> {
        want(self.call("DELETE", "/ladder/api/queue", None), 204).map(drop)
    }

    /// `GET /ladder/api/queue` (`busy`: `?busy=1`, the player is in another online game, so a pairing waits).
    pub fn queue(&mut self, busy: bool) -> Result<Queue, Refusal> {
        let path = if busy { "/ladder/api/queue?busy=1" } else { "/ladder/api/queue" };
        let j = want(self.call("GET", path, None), 200)?.ok_or(Refusal::BadAnswer)?;
        parse_queue(&j).ok_or(Refusal::BadAnswer)
    }

    /// This install's key, made on first use and registered with the account (`POST /ladder/api/keys` with `label`,
    /// 200 with its `id`), kept beside the account file.
    pub fn install_key(&mut self, label: &str) -> Result<InstallKey, Refusal> {
        let file = self.key_file();
        let mut k = match auth::load_key_at(&file) {
            Some(k) => k,
            None => InstallKey::generate().map_err(Refusal::Offline)?,
        };
        if k.id.is_none() {
            let body = upload::key_body(&k.public_hex(), label);
            let j = want(self.call("POST", "/ladder/api/keys", Some(&body)), 200)?;
            k.id = j.as_ref().and_then(|j| j.get("id")).and_then(Json::num).map(|n| n as i64);
            if k.id.is_none() {
                return Err(Refusal::BadAnswer);
            }
            let _ = auth::save_key_at(&file, &k);
        }
        Ok(k)
    }

    /// Forget the install key here (the site no longer knows it: `unknown_key` / `revoked_key`); the next
    /// [`Self::install_key`] makes a new one.
    pub fn forget_key(&self) {
        let _ = std::fs::remove_file(self.key_file());
    }

    /// The signed upload of a finished game (`POST /ladder/api/games` under [`api::UPLOAD`]; `stop()` is asked between
    /// writes). The answer's status says what happens to the job: [`upload::upload_outcome`].
    pub fn upload_game(&mut self, key: &InstallKey, job: &Job, stop: &dyn Fn() -> bool) -> Result<Uploaded, String> {
        let key_id = key.id.ok_or("the install key is not registered")?;
        let sha = upload::sha256_hex(&job.slp);
        let time = auth::now_unix();
        let nonce = auth::nonce().map_err(|e| format!("nonce: {e:?}"))?;
        let headers = upload::signed_headers(key, key_id, &sha, job.set_id, job.game_no, time, nonce, job.opp_uid.clone(), job.opp_code.clone(), job.end);
        let bearer = self.bearer()?;
        api::upload(&self.base, upload::GAMES_PATH, &bearer, "application/octet-stream", &headers, &job.slp, &api::UPLOAD, stop)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::sync::{Arc, Mutex};

    /// A loopback site: answers `n` requests from `answers` (by method and path), records each request's head and body.
    fn site(answers: Vec<(&'static str, String)>) -> (u16, Arc<Mutex<Vec<(String, Vec<u8>)>>>) {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        let seen = Arc::new(Mutex::new(Vec::new()));
        let s2 = seen.clone();
        std::thread::spawn(move || {
            for (want, resp) in answers {
                let (mut s, _) = l.accept().unwrap();
                let mut req = Vec::new();
                let mut b = [0u8; 4096];
                let head_end = loop {
                    let n = s.read(&mut b).unwrap();
                    req.extend_from_slice(&b[..n]);
                    if let Some(i) = req.windows(4).position(|w| w == b"\r\n\r\n") {
                        break i + 4;
                    }
                };
                let head = String::from_utf8_lossy(&req[..head_end]).to_string();
                let len: usize = head.lines().find_map(|l| l.strip_prefix("Content-Length: ")).unwrap().trim().parse().unwrap();
                while req.len() < head_end + len {
                    let n = s.read(&mut b).unwrap();
                    req.extend_from_slice(&b[..n]);
                }
                assert!(head.starts_with(want), "{want}: {head}");
                s2.lock().unwrap().push((head, req[head_end..].to_vec()));
                let _ = s.write_all(resp.as_bytes());
            }
        });
        (port, seen)
    }

    fn ans(status: &str, body: &str) -> String {
        format!("HTTP/1.0 {status}\r\nContent-Length: {}\r\n\r\n{body}", body.len())
    }

    fn signed_in(port: u16, n: &str) -> Client {
        let dir = std::env::temp_dir().join(format!("melee-ladder-client-{n}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut c = Client::new(Base::loopback(port), None, dir.join("ladder-account.json"));
        assert!(!c.signed_in());
        let acc = Account { refresh_token: String::new(), access_token: "aaaa.bbbbbbbbbbbbbbbb.cccc".into(), id_token: String::new(), expires_at: auth::now_unix() + 3600 };
        c.set_account(acc).unwrap();
        assert!(Client::new(Base::loopback(port), None, c.account_file().to_path_buf()).signed_in(), "the account is kept");
        c
    }

    #[test]
    fn save_replays_is_sent_to_the_account() {
        let (port, seen) = site(vec![
            ("POST /ladder/api/me/save-replays ", ans("204 No Content", "")),
            ("POST /ladder/api/me/save-replays ", ans("400 Bad Request", r#"{"error":"x","code":"bad_settings"}"#)),
        ]);
        let mut c = signed_in(port, "save");
        c.set_save_replays(false).unwrap();
        assert_eq!(c.set_save_replays(true), Err(Refusal::Status(400, Some("bad_settings".into()))));
        let seen = seen.lock().unwrap();
        assert_eq!(seen[0].1, br#"{"save_replays":false}"#);
        assert!(seen[0].0.contains("\r\nAuthorization: Bearer "), "{}", seen[0].0);
    }

    #[test]
    fn queue_calls_and_the_signed_upload() {
        let (port, seen) = site(vec![
            ("GET /ladder/api/me ", ans("200 OK", r#"{"account_id":5,"name":"Maple","code":null,"queue":{"state":"idle"}}"#)),
            ("POST /ladder/api/queue ", ans("204 No Content", "")),
            ("GET /ladder/api/queue?busy=1 ", ans("200 OK", r#"{"state":"queued","joined_at":100}"#)),
            ("DELETE /ladder/api/queue ", ans("409 Conflict", r#"{"error":"x","code":"in_set"}"#)),
            ("POST /ladder/api/keys ", ans("200 OK", r#"{"id":77}"#)),
            ("POST /ladder/api/games ", ans("200 OK", r#"{"state":"pending"}"#)),
        ]);
        let mut c = signed_in(port, "a");
        assert_eq!(c.me().unwrap(), Me { account_id: 5, name: "Maple".into(), code: None, queue: Queue::Idle });
        c.join().unwrap();
        assert_eq!(c.queue(true).unwrap(), Queue::Queued { joined_at: 100 });
        assert_eq!(c.leave(), Err(Refusal::Status(409, Some("in_set".into()))));
        let k = c.install_key("Melee Unlocked").unwrap();
        assert_eq!(k.id, Some(77));
        assert_eq!(auth::load_key_at(&c.key_file()).unwrap().id, Some(77), "kept beside the account");
        let job = Job { set_id: 7, slp: b"abc".to_vec(), opp_uid: "uid1".into(), opp_code: "ZEST#2".into(), end: "game", game_no: 1, tries: 0, next_at: None };
        let u = c.upload_game(&k, &job, &|| false).unwrap();
        assert_eq!((u.status, u.bytes), (200, 3));
        let seen = seen.lock().unwrap();
        for (h, _) in seen.iter() {
            assert!(h.contains("\r\nAuthorization: Bearer aaaa.bbbbbbbbbbbbbbbb.cccc\r\n") && h.contains("\r\nUser-Agent: melee-ladder/1\r\n"), "{h}");
        }
        assert_eq!(String::from_utf8_lossy(&seen[4].1), format!("{{\"public_key\":\"{}\",\"label\":\"Melee Unlocked\"}}", k.public_hex()));
        let (h, body) = &seen[5];
        assert_eq!(body, b"abc");
        assert!(h.contains("\r\nContent-Type: application/octet-stream\r\nX-Ladder-Key: 77\r\nX-Ladder-Set: 7\r\nX-Ladder-Game: 1\r\n"), "{h}");
        assert!(h.contains("\r\nX-Ladder-End: game\r\nX-Ladder-Signature: "), "{h}");
        c.sign_out();
        assert!(!c.signed_in() && !c.key_file().exists() && !c.account_file().exists());
    }

    #[test]
    fn signed_out_and_offline() {
        let dir = std::env::temp_dir().join(format!("melee-ladder-client-none-{}", std::process::id()));
        let mut c = Client::new(Base::loopback(1), None, dir.join("ladder-account.json"));
        assert_eq!(c.join(), Err(Refusal::SignedOut));
        // a port nothing listens on: offline, not signed out
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        drop(l);
        let mut c = signed_in(port, "b");
        assert!(matches!(c.join(), Err(Refusal::Offline(_))));
        // a base that is neither https nor 127.0.0.1 is refused
        c.base = Base { secure: false, host: "10.0.0.1".into(), port: 80 };
        assert!(matches!(c.queue(false), Err(Refusal::Offline(e)) if e.contains("127.0.0.1")));
        let _ = std::fs::remove_dir_all(c.account_file().parent().unwrap());
    }
}
