// White Noise, Magic, Brick and Gabor textures: WGSL twins of `patterns.rs`, following
// Blender 5.2 `intern/cycles/kernel/svm/{white_noise,magic,brick,gabor}.h`.

const OPENPBR_HASH_UNIT: f32 = 2.3283064370807974e-10;

fn openpbr_hash_f3(k: vec3<f32>) -> f32 {
    let u = bitcast<vec3<u32>>(k);
    return f32(openpbr_hash_u3(u.x, u.y, u.z)) * OPENPBR_HASH_UNIT;
}

fn openpbr_hash_f4(k: vec4<f32>) -> f32 {
    let u = bitcast<vec4<u32>>(k);
    return f32(openpbr_hash_u4(u.x, u.y, u.z, u.w)) * OPENPBR_HASH_UNIT;
}

fn openpbr_white_noise(p: vec4<f32>, dims: u32, output_color: bool) -> vec3<f32> {
    var c: vec3<f32>;
    if dims == 1u {
        c = vec3<f32>(openpbr_hash_f1(p.w), openpbr_hash_f2(p.w, 1.0), openpbr_hash_f2(p.w, 2.0));
    } else if dims == 2u {
        c = vec3<f32>(
            openpbr_hash_f2(p.x, p.y),
            openpbr_hash_f3(vec3<f32>(p.x, p.y, 1.0)),
            openpbr_hash_f3(vec3<f32>(p.x, p.y, 2.0)),
        );
    } else if dims == 3u {
        c = vec3<f32>(
            openpbr_hash_f3(p.xyz),
            openpbr_hash_f4(vec4<f32>(p.xyz, 1.0)),
            openpbr_hash_f4(vec4<f32>(p.xyz, 2.0)),
        );
    } else {
        c = vec3<f32>(openpbr_hash_f4(p), openpbr_hash_f4(p.zxwy), openpbr_hash_f4(p.wzyx));
    }
    return select(vec3<f32>(c.x), c, output_color);
}

fn openpbr_magic(
    p: vec3<f32>,
    scale: f32,
    distortion: f32,
    depth: u32,
    output_color: bool,
) -> vec3<f32> {
    let q = (p * scale) % vec3<f32>(OPENPBR_PROC_TAU);
    var x = sin((q.x + q.y + q.z) * 5.0);
    var y = cos((-q.x + q.y - q.z) * 5.0);
    var z = -cos((-q.x - q.y + q.z) * 5.0);
    var d = distortion;
    if depth > 0u {
        x *= d;
        y *= d;
        z *= d;
        y = -cos(x - y + z);
        y *= d;
        for (var level = 1u; level < min(depth, 10u); level++) {
            switch level {
                case 1u: { x = cos(x - y - z) * d; }
                case 2u: { z = sin(-x - y - z) * d; }
                case 3u: { x = -cos(-x + y - z) * d; }
                case 4u: { y = -sin(-x + y + z) * d; }
                case 5u: { y = -cos(-x + y + z) * d; }
                case 6u: { x = cos(x + y + z) * d; }
                case 7u: { z = sin(x + y - z) * d; }
                case 8u: { x = -cos(-x - y + z) * d; }
                default: { y = -sin(x - y + z) * d; }
            }
        }
    }
    if d != 0.0 {
        d *= 2.0;
        x /= d;
        y /= d;
        z /= d;
    }
    let c = vec3<f32>(0.5 - x, 0.5 - y, 0.5 - z);
    return select(vec3<f32>((c.x + c.y + c.z) / 3.0), c, output_color);
}

fn openpbr_brick_noise(seed: u32) -> f32 {
    var n = (seed + 1013u) & 0x7fffffffu;
    n = (n >> 13u) ^ n;
    let nn = (n * (n * n * 60493u + 19990303u) + 1376312589u) & 0x7fffffffu;
    return 0.5 * (f32(nn) / 1073741824.0);
}

fn openpbr_brick(
    co: vec3<f32>,
    color1: vec3<f32>,
    color2: vec3<f32>,
    mortar: vec3<f32>,
    scale: f32,
    mortar_size: f32,
    mortar_smooth: f32,
    bias: f32,
    brick_width: f32,
    row_height: f32,
    offset_amount: f32,
    offset_frequency: i32,
    squash_amount: f32,
    squash_frequency: i32,
    output_fac: bool,
) -> vec3<f32> {
    let p = co * scale;
    let row = i32(floor(p.y / row_height));
    var width = brick_width;
    var offset = 0.0;
    if offset_frequency != 0 && squash_frequency != 0 {
        if row % squash_frequency == 0 {
            width *= squash_amount;
        }
        if row % offset_frequency == 0 {
            offset = width * offset_amount;
        }
    }
    let column = i32(floor((p.x + offset) / width));
    let x = (p.x + offset) - width * f32(column);
    let y = p.y - row_height * f32(row);
    let seed = bitcast<u32>((row << 16u) + (column & 0xffff));
    let tint = clamp(openpbr_brick_noise(seed) + bias, 0.0, 1.0);

    let edge = min(min(x, y), min(width - x, row_height - y));
    var fac = 0.0;
    if edge < mortar_size {
        fac = 1.0;
        if mortar_smooth != 0.0 {
            let t = 1.0 - edge / mortar_size;
            if t < mortar_smooth {
                let s = t / mortar_smooth;
                fac = (3.0 - 2.0 * s) * s * s;
            }
        }
    }
    if output_fac {
        return vec3<f32>(fac);
    }
    var body = color1;
    if fac != 1.0 {
        body = color1 * (1.0 - tint) + color2 * tint;
    }
    return body * (1.0 - fac) + mortar * fac;
}

fn openpbr_gabor_envelope(distance_squared: f32) -> f32 {
    return exp(-OPENPBR_PROC_PI * distance_squared)
        * (0.5 + 0.5 * cos(OPENPBR_PROC_PI * distance_squared));
}

fn openpbr_phasor(magnitude: f32, angle: f32) -> vec2<f32> {
    return vec2<f32>(cos(angle), sin(angle)) * magnitude;
}

fn openpbr_gabor_cell_2d(
    cell: vec2<f32>,
    position: vec2<f32>,
    frequency: f32,
    isotropy: f32,
    base: f32,
) -> vec2<f32> {
    var sum = vec2<f32>(0.0);
    for (var i = 0u; i < 8u; i++) {
        let seed = f32(i) * 3.0;
        let random = (openpbr_hash_f3(vec3<f32>(cell, seed)) - 0.5) * OPENPBR_PROC_PI;
        let orientation = base + random * isotropy;
        let s = seed + 1.0;
        let center = vec2<f32>(
            openpbr_hash_f3(vec3<f32>(cell, s)),
            openpbr_hash_f3(vec3<f32>(s, cell.x, cell.y)),
        );
        let local = position - center;
        let distance_squared = dot(local, local);
        if distance_squared >= 1.0 {
            continue;
        }
        let weight = select(1.0, -1.0, openpbr_hash_f3(vec3<f32>(cell, seed + 2.0)) < 0.5);
        let angle = OPENPBR_PROC_TAU * dot(local, openpbr_phasor(frequency, orientation));
        sum += weight * openpbr_phasor(openpbr_gabor_envelope(distance_squared), angle);
    }
    return sum;
}

fn openpbr_gabor_orientation_3d(base: vec3<f32>, isotropy: f32, seed: vec4<f32>) -> vec3<f32> {
    if isotropy == 0.0 {
        return base;
    }
    let planar = length(base.xy);
    var cosine = 1.0;
    if planar > 0.0 {
        cosine = clamp(base.x / planar, -1.0, 1.0);
    }
    var inclination = acos(clamp(base.z, -1.0, 1.0));
    var azimuth = select(1.0, -1.0, base.y < 0.0) * acos(cosine);
    inclination += openpbr_hash_f4(seed) * OPENPBR_PROC_PI * isotropy;
    azimuth += openpbr_hash_f4(seed.zxwy) * OPENPBR_PROC_PI * isotropy;
    return vec3<f32>(
        sin(inclination) * cos(azimuth),
        sin(inclination) * sin(azimuth),
        cos(inclination),
    );
}

fn openpbr_gabor_cell_3d(
    cell: vec3<f32>,
    position: vec3<f32>,
    frequency: f32,
    isotropy: f32,
    base: vec3<f32>,
) -> vec2<f32> {
    var sum = vec2<f32>(0.0);
    for (var i = 0u; i < 8u; i++) {
        let seed = f32(i) * 3.0;
        let orientation = openpbr_gabor_orientation_3d(base, isotropy, vec4<f32>(cell, seed));
        let k = vec4<f32>(cell, seed + 1.0);
        let center = vec3<f32>(
            openpbr_hash_f4(k),
            openpbr_hash_f4(k.zxwy),
            openpbr_hash_f4(k.wzyx),
        );
        let local = position - center;
        let distance_squared = dot(local, local);
        if distance_squared >= 1.0 {
            continue;
        }
        let weight = select(1.0, -1.0, openpbr_hash_f4(vec4<f32>(cell, seed + 2.0)) < 0.5);
        let angle = OPENPBR_PROC_TAU * dot(local, frequency * orientation);
        sum += weight * openpbr_phasor(openpbr_gabor_envelope(distance_squared), angle);
    }
    return sum;
}

// `output`: 0 Value, 1 Phase, 2 Intensity.
fn openpbr_gabor(
    p: vec3<f32>,
    scale: f32,
    frequency_in: f32,
    anisotropy: f32,
    orientation: vec3<f32>,
    three_d: bool,
    output: u32,
) -> vec3<f32> {
    let coordinates = p * scale;
    let isotropy = 1.0 - clamp(anisotropy, 0.0, 1.0);
    let frequency = max(0.001, frequency_in);
    var sum = vec2<f32>(0.0);
    var integral = 0.25;
    if three_d {
        integral = 1.0 / (4.0 * 1.41421356);
        var direction = vec3<f32>(0.0);
        if dot(orientation, orientation) > 0.0 {
            direction = normalize(orientation);
        }
        let cell = floor(coordinates);
        let local = coordinates - cell;
        for (var k = -1; k <= 1; k++) {
            for (var j = -1; j <= 1; j++) {
                for (var i = -1; i <= 1; i++) {
                    let offset = vec3<f32>(f32(i), f32(j), f32(k));
                    sum += openpbr_gabor_cell_3d(
                        cell + offset, local - offset, frequency, isotropy, direction);
                }
            }
        }
    } else {
        let cell = floor(coordinates.xy);
        let local = coordinates.xy - cell;
        for (var j = -1; j <= 1; j++) {
            for (var i = -1; i <= 1; i++) {
                let offset = vec2<f32>(f32(i), f32(j));
                sum += openpbr_gabor_cell_2d(
                    cell + offset, local - offset, frequency, isotropy, orientation.x);
            }
        }
    }
    let normalization = 6.0 * sqrt(8.0 * 0.5 * integral);
    var result = (sum.y / normalization) * 0.5 + 0.5;
    if output == 1u {
        var angle = 0.0;
        if sum.x != 0.0 || sum.y != 0.0 {
            angle = atan2(sum.y, sum.x);
        }
        result = (angle + OPENPBR_PROC_PI) / OPENPBR_PROC_TAU;
    } else if output == 2u {
        result = length(sum) / normalization;
    }
    return vec3<f32>(result);
}

// Cycles' Box projection weights (`svm_node_tex_image_box`) from the object-space normal.
fn openpbr_box_weights(normal: vec3<f32>, blend: f32) -> vec3<f32> {
    var n = abs(normal);
    n = n / (n.x + n.y + n.z);
    let limit = 0.5 * (1.0 + blend);
    var w = vec3<f32>(0.0);
    if n.x > limit * (n.x + n.y) && n.x > limit * (n.x + n.z) {
        w.x = 1.0;
    } else if n.y > limit * (n.x + n.y) && n.y > limit * (n.y + n.z) {
        w.y = 1.0;
    } else if n.z > limit * (n.x + n.z) && n.z > limit * (n.y + n.z) {
        w.z = 1.0;
    } else if blend > 0.0 {
        if n.z < (1.0 - limit) * (n.y + n.x) {
            w.x = clamp((n.x / (n.x + n.y) - 0.5 * (1.0 - blend)) / blend, 0.0, 1.0);
            w.y = 1.0 - w.x;
        } else if n.x < (1.0 - limit) * (n.y + n.z) {
            w.y = clamp((n.y / (n.y + n.z) - 0.5 * (1.0 - blend)) / blend, 0.0, 1.0);
            w.z = 1.0 - w.y;
        } else if n.y < (1.0 - limit) * (n.x + n.z) {
            w.x = clamp((n.x / (n.x + n.z) - 0.5 * (1.0 - blend)) / blend, 0.0, 1.0);
            w.z = 1.0 - w.x;
        } else {
            w = ((2.0 - limit) * n + vec3<f32>(limit - 1.0)) / (2.0 * limit - 1.0);
        }
    } else {
        w.x = 1.0;
    }
    return w;
}

// Wraps texel index `c` into `[0, size)`: 0 repeat, 1 extend, 2 mirror (Cycles' wrap modes).
fn openpbr_wrap_texel(c: i32, size: i32, mode: u32) -> i32 {
    if mode == 1u {
        return clamp(c, 0, size - 1);
    }
    if mode == 2u {
        let m = abs(c + select(0, 1, c < 0)) % (2 * size);
        return select(m, 2 * size - m - 1, m >= size);
    }
    return ((c % size) + size) % size;
}

// `Closest` image interpolation at a top-down texture coordinate.
fn openpbr_texel_closest(t: texture_2d<f32>, uv: vec2<f32>, mode: u32) -> vec4<f32> {
    let size = vec2<i32>(textureDimensions(t));
    let c = vec2<i32>(floor(uv * vec2<f32>(size)));
    return textureLoad(
        t,
        vec2<i32>(openpbr_wrap_texel(c.x, size.x, mode), openpbr_wrap_texel(c.y, size.y, mode)),
        0,
    );
}

// Decodes a tangent-space normal map sample, keeping its alpha.
fn openpbr_tangent_rgba(s: vec4<f32>) -> vec4<f32> {
    return vec4<f32>(openpbr_unit_or_z(s.xyz * 2.0 - vec3<f32>(1.0)), s.w);
}
