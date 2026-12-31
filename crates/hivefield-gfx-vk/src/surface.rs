//! Surfaces (swapchains and offscreen images), frame recording and readback.

use ash::vk;
use hivefield_gfx::{
    ClearValue, DrawCmd, FrameToken, GfxError, GfxResult, Scissor, SurfaceId, SurfaceTarget,
    WindowTarget,
};

use crate::{
    init::create_window_surface as create_vk_window_surface,
    resources::{self, push_at, FormatClass},
    vk_err, ActiveFrame, VkBackend,
};

pub(crate) struct FrameSlot {
    pub cmd: vk::CommandBuffer,
    pub image_available: vk::Semaphore,
    pub render_finished: vk::Semaphore,
    pub fence: vk::Fence,
}

pub(crate) struct WindowSurface {
    pub surface: vk::SurfaceKHR,
    pub swapchain: vk::SwapchainKHR,
    pub extent: vk::Extent2D,
    pub format_class: FormatClass,
    pub render_pass: vk::RenderPass,
    pub images: Vec<vk::Image>,
    pub framebuffers: Vec<vk::Framebuffer>,
    pub views: Vec<vk::ImageView>,
    pub slots: Vec<FrameSlot>,
    pub need_recreate: bool,
    pub image_index: u32,
}

pub(crate) struct OffscreenSurface {
    pub image: vk::Image,
    pub memory: vk::DeviceMemory,
    pub view: vk::ImageView,
    pub framebuffer: vk::Framebuffer,
    pub render_pass: vk::RenderPass,
    pub slot: FrameSlot,
}

pub(crate) enum SurfaceKind {
    Window(WindowSurface),
    Offscreen(OffscreenSurface),
}

pub(crate) struct Surface {
    pub kind: SurfaceKind,
    pub width: u32,
    pub height: u32,
    pub generation: u32,
    pub frame_counter: u32,
}

impl Surface {
    fn format_class(&self) -> FormatClass {
        match &self.kind {
            SurfaceKind::Window(w) => w.format_class,
            SurfaceKind::Offscreen(_) => FormatClass::Rgba8Unorm,
        }
    }
}

pub(crate) fn create_surface(
    backend: &mut VkBackend,
    target: SurfaceTarget,
) -> GfxResult<SurfaceId> {
    unsafe {
        let surface = match target {
            SurfaceTarget::Window(window) => {
                let vk_surface = match backend.pending_window_surface.take() {
                    Some(s) => s,
                    None => {
                        let extent = vk::Extent2D {
                            width: window.width.max(1),
                            height: window.height.max(1),
                        };
                        create_vk_window_surface(
                            &backend.entry,
                            &backend.instance,
                            &window,
                            extent,
                            &mut backend.xcb_conns,
                        )?
                    }
                };
                make_window_surface(backend, vk_surface, window)?
            }
            SurfaceTarget::Offscreen { width, height } => {
                make_offscreen_surface(backend, width, height)?
            }
        };
        let id = backend.next_id as usize;
        backend.next_id += 1;
        push_at(&mut backend.surfaces, id, surface);
        Ok(SurfaceId(id as u32))
    }
}

fn make_slot(backend: &VkBackend) -> GfxResult<FrameSlot> {
    unsafe {
        let cmd = backend
            .device
            .allocate_command_buffers(
                &vk::CommandBufferAllocateInfo::default()
                    .command_pool(backend.command_pool)
                    .level(vk::CommandBufferLevel::PRIMARY)
                    .command_buffer_count(1),
            )
            .map_err(|e| vk_err("vkAllocateCommandBuffers", e))?[0];
        let image_available = backend
            .device
            .create_semaphore(&vk::SemaphoreCreateInfo::default(), None)
            .map_err(|e| vk_err("vkCreateSemaphore", e))?;
        let render_finished = backend
            .device
            .create_semaphore(&vk::SemaphoreCreateInfo::default(), None)
            .map_err(|e| vk_err("vkCreateSemaphore", e))?;
        let fence = backend
            .device
            .create_fence(
                &vk::FenceCreateInfo::default().flags(vk::FenceCreateFlags::SIGNALED),
                None,
            )
            .map_err(|e| vk_err("vkCreateFence", e))?;
        Ok(FrameSlot {
            cmd,
            image_available,
            render_finished,
            fence,
        })
    }
}

unsafe fn destroy_slot(backend: &VkBackend, slot: FrameSlot) {
    unsafe {
        backend.device.destroy_fence(slot.fence, None);
        backend.device.destroy_semaphore(slot.image_available, None);
        backend.device.destroy_semaphore(slot.render_finished, None);
        backend
            .device
            .free_command_buffers(backend.command_pool, &[slot.cmd]);
    }
}

unsafe fn make_window_surface(
    backend: &VkBackend,
    surface: vk::SurfaceKHR,
    window: WindowTarget,
) -> GfxResult<Surface> {
    unsafe {
        let caps = backend
            .surface_loader
            .get_physical_device_surface_capabilities(backend.physical_device, surface)
            .map_err(|e| vk_err("vkGetPhysicalDeviceSurfaceCapabilitiesKHR", e))?;
        let formats = backend
            .surface_loader
            .get_physical_device_surface_formats(backend.physical_device, surface)
            .map_err(|e| vk_err("vkGetPhysicalDeviceSurfaceFormatsKHR", e))?;
        let format = [vk::Format::B8G8R8A8_SRGB, vk::Format::R8G8B8A8_SRGB]
            .into_iter()
            .find(|f| {
                formats
                    .iter()
                    .any(|c| c.format == *f && c.color_space == vk::ColorSpaceKHR::SRGB_NONLINEAR)
            })
            .or_else(|| {
                formats.iter().map(|c| c.format).find(|f| {
                    FormatClass::from_vk(*f).is_some()
                        && formats.iter().any(|c| {
                            c.format == *f && c.color_space == vk::ColorSpaceKHR::SRGB_NONLINEAR
                        })
                })
            })
            .ok_or_else(|| {
                GfxError::Backend(
                    "no supported swapchain format (need BGRA8_SRGB or RGBA8_SRGB)".into(),
                )
            })?;
        let format_class = FormatClass::from_vk(format)
            .ok_or_else(|| GfxError::Backend("unsupported swapchain format".into()))?;
        let render_pass = backend.render_passes.passes[format_class as usize];

        let extent = if caps.current_extent.width != u32::MAX
            && caps.current_extent.width != 0
            && caps.current_extent.height != 0
        {
            caps.current_extent
        } else {
            vk::Extent2D {
                width: window.width.clamp(
                    caps.min_image_extent.width,
                    caps.max_image_extent.width.max(caps.min_image_extent.width),
                ),
                height: window.height.clamp(
                    caps.min_image_extent.height,
                    caps.max_image_extent
                        .height
                        .max(caps.min_image_extent.height),
                ),
            }
        };

        let mut image_count = caps.min_image_count + 1;
        if caps.max_image_count > 0 {
            image_count = image_count.min(caps.max_image_count);
        }
        let supported = caps.supported_composite_alpha;
        let composite_alpha = if window.transparent {
            [
                vk::CompositeAlphaFlagsKHR::INHERIT,
                vk::CompositeAlphaFlagsKHR::PRE_MULTIPLIED,
                vk::CompositeAlphaFlagsKHR::POST_MULTIPLIED,
                vk::CompositeAlphaFlagsKHR::OPAQUE,
            ]
            .into_iter()
            .find(|a| supported.contains(*a))
            .unwrap_or(vk::CompositeAlphaFlagsKHR::OPAQUE)
        } else {
            vk::CompositeAlphaFlagsKHR::OPAQUE
        };

        let swapchain = backend
            .swapchain_loader
            .create_swapchain(
                &vk::SwapchainCreateInfoKHR::default()
                    .surface(surface)
                    .min_image_count(image_count)
                    .image_format(format)
                    .image_color_space(vk::ColorSpaceKHR::SRGB_NONLINEAR)
                    .image_extent(extent)
                    .image_array_layers(1)
                    .image_usage(vk::ImageUsageFlags::COLOR_ATTACHMENT)
                    .image_sharing_mode(vk::SharingMode::EXCLUSIVE)
                    .queue_family_indices(&[backend.queue_family])
                    .pre_transform(caps.current_transform)
                    .composite_alpha(composite_alpha)
                    .present_mode(vk::PresentModeKHR::FIFO)
                    .clipped(true)
                    .old_swapchain(vk::SwapchainKHR::null()),
                None,
            )
            .map_err(|e| vk_err("vkCreateSwapchainKHR", e))?;
        let images = backend
            .swapchain_loader
            .get_swapchain_images(swapchain)
            .map_err(|e| vk_err("vkGetSwapchainImagesKHR", e))?;
        let mut views = Vec::with_capacity(images.len());
        let mut framebuffers = Vec::with_capacity(images.len());
        for image in &images {
            let view = backend
                .device
                .create_image_view(
                    &vk::ImageViewCreateInfo::default()
                        .image(*image)
                        .view_type(vk::ImageViewType::TYPE_2D)
                        .format(format)
                        .subresource_range(
                            vk::ImageSubresourceRange::default()
                                .aspect_mask(vk::ImageAspectFlags::COLOR)
                                .base_mip_level(0)
                                .level_count(1)
                                .base_array_layer(0)
                                .layer_count(1),
                        ),
                    None,
                )
                .map_err(|e| vk_err("vkCreateImageView", e))?;
            views.push(view);
            let fb = backend
                .device
                .create_framebuffer(
                    &vk::FramebufferCreateInfo::default()
                        .render_pass(render_pass)
                        .attachments(&[view])
                        .width(extent.width)
                        .height(extent.height)
                        .layers(1),
                    None,
                )
                .map_err(|e| vk_err("vkCreateFramebuffer", e))?;
            framebuffers.push(fb);
        }
        let mut slots = Vec::new();
        for _ in 0..2 {
            slots.push(make_slot(backend)?);
        }
        Ok(Surface {
            kind: SurfaceKind::Window(WindowSurface {
                surface,
                swapchain,
                extent,
                format_class,
                render_pass,
                images,
                framebuffers,
                views,
                slots,
                need_recreate: false,
                image_index: 0,
            }),
            width: extent.width,
            height: extent.height,
            generation: 1,
            frame_counter: 0,
        })
    }
}

unsafe fn make_offscreen_surface(
    backend: &VkBackend,
    width: u32,
    height: u32,
) -> GfxResult<Surface> {
    if width == 0 || height == 0 {
        return Err(GfxError::InvalidArgument(
            "offscreen surface dimensions must be non-zero".into(),
        ));
    }
    unsafe {
        let format = vk::Format::R8G8B8A8_UNORM;
        let image = backend
            .device
            .create_image(
                &vk::ImageCreateInfo::default()
                    .image_type(vk::ImageType::TYPE_2D)
                    .format(format)
                    .extent(vk::Extent3D {
                        width,
                        height,
                        depth: 1,
                    })
                    .mip_levels(1)
                    .array_layers(1)
                    .samples(vk::SampleCountFlags::TYPE_1)
                    .tiling(vk::ImageTiling::OPTIMAL)
                    .usage(
                        vk::ImageUsageFlags::COLOR_ATTACHMENT | vk::ImageUsageFlags::TRANSFER_SRC,
                    )
                    .sharing_mode(vk::SharingMode::EXCLUSIVE)
                    .initial_layout(vk::ImageLayout::UNDEFINED),
                None,
            )
            .map_err(|e| vk_err("vkCreateImage", e))?;
        let req = backend.device.get_image_memory_requirements(image);
        let mem_type = resources::find_memory_type(
            &backend.mem_props,
            req.memory_type_bits,
            vk::MemoryPropertyFlags::DEVICE_LOCAL,
        )
        .or_else(|| {
            resources::find_memory_type(
                &backend.mem_props,
                req.memory_type_bits,
                vk::MemoryPropertyFlags::empty(),
            )
        })
        .ok_or_else(|| GfxError::Backend("no memory type for offscreen image".into()))?;
        let memory = backend
            .device
            .allocate_memory(
                &vk::MemoryAllocateInfo::default()
                    .allocation_size(req.size)
                    .memory_type_index(mem_type),
                None,
            )
            .map_err(|e| vk_err("vkAllocateMemory", e))?;
        backend
            .device
            .bind_image_memory(image, memory, 0)
            .map_err(|e| vk_err("vkBindImageMemory", e))?;
        let view = backend
            .device
            .create_image_view(
                &vk::ImageViewCreateInfo::default()
                    .image(image)
                    .view_type(vk::ImageViewType::TYPE_2D)
                    .format(format)
                    .subresource_range(
                        vk::ImageSubresourceRange::default()
                            .aspect_mask(vk::ImageAspectFlags::COLOR)
                            .base_mip_level(0)
                            .level_count(1)
                            .base_array_layer(0)
                            .layer_count(1),
                    ),
                None,
            )
            .map_err(|e| vk_err("vkCreateImageView", e))?;
        let render_pass = backend.render_passes.passes[FormatClass::Rgba8Unorm as usize];
        let framebuffer = backend
            .device
            .create_framebuffer(
                &vk::FramebufferCreateInfo::default()
                    .render_pass(render_pass)
                    .attachments(&[view])
                    .width(width)
                    .height(height)
                    .layers(1),
                None,
            )
            .map_err(|e| vk_err("vkCreateFramebuffer", e))?;
        let slot = make_slot(backend)?;
        Ok(Surface {
            kind: SurfaceKind::Offscreen(OffscreenSurface {
                image,
                memory,
                view,
                framebuffer,
                render_pass,
                slot,
            }),
            width,
            height,
            generation: 1,
            frame_counter: 0,
        })
    }
}

pub(crate) unsafe fn destroy_surface(backend: &VkBackend, surface: &Surface) {
    unsafe {
        match &surface.kind {
            SurfaceKind::Window(w) => {
                for fb in &w.framebuffers {
                    backend.device.destroy_framebuffer(*fb, None);
                }
                for v in &w.views {
                    backend.device.destroy_image_view(*v, None);
                }
                for slot in &w.slots {
                    destroy_slot(
                        backend,
                        FrameSlot {
                            cmd: slot.cmd,
                            image_available: slot.image_available,
                            render_finished: slot.render_finished,
                            fence: slot.fence,
                        },
                    );
                }
                backend
                    .swapchain_loader
                    .destroy_swapchain(w.swapchain, None);
                backend.surface_loader.destroy_surface(w.surface, None);
            }
            SurfaceKind::Offscreen(o) => {
                backend.device.destroy_framebuffer(o.framebuffer, None);
                backend.device.destroy_image_view(o.view, None);
                backend.device.destroy_image(o.image, None);
                backend.device.free_memory(o.memory, None);
                destroy_slot(
                    backend,
                    FrameSlot {
                        cmd: o.slot.cmd,
                        image_available: o.slot.image_available,
                        render_finished: o.slot.render_finished,
                        fence: o.slot.fence,
                    },
                );
            }
        }
    }
}

pub(crate) fn resize_surface(
    backend: &mut VkBackend,
    surface: SurfaceId,
    width: u32,
    height: u32,
) -> GfxResult<()> {
    let s = backend
        .surfaces
        .get_mut(surface.0 as usize)
        .and_then(|s| s.as_mut())
        .ok_or_else(|| GfxError::InvalidArgument(format!("unknown surface {}", surface.0)))?;
    if matches!(s.kind, SurfaceKind::Offscreen(_)) {
        return Err(GfxError::Unsupported(
            "offscreen surfaces cannot be resized; create a new one".into(),
        ));
    }
    s.width = width;
    s.height = height;
    s.generation += 1;
    if let SurfaceKind::Window(w) = &mut s.kind {
        w.need_recreate = true;
    }
    let _ = backend;
    Ok(())
}

/// Rebuild the swapchain of a window surface to the current size. Called with
/// the surface temporarily removed from the backend table.
unsafe fn recreate_swapchain(backend: &VkBackend, surface: &mut Surface) -> GfxResult<()> {
    unsafe {
        backend
            .device
            .device_wait_idle()
            .map_err(|e| vk_err("vkDeviceWaitIdle", e))?;
        let SurfaceKind::Window(w) = &mut surface.kind else {
            return Ok(());
        };
        if surface.width == 0 || surface.height == 0 {
            w.need_recreate = false;
            return Ok(());
        }
        let caps = backend
            .surface_loader
            .get_physical_device_surface_capabilities(backend.physical_device, w.surface)
            .map_err(|e| vk_err("vkGetPhysicalDeviceSurfaceCapabilitiesKHR", e))?;
        let extent = if caps.current_extent.width != u32::MAX
            && caps.current_extent.width != 0
            && caps.current_extent.height != 0
        {
            caps.current_extent
        } else {
            vk::Extent2D {
                width: surface.width.clamp(
                    caps.min_image_extent.width,
                    caps.max_image_extent.width.max(caps.min_image_extent.width),
                ),
                height: surface.height.clamp(
                    caps.min_image_extent.height,
                    caps.max_image_extent
                        .height
                        .max(caps.min_image_extent.height),
                ),
            }
        };
        let mut image_count = caps.min_image_count + 1;
        if caps.max_image_count > 0 {
            image_count = image_count.min(caps.max_image_count);
        }

        for fb in w.framebuffers.drain(..) {
            backend.device.destroy_framebuffer(fb, None);
        }
        for v in w.views.drain(..) {
            backend.device.destroy_image_view(v, None);
        }
        let old_swapchain = w.swapchain;
        let format_class = w.format_class;
        let new_swapchain = backend
            .swapchain_loader
            .create_swapchain(
                &vk::SwapchainCreateInfoKHR::default()
                    .surface(w.surface)
                    .min_image_count(image_count)
                    .image_format(format_class.vk_format())
                    .image_color_space(vk::ColorSpaceKHR::SRGB_NONLINEAR)
                    .image_extent(extent)
                    .image_array_layers(1)
                    .image_usage(vk::ImageUsageFlags::COLOR_ATTACHMENT)
                    .image_sharing_mode(vk::SharingMode::EXCLUSIVE)
                    .queue_family_indices(&[backend.queue_family])
                    .pre_transform(caps.current_transform)
                    .composite_alpha(vk::CompositeAlphaFlagsKHR::OPAQUE)
                    .present_mode(vk::PresentModeKHR::FIFO)
                    .clipped(true)
                    .old_swapchain(old_swapchain),
                None,
            )
            .map_err(|e| vk_err("vkCreateSwapchainKHR(recreate)", e))?;
        backend
            .swapchain_loader
            .destroy_swapchain(old_swapchain, None);
        let images = backend
            .swapchain_loader
            .get_swapchain_images(new_swapchain)
            .map_err(|e| vk_err("vkGetSwapchainImagesKHR", e))?;
        let render_pass = backend.render_passes.passes[format_class as usize];
        for image in &images {
            let view = backend
                .device
                .create_image_view(
                    &vk::ImageViewCreateInfo::default()
                        .image(*image)
                        .view_type(vk::ImageViewType::TYPE_2D)
                        .format(format_class.vk_format())
                        .subresource_range(
                            vk::ImageSubresourceRange::default()
                                .aspect_mask(vk::ImageAspectFlags::COLOR)
                                .base_mip_level(0)
                                .level_count(1)
                                .base_array_layer(0)
                                .layer_count(1),
                        ),
                    None,
                )
                .map_err(|e| vk_err("vkCreateImageView", e))?;
            w.views.push(view);
            let fb = backend
                .device
                .create_framebuffer(
                    &vk::FramebufferCreateInfo::default()
                        .render_pass(render_pass)
                        .attachments(&[*w.views.last().unwrap()])
                        .width(extent.width)
                        .height(extent.height)
                        .layers(1),
                    None,
                )
                .map_err(|e| vk_err("vkCreateFramebuffer", e))?;
            w.framebuffers.push(fb);
        }
        w.swapchain = new_swapchain;
        w.images = images;
        w.extent = extent;
        w.need_recreate = false;
        surface.width = extent.width;
        surface.height = extent.height;
        Ok(())
    }
}

pub(crate) fn begin_frame(
    backend: &mut VkBackend,
    surface_id: SurfaceId,
    clear: ClearValue,
) -> GfxResult<Option<FrameToken>> {
    if backend.active.is_some() {
        return Err(GfxError::InvalidArgument(
            "a frame is already active".into(),
        ));
    }
    let mut surface = backend
        .surfaces
        .get_mut(surface_id.0 as usize)
        .and_then(|s| s.take())
        .ok_or_else(|| GfxError::InvalidArgument(format!("unknown surface {}", surface_id.0)))?;
    let result = begin_frame_inner(backend, surface_id, &mut surface, clear);
    if let Some(slot) = backend.surfaces.get_mut(surface_id.0 as usize) {
        *slot = Some(surface);
    }
    result
}

fn begin_frame_inner(
    backend: &mut VkBackend,
    surface_id: SurfaceId,
    surface: &mut Surface,
    clear: ClearValue,
) -> GfxResult<Option<FrameToken>> {
    unsafe {
        let need_recreate = matches!(&surface.kind, SurfaceKind::Window(w) if w.need_recreate || w.extent.width != surface.width || w.extent.height != surface.height);
        if need_recreate {
            recreate_swapchain(backend, surface)?;
        }
        if surface.width == 0 || surface.height == 0 {
            return Ok(None);
        }
        match &surface.kind {
            SurfaceKind::Window(w) if w.framebuffers.is_empty() => return Ok(None),
            _ => {}
        }

        // Slot selection + acquire (window) happens before waiting on the
        // slot's fence so a failed acquire never leaves a reset fence behind.
        let slot_count = match &surface.kind {
            SurfaceKind::Window(w) => w.slots.len(),
            SurfaceKind::Offscreen(_) => 1,
        };
        let slot_idx = (surface.frame_counter as usize) % slot_count;
        let mut image_index = 0u32;
        let mut suboptimal = false;
        if let SurfaceKind::Window(w) = &surface.kind {
            let fence = w.slots[slot_idx].fence;
            let sem = w.slots[slot_idx].image_available;
            match backend.swapchain_loader.acquire_next_image(
                w.swapchain,
                u64::MAX,
                sem,
                vk::Fence::null(),
            ) {
                Ok((idx, sub)) => {
                    image_index = idx;
                    suboptimal = sub;
                }
                Err(vk::Result::ERROR_OUT_OF_DATE_KHR) | Err(vk::Result::NOT_READY) => {
                    if let SurfaceKind::Window(w) = &mut surface.kind {
                        w.need_recreate = true;
                    }
                    let _ = fence;
                    return Ok(None);
                }
                Err(e) => return Err(vk_err("vkAcquireNextImageKHR", e)),
            }
        }

        let (fence, cmd, sem_avail, sem_done) = match &surface.kind {
            SurfaceKind::Window(w) => {
                let s = &w.slots[slot_idx];
                (s.fence, s.cmd, s.image_available, s.render_finished)
            }
            SurfaceKind::Offscreen(o) => (
                o.slot.fence,
                o.slot.cmd,
                o.slot.image_available,
                o.slot.render_finished,
            ),
        };
        let _ = (sem_avail, sem_done);

        backend
            .device
            .wait_for_fences(&[fence], true, u64::MAX)
            .map_err(|e| vk_err("vkWaitForFences", e))?;
        backend
            .device
            .reset_fences(&[fence])
            .map_err(|e| vk_err("vkResetFences", e))?;
        backend
            .device
            .reset_command_buffer(cmd, vk::CommandBufferResetFlags::empty())
            .map_err(|e| vk_err("vkResetCommandBuffer", e))?;
        backend
            .device
            .begin_command_buffer(
                cmd,
                &vk::CommandBufferBeginInfo::default()
                    .flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT),
            )
            .map_err(|e| vk_err("vkBeginCommandBuffer", e))?;

        let (render_pass, framebuffer, extent) = match &surface.kind {
            SurfaceKind::Window(w) => (
                w.render_pass,
                w.framebuffers[image_index as usize],
                w.extent,
            ),
            SurfaceKind::Offscreen(o) => (
                o.render_pass,
                o.framebuffer,
                vk::Extent2D {
                    width: surface.width,
                    height: surface.height,
                },
            ),
        };
        let clear_values = [vk::ClearValue {
            color: vk::ClearColorValue {
                float32: clear.color,
            },
        }];
        let rp_info = vk::RenderPassBeginInfo::default()
            .render_pass(render_pass)
            .framebuffer(framebuffer)
            .render_area(vk::Rect2D {
                offset: vk::Offset2D { x: 0, y: 0 },
                extent,
            })
            .clear_values(&clear_values);
        backend
            .device
            .cmd_begin_render_pass(cmd, &rp_info, vk::SubpassContents::INLINE);

        surface.frame_counter += 1;
        let token = FrameToken {
            surface: surface_id,
            index: surface.frame_counter,
            generation: surface.generation,
        };
        if let SurfaceKind::Window(w) = &mut surface.kind {
            w.image_index = image_index;
            if suboptimal {
                w.need_recreate = true;
            }
        }
        backend.active = Some(ActiveFrame {
            token,
            slot: slot_idx,
            cmd,
        });
        Ok(Some(token))
    }
}

pub(crate) fn draw(backend: &mut VkBackend, frame: FrameToken, cmd: &DrawCmd<'_>) -> GfxResult<()> {
    let active = backend
        .active
        .as_ref()
        .ok_or_else(|| GfxError::InvalidArgument("no active frame".into()))?;
    if active.token != frame {
        return Err(GfxError::InvalidArgument(
            "draw called with a stale or foreign frame token".into(),
        ));
    }
    let vk_cmd = active.cmd;
    let pipeline = backend
        .pipelines
        .get(cmd.pipeline.0 as usize)
        .and_then(|p| p.as_ref())
        .ok_or_else(|| GfxError::InvalidArgument(format!("unknown pipeline {}", cmd.pipeline.0)))?;
    let vertex = backend
        .buffers
        .get(cmd.vertex_buffer.0 as usize)
        .and_then(|b| b.as_ref())
        .ok_or_else(|| {
            GfxError::InvalidArgument(format!("unknown vertex buffer {}", cmd.vertex_buffer.0))
        })?;
    let texture = backend
        .textures
        .get(cmd.texture.0 as usize)
        .and_then(|t| t.as_ref())
        .ok_or_else(|| GfxError::InvalidArgument(format!("unknown texture {}", cmd.texture.0)))?;
    if cmd.push_constants.len() as u32 > pipeline.push_size {
        return Err(GfxError::InvalidArgument(format!(
            "push constant block of {} bytes exceeds pipeline size {}",
            cmd.push_constants.len(),
            pipeline.push_size
        )));
    }
    if !cmd.push_constants.len().is_multiple_of(4) {
        return Err(GfxError::InvalidArgument(
            "push constant size must be a multiple of 4".into(),
        ));
    }
    if pipeline.has_instance != cmd.instance_buffer.is_some() {
        return Err(GfxError::InvalidArgument(
            "instance buffer presence does not match the pipeline".into(),
        ));
    }
    if cmd.instance_count == 0 {
        return Ok(());
    }
    let surface = backend
        .surfaces
        .get(frame.surface.0 as usize)
        .and_then(|s| s.as_ref())
        .ok_or_else(|| GfxError::InvalidArgument("frame surface disappeared".into()))?;
    let (width, height) = (surface.width, surface.height);
    let class = surface.format_class();
    let vk_pipeline = pipeline.pipelines[class as usize];

    unsafe {
        backend
            .device
            .cmd_bind_pipeline(vk_cmd, vk::PipelineBindPoint::GRAPHICS, vk_pipeline);
        backend
            .device
            .cmd_bind_vertex_buffers(vk_cmd, 0, &[vertex.buffer], &[0]);
        if let Some(instance_id) = cmd.instance_buffer {
            let instance = backend
                .buffers
                .get(instance_id.0 as usize)
                .and_then(|b| b.as_ref())
                .ok_or_else(|| {
                    GfxError::InvalidArgument(format!("unknown instance buffer {}", instance_id.0))
                })?;
            backend
                .device
                .cmd_bind_vertex_buffers(vk_cmd, 1, &[instance.buffer], &[0]);
        }
        backend.device.cmd_bind_descriptor_sets(
            vk_cmd,
            vk::PipelineBindPoint::GRAPHICS,
            pipeline.layout,
            0,
            &[texture.set],
            &[],
        );
        let viewport = vk::Viewport {
            x: 0.0,
            y: 0.0,
            width: width as f32,
            height: height as f32,
            min_depth: 0.0,
            max_depth: 1.0,
        };
        backend.device.cmd_set_viewport(vk_cmd, 0, &[viewport]);
        let scissor = cmd.scissor.unwrap_or(Scissor {
            x: 0,
            y: 0,
            width,
            height,
        });
        // Clamp the scissor to the framebuffer (Vulkan requires it to be
        // contained in the render area).
        let x0 = scissor.x.clamp(0, width as i32);
        let y0 = scissor.y.clamp(0, height as i32);
        let x1 = (scissor.x.saturating_add(scissor.width as i32)).clamp(0, width as i32);
        let y1 = (scissor.y.saturating_add(scissor.height as i32)).clamp(0, height as i32);
        if x1 <= x0 || y1 <= y0 {
            return Ok(());
        }
        let vk_scissor = vk::Rect2D {
            offset: vk::Offset2D { x: x0, y: y0 },
            extent: vk::Extent2D {
                width: (x1 - x0) as u32,
                height: (y1 - y0) as u32,
            },
        };
        backend.device.cmd_set_scissor(vk_cmd, 0, &[vk_scissor]);
        if !cmd.push_constants.is_empty() {
            let bytes: Vec<u8> = cmd.push_constants.to_vec();
            backend.device.cmd_push_constants(
                vk_cmd,
                pipeline.layout,
                vk::ShaderStageFlags::VERTEX | vk::ShaderStageFlags::FRAGMENT,
                0,
                &bytes,
            );
        }
        backend.device.cmd_draw(
            vk_cmd,
            cmd.vertex_count,
            cmd.instance_count,
            cmd.first_instance,
            0,
        );
    }
    Ok(())
}

pub(crate) fn end_frame(backend: &mut VkBackend, frame: FrameToken) -> GfxResult<()> {
    let active = backend
        .active
        .take()
        .ok_or_else(|| GfxError::InvalidArgument("no active frame".into()))?;
    if active.token != frame {
        backend.active = Some(active);
        return Err(GfxError::InvalidArgument(
            "end_frame called with a stale or foreign frame token".into(),
        ));
    }
    let mut surface = backend
        .surfaces
        .get_mut(frame.surface.0 as usize)
        .and_then(|s| s.take())
        .ok_or_else(|| GfxError::InvalidArgument("frame surface disappeared".into()))?;
    let result = end_frame_inner(backend, &mut surface, active);
    if let Some(slot) = backend.surfaces.get_mut(frame.surface.0 as usize) {
        *slot = Some(surface);
    }
    result
}

fn end_frame_inner(
    backend: &mut VkBackend,
    surface: &mut Surface,
    active: ActiveFrame,
) -> GfxResult<()> {
    unsafe {
        let cmd = active.cmd;
        backend.device.cmd_end_render_pass(cmd);

        let (image, to_present) = match &surface.kind {
            SurfaceKind::Window(w) => {
                let image = w.views.get(w.image_index as usize).copied();
                let _ = image;
                (vk::Image::null(), true)
            }
            SurfaceKind::Offscreen(o) => (o.image, false),
        };
        let range = vk::ImageSubresourceRange::default()
            .aspect_mask(vk::ImageAspectFlags::COLOR)
            .base_mip_level(0)
            .level_count(1)
            .base_array_layer(0)
            .layer_count(1);
        if to_present {
            let barrier = vk::ImageMemoryBarrier::default()
                .old_layout(vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL)
                .new_layout(vk::ImageLayout::PRESENT_SRC_KHR)
                .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                .image(image)
                .subresource_range(range)
                .src_access_mask(vk::AccessFlags::COLOR_ATTACHMENT_WRITE)
                .dst_access_mask(vk::AccessFlags::empty());
            // Window images are owned by the swapchain; the barrier is issued
            // against the acquired image below.
            let _ = barrier;
        }
        // Barrier uses the actual image; fetch it from the swapchain list.
        let (barrier_image, new_layout) = match &surface.kind {
            SurfaceKind::Window(w) => (
                w.images[w.image_index as usize],
                vk::ImageLayout::PRESENT_SRC_KHR,
            ),
            SurfaceKind::Offscreen(o) => (o.image, vk::ImageLayout::TRANSFER_SRC_OPTIMAL),
        };
        let dst_stage = if to_present {
            vk::PipelineStageFlags::BOTTOM_OF_PIPE
        } else {
            vk::PipelineStageFlags::TRANSFER
        };
        let dst_access = if to_present {
            vk::AccessFlags::empty()
        } else {
            vk::AccessFlags::TRANSFER_READ
        };
        let barrier = vk::ImageMemoryBarrier::default()
            .old_layout(vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL)
            .new_layout(new_layout)
            .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
            .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
            .image(barrier_image)
            .subresource_range(range)
            .src_access_mask(vk::AccessFlags::COLOR_ATTACHMENT_WRITE)
            .dst_access_mask(dst_access);
        backend.device.cmd_pipeline_barrier(
            cmd,
            vk::PipelineStageFlags::COLOR_ATTACHMENT_OUTPUT,
            dst_stage,
            vk::DependencyFlags::empty(),
            &[],
            &[],
            &[barrier],
        );
        backend
            .device
            .end_command_buffer(cmd)
            .map_err(|e| vk_err("vkEndCommandBuffer", e))?;

        match &surface.kind {
            SurfaceKind::Window(w) => {
                let slot = &w.slots[active.slot];
                let wait_sems = [slot.image_available];
                let wait_stages = [vk::PipelineStageFlags::COLOR_ATTACHMENT_OUTPUT];
                let cmds = [cmd];
                let signal_sems = [slot.render_finished];
                let submit = [vk::SubmitInfo::default()
                    .wait_semaphores(&wait_sems)
                    .wait_dst_stage_mask(&wait_stages)
                    .command_buffers(&cmds)
                    .signal_semaphores(&signal_sems)];
                backend
                    .device
                    .queue_submit(backend.queue, &submit, slot.fence)
                    .map_err(|e| vk_err("vkQueueSubmit", e))?;
                let swapchains = [w.swapchain];
                let indices = [w.image_index];
                let present_info = vk::PresentInfoKHR::default()
                    .wait_semaphores(&signal_sems)
                    .swapchains(&swapchains)
                    .image_indices(&indices);
                match backend
                    .swapchain_loader
                    .queue_present(backend.queue, &present_info)
                {
                    Ok(false) => {}
                    Ok(true) | Err(vk::Result::ERROR_OUT_OF_DATE_KHR) => {
                        if let SurfaceKind::Window(w) = &mut surface.kind {
                            w.need_recreate = true;
                        }
                    }
                    Err(e) => return Err(vk_err("vkQueuePresentKHR", e)),
                }
            }
            SurfaceKind::Offscreen(o) => {
                let cmds = [cmd];
                let submit = [vk::SubmitInfo::default().command_buffers(&cmds)];
                backend
                    .device
                    .queue_submit(backend.queue, &submit, o.slot.fence)
                    .map_err(|e| vk_err("vkQueueSubmit", e))?;
            }
        }
        Ok(())
    }
}

pub(crate) fn read_pixels(backend: &mut VkBackend, surface_id: SurfaceId) -> GfxResult<Vec<u8>> {
    let surface = backend
        .surfaces
        .get_mut(surface_id.0 as usize)
        .and_then(|s| s.as_ref())
        .ok_or_else(|| GfxError::InvalidArgument(format!("unknown surface {}", surface_id.0)))?;
    let SurfaceKind::Offscreen(o) = &surface.kind else {
        return Err(GfxError::Unsupported(
            "read_pixels is only available for offscreen surfaces".into(),
        ));
    };
    let (width, height, image, fence) = (surface.width, surface.height, o.image, o.slot.fence);
    let size = width as u64 * height as u64 * 4;
    unsafe {
        backend
            .device
            .wait_for_fences(&[fence], true, u64::MAX)
            .map_err(|e| vk_err("vkWaitForFences", e))?;
        let staging = backend
            .device
            .create_buffer(
                &vk::BufferCreateInfo::default()
                    .size(size)
                    .usage(vk::BufferUsageFlags::TRANSFER_DST)
                    .sharing_mode(vk::SharingMode::EXCLUSIVE),
                None,
            )
            .map_err(|e| vk_err("vkCreateBuffer", e))?;
        let req = backend.device.get_buffer_memory_requirements(staging);
        let mem_type = resources::find_memory_type(
            &backend.mem_props,
            req.memory_type_bits,
            vk::MemoryPropertyFlags::HOST_VISIBLE | vk::MemoryPropertyFlags::HOST_COHERENT,
        )
        .ok_or_else(|| GfxError::Backend("no host-visible memory for readback".into()))?;
        let memory = backend
            .device
            .allocate_memory(
                &vk::MemoryAllocateInfo::default()
                    .allocation_size(req.size)
                    .memory_type_index(mem_type),
                None,
            )
            .map_err(|e| vk_err("vkAllocateMemory", e))?;
        backend
            .device
            .bind_buffer_memory(staging, memory, 0)
            .map_err(|e| vk_err("vkBindBufferMemory", e))?;

        let cmd = resources::begin_one_time(backend)?;
        let region = vk::BufferImageCopy::default()
            .buffer_offset(0)
            .buffer_row_length(0)
            .buffer_image_height(0)
            .image_subresource(
                vk::ImageSubresourceLayers::default()
                    .aspect_mask(vk::ImageAspectFlags::COLOR)
                    .mip_level(0)
                    .base_array_layer(0)
                    .layer_count(1),
            )
            .image_offset(vk::Offset3D { x: 0, y: 0, z: 0 })
            .image_extent(vk::Extent3D {
                width,
                height,
                depth: 1,
            });
        backend.device.cmd_copy_image_to_buffer(
            cmd,
            image,
            vk::ImageLayout::TRANSFER_SRC_OPTIMAL,
            staging,
            &[region],
        );
        let range = vk::ImageSubresourceRange::default()
            .aspect_mask(vk::ImageAspectFlags::COLOR)
            .base_mip_level(0)
            .level_count(1)
            .base_array_layer(0)
            .layer_count(1);
        let barrier = vk::ImageMemoryBarrier::default()
            .old_layout(vk::ImageLayout::TRANSFER_SRC_OPTIMAL)
            .new_layout(vk::ImageLayout::TRANSFER_SRC_OPTIMAL)
            .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
            .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
            .image(image)
            .subresource_range(range)
            .src_access_mask(vk::AccessFlags::TRANSFER_READ)
            .dst_access_mask(vk::AccessFlags::TRANSFER_READ);
        backend.device.cmd_pipeline_barrier(
            cmd,
            vk::PipelineStageFlags::TRANSFER,
            vk::PipelineStageFlags::TRANSFER,
            vk::DependencyFlags::empty(),
            &[],
            &[],
            &[barrier],
        );
        // Note: the barrier above runs after the copy; keep the image in
        // TRANSFER_SRC_OPTIMAL for the next read/clear cycle.
        resources::end_one_time(backend, cmd)?;

        let mapped = backend
            .device
            .map_memory(memory, 0, size, vk::MemoryMapFlags::empty())
            .map_err(|e| vk_err("vkMapMemory", e))? as *const u8;
        let mut out = vec![0u8; size as usize];
        std::ptr::copy_nonoverlapping(mapped, out.as_mut_ptr(), size as usize);
        backend.device.unmap_memory(memory);
        backend.device.destroy_buffer(staging, None);
        backend.device.free_memory(memory, None);
        Ok(out)
    }
}
