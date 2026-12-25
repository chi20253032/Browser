//! Renders off screen and compares the glass with the numbers that scripts/measure.py took from
//! pictures of iOS 26. Set GLASS_OUT=file.ppm to keep a picture.
use shizuku_glass::*;

const W: u32 = 1024; // a multiple of 64, so rows need no padding
const H: u32 = 640;

struct Lab {
    device: wgpu::Device,
    queue: wgpu::Queue,
    renderer: Renderer,
}

impl Lab {
    fn new() -> Option<Self> {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
        let Ok(adapter) = pollster::block_on(instance.request_adapter(&Default::default())) else {
            eprintln!("skipped: no GPU or software renderer");
            return None;
        };
        let (device, queue) = pollster::block_on(adapter.request_device(&Default::default())).unwrap();
        let mut renderer = Renderer::new(&device, &queue, wgpu::TextureFormat::Rgba8Unorm);
        renderer.set_overlay(&vec![0; (W * H * 4) as usize], W, H);
        Some(Self { device, queue, renderer })
    }

    /// The glass over a page given as colours of 0 to 1; answers with 0 to 255.
    fn shoot(&mut self, dark: bool, shapes: &[Shape], page: impl Fn(f32, f32) -> [f32; 3]) -> Box<dyn Fn(u32, u32) -> [f32; 3]> {
        let px: Vec<u8> = (0..W * H).flat_map(|i| {
            let [r, g, b] = page((i % W) as f32, (i / W) as f32).map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8);
            [b, g, r, 255]
        }).collect();
        let (device, queue) = (&self.device, &self.queue);
        let page = upload_page(device, queue, None, &px, W, H);
        let out = device.create_texture(&wgpu::TextureDescriptor {
            label: None,
            size: wgpu::Extent3d { width: W, height: H, depth_or_array_layers: 1 },
            mip_level_count: 1, sample_count: 1, dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: None, size: (W * H * 4) as u64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ, mapped_at_creation: false,
        });
        let mut encoder = device.create_command_encoder(&Default::default());
        self.renderer.draw(&mut encoder, &out.create_view(&Default::default()), &Frame {
            size: (W, H), scale: 1.0, dark, reduce_transparency: false,
            layers: &[Layer { texture: &page, rect: [0.0, 0.0, W as f32, H as f32] }], shapes, top: None,
            accent: [0.0, 0.533, 1.0], merge: [20.0; 4],
        });
        encoder.copy_texture_to_buffer(out.as_image_copy(), wgpu::TexelCopyBufferInfo {
            buffer: &buffer,
            layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(W * 4), rows_per_image: Some(H) },
        }, out.size());
        queue.submit([encoder.finish()]);
        buffer.slice(..).map_async(wgpu::MapMode::Read, |r| r.unwrap());
        device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
        let got = buffer.slice(..).get_mapped_range().unwrap().to_vec();
        Box::new(move |x, y| std::array::from_fn(|c| got[((y * W + x) * 4) as usize + c] as f32))
    }
}

fn glass(x: f32, y: f32, w: f32, h: f32, radius: f32, frost: f32) -> Shape {
    Shape { x, y, w, h, radius, frost, opacity: 1.0, shade: 0.0, shadow: 1.0, layer: 0, fill: None }
}
fn small() -> Shape { glass(100.0, 80.0, 260.0, 46.0, 23.0, 0.0) }
fn large() -> Shape { glass(500.0, 160.0, 320.0, 260.0, 26.0, 1.0) }

#[test]
fn looks_like_the_photographs() {
    let Some(mut lab) = Lab::new() else { return };
    let near = |what: &str, got: f32, want: f32, by: f32| assert!((got - want).abs() <= by, "{what}: {got}, on iOS {want}");

    // Plain greys: behind, small and large glass, in light and in dark.
    let greys = [
        (false, 77, 181, 204), (false, 153, 220, 226), (false, 191, 235, 236), (false, 229, 248, 244), (false, 255, 253, 250),
        (true, 0, 19, 16), (true, 38, 30, 30), (true, 77, 54, 44), (true, 115, 84, 56), (true, 153, 95, 67), (true, 191, 102, 77),
        (true, 229, 248, 87), (true, 255, 253, 94),
    ];
    for (dark, grey, a, b) in greys {
        let at = lab.shoot(dark, &[small(), large()], |_, _| [grey as f32 / 255.0; 3]);
        near(&format!("small, {dark}, {grey}"), at(230, 103)[0], a as f32, 9.0);
        near(&format!("large, {dark}, {grey}"), at(660, 290)[0], b as f32, 4.0);
    }
    let colours = [
        (false, [229, 25, 25], [240, 160, 160], [255, 171, 171]), (false, [25, 204, 51], [150, 248, 165], [127, 255, 147]),
        (false, [25, 77, 229], [161, 181, 241], [168, 204, 255]),
        (true, [229, 25, 25], [148, 20, 20], [156, 10, 10]), (true, [25, 204, 51], [29, 121, 42], [0, 101, 0]),
        (true, [25, 77, 229], [22, 54, 148], [7, 44, 152]),
    ];
    for (dark, colour, a, b) in colours {
        let at = lab.shoot(dark, &[small(), large()], |_, _| colour.map(|c| c as f32 / 255.0));
        for i in 0..3 {
            near(&format!("small, {dark}, {colour:?}"), at(230, 103)[i], a[i] as f32, 30.0);
            near(&format!("large, {dark}, {colour:?}"), at(660, 290)[i], b[i] as f32, 30.0);
        }
    }

    // The rim shines by about 40 on black, and the shadow takes 11 on white in light, 19 in dark.
    let at = lab.shoot(true, &[large()], |_, _| [0.0; 3]);
    near("rim", at(500, 290)[0] - at(520, 290)[0], 39.0, 6.0);
    for (dark, want) in [(false, 11.0), (true, 19.0)] {
        let at = lab.shoot(dark, &[large()], |_, _| [1.0; 3]);
        near("shadow", 255.0 - at(498, 290)[0], want, 3.0);
    }

    // On a ramp, the first points inside show what lies about 20, 15 and 11 points further in.
    let ramp = |_, y: f32| [(y - 60.0) / 90.0, 0.4, 1.0 - (y - 60.0) / 90.0];
    let at = lab.shoot(true, &[small()], ramp);
    let tone = |y: u32| at(230, y)[0] - at(230, y)[2];
    let gain = (tone(108) - tone(98)) / 10.0;
    for (depth, want) in [(1.5, 18.0), (2.5, 13.0), (4.5, 7.5), (8.5, 2.0)] {
        near(&format!("bend at {depth}"), (tone((80.0 + depth) as u32) - tone(103)) / gain + 23.5 - depth, want, 3.5);
    }

    // A hard edge between grey tones takes 9 points under small and 23 under large glass.
    for (shape, x, y, want, by) in [(small(), 230, 103, 9.0, 3.0), (large(), 660, 290, 23.0, 5.0)] {
        let at = lab.shoot(true, &[shape], |px, _| [if px < x as f32 { 0.3 } else { 0.6 }; 3]);
        let (a, b) = (at(x - 60, y)[0], at(x + 60, y)[0]);
        let width = (x - 60..x + 60).filter(|&x| (0.1..0.9).contains(&((at(x, y)[0] - a) / (b - a)))).count();
        near("edge", width as f32, want, by);
    }

    // Circles flow together over a gap of 8 points, 15 high, but not over 12.
    for (gap, want) in [(0.0, 30.7), (4.0, 24.0), (8.0, 14.7), (12.0, 0.0)] {
        let pair = [glass(300.0, 300.0, 44.0, 44.0, 22.0, 0.0), glass(344.0 + gap, 300.0, 44.0, 44.0, 22.0, 0.0)];
        let at = lab.shoot(true, &pair, |_, _| [0.6; 3]);
        let neck = (280..364).filter(|&y| at(344 + gap as u32 / 2, y)[0] < 138.0).count();
        near(&format!("neck over {gap}"), neck as f32, want, 2.5);
    }
}

#[test]
fn leaves_the_page_alone() {
    let Some(mut lab) = Lab::new() else { return };
    let page = |x: f32, y: f32| {
        let (u, v) = (x / W as f32, y / H as f32);
        let mut c = [0.6 + 0.4 * (4.0 * u - 3.0 * v).cos(), 0.35 + 0.3 * (5.0 * v).sin(), 0.5 + 0.5 * (6.0 * u).sin()];
        let (row, x, y) = ((y / 14.0) as u32, x as u32, y as u32);
        let mark = if u > 0.5 {
            c = [0.97; 3];
            row.is_multiple_of(2) && (x * 7 + row * 131) % 97 > 18
        } else {
            x % 48 < 2 || y % 48 < 2
        };
        c.map(|v| if mark { v * 0.25 } else { v })
    };
    let at = lab.shoot(false, &[small(), large(), glass(200.0, 300.0, 200.0, 200.0, 40.0, 0.0)], page);
    if let Ok(path) = std::env::var("GLASS_OUT") {
        let mut ppm = format!("P6 {W} {H} 255\n").into_bytes();
        ppm.extend((0..W * H).flat_map(|i| at(i % W, i / W).map(|v| v as u8)));
        std::fs::write(path, ppm).unwrap();
    }
    for (x, y) in [(20, 20), (1000, 600), (60, 600)] {
        let want = page(x as f32, y as f32);
        assert!((0..3).all(|c| (at(x, y)[c] - want[c] * 255.0).abs() < 2.0), "the page away from the glass is untouched");
    }
}
