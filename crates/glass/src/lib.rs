//! Draws a web page and glass panels that refract it.
use bytemuck::{Pod, Zeroable};
use shizuku_core::Tokens;

pub const MAX_SHAPES: usize = 32;
/// Panels in a higher layer lie on top of those below; only panels of one layer flow together.
pub const LAYERS: usize = 4;
const BLUR_MIPS: u32 = 5;
/// The page is composed and blurred in this format; colours stay in sRGB values throughout.
const SCENE: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

/// A rounded panel, in physical pixels.
#[derive(Clone, Copy, Debug)]
pub struct Shape {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub radius: f32,
    /// 0 for small glass such as a button, 1 for large glass such as a menu.
    pub frost: f32,
    pub opacity: f32,
    /// Darkens the glass, so that what lies on it stands out.
    pub shade: f32,
    /// Strength of the shadow, 1 for floating glass.
    pub shadow: f32,
    pub layer: usize,
    /// A plain colour instead of glass.
    pub fill: Option<[f32; 3]>,
}

/// Where a page texture lands in the window, in physical pixels.
pub struct Layer<'a> {
    pub texture: &'a wgpu::Texture,
    pub rect: [f32; 4],
}

pub struct Frame<'a> {
    pub size: (u32, u32),
    pub scale: f32,
    /// Large glass keeps to this; small glass leaves it when what lies behind demands so.
    pub dark: bool,
    pub reduce_transparency: bool,
    /// Drawn in order: the page, then any drop-down it opened.
    pub layers: &'a [Layer<'a>],
    pub shapes: &'a [Shape],
    /// Lies on the glass.
    pub top: Option<&'a Layer<'a>>,
    pub accent: [f32; 3],
    /// How far apart panels of each layer still flow together, in logical pixels.
    pub merge: [f32; LAYERS],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Globals {
    size: [f32; 2],
    merge: f32,
    unit: f32,
    bend: f32,
    bend_depth: f32,
    dark: f32,
    opaque_mode: f32,
    accent: [f32; 3],
    count: u32,
    shapes: [[f32; 12]; MAX_SHAPES],
}

struct Targets {
    size: (u32, u32),
    scene: wgpu::TextureView,
    /// Half done, small and large; `mips` are the levels of the last.
    blur: [wgpu::TextureView; 3],
    mips: Vec<wgpu::TextureView>,
    overlay: wgpu::Texture,
}

pub struct Renderer {
    device: wgpu::Device,
    queue: wgpu::Queue,
    tokens: Tokens,
    blit_layout: wgpu::BindGroupLayout,
    glass_layout: wgpu::BindGroupLayout,
    copy_scene: wgpu::RenderPipeline,
    copy_out: wgpu::RenderPipeline,
    blur: wgpu::RenderPipeline,
    glass: wgpu::RenderPipeline,
    globals: [wgpu::Buffer; LAYERS],
    sampler: wgpu::Sampler,
    targets: Option<Targets>,
}

fn texture_entry(binding: u32) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::FRAGMENT,
        ty: wgpu::BindingType::Texture {
            multisampled: false,
            view_dimension: wgpu::TextureViewDimension::D2,
            sample_type: wgpu::TextureSampleType::Float { filterable: true },
        },
        count: None,
    }
}

impl Renderer {
    /// `format` must not be an sRGB format: pages arrive already encoded.
    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue, format: wgpu::TextureFormat) -> Self {
        let layout = |textures: u32| {
            let mut entries = vec![
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ];
            entries.extend((0..textures).map(|i| texture_entry(2 + i)));
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: None, entries: &entries })
        };
        let blit_layout = layout(1);
        let glass_layout = layout(3);
        let blit = device.create_shader_module(wgpu::include_wgsl!("blit.wgsl"));
        let glass = device.create_shader_module(wgpu::include_wgsl!("glass.wgsl"));
        let pipeline = |module: &wgpu::ShaderModule, entry: &str, layout: &wgpu::BindGroupLayout, format, strip, blend| {
            let pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: None,
                bind_group_layouts: &[Some(layout)],
                immediate_size: 0,
            });
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(entry),
                layout: Some(&pl),
                vertex: wgpu::VertexState {
                    module,
                    entry_point: Some("vs"),
                    buffers: &[],
                    compilation_options: Default::default(),
                },
                fragment: Some(wgpu::FragmentState {
                    module,
                    entry_point: Some(entry),
                    targets: &[Some(wgpu::ColorTargetState {
                        format,
                        blend,
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                    compilation_options: Default::default(),
                }),
                primitive: wgpu::PrimitiveState {
                    topology: if strip {
                        wgpu::PrimitiveTopology::TriangleStrip
                    } else {
                        wgpu::PrimitiveTopology::TriangleList
                    },
                    ..Default::default()
                },
                depth_stencil: None,
                multisample: Default::default(),
                multiview_mask: None,
                cache: None,
            })
        };
        let premultiplied = Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING);
        Self {
            copy_scene: pipeline(&blit, "copy", &blit_layout, SCENE, true, None),
            copy_out: pipeline(&blit, "copy", &blit_layout, format, true, None),
            blur: pipeline(&blit, "blur", &blit_layout, SCENE, true, None),
            glass: pipeline(&glass, "fs", &glass_layout, format, false, premultiplied),
            globals: std::array::from_fn(|_| device.create_buffer(&wgpu::BufferDescriptor {
                label: None,
                size: size_of::<Globals>() as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            })),
            sampler: device.create_sampler(&wgpu::SamplerDescriptor {
                mag_filter: wgpu::FilterMode::Linear,
                min_filter: wgpu::FilterMode::Linear,
                mipmap_filter: wgpu::MipmapFilterMode::Linear,
                ..Default::default()
            }),
            device: device.clone(),
            queue: queue.clone(),
            tokens: Tokens::default(),
            blit_layout,
            glass_layout,
            targets: None,
        }
    }

    fn resize(&mut self, size: (u32, u32)) {
        if self.targets.as_ref().is_some_and(|t| t.size == size) {
            return;
        }
        let make = |w: u32, h: u32, mips, usage| {
            self.device.create_texture(&wgpu::TextureDescriptor {
                label: None,
                size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
                mip_level_count: mips,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: SCENE,
                usage: usage | wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            })
        };
        let target = wgpu::TextureUsages::RENDER_ATTACHMENT;
        let (bw, bh) = ((size.0 / 4).max(1), (size.1 / 4).max(1));
        let mips = BLUR_MIPS.min(bw.max(bh).ilog2() + 1);
        let a = make(bw, bh, 1, target);
        let small = make(bw, bh, 1, target);
        let b = make(bw, bh, mips, target);
        self.targets = Some(Targets {
            size,
            scene: make(size.0, size.1, 1, target).create_view(&Default::default()),
            mips: (0..mips)
                .map(|m| {
                    b.create_view(&wgpu::TextureViewDescriptor {
                        base_mip_level: m,
                        mip_level_count: Some(1),
                        ..Default::default()
                    })
                })
                .collect(),
            blur: [a, small, b].map(|t| t.create_view(&Default::default())),
            overlay: make(size.0, size.1, 1, wgpu::TextureUsages::COPY_DST),
        });
    }

    /// Text and icons for the whole window; see glass.wgsl for the channels.
    pub fn set_overlay(&mut self, rgba: &[u8], width: u32, height: u32) {
        self.resize((width, height));
        let size = wgpu::Extent3d { width, height, depth_or_array_layers: 1 };
        write(&self.queue, &self.targets.as_ref().unwrap().overlay, rgba, size);
    }

    fn blit(
        &self, encoder: &mut wgpu::CommandEncoder, pipeline: &wgpu::RenderPipeline,
        from: &wgpu::TextureView, to: &wgpu::TextureView, rect: [f32; 4], step: [f32; 2], clear: bool,
    ) {
        let params = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: 32,
            usage: wgpu::BufferUsages::UNIFORM,
            mapped_at_creation: true,
        });
        let [x, y, w, h] = rect;
        params
            .slice(..)
            .get_mapped_range_mut()
            .expect("mapped at creation")
            .copy_from_slice(bytemuck::cast_slice(&[x, y, w, h, step[0], step[1], 0.0, 0.0]));
        params.unmap();
        let group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &self.blit_layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: params.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(&self.sampler) },
                wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(from) },
            ],
        });
        let mut pass = begin(encoder, to, clear);
        pass.set_pipeline(pipeline);
        pass.set_bind_group(0, &group, &[]);
        pass.draw(0..4, 0..1);
    }

    pub fn draw(&mut self, encoder: &mut wgpu::CommandEncoder, out: &wgpu::TextureView, frame: &Frame) {
        self.resize(frame.size);
        let t = self.targets.as_ref().unwrap();
        let (w, h) = (frame.size.0 as f32, frame.size.1 as f32);
        const FULL: [f32; 4] = [0.0, 0.0, 1.0, 1.0];

        drop(begin(encoder, &t.scene, true));
        for layer in frame.layers {
            let r = layer.rect;
            let view = layer.texture.create_view(&Default::default());
            self.blit(encoder, &self.copy_scene, &view, &t.scene,
                [r[0] / w, r[1] / h, r[2] / w, r[3] / h], [0.0; 2], false);
        }
        self.blit(encoder, &self.copy_out, &t.scene, out, FULL, [0.0; 2], true);
        if frame.shapes.is_empty() {
            return;
        }

        // Plain colours need nothing from the page behind them.
        if frame.shapes.iter().any(|s| s.fill.is_none()) {
            // The taps of the shader stand 1.74 deviations wide; the second blur adds to the first.
            let k = &self.tokens;
            let small = k.blur_small * frame.scale / 1.74;
            let more = (k.blur_large.powi(2) - k.blur_small.powi(2)).max(0.0).sqrt() * frame.scale / 1.74;
            for (from, to, step) in [(&t.scene, &t.blur[1], small), (&t.blur[1], &t.mips[0], more)] {
                self.blit(encoder, &self.blur, from, &t.blur[0], FULL, [step / w, 0.0], true);
                self.blit(encoder, &self.blur, &t.blur[0], to, FULL, [0.0, step / h], true);
            }
            for m in 1..t.mips.len() {
                self.blit(encoder, &self.copy_scene, &t.mips[m - 1], &t.mips[m], FULL, [0.0; 2], true);
            }
        }
        for (layer, buffer) in self.globals.iter().enumerate() {
            self.panels(encoder, out, frame, layer, buffer);
        }
        if let Some(Layer { texture, rect: r }) = frame.top {
            let view = texture.create_view(&Default::default());
            self.blit(encoder, &self.copy_out, &view, out, [r[0] / w, r[1] / h, r[2] / w, r[3] / h], [0.0; 2], false);
        }
    }

    fn panels(
        &self, encoder: &mut wgpu::CommandEncoder, out: &wgpu::TextureView, frame: &Frame,
        layer: usize, buffer: &wgpu::Buffer,
    ) {
        let t = self.targets.as_ref().unwrap();
        let k = &self.tokens;
        let mut shapes = [[0.0; 12]; MAX_SHAPES];
        let mut count = 0;
        for (out, s) in shapes.iter_mut().zip(frame.shapes.iter().filter(|s| s.layer == layer)) {
            let (hw, hh) = (s.w / 2.0, s.h / 2.0);
            let [r, g, b] = s.fill.unwrap_or([s.shade, 0.0, 0.0]);
            *out = [s.x + hw, s.y + hh, hw, hh, s.radius.min(hw).min(hh), s.frost, s.opacity, s.shadow,
                    r, g, b, s.fill.is_some() as u8 as f32];
            count += 1;
        }
        if count == 0 {
            return;
        }
        let globals = Globals {
            size: [frame.size.0 as f32, frame.size.1 as f32],
            merge: (frame.merge[layer] * frame.scale).max(0.01),
            unit: frame.scale,
            bend: k.bend * frame.scale,
            bend_depth: k.bend_depth * frame.scale,
            dark: frame.dark as u32 as f32,
            opaque_mode: frame.reduce_transparency as u32 as f32,
            accent: frame.accent,
            count,
            shapes,
        };
        self.queue.write_buffer(buffer, 0, bytemuck::bytes_of(&globals));
        let overlay = t.overlay.create_view(&Default::default());
        let views = [&t.blur[1], &t.blur[2], &overlay];
        let mut entries = vec![
            wgpu::BindGroupEntry { binding: 0, resource: buffer.as_entire_binding() },
            wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(&self.sampler) },
        ];
        entries.extend(views.iter().enumerate().map(|(i, v)| wgpu::BindGroupEntry {
            binding: 2 + i as u32,
            resource: wgpu::BindingResource::TextureView(v),
        }));
        let group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &self.glass_layout,
            entries: &entries,
        });
        let mut pass = begin(encoder, out, false);
        pass.set_pipeline(&self.glass);
        pass.set_bind_group(0, &group, &[]);
        pass.draw(0..3, 0..1);
    }
}

/// Uploads a page, reusing `previous` when the size is unchanged.
/// `bgra` is tightly packed, top row first.
pub fn upload_page(
    device: &wgpu::Device, queue: &wgpu::Queue, previous: Option<wgpu::Texture>,
    bgra: &[u8], width: u32, height: u32,
) -> wgpu::Texture {
    let size = wgpu::Extent3d { width, height, depth_or_array_layers: 1 };
    let texture = previous.filter(|t| t.size() == size).unwrap_or_else(|| {
        device.create_texture(&wgpu::TextureDescriptor {
            label: Some("page"),
            size,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Bgra8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        })
    });
    write(queue, &texture, bgra, size);
    texture
}

fn write(queue: &wgpu::Queue, texture: &wgpu::Texture, data: &[u8], size: wgpu::Extent3d) {
    queue.write_texture(
        texture.as_image_copy(),
        data,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(size.width * 4),
            rows_per_image: Some(size.height),
        },
        size,
    );
}

fn begin<'a>(encoder: &'a mut wgpu::CommandEncoder, view: &wgpu::TextureView, clear: bool) -> wgpu::RenderPass<'a> {
    encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: None,
        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
            view,
            resolve_target: None,
            depth_slice: None,
            ops: wgpu::Operations {
                load: if clear { wgpu::LoadOp::Clear(wgpu::Color::WHITE) } else { wgpu::LoadOp::Load },
                store: wgpu::StoreOp::Store,
            },
        })],
        ..Default::default()
    })
}
