//! Compact construction of fixture graphs. Also compiled by the build script.

use bevy_blender_nodes_ir::{
    AttrDomainIr, AttributeValuesIr, GeoTreeIr, GraphNodeIr, MeshIr, NamedAttributeIr, NodeLinkIr,
    NodeSocketIr, ProjectIr, SocketValue,
};

mod caches;
mod colors;
mod conversions;
mod curves;
pub mod input_geometry;
mod instances;
mod lists;
mod materials;
mod mesh_bevel;
mod mesh_boolean;
mod mesh_scale;
mod object_info;
mod object_modifiers;
mod output_attributes;
mod params;
mod shared_operands;
mod spatial;
mod statistics;
mod strings;
mod subdivision;
mod text;
mod textures;
mod volumes;
mod zones;

/// One fixture graph; `project.asset_name` names it and must be a Rust module name.
pub struct Case {
    /// Project whose root tree is compiled and interpreted.
    pub project: ProjectIr,
}

/// Every fixture, in the order the build script generates them.
pub fn all() -> Vec<Case> {
    let mut cases = zones::all();
    cases.extend(statistics::all());
    cases.extend(strings::all());
    cases.extend(textures::all());
    cases.extend(curves::all());
    cases.extend(instances::all());
    cases.extend(volumes::all());
    cases.extend(spatial::all());
    cases.extend(mesh_boolean::all());
    cases.extend(mesh_bevel::all());
    cases.extend(mesh_scale::all());
    cases.extend(colors::all());
    cases.extend(caches::all());
    cases.extend(output_attributes::all());
    cases.extend(params::all());
    cases.extend(object_info::all());
    cases.extend(text::all());
    cases.extend(shared_operands::all());
    cases.extend(subdivision::all());
    cases.extend(object_modifiers::all());
    cases.extend(conversions::all());
    cases.extend(lists::all());
    cases.extend(materials::all());
    cases.extend(input_geometry::all());
    cases
}

/// Socket with identifier and display name `ident` and type `NodeSocket<ty>`.
fn sock(ident: &str, ty: &str) -> NodeSocketIr {
    NodeSocketIr {
        identifier: ident.to_string(),
        name: ident.to_string(),
        bl_idname: format!("NodeSocket{ty}"),
        default_value: None,
    }
}

/// Unlinked input socket holding `value`.
fn value(ident: &str, value: SocketValue) -> NodeSocketIr {
    let ty = match value {
        SocketValue::Bool(_) => "Bool",
        SocketValue::Int(_) => "Int",
        SocketValue::Vec3(_) => "Vector",
        SocketValue::Str(_) => "String",
        _ => "Float",
    };
    NodeSocketIr {
        default_value: Some(value),
        ..sock(ident, ty)
    }
}

/// Node whose `props` are `(name, enum identifier)` pairs.
fn node(
    name: &str,
    bl_idname: &str,
    props: &[(&str, &str)],
    inputs: Vec<NodeSocketIr>,
    outputs: Vec<NodeSocketIr>,
) -> GraphNodeIr {
    GraphNodeIr {
        name: name.to_string(),
        label: String::new(),
        bl_idname: bl_idname.to_string(),
        properties: props
            .iter()
            .map(|(k, v)| ((*k).to_string(), SocketValue::Str((*v).to_string())))
            .collect(),
        inputs,
        outputs,
        color_ramp: None,
        curve_map: None,
        dynamic_items: Vec::new(),
        paired_output_node: None,
    }
}

/// Reads the named attribute `name` with `data_type`, exposed as output `Attribute`.
fn read(name: &str, data_type: &str, ty: &str) -> GraphNodeIr {
    node(
        name,
        "GeometryNodeInputNamedAttribute",
        &[("data_type", data_type)],
        vec![value("Name", SocketValue::Str(name.to_string()))],
        vec![sock("Attribute", ty)],
    )
}

/// Stores `Value` as attribute `name` on `domain`; the node is also called `name`.
fn store(name: &str, domain: &str, data_type: &str, ty: &str) -> GraphNodeIr {
    node(
        name,
        "GeometryNodeStoreNamedAttribute",
        &[("data_type", data_type), ("domain", domain)],
        vec![
            sock("Geometry", "Geometry"),
            value("Name", SocketValue::Str(name.to_string())),
            sock("Value", ty),
        ],
        vec![sock("Geometry", "Geometry")],
    )
}

/// Link written as `("Node.Socket", "Node.Socket")`; links keep their listed order.
fn links(pairs: &[(&str, &str)]) -> Vec<NodeLinkIr> {
    pairs
        .iter()
        .enumerate()
        .map(|(order, (from, to))| {
            let (from_node, from_socket) = from.split_once('.').unwrap_or((from, ""));
            let (to_node, to_socket) = to.split_once('.').unwrap_or((to, ""));
            NodeLinkIr {
                from_node: from_node.to_string(),
                from_socket: from_socket.to_string(),
                from_socket_name: from_socket.to_string(),
                to_node: to_node.to_string(),
                to_socket: to_socket.to_string(),
                to_socket_name: to_socket.to_string(),
                multi_input_sort_id: u32::try_from(order).unwrap_or(u32::MAX),
            }
        })
        .collect()
}

/// Project running `nodes` between a group input `In` and group output `Out` over `mesh`.
fn case(name: &str, mesh: MeshIr, mut nodes: Vec<GraphNodeIr>, wires: &[(&str, &str)]) -> Case {
    let geometry = || sock("Geometry", "Geometry");
    nodes.insert(
        0,
        node("In", "NodeGroupInput", &[], vec![], vec![geometry()]),
    );
    nodes.push(node(
        "Out",
        "NodeGroupOutput",
        &[],
        vec![geometry()],
        vec![],
    ));
    let mut project = ProjectIr::new(name, "Tree");
    project.input_mesh = Some(mesh);
    project.geo_trees.insert(
        "Tree".to_string(),
        GeoTreeIr {
            name: "Tree".to_string(),
            interface_inputs: vec![],
            nodes,
            links: links(wires),
        },
    );
    Case { project }
}

fn attribute(name: &str, domain: AttrDomainIr, values: AttributeValuesIr) -> NamedAttributeIr {
    NamedAttributeIr {
        name: name.to_string(),
        domain,
        values,
    }
}

/// Two unit quads sharing edge 5 (vertices 1 and 4).
fn two_quads(attributes: Vec<NamedAttributeIr>) -> MeshIr {
    MeshIr {
        positions: vec![
            [0., 0., 0.],
            [1., 0., 0.],
            [3., 0., 0.],
            [0., 1., 0.],
            [1., 1., 0.],
            [3., 1., 0.],
        ],
        edges: vec![[0, 1], [1, 2], [3, 4], [4, 5], [0, 3], [1, 4], [2, 5]],
        face_offsets: vec![0, 4, 8],
        face_corners: vec![0, 1, 4, 3, 1, 2, 5, 4],
        face_materials: vec![0, 0],
        shade_smooth: vec![false, false],
        attributes,
        ..MeshIr::default()
    }
}
