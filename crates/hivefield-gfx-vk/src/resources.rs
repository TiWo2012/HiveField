//! Buffers, textures, samplers, render passes and graphics pipelines.

use std::ffi::CString;

use ash::vk;
use hivefield_gfx::{
    AddressMode, BlendMode, BufferDesc, BufferId, BufferKind, FilterMode, GfxError, GfxResult,
    PipelineDesc, PipelineId, PrimitiveTopology, TextureDesc, TextureFormat, TextureId,
    TextureUpdate, VertexFormat, VertexStep,
};

use crate::{vk_err, GpuBuffer, GpuPipeline, GpuTexture, VkBackend};

/// Index into [`RenderPasses`]; also the index into a pipeline's variants.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FormatClass {
    Bgra8Srgb = 0,
    Rgba8Srgb = 1,
    Rgba8Unorm = 2,
}

impl FormatClass {
    pub(crate) const COUNT: usize = 3;

    pub(crate) fn from_vk(format: vk::Format) -> Option<Self> {
        match format {
            vk::Format::B8G8R8A8_SRGB => Some(FormatClass::Bgra8Srgb),
            vk::Format::R8G8B8A8_SRGB => Some(FormatClass::Rgba8Srgb),
            vk::Format::R8G8B8A8_UNORM => Some(FormatClass::Rgba8Unorm),
            _ => None,
        }
    }

    pub(crate) fn vk_format(self) -> vk::Format {
        match self {
            FormatClass::Bgra8Srgb => vk::Format::B8G8R8A8_SRGB,
            FormatClass::Rgba8Srgb => vk::Format::R8G8B8A8_SRGB,
            FormatClass::Rgba8Unorm => vk::Format::R8G8B8A8_UNORM,
        }
    }
}

pub(crate) struct RenderPasses {
    pub passes: [vk::RenderPass; FormatClass::COUNT],
}

impl RenderPasses {
    pub(crate) unsafe fn create(device: &ash::Device) -> GfxResult<Self> {
        let mut passes = [vk::RenderPass::null(); FormatClass::COUNT];
        for (i, format) in [
            FormatClass::Bgra8Srgb,
            FormatClass::Rgba8Srgb,
            FormatClass::Rgba8Unorm,
        ]
        .into_iter()
        .enumerate()
        {
            let attachment = vk::AttachmentDescription::default()
                .format(format.vk_format())
                .samples(vk::SampleCountFlags::TYPE_1)
                .load_op(vk::AttachmentLoadOp::CLEAR)
                .store_op(vk::AttachmentStoreOp::STORE)
                .stencil_load_op(vk::AttachmentLoadOp::DONT_CARE)
                .stencil_store_op(vk::AttachmentStoreOp::DONT_CARE)
                .initial_layout(vk::ImageLayout::UNDEFINED)
                .final_layout(vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL);
            let color_ref = [vk::AttachmentReference::default()
                .attachment(0)
                .layout(vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL)];
            let subpass = [vk::SubpassDescription::default()
                .pipeline_bind_point(vk::PipelineBindPoint::GRAPHICS)
                .color_attachments(&color_ref)];
            let dependency = [vk::SubpassDependency::default()
                .src_subpass(vk::SUBPASS_EXTERNAL)
                .dst_subpass(0)
                .src_stage_mask(vk::PipelineStageFlags::COLOR_ATTACHMENT_OUTPUT)
                .src_access_mask(vk::AccessFlags::empty())
                .dst_stage_mask(vk::PipelineStageFlags::COLOR_ATTACHMENT_OUTPUT)
                .dst_access_mask(vk::AccessFlags::COLOR_ATTACHMENT_WRITE)];
            let attachments = [attachment];
            let info = vk::RenderPassCreateInfo::default()
                .attachments(&attachments)
                .subpasses(&subpass)
                .dependencies(&dependency);
            passes[i] = device
                .create_render_pass(&info, None)
                .map_err(|e| vk_err("vkCreateRenderPass", e))?;
        }
        Ok(Self { passes })
    }

    pub(crate) fn empty() -> Self {
        Self {
            passes: [vk::RenderPass::null(); FormatClass::COUNT],
        }
    }

    pub(crate) unsafe fn destroy(&self, device: &ash::Device) {
        for p in self.passes {
            if p != vk::RenderPass::null() {
                device.destroy_render_pass(p, None);
            }
        }
    }
}

pub(crate) fn push_at<T>(vec: &mut Vec<Option<T>>, id: usize, value: T) {
    if vec.len() <= id {
        vec.resize_with(id + 1, || None);
    }
    vec[id] = Some(value);
}

pub(crate) fn find_memory_type(
    props: &vk::PhysicalDeviceMemoryProperties,
    type_bits: u32,
    wanted: vk::MemoryPropertyFlags,
) -> Option<u32> {
    (0..props.memory_type_count).find(|&i| {
        (type_bits & (1 << i)) != 0
            && (props.memory_types[i as usize].property_flags & wanted) == wanted
    })
}

/// Allocate and immediately begin a one-shot primary command buffer.
pub(crate) unsafe fn begin_one_time(backend: &VkBackend) -> GfxResult<vk::CommandBuffer> {
    let cmd = backend
        .device
        .allocate_command_buffers(
            &vk::CommandBufferAllocateInfo::default()
                .command_pool(backend.command_pool)
                .level(vk::CommandBufferLevel::PRIMARY)
                .command_buffer_count(1),
        )
        .map_err(|e| vk_err("vkAllocateCommandBuffers", e))?[0];
    backend
        .device
        .begin_command_buffer(
            cmd,
            &vk::CommandBufferBeginInfo::default()
                .flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT),
        )
        .map_err(|e| vk_err("vkBeginCommandBuffer", e))?;
    Ok(cmd)
}

pub(crate) unsafe fn end_one_time(backend: &VkBackend, cmd: vk::CommandBuffer) -> GfxResult<()> {
    backend
        .device
        .end_command_buffer(cmd)
        .map_err(|e| vk_err("vkEndCommandBuffer", e))?;
    let cmds = [cmd];
    let submit = [vk::SubmitInfo::default().command_buffers(&cmds)];
    backend
        .device
        .queue_submit(backend.queue, &submit, vk::Fence::null())
        .map_err(|e| vk_err("vkQueueSubmit", e))?;
    backend
        .device
        .queue_wait_idle(backend.queue)
        .map_err(|e| vk_err("vkQueueWaitIdle", e))?;
    backend
        .device
        .free_command_buffers(backend.command_pool, &cmds);
    Ok(())
}

fn buffer_usage(kind: BufferKind) -> vk::BufferUsageFlags {
    match kind {
        BufferKind::Vertex => vk::BufferUsageFlags::VERTEX_BUFFER,
        BufferKind::Index => vk::BufferUsageFlags::INDEX_BUFFER,
        BufferKind::Uniform => vk::BufferUsageFlags::UNIFORM_BUFFER,
    }
}

pub(crate) fn create_buffer(backend: &mut VkBackend, desc: BufferDesc) -> GfxResult<BufferId> {
    if desc.size == 0 {
        return Err(GfxError::InvalidArgument(
            "buffer size must be non-zero".into(),
        ));
    }
    unsafe {
        let buffer = backend
            .device
            .create_buffer(
                &vk::BufferCreateInfo::default()
                    .size(desc.size)
                    .usage(buffer_usage(desc.kind))
                    .sharing_mode(vk::SharingMode::EXCLUSIVE),
                None,
            )
            .map_err(|e| vk_err("vkCreateBuffer", e))?;
        let req = backend.device.get_buffer_memory_requirements(buffer);
        let mem_type = find_memory_type(
            &backend.mem_props,
            req.memory_type_bits,
            vk::MemoryPropertyFlags::HOST_VISIBLE | vk::MemoryPropertyFlags::HOST_COHERENT,
        )
        .ok_or_else(|| {
            GfxError::Backend("no host-visible coherent memory type for buffer".into())
        })?;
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
            .bind_buffer_memory(buffer, memory, 0)
            .map_err(|e| vk_err("vkBindBufferMemory", e))?;
        let mapped = backend
            .device
            .map_memory(memory, 0, req.size, vk::MemoryMapFlags::empty())
            .map_err(|e| vk_err("vkMapMemory", e))? as *mut u8;
        let id = backend.next_id as usize;
        backend.next_id += 1;
        push_at(
            &mut backend.buffers,
            id,
            GpuBuffer {
                buffer,
                memory,
                mapped,
                size: desc.size,
            },
        );
        Ok(BufferId(id as u32))
    }
}

pub(crate) fn write_buffer(
    backend: &mut VkBackend,
    id: BufferId,
    offset: u64,
    data: &[u8],
) -> GfxResult<()> {
    let buf = backend
        .buffers
        .get(id.0 as usize)
        .and_then(|b| b.as_ref())
        .ok_or_else(|| GfxError::InvalidArgument(format!("unknown buffer {}", id.0)))?;
    let end = offset
        .checked_add(data.len() as u64)
        .ok_or_else(|| GfxError::InvalidArgument("buffer write overflow".into()))?;
    if end > buf.size {
        return Err(GfxError::InvalidArgument(format!(
            "write of {} bytes at offset {offset} exceeds buffer size {}",
            data.len(),
            buf.size
        )));
    }
    unsafe {
        std::ptr::copy_nonoverlapping(data.as_ptr(), buf.mapped.add(offset as usize), data.len());
    }
    Ok(())
}

fn vk_format(format: TextureFormat) -> vk::Format {
    match format {
        TextureFormat::Rgba8Unorm => vk::Format::R8G8B8A8_UNORM,
        TextureFormat::Rgba8UnormSrgb => vk::Format::R8G8B8A8_SRGB,
    }
}

pub(crate) fn create_texture(backend: &mut VkBackend, desc: TextureDesc) -> GfxResult<TextureId> {
    if desc.width == 0 || desc.height == 0 {
        return Err(GfxError::InvalidArgument(
            "texture dimensions must be non-zero".into(),
        ));
    }
    unsafe {
        let image = backend
            .device
            .create_image(
                &vk::ImageCreateInfo::default()
                    .image_type(vk::ImageType::TYPE_2D)
                    .format(vk_format(desc.format))
                    .extent(vk::Extent3D {
                        width: desc.width,
                        height: desc.height,
                        depth: 1,
                    })
                    .mip_levels(1)
                    .array_layers(1)
                    .samples(vk::SampleCountFlags::TYPE_1)
                    .tiling(vk::ImageTiling::OPTIMAL)
                    .usage(vk::ImageUsageFlags::TRANSFER_DST | vk::ImageUsageFlags::SAMPLED)
                    .sharing_mode(vk::SharingMode::EXCLUSIVE)
                    .initial_layout(vk::ImageLayout::UNDEFINED),
                None,
            )
            .map_err(|e| vk_err("vkCreateImage", e))?;
        let req = backend.device.get_image_memory_requirements(image);
        let mem_type = find_memory_type(
            &backend.mem_props,
            req.memory_type_bits,
            vk::MemoryPropertyFlags::DEVICE_LOCAL,
        )
        .or_else(|| {
            find_memory_type(
                &backend.mem_props,
                req.memory_type_bits,
                vk::MemoryPropertyFlags::empty(),
            )
        })
        .ok_or_else(|| GfxError::Backend("no memory type for texture".into()))?;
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
                    .format(vk_format(desc.format))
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

        let (min_filter, mag_filter) = match desc.filter {
            FilterMode::Nearest => (vk::Filter::NEAREST, vk::Filter::NEAREST),
            FilterMode::Linear => (vk::Filter::LINEAR, vk::Filter::LINEAR),
        };
        let address = match desc.address {
            AddressMode::ClampToEdge => vk::SamplerAddressMode::CLAMP_TO_EDGE,
            AddressMode::Repeat => vk::SamplerAddressMode::REPEAT,
        };
        let sampler_info = vk::SamplerCreateInfo::default()
            .mag_filter(mag_filter)
            .min_filter(min_filter)
            .mipmap_mode(vk::SamplerMipmapMode::NEAREST)
            .address_mode_u(address)
            .address_mode_v(address)
            .address_mode_w(address)
            .min_lod(0.0)
            .max_lod(0.0);
        let sampler = backend
            .device
            .create_sampler(&sampler_info, None)
            .map_err(|e| vk_err("vkCreateSampler", e))?;

        let set = backend
            .device
            .allocate_descriptor_sets(
                &vk::DescriptorSetAllocateInfo::default()
                    .descriptor_pool(backend.descriptor_pool)
                    .set_layouts(&[backend.descriptor_set_layout]),
            )
            .map_err(|e| vk_err("vkAllocateDescriptorSets", e))?[0];
        let image_info = [vk::DescriptorImageInfo::default()
            .image_view(view)
            .image_layout(vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL)];
        let sampler_info_desc = [vk::DescriptorImageInfo::default().sampler(sampler)];
        let writes = [
            vk::WriteDescriptorSet::default()
                .dst_set(set)
                .dst_binding(0)
                .descriptor_type(vk::DescriptorType::SAMPLED_IMAGE)
                .image_info(&image_info),
            vk::WriteDescriptorSet::default()
                .dst_set(set)
                .dst_binding(1)
                .descriptor_type(vk::DescriptorType::SAMPLER)
                .image_info(&sampler_info_desc),
        ];
        backend.device.update_descriptor_sets(&writes, &[]);

        // Move the new image to TRANSFER_DST_OPTIMAL so update_texture can
        // copy straight into it.
        let cmd = begin_one_time(backend)?;
        let barrier = vk::ImageMemoryBarrier::default()
            .old_layout(vk::ImageLayout::UNDEFINED)
            .new_layout(vk::ImageLayout::TRANSFER_DST_OPTIMAL)
            .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
            .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
            .image(image)
            .subresource_range(
                vk::ImageSubresourceRange::default()
                    .aspect_mask(vk::ImageAspectFlags::COLOR)
                    .base_mip_level(0)
                    .level_count(1)
                    .base_array_layer(0)
                    .layer_count(1),
            )
            .src_access_mask(vk::AccessFlags::empty())
            .dst_access_mask(vk::AccessFlags::TRANSFER_WRITE);
        backend.device.cmd_pipeline_barrier(
            cmd,
            vk::PipelineStageFlags::TOP_OF_PIPE,
            vk::PipelineStageFlags::TRANSFER,
            vk::DependencyFlags::empty(),
            &[],
            &[],
            &[barrier],
        );
        end_one_time(backend, cmd)?;

        let id = backend.next_id as usize;
        backend.next_id += 1;
        push_at(
            &mut backend.textures,
            id,
            GpuTexture {
                image,
                memory,
                view,
                sampler,
                set,
                desc,
                layout: vk::ImageLayout::TRANSFER_DST_OPTIMAL,
            },
        );
        Ok(TextureId(id as u32))
    }
}

pub(crate) fn update_texture(
    backend: &mut VkBackend,
    id: TextureId,
    update: &TextureUpdate<'_>,
) -> GfxResult<()> {
    let tex = backend
        .textures
        .get_mut(id.0 as usize)
        .and_then(|t| t.as_mut())
        .ok_or_else(|| GfxError::InvalidArgument(format!("unknown texture {}", id.0)))?;
    let expected = update.width as usize * update.height as usize * 4;
    if update.width == 0
        || update.height == 0
        || update.data.len() != expected
        || update.x + update.width > tex.desc.width
        || update.y + update.height > tex.desc.height
    {
        return Err(GfxError::InvalidArgument(
            "texture update is out of bounds or the data length does not match width*height*4"
                .into(),
        ));
    }
    let old_layout = tex.layout;
    let image = tex.image;
    let format = vk_format(tex.desc.format);
    unsafe {
        let staging = backend
            .device
            .create_buffer(
                &vk::BufferCreateInfo::default()
                    .size(expected as u64)
                    .usage(vk::BufferUsageFlags::TRANSFER_SRC)
                    .sharing_mode(vk::SharingMode::EXCLUSIVE),
                None,
            )
            .map_err(|e| vk_err("vkCreateBuffer", e))?;
        let req = backend.device.get_buffer_memory_requirements(staging);
        let mem_type = find_memory_type(
            &backend.mem_props,
            req.memory_type_bits,
            vk::MemoryPropertyFlags::HOST_VISIBLE | vk::MemoryPropertyFlags::HOST_COHERENT,
        )
        .ok_or_else(|| GfxError::Backend("no host-visible memory for staging buffer".into()))?;
        let mem = backend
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
            .bind_buffer_memory(staging, mem, 0)
            .map_err(|e| vk_err("vkBindBufferMemory", e))?;
        let mapped = backend
            .device
            .map_memory(mem, 0, req.size, vk::MemoryMapFlags::empty())
            .map_err(|e| vk_err("vkMapMemory", e))? as *mut u8;
        std::ptr::copy_nonoverlapping(update.data.as_ptr(), mapped, expected);
        backend.device.unmap_memory(mem);

        let cmd = begin_one_time(backend)?;
        let range = vk::ImageSubresourceRange::default()
            .aspect_mask(vk::ImageAspectFlags::COLOR)
            .base_mip_level(0)
            .level_count(1)
            .base_array_layer(0)
            .layer_count(1);
        let to_dst = vk::ImageMemoryBarrier::default()
            .old_layout(old_layout)
            .new_layout(vk::ImageLayout::TRANSFER_DST_OPTIMAL)
            .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
            .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
            .image(image)
            .subresource_range(range)
            .src_access_mask(vk::AccessFlags::MEMORY_WRITE)
            .dst_access_mask(vk::AccessFlags::TRANSFER_WRITE);
        backend.device.cmd_pipeline_barrier(
            cmd,
            vk::PipelineStageFlags::ALL_COMMANDS,
            vk::PipelineStageFlags::TRANSFER,
            vk::DependencyFlags::empty(),
            &[],
            &[],
            &[to_dst],
        );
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
            .image_offset(vk::Offset3D {
                x: update.x as i32,
                y: update.y as i32,
                z: 0,
            })
            .image_extent(vk::Extent3D {
                width: update.width,
                height: update.height,
                depth: 1,
            });
        backend.device.cmd_copy_buffer_to_image(
            cmd,
            staging,
            image,
            vk::ImageLayout::TRANSFER_DST_OPTIMAL,
            &[region],
        );
        let to_shader = vk::ImageMemoryBarrier::default()
            .old_layout(vk::ImageLayout::TRANSFER_DST_OPTIMAL)
            .new_layout(vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL)
            .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
            .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
            .image(image)
            .subresource_range(range)
            .src_access_mask(vk::AccessFlags::TRANSFER_WRITE)
            .dst_access_mask(vk::AccessFlags::SHADER_READ);
        backend.device.cmd_pipeline_barrier(
            cmd,
            vk::PipelineStageFlags::TRANSFER,
            vk::PipelineStageFlags::FRAGMENT_SHADER,
            vk::DependencyFlags::empty(),
            &[],
            &[],
            &[to_shader],
        );
        end_one_time(backend, cmd)?;
        backend.device.destroy_buffer(staging, None);
        backend.device.free_memory(mem, None);
        let _ = format;
        if let Some(Some(t)) = backend.textures.get_mut(id.0 as usize) {
            t.layout = vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL;
        }
        Ok(())
    }
}

fn vk_vertex_format(format: VertexFormat) -> vk::Format {
    match format {
        VertexFormat::Float => vk::Format::R32_SFLOAT,
        VertexFormat::Float2 => vk::Format::R32G32_SFLOAT,
        VertexFormat::Float3 => vk::Format::R32G32B32_SFLOAT,
        VertexFormat::Float4 => vk::Format::R32G32B32A32_SFLOAT,
        VertexFormat::UByte4Norm => vk::Format::R8G8B8A8_UNORM,
    }
}

/// Compile WGSL source to SPIR-V words using naga.
pub(crate) fn compile_wgsl(source: &str, label: &str) -> GfxResult<(Vec<u32>, String, String)> {
    let module = naga::front::wgsl::parse_str(source).map_err(|e| {
        GfxError::Backend(format!(
            "WGSL parse error in pipeline '{label}': {}",
            e.emit_to_string(source)
        ))
    })?;
    let mut validator = naga::valid::Validator::new(
        naga::valid::ValidationFlags::all(),
        naga::valid::Capabilities::all(),
    );
    let info = validator.validate(&module).map_err(|e| {
        GfxError::Backend(format!(
            "WGSL validation error in pipeline '{label}': {e:?}"
        ))
    })?;
    let options = naga::back::spv::Options::default();
    let words = naga::back::spv::write_vec(&module, &info, &options, None).map_err(|e| {
        GfxError::Backend(format!(
            "SPIR-V generation failed for pipeline '{label}': {e:?}"
        ))
    })?;
    let vs = module
        .entry_points
        .iter()
        .find(|e| e.stage == naga::ShaderStage::Vertex)
        .ok_or_else(|| {
            GfxError::InvalidArgument(format!("pipeline '{label}' has no vertex entry point"))
        })?
        .name
        .clone();
    let fs = module
        .entry_points
        .iter()
        .find(|e| e.stage == naga::ShaderStage::Fragment)
        .ok_or_else(|| {
            GfxError::InvalidArgument(format!("pipeline '{label}' has no fragment entry point"))
        })?
        .name
        .clone();
    Ok((words, vs, fs))
}

pub(crate) fn create_pipeline(
    backend: &mut VkBackend,
    desc: &PipelineDesc<'_>,
    passes: &RenderPasses,
) -> GfxResult<PipelineId> {
    if desc.sample_count != 1 {
        return Err(GfxError::Unsupported(
            "only sample_count = 1 is supported".into(),
        ));
    }
    if desc.push_constant_size > 128 {
        return Err(GfxError::InvalidArgument(
            "push constants are limited to 128 bytes".into(),
        ));
    }
    let (words, vs_name, fs_name) = compile_wgsl(desc.shader_wgsl, desc.label)?;
    let vs_c = CString::new(vs_name)
        .map_err(|_| GfxError::InvalidArgument("bad entry point name".into()))?;
    let fs_c = CString::new(fs_name)
        .map_err(|_| GfxError::InvalidArgument("bad entry point name".into()))?;

    unsafe {
        let module_info = vk::ShaderModuleCreateInfo::default().code(&words);
        let module = backend
            .device
            .create_shader_module(&module_info, None)
            .map_err(|e| vk_err("vkCreateShaderModule", e))?;

        let stages = [
            vk::PipelineShaderStageCreateInfo::default()
                .stage(vk::ShaderStageFlags::VERTEX)
                .module(module)
                .name(&vs_c),
            vk::PipelineShaderStageCreateInfo::default()
                .stage(vk::ShaderStageFlags::FRAGMENT)
                .module(module)
                .name(&fs_c),
        ];

        let mut bindings = Vec::new();
        let mut attributes = Vec::new();
        for (slot, layout) in desc.vertex_buffers.iter().enumerate() {
            let step = match layout.step {
                VertexStep::PerVertex => vk::VertexInputRate::VERTEX,
                VertexStep::PerInstance => vk::VertexInputRate::INSTANCE,
            };
            if layout.stride > 0 {
                bindings.push(
                    vk::VertexInputBindingDescription::default()
                        .binding(slot as u32)
                        .stride(layout.stride)
                        .input_rate(step),
                );
            }
            for a in &layout.attributes {
                attributes.push(
                    vk::VertexInputAttributeDescription::default()
                        .location(a.location)
                        .binding(slot as u32)
                        .format(vk_vertex_format(a.format))
                        .offset(a.offset),
                );
            }
        }
        let vertex_input = vk::PipelineVertexInputStateCreateInfo::default()
            .vertex_binding_descriptions(&bindings)
            .vertex_attribute_descriptions(&attributes);

        let topology = match desc.topology {
            PrimitiveTopology::TriangleList => vk::PrimitiveTopology::TRIANGLE_LIST,
            PrimitiveTopology::TriangleStrip => vk::PrimitiveTopology::TRIANGLE_STRIP,
        };
        let input_assembly = vk::PipelineInputAssemblyStateCreateInfo::default().topology(topology);
        let viewport_state = vk::PipelineViewportStateCreateInfo::default()
            .viewport_count(1)
            .scissor_count(1);
        let rasterizer = vk::PipelineRasterizationStateCreateInfo::default()
            .polygon_mode(vk::PolygonMode::FILL)
            .cull_mode(vk::CullModeFlags::NONE)
            .front_face(vk::FrontFace::CLOCKWISE)
            .line_width(1.0);
        let multisample = vk::PipelineMultisampleStateCreateInfo::default()
            .rasterization_samples(vk::SampleCountFlags::TYPE_1);
        let blend_attachment = match desc.blend {
            BlendMode::None => vk::PipelineColorBlendAttachmentState::default()
                .blend_enable(false)
                .color_write_mask(vk::ColorComponentFlags::RGBA),
            BlendMode::Alpha => vk::PipelineColorBlendAttachmentState::default()
                .blend_enable(true)
                .src_color_blend_factor(vk::BlendFactor::SRC_ALPHA)
                .dst_color_blend_factor(vk::BlendFactor::ONE_MINUS_SRC_ALPHA)
                .color_blend_op(vk::BlendOp::ADD)
                .src_alpha_blend_factor(vk::BlendFactor::ONE)
                .dst_alpha_blend_factor(vk::BlendFactor::ONE_MINUS_SRC_ALPHA)
                .alpha_blend_op(vk::BlendOp::ADD)
                .color_write_mask(vk::ColorComponentFlags::RGBA),
            BlendMode::Additive => vk::PipelineColorBlendAttachmentState::default()
                .blend_enable(true)
                .src_color_blend_factor(vk::BlendFactor::SRC_ALPHA)
                .dst_color_blend_factor(vk::BlendFactor::ONE)
                .color_blend_op(vk::BlendOp::ADD)
                .src_alpha_blend_factor(vk::BlendFactor::ONE)
                .dst_alpha_blend_factor(vk::BlendFactor::ONE)
                .alpha_blend_op(vk::BlendOp::ADD)
                .color_write_mask(vk::ColorComponentFlags::RGBA),
        };
        let blend_attachments = [blend_attachment];
        let color_blend =
            vk::PipelineColorBlendStateCreateInfo::default().attachments(&blend_attachments);
        let dynamic_states = [vk::DynamicState::VIEWPORT, vk::DynamicState::SCISSOR];
        let dynamic = vk::PipelineDynamicStateCreateInfo::default().dynamic_states(&dynamic_states);

        let push_range = if desc.push_constant_size > 0 {
            vec![vk::PushConstantRange::default()
                .stage_flags(vk::ShaderStageFlags::VERTEX | vk::ShaderStageFlags::FRAGMENT)
                .offset(0)
                .size(desc.push_constant_size)]
        } else {
            Vec::new()
        };
        let set_layouts = [backend.descriptor_set_layout];
        let layout_info = vk::PipelineLayoutCreateInfo::default()
            .set_layouts(&set_layouts)
            .push_constant_ranges(&push_range);
        let layout = backend
            .device
            .create_pipeline_layout(&layout_info, None)
            .map_err(|e| vk_err("vkCreatePipelineLayout", e))?;

        let mut pipelines = [vk::Pipeline::null(); FormatClass::COUNT];
        let mut failure = None;
        for (i, pass) in passes.passes.iter().enumerate() {
            let info = vk::GraphicsPipelineCreateInfo::default()
                .stages(&stages)
                .vertex_input_state(&vertex_input)
                .input_assembly_state(&input_assembly)
                .viewport_state(&viewport_state)
                .rasterization_state(&rasterizer)
                .multisample_state(&multisample)
                .color_blend_state(&color_blend)
                .dynamic_state(&dynamic)
                .layout(layout)
                .render_pass(*pass)
                .subpass(0);
            match backend
                .device
                .create_graphics_pipelines(vk::PipelineCache::null(), &[info], None)
            {
                Ok(created) => pipelines[i] = created[0],
                Err((created, e)) => {
                    for p in created {
                        backend.device.destroy_pipeline(p, None);
                    }
                    failure = Some(e);
                    break;
                }
            }
        }
        backend.device.destroy_shader_module(module, None);
        if let Some(e) = failure {
            for p in pipelines {
                if p != vk::Pipeline::null() {
                    backend.device.destroy_pipeline(p, None);
                }
            }
            backend.device.destroy_pipeline_layout(layout, None);
            return Err(vk_err("vkCreateGraphicsPipelines", e));
        }

        let id = backend.next_id as usize;
        backend.next_id += 1;
        let push_size = desc.push_constant_size;
        let has_instance = desc
            .vertex_buffers
            .iter()
            .any(|b| b.step == VertexStep::PerInstance);
        push_at(
            &mut backend.pipelines,
            id,
            GpuPipeline {
                layout,
                pipelines,
                push_size,
                has_instance,
            },
        );
        Ok(PipelineId(id as u32))
    }
}
