//! Models and scenes in the form the shader reads them, whatever runs it.

use super::geometry::{Mesh, Vertex};
use super::math::srgb_to_linear;
use super::scene::{MATERIAL_SLOTS, Mat, RenderScene, View, material};

/// WGSL source of every renderer.
pub const SHADER: &str = include_str!("art3d.wgsl");

/// Position, normal, texture coordinate, pivot, then spin rate, ambient occlusion
/// and material: attributes 0 to 4 with 3, 3, 2, 2 and 3 floats.
pub const VERTEX_FLOATS: usize = 13;
pub const GLOBAL_FLOATS: usize = 52 + MATERIAL_SLOTS * 8;

/// Interleaved vertex buffer.
pub fn vertex_floats(mesh: &Mesh) -> Vec<f32> {
    mesh.vertices.iter().flat_map(floats_of).collect()
}

/// Index buffer: opaque triangles first, then glass.
pub fn indices(mesh: &Mesh) -> Vec<u32> {
    [mesh.opaque.as_slice(), &mesh.glass].concat()
}

fn floats_of(v: &Vertex) -> [f32; VERTEX_FLOATS] {
    let (p, n) = (v.pos, v.normal);
    [
        p.x,
        p.y,
        p.z,
        n.x,
        n.y,
        n.z,
        v.uv[0],
        v.uv[1],
        v.pivot[0],
        v.pivot[1],
        v.spin,
        v.ao,
        f32::from(v.mat as u8),
    ]
}

/// Uniform block, in the layout of `Globals` in the shader.
pub fn global_floats(
    scene: &RenderScene,
    view: &View,
    (size, supersample): (u32, u32),
) -> [f32; GLOBAL_FLOATS] {
    let mut out = Vec::with_capacity(GLOBAL_FLOATS);
    out.extend(View::clip_from_world().as_flattened());
    let rows = view.rotation.rows.map(|r| r.to_array());
    for column in 0..3 {
        out.extend(rows.map(|row| row[column] * view.scale));
        out.push(0.0);
    }
    out.extend([0.0, 0.0, 0.0, 1.0]);
    out.extend(View::eye().to_array());
    out.push(0.0);
    out.extend(scene.accent.map(srgb_to_linear));
    out.push(scene.beat_pulse);
    out.extend(scene.accent);
    out.push(scene.spin_angle);
    out.extend(view.shadow);
    out.extend([view.halo[0], view.halo[1], size as f32, supersample as f32]);
    for &mat in Mat::ALL {
        let m = material(mat, scene.is_dark);
        out.extend(m.base.to_array());
        out.extend([
            f32::from(m.kind as u8),
            m.roughness,
            m.metallic,
            m.coat,
            m.alpha,
        ]);
    }
    let mut floats = [0.0; GLOBAL_FLOATS];
    floats[..out.len()].copy_from_slice(&out);
    floats
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Runs without a GPU, so headless CI still catches a broken shader.
    #[cfg(feature = "offscreen")]
    #[test]
    fn shader_validates_and_matches_the_uniform_layout() {
        use wgpu::naga;
        let module = naga::front::wgsl::parse_str(SHADER).expect("parses");
        naga::valid::Validator::new(
            naga::valid::ValidationFlags::all(),
            naga::valid::Capabilities::empty(),
        )
        .validate(&module)
        .expect("validates");
        let (_, globals) = module
            .global_variables
            .iter()
            .find(|(_, v)| v.name.as_deref() == Some("globals"))
            .expect("uniform block");
        let naga::TypeInner::Struct { span, .. } = module.types[globals.ty].inner else {
            panic!("the uniform block is a struct");
        };
        assert_eq!(span as usize, GLOBAL_FLOATS * 4);
    }
}
