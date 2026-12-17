//! One point per surface sheet crossing a cell, or per merged region (`ComputePoints`).

use super::{
    Field,
    cells::{CORNERS, CellLeaf, Cells, SIGNS},
    tables::EDGE_GROUPS,
};
use bevy_math::{DVec3, IVec3, Vec3};
use std::collections::BTreeMap;

/// The twelve cell edges as `(first corner, second corner, offset of the first, axis)`.
const CELL_EDGES: [(usize, usize, DVec3, usize); 12] = [
    (0, 1, DVec3::new(0.0, 0.0, 0.0), 0),
    (1, 2, DVec3::new(1.0, 0.0, 0.0), 2),
    (3, 2, DVec3::new(0.0, 0.0, 1.0), 0),
    (0, 3, DVec3::new(0.0, 0.0, 0.0), 2),
    (4, 5, DVec3::new(0.0, 1.0, 0.0), 0),
    (5, 6, DVec3::new(1.0, 1.0, 0.0), 2),
    (7, 6, DVec3::new(0.0, 1.0, 1.0), 0),
    (4, 7, DVec3::new(0.0, 1.0, 0.0), 2),
    (0, 4, DVec3::new(0.0, 0.0, 0.0), 1),
    (1, 5, DVec3::new(1.0, 0.0, 0.0), 1),
    (2, 6, DVec3::new(1.0, 0.0, 1.0), 1),
    (3, 7, DVec3::new(0.0, 0.0, 1.0), 1),
];

/// Average crossing of the edges in `group`, relative to the cell origin.
fn sheet_point(field: &Field<'_>, c: IVec3, signs: usize, group: u8) -> DVec3 {
    let values = CORNERS.map(|o| f64::from(field.tree.value(c + o)));
    let iso = f64::from(field.isovalue);
    let mut sum = DVec3::ZERO;
    let mut samples = 0;
    for (i, &(a, b, base, axis)) in CELL_EDGES.iter().enumerate() {
        if EDGE_GROUPS[signs][i + 1] == group {
            sum += base;
            sum[axis] += (iso - values[a]) / (values[b] - values[a]);
            samples += 1;
        }
    }
    if samples > 1 {
        sum *= 1.0 / f64::from(samples);
    }
    sum
}

fn world(field: &Field<'_>, p: DVec3) -> Vec3 {
    field.transform.transform_point3(p).as_vec3()
}

fn leaf_points(field: &Field<'_>, leaf: &mut CellLeaf, points: &mut Vec<Vec3>) {
    let mut regions: BTreeMap<u32, Vec<usize>> = BTreeMap::new();
    for offset in 0..leaf.flags.len() {
        if leaf.flags[offset] == 0 {
            continue;
        }
        if leaf.ids[offset] != 0 {
            regions.entry(leaf.ids[offset]).or_default().push(offset);
            continue;
        }
        leaf.ids[offset] = points.len() as u32;
        let signs = usize::from(leaf.flags[offset] & SIGNS);
        let c = leaf.coord(offset);
        for group in 1..=EDGE_GROUPS[signs][0] {
            let p = sheet_point(field, c, signs, group) + c.as_dvec3();
            points.push(world(field, p));
        }
    }
    for offsets in regions.into_values() {
        let mut sum = DVec3::ZERO;
        for &offset in &offsets {
            leaf.ids[offset] = points.len() as u32;
            let signs = usize::from(leaf.flags[offset] & SIGNS);
            let c = leaf.coord(offset);
            sum += c.as_dvec3() + sheet_point(field, c, signs, 1);
        }
        if offsets.len() > 1 {
            sum *= 1.0 / offsets.len() as f64;
        }
        points.push(world(field, sum));
    }
}

pub(super) fn compute_points(field: &Field<'_>, cells: &mut Cells) -> Vec<Vec3> {
    let mut points = Vec::new();
    for leaf in cells.values_mut() {
        leaf_points(field, leaf, &mut points);
    }
    points
}
