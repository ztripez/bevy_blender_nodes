
const OPENPBR_PI: f32 = 3.14159265359;
const OPENPBR_TAU: f32 = 6.28318530718;

fn openpbr_unit_or_z(v: vec3<f32>) -> vec3<f32> {
    if dot(v, v) < 1e-8 {
        return vec3<f32>(0.0, 0.0, 1.0);
    }
    return normalize(v);
}

fn openpbr_rnm(base: vec3<f32>, detail: vec3<f32>) -> vec3<f32> {
    if all(detail.xy == vec2<f32>(0.0)) && detail.z >= 0.0 {
        return openpbr_unit_or_z(base);
    }
    let n = openpbr_unit_or_z(base);
    let t = n + vec3<f32>(0.0, 0.0, 1.0);
    let u = detail * vec3<f32>(-1.0, -1.0, 1.0);
    return openpbr_unit_or_z(t * (dot(t, u) / max(1e-6, t.z)) - u);
}

fn openpbr_axis_mix(a: vec3<f32>, b: vec3<f32>, t: f32) -> vec3<f32> {
    if dot(b, b) < 1e-8 {
        return openpbr_unit_or_z(a);
    }
    let v = normalize(b);
    return openpbr_unit_or_z(mix(a, select(v, -v, dot(a, v) < 0.0), clamp(t, 0.0, 1.0)));
}

fn openpbr_normal_reflectance(ior: f32) -> f32 {
    let a = (ior - 1.0) / (ior + 1.0);
    return a * a;
}

fn openpbr_coat_roughness(base_r: f32, coat_r: f32, coat_w: f32) -> f32 {
    let r2 = base_r * base_r;
    let cr2 = coat_r * coat_r;
    let affected = pow(min(1.0, r2 * r2 + 2.0 * cr2 * cr2), 0.25);
    return mix(base_r, affected, clamp(coat_w, 0.0, 1.0));
}

fn openpbr_coat_substrate(
    base_rgb: vec3<f32>,
    coat_ior: f32,
    coat_w: f32,
    coat_darkening: f32,
    coat_color: vec3<f32>,
) -> vec3<f32> {
    let w = clamp(coat_w, 0.0, 1.0);
    if w <= 0.0 {
        return base_rgb;
    }
    let cf0 = openpbr_normal_reflectance(max(1.0, coat_ior));
    let internal = 1.0 - (1.0 - cf0) / max(1e-5, coat_ior * coat_ior);
    let darkening = vec3<f32>(1.0 - internal) / max(vec3<f32>(1e-5), vec3<f32>(1.0) - base_rgb * internal);
    let darkened = base_rgb * mix(vec3<f32>(1.0), darkening, w * clamp(coat_darkening, 0.0, 1.0));
    return darkened * mix(vec3<f32>(1.0), coat_color, w);
}

fn openpbr_thin_film(
    f0: vec3<f32>,
    cos_theta: f32,
    weight: f32,
    thickness_um: f32,
    film_ior: f32,
) -> vec3<f32> {
    let w = clamp(weight, 0.0, 1.0);
    if w <= 0.0 {
        return f0;
    }
    let eta = max(1.0, film_ior);
    let c = clamp(cos_theta, 0.0, 1.0);
    let cos_t = sqrt(max(0.0, 1.0 - (1.0 - c * c) / (eta * eta)));
    let phase = (4.0 * OPENPBR_PI * eta * thickness_um * cos_t) / vec3<f32>(0.630, 0.535, 0.455);
    let a = (1.0 - eta) / (1.0 + eta);
    let r = sqrt(clamp(f0, vec3<f32>(0.0), vec3<f32>(0.9999)));
    let b = (eta * (vec3<f32>(1.0) - r) - (vec3<f32>(1.0) + r))
          / (eta * (vec3<f32>(1.0) - r) + (vec3<f32>(1.0) + r));
    let osc = 2.0 * a * b * cos(phase);
    let airy = (vec3<f32>(a * a) + b * b + osc) / (vec3<f32>(1.0) + a * a * b * b + osc);
    return mix(f0, clamp(airy, vec3<f32>(0.0), vec3<f32>(1.0)), w);
}

fn openpbr_pcg3d_mix(words: vec3<u32>) -> vec3<u32> {
    let x = words.x + words.y * words.z;
    let y = words.y + words.z * x;
    let z = words.z + x * y;
    return vec3<u32>(x, y, z);
}

fn openpbr_pcg3d_seed(cell: vec3<i32>) -> vec3<u32> {
    return openpbr_pcg3d_mix(bitcast<vec3<u32>>(cell) * 1664525u + vec3<u32>(1013904223u));
}

fn openpbr_pcg3d_unit(ix: i32, iy: i32, iz: i32) -> vec3<f32> {
    let seed = openpbr_pcg3d_seed(vec3<i32>(ix, iy, iz));
    return vec3<f32>(openpbr_pcg3d_mix(seed ^ (seed >> vec3<u32>(16u)))) / 4294967295.0;
}

fn openpbr_voronoi_jitter(cell: vec3<i32>) -> vec3<f32> {
    let seed = openpbr_pcg3d_seed(cell);
    let shifted = bitcast<vec3<i32>>(seed) >> vec3<u32>(16u);
    let hash = openpbr_pcg3d_mix(seed ^ bitcast<vec3<u32>>(shifted));
    return vec3<f32>(hash & vec3<u32>(0x7fffffffu)) / 2147483647.0;
}

fn openpbr_voronoi_f1_3d(pos: vec3<f32>, scale: f32, randomness: f32) -> f32 {
    let r = clamp(randomness, 0.0, 1.0);
    let scaled = pos * scale;
    let cell = floor(scaled);
    let local = scaled - cell;
    let cx = i32(cell.x);
    let cy = i32(cell.y);
    let cz = i32(cell.z);
    var min_dist = 1e9;
    for (var k = -1; k <= 1; k = k + 1) {
        for (var j = -1; j <= 1; j = j + 1) {
            for (var i = -1; i <= 1; i = i + 1) {
                let jitter = openpbr_voronoi_jitter(vec3<i32>(cx + i, cy + j, cz + k)) * r;
                let pt = vec3<f32>(f32(i), f32(j), f32(k)) + jitter;
                min_dist = min(min_dist, distance(pt, local));
            }
        }
    }
    return min_dist;
}

fn openpbr_noise_octave_3d(p: vec3<f32>, seed_off: i32) -> f32 {
    let cell = floor(p);
    let f = p - cell;
    let u = f * f * f * (f * (f * 6.0 - 15.0) + 10.0);
    let cx = i32(cell.x) + seed_off;
    let cy = i32(cell.y) + seed_off * 31;
    let cz = i32(cell.z) + seed_off * 73;
    let g000 = dot(openpbr_pcg3d_unit(cx, cy, cz) * 2.0 - vec3<f32>(1.0), f - vec3<f32>(0.0, 0.0, 0.0));
    let g100 = dot(openpbr_pcg3d_unit(cx + 1, cy, cz) * 2.0 - vec3<f32>(1.0), f - vec3<f32>(1.0, 0.0, 0.0));
    let g010 = dot(openpbr_pcg3d_unit(cx, cy + 1, cz) * 2.0 - vec3<f32>(1.0), f - vec3<f32>(0.0, 1.0, 0.0));
    let g110 = dot(openpbr_pcg3d_unit(cx + 1, cy + 1, cz) * 2.0 - vec3<f32>(1.0), f - vec3<f32>(1.0, 1.0, 0.0));
    let g001 = dot(openpbr_pcg3d_unit(cx, cy, cz + 1) * 2.0 - vec3<f32>(1.0), f - vec3<f32>(0.0, 0.0, 1.0));
    let g101 = dot(openpbr_pcg3d_unit(cx + 1, cy, cz + 1) * 2.0 - vec3<f32>(1.0), f - vec3<f32>(1.0, 0.0, 1.0));
    let g011 = dot(openpbr_pcg3d_unit(cx, cy + 1, cz + 1) * 2.0 - vec3<f32>(1.0), f - vec3<f32>(0.0, 1.0, 1.0));
    let g111 = dot(openpbr_pcg3d_unit(cx + 1, cy + 1, cz + 1) * 2.0 - vec3<f32>(1.0), f - vec3<f32>(1.0, 1.0, 1.0));
    let x00 = mix(g000, g100, u.x);
    let x10 = mix(g010, g110, u.x);
    let x01 = mix(g001, g101, u.x);
    let x11 = mix(g011, g111, u.x);
    let y0 = mix(x00, x10, u.y);
    let y1 = mix(x01, x11, u.y);
    return clamp(0.5 + 0.5 * mix(y0, y1, u.z), 0.0, 1.0);
}

fn openpbr_fbm_3d(pos: vec3<f32>, scale: f32, detail: f32, roughness: f32, lacunarity: f32, seed_off: i32) -> f32 {
    let octs = clamp(detail, 0.0, 15.0);
    let full = i32(floor(octs));
    let rem = octs - f32(full);
    var freq = scale;
    var amp = 1.0;
    var sum = 0.0;
    var norm = 0.0;
    let r = clamp(roughness, 0.0, 1.0);
    let lac = max(0.001, lacunarity);
    for (var oct = 0; oct <= full; oct = oct + 1) {
        let w = select(rem, 1.0, oct < full);
        if w > 0.0 {
            sum = sum + openpbr_noise_octave_3d(pos * freq, seed_off + oct * 197) * amp * w;
            norm = norm + amp * w;
        }
        amp = amp * r;
        freq = freq * lac;
    }
    if norm > 0.0 {
        return clamp(sum / norm, 0.0, 1.0);
    }
    return 0.5;
}

fn openpbr_dodge(a: vec3<f32>, b: vec3<f32>, t: f32) -> vec3<f32> {
    let one = vec3<f32>(1.0);
    let zero = vec3<f32>(0.0);
    let d = one - t * b;
    let ratio = a / select(one, d, d > zero);
    return select(select(one, min(one, ratio), d > zero), zero, a == zero);
}

fn openpbr_burn(a: vec3<f32>, b: vec3<f32>, t: f32) -> vec3<f32> {
    let one = vec3<f32>(1.0);
    let zero = vec3<f32>(0.0);
    let d = vec3<f32>(1.0 - t) + t * b;
    let ratio = (one - a) / select(one, d, d > zero);
    return select(zero, clamp(one - ratio, zero, one), d > zero);
}

// Match blend_rgb's normalized hue direction and achromatic guards.
fn openpbr_blend_hsv(a: vec3<f32>, b: vec3<f32>, t: f32, mode: u32) -> vec3<f32> {
    let va = max(a.x, max(a.y, a.z));
    let vb = max(b.x, max(b.y, b.z));
    let ca = va - min(a.x, min(a.y, a.z));
    let cb = vb - min(b.x, min(b.y, b.z));
    let sa = ca / (va + 1e-20);
    let sb = cb / (vb + 1e-20);
    let ha = (a - vec3<f32>(va)) / (ca + 1e-20);
    let hb = (b - vec3<f32>(vb)) / (cb + 1e-20);
    if mode == 3u {
        return mix(va, vb, t) * (vec3<f32>(1.0) + sa * ha);
    }
    if mode == 1u {
        if ca == 0.0 { return a; }
        return va * (vec3<f32>(1.0) + mix(sa, sb, t) * ha);
    }
    if cb == 0.0 { return a; }
    let sat = select(sb, sa, mode == 0u);
    return mix(a, va * (vec3<f32>(1.0) + sat * hb), t);
}

fn openpbr_fresnel_dielectric_cos(cosi: f32, eta: f32) -> f32 {
    let c = abs(cosi);
    let g = eta * eta - 1.0 + c * c;
    if g > 0.0 {
        let gs = sqrt(g);
        let a_term = (gs - c) / (gs + c);
        let b_term = (c * (gs + c) - 1.0) / (c * (gs - c) + 1.0);
        return 0.5 * a_term * a_term * (1.0 + b_term * b_term);
    }
    return 1.0;
}

fn openpbr_rgb_to_hsv(rgb: vec3<f32>) -> vec3<f32> {
    let c_max = max(rgb.x, max(rgb.y, rgb.z));
    let c_min = min(rgb.x, min(rgb.y, rgb.z));
    let c_delta = c_max - c_min;
    let s_val = select(0.0, c_delta / c_max, c_max != 0.0);
    var h_val = 0.0;
    if s_val != 0.0 {
        let c_vec = (vec3<f32>(c_max) - rgb) / c_delta;
        if rgb.x == c_max {
            h_val = c_vec.z - c_vec.y;
        } else if rgb.y == c_max {
            h_val = 2.0 + c_vec.x - c_vec.z;
        } else {
            h_val = 4.0 + c_vec.y - c_vec.x;
        }
        h_val = h_val / 6.0;
        if h_val < 0.0 {
            h_val = h_val + 1.0;
        }
    }
    return vec3<f32>(h_val, s_val, c_max);
}

fn openpbr_hsv_to_rgb(hsv: vec3<f32>) -> vec3<f32> {
    var h_val = hsv.x;
    let s_val = hsv.y;
    let v_val = hsv.z;
    if s_val == 0.0 {
        return vec3<f32>(v_val);
    }
    if h_val == 1.0 {
        h_val = 0.0;
    }
    h_val = h_val * 6.0;
    let sector = floor(h_val);
    let frac = h_val - sector;
    let p_ch = v_val * (1.0 - s_val);
    let q_ch = v_val * (1.0 - s_val * frac);
    let t_ch = v_val * (1.0 - s_val * (1.0 - frac));
    if sector == 0.0 { return vec3<f32>(v_val, t_ch, p_ch); }
    if sector == 1.0 { return vec3<f32>(q_ch, v_val, p_ch); }
    if sector == 2.0 { return vec3<f32>(p_ch, v_val, t_ch); }
    if sector == 3.0 { return vec3<f32>(p_ch, q_ch, v_val); }
    if sector == 4.0 { return vec3<f32>(t_ch, p_ch, v_val); }
    return vec3<f32>(v_val, p_ch, q_ch);
}

fn openpbr_rgb_to_hsl(rgb: vec3<f32>) -> vec3<f32> {
    let c_max = max(rgb.x, max(rgb.y, rgb.z));
    let c_min = min(rgb.x, min(rgb.y, rgb.z));
    let l_val = min(1.0, (c_max + c_min) * 0.5);
    if c_max == c_min {
        return vec3<f32>(0.0, 0.0, l_val);
    }
    let c_delta = c_max - c_min;
    let s_val = select(c_delta / (c_max + c_min), c_delta / (2.0 - c_max - c_min), l_val > 0.5);
    var h_val = 0.0;
    if c_max == rgb.x {
        h_val = (rgb.y - rgb.z) / c_delta + select(0.0, 6.0, rgb.y < rgb.z);
    } else if c_max == rgb.y {
        h_val = (rgb.z - rgb.x) / c_delta + 2.0;
    } else {
        h_val = (rgb.x - rgb.y) / c_delta + 4.0;
    }
    return vec3<f32>(h_val / 6.0, s_val, l_val);
}

fn openpbr_hsl_to_rgb(hsl: vec3<f32>) -> vec3<f32> {
    let h_val = hsl.x;
    let s_val = hsl.y;
    let l_val = hsl.z;
    let nr = clamp(abs(h_val * 6.0 - 3.0) - 1.0, 0.0, 1.0);
    let ng = clamp(2.0 - abs(h_val * 6.0 - 2.0), 0.0, 1.0);
    let nb = clamp(2.0 - abs(h_val * 6.0 - 4.0), 0.0, 1.0);
    let chroma = (1.0 - abs(2.0 * l_val - 1.0)) * s_val;
    return vec3<f32>(
        (nr - 0.5) * chroma + l_val,
        (ng - 0.5) * chroma + l_val,
        (nb - 0.5) * chroma + l_val,
    );
}

fn openpbr_hsv_adjust(rgb: vec3<f32>, hue: f32, sat: f32, val: f32, fac: f32) -> vec3<f32> {
    var hsv = openpbr_rgb_to_hsv(rgb);
    let h_sum = hsv.x + hue + 0.5;
    hsv.x = h_sum - floor(h_sum);
    hsv.y = clamp(hsv.y * sat, 0.0, 1.0);
    hsv.z = hsv.z * val;
    let adjusted = openpbr_hsv_to_rgb(hsv);
    return max(vec3<f32>(0.0), adjusted * fac + rgb * (1.0 - fac));
}

fn openpbr_blackbody(t: f32) -> vec3<f32> {
    if t >= 12000.0 { return vec3<f32>(0.8262955, 0.994508, 1.5663077); }
    if t < 800.0 { return vec3<f32>(5.4132945, 0.0, 0.0); }
    var table_r = array<vec3<f32>, 7>(vec3<f32>(1.61919106e+03, -2.05010916e-03, 5.02995757e+00), vec3<f32>(2.48845471e+03, -1.11330907e-03, 3.22621544e+00), vec3<f32>(3.34143193e+03, -4.86551192e-04, 1.76486769e+00), vec3<f32>(4.09461742e+03, -1.27446582e-04, 7.25731635e-01), vec3<f32>(4.67028036e+03, 2.91258199e-05, 1.26703442e-01), vec3<f32>(4.59509185e+03, 2.87495649e-05, 1.50345020e-01), vec3<f32>(3.78717450e+03, 9.35907826e-06, 3.99075871e-01));
    var table_g = array<vec3<f32>, 7>(vec3<f32>(-4.88999748e+02, 6.04330754e-04, -7.55807526e-02), vec3<f32>(-7.55994277e+02, 3.16730098e-04, 4.78306139e-01), vec3<f32>(-1.02363977e+03, 1.20223470e-04, 9.36662319e-01), vec3<f32>(-1.26571316e+03, 4.87340896e-06, 1.27054498e+00), vec3<f32>(-1.42529332e+03, -4.01150431e-05, 1.43972784e+00), vec3<f32>(-1.17554822e+03, -2.16378048e-05, 1.30408023e+00), vec3<f32>(-5.00799571e+02, -4.59832026e-06, 1.09098763e+00));
    var table_b = array<vec4<f32>, 7>(vec4<f32>(5.96945309e-11, -4.85742887e-08, -9.70622247e-05, -4.07936148e-03), vec4<f32>(2.40430366e-11, 5.55021075e-08, -1.98503712e-04, 2.89312858e-02), vec4<f32>(-1.40949732e-11, 1.89878968e-07, -3.56632824e-04, 9.10767778e-02), vec4<f32>(-3.61460868e-11, 2.84822009e-07, -4.93211319e-04, 1.56723440e-01), vec4<f32>(-1.97075738e-11, 1.75359352e-07, -2.50542825e-04, -2.22783266e-02), vec4<f32>(-1.61997957e-13, -1.64216008e-08, 3.86216271e-04, -7.38077418e-01), vec4<f32>(6.72650283e-13, -2.73078809e-08, 4.24098264e-04, -7.52335691e-01));
    var i = 0;
    if t >= 965.0 { i = 1; }
    if t >= 1167.0 { i = 2; }
    if t >= 1449.0 { i = 3; }
    if t >= 1902.0 { i = 4; }
    if t >= 3315.0 { i = 5; }
    if t >= 6365.0 { i = 6; }
    let r = table_r[i];
    let g = table_g[i];
    let b = table_b[i];
    let inv = 1.0 / t;
    return max(vec3<f32>(
        r.x * inv + r.y * t + r.z,
        g.x * inv + g.y * t + g.z,
        ((b.x * t + b.y) * t + b.z) * t + b.w,
    ), vec3<f32>(0.0));
}

fn openpbr_inverse3(m: mat3x3<f32>) -> mat3x3<f32> {
    let det = dot(m[0], cross(m[1], m[2]));
    let adjugate = transpose(mat3x3<f32>(cross(m[1], m[2]), cross(m[2], m[0]), cross(m[0], m[1])));
    return adjugate * select(0.0, 1.0 / det, abs(det) > 1e-12);
}

// Matrices are in Bevy axes. Spaces: 0 world (Z-up), 1 object (Z-up), 2 camera (+Z forward).
// Kinds: 0 point, 1 vector, 2 normal.
fn openpbr_space_transform(
    v: vec3<f32>,
    object: mat4x4<f32>,
    view: mat4x4<f32>,
    src: u32,
    dst: u32,
    kind: u32,
) -> vec3<f32> {
    if src == dst { return v; }
    let linear = mat3x3<f32>(object[0].xyz, object[1].xyz, object[2].xyz);
    let inverse = openpbr_inverse3(linear);
    let rotation = mat3x3<f32>(view[0].xyz, view[1].xyz, view[2].xyz);
    let point = select(0.0, 1.0, kind == 0u);
    var w = vec3<f32>(v.x, v.z, -v.y);
    if src == 1u {
        if kind == 2u {
            w = openpbr_unit_or_z(transpose(inverse) * w);
        } else {
            w = linear * w + object[3].xyz * point;
        }
    } else if src == 2u {
        w = transpose(rotation) * (vec3<f32>(v.x, v.y, -v.z) - view[3].xyz * point);
    }
    if dst == 2u {
        let c = rotation * w + view[3].xyz * point;
        return vec3<f32>(c.x, c.y, -c.z);
    }
    if dst == 1u {
        if kind == 2u {
            w = openpbr_unit_or_z(transpose(linear) * w);
        } else {
            w = inverse * (w - object[3].xyz * point);
        }
    }
    return vec3<f32>(w.x, -w.z, w.y);
}
