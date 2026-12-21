//! Instance and geometry component nodes, with the pass-through geometry nodes.
//! Lowering, interpretation and Rust emission stay together here.

use super::{
    AttrDomainIr, AttrStorageType, CompilerDiagnostic, DiagnosticSeverity, GeoInstr, GeoLowerCtx,
    GeoReg, GraphNodeIr, TreeScope, eval_geo_socket, eval_geo_socket_in, eval_geo_socket_optional,
    has_incoming_link, node_prop_str, parse_domain, sockets,
};
use crate::codegen::rust_ssa::{RustValKind, call_field_as, call_scalar_as, domain_tokens};
use crate::interpreter::{
    EvalContext, FieldVal, InterpState, eval_field, eval_geo_reg, prewarm_geo_deps,
};
use bevy_blender_nodes_core::{GeoData, GeometryComponent};
use bevy_blender_nodes_ir::PrototypePivotIr;
use bevy_math::{Mat4, Vec3};
use serde::{Deserialize, Serialize};

/// Instance and geometry component operations.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum InstanceNodeInstr {
    /// `Component` of `GeometryNodeGetGeometryComponent`.
    TakeComponent {
        /// Input geometry.
        geo: GeoReg,
        /// Requested component.
        component: GeometryComponent,
    },
    /// `Geometry` of `GeometryNodeGetGeometryComponent`.
    RemoveComponent {
        /// Input geometry.
        geo: GeoReg,
        /// Requested component.
        component: GeometryComponent,
        /// Whether to remove it.
        remove: GeoReg,
    },
    /// `Exists` of `GeometryNodeGetGeometryComponent`.
    ComponentExists {
        /// Input geometry.
        geo: GeoReg,
        /// Requested component.
        component: GeometryComponent,
    },
    /// `GeometryNodeSetInstanceTransform`.
    SetTransform {
        /// Instances.
        geo: GeoReg,
        /// Instance selection.
        selection: Option<GeoReg>,
        /// New transform matrix.
        transform: GeoReg,
    },
    /// `GeometryNodeSplitToInstances`.
    Split {
        /// Input geometry.
        geo: GeoReg,
        /// Domain the groups are made of.
        domain: AttrDomainIr,
        /// Element selection.
        selection: Option<GeoReg>,
        /// Element group.
        group_id: Option<GeoReg>,
        /// Instance attribute recording each group.
        id_name: String,
    },
    /// `GeometryNodeInstanceTransform`.
    Transform,
    /// One output of `GeometryNodeInputInstanceBounds`.
    Bounds {
        /// Whether radii grow the bounds.
        use_radius: GeoReg,
        /// Read `Max` instead of `Min`.
        max: bool,
    },
    /// `GeometryNodeInputInstanceReference`.
    ReferenceIndex,
}

impl InstanceNodeInstr {
    const fn geometry_input(&self) -> Option<GeoReg> {
        match self {
            Self::TakeComponent { geo, .. }
            | Self::RemoveComponent { geo, .. }
            | Self::ComponentExists { geo, .. }
            | Self::SetTransform { geo, .. }
            | Self::Split { geo, .. } => Some(*geo),
            Self::Transform | Self::Bounds { .. } | Self::ReferenceIndex => None,
        }
    }

    pub(super) const fn produces_geometry(&self) -> bool {
        self.geometry_input().is_some() && !matches!(self, Self::ComponentExists { .. })
    }

    /// Geometry operands come first.
    pub(super) fn operand_regs(&self) -> Vec<GeoReg> {
        let mut regs: Vec<GeoReg> = self.geometry_input().into_iter().collect();
        match self {
            Self::RemoveComponent { remove, .. } => regs.push(*remove),
            Self::SetTransform {
                selection,
                transform,
                ..
            } => {
                regs.extend(*selection);
                regs.push(*transform);
            }
            Self::Split {
                selection,
                group_id,
                ..
            } => {
                regs.extend(*selection);
                regs.extend(*group_id);
            }
            Self::Bounds { use_radius, .. } => regs.push(*use_radius),
            _ => {}
        }
        regs
    }

    /// Value type of the instruction.
    pub(crate) fn val_kind(&self) -> RustValKind {
        match self {
            Self::ComponentExists { .. } => RustValKind::Bool,
            Self::Transform => RustValKind::Mat4,
            Self::Bounds { .. } => RustValKind::Vec3,
            Self::ReferenceIndex => RustValKind::Int,
            _ => RustValKind::Geo,
        }
    }
}

struct Lowering<'a, 'b, 'c> {
    node: &'a GraphNodeIr,
    scope: &'a mut TreeScope<'b>,
    ctx: &'a mut GeoLowerCtx<'c>,
    depth: usize,
}

impl Lowering<'_, '_, '_> {
    fn input(&mut self, name: &str) -> GeoReg {
        eval_geo_socket_in(self.node, name, 0, self.scope, self.ctx, self.depth + 1)
    }

    fn optional(&mut self, name: &str) -> Option<GeoReg> {
        eval_geo_socket_optional(self.node, name, self.scope, self.ctx, self.depth + 1)
    }

    fn push(&mut self, instr: InstanceNodeInstr) -> GeoReg {
        self.ctx.prog.push(GeoInstr::InstanceNode(instr))
    }

    fn report(&mut self, message: String) {
        self.ctx.diagnostics.push(CompilerDiagnostic {
            severity: DiagnosticSeverity::Error,
            tree: self.scope.tree.name.clone(),
            node: self.node.name.clone(),
            bl_idname: self.node.bl_idname.clone(),
            message,
        });
    }

    fn component_type(&mut self) -> GeometryComponent {
        let Some(socket) = sockets::input(self.node, "Type") else {
            return GeometryComponent::Mesh;
        };
        if has_incoming_link(self.scope.tree, &self.node.name, &socket.identifier) {
            self.report("linked `Type` input is unsupported".into());
        }
        match socket.default_value.as_ref().and_then(|v| v.as_str()) {
            None | Some("MESH" | "Mesh") => GeometryComponent::Mesh,
            Some("POINTCLOUD" | "Point Cloud") => GeometryComponent::PointCloud,
            Some("CURVE" | "Curve") => GeometryComponent::Curve,
            Some("INSTANCES" | "Instances") => GeometryComponent::Instances,
            Some("GREASEPENCIL" | "Grease Pencil") => GeometryComponent::GreasePencil,
            Some(other) => {
                self.report(format!("unsupported geometry component `{other}`"));
                GeometryComponent::Mesh
            }
        }
    }

    fn get_component(&mut self, output: &str) -> GeoReg {
        let geo = self.input("Geometry");
        let component = self.component_type();
        let instr = match output {
            "Component" => InstanceNodeInstr::TakeComponent { geo, component },
            "Exists" => InstanceNodeInstr::ComponentExists { geo, component },
            _ => InstanceNodeInstr::RemoveComponent {
                geo,
                component,
                remove: self.input("Remove"),
            },
        };
        self.push(instr)
    }

    fn set_transform(&mut self) -> GeoReg {
        let geo = self.input("Instances");
        // The unlinked transform is each instance's current one.
        let Some(transform) = self.optional("Transform") else {
            return geo;
        };
        let selection = self.optional("Selection");
        self.push(InstanceNodeInstr::SetTransform {
            geo,
            selection,
            transform,
        })
    }

    fn split(&mut self, output: &str) -> GeoReg {
        let split = if let Some(&existing) = self.scope.node_primary_geo.get(&self.node.name) {
            existing
        } else {
            let geo = self.input("Geometry");
            let domain = parse_domain(node_prop_str(self.node, "domain", "POINT"));
            let selection = self.optional("Selection");
            // The hidden socket value applies when nothing is linked.
            let group_id = sockets::input(self.node, "Group ID").map(|_| self.input("Group ID"));
            // A NUL prefix cannot collide with a Blender-authored name.
            let id_name = format!("\0split_{}", self.ctx.prog.instructions.len());
            let register = self.push(InstanceNodeInstr::Split {
                geo,
                domain,
                selection,
                group_id,
                id_name,
            });
            self.scope
                .node_primary_geo
                .insert(self.node.name.clone(), register);
            register
        };
        if output != "Group ID" {
            return split;
        }
        let GeoInstr::InstanceNode(InstanceNodeInstr::Split { id_name, .. }) =
            &self.ctx.prog.instructions[split.0 as usize]
        else {
            return split;
        };
        let name = id_name.clone();
        self.ctx.prog.push(GeoInstr::FieldNamedAttribute {
            name,
            domain: None,
            ty: AttrStorageType::Int,
        })
    }

    fn bounds(&mut self, output: &str) -> GeoReg {
        let project = self.ctx.project;
        let exported = |entry: &bevy_blender_nodes_ir::PrototypeEntryIr| match entry.pivot {
            Some(PrototypePivotIr::Object) => project.referenced_meshes.contains_key(&entry.name),
            Some(PrototypePivotIr::Collection(_)) => true,
            None => false,
        };
        if !project
            .collections
            .values()
            .all(|c| c.entries.iter().all(exported))
        {
            self.report(
                "Instance Bounds needs the source meshes of the exported collections. Re-export the Blender asset with the current exporter."
                    .into(),
            );
        }
        let use_radius = self.input("Use Radius");
        self.push(InstanceNodeInstr::Bounds {
            use_radius,
            max: output == "Max",
        })
    }

    /// Bake without a baked cache evaluates its inputs directly.
    fn bake(&mut self, output: &str) -> Option<GeoReg> {
        let socket = self.node.inputs.iter().find(|s| s.identifier == output)?;
        let linked = has_incoming_link(self.scope.tree, &self.node.name, &socket.identifier);
        let geometry = socket.bl_idname == "NodeSocketGeometry";
        if geometry && !linked {
            self.report("an unlinked Bake input needs baked data, which is not exported".into());
        } else if !geometry && linked {
            self.report(
                "linked non-geometry Bake items are unsupported: the exporter does not say whether a field is captured"
                    .into(),
            );
        }
        Some(eval_geo_socket(
            self.node,
            socket,
            self.scope,
            self.ctx,
            self.depth + 1,
        ))
    }
}

pub(super) fn lower(
    node: &GraphNodeIr,
    out_ident: &str,
    output: &str,
    scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
    depth: usize,
) -> Option<GeoReg> {
    let mut lowering = Lowering {
        node,
        scope,
        ctx,
        depth,
    };
    Some(match node.bl_idname.as_str() {
        "GeometryNodeGetGeometryComponent" => lowering.get_component(output),
        "GeometryNodeSetInstanceTransform" => lowering.set_transform(),
        "GeometryNodeSplitToInstances" => lowering.split(output),
        "GeometryNodeInstanceTransform" => lowering.push(InstanceNodeInstr::Transform),
        "GeometryNodeInputInstanceBounds" => lowering.bounds(output),
        "GeometryNodeInputInstanceReference" => lowering.push(InstanceNodeInstr::ReferenceIndex),
        // Geometry names are not observable in evaluated geometry.
        "GeometryNodeSetGeometryName" => lowering.input("Geometry"),
        // A compiled plugin is the final evaluation, not a viewport preview.
        "GeometryNodeIsViewport" => lowering.ctx.prog.push(GeoInstr::ConstBool(false)),
        "GeometryNodeBake" => return lowering.bake(out_ident),
        _ => return None,
    })
}

/// Evaluates a geometry operation. Field instructions return `None`.
pub(crate) fn eval_geo(state: &mut InterpState<'_>, instr: &InstanceNodeInstr) -> Option<GeoData> {
    if !instr.produces_geometry() {
        return None;
    }
    let input = instr.geometry_input()?;
    for dep in instr.operand_regs().into_iter().skip(1) {
        prewarm_geo_deps(state, dep);
    }
    let base = eval_geo_reg(state, input);
    let state = &*state;
    let at = |reg: GeoReg, g: &GeoData, domain: AttrDomainIr, i: usize| {
        eval_field(state, reg, EvalContext::on(g, domain, i))
    };
    Some(match instr {
        InstanceNodeInstr::TakeComponent { component, .. } => base.take_component(*component),
        InstanceNodeInstr::RemoveComponent {
            component, remove, ..
        } => {
            let base = (*base).clone();
            if at(*remove, &base, AttrDomainIr::Point, 0).as_bool() {
                base.without_component(*component)
            } else {
                base
            }
        }
        InstanceNodeInstr::SetTransform {
            selection,
            transform,
            ..
        } => {
            let domain = AttrDomainIr::Instance;
            (*base).clone().set_instance_transforms(
                &state.project.collections,
                |g, i| selection.is_none_or(|r| at(r, g, domain, i).as_bool()),
                |g, i| at(*transform, g, domain, i).as_mat4(),
            )
        }
        InstanceNodeInstr::Split {
            domain,
            selection,
            group_id,
            id_name,
            ..
        } => base.split_to_instances(
            *domain,
            |g, i| selection.is_none_or(|r| at(r, g, *domain, i).as_bool()),
            |g, i| group_id.map_or(0, |r| at(r, g, *domain, i).as_i32()),
            id_name,
        ),
        _ => return None,
    })
}

/// Evaluates a field. Geometry operations return `None`.
pub(crate) fn eval_field_val(
    state: &InterpState<'_>,
    instr: &InstanceNodeInstr,
    ectx: EvalContext<'_>,
) -> Option<FieldVal> {
    let (geo, i) = (ectx.geo, ectx.idx);
    let instances = ectx.domain == AttrDomainIr::Instance;
    Some(match *instr {
        InstanceNodeInstr::ComponentExists {
            geo: source,
            component,
        } => FieldVal::Bool(
            state
                .geo_cache
                .get(&source)
                .is_some_and(|g| g.has_component(component)),
        ),
        InstanceNodeInstr::Transform => FieldVal::Mat4(if instances {
            geo.instance_transform(i, &state.project.collections)
        } else {
            Mat4::IDENTITY
        }),
        InstanceNodeInstr::Bounds { use_radius, max } => {
            let use_radius = eval_field(state, use_radius, ectx).as_bool();
            let (lo, hi) = if instances {
                geo.instance_bounds(
                    i,
                    use_radius,
                    &state.project.collections,
                    &state.project.referenced_meshes,
                )
            } else {
                (Vec3::ZERO, Vec3::ZERO)
            };
            FieldVal::Vec3(if max { hi } else { lo })
        }
        InstanceNodeInstr::ReferenceIndex => FieldVal::Int(if instances {
            geo.instance_reference_index(i, &state.project.collections)
        } else {
            0
        }),
        _ => return None,
    })
}

const COMPONENT: &str = "bevy_blender_nodes::core::GeometryComponent";

/// Rust expression building the geometry of an operation.
pub(crate) fn emit_geo_expr(kinds: &[RustValKind], instr: &InstanceNodeInstr) -> Option<String> {
    let at = |r, kind, domain: &str| call_field_as(r, kinds, kind, "g", domain, "k");
    Some(match instr {
        InstanceNodeInstr::TakeComponent { geo, component } => format!(
            "Arc::new(reg_{}.take_component({COMPONENT}::{component:?}))",
            geo.0
        ),
        InstanceNodeInstr::RemoveComponent {
            geo,
            component,
            remove,
        } => format!(
            "if {} {{ Arc::new((*reg_{g}).clone().without_component({COMPONENT}::{component:?})) }} else {{ Arc::clone(&reg_{g}) }}",
            call_scalar_as(*remove, kinds, RustValKind::Bool),
            g = geo.0
        ),
        InstanceNodeInstr::SetTransform {
            geo,
            selection,
            transform,
        } => {
            let domain = domain_tokens(AttrDomainIr::Instance);
            format!(
                "Arc::new((*reg_{}).clone().set_instance_transforms(&ctx.collections, |g, k| {}, |g, k| {}))",
                geo.0,
                selection.map_or_else(|| "true".to_owned(), |r| at(r, RustValKind::Bool, domain)),
                at(*transform, RustValKind::Mat4, domain)
            )
        }
        InstanceNodeInstr::Split {
            geo,
            domain,
            selection,
            group_id,
            id_name,
        } => {
            let domain = domain_tokens(*domain);
            format!(
                "Arc::new(reg_{}.split_to_instances({domain}, |g, k| {}, |g, k| {}, {id_name:?}))",
                geo.0,
                selection.map_or_else(|| "true".to_owned(), |r| at(r, RustValKind::Bool, domain)),
                group_id.map_or_else(|| "0".to_owned(), |r| at(r, RustValKind::Int, domain))
            )
        }
        _ => return None,
    })
}

/// Body of a field closure over `g`, `dom` and `i`.
pub(crate) fn emit_field_body(kinds: &[RustValKind], instr: &InstanceNodeInstr) -> Option<String> {
    let instances = |value: String, other: &str| {
        format!("if dom == AttrDomainIr::Instance {{ {value} }} else {{ {other} }}")
    };
    Some(match *instr {
        InstanceNodeInstr::ComponentExists { geo, component } => {
            format!("reg_{}.has_component({COMPONENT}::{component:?})", geo.0)
        }
        InstanceNodeInstr::Transform => instances(
            "g.instance_transform(i, &ctx.collections)".into(),
            "Mat4::IDENTITY",
        ),
        InstanceNodeInstr::Bounds { use_radius, max } => instances(
            format!(
                "g.instance_bounds(i, {}, &ctx.collections, &ctx.referenced_meshes).{}",
                call_field_as(use_radius, kinds, RustValKind::Bool, "g", "dom", "i"),
                u8::from(max)
            ),
            "Vec3::ZERO",
        ),
        InstanceNodeInstr::ReferenceIndex => instances(
            "g.instance_reference_index(i, &ctx.collections)".into(),
            "0",
        ),
        _ => return None,
    })
}
