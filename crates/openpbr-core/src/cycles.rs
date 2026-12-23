//! Port names shared by Blender 5.x Principled BSDF and the OpenPBR surface model.

/// Cycles controls thin film through thickness; the compiler derives its weight.
const PRINCIPLED_PORTS: &[(&str, &str)] = &[
    ("base_color", "Base Color"),
    ("geometry_opacity", "Alpha"),
    ("geometry_thin_walled", "Thin Wall"),
    ("transmission_weight", "Transmission Weight"),
    ("subsurface_weight", "Subsurface Weight"),
    ("subsurface_radius", "Subsurface Scale"),
    ("subsurface_radius_scale", "Subsurface Radius"),
    ("subsurface_scatter_anisotropy", "Subsurface Anisotropy"),
    ("base_metalness", "Metallic"),
    ("specular_roughness", "Roughness"),
    ("specular_ior", "IOR"),
    ("specular_color", "Specular Tint"),
    ("geometry_normal", "Normal"),
    ("geometry_tangent", "Tangent"),
    ("specular_roughness_anisotropy", "Anisotropic"),
    ("coat_weight", "Coat Weight"),
    ("coat_roughness", "Coat Roughness"),
    ("coat_ior", "Coat IOR"),
    ("coat_color", "Coat Tint"),
    ("geometry_coat_normal", "Coat Normal"),
    ("fuzz_weight", "Sheen Weight"),
    ("fuzz_roughness", "Sheen Roughness"),
    ("fuzz_color", "Sheen Tint"),
    ("emission_color", "Emission Color"),
    ("emission_luminance", "Emission Strength"),
    ("thin_film_thickness", "Thin Film Thickness"),
    ("thin_film_ior", "Thin Film IOR"),
];

/// Returns the Blender socket name for an OpenPBR port with a direct Principled equivalent.
pub fn openpbr_to_cycles_principled_socket(openpbr_port: &str) -> Option<&'static str> {
    PRINCIPLED_PORTS
        .iter()
        .find(|(port, _)| *port == openpbr_port)
        .map(|&(_, socket)| socket)
}

/// Returns the OpenPBR port driven by a Blender Principled socket.
pub fn cycles_principled_socket_to_openpbr(cycles_socket: &str) -> Option<&'static str> {
    PRINCIPLED_PORTS
        .iter()
        .find(|(_, socket)| *socket == cycles_socket)
        .map(|&(port, _)| port)
}

/// Converts Blender Cycles `Principled BSDF` `Thin Film Thickness` (nanometers) to OpenPBR `1.1.2`
/// `thin_film_thickness` (micrometers).
pub const fn cycles_thin_film_nm_to_openpbr_um(nm: f32) -> f32 {
    nm * 0.001
}
