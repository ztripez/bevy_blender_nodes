//! Sharing of field results while one geometry instruction runs.
//!
//! A generated field is a closure that calls the closures of its inputs, so an input used twice is
//! evaluated twice, and the repetition multiplies with every level of the graph. [`FieldMemo`]
//! keeps the last value of such a field and [`ColumnMemo`] keeps results that need a whole domain,
//! such as a blur. Both are declared next to the closure they serve, so a loop body starts with
//! fresh ones, and both are keyed by the [`FieldCtx`] they were filled from.
//!
//! A [`FieldCtx`] borrows its geometry, which therefore cannot change while the context exists,
//! and every context has its own id. A result can never be read back for other geometry.

use super::{
    AttrColumn, AttrDomainIr, AttrValue, AttributeMap, GeoData, PointTable,
    fields_ops::{
        adapt_incident, average_mat4_slice, build_edge_lookup, canonical_edge, corner_edge_indices,
        face_edge_indices,
    },
};
use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    ops::{Deref, Range},
    rc::Rc,
};

thread_local! {
    static NEXT_ID: Cell<u64> = const { Cell::new(0) };
}

/// Geometry that fields are evaluated on.
#[derive(Debug, Clone, Copy)]
pub struct FieldCtx<'a> {
    geo: &'a GeoData,
    id: u64,
}

impl<'a> FieldCtx<'a> {
    /// Starts evaluating fields on `geo`.
    pub fn new(geo: &'a GeoData) -> Self {
        let id = NEXT_ID.with(|next| {
            let id = next.get();
            next.set(id + 1);
            id
        });
        Self { geo, id }
    }

    /// This context, so that `g.fields()` works on geometry and on a context for it alike.
    #[must_use]
    pub fn fields(&self) -> Self {
        *self
    }
}

impl GeoData {
    /// Starts evaluating fields on this geometry.
    pub fn fields(&self) -> FieldCtx<'_> {
        FieldCtx::new(self)
    }
}

/// Reads that interpolate between mesh domains. These shadow the methods of [`GeoData`], which
/// search the whole mesh for the neighbors of every element.
impl FieldCtx<'_> {
    /// See [`GeoData::attr_on_domain_full`].
    pub fn attr_on_domain_full(&self, domain: AttrDomainIr, name: &str, idx: usize) -> AttrValue {
        if self.interpolates_mesh(domain)
            && !self.points.attributes.has_column(domain, name)
            && let Some(((src_domain, _), col)) =
                self.points.attributes.iter().find(|((_, k), _)| k == name)
        {
            return self.column_on_domain(*src_domain, domain, col, idx);
        }
        self.geo.attr_on_domain_full(domain, name, idx)
    }

    /// See [`GeoData::column_on_domain`].
    pub fn column_on_domain(
        &self,
        src_domain: AttrDomainIr,
        dst_domain: AttrDomainIr,
        col: &AttrColumn,
        dst_idx: usize,
    ) -> AttrValue {
        if col.is_empty()
            || !self.interpolates_mesh(dst_domain)
            || dst_idx >= self.points.domain_len(dst_domain)
        {
            return self
                .geo
                .column_on_domain(src_domain, dst_domain, col, dst_idx);
        }
        let Some(incidence) = Incidence::cached(self, src_domain, dst_domain) else {
            return self
                .geo
                .column_on_domain(src_domain, dst_domain, col, dst_idx);
        };
        let incident = incidence.of(dst_idx);
        if let AttrColumn::Mat4(values) = col {
            return AttrValue::Mat4(average_mat4_slice(values, incident.iter().copied()));
        }
        adapt_incident(src_domain, dst_domain, col, incident)
    }

    /// Whether reads on `domain` come from a mesh with faces or edges to interpolate over.
    fn interpolates_mesh(&self, domain: AttrDomainIr) -> bool {
        !matches!(domain, AttrDomainIr::Instance | AttrDomainIr::Curve)
            && !self.points.is_empty()
            && !self.points.is_point_cloud
    }
}

/// The elements of one mesh domain that touch each element of another, in ascending order.
struct Incidence {
    /// Where the list of each target element starts in `items`, then the end of the last one.
    offsets: Vec<usize>,
    items: Vec<usize>,
}

/// The context and domains that an [`Incidence`] was built for.
type IncidenceKey = (u64, AttrDomainIr, AttrDomainIr);

thread_local! {
    static INCIDENCE: RefCell<Vec<(IncidenceKey, Rc<Incidence>)>> =
        const { RefCell::new(Vec::new()) };
}

impl Incidence {
    /// Tables kept at once, over all contexts of this thread.
    const LIMIT: usize = 8;

    fn of(&self, target: usize) -> &[usize] {
        &self.items[self.offsets[target]..self.offsets[target + 1]]
    }

    /// The table for `ctx`, or `None` when a single lookup is direct anyway.
    fn cached(ctx: &FieldCtx<'_>, src: AttrDomainIr, dst: AttrDomainIr) -> Option<Rc<Self>> {
        let key = (ctx.id, src, dst);
        INCIDENCE.with(|cache| {
            if let Some((_, table)) = cache.borrow().iter().find(|(k, _)| *k == key) {
                return Some(Rc::clone(table));
            }
            let table = Rc::new(Self::build(&ctx.points, src, dst)?);
            let mut cache = cache.borrow_mut();
            if cache.len() >= Self::LIMIT {
                cache.remove(0);
            }
            cache.push((key, Rc::clone(&table)));
            Some(table)
        })
    }

    fn build(pt: &PointTable, src: AttrDomainIr, dst: AttrDomainIr) -> Option<Self> {
        use AttrDomainIr::{Corner, Edge, Face, Point};
        let mut lists = vec![Vec::new(); pt.domain_len(dst)];
        let faces = || (0..pt.face_count()).map(|f| (f, face_range(pt, f)));
        match (src, dst) {
            (Edge, Point) => {
                for (e, &[a, b]) in pt.edges.iter().enumerate() {
                    push_once(&mut lists, a, e);
                    push_once(&mut lists, b, e);
                }
            }
            (Face, Point) => {
                for (f, corners) in faces() {
                    for &v in &pt.face_corners[corners] {
                        push_once(&mut lists, v, f);
                    }
                }
            }
            (Corner, Point) => {
                for (c, &v) in pt.face_corners.iter().enumerate() {
                    push_once(&mut lists, v, c);
                }
            }
            (Edge, Face) => {
                let edges = build_edge_lookup(pt);
                for (f, list) in lists.iter_mut().enumerate() {
                    *list = face_edge_indices(pt, &edges, f);
                }
            }
            (Edge, Corner) => {
                let edges = build_edge_lookup(pt);
                for (c, list) in lists.iter_mut().enumerate() {
                    *list = corner_edge_indices(pt, &edges, c);
                }
            }
            (Face | Corner, Edge) => {
                let mut sides: HashMap<[u32; 2], Vec<usize>> = HashMap::new();
                for (f, corners) in faces() {
                    for c in corners.clone() {
                        let next = if c + 1 < corners.end {
                            c + 1
                        } else {
                            corners.start
                        };
                        let key = canonical_edge(pt.face_corners[c], pt.face_corners[next]);
                        let side = sides.entry(key).or_default();
                        if src == Corner {
                            side.extend([c, next]);
                        } else if side.last() != Some(&f) {
                            side.push(f);
                        }
                    }
                }
                for (list, &[a, b]) in lists.iter_mut().zip(&pt.edges) {
                    if let Some(side) = sides.get(&canonical_edge(a, b)) {
                        list.clone_from(side);
                    }
                }
            }
            _ => return None,
        }
        let mut table = Self {
            offsets: Vec::with_capacity(lists.len() + 1),
            items: Vec::new(),
        };
        table.offsets.push(0);
        for list in &lists {
            table.items.extend_from_slice(list);
            table.offsets.push(table.items.len());
        }
        Some(table)
    }
}

fn face_range(pt: &PointTable, face: usize) -> Range<usize> {
    pt.face_offsets[face] as usize..pt.face_offsets[face + 1] as usize
}

/// Adds `item` to the list of `target` unless it was just added.
fn push_once(lists: &mut [Vec<usize>], target: u32, item: usize) {
    if let Some(list) = lists.get_mut(target as usize)
        && list.last() != Some(&item)
    {
        list.push(item);
    }
}

impl Deref for FieldCtx<'_> {
    type Target = GeoData;

    fn deref(&self) -> &GeoData {
        self.geo
    }
}

/// The last value of a field that several other fields read.
#[derive(Debug)]
pub struct FieldMemo<T> {
    key: Cell<Option<(u64, AttrDomainIr, usize)>>,
    value: RefCell<Option<T>>,
}

impl<T> Default for FieldMemo<T> {
    fn default() -> Self {
        Self {
            key: Cell::new(None),
            value: RefCell::new(None),
        }
    }
}

impl<T: Clone> FieldMemo<T> {
    /// The field's value for element `idx` of `domain`, evaluated unless it was the last one read.
    pub fn get(
        &self,
        ctx: &FieldCtx<'_>,
        domain: AttrDomainIr,
        idx: usize,
        eval: impl FnOnce() -> T,
    ) -> T {
        let key = Some((ctx.id, domain, idx));
        if self.key.get() == key
            && let Some(value) = &*self.value.borrow()
        {
            return value.clone();
        }
        // The field may read itself at another element, so nothing is borrowed while it runs.
        let value = eval();
        *self.value.borrow_mut() = Some(value.clone());
        self.key.set(key);
        value
    }
}

/// Domain, and up to two parameters that the column depends on.
type ColumnKey = (u64, AttrDomainIr, [i32; 2]);

/// Whole-domain results of a field that needs every element to compute one.
#[derive(Debug, Default)]
pub struct ColumnMemo {
    columns: RefCell<Vec<(ColumnKey, Rc<AttrColumn>)>>,
}

impl ColumnMemo {
    /// Columns kept at once: one field is rarely read on more than two domains.
    const LIMIT: usize = 4;

    /// The column for `domain` and `params`, computed by `eval` on first use.
    pub fn get(
        &self,
        ctx: &FieldCtx<'_>,
        domain: AttrDomainIr,
        params: [i32; 2],
        eval: impl FnOnce() -> AttrColumn,
    ) -> Rc<AttrColumn> {
        let key = (ctx.id, domain, params);
        if let Some((_, column)) = self.columns.borrow().iter().find(|(k, _)| *k == key) {
            return Rc::clone(column);
        }
        let column = Rc::new(eval());
        let mut columns = self.columns.borrow_mut();
        columns.retain(|((id, ..), _)| *id == ctx.id);
        if columns.len() >= Self::LIMIT {
            columns.remove(0);
        }
        columns.push((key, Rc::clone(&column)));
        column
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const POINT: AttrDomainIr = AttrDomainIr::Point;

    #[test]
    fn a_repeated_read_is_evaluated_once() {
        let geo = GeoData::default();
        let ctx = FieldCtx::new(&geo);
        let (memo, runs) = (FieldMemo::default(), Cell::new(0));
        let read = |ctx: &FieldCtx<'_>, domain, idx| {
            memo.get(ctx, domain, idx, || {
                runs.set(runs.get() + 1);
                (domain, idx)
            })
        };
        assert_eq!(read(&ctx, POINT, 1), (POINT, 1));
        assert_eq!(read(&ctx, POINT, 1), (POINT, 1));
        assert_eq!(runs.get(), 1);
        assert_eq!(read(&ctx, POINT, 2), (POINT, 2));
        assert_eq!(read(&ctx, AttrDomainIr::Face, 2), (AttrDomainIr::Face, 2));
        assert_eq!(runs.get(), 3);
        // A new context may hold other geometry at the same address.
        read(&FieldCtx::new(&geo), AttrDomainIr::Face, 2);
        assert_eq!(runs.get(), 4);
    }

    #[test]
    fn a_field_may_read_itself_at_other_elements() {
        fn sum(memo: &FieldMemo<usize>, ctx: &FieldCtx<'_>, idx: usize) -> usize {
            memo.get(ctx, POINT, idx, || match idx {
                0 => 0,
                _ => idx + sum(memo, ctx, idx - 1),
            })
        }
        let geo = GeoData::default();
        let memo = FieldMemo::default();
        assert_eq!(sum(&memo, &FieldCtx::new(&geo), 4), 10);
        assert_eq!(sum(&memo, &FieldCtx::new(&geo), 3), 6);
    }

    #[test]
    fn a_missing_target_element_reads_zero_from_a_longer_source_column() {
        let geo = crate::mesh_grid(1.0, 1.0, 3, 3);
        let col = AttrColumn::Float(vec![1.0; geo.points.positions.len()]);
        let read = |idx| geo.column_on_domain(POINT, AttrDomainIr::Face, &col, idx);
        assert_eq!(read(3), AttrValue::Float(1.0));
        assert_eq!(
            read(4),
            AttrValue::Float(0.0),
            "the grid has 9 points but only 4 faces"
        );
    }

    #[test]
    fn incidence_tables_match_the_direct_search() {
        // A closed cube, a grid with borders, and a mesh with a degenerate face, a duplicate
        // edge, a loose edge and a face side that has no edge.
        let mut odd = crate::mesh_grid(1.0, 1.0, 3, 3);
        odd.points.edges.extend([odd.points.edges[0], [0, 8]]);
        odd.points.edges.remove(3);
        odd.points.face_corners.extend([0, 1, 0, 4]);
        let end = odd.points.face_corners.len() as u32;
        odd.points.face_offsets.push(end);
        let cube = crate::mesh_cube(bevy_math::Vec3::ONE, 3, 2, 2);
        let domains = [
            AttrDomainIr::Point,
            AttrDomainIr::Edge,
            AttrDomainIr::Face,
            AttrDomainIr::Corner,
        ];
        for geo in [cube, crate::mesh_grid(1.0, 1.0, 4, 3), odd] {
            let ctx = FieldCtx::new(&geo);
            for (src, dst) in domains.iter().flat_map(|&s| domains.map(|d| (s, d))) {
                let n = geo.points.domain_len(src);
                let columns = [
                    AttrColumn::Float((0..n).map(|i| (i as f32).sin()).collect()),
                    AttrColumn::Bool((0..n).map(|i| i % 3 != 0).collect()),
                    AttrColumn::Int((0..n).map(|i| i as i32 * 7).collect()),
                ];
                if let Some(table) = Incidence::build(&geo.points, src, dst) {
                    for i in 0..geo.points.domain_len(dst) {
                        let direct = geo.points.incident_domain_indices(src, dst, i);
                        assert_eq!(table.of(i), direct, "{src:?} to {dst:?}, element {i}");
                    }
                }
                for col in &columns {
                    for i in 0..geo.points.domain_len(dst) + 2 {
                        assert_eq!(
                            ctx.column_on_domain(src, dst, col, i),
                            geo.column_on_domain(src, dst, col, i),
                            "{src:?} to {dst:?}, element {i}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn columns_are_kept_per_context_domain_and_parameters() {
        let geo = GeoData::default();
        let ctx = FieldCtx::new(&geo);
        let (memo, runs) = (ColumnMemo::default(), Cell::new(0));
        let read = |ctx: &FieldCtx<'_>, domain, params| {
            memo.get(ctx, domain, params, || {
                runs.set(runs.get() + 1);
                AttrColumn::Int(vec![runs.get()])
            })
        };
        let first = read(&ctx, POINT, [1, 0]);
        read(&ctx, POINT, [2, 0]);
        read(&ctx, AttrDomainIr::Edge, [1, 0]);
        assert!(Rc::ptr_eq(&first, &read(&ctx, POINT, [1, 0])));
        assert_eq!(runs.get(), 3);
        read(&FieldCtx::new(&geo), POINT, [1, 0]);
        assert_eq!(runs.get(), 4);
        assert_eq!(memo.columns.borrow().len(), 1, "older contexts are dropped");
    }
}
