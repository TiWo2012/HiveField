//! Backend-agnostic rendering hardware interface (RHI) for hiveField's native
//! renderer.
//!
//! Nothing in this crate mentions Vulkan (or any other API): it defines the
//! small set of resource, pipeline and recording operations that
//! `hivefield-render` needs, plus the device-selection policy shared by every
//! backend. `hivefield-gfx-vk` is the only implementation today.
//!
//! Handles (`SurfaceId`, `BufferId`, ...) are opaque integers owned by one
//! backend instance. A backend keeps its native objects in internal tables.

use raw_window_handle::{RawDisplayHandle, RawWindowHandle};

pub mod mock;
pub mod policy;

pub use policy::{select_device, DeviceCandidate, DeviceKind, SelectError};

/// Opaque handle to a backend-owned surface (window or offscreen target).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct SurfaceId(pub u32);
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct BufferId(pub u32);
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct TextureId(pub u32);
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct PipelineId(pub u32);

/// Identifies one in-flight frame on a surface.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct FrameToken {
    pub surface: SurfaceId,
    pub index: u32,
    pub generation: u32,
}

/// A native window to render into, described without naming a graphics API.
#[derive(Clone, Copy)]
pub struct WindowTarget {
    pub window: RawWindowHandle,
    pub display: RawDisplayHandle,
    pub width: u32,
    pub height: u32,
    /// Preferred surface transparency (window background alpha).
    pub transparent: bool,
}

/// What a surface should present to.
#[derive(Clone, Copy)]
pub enum SurfaceTarget {
    Window(WindowTarget),
    Offscreen { width: u32, height: u32 },
}

/// Static description of the selected physical device.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeviceInfo {
    /// Backend name, e.g. `"vulkan"`.
    pub backend: String,
    pub name: String,
    pub kind: DeviceKind,
    pub api_version: (u32, u32, u32),
    pub driver: String,
    /// True when the device is a CPU implementation (lavapipe, SwiftShader).
    pub software: bool,
    /// True when the software device was explicitly allowed by the launch flag.
    pub software_allowed: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TextureFormat {
    /// 8-bit RGBA, sampled as linear data.
    Rgba8Unorm,
    /// 8-bit RGBA, sampled with sRGB decoding.
    Rgba8UnormSrgb,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FilterMode {
    Nearest,
    Linear,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AddressMode {
    ClampToEdge,
    Repeat,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct TextureDesc {
    pub width: u32,
    pub height: u32,
    pub format: TextureFormat,
    pub filter: FilterMode,
    pub address: AddressMode,
}

/// A rectangular RGBA8 sub-image upload. `data.len()` must be
/// `width * height * 4`.
#[derive(Clone, Copy, Debug)]
pub struct TextureUpdate<'a> {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
    pub data: &'a [u8],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum BufferKind {
    Vertex,
    Index,
    /// Small per-frame data (matrices, parameters).
    Uniform,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct BufferDesc {
    pub size: u64,
    pub kind: BufferKind,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum VertexFormat {
    Float,
    Float2,
    Float3,
    Float4,
    UByte4Norm,
}

impl VertexFormat {
    pub fn size(self) -> u32 {
        match self {
            VertexFormat::Float => 4,
            VertexFormat::Float2 => 8,
            VertexFormat::Float3 => 12,
            VertexFormat::Float4 => 16,
            VertexFormat::UByte4Norm => 4,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct VertexAttribute {
    pub location: u32,
    pub format: VertexFormat,
    pub offset: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum VertexStep {
    PerVertex,
    PerInstance,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VertexBufferLayout {
    pub stride: u32,
    pub step: VertexStep,
    pub attributes: Vec<VertexAttribute>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PrimitiveTopology {
    TriangleList,
    TriangleStrip,
}

/// Alpha blending: `src * src_alpha + dst * (1 - src_alpha)` for colour,
/// with the usual alpha channel accumulation.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum BlendMode {
    None,
    Alpha,
    /// `src * src_alpha + dst` (additive glow / focus rings).
    Additive,
}

/// A graphics pipeline. Shaders are supplied as WGSL source; each backend
/// compiles it to whatever its API consumes (Vulkan: SPIR-V via naga).
#[derive(Clone, Debug)]
pub struct PipelineDesc<'a> {
    pub label: &'a str,
    pub shader_wgsl: &'a str,
    pub vertex_buffers: Vec<VertexBufferLayout>,
    /// Bytes reserved for push constants (vertex stage, then fragment).
    pub push_constant_size: u32,
    pub blend: BlendMode,
    pub topology: PrimitiveTopology,
    pub sample_count: u32,
}

/// Half-open scissor rectangle in framebuffer pixels (top-left origin).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Scissor {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

/// One non-indexed instanced draw call.
#[derive(Clone, Copy, Debug)]
pub struct DrawCmd<'a> {
    pub pipeline: PipelineId,
    /// Per-vertex buffer bound at binding 0.
    pub vertex_buffer: BufferId,
    /// Per-instance buffer bound at binding 1.
    pub instance_buffer: Option<BufferId>,
    pub first_instance: u32,
    pub instance_count: u32,
    /// Number of vertices per instance drawn from `vertex_buffer`
    /// (`vertex_count / 3` triangles for `TriangleList`, 4 for a quad strip).
    pub vertex_count: u32,
    /// Sampled texture bound at `@group(0) @binding(0)` (with its sampler at
    /// binding 1).
    pub texture: TextureId,
    pub push_constants: &'a [u8],
    pub scissor: Option<Scissor>,
}

/// What a framebuffer clear may contain.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ClearValue {
    /// Linear RGBA colour (converted to the surface's encoding by the
    /// backend as needed).
    pub color: [f32; 4],
}

#[derive(Debug, thiserror::Error)]
pub enum GfxError {
    #[error("graphics backend error: {0}")]
    Backend(String),
    #[error("graphics device lost: {0}")]
    DeviceLost(String),
    #[error("{0}")]
    InvalidArgument(String),
    #[error("surface is out of date and must be resized")]
    OutOfDate,
    #[error("unsupported: {0}")]
    Unsupported(String),
}

pub type GfxResult<T> = Result<T, GfxError>;

/// The rendering hardware interface. One value owns the device and all
/// resources created through it.
pub trait Rhi {
    /// Human-readable backend identifier (`"vulkan"`, `"mock"`, ...).
    fn backend_name(&self) -> &'static str;

    /// Information about the device this instance renders with.
    fn device_info(&self) -> &DeviceInfo;

    /// Create a surface for a window or an offscreen target.
    fn create_surface(&mut self, target: SurfaceTarget) -> GfxResult<SurfaceId>;

    /// Change a surface's size (no-op for offscreen targets, which are
    /// resized by re-creating them).
    fn resize_surface(&mut self, surface: SurfaceId, width: u32, height: u32) -> GfxResult<()>;

    /// Current surface dimensions in pixels.
    fn surface_size(&self, surface: SurfaceId) -> GfxResult<(u32, u32)>;

    fn destroy_surface(&mut self, surface: SurfaceId);

    fn create_buffer(&mut self, desc: BufferDesc) -> GfxResult<BufferId>;
    fn write_buffer(&mut self, buffer: BufferId, offset: u64, data: &[u8]) -> GfxResult<()>;

    fn create_texture(&mut self, desc: TextureDesc) -> GfxResult<TextureId>;
    fn update_texture(&mut self, texture: TextureId, update: &TextureUpdate<'_>) -> GfxResult<()>;

    fn create_pipeline(&mut self, desc: &PipelineDesc<'_>) -> GfxResult<PipelineId>;

    /// Start a frame: waits for the previous frame using this slot, acquires
    /// an image, and begins the render pass with `clear`.
    ///
    /// Returns `Ok(None)` when the surface cannot be presented right now
    /// (minimised, zero-sized, or the swapchain was rebuilt); callers should
    /// simply skip rendering this iteration.
    fn begin_frame(
        &mut self,
        surface: SurfaceId,
        clear: ClearValue,
    ) -> GfxResult<Option<FrameToken>>;

    /// Record one draw call into the current frame.
    fn draw(&mut self, frame: FrameToken, cmd: &DrawCmd<'_>) -> GfxResult<()>;

    /// Finish recording, submit, and present.
    fn end_frame(&mut self, frame: FrameToken) -> GfxResult<()>;

    /// Block until the device is idle.
    fn wait_idle(&mut self) -> GfxResult<()>;

    /// Read back an offscreen surface as tightly packed RGBA8 rows from the
    /// top-left corner. Fails for window surfaces.
    fn read_pixels(&mut self, surface: SurfaceId) -> GfxResult<Vec<u8>>;

    /// A short multi-line report for `--doctor`, including the API version,
    /// device name, software status and any notable capability flags.
    fn diagnostics(&self) -> Vec<(String, String)> {
        let info = self.device_info();
        vec![
            ("backend".into(), info.backend.clone()),
            ("device".into(), info.name.clone()),
            (
                "api".into(),
                format!(
                    "{}.{}.{}",
                    info.api_version.0, info.api_version.1, info.api_version.2
                ),
            ),
            ("driver".into(), info.driver.clone()),
            ("software".into(), info.software.to_string()),
            ("software_allowed".into(), info.software_allowed.to_string()),
        ]
    }
}
