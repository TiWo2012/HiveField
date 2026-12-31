//! Headless GPU tests: run against whatever Vulkan device is available
//! (SwiftShader / lavapipe in CI via VK_ICD_FILENAMES, a real GPU locally).

use hivefield_gfx::{
    AddressMode, BlendMode, BufferDesc, BufferKind, ClearValue, DrawCmd, FilterMode, PipelineDesc,
    PrimitiveTopology, Rhi, Scissor, SurfaceTarget, TextureDesc, TextureFormat, TextureUpdate,
    VertexAttribute, VertexBufferLayout, VertexFormat, VertexStep,
};
use hivefield_gfx_vk::{VkBackend, VkOptions};

const TEST_WGSL: &str = r#"
struct Push { screen: vec2<f32>, pad: vec2<f32> }
var<push_constant> push: Push;

struct VsOut {
  @builtin(position) pos: vec4<f32>,
  @location(0) uv: vec2<f32>,
  @location(1) color: vec4<f32>,
  @location(2) @interpolate(flat) mode: f32,
}

@vertex
fn vs(
  @location(0) pos: vec2<f32>,
  @location(1) uv: vec2<f32>,
  @location(2) rect: vec4<f32>,
  @location(3) uv_rect: vec4<f32>,
  @location(4) color: vec4<f32>,
  @location(5) params: vec4<f32>,
) -> VsOut {
  let p = rect.xy + pos * rect.zw;
  var o: VsOut;
  o.pos = vec4<f32>(p.x / push.screen.x * 2.0 - 1.0, 1.0 - p.y / push.screen.y * 2.0, 0.0, 1.0);
  o.uv = uv_rect.xy + uv * (uv_rect.zw - uv_rect.xy);
  o.color = color;
  o.mode = params.x;
  return o;
}

@group(0) @binding(0) var tex: texture_2d<f32>;
@group(0) @binding(1) var samp: sampler;

@fragment
fn fs(i: VsOut) -> @location(0) vec4<f32> {
  let t = textureSample(tex, samp, i.uv);
  if (i.mode > 0.5) {
    return vec4<f32>(i.color.rgb, i.color.a * t.r);
  }
  return t * i.color;
}
"#;

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Vertex {
    pos: [f32; 2],
    uv: [f32; 2],
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Instance {
    rect: [f32; 4],
    uv_rect: [f32; 4],
    color: [f32; 4],
    params: [f32; 4],
}

fn quad_vertices() -> [Vertex; 4] {
    [
        Vertex {
            pos: [0.0, 0.0],
            uv: [0.0, 0.0],
        },
        Vertex {
            pos: [1.0, 0.0],
            uv: [1.0, 0.0],
        },
        Vertex {
            pos: [0.0, 1.0],
            uv: [0.0, 1.0],
        },
        Vertex {
            pos: [1.0, 1.0],
            uv: [1.0, 1.0],
        },
    ]
}

struct Fixture {
    backend: VkBackend,
    surface: hivefield_gfx::SurfaceId,
    pipeline: hivefield_gfx::PipelineId,
    vb: hivefield_gfx::BufferId,
    ib: hivefield_gfx::BufferId,
    tex: hivefield_gfx::TextureId,
}

fn setup(width: u32, height: u32) -> Fixture {
    let options = VkOptions {
        allow_software: true,
        app_name: "hivefield-test".into(),
        validation: false,
    };
    let mut backend = VkBackend::new(&options, None).expect("vulkan backend");
    let surface = backend
        .create_surface(SurfaceTarget::Offscreen { width, height })
        .expect("offscreen surface");
    let vb = backend
        .create_buffer(BufferDesc {
            size: 4 * std::mem::size_of::<Vertex>() as u64,
            kind: BufferKind::Vertex,
        })
        .unwrap();
    backend
        .write_buffer(vb, 0, bytemuck::cast_slice(&quad_vertices()))
        .unwrap();
    let ib = backend
        .create_buffer(BufferDesc {
            size: 16 * std::mem::size_of::<Instance>() as u64,
            kind: BufferKind::Vertex,
        })
        .unwrap();
    let tex = backend
        .create_texture(TextureDesc {
            width: 2,
            height: 2,
            format: TextureFormat::Rgba8Unorm,
            filter: FilterMode::Nearest,
            address: AddressMode::ClampToEdge,
        })
        .unwrap();
    // 2x2 texture: red, green / blue, white
    let pixels: [u8; 16] = [
        255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255, 255, 255, 255, 255,
    ];
    backend
        .update_texture(
            tex,
            &TextureUpdate {
                x: 0,
                y: 0,
                width: 2,
                height: 2,
                data: &pixels,
            },
        )
        .unwrap();
    let pipeline = backend
        .create_pipeline(&PipelineDesc {
            label: "test-quad",
            shader_wgsl: TEST_WGSL,
            vertex_buffers: vec![
                VertexBufferLayout {
                    stride: std::mem::size_of::<Vertex>() as u32,
                    step: VertexStep::PerVertex,
                    attributes: vec![
                        VertexAttribute {
                            location: 0,
                            format: VertexFormat::Float2,
                            offset: 0,
                        },
                        VertexAttribute {
                            location: 1,
                            format: VertexFormat::Float2,
                            offset: 8,
                        },
                    ],
                },
                VertexBufferLayout {
                    stride: std::mem::size_of::<Instance>() as u32,
                    step: VertexStep::PerInstance,
                    attributes: vec![
                        VertexAttribute {
                            location: 2,
                            format: VertexFormat::Float4,
                            offset: 0,
                        },
                        VertexAttribute {
                            location: 3,
                            format: VertexFormat::Float4,
                            offset: 16,
                        },
                        VertexAttribute {
                            location: 4,
                            format: VertexFormat::Float4,
                            offset: 32,
                        },
                        VertexAttribute {
                            location: 5,
                            format: VertexFormat::Float4,
                            offset: 48,
                        },
                    ],
                },
            ],
            push_constant_size: 16,
            blend: BlendMode::Alpha,
            topology: PrimitiveTopology::TriangleStrip,
            sample_count: 1,
        })
        .unwrap();
    Fixture {
        backend,
        surface,
        pipeline,
        vb,
        ib,
        tex,
    }
}

fn render(
    fx: &mut Fixture,
    clear: [f32; 4],
    instances: &[Instance],
    scissor: Option<Scissor>,
) -> Vec<u8> {
    fx.backend
        .write_buffer(fx.ib, 0, bytemuck::cast_slice(instances))
        .unwrap();
    let (w, h) = fx.backend.surface_size(fx.surface).unwrap();
    let token = fx
        .backend
        .begin_frame(fx.surface, ClearValue { color: clear })
        .unwrap()
        .expect("frame");
    let push = [w as f32, h as f32, 0.0, 0.0];
    let push_bytes: &[u8] = unsafe { std::slice::from_raw_parts(push.as_ptr() as *const u8, 16) };
    fx.backend
        .draw(
            token,
            &DrawCmd {
                pipeline: fx.pipeline,
                vertex_buffer: fx.vb,
                instance_buffer: Some(fx.ib),
                first_instance: 0,
                instance_count: instances.len() as u32,
                vertex_count: 4,
                texture: fx.tex,
                push_constants: push_bytes,
                scissor,
            },
        )
        .unwrap();
    fx.backend.end_frame(token).unwrap();
    fx.backend.read_pixels(fx.surface).unwrap()
}

fn pixel(px: &[u8], width: u32, x: u32, y: u32) -> [u8; 4] {
    let i = ((y * width + x) * 4) as usize;
    [px[i], px[i + 1], px[i + 2], px[i + 3]]
}

fn solid_instance(rect: [f32; 4], uv_rect: [f32; 4], color: [f32; 4]) -> Instance {
    Instance {
        rect,
        uv_rect,
        color,
        params: [0.0; 4],
    }
}

#[test]
fn offscreen_clear_reads_back_requested_color() {
    let options = VkOptions {
        allow_software: true,
        app_name: "hivefield-test".into(),
        validation: false,
    };
    let mut backend = VkBackend::new(&options, None).unwrap();
    assert_eq!(backend.backend_name(), "vulkan");
    let surface = backend
        .create_surface(SurfaceTarget::Offscreen {
            width: 4,
            height: 3,
        })
        .unwrap();
    assert_eq!(backend.surface_size(surface).unwrap(), (4, 3));
    let token = backend
        .begin_frame(
            surface,
            ClearValue {
                color: [0.25, 0.5, 0.75, 1.0],
            },
        )
        .unwrap()
        .unwrap();
    backend.end_frame(token).unwrap();
    let px = backend.read_pixels(surface).unwrap();
    assert_eq!(px.len(), 4 * 3 * 4);
    for i in 0..12 {
        let expected = [64u8, 128, 191, 255];
        for (c, e) in px[i * 4..i * 4 + 4].iter().zip(expected) {
            assert!(
                (*c as i32 - e as i32).abs() <= 1,
                "pixel {i}: {:?} != {expected:?}",
                &px[i * 4..i * 4 + 4]
            );
        }
    }
    // Two frames back-to-back reuse the slot correctly.
    let token = backend
        .begin_frame(
            surface,
            ClearValue {
                color: [1.0, 0.0, 0.0, 1.0],
            },
        )
        .unwrap()
        .unwrap();
    backend.end_frame(token).unwrap();
    assert_eq!(
        &backend.read_pixels(surface).unwrap()[0..4],
        &[255, 0, 0, 255]
    );
}

#[test]
fn textured_quad_is_sampled_and_positioned() {
    let mut fx = setup(8, 8);
    // Draw the 2x2 texture scaled into the right half of a 4x4 quad at (2,2).
    let inst = solid_instance(
        [2.0, 2.0, 4.0, 4.0],
        [0.0, 0.0, 1.0, 1.0],
        [1.0, 1.0, 1.0, 1.0],
    );
    let px = render(&mut fx, [0.0, 0.0, 0.0, 1.0], &[inst], None);
    // Outside the quad stays clear.
    assert_eq!(pixel(&px, 8, 0, 0), [0, 0, 0, 255]);
    // Top-left texel is red.
    assert_eq!(pixel(&px, 8, 2, 2), [255, 0, 0, 255]);
    assert_eq!(pixel(&px, 8, 3, 3), [255, 0, 0, 255]);
    // Top-right texel is green.
    assert_eq!(pixel(&px, 8, 4, 2), [0, 255, 0, 255]);
    // Bottom-left is blue, bottom-right is white.
    assert_eq!(pixel(&px, 8, 2, 4), [0, 0, 255, 255]);
    assert_eq!(pixel(&px, 8, 5, 5), [255, 255, 255, 255]);
}

#[test]
fn alpha_blending_mixes_over_clear_color() {
    let mut fx = setup(4, 4);
    let inst = solid_instance(
        [0.0, 0.0, 4.0, 4.0],
        [0.0, 0.0, 0.25, 0.25],
        [1.0, 0.0, 0.0, 0.5],
    );
    let px = render(&mut fx, [0.0, 0.0, 1.0, 1.0], &[inst], None);
    // 50% red over blue -> (0.5, 0, 0.5).
    let p = pixel(&px, 4, 1, 1);
    assert!((p[0] as i32 - 128).abs() <= 1, "{p:?}");
    assert_eq!(p[1], 0);
    assert!((p[2] as i32 - 128).abs() <= 1, "{p:?}");
}

#[test]
fn glyph_mode_uses_red_channel_as_coverage() {
    let mut fx = setup(4, 4);
    // White texel sampled in glyph mode (mode=1): coverage = t.r.
    let inst = Instance {
        rect: [0.0, 0.0, 4.0, 4.0],
        uv_rect: [0.75, 0.75, 0.76, 0.76],
        color: [1.0, 1.0, 1.0, 0.5],
        params: [1.0, 0.0, 0.0, 0.0],
    };
    let px = render(&mut fx, [0.0, 0.0, 0.0, 1.0], &[inst], None);
    let p = pixel(&px, 4, 1, 1);
    // rgb = color.rgb * 0.5 over black (128), alpha stays opaque (dst was 1).
    assert!((p[0] as i32 - 128).abs() <= 1, "{p:?}");
    assert!((p[3] as i32 - 255).abs() <= 1, "{p:?}");
}

#[test]
fn scissor_clips_draws_and_is_clamped() {
    let mut fx = setup(8, 8);
    let inst = solid_instance(
        [0.0, 0.0, 8.0, 8.0],
        [0.0, 0.0, 0.25, 0.25],
        [1.0, 1.0, 1.0, 1.0],
    );
    let px = render(
        &mut fx,
        [0.0, 0.0, 0.0, 1.0],
        &[inst],
        Some(Scissor {
            x: 2,
            y: 2,
            width: 3,
            height: 3,
        }),
    );
    assert_eq!(pixel(&px, 8, 1, 1), [0, 0, 0, 255]);
    assert_eq!(pixel(&px, 8, 2, 2), [255, 0, 0, 255]);
    assert_eq!(pixel(&px, 8, 4, 4), [255, 0, 0, 255]);
    assert_eq!(pixel(&px, 8, 5, 5), [0, 0, 0, 255]);
    // Scissor outside the target (negative / too large) is clamped, not a crash.
    let px = render(
        &mut fx,
        [0.0, 0.0, 0.0, 1.0],
        &[inst],
        Some(Scissor {
            x: -10,
            y: -10,
            width: 14,
            height: 14,
        }),
    );
    assert_eq!(pixel(&px, 8, 3, 3), [255, 0, 0, 255]);
    let px = render(
        &mut fx,
        [0.0, 0.0, 0.0, 1.0],
        &[inst],
        Some(Scissor {
            x: 100,
            y: 100,
            width: 5,
            height: 5,
        }),
    );
    assert_eq!(pixel(&px, 8, 3, 3), [0, 0, 0, 255]);
}

#[test]
fn multiple_instances_and_solid_colored_quad() {
    let mut fx = setup(8, 8);
    let a = solid_instance(
        [0.0, 0.0, 4.0, 4.0],
        [0.0, 0.0, 0.25, 0.25],
        [1.0, 1.0, 1.0, 1.0],
    );
    let b = solid_instance(
        [4.0, 4.0, 4.0, 4.0],
        [0.75, 0.25, 0.75, 0.25],
        [1.0, 1.0, 1.0, 1.0],
    );
    let c = solid_instance(
        [0.0, 4.0, 4.0, 4.0],
        [0.25, 0.75, 0.25, 0.75],
        [1.0, 1.0, 1.0, 1.0],
    );
    let px = render(&mut fx, [0.0, 0.0, 0.0, 1.0], &[a, b, c], None);
    assert_eq!(pixel(&px, 8, 1, 1), [255, 0, 0, 255]);
    assert_eq!(pixel(&px, 8, 5, 5), [0, 255, 0, 255]);
    assert_eq!(pixel(&px, 8, 1, 5), [0, 0, 255, 255]);
    assert_eq!(pixel(&px, 8, 6, 1), [0, 0, 0, 255]);
    // Zero instances draws nothing and is not an error.
    let px = render(&mut fx, [0.0, 0.0, 0.0, 1.0], &[], None);
    assert_eq!(pixel(&px, 8, 1, 1), [0, 0, 0, 255]);
}

#[test]
fn validation_errors_are_reported_not_panics() {
    let mut fx = setup(4, 4);
    let token = fx
        .backend
        .begin_frame(fx.surface, ClearValue { color: [0.0; 4] })
        .unwrap()
        .unwrap();
    let push = [4.0f32, 4.0, 0.0, 0.0];
    let push_bytes: &[u8] = unsafe { std::slice::from_raw_parts(push.as_ptr() as *const u8, 16) };
    // Unknown pipeline.
    let bad = DrawCmd {
        pipeline: hivefield_gfx::PipelineId(9999),
        vertex_buffer: fx.vb,
        instance_buffer: Some(fx.ib),
        first_instance: 0,
        instance_count: 1,
        vertex_count: 4,
        texture: fx.tex,
        push_constants: push_bytes,
        scissor: None,
    };
    assert!(fx.backend.draw(token, &bad).is_err());
    // Push constants larger than the pipeline allows.
    let big = [0u8; 32];
    let bad = DrawCmd {
        push_constants: &big,
        ..bad
    };
    assert!(fx.backend.draw(token, &bad).is_err());
    // Stale frame token.
    let stale = hivefield_gfx::FrameToken {
        surface: fx.surface,
        index: 999,
        generation: 1,
    };
    assert!(fx
        .backend
        .draw(
            stale,
            &DrawCmd {
                pipeline: fx.pipeline,
                push_constants: push_bytes,
                ..bad
            }
        )
        .is_err());
    // Instance buffer presence mismatch.
    let bad = DrawCmd {
        pipeline: fx.pipeline,
        vertex_buffer: fx.vb,
        instance_buffer: None,
        first_instance: 0,
        instance_count: 1,
        vertex_count: 4,
        texture: fx.tex,
        push_constants: push_bytes,
        scissor: None,
    };
    assert!(fx.backend.draw(token, &bad).is_err());
    fx.backend.end_frame(token).unwrap();
    // Unknown buffer write / out-of-bounds write.
    assert!(fx.backend.write_buffer(fx.vb, 1000, &[1, 2, 3, 4]).is_err());
    assert!(fx
        .backend
        .write_buffer(hivefield_gfx::BufferId(4242), 0, &[1])
        .is_err());
    // Texture update size mismatch.
    assert!(fx
        .backend
        .update_texture(
            fx.tex,
            &TextureUpdate {
                x: 0,
                y: 0,
                width: 2,
                height: 2,
                data: &[0; 4]
            }
        )
        .is_err());
    // Window-only readback / offscreen resize.
    assert!(fx.backend.resize_surface(fx.surface, 10, 10).is_err());
    // Bad shader source.
    assert!(fx
        .backend
        .create_pipeline(&PipelineDesc {
            label: "bad",
            shader_wgsl: "this is not wgsl",
            vertex_buffers: vec![],
            push_constant_size: 0,
            blend: BlendMode::None,
            topology: PrimitiveTopology::TriangleList,
            sample_count: 1,
        })
        .is_err());
    // Reading a destroyed surface fails cleanly.
    fx.backend.destroy_surface(fx.surface);
    assert!(fx.backend.read_pixels(fx.surface).is_err());
}

#[test]
fn diagnostics_report_vulkan_and_software_status() {
    let options = VkOptions {
        allow_software: true,
        app_name: "hivefield-test".into(),
        validation: false,
    };
    let backend = VkBackend::new(&options, None).unwrap();
    let info = backend.device_info();
    assert_eq!(info.backend, "vulkan");
    assert!(!info.name.is_empty());
    assert!(info.api_version >= (1, 1, 0));
    assert!(info.software_allowed);
    let diag = backend.diagnostics();
    let keys: Vec<&str> = diag.iter().map(|(k, _)| k.as_str()).collect();
    for key in [
        "backend",
        "device",
        "api",
        "driver",
        "software",
        "software_allowed",
    ] {
        assert!(keys.contains(&key), "missing {key} in {keys:?}");
    }
}
