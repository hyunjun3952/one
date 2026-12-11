//! Draws a decoded NV12 frame: upload two planes, convert to RGB in the shader.
use eframe::{egui, egui_wgpu, wgpu};
use one_media::Frame;
use std::sync::Arc;

const SHADER: &str = r#"
@group(0) @binding(0) var y_tex: texture_2d<f32>;
@group(0) @binding(1) var uv_tex: texture_2d<f32>;
@group(0) @binding(2) var samp: sampler;
@group(0) @binding(3) var<uniform> color: vec4f; // x: BT.709, y: full range
struct V { @builtin(position) pos: vec4f, @location(0) uv: vec2f };
@vertex fn vs(@builtin(vertex_index) i: u32) -> V {
    let uv = vec2f(f32((i << 1u) & 2u), f32(i & 2u));
    return V(vec4f(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0, 0.0, 1.0), uv);
}
@fragment fn fs(v: V) -> @location(0) vec4f {
    var y = textureSample(y_tex, samp, v.uv).r;
    var c = textureSample(uv_tex, samp, v.uv).rg - 128.0 / 255.0;
    if (color.y < 0.5) {
        y = (y - 16.0 / 255.0) * 255.0 / 219.0;
        c = c * 255.0 / 224.0;
    }
    let k = select(vec4f(1.402, 0.344136, 0.714136, 1.772), vec4f(1.5748, 0.187324, 0.468124, 1.8556), color.x > 0.5);
    return vec4f(y + k.x * c.y, y - k.y * c.x - k.z * c.y, y + k.w * c.x, 1.0);
}
"#;

struct Planes {
    size: (u32, u32),
    y: wgpu::Texture,
    uv: wgpu::Texture,
    bind: wgpu::BindGroup,
}

pub struct Nv12 {
    pipeline: wgpu::RenderPipeline,
    sampler: wgpu::Sampler,
    color: wgpu::Buffer,
    planes: Option<Planes>,
    uploaded: Option<Arc<Frame>>,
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
                targets: &[Some(target.into())],
                compilation_options: Default::default(),
            }),
            primitive: Default::default(),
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
        let color = device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: 16,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        Self {
            pipeline,
            sampler,
            color,
            planes: None,
            uploaded: None,
        }
    }

    fn upload(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, f: &Arc<Frame>) {
        if self.uploaded.as_ref().is_some_and(|u| Arc::ptr_eq(u, f)) {
            return;
        }
        let size = (f.nv12.width(), f.nv12.height());
        let chroma = (size.0.div_ceil(2), size.1.div_ceil(2));
        if self.planes.as_ref().is_none_or(|p| p.size != size) {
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
            let uv = texture(chroma, wgpu::TextureFormat::Rg8Unorm);
            let (yv, uvv) = (y.create_view(&Default::default()), uv.create_view(&Default::default()));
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
                        resource: self.color.as_entire_binding(),
                    },
                ],
            });
            self.planes = Some(Planes { size, y, uv, bind });
        }
        let p = self.planes.as_ref().unwrap();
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
        let flags = [f.bt709 as u32 as f32, f.full_range as u32 as f32, 0.0, 0.0];
        queue.write_buffer(&self.color, 0, &flags.map(f32::to_ne_bytes).concat());
        self.uploaded = Some(f.clone());
    }
}

struct Paint(Arc<Frame>);

impl egui_wgpu::CallbackTrait for Paint {
    fn prepare(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        _: &egui_wgpu::ScreenDescriptor,
        _: &mut wgpu::CommandEncoder,
        res: &mut egui_wgpu::CallbackResources,
    ) -> Vec<wgpu::CommandBuffer> {
        res.get_mut::<Nv12>().unwrap().upload(device, queue, &self.0);
        Vec::new()
    }

    fn paint(
        &self,
        _: egui::PaintCallbackInfo,
        pass: &mut wgpu::RenderPass<'static>,
        res: &egui_wgpu::CallbackResources,
    ) {
        let nv12 = res.get::<Nv12>().unwrap();
        if let Some(p) = &nv12.planes {
            pass.set_pipeline(&nv12.pipeline);
            pass.set_bind_group(0, &p.bind, &[]);
            pass.draw(0..3, 0..1);
        }
    }
}

pub fn paint(painter: &egui::Painter, rect: egui::Rect, frame: Arc<Frame>) {
    painter.add(egui_wgpu::Callback::new_paint_callback(rect, Paint(frame)));
}
