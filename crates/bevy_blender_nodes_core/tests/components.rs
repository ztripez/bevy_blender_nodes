//! Mesh and point cloud components must stay independent until explicitly converted.
// The expected values are exactly representable, so bit equality is intended.
#![allow(clippy::float_cmp)]

use bevy_blender_nodes_core::{
    AttrColumn, AttrValue, EvaluatedCurve, GeoData, GeometryComponent, mesh_grid, mesh_line,
    mesh_to_points,
};
use bevy_blender_nodes_ir::AttrDomainIr;
use bevy_math::Vec3;
use std::sync::Arc;

#[test]
fn mixed_join_preserves_topology_and_does_not_confuse_loose_vertices_with_clouds() {
    let square = mesh_grid(1., 1., 2, 2);
    let loose = mesh_line(1, Vec3::Z, Vec3::ZERO);
    let curve = GeoData::from_curves(Arc::new(EvaluatedCurve::line(Vec3::Y, Vec3::X)));
    let instances = GeoData::from_collection_ref("parts");
    let cloud = mesh_to_points(&loose, AttrDomainIr::Point, 0.125);
    let set = GeoData::join(&[cloud, square, curve, instances, loose]);
    let mesh = set.component(GeometryComponent::Mesh);
    assert_eq!(mesh.points.len(), 5);
    assert_eq!(mesh.points.face_count(), 1);
    assert_eq!(mesh.points.edges.len(), 4);
    assert!(mesh.cloud_points().is_none() && mesh.curves.is_none() && mesh.instances.is_empty());
    assert!(mesh.points_to_vertices(|_, _| true).points.is_empty());
    let points = set.component(GeometryComponent::PointCloud);
    assert!(points.mesh_points().is_none());
    assert_eq!(points.points.radii, [0.125]);
    assert!(
        mesh_to_points(&points, AttrDomainIr::Point, 1.)
            .points
            .is_empty()
    );
    let curves = set.component(GeometryComponent::Curve);
    assert!(curves.curves.is_some_and(|c| c.control_point_count() == 2));
    assert!(curves.instances.is_empty() && curves.points.is_empty());
    let refs = set.component(GeometryComponent::Instances);
    assert_eq!(refs.instances.len(), 1);
    assert!(refs.curves.is_none() && refs.points.is_empty());
}

#[test]
fn conversion_gathers_only_selected_cloud_ids_and_color_alpha_in_link_order() {
    let line = mesh_line(4, Vec3::ZERO, Vec3::X)
        .store_attribute("id", AttrColumn::Int(vec![0, 3, 5, 9]))
        .store_attribute("ink", AttrColumn::Color(vec![[0.25, 0.5, 0.75, 0.125]; 4]));
    let cloud = line.mesh_to_points_with_fields(AttrDomainIr::Point, |g, i| {
        (i != 1).then(|| (g.points.positions[i] + Vec3::Y, i as f32 * 0.25))
    });
    let head = GeoData::from_point_fields(1, |_, _| (Vec3::Z, 0.75));
    let mixed = GeoData::join(&[head, line, cloud]);
    let vertices = mixed.points_to_vertices(|g, i| i == 0 || g.points.attr_i32("id", i) >= 5);
    assert_eq!(
        vertices.points.positions,
        [Vec3::Z, 2. * Vec3::X + Vec3::Y, 3. * Vec3::X + Vec3::Y]
    );
    assert_eq!(
        [0, 1, 2].map(|i| vertices.points.attr_i32("id", i)),
        [0, 5, 9]
    );
    assert_eq!(
        vertices.points.attr("ink", 1),
        AttrValue::Color([0.25, 0.5, 0.75, 0.125])
    );
    assert!(vertices.points.edges.is_empty() && vertices.points.radii.is_empty());
    assert!(vertices.cloud_points().is_none());
    assert!(mixed.points_to_vertices(|_, _| false).points.is_empty());
}

#[test]
fn filtering_and_realization_use_component_local_indices_and_instance_attributes() {
    let mesh = mesh_line(2, Vec3::ZERO, Vec3::X);
    let cloud = GeoData::from_point_fields(3, |_, i| (Vec3::Y * i as f32, 1.));
    let mixed = GeoData::join(&[mesh, cloud]);
    let (tail, first) = mixed.separate_geometry(AttrDomainIr::Point, |_, i| i > 0);
    assert_eq!(first.points.len(), 1);
    assert_eq!(
        first.component(GeometryComponent::PointCloud).points.len(),
        1
    );
    let origin =
        mesh_line(1, Vec3::Z, Vec3::ZERO).store_attribute("group", AttrColumn::Int(vec![42]));
    let result = origin
        .instance_on_points(
            Some(&tail),
            |_, _| true,
            false,
            |_, _| 0,
            |_, _| Vec3::ZERO,
            |_, _| Vec3::ONE,
        )
        .realize_inline_instances();
    assert_eq!(result.points.positions, [Vec3::X + Vec3::Z]);
    assert_eq!(result.points.attr_i32("group", 0), 42);
    let cloud = result.component(GeometryComponent::PointCloud);
    assert_eq!(
        cloud.points.positions,
        [Vec3::Y + Vec3::Z, 2. * Vec3::Y + Vec3::Z]
    );
    assert_eq!(cloud.points.attr_i32("group", 1), 42);
}

#[test]
fn nested_conversion_preserves_empty_references_and_shares_prototypes() {
    use bevy_blender_nodes_core::InstanceSource;
    let sites = mesh_line(3, Vec3::ZERO, Vec3::Z);
    let prototype = GeoData::from_point_fields(2, |_, i| (Vec3::X * i as f32, 1.));
    let placed = sites.instance_on_points(
        Some(&prototype),
        |_, _| true,
        false,
        |_, _| 0,
        |_, _| Vec3::ZERO,
        |_, _| Vec3::ONE,
    );
    let converted = placed.points_to_vertices(|_, i| i == 1);
    let [
        InstanceSource::InlineGeometry(a),
        InstanceSource::InlineGeometry(b),
    ] = [
        &converted.instances[0].source,
        &converted.instances[1].source,
    ]
    else {
        panic!("expected inline references");
    };
    assert!(Arc::ptr_eq(a, b));
    assert_eq!(a.points.normals, [Vec3::X]);
    let realized = converted.realize_inline_instances();
    assert_eq!(
        realized.points.positions,
        [Vec3::X, Vec3::X + Vec3::Z, Vec3::X + 2. * Vec3::Z]
    );
    let empty = placed.points_to_vertices(|_, _| false);
    assert_eq!(empty.instances.len(), 3);
    assert!(empty.realize_inline_instances().points.is_empty());
}

#[test]
fn mesh_to_points_projects_integer_and_boolean_columns_like_blender() {
    // Measured on Blender's 3-by-2 grid. Shared vertices average both faces,
    // while booleans use any face at a point and all points on a face.
    let grid = mesh_grid(1., 1., 3, 2)
        .store_attribute("sites", AttrColumn::Int((0..6).collect()))
        .store_attribute(
            "mask",
            AttrColumn::Bool(vec![false, true, true, true, true, true]),
        )
        .store_attribute_on(AttrDomainIr::Face, "patch", AttrColumn::Int(vec![0, 1]))
        .store_attribute_on(
            AttrDomainIr::Face,
            "selected",
            AttrColumn::Bool(vec![false, true]),
        );
    let faces = mesh_to_points(&grid, AttrDomainIr::Face, 1.);
    assert_eq!([0, 1].map(|i| faces.points.attr_i32("sites", i)), [2, 4]);
    assert_eq!(
        [0, 1].map(|i| faces.points.attr_bool("mask", i)),
        [false, true]
    );
    let points = mesh_to_points(&grid, AttrDomainIr::Point, 1.);
    assert_eq!(
        [0, 1, 2, 3, 4, 5].map(|i| points.points.attr_i32("patch", i)),
        [0, 0, 1, 1, 1, 1]
    );
    assert_eq!(
        [0, 1, 2, 3, 4, 5].map(|i| points.points.attr_bool("selected", i)),
        [false, false, true, true, true, true]
    );
}

#[test]
fn nested_set_delete_and_mesh_to_points_use_prototype_indices() {
    let sites = mesh_line(3, Vec3::ZERO, Vec3::Z);
    let prototype =
        mesh_line(2, Vec3::ZERO, Vec3::X).store_attribute("id", AttrColumn::Int(vec![3, 4]));
    let placed = sites.instance_on_points(
        Some(&prototype),
        |_, _| true,
        false,
        |_, _| 0,
        |_, _| Vec3::ZERO,
        |_, _| Vec3::ONE,
    );
    // Set Position moves the instances, not the geometry inside them.
    let collections = std::collections::BTreeMap::new();
    let shifted = placed
        .set_position_with_fields(|g, i| g.points.positions[i] + 5. * Vec3::Z)
        .set_instance_positions(&collections, |g, i| {
            Some(g.instance_origin(i, &collections) + 5. * Vec3::Y)
        })
        .delete_points(|_, i| i == 0);
    let clouds = mesh_to_points(&shifted, AttrDomainIr::Point, 0.25);
    let realized = clouds.realize_inline_instances();
    assert!(realized.points.is_point_cloud);
    let base = Vec3::X + 5. * Vec3::Y;
    assert_eq!(
        realized.points.positions,
        [base, base + Vec3::Z, base + 2. * Vec3::Z]
    );
    assert_eq!(
        [0, 1, 2].map(|i| realized.points.attr_i32("id", i)),
        [4, 4, 4]
    );
}

#[test]
fn spline_resolution_stays_on_the_curve() {
    let path = EvaluatedCurve::bezier_segment(8, Vec3::ZERO, Vec3::X, Vec3::Y, Vec3::ONE);
    let profile = EvaluatedCurve::circle(4, 0.1);
    for sweep in [None, Some(&profile)] {
        let mesh = bevy_blender_nodes_core::curve_to_mesh(&path, sweep, &[], false);
        assert_eq!(
            mesh.points.edges.len(),
            if sweep.is_some() { 68 } else { 8 }
        );
        assert!(
            !mesh
                .points
                .attributes
                .keys()
                .any(|(_, name)| name == "resolution")
        );
    }
}

#[test]
fn mesh_to_points_transfers_vertex_values_to_edges_and_corners() {
    let mesh = mesh_grid(2., 2., 3, 2)
        .store_attribute("weight", AttrColumn::Float(vec![0., 2., 4., 6., 8., 10.]));
    for domain in [AttrDomainIr::Edge, AttrDomainIr::Corner] {
        let cloud = mesh_to_points(&mesh, domain, 0.2);
        assert_eq!(cloud.points.len(), mesh.points.domain_len(domain));
        for (i, p) in cloud.points.positions.iter().enumerate() {
            assert_eq!(*p, mesh.points.domain_position(domain, i));
            assert_eq!(
                cloud.points.attr_f32("weight", i),
                mesh.points.attr_on_domain(domain, "weight", i).as_f32()
            );
        }
    }
}

/// Storing the builtin `position` writes the points only as a point vector, as Blender's
/// `try_capture_fields_on_geometry` does; on another domain or type nothing is written.
#[test]
fn storing_position_moves_the_points_only_as_a_point_vector() {
    let line = mesh_line(3, Vec3::ZERO, Vec3::X);
    let lifted: Vec<Vec3> = line.points.positions.iter().map(|p| *p + Vec3::Z).collect();
    let moved = line.clone().store_attribute_on(
        AttrDomainIr::Point,
        "position",
        AttrColumn::Vec3(lifted.clone()),
    );
    assert_eq!(moved.points.positions, lifted);
    assert!(moved.points.attributes.is_empty());
    let floats = line.clone().store_attribute_on(
        AttrDomainIr::Point,
        "position",
        AttrColumn::Float(vec![1.0; 3]),
    );
    assert_eq!(floats.points.positions, line.points.positions);
    assert!(floats.points.attributes.is_empty());
    let edges = line.clone().store_attribute_on(
        AttrDomainIr::Edge,
        "position",
        AttrColumn::Vec3(vec![Vec3::ONE; 2]),
    );
    assert_eq!(edges.points.positions, line.points.positions);
    assert!(edges.points.attributes.is_empty());
}

/// Duplicated faces are separate faces, so a cube face copy's vertex normals are the face's
/// normal, not the cube corner's averaged one.
#[test]
fn duplicated_faces_take_their_own_vertex_normals() {
    let cube = bevy_blender_nodes_core::mesh_cube(Vec3::ONE, 2, 2, 2);
    let copies = cube.duplicate_elements(AttrDomainIr::Face, None, |_, f| (f == 0).then_some(1));
    let face = copies.domain_normal(AttrDomainIr::Face, 0);
    assert_eq!(copies.points.positions.len(), 4);
    for normal in &copies.points.normals {
        assert!(normal.distance(face) < 1e-6, "{normal} vs {face}");
    }
}

fn bezier_point(
    co: [f32; 3],
    left: [f32; 3],
    right: [f32; 3],
) -> bevy_blender_nodes_ir::BezierPointIr {
    bevy_blender_nodes_ir::BezierPointIr {
        co,
        handle_left: left,
        handle_right: right,
        handle_left_type: Some("AUTO".to_owned()),
        handle_right_type: Some("AUTO".to_owned()),
        radius: 1.0,
        tilt: 0.0,
    }
}

/// Blender converts a legacy curve object with the handle positions it stores, even AUTO ones
/// that its own recalculation would move (`curve_legacy_convert.cc`).
#[test]
fn imported_bezier_curves_keep_their_stored_handles() {
    let stored = [
        bezier_point([0.0; 3], [-0.5, 0.2, 0.0], [0.5, -0.2, 0.0]),
        bezier_point([2.0, 0.0, 0.0], [1.5, 0.3, 0.0], [2.5, -0.3, 0.0]),
    ];
    let spline = bevy_blender_nodes_core::EvaluatedSpline::from_bezier_ir(
        &bevy_blender_nodes_ir::BezierSplineIr {
            spline_type: Some("BEZIER".to_owned()),
            resolution_u: 4,
            points: stored.to_vec(),
            ..bevy_blender_nodes_ir::BezierSplineIr::default()
        },
    );
    let handles = spline.bezier_handles.unwrap_or_default();
    for (point, [left, right]) in stored.iter().zip(handles) {
        assert_eq!(left, Vec3::from_array(point.handle_left));
        assert_eq!(right, Vec3::from_array(point.handle_right));
    }
}

/// Instance on Points places one instance on each control point of a curve, carrying its
/// point attributes, as Blender's node does for the curve component.
#[test]
fn instances_go_on_curve_control_points() {
    let curve = GeoData::from_curves(Arc::new(EvaluatedCurve::line(Vec3::ZERO, Vec3::X)))
        .store_attribute_on(
            AttrDomainIr::Point,
            "w",
            AttrColumn::Float(vec![0.25, 0.75]),
        );
    let cube = bevy_blender_nodes_core::mesh_cube(Vec3::ONE, 2, 2, 2);
    let placed = curve.map_point_and_curve_components_ref(|g| {
        g.instance_on_points(
            Some(&cube),
            |_, _| true,
            false,
            |_, _| 0,
            |_, _| Vec3::ZERO,
            |_, _| Vec3::ONE,
        )
    });
    let origins: Vec<Vec3> = placed.instances.iter().map(|i| i.position_zup).collect();
    assert_eq!(origins, [Vec3::ZERO, Vec3::X]);
    let weights: Vec<AttrValue> = placed.instances.iter().map(|i| i.attributes["w"]).collect();
    assert_eq!(weights, [AttrValue::Float(0.25), AttrValue::Float(0.75)]);
}

/// Blender's Mesh to Points averages corner attributes onto each vertex, drops the mesh's
/// builtins and its edge and face selection, and renames `.select_vert` to `.selection`, which
/// Points to Vertices renames back.
#[test]
fn mesh_to_points_carries_corner_attributes_and_the_vertex_selection() {
    let mut grid = mesh_grid(2., 1., 3, 2);
    let pt = &mut grid.points;
    let corners = pt.face_corners.clone();
    let attr = |domain, name: &str| (domain, name.to_owned());
    pt.attributes.insert(
        attr(AttrDomainIr::Corner, "w"),
        AttrColumn::Float((0..corners.len()).map(|c| c as f32).collect()),
    );
    let select = AttrColumn::Bool(vec![true; pt.len()]);
    pt.attributes
        .insert(attr(AttrDomainIr::Point, ".select_vert"), select);
    let edges = AttrColumn::Bool(vec![true; pt.edges.len()]);
    pt.attributes
        .insert(attr(AttrDomainIr::Edge, ".select_edge"), edges);
    let faces = AttrColumn::Bool(vec![true; pt.face_count()]);
    pt.attributes
        .insert(attr(AttrDomainIr::Face, "sharp_face"), faces);
    let cloud = mesh_to_points(&grid, AttrDomainIr::Point, 0.5);
    let names: Vec<_> = cloud
        .points
        .attributes
        .keys()
        .map(|(_, n)| n.as_str())
        .collect();
    assert_eq!(names, [".selection", "w"]);
    let mean = |v: u32| {
        let own: Vec<f32> = (0..corners.len())
            .filter(|&c| corners[c] == v)
            .map(|c| c as f32)
            .collect();
        own.iter().sum::<f32>() / own.len() as f32
    };
    let expected: Vec<f32> = (0..6).map(mean).collect();
    assert_eq!(
        cloud.points.attributes[&attr(AttrDomainIr::Point, "w")],
        AttrColumn::Float(expected)
    );
    let back = cloud.points_to_vertices(|_, _| true);
    assert!(
        back.points
            .attributes
            .contains_key(&attr(AttrDomainIr::Point, ".select_vert"))
    );
}

/// Blender's implicit conversions: a vector becomes the mean of its components and a color its
/// luminance with the Rec. 709 coefficients of Blender's default color configuration.
#[test]
fn vectors_and_colors_convert_to_numbers_like_blender() {
    let vector = AttrValue::Vec3(Vec3::new(1., 2., 6.));
    assert_eq!(vector.as_f32(), 3.);
    assert_eq!(AttrValue::Vec3(Vec3::new(1., 2., 5.)).as_i32(), 2);
    let red = AttrValue::Color([1., 0., 0., 1.]);
    assert_eq!(red.as_f32(), 0.2126);
    assert!(red.as_bool());
    assert!(!AttrValue::Color([0., 0., 0., 1.]).as_bool());
}

/// Blender's `interpolate_to_evaluated` gives a cyclic Catmull-Rom spline's point attributes the
/// spline's own basis: just after control point 0 the value dips below its 0, pulled by the
/// previous control point's 3, where a linear mix would rise towards 1.
#[test]
fn catmull_rom_point_attributes_follow_the_spline_basis() {
    let mut circle = bevy_blender_nodes_core::EvaluatedCurve::circle(4, 1.);
    circle.splines[0].attributes.insert(
        (AttrDomainIr::Point, "f".into()),
        AttrColumn::Float(vec![0., 1., 2., 3.]),
    );
    let geo = bevy_blender_nodes_core::curves::ops::set_spline_type_with_selection(
        GeoData::from_curves(Arc::new(circle)),
        bevy_blender_nodes_core::CurveType::CatmullRom,
        &|_, _| true,
    );
    let Some(curves) = &geo.curves else {
        panic!("curves")
    };
    let wire = bevy_blender_nodes_core::curve_to_mesh(curves, None, &[], false);
    let Some(AttrColumn::Float(f)) = wire
        .points
        .attributes
        .get(&(AttrDomainIr::Point, "f".into()))
    else {
        panic!("the interpolated attribute")
    };
    assert_eq!(f[0], 0.);
    assert!(f[1] < 0., "{f:?}");
}
