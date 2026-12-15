//! Draws decoded NV12 frames: upload two planes each, convert to RGB in the shader, mix, then show.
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
    shown: usize,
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
            shown: 0,
            mixed: None,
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
            (values[0], values[1]) = (f.colour.bt709 as u32 as f32, f.colour.full_range as u32 as f32);
            values[2] = *opacity;
            for (corner, (at, uv)) in values[4..].chunks_mut(4).zip(placement.corners()) {
                corner.copy_from_slice(&[at[0] / canvas[0], at[1] / canvas[1], uv[0], uv[1]]);
            }
            queue.write_buffer(&p.uniform, 0, &values.map(f32::to_ne_bytes).concat());
        }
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

    /// Uploads the layers and mixes them, `pixels` large. `draw` then shows the result.
    fn prepare(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        layers: &[Layer],
        canvas: [f32; 2],
        pixels: (u32, u32),
    ) {
        self.upload(device, queue, layers, canvas);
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
        for p in self.layers.iter().take(self.shown) {
            pass.set_bind_group(0, &p.bind, &[]);
            pass.draw(0..4, 0..1);
        }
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
        res.get_mut::<Nv12>()
            .unwrap()
            .prepare(device, queue, encoder, &self.layers, self.canvas, pixels);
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
pub fn paint(painter: &egui::Painter, rect: egui::Rect, size: (u32, u32), layers: Layers) {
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
    };
    painter.add(egui_wgpu::Callback::new_paint_callback(rect, paint));
}

/// The preview is drawn by the shader and the export on the CPU: they must show the same picture.
#[cfg(test)]
mod tests {
    use super::*;
    use one_core::Transform;
    use one_media::Colour;
    use one_media::{Canvas, rgb};

    const SIZE: (u32, u32) = (64, 36);

    /// The futures of a native device are ready at once.
    fn wait<T>(future: impl std::future::Future<Output = T>) -> T {
        let mut future = std::pin::pin!(future);
        let mut context = std::task::Context::from_waker(std::task::Waker::noop());
        loop {
            if let std::task::Poll::Ready(value) = future.as_mut().poll(&mut context) {
                return value;
            }
            std::thread::yield_now();
        }
    }

    struct Gpu {
        device: wgpu::Device,
        queue: wgpu::Queue,
        nv12: Nv12,
    }

    impl Gpu {
        fn new() -> Self {
            let instance = wgpu::Instance::default();
            let adapter = wait(instance.request_adapter(&Default::default())).expect("a GPU");
            let (device, queue) = wait(adapter.request_device(&Default::default())).unwrap();
            let nv12 = Nv12::new(&device, wgpu::TextureFormat::Rgba8Unorm);
            Self { device, queue, nv12 }
        }

        /// What the preview shows of these layers on a black canvas, as RGBA.
        fn show(&mut self, layers: &[Layer]) -> Vec<u8> {
            let canvas = [SIZE.0 as f32, SIZE.1 as f32];

            let size = wgpu::Extent3d {
                width: SIZE.0,
                height: SIZE.1,
                depth_or_array_layers: 1,
            };
            let target = self.device.create_texture(&wgpu::TextureDescriptor {
                label: None,
                size,
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba8Unorm,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
                view_formats: &[],
            });
            // A row of 64 pixels is the 256 bytes a copy asks for.
            let bytes = u64::from(SIZE.0 * SIZE.1 * 4);
            let buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
                label: None,
                size: bytes,
                usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                mapped_at_creation: false,
            });
            let view = target.create_view(&Default::default());
            let mut encoder = self.device.create_command_encoder(&Default::default());
            self.nv12
                .prepare(&self.device, &self.queue, &mut encoder, layers, canvas, SIZE);
            {
                let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &view,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    ..Default::default()
                });
                self.nv12.draw(&mut pass);
            }
            let layout = wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(SIZE.0 * 4),
                rows_per_image: None,
            };
            let to = wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout,
            };
            encoder.copy_texture_to_buffer(target.as_image_copy(), to, size);
            self.queue.submit([encoder.finish()]);
            buffer.map_async(wgpu::MapMode::Read, .., |r| r.unwrap());
            self.device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
            buffer.get_mapped_range(..).unwrap().to_vec()
        }
    }

    /// Four patches of different colour, one in each quarter, so that a picture turned or flipped shows.
    fn frame(colour: Colour, turn: u8) -> Arc<Frame> {
        // Colours RGB can hold.
        let patches = [[60, 110, 150], [180, 150, 110], [120, 110, 110], [150, 140, 160]];
        picture(patches, colour, turn)
    }

    /// `frame` with the Y, U and V of each quarter given.
    fn picture(patches: [[u8; 3]; 4], colour: Colour, turn: u8) -> Arc<Frame> {
        let mut nv12 = Canvas::new(SIZE, colour).compose(&[]).unwrap();
        let patch = |x: usize, y: usize| patches[usize::from(x >= 32) + 2 * usize::from(y >= 18)];
        let (luma, chroma) = (nv12.stride(0), nv12.stride(1));
        for y in 0..SIZE.1 as usize {
            for x in 0..SIZE.0 as usize {
                nv12.data_mut(0)[y * luma + x] = patch(x, y)[0];
            }
        }
        for y in 0..SIZE.1 as usize / 2 {
            for x in 0..SIZE.0 as usize / 2 {
                let [_, u, v] = patch(x * 2, y * 2);
                nv12.data_mut(1)[y * chroma + x * 2..][..2].copy_from_slice(&[u, v]);
            }
        }
        Arc::new(Frame {
            pts: 0,
            nv12,
            colour,
            turn,
            alpha: None,
        })
    }

    /// Compares the two at points away from the edges of the patches, where filtering differs.
    fn same(gpu: &mut Gpu, layers: &[(Arc<Frame>, Transform, f32)], points: &[(usize, usize)], what: &str) {
        let placed: Vec<Layer> = layers
            .iter()
            .map(|(f, t, o)| {
                let placement = place((f.nv12.width(), f.nv12.height()), f.turn, SIZE, t);
                (f.clone(), placement, *o)
            })
            .collect();
        let shown = gpu.show(&placed);
        let drawn: Vec<(&Frame, Transform, f32)> = layers.iter().map(|(f, t, o)| (&**f, *t, *o)).collect();
        let colour = layers[0].0.colour;
        let exported = Canvas::new(SIZE, colour).compose(&drawn).unwrap();
        let exported = rgb(&exported, colour);
        for &(x, y) in points {
            let i = y * SIZE.0 as usize + x;
            let (a, b) = (&shown[i * 4..][..3], &exported[i * 3..][..3]);
            let off = a.iter().zip(b).map(|(a, b)| a.abs_diff(*b)).max().unwrap();
            assert!(off <= 4, "{what} at {x},{y}: preview {a:?}, export {b:?}");
        }
    }

    /// The middle of each quarter of the canvas, and near its corners.
    const POINTS: [(usize, usize); 8] = [(16, 9), (48, 9), (16, 27), (48, 27), (2, 2), (61, 2), (2, 33), (61, 33)];

    #[test]
    fn the_preview_shows_the_colours_and_places_of_the_export() {
        let mut gpu = Gpu::new();
        let still = Transform::default();
        for bt709 in [false, true] {
            for full in [false, true] {
                let what = format!("bt709 {bt709}, full range {full}");
                same(
                    &mut gpu,
                    &[(
                        frame(
                            Colour {
                                bt709,
                                full_range: full,
                            },
                            0,
                        ),
                        still,
                        1.0,
                    )],
                    &POINTS,
                    &what,
                );
            }
        }
        same(
            &mut gpu,
            &[(
                frame(
                    Colour {
                        bt709: true,
                        full_range: false,
                    },
                    2,
                ),
                still,
                1.0,
            )],
            &POINTS,
            "turned 2",
        );
        // On its side the picture is a narrow strip in the middle; the last two points are beside it.
        let strip = [(27, 9), (37, 9), (27, 27), (37, 27), (8, 18), (56, 18)];
        for turn in [1, 3] {
            let what = format!("turned {turn}");
            same(
                &mut gpu,
                &[(
                    frame(
                        Colour {
                            bt709: true,
                            full_range: false,
                        },
                        turn,
                    ),
                    still,
                    1.0,
                )],
                &strip,
                &what,
            );
        }
        // Half size, up and to the right; the last two points are where it was.
        let moved = Transform {
            scale: 0.5,
            x: 0.25,
            y: -0.25,
            ..still
        };
        let inside = [(40, 4), (56, 4), (40, 13), (56, 13), (16, 9), (16, 27)];
        same(
            &mut gpu,
            &[(
                frame(
                    Colour {
                        bt709: true,
                        full_range: false,
                    },
                    0,
                ),
                moved,
                1.0,
            )],
            &inside,
            "moved",
        );
        // A quarter cut from the left and the top; the last two points are in what was cut.
        let cropped = Transform {
            crop: [0.25, 0.25, 0.0, 0.0],
            ..still
        };
        let left = [(24, 13), (48, 13), (24, 27), (48, 27), (4, 4), (8, 27)];
        same(
            &mut gpu,
            &[(
                frame(
                    Colour {
                        bt709: true,
                        full_range: false,
                    },
                    0,
                ),
                cropped,
                1.0,
            )],
            &left,
            "cropped",
        );
        let turned = Transform { rotate: 180.0, ..still };
        same(
            &mut gpu,
            &[(
                frame(
                    Colour {
                        bt709: true,
                        full_range: false,
                    },
                    0,
                ),
                turned,
                1.0,
            )],
            &POINTS,
            "rotated",
        );
        // A second layer, half seen through, over the first.
        let small = Transform { scale: 0.5, ..still };
        let layers = [
            (
                frame(
                    Colour {
                        bt709: true,
                        full_range: false,
                    },
                    0,
                ),
                still,
                1.0,
            ),
            (
                frame(
                    Colour {
                        bt709: true,
                        full_range: false,
                    },
                    2,
                ),
                small,
                0.5,
            ),
        ];
        same(
            &mut gpu,
            &layers,
            &[(24, 14), (40, 14), (24, 22), (40, 22), (2, 2)],
            "blended",
        );
    }

    /// Super-white and colours outside RGB are clipped once, after the layers are mixed, as in the export.
    #[test]
    fn a_layer_seen_through_keeps_what_is_brighter_than_white() {
        let mut gpu = Gpu::new();
        let still = Transform::default();
        let patches = [[250, 128, 128], [235, 60, 200], [5, 150, 110], [200, 200, 60]];
        let bright = picture(
            patches,
            Colour {
                bt709: true,
                full_range: false,
            },
            0,
        );
        same(&mut gpu, &[(bright.clone(), still, 0.5)], &POINTS, "faded");
        let small = Transform { scale: 0.5, ..still };
        let layers = [
            (bright, still, 1.0),
            (
                frame(
                    Colour {
                        bt709: true,
                        full_range: false,
                    },
                    0,
                ),
                small,
                0.5,
            ),
        ];
        let points = [(24, 14), (40, 14), (24, 22), (40, 22), (2, 2), (61, 33)];
        same(&mut gpu, &layers, &points, "blended");
    }
}
