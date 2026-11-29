//! Dolphin SDK matrix / vector routines. Port of `pc/gameworld/mtx_pc.c` (the PS* stand-ins for
//! the SDK's paired-single asm) and `libs/dolphin/src/dolphin/mtx/mtx44.c`.
//!
//! Every C expression that the real build contracts into `llvm.fmuladd` (clang
//! `-ffp-contract=on`, lowered by gwtool to [`fmadds`]) is written out as [`fmadds`] here; every
//! other operation keeps its C grouping. Contraction rule (clang `tryEmitFMulAdd`): in `A + B`
//! or `A - B`, if A is a multiply it is fused, else if B is; `X - a*b` is `fmadds(-a, b, X)` and
//! `a*b - X` is `fmadds(a, b, -X)`. Calls, casts and statement boundaries stop contraction.
//!
//! Aliasing: the C versions accept `dst == src`; here sources are borrowed and the result is
//! returned by value, which is what the C does through its temporary in the aliased case.

use crate::gekko::{cosf, frsqrte, sinf, sqrtf, tanf};
use melee_core::fp::{fmadds, force25};

pub use melee_core::vec::Vec3;

/// `Quaternion` (`{ f32 x, y, z, w; }`). TODO(move-to-core).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Quaternion {
    pub x: f32,
    pub y: f32,
    pub z: f32,
    pub w: f32,
}
melee_core::gc_layout!(Quaternion, "Quaternion", size 0x10, align 4, [
    x @ 0x0: 4 "f32",
    y @ 0x4: 4 "f32",
    z @ 0x8: 4 "f32",
    w @ 0xC: 4 "f32",
]);

/// `Mtx` = `f32[3][4]` (GC: 0x30 bytes, row-major, same element order natively).
pub type Mtx = [[f32; 4]; 3];
/// `Mtx44` = `f32[4][4]`.
pub type Mtx44 = [[f32; 4]; 4];

pub const IDENTITY: Mtx = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0]];

pub fn identity() -> Mtx {
    #[cfg(feature = "referee")]
    if let Some(r) = crate::referee_leaf::identity() {
        return r;
    }
    IDENTITY
}

/// The psq_st store of a paired-single routine's result (`fp::psq_st`): a denormal element is a signed zero.
#[inline(always)]
fn st_m(mut m: Mtx) -> Mtx {
    for r in m.iter_mut() {
        for e in r.iter_mut() {
            *e = melee_core::fp::psq_st(*e);
        }
    }
    m
}
#[inline(always)]
fn st_v(v: Vec3) -> Vec3 {
    Vec3 { x: melee_core::fp::psq_st(v.x), y: melee_core::fp::psq_st(v.y), z: melee_core::fp::psq_st(v.z) }
}

/// `PSMTXConcat`: the retail paired-single dataflow (see mtx_pc.c). Stored with psq_st ([`st_m`]).
pub fn concat(a: &Mtx, b: &Mtx) -> Mtx {
    #[cfg(feature = "referee")]
    if let Some(r) = crate::referee_leaf::concat(a, b) {
        return r;
    }
    if !melee_core::fp::INSTRUMENTED {
        if let Some(m) = concat_finite(a, b) {
            return st_m(m);
        }
    }
    let mut m = [[0.0f32; 4]; 3];
    for i in 0..3 {
        for j in 0..4 {
            let mut t = b[0][j] * a[i][0];
            t = fmadds(b[1][j], a[i][1], t);
            t = fmadds(b[2][j], a[i][2], t);
            if j == 3 {
                t = fmadds(1.0, a[i][3], t);
            } else if j == 2 {
                t = fmadds(0.0, a[i][3], t);
            }
            m[i][j] = t;
        }
    }
    st_m(m)
}

/// [`concat`]'s arithmetic without `fmadds`' per-step NaN check: the same f32 product and f64-fused steps in the same
/// order, so every non-NaN result has the same bits. `fmadds` only changes a NaN result (an invalid operation gives the
/// default NaN), and a NaN step makes every later step of that element NaN, so a NaN anywhere shows in the output:
/// then None, and [`concat`] runs the step-by-step loop. Branch-free per element (the display walk's skinning
/// matrices go through here: efficiency.md section 3, hotspot 3).
#[inline(always)]
fn concat_finite(a: &Mtx, b: &Mtx) -> Option<Mtx> {
    use melee_core::fp::fmadds_unchecked;
    let mut m = [[0.0f32; 4]; 3];
    let mut nan = false;
    for i in 0..3 {
        for j in 0..4 {
            let mut t = b[0][j] * a[i][0];
            t = fmadds_unchecked(b[1][j], a[i][1], t);
            t = fmadds_unchecked(b[2][j], a[i][2], t);
            if j == 3 {
                t = fmadds_unchecked(1.0, a[i][3], t);
            } else if j == 2 {
                t = fmadds_unchecked(0.0, a[i][3], t);
            }
            nan |= t.is_nan();
            m[i][j] = t;
        }
    }
    (!nan).then_some(m)
}

/// `PSMTXTranspose`: 3x3 transposed, translation cleared.
pub fn transpose(s: &Mtx) -> Mtx {
    #[cfg(feature = "referee")]
    if let Some(r) = crate::referee_leaf::transpose(s) {
        return r;
    }
    // retail: psq_st for every pair but m[2][2] and m[2][3] (stfs), so a denormal there is kept
    let f = melee_core::fp::psq_st;
    [
        [f(s[0][0]), f(s[1][0]), f(s[2][0]), 0.0],
        [f(s[0][1]), f(s[1][1]), f(s[2][1]), 0.0],
        [f(s[0][2]), f(s[1][2]), s[2][2], 0.0],
    ]
}

/// `a*b - c*d` as the C build computes it: the left product fused.
#[inline(always)]
fn diff2(a: f32, b: f32, c: f32, d: f32) -> f32 {
    fmadds(a, b, -(c * d))
}

/// `PSMTXInverse`. `None` when singular (the C leaves `inv` untouched and returns 0).
pub fn inverse(s: &Mtx) -> Option<Mtx> {
    #[cfg(feature = "referee")]
    if let Some(r) = crate::referee_leaf::inverse(s) {
        return r;
    }
    // The retail paired-single PSMTXInverse (libs/dolphin/src/dolphin/mtx/mtx.c), not the C_MTX
    // reference: cofactors as ps_mul + ps_msub (one rounding each), det by ps_mul + 2 ps_madd,
    // 1/det as fres plus one Newton step (-(det*r*r - 2r), ps_nmsub), the translation column by
    // ps_mul + ps_madd + ps_nmadd. pc/gameworld/mtx_pc.c does the same, one statement per rounding.
    let msub = |a: f32, c: f32, b: f32| (a as f64 * c as f64 - b as f64) as f32;
    let c00 = msub(s[1][1], s[2][2], s[2][1] * s[1][2]);
    let c10 = msub(s[1][2], s[2][0], s[2][2] * s[1][0]);
    let c01 = msub(s[2][1], s[0][2], s[0][1] * s[2][2]);
    let c11 = msub(s[2][2], s[0][0], s[0][2] * s[2][0]);
    let c02 = msub(s[0][1], s[1][2], s[1][1] * s[0][2]);
    let c12 = msub(s[0][2], s[1][0], s[1][2] * s[0][0]);
    let c20 = msub(s[1][0], s[2][1], s[1][1] * s[2][0]);
    let c21 = msub(s[0][1], s[2][0], s[0][0] * s[2][1]);
    let c22 = msub(s[0][0], s[1][1], s[0][1] * s[1][0]);
    let mut det = s[0][0] * c00;
    det = fmadds(s[1][0], c01, det);
    det = fmadds(s[2][0], c02, det);
    if det == 0.0 {
        return None;
    }
    let r = melee_core::fp::fres(det as f64) as f32;
    let r2 = r + r;
    let rr = r * r;
    let i = -msub(det, rr, r2);
    let c = [[c00, c01, c02], [c10, c11, c12], [c20, c21, c22]];
    let mut m = [[0.0f32; 4]; 3];
    for r in 0..3 {
        for k in 0..3 {
            m[r][k] = c[r][k] * i;
        }
        let mut t = m[r][0] * s[0][3];
        t = fmadds(m[r][1], s[1][3], t);
        m[r][3] = -fmadds(m[r][2], s[2][3], t);
    }
    Some(st_m(m))
}

/// `PSMTXTrans`.
pub fn trans(x: f32, y: f32, z: f32) -> Mtx {
    #[cfg(feature = "referee")]
    if let Some(r) = crate::referee_leaf::trans(x, y, z) {
        return r;
    }
    [[1.0, 0.0, 0.0, x], [0.0, 1.0, 0.0, y], [0.0, 0.0, 1.0, z]]
}

/// `PSMTXScale`.
pub fn scale(x: f32, y: f32, z: f32) -> Mtx {
    #[cfg(feature = "referee")]
    if let Some(r) = crate::referee_leaf::scale(x, y, z) {
        return r;
    }
    [[x, 0.0, 0.0, 0.0], [0.0, y, 0.0, 0.0], [0.0, 0.0, z, 0.0]]
}

/// `PSMTXRotAxisRad`.
pub fn rot_axis_rad(axis: &Vec3, rad: f32) -> Mtx {
    #[cfg(feature = "referee")]
    if let Some(r) = crate::referee_leaf::rot_axis_rad(axis, rad) {
        return r;
    }
    let s = sinf(rad);
    let c = cosf(rad);
    let t = 1.0f32 - c;
    let v = vec_normalize(axis);
    let (x, y, z) = (v.x, v.y, v.z);
    // The retail paired-single code (80342530), not C_MTXRotAxisRad: xt, yt, zt = x*t, y*t, z*t (ps_muls0), every
    // product rounded on its own and summed by ps_sum0/ps_sum1; only m01 and m10 fuse (fnmsubs/fmadds z*s with xt*y).
    let (xt, yt, zt) = (x * t, y * t, z * t);
    let (xs, ys) = (x * s, y * s);
    let xty = xt * y;
    st_m([
        [xt * x + c, -(z as f64 * s as f64 - xty as f64) as f32, xt * z + ys, 0.0],
        [fmadds(z, s, xty), c + yt * y, yt * z + -xs, 0.0],
        [xt * z + -ys, xs + yt * z, zt * z + c, 0.0],
    ])
}

/// `MTXRotTrig` body. An unknown axis leaves `m` unchanged, as the retail routine does.
pub fn rot_trig(m: &mut Mtx, axis: u8, sin_a: f32, cos_a: f32) {
    match axis {
        b'x' | b'X' => {
            *m = [[1.0, 0.0, 0.0, 0.0], [0.0, cos_a, -sin_a, 0.0], [0.0, sin_a, cos_a, 0.0]];
        }
        b'y' | b'Y' => {
            *m = [[cos_a, 0.0, sin_a, 0.0], [0.0, 1.0, 0.0, 0.0], [-sin_a, 0.0, cos_a, 0.0]];
        }
        b'z' | b'Z' => {
            *m = [[cos_a, -sin_a, 0.0, 0.0], [sin_a, cos_a, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0]];
        }
        _ => {}
    }
}

/// `MTXRotRad`.
pub fn rot_rad(m: &mut Mtx, axis: u8, rad: f32) {
    let s = sinf(rad);
    let c = cosf(rad);
    rot_trig(m, axis, s, c);
}

/// `PSMTXQuat`, the retail paired-single code (libs/dolphin/src/dolphin/mtx/mtx.c, 80342690), not the C_MTX
/// reference: n = (z*z + x*x) + (w*w + y*y) (ps_mul, ps_madd, ps_sum0); s = 2 * fres(n) * (2 - n*fres(n)) (one Newton
/// step, ps_nmsub, then fmuls by 2); each element as one ps_madd/ps_msub/ps_nmsub per lane (one rounding each).
/// The C reference (2/n correctly rounded) is a few ULP off this: notes/fp-audit.md "PSMTXQuat".
/// pc/gameworld/mtx_pc.c does the same, one statement per rounding.
pub fn quat(q: &Quaternion) -> Mtx {
    #[cfg(feature = "referee")]
    if let Some(r) = crate::referee_leaf::quat(q) {
        return r;
    }
    let (x, y, z, w) = (q.x, q.y, q.z, q.w);
    let madd = |a: f32, c: f32, b: f32| (a as f64 * c as f64 + b as f64) as f32;
    let msub = |a: f32, c: f32, b: f32| (a as f64 * c as f64 - b as f64) as f32;
    let nmsub = |a: f32, c: f32, b: f32| -msub(a, c, b);
    let (xx, yy) = (x * x, y * y);
    let (zz_xx, ww_yy) = (madd(z, z, xx), madd(w, w, yy));
    let zz = z * z;
    let n = zz_xx + ww_yy;
    let r = melee_core::fp::fres(n as f64) as f32;
    let s = (r * nmsub(n, r, 2.0)) * 2.0;
    let xx_yy = xx + yy;
    let zz_yy = zz + yy;
    let (yw, xw) = (y * w, x * w);
    let zw = z * w;
    let xy_p = madd(x, y, zw) * s;
    let xy_m = msub(x, y, zw) * s;
    let m22 = nmsub(xx_yy, s, 1.0);
    let m11 = nmsub(zz_xx, s, 1.0);
    let m00 = nmsub(zz_yy, s, 1.0);
    let xz_p = madd(x, z, yw);
    let yz_p = madd(y, z, xw);
    let xz_m = nmsub(yw, 2.0, xz_p) * s;
    let yz_m = nmsub(xw, 2.0, yz_p) * s;
    st_m([
        [m00, xy_m, xz_p * s, 0.0],
        [xy_p, m11, yz_m, 0.0],
        [xz_m, yz_p * s, m22, 0.0],
    ])
}

/// `PSMTXMultVec`: x' = fma(m02, z, m00 x) + (m03 + m01 y), per row. Takes the first 3 rows of a
/// `Mtx` or `Mtx44` alike.
pub fn mult_vec(m: &[[f32; 4]], v: &Vec3) -> Vec3 {
    #[cfg(feature = "referee")]
    if let Some(r) = crate::referee_leaf::mult_vec(m, v) {
        return r;
    }
    let (x, y, z) = (v.x, v.y, v.z);
    let row = |r: usize| {
        let p0 = m[r][0] * x;
        let p1 = m[r][1] * y;
        let s0 = fmadds(m[r][2], z, p0);
        let s1 = m[r][3] + p1;
        s0 + s1
    };
    st_v(Vec3 { x: row(0), y: row(1), z: row(2) })
}

/// `PSMTXMultVecSR`: x' = fma(m02, z, m00 x + m01 y).
pub fn mult_vec_sr(m: &[[f32; 4]], v: &Vec3) -> Vec3 {
    #[cfg(feature = "referee")]
    if let Some(r) = crate::referee_leaf::mult_vec_sr(m, v) {
        return r;
    }
    let (x, y, z) = (v.x, v.y, v.z);
    let row = |r: usize| {
        let s = m[r][0] * x + m[r][1] * y;
        fmadds(m[r][2], z, s)
    };
    st_v(Vec3 { x: row(0), y: row(1), z: row(2) })
}

pub fn vec_add(a: &Vec3, b: &Vec3) -> Vec3 {
    #[cfg(feature = "referee")]
    if let Some(r) = crate::referee_leaf::vec_add(a, b) {
        return r;
    }
    st_v(Vec3 { x: a.x + b.x, y: a.y + b.y, z: a.z + b.z })
}

pub fn vec_sub(a: &Vec3, b: &Vec3) -> Vec3 {
    #[cfg(feature = "referee")]
    if let Some(r) = crate::referee_leaf::vec_sub(a, b) {
        return r;
    }
    st_v(Vec3 { x: a.x - b.x, y: a.y - b.y, z: a.z - b.z })
}

pub fn vec_scale(v: &Vec3, s: f32) -> Vec3 {
    #[cfg(feature = "referee")]
    if let Some(r) = crate::referee_leaf::vec_scale(v, s) {
        return r;
    }
    st_v(Vec3 { x: v.x * s, y: v.y * s, z: v.z * s })
}

/// `PSVECNormalize`: one Newton step on the hardware estimate; NOT correctly rounded, and a
/// zero vector yields non-finite output exactly as on the console.
pub fn vec_normalize(v: &Vec3) -> Vec3 {
    #[cfg(feature = "referee")]
    if let Some(r) = crate::referee_leaf::vec_normalize(v) {
        return r;
    }
    let (x, y, z) = (v.x, v.y, v.z);
    let xx = x * x;
    let yy = y * y;
    // Both double expressions are fma in the C build; the float*float products are exact in
    // double, so the plain double expression gives the same bits.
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
    st_v(Vec3 { x: x * rsqrt, y: y * rsqrt, z: z * rsqrt })
}

/// `PSVECMag`, the retail paired-single code: sqsum = (z*z + x*x) + y*y (ps_madd, ps_sum0), then
/// sqsum * one Newton step of frsqrte (fsel keeps 0 for a zero vector). Not correctly rounded.
pub fn vec_mag(v: &Vec3) -> f32 {
    #[cfg(feature = "referee")]
    if let Some(r) = crate::referee_leaf::vec_mag(v) {
        return r;
    }
    let xx = v.x * v.x;
    let yy = v.y * v.y;
    let xz = (v.z as f64 * v.z as f64 + xx as f64) as f32;
    let sqsum = xz + yy;
    let est = frsqrte(sqsum as f64);
    let n0 = (est * force25(est)) as f32;
    let n1 = (est * 0.5) as f32;
    // retail `fnmsubs f6, f6, f4, f1`: a NaN result (zero vector: inf*0) is Gekko's default NaN, not negated.
    // Written as `-(a*c - 3.0)`, that NaN's sign is LLVM's choice: a release build folds the negation into the
    // operands and stores FFC00000 (tests/nan_rules.rs; docs/rust-port/notes/staletests.md).
    let n2 = melee_core::fp::fnmsubs(n0, sqsum, 3.0);
    let mut r = n2 * n1;
    if !(r >= 0.0) {
        r = sqsum;
    }
    sqsum * r
}

/// `PSVECDotProduct`, the retail paired-single code: fma(x1, x2, y1*y2) (ps_madd) + z1*z2 (ps_sum0).
pub fn vec_dot(a: &Vec3, b: &Vec3) -> f32 {
    #[cfg(feature = "referee")]
    if let Some(r) = crate::referee_leaf::vec_dot(a, b) {
        return r;
    }
    fmadds(a.x, b.x, a.y * b.y) + a.z * b.z
}

/// `PSVECCrossProduct`, the retail paired-single code (ps_msub, then ps_neg for y and z): which
/// product is rounded on its own differs from the C reference in y and z.
pub fn vec_cross(a: &Vec3, b: &Vec3) -> Vec3 {
    #[cfg(feature = "referee")]
    if let Some(r) = crate::referee_leaf::vec_cross(a, b) {
        return r;
    }
    // a*c - p with the product p rounded first, written as a subtraction (as the C's mtx_msub) so a
    // NaN p keeps its sign the way the C build's subsd does.
    let msub = |a: f32, c: f32, p: f32| (a as f64 * c as f64 - p as f64) as f32;
    st_v(Vec3 {
        x: msub(a.y, b.z, b.y * a.z),
        y: -msub(a.x, b.z, b.x * a.z),
        z: -msub(a.y, b.x, b.y * a.x),
    })
}

/// `C_MTXLookAt`.
pub fn look_at(cam_pos: &Vec3, cam_up: &Vec3, target: &Vec3) -> Mtx {
    #[cfg(feature = "referee")]
    if let Some(r) = crate::referee_leaf::look_at(cam_pos, cam_up, target) {
        return r;
    }
    let look = vec_normalize(&vec_sub(cam_pos, target));
    let right = vec_normalize(&vec_cross(cam_up, &look));
    let up = vec_cross(&look, &right);
    // The Dolphin SDK's C is built with MWCC -fp_contract off (configure.py DolphinLib): no fusion.
    let d = |v: &Vec3| -((cam_pos.z * v.z) + ((cam_pos.x * v.x) + (cam_pos.y * v.y)));
    [
        [right.x, right.y, right.z, d(&right)],
        [up.x, up.y, up.z, d(&up)],
        [look.x, look.y, look.z, d(&look)],
    ]
}

/// `MTXLightFrustum`.
#[allow(clippy::too_many_arguments)]
pub fn light_frustum(
    t: f32, b: f32, l: f32, r: f32, n: f32, scale_s: f32, scale_t: f32, trans_s: f32, trans_t: f32,
) -> Mtx {
    let mut m = [[0.0f32; 4]; 3];
    let tmp = 1.0f32 / (r - l);
    m[0][0] = scale_s * (2.0 * n * tmp);
    m[0][2] = fmadds(scale_s, tmp * (r + l), -trans_s);
    let tmp = 1.0f32 / (t - b);
    m[1][1] = scale_t * (2.0 * n * tmp);
    m[1][2] = fmadds(scale_t, tmp * (t + b), -trans_t);
    m[2][2] = -1.0;
    m
}

/// `MTXLightPerspective`.
pub fn light_perspective(
    fov_y: f32, aspect: f32, scale_s: f32, scale_t: f32, trans_s: f32, trans_t: f32,
) -> Mtx {
    #[cfg(feature = "referee")]
    if let Some(r) = crate::referee_leaf::light_perspective(fov_y, aspect, scale_s, scale_t, trans_s, trans_t) {
        return r;
    }
    let mut m = [[0.0f32; 4]; 3];
    let angle = (0.5f32 * fov_y) * 0.017453293f32;
    let cot = 1.0f32 / tanf(angle);
    // an invalid product / quotient (inf * 0, inf / inf) stores Gekko's default NaN (`fp::fmuls`, `fp::invalid_nan`)
    let ca = melee_core::fp::invalid_nan(cot / aspect, cot, aspect);
    m[0][0] = melee_core::fp::fmuls(scale_s, ca);
    m[0][2] = -trans_s;
    m[1][1] = melee_core::fp::fmuls(cot, scale_t);
    m[1][2] = -trans_t;
    m[2][2] = -1.0;
    m
}

/// `MTXLightOrtho`.
#[allow(clippy::too_many_arguments)]
pub fn light_ortho(
    t: f32, b: f32, l: f32, r: f32, scale_s: f32, scale_t: f32, trans_s: f32, trans_t: f32,
) -> Mtx {
    #[cfg(feature = "referee")]
    if let Some(r) = crate::referee_leaf::light_ortho(t, b, l, r, scale_s, scale_t, trans_s, trans_t) {
        return r;
    }
    let mut m = [[0.0f32; 4]; 3];
    let tmp = 1.0f32 / (r - l);
    m[0][0] = 2.0 * tmp * scale_s;
    // retail MTXLightOrtho (80342A20, the SDK is built with contraction off): `fmuls` then `fadds`, not fused
    // (the x86 C fused it; pure_mtx_pc "lightortho", docs/rust-port/notes/staletests.md)
    m[0][3] = trans_s + scale_s * (tmp * -(r + l));
    let tmp = 1.0f32 / (t - b);
    m[1][1] = 2.0 * tmp * scale_t;
    m[1][3] = trans_t + scale_t * (tmp * -(t + b));
    m[2][3] = 1.0;
    m
}

/// `MTXFrustum` (mtx44.c).
pub fn frustum(t: f32, b: f32, l: f32, r: f32, n: f32, f: f32) -> Mtx44 {
    let mut m = [[0.0f32; 4]; 4];
    let tmp = 1.0f32 / (r - l);
    m[0][0] = 2.0 * n * tmp;
    m[0][2] = tmp * (r + l);
    let tmp = 1.0f32 / (t - b);
    m[1][1] = 2.0 * n * tmp;
    m[1][2] = tmp * (t + b);
    let tmp = 1.0f32 / (f - n);
    m[2][2] = -n * tmp;
    m[2][3] = tmp * -(f * n);
    m[3][2] = -1.0;
    m
}

/// `MTXPerspective` (mtx44.c).
pub fn perspective(fov_y: f32, aspect: f32, n: f32, f: f32) -> Mtx44 {
    #[cfg(feature = "referee")]
    if let Some(r) = crate::referee_leaf::perspective(fov_y, aspect, n, f) {
        return r;
    }
    let mut m = [[0.0f32; 4]; 4];
    let angle = (0.5f32 * fov_y) * 0.017453293f32;
    let cot = 1.0f32 / tanf(angle);
    m[0][0] = cot / aspect;
    m[1][1] = cot;
    let tmp = 1.0f32 / (f - n);
    m[2][2] = -n * tmp;
    m[2][3] = tmp * -(f * n);
    m[3][2] = -1.0;
    m
}

/// `MTXOrtho` (mtx44.c).
///
/// A zero-width box (`r == l`, `t == b` or `f == n`; the engine sets one up every frame, notes/nan.md) gives
/// `tmp = inf` and `inf * -0`: an invalid operation, whose default NaN is 7FC00000 on Gekko and FFC00000 on x86.
/// [`invalid_nan`] stores the console's bits. Render-side only (a projection matrix, never hashed).
pub fn ortho(t: f32, b: f32, l: f32, r: f32, n: f32, f: f32) -> Mtx44 {
    use melee_core::fp::invalid_nan;
    let mut m = [[0.0f32; 4]; 4];
    let tmp = 1.0f32 / (r - l);
    m[0][0] = 2.0 * tmp;
    let s = -(r + l);
    m[0][3] = invalid_nan(tmp * s, tmp, s);
    let tmp = 1.0f32 / (t - b);
    m[1][1] = 2.0 * tmp;
    let s = -(t + b);
    m[1][3] = invalid_nan(tmp * s, tmp, s);
    let tmp = 1.0f32 / (f - n);
    m[2][2] = -1.0 * tmp;
    m[2][3] = invalid_nan(-f * tmp, -f, tmp);
    m[3][3] = 1.0;
    m
}

#[cfg(test)]
mod concat_fast_path {
    use super::*;
    use melee_core::fp::fmadds;

    /// `concat` as it was before the branch-free path: fmadds step by step, then psq_st.
    fn concat_reference(a: &Mtx, b: &Mtx) -> Mtx {
        let mut m = [[0.0f32; 4]; 3];
        for i in 0..3 {
            for j in 0..4 {
                let mut t = b[0][j] * a[i][0];
                t = fmadds(b[1][j], a[i][1], t);
                t = fmadds(b[2][j], a[i][2], t);
                if j == 3 {
                    t = fmadds(1.0, a[i][3], t);
                } else if j == 2 {
                    t = fmadds(0.0, a[i][3], t);
                }
                m[i][j] = t;
            }
        }
        st_m(m)
    }

    /// Every element bit for bit, over random matrices salted with the special values: NaNs (quiet, signalling,
    /// payloads, both signs), infinities, signed zeros, denormals, the smallest normals and values near overflow.
    #[test]
    fn same_bits_as_the_fmadds_loop() {
        let specials: [u32; 16] = [
            0x7FC0_0000, 0xFFC0_0000, 0x7FC0_0001, 0x7F80_0001, 0x7F80_0000, 0xFF80_0000, 0x0000_0000, 0x8000_0000,
            0x0000_0001, 0x8040_0000, 0x0080_0000, 0x8080_0000, 0x7F7F_FFFF, 0xFF7F_FFFF, 0x3F80_0000, 0x1F80_0000,
        ];
        let mut s: u64 = 0x9E37_79B9_7F4A_7C15;
        let mut next = || {
            s ^= s << 13;
            s ^= s >> 7;
            s ^= s << 17;
            s
        };
        for round in 0..200_000u32 {
            let mut m = [[[0.0f32; 4]; 3]; 2];
            for e in m.iter_mut().flat_map(|x| x.iter_mut().flatten()) {
                let r = next();
                *e = match r % 16 {
                    0 => f32::from_bits(specials[(r >> 8) as usize % 16]),
                    // tiny / huge magnitudes, so products underflow to denormals or overflow to inf
                    1 => f32::from_bits(((r >> 8) as u32 & 0x807F_FFFF) | (((r >> 40) as u32 % 24) << 23)),
                    2 => f32::from_bits(((r >> 8) as u32 & 0x807F_FFFF) | ((230 + (r >> 40) as u32 % 24) << 23)),
                    _ => ((r >> 16) as i32 as f32) / 65536.0,
                };
            }
            let (a, b) = (m[0], m[1]);
            let (x, y) = (concat(&a, &b), concat_reference(&a, &b));
            for i in 0..3 {
                for j in 0..4 {
                    assert_eq!(x[i][j].to_bits(), y[i][j].to_bits(), "round {round} element {i},{j}: a {a:?} b {b:?}");
                }
            }
        }
    }
}
