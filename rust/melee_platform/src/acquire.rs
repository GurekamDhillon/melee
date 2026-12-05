//! Swapchain acquires on a helper thread, so a stalled swapchain never holds the main thread (the tick and netplay).
//!
//! wgpu 27 waits up to 1 s in `Surface::get_current_texture` (wgpu-core `FRAME_TIMEOUT_MS`, not configurable). On the
//! owner's Hyprland laptop (Dec 5 ladder run) every acquire timed out after ~1.05 s once the iGPU hung: the main loop ran
//! 8-9 ticks per 1.15 s, so the Slippi peer saw us fall seconds behind ("1000+ ping"). Here the acquire runs on
//! [`Acquirer`]'s thread; a present waits for its image at most [`Acquirer::wait`] (normal vsync back-pressure), and once
//! an acquire has been out longer than [`STALL`] a present only polls for it. A present that has no image is skipped.
//! Presentation only: the ticks never wait on the swapchain.
//!
//! The image is taken before the present does any GPU work, never ahead of time: wgpu-core 27 holds the device's fence
//! lock for the whole acquire (`Surface::get_current_texture`) and `Queue::submit` takes that lock, so a submit made
//! while an acquire is out waits for it (a first version acquired ahead on this thread and moved the stall into the
//! draw: p99 90 ms in a hidden Hyprland pair). The caller submits nothing while [`Acquirer::out`].
//!
//! Generic over the acquire itself (`T` is the image) so the scheduling is tested without a GPU.
use std::sync::mpsc;
use std::time::{Duration, Instant};

/// An acquire out longer than this is a stall: presents stop waiting for it (they skip until it answers).
pub const STALL: Duration = Duration::from_millis(50);

/// Default longest wait of one present for an acquire under [`STALL`]: the vsync back-pressure a present used to take
/// inside the acquire, kept under a 16 ms frame with the tick's own time. The next image is requested right after a
/// present, so a healthy acquire has had a whole frame and is in by then. `MELEE_ACQUIRE_WAIT_MS` overrides it.
pub const WAIT: Duration = Duration::from_millis(12);

/// While stalled, a present waits this long for the answer instead of returning at once: a decoupled (uncapped) loop
/// would otherwise spin a core on skipped presents. Well under a tick.
const STALLED_POLL: Duration = Duration::from_millis(1);

/// One acquire's answer: the image (None: failed) and, for a failed or slow acquire, what happened.
pub struct Acquired<T> {
    pub image: Option<T>,
    pub took: Duration,
    pub issue: Option<String>,
}

/// What [`Acquirer::take`] found.
pub enum Take<T> {
    /// An image to present (the acquire's issue, if it was slow, and how long the acquire took).
    Image(T, Option<String>, Duration),
    /// The acquire answered without an image (its issue, how long it took): the frame is skipped.
    Failed(String, Duration),
    /// No answer within this present's wait (`stalled`: out longer than [`STALL`]): the frame is skipped.
    Pending { out_for: Duration, stalled: bool },
}

pub struct Acquirer<T: Send + 'static> {
    req: Option<mpsc::Sender<()>>,
    got: mpsc::Receiver<Acquired<T>>,
    /// When the request now out was sent (None: none out).
    out_since: Option<Instant>,
    /// Longest wait of one present for an acquire under [`STALL`].
    pub wait: Duration,
    /// Presents skipped because the acquire had not answered, and the stalls (acquires out past [`STALL`]).
    pub pending_skips: u64,
    pub stalls: u64,
    stalled: bool,
    /// [`Acquirer::abandon`] was called: answers that come in later are forgotten too.
    abandoned: bool,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl<T: Send + 'static> Drop for Acquirer<T> {
    fn drop(&mut self) {
        self.shutdown();
    }
}

impl<T: Send + 'static> Acquirer<T> {
    /// A helper thread that runs `acquire` once per request.
    pub fn new(mut acquire: impl FnMut() -> Acquired<T> + Send + 'static) -> Self {
        let (req, rx) = mpsc::channel::<()>();
        let (tx, got) = mpsc::channel();
        let thread = std::thread::Builder::new()
            .name("swapchain acquire".into())
            .spawn(move || {
                while rx.recv().is_ok() {
                    if let Err(e) = tx.send(acquire()) {
                        // the presenter is gone: never drop the image here (discarding it on a lost device is a
                        // wgpu fatal error, and a panic aborts the process)
                        std::mem::forget(e.0);
                        break;
                    }
                }
            })
            .expect("spawn the swapchain acquire thread");
        let wait = std::env::var("MELEE_ACQUIRE_WAIT_MS").ok().and_then(|v| v.parse::<u64>().ok()).map_or(WAIT, Duration::from_millis);
        Self { req: Some(req), got, out_since: None, wait, pending_skips: 0, stalls: 0, stalled: false, abandoned: false, thread: Some(thread) }
    }

    /// An acquire is running (asked for, its answer not taken): the device's fence lock is held, don't submit.
    pub fn out(&self) -> bool {
        self.out_since.is_some()
    }

    /// Ask for the next image, unless a request is already out.
    pub fn request(&mut self) {
        if self.out_since.is_some() {
            return;
        }
        if let Some(r) = &self.req {
            if r.send(()).is_ok() {
                self.out_since = Some(Instant::now());
            }
        }
    }

    /// The image for this present: the answer if it is in, else a wait of at most [`Acquirer::wait`] (never past
    /// [`STALL`] since the request; [`STALLED_POLL`] once past it). Sends the request first if none is out.
    pub fn take(&mut self) -> Take<T> {
        self.request();
        let Some(since) = self.out_since else {
            return Take::Failed("the acquire thread is gone".into(), Duration::ZERO);
        };
        let out_for = since.elapsed();
        let wait = if out_for >= STALL { STALLED_POLL } else { self.wait.min(STALL - out_for) };
        match self.got.recv_timeout(wait) {
            Ok(a) => {
                self.out_since = None;
                self.stalled = false;
                match a.image {
                    Some(img) => Take::Image(img, a.issue, a.took),
                    None => Take::Failed(a.issue.unwrap_or_else(|| "no image".into()), a.took),
                }
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {
                let out_for = since.elapsed();
                let stalled = out_for >= STALL;
                if stalled && !self.stalled {
                    self.stalls += 1;
                }
                self.stalled = stalled;
                self.pending_skips += 1;
                Take::Pending { out_for, stalled }
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                self.out_since = None;
                self.req = None;
                Take::Failed("the acquire thread is gone".into(), Duration::ZERO)
            }
        }
    }

    /// Stop the thread and wait for it (up to the acquire it is in): what it holds (the surface) is released before
    /// the caller goes on. Dropping the window's surface on this thread after the main thread closed the window
    /// crashed at exit (SIGSEGV in wgpu-hal's Vulkan `Surface::unconfigure`).
    pub fn shutdown(&mut self) {
        self.req = None;
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
        // the answers still in, before the caller releases the surface (wgpu-hal panics on a surface destroyed while
        // one of its images is out); after a lost device they are forgotten instead (a discard is fatal there)
        while let Ok(a) = self.got.try_recv() {
            if self.abandoned {
                std::mem::forget(a.image);
            }
        }
        self.out_since = None;
    }

    /// After a lost device: forget the answers that are in without dropping their images (wgpu's discard of an image
    /// of a lost device is a fatal error) and ask for no more.
    pub fn abandon(&mut self) {
        self.abandoned = true;
        self.req = None;
        self.out_since = None;
        while let Ok(a) = self.got.try_recv() {
            std::mem::forget(a.image);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
    use std::sync::Arc;

    /// A 60 Hz loop of tick + "send inputs" + present against an acquire that takes 1.05 s while `stalled` (the Dec 5
    /// laptop): every tick still runs on time, every loop iteration stays under a 16 ms frame, and the inputs keep
    /// going out at 60/s. Before this module the same loop ran ~8 ticks per 1.15 s.
    #[test]
    fn a_stalled_swapchain_never_holds_ticks_or_netplay() {
        let stalled = Arc::new(AtomicBool::new(false));
        let acquires = Arc::new(AtomicU64::new(0));
        let (s, n) = (stalled.clone(), acquires.clone());
        let mut acq = Acquirer::new(move || {
            n.fetch_add(1, Ordering::Relaxed);
            let t = Instant::now();
            if s.load(Ordering::Relaxed) {
                std::thread::sleep(Duration::from_millis(1050));
                Acquired { image: None, took: t.elapsed(), issue: Some("Timeout".into()) }
            } else {
                std::thread::sleep(Duration::from_millis(2));
                Acquired { image: Some(()), took: t.elapsed(), issue: None }
            }
        });
        let tick = Duration::from_micros(16_667);
        let t0 = Instant::now();
        let (mut ticks, mut sent, mut worst) = (0u32, 0u32, Duration::ZERO);
        let mut presented = [0u32; 3]; // before the stall, during it, in the last 0.33 s
        // 0.5 s healthy, 2.5 s stalled, 1 s healthy again
        for i in 0..240u32 {
            stalled.store((30..180).contains(&i), Ordering::Relaxed);
            let due = t0 + tick * i;
            if let Some(d) = due.checked_duration_since(Instant::now()) {
                std::thread::sleep(d);
            }
            let start = Instant::now();
            ticks += 1; // the sim tick
            sent += 1; // its inputs to the peer
            if let Take::Image((), ..) = acq.take() {
                presented[if i < 30 { 0 } else if i < 220 { 1 } else { 2 }] += 1;
            }
            worst = worst.max(start.elapsed());
        }
        let secs = t0.elapsed().as_secs_f64();
        assert_eq!(ticks, 240);
        assert_eq!(sent, ticks);
        assert!(secs < 4.3, "240 ticks took {secs:.2} s (the swapchain held the loop)");
        assert!(worst < Duration::from_millis(16), "a frame took {worst:?}");
        assert!(acq.stalls >= 1, "the stall was not seen");
        // healthy before the stall: nearly every frame presented; and presents resume once the acquire that was out
        // when the stall ended answers (one acquire timeout later)
        assert!(presented[0] >= 27 && presented[2] >= 17, "presents before / during / after: {presented:?}");
    }

    #[test]
    fn a_healthy_acquire_is_waited_for_like_vsync() {
        let mut acq = Acquirer::new(|| {
            std::thread::sleep(Duration::from_millis(10));
            Acquired { image: Some(7u8), took: Duration::from_millis(10), issue: None }
        });
        for _ in 0..5 {
            assert!(matches!(acq.take(), Take::Image(7, None, _)));
            assert!(!acq.out());
        }
        assert_eq!(acq.pending_skips, 0);
        assert_eq!(acq.stalls, 0);
    }

    /// Shutdown waits for the acquire in progress and drops its image before returning (the caller releases the surface
    /// next; the Dec 5 lane's first build crashed at exit when the order was the other way round).
    #[test]
    fn shutdown_returns_every_image_first() {
        struct Img(Arc<AtomicU64>);
        impl Drop for Img {
            fn drop(&mut self) {
                self.0.fetch_add(1, Ordering::SeqCst);
            }
        }
        let dropped = Arc::new(AtomicU64::new(0));
        let d = dropped.clone();
        let mut acq = Acquirer::new(move || {
            std::thread::sleep(Duration::from_millis(40));
            Acquired { image: Some(Img(d.clone())), took: Duration::from_millis(40), issue: None }
        });
        acq.request();
        acq.shutdown();
        assert_eq!(dropped.load(Ordering::SeqCst), 1);
        assert!(!acq.out());
    }
}
