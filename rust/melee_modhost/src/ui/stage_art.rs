//! Stage icons, previews and name plates for the presentation layer (the set flow's strike board), read by the engine
//! from the player's own stage-select file at boot (melee_engine::stage_art) and handed here. Presentation only: never
//! read by a sim, never stored.

pub use super::fighter_art::Pic;
use std::sync::Mutex;

/// A stage's art by external stage id. None where the disc has no picture for it (the board draws DISC ART).
pub struct StageArt {
    pub id: u16,
    pub icon: Option<Pic>,
    pub preview: Option<Pic>,
    pub name: Option<Pic>,
}

static ART: Mutex<Vec<StageArt>> = Mutex::new(Vec::new());

/// Replace the art (the engine, once at boot).
pub fn set(v: Vec<StageArt>) {
    *ART.lock().unwrap_or_else(|e| e.into_inner()) = v;
}

/// Stage `id`'s icon (`which` 0), preview (1) or name plate (2), cloned; None when the disc had none.
pub fn get(id: u16, which: i32) -> Option<Pic> {
    let a = ART.lock().unwrap_or_else(|e| e.into_inner());
    let e = a.iter().find(|a| a.id == id)?;
    match which {
        0 => e.icon.clone(),
        1 => e.preview.clone(),
        2 => e.name.clone(),
        _ => None,
    }
}
