//! Renders off screen and checks the glass. Set GLASS_OUT=file.ppm to keep the picture.
use shizuku_glass::*;

const W: u32 = 1024; // a multiple of 64, so rows need no padding
const H: u32 = 640;

fn page() -> Vec<u8> {
    let mut px = Vec::with_capacity((W * H * 4) as usize);
    for y in 0..H {
        for x in 0..W {
            let (u, v) = (x as f32 / W as f32, y as f32 / H as f32);
            let mut c = [0.6 + 0.4 * (4.0 * u - 3.0 * v).cos(), 0.35 + 0.3 * (5.0 * v).sin(), 0.5 + 0.5 * (6.0 * u).sin()];
            let mark = if u > 0.5 {
                c = [0.97; 3];
                (y / 14) % 2 == 0 && (x * 7 + (y / 14) * 131) % 97 > 18
            } else {
                x % 48 < 2 || y % 48 < 2
            };
            for ch in c {
                px.push(((if mark { ch * 0.25 } else { ch }).clamp(0.0, 1.0) * 255.0) as u8);
            }
            px.push(255);
        }
    }
    px
}

#[test]
fn glass_refracts_only_where_it_is() {
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
    let Ok(adapter) = pollster::block_on(instance.request_adapter(&Default::default())) else {
        eprintln!("skipped: no GPU or software renderer");
        return;
    };
    eprintln!("adapter: {:?}", adapter.get_info().name);
    let (device, queue) = pollster::block_on(adapter.request_device(&Default::default())).unwrap();
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let mut r = Renderer::new(&device, &queue, format);
    let page_px = page();
    let page = upload_page(&device, &queue, None, &page_px, W, H);
    r.set_overlay(&vec![0; (W * H * 4) as usize], W, H);

    let bar = |x, y, w, h, frost| Shape { x, y, w, h, radius: 40.0, frost, opacity: 1.0, shadow: 1.0, layer: 0, fill: None };
    let shapes = [
        bar(262.0, 560.0, 500.0, 52.0, 0.45), bar(200.0, 560.0, 52.0, 52.0, 0.45),
        bar(790.0, 560.0, 52.0, 52.0, 0.45), bar(400.0, 200.0, 220.0, 220.0, 0.1),
        bar(700.0, 80.0, 260.0, 300.0, 0.88),
    ];
    let out = device.create_texture(&wgpu::TextureDescriptor {
        label: None,
        size: wgpu::Extent3d { width: W, height: H, depth_or_array_layers: 1 },
        mip_level_count: 1, sample_count: 1, dimension: wgpu::TextureDimension::D2, format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let buffer = device.create_buffer(&wgpu::BufferDescriptor {
        label: None, size: (W * H * 4) as u64,
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ, mapped_at_creation: false,
    });
    let mut encoder = device.create_command_encoder(&Default::default());
    r.draw(&mut encoder, &out.create_view(&Default::default()), &Frame {
        size: (W, H), scale: 1.0, light: (450.0, 120.0), reduce_transparency: false,
        layers: &[Layer { texture: &page, rect: [0.0, 0.0, W as f32, H as f32] }], shapes: &shapes,
        accent: [0.16, 0.48, 0.96], merge: [20.0; 4],
    });
    encoder.copy_texture_to_buffer(out.as_image_copy(), wgpu::TexelCopyBufferInfo {
        buffer: &buffer,
        layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(W * 4), rows_per_image: Some(H) },
    }, out.size());
    queue.submit([encoder.finish()]);
    buffer.slice(..).map_async(wgpu::MapMode::Read, |r| r.unwrap());
    device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
    let got = buffer.slice(..).get_mapped_range().unwrap().to_vec();

    if let Ok(path) = std::env::var("GLASS_OUT") {
        let mut ppm = format!("P6 {W} {H} 255\n").into_bytes();
        ppm.extend(got.chunks(4).flat_map(|p| [p[0], p[1], p[2]]));
        std::fs::write(path, ppm).unwrap();
    }
    let differs = |x: u32, y: u32| {
        let i = ((y * W + x) * 4) as usize;
        // The page is BGRA, the result RGBA.
        (0..3).any(|c| got[i + c].abs_diff(page_px[i + 2 - c]) > 3)
    };
    assert!(!differs(20, 20) && !differs(1000, 500), "the page away from the glass is untouched");
    let changed = (402..440).filter(|&x| differs(x, 310)).count();
    assert!(changed > 25, "the bezel bends the page, {changed}/38");
}
