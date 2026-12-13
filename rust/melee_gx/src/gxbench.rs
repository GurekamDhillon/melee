//! Decode-side CPU benchmark (bench only; nothing calls it unless asked): captures the decode thread's jobs for a
//! run of frames (the FIFO bytes, their handle tables, the frame ends) with the decoder's state at the first one, then
//! replays them on one thread, as often as asked, through the same steps the `gx decode` thread takes
//! (`GxState::process`, `take_draws`, `PipeFactory::warm`, `pack_with`) and the `gx frame drop` thread's
//! `Recycle::take_back`. No GPU, no other thread, the same input every time: a renderer change's decode cost is read
//! to a few percent on a busy machine, where a whole replay's process time swings by 10-20 %.
//!
//! `slpcheck --gx-bench N` captures N match frames and prints the per-frame times.

use crate::resources::Resources;
use crate::state::GxState;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::sync::Mutex;

pub(crate) enum BenchJob {
    Process(Vec<u8>, Resources, bool),
    EndUnshown,
    End,
}

#[derive(Default)]
pub(crate) struct Capture {
    pub start: Option<GxState>,
    pub jobs: Vec<BenchJob>,
    pub frames: usize,
}

/// Frames still to capture; 0: not capturing.
pub(crate) static WANT: AtomicUsize = AtomicUsize::new(0);
pub(crate) static CAP: Mutex<Option<Capture>> = Mutex::new(None);

/// Capture the next `frames` frames the decode thread closes (from the next frame start on).
pub fn capture(frames: usize) {
    *CAP.lock().unwrap() = Some(Capture::default());
    WANT.store(frames, Relaxed);
}

/// Whether a capture is running (cheap: the decode thread checks it per job).
#[inline]
pub(crate) fn on() -> bool {
    WANT.load(Relaxed) != 0
}

/// Decode thread: a job (called before it runs; `st` is the state it runs on).
pub(crate) fn job(st: &GxState, j: impl FnOnce() -> BenchJob, frame_start: bool) {
    let mut g = CAP.lock().unwrap();
    let Some(c) = g.as_mut() else { return };
    if c.start.is_none() {
        if !frame_start {
            return;
        }
        c.start = Some(st.clone());
    }
    let j = j();
    let end = matches!(j, BenchJob::End | BenchJob::EndUnshown);
    c.jobs.push(j);
    if end && matches!(c.jobs.last(), Some(BenchJob::End)) {
        c.frames += 1;
        WANT.fetch_sub(1, Relaxed);
    }
}

/// The calling thread's cycles so far (QueryThreadCycleTime; 0 elsewhere).
fn thread_cycles() -> u64 {
    #[cfg(windows)]
    {
        unsafe extern "system" {
            fn QueryThreadCycleTime(h: *mut core::ffi::c_void, c: *mut u64) -> i32;
        }
        let mut c = 0u64;
        // SAFETY: the current-thread pseudo handle and a valid out pointer
        unsafe { QueryThreadCycleTime(-2isize as *mut core::ffi::c_void, &mut c) };
        c
    }
    #[cfg(not(windows))]
    0
}

/// Per-iteration totals over the captured frames, in ms per frame: (process, end = take + warm + pack, take_back) by the
/// wall clock, and the thread's own cycles for the whole iteration, millions per frame (TSC cycles the thread ran: no
/// time it was preempted, steadier on a busy machine; 0 where unsupported).
pub fn run(f: Option<&std::sync::Arc<crate::render::PipeFactory>>, iters: usize) -> Option<(usize, Vec<(f64, f64, f64, f64)>)> {
    let cap = CAP.lock().unwrap().take()?;
    let start = cap.start?;
    let n = cap.frames.max(1);
    let mut out = Vec::new();
    for _ in 0..iters {
        let mut st = start.clone();
        let (mut tp, mut te, mut tb) = (0f64, 0f64, 0f64);
        let c0 = thread_cycles();
        for j in &cap.jobs {
            match j {
                BenchJob::Process(buf, res, state_only) => {
                    let t = std::time::Instant::now();
                    if let Some(f) = f {
                        if st.spares.bytes.len() < crate::api::SPARE_LOW || st.spares.ubytes.len() < crate::api::SPARE_LOW || st.spares.idx.len() < crate::api::SPARE_LOW / 2 {
                            f.recycle.take_spares(&mut st.spares, crate::api::SPARE_TOP, crate::api::SPARE_TOP / 2);
                        }
                    }
                    st.state_only = *state_only;
                    st.process(buf, res);
                    st.state_only = false;
                    tp += t.elapsed().as_secs_f64();
                }
                BenchJob::EndUnshown => {
                    st.warnings.clear();
                    st.end_unshown_frame();
                }
                BenchJob::End => {
                    let t = std::time::Instant::now();
                    st.warnings.clear();
                    if let Some(f) = f {
                        if st.spares.list.is_none() {
                            st.spares.list = f.recycle.take_list(st.draws_hint + st.draws_hint / 8);
                        }
                    }
                    let draws = st.take_draws();
                    let packed = match f {
                        Some(f) => {
                            f.warm(&draws);
                            crate::render::pack_with(&draws, f.recycle.take_pack())
                        }
                        None => crate::render::pack(&draws),
                    };
                    te += t.elapsed().as_secs_f64();
                    let t = std::time::Instant::now();
                    match f {
                        Some(f) => {
                            f.recycle.take_back(draws);
                            f.recycle.put_pack(packed.into_bufs());
                        }
                        None => drop((draws, packed)),
                    }
                    tb += t.elapsed().as_secs_f64();
                }
            }
        }
        let k = 1e3 / n as f64;
        let c = thread_cycles().saturating_sub(c0) as f64 / 1e9;
        out.push((tp * k, te * k, tb * k, c * k));
    }
    Some((n, out))
}
