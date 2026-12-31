//! Custom Workshop effect cards and shader VM primitives.
//! Built cleanly from the recovered `.fx` presets and `spike/closet` API contracts.

pub mod cards;

/// The WGSL macro-op VM shader source (`cards.wgsl`).
pub const CARDS_WGSL: &str = include_str!("own_fx/cards.wgsl");

/// The drawing family a card program targets.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(u8)]
pub enum Drawing {
    Shine,
    Laser,
    FireBird,
    Aura,
    /// A compiled card program indexed into [`cards::PRESETS`].
    Card0,
    Card1,
    Card2,
    Card3,
    Card4,
}

pub const CARDS: [Drawing; cards::PRESETS.len()] = [
    Drawing::Card0,
    Drawing::Card1,
    Drawing::Card2,
    Drawing::Card3,
    Drawing::Card4,
];

/// Compile an `FX1:<hex>` share seed directly into a validated VM program.
pub fn seed_program(seed: &str) -> Result<cards::Program, String> {
    cards::seed_program(seed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use wgpu::util::DeviceExt;

    #[repr(C)]
    #[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
    struct FxUniforms {
        signals: [f32; 4],
        meta: [f32; 4],
        view: [f32; 4],
        c0: [f32; 4],
        c1: [f32; 4],
    }

    #[test]
    fn render_preset_gallery() {
        let out_dir = std::env::var_os("MELEE_FX_OUT").map(std::path::PathBuf::from);
        let (ops_flat, ranges) = cards::pack_all_ops();

        let instance = wgpu::Instance::default();
        let adapter = match pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            force_fallback_adapter: false,
            compatible_surface: None,
        })) {
            Ok(a) => a,
            Err(e) => {
                eprintln!("skipping GPU render test: no adapter ({e})");
                return;
            }
        };
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default()))
            .expect("request device");

        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("cards.wgsl"),
            source: wgpu::ShaderSource::Wgsl(CARDS_WGSL.into()),
        });

        let ops_buf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("fx_ops"),
            contents: bytemuck::cast_slice(&ops_flat),
            usage: wgpu::BufferUsages::STORAGE,
        });

        let uni_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("fx_uniforms"),
            size: std::mem::size_of::<FxUniforms>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        let bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("fx_bgl"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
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
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Storage { read_only: true },
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
            ],
        });
        let bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("fx_bg"),
            layout: &bgl,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: uni_buf.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: ops_buf.as_entire_binding() },
            ],
        });
        let pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("fx_pl"),
            bind_group_layouts: &[&bgl],
            push_constant_ranges: &[],
        });
        let format = wgpu::TextureFormat::Rgba8Unorm;
        let pipe = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("fx_pipe"),
            layout: Some(&pl),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                buffers: &[],
                compilation_options: Default::default(),
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_main"),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
                compilation_options: Default::default(),
            }),
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            multiview: None,
            cache: None,
        });

        let size: u32 = 384;
        let tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("fx_rt"),
            size: wgpu::Extent3d { width: size, height: size, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let view = tex.create_view(&wgpu::TextureViewDescriptor::default());
        let row_bytes = size * 4;
        let padded_row = row_bytes.next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
        let read_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("fx_readback"),
            size: (padded_row * size) as u64,
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        let palettes: [([f32; 4], [f32; 4], f32, &str); 5] = [
            ([0.12, 0.72, 1.0, 1.0], [0.58, 0.98, 1.0, 1.0], 1.10, "fx_0_lattice.png"),
            ([0.75, 0.25, 1.0, 1.0], [0.22, 0.95, 1.0, 1.0], 1.15, "fx_1_prism.png"),
            ([0.16, 0.52, 1.0, 1.0], [0.45, 0.96, 1.0, 1.0], 1.15, "fx_2_plasma.png"),
            ([1.00, 0.34, 0.06, 1.0], [1.00, 0.84, 0.20, 1.0], 1.18, "fx_3_flame.png"),
            ([0.52, 0.22, 1.0, 1.0], [0.20, 0.92, 0.98, 1.0], 1.10, "fx_4_vortex.png"),
        ];

        for (slot, (c0, c1, zoom, file)) in palettes.into_iter().enumerate() {
            let (start, len) = ranges[slot];
            assert!(len > 0, "preset {slot} compiled empty");
            let uni = FxUniforms {
                signals: [0.45, 0.78, 0.55, 0.62],
                meta: [0.7, start as f32, len as f32, 2.0], // pass=2 composites both back+front
                view: [1.0, 12.0, zoom, 0.0],
                c0,
                c1,
            };
            queue.write_buffer(&uni_buf, 0, bytemuck::bytes_of(&uni));

            let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
            {
                let mut rp = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: None,
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &view,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    depth_stencil_attachment: None,
                    timestamp_writes: None,
                    occlusion_query_set: None,
                });
                rp.set_pipeline(&pipe);
                rp.set_bind_group(0, &bg, &[]);
                rp.draw(0..3, 0..1);
            }
            enc.copy_texture_to_buffer(
                wgpu::TexelCopyTextureInfo {
                    texture: &tex,
                    mip_level: 0,
                    origin: wgpu::Origin3d::ZERO,
                    aspect: wgpu::TextureAspect::All,
                },
                wgpu::TexelCopyBufferInfo {
                    buffer: &read_buf,
                    layout: wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(padded_row),
                        rows_per_image: Some(size),
                    },
                },
                wgpu::Extent3d { width: size, height: size, depth_or_array_layers: 1 },
            );
            queue.submit(Some(enc.finish()));

            let slice = read_buf.slice(..);
            let (tx, rx) = std::sync::mpsc::channel();
            slice.map_async(wgpu::MapMode::Read, move |r| {
                let _ = tx.send(r);
            });
            let _ = device.poll(wgpu::PollType::wait_indefinitely());
            rx.recv().unwrap().expect("map readback");

            let mapped = slice.get_mapped_range();
            let mut rgba = Vec::with_capacity((size * size * 4) as usize);
            for y in 0..size {
                let row_start = (y * padded_row) as usize;
                rgba.extend_from_slice(&mapped[row_start..row_start + row_bytes as usize]);
            }
            drop(mapped);
            read_buf.unmap();

            // Verify non-blank render (pixels substantially brighter than clear/backdrop).
            let bright = rgba.chunks_exact(4).filter(|p| p[0] > 70 || p[1] > 70 || p[2] > 70).count();
            assert!(bright > 800, "preset {slot} ({file}) rendered nearly blank ({bright} bright pixels)");

            if let Some(dir) = &out_dir {
                std::fs::create_dir_all(dir).expect("create MELEE_FX_OUT dir");
                let path = dir.join(file);
                let f = std::fs::File::create(&path).expect("create png");
                let mut enc = png::Encoder::new(std::io::BufWriter::new(f), size, size);
                enc.set_color(png::ColorType::Rgba);
                enc.set_depth(png::BitDepth::Eight);
                enc.write_header().unwrap().write_image_data(&rgba).unwrap();
            }
        }
    }
}
