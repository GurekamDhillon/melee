//! tu/pobj.rs: the display-list scan that sizes the vertex arrays handed to the GX backend, and which envelopes are
//! drawn from one joint.
use core::{ptr::null_mut, sync::atomic::Ordering::Relaxed};
use melee_runtime::pose_capture;
use melee_runtime::tu::pobj::{self as po, scan_display_list, VtxDesc};
use melee_types::{HSD_Envelope, HSD_JObj, HSD_PObj, HSD_SList};

fn desc(attr: u32, attr_type: u32, comp_cnt: u32, comp_type: u32) -> VtxDesc {
    VtxDesc { attr, attr_type, comp_cnt, comp_type, frac: 0, stride: 0, vertex: None }
}

#[test]
fn scan_finds_max_index_per_attribute() {
    // PNMTXIDX direct u8, POS index16, CLR0 direct RGBA8, TEX0 index8.
    let attrs = [desc(0, 1, 0, 0), desc(9, 3, 1, 4), desc(11, 1, 1, 5), desc(13, 2, 1, 3)];
    let mut dl = vec![0x98, 0x00, 0x02]; // GX_TRIANGLESTRIP, 2 vertices
    dl.extend([0x00, 0x01, 0x2C, 1, 2, 3, 4, 0x07]); // pn 0, pos 300, clr, tex 7
    dl.extend([0x03, 0x00, 0x05, 1, 2, 3, 4, 0x40]); // pn 3, pos 5, clr, tex 64
    dl.extend([0; 8]); // NOP padding to the 32-byte list size
    let mut m = scan_display_list(&dl, &attrs);
    m.sort();
    assert_eq!(m, vec![(9, 300), (13, 64)]);
}

#[test]
fn scan_stops_at_a_truncated_list() {
    let attrs = [desc(9, 3, 1, 4)];
    let dl = [0x90, 0x00, 0x03, 0x00, 0x02, 0x00]; // 3 vertices announced, 1.5 present
    assert_eq!(scan_display_list(&dl, &attrs), vec![(9, 2)]);
}

type Mtx = [[f32; 4]; 3];
static mut LOADED: Mtx = [[0.0; 4]; 3];

fn at(x: f32, y: f32) -> Mtx {
    [[1.0, 0.0, 0.0, x], [0.0, 1.0, 0.0, y], [0.0, 0.0, 1.0, 0.0]]
}

/// Two joints at their rest pose. A first weight of 1 loads the first joint's own matrix (the vertices are stored in its
/// space). One step under 1, as a skin tool's rounding leaves it, is a blend, which moves nothing at rest (they are
/// stored in the model's space). Taken for rigid, it drew black spikes out of Falco's "Agent Spacies" jacket.
#[test]
fn a_first_weight_just_under_one_is_a_blend() {
    unsafe {
        // a callee without a hook answers 0
        melee_core::ct::RENDER_STUB.store(true, Relaxed);
        melee_core::ct::IN_RENDER.store(true, Relaxed);
        po::ext::hook::_HSD_mkEnvelopeModelNodeMtx = Some(|_, _| null_mut());
        po::ext::hook::GXLoadPosMtxImm = Some(|m, _| LOADED = *(m as *const Mtx));
        pose_capture::ON.store(true, Relaxed);
        let mut inverse_bind = [at(-3.0, -8.0), at(-4.0, -9.0)];
        let mut joints = [HSD_JObj::zeroed(), HSD_JObj::zeroed()];
        for (j, inv) in joints.iter_mut().zip(&mut inverse_bind) {
            j.mtx = at(-inv[0][3], -inv[1][3]);
            j.envelopemtx = inv.as_mut_ptr();
        }
        for (w0, w1, want, bones) in [(0x3F80_0000, 0, at(3.0, 8.0), 1), (0x3F7F_FFFF, 0x3380_0000, at(0.0, 0.0), 2)] {
            let mut second = HSD_Envelope { next: null_mut(), jobj: &mut joints[1], weight: f32::from_bits(w1) };
            let mut first = HSD_Envelope { next: &mut second, jobj: &mut joints[0], weight: f32::from_bits(w0) };
            let mut list = HSD_SList { next: null_mut(), data: (&raw mut first).cast() };
            let mut p = HSD_PObj::zeroed();
            p.u.envelope_list = &mut list;
            // RENDER_SHADOW: position matrices only
            po::SetupEnvelopeModelMtx(&mut p, at(0.0, 0.0).as_mut_ptr(), null_mut(), 1 << 26);
            let loaded = LOADED;
            assert_eq!(loaded, want, "first weight {w0:#x}");
            // the frames drawn between two ticks rebuild it from the captured bones
            assert_eq!(pose_capture::take().unwrap().bones.len(), bones, "first weight {w0:#x}");
        }
    }
}
