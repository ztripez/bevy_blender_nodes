// Cycles-exact ShaderNodeTexSky WGSL library (Preetham, Hosek-Wilkie, and Nishita).

fn openpbr_sky_xyz_to_rgb(xyz: vec3<f32>) -> vec3<f32> {
    let r = dot(vec3<f32>(3.2409699, -1.5373832, -0.4986108), xyz);
    let g = dot(vec3<f32>(-0.9692436, 1.8759675, 0.0415551), xyz);
    let b = dot(vec3<f32>(0.0556301, -0.2039770, 1.0569715), xyz);
    return max(vec3<f32>(r, g, b), vec3<f32>(0.0));
}

fn openpbr_sky_dir_spherical(dir: vec3<f32>) -> vec2<f32> {
    return vec2<f32>(acos(clamp(dir.z, -1.0, 1.0)), atan2(dir.y, dir.x));
}

fn openpbr_sky_angle_between(thetav: f32, phiv: f32, theta: f32, phi: f32) -> f32 {
    let cospsi = sin(thetav) * sin(theta) * cos(phi - phiv) + cos(thetav) * cos(theta);
    return acos(clamp(cospsi, -1.0, 1.0));
}

fn openpbr_sky_perez(c03: vec4<f32>, c4: f32, theta: f32, gamma: f32) -> f32 {
    let ct = cos(theta);
    let cg = cos(gamma);
    return (1.0 + c03.x * exp(c03.y / ct)) * (1.0 + c03.z * exp(c03.w * gamma) + c4 * cg * cg);
}

fn openpbr_sky_preetham(
    dir: vec3<f32>,
    sunphi: f32,
    suntheta: f32,
    rad: vec3<f32>,
    cx03: vec4<f32>,
    cx4: f32,
    cy03: vec4<f32>,
    cy4: f32,
    cz03: vec4<f32>,
    cz4: f32,
) -> vec3<f32> {
    let sph = openpbr_sky_dir_spherical(dir);
    let phi = -sph.y + 1.57079632679;
    let gamma = openpbr_sky_angle_between(sph.x, phi, suntheta, sunphi);
    let theta = min(sph.x, 1.56979632679);
    let x = rad.y * openpbr_sky_perez(cy03, cy4, theta, gamma);
    let y = rad.z * openpbr_sky_perez(cz03, cz4, theta, gamma);
    let big_y = rad.x * openpbr_sky_perez(cx03, cx4, theta, gamma);
    var xyz = vec3<f32>(0.0, big_y, 0.0);
    if y != 0.0 {
        let big_x = (x / y) * big_y;
        let big_z = select(0.0, ((1.0 - x - y) / y) * big_y, big_y != 0.0);
        xyz = vec3<f32>(big_x, big_y, big_z);
    }
    return openpbr_sky_xyz_to_rgb(xyz);
}

fn openpbr_sky_hosek_ch(c03: vec4<f32>, c47: vec4<f32>, c8: f32, theta: f32, gamma: f32) -> f32 {
    let ct = cos(theta);
    let cg = cos(gamma);
    let exp_m = exp(c47.x * gamma);
    let ray_m = cg * cg;
    let den = max(1.0 + c8 * c8 - 2.0 * c8 * cg, 1e-12);
    let mie_m = (1.0 + ray_m) / (den * sqrt(den));
    let zenith = sqrt(max(ct, 0.0));
    return (1.0 + c03.x * exp(c03.y / (ct + 0.01)))
        * (c03.z + c03.w * exp_m + c47.y * ray_m + c47.z * mie_m + c47.w * zenith);
}

fn openpbr_sky_hosek(
    dir: vec3<f32>,
    sunphi: f32,
    suntheta: f32,
    rad: vec3<f32>,
    cx03: vec4<f32>,
    cx47: vec4<f32>,
    cx8: f32,
    cy03: vec4<f32>,
    cy47: vec4<f32>,
    cy8: f32,
    cz03: vec4<f32>,
    cz47: vec4<f32>,
    cz8: f32,
) -> vec3<f32> {
    let sph = openpbr_sky_dir_spherical(dir);
    let phi = -sph.y + 1.57079632679;
    let gamma = openpbr_sky_angle_between(sph.x, phi, suntheta, sunphi);
    let theta = min(sph.x, 1.56979632679);
    let xyz = vec3<f32>(
        openpbr_sky_hosek_ch(cx03, cx47, cx8, theta, gamma) * rad.x,
        openpbr_sky_hosek_ch(cy03, cy47, cy8, theta, gamma) * rad.y,
        openpbr_sky_hosek_ch(cz03, cz47, cz8, theta, gamma) * rad.z
    );
    return openpbr_sky_xyz_to_rgb(xyz) * (6.28318530718 / 683.0);
}

fn openpbr_sky_ray_sphere(pos: vec3<f32>, dir: vec3<f32>, radius: f32) -> f32 {
    let b = dot(pos, dir);
    let c = dot(pos, pos) - radius * radius;
    if c > 0.0 && b > 0.0 { return -1.0; }
    let d = b * b - c;
    if d < 0.0 { return -1.0; }
    let sd = sqrt(d);
    return select(-b - sd, -b + sd, d >= b * b);
}

fn openpbr_sky_nishita_ext(h_km: f32, air: f32, aer: f32, oz: f32) -> vec4<f32> {
    let aer_d = 1.3681e20 * (exp(-h_km / 0.73) + (2e6 / 1.3681e20)) * aer;
    let aer_e = (vec4<f32>(2.8722e-24, 4.6168e-24, 7.9706e-24, 1.3578e-23)
        + vec4<f32>(1.5908e-22, 1.7711e-22, 2.0942e-22, 2.4033e-22)) * aer_d;
    let lh = log(max(h_km, 1e-4));
    let d_oz = 3.785474e20 * exp(-(lh - 3.22261) * (lh - 3.22261) * 5.5555553 - lh);
    let mol_a = vec4<f32>(3.472e-25, 3.914e-25, 1.349e-25, 11.03e-27) * (334.5 * d_oz * oz);
    let mol_s = vec4<f32>(6.605e-3, 1.067e-2, 1.842e-2, 3.156e-2)
        * exp(-0.07771971 * pow(max(h_km, 0.0), 1.1636424)) * air;
    return aer_e + mol_a + mol_s;
}

fn openpbr_sky_nishita_sun_tr(cos_t: f32, norm_alt: f32, air: f32, aer: f32, oz: f32) -> vec4<f32> {
    let sin_t = sqrt(1.0 - min(cos_t * cos_t, 1.0));
    let sdir = vec3<f32>(-sin_t, 0.0, cos_t);
    let orig = vec3<f32>(0.0, 0.0, 6371.0 + 100.0 * clamp(norm_alt, 0.0, 1.0));
    let td = openpbr_sky_ray_sphere(orig, sdir, 6471.0);
    if td <= 0.0 { return vec4<f32>(0.0); }
    let dt = td / 8.0;
    var acc = vec4<f32>(0.0);
    for (var s: i32 = 0; s < 8; s = s + 1) {
        let alt = max(length(orig + sdir * ((f32(s) + 0.5) * dt)) - 6371.0, 0.0);
        acc = acc + openpbr_sky_nishita_ext(alt, air, aer, oz) * dt;
    }
    return exp(-acc);
}

fn openpbr_sky_nishita(
    dir: vec3<f32>,
    mult_scat: bool,
    sun_angles: vec4<f32>,
    earth_angle: f32,
    p_bot: vec3<f32>,
    p_top: vec3<f32>,
    atmo: vec4<f32>,
) -> vec3<f32> {
    let sun_elev = sun_angles.x;
    let sun_rot = sun_angles.y;
    let ang_diam = sun_angles.z;
    let sun_int = sun_angles.w;
    let alt_km = atmo.x;
    let air = atmo.y;
    let aer = atmo.z;
    let oz = atmo.w;
    let sph = openpbr_sky_dir_spherical(dir);
    let dir_elev = 1.57079632679 - sph.x;
    var xyz = vec3<f32>(0.0);
    if ang_diam >= 0.0 && dir_elev > earth_angle {
        let st = sun_elev - 1.57079632679;
        let sp = sun_rot - 1.57079632679;
        let sdir = vec3<f32>(sin(st) * cos(sp), sin(st) * sin(sp), cos(st));
        let udir = select(vec3<f32>(0.0, 0.0, 1.0), normalize(dir), dot(dir, dir) > 1e-16);
        let sang = 2.0 * asin(clamp(length(udir - sdir) * 0.5, 0.0, 1.0));
        let hang = ang_diam * 0.5;
        if sang < hang {
            let y = ((dir_elev - sun_elev) / ang_diam) + 0.5;
            let r = clamp(sang / hang, 0.0, 1.0);
            let limb = 1.0 - 0.6 * (1.0 - sqrt(1.0 - r * r));
            xyz = mix(p_bot, p_top, y) * (sun_int * limb);
        }
    }
    let u_raw = (-sph.y - 1.57079632679 + sun_rot) / 6.28318530718;
    let u = u_raw - floor(u_raw);
    let az = 6.28318530718 * select(u, 1.0 - u, u > 0.5);
    let rdir = vec3<f32>(cos(dir_elev) * cos(az), cos(dir_elev) * sin(az), sin(dir_elev));
    let cs_z = cos(1.57079632679 - sun_elev);
    let sdir_l = vec3<f32>(-sqrt(1.0 - min(cs_z * cs_z, 1.0)), 0.0, cs_z);
    let orig = vec3<f32>(0.0, 0.0, 6371.0 + alt_km);
    let ad = openpbr_sky_ray_sphere(orig, rdir, 6471.0);
    let gd = openpbr_sky_ray_sphere(orig, rdir, 6371.0);
    let td = select(gd, ad, gd < 0.0);
    if td > 0.0 {
        let ct = dot(-rdir, sdir_l);
        let mol_p = 0.05968310366 * (1.0 + ct * ct);
        let den = 1.64 + 1.6 * ct;
        let aer_p = 0.07957747155 * 0.36 / (den * sqrt(max(den, 1e-8)));
        let dt = td / 12.0;
        var l_acc = vec4<f32>(0.0);
        var tr = vec4<f32>(1.0);
        for (var i: i32 = 0; i < 12; i = i + 1) {
            let xt = orig + rdir * ((f32(i) + 0.5) * dt);
            let d = length(xt);
            let alt = max(d - 6371.0, 0.0);
            let nh = clamp(alt * 0.01, 0.0, 1.0);
            let sc = dot(xt / d, sdir_l);
            let aer_d = 1.3681e20 * (exp(-alt / 0.73) + (2e6 / 1.3681e20)) * aer;
            let aer_s = vec4<f32>(1.5908e-22, 1.7711e-22, 2.0942e-22, 2.4033e-22) * aer_d;
            let mol_s = vec4<f32>(6.605e-3, 1.067e-2, 1.842e-2, 3.156e-2)
                * exp(-0.07771971 * pow(max(alt, 0.0), 1.1636424)) * air;
            let ext = openpbr_sky_nishita_ext(alt, air, aer, oz);
            let t_sun = openpbr_sky_nishita_sun_tr(sc, nh, air, aer, oz);
            var ms = vec4<f32>(0.0);
            if mult_scat {
                ms = 0.02 * vec4<f32>(0.217, 0.347, 0.594, 1.0) / (1.0 + 5.0 * exp(-17.92 * sc));
            }
            let s_rad = vec4<f32>(1.679, 1.828, 1.986, 1.307)
                * (mol_s * (mol_p * t_sun + ms) + aer_s * (aer_p * t_sun + ms));
            let step_tr = exp(-dt * ext);
            l_acc = l_acc + tr * ((s_rad - s_rad * step_tr) / max(ext, vec4<f32>(1e-7)));
            tr = tr * step_tr;
        }
        xyz = xyz
            + vec3<f32>(53.386917, 22.981337, 0.0) * l_acc.x
            + vec3<f32>(43.904846, 71.34779, 0.10250687) * l_acc.y
            + vec3<f32>(1.6137278, 18.42296, 31.742922) * l_acc.z
            + vec3<f32>(20.762669, 2.3614213, 110.4801) * l_acc.w;
    }
    return openpbr_sky_xyz_to_rgb(xyz);
}
