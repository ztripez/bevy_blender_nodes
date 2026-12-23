//! The render parity scene, shared with the Blender EEVEE worker through `scene.json`, and the
//! reference meshes built from it.
//!
//! Every position and direction is in Blender's Z-up axes. The harness converts to Bevy's Y-up
//! axes when it spawns the scene, and the Blender worker builds its meshes from the mesh file
//! written by `render-parity mesh`, so both renderers draw the same triangles.

use serde::{Deserialize, Serialize};
use std::f32::consts::{PI, TAU};
use std::path::Path;

/// The fixed scene: camera, sun and the two reference meshes.
#[derive(Debug, Clone, Deserialize)]
pub struct Scene {
    /// Output width and height in pixels.
    pub resolution: [u32; 2],
    /// The perspective camera.
    pub camera: Camera,
    /// The single directional light.
    pub sun: Sun,
    /// The UV sphere.
    pub sphere: Sphere,
    /// The ground plane.
    pub plane: Plane,
}

/// A perspective camera looking at a target, with world +Z up.
#[derive(Debug, Clone, Deserialize)]
pub struct Camera {
    /// Camera position.
    pub location: [f32; 3],
    /// Point the camera looks at.
    pub target: [f32; 3],
    /// Vertical field of view in degrees.
    pub fov_y_degrees: f32,
    /// Near clip distance.
    pub clip_start: f32,
    /// Far clip distance.
    pub clip_end: f32,
}

/// A sun light.
#[derive(Debug, Clone, Deserialize)]
pub struct Sun {
    /// Direction from the scene towards the light; it need not be normalized.
    pub direction_to_light: [f32; 3],
    /// Irradiance in Blender's sun Strength units (W/m²), used as lux at unit exposure in Bevy.
    pub strength: f32,
}

/// A UV sphere.
#[derive(Debug, Clone, Deserialize)]
pub struct Sphere {
    /// Centre of the sphere.
    pub center: [f32; 3],
    /// Radius.
    pub radius: f32,
    /// Segments around the Z axis.
    pub segments: u32,
    /// Rings from pole to pole.
    pub rings: u32,
}

/// A square plane facing +Z.
#[derive(Debug, Clone, Deserialize)]
pub struct Plane {
    /// Centre of the plane.
    pub center: [f32; 3],
    /// Edge length.
    pub size: f32,
    /// Grid cells along each edge.
    pub subdivisions: u32,
}

/// A triangle mesh with smooth per-vertex normals and UVs, in Blender's axes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MeshData {
    /// Object name.
    pub name: String,
    /// Vertex positions.
    pub positions: Vec<[f32; 3]>,
    /// Unit vertex normals.
    pub normals: Vec<[f32; 3]>,
    /// UVs in Blender's convention, with v up.
    pub uv0: Vec<[f32; 2]>,
    /// Triangle vertex indices, counter-clockwise seen from outside.
    pub indices: Vec<u32>,
}

impl Scene {
    /// Reads a scene from a JSON file.
    ///
    /// # Errors
    ///
    /// Returns an error when the file cannot be read or parsed.
    pub fn load(path: &Path) -> anyhow::Result<Self> {
        use anyhow::Context;
        let text =
            std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
        serde_json::from_str(&text).with_context(|| format!("parsing {}", path.display()))
    }

    /// The sphere and the plane.
    pub fn meshes(&self) -> Vec<MeshData> {
        vec![uv_sphere(&self.sphere), grid_plane(&self.plane)]
    }
}

fn add3(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

/// A UV sphere with a duplicated seam column and one pole vertex per segment, so every corner
/// has its own UV, as Blender's UV sphere primitive maps it.
fn uv_sphere(s: &Sphere) -> MeshData {
    let (segments, rings) = (s.segments.max(3), s.rings.max(2));
    let mut mesh = MeshData {
        name: "ParitySphere".into(),
        positions: Vec::new(),
        normals: Vec::new(),
        uv0: Vec::new(),
        indices: Vec::new(),
    };
    for i in 0..=rings {
        let theta = PI * i as f32 / rings as f32;
        for j in 0..=segments {
            let pole = i == 0 || i == rings;
            let u = (j as f32 + if pole { 0.5 } else { 0.0 }) / segments as f32;
            let phi = TAU * u;
            let n = [
                theta.sin() * phi.cos(),
                theta.sin() * phi.sin(),
                theta.cos(),
            ];
            mesh.positions.push(add3(s.center, n.map(|c| c * s.radius)));
            mesh.normals.push(n);
            mesh.uv0.push([u, 1.0 - i as f32 / rings as f32]);
        }
    }
    let row = segments + 1;
    for i in 0..rings {
        for j in 0..segments {
            let (a, d) = (i * row + j, i * row + j + 1);
            let (b, c) = (a + row, d + row);
            if i != 0 {
                mesh.indices.extend([a, b, d]);
            }
            if i != rings - 1 {
                mesh.indices.extend([d, b, c]);
            }
        }
    }
    mesh
}

/// A subdivided square facing +Z with UVs spanning `[0, 1]`.
fn grid_plane(p: &Plane) -> MeshData {
    let n = p.subdivisions.max(1);
    let mut mesh = MeshData {
        name: "ParityPlane".into(),
        positions: Vec::new(),
        normals: Vec::new(),
        uv0: Vec::new(),
        indices: Vec::new(),
    };
    for i in 0..=n {
        for j in 0..=n {
            let (u, v) = (j as f32 / n as f32, i as f32 / n as f32);
            let local = [(u - 0.5) * p.size, (v - 0.5) * p.size, 0.0];
            mesh.positions.push(add3(p.center, local));
            mesh.normals.push([0.0, 0.0, 1.0]);
            mesh.uv0.push([u, v]);
        }
    }
    for i in 0..n {
        for j in 0..n {
            let a = i * (n + 1) + j;
            let (b, c, d) = (a + 1, a + n + 2, a + n + 1);
            mesh.indices.extend([a, b, c, a, c, d]);
        }
    }
    mesh
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scene() -> Scene {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("scene.json");
        match Scene::load(&path) {
            Ok(scene) => scene,
            Err(err) => panic!("{err:#}"),
        }
    }

    fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
        [
            a[1] * b[2] - a[2] * b[1],
            a[2] * b[0] - a[0] * b[2],
            a[0] * b[1] - a[1] * b[0],
        ]
    }

    #[test]
    fn triangles_face_their_vertex_normals() {
        for mesh in scene().meshes() {
            assert_eq!(mesh.indices.len() % 3, 0);
            for tri in mesh.indices.chunks(3) {
                let [p0, p1, p2] = [0, 1, 2].map(|k| mesh.positions[tri[k] as usize]);
                let e1 = [p1[0] - p0[0], p1[1] - p0[1], p1[2] - p0[2]];
                let e2 = [p2[0] - p0[0], p2[1] - p0[1], p2[2] - p0[2]];
                let face = cross(e1, e2);
                let n = mesh.normals[tri[0] as usize];
                let facing = face[0] * n[0] + face[1] * n[1] + face[2] * n[2];
                assert!(facing > 0.0, "{} triangle {tri:?} faces inwards", mesh.name);
            }
        }
    }

    #[test]
    fn sphere_vertices_lie_on_the_sphere() {
        let scene = scene();
        let sphere = &scene.meshes()[0];
        for p in &sphere.positions {
            let d = [0, 1, 2].map(|k| p[k] - scene.sphere.center[k]);
            let r = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
            assert!((r - scene.sphere.radius).abs() < 1e-5);
        }
    }
}
