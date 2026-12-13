//! GPU time of each frame's EFB passes (`MELEE_GX_GPUTIME=1`, benchmarks only).
//!
//! The device asks for `TIMESTAMP_QUERY` only when this is on (and the adapter has it). `draw_prepared` then writes a
//! timestamp at the start of its first EFB pass and at the end of its last one, resolves them into a slot of a small
//! readback ring and maps it; a later frame reads it. Waiting for a slot that the GPU has not finished yet stalls the
//! CPU, so CPU timings are taken in runs with this off. The draws, their order and every pixel are unchanged.
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, Mutex, OnceLock};

const RING: usize = 4;

pub fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("MELEE_GX_GPUTIME").is_some_and(|v| v != "0"))
}

struct Slot {
    resolve: wgpu::Buffer,
    read: wgpu::Buffer,
    ready: Arc<AtomicBool>,
    busy: bool,
}

pub struct GpuTimer {
    pub set: wgpu::QuerySet,
    slots: Vec<Slot>,
    next: usize,
    period_ns: f32,
}

/// Frame GPU times in ms, in frame order (read with [`take_times`]).
static TIMES: Mutex<Vec<f32>> = Mutex::new(Vec::new());

pub fn take_times() -> Vec<f32> {
    std::mem::take(&mut *TIMES.lock().unwrap())
}

impl GpuTimer {
    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue) -> Option<Self> {
        if !on() || !device.features().contains(wgpu::Features::TIMESTAMP_QUERY) {
            return None;
        }
        let set = device.create_query_set(&wgpu::QuerySetDescriptor { label: Some("gputime"), ty: wgpu::QueryType::Timestamp, count: 2 });
        let slots = (0..RING)
            .map(|_| Slot {
                resolve: device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("gputime resolve"),
                    size: 16,
                    usage: wgpu::BufferUsages::QUERY_RESOLVE | wgpu::BufferUsages::COPY_SRC,
                    mapped_at_creation: false,
                }),
                read: device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("gputime read"),
                    size: 16,
                    usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                }),
                ready: Arc::new(AtomicBool::new(false)),
                busy: false,
            })
            .collect();
        Some(GpuTimer { set, slots, next: 0, period_ns: queue.get_timestamp_period() })
    }

    fn collect(&mut self, i: usize) {
        let s = &mut self.slots[i];
        if !s.busy {
            return;
        }
        {
            let v = s.read.slice(..).get_mapped_range();
            let a = u64::from_le_bytes(v[0..8].try_into().unwrap());
            let b = u64::from_le_bytes(v[8..16].try_into().unwrap());
            TIMES.lock().unwrap().push(b.saturating_sub(a) as f32 * self.period_ns / 1e6);
        }
        s.read.unmap();
        s.busy = false;
        s.ready.store(false, Relaxed);
    }

    /// Before recording a frame: the slot it will use is free (its earlier result read, waiting for it if needed).
    pub fn begin(&mut self, device: &wgpu::Device) -> usize {
        let _ = device.poll(wgpu::PollType::Poll);
        for i in 0..RING {
            if self.slots[i].busy && self.slots[i].ready.load(Relaxed) {
                self.collect(i);
            }
        }
        let i = self.next;
        while self.slots[i].busy && !self.slots[i].ready.load(Relaxed) {
            let _ = device.poll(wgpu::PollType::wait_indefinitely());
        }
        self.collect(i);
        i
    }

    /// After the frame's passes, before submit.
    pub fn resolve(&self, enc: &mut wgpu::CommandEncoder, i: usize) {
        let s = &self.slots[i];
        enc.resolve_query_set(&self.set, 0..2, &s.resolve, 0);
        enc.copy_buffer_to_buffer(&s.resolve, 0, &s.read, 0, 16);
    }

    /// After submit.
    pub fn submitted(&mut self, i: usize) {
        let s = &mut self.slots[i];
        let r = s.ready.clone();
        s.read.slice(..).map_async(wgpu::MapMode::Read, move |res| r.store(res.is_ok(), Relaxed));
        s.busy = true;
        self.next = (i + 1) % RING;
    }
}

/// Summary line: n, mean, p50, p99, max (ms).
pub fn summary(v: &[f32]) -> String {
    if v.is_empty() {
        return "gpu_ms n=0 (no TIMESTAMP_QUERY or MELEE_GX_GPUTIME off)".into();
    }
    let mut s = v.to_vec();
    s.sort_by(|a, b| a.total_cmp(b));
    let q = |p: f64| s[((s.len() - 1) as f64 * p).round() as usize];
    let mean = s.iter().map(|&x| x as f64).sum::<f64>() / s.len() as f64;
    format!("gpu_ms n={} mean {:.3} p50 {:.3} p99 {:.3} max {:.3}", s.len(), mean, q(0.5), q(0.99), s[s.len() - 1])
}
