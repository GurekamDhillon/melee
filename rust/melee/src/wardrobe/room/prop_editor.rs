//! Controller-friendly 3D Prop Editor for the Toy Box workbench.
//!
//! Operates on a fighter's `Vec<PropInstance>` with full undo/redo, 9-DOF transform modes
//! (Move, Rotate, Scale, Attachment/Parent), axis selection, fine adjustment, colour tinting,
//! duplication, symmetrical mirroring, and animation pose freeze/preview.

use crate::setflow::paint::{measure, Canvas, Font, TextStyle};
use melee_engine::props::{
    glb_import,
    model::{Parent, PropInstance, MAX_PROPS_PER_FIGHTER},
    profile::FighterProfile,
    render::GizmoOverlay,
    snap::SurfaceHit,
};
use melee_types::*;
use std::vec::Vec;

/// Active manipulation mode (mapped to D-pad Up / Right / Down / Left).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum EditMode {
    Move,
    Rotate,
    Scale,
    Attach,
    Tint,
    Snap,
}

impl EditMode {
    pub const fn name(self) -> &'static str {
        match self {
            Self::Move => "MOVE",
            Self::Rotate => "ROTATE",
            Self::Scale => "SCALE",
            Self::Attach => "ATTACH",
            Self::Tint => "TINT",
            Self::Snap => "SNAP",
        }
    }

    pub const fn gizmo_mode(self) -> u8 {
        match self {
            Self::Move => 0,
            Self::Rotate => 1,
            Self::Scale => 2,
            _ => 0,
        }
    }
}

/// Curated palette of prop colour tints (index 0 = Pure White = original authored colours).
pub(super) const TINT_SWATCHES: [(&str, [u8; 4]); 12] = [
    ("Original", [255, 255, 255, 255]),
    ("Crimson", [245, 72, 72, 255]),
    ("Ember", [255, 148, 48, 255]),
    ("Gold", [255, 214, 72, 255]),
    ("Lime", [112, 232, 92, 255]),
    ("Emerald", [46, 204, 148, 255]),
    ("Cyan", [72, 224, 255, 255]),
    ("Cobalt", [76, 136, 255, 255]),
    ("Violet", [176, 108, 255, 255]),
    ("Magenta", [255, 96, 198, 255]),
    ("Obsidian", [44, 48, 60, 255]),
    ("Silver", [196, 204, 220, 255]),
];

const MAX_UNDO: usize = 32;

#[derive(Clone, Debug)]
pub(super) struct PropEditor {
    pub active: bool,
    pub selected: Option<usize>,
    pub mode: EditMode,
    /// `0 = X`, `1 = Y`, `2 = Z`, `3 = Uniform (Scale only)`.
    pub axis: usize,
    /// Freeze the fighter's current animation frame while positioning props.
    pub pose_frozen: bool,
    /// Viewport NDC `[x, y]` for 3D surface-snap raycasting (driven by mouse or stick in `Snap` mode).
    pub snap_ndc: [f32; 2],
    /// Latest raycast surface hit on the fighter (for rendering the live 3D snap reticle).
    pub snap_hit: Option<SurfaceHit>,
    /// Undo/redo snapshots of the current fighter's prop list.
    undo: Vec<Vec<PropInstance>>,
    redo: Vec<Vec<PropInstance>>,
    /// Coalesce continuous stick drags into a single undo entry.
    dragging: bool,
    pub status: Option<(u8, String)>,
}

impl Default for PropEditor {
    fn default() -> Self {
        Self {
            active: false,
            selected: None,
            mode: EditMode::Move,
            axis: 1, // Y axis default (height adjustment is the most common first tweak)
            pose_frozen: false,
            snap_ndc: [0.34, 0.12],
            snap_hit: None,
            undo: Vec::new(),
            redo: Vec::new(),
            dragging: false,
            status: None,
        }
    }
}

impl PropEditor {
    pub fn reset_for_fighter(&mut self, props: &[PropInstance]) {
        self.selected = (!props.is_empty()).then_some(0);
        self.undo.clear();
        self.redo.clear();
        self.dragging = false;
        self.pose_frozen = false;
    }

    pub fn open(&mut self, props: &[PropInstance], select_idx: Option<usize>) {
        self.active = true;
        self.dragging = false;
        self.selected = select_idx
            .filter(|&i| i < props.len())
            .or_else(|| (!props.is_empty()).then_some(props.len() - 1));
    }

    pub fn close(&mut self) {
        self.active = false;
        self.dragging = false;
        self.pose_frozen = false;
        self.snap_hit = None;
    }

    pub fn selected_id(&self, props: &[PropInstance]) -> Option<u32> {
        self.selected.and_then(|i| props.get(i)).map(|p| p.id)
    }

    /// Snap the currently selected prop onto a 3D raycast [`SurfaceHit`], automatically switching
    /// its socket, aligning its orientation to the fighter's surface normal, and preserving its
    /// apparent visual size across differently-sized sockets (e.g. Head -> Chest or Hand).
    pub fn apply_surface_hit(&mut self, profile: &FighterProfile, props: &mut [PropInstance], hit: SurfaceHit) -> bool {
        let Some(idx) = self.selected.filter(|&i| i < props.len()) else { return false };
        self.push_undo(props);
        let p = &mut props[idx];
        if let Some(def_sock) = glb_import::lookup_default_socket(&p.prop) {
            let (fit, _) = glb_import::lookup_fit_and_default(&p.prop);
            let old_sock = match p.parent {
                Parent::Socket(s) => s,
                Parent::Prop(_) => def_sock,
            };
            let old_fit = fit.scale_for(profile.socket_or_fallback(old_sock).dimensions);
            let new_fit = fit.scale_for(profile.socket_or_fallback(hit.socket).dimensions);
            for a in 0..3 {
                if new_fit[a] > 1e-4 {
                    p.scale[a] *= old_fit[a] / new_fit[a];
                }
            }
        }
        p.parent = Parent::Socket(hit.socket);
        p.position = hit.local_pos;
        p.rotation_deg = hit.rotation_deg;
        *p = p.clone().clamped();
        self.note(format!("Snapped to {}", hit.socket.name()));
        true
    }

    pub fn push_status(&mut self, msg: impl Into<String>) {
        self.note(msg);
    }

    pub fn gizmo(&self, props: &[PropInstance]) -> GizmoOverlay {
        if !self.active {
            return GizmoOverlay::default();
        }
        let active_axis = if self.axis < 3 { Some(self.axis) } else { None };
        GizmoOverlay {
            selected_id: self.selected_id(props),
            active_axis,
            mode: self.mode.gizmo_mode(),
        }
    }

    fn push_undo(&mut self, props: &[PropInstance]) {
        if self.undo.len() >= MAX_UNDO {
            self.undo.remove(0);
        }
        self.undo.push(props.to_vec());
        self.redo.clear();
    }

    fn note(&mut self, msg: impl Into<String>) {
        self.status = Some((85, msg.into()));
    }

    pub fn next_id(props: &[PropInstance]) -> u32 {
        props.iter().map(|p| p.id).max().unwrap_or(0).saturating_add(1)
    }

    /// Place a new prop from the registry onto the fighter's default socket. Returns the new index.
    pub fn add_prop(&mut self, props: &mut Vec<PropInstance>, prop_id: &str) -> Result<usize, String> {
        if props.len() >= MAX_PROPS_PER_FIGHTER {
            return Err(format!("Prop limit reached ({MAX_PROPS_PER_FIGHTER})"));
        }
        let sock = glb_import::lookup_default_socket(prop_id).ok_or_else(|| format!("Unknown prop: {prop_id}"))?;
        let name = glb_import::lookup_name(prop_id).unwrap_or_else(|| prop_id.to_string());
        self.push_undo(props);
        let id = Self::next_id(props);
        props.push(PropInstance::new(id, prop_id, sock));
        let idx = props.len() - 1;
        self.selected = Some(idx);
        self.note(format!("Placed {name}"));
        Ok(idx)
    }

    /// Duplicate the currently selected prop (preserving its socket/parent and transform).
    pub fn duplicate_selected(&mut self, props: &mut Vec<PropInstance>) -> bool {
        let Some(idx) = self.selected.filter(|&i| i < props.len()) else { return false };
        if props.len() >= MAX_PROPS_PER_FIGHTER {
            self.note(format!("Limit {MAX_PROPS_PER_FIGHTER} props"));
            return false;
        }
        self.push_undo(props);
        let mut copy = props[idx].clone();
        copy.id = Self::next_id(props);
        copy.position[0] = (copy.position[0] + 0.35).clamp(-24.0, 24.0);
        props.push(copy.clamped());
        self.selected = Some(props.len() - 1);
        self.note("Duplicated prop");
        true
    }

    /// Symmetrically mirror the selected prop across X (swapping L/R sockets too).
    pub fn mirror_selected(&mut self, props: &mut Vec<PropInstance>) -> bool {
        let Some(idx) = self.selected.filter(|&i| i < props.len()) else { return false };
        if props.len() >= MAX_PROPS_PER_FIGHTER {
            self.note(format!("Limit {MAX_PROPS_PER_FIGHTER} props"));
            return false;
        }
        self.push_undo(props);
        let mut copy = props[idx].clone();
        copy.id = Self::next_id(props);
        if let Parent::Socket(s) = copy.parent {
            copy.parent = Parent::Socket(s.mirror());
        }
        copy.position[0] = -copy.position[0];
        copy.rotation_deg[1] = -copy.rotation_deg[1];
        copy.rotation_deg[2] = -copy.rotation_deg[2];
        props.push(copy.clamped());
        self.selected = Some(props.len() - 1);
        self.note("Mirrored prop");
        true
    }

    /// Delete the selected prop (and reparent any children onto the deleted prop's parent).
    pub fn delete_selected(&mut self, props: &mut Vec<PropInstance>) -> bool {
        let Some(idx) = self.selected.filter(|&i| i < props.len()) else { return false };
        self.push_undo(props);
        let removed = props.remove(idx);
        for child in props.iter_mut() {
            if child.parent == Parent::Prop(removed.id) {
                child.parent = removed.parent;
            }
        }
        self.selected = if props.is_empty() { None } else { Some(idx.min(props.len() - 1)) };
        self.note("Deleted prop");
        true
    }

    pub fn undo(&mut self, props: &mut Vec<PropInstance>) -> bool {
        let Some(prev) = self.undo.pop() else {
            self.note("Nothing to undo");
            return false;
        };
        self.redo.push(props.clone());
        *props = prev;
        self.selected = if props.is_empty() {
            None
        } else {
            Some(self.selected.unwrap_or(0).min(props.len() - 1))
        };
        self.note("Undo");
        true
    }

    pub fn redo(&mut self, props: &mut Vec<PropInstance>) -> bool {
        let Some(next) = self.redo.pop() else {
            self.note("Nothing to redo");
            return false;
        };
        self.undo.push(props.clone());
        *props = next;
        self.selected = if props.is_empty() {
            None
        } else {
            Some(self.selected.unwrap_or(0).min(props.len() - 1))
        };
        self.note("Redo");
        true
    }

    /// Cycle through all valid attachment targets for the selected prop:
    /// every available [`SocketId`] on `profile`, followed by every non-descendant placed prop.
    pub fn cycle_attachment(&mut self, profile: &FighterProfile, props: &mut [PropInstance], dir: i32) -> bool {
        let Some(idx) = self.selected.filter(|&i| i < props.len()) else { return false };
        let my_id = props[idx].id;
        let mut targets: Vec<Parent> = profile.available_sockets().into_iter().map(Parent::Socket).collect();
        for other in props.iter() {
            if other.id != my_id && !is_descendant(props, other.id, my_id) {
                targets.push(Parent::Prop(other.id));
            }
        }
        if targets.is_empty() {
            return false;
        }
        let cur = targets.iter().position(|&t| t == props[idx].parent).unwrap_or(0);
        let next = (cur as i32 + dir).rem_euclid(targets.len() as i32) as usize;
        self.push_undo(props);
        props[idx].parent = targets[next];
        props[idx].position = [0.0, 0.0, 0.0];
        let label = parent_label(props[idx].parent, props);
        self.note(format!("Attached to {label}"));
        true
    }

    pub fn cycle_tint(&mut self, props: &mut [PropInstance], dir: i32) -> bool {
        let Some(idx) = self.selected.filter(|&i| i < props.len()) else { return false };
        let cur = TINT_SWATCHES.iter().position(|(_, rgba)| *rgba == props[idx].tint).unwrap_or(0);
        let next = (cur as i32 + dir).rem_euclid(TINT_SWATCHES.len() as i32) as usize;
        self.push_undo(props);
        props[idx].tint = TINT_SWATCHES[next].1;
        self.note(format!("Tint: {}", TINT_SWATCHES[next].0));
        true
    }

    /// Process controller input while the Prop Editor is active.
    /// Returns `(changed_props, repaint_crt, closed_editor)`.
    pub fn controls(
        &mut self,
        profile: &FighterProfile,
        props: &mut Vec<PropInstance>,
        press: i32,
        held_buttons: i32,
        stick_x: f32,
        stick_y: f32,
        step_x: i32,
        step_y: i32,
    ) -> (bool, bool, bool) {
        let mut changed = false;
        let mut repaint = false;

        if press & HSD_PAD_B != 0 {
            self.close();
            return (false, true, true);
        }

        // Mode switches on D-pad (matches concept bindings: Up=Move, Right=Rotate, Down=Scale, Left=Attach).
        if press & HSD_PAD_DPADUP != 0 {
            self.mode = EditMode::Move;
            if self.axis > 2 {
                self.axis = 1;
            }
            repaint = true;
        } else if press & HSD_PAD_DPADRIGHT != 0 {
            self.mode = EditMode::Rotate;
            if self.axis > 2 {
                self.axis = 1;
            }
            repaint = true;
        } else if press & HSD_PAD_DPADDOWN != 0 {
            self.mode = EditMode::Scale;
            self.axis = 3; // Uniform scale default
            repaint = true;
        } else if press & HSD_PAD_DPADLEFT != 0 {
            self.mode = match self.mode {
                EditMode::Attach => EditMode::Tint,
                EditMode::Tint => EditMode::Snap,
                _ => EditMode::Attach,
            };
            if self.mode == EditMode::Snap {
                self.note("Aim reticle & press A / Click to snap");
            }
            repaint = true;
        }

        // R cycles active axis (X -> Y -> Z, plus Uniform for Scale), centers reticle in Snap mode, or toggles visibility in Tint mode.
        if press & HSD_PAD_R != 0 {
            if self.mode == EditMode::Snap {
                self.snap_ndc = [0.34, 0.12];
            } else if self.mode == EditMode::Tint {
                if let Some(idx) = self.selected.filter(|&i| i < props.len()) {
                    self.push_undo(props);
                    props[idx].visible = !props[idx].visible;
                    self.note(if props[idx].visible { "Visible" } else { "Hidden" });
                    changed = true;
                }
            } else {
                let count = if self.mode == EditMode::Scale { 4 } else { 3 };
                self.axis = (self.axis + 1) % count;
            }
            repaint = true;
        }

        // Y duplicates, X deletes, Z undoes, A snaps (in Snap mode) or cycles selected prop.
        if press & HSD_PAD_Y != 0 {
            if self.duplicate_selected(props) {
                changed = true;
                repaint = true;
            }
        } else if press & HSD_PAD_X != 0 {
            if self.delete_selected(props) {
                changed = true;
                repaint = true;
            }
        } else if press & HSD_PAD_Z != 0 {
            if self.undo(props) {
                changed = true;
                repaint = true;
            }
        } else if press & HSD_PAD_A != 0 && !props.is_empty() {
            if self.mode == EditMode::Snap {
                if let Some(hit) = self.snap_hit {
                    if self.apply_surface_hit(profile, props, hit) {
                        changed = true;
                        repaint = true;
                    }
                } else {
                    self.note("Aim reticle onto the fighter");
                    repaint = true;
                }
            } else {
                // Cycle through placed props on this fighter so players can select any prop effortlessly.
                let next = (self.selected.unwrap_or(0) + 1) % props.len();
                self.selected = Some(next);
                self.note(format!("Selected prop {}/{}", next + 1, props.len()));
                repaint = true;
            }
        }

        let Some(idx) = self.selected.filter(|&i| i < props.len()) else {
            return (changed, repaint, false);
        };

        // Surface Snap mode: steer the 3D aim reticle across the fighter with the main stick.
        if self.mode == EditMode::Snap {
            let fine = if held_buttons & HSD_PAD_L != 0 { 0.3 } else { 1.0 };
            if stick_x.abs() > 0.14 || stick_y.abs() > 0.14 {
                self.snap_ndc[0] = (self.snap_ndc[0] + stick_x * 0.025 * fine).clamp(-0.95, 0.95);
                self.snap_ndc[1] = (self.snap_ndc[1] + stick_y * 0.025 * fine).clamp(-0.95, 0.95);
                repaint = true;
            }
            return (changed, repaint, false);
        }

        // Discrete modes (Attach / Tint) use stick steps.
        if self.mode == EditMode::Attach {
            if step_x != 0 {
                changed |= self.cycle_attachment(profile, props, step_x);
                repaint = true;
            } else if step_y != 0 {
                if self.mirror_selected(props) {
                    changed = true;
                    repaint = true;
                }
            }
            return (changed, repaint, false);
        }
        if self.mode == EditMode::Tint {
            if step_x != 0 {
                changed |= self.cycle_tint(props, step_x);
                repaint = true;
            } else if step_y != 0 {
                self.push_undo(props);
                props[idx].behaviour = props[idx].behaviour.step(step_y);
                self.note(format!("Motion: {}", props[idx].behaviour.name()));
                changed = true;
                repaint = true;
            }
            return (changed, repaint, false);
        }

        // Continuous manipulation on main stick; hold L for 0.2x fine precision.
        let fine = if held_buttons & HSD_PAD_L != 0 { 0.2 } else { 1.0 };
        let input = if stick_x.abs() > 0.16 {
            stick_x
        } else if stick_y.abs() > 0.16 {
            stick_y
        } else {
            0.0
        };

        if input.abs() > 0.0 {
            if !self.dragging {
                self.push_undo(props);
                self.dragging = true;
            }
            let p = &mut props[idx];
            match self.mode {
                EditMode::Move => {
                    let delta = input * 0.14 * fine;
                    p.position[self.axis.min(2)] += delta;
                }
                EditMode::Rotate => {
                    let delta = input * 3.0 * fine;
                    p.rotation_deg[self.axis.min(2)] += delta;
                }
                EditMode::Scale => {
                    let delta = input * 0.03 * fine;
                    if self.axis >= 3 {
                        for s in &mut p.scale {
                            *s += delta;
                        }
                    } else {
                        p.scale[self.axis] += delta;
                    }
                }
                EditMode::Attach | EditMode::Tint | EditMode::Snap => {}
            }
            *p = p.clone().clamped();
            changed = true;
            repaint = true;
        } else if self.dragging {
            self.dragging = false;
        }

        (changed, repaint, false)
    }

    /// Paint the 512x512 workbench CRT faceplate for the Prop Editor.
    pub fn paint(&self, c: &mut Canvas, font: &mut Font, profile: &FighterProfile, props: &[PropInstance]) {
        let gold = 0xffc84eff;
        let cyan = 0x66f4f0ff;
        let green = 0x4ef6a8ff;
        let cream = 0xf4f0dcff;
        let red = 0xff5a5aff;

        // Upper phosphor CRT header (y = 20..176).
        c.round_box(24., 20., 464., 156., 18., 0x0b1018ff, 0x111824ff, 5.);
        c.vgrad(32., 28., 448., 140., 0x0a1e1cff, 0x123832ff);
        for gy in (42..164).step_by(22) {
            c.rect(36., gy as f32, 440., 1., 0x4ef6a81c);
        }

        let draw_txt = |c: &mut Canvas, font: &mut Font, text: &str, x: f32, y: f32, max_w: f32, size: f32, col: u32, bold: f32| {
            let mut st = TextStyle { bold, ..TextStyle::plain(size, col) };
            st.size *= (max_w / measure(font, text, &st)).min(1.);
            c.text(font, text, x, y, &st);
        };

        let header = format!("{}  •  PROPS ({}/{})", profile.name, props.len(), MAX_PROPS_PER_FIGHTER);
        draw_txt(c, font, &header, 46., 34., 420., 29., gold, 1.5);

        let Some(idx) = self.selected.filter(|&i| i < props.len()) else {
            draw_txt(c, font, "No props placed yet", 48., 84., 416., 24., cream, 1.2);
            draw_txt(c, font, "Press B and pick a prop from the shelf", 48., 122., 416., 19., cyan, 1.0);
            return;
        };

        let p = &props[idx];
        let pname = glb_import::lookup_name(&p.prop).unwrap_or_else(|| p.prop.clone());
        let attach = parent_label(p.parent, props);
        let mot_tag = if p.behaviour == melee_engine::props::model::Behaviour::Rigid {
            String::new()
        } else {
            format!("  [{}]", p.behaviour.name())
        };
        let sub = format!("#{}/{}  {}  @  {}{}", idx + 1, props.len(), pname, attach, mot_tag);
        draw_txt(c, font, &sub, 46., 72., 420., 22., cyan, 1.2);

        let status = self.status.as_ref().map(|(_, m)| m.as_str()).unwrap_or(if self.pose_frozen {
            "POSE FROZEN  •  HOLD L FOR FINE STEP"
        } else {
            "D-PAD MODE  •  R AXIS  •  HOLD L FINE"
        });
        draw_txt(c, font, status, 46., 106., 420., 18., green, 1.1);

        // Mode strip pills (y = 136): 6 modes across the 440px CRT deck.
        let modes = [
            EditMode::Move,
            EditMode::Rotate,
            EditMode::Scale,
            EditMode::Attach,
            EditMode::Tint,
            EditMode::Snap,
        ];
        for (mi, m) in modes.into_iter().enumerate() {
            let bx = 38. + mi as f32 * 73.;
            let on = self.mode == m;
            c.round_box(bx, 134., 69., 24., 6., if on { 0x17423bff } else { 0x101822ff }, if on { gold } else { 0x3b4863ff }, 2.);
            let st = TextStyle { bold: 1.2, ..TextStyle::plain(14., if on { gold } else { 0x9fb0ccff }) };
            let tw = measure(font, m.name(), &st);
            c.text(font, m.name(), bx + 34.5 - tw / 2., 146. - st.size * 0.52, &st);
        }

        // Lower deck: numeric readouts & active axis highlight (y = 190..480).
        let axis_names = ["X", "Y", "Z", "ALL"];
        let axis_cols = [red, green, cyan, gold];
        let rows: [(&str, [f32; 3], EditMode); 3] = [
            ("Position", p.position, EditMode::Move),
            ("Rotation", p.rotation_deg, EditMode::Rotate),
            ("Scale", p.scale, EditMode::Scale),
        ];
        for (ri, (label, vals, rmode)) in rows.into_iter().enumerate() {
            let y = 194. + ri as f32 * 64.;
            let active_row = self.mode == rmode;
            c.round_box(26., y, 460., 54., 10., if active_row { 0x1b3a4cff } else { 0x171e2eff }, if active_row { cyan } else { 0x3a4761ff }, 2.);
            draw_txt(c, font, label, 40., y + 14., 116., 23., if active_row { gold } else { cream }, 1.2);
            for a in 0..3 {
                let cx = 166. + a as f32 * 102.;
                let active_cell = active_row && (self.axis == a || (rmode == EditMode::Scale && self.axis == 3));
                c.round_box(
                    cx,
                    y + 8.,
                    94.,
                    38.,
                    7.,
                    if active_cell { 0x102736ff } else { 0x111724ff },
                    if active_cell { axis_cols[a] } else { 0x2c364aff },
                    if active_cell { 2.5 } else { 1. },
                );
                let txt = if rmode == EditMode::Rotate {
                    format!("{} {:+.0}°", axis_names[a], vals[a])
                } else {
                    format!("{} {:+.2}", axis_names[a], vals[a])
                };
                draw_txt(c, font, &txt, cx + 8., y + 18., 78., 18., if active_cell { gold } else { cream }, 1.1);
            }
        }

        // Attachment / Snap target & Tint deck rows (y = 390..486).
        let att_on = matches!(self.mode, EditMode::Attach | EditMode::Snap);
        c.round_box(26., 390., 460., 42., 9., if att_on { 0x1b3a4cff } else { 0x171e2eff }, if att_on { cyan } else { 0x3a4761ff }, 2.);
        if self.mode == EditMode::Snap {
            draw_txt(c, font, "Snap", 40., 400., 110., 22., gold, 1.2);
            let target = self
                .snap_hit
                .map(|h| format!("{}  •  A / Click", h.socket.name()))
                .unwrap_or_else(|| "Aim on fighter".into());
            draw_txt(c, font, &target, 166., 400., 304., 21., green, 1.2);
        } else {
            draw_txt(c, font, "Attach", 40., 400., 110., 22., if att_on { gold } else { cream }, 1.2);
            draw_txt(c, font, &format!("◀  {attach}  ▶"), 166., 400., 304., 22., cyan, 1.2);
        }

        let tint_on = self.mode == EditMode::Tint;
        c.round_box(26., 440., 460., 42., 9., if tint_on { 0x1b3a4cff } else { 0x171e2eff }, if tint_on { cyan } else { 0x3a4761ff }, 2.);
        draw_txt(c, font, "Tint", 40., 450., 110., 22., if tint_on { gold } else { cream }, 1.2);
        for (ci, (_, rgba)) in TINT_SWATCHES.iter().enumerate() {
            let sx = 166. + ci as f32 * 25.5;
            let on = *rgba == p.tint;
            c.round_box(
                sx - if on { 1.5 } else { 0. },
                448. - if on { 2. } else { 0. },
                if on { 22. } else { 19. },
                if on { 26. } else { 22. },
                4.,
                u32::from_be_bytes(*rgba),
                if on { 0xffffffff } else { 0x111622ff },
                if on { 2.5 } else { 1. },
            );
        }
    }
}

fn is_descendant(props: &[PropInstance], mut candidate: u32, ancestor: u32) -> bool {
    for _ in 0..=props.len() {
        let Some(p) = props.iter().find(|p| p.id == candidate) else { return false };
        match p.parent {
            Parent::Socket(_) => return false,
            Parent::Prop(pid) if pid == ancestor => return true,
            Parent::Prop(pid) => candidate = pid,
        }
    }
    false
}

fn parent_label(parent: Parent, props: &[PropInstance]) -> String {
    match parent {
        Parent::Socket(s) => s.name().to_string(),
        Parent::Prop(pid) => {
            if let Some((i, p)) = props.iter().enumerate().find(|(_, p)| p.id == pid) {
                let name = glb_import::lookup_name(&p.prop).unwrap_or_else(|| p.prop.clone());
                format!("#{} {name}", i + 1)
            } else {
                format!("Prop #{pid}")
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use melee_engine::props::model::SocketId;
    use melee_engine::props::profile::by_fk;

    #[test]
    fn editor_add_duplicate_mirror_delete_and_undo_redo() {
        let falco = by_fk(22).unwrap();
        let mut ed = PropEditor::default();
        let mut props = Vec::new();

        let idx = ed.add_prop(&mut props, "traffic_cone").unwrap();
        assert_eq!(idx, 0);
        assert_eq!(props.len(), 1);
        assert_eq!(props[0].parent, Parent::Socket(SocketId::Head));

        // Attach to HandL then mirror -> creates HandR copy.
        props[0].parent = Parent::Socket(SocketId::HandL);
        props[0].position = [0.5, 0.2, 0.1];
        assert!(ed.mirror_selected(&mut props));
        assert_eq!(props.len(), 2);
        assert_eq!(props[1].parent, Parent::Socket(SocketId::HandR));
        assert!((props[1].position[0] + 0.5).abs() < 1e-5);

        // Parent prop #2 to prop #1, then delete prop #1 -> prop #2 safely reparents to HandL.
        props[1].parent = Parent::Prop(props[0].id);
        ed.selected = Some(0);
        assert!(ed.delete_selected(&mut props));
        assert_eq!(props.len(), 1);
        assert_eq!(props[0].parent, Parent::Socket(SocketId::HandL));

        // Undo restores both props, redo removes again.
        assert!(ed.undo(&mut props));
        assert_eq!(props.len(), 2);
        assert!(ed.redo(&mut props));
        assert_eq!(props.len(), 1);

        // Attachment cycling walks sockets cleanly.
        assert!(ed.cycle_attachment(falco, &mut props, 1));
    }
}
