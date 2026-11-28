//! What the monitor takes from its host: the device's handles with the few helpers Chopper 2's
//! `chopper2-gpu` gave it (images, buffers, shader modules, a one-shot command buffer), the full-screen
//! pipeline, and the timestamps it marks its passes with. The presenter (`gpu.rs`) owns the device; this
//! is a view of it, made when the monitor is.
use ash::vk;

use crate::gpu::{CrtError, MAX_TIER_PASSES, VkResultExt};

pub const VERT_SPV: &[u8] = include_bytes!("../../shaders/mon_fullscreen.vert.spv");

pub const COLOR_RANGE: vk::ImageSubresourceRange = vk::ImageSubresourceRange { aspect_mask: vk::ImageAspectFlags::COLOR, base_mip_level: 0, level_count: 1, base_array_layer: 0, layer_count: 1 };
pub const COLOR_LAYERS: vk::ImageSubresourceLayers = vk::ImageSubresourceLayers { aspect_mask: vk::ImageAspectFlags::COLOR, mip_level: 0, base_array_layer: 0, layer_count: 1 };

pub struct Image {
    pub image: vk::Image,
    pub memory: vk::DeviceMemory,
    pub view: vk::ImageView,
    pub extent: vk::Extent2D,
}

/// The presenter's device, as the monitor uses it. The handles are the presenter's: nothing here is
/// destroyed with this.
pub struct Shared {
    pub instance: ash::Instance,
    pub physical: vk::PhysicalDevice,
    pub device: ash::Device,
    pub queue: vk::Queue,
    pub command_pool: vk::CommandPool,
    pub memory_properties: vk::PhysicalDeviceMemoryProperties,
}

impl Shared {
    /// Whether images of `format` can be made for all of `features` (as optimal tiling's features).
    pub fn supports(&self, format: vk::Format, features: vk::FormatFeatureFlags) -> bool {
        // SAFETY: `physical` came from this instance.
        unsafe { self.instance.get_physical_device_format_properties(self.physical, format) }.optimal_tiling_features.contains(features)
    }

    fn find_memory_type(&self, type_bits: u32, flags: vk::MemoryPropertyFlags) -> Result<u32, CrtError> {
        (0..self.memory_properties.memory_type_count)
            .find(|&i| type_bits & (1 << i) != 0 && self.memory_properties.memory_types[i as usize].property_flags.contains(flags))
            .ok_or(CrtError::Unsupported("no suitable memory type"))
    }

    /// A colour image of one level and one layer, with its view.
    pub fn create_image(&self, format: vk::Format, extent: vk::Extent2D, usage: vk::ImageUsageFlags) -> Result<Image, CrtError> {
        let extent = vk::Extent2D { width: extent.width.max(1), height: extent.height.max(1) };
        let info = vk::ImageCreateInfo::default()
            .image_type(vk::ImageType::TYPE_2D)
            .format(format)
            .extent(vk::Extent3D { width: extent.width, height: extent.height, depth: 1 })
            .mip_levels(1)
            .array_layers(1)
            .samples(vk::SampleCountFlags::TYPE_1)
            .tiling(vk::ImageTiling::OPTIMAL)
            .usage(usage)
            .sharing_mode(vk::SharingMode::EXCLUSIVE)
            .initial_layout(vk::ImageLayout::UNDEFINED);
        // SAFETY: valid create info; the image, memory and view are destroyed together in `destroy_image`.
        unsafe {
            let image = self.device.create_image(&info, None).at("create_image(monitor)")?;
            let req = self.device.get_image_memory_requirements(image);
            let alloc = vk::MemoryAllocateInfo::default().allocation_size(req.size).memory_type_index(self.find_memory_type(req.memory_type_bits, vk::MemoryPropertyFlags::DEVICE_LOCAL)?);
            let memory = self.device.allocate_memory(&alloc, None).at("allocate_memory(monitor image)")?;
            self.device.bind_image_memory(image, memory, 0).at("bind_image_memory(monitor)")?;
            let view_info = vk::ImageViewCreateInfo::default().image(image).view_type(vk::ImageViewType::TYPE_2D).format(format).subresource_range(COLOR_RANGE);
            let view = self.device.create_image_view(&view_info, None).at("create_image_view(monitor)")?;
            Ok(Image { image, memory, view, extent })
        }
    }

    /// The device must be idle of the image's uses (callers wait first).
    pub fn destroy_image(&self, image: &Image) {
        // SAFETY: the caller's contract; the three were made together.
        unsafe {
            self.device.destroy_image_view(image.view, None);
            self.device.destroy_image(image.image, None);
            self.device.free_memory(image.memory, None);
        }
    }

    pub fn create_framebuffer(&self, pass: vk::RenderPass, views: &[vk::ImageView], extent: vk::Extent2D) -> Result<vk::Framebuffer, CrtError> {
        let info = vk::FramebufferCreateInfo::default().render_pass(pass).attachments(views).width(extent.width).height(extent.height).layers(1);
        // SAFETY: the views and render pass are live and compatible.
        unsafe { self.device.create_framebuffer(&info, None) }.at("create_framebuffer(monitor)")
    }

    pub fn create_buffer(&self, size: usize, usage: vk::BufferUsageFlags, flags: vk::MemoryPropertyFlags) -> Result<(vk::Buffer, vk::DeviceMemory), CrtError> {
        let info = vk::BufferCreateInfo::default().size(size.max(1) as u64).usage(usage).sharing_mode(vk::SharingMode::EXCLUSIVE);
        // SAFETY: valid create info; the buffer and memory are freed together by the caller.
        unsafe {
            let buffer = self.device.create_buffer(&info, None).at("create_buffer(monitor)")?;
            let req = self.device.get_buffer_memory_requirements(buffer);
            // (A device without memory of these flags is an ordinary answer: callers try others.)
            let memory_type = self.find_memory_type(req.memory_type_bits, flags).inspect_err(|_| self.device.destroy_buffer(buffer, None))?;
            let alloc = vk::MemoryAllocateInfo::default().allocation_size(req.size).memory_type_index(memory_type);
            let memory = self.device.allocate_memory(&alloc, None).at("allocate_memory(monitor buffer)")?;
            self.device.bind_buffer_memory(buffer, memory, 0).at("bind_buffer_memory(monitor)")?;
            Ok((buffer, memory))
        }
    }

    pub fn destroy_buffer(&self, buffer: (vk::Buffer, vk::DeviceMemory)) {
        // SAFETY: the device is idle of the buffer's uses (callers wait first).
        unsafe {
            self.device.destroy_buffer(buffer.0, None);
            self.device.free_memory(buffer.1, None);
        }
    }

    pub fn shader_module(&self, spv: &[u8], at: &'static str) -> Result<vk::ShaderModule, CrtError> {
        let words = ash::util::read_spv(&mut std::io::Cursor::new(spv)).map_err(|_| CrtError::Unsupported("malformed SPIR-V"))?;
        let info = vk::ShaderModuleCreateInfo::default().code(&words);
        // SAFETY: valid SPIR-V words.
        unsafe { self.device.create_shader_module(&info, None) }.at(at)
    }

    /// Runs `record` in a one-shot command buffer and waits for it.
    pub fn one_shot(&self, record: impl FnOnce(&ash::Device, vk::CommandBuffer)) -> Result<(), CrtError> {
        let alloc = vk::CommandBufferAllocateInfo::default().command_pool(self.command_pool).level(vk::CommandBufferLevel::PRIMARY).command_buffer_count(1);
        // SAFETY: a fresh command buffer from this pool, submitted once and freed after the wait.
        unsafe {
            let cb = self.device.allocate_command_buffers(&alloc).at("allocate_command_buffers(monitor)")?[0];
            let begin = vk::CommandBufferBeginInfo::default().flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT);
            self.device.begin_command_buffer(cb, &begin).at("begin_command_buffer(monitor)")?;
            record(&self.device, cb);
            self.device.end_command_buffer(cb).at("end_command_buffer(monitor)")?;
            let buffers = [cb];
            let submit = vk::SubmitInfo::default().command_buffers(&buffers);
            self.device.queue_submit(self.queue, &[submit], vk::Fence::null()).at("queue_submit(monitor)")?;
            self.device.queue_wait_idle(self.queue).at("queue_wait_idle(monitor)")?;
            self.device.free_command_buffers(self.command_pool, &buffers);
        }
        Ok(())
    }

    /// Waits until the device has nothing in flight.
    pub fn wait_idle(&self) -> Result<(), CrtError> {
        // SAFETY: a live device.
        unsafe { self.device.device_wait_idle() }.at("device_wait_idle(monitor)")
    }
}

/// A pipeline drawing one triangle over the viewport (`mon_fullscreen.vert`) with `frag`, writing
/// `targets` colour attachments of `pass`; viewport and scissor are set a draw at a time.
pub fn fullscreen_pipeline(shared: &Shared, vert: vk::ShaderModule, frag: vk::ShaderModule, layout: vk::PipelineLayout, pass: vk::RenderPass, targets: usize) -> Result<vk::Pipeline, CrtError> {
    let stages = [
        vk::PipelineShaderStageCreateInfo::default().stage(vk::ShaderStageFlags::VERTEX).module(vert).name(c"main"),
        vk::PipelineShaderStageCreateInfo::default().stage(vk::ShaderStageFlags::FRAGMENT).module(frag).name(c"main"),
    ];
    let vertex_input = vk::PipelineVertexInputStateCreateInfo::default();
    let assembly = vk::PipelineInputAssemblyStateCreateInfo::default().topology(vk::PrimitiveTopology::TRIANGLE_LIST);
    let viewport = vk::PipelineViewportStateCreateInfo::default().viewport_count(1).scissor_count(1);
    let raster = vk::PipelineRasterizationStateCreateInfo::default().polygon_mode(vk::PolygonMode::FILL).cull_mode(vk::CullModeFlags::NONE).front_face(vk::FrontFace::COUNTER_CLOCKWISE).line_width(1.0);
    let multisample = vk::PipelineMultisampleStateCreateInfo::default().rasterization_samples(vk::SampleCountFlags::TYPE_1);
    let blend_attachment = vec![vk::PipelineColorBlendAttachmentState::default().color_write_mask(vk::ColorComponentFlags::RGBA).blend_enable(false); targets];
    let blend = vk::PipelineColorBlendStateCreateInfo::default().attachments(&blend_attachment);
    let dynamic_states = [vk::DynamicState::VIEWPORT, vk::DynamicState::SCISSOR];
    let dynamic = vk::PipelineDynamicStateCreateInfo::default().dynamic_states(&dynamic_states);
    let info = vk::GraphicsPipelineCreateInfo::default()
        .stages(&stages)
        .vertex_input_state(&vertex_input)
        .input_assembly_state(&assembly)
        .viewport_state(&viewport)
        .rasterization_state(&raster)
        .multisample_state(&multisample)
        .color_blend_state(&blend)
        .dynamic_state(&dynamic)
        .layout(layout)
        .render_pass(pass)
        .subpass(0);
    // SAFETY: valid create info on a live device.
    Ok(unsafe { shared.device.create_graphics_pipelines(vk::PipelineCache::null(), &[info], None) }.map_err(|(_, e)| CrtError::Vk { result: e, at: "create_graphics_pipelines(monitor)" })?[0])
}

/// The monitor's marks in the presenter's timestamps: each ends a pass. The presenter gives the slot's
/// next free query and how many are left; marks past those are dropped.
pub struct Stamps {
    pool: Option<vk::QueryPool>,
    next: u32,
    left: u32,
    /// What each mark written ended, in order.
    pub names: [&'static str; MAX_TIER_PASSES],
    pub written: u32,
}

impl Stamps {
    pub fn new(pool: Option<vk::QueryPool>, next: u32, left: u32) -> Stamps {
        Stamps { pool, next, left: left.min(MAX_TIER_PASSES as u32), names: [""; MAX_TIER_PASSES], written: 0 }
    }

    /// The end of the pass `name` (what was recorded since the last mark), outside any render pass.
    pub fn mark(&mut self, shared: &Shared, cb: vk::CommandBuffer, name: &'static str) {
        let Some(pool) = self.pool else { return };
        if self.written >= self.left {
            return;
        }
        // SAFETY: one of the slot's queries, reset by the presenter before its first was written.
        unsafe { shared.device.cmd_write_timestamp(cb, vk::PipelineStageFlags::BOTTOM_OF_PIPE, pool, self.next + self.written) };
        self.names[self.written as usize] = name;
        self.written += 1;
    }
}
