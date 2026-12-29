//! Draws decoded NV12 frames: upload two planes each, convert to RGB in the shader, mix, then show.
use crate::playback::{Errors, Layers};
use crate::sync::Locked;
use eframe::{egui, egui_wgpu, wgpu};
use one_media::{Frame, Placement, place};
use std::pin::pin;
use std::sync::Arc;
use std::task::{Context, Poll, Waker};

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

/// Puts the mixed layers on the screen.
const SHOW: &str = r#"
@group(0) @binding(0) var mixed: texture_2d<f32>;
@group(0) @binding(1) var samp: sampler;
struct V { @builtin(position) pos: vec4f, @location(0) uv: vec2f };
@vertex fn vs(@builtin(vertex_index) i: u32) -> V {
    let uv = vec2f(f32(i & 1u), f32(i >> 1u));
    return V(vec4f(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0, 0.0, 1.0), uv);
}
@fragment fn fs(v: V) -> @location(0) vec4f { return textureSample(mixed, samp, v.uv); }
"#;

/// Layers are mixed in this first: it holds what is past black and white, which the screen would clip
/// layer by layer and the export clips only once.
const MIXING: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;

const UNIFORM: usize = 4 + 4 * 4; // floats: color, then four corners

fn pipeline(
    device: &wgpu::Device,
    shader: &str,
    target: wgpu::TextureFormat,
    blend: wgpu::BlendState,
) -> wgpu::RenderPipeline {
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: None,
        source: wgpu::ShaderSource::Wgsl(shader.into()),
    });
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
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
                blend: Some(blend),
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
    })
}

/// What `make` makes of `bytes` bytes, or None when there is no memory for it, which would end the program otherwise.
fn if_room<T>(device: &wgpu::Device, bytes: usize, make: impl FnOnce() -> T) -> Option<T> {
    one_media::leave_some(bytes).ok()?;
    let scope = device.push_error_scope(wgpu::ErrorFilter::OutOfMemory);
    let made = make();
    // Ready at once on a native device.
    let error = pin!(scope.pop()).poll(&mut Context::from_waker(Waker::noop()));
    matches!(error, Poll::Ready(None)).then_some(made)
}

/// Copies a plane of `f` to the `width` x `height` texture made for it. Not by `Queue::write_texture`: a large picture
/// that it has no memory for is the end of the device.
fn send(
    device: &wgpu::Device,
    encoder: &mut wgpu::CommandEncoder,
    f: &Frame,
    plane: usize,
    texture: &wgpu::Texture,
) -> Option<()> {
    let (width, height) = (texture.width() as usize * (plane + 1), texture.height() as usize);
    let row = width.next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT as usize);
    let buffer = if_room(device, row * height, || {
        device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: (row * height) as u64,
            usage: wgpu::BufferUsages::MAP_WRITE | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: true,
        })
    })?;
    let mut to = buffer.get_mapped_range_mut(..).expect("mapped when it was made");
    for (y, line) in f.nv12.data(plane).chunks(f.nv12.stride(plane)).take(height).enumerate() {
        to.slice(y * row..y * row + width).copy_from_slice(&line[..width]);
    }
    drop(to);
    buffer.unmap();
    let from = wgpu::TexelCopyBufferInfo {
        buffer: &buffer,
        layout: wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(row as u32),
            rows_per_image: None,
        },
    };
    encoder.copy_buffer_to_texture(from, texture.as_image_copy(), texture.size());
    Some(())
}

/// The textures and values of one layer.
struct Planes {
    size: (u32, u32),
    y: wgpu::Texture,
    uv: wgpu::Texture,
    uniform: wgpu::Buffer,
    bind: wgpu::BindGroup,
    uploaded: Option<Arc<Frame>>,
}

/// Where the layers are mixed, as large as the preview on the screen.
struct Mixed {
    size: (u32, u32),
    view: wgpu::TextureView,
    bind: wgpu::BindGroup,
}

pub struct Nv12 {
    pipeline: wgpu::RenderPipeline,
    show: wgpu::RenderPipeline,
    sampler: wgpu::Sampler,
    layers: Vec<Planes>,
    mixed: Option<Mixed>,
}

impl Nv12 {
    pub fn new(device: &wgpu::Device, target: wgpu::TextureFormat) -> Self {
        // The screen gets what was mixed over black, its colour already multiplied by its opacity.
        let pipeline_mix = pipeline(device, SHADER, MIXING, wgpu::BlendState::ALPHA_BLENDING);
        let show = pipeline(device, SHOW, target, wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING);
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        Self {
            pipeline: pipeline_mix,
            show,
            sampler,
            layers: Vec::new(),
            mixed: None,
        }
    }

    fn planes(&self, device: &wgpu::Device, size: (u32, u32)) -> Option<Planes> {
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
        let half = (size.0.div_ceil(2), size.1.div_ceil(2));
        let pixels = size.0 as usize * size.1 as usize;
        let y = if_room(device, pixels, || texture(size, wgpu::TextureFormat::R8Unorm))?;
        let uv = if_room(device, pixels / 2, || texture(half, wgpu::TextureFormat::Rg8Unorm))?;
        let (y_view, uv_view) = (y.create_view(&Default::default()), uv.create_view(&Default::default()));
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
                    resource: wgpu::BindingResource::TextureView(&y_view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&uv_view),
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
        Some(Planes {
            size,
            y,
            uv,
            uniform,
            bind,
            uploaded: None,
        })
    }

    /// None when there is no memory for them.
    fn upload(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        layers: &[Layer],
        canvas: [f32; 2],
    ) -> Option<()> {
        // The textures and the last frame of a layer that is gone go with it.
        self.layers.truncate(layers.len());
        for (i, (f, placement, opacity)) in layers.iter().enumerate() {
            let size = (f.nv12.width(), f.nv12.height());
            if self.layers.get(i).is_none_or(|p| p.size != size) {
                let planes = self.planes(device, size)?;
                if i < self.layers.len() {
                    self.layers[i] = planes;
                } else {
                    self.layers.push(planes);
                }
            }
            let p = &mut self.layers[i];
            if p.uploaded.as_ref().is_none_or(|u| !Arc::ptr_eq(u, f)) {
                send(device, encoder, f, 0, &p.y)?;
                send(device, encoder, f, 1, &p.uv)?;
                p.uploaded = Some(f.clone());
            }
            let mut values = [0.0f32; UNIFORM];
            (values[0], values[1]) = (f.colour.bt709 as u32 as f32, f.colour.full_range as u32 as f32);
            values[2] = *opacity;
            for (corner, (at, uv)) in values[4..].chunks_mut(4).zip(placement.corners()) {
                corner.copy_from_slice(&[at[0] / canvas[0], at[1] / canvas[1], uv[0], uv[1]]);
            }
            queue.write_buffer(&p.uniform, 0, &values.map(f32::to_ne_bytes).concat());
        }
        Some(())
    }

    fn mixed(&self, device: &wgpu::Device, size: (u32, u32)) -> Mixed {
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: None,
            size: wgpu::Extent3d {
                width: size.0,
                height: size.1,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: MIXING,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
        });
        let view = texture.create_view(&Default::default());
        let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &self.show.get_bind_group_layout(0),
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&self.sampler),
                },
            ],
        });
        Mixed { size, view, bind }
    }

    /// Uploads the layers and mixes them, `pixels` large. `draw` then shows the result, which is black when this is
    /// false: there is no memory for them.
    fn prepare(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        layers: &[Layer],
        canvas: [f32; 2],
        pixels: (u32, u32),
    ) -> bool {
        let fits = self.upload(device, queue, encoder, layers, canvas).is_some();
        if !fits {
            self.layers.clear();
        }
        if self.mixed.as_ref().is_none_or(|m| m.size != pixels) {
            self.mixed = Some(self.mixed(device, pixels));
        }
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &self.mixed.as_ref().unwrap().view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                    store: wgpu::StoreOp::Store,
                },
            })],
            ..Default::default()
        });
        pass.set_pipeline(&self.pipeline);
        for p in &self.layers {
            pass.set_bind_group(0, &p.bind, &[]);
            pass.draw(0..4, 0..1);
        }
        fits
    }

    fn draw(&self, pass: &mut wgpu::RenderPass<'_>) {
        if let Some(mixed) = &self.mixed {
            pass.set_pipeline(&self.show);
            pass.set_bind_group(0, &mixed.bind, &[]);
            pass.draw(0..4, 0..1);
        }
    }
}

type Layer = (Arc<Frame>, Placement, f32);

struct Paint {
    rect: egui::Rect,
    layers: Vec<Layer>,
    canvas: [f32; 2],
    errors: Errors,
}

impl egui_wgpu::CallbackTrait for Paint {
    fn prepare(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        screen: &egui_wgpu::ScreenDescriptor,
        encoder: &mut wgpu::CommandEncoder,
        res: &mut egui_wgpu::CallbackResources,
    ) -> Vec<wgpu::CommandBuffer> {
        // The pixels egui-wgpu will give `paint`.
        let viewport = egui::PaintCallbackInfo {
            viewport: self.rect,
            clip_rect: self.rect,
            pixels_per_point: screen.pixels_per_point,
            screen_size_px: screen.size_in_pixels,
        }
        .viewport_in_pixels();
        let pixels = (viewport.width_px.max(1) as u32, viewport.height_px.max(1) as u32);
        let nv12 = res.get_mut::<Nv12>().unwrap();
        if !nv12.prepare(device, queue, encoder, &self.layers, self.canvas, pixels) {
            *self.errors.locked() = Some("화면 표시 실패: 메모리가 부족합니다".to_owned());
        }
        Vec::new()
    }

    fn paint(
        &self,
        _: egui::PaintCallbackInfo,
        pass: &mut wgpu::RenderPass<'static>,
        res: &egui_wgpu::CallbackResources,
    ) {
        res.get::<Nv12>().unwrap().draw(pass);
    }
}

/// Draws the layers into `rect`, which shows a canvas of `size` pixels. Placement matches the export.
pub fn paint(painter: &egui::Painter, rect: egui::Rect, size: (u32, u32), layers: Layers, errors: Errors) {
    let layers = layers
        .into_iter()
        .map(|(f, t, opacity)| {
            let placement = place((f.nv12.width(), f.nv12.height()), f.turn, size, &t);
            (f, placement, opacity)
        })
        .collect();
    let paint = Paint {
        rect,
        layers,
        canvas: [size.0 as f32, size.1 as f32],
        errors,
    };
    painter.add(egui_wgpu::Callback::new_paint_callback(rect, paint));
}

/// The preview is drawn by the shader and the export on the CPU: they must show the same picture.
#[cfg(test)]
#[path = "tests/gpu.rs"]
mod tests;
