//! Two things the compiler alone does not do: pack the library's relocations, and translate
//! the shader of the 3D covers to what OpenGL ES understands.

use std::path::{Path, PathBuf};

use naga::back::glsl;
use naga::{ShaderStage, valid};

const SHADER: &str = "../cover_art_3d/src/art3d.wgsl";
/// Where a pixel is, counted from the bottom in OpenGL and from the top in the shader.
const FROM_BOTTOM: &str = "vec4 at = gl_FragCoord;";

fn main() {
    println!("cargo::rerun-if-changed=build.rs");
    println!("cargo::rerun-if-changed={SHADER}");
    if std::env::var("CARGO_CFG_TARGET_OS").is_ok_and(|os| os == "android") {
        // Every string of every language is a pointer the loader has to fill in. Packed, the
        // list of those is a tenth of the size; Android has understood that since version 6.
        println!("cargo::rustc-link-arg-cdylib=-Wl,--pack-dyn-relocs=android");
    }
    let out = PathBuf::from(std::env::var_os("OUT_DIR").expect("Cargo sets it"));
    translate(&out);
}

fn translate(out: &Path) {
    let source = std::fs::read_to_string(SHADER).expect("the shader of cover_art_3d");
    let module = naga::front::wgsl::parse_str(&source).expect("WGSL that parses");
    let info = valid::Validator::new(valid::ValidationFlags::all(), valid::Capabilities::empty())
        .validate(&module)
        .expect("a valid shader");
    let options = glsl::Options {
        version: glsl::Version::new_gles(300),
        ..Default::default()
    };
    for (stage, name) in [
        (ShaderStage::Vertex, "vs_mesh"),
        (ShaderStage::Fragment, "fs_mesh"),
        (ShaderStage::Vertex, "vs_fullscreen"),
        (ShaderStage::Fragment, "fs_composite"),
    ] {
        let pipeline = glsl::PipelineOptions {
            shader_stage: stage,
            entry_point: name.to_string(),
            multiview: None,
        };
        let mut text = String::new();
        glsl::Writer::new(
            &mut text,
            &module,
            &info,
            &options,
            &pipeline,
            naga::proc::BoundsCheckPolicies::default(),
        )
        .and_then(|mut writer| writer.write())
        .expect("a shader OpenGL ES 3.0 can express");
        if name == "fs_composite" {
            // The only pass that draws on the screen itself.
            assert!(text.contains(FROM_BOTTOM), "{text}");
            text = text.replace(
                FROM_BOTTOM,
                "vec4 at = gl_FragCoord;\n    at.y = _group_0_binding_0_fs.halo.z - at.y;",
            );
            assert!(text.contains("_group_0_binding_0_fs.halo.z"));
        }
        std::fs::write(out.join(format!("{name}.glsl")), text).expect("a writable OUT_DIR");
    }
}
