//! `MELEE_FRAME_DUMP=<dir>`: the capture pipeline. The game thread never waits for a frame to be read back, encoded
//! or written:
//! * **Readback.** After the present that drew a frame, a copy of the EFB goes into a ring of staging buffers
//!   (melee_gx `readback::Ring`, `MELEE_FRAME_DUMP_RING`, default 8) and is mapped a frame or two later; the mapped
//!   buffer goes to a worker, which copies the pixels out and hands the buffer back. The ring bounds the frames in
//!   flight, queued and being encoded.
//! * **Encode and write** run on a pool of workers (`MELEE_FRAME_DUMP_THREADS`, default 4) fed by a bounded queue
//!   (`MELEE_FRAME_DUMP_QUEUE`, default 16 frames). When the ring (or the queue) is full the game thread waits for room:
//!   the run slows down, deterministically, and no frame is ever dropped.
//! * **Format** (`MELEE_FRAME_DUMP_FORMAT`): `png` (default: fast compression, Sub filter), `png-best` (the old
//!   default compression, slow), `qoi`, `raw` (`.rgba`: a 16-byte header, then the pixels), `blobs` (silhouette mode:
//!   the frame's blob count and census as text, no image), `bench` (encodes a fast PNG in memory and writes that many
//!   filler bytes as `.bench`: the cost of a PNG dump with no image on disk; `bench-best` the same at png-best).
//! * `MELEE_FRAME_DUMP_SYNC=1`: the previous path, everything on the game thread (readback waits for the GPU, PNG at
//!   default compression unless a format is set), for comparison.
//!
//! * **Menus** (`MELEE_FRAME_DUMP_MENUS=1`, opt-in): presents outside a match (boot, intro, memory card, menus, online
//!   menus) are captured too, numbered by a monotonic present counter from 1 and named `m<6 digits>.png` (`m000001.png`),
//!   so they never collide with a match's `<5 digits>.png` (game frame numbers). Every present counts, none is
//!   skipped or deduplicated. `MELEE_FRAME_DUMP_EVERY` keeps every Nth present; `MELEE_FRAME_DUMP_RANGE=a-b` limits the
//!   present numbers. With the variable unset nothing changes. Match frames keep their numbers and names.
//!
//! The end of the run ([`finish`]) waits for every frame in flight and every write, and reports the per-stage times.
use melee_gx::render::Renderer;
use melee_platform::gfx::Presenter;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{sync_channel, SyncSender};
use std::sync::{Arc, Mutex};
use std::time::Instant;

fn log(msg: &str) {
    eprintln!("play: frame dump: {msg}");
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Png,
    PngBest,
    Qoi,
    Raw,
    Blobs,
    Bench,
    BenchBest,
}

impl Format {
    pub fn parse(v: Option<&str>) -> Result<Format, String> {
        Ok(match v.map(|v| v.trim().to_ascii_lowercase()).as_deref() {
            None | Some("") | Some("png") => Format::Png,
            Some("png-best") => Format::PngBest,
            Some("qoi") => Format::Qoi,
            Some("raw") => Format::Raw,
            Some("blobs") => Format::Blobs,
            Some("bench") => Format::Bench,
            Some("bench-best") => Format::BenchBest,
            Some(o) => return Err(format!("MELEE_FRAME_DUMP_FORMAT={o}: want png, png-best, qoi, raw, blobs, bench or bench-best")),
        })
    }
    fn ext(self) -> &'static str {
        match self {
            Format::Png | Format::PngBest => "png",
            Format::Qoi => "qoi",
            Format::Raw => "rgba",
            Format::Blobs => "blobs",
            Format::Bench | Format::BenchBest => "bench",
        }
    }
}

/// PNG bytes (RGBA8); `fast`: fast deflate with the Sub row filter (flat frames compress well and quickly).
pub fn encode_png(w: u32, h: u32, rgba: &[u8], fast: bool) -> Result<Vec<u8>, String> {
    let mut out = Vec::with_capacity(rgba.len() / 8);
    {
        let mut e = png::Encoder::new(&mut out, w, h);
        e.set_color(png::ColorType::Rgba);
        e.set_depth(png::BitDepth::Eight);
        if fast {
            // measured on a flat 2560x1920 frame (png_speed): Fast + Sub 1.9 ms / 127 KB; Fastest + NoFilter
            // 22 ms / 8 MB; the default (Balanced, Adaptive) 20 ms / 31 KB
            e.set_compression(png::Compression::Fast);
            e.set_filter(png::Filter::Sub);
        }
        let mut wr = e.write_header().map_err(|e| e.to_string())?;
        wr.write_image_data(rgba).map_err(|e| e.to_string())?;
    }
    Ok(out)
}

/// QOI (qoiformat.org) bytes of RGBA8 pixels (channels 4, sRGB).
pub fn encode_qoi(w: u32, h: u32, rgba: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(14 + rgba.len() / 4 + 8);
    out.extend_from_slice(b"qoif");
    out.extend_from_slice(&w.to_be_bytes());
    out.extend_from_slice(&h.to_be_bytes());
    out.extend_from_slice(&[4, 0]);
    let mut index = [[0u8; 4]; 64];
    let mut prev = [0u8, 0, 0, 255];
    let mut run = 0u8;
    let n = rgba.len() / 4;
    for i in 0..n {
        let px = [rgba[i * 4], rgba[i * 4 + 1], rgba[i * 4 + 2], rgba[i * 4 + 3]];
        if px == prev {
            run += 1;
            if run == 62 || i == n - 1 {
                out.push(0xc0 | (run - 1));
                run = 0;
            }
            continue;
        }
        if run > 0 {
            out.push(0xc0 | (run - 1));
            run = 0;
        }
        let h = (px[0] as usize * 3 + px[1] as usize * 5 + px[2] as usize * 7 + px[3] as usize * 11) % 64;
        if index[h] == px {
            out.push(h as u8);
        } else {
            index[h] = px;
            if px[3] == prev[3] {
                let dr = px[0].wrapping_sub(prev[0]) as i8;
                let dg = px[1].wrapping_sub(prev[1]) as i8;
                let db = px[2].wrapping_sub(prev[2]) as i8;
                let (dr_dg, db_dg) = (dr.wrapping_sub(dg), db.wrapping_sub(dg));
                if (-2..=1).contains(&dr) && (-2..=1).contains(&dg) && (-2..=1).contains(&db) {
                    out.push(0x40 | (((dr + 2) as u8) << 4) | (((dg + 2) as u8) << 2) | ((db + 2) as u8));
                } else if (-32..=31).contains(&dg) && (-8..=7).contains(&dr_dg) && (-8..=7).contains(&db_dg) {
                    out.push(0x80 | (dg + 32) as u8);
                    out.push((((dr_dg + 8) as u8) << 4) | ((db_dg + 8) as u8));
                } else {
                    out.extend_from_slice(&[0xfe, px[0], px[1], px[2]]);
                }
            } else {
                out.extend_from_slice(&[0xff, px[0], px[1], px[2], px[3]]);
            }
        }
        prev = px;
    }
    out.extend_from_slice(&[0, 0, 0, 0, 0, 0, 0, 1]);
    out
}

/// The file body of one frame, and its log note.
fn encode(format: Format, w: u32, h: u32, rgba: &mut [u8]) -> Result<(Vec<u8>, String), String> {
    for q in rgba.chunks_mut(4) {
        q[3] = 255;
    }
    let sil = melee_gx::silhouette::Silhouette::get();
    let census = || sil.map(|s| {
        let (c, other) = s.census(rgba);
        format!(" silhouette key {} p1 {} p2 {} p3 {} p4 {} other {other}", c[0], c[1], c[2], c[3], c[4])
    });
    Ok(match format {
        Format::Png | Format::PngBest => (encode_png(w, h, rgba, format == Format::Png)?, census().unwrap_or_default()),
        Format::Qoi => (encode_qoi(w, h, rgba), census().unwrap_or_default()),
        Format::Raw => {
            let mut b = Vec::with_capacity(16 + rgba.len());
            b.extend_from_slice(b"RGBA8\0\0\0");
            b.extend_from_slice(&w.to_le_bytes());
            b.extend_from_slice(&h.to_le_bytes());
            b.extend_from_slice(rgba);
            (b, census().unwrap_or_default())
        }
        Format::Blobs => {
            let s = sil.ok_or("MELEE_FRAME_DUMP_FORMAT=blobs needs MELEE_SILHOUETTE=1")?;
            let min = 64 * ((w as usize * h as usize) / (640 * 480)).max(1);
            let (big, small) = crate::pose_rig::blobs(rgba, w as usize, h as usize, s.key, min);
            let (c, other) = s.census(rgba);
            let bb = crate::pose_rig::fg_bbox(rgba, w as usize, h as usize, s.key).map_or("none".to_string(), |b| format!("{},{},{},{}", b.0, b.1, b.2, b.3));
            let line = format!("blobs {big} specks {small} size {w}x{h} key {} p1 {} p2 {} p3 {} p4 {} other {other} bbox {}\n", c[0], c[1], c[2], c[3], c[4], bb);
            (line.into_bytes(), format!(" blobs {big} specks {small}"))
        }
        Format::Bench | Format::BenchBest => {
            let n = encode_png(w, h, rgba, format == Format::Bench)?.len();
            (vec![0u8; n], String::new())
        }
    })
}

/// Per-stage times in microseconds.
#[derive(Default)]
struct Times {
    v: Vec<u32>,
}

impl Times {
    fn push(&mut self, t: std::time::Duration) {
        self.v.push(t.as_micros().min(u32::MAX as u128) as u32);
    }
    fn mean_ms(&self) -> f64 {
        if self.v.is_empty() {
            return 0.0;
        }
        self.v.iter().map(|&x| x as f64).sum::<f64>() / self.v.len() as f64 / 1e3
    }
    fn line(&self, name: &str) -> String {
        if self.v.is_empty() {
            return format!("{name} -");
        }
        let mut s = self.v.clone();
        s.sort_unstable();
        let p = |q: f64| s[((s.len() - 1) as f64 * q).round() as usize] as f64 / 1e3;
        let mean = s.iter().map(|&x| x as f64).sum::<f64>() / s.len() as f64 / 1e3;
        format!("{name} mean {mean:.2} p50 {:.2} p95 {:.2} max {:.2} ms", p(0.5), p(0.95), p(1.0))
    }
}

#[derive(Default)]
struct WorkerStats {
    encode: Times,
    write: Times,
    bytes: u64,
    done: u64,
    errors: Vec<String>,
}

/// A mapped frame from the readback ring (its pixels are copied out on the worker).
type Job = melee_gx::readback::Captured;

/// The capture pipeline of one run.
pub struct Dump {
    dir: PathBuf,
    format: Format,
    sync: bool,
    ring: melee_gx::readback::Ring,
    tx: Option<SyncSender<Job>>,
    workers: Vec<std::thread::JoinHandle<()>>,
    stats: Arc<Mutex<WorkerStats>>,
    /// Game-thread stages.
    render: Times,
    submit: Times,
    collect: Times,
    queue_wait: Times,
    sync_readback: Times,
    sync_encode: Times,
    sync_write: Times,
    /// Wall time between consecutive captures (the frame pace the capture allows).
    pace: Times,
    last_capture: Option<Instant>,
    first_capture: Option<Instant>,
    captured: u32,
    sent: u64,
    window: Option<Instant>,
    failed: Option<String>,
    /// Pipe mode ([`Dump::pipe`]): the frames go, in order, to one writer (the clip encoder's stdin), cropped to this.
    pipe: Option<(u32, u32)>,
    /// The last [`Dump::finish`]'s timing line.
    pub summary: String,
    /// Pipe mode: the per-stage means of the last [`Dump::finish`].
    pub stages: String,
}

fn env_n(k: &str, d: usize, max: usize) -> usize {
    std::env::var(k).ok().and_then(|v| v.trim().parse::<usize>().ok()).filter(|&n| n >= 1).map_or(d, |n| n.min(max))
}

impl Dump {
    pub fn new(dir: PathBuf) -> Dump {
        let fmt_env = std::env::var("MELEE_FRAME_DUMP_FORMAT").ok();
        let sync = std::env::var("MELEE_FRAME_DUMP_SYNC").is_ok_and(|v| v.trim() == "1");
        let format = match Format::parse(fmt_env.as_deref()) {
            // the old path's default was the png crate's default compression
            Ok(Format::Png) if sync && fmt_env.is_none() => Format::PngBest,
            Ok(f) => f,
            Err(e) => {
                log(&format!("{e}; using png"));
                Format::Png
            }
        };
        let threads = env_n("MELEE_FRAME_DUMP_THREADS", 4, 32);
        let queue = env_n("MELEE_FRAME_DUMP_QUEUE", 16, 256);
        let ring = env_n("MELEE_FRAME_DUMP_RING", 8, 32);
        let stats = Arc::new(Mutex::new(WorkerStats::default()));
        let (mut tx, mut workers) = (None, Vec::new());
        if !sync {
            let (s, r) = sync_channel::<Job>(queue);
            let r = Arc::new(Mutex::new(r));
            for i in 0..threads {
                let (r, st, dir) = (r.clone(), stats.clone(), dir.clone());
                let h = std::thread::Builder::new().name(format!("frame dump {i}")).spawn(move || loop {
                    let job = { r.lock().unwrap().recv() };
                    let Ok(c) = job else { return };
                    let t0 = Instant::now();
                    let (n, w, h) = (c.tag, c.width, c.height);
                    let mut rgba = c.pixels();
                    drop(c); // the staging buffer goes back to the ring
                    let res = encode(format, w, h, &mut rgba);
                    let t1 = Instant::now();
                    let res = res.and_then(|(b, note)| write_file(&dir, n, format, &b).map(|()| (b.len(), note)));
                    let t2 = Instant::now();
                    let mut s = st.lock().unwrap();
                    s.encode.push(t1 - t0);
                    s.write.push(t2 - t1);
                    s.done += 1;
                    match res {
                        Ok((n, _note)) => s.bytes += n as u64,
                        Err(e) => s.errors.push(format!("frame {n}: {e}")),
                    }
                });
                match h {
                    Ok(h) => workers.push(h),
                    Err(e) => log(&format!("worker {i} did not start: {e}")),
                }
            }
            tx = Some(s);
        }
        log(&format!("{} format {:?}{} into {}", if sync { "synchronous (MELEE_FRAME_DUMP_SYNC=1)" } else { "asynchronous" }, format, if sync { String::new() } else { format!(", ring {ring}, {threads} workers, queue {queue}") }, dir.display()));
        Dump::assemble(dir, format, sync, ring, tx, workers, stats, None)
    }

    #[allow(clippy::too_many_arguments)]
    fn assemble(dir: PathBuf, format: Format, sync: bool, ring: usize, tx: Option<SyncSender<Job>>, workers: Vec<std::thread::JoinHandle<()>>, stats: Arc<Mutex<WorkerStats>>, pipe: Option<(u32, u32)>) -> Dump {
        Dump { dir, format, sync, ring: melee_gx::readback::Ring::new(ring), tx, workers, stats, render: Times::default(), submit: Times::default(), collect: Times::default(), queue_wait: Times::default(), sync_readback: Times::default(), sync_encode: Times::default(), sync_write: Times::default(), pace: Times::default(), last_capture: None, first_capture: None, captured: 0, sent: 0, window: None, failed: None, pipe, summary: String::new(), stages: String::new() }
    }

    /// Pipe mode (`melee clip`): every frame, in capture order, written as raw RGBA rows (the top-left `cols` x `rows`)
    /// to `out` by one writer thread straight from the mapped readback buffer. The same ring, bounded queue and
    /// no-drop backpressure as the file dump: a slow reader (the encoder) slows the run, it never loses a frame.
    /// Stats: "encode" is 0 here (no CPU encode), "write" is the pipe write (the encoder's backpressure).
    pub fn pipe(out: Box<dyn std::io::Write + Send>, cols: u32, rows: u32) -> Dump {
        let queue = env_n("MELEE_FRAME_DUMP_QUEUE", 16, 256);
        let ring = env_n("MELEE_FRAME_DUMP_RING", 8, 32);
        let stats = Arc::new(Mutex::new(WorkerStats::default()));
        let (s, r) = sync_channel::<Job>(queue);
        let st = stats.clone();
        let mut out = std::io::BufWriter::with_capacity(4 << 20, out);
        let h = std::thread::Builder::new().name("clip pipe".into()).spawn(move || {
            let mut broken = false;
            while let Ok(c) = r.recv() {
                if broken {
                    continue; // drain: the ring's buffers go back, the game thread is not left waiting
                }
                let t0 = Instant::now();
                let res = c.write_rows(&mut out, cols, rows);
                drop(c);
                let t1 = Instant::now();
                let mut s = st.lock().unwrap();
                s.encode.push(std::time::Duration::ZERO);
                s.write.push(t1 - t0);
                s.done += 1;
                match res {
                    Ok(()) => s.bytes += cols as u64 * rows as u64 * 4,
                    Err(e) => {
                        s.errors.push(format!("pipe: {e}"));
                        broken = true;
                    }
                }
            }
            if !broken {
                if let Err(e) = std::io::Write::flush(&mut out) {
                    st.lock().unwrap().errors.push(format!("pipe flush: {e}"));
                }
            }
            drop(out); // closes the encoder's stdin
        });
        let workers = match h {
            Ok(h) => vec![h],
            Err(e) => {
                log(&format!("pipe writer did not start: {e}"));
                Vec::new()
            }
        };
        log(&format!("pipe {cols}x{rows} RGBA, ring {ring}, queue {queue}"));
        Dump::assemble(PathBuf::new(), Format::Raw, false, ring, Some(s), workers, stats, Some((cols, rows)))
    }

    /// Capture the EFB as frame `n` (the frame the last present drew). Err: the capture failed (the run should stop).
    pub fn capture(&mut self, p: &mut Presenter, n: u32) -> Result<(), String> {
        let us = p.last[0] + p.last[1];
        self.capture_r(&p.renderer, us, n)
    }

    /// [`Dump::capture`] from a bare renderer (headless): `render_us` is the frame's render time.
    pub fn capture_r(&mut self, r: &Renderer, render_us: u32, n: u32) -> Result<(), String> {
        self.capture_src(r, None, render_us, n)
    }

    /// [`Dump::capture_r`] reading back `src` (an RGBA8 texture of `r`'s device, `w` x `h`) instead of the EFB: the
    /// clip's output texture the EFB was blitted (scaled) into.
    pub fn capture_src(&mut self, r: &Renderer, src: Option<(&wgpu::Texture, u32, u32)>, render_us: u32, n: u32) -> Result<(), String> {
        let now = Instant::now();
        if let Some(l) = self.last_capture.replace(now) {
            self.pace.push(now - l);
        }
        self.first_capture.get_or_insert(now);
        self.captured += 1;
        // every 60 captures: their rate and the backlog (where a slowdown starts)
        let w0 = *self.window.get_or_insert(now);
        if self.captured % 60 == 0 {
            let fps = 59.0 / (now - w0).as_secs_f64().max(1e-6);
            let done = self.stats.lock().unwrap().done;
            log(&format!("{} captured: last 60 at {fps:.1}/s; ring in flight {}, ring full waits {}, encode backlog {}", self.captured, self.ring.in_flight(), self.ring.full_waits, self.sent.saturating_sub(done)));
            self.window = Some(now);
        }
        // the present's own prepare + draw (the render)
        self.render.v.push(render_us);
        if self.sync {
            let t0 = Instant::now();
            let mut px = r.read_color();
            let t1 = Instant::now();
            let (b, note) = encode(self.format, r.width, r.height, &mut px)?;
            let t2 = Instant::now();
            write_file(&self.dir, n, self.format, &b)?;
            let t3 = Instant::now();
            self.sync_readback.push(t1 - t0);
            self.sync_encode.push(t2 - t1);
            self.sync_write.push(t3 - t2);
            if !note.is_empty() && (self.format == Format::Blobs || n % 60 == 0) {
                log(&format!("{}{note}", frame_stem(n)));
            }
            return Ok(());
        }
        let t0 = Instant::now();
        // a buffer free before the submit: finished readbacks go to the workers now, waiting on the GPU for the oldest
        // if every buffer is in flight (a full ring that is never polled never drains)
        {
            let Some(tx) = self.tx.as_ref() else { return Err("no workers".into()) };
            let (sent, qw) = (&mut self.sent, &mut self.queue_wait);
            self.ring.make_room(&r.device, &mut |v| {
                for c in v {
                    let t = Instant::now();
                    tx.send(c).map_err(|_| "the workers stopped".to_string())?;
                    *sent += 1;
                    qw.push(t.elapsed());
                }
                Ok(())
            })?;
        }
        let done = match src {
            Some((t, w, h)) => self.ring.submit(&r.device, &r.queue, t, w, h, n)?,
            None => r.readback_submit(&mut self.ring, n)?,
        };
        self.submit.push(t0.elapsed());
        self.send(done)
    }

    /// Between captures: hand finished readbacks to the workers (cheap; nothing waits).
    pub fn pump(&mut self, p: &Presenter) -> Result<(), String> {
        self.pump_r(&p.renderer)
    }

    pub fn pump_r(&mut self, r: &Renderer) -> Result<(), String> {
        if self.sync || self.ring.in_flight() == 0 {
            return Ok(());
        }
        let t0 = Instant::now();
        let done = r.readback_collect(&mut self.ring, false)?;
        if !done.is_empty() {
            self.collect.push(t0.elapsed());
        }
        self.send(done)
    }

    fn send(&mut self, done: Vec<melee_gx::readback::Captured>) -> Result<(), String> {
        let Some(tx) = self.tx.as_ref() else { return Err("no workers".into()) };
        for c in done {
            let t0 = Instant::now();
            tx.send(c).map_err(|_| "the workers stopped".to_string())?;
            self.sent += 1;
            self.queue_wait.push(t0.elapsed());
        }
        if let Some(e) = self.stats.lock().unwrap().errors.first() {
            return Err(e.clone());
        }
        Ok(())
    }

    /// The end of the run: every readback, encode and write done. Logs the per-stage times; Err lists a failure.
    pub fn finish(&mut self, p: Option<&Presenter>) -> Result<(), String> {
        self.finish_r(p.map(|p| &p.renderer))
    }

    pub fn finish_r(&mut self, p: Option<&Renderer>) -> Result<(), String> {
        let mut res = Ok(());
        if !self.sync {
            if let Some(p) = p {
                match p.readback_collect(&mut self.ring, true) {
                    Ok(d) => {
                        if let Err(e) = self.send(d) {
                            res = Err(e);
                        }
                    }
                    Err(e) => res = Err(e),
                }
            } else if self.ring.in_flight() > 0 {
                res = Err(format!("{} frames still in the readback ring with no renderer", self.ring.in_flight()));
            }
            self.tx = None;
            for w in self.workers.drain(..) {
                let _ = w.join();
            }
        }
        let s = self.stats.lock().unwrap();
        if let Some(e) = s.errors.first() {
            res = Err(format!("{} write errors, first: {e}", s.errors.len()));
        }
        let span = self.first_capture.zip(self.last_capture).map_or(0.0, |(a, b)| (b - a).as_secs_f64());
        let fps = if span > 0.0 { (self.captured.saturating_sub(1)) as f64 / span } else { 0.0 };
        let (enc, wr) = if self.sync { (&self.sync_encode, &self.sync_write) } else { (&s.encode, &s.write) };
        self.summary = format!(
            "timing: {} frames {:?} {}x{}; {:.1} captures/s; {}; {}; {}; {}; {}; {}; {}; ring full waits {}; {:.1} MB written",
            self.captured,
            self.format,
            self.pipe.map_or_else(|| p.map_or(0, |p| p.width), |d| d.0),
            self.pipe.map_or_else(|| p.map_or(0, |p| p.height), |d| d.1),
            fps,
            self.render.line("render"),
            if self.sync { self.sync_readback.line("readback (sync)") } else { self.submit.line("readback submit") },
            self.collect.line("readback collect"),
            self.queue_wait.line("queue wait"),
            enc.line("encode"),
            wr.line("write"),
            self.pace.line("capture pace"),
            self.ring.full_waits,
            if self.sync { 0.0 } else { s.bytes as f64 / 1e6 },
        );
        log(&self.summary);
        if self.pipe.is_some() {
            // the clip's per-stage means (per captured frame): readback = submit + collect on the game thread, pipe =
            // the writer's write into the encoder, encode backpressure = the game thread's wait for queue room
            let n = self.captured.max(1) as f64;
            let collect_total: f64 = self.collect.v.iter().map(|&x| x as f64).sum::<f64>() / 1e3 + 0.0; // an empty sum is -0.0
            self.stages = format!(
                "render {:.2} ms, readback {:.2} ms (submit {:.2} + collect {:.2}), pipe {:.2} ms, encode backpressure {:.2} ms (queue wait; ring full waits {}) per frame",
                self.render.mean_ms(),
                self.submit.mean_ms() + collect_total / n,
                self.submit.mean_ms(),
                collect_total / n,
                s.write.mean_ms(),
                self.queue_wait.v.iter().map(|&x| x as f64).sum::<f64>() / 1e3 / n + 0.0,
                self.ring.full_waits,
            );
        }
        drop(s);
        if let Err(e) = &res {
            self.failed = Some(e.clone());
        }
        res
    }
}

thread_local! {
    /// The run's pipeline (the presenter's thread), made at the first capture.
    static DUMP: std::cell::RefCell<Option<Dump>> = const { std::cell::RefCell::new(None) };
}

/// Capture the EFB as frame `n` into `dir` (see [`Dump::capture`]).
pub fn capture(p: &mut Presenter, dir: &Path, n: u32) -> Result<(), String> {
    DUMP.with(|d| d.borrow_mut().get_or_insert_with(|| Dump::new(dir.to_path_buf())).capture(p, n))
}

/// After a present with no capture: pass finished readbacks on.
pub fn pump(p: &Presenter) -> Result<(), String> {
    DUMP.with(|d| d.borrow_mut().as_mut().map_or(Ok(()), |d| d.pump(p)))
}

/// The end of the run: wait for every frame (see [`Dump::finish`]). Ok when no dump ran.
pub fn finish(p: Option<&Presenter>) -> Result<(), String> {
    DUMP.with(|d| d.borrow_mut().take().map_or(Ok(()), |mut d| d.finish(p)))
}

/// Frame numbers with this bit set are menu presents (`MELEE_FRAME_DUMP_MENUS`): file `m<n>.<ext>`.
pub const MENU_BIT: u32 = 0x8000_0000;

/// File stem of frame `n`: `00123` for a game frame, `m000123` for a menu present.
pub fn frame_stem(n: u32) -> String {
    if n & MENU_BIT != 0 { format!("m{:06}", n & !MENU_BIT) } else { format!("{n:05}") }
}

/// Whether a present with no match running is captured (`MELEE_FRAME_DUMP_MENUS=1`) and, if so, whether present
/// number `k` (1-based) passes `every` and `range`.
pub fn menu_present_wanted(on: bool, k: u32, every: u32, range: Option<(u32, u32)>) -> bool {
    on && k >= 1 && k % every.max(1) == 0 && range.map_or(true, |(a, b)| k >= a && k <= b)
}

fn write_file(dir: &Path, n: u32, format: Format, b: &[u8]) -> Result<(), String> {
    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let path = dir.join(format!("{}.{}", frame_stem(n), format.ext()));
    std::fs::write(&path, b).map_err(|e| format!("{}: {e}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn menu_numbering_and_opt_in() {
        assert_eq!(frame_stem(123), "00123");
        assert_eq!(frame_stem(MENU_BIT | 7), "m000007");
        assert!(!menu_present_wanted(false, 1, 1, None));
        assert!(menu_present_wanted(true, 1, 1, None));
        assert!(!menu_present_wanted(true, 3, 2, None));
        assert!(menu_present_wanted(true, 4, 2, Some((2, 4))));
        assert!(!menu_present_wanted(true, 5, 1, Some((2, 4))));
    }

    #[test]
    fn formats_parse() {
        assert_eq!(Format::parse(None), Ok(Format::Png));
        assert_eq!(Format::parse(Some(" QOI ")), Ok(Format::Qoi));
        assert_eq!(Format::parse(Some("png-best")), Ok(Format::PngBest));
        assert!(Format::parse(Some("jpeg")).is_err());
    }

    /// A small QOI decoder, enough to check the encoder round-trips.
    fn decode_qoi(b: &[u8]) -> (u32, u32, Vec<u8>) {
        let w = u32::from_be_bytes(b[4..8].try_into().unwrap());
        let h = u32::from_be_bytes(b[8..12].try_into().unwrap());
        let mut out = Vec::new();
        let mut index = [[0u8; 4]; 64];
        let mut px = [0u8, 0, 0, 255];
        let mut i = 14;
        while out.len() < (w * h * 4) as usize {
            let c = b[i];
            i += 1;
            let mut run = 1;
            match c {
                0xfe => {
                    px[..3].copy_from_slice(&b[i..i + 3]);
                    i += 3;
                }
                0xff => {
                    px.copy_from_slice(&b[i..i + 4]);
                    i += 4;
                }
                _ => match c >> 6 {
                    0 => px = index[c as usize],
                    1 => {
                        px[0] = px[0].wrapping_add(((c >> 4) & 3).wrapping_sub(2));
                        px[1] = px[1].wrapping_add(((c >> 2) & 3).wrapping_sub(2));
                        px[2] = px[2].wrapping_add((c & 3).wrapping_sub(2));
                    }
                    2 => {
                        let dg = (c & 0x3f).wrapping_sub(32);
                        let d = b[i];
                        i += 1;
                        px[0] = px[0].wrapping_add(dg.wrapping_add((d >> 4).wrapping_sub(8)));
                        px[1] = px[1].wrapping_add(dg);
                        px[2] = px[2].wrapping_add(dg.wrapping_add((d & 15).wrapping_sub(8)));
                    }
                    _ => run = (c & 0x3f) as usize + 1,
                },
            }
            let h = (px[0] as usize * 3 + px[1] as usize * 5 + px[2] as usize * 7 + px[3] as usize * 11) % 64;
            index[h] = px;
            for _ in 0..run {
                out.extend_from_slice(&px);
            }
        }
        assert_eq!(&b[b.len() - 8..], &[0, 0, 0, 0, 0, 0, 0, 1]);
        (w, h, out)
    }

    #[test]
    fn qoi_round_trips() {
        let (w, h) = (37u32, 23u32);
        let mut px = Vec::new();
        for y in 0..h {
            for x in 0..w {
                // runs, small diffs, luma diffs, big jumps and alpha changes
                let v = if x < 10 { [0, 255, 0, 255] } else { [(x * 7) as u8, (y * 3 + x) as u8, (x ^ y) as u8 * 40, if x % 13 == 0 { 128 } else { 255 }] };
                px.extend_from_slice(&v);
            }
        }
        let b = encode_qoi(w, h, &px);
        assert_eq!(&b[..4], b"qoif");
        assert_eq!(decode_qoi(&b), (w, h, px));
    }

    /// `cargo test -p melee --bin melee png_speed -- --ignored --nocapture`: PNG settings on a flat-colour 2560x1920 frame.
    #[test]
    #[ignore]
    fn png_speed() {
        let (w, h) = (2560u32, 1920u32);
        let mut px = [0u8, 255, 0, 255].repeat((w * h) as usize);
        for (i, (x0, y0)) in [(300u32, 600u32), (900, 650), (1500, 620), (2100, 640)].iter().enumerate() {
            for y in *y0..y0 + 700 {
                for x in *x0..x0 + 250 + (y % 37) * (i as u32 + 1) {
                    let o = ((y * w + x) * 4) as usize;
                    px[o..o + 3].copy_from_slice(&[0x11, 0x11, 0x11]);
                }
            }
        }
        for (c, f) in [(png::Compression::Fastest, png::Filter::NoFilter), (png::Compression::Fastest, png::Filter::Sub), (png::Compression::Fastest, png::Filter::Up), (png::Compression::Fast, png::Filter::Sub), (png::Compression::Fast, png::Filter::Up), (png::Compression::Balanced, png::Filter::Adaptive)] {
            let t = Instant::now();
            let mut out = Vec::new();
            {
                let mut e = png::Encoder::new(&mut out, w, h);
                e.set_color(png::ColorType::Rgba);
                e.set_depth(png::BitDepth::Eight);
                e.set_compression(c);
                e.set_filter(f);
                e.write_header().unwrap().write_image_data(&px).unwrap();
            }
            eprintln!("{c:?} {f:?}: {:.2} ms, {} KB", t.elapsed().as_secs_f64() * 1e3, out.len() / 1024);
        }
        let t = Instant::now();
        let q = encode_qoi(w, h, &px);
        eprintln!("qoi: {:.2} ms, {} KB", t.elapsed().as_secs_f64() * 1e3, q.len() / 1024);
    }

    #[test]
    fn fast_png_is_a_png() {
        let px = [0u8, 255, 0, 255].repeat(64 * 48);
        let b = encode_png(64, 48, &px, true).unwrap();
        let mut r = png::Decoder::new(std::io::Cursor::new(b)).read_info().unwrap();
        let mut buf = vec![0; r.output_buffer_size().unwrap()];
        r.next_frame(&mut buf).unwrap();
        assert_eq!(buf, px);
    }
}
