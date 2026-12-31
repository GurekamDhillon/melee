// Only the compiler emits records. The read-only binding is exactly the compiled program.

struct FxOp {

    code: u32, dst: u32, a: u32, b: u32,

    x: f32, y: f32, front: u32, pad: u32,

}

@group(0) @binding(2) var<storage, read> fx_ops: array<FxOp>;



fn fx_angle(p: vec2f) -> f32 {

    if (all(p == vec2f(0.0))) { return 0.5; }

    return 0.5 + atan2(p.y, p.x) / 6.283185307;

}



fn own_cards(program: u32, i: OwnFx) -> vec4f {

    let original = i.q;

    var uv = original;

    var r: array<f32, 15>;

    r[1] = saturate(i.a / 32.0);

    r[6] = (i.tune.x - 0.45) / 1.28;

    r[7] = (i.tune.y - 0.30) / 1.76;

    r[8] = (i.tune.z - 0.20) / 1.92;

    r[11] = 1.0;

    r[12] = fract(i.a / 22.0);

    var color = vec4f(0.0);

    let start = fx_ops[program].code;

    let count = min(fx_ops[program].dst, 64u);

    for (var pc = 0u; pc < count; pc++) {

        let op = fx_ops[start + pc];

        if (op.code == 1u) {

            // Sample the requested space at the point of use, after all preceding warps.

            var t = r[op.a];

            switch op.a {

                case 2u: { t = length(uv); }

                case 3u: { t = fx_angle(uv); }

                case 4u: { t = length(original); }

                case 5u: { t = fx_angle(original); }

                case 10u: { t = 0.5 + 0.5 * t; }

                default: {}

            }

            r[op.dst] = mix(op.x, op.y, saturate(t));

            continue;

        }

        let a = select(op.x, r[op.a], op.a != 0u);

        let b = select(op.y, r[op.b], op.b != 0u);

        switch op.code {

            case 2u: {

                let p = uv * a;

                uv += b * vec2f(own_noise(p), own_noise(p + vec2f(17.3, 4.1)));

            }

            case 3u: { uv = cos(a) * uv + sin(a) * vec2f(-uv.y, uv.x); }

            case 4u: { uv = original; }

            case 5u: { r[9] = 0.5 + own_noise(uv * a); }

            case 6u: { r[10] = length(uv) - a; }

            case 7u: { r[10] = abs(length(uv) - a) - b; }

            case 8u: { r[10] = own_hex(uv, a); }

            case 9u: { r[11] *= own_aa(r[10], max(a, i.px)); }

            case 10u: { r[11] = 1.0; }

            case 11u, 12u: {

                if ((op.front != 0u) == i.front) {

                    let pal = mix(mix(i.c0, i.c1, saturate(2.0 * a)), i.c2, saturate(2.0 * a - 1.0));

                    let rgb = mix(mix(pal, OWN_W, saturate(a - 1.0)), OWN_K, saturate(-a));

                    let amount = b * r[11];

                    if (op.code == 11u) {

                        color = own_over(color, rgb, amount * own_aa(r[10], i.px));

                    } else {

                        // Add light without occluding the fighter. Later source-over covers it too.

                        color += vec4f(rgb * amount * exp(-24.0 * abs(r[10])), 0.0);

                    }

                }

            }

            case 13u: { uv -= vec2f(a, b); }

            case 14u: { uv /= vec2f(a, b); }

            case 15u: {

                // one sector of `a` around the middle, mirrored, along +x

                let sector = 6.283185307 / a;

                let at = (fx_angle(uv) - 0.5) * 6.283185307;

                let folded = abs(at - sector * round(at / sector));

                uv = length(uv) * vec2f(cos(folded), sin(folded));

            }

            case 16u: {

                let t = a * i.a;

                uv = cos(t) * uv + sin(t) * vec2f(-uv.y, uv.x);

            }

            case 17u: { uv += vec2f(a, b) * i.a; }

            case 18u: {

                // the laser's segment: half its length is the draw's state

                r[10] = length(vec2f(max(abs(uv.x) - f32(i.s) / 256.0, 0.0), uv.y)) - a;

            }

            // the outline of the shape

            case 19u: { r[10] = abs(r[10]) - a; }

            default: { return vec4f(0.0); }

        }

    }

    return color;

}

