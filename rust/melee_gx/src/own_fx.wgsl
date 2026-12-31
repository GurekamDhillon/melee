// A costume's own drawings, over the corners of a quad: q is -1..1 with y up (the laser: half the bolt's height is 1;
// the Fire Bird: y runs from the fighter into the flame), sizes are in it. Colours are flat and
// premultiplied; `back` lies behind the fighter, `front` before it.
struct OwnFx {
    q: vec2f,
    px: f32, // a pixel's size
    a: f32, // frames since the start
    s: f32, // the state's frames (0: not in it)
    front: bool,
    c0: vec3f,
    c1: vec3f,
    c2: vec3f,
    tune: vec4f,
};
const OWN_W = vec3f(1.0, 0.98, 0.94);
const OWN_K = vec3f(0.05, 0.05, 0.11);

fn own_over(c: vec4f, rgb: vec3f, a: f32) -> vec4f {
    return vec4f(rgb * a, a) + c * (1.0 - a);
}
fn own_aa(d: f32, px: f32) -> f32 {
    return clamp(0.5 - d / px, 0.0, 1.0);
}
fn own_hex(q: vec2f, r: f32) -> f32 {
    let p = abs(q.yx);
    return max(p.x * 0.866 + p.y * 0.5, p.y) - r;
}
fn own_dots(p: vec2f, cell: f32, angle: f32, amount: f32, px: f32) -> f32 {
    let c = cos(angle);
    let s = sin(angle);
    let q = fract(vec2f(c * p.x + s * p.y, c * p.y - s * p.x) / cell) - 0.5;
    return own_aa((length(q) - amount * 0.72) * cell, px);
}

// Faceted hexagon / halo / diamond shield with a rotating inner rim; first frame flashes white.
fn own_shine(i: OwnFx) -> vec4f {
    var c = vec4f(0.0);
    let rf = min(i.s, 1.0);
    let ca = mix(i.c0, i.c1, rf);
    let cb = mix(i.c1, i.c2, rf);
    let ce = mix(i.c2, i.c0, rf);
    let r = 0.72 * (1.0 - select(0.02 * sin(i.a * 0.5), 0.0, i.a < 3.0));
    let d = select(own_hex(i.q, r), select(length(i.q) - r, (abs(i.q.x) + abs(i.q.y)) * 0.8 - r, i.tune.w > 1.5), i.tune.w > 0.5);
    let flash = step(i.a, 1.0);
    if (!i.front) {
        let k = clamp(1.0 + d / r, 0.0, 1.0);
        let angle = atan2(i.q.y, i.q.x + 0.00001);
        let facet = abs(fract(angle * 0.95493 + 0.5) - 0.5) * 2.0;
        let sweep = pow(0.5 + 0.5 * cos(angle * 3.0 - i.a * 0.27), 4.0);
        let glass = mix(ca, cb, facet);
        c = own_over(c, mix(glass, OWN_W, sweep * 0.8 * i.tune.z), own_aa(d, i.px) * (min(1.0, 0.28 * i.tune.y + 0.7 * k * k)));
        return own_over(c, OWN_W, flash * own_aa(d, i.px));
    }
    c = own_over(c, select(ca, OWN_W, flash > 0.5), own_aa(abs(d + 0.032) - 0.034 * i.tune.x, i.px));
    c = own_over(c, ce, own_aa(abs(d + 0.098) - 0.014, i.px) * (1.0 - flash));
    c = own_over(c, OWN_K, own_aa(abs(own_hex(i.q + vec2f(0.022, -0.018), r)) - 0.011, i.px));
    let rot = vec2f(cos(i.a * 0.052), sin(i.a * 0.052));
    let spun = vec2f(dot(i.q, rot), dot(i.q, vec2f(-rot.y, rot.x)));
    let inner_d = select(own_hex(spun, r * 0.72), select(length(spun) - r * 0.72, (abs(spun.x) + abs(spun.y)) * 0.8 - r * 0.72, i.tune.w > 1.5), i.tune.w > 0.5);
    c = own_over(c, cb, own_aa(abs(inner_d) - 0.022 * i.tune.x, i.px));
    let p = abs(i.q);
    let corner = select(2.0, min(length(p - vec2f(0.0, r * 1.105)), length(p - vec2f(r * 0.96, r * 0.554))), i.tune.w < 0.5);
    c = own_over(c, ce, own_aa(corner - 0.108, i.px));
    c = own_over(c, OWN_W, own_aa(corner - 0.066, i.px));
    let g = (i.s - 1.0) / 12.0;
    let ring = select(0.0, own_aa(abs(own_hex(i.q, r * (1.0 - g * 0.45))) - 0.02 * (1.0 - g), i.px), i.s > 0.0 && g < 1.0);
    return own_over(c, OWN_W, ring);
}

fn own_random(k: f32, t: f32) -> f32 {
    return fract(sin(k * 127.1 + t * 311.7) * 43758.5453) - 0.5;
}

// Tail to tip in item space: 0 = Plasma, 1 = Comet, 2 = Arc.
fn own_laser(i: OwnFx) -> vec4f {
    let l = max(i.s / 256.0, 0.01);
    let x = i.q.x;
    let y = i.q.y;
    let u = clamp(0.5 + x / (2.0 * l), 0.0, 1.0);
    let cap = max(abs(x) - l, 0.0);
    let edge = 1.0 - smoothstep(2.25, 3.0, max(abs(y), cap));
    let nose = length(vec2f((x - l + 0.85) * 0.52, y));
    var d = length(vec2f(cap, y));
    var power = 0.58 + 0.42 * u;
    var radius = 0.52;
    var light = 0.0;
    if (i.tune.w > 1.5) {
        // Arc: high-voltage discharge jumping between endpoints with secondary filament.
        let k = x * 0.63 - i.a * 0.85;
        let bend = mix(own_random(floor(k), 1.0), own_random(floor(k) + 1.0, 1.0), fract(k));
        let offset = 2.45 * i.tune.z * bend * sin(3.14159 * u);
        d = length(vec2f(cap, y - offset));
        radius = 0.28 + 0.16 * abs(offset);
        light = 0.46 * exp(-2.8 * abs(y + offset * 0.55) - cap);
    } else if (i.tune.w > 0.5) {
        // Comet: concentrated burning head trailing an evaporating plasma wake.
        let wake = y + (1.0 - u) * 0.64 * i.tune.z * sin(x * 0.72 + i.a * 0.45);
        d = length(vec2f(cap, wake));
        power = max(0.10, u * u);
        radius = 0.15 + 0.92 * u * u;
        light = 0.88 * exp(-nose * nose * 0.54) + 0.38 * u * exp(-abs(wake) - cap);
    } else {
        // Plasma: luminous continuous bolt with travelling harmonic pulses.
        radius += 0.15 * i.tune.z * cos(x * 0.48 + i.a * 0.55);
        light = 0.46 * exp(-nose * nose);
    }
    let core = own_aa(d - radius * i.tune.x, max(0.42, i.px)) * power;
    let glow = power * exp(-0.68 * d * d / max(0.35, i.tune.x)) + light;
    let outer_col = mix(i.c0, i.c1, 0.38 * u);
    let core_col = mix(i.c2, OWN_W, 0.52);
    return vec4f((outer_col * glow * i.tune.y + core_col * core * (0.75 + 0.35 * i.tune.y)) * edge, min(1.0, core * edge));
}

fn own_noise(p: vec2f) -> f32 {
    let i = floor(p);
    let u = smoothstep(vec2f(0.0), vec2f(1.0), p - i);
    return mix(mix(own_random(i.x, i.y), own_random(i.x + 1.0, i.y), u.x), mix(own_random(i.x, i.y + 1.0), own_random(i.x + 1.0, i.y + 1.0), u.x), u.y);
}
fn own_flicker(p: vec2f) -> f32 {
    return own_noise(p) * 0.55 + own_noise(p * 2.1 + 7.0) * 0.3 + own_noise(p * 4.3 + 3.0) * 0.15;
}

// Fire Bird / Fire Fox: 0 = Wings (3 feather pairs), 1 = Flame (pure inferno), 2 = Plume (single swept crest).
fn own_fire_bird(i: OwnFx) -> vec4f {
    let t = min(i.a / 42.0, 1.0);
    let go = min(i.a / 30.0, 1.0);
    let len = select(0.62 + 0.2 * t, 0.95 + 0.75 * sin(min(go * 1.3, 1.0) * 3.1416), i.s > 0.0);
    let wide = select(0.3 + 0.12 * t, 0.36, i.s > 0.0) * i.tune.x;
    let q = i.q;
    let x = clamp(q.y / len, 0.0, 1.0);
    let n = i.tune.z * own_flicker(vec2f(q.x * 4.5, q.y * 2.6 - i.a * 0.16));
    let n2 = own_flicker(vec2f(q.x * 7.0 + 9.0, q.y * 3.4 - i.a * 0.22));
    let body = wide * select(pow(1.0 - x, 0.72), sqrt(max(0.0, 1.0 - q.y * q.y / 0.16)), q.y < 0.0);
    let d = max(abs(q.x + n * 0.4 * x) - body - n2 * 0.2 * (0.35 + x) + 0.6 * max(q.y - len, 0.0), -q.y - 0.4);
    var c = vec4f(0.0);
    let feathers = select(3.0, select(0.0, 1.0, i.tune.w > 1.5), i.tune.w > 0.5);
    for (var j = 0.0; j < feathers; j += 1.0) {
        let reach = (0.96 - j * 0.24 + 0.07 * sin(i.a * 0.45 + j)) * select(1.0, 1.72, i.s > 0.0);
        let v = clamp((q.y + 0.22) / reach, 0.0, 1.0);
        let spine = 0.12 + (0.49 + 0.1 * j) * sqrt(v) + n * 0.14 * v;
        let feather = max(abs(abs(q.x) - spine) - 0.15 * (1.0 - v), max(-q.y - 0.22, q.y + 0.22 - reach));
        c = own_over(c, i.c0, own_aa(feather - 0.025, i.px));
        c = own_over(c, i.c1, own_aa(feather, i.px));
        c = own_over(c, mix(i.c2, OWN_W, 0.55), own_aa(feather + 0.052, i.px));
    }
    c = own_over(c, OWN_K, own_aa(d - 0.014, i.px));
    c = own_over(c, i.c0, own_aa(d, i.px));
    c = own_over(c, i.c1, own_aa(d + 0.075, i.px));
    c = own_over(c, i.c1, own_aa(d + 0.012, i.px) * own_dots(q, 0.07, 0.26, 0.62 * smoothstep(0.012, 0.085, -d), i.px));
    c = own_over(c, i.c2, own_aa(d + 0.165, i.px));
    c = own_over(c, i.c2, own_aa(d + 0.085, i.px) * own_dots(q + vec2f(0.022, -0.02), 0.07, 1.31, 0.62 * smoothstep(0.09, 0.17, -d), i.px));
    return own_over(c, mix(i.c2, OWN_W, 0.7), own_aa(d + 0.26 / max(0.3, i.tune.y), i.px));
}

// Universal special-move energy shader for the 26-fighter cast: 0 Vortex, 1 Glyph, 2 Blaze, 3 Bolt, 4 Frost, 5 Orbit.
fn own_aura(i: OwnFx) -> vec4f {
    let q = i.q;
    let r = length(q);
    let ang = atan2(q.y, q.x + 0.00001);
    let fade = 1.0 - smoothstep(0.76, 1.0, r);
    let hot = mix(i.c2, OWN_W, 0.55);
    if (i.tune.w > 4.5) {
        // Orbit: three tilted rings, each with a bright mote running round it.
        var line_n = 0.0;
        var mote_n = 0.0;
        for (var k = 0; k < 3; k++) {
            let turn_n = f32(k) * 1.0472 + i.a * 0.012 * i.tune.z;
            let u = vec2f(q.x * cos(turn_n) + q.y * sin(turn_n), (q.y * cos(turn_n) - q.x * sin(turn_n)) * 2.9);
            let size_n = 0.74 * min(1.18, 0.68 + 0.32 * i.tune.x);
            line_n += exp(-abs(length(u) - size_n) * 22.0 / i.tune.x);
            let go_n = i.a * 0.14 * i.tune.z + f32(k) * 2.1;
            mote_n += exp(-length(u - size_n * vec2f(cos(go_n), sin(go_n))) * 9.0 / i.tune.x);
        }
        let rgb = (i.c0 * line_n * 0.6 + i.c1 * (line_n * 0.4 + mote_n) + hot * mote_n * 0.8) * i.tune.y * fade;
        return vec4f(rgb, min(0.55, (line_n * 0.35 + mote_n * 0.5) * fade));
    }
    if (i.tune.w > 3.5) {
        // Frost: six-fold crystal spears with side barbs.
        let sector_n = 1.0472;
        let a6_n = ang + i.a * 0.006 * i.tune.z;
        let a1_n = abs(a6_n - sector_n * round(a6_n / sector_n));
        let u = vec2f(cos(a1_n), sin(a1_n)) * r;
        let reach_n = 0.82 * min(1.18, 0.68 + 0.32 * i.tune.x);
        var d_n = max(u.y - 0.05 * i.tune.x * (1.0 - u.x / reach_n), u.x - reach_n);
        for (var k = 1; k < 4; k++) {
            let from_n = f32(k) * reach_n * 0.24;
            let v_n = vec2f(u.x - from_n, u.y);
            d_n = min(d_n, max(abs(v_n.y - v_n.x * 1.2) - 0.014, max(v_n.x - 0.17 * reach_n, -v_n.x)));
        }
        let body_n = smoothstep(0.025, -0.01, d_n);
        let glow_n = exp(-max(d_n, 0.0) * 16.0 / i.tune.x) * fade;
        let glint_n = pow(0.5 + 0.5 * sin(r * 11.0 - i.a * 0.2), 6.0) * body_n;
        let rgb = (i.c0 * glow_n * 0.6 + i.c1 * body_n * 0.7 + hot * (glint_n + body_n * 0.3)) * i.tune.y * fade;
        return vec4f(rgb, min(0.62, (body_n * 0.6 + glow_n * 0.25) * fade));
    }
    if (i.tune.w > 2.5) {
        // Bolt: jagged arcs that jump to new paths.
        let beat_n = floor(i.a * 0.09 * i.tune.z);
        var core_n = 0.0;
        var glow_n = 0.0;
        for (var k = 0; k < 4; k++) {
            let seed_n = beat_n * 7.3 + f32(k) * 31.7;
            let dir_n = f32(k) * 1.5708 + fract(sin(seed_n) * 437.5) * 1.4;
            let u = vec2f(q.x * cos(dir_n) + q.y * sin(dir_n), q.y * cos(dir_n) - q.x * sin(dir_n));
            let x_n = u.x * 7.0 + seed_n;
            let zig_n = (abs(fract(x_n * 0.5) - 0.5) - 0.25) * 0.42 + (abs(fract(x_n * 1.37) - 0.5) - 0.25) * 0.2;
            let d_n = abs(u.y - zig_n * smoothstep(0.05, 0.3, u.x));
            let along_n = step(0.08, u.x) * (1.0 - smoothstep(0.5, 0.94, u.x / min(1.18, 0.68 + 0.32 * i.tune.x)));
            core_n += exp(-d_n * 60.0 / i.tune.x) * along_n;
            glow_n += exp(-d_n * 13.0 / i.tune.x) * along_n;
        }
        let rgb = (i.c0 * glow_n * 0.55 + i.c1 * (glow_n * 0.35 + core_n * 0.8) + hot * core_n) * i.tune.y * fade;
        return vec4f(rgb, min(0.55, (core_n * 0.6 + glow_n * 0.2) * fade));
    }
    if (i.tune.w > 1.5) {
        // Blaze: turbulent rising flame & electric surge corona.
        let n = own_flicker(vec2f(q.x * 3.8, q.y * 3.2 - i.a * 0.22)) * i.tune.z;
        let reach = 0.62 * i.tune.x * (0.72 + 0.34 * clamp(q.y + 0.5, 0.0, 1.2)) + n * 0.32;
        let d = r - reach;
        let body = smoothstep(0.14, -0.05, d) * fade;
        let core = smoothstep(0.02, -0.18, d) * fade;
        let arcs = pow(max(0.0, cos(ang * (5.0 + i.s) + n * 4.5 - i.a * 0.24)), 6.0) * exp(-abs(d) * 7.0);
        let rgb = (i.c0 * body * 0.55 + i.c1 * (body * 0.25 + arcs * 0.8) + hot * (core * 0.35 + arcs * 0.45)) * min(i.tune.y, 1.2);
        return vec4f(rgb, min(0.5, body * 0.4));
    }
    if (i.tune.w > 0.5) {
        // Glyph: refractive crystalline hex seal with counter-spinning inner facets.
        let rot = vec2f(cos(i.a * 0.07), sin(i.a * 0.07));
        let q1 = vec2f(dot(q, rot), dot(q, vec2f(-rot.y, rot.x)));
        let q2 = vec2f(dot(q, vec2f(rot.x, -rot.y)), dot(q, rot.yx));
        let h1 = own_hex(q1, 0.60 * min(1.18, 0.65 + 0.35 * i.tune.x));
        let h2 = own_hex(q2, 0.40 * min(1.18, 0.65 + 0.35 * i.tune.x));
        let rim = exp(-abs(h1) * 20.0 / i.tune.x) + exp(-abs(h2) * 24.0 / i.tune.x) * 0.85;
        let sheen = smoothstep(0.05, -0.05, h1) * (0.22 + 0.35 * pow(0.5 + 0.5 * cos(ang * 3.0 - i.a * 0.22), 3.0) * i.tune.z);
        let stars = pow(max(0.0, cos(ang * 6.0 - i.a * 0.07)), 10.0) * exp(-abs(h1) * 9.0);
        let rgb = (i.c0 * sheen + i.c1 * rim * 0.9 + hot * (rim * 0.45 + stars * 1.1)) * i.tune.y * fade;
        return vec4f(rgb, min(0.62, (sheen * 0.7 + rim * 0.35) * fade));
    }
    // Vortex: spiraling plasma blades + expanding shockwave ring.
    let spiral = 0.5 + 0.5 * sin(ang * (4.0 + i.s) - r * 5.5 * i.tune.z + i.a * 0.26);
    let arms = pow(spiral, 3.0) * exp(-max(0.0, r - 0.16) * 2.4 / max(0.45, i.tune.x));
    let pulse_r = (0.24 + 0.46 * fract(i.a * 0.045)) * min(1.18, 0.68 + 0.32 * i.tune.x);
    let ring = exp(-abs(r - pulse_r) * 18.0 / i.tune.x);
    let center = exp(-r * r * 6.5);
    let rgb = (i.c0 * arms * 0.9 + i.c1 * (arms * 0.6 + ring * 0.95) + hot * (ring * 0.55 + center * 0.9)) * i.tune.y * fade;
    return vec4f(rgb, min(0.60, (arms * 0.42 + ring * 0.32 + center * 0.35) * fade));
}

fn own_input(drawing: u32, at: vec4f, k0: vec4f, k1: vec4f, k2: vec4f, k3: vec4f) -> OwnFx {
    let n = round(k3 * 255.0);
    let s = n.b + n.a * 256.0;
    var q = at.rg / at.a * 2.0 - 1.0;
    if (drawing == 1u) { q *= vec2f(s / 256.0 + 3.0, 3.0); }
    if (drawing == 2u) { q = vec2f(q.x * 0.9, mix(-0.45, select(1.3, 2.15, s > 0.0), 0.5 + 0.5 * q.y)); }
    let px = max(max(length(dpdx(q)), length(dpdy(q))), 1e-4);
    let packed = round(vec3f(k0.a, k1.a, k2.a) * 255.0);
    let custom = packed.x < 254.5;
    let low = packed - floor(packed / 16.0) * 16.0;
    let tune = select(vec4f(1.0, 1.0, 1.0, 0.0), vec4f(0.45 + low.x * 0.16, 0.30 + low.y * 0.22, 0.20 + low.z * 0.24, floor(packed.x / 16.0)), custom);
    let speed = select(1.0, 0.25 + floor(packed.y / 16.0) * 0.22, custom);
    return OwnFx(q, px, (n.r + n.g * 256.0) * speed, s, at.b > 0.5, k0.rgb, k1.rgb, k2.rgb, tune);
}

fn own_fx(drawing: u32, i: OwnFx) -> vec4f {
    switch drawing {
        case 1u: { return own_laser(i); }
        case 2u: { return own_fire_bird(i); }
        case 3u: { return own_aura(i); }
        default: { return own_shine(i); }
    }
}
