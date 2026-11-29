//! Vec2 / Vec3 and the SDK vector ops group 2 needs.
//!
//! Vec2/Vec3 and frsqrte now come from melee_core. This crate keeps its own PSVECNormalize because it was
//! verified against mplib.c; melee_runtime::mtx::vec_normalize is the group-1 copy (dedupe next).

use crate::gekko::{force25, frsqrte};

pub use melee_core::vec::{Vec2, Vec3};

/// `PSVECNormalize` as emulated by pc/gameworld/mtx_pc.c (one Newton step over the hardware
/// frsqrte estimate; NOT a correctly rounded normalize).
pub fn ps_vec_normalize(v: Vec3) -> Vec3 {
    let (x, y, z) = (v.x, v.y, v.z);
    let xx = x * x;
    let yy = y * y;
    let xz = (z as f64 * z as f64 + xx as f64) as f32;
    let sqsum = xz + yy;
    let est = frsqrte(sqsum as f64);
    let n0 = (est * force25(est)) as f32;
    let n1 = (est * 0.5) as f32;
    // retail `fnmsubs f6, f6, f4, f1`: a NaN result (zero vector: inf*0) is Gekko's default NaN, not negated.
    // Written as `-(a*c - 3.0)`, that NaN's sign is LLVM's choice: a release build folds the negation into the
    // operands and stores FFC00000 (tests/nan_rules.rs; docs/rust-port/notes/staletests.md).
    let n2 = melee_core::fp::fnmsubs(n0, sqsum, 3.0);
    let rsqrt = n2 * n1;
    // stored with psq_st: a denormal component is a signed zero (melee_core::fp::psq_st)
    let f = melee_core::fp::psq_st;
    Vec3 { x: f(x * rsqrt), y: f(y * rsqrt), z: f(z * rsqrt) }
}
