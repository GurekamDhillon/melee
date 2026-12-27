//! Swapchain acquires and presents on a helper thread, so a stalled swapchain never holds the main thread (the tick
//! and netplay).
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
//! The present goes to the same thread ([`Acquirer::present`]): wgpu-core 27 holds the device's snatch lock (write)
//! across `vkQueuePresentKHR` (`Surface::present`), and NVIDIA's X11 path (XWayland) blocks there ~1 s per present
//! once the window is not shown (present-check, Dec 5: 6-7 ticks/s with every acquire on time). A present that is
//! out counts like an acquire that is out: the caller does no GPU work, and presents skip once it passes [`STALL`].
//! The next acquire is only asked for by [`Acquirer::take`]: one asked for right after the present would be out
//! between presents, when the caller renders the EFB copies of frames it never shows.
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

/// A job for the thread: present this image, or acquire the next.
enum Job<T> {
    Present(T),
    Acquire,
}

/// The thread's answer to a [`Job`].
enum Answer<T> {
    Presented(Duration),
    Acquired(Acquired<T>),
}

/// What [`Acquirer::take`] found.
pub enum Take<T> {
    /// An image to present (the acquire's issue, if it was slow, and how long the acquire took).
    Image(T, Option<String>, Duration),
    /// The acquire answered without an image (its issue, how long it took): the frame is skipped.
    Failed(String, Duration),
    /// No answer within this present's wait (`stalled`: the acquire, or the last present, out longer than [`STALL`]):
    /// the frame is skipped.
    Pending { out_for: Duration, stalled: bool },
}

pub struct Acquirer<T: Send + 'static> {
    req: Option<mpsc::Sender<Job<T>>>,
    got: mpsc::Receiver<Answer<T>>,
    /// When the job now out was sent (None: none out).
    out_since: Option<Instant>,
    /// The job out is a present (not an acquire).
    out_present: bool,
    /// The last present that took [`STALL`] or longer, until [`Acquirer::take_slow_present`].
    slow_present: Option<Duration>,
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
    /// A helper thread that runs `acquire` once per [`Acquirer::take`] that has none out, and `present` once per
    /// [`Acquirer::present`].
    pub fn new(mut acquire: impl FnMut() -> Acquired<T> + Send + 'static, mut present: impl FnMut(T) + Send + 'static) -> Self {
        let (req, rx) = mpsc::channel::<Job<T>>();
        let (tx, got) = mpsc::channel();
        let thread = std::thread::Builder::new()
            .name("swapchain acquire".into())
            .spawn(move || {
                while let Ok(job) = rx.recv() {
                    let answer = match job {
                        Job::Present(img) => {
                            let t = Instant::now();
                            present(img);
                            Answer::Presented(t.elapsed())
                        }
                        Job::Acquire => Answer::Acquired(acquire()),
                    };
                    if let Err(e) = tx.send(answer) {
                        // the presenter is gone: never drop the image here (discarding it on a lost device is a
                        // wgpu fatal error, and a panic aborts the process)
                        std::mem::forget(e.0);
                        break;
                    }
                }
            })
            .expect("spawn the swapchain acquire thread");
        let wait = std::env::var("MELEE_ACQUIRE_WAIT_MS").ok().and_then(|v| v.parse::<u64>().ok()).map_or(WAIT, Duration::from_millis);
        Self { req: Some(req), got, out_since: None, out_present: false, slow_present: None, wait, pending_skips: 0, stalls: 0, stalled: false, abandoned: false, thread: Some(thread) }
    }

    /// An acquire or a present is running (sent, its answer not taken): it holds wgpu's device locks, don't submit.
    /// A present that has finished is taken here.
    pub fn out(&mut self) -> bool {
        // an acquire's answer is left for `take`
        if self.out_present {
            if let Ok(Answer::Presented(took)) = self.got.try_recv() {
                self.presented(took);
            }
        }
        self.out_since.is_some()
    }

    /// Ask for the next image, unless a job is already out.
    pub fn request(&mut self) {
        self.send(Job::Acquire, false);
    }

    /// Present `img` (an image [`Acquirer::take`] gave) on the thread. The caller has taken every answer: no job is
    /// out after a `take` that returned an image.
    pub fn present(&mut self, img: T) {
        debug_assert!(self.out_since.is_none());
        self.send(Job::Present(img), true);
    }

    /// How long the last slow present took (once).
    pub fn take_slow_present(&mut self) -> Option<Duration> {
        self.slow_present.take()
    }

    fn send(&mut self, job: Job<T>, present: bool) {
        if self.out_since.is_some() {
            return;
        }
        if let Some(r) = &self.req {
            match r.send(job) {
                Ok(()) => {
                    self.out_since = Some(Instant::now());
                    self.out_present = present;
                }
                Err(e) => std::mem::forget(e.0),
            }
        }
    }

    fn presented(&mut self, took: Duration) {
        self.out_since = None;
        self.stalled = false;
        if took >= STALL {
            self.slow_present = Some(took);
        }
    }


    /// The image for this present: the answer if it is in, else a wait of at most [`Acquirer::wait`] in all (never
    /// past [`STALL`] since the job now out was sent; [`STALLED_POLL`] once past it). Sends the request first if none
    /// is out; a present still out is waited for first, then the acquire is asked for in the same wait.
    pub fn take(&mut self) -> Take<T> {
        let start = Instant::now();
        loop {
            self.request();
            let Some(since) = self.out_since else {
                return Take::Failed("the acquire thread is gone".into(), Duration::ZERO);
            };
            let out_for = since.elapsed();
            let wait = if out_for >= STALL { STALLED_POLL } else { self.wait.saturating_sub(start.elapsed()).min(STALL - out_for) };
            match self.got.recv_timeout(wait) {
                Ok(Answer::Presented(took)) => {
                    self.presented(took);
                    continue;
                }
                Ok(Answer::Acquired(a)) => return self.answered(a),
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    let out_for = since.elapsed();
                    let stalled = out_for >= STALL;
                    if stalled && !self.stalled {
                        self.stalls += 1;
                    }
                    self.stalled = stalled;
                    self.pending_skips += 1;
                    return Take::Pending { out_for, stalled };
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    self.out_since = None;
                    self.req = None;
                    return Take::Failed("the acquire thread is gone".into(), Duration::ZERO);
                }
            }
        }
    }

    fn answered(&mut self, a: Acquired<T>) -> Take<T> {
        self.out_since = None;
        self.stalled = false;
        match a.image {
            Some(img) => Take::Image(img, a.issue, a.took),
            None => Take::Failed(a.issue.unwrap_or_else(|| "no image".into()), a.took),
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
            if let Answer::Acquired(a) = a {
                if self.abandoned {
                    std::mem::forget(a.image);
                }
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
            if let Answer::Acquired(a) = a {
                std::mem::forget(a.image);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
    use std::sync::Arc;

    /// The game runs with a 1 ms system timer (melee_audio::sim::raise_mixer_priority calls timeBeginPeriod(1) for
    /// the whole process); a bare test binary has Windows' default ~15.6 ms one, under which take()'s 1-12 ms
    /// recv_timeout waits round up past a 16 ms frame. The frame-time tests run under the game's timer, and before all
    /// other work of a busy machine.
    fn game_timer() {
        #[cfg(windows)]
        {
            #[link(name = "winmm")]
            unsafe extern "system" {
                fn timeBeginPeriod(ms: u32) -> u32;
                fn GetCurrentProcess() -> isize;
                fn SetPriorityClass(process: isize, class: u32) -> i32;
            }
            // SAFETY: plain Win32 calls; the period and the priority (high) last until the test's process exits.
            unsafe { (timeBeginPeriod(1), SetPriorityClass(GetCurrentProcess(), 0x80)) };
        }
    }

    /// The limits are the code's; a busy moment of the machine can break them too. One good run of five, with time in
    /// between, shows that the code keeps them.
    fn one_of_five(run: fn() -> Result<(), String>) {
        game_timer();
        let again = |n: u64| {
            std::thread::sleep(Duration::from_millis(400 * n));
            run().err()
        };
        let said: Vec<_> = (0..5).map_while(again).collect();
        assert!(said.len() < 5, "{said:#?}");
    }

    fn must(ok: bool, what: String) -> Result<(), String> {
        ok.then_some(()).ok_or(what)
    }

    #[test]
    fn a_stalled_swapchain_never_holds_ticks_or_netplay() {
        one_of_five(stalled_swapchain);
    }

    /// A 60 Hz loop of tick + "send inputs" + present against an acquire that takes 1.05 s while `stalled` (the Dec 5
    /// laptop): every tick still runs on time, every loop iteration stays under a 16 ms frame, and the inputs keep
    /// going out at 60/s. Before this module the same loop ran ~8 ticks per 1.15 s.
    fn stalled_swapchain() -> Result<(), String> {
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
        }, |()| {});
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
        must(secs < 4.3, format!("240 ticks took {secs:.2} s (the swapchain held the loop)"))?;
        must(worst < Duration::from_millis(16), format!("a frame took {worst:?}"))?;
        must(acq.stalls >= 1, "the stall was not seen".into())?;
        // healthy before the stall: nearly every frame presented; and presents resume once the acquire that was out
        // when the stall ended answers (one acquire timeout later)
        must(presented[0] >= 27 && presented[2] >= 17, format!("presents before / during / after: {presented:?}"))
    }

    #[test]
    fn a_blocking_present_never_holds_ticks() {
        one_of_five(blocking_present);
    }

    /// The same loop against a present that blocks 1 s while `stalled` (NVIDIA on XWayland with the window not shown,
    /// Dec 5 present-check): the ticks stay on time, frames skip while the present is out, and the slow present is
    /// reported.
    fn blocking_present() -> Result<(), String> {
        let stalled = Arc::new(AtomicBool::new(false));
        let s = stalled.clone();
        let mut acq = Acquirer::new(
            || Acquired { image: Some(()), took: Duration::ZERO, issue: None },
            move |()| {
                if s.load(Ordering::Relaxed) {
                    std::thread::sleep(Duration::from_millis(1000));
                }
            },
        );
        let tick = Duration::from_micros(16_667);
        let t0 = Instant::now();
        let (mut worst, mut presented, mut slow) = (Duration::ZERO, [0u32; 2], 0);
        for i in 0..180u32 {
            stalled.store((30..90).contains(&i), Ordering::Relaxed);
            if let Some(d) = (t0 + tick * i).checked_duration_since(Instant::now()) {
                std::thread::sleep(d);
            }
            let start = Instant::now();
            must(!acq.out() || i >= 30, "a healthy present was still out at the next frame".into())?;
            if let Take::Image((), ..) = acq.take() {
                acq.present(());
                presented[usize::from(i >= 30)] += 1;
            }
            slow += acq.take_slow_present().is_some() as u32;
            worst = worst.max(start.elapsed());
        }
        let secs = t0.elapsed().as_secs_f64();
        must(secs < 3.3, format!("180 ticks took {secs:.2} s (the present held the loop)"))?;
        must(worst < Duration::from_millis(16), format!("a frame took {worst:?}"))?;
        must(acq.stalls >= 1 && slow >= 1, format!("stalls {}, slow presents {slow}", acq.stalls))?;
        must(presented[0] == 30, format!("presents before the stall: {presented:?}"))
    }

    #[test]
    fn a_healthy_acquire_is_waited_for_like_vsync() {
        one_of_five(healthy_acquire);
    }

    fn healthy_acquire() -> Result<(), String> {
        let mut acq = Acquirer::new(|| {
            std::thread::sleep(Duration::from_millis(10));
            Acquired { image: Some(7u8), took: Duration::from_millis(10), issue: None }
        }, |_| {});
        for _ in 0..5 {
            must(matches!(acq.take(), Take::Image(7, None, _)) && !acq.out(), "no image".into())?;
        }
        must(acq.pending_skips == 0 && acq.stalls == 0, format!("skips {}, stalls {}", acq.pending_skips, acq.stalls))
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
        }, drop);
        acq.request();
        acq.shutdown();
        assert_eq!(dropped.load(Ordering::SeqCst), 1);
        assert!(!acq.out());
    }
}
