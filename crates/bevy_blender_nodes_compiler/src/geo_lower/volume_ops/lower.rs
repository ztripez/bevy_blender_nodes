//! Node to instruction lowering.

use super::{VolumeFieldInstr, VolumeMeshMode, VolumeOpInstr, fields};
use crate::geo_lower::{
    AttrStorageType, GeoInstr, GeoLowerCtx, GeoReg, GraphNodeIr, SocketValue, TreeScope,
    eval_geo_node_out, eval_geo_socket, eval_geo_socket_in, has_incoming_link, node_prop_str,
    strings, unsupported_operation,
};
use crate::sockets;
use bevy_blender_nodes_core::grid::{
    Connectivity, DistributeVolumeMode, GridValueType, TilePolicy, VOXEL_EXTENT_X_ATTR,
    VOXEL_EXTENT_Y_ATTR, VOXEL_EXTENT_Z_ATTR, VOXEL_IS_TILE_ATTR, VOXEL_X_ATTR, VOXEL_Y_ATTR,
    VOXEL_Z_ATTR,
};
use bevy_blender_nodes_ir::AttrDomainIr;

/// Everything one node needs while lowering.
pub(super) struct Node<'n, 's, 'c, 't, 'p> {
    source: &'n GraphNodeIr,
    scope: &'s mut TreeScope<'t>,
    ctx: &'c mut GeoLowerCtx<'p>,
    depth: usize,
}

impl Node<'_, '_, '_, '_, '_> {
    pub(super) const fn source(&self) -> &GraphNodeIr {
        self.source
    }

    pub(super) fn push(&mut self, op: VolumeOpInstr) -> GeoReg {
        self.ctx.prog.push(GeoInstr::VolumeOp(op))
    }

    fn push_field(&mut self, op: VolumeFieldInstr) -> GeoReg {
        self.ctx.prog.push(GeoInstr::VolumeField(op))
    }

    pub(super) fn input(&mut self, name: &str) -> GeoReg {
        eval_geo_socket_in(
            self.source,
            name,
            usize::MAX,
            self.scope,
            self.ctx,
            self.depth + 1,
        )
    }

    pub(super) fn linked(&self, name: &str) -> bool {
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
    pub(super) fn grid(&mut self, name: &str) -> GeoReg {
        if self.linked(name) {
            self.input(name)
        } else {
            self.push(VolumeOpInstr::EmptyGrid)
        }
    }

    pub(super) fn multi_grids(&mut self, name: &str) -> Vec<GeoReg> {
        let Some(sock) = sockets::input(self.source, name) else {
            return Vec::new();
        };
        let mut links: Vec<_> = self
            .scope
            .tree
            .links
            .iter()
            .filter(|l| l.to_node == self.source.name && l.to_socket == sock.identifier)
            .cloned()
            .collect();
        links.sort_by_key(|l| l.multi_input_sort_id);
        links
            .into_iter()
            .map(|link| {
                eval_geo_node_out(
                    &link.from_node,
                    &link.from_socket,
                    self.scope,
                    self.ctx,
                    self.depth + 1,
                )
            })
            .collect()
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

    /// Identifier chosen on an unconnected Menu input or enum property.
    pub(super) fn menu(&mut self, socket: &str, property: &str, default: &str) -> Option<String> {
        if self.linked(socket) {
            return self.unsupported(&format!("linked {socket}"));
        }
        Some(
            sockets::input(self.source, socket)
                .and_then(|s| s.default_value.as_ref())
                .and_then(SocketValue::as_str)
                .unwrap_or_else(|| node_prop_str(self.source, property, default))
                .to_ascii_uppercase(),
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

fn grid_info(n: &mut Node<'_, '_, '_, '_, '_>, out_name: &str) -> Option<GeoReg> {
    let Some(value_type) = grid_type(n.source) else {
        return n.unsupported("grid data type");
    };
    let grid = n.grid("Grid");
    match out_name {
        "Transform" => Some(n.push_field(VolumeFieldInstr::GridTransform { grid })),
        "Background Value" => {
            Some(n.push_field(VolumeFieldInstr::GridBackground { grid, value_type }))
        }
        other => n.unsupported(other),
    }
}

fn set_grid_transform(n: &mut Node<'_, '_, '_, '_, '_>, out_name: &str) -> Option<GeoReg> {
    let grid = n.grid("Grid");
    let transform = n.input("Transform");
    match out_name {
        "Grid" => Some(n.push(VolumeOpInstr::SetGridTransform { grid, transform })),
        "Is Valid" => Some(n.push_field(VolumeFieldInstr::TransformIsValid { grid, transform })),
        other => n.unsupported(other),
    }
}

fn set_grid_background(n: &mut Node<'_, '_, '_, '_, '_>) -> Option<GeoReg> {
    let value_type = grid_type(n.source)?;
    let op = VolumeOpInstr::SetGridBackground {
        grid: n.grid("Grid"),
        background: n.input("Background"),
        update_inactive: n.input("Update Inactive"),
        value_type,
    };
    Some(n.push(op))
}

fn grid_clip(n: &mut Node<'_, '_, '_, '_, '_>) -> GeoReg {
    let op = VolumeOpInstr::GridClip {
        grid: n.grid("Grid"),
        min: [n.input("Min X"), n.input("Min Y"), n.input("Min Z")],
        max: [n.input("Max X"), n.input("Max Y"), n.input("Max Z")],
    };
    n.push(op)
}

fn grid_dilate_erode(n: &mut Node<'_, '_, '_, '_, '_>) -> Option<GeoReg> {
    let connectivity = match n.menu("Connectivity", "connectivity", "FACE")?.as_str() {
        "FACE" => Connectivity::Face,
        "FACE_EDGE" | "EDGE" => Connectivity::FaceEdge,
        "FACE_EDGE_VERTEX" | "VERTEX" => Connectivity::FaceEdgeVertex,
        other => return n.unsupported(other),
    };
    let tiles = match n.menu("Tiles", "tiles", "PRESERVE")?.as_str() {
        "IGNORE" => TilePolicy::Ignore,
        "EXPAND" => TilePolicy::Expand,
        "PRESERVE" => TilePolicy::Preserve,
        other => return n.unsupported(other),
    };
    let op = VolumeOpInstr::GridDilateErode {
        grid: n.grid("Grid"),
        steps: n.input("Steps"),
        connectivity,
        tiles,
    };
    Some(n.push(op))
}

fn grid_prune(n: &mut Node<'_, '_, '_, '_, '_>) -> Option<GeoReg> {
    let Some(value_type) = grid_type(n.source) else {
        return n.unsupported("grid data type");
    };
    let Some(mode) = fields::prune_mode(&n.menu("Mode", "mode", "THRESHOLD")?) else {
        return n.unsupported("Mode");
    };
    let threshold = if sockets::input(n.source, "Threshold").is_some() {
        n.input("Threshold")
    } else {
        n.ctx.prog.push(GeoInstr::ConstBool(false))
    };
    let op = VolumeOpInstr::GridPrune {
        grid: n.grid("Grid"),
        mode,
        threshold,
        value_type,
    };
    Some(n.push(op))
}

fn sample_grid(n: &mut Node<'_, '_, '_, '_, '_>) -> Option<GeoReg> {
    let Some(value_type) = grid_type(n.source) else {
        return n.unsupported("grid data type");
    };
    let Some(interpolation) =
        fields::interpolation(&n.menu("Interpolation", "interpolation", "TRILINEAR")?)
    else {
        return n.unsupported("Interpolation");
    };
    let position = if n.linked("Position") {
        n.input("Position")
    } else {
        n.ctx.prog.push(GeoInstr::FieldPosition)
    };
    let op = VolumeFieldInstr::SampleGrid {
        grid: n.grid("Grid"),
        position,
        value_type,
        interpolation,
    };
    Some(n.push_field(op))
}

fn sample_grid_index(n: &mut Node<'_, '_, '_, '_, '_>) -> Option<GeoReg> {
    let Some(value_type) = grid_type(n.source) else {
        return n.unsupported("grid data type");
    };
    let op = VolumeFieldInstr::SampleGridIndex {
        grid: n.grid("Grid"),
        x: n.input("X"),
        y: n.input("Y"),
        z: n.input("Z"),
        value_type,
    };
    Some(n.push_field(op))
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
        "GeometryNodeGridInfo" => grid_info(n, out_name),
        "GeometryNodeSetGridTransform" => set_grid_transform(n, out_name),
        "GeometryNodeSetGridBackground" => set_grid_background(n),
        "GeometryNodeGridClip" => Some(grid_clip(n)),
        "GeometryNodeGridDilateAndErode" => grid_dilate_erode(n),
        "GeometryNodeGridVoxelize" => {
            let grid = n.grid("Grid");
            Some(n.push(VolumeOpInstr::GridVoxelize { grid }))
        }
        "GeometryNodeGridPrune" => grid_prune(n),
        "GeometryNodeSampleGrid" => sample_grid(n),
        "GeometryNodeSampleGridIndex" => sample_grid_index(n),
        _ => super::filters::lower(n),
    }
}
