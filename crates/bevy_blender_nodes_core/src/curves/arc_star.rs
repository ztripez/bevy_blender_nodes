//! Poly spline primitives matching Blender's Star and Arc nodes.

use super::{AttrColumn, AttrDomainIr, EvaluatedCurve, EvaluatedSpline, Quat, TAU, Vec3};

fn poly(points: Vec<Vec3>, cyclic: bool) -> EvaluatedCurve {
    EvaluatedCurve {
        splines: vec![EvaluatedSpline::from_polyline(
            points,
            vec![],
            vec![],
            cyclic,
        )],
    }
}

fn sample_arc(
    resolution: i32,
    center: Vec3,
    connect: bool,
    sample: impl Fn(f32) -> Vec3,
) -> EvaluatedCurve {
    let n = resolution.max(2);
    let step = 1.0 / (n - 1) as f32;
    let mut points: Vec<_> = (0..n).map(|i| sample(i as f32 * step)).collect();
    if connect {
        points.push(center);
    }
    poly(points, connect)
}

fn sweep(angle: f32, invert: bool) -> f32 {
    if invert { angle - TAU } else { angle }
}

impl EvaluatedCurve {
    /// Generates alternating outer and inner points with a point-domain outer selection.
    pub fn star(points: i32, inner: f32, outer: f32, twist: f32, selection: &str) -> Self {
        let count = points.max(3);
        let step = TAU / count as f32;
        let mut positions = Vec::with_capacity(count as usize * 2);
        for i in 0..count {
            let a = step * i as f32;
            let b = a + step * 0.5 + twist;
            positions.push(Vec3::new(a.cos(), a.sin(), 0.0) * outer.max(0.0));
            positions.push(Vec3::new(b.cos(), b.sin(), 0.0) * inner.max(0.0));
        }
        let mut curve = poly(positions, true);
        if !selection.is_empty() {
            let values = (0..count).flat_map(|_| [true, false]).collect();
            curve.splines[0].attributes.insert(
                (AttrDomainIr::Point, selection.into()),
                AttrColumn::Bool(values),
            );
        }
        curve
    }

    /// Samples an XY arc in radians, optionally closing the sector through the origin.
    pub fn arc_radius(
        resolution: i32,
        radius: f32,
        start: f32,
        angle: f32,
        connect: bool,
        invert: bool,
    ) -> Self {
        let sweep = sweep(angle, invert);
        sample_arc(resolution, Vec3::ZERO, connect, |t| {
            let theta = start + t * sweep;
            Vec3::new(theta.cos(), theta.sin(), 0.0) * radius
        })
    }

    /// Returns Arc's center, Z-up normal and radius without allocating a sampled curve.
    pub fn arc_properties(resolution: i32, [a, b, c]: [Vec3; 3]) -> (Vec3, Vec3, f32) {
        let ab = b - a;
        let ac = c - a;
        let cross = ac.cross(ab);
        let mut normal = cross.normalize_or_zero();
        if normal.z < 0.0 {
            normal = -normal;
        }
        let u = ab.normalize_or_zero();
        let v = ac.normalize_or_zero();
        if resolution <= 2 || normal == Vec3::ZERO || u == v || u == -v {
            return (a.midpoint(c), normal, 0.0);
        }
        // Intersect the perpendicular bisectors in the triangle's own plane.
        let center = a
            + (ab.cross(cross) * ac.length_squared() + cross.cross(ac) * ab.length_squared())
                / (2.0 * cross.length_squared());
        (center, normal, center.distance(b))
    }

    /// Samples the arc through three control points. A degenerate triple uses the longest chord.
    pub fn arc_points(
        resolution: i32,
        points: [Vec3; 3],
        offset: f32,
        connect: bool,
        invert: bool,
    ) -> Self {
        let [a, b, c] = points;
        let (center, _, radius) = Self::arc_properties(resolution, points);
        if radius == 0.0 {
            let ab = a.distance_squared(b);
            let ac = a.distance_squared(c);
            let bc = b.distance_squared(c);
            let (start, end) = if ab > ac && ab > bc {
                (a, b)
            } else if bc > ab && bc > ac {
                (b, c)
            } else {
                (a, c)
            };
            return sample_arc(resolution, center, connect, |t| start.lerp(end, t));
        }
        // Sample about the oriented axis. Only the Normal output is flipped to face Z-up.
        let axis = (b - a).cross(c - a).normalize();
        let start = (a - center).normalize();
        let end = (c - center).normalize();
        let angle = axis
            .dot(start.cross(end))
            .atan2(start.dot(end))
            .rem_euclid(TAU);
        let sweep = sweep(angle, invert);
        sample_arc(resolution, center, connect, |t| {
            center + (Quat::from_axis_angle(axis, offset + sweep * t) * start) * radius
        })
    }
}
