//! Smooths points of triangles facing against the gradient (`relaxDisorientedTriangles`).

use super::{Field, normalize, polygons::Pool};
use bevy_math::{IVec3, Vec3};

fn disoriented(field: &Field<'_>, points: &[Vec3], pools: &[Pool]) -> Vec<bool> {
    let inverse = field.transform.inverse();
    let mut mask = vec![false; points.len()];
    for tri in pools.iter().flat_map(|p| &p.triangles) {
        let [a, b, c] = tri.map(|i| points[i as usize]);
        let normal = normalize((c - a).cross(b - a));
        let centroid = (a + b + c) * (1.0 / 3.0);
        let index = inverse.transform_point3(centroid.as_dvec3());
        let voxel: IVec3 = (index + 0.5).floor().as_ivec3();
        if field.gradient_direction(voxel).dot(normal) < -0.5 {
            for &i in tri {
                mask[i as usize] = true;
            }
        }
    }
    mask
}

pub(super) fn relax_disoriented(field: &Field<'_>, points: &mut [Vec3], pools: &[Pool]) {
    let mask = disoriented(field, points, pools);
    let mut sums = vec![(Vec3::ZERO, 0_u32); points.len()];
    let mut add = |face: &[u32]| {
        for &i in face {
            if mask[i as usize] {
                let corners = face.iter().map(|&j| points[j as usize]);
                let total = corners.reduce(|a, b| a + b).unwrap_or_default();
                let slot = &mut sums[i as usize];
                slot.0 += total;
                slot.1 += face.len() as u32;
            }
        }
    };
    for pool in pools {
        pool.quads.iter().for_each(|q| add(q));
        pool.triangles.iter().for_each(|t| add(t));
    }
    for (point, (sum, count)) in points.iter_mut().zip(sums) {
        if count > 0 {
            *point = sum * (1.0 / f64::from(count)) as f32;
        }
    }
}
