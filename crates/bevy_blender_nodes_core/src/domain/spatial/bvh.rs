//! Flat AABB bounding-volume hierarchy for spatial proximity and raycast queries.

use bevy_math::Vec3;

const LEAF_LIMIT: usize = 8;

/// Axis-aligned bounding box.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Aabb {
    pub min: Vec3,
    pub max: Vec3,
}

impl Aabb {
    pub(crate) const EMPTY: Self = Self {
        min: Vec3::splat(f32::INFINITY),
        max: Vec3::splat(f32::NEG_INFINITY),
    };

    #[inline]
    pub(crate) fn from_points(pts: &[Vec3]) -> Self {
        let mut out = Self::EMPTY;
        for &p in pts {
            out.min = out.min.min(p);
            out.max = out.max.max(p);
        }
        out
    }

    #[inline]
    pub(crate) fn expand(&mut self, other: &Self) {
        self.min = self.min.min(other.min);
        self.max = self.max.max(other.max);
    }

    #[inline]
    pub(crate) fn centroid(self) -> Vec3 {
        (self.min + self.max) * 0.5
    }

    #[inline]
    pub(crate) fn dist_sq_to_point(self, p: Vec3) -> f32 {
        let clamped = p.clamp(self.min, self.max);
        p.distance_squared(clamped)
    }

    #[inline]
    pub(crate) fn overlaps(&self, other: &Self) -> bool {
        self.min.x <= other.max.x
            && self.max.x >= other.min.x
            && self.min.y <= other.max.y
            && self.max.y >= other.min.y
            && self.min.z <= other.max.z
            && self.max.z >= other.min.z
    }

    /// Slab ray-AABB test returning the nearest entry `t` in `[0, max_t]`, or `None`.
    pub(crate) fn intersect_ray(self, origin: Vec3, dir: Vec3, max_t: f32) -> Option<f32> {
        let mut t_min = 0.0_f32;
        let mut t_max = max_t;
        for axis in 0..3 {
            let d = dir[axis];
            let o = origin[axis];
            let lo = self.min[axis];
            let hi = self.max[axis];
            if d.abs() <= 1e-24 {
                if o < lo || o > hi {
                    return None;
                }
                continue;
            }
            let inv = 1.0 / d;
            let mut t0 = (lo - o) * inv;
            let mut t1 = (hi - o) * inv;
            if t0 > t1 {
                std::mem::swap(&mut t0, &mut t1);
            }
            t_min = t_min.max(t0);
            t_max = t_max.min(t1);
            if t_max < t_min {
                return None;
            }
        }
        Some(t_min)
    }
}

#[derive(Debug, Clone, Copy)]
struct BvhNode {
    aabb: Aabb,
    /// For leaves (`count > 0`): start offset in `indices`. For internal nodes: left child index.
    first: u32,
    /// For leaves (`count > 0`): element count. For internal nodes (`count == 0`): right child index.
    second: u32,
    count: u32,
}

/// Flat binary AABB BVH over `0..item_count`.
#[derive(Debug, Clone, Default)]
pub(crate) struct Bvh {
    nodes: Vec<BvhNode>,
    indices: Vec<u32>,
}

impl Bvh {
    pub(crate) fn build(aabbs: &[Aabb]) -> Self {
        if aabbs.is_empty() {
            return Self::default();
        }
        let mut indices: Vec<u32> = (0..aabbs.len() as u32).collect();
        let mut nodes = Vec::with_capacity(aabbs.len() * 2);
        build_recursive(aabbs, &mut indices, 0, aabbs.len(), &mut nodes);
        Self { nodes, indices }
    }

    pub(crate) fn nearest(&self, query: Vec3, mut eval_item: impl FnMut(u32, f32) -> f32) {
        if self.nodes.is_empty() {
            return;
        }
        let mut best_d2 = f32::MAX;
        let mut stack = Vec::with_capacity(64);
        stack.push((0_u32, self.nodes[0].aabb.dist_sq_to_point(query)));
        while let Some((node_idx, node_d2)) = stack.pop() {
            if node_d2 > best_d2 {
                continue;
            }
            let node = self.nodes[node_idx as usize];
            if node.count > 0 {
                let start = node.first as usize;
                let end = start + node.count as usize;
                for &item in &self.indices[start..end] {
                    best_d2 = eval_item(item, best_d2);
                }
                continue;
            }
            let left = node.first;
            let right = node.second;
            let dl = self.nodes[left as usize].aabb.dist_sq_to_point(query);
            let dr = self.nodes[right as usize].aabb.dist_sq_to_point(query);
            if dl < dr {
                if dr <= best_d2 {
                    stack.push((right, dr));
                }
                if dl <= best_d2 {
                    stack.push((left, dl));
                }
            } else {
                if dl <= best_d2 {
                    stack.push((left, dl));
                }
                if dr <= best_d2 {
                    stack.push((right, dr));
                }
            }
        }
    }

    pub(crate) fn raycast(
        &self,
        origin: Vec3,
        dir: Vec3,
        max_t: f32,
        mut hit_item: impl FnMut(u32, f32) -> Option<f32>,
    ) {
        if self.nodes.is_empty() || max_t < 0.0 {
            return;
        }
        let mut best_t = max_t;
        let mut stack = Vec::with_capacity(64);
        if let Some(t0) = self.nodes[0].aabb.intersect_ray(origin, dir, best_t) {
            stack.push((0_u32, t0));
        }
        while let Some((node_idx, t_enter)) = stack.pop() {
            if t_enter > best_t {
                continue;
            }
            let node = self.nodes[node_idx as usize];
            if node.count > 0 {
                let start = node.first as usize;
                let end = start + node.count as usize;
                for &item in &self.indices[start..end] {
                    if let Some(t) = hit_item(item, best_t)
                        && t <= best_t
                    {
                        best_t = t;
                    }
                }
                continue;
            }
            let left = node.first;
            let right = node.second;
            let tl = self.nodes[left as usize]
                .aabb
                .intersect_ray(origin, dir, best_t);
            let tr = self.nodes[right as usize]
                .aabb
                .intersect_ray(origin, dir, best_t);
            match (tl, tr) {
                (Some(a), Some(b)) if a < b => {
                    stack.push((right, b));
                    stack.push((left, a));
                }
                (Some(a), Some(b)) => {
                    stack.push((left, a));
                    stack.push((right, b));
                }
                (Some(a), None) => stack.push((left, a)),
                (None, Some(b)) => stack.push((right, b)),
                (None, None) => {}
            }
        }
    }

    pub(crate) fn query_aabb(&self, query: Aabb, mut visit: impl FnMut(u32)) {
        if self.nodes.is_empty() || !self.nodes[0].aabb.overlaps(&query) {
            return;
        }
        let mut stack = Vec::with_capacity(64);
        stack.push(0_u32);
        while let Some(node_idx) = stack.pop() {
            let node = self.nodes[node_idx as usize];
            if node.count > 0 {
                let start = node.first as usize;
                let end = start + node.count as usize;
                for &item in &self.indices[start..end] {
                    visit(item);
                }
                continue;
            }
            if self.nodes[node.first as usize].aabb.overlaps(&query) {
                stack.push(node.first);
            }
            if self.nodes[node.second as usize].aabb.overlaps(&query) {
                stack.push(node.second);
            }
        }
    }
}

fn build_recursive(
    aabbs: &[Aabb],
    indices: &mut [u32],
    start: usize,
    end: usize,
    nodes: &mut Vec<BvhNode>,
) -> u32 {
    let mut bounds = Aabb::EMPTY;
    let mut centroid_bounds = Aabb::EMPTY;
    for &idx in &indices[start..end] {
        let b = aabbs[idx as usize];
        bounds.expand(&b);
        let c = b.centroid();
        centroid_bounds.min = centroid_bounds.min.min(c);
        centroid_bounds.max = centroid_bounds.max.max(c);
    }

    let count = end - start;
    let node_idx = nodes.len() as u32;
    if count <= LEAF_LIMIT {
        nodes.push(BvhNode {
            aabb: bounds,
            first: start as u32,
            second: 0,
            count: count as u32,
        });
        return node_idx;
    }

    let extent = centroid_bounds.max - centroid_bounds.min;
    let axis = if extent.x >= extent.y && extent.x >= extent.z {
        0
    } else if extent.y >= extent.z {
        1
    } else {
        2
    };

    let mid = start + count / 2;
    if extent[axis] > 1e-12 {
        indices[start..end].select_nth_unstable_by(mid - start, |&a, &b| {
            aabbs[a as usize].centroid()[axis].total_cmp(&aabbs[b as usize].centroid()[axis])
        });
    }

    nodes.push(BvhNode {
        aabb: bounds,
        first: 0,
        second: 0,
        count: 0,
    });
    let left = build_recursive(aabbs, indices, start, mid, nodes);
    let right = build_recursive(aabbs, indices, mid, end, nodes);
    nodes[node_idx as usize].first = left;
    nodes[node_idx as usize].second = right;
    node_idx
}
