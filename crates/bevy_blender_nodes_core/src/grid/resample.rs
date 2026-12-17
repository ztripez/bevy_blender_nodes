//! Uniform rescaling of a float tree, ported from `OpenVDB` 13 `tools/GridTransformer.h`
//! with its `BoxSampler`.

use super::tree::{LEAF_DIM, Tree};
use bevy_math::{DVec3, IVec3};

/// Trilinear sample at an index position, and whether any of the eight neighbours is active.
pub(super) fn box_sample(tree: &Tree<f32>, position: DVec3) -> (f32, bool) {
    let base = position.floor();
    let uvw = position - base;
    let base = base.as_ivec3();
    let mut data = [0.0_f32; 8];
    let mut active = false;
    for (i, slot) in data.iter_mut().enumerate() {
        let step = IVec3::new((i >> 2) as i32, ((i >> 1) & 1) as i32, (i & 1) as i32);
        let (value, on) = tree.probe(base + step);
        *slot = value;
        active |= on;
    }
    let lerp = |a: f32, b: f32, t: f64| (f64::from(a) + f64::from(b - a) * t) as f32;
    let z: [f32; 4] = std::array::from_fn(|i| lerp(data[2 * i], data[2 * i + 1], uvw.z));
    let value = lerp(lerp(z[0], z[1], uvw.y), lerp(z[2], z[3], uvw.y), uvw.x);
    (value, active)
}

/// Samples every output voxel around the image of the input block starting at `origin`.
fn transform_block(input: &Tree<f32>, origin: IVec3, factor: f64, out: &mut Tree<f32>) {
    let lo = origin.as_dvec3() * factor;
    let hi = (origin + IVec3::splat(LEAF_DIM)).as_dvec3() * factor;
    let min = lo.min(hi).floor().as_ivec3() - IVec3::ONE;
    let max = lo.max(hi).ceil().as_ivec3() + IVec3::ONE;
    for x in min.x..=max.x {
        for y in min.y..=max.y {
            for z in min.z..=max.z {
                let c = IVec3::new(x, y, z);
                let (value, active) = box_sample(input, c.as_dvec3() / factor);
                if active {
                    out.set_on(c, value);
                } else if !out.is_on(c) {
                    out.set_off(c, value);
                }
            }
        }
    }
}

fn scaled(input: &Tree<f32>, factor: f64, background: f32) -> Tree<f32> {
    let mut out = Tree::new(background);
    for leaf in input.leaves() {
        transform_block(input, leaf.origin, factor, &mut out);
    }
    let base = input.background();
    for tile in input
        .tiles()
        .filter(|t| t.active || t.value.to_bits() != base.to_bits())
    {
        transform_block(input, tile.origin, factor, &mut out);
    }
    out
}

/// Resamples `input` by `factor` voxels per input voxel, halving repeatedly first when shrinking
/// by more than two. The result has a zero background, like a newly created grid.
pub(super) fn resample(input: &Tree<f32>, factor: f64) -> Tree<f32> {
    let mut factor = factor;
    let mut source = None;
    while factor < 0.5 {
        let tree: &Tree<f32> = source.as_ref().unwrap_or(input);
        source = Some(scaled(tree, 0.5, input.background()));
        factor *= 2.0;
    }
    scaled(source.as_ref().unwrap_or(input), factor, 0.0)
}
