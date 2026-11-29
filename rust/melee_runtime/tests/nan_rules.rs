//! NaN bits of the runtime's math against Gekko (docs/rust-port/notes/nan.md). Every expected value is a Dolphin
//! (interpreter) result of tools/rust-port/referee/nanprobe.c / nanprobe2.c (row numbers below), not a C-build value.
//! Inputs go through black_box: a constant-folded NaN op takes LLVM's sign, not the run-time x86 one.
use melee_runtime::{gekko, mtx};
use std::hint::black_box as bb;

const QP: u32 = 0x7FC0_0000; // Gekko's default NaN (single)

#[test]
fn estimates_and_conversions() {
    // nanprobe2 rows 0-4: frsqrte(-1) default NaN, frsqrte(+-0) = +-inf, frsqrte(-QNaN) keeps it, fres(0) = +inf
    assert_eq!(melee_core::fp::frsqrte(bb(-1.0)).to_bits(), 0x7FF8_0000_0000_0000);
    assert_eq!(melee_core::fp::frsqrte(bb(0.0)).to_bits(), 0x7FF0_0000_0000_0000);
    assert_eq!(melee_core::fp::frsqrte(bb(-0.0)).to_bits(), 0xFFF0_0000_0000_0000);
    assert_eq!(melee_core::fp::frsqrte(bb(f64::from_bits(0xFFF8_0000_0000_0000))).to_bits(), 0xFFF8_0000_0000_0000);
    assert_eq!((melee_core::fp::fres(bb(0.0)) as f32).to_bits(), 0x7F80_0000);
    // rows 17-20: fctiwz of either NaN is 0x80000000; out of range saturates
    assert_eq!(melee_core::ppc::fctiwz(bb(f64::from_bits(0xFFF8_0000_0000_0000))), i32::MIN);
    assert_eq!(melee_core::ppc::fctiwz(bb(f64::from_bits(0x7FF8_0000_0000_0000))), i32::MIN);
    assert_eq!(melee_core::ppc::fctiwz(bb(1e10)), i32::MAX);
    assert_eq!(melee_core::ppc::fctiwz(bb(-1e10)), i32::MIN);
    assert_eq!(melee_runtime::cabi::f2i32(bb(f64::NAN)), i32::MIN);
    assert_eq!(melee_runtime::cabi::f2i16(bb(f64::NAN)), 0); // fctiwz, then the low half of 0x80000000
}

#[test]
fn msl_sqrtf_never_makes_a_nan() {
    // math_ppc.h's sqrtf returns its argument for x <= 0: no frsqrte of a negative is ever reached
    assert_eq!(gekko::sqrtf(bb(-4.0)), -4.0);
    assert_eq!(gekko::sqrtf(bb(-0.0)).to_bits(), 0x8000_0000);
    assert_eq!(gekko::sqrtf_accurate(bb(-1.0)), -1.0);
}

#[test]
fn psvec_normalize_of_zero_is_gekkos_nan() {
    // nanprobe2 rows 21-25: frsqrte(0) = inf, inf*inf, inf*0.5, fnmsubs(inf, 0, 3) = default NaN (not negated),
    // NaN * inf, then -0 * NaN: every component 7FC00000. (The port gets there through x86's FFC00000 and a negation.)
    for v in [mtx::Vec3 { x: 0.0, y: 0.0, z: 0.0 }, mtx::Vec3 { x: -0.0, y: 0.0, z: -0.0 }] {
        let r = mtx::vec_normalize(&bb(v));
        assert_eq!([r.x.to_bits(), r.y.to_bits(), r.z.to_bits()], [QP; 3]);
    }
}

#[test]
fn ortho_of_a_zero_box_is_gekkos_nan() {
    // a zero-width box: 1/0 = inf, then inf * -0 (fmuls, nanprobe row 25: 7FC00000; x86 gives FFC00000)
    let m = mtx::ortho(bb(0.0), bb(0.0), bb(0.0), bb(0.0), bb(0.0), bb(0.0));
    assert_eq!(m[0][3].to_bits(), QP);
    assert_eq!(m[1][3].to_bits(), QP);
    assert_eq!(m[2][3].to_bits(), QP);
    assert_eq!(m[0][0].to_bits(), 0x7F80_0000);
    let m = mtx::ortho(bb(240.0), bb(0.0), bb(0.0), bb(320.0), bb(0.1), bb(100.0));
    assert!(m.iter().flatten().all(|x| !x.is_nan()));
}
