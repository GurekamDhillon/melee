// Typed `.fx` v1 GPU macro-op VM interpreter.
// Evaluates packed 7-word instructions (`array<u32>`) produced by `cards.rs`.

struct FxUniforms {
    // x: time/age (0..1), y: glow (0..1), z: trail (0..1), w: width (0..1)
    signals: vec4f,
    // x: power (0..1), y: op_start, z: op_len, w: pass (0 = back, 1 = front)
    ctrl: vec4f,
    // x: aspect (w/h), y: frame_phase (radians/frames), z: zoom, w: unused
    view: vec4f,
    // primary tint (rgb) + alpha unused
    c0: vec4f,
    // secondary tint (rgb) + alpha unused
    c1: vec4f,
}

@group(0) @binding(0) var<uniform> u: FxUniforms;
@group(0) @binding(1) var<storage, read> ops: array<u32>;

const OP_WORDS: u32 = 7u;
const MAX_REGS: u32 = 64u;
const PI: f32 = 3.14159265;

fn read_param(raw: u32, regs: ptr<function, array<f32, 64>>) -> f32 {
    if ((raw & 0x80000000u) != 0u) {
        let idx = min(raw & 0x7fffffffu, MAX_REGS - 1u);
        return (*regs)[idx];
    }
    return bitcast<f32>(raw);
}

fn eval_signal(sig_id: u32, lo: f32, hi: f32) -> f32 {
    var t = 0.0;
    if (sig_id == 1u) {
        t = u.signals.x; // age
    } else if (sig_id == 2u) {
        t = u.signals.y; // glow
    } else if (sig_id == 3u) {
        t = u.signals.z; // trail
    } else if (sig_id == 4u) {
        t = u.signals.w; // width
    } else if (sig_id == 5u) {
        t = u.ctrl.x; // power
    }
    return mix(lo, hi, clamp(t, 0.0, 1.0));
}

fn rot2(p: vec2f, a: f32) -> vec2f {
    let c = cos(a);
    let s = sin(a);
    return vec2f(p.x * c - p.y * s, p.x * s + p.y * c);
}

fn sd_hex(p_in: vec2f, r: f32) -> f32 {
    let k = vec3f(-0.866025404, 0.5, 0.577350269);
    var p = abs(p_in);
    p -= 2.0 * min(dot(k.xy, p), 0.0) * k.xy;
    p -= vec2f(clamp(p.x, -k.z * r, k.z * r), r);
    return length(p) * sign(p.y);
}

fn sd_ring(p: vec2f, r: f32, w: f32) -> f32 {
    return abs(length(p) - r) - w;
}

fn sd_beam(p: vec2f, w: f32) -> f32 {
    // Tapered horizontal rail beam with sharp electric tips.
    let tip = smoothstep(0.55, 0.96, abs(p.x));
    let half_w = max(w * 0.5 * (1.0 - tip * 0.88), 0.004);
    let end_cap = max(0.0, abs(p.x) - 0.96);
    return max(abs(p.y) - half_w, end_cap);
}

fn eval_card_program(q_init: vec2f, pass_filter: u32) -> vec4f {
    let start = u32(u.ctrl.y);
    let count = u32(u.ctrl.z);
    let frame = u.view.y;
    let px = max(max(length(dpdx(q_init)), length(dpdy(q_init))), 0.0025);

    var regs: array<f32, 64>;
    var q = q_init;
    var d = 1e6;
    var acc_rgb = vec3f(0.0);
    var acc_a = 0.0;
    let hot = vec3f(1.0, 0.98, 0.94);

    for (var i = 0u; i < count; i = i + 1u) {
        let base = (start + i) * OP_WORDS;
        let op = ops[base];
        let a1 = ops[base + 1u];
        let a2 = ops[base + 2u];
        let a3 = ops[base + 3u];
        let a4 = ops[base + 4u];
        let a6 = ops[base + 6u];

        if (op == 20u) {
            let lo = bitcast<f32>(a2);
            let hi = bitcast<f32>(a3);
            let dst = min(a4, MAX_REGS - 1u);
            regs[dst] = eval_signal(a1, lo, hi);
        } else if (op == 1u) {
            q = q_init;
            d = 1e6;
        } else if (op == 2u) {
            let sx = max(read_param(a1, &regs), 0.01);
            let sy = max(read_param(a2, &regs), 0.01);
            q = q / vec2f(sx, sy);
        } else if (op == 3u) {
            q = q - vec2f(read_param(a1, &regs), read_param(a2, &regs));
        } else if (op == 4u) {
            q = rot2(q, -read_param(a1, &regs));
        } else if (op == 5u) {
            q = rot2(q, -read_param(a1, &regs) * frame);
        } else if (op == 6u) {
            if (a1 == 2u) {
                // Bilateral mirror for twin wings / fins.
                q.x = abs(q.x);
            } else {
                let n = f32(max(a1, 1u));
                let sector = (2.0 * PI) / n;
                let ang = atan2(q.y, q.x);
                let folded = ang - floor((ang + sector * 0.5) / sector) * sector;
                q = vec2f(cos(folded), sin(folded)) * length(q);
            }
        } else if (op == 7u) {
            let freq = read_param(a1, &regs);
            let amp = read_param(a2, &regs);
            q.y = q.y + sin(q.x * freq + frame * 0.25) * amp;
        } else if (op == 8u) {
            q = q - vec2f(read_param(a1, &regs), read_param(a2, &regs));
        } else if (op == 9u) {
            d = length(q) - read_param(a1, &regs);
        } else if (op == 10u) {
            d = sd_hex(q, read_param(a1, &regs));
        } else if (op == 13u) {
            d = sd_ring(q, read_param(a1, &regs), read_param(a2, &regs));
        } else if (op == 14u) {
            d = sd_beam(q, read_param(a1, &regs));
        } else if (op == 15u) {
            d = abs(d) - read_param(a1, &regs);
        } else if (op == 11u) {
            if (pass_filter == 2u || a6 == pass_filter) {
                let intensity = read_param(a1, &regs);
                let alpha = read_param(a2, &regs);
                let cov = smoothstep(px * 1.35, -px * 1.35, d);
                let core = smoothstep(0.08, -0.06, d) * 0.35;
                let tint = mix(u.c0.rgb, mix(u.c1.rgb, hot, core), clamp(intensity * 0.45, 0.0, 1.0));
                let a = cov * clamp(alpha, 0.0, 1.0);
                acc_rgb += tint * intensity * a;
                acc_a = max(acc_a, a);
            }
        } else if (op == 12u) {
            if (pass_filter == 2u || a6 == pass_filter) {
                let g_base = read_param(a1, &regs);
                let g_gain = read_param(a2, &regs);
                let fall = exp(-max(d, 0.0) * 6.5);
                let strength = (g_base * 0.45 + g_gain * 0.55) * fall;
                let tint = mix(u.c0.rgb, u.c1.rgb, fall);
                acc_rgb += tint * strength * 0.55;
                acc_a = max(acc_a, clamp(strength * 0.5, 0.0, 0.85));
            }
        }
    }
    return vec4f(acc_rgb, acc_a);
}

struct VsOut {
    @builtin(position) pos: vec4f,
    @location(0) uv: vec2f,
}

@vertex
fn vs_main(@builtin(vertex_index) vid: u32) -> VsOut {
    var corners = array<vec2f, 3>(
        vec2f(-1.0, -1.0),
        vec2f(3.0, -1.0),
        vec2f(-1.0, 3.0),
    );
    let p = corners[vid];
    var out: VsOut;
    out.pos = vec4f(p, 0.0, 1.0);
    out.uv = p;
    return out;
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4f {
    let aspect = u.view.x;
    let zoom = max(u.view.z, 0.1);
    let q = vec2f(in.uv.x * aspect, in.uv.y) * zoom;

    // Subtle dark vignette backdrop matching Melee's menu aesthetic.
    let bg = vec3f(0.025, 0.035, 0.065) * (1.0 - 0.35 * clamp(length(in.uv) * 0.7, 0.0, 1.0));
    let pass_mode = u32(u.ctrl.w);
    let fx = eval_card_program(q, pass_mode);
    let col = clamp(bg + fx.rgb, vec3f(0.0), vec3f(1.0));
    // Simple Reinhard tone curve so bright glowing cores keep crisp color gradients.
    let mapped = col / (vec3f(1.0) + col * 0.35);
    return vec4f(mapped, 1.0);
}
