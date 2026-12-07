//! The async decode's frame order, checked without a GPU (`melee gx-ticket-check`, run by the gate; also a unit test).
//!
//! A rollback run decodes on the GX thread and presents exactly its tick's shown frame by ticket
//! ([`crate::api::Gx::take_async_frame_ticket`]). This drives a [`GxShim`] through what a rollback tick does: a shown
//! frame, quiet resimulated frames (decoded for state only, closing no frame), then two drawn frames of which only the
//! newest is asked for, with the FIFO handed over in chunks mid-frame. It checks that the frame handed out is exactly
//! the one asked for (its draws, ticket and tag), that the older ones are gone, and that state written only in the quiet
//! frames reached the decoder of the shown one (rv23 H1/H2 on the async path).
use crate::consts::*;
use crate::shim::GxShim;

/// One quad of `GX_VTXFMT0` positions (direct XYZ f32), as a display list: GX_QUADS, 4 vertices.
fn quad_list() -> Vec<u8> {
    let mut l = vec![(GX_QUADS | GX_VTXFMT0) as u8, 0, 4];
    for i in 0..4u32 {
        for c in [i as f32, 0.0f32, 1.0f32] {
            l.extend_from_slice(&c.to_be_bytes());
        }
    }
    l
}

fn shim_frame(s: &mut GxShim, quads: usize, tag: u64) {
    s.gx.frame_tag = tag;
    s.set_num_tex_gens(0);
    s.set_tev_order(GX_TEVSTAGE0, GX_TEXCOORD_NULL, GX_TEXMAP_NULL, GX_COLOR0A0);
    s.set_vtx_desc(GX_VA_POS, GX_DIRECT);
    s.set_vtx_attr_fmt(GX_VTXFMT0, GX_VA_POS, GX_POS_XYZ, GX_F32, 0);
    let l = quad_list();
    for _ in 0..quads {
        s.call_display_list(&l);
    }
    s.copy_disp(true);
}

/// Run the check; Ok(lines) or Err(what failed).
pub fn run() -> Result<Vec<String>, String> {
    let mut out = Vec::new();
    let mut s = GxShim::new();
    s.set_blend_mode(GX_BM_NONE, GX_BL_ONE, GX_BL_ZERO, GX_LO_CLEAR);
    s.gx.enable_async(|| {});
    s.gx.chunk = 16; // a chunk per display list: the frame reaches the thread in pieces
    shim_frame(&mut s, 1, 100); // shown, ticket 1
    let t1 = s.gx.last_ticket();
    // a rollback: quiet resimulated frames write state the shown frames below never write again
    s.set_discard_frame(true);
    for i in 0..3 {
        s.set_blend_mode(GX_BM_BLEND, GX_BL_SRCALPHA, GX_BL_INVSRCALPHA, GX_LO_CLEAR);
        shim_frame(&mut s, 2, 101 + i);
    }
    s.set_discard_frame(false);
    if s.gx.last_ticket() != t1 {
        return Err(format!("quiet frames closed frames: ticket {} after them, {t1} before", s.gx.last_ticket()));
    }
    shim_frame(&mut s, 2, 104); // drawn, superseded
    shim_frame(&mut s, 3, 105); // the tick's shown frame
    let want = s.gx.last_ticket();
    if want != t1 + 2 {
        return Err(format!("tickets: {want}, expected {}", t1 + 2));
    }
    let f = s.gx.take_async_frame_ticket(want, true).ok_or("the shown frame's ticket gave no frame")?;
    if s.gx.taken_ticket != want || s.gx.taken_tag != 105 {
        return Err(format!("handed out ticket {} tag {}, asked ticket {want} tag 105", s.gx.taken_ticket, s.gx.taken_tag));
    }
    if f.len() != 3 {
        return Err(format!("the shown frame has {} draws, expected 3 (its own)", f.len()));
    }
    out.push(format!("ok   ticket {want} (game frame 105): exactly its 3 draws, 2 older drawn frames dropped, 3 quiet frames closed none"));
    if f.iter().any(|d| d.config.blend_mode != GX_BM_BLEND) {
        return Err("state written only in the quiet frames (blend mode) did not reach the shown frame's decode".into());
    }
    out.push("ok   state written only in quiet frames reached the shown frame (blend mode)".into());
    if s.gx.take_async_frame_ticket(want - 1, true).is_some() || s.gx.take_async_frame_ticket(t1, false).is_some() {
        return Err("an older ticket's frame was still handed out after a newer one".into());
    }
    if s.gx.take_async_frame_ticket(want + 1, true).is_some() {
        return Err("a ticket never closed gave a frame".into());
    }
    out.push("ok   older and unclosed tickets give no frame".into());
    // the next tick: its frame comes out by its own ticket while a later one is already queued
    shim_frame(&mut s, 1, 106);
    let a = s.gx.last_ticket();
    shim_frame(&mut s, 4, 107);
    let b = s.gx.last_ticket();
    let fa = s.gx.take_async_frame_ticket(a, true).ok_or("ticket a gave no frame")?;
    let fb = s.gx.take_async_frame_ticket(b, true).ok_or("ticket b gave no frame")?;
    if fa.len() != 1 || fb.len() != 4 || s.gx.taken_tag != 107 {
        return Err(format!("in-order tickets: {} and {} draws (expected 1 and 4), last tag {}", fa.len(), fb.len(), s.gx.taken_tag));
    }
    out.push("ok   consecutive tickets come out in order, each its own frame".into());
    // rv25 H2: a step that closes no frame (the match-end tick) keeps what the tick left and never takes back a ticket
    // the present already fetched
    use crate::api::latch_ticket;
    let t = s.gx.last_ticket();
    if latch_ticket(None, t, t, 999) != None || latch_ticket(Some((t, 107)), t, t, 999) != Some((t, 107)) {
        return Err("a step that closed no frame changed the ticket to present".into());
    }
    if latch_ticket(Some((t, 107)), t, t + 1, 108) != Some((t + 1, 108)) {
        return Err("a step that closed a frame did not hand it over".into());
    }
    shim_frame(&mut s, 1, 108);
    if latch_ticket(None, t, s.gx.last_ticket(), 108) != Some((t + 1, 108)) {
        return Err("the newest closed ticket after a drawn step is not the step's".into());
    }
    out.push("ok   a step that closes no frame hands over no ticket (the match-end tick)".into());
    // rv25 M3: the plain take after a rollback game drains frames held for ticket takes, keeps only the newest
    shim_frame(&mut s, 1, 109);
    shim_frame(&mut s, 2, 110);
    let (c, d) = (s.gx.last_ticket() - 2, s.gx.last_ticket());
    let _ = s.gx.take_async_frame_ticket(c, true).ok_or("ticket c gave no frame")?; // 109, 110 now held / queued
    let f = s.gx.take_async_frame(true).ok_or("the plain take gave no frame")?;
    if f.len() != 2 || s.gx.taken_ticket != d || s.gx.take_async_frame_ticket(d, false).is_some() || s.gx.take_async_frame(false).is_some() {
        return Err(format!("the plain take after ticket takes: {} draws, ticket {} (expected 2, {d}), or a frame left behind", f.len(), s.gx.taken_ticket));
    }
    out.push("ok   the plain take drains the frames held for ticket takes and hands out the newest".into());
    // the rollback GX mode's decision table (MELEE_GX_SYNC, the statics' host mask, headless, render interpolation):
    // interpolation always decodes in the tick, whatever else asks for the thread
    use crate::api::rollback_async_decode as mode;
    let table = [
        (None, true, false, false, true),
        (None, false, false, false, false),
        (Some("1"), true, false, false, false),
        (Some("0"), false, false, false, true),
        (Some("0"), true, true, false, false),
        (None, true, true, false, false),
        (Some("x"), true, false, false, true),
        (Some("x"), false, false, false, false),
        (None, true, false, true, false),
        (Some("0"), true, false, true, false),
        (Some("0"), false, false, true, false),
        (Some("x"), true, false, true, false),
        (Some("1"), true, false, true, false),
        (None, true, true, true, false),
    ];
    for (env, mask, headless, interp, want) in table {
        if mode(env, mask, headless, interp) != want {
            return Err(format!("rollback GX mode: MELEE_GX_SYNC {env:?}, mask {mask}, headless {headless}, interp {interp}: thread {} (expected {want})", !want));
        }
    }
    out.push(format!("ok   rollback GX mode: {} decision table rows", table.len()));
    Ok(out)
}

#[cfg(test)]
mod tests {
    #[test]
    fn async_tickets_hand_out_exactly_the_shown_frame() {
        match super::run() {
            Ok(lines) => assert_eq!(lines.len(), 7),
            Err(e) => panic!("{e}"),
        }
    }
}
