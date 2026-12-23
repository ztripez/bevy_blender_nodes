//! Node to instruction lowering.

use super::{GridDerivative, GridFilter, GridQueryInstr, SdfFilter, VolumeMeshMode, VolumeOpInstr};
use crate::geo_lower::{
    AttrStorageType, GeoInstr, GeoLowerCtx, GeoReg, GraphNodeIr, SocketValue, TreeScope,
    eval_geo_node_out, eval_geo_socket, eval_geo_socket_in, has_incoming_link, node_prop_str,
    strings, unsupported_operation,
};
use crate::sockets;
use bevy_blender_nodes_core::grid::{
    AdvectLimiter, AdvectScheme, Connectivity, CsgOperation, DistributeVolumeMode,
    GridInterpolation, GridValueType, PruneMode, TilePolicy, VOXEL_EXTENT_X_ATTR,
    VOXEL_EXTENT_Y_ATTR, VOXEL_EXTENT_Z_ATTR, VOXEL_IS_TILE_ATTR, VOXEL_X_ATTR, VOXEL_Y_ATTR,
    VOXEL_Z_ATTR,
};
use bevy_blender_nodes_ir::AttrDomainIr;

/// Everything one node needs while lowering.
struct Node<'n, 's, 'c, 't, 'p> {
    source: &'n GraphNodeIr,
    scope: &'s mut TreeScope<'t>,
    ctx: &'c mut GeoLowerCtx<'p>,
    depth: usize,
}

impl Node<'_, '_, '_, '_, '_> {
    fn push(&mut self, op: VolumeOpInstr) -> GeoReg {
        self.ctx.prog.push(GeoInstr::VolumeOp(op))
    }

    fn input(&mut self, name: &str) -> GeoReg {
        eval_geo_socket_in(
            self.source,
            name,
            usize::MAX,
            self.scope,
            self.ctx,
            self.depth + 1,
        )
    }

    fn linked(&self, name: &str) -> bool {
        sockets::input(self.source, name)
            .is_some_and(|s| has_incoming_link(self.scope.tree, &self.source.name, &s.identifier))
    }

    /// A Volume (geometry) input, empty when unconnected.
    fn volume(&mut self, name: &str) -> GeoReg {
        if self.linked(name) {
            self.input(name)
        } else {
            self.push(VolumeOpInstr::EmptyVolume)
        }
    }

    /// A Grid input, empty when unconnected.
    fn grid(&mut self, name: &str) -> GeoReg {
        if self.linked(name) {
            self.input(name)
        } else {
            self.push(VolumeOpInstr::EmptyGrid)
        }
    }

    /// A Grid input converted to the node's `data_type`, as Blender converts on the link.
    fn typed_grid(&mut self, name: &str) -> Option<(GeoReg, GridValueType)> {
        let Some(value_type) = grid_type(self.source) else {
            return self.unsupported("grid data type");
        };
        let grid = self.grid(name);
        Some((
            self.push(VolumeOpInstr::ConvertGrid { grid, value_type }),
            value_type,
        ))
    }

    fn query(&mut self, op: GridQueryInstr) -> GeoReg {
        self.ctx.prog.push(GeoInstr::GridQuery(op))
    }

    fn unsupported<T>(&mut self, what: &str) -> Option<T> {
        unsupported_operation(what, self.source, self.scope, self.ctx)
    }

    fn name_input(&mut self) -> Option<String> {
        match strings::input(self.scope.tree, self.source, "Name") {
            Ok(name) => Some(name),
            Err(message) => self.unsupported(&message),
        }
    }

    /// Item chosen on an unconnected Menu input or enum property, as an upper snake case
    /// identifier or display name.
    fn menu(&mut self, socket: &str, property: &str, default: &str) -> Option<String> {
        if self.linked(socket) {
            return self.unsupported(&format!("linked {socket}"));
        }
        Some(
            sockets::input(self.source, socket)
                .and_then(|s| s.default_value.as_ref())
                .and_then(SocketValue::as_str)
                .unwrap_or_else(|| node_prop_str(self.source, property, default))
                .trim()
                .to_ascii_uppercase()
                .replace([' ', '-'], "_"),
        )
    }
}

/// Grid type selected by a node's `data_type`.
fn grid_type(node: &GraphNodeIr) -> Option<GridValueType> {
    match node_prop_str(node, "data_type", "FLOAT") {
        "FLOAT" => Some(GridValueType::Float),
        "INT" => Some(GridValueType::Int),
        "BOOLEAN" => Some(GridValueType::Bool),
        "VECTOR" | "FLOAT_VECTOR" => Some(GridValueType::Vec3),
        _ => None,
    }
}

fn volume_cube(n: &mut Node<'_, '_, '_, '_, '_>) -> GeoReg {
    let op = VolumeOpInstr::VolumeCube {
        density: n.input("Density"),
        background: n.input("Background"),
        resolution: [
            n.input("Resolution X"),
            n.input("Resolution Y"),
            n.input("Resolution Z"),
        ],
        min: n.input("Min"),
        max: n.input("Max"),
    };
    n.push(op)
}

fn resolution_mode_and_setting(
    n: &mut Node<'_, '_, '_, '_, '_>,
    default_mode: &str,
) -> Option<(VolumeMeshMode, GeoReg)> {
    let mode = match n
        .menu("Resolution Mode", "resolution_mode", default_mode)?
        .as_str()
    {
        "GRID" => VolumeMeshMode::Grid,
        "VOXEL_AMOUNT" | "AMOUNT" => VolumeMeshMode::Amount,
        "VOXEL_SIZE" | "SIZE" => VolumeMeshMode::Size,
        other => return n.unsupported(other),
    };
    let setting = match mode {
        VolumeMeshMode::Grid => n.ctx.prog.push(GeoInstr::ConstFloat(0.0)),
        VolumeMeshMode::Amount => n.input("Voxel Amount"),
        VolumeMeshMode::Size => n.input("Voxel Size"),
    };
    Some((mode, setting))
}

fn volume_to_mesh(n: &mut Node<'_, '_, '_, '_, '_>) -> Option<GeoReg> {
    let (mode, setting) = resolution_mode_and_setting(n, "GRID")?;
    let op = VolumeOpInstr::VolumeToMesh {
        volume: n.volume("Volume"),
        mode,
        setting,
        threshold: n.input("Threshold"),
        adaptivity: n.input("Adaptivity"),
    };
    Some(n.push(op))
}

fn points_to_volume(n: &mut Node<'_, '_, '_, '_, '_>) -> Option<GeoReg> {
    let (mode, setting) = resolution_mode_and_setting(n, "VOXEL_AMOUNT")?;
    if mode == VolumeMeshMode::Grid {
        return n.unsupported("GRID");
    }
    let op = VolumeOpInstr::PointsToVolume {
        points: n.input("Points"),
        density: n.input("Density"),
        mode,
        setting,
        radius: n.input("Radius"),
    };
    Some(n.push(op))
}

fn mesh_to_volume(n: &mut Node<'_, '_, '_, '_, '_>) -> Option<GeoReg> {
    let (mode, setting) = resolution_mode_and_setting(n, "VOXEL_AMOUNT")?;
    if mode == VolumeMeshMode::Grid {
        return n.unsupported("GRID");
    }
    let op = VolumeOpInstr::MeshToVolume {
        mesh: n.input("Mesh"),
        density: n.input("Density"),
        mode,
        setting,
        interior_band_width: n.input("Interior Band Width"),
    };
    Some(n.push(op))
}

fn cube_grid_topology(n: &mut Node<'_, '_, '_, '_, '_>) -> GeoReg {
    let op = VolumeOpInstr::CubeGridTopology {
        bounds_min: n.input("Bounds Min"),
        bounds_max: n.input("Bounds Max"),
        resolution: [
            n.input("Resolution X"),
            n.input("Resolution Y"),
            n.input("Resolution Z"),
        ],
        min_coord: [n.input("Min X"), n.input("Min Y"), n.input("Min Z")],
    };
    n.push(op)
}

fn input_voxel_index(n: &mut Node<'_, '_, '_, '_, '_>, out_name: &str) -> GeoReg {
    let (name, ty) = match out_name {
        "Y" => (VOXEL_Y_ATTR, AttrStorageType::Int),
        "Z" => (VOXEL_Z_ATTR, AttrStorageType::Int),
        "Is Tile" => (VOXEL_IS_TILE_ATTR, AttrStorageType::Bool),
        "Extent X" => (VOXEL_EXTENT_X_ATTR, AttrStorageType::Int),
        "Extent Y" => (VOXEL_EXTENT_Y_ATTR, AttrStorageType::Int),
        "Extent Z" => (VOXEL_EXTENT_Z_ATTR, AttrStorageType::Int),
        _ => (VOXEL_X_ATTR, AttrStorageType::Int),
    };
    n.ctx.prog.push(GeoInstr::FieldNamedAttribute {
        name: name.to_string(),
        domain: Some(AttrDomainIr::Point),
        ty,
    })
}

fn grid_type_from_socket_idname(bl_idname: &str) -> Option<GridValueType> {
    match bl_idname {
        "NodeSocketFloat" => Some(GridValueType::Float),
        "NodeSocketInt" => Some(GridValueType::Int),
        "NodeSocketBool" => Some(GridValueType::Bool),
        "NodeSocketVector" | "NodeSocketColor" => Some(GridValueType::Vec3),
        _ => None,
    }
}

fn field_to_grid(n: &mut Node<'_, '_, '_, '_, '_>, out_ident: &str) -> Option<GeoReg> {
    let Some(out_sock) = n
        .source
        .outputs
        .iter()
        .find(|s| s.identifier == out_ident || s.name == out_ident)
        .cloned()
    else {
        return Some(n.push(VolumeOpInstr::EmptyGrid));
    };
    if out_sock.identifier == "__extend__" {
        return Some(n.push(VolumeOpInstr::EmptyGrid));
    }
    let Some(value_type) = grid_type_from_socket_idname(&out_sock.bl_idname) else {
        return n.unsupported("field to grid socket type");
    };
    let in_sock = out_sock
        .identifier
        .strip_prefix("Grid_")
        .and_then(|suffix| {
            let expected = format!("Field_{suffix}");
            n.source
                .inputs
                .iter()
                .find(|s| s.identifier == expected)
                .cloned()
        })
        .or_else(|| {
            n.source
                .inputs
                .iter()
                .find(|s| {
                    s.identifier != "Topology"
                        && s.identifier != "__extend__"
                        && (s.identifier == out_sock.identifier || s.name == out_sock.name)
                })
                .cloned()
        });
    let topology = n.grid("Topology");
    let field = match in_sock {
        Some(sock) => eval_geo_socket(n.source, &sock, n.scope, n.ctx, n.depth + 1),
        None => n.ctx.prog.push(GeoInstr::ConstFloat(0.0)),
    };
    let op = VolumeOpInstr::FieldToGrid {
        topology,
        field,
        value_type,
    };
    Some(n.push(op))
}

fn grid_to_points(n: &mut Node<'_, '_, '_, '_, '_>, out_name: &str) -> Option<GeoReg> {
    let Some(value_type) = grid_type(n.source) else {
        return n.unsupported("grid data type");
    };
    let reg = if let Some(&existing) = n.scope.node_primary_geo.get(&n.source.name) {
        existing
    } else {
        let grid = n.grid("Grid");
        let r = n.push(VolumeOpInstr::GridToPoints {
            grid,
            value_type,
            attr_value: None,
            attr_x: None,
            attr_y: None,
            attr_z: None,
            attr_is_tile: None,
            attr_extent: None,
        });
        n.scope.node_primary_geo.insert(n.source.name.clone(), r);
        r
    };
    if out_name == "Points" {
        return Some(reg);
    }
    let attr_ty = match out_name {
        "Value" => match value_type {
            GridValueType::Float => AttrStorageType::Float,
            GridValueType::Int => AttrStorageType::Int,
            GridValueType::Bool => AttrStorageType::Bool,
            GridValueType::Vec3 => AttrStorageType::Vec3,
        },
        "Is Tile" => AttrStorageType::Bool,
        _ => AttrStorageType::Int,
    };
    let tag = match out_name {
        "Value" => "val",
        "X" => "x",
        "Y" => "y",
        "Z" => "z",
        "Is Tile" => "tile",
        "Extent" => "ext",
        other => return n.unsupported(other),
    };
    let name = format!("\0g2p_{tag}_{}", reg.0);
    if let Some(GeoInstr::VolumeOp(VolumeOpInstr::GridToPoints {
        attr_value,
        attr_x,
        attr_y,
        attr_z,
        attr_is_tile,
        attr_extent,
        ..
    })) = n.ctx.prog.instructions.get_mut(reg.0 as usize)
    {
        let slot = match out_name {
            "Value" => attr_value,
            "X" => attr_x,
            "Y" => attr_y,
            "Z" => attr_z,
            "Is Tile" => attr_is_tile,
            _ => attr_extent,
        };
        *slot = Some(name.clone());
    }
    Some(n.ctx.prog.push(GeoInstr::FieldNamedAttribute {
        name,
        domain: Some(AttrDomainIr::Point),
        ty: attr_ty,
    }))
}

fn distribute_mode(n: &mut Node<'_, '_, '_, '_, '_>) -> Option<DistributeVolumeMode> {
    match n.menu("Mode", "mode", "DENSITY_RANDOM")?.as_str() {
        "DENSITY_RANDOM" | "RANDOM" => Some(DistributeVolumeMode::Random),
        "DENSITY_GRID" | "GRID" => Some(DistributeVolumeMode::Grid),
        other => n.unsupported(other),
    }
}

fn distribute_in_volume(n: &mut Node<'_, '_, '_, '_, '_>) -> Option<GeoReg> {
    let mode = distribute_mode(n)?;
    let op = VolumeOpInstr::DistributePointsInVolume {
        volume: n.volume("Volume"),
        mode,
        density: n.input("Density"),
        seed: n.input("Seed"),
        spacing: n.input("Spacing"),
        threshold: n.input("Threshold"),
    };
    Some(n.push(op))
}

fn distribute_in_grid(n: &mut Node<'_, '_, '_, '_, '_>) -> Option<GeoReg> {
    let mode = distribute_mode(n)?;
    let op = VolumeOpInstr::DistributePointsInGrid {
        grid: n.grid("Grid"),
        mode,
        density: n.input("Density"),
        seed: n.input("Seed"),
        spacing: n.input("Spacing"),
        threshold: n.input("Threshold"),
    };
    Some(n.push(op))
}

fn get_named_grid(n: &mut Node<'_, '_, '_, '_, '_>, out_name: &str) -> Option<GeoReg> {
    let volume = n.volume("Volume");
    let name = n.name_input()?;
    let op = if out_name == "Grid" {
        let Some(value_type) = grid_type(n.source) else {
            return n.unsupported("grid data type");
        };
        VolumeOpInstr::NamedGrid {
            volume,
            name,
            value_type,
        }
    } else {
        VolumeOpInstr::RemoveNamedGrid {
            volume,
            name,
            remove: n.input("Remove"),
        }
    };
    Some(n.push(op))
}

fn set_grid_background(n: &mut Node<'_, '_, '_, '_, '_>) -> Option<GeoReg> {
    let (grid, value_type) = n.typed_grid("Grid")?;
    let op = VolumeOpInstr::SetGridBackground {
        grid,
        value_type,
        background: n.input("Background"),
        update_inactive: n.input("Update Inactive"),
    };
    Some(n.push(op))
}

fn set_grid_transform(n: &mut Node<'_, '_, '_, '_, '_>, out_name: &str) -> Option<GeoReg> {
    let (grid, _) = n.typed_grid("Grid")?;
    let transform = n.input("Transform");
    Some(if out_name == "Is Valid" {
        n.query(GridQueryInstr::TransformValid { grid, transform })
    } else {
        n.push(VolumeOpInstr::SetGridTransform { grid, transform })
    })
}

fn grid_info(n: &mut Node<'_, '_, '_, '_, '_>, out_name: &str) -> Option<GeoReg> {
    let (grid, value_type) = n.typed_grid("Grid")?;
    Some(if out_name == "Transform" {
        n.query(GridQueryInstr::Transform { grid })
    } else {
        n.query(GridQueryInstr::Background { grid, value_type })
    })
}

fn sample_grid(n: &mut Node<'_, '_, '_, '_, '_>) -> Option<GeoReg> {
    let interpolation = match n
        .menu("Interpolation", "interpolation_mode", "TRILINEAR")?
        .as_str()
    {
        "NEAREST" | "NEAREST_NEIGHBOR" => GridInterpolation::Nearest,
        "TRILINEAR" => GridInterpolation::TriLinear,
        "TRIQUADRATIC" => GridInterpolation::TriQuadratic,
        other => return n.unsupported(other),
    };
    let (grid, value_type) = n.typed_grid("Grid")?;
    let position = n.linked("Position").then(|| n.input("Position"));
    Some(n.query(GridQueryInstr::Sample {
        grid,
        value_type,
        position,
        interpolation,
    }))
}

fn sample_grid_index(n: &mut Node<'_, '_, '_, '_, '_>) -> Option<GeoReg> {
    let (grid, value_type) = n.typed_grid("Grid")?;
    let index = [n.input("X"), n.input("Y"), n.input("Z")];
    Some(n.query(GridQueryInstr::SampleIndex {
        grid,
        value_type,
        index,
    }))
}

fn dilate_erode(n: &mut Node<'_, '_, '_, '_, '_>) -> Option<GeoReg> {
    let connectivity = match n.menu("Connectivity", "connectivity", "FACE")?.as_str() {
        "FACE" => Connectivity::Face,
        "FACE_EDGE" | "EDGE" => Connectivity::FaceEdge,
        "FACE_EDGE_VERTEX" | "VERTEX" => Connectivity::FaceEdgeVertex,
        other => return n.unsupported(other),
    };
    let policy = match n.menu("Tiles", "tiles", "PRESERVE")?.as_str() {
        "IGNORE" => TilePolicy::Ignore,
        "EXPAND" => TilePolicy::Expand,
        "PRESERVE" => TilePolicy::Preserve,
        other => return n.unsupported(other),
    };
    let (grid, _) = n.typed_grid("Grid")?;
    let op = VolumeOpInstr::DilateErode {
        grid,
        connectivity,
        policy,
        steps: n.input("Steps"),
    };
    Some(n.push(op))
}

fn derivative(n: &mut Node<'_, '_, '_, '_, '_>, op: GridDerivative) -> GeoReg {
    let value_type = match op {
        GridDerivative::Gradient | GridDerivative::Laplacian => GridValueType::Float,
        GridDerivative::Divergence | GridDerivative::Curl => GridValueType::Vec3,
    };
    let grid = n.grid("Grid");
    let grid = n.push(VolumeOpInstr::ConvertGrid { grid, value_type });
    n.push(VolumeOpInstr::Derivative { grid, op })
}

fn grid_filter(n: &mut Node<'_, '_, '_, '_, '_>, filter: GridFilter) -> Option<GeoReg> {
    let (grid, _) = n.typed_grid("Grid")?;
    let op = VolumeOpInstr::Filter {
        grid,
        filter,
        width: n.input("Width"),
        iterations: n.input("Iterations"),
    };
    Some(n.push(op))
}

fn sdf_filter(n: &mut Node<'_, '_, '_, '_, '_>, filter: SdfFilter) -> GeoReg {
    let grid = n.grid("Grid");
    let grid = n.push(VolumeOpInstr::ConvertGrid {
        grid,
        value_type: GridValueType::Float,
    });
    let amount = match filter {
        SdfFilter::Offset => n.input("Distance"),
        SdfFilter::Mean | SdfFilter::Median => n.input("Width"),
        _ => n.ctx.prog.push(GeoInstr::ConstInt(0)),
    };
    let iterations = if filter == SdfFilter::Offset {
        n.ctx.prog.push(GeoInstr::ConstInt(0))
    } else {
        n.input("Iterations")
    };
    n.push(VolumeOpInstr::SdfFilter {
        grid,
        filter,
        amount,
        iterations,
    })
}

/// Float grids linked into `socket`, in `multi_input_sort_id` order.
fn grid_links(n: &mut Node<'_, '_, '_, '_, '_>, socket: &str) -> Vec<GeoReg> {
    let Some(identifier) = sockets::input(n.source, socket).map(|s| s.identifier.clone()) else {
        return Vec::new();
    };
    let mut links: Vec<_> = n
        .scope
        .tree
        .links
        .iter()
        .filter(|l| l.to_node == n.source.name && l.to_socket == identifier)
        .cloned()
        .collect();
    links.sort_by_key(|l| l.multi_input_sort_id);
    links
        .iter()
        .map(|link| {
            let grid = eval_geo_node_out(
                &link.from_node,
                &link.from_socket,
                n.scope,
                n.ctx,
                n.depth + 1,
            );
            n.push(VolumeOpInstr::ConvertGrid {
                grid,
                value_type: GridValueType::Float,
            })
        })
        .collect()
}

fn advect(n: &mut Node<'_, '_, '_, '_, '_>) -> Option<GeoReg> {
    let scheme = match n
        .menu("Integration Scheme", "integration_scheme", "RK3")?
        .as_str()
    {
        "SEMI" | "SEMI_LAGRANGIAN" => AdvectScheme::SemiLagrangian,
        "MID" | "MIDPOINT" => AdvectScheme::Midpoint,
        "RK3" | "RUNGE_KUTTA_3" => AdvectScheme::RungeKutta3,
        "RK4" | "RUNGE_KUTTA_4" => AdvectScheme::RungeKutta4,
        "MAC" | "MACCORMACK" => AdvectScheme::MacCormack,
        "BFECC" => AdvectScheme::Bfecc,
        other => return n.unsupported(other),
    };
    let limiter = match n.menu("Limiter", "limiter", "CLAMP")?.as_str() {
        "NONE" => AdvectLimiter::None,
        "CLAMP" => AdvectLimiter::Clamp,
        "REVERT" => AdvectLimiter::Revert,
        other => return n.unsupported(other),
    };
    let (grid, value_type) = n.typed_grid("Grid")?;
    if value_type == GridValueType::Bool {
        return n.unsupported("boolean grid advection");
    }
    let velocity = n.grid("Velocity");
    let velocity = n.push(VolumeOpInstr::ConvertGrid {
        grid: velocity,
        value_type: GridValueType::Vec3,
    });
    let time_step = n.input("Time Step");
    Some(n.push(VolumeOpInstr::Advect {
        grid,
        velocity,
        time_step,
        scheme,
        limiter,
    }))
}

fn sdf_boolean(n: &mut Node<'_, '_, '_, '_, '_>) -> Option<GeoReg> {
    let operation = match node_prop_str(n.source, "operation", "DIFFERENCE") {
        "INTERSECT" => CsgOperation::Intersect,
        "UNION" => CsgOperation::Union,
        "DIFFERENCE" => CsgOperation::Difference,
        other => return n.unsupported(other),
    };
    let mut grids = Vec::new();
    if operation == CsgOperation::Difference && n.linked("Grid 1") {
        grids.extend(grid_links(n, "Grid 1"));
    }
    grids.extend(grid_links(n, "Grid 2"));
    Some(n.push(VolumeOpInstr::SdfBoolean { grids, operation }))
}

fn prune_grid(n: &mut Node<'_, '_, '_, '_, '_>) -> Option<GeoReg> {
    let mode = match n.menu("Mode", "mode", "THRESHOLD")?.as_str() {
        "INACTIVE" => PruneMode::Inactive,
        "THRESHOLD" => PruneMode::Threshold,
        "SDF" => PruneMode::Sdf,
        other => return n.unsupported(other),
    };
    let (grid, value_type) = n.typed_grid("Grid")?;
    let threshold = if value_type == GridValueType::Bool {
        n.ctx.prog.push(GeoInstr::ConstFloat(0.0))
    } else {
        n.input("Threshold")
    };
    let op = VolumeOpInstr::PruneGrid {
        grid,
        value_type,
        mode,
        threshold,
    };
    Some(n.push(op))
}

fn clip_grid(n: &mut Node<'_, '_, '_, '_, '_>) -> Option<GeoReg> {
    let (grid, _) = n.typed_grid("Grid")?;
    let op = VolumeOpInstr::ClipGrid {
        grid,
        min: [n.input("Min X"), n.input("Min Y"), n.input("Min Z")],
        max: [n.input("Max X"), n.input("Max Y"), n.input("Max Z")],
    };
    Some(n.push(op))
}

/// Lowers a volume or grid node, or returns `None` for other nodes.
pub(in crate::geo_lower) fn lower(
    node: &GraphNodeIr,
    out_name: &str,
    scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
    depth: usize,
) -> Option<GeoReg> {
    let n = &mut Node {
        source: node,
        scope,
        ctx,
        depth,
    };
    match node.bl_idname.as_str() {
        "GeometryNodeVolumeCube" => Some(volume_cube(n)),
        "GeometryNodeVolumeToMesh" => volume_to_mesh(n),
        "GeometryNodeGridToMesh" => {
            let op = VolumeOpInstr::GridToMesh {
                grid: n.grid("Grid"),
                threshold: n.input("Threshold"),
                adaptivity: n.input("Adaptivity"),
            };
            Some(n.push(op))
        }
        "GeometryNodeStoreNamedGrid" => {
            let volume = n.volume("Volume");
            let name = n.name_input()?;
            let grid = n.grid("Grid");
            Some(n.push(VolumeOpInstr::StoreNamedGrid { volume, name, grid }))
        }
        "GeometryNodeGetNamedGrid" => get_named_grid(n, out_name),
        "GeometryNodePointsToSDFGrid" => {
            let op = VolumeOpInstr::PointsToSdfGrid {
                points: n.input("Points"),
                radius: n.input("Radius"),
                voxel_size: n.input("Voxel Size"),
            };
            Some(n.push(op))
        }
        "GeometryNodeMeshToSDFGrid" => {
            let op = VolumeOpInstr::MeshToSdfGrid {
                mesh: n.input("Mesh"),
                voxel_size: n.input("Voxel Size"),
                band_width: n.input("Band Width"),
            };
            Some(n.push(op))
        }
        "GeometryNodeMeshToDensityGrid" => {
            let op = VolumeOpInstr::MeshToDensityGrid {
                mesh: n.input("Mesh"),
                density: n.input("Density"),
                voxel_size: n.input("Voxel Size"),
                gradient_width: n.input("Gradient Width"),
            };
            Some(n.push(op))
        }
        "GeometryNodePointsToVolume" => points_to_volume(n),
        "GeometryNodeMeshToVolume" => mesh_to_volume(n),
        "GeometryNodeCubeGridTopology" => Some(cube_grid_topology(n)),
        "GeometryNodeInputVoxelIndex" => Some(input_voxel_index(n, out_name)),
        "GeometryNodeFieldToGrid" => field_to_grid(n, out_name),
        "GeometryNodeGridToPoints" => grid_to_points(n, out_name),
        "GeometryNodeDistributePointsInVolume" => distribute_in_volume(n),
        "GeometryNodeDistributePointsInGrid" => distribute_in_grid(n),
        "GeometryNodeSetGridBackground" => set_grid_background(n),
        "GeometryNodeSetGridTransform" => set_grid_transform(n, out_name),
        "GeometryNodeGridInfo" => grid_info(n, out_name),
        "GeometryNodeGridPrune" => prune_grid(n),
        "GeometryNodeGridClip" => clip_grid(n),
        "GeometryNodeGridDilateAndErode" => dilate_erode(n),
        "GeometryNodeGridMean" => grid_filter(n, GridFilter::Mean),
        "GeometryNodeSDFGridBoolean" => sdf_boolean(n),
        "GeometryNodeGridAdvect" => advect(n),
        "GeometryNodeSDFGridOffset" => Some(sdf_filter(n, SdfFilter::Offset)),
        "GeometryNodeSDFGridMean" => Some(sdf_filter(n, SdfFilter::Mean)),
        "GeometryNodeSDFGridMedian" => Some(sdf_filter(n, SdfFilter::Median)),
        "GeometryNodeSDFGridLaplacian" => Some(sdf_filter(n, SdfFilter::Laplacian)),
        "GeometryNodeSDFGridMeanCurvature" => Some(sdf_filter(n, SdfFilter::MeanCurvature)),
        "GeometryNodeSDFGridFillet" => Some(sdf_filter(n, SdfFilter::Fillet)),
        "GeometryNodeGridMedian" => grid_filter(n, GridFilter::Median),
        "GeometryNodeGridGradient" => Some(derivative(n, GridDerivative::Gradient)),
        "GeometryNodeGridDivergence" => Some(derivative(n, GridDerivative::Divergence)),
        "GeometryNodeGridCurl" => Some(derivative(n, GridDerivative::Curl)),
        "GeometryNodeGridLaplacian" => Some(derivative(n, GridDerivative::Laplacian)),
        "GeometryNodeGridVoxelize" => {
            let (grid, _) = n.typed_grid("Grid")?;
            Some(n.push(VolumeOpInstr::Voxelize { grid }))
        }
        "GeometryNodeSampleGrid" => sample_grid(n),
        "GeometryNodeSampleGridIndex" => sample_grid_index(n),
        _ => None,
    }
}
