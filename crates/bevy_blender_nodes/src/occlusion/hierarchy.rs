//! Median-split bounding volumes for the two levels of visibility tracing.
//! The triangle trees are shared. Only the much smaller placement tree changes with a pose.

use bevy::shape::{Aabb3d, BoundingVolume};
use bevy_math::Vec3A;

// Non-normalized segment. Parameter t stays in [0,1] under any affine transform.
pub(super) struct Ray {
    pub(super) origin: Vec3A,
    pub(super) direction: Vec3A,
    inverse: Vec3A,
}

impl Ray {
    pub(super) fn new(origin: Vec3A, direction: Vec3A) -> Self {
        Self {
            origin,
            direction,
            inverse: direction.recip(),
        }
    }

    fn misses(&self, bounds: &Aabb3d) -> bool {
        // A ray parallel to a slab can start on either face. Mask those axes
        // explicitly to avoid 0 * infinity dropping a boundary intersection.
        let mut a = (bounds.min - self.origin) * self.inverse;
        let mut b = (bounds.max - self.origin) * self.inverse;
        if !self.inverse.is_finite() {
            let parallel = self.direction.cmpeq(Vec3A::ZERO);
            if (parallel & (self.origin.cmplt(bounds.min) | self.origin.cmpgt(bounds.max))).any() {
                return true;
            }
            a = Vec3A::select(parallel, Vec3A::ZERO, a);
            b = Vec3A::select(parallel, Vec3A::ONE, b);
        }
        a.min(b).max_element().max(0.0) > a.max(b).min_element().min(1.0)
    }
}

struct Node {
    bounds: Aabb3d,
    // Nodes are in preorder. A miss skips the entire subtree without a traversal stack.
    after: usize,
    items: std::ops::Range<usize>,
}

pub(super) struct Hierarchy<T> {
    nodes: Vec<Node>,
    items: Vec<T>,
}

impl<T> Hierarchy<T> {
    pub(super) fn new(mut items: Vec<T>, bounds: fn(&T) -> Aabb3d, leaf_size: usize) -> Self {
        let mut nodes = Vec::new();
        if !items.is_empty() {
            split(&mut nodes, &mut items, 0, bounds, leaf_size);
        }
        Self { nodes, items }
    }

    pub(super) fn bounds(&self) -> Option<Aabb3d> {
        self.nodes.first().map(|n| n.bounds)
    }

    pub(super) fn any_hit(&self, ray: &Ray, test: impl Fn(&T) -> bool) -> bool {
        let mut index = 0;
        while let Some(node) = self.nodes.get(index) {
            if ray.misses(&node.bounds) {
                index = node.after;
            } else if !node.items.is_empty() && self.items[node.items.clone()].iter().any(&test) {
                return true;
            } else {
                index += 1;
            }
        }
        false
    }
}

fn split<T>(
    nodes: &mut Vec<Node>,
    items: &mut [T],
    start: usize,
    bounds: fn(&T) -> Aabb3d,
    leaf_size: usize,
) {
    let index = nodes.len();
    let extent = items[1..]
        .iter()
        .fold(bounds(&items[0]), |b, item| b.merge(&bounds(item)));
    let leaf = items.len() <= leaf_size;
    nodes.push(Node {
        bounds: extent,
        after: index + 1,
        items: if leaf {
            start..start + items.len()
        } else {
            0..0
        },
    });
    if !leaf {
        let axis = extent.half_size().max_position();
        let mid = items.len() / 2;
        items.select_nth_unstable_by(mid, |a, b| {
            bounds(a).center()[axis].total_cmp(&bounds(b).center()[axis])
        });
        let (left, right) = items.split_at_mut(mid);
        split(nodes, left, start, bounds, leaf_size);
        split(nodes, right, start + mid, bounds, leaf_size);
        nodes[index].after = nodes.len();
    }
}
