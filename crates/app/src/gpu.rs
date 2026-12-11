//! Draws a decoded NV12 frame: upload two planes, convert to RGB in the shader.
use crate::playback::Layers;
use eframe::{egui, egui_wgpu, wgpu};
use one_media::{Frame, Placement, place};
use std::sync::Arc;

const SHADER: &str = r#"
@group(0) @binding(0) var y_tex: texture_2d<f32>;
@group(0) @binding(1) var uv_tex: texture_2d<f32>;
@group(0) @binding(2) var samp: sampler;
struct U { color: vec4f, corners: array<vec4f, 4> }; // color: x BT.709, y full range, z opacity; corner: position, texture
@group(0) @binding(3) var<uniform> u: U;
struct V { @builtin(position) pos: vec4f, @location(0) uv: vec2f };
@vertex fn vs(@builtin(vertex_index) i: u32) -> V {
    let c = u.corners[i];
    return V(vec4f(c.x * 2.0 - 1.0, 1.0 - c.y * 2.0, 0.0, 1.0), c.zw);
}
@fragment fn fs(v: V) -> @location(0) vec4f {
    var y = textureSample(y_tex, samp, v.uv).r;
    var c = textureSample(uv_tex, samp, v.uv).rg - 128.0 / 255.0;
    if (u.color.y < 0.5) {
        y = (y - 16.0 / 255.0) * 255.0 / 219.0;
        c = c * 255.0 / 224.0;
    }
    let k = select(vec4f(1.402, 0.344136, 0.714136, 1.772), vec4f(1.5748, 0.187324, 0.468124, 1.8556), u.color.x > 0.5);
    return vec4f(y + k.x * c.y, y - k.y * c.x - k.z * c.y, y + k.w * c.x, u.color.z);
}
"#;

const UNIFORM: usize = 4 + 4 * 4; // floats: color, then four corners

/// The textures and values of one layer.
struct Planes {
    size: (u32, u32),
    y: wgpu::Texture,
    uv: wgpu::Texture,
    uniform: wgpu::Buffer,
    bind: wgpu::BindGroup,
    uploaded: Option<Arc<Frame>>,
}

pub struct Nv12 {
    pipeline: wgpu::RenderPipeline,
    sampler: wgpu::Sampler,
    layers: Vec<Planes>,
    shown: usize,
}

impl Nv12 {
    pub fn new(device: &wgpu::Device, target: wgpu::TextureFormat) -> Self {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: None,
            source: wgpu::ShaderSource::Wgsl(SHADER.into()),
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: None,
            layout: None,
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("vs"),
                buffers: &[],
                compilation_options: Default::default(),
            },
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some("fs"),
                targets: &[Some(wgpu::ColorTargetState {
                    format: target,
                    blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
                compilation_options: Default::default(),
            }),
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleStrip,
                ..Default::default()
            },
            depth_stencil: None,
            multisample: Default::default(),
            multiview_mask: None,
            cache: None,
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        Self {
            pipeline,
            sampler,
            layers: Vec::new(),
            shown: 0,
        }
    }

    fn planes(&self, device: &wgpu::Device, size: (u32, u32)) -> Planes {
        let texture = |(width, height): (u32, u32), format| {
            device.create_texture(&wgpu::TextureDescriptor {
                label: None,
                size: wgpu::Extent3d {
                    width,
                    height,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            })
        };
        let y = texture(size, wgpu::TextureFormat::R8Unorm);
        let uv = texture((size.0.div_ceil(2), size.1.div_ceil(2)), wgpu::TextureFormat::Rg8Unorm);
        let (yv, uvv) = (y.create_view(&Default::default()), uv.create_view(&Default::default()));
        let uniform = device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: (UNIFORM * 4) as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &self.pipeline.get_bind_group_layout(0),
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&yv),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&uvv),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::Sampler(&self.sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: uniform.as_entire_binding(),
                },
            ],
        });
        Planes {
            size,
            y,
            uv,
            uniform,
            bind,
            uploaded: None,
        }
    }

    fn upload(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, layers: &[Layer], canvas: [f32; 2]) {
        self.shown = layers.len();
        for (i, (f, placement, opacity)) in layers.iter().enumerate() {
            let size = (f.nv12.width(), f.nv12.height());
            if self.layers.get(i).is_none_or(|p| p.size != size) {
                let planes = self.planes(device, size);
                if i < self.layers.len() {
                    self.layers[i] = planes;
                } else {
                    self.layers.push(planes);
                }
            }
            let p = &mut self.layers[i];
            if p.uploaded.as_ref().is_none_or(|u| !Arc::ptr_eq(u, f)) {
                let chroma = (size.0.div_ceil(2), size.1.div_ceil(2));
                for (plane, texture, (width, height)) in [(0, &p.y, size), (1, &p.uv, chroma)] {
                    queue.write_texture(
                        texture.as_image_copy(),
                        f.nv12.data(plane),
                        wgpu::TexelCopyBufferLayout {
                            offset: 0,
                            bytes_per_row: Some(f.nv12.stride(plane) as u32),
                            rows_per_image: None,
                        },
                        wgpu::Extent3d {
                            width,
                            height,
                            depth_or_array_layers: 1,
                        },
                    );
                }
                p.uploaded = Some(f.clone());
            }
            let mut values = [0.0f32; UNIFORM];
            (values[0], values[1]) = (f.bt709 as u32 as f32, f.full_range as u32 as f32);
            values[2] = *opacity;
            for (corner, (at, uv)) in values[4..].chunks_mut(4).zip(placement.corners()) {
                corner.copy_from_slice(&[at[0] / canvas[0], at[1] / canvas[1], uv[0], uv[1]]);
            }
            queue.write_buffer(&p.uniform, 0, &values.map(f32::to_ne_bytes).concat());
        }
    }
}

type Layer = (Arc<Frame>, Placement, f32);

struct Paint {
    layers: Vec<Layer>,
    canvas: [f32; 2],
}

impl egui_wgpu::CallbackTrait for Paint {
    fn prepare(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        _: &egui_wgpu::ScreenDescriptor,
        _: &mut wgpu::CommandEncoder,
        res: &mut egui_wgpu::CallbackResources,
    ) -> Vec<wgpu::CommandBuffer> {
        res.get_mut::<Nv12>()
            .unwrap()
            .upload(device, queue, &self.layers, self.canvas);
        Vec::new()
    }

    fn paint(
        &self,
        _: egui::PaintCallbackInfo,
        pass: &mut wgpu::RenderPass<'static>,
        res: &egui_wgpu::CallbackResources,
    ) {
        let nv12 = res.get::<Nv12>().unwrap();
        pass.set_pipeline(&nv12.pipeline);
        for p in nv12.layers.iter().take(nv12.shown) {
            pass.set_bind_group(0, &p.bind, &[]);
            pass.draw(0..4, 0..1);
        }
    }
}

/// Draws the layers into `rect`, which shows a canvas of `size` pixels. Placement matches the export.
pub fn paint(painter: &egui::Painter, rect: egui::Rect, size: (u32, u32), layers: Layers) {
    let layers = layers
        .into_iter()
        .map(|(f, t, opacity)| {
            let placement = place((f.nv12.width(), f.nv12.height()), f.turn, size, &t);
            (f, placement, opacity)
        })
        .collect();
    let paint = Paint {
        layers,
        canvas: [size.0 as f32, size.1 as f32],
    };
    painter.add(egui_wgpu::Callback::new_paint_callback(rect, paint));
}
