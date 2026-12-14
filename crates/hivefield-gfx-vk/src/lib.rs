//! Vulkan implementation of [`hivefield_gfx::Rhi`].
//!
//! One code path on every platform: native Vulkan on Linux and Windows,
//! MoltenVK (`VK_KHR_portability_enumeration` + the portability subset) on
//! macOS. There is no fallback backend; a CPU device (lavapipe, SwiftShader)
//! is only used when the caller explicitly allows software rendering.

mod init;
mod resources;
mod surface;

use std::ffi::{CStr, c_void};

use ash::vk;
use hivefield_gfx::{
    BufferDesc, BufferId, ClearValue, DeviceInfo, DrawCmd, FrameToken, GfxError, GfxResult,
    PipelineDesc, PipelineId, Rhi, SurfaceId, SurfaceTarget, TextureDesc, TextureId,
    TextureUpdate, WindowTarget,
};

pub(crate) struct GpuBuffer {
    pub buffer: vk::Buffer,
    pub memory: vk::DeviceMemory,
    pub mapped: *mut u8,
    pub size: u64,
}

pub(crate) struct GpuTexture {
    pub image: vk::Image,
    pub memory: vk::DeviceMemory,
    pub view: vk::ImageView,
    pub sampler: vk::Sampler,
    pub set: vk::DescriptorSet,
    pub desc: TextureDesc,
    pub layout: vk::ImageLayout,
}

pub(crate) struct GpuPipeline {
    pub layout: vk::PipelineLayout,
    pub pipelines: [vk::Pipeline; resources::FormatClass::COUNT],
    pub push_size: u32,
    pub has_instance: bool,
}

/// Creation options for [`VkBackend`].
#[derive(Clone, Debug)]
pub struct VkOptions {
    /// Explicit opt-in for CPU devices (`--software-vulkan`).
    pub allow_software: bool,
    /// Application name reported to the driver.
    pub app_name: String,
    /// Enable the Khronos validation layer when it is installed.
    pub validation: bool,
}

impl Default for VkOptions {
    fn default() -> Self {
        Self {
            allow_software: false,
            app_name: "hiveField".into(),
            validation: cfg!(debug_assertions) && std::env::var_os("HF_VK_VALIDATION").is_some(),
        }
    }
}

pub(crate) struct ActiveFrame {
    pub token: FrameToken,
    pub slot: usize,
    pub cmd: vk::CommandBuffer,
}

/// The Vulkan RHI backend. See the crate docs for the platform story.
pub struct VkBackend {
    #[allow(dead_code)]
    pub(crate) entry: ash::Entry,
    pub(crate) instance: ash::Instance,
    pub(crate) surface_loader: ash::khr::surface::Instance,
    pub(crate) swapchain_loader: ash::khr::swapchain::Device,
    pub(crate) physical_device: vk::PhysicalDevice,
    pub(crate) device: ash::Device,
    pub(crate) queue: vk::Queue,
    pub(crate) queue_family: u32,
    pub(crate) command_pool: vk::CommandPool,
    pub(crate) mem_props: vk::PhysicalDeviceMemoryProperties,
    pub(crate) info: DeviceInfo,
    pub(crate) extra_diag: Vec<(String, String)>,
    pub(crate) descriptor_set_layout: vk::DescriptorSetLayout,
    pub(crate) descriptor_pool: vk::DescriptorPool,
    pub(crate) render_passes: resources::RenderPasses,
    pub(crate) next_id: u32,
    pub(crate) buffers: Vec<Option<GpuBuffer>>,
    pub(crate) textures: Vec<Option<GpuTexture>>,
    pub(crate) pipelines: Vec<Option<GpuPipeline>>,
    pub(crate) surfaces: Vec<Option<surface::Surface>>,
    pub(crate) pending_window_surface: Option<vk::SurfaceKHR>,
    /// Extra XCB connections opened for `VK_KHR_xcb_surface` when the loader
    /// doesn't expose `VK_KHR_xlib_surface` (e.g. SwiftShader).
    pub(crate) xcb_conns: Vec<*mut c_void>,
    pub(crate) active: Option<ActiveFrame>,
    #[cfg(target_os = "macos")]
    pub(crate) macos_surface_loader: ash::mvk::macos_surface::Instance,
    #[allow(dead_code)]
    pub(crate) debug_utils: Option<(ash::ext::debug_utils::Instance, vk::DebugUtilsMessengerEXT)>,
}

impl VkBackend {
    /// Create a backend and select a device.
    ///
    /// When `window` is supplied, the window surface is created first so
    /// device selection can require present support for it; the surface is
    /// handed to the first `create_surface(Window(..))` call. Offscreen-only
    /// callers (tests, snapshot rendering) pass `None`.
    pub fn new(options: &VkOptions, window: Option<WindowTarget>) -> GfxResult<Self> {
        init::create_backend(options, window)
    }
}

fn map_vk(result: Result<(), vk::Result>, what: &str) -> GfxResult<()> {
    match result {
        Ok(()) => Ok(()),
        Err(vk::Result::ERROR_OUT_OF_DATE_KHR) => Err(GfxError::OutOfDate),
        Err(e) => Err(GfxError::Backend(format!("{what}: {e:?}"))),
    }
}

impl Rhi for VkBackend {
    fn backend_name(&self) -> &'static str {
        "vulkan"
    }

    fn device_info(&self) -> &DeviceInfo {
        &self.info
    }

    fn create_surface(&mut self, target: SurfaceTarget) -> GfxResult<SurfaceId> {
        surface::create_surface(self, target)
    }

    fn resize_surface(&mut self, surface: SurfaceId, width: u32, height: u32) -> GfxResult<()> {
        surface::resize_surface(self, surface, width, height)
    }

    fn surface_size(&self, surface: SurfaceId) -> GfxResult<(u32, u32)> {
        let s = self
            .surfaces
            .get(surface.0 as usize)
            .and_then(|s| s.as_ref())
            .ok_or_else(|| GfxError::InvalidArgument(format!("unknown surface {}", surface.0)))?;
        Ok((s.width, s.height))
    }

    fn destroy_surface(&mut self, surface: SurfaceId) {
        let taken = self
            .surfaces
            .get_mut(surface.0 as usize)
            .and_then(|s| s.take());
        if let Some(s) = taken {
            unsafe { surface::destroy_surface(self, &s) };
        }
        if self.active.as_ref().map(|a| a.token.surface) == Some(surface) {
            self.active = None;
        }
    }

    fn create_buffer(&mut self, desc: BufferDesc) -> GfxResult<BufferId> {
        resources::create_buffer(self, desc)
    }

    fn write_buffer(&mut self, buffer: BufferId, offset: u64, data: &[u8]) -> GfxResult<()> {
        resources::write_buffer(self, buffer, offset, data)
    }

    fn create_texture(&mut self, desc: TextureDesc) -> GfxResult<TextureId> {
        resources::create_texture(self, desc)
    }

    fn update_texture(&mut self, texture: TextureId, update: &TextureUpdate<'_>) -> GfxResult<()> {
        resources::update_texture(self, texture, update)
    }

    fn create_pipeline(&mut self, desc: &PipelineDesc<'_>) -> GfxResult<PipelineId> {
        let passes = std::mem::replace(&mut self.render_passes, resources::RenderPasses::empty());
        let result = resources::create_pipeline(self, desc, &passes);
        self.render_passes = passes;
        result
    }

    fn begin_frame(&mut self, surface: SurfaceId, clear: ClearValue) -> GfxResult<Option<FrameToken>> {
        surface::begin_frame(self, surface, clear)
    }

    fn draw(&mut self, frame: FrameToken, cmd: &DrawCmd<'_>) -> GfxResult<()> {
        surface::draw(self, frame, cmd)
    }

    fn end_frame(&mut self, frame: FrameToken) -> GfxResult<()> {
        surface::end_frame(self, frame)
    }

    fn wait_idle(&mut self) -> GfxResult<()> {
        unsafe {
            self.device
                .device_wait_idle()
                .map_err(|e| GfxError::Backend(format!("vkDeviceWaitIdle: {e:?}")))
        }
    }

    fn read_pixels(&mut self, surface: SurfaceId) -> GfxResult<Vec<u8>> {
        surface::read_pixels(self, surface)
    }

    fn diagnostics(&self) -> Vec<(String, String)> {
        let mut out = vec![
            ("backend".into(), self.info.backend.clone()),
            ("device".into(), self.info.name.clone()),
            (
                "api".into(),
                format!("{}.{}.{}", self.info.api_version.0, self.info.api_version.1, self.info.api_version.2),
            ),
            ("driver".into(), self.info.driver.clone()),
            ("software".into(), self.info.software.to_string()),
            ("software_allowed".into(), self.info.software_allowed.to_string()),
        ];
        out.extend(self.extra_diag.iter().cloned());
        out
    }
}

impl Drop for VkBackend {
    fn drop(&mut self) {
        unsafe {
            let _ = self.device.device_wait_idle();
            self.active = None;
            let surfaces: Vec<_> = self.surfaces.drain(..).flatten().collect();
            for s in surfaces {
                surface::destroy_surface(self, &s);
            }
            for t in self.textures.drain(..).flatten() {
                self.device.destroy_sampler(t.sampler, None);
                self.device.destroy_image_view(t.view, None);
                self.device.destroy_image(t.image, None);
                self.device.free_memory(t.memory, None);
            }
            for b in self.buffers.drain(..).flatten() {
                if !b.mapped.is_null() {
                    self.device.unmap_memory(b.memory);
                }
                self.device.destroy_buffer(b.buffer, None);
                self.device.free_memory(b.memory, None);
            }
            for p in self.pipelines.drain(..).flatten() {
                for pipeline in p.pipelines {
                    if pipeline != vk::Pipeline::null() {
                        self.device.destroy_pipeline(pipeline, None);
                    }
                }
                self.device.destroy_pipeline_layout(p.layout, None);
            }
            self.render_passes.destroy(&self.device);
            self.device.destroy_descriptor_pool(self.descriptor_pool, None);
            self.device.destroy_descriptor_set_layout(self.descriptor_set_layout, None);
            self.device.destroy_command_pool(self.command_pool, None);
            self.device.destroy_device(None);
            if let Some((loader, messenger)) = self.debug_utils.take() {
                loader.destroy_debug_utils_messenger(messenger, None);
            }
            #[cfg(target_os = "linux")]
            for conn in self.xcb_conns.drain(..) {
                unsafe { init::xcb::disconnect(conn) };
            }
            self.instance.destroy_instance(None);
        }
    }
}

/// Helper used by tests and diagnostics: stringify a Vulkan error.
pub(crate) fn vk_err(what: &str, e: impl std::fmt::Debug) -> GfxError {
    GfxError::Backend(format!("{what}: {e:?}"))
}

pub(crate) fn cstr_to_string(ptr: &[std::ffi::c_char]) -> String {
    unsafe { CStr::from_ptr(ptr.as_ptr()) }.to_string_lossy().into_owned()
}

#[allow(dead_code)]
fn _assert_send(_: &dyn Fn(*mut c_void)) {}
