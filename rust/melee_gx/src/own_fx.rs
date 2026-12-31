//! Custom Workshop effect cards and shader engine (`own_fx.wgsl` + `cards.wgsl`, recovered verbatim).

pub mod cards;

/// The verbatim recovered `own_fx.wgsl` (12 built-in styles + `own_input` + `own_fx`).
pub const OWN_FX_WGSL: &str = include_str!("own_fx.wgsl");
/// The verbatim recovered `cards.wgsl` (`FxOp` macro-op VM, opcodes `1..=19`).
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

/// Wrapper shader combining verbatim `own_fx.wgsl` + `cards.wgsl` for offscreen previews and tests.
pub fn preview_wgsl() -> String {
    format!(
        "{OWN_FX_WGSL}\n{CARDS_WGSL}\n
struct FxPreviewU {{
    view: vec4f, // x: program_id, y: frame, z: zoom, w: drawing_kind (0=shine,1=laser,2=fire,3=aura)
    c0: vec4f,
    c1: vec4f,
    c2: vec4f,
}}
@group(0) @binding(0) var<uniform> pu: FxPreviewU;

struct VsOut {{
    @builtin(position) pos: vec4f,
    @location(0) uv: vec2f,
}}
@vertex
fn vs_main(@builtin(vertex_index) vid: u32) -> VsOut {{
    var corners = array<vec2f, 3>(vec2f(-1.0, -1.0), vec2f(3.0, -1.0), vec2f(-1.0, 3.0));
    let p = corners[vid];
    return VsOut(vec4f(p, 0.0, 1.0), p);
}}
@fragment
fn fs_main(in: VsOut) -> @location(0) vec4f {{
    let pid = u32(pu.view.x);
    let frame = pu.view.y;
    let zoom = max(pu.view.z, 0.1);
    let drawing = u32(pu.view.w);
    let q = in.uv * zoom;
    let px = max(max(length(dpdx(q)), length(dpdy(q))), 0.0025);
    let s = select(0.0, 160.0, drawing == 1u);
    let tune = vec4f(1.0, 1.15, 1.0, 0.0);
    let back = own_cards(pid, OwnFx(q, px, frame, s, false, pu.c0.rgb, pu.c1.rgb, pu.c2.rgb, tune));
    let front = own_cards(pid, OwnFx(q, px, frame, s, true, pu.c0.rgb, pu.c1.rgb, pu.c2.rgb, tune));
    let bg = vec3f(0.025, 0.035, 0.065) * (1.0 - 0.3 * clamp(length(in.uv) * 0.7, 0.0, 1.0));
    let comp = back * (1.0 - front.a) + front;
    let rgb = clamp(bg * (1.0 - comp.a) + comp.rgb, vec3f(0.0), vec3f(1.0));
    return vec4f(rgb, 1.0);
}}
"
    )
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct FxPreviewU {
    view: [f32; 4],
    c0: [f32; 4],
    c1: [f32; 4],
    c2: [f32; 4],
}

pub const PRESET_PALETTES: [([f32; 4], [f32; 4], [f32; 4], f32); cards::PRESETS.len()] = [
    ([0.08, 0.56, 0.96, 1.0], [0.22, 0.90, 1.00, 1.0], [0.85, 0.99, 1.00, 1.0], 1.15), // Lattice
    ([0.45, 0.22, 0.98, 1.0], [0.18, 0.92, 1.00, 1.0], [0.95, 0.52, 1.00, 1.0], 1.15), // Prism+
    ([0.10, 0.42, 0.98, 1.0], [0.32, 0.88, 1.00, 1.0], [0.90, 0.98, 1.00, 1.0], 1.35), // Plasma+
    ([0.92, 0.18, 0.04, 1.0], [1.00, 0.55, 0.06, 1.0], [1.00, 0.92, 0.30, 1.0], 1.25), // Flame+
    ([0.38, 0.14, 0.96, 1.0], [0.18, 0.88, 0.98, 1.0], [0.88, 0.60, 1.00, 1.0], 1.15), // Vortex+
];

/// Persistent offscreen GPU renderer for the verbatim recovered `own_fx.wgsl` + `cards.wgsl`.
pub struct PreviewRenderer {
    device: wgpu::Device,
    queue: wgpu::Queue,
    pipe: wgpu::RenderPipeline,
    bgl: wgpu::BindGroupLayout,
    uni_buf: wgpu::Buffer,
    ops_buf: wgpu::Buffer,
    bg: wgpu::BindGroup,
    generation: u64,
    size: u32,
    tex: wgpu::Texture,
    view: wgpu::TextureView,
    padded_row: u32,
    read_buf: wgpu::Buffer,
}

impl PreviewRenderer {
    pub fn new(size: u32) -> Result<Self, String> {
        use wgpu::util::DeviceExt;
        let instance = wgpu::Instance::default();
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            force_fallback_adapter: false,
            compatible_surface: None,
        }))
        .map_err(|e| format!("no GPU adapter: {e}"))?;
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default()))
            .map_err(|e| format!("device request failed: {e}"))?;

        let src = preview_wgsl();
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("own_fx+cards.wgsl"),
            source: wgpu::ShaderSource::Wgsl(src.into()),
        });
        let ops_flat = cards::pack_all_ops();
        let generation = cards::generation();
        let ops_buf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("fx_ops"),
            contents: bytemuck::cast_slice(&ops_flat),
            usage: wgpu::BufferUsages::STORAGE,
        });
        let uni_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("fx_uni"),
            size: std::mem::size_of::<FxPreviewU>() as u64,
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
                    binding: 2,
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
                wgpu::BindGroupEntry { binding: 2, resource: ops_buf.as_entire_binding() },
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
                targets: &[Some(wgpu::ColorTargetState { format, blend: None, write_mask: wgpu::ColorWrites::ALL })],
                compilation_options: Default::default(),
            }),
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            multiview: None,
            cache: None,
        });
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
        let padded_row = (size * 4).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
        let read_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("fx_readback"),
            size: (padded_row * size) as u64,
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        Ok(Self { device, queue, pipe, bgl, uni_buf, ops_buf, bg, generation, size, tex, view, padded_row, read_buf })
    }

    fn sync_ops(&mut self) {
        use wgpu::util::DeviceExt;
        let gen = cards::generation();
        if gen == self.generation {
            return;
        }
        let ops_flat = cards::pack_all_ops();
        self.ops_buf = self.device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("fx_ops"),
            contents: bytemuck::cast_slice(&ops_flat),
            usage: wgpu::BufferUsages::STORAGE,
        });
        self.bg = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("fx_bg"),
            layout: &self.bgl,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: self.uni_buf.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 2, resource: self.ops_buf.as_entire_binding() },
            ],
        });
        self.generation = gen;
    }

    pub fn render(&mut self, slot: usize, frame: f32) -> Vec<u8> {
        self.sync_ops();
        let slot = slot.min(cards::PRESETS.len() - 1);
        let (_, family, _, _) = cards::PRESETS[slot];
        let (c0, c1, c2, zoom) = PRESET_PALETTES[slot];
        let uni = FxPreviewU { view: [slot as f32, frame, zoom, family as u8 as f32], c0, c1, c2 };
        self.queue.write_buffer(&self.uni_buf, 0, bytemuck::bytes_of(&uni));

        let mut enc = self.device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        {
            let mut rp = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: None,
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &self.view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::BLACK), store: wgpu::StoreOp::Store },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
            });
            rp.set_pipeline(&self.pipe);
            rp.set_bind_group(0, &self.bg, &[]);
            rp.draw(0..3, 0..1);
        }
        enc.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo { texture: &self.tex, mip_level: 0, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All },
            wgpu::TexelCopyBufferInfo {
                buffer: &self.read_buf,
                layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(self.padded_row), rows_per_image: Some(self.size) },
            },
            wgpu::Extent3d { width: self.size, height: self.size, depth_or_array_layers: 1 },
        );
        self.queue.submit(Some(enc.finish()));

        let slice = self.read_buf.slice(..);
        let (tx, rx) = std::sync::mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |r| { let _ = tx.send(r); });
        let _ = self.device.poll(wgpu::PollType::wait_indefinitely());
        rx.recv().unwrap().expect("map readback");

        let mapped = slice.get_mapped_range();
        let row_bytes = (self.size * 4) as usize;
        let mut rgba = Vec::with_capacity((self.size * self.size * 4) as usize);
        for y in 0..self.size {
            let row_start = (y * self.padded_row) as usize;
            rgba.extend_from_slice(&mapped[row_start..row_start + row_bytes]);
        }
        drop(mapped);
        self.read_buf.unmap();
        rgba
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn render_verbatim_recovered_presets() {
        let out_dir = std::env::var_os("MELEE_FX_OUT").map(std::path::PathBuf::from);
        let mut r = match PreviewRenderer::new(384) {
            Ok(r) => r,
            Err(e) => {
                eprintln!("skipping GPU test: {e}");
                return;
            }
        };
        let names = ["fx_0_lattice.png", "fx_1_prism.png", "fx_2_plasma.png", "fx_3_flame.png", "fx_4_vortex.png"];
        for (slot, file) in names.into_iter().enumerate() {
            let rgba = r.render(slot, 12.0);
            let bright = rgba.chunks_exact(4).filter(|p| p[0] > 50 || p[1] > 50 || p[2] > 50).count();
            assert!(bright > 400, "preset {slot} ({file}) nearly blank ({bright} bright pixels)");
            if let Some(dir) = &out_dir {
                std::fs::create_dir_all(dir).expect("create MELEE_FX_OUT dir");
                let f = std::fs::File::create(dir.join(file)).expect("create png");
                let mut enc = png::Encoder::new(std::io::BufWriter::new(f), 384, 384);
                enc.set_color(png::ColorType::Rgba);
                enc.set_depth(png::BitDepth::Eight);
                enc.write_header().unwrap().write_image_data(&rgba).unwrap();
            }
        }
    }
}
