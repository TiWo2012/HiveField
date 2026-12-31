//! An in-memory recording backend.
//!
//! It implements the same [`Rhi`] trait as the Vulkan backend and records
//! every call, which lets renderer tests assert on exact draw lists without a
//! GPU. Its offscreen "pixels" are a flat clear-colour fill.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use crate::{
    policy::DeviceKind, BufferDesc, BufferId, ClearValue, DeviceInfo, DrawCmd, FrameToken,
    GfxError, GfxResult, PipelineDesc, PipelineId, Rhi, SurfaceId, SurfaceTarget, TextureDesc,
    TextureId, TextureUpdate,
};

#[derive(Clone, Debug)]
pub enum RecordedCall {
    CreateSurface(SurfaceId),
    ResizeSurface(SurfaceId, u32, u32),
    CreateBuffer(BufferId, BufferDesc),
    WriteBuffer(BufferId, u64, usize),
    CreateTexture(TextureId, TextureDesc),
    UpdateTexture(TextureId, u32, u32, u32, u32),
    CreatePipeline(PipelineId, String),
    BeginFrame {
        surface: SurfaceId,
        clear: ClearValue,
    },
    Draw(DrawRecord),
    EndFrame {
        surface: SurfaceId,
    },
    SkipFrame(SurfaceId),
    DestroySurface(SurfaceId),
    ReadPixels(SurfaceId),
}

#[derive(Clone, Debug, PartialEq)]
pub struct DrawRecord {
    pub pipeline: PipelineId,
    pub vertex_buffer: BufferId,
    pub instance_buffer: Option<BufferId>,
    pub first_instance: u32,
    pub instance_count: u32,
    pub vertex_count: u32,
    pub texture: TextureId,
    pub push_constants: Vec<u8>,
    pub scissor: Option<crate::Scissor>,
}

/// Shared call log; cloneable so tests can inspect it while the backend is
/// owned by a renderer.
#[derive(Clone, Default)]
pub struct Recorder(Arc<Mutex<Vec<RecordedCall>>>);

impl Recorder {
    pub fn calls(&self) -> Vec<RecordedCall> {
        self.0.lock().unwrap().clone()
    }
    fn push(&self, call: RecordedCall) {
        self.0.lock().unwrap().push(call);
    }
    pub fn draws(&self) -> Vec<DrawRecord> {
        self.calls()
            .into_iter()
            .filter_map(|c| match c {
                RecordedCall::Draw(d) => Some(d),
                _ => None,
            })
            .collect()
    }
}

#[derive(Clone)]
struct SurfaceState {
    width: u32,
    height: u32,
    offscreen: bool,
    clear: [f32; 4],
    generation: u32,
    frames: u32,
}

pub struct MockBackend {
    recorder: Recorder,
    info: DeviceInfo,
    next_id: u32,
    surfaces: HashMap<u32, SurfaceState>,
    buffers: HashMap<u32, BufferDesc>,
    textures: HashMap<u32, TextureDesc>,
    pipelines: HashMap<u32, String>,
    /// Simulated minimise: `begin_frame` returns `Ok(None)`.
    pub suspended: bool,
    pub fail_next_acquire: bool,
}

impl Default for MockBackend {
    fn default() -> Self {
        Self::new()
    }
}

impl MockBackend {
    pub fn new() -> Self {
        Self {
            recorder: Recorder::default(),
            info: DeviceInfo {
                backend: "mock".into(),
                name: "Mock Device".into(),
                kind: DeviceKind::DiscreteGpu,
                api_version: (1, 3, 0),
                driver: "mock 1.0".into(),
                software: false,
                software_allowed: false,
            },
            next_id: 1,
            surfaces: HashMap::new(),
            buffers: HashMap::new(),
            textures: HashMap::new(),
            pipelines: HashMap::new(),
            suspended: false,
            fail_next_acquire: false,
        }
    }

    pub fn recorder(&self) -> Recorder {
        self.recorder.clone()
    }

    fn alloc(&mut self) -> u32 {
        let id = self.next_id;
        self.next_id += 1;
        id
    }
}

impl Rhi for MockBackend {
    fn backend_name(&self) -> &'static str {
        "mock"
    }
    fn device_info(&self) -> &DeviceInfo {
        &self.info
    }

    fn create_surface(&mut self, target: SurfaceTarget) -> GfxResult<SurfaceId> {
        let (width, height, offscreen) = match target {
            SurfaceTarget::Window(w) => (w.width.max(1), w.height.max(1), false),
            SurfaceTarget::Offscreen { width, height } => (width.max(1), height.max(1), true),
        };
        let id = SurfaceId(self.alloc());
        self.surfaces.insert(
            id.0,
            SurfaceState {
                width,
                height,
                offscreen,
                clear: [0.0; 4],
                generation: 1,
                frames: 0,
            },
        );
        self.recorder.push(RecordedCall::CreateSurface(id));
        Ok(id)
    }

    fn resize_surface(&mut self, surface: SurfaceId, width: u32, height: u32) -> GfxResult<()> {
        let s = self.surface_mut(surface)?;
        s.width = width.max(1);
        s.height = height.max(1);
        s.generation += 1;
        self.recorder
            .push(RecordedCall::ResizeSurface(surface, width, height));
        Ok(())
    }

    fn surface_size(&self, surface: SurfaceId) -> GfxResult<(u32, u32)> {
        let s = self
            .surfaces
            .get(&surface.0)
            .ok_or_else(|| GfxError::InvalidArgument(format!("unknown surface {:?}", surface)))?;
        Ok((s.width, s.height))
    }

    fn destroy_surface(&mut self, surface: SurfaceId) {
        self.surfaces.remove(&surface.0);
        self.recorder.push(RecordedCall::DestroySurface(surface));
    }

    fn create_buffer(&mut self, desc: BufferDesc) -> GfxResult<BufferId> {
        if desc.size == 0 {
            return Err(GfxError::InvalidArgument(
                "buffer size must be non-zero".into(),
            ));
        }
        let id = BufferId(self.alloc());
        self.buffers.insert(id.0, desc);
        self.recorder.push(RecordedCall::CreateBuffer(id, desc));
        Ok(id)
    }

    fn write_buffer(&mut self, buffer: BufferId, offset: u64, data: &[u8]) -> GfxResult<()> {
        let desc = self
            .buffers
            .get(&buffer.0)
            .ok_or_else(|| GfxError::InvalidArgument(format!("unknown buffer {:?}", buffer)))?;
        if offset + data.len() as u64 > desc.size {
            return Err(GfxError::InvalidArgument(format!(
                "write of {} bytes at offset {offset} exceeds buffer size {}",
                data.len(),
                desc.size
            )));
        }
        self.recorder
            .push(RecordedCall::WriteBuffer(buffer, offset, data.len()));
        Ok(())
    }

    fn create_texture(&mut self, desc: TextureDesc) -> GfxResult<TextureId> {
        if desc.width == 0 || desc.height == 0 {
            return Err(GfxError::InvalidArgument(
                "texture dimensions must be non-zero".into(),
            ));
        }
        let id = TextureId(self.alloc());
        self.textures.insert(id.0, desc);
        self.recorder.push(RecordedCall::CreateTexture(id, desc));
        Ok(id)
    }

    fn update_texture(&mut self, texture: TextureId, update: &TextureUpdate<'_>) -> GfxResult<()> {
        let desc = self
            .textures
            .get(&texture.0)
            .ok_or_else(|| GfxError::InvalidArgument(format!("unknown texture {:?}", texture)))?;
        let expected = (update.width * update.height * 4) as usize;
        if update.data.len() != expected
            || update.x + update.width > desc.width
            || update.y + update.height > desc.height
        {
            return Err(GfxError::InvalidArgument(
                "texture update out of bounds or wrong size".into(),
            ));
        }
        self.recorder.push(RecordedCall::UpdateTexture(
            texture,
            update.x,
            update.y,
            update.width,
            update.height,
        ));
        Ok(())
    }

    fn create_pipeline(&mut self, desc: &PipelineDesc<'_>) -> GfxResult<PipelineId> {
        if desc.shader_wgsl.trim().is_empty() {
            return Err(GfxError::InvalidArgument("empty shader".into()));
        }
        let id = PipelineId(self.alloc());
        self.pipelines.insert(id.0, desc.label.to_string());
        self.recorder
            .push(RecordedCall::CreatePipeline(id, desc.label.to_string()));
        Ok(id)
    }

    fn begin_frame(
        &mut self,
        surface: SurfaceId,
        clear: ClearValue,
    ) -> GfxResult<Option<FrameToken>> {
        if self.fail_next_acquire {
            self.fail_next_acquire = false;
            return Err(GfxError::OutOfDate);
        }
        if self.suspended {
            self.surface_mut(surface)?;
            self.recorder.push(RecordedCall::SkipFrame(surface));
            return Ok(None);
        }
        let (index, generation) = {
            let s = self.surface_mut(surface)?;
            s.clear = clear.color;
            s.frames += 1;
            (s.frames, s.generation)
        };
        let token = FrameToken {
            surface,
            index,
            generation,
        };
        self.recorder
            .push(RecordedCall::BeginFrame { surface, clear });
        Ok(Some(token))
    }

    fn draw(&mut self, frame: FrameToken, cmd: &DrawCmd<'_>) -> GfxResult<()> {
        let s = self
            .surfaces
            .get(&frame.surface.0)
            .ok_or_else(|| GfxError::InvalidArgument("unknown frame surface".into()))?;
        if frame.generation != s.generation || frame.index != s.frames {
            return Err(GfxError::InvalidArgument("stale frame token".into()));
        }
        self.recorder.push(RecordedCall::Draw(DrawRecord {
            pipeline: cmd.pipeline,
            vertex_buffer: cmd.vertex_buffer,
            instance_buffer: cmd.instance_buffer,
            first_instance: cmd.first_instance,
            instance_count: cmd.instance_count,
            vertex_count: cmd.vertex_count,
            texture: cmd.texture,
            push_constants: cmd.push_constants.to_vec(),
            scissor: cmd.scissor,
        }));
        Ok(())
    }

    fn end_frame(&mut self, frame: FrameToken) -> GfxResult<()> {
        self.surfaces
            .get(&frame.surface.0)
            .ok_or_else(|| GfxError::InvalidArgument("unknown frame surface".into()))?;
        self.recorder.push(RecordedCall::EndFrame {
            surface: frame.surface,
        });
        Ok(())
    }

    fn wait_idle(&mut self) -> GfxResult<()> {
        Ok(())
    }

    fn read_pixels(&mut self, surface: SurfaceId) -> GfxResult<Vec<u8>> {
        let (width, height, clear) = {
            let s = self.surface_mut(surface)?;
            if !s.offscreen {
                return Err(GfxError::Unsupported(
                    "read_pixels on a window surface".into(),
                ));
            }
            (s.width, s.height, s.clear)
        };
        self.recorder.push(RecordedCall::ReadPixels(surface));
        // Clear colour is linear; offscreen mock pixels store it as 8-bit
        // straight alpha (linear channel value, no sRGB encoding).
        let mut px = Vec::with_capacity((width * height * 4) as usize);
        for _ in 0..width * height {
            for c in clear {
                px.push((c.clamp(0.0, 1.0) * 255.0).round() as u8);
            }
        }
        Ok(px)
    }
}

impl MockBackend {
    fn surface_mut(&mut self, surface: SurfaceId) -> GfxResult<&mut SurfaceState> {
        self.surfaces
            .get_mut(&surface.0)
            .ok_or_else(|| GfxError::InvalidArgument(format!("unknown surface {:?}", surface)))
    }
}
