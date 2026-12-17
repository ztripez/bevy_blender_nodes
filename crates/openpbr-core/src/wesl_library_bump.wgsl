fn openpbr_bump_world_normal(
    world_pos: vec3<f32>,
    base_world_n: vec3<f32>,
    height_field: f32,
    distance_m: f32,
    strength: f32,
) -> vec3<f32> {
    let n = normalize(base_world_n);
    let dpdx_p = dpdx(world_pos);
    let dpdy_p = dpdy(world_pos);
    let dhdx = dpdx(height_field);
    let dhdy = dpdy(height_field);
    let r1 = cross(dpdy_p, n);
    let r2 = cross(n, dpdx_p);
    let det = dot(dpdx_p, r1);
    let abs_det = abs(det);
    if abs_det < 1e-12 {
        return n;
    }
    let sign_det = select(-1.0, 1.0, det >= 0.0);
    let scaled_grad = (distance_m * sign_det) * (dhdx * r1 + dhdy * r2);
    let perturbed = normalize(abs_det * n - scaled_grad);
    return normalize(mix(n, perturbed, max(strength, 0.0)));
}
