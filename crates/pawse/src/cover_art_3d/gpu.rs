//! Hardware renderer: 4× multisampled offscreen pass, composite pass, readback.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError, mpsc};
use std::time::{Duration, Instant};

use wgpu::util::DeviceExt;

use super::geometry::{Mesh, Vertex};
use super::scene::{MATERIAL_SLOTS, Mat, RenderScene, View, material};
use super::texture::CoverTexture;
use crate::settings_store::CoverArt3DStyle;

const SAMPLES: u32 = 4;
/// Shading is tone mapped, so eight sRGB-encoded bits hold it at half the memory of
/// a float target while blending and resolving still happen in linear light.
const COLOR: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;
const DEPTH: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;
const OUTPUT: wgpu::TextureFormat = wgpu::TextureFormat::Bgra8Unorm;
const ANISOTROPY: u16 = 16;
const WAIT: Duration = Duration::from_secs(2);
/// Accept a CPU Vulkan driver (llvmpipe) too, so CI can exercise the pipeline.
const ALLOW_SOFTWARE: &str = "PAWSE_GPU_ALLOW_SOFTWARE";

const VERTEX_FLOATS: usize = 13;
const GLOBAL_FLOATS: usize = 52 + MATERIAL_SLOTS * 8;

struct GpuMesh {
    vertices: wgpu::Buffer,
    indices: wgpu::Buffer,
    opaque: u32,
    total: u32,
}

struct Targets {
    size: u32,
    supersample: u32,
    color: wgpu::TextureView,
    depth: wgpu::TextureView,
    resolved: wgpu::TextureView,
    output: wgpu::Texture,
    output_view: wgpu::TextureView,
    composite: wgpu::BindGroup,
    staging: wgpu::Buffer,
}

pub struct GpuRenderer {
    device: wgpu::Device,
    queue: wgpu::Queue,
    name: String,
    fault: Arc<Mutex<Option<String>>>,
    opaque: wgpu::RenderPipeline,
    glass_far: wgpu::RenderPipeline,
    glass_near: wgpu::RenderPipeline,
    composite: wgpu::RenderPipeline,
    mesh_layout: wgpu::BindGroupLayout,
    composite_layout: wgpu::BindGroupLayout,
    globals: wgpu::Buffer,
    sampler: wgpu::Sampler,
    meshes: HashMap<CoverArt3DStyle, GpuMesh>,
    cover: Option<(CoverTexture, wgpu::BindGroup)>,
    targets: Option<Targets>,
    pacer: Pacer,
}

/// Renders at twice the output resolution on top of multisampling, unless the GPU
/// proves too slow to keep that up at 60 fps.
#[derive(Debug)]
struct Pacer {
    supersample: u32,
    slow_frames: u32,
}

impl Pacer {
    const BUDGET: Duration = Duration::from_millis(9);
    const PATIENCE: u32 = 12;

    fn new() -> Self {
        Self {
            supersample: 2,
            slow_frames: 0,
        }
    }

    /// Returns whether the frame tipped the pacer into the cheaper mode.
    fn observe(&mut self, elapsed: Duration) -> bool {
        if elapsed <= Self::BUDGET {
            self.slow_frames = self.slow_frames.saturating_sub(1);
            return false;
        }
        self.slow_frames += 1;
        let tipped = self.supersample > 1 && self.slow_frames >= Self::PATIENCE;
        if tipped {
            self.supersample = 1;
            self.slow_frames = 0;
        }
        tipped
    }
}

impl GpuRenderer {
    /// Open an adapter and compile the pipelines. Takes a few hundred
    /// milliseconds at worst, so call it off the main thread.
    pub fn new() -> Result<Self, String> {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
            backends: wgpu::Backends::PRIMARY,
            ..wgpu::InstanceDescriptor::new_without_display_handle()
        });
        // The integrated GPU has plenty of headroom, keeps a laptop's discrete
        // one asleep, and reads back without crossing a bus.
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::LowPower,
            ..Default::default()
        }))
        .map_err(|e| format!("no GPU adapter: {e}"))?;
        let info = adapter.get_info();
        let name = format!("{} ({:?})", info.name, info.backend);
        if info.device_type == wgpu::DeviceType::Cpu && std::env::var_os(ALLOW_SOFTWARE).is_none() {
            return Err(format!("{name} is a software adapter"));
        }
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("3D song art"),
            required_features: wgpu::Features::empty(),
            required_limits: wgpu::Limits::downlevel_defaults(),
            experimental_features: wgpu::ExperimentalFeatures::disabled(),
            memory_hints: wgpu::MemoryHints::MemoryUsage,
            trace: wgpu::Trace::Off,
        }))
        .map_err(|e| format!("{name}: {e}"))?;

        let fault = Arc::new(Mutex::new(None));
        let on_error = fault.clone();
        device.on_uncaptured_error(Arc::new(move |e: wgpu::Error| {
            record(&on_error, e.to_string());
        }));
        let on_lost = fault.clone();
        device.set_device_lost_callback(move |reason, message| {
            record(&on_lost, format!("device lost ({reason:?}): {message}"));
        });

        let aniso = adapter
            .get_downlevel_capabilities()
            .flags
            .contains(wgpu::DownlevelFlags::ANISOTROPIC_FILTERING);
        let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
        let renderer = Self::build(device, queue, name, fault, aniso);
        if let Some(error) = pollster::block_on(scope.pop()) {
            return Err(format!("{}: {error}", renderer.name));
        }
        Ok(renderer)
    }

    fn build(
        device: wgpu::Device,
        queue: wgpu::Queue,
        name: String,
        fault: Arc<Mutex<Option<String>>>,
        aniso: bool,
    ) -> Self {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("art3d"),
            source: wgpu::ShaderSource::Wgsl(include_str!("art3d.wgsl").into()),
        });
        let texture_entry = |binding, filterable| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable },
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        };
        let globals_entry = wgpu::BindGroupLayoutEntry {
            binding: 0,
            visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: false,
                min_binding_size: wgpu::BufferSize::new((GLOBAL_FLOATS * 4) as u64),
            },
            count: None,
        };
        let mesh_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("art3d mesh"),
            entries: &[
                globals_entry,
                texture_entry(1, true),
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let composite_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("art3d composite"),
            entries: &[globals_entry, texture_entry(3, false)],
        });

        let mesh_pipeline = |label, cull, glass: bool| {
            let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some(label),
                bind_group_layouts: &[Some(&mesh_layout)],
                immediate_size: 0,
            });
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(&layout),
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: Some("vs_mesh"),
                    compilation_options: Default::default(),
                    buffers: &[Some(wgpu::VertexBufferLayout {
                        array_stride: (VERTEX_FLOATS * 4) as u64,
                        step_mode: wgpu::VertexStepMode::Vertex,
                        attributes: &wgpu::vertex_attr_array![
                            0 => Float32x3,
                            1 => Float32x3,
                            2 => Float32x2,
                            3 => Float32x2,
                            4 => Float32x3,
                        ],
                    })],
                },
                primitive: wgpu::PrimitiveState {
                    cull_mode: Some(cull),
                    ..Default::default()
                },
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: DEPTH,
                    depth_write_enabled: Some(!glass),
                    depth_compare: Some(wgpu::CompareFunction::Less),
                    stencil: Default::default(),
                    bias: Default::default(),
                }),
                multisample: wgpu::MultisampleState {
                    count: SAMPLES,
                    ..Default::default()
                },
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some("fs_mesh"),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: COLOR,
                        blend: glass.then_some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                multiview_mask: None,
                cache: None,
            })
        };
        let opaque = mesh_pipeline("art3d opaque", wgpu::Face::Back, false);
        let glass_far = mesh_pipeline("art3d glass far", wgpu::Face::Front, true);
        let glass_near = mesh_pipeline("art3d glass near", wgpu::Face::Back, true);

        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("art3d composite"),
            bind_group_layouts: &[Some(&composite_layout)],
            immediate_size: 0,
        });
        let composite = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("art3d composite"),
            layout: Some(&layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_fullscreen"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_composite"),
                compilation_options: Default::default(),
                targets: &[Some(OUTPUT.into())],
            }),
            multiview_mask: None,
            cache: None,
        });

        let globals = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("art3d globals"),
            size: (GLOBAL_FLOATS * 4) as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("art3d cover"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            anisotropy_clamp: if aniso { ANISOTROPY } else { 1 },
            ..Default::default()
        });

        Self {
            device,
            queue,
            name,
            fault,
            opaque,
            glass_far,
            glass_near,
            composite,
            mesh_layout,
            composite_layout,
            globals,
            sampler,
            meshes: HashMap::new(),
            cover: None,
            targets: None,
            pacer: Pacer::new(),
        }
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    /// Upload a model ahead of its first frame.
    pub fn preload(&mut self, style: CoverArt3DStyle, mesh: &Mesh) {
        let mesh = upload_mesh(&self.device, mesh);
        self.meshes.insert(style, mesh);
    }

    /// Free the size-dependent attachments while nothing is on screen.
    pub fn release_targets(&mut self) {
        self.targets = None;
    }

    fn check(&self) -> Result<(), String> {
        let fault = self.fault.lock().unwrap_or_else(PoisonError::into_inner);
        match &*fault {
            Some(fault) => Err(fault.clone()),
            None => Ok(()),
        }
    }

    /// Render one frame and read it back as straight-alpha sRGB BGRA.
    pub fn render(
        &mut self,
        scene: &RenderScene,
        view: &View,
        mesh: &Mesh,
        cover: &CoverTexture,
        size: u32,
    ) -> Result<Vec<u8>, String> {
        self.check()?;
        let started = Instant::now();
        let warm = self.targets.is_some() && self.meshes.contains_key(&scene.style);
        let gpu_mesh = self
            .meshes
            .entry(scene.style)
            .or_insert_with(|| upload_mesh(&self.device, mesh));
        if self.cover.as_ref().is_none_or(|(held, _)| held != cover) {
            let view = upload_cover(&self.device, &self.queue, cover);
            let bind_group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("art3d mesh"),
                layout: &self.mesh_layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: self.globals.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::TextureView(&view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: wgpu::BindingResource::Sampler(&self.sampler),
                    },
                ],
            });
            self.cover = Some((cover.clone(), bind_group));
        }
        let shape = (size, self.pacer.supersample);
        let current = |t: &Targets| (t.size, t.supersample) == shape;
        if !self.targets.as_ref().is_some_and(current) {
            // Free the old targets before allocating their replacements.
            self.targets = None;
            self.targets = Some(Targets::new(
                &self.device,
                &self.composite_layout,
                &self.globals,
                shape,
            ));
        }
        let (Some((_, cover)), Some(targets)) = (&self.cover, &self.targets) else {
            return Err("render targets are missing".into());
        };

        self.queue.write_buffer(
            &self.globals,
            0,
            bytemuck::cast_slice(&global_floats(scene, view, shape)),
        );
        let mut encoder = self.device.create_command_encoder(&Default::default());
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("art3d object"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &targets.color,
                    depth_slice: None,
                    resolve_target: Some(&targets.resolved),
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                        store: wgpu::StoreOp::Discard,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &targets.depth,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(1.0),
                        store: wgpu::StoreOp::Discard,
                    }),
                    stencil_ops: None,
                }),
                ..Default::default()
            });
            pass.set_bind_group(0, cover, &[]);
            pass.set_vertex_buffer(0, gpu_mesh.vertices.slice(..));
            pass.set_index_buffer(gpu_mesh.indices.slice(..), wgpu::IndexFormat::Uint32);
            pass.set_pipeline(&self.opaque);
            pass.draw_indexed(0..gpu_mesh.opaque, 0, 0..1);
            if gpu_mesh.total > gpu_mesh.opaque {
                // Inner walls first, so the outer gloss lands on top of them.
                for pipeline in [&self.glass_far, &self.glass_near] {
                    pass.set_pipeline(pipeline);
                    pass.draw_indexed(gpu_mesh.opaque..gpu_mesh.total, 0, 0..1);
                }
            }
        }
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("art3d composite"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &targets.output_view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                ..Default::default()
            });
            pass.set_bind_group(0, &targets.composite, &[]);
            pass.set_pipeline(&self.composite);
            pass.draw(0..3, 0..1);
        }
        encoder.copy_texture_to_buffer(
            targets.output.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &targets.staging,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(size * 4),
                    rows_per_image: None,
                },
            },
            targets.output.size(),
        );
        let submission = self.queue.submit([encoder.finish()]);

        let (tx, mapped) = mpsc::channel();
        targets
            .staging
            .map_async(wgpu::MapMode::Read, .., move |result| {
                let _ = tx.send(result);
            });
        self.device
            .poll(wgpu::PollType::Wait {
                submission_index: Some(submission),
                timeout: Some(WAIT),
            })
            .map_err(|e| format!("waiting for the GPU: {e}"))?;
        mapped
            .recv_timeout(WAIT)
            .map_err(|_| "the GPU did not return the frame".to_string())?
            .map_err(|e| format!("reading the frame: {e}"))?;
        let pixels = targets
            .staging
            .get_mapped_range(..)
            .map(|view| view.to_vec())
            .map_err(|e| format!("reading the frame: {e}"))?;
        targets.staging.unmap();
        self.check()?;
        // First frames pay for uploads and allocations; they say nothing.
        if warm && self.pacer.observe(started.elapsed()) {
            log::info!("3D song art: {} is slow, supersampling off", self.name);
        }
        Ok(pixels)
    }
}

impl Targets {
    fn new(
        device: &wgpu::Device,
        layout: &wgpu::BindGroupLayout,
        globals: &wgpu::Buffer,
        (size, supersample): (u32, u32),
    ) -> Self {
        // Rows must be a multiple of COPY_BYTES_PER_ROW_ALIGNMENT to read back.
        debug_assert!((size * 4).is_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT));
        let texture = |label, size, format, sample_count, usage| {
            device.create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size: square(size),
                mip_level_count: 1,
                sample_count,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage: usage | wgpu::TextureUsages::RENDER_ATTACHMENT,
                view_formats: &[],
            })
        };
        let view = |t: &wgpu::Texture| t.create_view(&Default::default());
        // Never leave tile memory on GPUs that have it.
        let fine = size * supersample;
        let transient = wgpu::TextureUsages::TRANSIENT_ATTACHMENT;
        let color = texture("art3d color", fine, COLOR, SAMPLES, transient);
        let depth = texture("art3d depth", fine, DEPTH, SAMPLES, transient);
        let sampled = wgpu::TextureUsages::TEXTURE_BINDING;
        let resolved = view(&texture("art3d resolved", fine, COLOR, 1, sampled));
        let output = texture(
            "art3d output",
            size,
            OUTPUT,
            1,
            wgpu::TextureUsages::COPY_SRC,
        );
        let composite = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("art3d composite"),
            layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: globals.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::TextureView(&resolved),
                },
            ],
        });
        let staging = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("art3d readback"),
            size: u64::from(size) * u64::from(size) * 4,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        Self {
            size,
            supersample,
            color: view(&color),
            depth: view(&depth),
            resolved,
            output_view: view(&output),
            output,
            composite,
            staging,
        }
    }
}

fn square(size: u32) -> wgpu::Extent3d {
    wgpu::Extent3d {
        width: size,
        height: size,
        depth_or_array_layers: 1,
    }
}

fn record(slot: &Mutex<Option<String>>, message: String) {
    slot.lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get_or_insert(message);
}

fn upload_mesh(device: &wgpu::Device, mesh: &Mesh) -> GpuMesh {
    let mut floats = Vec::with_capacity(mesh.vertices.len() * VERTEX_FLOATS);
    for v in &mesh.vertices {
        floats.extend(vertex_floats(v));
    }
    let mut indices = mesh.opaque.clone();
    indices.extend(&mesh.glass);
    GpuMesh {
        vertices: device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("art3d vertices"),
            contents: bytemuck::cast_slice(&floats),
            usage: wgpu::BufferUsages::VERTEX,
        }),
        indices: device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("art3d indices"),
            contents: bytemuck::cast_slice(&indices),
            usage: wgpu::BufferUsages::INDEX,
        }),
        opaque: mesh.opaque.len() as u32,
        total: indices.len() as u32,
    }
}

fn vertex_floats(v: &Vertex) -> [f32; VERTEX_FLOATS] {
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

fn upload_cover(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    cover: &CoverTexture,
) -> wgpu::TextureView {
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("art3d cover"),
        size: square(cover.size()),
        mip_level_count: cover.levels().len() as u32,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        // Sampling decodes to linear light in hardware, before filtering.
        format: wgpu::TextureFormat::Rgba8UnormSrgb,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    for (i, level) in cover.levels().iter().enumerate() {
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                mip_level: i as u32,
                ..texture.as_image_copy()
            },
            &level.rgba,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(level.size * 4),
                rows_per_image: None,
            },
            square(level.size),
        );
    }
    texture.create_view(&Default::default())
}

/// Uniform block, in the layout of `Globals` in `art3d.wgsl`.
fn global_floats(
    scene: &RenderScene,
    view: &View,
    (size, supersample): (u32, u32),
) -> [f32; GLOBAL_FLOATS] {
    use super::math::srgb_to_linear;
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
    #[test]
    fn shader_validates_and_matches_the_uniform_layout() {
        use wgpu::naga;
        let module = naga::front::wgsl::parse_str(include_str!("art3d.wgsl")).expect("parses");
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

    #[test]
    fn a_slow_gpu_loses_supersampling_but_a_hiccup_does_not() {
        let (slow, fast) = (Duration::from_millis(20), Duration::from_millis(4));
        let mut pacer = Pacer::new();
        for _ in 0..50 {
            assert!(!pacer.observe(slow));
            assert!(!pacer.observe(fast));
        }
        assert_eq!(pacer.supersample, 2);
        let tipped = (0..Pacer::PATIENCE).filter(|_| pacer.observe(slow)).count();
        assert_eq!((tipped, pacer.supersample), (1, 1));
        assert!(!pacer.observe(slow));
    }
}
