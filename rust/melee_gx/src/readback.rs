//! Asynchronous EFB readback for frame capture (`MELEE_FRAME_DUMP`): a ring of staging buffers.
//!
//! [`Ring::submit`] records a copy of the EFB colour target into a free staging buffer right after the present that
//! drew the frame (same queue, so the copy sees exactly that frame and runs before the next frame's draws) and maps
//! it. A frame or two later ([`Ring::collect`]), when the GPU has finished, the mapped buffer itself is handed out as a
//! [`Captured`] lease: whoever holds it (an encode worker) copies the pixels out and the buffer goes back to the ring
//! when the lease drops. So the main thread neither waits on the GPU nor copies pixels. Only when every buffer is in
//! flight or leased does `submit` wait (for the oldest in flight, or for a lease to come back): a deterministic
//! slowdown, never a dropped frame. Frames come out in submission order.
use std::collections::VecDeque;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Arc, Mutex};

/// Map state of a staging buffer.
const PENDING: u8 = 0;
const MAPPED: u8 = 1;
const FAILED: u8 = 2;

struct Slot {
    buf: wgpu::Buffer,
    size: u64,
    state: Arc<AtomicU8>,
}

/// One captured frame: the caller's tag and its mapped staging buffer (rows `padded` bytes apart). Send it to any
/// thread; dropping it unmaps the buffer and returns it to the ring.
pub struct Captured {
    pub tag: u32,
    pub width: u32,
    pub height: u32,
    padded: u32,
    buf: wgpu::Buffer,
    slot: usize,
    back: Arc<Mutex<Vec<usize>>>,
}

impl Captured {
    /// The pixels, tightly packed RGBA8 rows.
    pub fn pixels(&self) -> Vec<u8> {
        let row = (self.width * 4) as usize;
        let mut rgba = Vec::with_capacity(row * self.height as usize);
        let data = self.buf.slice(..).get_mapped_range();
        if self.padded as usize == row {
            rgba.extend_from_slice(&data[..row * self.height as usize]);
        } else {
            for y in 0..self.height as usize {
                let o = y * self.padded as usize;
                rgba.extend_from_slice(&data[o..o + row]);
            }
        }
        rgba
    }
}

impl Captured {
    /// Write the top-left `cols` x `rows` pixels (RGBA8, tight rows) straight from the mapped buffer to `w` (no
    /// intermediate frame copy; the clip encoder's pipe). `cols` / `rows` are clamped to the frame.
    pub fn write_rows(&self, w: &mut dyn std::io::Write, cols: u32, rows: u32) -> std::io::Result<()> {
        let (cols, rows) = (cols.min(self.width) as usize, rows.min(self.height) as usize);
        let data = self.buf.slice(..).get_mapped_range();
        if self.padded as usize == cols * 4 {
            return w.write_all(&data[..cols * 4 * rows]);
        }
        for y in 0..rows {
            let o = y * self.padded as usize;
            w.write_all(&data[o..o + cols * 4])?;
        }
        Ok(())
    }
}

impl Drop for Captured {
    fn drop(&mut self) {
        self.buf.unmap();
        self.back.lock().unwrap().push(self.slot);
    }
}

struct InFlight {
    slot: usize,
    tag: u32,
    width: u32,
    height: u32,
    padded: u32,
    index: wgpu::SubmissionIndex,
}

pub struct Ring {
    slots: Vec<Option<Slot>>,
    free: Vec<usize>,
    flight: VecDeque<InFlight>,
    /// Slots whose lease dropped (any thread).
    back: Arc<Mutex<Vec<usize>>>,
    /// Submits that had to wait (every buffer in flight or leased).
    pub full_waits: u64,
}

impl Ring {
    /// `n` staging buffers (at least 2).
    pub fn new(n: usize) -> Ring {
        let n = n.max(2);
        Ring { slots: (0..n).map(|_| None).collect(), free: (0..n).rev().collect(), flight: VecDeque::new(), back: Arc::new(Mutex::new(Vec::new())), full_waits: 0 }
    }

    pub fn in_flight(&self) -> usize {
        self.flight.len()
    }

    fn reclaim(&mut self) {
        self.free.append(&mut self.back.lock().unwrap());
    }

    /// Copy `tex` (RGBA8, `width` x `height`) into a staging buffer and start mapping it. Frames already read back are
    /// returned (in order); when no buffer is free the oldest is waited for first.
    pub fn submit(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, tex: &wgpu::Texture, width: u32, height: u32, tag: u32) -> Result<Vec<Captured>, String> {
        let out = self.collect(device, false)?;
        self.reclaim();
        if self.free.is_empty() {
            self.full_waits += 1;
            // Leases come back as the caller's workers finish them. Buffers still in flight only finish mapping when the
            // device is polled: with every buffer in flight and no poll here, the map callbacks never ran and this loop
            // waited forever (the clip encoder's hang, 2026-12-05). Callers should make room first ([`Ring::make_room`]);
            // this only keeps the device polled so a full ring cannot deadlock.
            while self.free.is_empty() {
                if !self.flight.is_empty() {
                    let _ = device.poll(wgpu::PollType::Poll);
                }
                std::thread::sleep(std::time::Duration::from_micros(200));
                self.reclaim();
                if self.free.is_empty() && !self.flight.is_empty() {
                    return Err("readback ring full: every buffer is in flight (call make_room before submit)".into());
                }
            }
        }
        let i = self.free.pop().expect("a free slot");
        let padded = (width * 4).div_ceil(256) * 256;
        let size = padded as u64 * height as u64;
        if self.slots[i].as_ref().is_none_or(|s| s.size != size) {
            let buf = device.create_buffer(&wgpu::BufferDescriptor { label: Some("frame dump readback"), size, usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ, mapped_at_creation: false });
            self.slots[i] = Some(Slot { buf, size, state: Arc::new(AtomicU8::new(PENDING)) });
        }
        let slot = self.slots[i].as_ref().unwrap();
        slot.state.store(PENDING, Ordering::Release);
        let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("frame dump copy") });
        enc.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo { texture: tex, mip_level: 0, origin: wgpu::Origin3d::ZERO, aspect: Default::default() },
            wgpu::TexelCopyBufferInfo { buffer: &slot.buf, layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(padded), rows_per_image: Some(height) } },
            wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
        );
        let index = queue.submit([enc.finish()]);
        let st = slot.state.clone();
        slot.buf.slice(..).map_async(wgpu::MapMode::Read, move |r| st.store(if r.is_ok() { MAPPED } else { FAILED }, Ordering::Release));
        self.flight.push_back(InFlight { slot: i, tag, width, height, padded, index });
        Ok(out)
    }

    /// Frames whose buffers are mapped, oldest first (stops at the first one still pending, to keep the order).
    /// `wait`: wait for every frame in flight (the end of a capture).
    pub fn collect(&mut self, device: &wgpu::Device, wait: bool) -> Result<Vec<Captured>, String> {
        let mut out = Vec::new();
        if wait {
            while !self.flight.is_empty() {
                out.extend(self.take_oldest(device)?);
            }
            return Ok(out);
        }
        let _ = device.poll(wgpu::PollType::Poll);
        while let Some(f) = self.flight.front() {
            if self.slots[f.slot].as_ref().unwrap().state.load(Ordering::Acquire) == PENDING {
                break;
            }
            out.extend(self.take_oldest(device)?);
        }
        Ok(out)
    }

    /// Whether a buffer is free for the next [`Ring::submit`].
    pub fn has_room(&mut self) -> bool {
        self.reclaim();
        !self.free.is_empty()
    }

    /// Before a submit: until a buffer is free, hand back finished readbacks (waiting on the GPU for the oldest one in
    /// flight) through `deliver`, which passes them on (its leases come back as they are written). `deliver` must not
    /// hold the frames itself. Leased-out buffers are waited for (they come back as the workers finish).
    pub fn make_room(&mut self, device: &wgpu::Device, deliver: &mut dyn FnMut(Vec<Captured>) -> Result<(), String>) -> Result<(), String> {
        let mut counted = false;
        while !self.has_room() {
            if !counted {
                self.full_waits += 1;
                counted = true;
            }
            if self.flight.is_empty() {
                std::thread::sleep(std::time::Duration::from_micros(200));
                continue;
            }
            let c = self.take_oldest(device)?;
            deliver(c.into_iter().collect())?;
        }
        Ok(())
    }

    fn take_oldest(&mut self, device: &wgpu::Device) -> Result<Option<Captured>, String> {
        let Some(f) = self.flight.pop_front() else { return Ok(None) };
        let slot = self.slots[f.slot].as_ref().unwrap();
        if slot.state.load(Ordering::Acquire) == PENDING {
            device.poll(wgpu::PollType::Wait { submission_index: Some(f.index.clone()), timeout: None }).map_err(|e| format!("readback poll: {e}"))?;
        }
        if slot.state.load(Ordering::Acquire) != MAPPED {
            self.free.push(f.slot);
            return Err(format!("readback of frame {} failed to map", f.tag));
        }
        Ok(Some(Captured { tag: f.tag, width: f.width, height: f.height, padded: f.padded, buf: slot.buf.clone(), slot: f.slot, back: self.back.clone() }))
    }
}
