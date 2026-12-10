//! One talker's packets, put back in order and played out a few frames behind arrival. No I/O and no clock: the
//! caller pulls one 20 ms frame at a time. Hero's `voice_jitter.h` (Melee Unlocked, GPL-2.0-or-later), ported.
//!
//! Playback starts once [`START`] frames wait (60 ms), so ordinary network jitter never runs it dry. A lost frame is
//! rebuilt from the copy the next packet carries (Opus in-band FEC) or concealed. A buffer that ran dry stretches
//! (conceals without skipping) so the depth comes back; one that fell far behind real time skips ahead.

use melee_net::voice::wire::{FLAG_END, MAX_OPUS};

pub const SLOTS: usize = 32;
/// Frames queued before playback starts (60 ms).
pub const START: i32 = 3;
/// More than this behind real time: skip ahead.
pub const MAX_QUEUED: i32 = 12;
/// Dry frames concealed before the talker counts as stopped.
pub const CONCEAL_MAX: i32 = 3;
/// Idle pulls a short burst waits before it plays anyway.
pub const START_WAIT: i32 = 8;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pull {
    Idle,
    Frame,
    Fec,
    Conceal,
}

pub struct Out {
    /// First frame of a new burst: reset the decoder.
    pub restart: bool,
    pub flags: u8,
    pub size: usize,
    pub data: [u8; MAX_OPUS],
}
impl Default for Out {
    fn default() -> Self {
        Out { restart: false, flags: 0, size: 0, data: [0; MAX_OPUS] }
    }
}
impl Out {
    pub fn bytes(&self) -> &[u8] {
        &self.data[..self.size]
    }
}

#[derive(Clone)]
struct Slot {
    used: bool,
    sequence: u16,
    flags: u8,
    size: u16,
    data: [u8; MAX_OPUS],
}

pub struct Jitter {
    slots: Box<[Slot]>,
    queued: i32,
    conceal: i32,
    waited: i32,
    playing: bool,
    next: u16,
    newest: u16,
}

impl Default for Jitter {
    fn default() -> Self {
        Jitter {
            slots: vec![Slot { used: false, sequence: 0, flags: 0, size: 0, data: [0; MAX_OPUS] }; SLOTS].into_boxed_slice(),
            queued: 0,
            conceal: 0,
            waited: 0,
            playing: false,
            next: 0,
            newest: 0,
        }
    }
}

fn dist(a: u16, b: u16) -> i16 {
    a.wrapping_sub(b) as i16
}

impl Jitter {
    pub fn reset(&mut self) {
        for s in self.slots.iter_mut() {
            s.used = false;
        }
        self.queued = 0;
        self.playing = false;
        self.conceal = 0;
        self.waited = 0;
    }
    pub fn playing(&self) -> bool {
        self.playing
    }
    pub fn queued(&self) -> i32 {
        self.queued
    }

    pub fn push(&mut self, sequence: u16, flags: u8, data: &[u8]) {
        if data.is_empty() || data.len() > MAX_OPUS {
            return;
        }
        if self.playing || self.queued > 0 {
            let d = dist(sequence, if self.playing { self.next } else { self.newest });
            if d >= (SLOTS / 2) as i16 || d < -((SLOTS / 2) as i16) {
                self.reset(); // another burst entirely
            } else if self.playing && d < 0 {
                return; // its turn already passed
            }
        }
        let s = &mut self.slots[sequence as usize & (SLOTS - 1)];
        if !s.used {
            self.queued += 1;
        }
        s.used = true;
        s.sequence = sequence;
        s.flags = flags;
        s.size = data.len() as u16;
        s.data[..data.len()].copy_from_slice(data);
        if self.queued == 1 || dist(sequence, self.newest) > 0 {
            self.newest = sequence;
        }
    }

    fn release(&mut self, sequence: u16) {
        let s = &mut self.slots[sequence as usize & (SLOTS - 1)];
        if s.used && s.sequence == sequence {
            s.used = false;
            self.queued -= 1;
        }
    }

    pub fn pull(&mut self, out: &mut Out) -> Pull {
        out.restart = false;
        out.flags = 0;
        out.size = 0;
        if !self.playing {
            if self.queued == 0 {
                self.waited = 0;
                return Pull::Idle;
            }
            let end_waits = self.slots.iter().any(|s| s.used && s.flags & FLAG_END != 0);
            if self.queued < START && !end_waits {
                self.waited += 1;
                if self.waited < START_WAIT {
                    return Pull::Idle;
                }
            }
            let mut first = true;
            for i in 0..SLOTS {
                let s = &self.slots[i];
                if s.used && (first || dist(s.sequence, self.next) < 0) {
                    self.next = s.sequence;
                    first = false;
                }
            }
            self.playing = true;
            self.conceal = 0;
            self.waited = 0;
            out.restart = true;
        }
        if self.queued > MAX_QUEUED {
            let mut i = 0;
            while i < SLOTS && self.queued > START {
                self.release(self.next);
                self.next = self.next.wrapping_add(1);
                i += 1;
            }
            if self.queued > START {
                self.reset(); // slots out of the window: start over
                return Pull::Idle;
            }
        }
        let next = self.next;
        let idx = next as usize & (SLOTS - 1);
        if self.slots[idx].used && self.slots[idx].sequence != next && dist(self.slots[idx].sequence, next) < 0 {
            self.slots[idx].used = false; // stale
            self.queued -= 1;
        }
        if self.slots[idx].used && self.slots[idx].sequence == next {
            let s = &mut self.slots[idx];
            out.flags = s.flags;
            out.size = s.size as usize;
            out.data[..out.size].copy_from_slice(&s.data[..out.size]);
            s.used = false;
            self.queued -= 1;
            self.next = next.wrapping_add(1);
            self.conceal = 0;
            if out.flags & FLAG_END != 0 {
                self.playing = false;
            }
            return Pull::Frame;
        }
        if self.queued > 0 {
            self.next = next.wrapping_add(1); // lost on the way: later frames are here
            let f = &self.slots[self.next as usize & (SLOTS - 1)];
            if f.used && f.sequence == self.next {
                out.size = f.size as usize;
                out.data[..out.size].copy_from_slice(&f.data[..out.size]);
                return Pull::Fec; // its low-rate copy of the lost frame; it stays queued
            }
            return Pull::Conceal;
        }
        self.conceal += 1;
        if self.conceal <= CONCEAL_MAX {
            return Pull::Conceal; // ran dry: stretch, do not skip
        }
        self.playing = false;
        Pull::Idle
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pulls(j: &mut Jitter, n: usize) -> Vec<(Pull, u8)> {
        let mut o = Out::default();
        (0..n).map(|_| { let p = j.pull(&mut o); (p, if o.size > 0 { o.data[0] } else { 0 }) }).collect()
    }

    #[test]
    fn waits_for_three_then_plays_in_order() {
        let mut j = Jitter::default();
        j.push(10, 0, &[10]);
        j.push(12, 0, &[12]);
        assert_eq!(pulls(&mut j, 1)[0].0, Pull::Idle);
        j.push(11, 0, &[11]);
        let p = pulls(&mut j, 3);
        assert_eq!(p, vec![(Pull::Frame, 10), (Pull::Frame, 11), (Pull::Frame, 12)]);
        // ran dry: concealed three times, then idle
        let p = pulls(&mut j, 4);
        assert_eq!(p.iter().map(|x| x.0).collect::<Vec<_>>(), vec![Pull::Conceal, Pull::Conceal, Pull::Conceal, Pull::Idle]);
    }

    #[test]
    fn a_lost_frame_is_rebuilt_from_the_next() {
        let mut j = Jitter::default();
        for s in [0u16, 1, 3, 4] {
            j.push(s, 0, &[s as u8]);
        }
        let p = pulls(&mut j, 5);
        assert_eq!(p, vec![(Pull::Frame, 0), (Pull::Frame, 1), (Pull::Fec, 3), (Pull::Frame, 3), (Pull::Frame, 4)]);
    }

    #[test]
    fn end_flag_plays_a_short_burst_at_once() {
        let mut j = Jitter::default();
        j.push(7, FLAG_END, &[7]);
        let mut o = Out::default();
        assert_eq!(j.pull(&mut o), Pull::Frame);
        assert!(o.restart);
        assert!(!j.playing());
    }

    #[test]
    fn wraps_and_skips_ahead() {
        let mut j = Jitter::default();
        for s in 0..20u16 {
            j.push(65530u16.wrapping_add(s), 0, &[s as u8]);
        }
        let mut o = Out::default();
        assert_eq!(j.pull(&mut o), Pull::Frame);
        assert!(j.queued() <= START);
        // late frames after their turn are dropped
        j.push(65530, 0, &[99]);
        assert!(j.queued() <= START);
    }
}
