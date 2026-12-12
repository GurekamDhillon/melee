//! The WUP-028 report -> `PADStatus`, as a GameCube and Slippi Dolphin give it to the game: the
//! controller's values relative to its origin, captured on the first report of a port (Dolphin's new
//! connection) or on a recalibrate request (F9 / the CONTROLS page; Dolphin's X+Y+Start).
//!
//! Console / Dolphin, which this matches (players tune modded controllers against them: trigger plugs,
//! triggers resting part pressed, PhOB trigger configs):
//! * Slippi Dolphin 0653df8194 `InputCommon/GCAdapter.cpp` `ProcessInputPayload` (:893-954) hands the
//!   report's bytes over untouched (buttons, sticks, triggers) and keeps the first report of a new
//!   connection as the origin; `SI_DeviceGCAdapter.cpp:57` / `SI_DeviceGCController.cpp:306` `SetOrigin`
//!   make it the controller's origin (sticks and both triggers), which the game reads with the origin
//!   command; X+Y+Start held 3 s takes it again (`HandleButtonCombos`, :263).
//! * Connected: a status byte with bit 4 (wired) or bit 5 (wireless) set, the low nibble ignored
//!   (`IdentifyControllerType`, GCAdapter.cpp:858-866).
//! * The game's PAD library subtracts it (`libs/dolphin/src/dolphin/pad/pad.c` `SPEC2_MakeStatus`,
//!   analog mode 3: `ClampS8` for the sticks, `ClampU8` for the triggers): a stick is `raw - origin`
//!   kept in -128..127, a trigger `raw - origin` floored at 0, with no rescale. Its `UpdateOrigin`
//!   (pad.c:202-206, `XPatchBits`, every port; Dolphin reports a standard controller's SI type) centres an
//!   origin stick X past 192: [`X_PATCH`]. Our host is the game's `PADRead`, so all of this happens here.
//! * No button is masked: one held at the origin capture reads as held.
//!
//! The C build's `gc_adapter_decode.h` (which this was a port of) also stretched a trigger from its rest
//! to 255, turned off a trigger resting at 200 or more and masked buttons held at the capture; none of
//! that is console or Dolphin behaviour, and all three are gone.
//!
//! Report: 37 bytes, tag 0x21, then 4 ports x 9 bytes:
//! `[0] status (high nibble 1 wired / 2 wireless / 0 empty), [1] buttons lo, [2] buttons hi,
//!  [3] stickX, [4] stickY, [5] substickX, [6] substickY, [7] trigL, [8] trigR`.
use crate::pad::*;
use crate::plog;

pub const GC_PAYLOAD_SIZE: usize = 37;
pub const GC_PORTS: usize = 4;

pub const GC_BTN_A: u8 = 0x01;
pub const GC_BTN_B: u8 = 0x02;
pub const GC_BTN_X: u8 = 0x04;
pub const GC_BTN_Y: u8 = 0x08;
pub const GC_BTN_DLEFT: u8 = 0x10;
pub const GC_BTN_DRIGHT: u8 = 0x20;
pub const GC_BTN_DDOWN: u8 = 0x40;
pub const GC_BTN_DUP: u8 = 0x80;
pub const GC_BTN2_START: u8 = 0x01;
pub const GC_BTN2_Z: u8 = 0x02;
pub const GC_BTN2_R: u8 = 0x04;
pub const GC_BTN2_L: u8 = 0x08;

/// Per port: the origin (sticks, then the triggers' rest) and whether one was taken.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Calibration {
    pub origin: [[u8; 4]; GC_PORTS],
    pub have_origin: [bool; GC_PORTS],
    pub trig_rest: [[u8; 2]; GC_PORTS],
}

/// pad.c `UpdateOrigin`: an origin main-stick X byte past this (signed past 0x40) is taken as centred (128).
pub const X_PATCH: u8 = 192;

/// A trigger relative to its origin: the SDK's `ClampU8` (pad.c), `raw - rest` floored at 0. A trigger
/// resting part pressed (a plug, a mod) keeps the travel it has left, unscaled.
pub fn gc_trigger(raw: u8, rest: u8) -> u8 {
    raw.saturating_sub(rest)
}

/// A stick axis relative to its origin, kept in -128..127: the SDK's `ClampS8` (pad.c) over the
/// report's byte and the origin's.
pub fn gc_axis(raw: u8, origin: u8) -> i8 {
    (raw as i32 - origin as i32).clamp(-128, 127) as i8
}

/// The report into `st`. Ports with nothing plugged in are left untouched (and lose their origin). `recal`:
/// bit n takes port n's origin again (F9 / Recalibrate: all four; X+Y+Start held: that port).
/// Returns whether any port was written.
pub fn gc_decode(
    cal: &mut Calibration,
    snap: &[u8; GC_PAYLOAD_SIZE],
    st: &mut [PADStatus; PAD_CHANMAX],
    recal: u8,
) -> bool {
    let mut any = false;
    for chan in 0..GC_PORTS {
        let p = &snap[1 + chan * 9..1 + chan * 9 + 9];
        if p[0] & 0x30 == 0 {
            cal.have_origin[chan] = false;
            continue;
        }
        if !cal.have_origin[chan] || recal & (1 << chan) != 0 {
            cal.origin[chan] = [if p[3] > X_PATCH { 128 } else { p[3] }, p[4], p[5], p[6]];
            cal.trig_rest[chan] = [p[7], p[8]];
            cal.have_origin[chan] = true;
            plog!(
                "gw: gc adapter: ch{} origin -- stick ({},{}) c ({},{}) triggers ({},{}){}",
                chan, p[3], p[4], p[5], p[6], p[7], p[8],
                if p[1] != 0 || p[2] != 0 { " (buttons held: they read as held, as on console)" } else { "" }
            );
        }
        let (b1, b2) = (p[1], p[2]);
        let mut btn: u16 = 0;
        const MAP1: [(u8, u16); 8] = [
            (GC_BTN_A, PAD_BUTTON_A),
            (GC_BTN_B, PAD_BUTTON_B),
            (GC_BTN_X, PAD_BUTTON_X),
            (GC_BTN_Y, PAD_BUTTON_Y),
            (GC_BTN_DLEFT, PAD_BUTTON_LEFT),
            (GC_BTN_DRIGHT, PAD_BUTTON_RIGHT),
            (GC_BTN_DDOWN, PAD_BUTTON_DOWN),
            (GC_BTN_DUP, PAD_BUTTON_UP),
        ];
        const MAP2: [(u8, u16); 4] = [
            (GC_BTN2_START, PAD_BUTTON_START),
            (GC_BTN2_Z, PAD_TRIGGER_Z),
            (GC_BTN2_R, PAD_TRIGGER_R),
            (GC_BTN2_L, PAD_TRIGGER_L),
        ];
        for (m, b) in MAP1 {
            if b1 & m != 0 {
                btn |= b;
            }
        }
        for (m, b) in MAP2 {
            if b2 & m != 0 {
                btn |= b;
            }
        }
        let o = cal.origin[chan];
        let s = &mut st[chan];
        s.button = btn;
        s.stickX = gc_axis(p[3], o[0]);
        s.stickY = gc_axis(p[4], o[1]);
        s.substickX = gc_axis(p[5], o[2]);
        s.substickY = gc_axis(p[6], o[3]);
        s.triggerLeft = gc_trigger(p[7], cal.trig_rest[chan][0]);
        s.triggerRight = gc_trigger(p[8], cal.trig_rest[chan][1]);
        s.analogA = 0;
        s.analogB = 0;
        s.err = 0;
        // extButton is not written by the C decode either (it stays whatever the caller had).
        any = true;
    }
    any
}

/// `gw_gc_accept_report`: find the 0x21 tag at offset 0 or later (Windows HID prefixes a
/// report-ID byte) and return the 37-byte payload.
pub fn accept_report(buf: &[u8]) -> Option<[u8; GC_PAYLOAD_SIZE]> {
    let mut off = 0;
    while off + GC_PAYLOAD_SIZE <= buf.len() {
        if buf[off] == 0x21 {
            let mut out = [0u8; GC_PAYLOAD_SIZE];
            out.copy_from_slice(&buf[off..off + GC_PAYLOAD_SIZE]);
            return Some(out);
        }
        off += 1;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn report(chan: usize, b: [u8; 2], sticks: [u8; 4], trig: [u8; 2]) -> [u8; GC_PAYLOAD_SIZE] {
        let mut r = [0u8; GC_PAYLOAD_SIZE];
        r[0] = 0x21;
        let p = &mut r[1 + chan * 9..1 + chan * 9 + 9];
        p[0] = 0x10;
        p[1..3].copy_from_slice(&b);
        p[3..7].copy_from_slice(&sticks);
        p[7..9].copy_from_slice(&trig);
        r
    }

    #[test]
    fn triggers_subtract_their_rest_unscaled() {
        assert_eq!(gc_trigger(130, 30), 100);
        // a trigger resting deep (a plug, a mod) keeps the travel it has: still live
        assert_eq!(gc_trigger(255, 220), 35);
        assert_eq!(gc_trigger(221, 220), 1);
        assert_eq!(gc_trigger(10, 30), 0);
        let mut cal = Calibration::default();
        let mut st = [pad_disconnected(); PAD_CHANMAX];
        gc_decode(&mut cal, &report(0, [0, 0], [128; 4], [30, 220]), &mut st, 0);
        assert_eq!((st[0].triggerLeft, st[0].triggerRight), (0, 0));
        gc_decode(&mut cal, &report(0, [0, 0], [128; 4], [130, 255]), &mut st, 0);
        assert_eq!((st[0].triggerLeft, st[0].triggerRight), (100, 35));
    }

    #[test]
    fn a_button_held_at_the_capture_reads_as_held() {
        let mut cal = Calibration::default();
        let mut st = [pad_disconnected(); PAD_CHANMAX];
        // A and L held on the first report (the origin capture), and still held after
        for recal in [0, 0, 0xF, 0] {
            gc_decode(&mut cal, &report(2, [GC_BTN_A, GC_BTN2_L], [128; 4], [0, 0]), &mut st, recal);
            assert_eq!(st[2].button, PAD_BUTTON_A | PAD_TRIGGER_L);
        }
    }

    #[test]
    fn sticks_are_relative_to_the_origin_and_clamped() {
        let mut cal = Calibration::default();
        let mut st = [pad_disconnected(); PAD_CHANMAX];
        gc_decode(&mut cal, &report(1, [0, 0], [140, 120, 128, 128], [0, 0]), &mut st, 0);
        assert_eq!((st[1].stickX, st[1].stickY), (0, 0));
        gc_decode(&mut cal, &report(1, [0, 0], [0, 255, 128, 128], [0, 0]), &mut st, 0);
        assert_eq!((st[1].stickX, st[1].stickY), (-128, 127));
    }

    #[test]
    fn origin_x_past_192_is_centred_and_recalibration_is_per_port() {
        let mut cal = Calibration::default();
        let mut st = [pad_disconnected(); PAD_CHANMAX];
        // the SDK's X patch: an origin X of 200 is taken as 128, so the stick at rest reads 72 (as on console)
        gc_decode(&mut cal, &report(0, [0, 0], [200, 128, 128, 128], [0, 0]), &mut st, 0);
        assert_eq!(st[0].stickX, 72);
        let mut r = report(0, [0, 0], [192, 128, 128, 128], [0, 0]);
        r[1 + 9] = 0x24; // port 2 wireless, low nibble set: connected (Dolphin's type bits)
        r[1 + 9 + 3] = 150;
        gc_decode(&mut cal, &r, &mut st, 0x2);
        assert_eq!(st[0].stickX, 64, "port 1 keeps its origin when port 2 recalibrates");
        assert_eq!(st[1].stickX, 0);
        gc_decode(&mut cal, &r, &mut st, 0x1);
        assert_eq!(st[0].stickX, 0, "192 is not past the patch line");
    }
}
