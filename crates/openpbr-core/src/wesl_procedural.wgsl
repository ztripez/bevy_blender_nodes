const OPENPBR_PROC_PI: f32 = 3.14159265;
const OPENPBR_PROC_TAU: f32 = 6.28318531;

fn openpbr_safe_div_vec3(a: vec3<f32>, b: vec3<f32>) -> vec3<f32> {
    return vec3<f32>(
        select(0.0, a.x / b.x, b.x != 0.0),
        select(0.0, a.y / b.y, b.y != 0.0),
        select(0.0, a.z / b.z, b.z != 0.0)
    );
}

fn openpbr_vector_mapping(
    v: vec3<f32>,
    loc: vec3<f32>,
    rot: vec3<f32>,
    scale: vec3<f32>,
    kind: u32,
) -> vec3<f32> {
    let cx = cos(rot.x);
    let sx = sin(rot.x);
    let cy = cos(rot.y);
    let sy = sin(rot.y);
    let cz = cos(rot.z);
    let sz = sin(rot.z);
    let c0 = vec3<f32>(cy * cz, cy * sz, -sy);
    let c1 = vec3<f32>(cz * sx * sy - cx * sz, cx * cz + sx * sy * sz, cy * sx);
    let c2 = vec3<f32>(cx * cz * sy + sx * sz, -cz * sx + cx * sy * sz, cx * cy);
    let rmat = mat3x3<f32>(c0, c1, c2);
    if kind == 1u {
        let rt = transpose(rmat);
        return openpbr_safe_div_vec3(rt * (v - loc), scale);
    }
    if kind == 2u {
        return rmat * (v * scale);
    }
    if kind == 3u {
        let rn = rmat * openpbr_safe_div_vec3(v, scale);
        let l2 = dot(rn, rn);
        return select(vec3<f32>(0.0), normalize(rn), l2 > 0.0);
    }
    return rmat * (v * scale) + loc;
}

fn openpbr_tex_projection(co: vec3<f32>, kind: u32) -> vec3<f32> {
    if kind == 0u {
        let p = (co - vec3<f32>(0.5)) * 2.0;
        let len2 = sqrt(p.x * p.x + p.y * p.y);
        if len2 > 0.0 {
            return vec3<f32>(
                (1.0 - atan2(p.x / len2, p.y / len2) / OPENPBR_PROC_PI) * 0.5,
                (p.z + 1.0) * 0.5,
                0.0
            );
        }
        return vec3<f32>(0.0);
    }
    if kind == 1u {
        let p = (co - vec3<f32>(0.5)) * 2.0;
        let l = dot(p, p);
        if l > 0.0 {
            var u = 0.0;
            if p.x != 0.0 || p.y != 0.0 {
                u = 0.5 - atan2(p.x, p.y) / OPENPBR_PROC_TAU;
            }
            let v = 1.0 - acos(clamp(p.z / sqrt(l), -1.0, 1.0)) / OPENPBR_PROC_PI;
            return vec3<f32>(u, v, 0.0);
        }
        return vec3<f32>(0.0);
    }
    let dir = select(vec3<f32>(0.0), normalize(co), dot(co, co) > 0.0);
    if kind == 2u {
        if dot(dir, dir) <= 0.0 {
            return vec3<f32>(0.0);
        }
        let u = 0.5 - atan2(dir.y, dir.x) / OPENPBR_PROC_TAU;
        let v = 1.0 - acos(clamp(dir.z, -1.0, 1.0)) / OPENPBR_PROC_PI;
        return vec3<f32>(u, v, 0.0);
    }
    var md = dir;
    md.y = md.y - 1.0;
    let denom = -0.5 * md.y;
    if denom > 0.0 {
        md = md * (0.5 / sqrt(denom));
    } else {
        md = vec3<f32>(0.0);
    }
    return vec3<f32>(0.5 * (md.x + 1.0), 0.5 * (md.z + 1.0), 0.0);
}

fn openpbr_rot_u32(x: u32, k: u32) -> u32 {
    return (x << (k & 31u)) | (x >> ((32u - k) & 31u));
}

fn openpbr_lookup3_final(a_in: u32, b_in: u32, c_in: u32) -> u32 {
    var a = a_in;
    var b = b_in;
    var c = c_in;
    c = (c ^ b) - openpbr_rot_u32(b, 14u);
    a = (a ^ c) - openpbr_rot_u32(c, 11u);
    b = (b ^ a) - openpbr_rot_u32(a, 25u);
    c = (c ^ b) - openpbr_rot_u32(b, 16u);
    a = (a ^ c) - openpbr_rot_u32(c, 4u);
    b = (b ^ a) - openpbr_rot_u32(a, 14u);
    c = (c ^ b) - openpbr_rot_u32(b, 24u);
    return c;
}

fn openpbr_hash_u1(kx: u32) -> u32 {
    let base = 0xdeadbeefu + 17u;
    return openpbr_lookup3_final(base + kx, base, base);
}

fn openpbr_hash_u2(kx: u32, ky: u32) -> u32 {
    let base = 0xdeadbeefu + 21u;
    return openpbr_lookup3_final(base + kx, base + ky, base);
}

fn openpbr_hash_u3(kx: u32, ky: u32, kz: u32) -> u32 {
    let base = 0xdeadbeefu + 25u;
    return openpbr_lookup3_final(base + kx, base + ky, base + kz);
}

fn openpbr_hash_u4(kx: u32, ky: u32, kz: u32, kw: u32) -> u32 {
    let base = 0xdeadbeefu + 29u;
    var a = base + kx;
    var b = base + ky;
    var c = base + kz;
    a = (a - c) ^ openpbr_rot_u32(c, 4u);
    c = c + b;
    b = (b - a) ^ openpbr_rot_u32(a, 6u);
    a = a + c;
    c = (c - b) ^ openpbr_rot_u32(b, 8u);
    b = b + a;
    a = (a - c) ^ openpbr_rot_u32(c, 16u);
    c = c + b;
    b = (b - a) ^ openpbr_rot_u32(a, 19u);
    a = a + c;
    c = (c - b) ^ openpbr_rot_u32(b, 4u);
    b = b + a;
    return openpbr_lookup3_final(a + kw, b, c);
}

fn openpbr_hash_f1(k: f32) -> f32 {
    return f32(openpbr_hash_u1(bitcast<u32>(k))) * (1.0 / 4294967295.0);
}

fn openpbr_hash_f2(x: f32, y: f32) -> f32 {
    return f32(openpbr_hash_u2(bitcast<u32>(x), bitcast<u32>(y))) * (1.0 / 4294967295.0);
}

fn openpbr_hash_pcg2d(v_in: vec2<i32>) -> vec2<i32> {
    var v = v_in * 1664525 + 1013904223;
    v.x = v.x + v.y * 1664525;
    v.y = v.y + v.x * 1664525;
    v = v ^ (v >> vec2<u32>(16u));
    v.x = v.x + v.y * 1664525;
    v.y = v.y + v.x * 1664525;
    return v & vec2<i32>(0x7fffffff);
}

fn openpbr_hash_pcg3d(v_in: vec3<i32>) -> vec3<i32> {
    var v = v_in * 1664525 + 1013904223;
    v.x = v.x + v.y * v.z;
    v.y = v.y + v.z * v.x;
    v.z = v.z + v.x * v.y;
    v = v ^ (v >> vec3<u32>(16u));
    v.x = v.x + v.y * v.z;
    v.y = v.y + v.z * v.x;
    v.z = v.z + v.x * v.y;
    return v & vec3<i32>(0x7fffffff);
}

fn openpbr_hash_pcg4d(v_in: vec4<i32>) -> vec4<i32> {
    var v = v_in * 1664525 + 1013904223;
    v.x = v.x + v.y * v.w;
    v.y = v.y + v.z * v.x;
    v.z = v.z + v.x * v.y;
    v.w = v.w + v.y * v.z;
    v = v ^ (v >> vec4<u32>(16u));
    v.x = v.x + v.y * v.w;
    v.y = v.y + v.z * v.x;
    v.z = v.z + v.x * v.y;
    v.w = v.w + v.y * v.z;
    return v & vec4<i32>(0x7fffffff);
}

fn openpbr_fade_f(t: f32) -> f32 {
    return t * t * t * (t * (t * 6.0 - 15.0) + 10.0);
}

fn openpbr_wrap_noise_1d(p: f32) -> f32 {
    let corr = select(0.0, 0.5, abs(p) >= 1000000.0);
    return (p - 100000.0 * trunc(p / 100000.0)) + corr;
}

fn openpbr_wrap_noise_nd(p: f32) -> f32 {
    let corr = select(0.0, 0.5, abs(p) >= 1000000.0);
    return (p - 100000.0 * trunc(p * 0.00001)) + corr;
}

fn openpbr_grad1(h_in: u32, x: f32) -> f32 {
    let h = h_in & 15u;
    let g = f32(1u + (h & 7u));
    return select(g, -g, (h & 8u) != 0u) * x;
}

fn openpbr_grad2(h_in: u32, x: f32, y: f32) -> f32 {
    let h = h_in & 7u;
    let u = select(y, x, h < 4u);
    let v = 2.0 * select(x, y, h < 4u);
    return select(u, -u, (h & 1u) != 0u) + select(v, -v, (h & 2u) != 0u);
}

fn openpbr_grad3(h_in: u32, x: f32, y: f32, z: f32) -> f32 {
    let h = h_in & 15u;
    let u = select(y, x, h < 8u);
    let vt = select(z, x, h == 12u || h == 14u);
    let v = select(vt, y, h < 4u);
    return select(u, -u, (h & 1u) != 0u) + select(v, -v, (h & 2u) != 0u);
}

fn openpbr_grad4(h_in: u32, x: f32, y: f32, z: f32, w: f32) -> f32 {
    let h = h_in & 31u;
    let u = select(y, x, h < 24u);
    let v = select(z, y, h < 16u);
    let s = select(w, z, h < 8u);
    return select(u, -u, (h & 1u) != 0u)
        + select(v, -v, (h & 2u) != 0u)
        + select(s, -s, (h & 4u) != 0u);
}

fn openpbr_snoise_1d(px_in: f32) -> f32 {
    let px = openpbr_wrap_noise_1d(px_in);
    let xf = floor(px);
    let xi = i32(xf);
    let fx = px - xf;
    let u = openpbr_fade_f(fx);
    return 0.25 * mix(
        openpbr_grad1(openpbr_hash_u1(bitcast<u32>(xi)), fx),
        openpbr_grad1(openpbr_hash_u1(bitcast<u32>(xi + 1)), fx - 1.0),
        u
    );
}

fn openpbr_snoise_2d(px_in: f32, py_in: f32) -> f32 {
    let px = openpbr_wrap_noise_nd(px_in);
    let py = openpbr_wrap_noise_nd(py_in);
    let xf = floor(px);
    let yf = floor(py);
    let xi = i32(xf);
    let yi = i32(yf);
    let fx = px - xf;
    let fy = py - yf;
    let u = openpbr_fade_f(fx);
    let v = openpbr_fade_f(fy);
    let x0 = bitcast<u32>(xi);
    let x1 = bitcast<u32>(xi + 1);
    let y0 = bitcast<u32>(yi);
    let y1 = bitcast<u32>(yi + 1);
    let c0 = mix(openpbr_grad2(openpbr_hash_u2(x0, y0), fx, fy), openpbr_grad2(openpbr_hash_u2(x1, y0), fx - 1.0, fy), u);
    let c1 = mix(openpbr_grad2(openpbr_hash_u2(x0, y1), fx, fy - 1.0), openpbr_grad2(openpbr_hash_u2(x1, y1), fx - 1.0, fy - 1.0), u);
    return 0.6616 * mix(c0, c1, v);
}

fn openpbr_snoise_3d(p_in: vec3<f32>) -> f32 {
    let px = openpbr_wrap_noise_nd(p_in.x);
    let py = openpbr_wrap_noise_nd(p_in.y);
    let pz = openpbr_wrap_noise_nd(p_in.z);
    let xf = floor(px);
    let yf = floor(py);
    let zf = floor(pz);
    let xi = i32(xf);
    let yi = i32(yf);
    let zi = i32(zf);
    let fx = px - xf;
    let fy = py - yf;
    let fz = pz - zf;
    let u = openpbr_fade_f(fx);
    let v = openpbr_fade_f(fy);
    let w = openpbr_fade_f(fz);
    var acc_z = 0.0;
    for (var dz: i32 = 0; dz <= 1; dz = dz + 1) {
        let zc = bitcast<u32>(zi + dz);
        let fzd = fz - f32(dz);
        var acc_y = 0.0;
        for (var dy: i32 = 0; dy <= 1; dy = dy + 1) {
            let yc = bitcast<u32>(yi + dy);
            let fyd = fy - f32(dy);
            let g0 = openpbr_grad3(openpbr_hash_u3(bitcast<u32>(xi), yc, zc), fx, fyd, fzd);
            let g1 = openpbr_grad3(openpbr_hash_u3(bitcast<u32>(xi + 1), yc, zc), fx - 1.0, fyd, fzd);
            let xval = mix(g0, g1, u);
            acc_y = mix(acc_y, xval, select(1.0, v, dy == 1));
        }
        acc_z = mix(acc_z, acc_y, select(1.0, w, dz == 1));
    }
    return 0.9820 * acc_z;
}

fn openpbr_snoise_4d(p_in: vec4<f32>) -> f32 {
    let px = openpbr_wrap_noise_nd(p_in.x);
    let py = openpbr_wrap_noise_nd(p_in.y);
    let pz = openpbr_wrap_noise_nd(p_in.z);
    let pw = openpbr_wrap_noise_nd(p_in.w);
    let xf = floor(px);
    let yf = floor(py);
    let zf = floor(pz);
    let wf = floor(pw);
    let xi = i32(xf);
    let yi = i32(yf);
    let zi = i32(zf);
    let wi = i32(wf);
    let fx = px - xf;
    let fy = py - yf;
    let fz = pz - zf;
    let fw = pw - wf;
    let u = openpbr_fade_f(fx);
    let v = openpbr_fade_f(fy);
    let t = openpbr_fade_f(fz);
    let s = openpbr_fade_f(fw);
    var acc_w = 0.0;
    for (var dw: i32 = 0; dw <= 1; dw = dw + 1) {
        let wc = bitcast<u32>(wi + dw);
        let fwd = fw - f32(dw);
        var acc_z = 0.0;
        for (var dz: i32 = 0; dz <= 1; dz = dz + 1) {
            let zc = bitcast<u32>(zi + dz);
            let fzd = fz - f32(dz);
            var acc_y = 0.0;
            for (var dy: i32 = 0; dy <= 1; dy = dy + 1) {
                let yc = bitcast<u32>(yi + dy);
                let fyd = fy - f32(dy);
                let g0 = openpbr_grad4(openpbr_hash_u4(bitcast<u32>(xi), yc, zc, wc), fx, fyd, fzd, fwd);
                let g1 = openpbr_grad4(openpbr_hash_u4(bitcast<u32>(xi + 1), yc, zc, wc), fx - 1.0, fyd, fzd, fwd);
                let xv = mix(g0, g1, u);
                acc_y = mix(acc_y, xv, select(1.0, v, dy == 1));
            }
            acc_z = mix(acc_z, acc_y, select(1.0, t, dz == 1));
        }
        acc_w = mix(acc_w, acc_z, select(1.0, s, dw == 1));
    }
    return 0.8344 * acc_w;
}

fn openpbr_snoise_dim(dims: u32, p: vec4<f32>) -> f32 {
    if dims == 1u { return openpbr_snoise_1d(p.w); }
    if dims == 2u { return openpbr_snoise_2d(p.x, p.y); }
    if dims == 3u { return openpbr_snoise_3d(p.xyz); }
    return openpbr_snoise_4d(p);
}

fn openpbr_cycles_fbm(dims: u32, p: vec4<f32>, detail: f32, roughness: f32, lacunarity: f32, norm_out: bool) -> f32 {
    var fscale = 1.0;
    var amp = 1.0;
    var maxamp = 0.0;
    var sum = 0.0;
    let n = i32(detail);
    for (var i: i32 = 0; i <= n; i = i + 1) {
        sum = sum + openpbr_snoise_dim(dims, p * fscale) * amp;
        maxamp = maxamp + amp;
        amp = amp * roughness;
        fscale = fscale * lacunarity;
    }
    let rmd = detail - floor(detail);
    if rmd != 0.0 {
        let sum2 = sum + openpbr_snoise_dim(dims, p * fscale) * amp;
        if norm_out {
            return mix(0.5 * sum / maxamp + 0.5, 0.5 * sum2 / (maxamp + amp) + 0.5, rmd);
        }
        return mix(sum, sum2, rmd);
    }
    if norm_out {
        return 0.5 * sum / maxamp + 0.5;
    }
    return sum;
}

fn openpbr_noise_select(
    dims: u32,
    p_in: vec4<f32>,
    detail: f32,
    roughness: f32,
    lacunarity: f32,
    off: f32,
    gain: f32,
    noise_kind: u32,
    norm_out: bool,
) -> f32 {
    if noise_kind == 0u {
        return openpbr_cycles_fbm(dims, p_in, detail, roughness, lacunarity, norm_out);
    }
    var p = p_in;
    let n = i32(detail);
    let rmd = detail - floor(detail);
    if noise_kind == 1u {
        var val = 1.0;
        var pwr = 1.0;
        for (var i: i32 = 0; i <= n; i = i + 1) {
            val = val * (pwr * openpbr_snoise_dim(dims, p) + 1.0);
            pwr = pwr * roughness;
            p = p * lacunarity;
        }
        if rmd != 0.0 {
            val = val * (rmd * pwr * openpbr_snoise_dim(dims, p) + 1.0);
        }
        return val;
    }
    if noise_kind == 2u {
        var pwr = roughness;
        var signal = off - abs(openpbr_snoise_dim(dims, p));
        signal = signal * signal;
        var val = signal;
        for (var i: i32 = 1; i <= n; i = i + 1) {
            p = p * lacunarity;
            let weight = clamp(signal * gain, 0.0, 1.0);
            signal = off - abs(openpbr_snoise_dim(dims, p));
            signal = signal * signal * weight;
            val = val + signal * pwr;
            pwr = pwr * roughness;
        }
        return val;
    }
    if noise_kind == 3u {
        var pwr = 1.0;
        var val = 0.0;
        var weight = 1.0;
        for (var i: i32 = 0; i <= n; i = i + 1) {
            if weight <= 0.001 { break; }
            weight = min(weight, 1.0);
            let signal = (openpbr_snoise_dim(dims, p) + off) * pwr;
            pwr = pwr * roughness;
            val = val + weight * signal;
            weight = weight * gain * signal;
            p = p * lacunarity;
        }
        if rmd != 0.0 && weight > 0.001 {
            weight = min(weight, 1.0);
            val = val + rmd * weight * (openpbr_snoise_dim(dims, p) + off) * pwr;
        }
        return val;
    }
    var pwr = roughness;
    var val = off + openpbr_snoise_dim(dims, p);
    p = p * lacunarity;
    for (var i: i32 = 1; i <= n; i = i + 1) {
        val = val + (openpbr_snoise_dim(dims, p) + off) * pwr * val;
        pwr = pwr * roughness;
        p = p * lacunarity;
    }
    if rmd != 0.0 {
        val = val + rmd * (openpbr_snoise_dim(dims, p) + off) * pwr * val;
    }
    return val;
}

fn openpbr_noise_rand_offset(dims: u32, seed: f32) -> vec4<f32> {
    if dims == 1u {
        return vec4<f32>(0.0, 0.0, 0.0, 100.0 + openpbr_hash_f1(seed) * 100.0);
    }
    return vec4<f32>(
        100.0 + openpbr_hash_f2(seed, 0.0) * 100.0,
        100.0 + openpbr_hash_f2(seed, 1.0) * 100.0,
        100.0 + openpbr_hash_f2(seed, 2.0) * 100.0,
        100.0 + openpbr_hash_f2(seed, 3.0) * 100.0
    );
}

fn openpbr_blender_noise(
    vector: vec3<f32>,
    w: f32,
    scale: f32,
    det_in: f32,
    rgh_in: f32,
    lacunarity: f32,
    off: f32,
    gain: f32,
    distortion: f32,
    dims: u32,
    noise_kind: u32,
    norm_out: bool,
    out_color: bool,
) -> vec3<f32> {
    let detail = clamp(det_in, 0.0, 15.0);
    let roughness = max(rgh_in, 0.0);
    var p = vec4<f32>(vector, w) * scale;
    if distortion != 0.0 {
        let orig = p;
        if dims == 1u {
            p.w = p.w + openpbr_snoise_dim(1u, orig + openpbr_noise_rand_offset(1u, 0.0)) * distortion;
        } else {
            p.x = p.x + openpbr_snoise_dim(dims, orig + openpbr_noise_rand_offset(dims, 0.0)) * distortion;
            p.y = p.y + openpbr_snoise_dim(dims, orig + openpbr_noise_rand_offset(dims, 1.0)) * distortion;
            if dims >= 3u {
                p.z = p.z + openpbr_snoise_dim(dims, orig + openpbr_noise_rand_offset(dims, 2.0)) * distortion;
            }
            if dims >= 4u {
                p.w = p.w + openpbr_snoise_dim(dims, orig + openpbr_noise_rand_offset(dims, 3.0)) * distortion;
            }
        }
    }
    let val = openpbr_noise_select(dims, p, detail, roughness, lacunarity, off, gain, noise_kind, norm_out);
    if !out_color {
        return vec3<f32>(val);
    }
    let s1 = f32(dims);
    let s2 = s1 + 1.0;
    return vec3<f32>(
        val,
        openpbr_noise_select(dims, p + openpbr_noise_rand_offset(dims, s1), detail, roughness, lacunarity, off, gain, noise_kind, norm_out),
        openpbr_noise_select(dims, p + openpbr_noise_rand_offset(dims, s2), detail, roughness, lacunarity, off, gain, noise_kind, norm_out)
    );
}

fn openpbr_blender_wave(
    vector: vec3<f32>,
    scale: f32,
    distortion: f32,
    detail: f32,
    detail_scale: f32,
    detail_roughness: f32,
    phase_off: f32,
    kind: u32,
    dir: u32,
    profile: u32,
) -> f32 {
    let p = (vector * scale + vec3<f32>(0.000001)) * 0.999999;
    var n = 0.0;
    if kind == 0u {
        if dir == 0u { n = p.x * 20.0; }
        else if dir == 1u { n = p.y * 20.0; }
        else if dir == 2u { n = p.z * 20.0; }
        else { n = (p.x + p.y + p.z) * 10.0; }
    } else {
        var rp = p;
        if dir == 0u { rp = rp * vec3<f32>(0.0, 1.0, 1.0); }
        else if dir == 1u { rp = rp * vec3<f32>(1.0, 0.0, 1.0); }
        else if dir == 2u { rp = rp * vec3<f32>(1.0, 1.0, 0.0); }
        n = length(rp) * 20.0;
    }
    n = n + phase_off;
    if distortion != 0.0 {
        let fbm = openpbr_cycles_fbm(3u, vec4<f32>(p * detail_scale, 0.0), clamp(detail, 0.0, 15.0), max(detail_roughness, 0.0), 2.0, true);
        n = n + distortion * (fbm * 2.0 - 1.0);
    }
    if profile == 0u {
        return 0.5 + 0.5 * sin(n - OPENPBR_PROC_PI * 0.5);
    }
    if profile == 1u {
        let t = n / OPENPBR_PROC_TAU;
        return t - floor(t);
    }
    let t = n / OPENPBR_PROC_TAU;
    return abs(t - floor(t + 0.5)) * 2.0;
}

struct OpenPbrVoronoiCell {
    jit: vec4<f32>,
    col: vec3<f32>,
}

fn openpbr_voronoi_cell(dims: u32, cf: vec4<f32>, ci: vec4<i32>, off: vec4<i32>) -> OpenPbrVoronoiCell {
    let inv = 1.0 / 2147483647.0;
    if dims == 1u {
        let c = cf.w + f32(off.w);
        let j = vec4<f32>(0.0, 0.0, 0.0, openpbr_hash_f1(c));
        let col = vec3<f32>(openpbr_hash_f1(c), openpbr_hash_f2(c, 1.0), openpbr_hash_f2(c, 2.0));
        return OpenPbrVoronoiCell(j, col);
    }
    if dims == 2u {
        let h = openpbr_hash_pcg2d(ci.xy + off.xy);
        let hc = openpbr_hash_pcg3d(vec3<i32>(ci.x + off.x, ci.y + off.y, 0));
        return OpenPbrVoronoiCell(
            vec4<f32>(f32(h.x) * inv, f32(h.y) * inv, 0.0, 0.0),
            vec3<f32>(f32(hc.x) * inv, f32(hc.y) * inv, f32(hc.z) * inv)
        );
    }
    if dims == 3u {
        let h = openpbr_hash_pcg3d(ci.xyz + off.xyz);
        let v = vec3<f32>(f32(h.x) * inv, f32(h.y) * inv, f32(h.z) * inv);
        return OpenPbrVoronoiCell(vec4<f32>(v, 0.0), v);
    }
    let h = openpbr_hash_pcg4d(ci + off);
    let v = vec4<f32>(f32(h.x) * inv, f32(h.y) * inv, f32(h.z) * inv, f32(h.w) * inv);
    return OpenPbrVoronoiCell(v, v.xyz);
}

fn openpbr_voronoi_dist(dims: u32, a: vec4<f32>, b: vec4<f32>, metric: u32, exp_p: f32) -> f32 {
    if dims == 1u {
        return abs(a.w - b.w);
    }
    let dx = abs(a.x - b.x);
    let dy = abs(a.y - b.y);
    let dz = select(0.0, abs(a.z - b.z), dims >= 3u);
    let dw = select(0.0, abs(a.w - b.w), dims >= 4u);
    if metric == 0u {
        return sqrt(dx * dx + dy * dy + dz * dz + dw * dw);
    }
    if metric == 1u {
        return dx + dy + dz + dw;
    }
    if metric == 2u {
        return max(max(dx, dy), max(dz, dw));
    }
    let px = select(pow(dx, exp_p), 0.0, dx <= 0.0);
    let py = select(pow(dy, exp_p), 0.0, dy <= 0.0);
    let pz = select(select(pow(dz, exp_p), 0.0, dz <= 0.0), 0.0, dims < 3u);
    let pw = select(select(pow(dw, exp_p), 0.0, dw <= 0.0), 0.0, dims < 4u);
    let s = px + py + pz + pw;
    return select(pow(s, 1.0 / exp_p), 0.0, s <= 0.0);
}

fn openpbr_voronoi_d2e_oct(dims: u32, coord: vec4<f32>, rand: f32) -> f32 {
    var masked = coord;
    if dims == 1u { masked = vec4<f32>(0.0, 0.0, 0.0, coord.w); }
    else if dims == 2u { masked = vec4<f32>(coord.xy, 0.0, 0.0); }
    else if dims == 3u { masked = vec4<f32>(coord.xyz, 0.0); }
    let cf = floor(masked);
    let local_p = masked - cf;
    let ci = vec4<i32>(i32(cf.x), i32(cf.y), i32(cf.z), i32(cf.w));
    let rx = select(0, 1, dims >= 2u);
    let ry = select(0, 1, dims >= 2u);
    let rz = select(0, 1, dims >= 3u);
    let rw = select(0, 1, dims == 1u || dims == 4u);
    var vclosest = vec4<f32>(0.0);
    var min_sq = 1e30;
    for (var w: i32 = -rw; w <= rw; w = w + 1) {
        for (var z: i32 = -rz; z <= rz; z = z + 1) {
            for (var y: i32 = -ry; y <= ry; y = y + 1) {
                for (var x: i32 = -rx; x <= rx; x = x + 1) {
                    let off = vec4<i32>(x, y, z, w);
                    let c = openpbr_voronoi_cell(dims, cf, ci, off);
                    let vp = vec4<f32>(f32(x), f32(y), f32(z), f32(w)) + c.jit * rand - local_p;
                    let sq = dot(vp, vp);
                    if sq < min_sq {
                        min_sq = sq;
                        vclosest = vp;
                    }
                }
            }
        }
    }
    var min_d = 1e30;
    for (var w: i32 = -rw; w <= rw; w = w + 1) {
        for (var z: i32 = -rz; z <= rz; z = z + 1) {
            for (var y: i32 = -ry; y <= ry; y = y + 1) {
                for (var x: i32 = -rx; x <= rx; x = x + 1) {
                    let off = vec4<i32>(x, y, z, w);
                    let c = openpbr_voronoi_cell(dims, cf, ci, off);
                    let vp = vec4<f32>(f32(x), f32(y), f32(z), f32(w)) + c.jit * rand - local_p;
                    let perp = vp - vclosest;
                    let p_sq = dot(perp, perp);
                    if p_sq > 0.0001 {
                        min_d = min(min_d, dot((vclosest + vp) * 0.5, perp / sqrt(p_sq)));
                    }
                }
            }
        }
    }
    return min_d;
}

fn openpbr_voronoi_radius(dims: u32, coord: vec4<f32>, rand: f32) -> f32 {
    var masked = coord;
    if dims == 1u { masked = vec4<f32>(0.0, 0.0, 0.0, coord.w); }
    else if dims == 2u { masked = vec4<f32>(coord.xy, 0.0, 0.0); }
    else if dims == 3u { masked = vec4<f32>(coord.xyz, 0.0); }
    let cf = floor(masked);
    let local_p = masked - cf;
    let ci = vec4<i32>(i32(cf.x), i32(cf.y), i32(cf.z), i32(cf.w));
    let rx = select(0, 1, dims >= 2u);
    let ry = select(0, 1, dims >= 2u);
    let rz = select(0, 1, dims >= 3u);
    let rw = select(0, 1, dims == 1u || dims == 4u);
    var closest = vec4<f32>(0.0);
    var closest_off = vec4<i32>(0);
    var min_sq = 1e30;
    for (var w: i32 = -rw; w <= rw; w = w + 1) {
        for (var z: i32 = -rz; z <= rz; z = z + 1) {
            for (var y: i32 = -ry; y <= ry; y = y + 1) {
                for (var x: i32 = -rx; x <= rx; x = x + 1) {
                    let off = vec4<i32>(x, y, z, w);
                    let c = openpbr_voronoi_cell(dims, cf, ci, off);
                    let pt = vec4<f32>(f32(x), f32(y), f32(z), f32(w)) + c.jit * rand;
                    let d = pt - local_p;
                    let sq = dot(d, d);
                    if sq < min_sq {
                        min_sq = sq;
                        closest = pt;
                        closest_off = off;
                    }
                }
            }
        }
    }
    var min_n = 1e30;
    var closest_n = vec4<f32>(0.0);
    for (var w: i32 = -rw; w <= rw; w = w + 1) {
        for (var z: i32 = -rz; z <= rz; z = z + 1) {
            for (var y: i32 = -ry; y <= ry; y = y + 1) {
                for (var x: i32 = -rx; x <= rx; x = x + 1) {
                    if x == 0 && y == 0 && z == 0 && w == 0 { continue; }
                    let sh = vec4<i32>(x, y, z, w) + closest_off;
                    let c = openpbr_voronoi_cell(dims, cf, ci, sh);
                    let pt = vec4<f32>(f32(sh.x), f32(sh.y), f32(sh.z), f32(sh.w)) + c.jit * rand;
                    let d = closest - pt;
                    let sq = dot(d, d);
                    if sq < min_n {
                        min_n = sq;
                        closest_n = pt;
                    }
                }
            }
        }
    }
    return length(closest_n - closest) * 0.5;
}

struct OpenPbrVoronoiOct {
    dist: f32,
    col: vec3<f32>,
    pos: vec4<f32>,
}

fn openpbr_voronoi_oct_fx(
    dims: u32,
    coord: vec4<f32>,
    feat: u32,
    metric: u32,
    sm_val: f32,
    exp_p: f32,
    rand: f32,
) -> OpenPbrVoronoiOct {
    var masked = coord;
    if dims == 1u { masked = vec4<f32>(0.0, 0.0, 0.0, coord.w); }
    else if dims == 2u { masked = vec4<f32>(coord.xy, 0.0, 0.0); }
    else if dims == 3u { masked = vec4<f32>(coord.xyz, 0.0); }
    let cf = floor(masked);
    let local_p = masked - cf;
    let ci = vec4<i32>(i32(cf.x), i32(cf.y), i32(cf.z), i32(cf.w));
    if feat == 2u && sm_val != 0.0 {
        let rx = select(0, 2, dims >= 2u);
        let ry = select(0, 2, dims >= 2u);
        let rz = select(0, 2, dims >= 3u);
        let rw = select(0, 2, dims == 1u || dims == 4u);
        var sd = 0.0;
        var sp = vec4<f32>(0.0);
        var sc = vec3<f32>(0.0);
        var started = false;
        for (var w: i32 = -rw; w <= rw; w = w + 1) {
            for (var z: i32 = -rz; z <= rz; z = z + 1) {
                for (var y: i32 = -ry; y <= ry; y = y + 1) {
                    for (var x: i32 = -rx; x <= rx; x = x + 1) {
                        let off = vec4<i32>(x, y, z, w);
                        let c = openpbr_voronoi_cell(dims, cf, ci, off);
                        let pt = vec4<f32>(f32(x), f32(y), f32(z), f32(w)) + c.jit * rand;
                        let d = openpbr_voronoi_dist(dims, pt, local_p, metric, exp_p);
                        var h = 1.0;
                        if started {
                            let t = clamp(0.5 + 0.5 * (sd - d) / sm_val, 0.0, 1.0);
                            h = t * t * (3.0 - 2.0 * t);
                        } else {
                            started = true;
                        }
                        let corr = sm_val * h * (1.0 - h);
                        sd = mix(sd, d, h) - corr;
                        let corr_cp = corr / (1.0 + 3.0 * sm_val);
                        sc = mix(sc, c.col, h) - vec3<f32>(corr_cp);
                        var pos_corr = vec4<f32>(corr_cp);
                        if dims == 1u { pos_corr = vec4<f32>(0.0, 0.0, 0.0, corr_cp); }
                        else if dims == 2u { pos_corr = vec4<f32>(corr_cp, corr_cp, 0.0, 0.0); }
                        else if dims == 3u { pos_corr = vec4<f32>(corr_cp, corr_cp, corr_cp, 0.0); }
                        sp = mix(sp, pt, h) - pos_corr;
                    }
                }
            }
        }
        return OpenPbrVoronoiOct(sd, sc, cf + sp);
    }
    let rx = select(0, 1, dims >= 2u);
    let ry = select(0, 1, dims >= 2u);
    let rz = select(0, 1, dims >= 3u);
    let rw = select(0, 1, dims == 1u || dims == 4u);
    var d1 = 1e30;
    var d2 = 1e30;
    var o1 = vec4<i32>(0);
    var p1 = vec4<f32>(0.0);
    var o2 = vec4<i32>(0);
    var p2 = vec4<f32>(0.0);
    for (var w: i32 = -rw; w <= rw; w = w + 1) {
        for (var z: i32 = -rz; z <= rz; z = z + 1) {
            for (var y: i32 = -ry; y <= ry; y = y + 1) {
                for (var x: i32 = -rx; x <= rx; x = x + 1) {
                    let off = vec4<i32>(x, y, z, w);
                    let c = openpbr_voronoi_cell(dims, cf, ci, off);
                    let pt = vec4<f32>(f32(x), f32(y), f32(z), f32(w)) + c.jit * rand;
                    let d = openpbr_voronoi_dist(dims, pt, local_p, metric, exp_p);
                    if d < d1 {
                        d2 = d1; d1 = d;
                        o2 = o1; o1 = off;
                        p2 = p1; p1 = pt;
                    } else if d < d2 {
                        d2 = d; o2 = off; p2 = pt;
                    }
                }
            }
        }
    }
    if feat == 1u {
        let c = openpbr_voronoi_cell(dims, cf, ci, o2);
        return OpenPbrVoronoiOct(d2, c.col, cf + p2);
    }
    let c = openpbr_voronoi_cell(dims, cf, ci, o1);
    return OpenPbrVoronoiOct(d1, c.col, cf + p1);
}

fn openpbr_blender_voronoi(
    vector: vec3<f32>,
    w_in: f32,
    scale: f32,
    det_in: f32,
    rgh_in: f32,
    lac: f32,
    sm_in: f32,
    exp_p: f32,
    rand_in: f32,
    dims: u32,
    feat: u32,
    metric: u32,
    norm_out: bool,
    out_kind: u32,
) -> vec3<f32> {
    let det = clamp(det_in, 0.0, 15.0);
    let rgh = clamp(rgh_in, 0.0, 1.0);
    let rand = clamp(rand_in, 0.0, 1.0);
    let sm_val = clamp(sm_in * 0.5, 0.0, 0.5);
    let p = vec4<f32>(vector, w_in) * scale;
    if feat == 4u {
        if out_kind != 4u { return vec3<f32>(0.0); }
        return vec3<f32>(openpbr_voronoi_radius(dims, p, rand));
    }
    let h = 0.5 + 0.5 * rand;
    let zero_in = det == 0.0 || rgh == 0.0;
    let limit = i32(ceil(det));
    let rem = det - floor(det);
    if feat == 3u {
        if out_kind != 0u { return vec3<f32>(0.0); }
        var amp = 1.0;
        var max_amp = h;
        var sc = 1.0;
        var dist = 8.0;
        for (var i: i32 = 0; i <= limit; i = i + 1) {
            let oct = openpbr_voronoi_d2e_oct(dims, p * sc, rand);
            if zero_in { dist = oct; break; }
            if f32(i) <= det {
                max_amp = mix(max_amp, h / sc, amp);
                dist = mix(dist, min(dist, oct / sc), amp);
                sc = sc * lac;
                amp = amp * rgh;
            } else if rem != 0.0 {
                let la = mix(max_amp, h / sc, amp);
                max_amp = mix(max_amp, la, rem);
                let ld = mix(dist, min(dist, oct / sc), amp);
                dist = mix(dist, min(dist, ld), rem);
            }
        }
        if norm_out && max_amp != 0.0 { dist = dist / max_amp; }
        return vec3<f32>(dist);
    }
    var corner = vec4<f32>(h);
    if dims == 1u { corner = vec4<f32>(0.0, 0.0, 0.0, h); }
    else if dims == 2u { corner = vec4<f32>(h, h, 0.0, 0.0); }
    else if dims == 3u { corner = vec4<f32>(h, h, h, 0.0); }
    let max_d = openpbr_voronoi_dist(dims, vec4<f32>(0.0), corner, metric, exp_p) * select(1.0, 2.0, feat == 1u);
    var amp = 1.0;
    var max_amp = 0.0;
    var sc = 1.0;
    var acc_d = 0.0;
    var acc_c = vec3<f32>(0.0);
    var acc_p = vec4<f32>(0.0);
    for (var i: i32 = 0; i <= limit; i = i + 1) {
        let oct = openpbr_voronoi_oct_fx(dims, p * sc, feat, metric, sm_val, exp_p, rand);
        if zero_in {
            max_amp = 1.0; acc_d = oct.dist; acc_c = oct.col; acc_p = oct.pos;
            break;
        }
        if f32(i) <= det {
            max_amp = max_amp + amp;
            acc_d = acc_d + oct.dist * amp;
            acc_c = acc_c + oct.col * amp;
            acc_p = mix(acc_p, oct.pos / sc, amp);
            sc = sc * lac;
            amp = amp * rgh;
        } else if rem != 0.0 {
            max_amp = mix(max_amp, max_amp + amp, rem);
            acc_d = mix(acc_d, acc_d + oct.dist * amp, rem);
            acc_c = mix(acc_c, acc_c + oct.col * amp, rem);
            acc_p = mix(acc_p, mix(acc_p, oct.pos / sc, amp), rem);
        }
    }
    if norm_out && max_amp != 0.0 {
        if max_d != 0.0 { acc_d = acc_d / (max_amp * max_d); }
        acc_c = acc_c / max_amp;
    }
    acc_p = select(acc_p / scale, vec4<f32>(0.0), scale == 0.0);
    if out_kind == 0u { return vec3<f32>(acc_d); }
    if out_kind == 1u { return acc_c; }
    if out_kind == 2u { return acc_p.xyz; }
    if out_kind == 3u { return vec3<f32>(acc_p.w); }
    return vec3<f32>(0.0);
}

fn openpbr_box_weights(n_obj: vec3<f32>, blend: f32) -> vec3<f32> {
    var n = abs(n_obj);
    let sum = n.x + n.y + n.z;
    if sum <= 1e-12 {
        return vec3<f32>(1.0, 0.0, 0.0);
    }
    n = n / sum;
    let lim = 0.5 * (1.0 + blend);
    if n.x > lim * (n.x + n.y) && n.x > lim * (n.x + n.z) {
        return vec3<f32>(1.0, 0.0, 0.0);
    }
    if n.y > lim * (n.x + n.y) && n.y > lim * (n.y + n.z) {
        return vec3<f32>(0.0, 1.0, 0.0);
    }
    if n.z > lim * (n.x + n.z) && n.z > lim * (n.y + n.z) {
        return vec3<f32>(0.0, 0.0, 1.0);
    }
    if blend > 0.0 {
        if n.z < (1.0 - lim) * (n.y + n.x) {
            let wx = clamp((n.x / (n.x + n.y) - 0.5 * (1.0 - blend)) / blend, 0.0, 1.0);
            return vec3<f32>(wx, 1.0 - wx, 0.0);
        }
        if n.x < (1.0 - lim) * (n.y + n.z) {
            let wy = clamp((n.y / (n.y + n.z) - 0.5 * (1.0 - blend)) / blend, 0.0, 1.0);
            return vec3<f32>(0.0, wy, 1.0 - wy);
        }
        if n.y < (1.0 - lim) * (n.x + n.z) {
            let wx = clamp((n.x / (n.x + n.z) - 0.5 * (1.0 - blend)) / blend, 0.0, 1.0);
            return vec3<f32>(wx, 0.0, 1.0 - wx);
        }
        let denom = 2.0 * lim - 1.0;
        return vec3<f32>(
            ((2.0 - lim) * n.x + (lim - 1.0)) / denom,
            ((2.0 - lim) * n.y + (lim - 1.0)) / denom,
            ((2.0 - lim) * n.z + (lim - 1.0)) / denom
        );
    }
    return vec3<f32>(1.0, 0.0, 0.0);
}
