use super::*;
use one_core::Transform;
use one_media::{Canvas, Colour, rgb};
use std::sync::{Mutex, MutexGuard, PoisonError};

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

/// One device at a time: WARP, the software adapter of Windows that CI draws with, crashes or draws wrong
/// colours when a process uses several at once.
static ALONE: Mutex<()> = Mutex::new(());

struct Gpu {
    device: wgpu::Device,
    queue: wgpu::Queue,
    nv12: Nv12,
    /// Last, so that it is let go after the device.
    _alone: MutexGuard<'static, ()>,
}

impl Gpu {
    fn new() -> Self {
        let alone = ALONE.lock().unwrap_or_else(PoisonError::into_inner);
        // Those of the window. Others also make and drop Vulkan devices, which ends the program now and then inside
        // NVIDIA's driver (see `vulkan` in `one_media`).
        let mut descriptor = wgpu::InstanceDescriptor::new_without_display_handle();
        descriptor.backends = crate::startup::backends();
        let instance = wgpu::Instance::new(descriptor);
        let adapter = wait(instance.request_adapter(&Default::default())).expect("a GPU");
        let (device, queue) = wait(adapter.request_device(&Default::default())).unwrap();
        let nv12 = Nv12::new(&device, wgpu::TextureFormat::Rgba8Unorm);
        Self {
            device,
            queue,
            nv12,
            _alone: alone,
        }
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
    picture(SIZE, patches, colour, turn)
}

/// `frame` with its size and the Y, U and V of each quarter given.
fn picture((w, h): (u32, u32), patches: [[u8; 3]; 4], colour: Colour, turn: u8) -> Arc<Frame> {
    let mut nv12 = Canvas::new((w, h), colour).compose(&[]).unwrap();
    let (w, h) = (w as usize, h as usize);
    let patch = |x: usize, y: usize| patches[usize::from(x >= w / 2) + 2 * usize::from(y >= h / 2)];
    let (luma, chroma) = (nv12.stride(0), nv12.stride(1));
    for y in 0..h {
        for x in 0..w {
            nv12.data_mut(0)[y * luma + x] = patch(x, y)[0];
        }
    }
    for y in 0..h / 2 {
        for x in 0..w / 2 {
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

type Drawn = (Arc<Frame>, Transform, f32);

/// What the preview shows of the layers as RGBA, and what the export draws of them as RGB.
fn both(gpu: &mut Gpu, layers: &[Drawn]) -> (Vec<u8>, Vec<u8>) {
    let placed: Vec<Layer> = layers
        .iter()
        .map(|(f, t, o)| {
            let placement = place(f.size(), f.turn, SIZE, t);
            (f.clone(), placement, *o)
        })
        .collect();
    let shown = gpu.show(&placed);
    let drawn: Vec<(&Frame, Transform, f32)> = layers.iter().map(|(f, t, o)| (&**f, *t, *o)).collect();
    let colour = layers[0].0.colour;
    let exported = Canvas::new(SIZE, colour).compose(&drawn).unwrap();
    (shown, rgb(&exported, colour))
}

/// Compares the two at points away from the edges of the patches, where filtering differs.
fn same(gpu: &mut Gpu, layers: &[Drawn], points: &[(usize, usize)], what: &str) {
    let (shown, exported) = both(gpu, layers);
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

/// Compares the two wherever the export is one colour for two pixels around. At least `least` such pixels must show
/// a picture and not the black behind, so that a case cannot pass by showing nothing.
fn same_where_flat(gpu: &mut Gpu, layers: &[Drawn], least: usize, what: &str) {
    let (shown, exported) = both(gpu, layers);
    let (w, h) = (SIZE.0 as usize, SIZE.1 as usize);
    let at = |x: usize, y: usize| &exported[(y * w + x) * 3..][..3];
    let mut pictured = 0;
    for y in 2..h - 2 {
        for x in 2..w - 2 {
            let b = at(x, y);
            let flat = (y - 2..=y + 2)
                .all(|j| (x - 2..=x + 2).all(|i| at(i, j).iter().zip(b).all(|(p, q)| p.abs_diff(*q) <= 1)));
            if !flat {
                continue;
            }
            pictured += usize::from(b.iter().any(|&v| v > 8));
            let a = &shown[(y * w + x) * 4..][..3];
            let off = a.iter().zip(b).map(|(a, b)| a.abs_diff(*b)).max().unwrap();
            assert!(off <= 4, "{what} at {x},{y}: preview {a:?}, export {b:?}");
        }
    }
    assert!(pictured >= least, "{what}: only {pictured} pixels to compare");
}

/// Each value of a transform is right by itself above; here they meet each other and every quarter turn.
#[test]
fn turns_crops_and_places_together_match_the_export() {
    let mut gpu = Gpu::new();
    let colour = Colour::usual(1080);
    let mixed = Transform {
        x: 0.1,
        y: -0.05,
        scale: 1.4,
        rotate: 30.0,
        crop: [0.1, 0.0, 0.2, 0.15],
    };
    let cropped = Transform {
        crop: [0.0, 0.1, 0.3, 0.2],
        ..Default::default()
    };
    let quarter = Transform {
        rotate: 90.0,
        scale: 1.5,
        ..Default::default()
    };
    for turn in 0..4 {
        for (name, transform) in [("mixed", mixed), ("cropped", cropped), ("quarter", quarter)] {
            for opacity in [1.0, 0.4] {
                let what = format!("{name}, turned {turn}, opacity {opacity}");
                same_where_flat(&mut gpu, &[(frame(colour, turn), transform, opacity)], 60, &what);
            }
        }
    }
}

/// A square, an upright and a wide picture keep their shape in the middle of the canvas.
#[test]
fn pictures_of_another_shape_match_the_export() {
    let mut gpu = Gpu::new();
    let patches = [[60, 110, 150], [180, 150, 110], [120, 110, 110], [150, 140, 160]];
    for size in [(40, 40), (36, 64), (96, 40), (30, 18)] {
        for turn in 0..4 {
            let picture = picture(size, patches, Colour::usual(1080), turn);
            let what = format!("{size:?}, turned {turn}");
            same_where_flat(&mut gpu, &[(picture, Transform::default(), 1.0)], 60, &what);
        }
    }
}

/// Footage of different cameras on one canvas: each layer is converted by its own colours, over the others.
#[test]
fn layers_of_different_colours_match_the_export() {
    let mut gpu = Gpu::new();
    let kinds = [(false, false), (false, true), (true, false), (true, true)];
    let colours = kinds.map(|(bt709, full_range)| Colour { bt709, full_range });
    for below in colours {
        for above in colours {
            let small = Transform {
                scale: 0.7,
                x: 0.1,
                ..Default::default()
            };
            let smallest = Transform {
                scale: 0.4,
                x: -0.2,
                y: 0.2,
                ..Default::default()
            };
            let layers = [
                (frame(below, 0), Transform::default(), 1.0),
                (frame(above, 2), small, 0.6),
                (frame(below, 0), smallest, 0.8),
            ];
            let what = format!("{above:?} over {below:?}");
            same_where_flat(&mut gpu, &layers, 60, &what);
        }
    }
}

/// Super-white and colours outside RGB are clipped once, after the layers are mixed, as in the export.
#[test]
fn a_layer_seen_through_keeps_what_is_brighter_than_white() {
    let mut gpu = Gpu::new();
    let still = Transform::default();
    let patches = [[250, 128, 128], [235, 60, 200], [5, 150, 110], [200, 200, 60]];
    let bright = picture(
        SIZE,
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

/// A layer that is gone gives back its textures and its frame, which holds memory of the video card.
#[test]
fn a_layer_that_is_gone_is_let_go() {
    let mut gpu = Gpu::new();
    let layer = || -> Layer {
        let placement = place(SIZE, 0, SIZE, &Transform::default());
        (frame(Colour::usual(18), 0), placement, 1.0)
    };
    let layers = [layer(), layer()];
    let frames: Vec<_> = layers.iter().map(|l| Arc::downgrade(&l.0)).collect();
    gpu.show(&layers);
    gpu.show(&layers[..1]);
    drop(layers);
    assert!(frames[1].upgrade().is_none(), "the second layer is gone");
    let black = gpu.show(&[]);
    assert!(frames[0].upgrade().is_none(), "nothing is shown");
    assert!(black.chunks(4).all(|p| p[..3] == [0, 0, 0]));
}
