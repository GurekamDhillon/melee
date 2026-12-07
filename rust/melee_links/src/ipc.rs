//! Single instance: a second copy started with a link forwards it to the running one and exits.
//!
//! * Linux / Unix: a Unix socket, `$XDG_RUNTIME_DIR/melee-links.sock`, mode 0600 (the directory itself is the user's
//!   own, 0700). No `XDG_RUNTIME_DIR` = no forwarding (each copy acts on its own links).
//! * Windows: a named pipe, `\\.\pipe\melee-links-<user SID>`, one instance (`FILE_FLAG_FIRST_PIPE_INSTANCE`: a second
//!   server cannot take it over), remote clients rejected, a DACL for the current user only (read/write; the server also
//!   checks the client process runs as that user); the client opens it for
//!   identification only (no impersonation) and talks only to a server process of its own user (security audit L4).
//! * `MELEE_LINK_IPC` overrides the endpoint (a socket path / a pipe name): tests, and two installs side by side.
//!
//! The exchange is one line each way: the client writes the link and `\n` (at most [`crate::MAX_LINK`] bytes), the
//! server answers one line (`ok ...` or `unsupported ...`). The server reads with a timeout and a byte cap, so a
//! client that never finishes cannot hold it. The running copy parses the link again: nothing is trusted because it
//! came over the socket.
use std::io::{self, Read, Write};
use std::time::Duration;

/// The environment variable that overrides the endpoint.
pub const ENV: &str = "MELEE_LINK_IPC";
/// How long either side waits for the other's line.
pub const TIMEOUT: Duration = Duration::from_secs(2);

/// Where the running copy listens, if anywhere.
pub fn endpoint() -> Option<String> {
    if let Some(v) = std::env::var_os(ENV).filter(|v| !v.is_empty()) {
        return v.into_string().ok();
    }
    default_endpoint()
}

#[cfg(unix)]
fn default_endpoint() -> Option<String> {
    let d = std::env::var_os("XDG_RUNTIME_DIR")?;
    let d = std::path::PathBuf::from(d);
    d.is_absolute().then(|| d.join("melee-links.sock").to_string_lossy().into_owned())
}

#[cfg(windows)]
fn default_endpoint() -> Option<String> {
    // the user's SID (not the user name, which another account can share or guess and which the environment can change);
    // the pipe's DACL and the client's server check are what keep other users out (imp::bind, imp::forward_to)
    let sid = imp::user_sid()?;
    Some(format!(r"\\.\pipe\melee-links-{sid}"))
}

#[cfg(not(any(unix, windows)))]
fn default_endpoint() -> Option<String> {
    None
}

/// What forwarding did.
#[derive(Debug, PartialEq, Eq)]
pub enum Sent {
    /// A running copy took the link and answered this line.
    Reply(String),
    /// No copy is listening: act on the link here.
    NoServer,
}

/// Read one line (without the `\n`), at most `cap` bytes; `None` on an over-long or non-UTF-8 line.
fn read_line(r: &mut dyn Read, cap: usize) -> io::Result<Option<String>> {
    let mut buf = Vec::with_capacity(256);
    let mut b = [0u8; 512];
    loop {
        let n = match r.read(&mut b) {
            Ok(n) => n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        };
        if n == 0 {
            break;
        }
        buf.extend_from_slice(&b[..n]);
        if let Some(p) = buf.iter().position(|&c| c == b'\n') {
            buf.truncate(p);
            break;
        }
        if buf.len() > cap {
            return Ok(None);
        }
    }
    if buf.last() == Some(&b'\r') {
        buf.pop();
    }
    if buf.len() > cap {
        return Ok(None);
    }
    Ok(String::from_utf8(buf).ok())
}

/// One request on an accepted connection: read the link, answer `handler`'s line. An empty request (a probe) gets no
/// answer.
fn answer(s: &mut (impl Read + Write), handler: &mut dyn FnMut(&str) -> String) -> io::Result<()> {
    let reply = match read_line(s, crate::MAX_LINK)? {
        Some(l) if l.is_empty() => return Ok(()),
        Some(l) => handler(&l),
        None => "unsupported link: too long or not UTF-8".to_string(),
    };
    let reply: String = reply.chars().filter(|c| !c.is_control()).take(200).collect();
    s.write_all(reply.as_bytes())?;
    s.write_all(b"\n")?;
    s.flush()
}

/// The running copy's answer line. An empty one (EOF before any byte: it crashed or closed without answering) is an
/// error, so the caller acts on the link itself rather than taking it as refused (review rv41 #2); `write_err` is the
/// broken-pipe error the write met, if any, reported in its place.
fn reply(r: &mut dyn Read, write_err: Option<io::Error>) -> io::Result<Sent> {
    match read_line(r, 512) {
        Ok(Some(l)) if !l.is_empty() => Ok(Sent::Reply(l)),
        Ok(_) => Err(write_err.unwrap_or_else(|| io::Error::new(io::ErrorKind::UnexpectedEof, "the running copy closed without answering"))),
        Err(e) => Err(write_err.unwrap_or(e)),
    }
}

/// Forward `link` to the running copy at [`endpoint`].
pub fn forward(link: &str) -> io::Result<Sent> {
    match endpoint() {
        Some(e) => forward_to(&e, link),
        None => Ok(Sent::NoServer),
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Unix

#[cfg(unix)]
mod imp {
    use super::*;
    use std::os::unix::fs::{FileTypeExt, PermissionsExt};
    use std::os::unix::net::{UnixListener, UnixStream};

    pub fn forward_to(ep: &str, link: &str) -> io::Result<Sent> {
        let mut s = match UnixStream::connect(ep) {
            Ok(s) => s,
            // nothing there, or a stale socket of a copy that is gone
            Err(e) if matches!(e.kind(), io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused) => return Ok(Sent::NoServer),
            Err(e) => return Err(e),
        };
        s.set_read_timeout(Some(TIMEOUT))?;
        s.set_write_timeout(Some(TIMEOUT))?;
        // an over-long link: the copy stops reading at MAX_LINK, answers and closes, so the rest of our write can
        // meet a closed socket; its answer is still there to read
        let mut write_err = None;
        if let Err(e) = s.write_all(link.as_bytes()).and_then(|()| s.write_all(b"\n")) {
            if !matches!(e.kind(), io::ErrorKind::BrokenPipe | io::ErrorKind::ConnectionReset) {
                return Err(e);
            }
            write_err = Some(e);
        }
        reply(&mut s, write_err)
    }

    /// A bound endpoint, or the news that another copy holds it.
    pub enum Bound {
        Listening(Server),
        /// A running copy answers there.
        Busy,
    }

    pub struct Server {
        l: UnixListener,
        path: String,
    }

    pub fn bind(ep: &str) -> io::Result<Bound> {
        let l = match UnixListener::bind(ep) {
            Ok(l) => l,
            Err(e) if e.kind() == io::ErrorKind::AddrInUse => {
                if UnixStream::connect(ep).is_ok() {
                    return Ok(Bound::Busy);
                }
                // stale: remove it only when it is a socket (never some other file the override names)
                let m = std::fs::symlink_metadata(ep)?;
                if !m.file_type().is_socket() {
                    return Err(io::Error::new(io::ErrorKind::AlreadyExists, "the link endpoint is not a socket"));
                }
                std::fs::remove_file(ep)?;
                UnixListener::bind(ep)?
            }
            Err(e) => return Err(e),
        };
        std::fs::set_permissions(ep, std::fs::Permissions::from_mode(0o600))?;
        Ok(Bound::Listening(Server { l, path: ep.to_string() }))
    }

    impl Server {
        /// Answer connections one at a time, forever (or until accept fails).
        pub fn serve(&self, mut handler: impl FnMut(&str) -> String) -> io::Error {
            loop {
                match self.l.accept() {
                    Ok((mut s, _)) => {
                        let _ = s.set_read_timeout(Some(TIMEOUT));
                        let _ = s.set_write_timeout(Some(TIMEOUT));
                        let _ = answer(&mut s, &mut handler);
                    }
                    Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                    Err(e) => return e,
                }
            }
        }
        pub fn path(&self) -> &str {
            &self.path
        }
    }

    impl Drop for Server {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.path);
        }
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Windows (written for the desktop to test; not built on Linux)

#[cfg(windows)]
mod imp {
    use super::*;
    use std::os::windows::fs::OpenOptionsExt;
    use windows_sys::Win32::Foundation::{CloseHandle, GetLastError, ERROR_ACCESS_DENIED, ERROR_BROKEN_PIPE, ERROR_FILE_NOT_FOUND, ERROR_IO_PENDING, ERROR_PIPE_BUSY, ERROR_PIPE_CONNECTED, ERROR_PIPE_NOT_CONNECTED, HANDLE, INVALID_HANDLE_VALUE, WAIT_OBJECT_0};
    use windows_sys::Win32::Storage::FileSystem::{ReadFile, WriteFile, FILE_FLAG_FIRST_PIPE_INSTANCE, FILE_FLAG_OVERLAPPED, PIPE_ACCESS_DUPLEX};
    use windows_sys::Win32::System::Pipes::{ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, WaitNamedPipeW, PIPE_READMODE_BYTE, PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE, PIPE_WAIT};
    use windows_sys::Win32::System::Threading::{CreateEventW, WaitForSingleObject, INFINITE};
    use windows_sys::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Authorization::{ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1};
    use windows_sys::Win32::Security::{EqualSid, GetTokenInformation, TokenUser, PSECURITY_DESCRIPTOR, PSID, SECURITY_ATTRIBUTES, TOKEN_QUERY, TOKEN_USER};
    use windows_sys::Win32::Storage::FileSystem::SECURITY_IDENTIFICATION;
    use windows_sys::Win32::System::Pipes::{GetNamedPipeClientProcessId, GetNamedPipeServerProcessId};
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcess, OpenProcessToken, PROCESS_QUERY_LIMITED_INFORMATION};

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain([0]).collect()
    }

    /// This process's user (TOKEN_USER), or another process's; the buffer holds the SID it points at.
    struct UserOf(Vec<u64>);
    impl UserOf {
        fn of(process: HANDLE) -> Option<UserOf> {
            let mut tok: HANDLE = std::ptr::null_mut();
            if unsafe { OpenProcessToken(process, TOKEN_QUERY, &mut tok) } == 0 {
                return None;
            }
            let mut buf = vec![0u64; 64];
            let mut n = 0u32;
            let ok = unsafe { GetTokenInformation(tok, TokenUser, buf.as_mut_ptr().cast(), (buf.len() * 8) as u32, &mut n) };
            unsafe { CloseHandle(tok) };
            (ok != 0).then_some(UserOf(buf))
        }
        fn sid(&self) -> PSID {
            unsafe { (*(self.0.as_ptr() as *const TOKEN_USER)).User.Sid }
        }
    }

    /// The current user's SID as text (`S-1-5-21-...`).
    pub fn user_sid() -> Option<String> {
        let u = UserOf::of(unsafe { GetCurrentProcess() })?;
        let mut p: windows_sys::core::PWSTR = std::ptr::null_mut();
        if unsafe { ConvertSidToStringSidW(u.sid(), &mut p) } == 0 || p.is_null() {
            return None;
        }
        let n = (0..).take_while(|&i| unsafe { *p.add(i) } != 0).count();
        let s = String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(p, n) });
        unsafe { LocalFree(p.cast()) };
        Some(s)
    }

    /// Whether process `pid` runs as this process's user (security audit L4: the pipe's server must be our own copy,
    /// not another local user who created the name first).
    fn same_user(pid: u32) -> bool {
        let Some(me) = UserOf::of(unsafe { GetCurrentProcess() }) else { return false };
        let h = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
        if h.is_null() {
            return false;
        }
        let them = UserOf::of(h);
        unsafe { CloseHandle(h) };
        them.is_some_and(|t| unsafe { EqualSid(me.sid(), t.sid()) } != 0)
    }

    /// A security descriptor that lets only the current user open the pipe, in place of the default one that gives
    /// Everyone read access.
    struct OwnerOnly(PSECURITY_DESCRIPTOR);
    impl OwnerOnly {
        fn new() -> io::Result<OwnerOnly> {
            let sid = user_sid().ok_or_else(|| io::Error::other("no user SID"))?;
            let sddl = wide(&format!("D:P(A;;GRGW;;;{sid})"));
            let mut sd: PSECURITY_DESCRIPTOR = std::ptr::null_mut();
            if unsafe { ConvertStringSecurityDescriptorToSecurityDescriptorW(sddl.as_ptr(), SDDL_REVISION_1, &mut sd, std::ptr::null_mut()) } == 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(OwnerOnly(sd))
        }
    }
    impl Drop for OwnerOnly {
        fn drop(&mut self) {
            unsafe { LocalFree(self.0) };
        }
    }

    /// A manual-reset event for overlapped I/O, closed on drop.
    struct Event(HANDLE);
    impl Event {
        fn new() -> io::Result<Event> {
            let ev = unsafe { CreateEventW(std::ptr::null(), 1, 0, std::ptr::null()) };
            if ev.is_null() {
                return Err(io::Error::last_os_error());
            }
            Ok(Event(ev))
        }
    }
    impl Drop for Event {
        fn drop(&mut self) {
            unsafe { CloseHandle(self.0) };
        }
    }

    pub fn forward_to(ep: &str, link: &str) -> io::Result<Sent> {
        // identification only: the server learns who we are but cannot act as us; overlapped, so the write and the
        // read below end by one deadline whatever the server does (review rv41 #1)
        let open = || std::fs::OpenOptions::new().read(true).write(true).custom_flags(FILE_FLAG_OVERLAPPED).security_qos_flags(SECURITY_IDENTIFICATION).open(ep);
        let mut f = match open() {
            Ok(f) => f,
            Err(e) if e.raw_os_error() == Some(ERROR_FILE_NOT_FOUND as i32) => return Ok(Sent::NoServer),
            Err(e) if e.raw_os_error() == Some(ERROR_PIPE_BUSY as i32) => {
                // the one instance is serving another client: wait for it once
                let w = wide(ep);
                if unsafe { WaitNamedPipeW(w.as_ptr(), TIMEOUT.as_millis() as u32) } == 0 {
                    return Err(io::Error::new(io::ErrorKind::TimedOut, "the running copy is busy"));
                }
                open()?
            }
            Err(e) => return Err(e),
        };
        // the pipe's server must be this user's own copy (another user could have created the name first)
        let mut pid = 0u32;
        if unsafe { GetNamedPipeServerProcessId(f.as_raw_handle(), &mut pid) } == 0 || !same_user(pid) {
            return Err(io::Error::new(io::ErrorKind::PermissionDenied, "the link pipe is not served by this user's game"));
        }
        let ev = Event::new()?;
        let mut c = Conn { h: f.as_raw_handle() as HANDLE, ev: ev.0, deadline: std::time::Instant::now() + TIMEOUT };
        // the link and its newline in one write; an over-long link: the copy stops reading at MAX_LINK, answers and
        // drains or closes, so the write can meet a closed pipe; its answer is still read (as on Unix)
        let mut msg = Vec::with_capacity(link.len() + 1);
        msg.extend_from_slice(link.as_bytes());
        msg.push(b'\n');
        let mut write_err = None;
        if let Err(e) = c.write_all(&msg) {
            if e.kind() != io::ErrorKind::BrokenPipe {
                return Err(e);
            }
            write_err = Some(e);
        }
        let r = reply(&mut c, write_err);
        drop(c);
        drop(f); // closing our end is what ends the server's drain (Conn::flush)
        r
    }

    pub enum Bound {
        Listening(Server),
        Busy,
    }

    pub struct Server {
        h: HANDLE,
        /// The manual-reset event the overlapped connect / read / write wait on.
        ev: HANDLE,
        name: String,
    }

    // SAFETY: the handles are used by one thread at a time (serve takes &self from the listener thread only).
    unsafe impl Send for Server {}

    pub fn bind(ep: &str) -> io::Result<Bound> {
        let w = wide(ep);
        let sd = OwnerOnly::new()?;
        let sa = SECURITY_ATTRIBUTES { nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32, lpSecurityDescriptor: sd.0, bInheritHandle: 0 };
        // overlapped: every read and write on a connection waits at most until the connection's deadline, so a client
        // that connects and stays silent cannot hold the one instance
        let h = unsafe {
            CreateNamedPipeW(
                w.as_ptr(),
                PIPE_ACCESS_DUPLEX | FILE_FLAG_FIRST_PIPE_INSTANCE | FILE_FLAG_OVERLAPPED,
                PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
                1,
                4096,
                4096,
                0,
                &sa,
            )
        };
        if h == INVALID_HANDLE_VALUE {
            let e = unsafe { GetLastError() };
            // the first instance exists: another copy is serving
            if e == ERROR_ACCESS_DENIED || e == ERROR_PIPE_BUSY {
                return Ok(Bound::Busy);
            }
            return Err(io::Error::from_raw_os_error(e as i32));
        }
        let ev = unsafe { CreateEventW(std::ptr::null(), 1, 0, std::ptr::null()) };
        if ev.is_null() {
            let e = io::Error::last_os_error();
            unsafe { CloseHandle(h) };
            return Err(e);
        }
        Ok(Bound::Listening(Server { h, ev, name: ep.to_string() }))
    }

    /// One overlapped operation on `h`: `start` issues it with the OVERLAPPED; then wait on `ev` until `deadline`
    /// (None: forever). On a timeout the I/O is cancelled (and its completion awaited, so the OVERLAPPED and the buffer
    /// outlive it) and the result is TimedOut. Returns the bytes transferred.
    fn overlapped(h: HANDLE, ev: HANDLE, deadline: Option<std::time::Instant>, start: impl FnOnce(*mut OVERLAPPED) -> i32) -> io::Result<u32> {
        // checked before every operation: one that completes at once (data already in the pipe) never waits, so a
        // peer that keeps the pipe full would otherwise keep a read loop going past the deadline (review rv43 #1)
        if deadline.is_some_and(|d| std::time::Instant::now() >= d) {
            return Err(io::Error::new(io::ErrorKind::TimedOut, "the other end of the link pipe did not answer in time"));
        }
        let mut ov: OVERLAPPED = unsafe { std::mem::zeroed() };
        ov.hEvent = ev;
        let mut n = 0u32;
        if start(&mut ov) != 0 {
            // finished at once
            if unsafe { GetOverlappedResult(h, &ov, &mut n, 0) } == 0 {
                return Err(io::Error::last_os_error());
            }
            return Ok(n);
        }
        let e = unsafe { GetLastError() };
        if e != ERROR_IO_PENDING {
            return Err(io::Error::from_raw_os_error(e as i32));
        }
        let ms = match deadline {
            None => INFINITE,
            Some(d) => d.saturating_duration_since(std::time::Instant::now()).as_millis().min(u32::MAX as u128 - 1) as u32,
        };
        if unsafe { WaitForSingleObject(ev, ms) } != WAIT_OBJECT_0 {
            unsafe { CancelIoEx(h, &ov) };
            // wait for the cancelled (or just completed) operation before `ov` and the buffer go away
            unsafe { GetOverlappedResult(h, &ov, &mut n, 1) };
            return Err(io::Error::new(io::ErrorKind::TimedOut, "the other end of the link pipe did not answer in time"));
        }
        if unsafe { GetOverlappedResult(h, &ov, &mut n, 0) } == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(n)
    }

    /// The pipe handle as Read + Write for one connection; every operation ends by `deadline`.
    struct Conn {
        h: HANDLE,
        ev: HANDLE,
        deadline: std::time::Instant,
    }
    impl Read for Conn {
        fn read(&mut self, b: &mut [u8]) -> io::Result<usize> {
            let len = b.len().min(u32::MAX as usize) as u32;
            let p = b.as_mut_ptr();
            match overlapped(self.h, self.ev, Some(self.deadline), |ov| unsafe { ReadFile(self.h, p, len, std::ptr::null_mut(), ov) }) {
                Ok(n) => Ok(n as usize),
                // the client closed its end
                Err(e) if e.raw_os_error() == Some(ERROR_BROKEN_PIPE as i32) => Ok(0),
                Err(e) => Err(e),
            }
        }
    }
    impl Write for Conn {
        fn write(&mut self, b: &[u8]) -> io::Result<usize> {
            let len = b.len().min(u32::MAX as usize) as u32;
            let p = b.as_ptr();
            overlapped(self.h, self.ev, Some(self.deadline), |ov| unsafe { WriteFile(self.h, p, len, std::ptr::null_mut(), ov) }).map(|n| n as usize)
        }
        /// The server's end of a connection: wait, until the deadline, for the client to close its end (discarding
        /// whatever else it sends, such as the tail of an over-long link), so the reply is read before
        /// DisconnectNamedPipe drops it. FlushFileBuffers waited without a bound, and a client still blocked writing
        /// that tail (or one that never reads) held it, and the listener, forever (review rv41 #1).
        fn flush(&mut self) -> io::Result<()> {
            let mut b = [0u8; 512];
            loop {
                match self.read(&mut b) {
                    Ok(0) => return Ok(()),
                    Ok(_) => {}
                    Err(e) if e.raw_os_error() == Some(ERROR_PIPE_NOT_CONNECTED as i32) => return Ok(()),
                    Err(e) => return Err(e),
                }
            }
        }
    }

    impl Server {
        /// Answer clients one at a time on the one pipe instance, forever. Each connection gets [`TIMEOUT`] in all to
        /// send its line and take the answer (overlapped I/O with a wait timeout); a silent or slow client is cut off
        /// and the pipe serves the next one.
        pub fn serve(&self, mut handler: impl FnMut(&str) -> String) -> io::Error {
            loop {
                let ok = match overlapped(self.h, self.ev, None, |ov| unsafe { ConnectNamedPipe(self.h, ov) }) {
                    Ok(_) => true,
                    // a client connected between CreateNamedPipe / DisconnectNamedPipe and this call
                    Err(e) if e.raw_os_error() == Some(ERROR_PIPE_CONNECTED as i32) => true,
                    Err(_) => false,
                };
                // the client must run as this user too (the DACL says so; this checks the process behind the handle)
                let mut pid = 0u32;
                if ok && unsafe { GetNamedPipeClientProcessId(self.h, &mut pid) } != 0 && same_user(pid) {
                    let mut c = Conn { h: self.h, ev: self.ev, deadline: std::time::Instant::now() + TIMEOUT };
                    let _ = answer(&mut c, &mut handler);
                }
                unsafe { DisconnectNamedPipe(self.h) };
                if !ok {
                    return io::Error::last_os_error();
                }
            }
        }
        pub fn path(&self) -> &str {
            &self.name
        }

        /// Tests: take one connection, read its line and disconnect without an answer (a copy that crashed).
        #[cfg(test)]
        pub fn serve_once_without_answer(&self) {
            let _ = overlapped(self.h, self.ev, None, |ov| unsafe { ConnectNamedPipe(self.h, ov) });
            let mut c = Conn { h: self.h, ev: self.ev, deadline: std::time::Instant::now() + TIMEOUT };
            let _ = read_line(&mut c, crate::MAX_LINK);
            unsafe { DisconnectNamedPipe(self.h) };
        }
    }

    impl Drop for Server {
        fn drop(&mut self) {
            unsafe { CloseHandle(self.h) };
            unsafe { CloseHandle(self.ev) };
        }
    }
}

#[cfg(not(any(unix, windows)))]
mod imp {
    use super::*;
    pub fn forward_to(_ep: &str, _link: &str) -> io::Result<Sent> {
        Ok(Sent::NoServer)
    }
    pub enum Bound {
        Listening(Server),
        Busy,
    }
    pub struct Server;
    pub fn bind(_ep: &str) -> io::Result<Bound> {
        Err(io::Error::new(io::ErrorKind::Unsupported, "no link forwarding on this platform"))
    }
    impl Server {
        pub fn serve(&self, _handler: impl FnMut(&str) -> String) -> io::Error {
            io::Error::new(io::ErrorKind::Unsupported, "no link forwarding on this platform")
        }
        pub fn path(&self) -> &str {
            ""
        }
    }
}

pub use imp::{bind, forward_to, Bound, Server};

#[cfg(all(test, windows))]
mod win_tests {
    use super::*;

    /// The pipe forwards between two copies of one user, under the SID-named default endpoint's rules (audit L4).
    #[test]
    fn pipe_roundtrip_same_user() {
        let sid = imp::user_sid().expect("user SID");
        assert!(sid.starts_with("S-1-"), "{sid}");
        assert!(default_endpoint().unwrap().ends_with(&sid));
        let ep = format!(r"\\.\pipe\melee-links-test-{}", std::process::id());
        assert_eq!(forward_to(&ep, "melee://v1/recap/a").unwrap(), Sent::NoServer, "nothing listening");
        let Bound::Listening(srv) = bind(&ep).unwrap() else { panic!("busy") };
        assert!(matches!(bind(&ep).unwrap(), Bound::Busy), "a second server cannot take the name");
        let t = std::thread::spawn(move || {
            srv.serve(|l| format!("ok {l}"));
        });
        assert_eq!(forward_to(&ep, "melee://v1/recap/a").unwrap(), Sent::Reply("ok melee://v1/recap/a".into()));
        drop(t);
    }

    /// Review rv41 #1: an over-long link (past MAX_LINK plus the pipe's 4 KB buffer) gets its refusal instead of both
    /// ends blocking, and a client that writes and never reads holds the one instance for TIMEOUT at most.
    #[test]
    fn pipe_long_link_and_stalled_client() {
        use std::io::Write;
        let ep = format!(r"\\.\pipe\melee-links-test-long-{}", std::process::id());
        let Bound::Listening(srv) = bind(&ep).unwrap() else { panic!("busy") };
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            srv.serve(|l| {
                tx.send(l.to_string()).unwrap();
                format!("ok {}", l.len())
            });
        });
        let long = "a".repeat(7 * 1024);
        let t = std::time::Instant::now();
        let Sent::Reply(r) = forward_to(&ep, &long).unwrap() else { panic!() };
        assert!(r.starts_with("unsupported"), "{r}");
        assert!(t.elapsed() < TIMEOUT, "{:?}", t.elapsed());
        assert!(rx.try_recv().is_err(), "the long link reached no handler");
        // a client that writes its line and never reads the answer, nor closes
        // (retried: the one instance is briefly busy between the last client's disconnect and the next connect)
        let t = std::time::Instant::now();
        let mut stalled = loop {
            match std::fs::OpenOptions::new().read(true).write(true).open(&ep) {
                Ok(f) => break f,
                Err(_) if t.elapsed() < TIMEOUT => std::thread::sleep(std::time::Duration::from_millis(10)),
                Err(e) => panic!("{e}"),
            }
        };
        stalled.write_all(b"melee://v1/recap/s\n").unwrap();
        assert_eq!(rx.recv_timeout(TIMEOUT).unwrap(), "melee://v1/recap/s");
        std::thread::sleep(TIMEOUT + std::time::Duration::from_millis(500));
        assert_eq!(forward_to(&ep, "melee://v1/recap/b").unwrap(), Sent::Reply("ok 18".into()), "the listener moved on");
        drop(stalled);
        assert_eq!(rx.recv_timeout(TIMEOUT).unwrap(), "melee://v1/recap/b");
        // a client that keeps the pipe full after its line (every drain read completes at once): cut off at the
        // deadline all the same (review rv43 #1)
        let t = std::time::Instant::now();
        let mut flood = loop {
            match std::fs::OpenOptions::new().read(true).write(true).open(&ep) {
                Ok(f) => break f,
                Err(_) if t.elapsed() < TIMEOUT => std::thread::sleep(std::time::Duration::from_millis(10)),
                Err(e) => panic!("{e}"),
            }
        };
        flood.write_all(b"melee://v1/recap/f\n").unwrap();
        assert_eq!(rx.recv_timeout(TIMEOUT).unwrap(), "melee://v1/recap/f");
        let w = std::thread::spawn(move || {
            let junk = [b'x'; 4096];
            let t = std::time::Instant::now();
            // until the server disconnects (or long past any deadline)
            while flood.write_all(&junk).is_ok() && t.elapsed() < TIMEOUT * 5 {}
            t.elapsed()
        });
        assert!(w.join().unwrap() < TIMEOUT * 2, "the flooding client was cut off at the deadline");
        assert_eq!(forward_to(&ep, "melee://v1/recap/c").unwrap(), Sent::Reply("ok 18".into()), "the listener moved on");
    }

    /// Review rv41 #2 on Windows: a server that takes the link and closes without answering is an error, not an empty
    /// reply.
    #[test]
    fn pipe_closed_without_answer_is_an_error() {
        let ep = format!(r"\\.\pipe\melee-links-test-closed-{}", std::process::id());
        let Bound::Listening(srv) = bind(&ep).unwrap() else { panic!("busy") };
        std::thread::spawn(move || srv.serve_once_without_answer());
        assert!(forward_to(&ep, "melee://v1/recap/a").is_err());
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    fn tmp(name: &str) -> String {
        let d = std::env::temp_dir().join(format!("melee-links-ipc-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d.join("l.sock").to_string_lossy().into_owned()
    }

    #[test]
    fn forward_roundtrip_mode_and_stale_socket() {
        let ep = tmp("rt");
        assert_eq!(forward_to(&ep, "melee://v1/recap/a").unwrap(), Sent::NoServer, "nothing listening");
        let Bound::Listening(srv) = bind(&ep).unwrap() else { panic!("busy") };
        let mode = std::fs::metadata(&ep).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
        assert!(matches!(bind(&ep).unwrap(), Bound::Busy), "a live server keeps the endpoint");
        let (tx, rx) = std::sync::mpsc::channel();
        let t = std::thread::spawn(move || {
            srv.serve(|l| {
                tx.send(l.to_string()).unwrap();
                format!("ok {l}\nINJECTED")
            });
        });
        // the probe in bind() connected and sent nothing: it got no reply and reached no handler
        assert_eq!(forward_to(&ep, "melee://v1/recap/abc").unwrap(), Sent::Reply("ok melee://v1/recap/abcINJECTED".into()), "a reply is one line");
        assert_eq!(rx.recv().unwrap(), "melee://v1/recap/abc");
        // an over-long request is refused without reaching the handler
        let long = "a".repeat(crate::MAX_LINK + 10);
        let Sent::Reply(r) = forward_to(&ep, &long).unwrap() else { panic!() };
        assert!(r.starts_with("unsupported"), "{r}");
        assert!(rx.try_recv().is_err());
        drop(t); // the thread serves until the process ends
        // a stale socket file (no listener) is replaced
        let ep2 = tmp("stale");
        {
            let l = std::os::unix::net::UnixListener::bind(&ep2).unwrap();
            drop(l); // the file stays, nobody listens
        }
        assert!(std::path::Path::new(&ep2).exists());
        assert_eq!(forward_to(&ep2, "x").unwrap(), Sent::NoServer);
        assert!(matches!(bind(&ep2).unwrap(), Bound::Listening(_)));
        // a regular file at the endpoint is never removed
        let ep3 = tmp("file");
        std::fs::write(&ep3, "keep").unwrap();
        assert!(bind(&ep3).is_err());
        assert_eq!(std::fs::read_to_string(&ep3).unwrap(), "keep");
    }

    /// Review rv41 #2: a running copy that accepts and closes without answering is an error (the caller then acts on
    /// the link itself), not an empty reply.
    #[test]
    fn closed_without_answer_is_an_error() {
        let ep = tmp("closed");
        let l = std::os::unix::net::UnixListener::bind(&ep).unwrap();
        let t = std::thread::spawn(move || {
            let (mut s, _) = l.accept().unwrap();
            let mut b = [0u8; 64];
            let _ = s.read(&mut b);
            drop(s);
        });
        assert!(forward_to(&ep, "melee://v1/recap/a").is_err());
        t.join().unwrap();
    }

    /// Two processes: this test binary runs again as the second copy (MELEE_LINKS_TEST_CHILD), forwards its link to
    /// the first over the socket, and exits with the reply's verdict; with nobody listening it reports NoServer.
    #[test]
    fn second_process_forwards_and_exits() {
        if let Ok(link) = std::env::var("MELEE_LINKS_TEST_CHILD") {
            let code = match forward(&link) {
                Ok(Sent::Reply(r)) if r.starts_with("ok") => 0,
                Ok(Sent::Reply(_)) => 3,
                Ok(Sent::NoServer) => 4,
                Err(_) => 5,
            };
            std::process::exit(code);
        }
        let ep = tmp("two");
        let child = |link: &str| {
            let t = std::time::Instant::now();
            let st = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "ipc::tests::second_process_forwards_and_exits", "--nocapture", "--test-threads=1"])
                .env("MELEE_LINKS_TEST_CHILD", link)
                .env(ENV, &ep)
                .status()
                .unwrap();
            (st.code(), t.elapsed())
        };
        assert_eq!(child("melee://v1/recap/a").0, Some(4), "no running copy: the second acts itself");
        let Bound::Listening(srv) = bind(&ep).unwrap() else { panic!("busy") };
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let mut rl = crate::RateLimit::default();
            srv.serve(|l| {
                if !rl.allow(std::time::Instant::now()) {
                    return "busy".into();
                }
                match crate::parse(l) {
                    Ok(link) => {
                        tx.send(link.to_uri()).unwrap();
                        format!("ok {}", link.verb())
                    }
                    Err(e) => e.to_string(),
                }
            });
        });
        let (code, took) = child("melee://v1/spectate?code=abcd-123");
        assert_eq!(code, Some(0));
        assert!(took < TIMEOUT * 2, "the second copy exits at once ({took:?})");
        assert_eq!(rx.recv_timeout(TIMEOUT).unwrap(), "melee://v1/spectate?code=ABCD-123");
        assert_eq!(child("melee://v1/recap/b").0, Some(3), "within the second: refused by the rate limit");
        std::thread::sleep(crate::RateLimit::PERIOD);
        assert_eq!(child("melee://v1/recap/..").0, Some(3), "the running copy re-validates");
        assert!(rx.try_recv().is_err());
    }
}
