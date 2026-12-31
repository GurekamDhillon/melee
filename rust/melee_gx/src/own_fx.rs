//! Custom Workshop effect cards and shader VM primitives.
//! Built cleanly from the recovered `.fx` presets and `spike/closet` API contracts.

pub mod cards;

/// The drawing family a card program targets.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(u8)]
pub enum Drawing {
    Shine,
    Laser,
    FireBird,
    Aura,
    /// A compiled card program indexed into [`cards::PRESETS`].
    Card0,
    Card1,
    Card2,
    Card3,
    Card4,
}

pub const CARDS: [Drawing; cards::PRESETS.len()] = [
    Drawing::Card0,
    Drawing::Card1,
    Drawing::Card2,
    Drawing::Card3,
    Drawing::Card4,
];

/// Compile an `FX1:<hex>` share seed directly into a validated VM program.
pub fn seed_program(seed: &str) -> Result<cards::Program, String> {
    cards::seed_program(seed)
}
