//! Node to instruction lowering.

use super::{VolumeMeshMode, VolumeOpInstr};
use crate::geo_lower::{
    GeoInstr, GeoLowerCtx, GeoReg, GraphNodeIr, SocketValue, TreeScope, eval_geo_socket_in,
    has_incoming_link, node_prop_str, strings, unsupported_operation,
};
use crate::sockets;
use bevy_blender_nodes_core::grid::GridValueType;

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
    fn menu(&mut self, socket: &str, property: &str, default: &str) -> Option<String> {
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
        _ => None,
    }
}
