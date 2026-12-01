//! World-space behind-HUD overlay pass inside the EFB render pass (used by threat zones).
//!
//! Renders pre-tessellated alpha-blended world triangles in front of the stage and fighters
//! and behind Melee's trailing HUD draws (percent, stocks, timer, nametags, GO/GAME).
//! Strictly presentation-only: allocates once lazily when first used and performs zero
//! per-frame heap allocation in steady state.

use crate::draw::DrawCmd;
use crate::fx::{proj_rows, Camera};
use crate::interp::{corner_pinned, full_viewport, fullscreen_4x3, is_ortho, proj_of};
use crate::render::{COLOR_FORMAT, DEPTH_FORMAT};

pub const MAX_VERTS: usize = 16_384;
const VERT_BYTES: u64 = 16;
const UBUF_BYTES: u64 = 128;

/// One world-space vertex (12-byte position + 4-byte unorm RGBA colour).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, bytemuck::Pod, bytemuck::Zeroable)]
pub struct WorldVert {
    pub pos: [f32; 3],
    pub rgba: [u8; 4],
}

/// Caller-supplied world-space overlay frame (`set_world_overlay` swaps `verts` to avoid allocations).
#[derive(Default)]
pub struct WorldOverlayFrame {
    pub cam: Option<Camera>,
    pub verts: Vec<WorldVert>,
}

pub(crate) struct WorldOverlayGpu {
    vbuf: wgpu::Buffer,
    ubuf: wgpu::Buffer,
    bg: wgpu::BindGroup,
    layout: wgpu::PipelineLayout,
    module: wgpu::ShaderModule,
    pipe: wgpu::RenderPipeline,
    samples: u32,
}

const WORLD_OVERLAY_WGSL: &str = "
struct Globals {
    v0: vec4<f32>,
    v1: vec4<f32>,
    v2: vec4<f32>,
    p0: vec4<f32>,
    p1: vec4<f32>,
    p2: vec4<f32>,
    p3: vec4<f32>,
    pad: vec4<f32>,
};
@group(0) @binding(0) var<uniform> g: Globals;
struct VsOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) col: vec4<f32>,
};
@vertex fn vs_main(@location(0) p: vec3<f32>, @location(1) c: vec4<f32>) -> VsOut {
    let h = vec4<f32>(p, 1.0);
    let vp = vec4<f32>(dot(g.v0, h), dot(g.v1, h), dot(g.v2, h), 1.0);
    var o: VsOut;
    o.pos = vec4<f32>(dot(g.p0, vp), dot(g.p1, vp), dot(g.p2, vp), dot(g.p3, vp));
    o.col = c;
    return o;
}
@fragment fn fs_main(v: VsOut) -> @location(0) vec4<f32> {
    return v.col;
}
";

fn build_pipe(
    device: &wgpu::Device,
    layout: &wgpu::PipelineLayout,
    module: &wgpu::ShaderModule,
    samples: u32,
) -> wgpu::RenderPipeline {
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("world overlay"),
        layout: Some(layout),
        vertex: wgpu::VertexState {
            module,
            entry_point: Some("vs_main"),
            compilation_options: Default::default(),
            buffers: &[wgpu::VertexBufferLayout {
                array_stride: VERT_BYTES,
                step_mode: wgpu::VertexStepMode::Vertex,
                attributes: &[
                    wgpu::VertexAttribute {
                        format: wgpu::VertexFormat::Float32x3,
                        offset: 0,
                        shader_location: 0,
                    },
                    wgpu::VertexAttribute {
                        format: wgpu::VertexFormat::Unorm8x4,
                        offset: 12,
                        shader_location: 1,
                    },
                ],
            }],
        },
        primitive: wgpu::PrimitiveState {
            topology: wgpu::PrimitiveTopology::TriangleList,
            ..Default::default()
        },
        depth_stencil: Some(wgpu::DepthStencilState {
            format: DEPTH_FORMAT,
            depth_write_enabled: false,
            depth_compare: wgpu::CompareFunction::Always,
            stencil: Default::default(),
            bias: Default::default(),
        }),
        multisample: wgpu::MultisampleState {
            count: samples.max(1),
            ..Default::default()
        },
        fragment: Some(wgpu::FragmentState {
            module,
            entry_point: Some("fs_main"),
            compilation_options: Default::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format: COLOR_FORMAT,
                blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                write_mask: wgpu::ColorWrites::ALL,
            })],
        }),
        multiview: None,
        cache: None,
    })
}

impl WorldOverlayGpu {
    pub(crate) fn new(device: &wgpu::Device, samples: u32) -> Self {
        let vbuf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("world overlay verts"),
            size: VERT_BYTES * MAX_VERTS as u64,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let ubuf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("world overlay uniforms"),
            size: UBUF_BYTES,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("world overlay"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
        });
        let bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("world overlay"),
            layout: &bgl,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: ubuf.as_entire_binding(),
            }],
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("world overlay"),
            bind_group_layouts: &[&bgl],
            push_constant_ranges: &[],
        });
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("world overlay"),
            source: wgpu::ShaderSource::Wgsl(WORLD_OVERLAY_WGSL.into()),
        });
        let pipe = build_pipe(device, &layout, &module, samples);
        Self {
            vbuf,
            ubuf,
            bg,
            layout,
            module,
            pipe,
            samples: samples.max(1),
        }
    }

    pub(crate) fn upload(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        samples: u32,
        cam: &Camera,
        widen: f32,
        verts: &[WorldVert],
    ) -> u32 {
        let s = samples.max(1);
        if self.samples != s {
            self.pipe = build_pipe(device, &self.layout, &self.module, s);
            self.samples = s;
        }
        let n = (verts.len().min(MAX_VERTS) / 3) * 3;
        if n == 0 {
            return 0;
        }
        let proj = proj_rows(cam, widen);
        let mut u = [0.0f32; 32];
        for (i, r) in cam.view.iter().enumerate() {
            u[i * 4..i * 4 + 4].copy_from_slice(r);
        }
        for (i, r) in proj.iter().enumerate() {
            u[12 + i * 4..12 + i * 4 + 4].copy_from_slice(r);
        }
        queue.write_buffer(&self.ubuf, 0, bytemuck::cast_slice(&u));
        queue.write_buffer(&self.vbuf, 0, bytemuck::cast_slice(&verts[..n]));
        n as u32
    }

    pub(crate) fn record(&self, pass: &mut wgpu::RenderPass<'_>, cam: &Camera, w: u32, h: u32, n_verts: u32) {
        if n_verts == 0 {
            return;
        }
        let (kx, ky) = (w as f32 / 640.0, h as f32 / 480.0);
        let v = cam.vp;
        if v[2] > 0.0 && v[3] > 0.0 {
            let left = (v[0] * kx).clamp(0.0, w as f32);
            let top = (v[1] * ky).clamp(0.0, h as f32);
            pass.set_viewport(
                left,
                top,
                (v[2] * kx).min(w as f32 - left).max(1.0),
                (v[3] * ky).min(h as f32 - top).max(1.0),
                (1.0 - v[5]).clamp(0.0, 1.0),
                (1.0 - v[4]).clamp(0.0, 1.0),
            );
        } else {
            pass.set_viewport(0.0, 0.0, w.max(1) as f32, h.max(1) as f32, 0.0, 1.0);
        }
        pass.set_scissor_rect(0, 0, w.max(1), h.max(1));
        pass.set_pipeline(&self.pipe);
        pass.set_bind_group(0, &self.bg, &[]);
        pass.set_vertex_buffer(0, self.vbuf.slice(..));
        pass.draw(0..n_verts, 0..1);
    }
}

/// Find the draw index immediately after the last fight-camera world draw so the overlay
/// renders in front of the stage/fighters and behind Melee's trailing HUD draws.
pub(crate) fn find_world_end(draws: &[DrawCmd], cam: &Camera) -> usize {
    if cam.proj[0] as u32 != 0 {
        return draws.len();
    }
    let p11 = cam.proj[3];
    let tol = 0.05 * p11.abs().max(1.0);
    let mut last_world = None;
    for (i, d) in draws.iter().enumerate() {
        if d.copy.is_some() {
            continue;
        }
        let Some(p) = proj_of(d) else { continue };
        if is_ortho(&p) || corner_pinned(&p) || fullscreen_4x3(&p) || !full_viewport(d) {
            continue;
        }
        if (p[1][1] - p11).abs() <= tol {
            last_world = Some(i);
        }
    }
    last_world.map_or(draws.len(), |i| i + 1)
}
