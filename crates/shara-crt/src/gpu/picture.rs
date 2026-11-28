//! The picture a frame describes (`crate::frame::Frame`), drawn into the image the tiers show: one render
//! pass that clears it, draws the quads under the world, the world (`world.rs`, with its depth) and the
//! quads over it. A quad is an instance of four corners (`shaders/quad.vert`, `quad.frag`): its rectangle,
//! the part of its image it shows and its colour, mixed over the picture by the colour's alpha. Quads are
//! drawn in runs that show one image; a plain fill shows a white texel.
//!
//! Images are uploaded the first time a frame shows them and kept, each with its own descriptor set.
use std::collections::HashMap;
use std::sync::Arc;

use ash::vk;

use super::{CrtError, Gpu, Image as GpuImageMemory, VkResultExt, shader_module};
use crate::frame::{Frame, Image, Quad};

/// The picture's format: eight bits a channel.
pub(crate) const PICTURE_FORMAT: vk::Format = vk::Format::R8G8B8A8_UNORM;
const QUAD_VERT_SPV: &[u8] = include_bytes!("../../shaders/quad.vert.spv");
const QUAD_FRAG_SPV: &[u8] = include_bytes!("../../shaders/quad.frag.spv");
/// Bytes of one quad's instance: rect and uv (eight f32), colour (four bytes).
pub(crate) const QUAD_BYTES: usize = 36;
/// Images kept at most before those the frame does not show are let go.
const KEPT_IMAGES: usize = 64;
/// The white texel plain fills show.
const WHITE: u64 = 0;

/// Quads that show one image: instances `first..first + count`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Run {
    pub first: u32,
    pub count: u32,
    pub image: u64,
}

/// A frame's quads ready for the GPU: their instance bytes, the runs under the world and over it, and
/// whether there is a world.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Encoded {
    pub bytes: Vec<u8>,
    pub under: Vec<Run>,
    pub over: Vec<Run>,
    pub world: bool,
    pub clear: [u8; 3],
}

impl Encoded {
    /// Quads in all.
    pub fn quads(&self) -> u32 { (self.bytes.len() / QUAD_BYTES) as u32 }
}

/// Encodes `f`'s quads.
pub(crate) fn encode(f: &Frame) -> Encoded {
    let mut bytes = Vec::with_capacity((f.under.len() + f.over.len()) * QUAD_BYTES);
    let mut push = |quads: &[Quad]| {
        let mut runs: Vec<Run> = Vec::new();
        for q in quads {
            let at = (bytes.len() / QUAD_BYTES) as u32;
            for v in q.rect.iter().chain(&q.uv) {
                bytes.extend_from_slice(&v.to_le_bytes());
            }
            bytes.extend_from_slice(&q.color);
            let image = q.image.as_ref().map_or(WHITE, |i| i.id());
            match runs.last_mut() {
                Some(r) if r.image == image => r.count += 1,
                _ => runs.push(Run { first: at, count: 1, image }),
            }
        }
        runs
    };
    let under = push(&f.under);
    let over = push(&f.over);
    Encoded { bytes, under, over, world: f.world.as_ref().is_some_and(|w| w.triangles() > 0), clear: f.clear }
}

/// The quads' pass: the picture's render pass (colour and the world's depth), the quad pipeline and its
/// layouts, and the images uploaded so far with the pool their sets come from.
pub(crate) struct QuadPass {
    pub(crate) render_pass: vk::RenderPass,
    set_layout: vk::DescriptorSetLayout,
    layout: vk::PipelineLayout,
    pipeline: vk::Pipeline,
    pool: vk::DescriptorPool,
    sampler: vk::Sampler,
    images: HashMap<u64, (GpuImageMemory, vk::DescriptorSet)>,
}

/// The picture's pass: its colour (cleared, read by the tier's first pass afterwards) and the world's depth
/// (cleared to the farthest, kept only for the pass).
fn create_render_pass(device: &ash::Device) -> Result<vk::RenderPass, CrtError> {
    let attachments = [
        vk::AttachmentDescription::default()
            .format(PICTURE_FORMAT)
            .samples(vk::SampleCountFlags::TYPE_1)
            .load_op(vk::AttachmentLoadOp::CLEAR)
            .store_op(vk::AttachmentStoreOp::STORE)
            .stencil_load_op(vk::AttachmentLoadOp::DONT_CARE)
            .stencil_store_op(vk::AttachmentStoreOp::DONT_CARE)
            .initial_layout(vk::ImageLayout::UNDEFINED)
            .final_layout(vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL),
        vk::AttachmentDescription::default()
            .format(super::world::DEPTH_FORMAT)
            .samples(vk::SampleCountFlags::TYPE_1)
            .load_op(vk::AttachmentLoadOp::CLEAR)
            .store_op(vk::AttachmentStoreOp::DONT_CARE)
            .stencil_load_op(vk::AttachmentLoadOp::DONT_CARE)
            .stencil_store_op(vk::AttachmentStoreOp::DONT_CARE)
            .initial_layout(vk::ImageLayout::UNDEFINED)
            .final_layout(vk::ImageLayout::DEPTH_STENCIL_ATTACHMENT_OPTIMAL),
    ];
    let color_ref = [vk::AttachmentReference { attachment: 0, layout: vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL }];
    let depth_ref = vk::AttachmentReference { attachment: 1, layout: vk::ImageLayout::DEPTH_STENCIL_ATTACHMENT_OPTIMAL };
    let subpass = [vk::SubpassDescription::default().pipeline_bind_point(vk::PipelineBindPoint::GRAPHICS).color_attachments(&color_ref).depth_stencil_attachment(&depth_ref)];
    let tests = vk::PipelineStageFlags::EARLY_FRAGMENT_TESTS | vk::PipelineStageFlags::LATE_FRAGMENT_TESTS;
    let dependencies = [
        // Earlier shader reads of the picture, and the previous frame's depth tests, finish before this
        // pass writes them.
        vk::SubpassDependency::default()
            .src_subpass(vk::SUBPASS_EXTERNAL)
            .dst_subpass(0)
            .src_stage_mask(vk::PipelineStageFlags::FRAGMENT_SHADER | tests)
            .dst_stage_mask(vk::PipelineStageFlags::COLOR_ATTACHMENT_OUTPUT | tests)
            .src_access_mask(vk::AccessFlags::SHADER_READ | vk::AccessFlags::DEPTH_STENCIL_ATTACHMENT_WRITE)
            .dst_access_mask(vk::AccessFlags::COLOR_ATTACHMENT_WRITE | vk::AccessFlags::DEPTH_STENCIL_ATTACHMENT_READ | vk::AccessFlags::DEPTH_STENCIL_ATTACHMENT_WRITE),
        // The picture is visible to the next pass's fragment shader.
        vk::SubpassDependency::default()
            .src_subpass(0)
            .dst_subpass(vk::SUBPASS_EXTERNAL)
            .src_stage_mask(vk::PipelineStageFlags::COLOR_ATTACHMENT_OUTPUT)
            .dst_stage_mask(vk::PipelineStageFlags::FRAGMENT_SHADER)
            .src_access_mask(vk::AccessFlags::COLOR_ATTACHMENT_WRITE)
            .dst_access_mask(vk::AccessFlags::SHADER_READ),
    ];
    let info = vk::RenderPassCreateInfo::default().attachments(&attachments).subpasses(&subpass).dependencies(&dependencies);
    // SAFETY: valid create info.
    unsafe { device.create_render_pass(&info, None) }.at("create_render_pass(picture)")
}

/// The quad pass's device objects; no images yet.
pub(crate) fn create_quad_pass(device: &ash::Device) -> Result<QuadPass, CrtError> {
    let render_pass = create_render_pass(device)?;
    let bindings = [vk::DescriptorSetLayoutBinding::default().binding(0).descriptor_type(vk::DescriptorType::COMBINED_IMAGE_SAMPLER).descriptor_count(1).stage_flags(vk::ShaderStageFlags::FRAGMENT)];
    let push = [vk::PushConstantRange::default().stage_flags(vk::ShaderStageFlags::VERTEX).offset(0).size(8)];
    // SAFETY: valid create infos on a live device; the modules are destroyed once the pipeline exists.
    unsafe {
        let set_layout = device.create_descriptor_set_layout(&vk::DescriptorSetLayoutCreateInfo::default().bindings(&bindings), None).at("create_descriptor_set_layout(quad)")?;
        let layouts = [set_layout];
        let layout = device.create_pipeline_layout(&vk::PipelineLayoutCreateInfo::default().set_layouts(&layouts).push_constant_ranges(&push), None).at("create_pipeline_layout(quad)")?;
        let vert = shader_module(device, QUAD_VERT_SPV, "create_shader_module(quad.vert)")?;
        let frag = shader_module(device, QUAD_FRAG_SPV, "create_shader_module(quad.frag)")?;
        let stages = [
            vk::PipelineShaderStageCreateInfo::default().stage(vk::ShaderStageFlags::VERTEX).module(vert).name(c"main"),
            vk::PipelineShaderStageCreateInfo::default().stage(vk::ShaderStageFlags::FRAGMENT).module(frag).name(c"main"),
        ];
        let binding = [vk::VertexInputBindingDescription::default().binding(0).stride(QUAD_BYTES as u32).input_rate(vk::VertexInputRate::INSTANCE)];
        let attributes = [
            vk::VertexInputAttributeDescription::default().location(0).binding(0).format(vk::Format::R32G32B32A32_SFLOAT).offset(0),
            vk::VertexInputAttributeDescription::default().location(1).binding(0).format(vk::Format::R32G32B32A32_SFLOAT).offset(16),
            vk::VertexInputAttributeDescription::default().location(2).binding(0).format(vk::Format::R8G8B8A8_UNORM).offset(32),
        ];
        let vertex_input = vk::PipelineVertexInputStateCreateInfo::default().vertex_binding_descriptions(&binding).vertex_attribute_descriptions(&attributes);
        let assembly = vk::PipelineInputAssemblyStateCreateInfo::default().topology(vk::PrimitiveTopology::TRIANGLE_STRIP);
        let viewport = vk::PipelineViewportStateCreateInfo::default().viewport_count(1).scissor_count(1);
        let raster = vk::PipelineRasterizationStateCreateInfo::default().polygon_mode(vk::PolygonMode::FILL).cull_mode(vk::CullModeFlags::NONE).front_face(vk::FrontFace::COUNTER_CLOCKWISE).line_width(1.0);
        let multisample = vk::PipelineMultisampleStateCreateInfo::default().rasterization_samples(vk::SampleCountFlags::TYPE_1);
        let depth = vk::PipelineDepthStencilStateCreateInfo::default();
        let rgb = vk::ColorComponentFlags::R | vk::ColorComponentFlags::G | vk::ColorComponentFlags::B;
        let attachment = [vk::PipelineColorBlendAttachmentState::default()
            .color_write_mask(rgb)
            .blend_enable(true)
            .src_color_blend_factor(vk::BlendFactor::SRC_ALPHA)
            .dst_color_blend_factor(vk::BlendFactor::ONE_MINUS_SRC_ALPHA)
            .color_blend_op(vk::BlendOp::ADD)
            .src_alpha_blend_factor(vk::BlendFactor::ONE)
            .dst_alpha_blend_factor(vk::BlendFactor::ZERO)
            .alpha_blend_op(vk::BlendOp::ADD)];
        let blend = vk::PipelineColorBlendStateCreateInfo::default().attachments(&attachment);
        let dynamic_states = [vk::DynamicState::VIEWPORT, vk::DynamicState::SCISSOR];
        let dynamic = vk::PipelineDynamicStateCreateInfo::default().dynamic_states(&dynamic_states);
        let info = vk::GraphicsPipelineCreateInfo::default()
            .stages(&stages)
            .vertex_input_state(&vertex_input)
            .input_assembly_state(&assembly)
            .viewport_state(&viewport)
            .rasterization_state(&raster)
            .multisample_state(&multisample)
            .depth_stencil_state(&depth)
            .color_blend_state(&blend)
            .dynamic_state(&dynamic)
            .layout(layout)
            .render_pass(render_pass)
            .subpass(0);
        let pipeline = device.create_graphics_pipelines(vk::PipelineCache::null(), &[info], None).map_err(|(_, e)| CrtError::Vk { result: e, at: "create_graphics_pipelines(quad)" })?[0];
        device.destroy_shader_module(vert, None);
        device.destroy_shader_module(frag, None);
        let sizes = [vk::DescriptorPoolSize::default().ty(vk::DescriptorType::COMBINED_IMAGE_SAMPLER).descriptor_count(KEPT_IMAGES as u32 * 2)];
        let pool_info = vk::DescriptorPoolCreateInfo::default().flags(vk::DescriptorPoolCreateFlags::FREE_DESCRIPTOR_SET).max_sets(KEPT_IMAGES as u32 * 2).pool_sizes(&sizes);
        let pool = device.create_descriptor_pool(&pool_info, None).at("create_descriptor_pool(quad)")?;
        let sampler_info = vk::SamplerCreateInfo::default()
            .mag_filter(vk::Filter::NEAREST)
            .min_filter(vk::Filter::NEAREST)
            .mipmap_mode(vk::SamplerMipmapMode::NEAREST)
            .address_mode_u(vk::SamplerAddressMode::CLAMP_TO_EDGE)
            .address_mode_v(vk::SamplerAddressMode::CLAMP_TO_EDGE)
            .address_mode_w(vk::SamplerAddressMode::CLAMP_TO_EDGE);
        let sampler = device.create_sampler(&sampler_info, None).at("create_sampler(quad)")?;
        Ok(QuadPass { render_pass, set_layout, layout, pipeline, pool, sampler, images: HashMap::new() })
    }
}

impl Gpu {
    pub(crate) fn destroy_quad_pass(&mut self) {
        let images: Vec<(GpuImageMemory, vk::DescriptorSet)> = self.quad_pass.images.drain().map(|(_, v)| v).collect();
        for (image, _) in &images {
            self.destroy_image(image);
        }
        let q = &self.quad_pass;
        // SAFETY: the device is idle; each handle was created by it and is destroyed once (the sets go
        // with their pool).
        unsafe {
            self.device.destroy_descriptor_pool(q.pool, None);
            self.device.destroy_sampler(q.sampler, None);
            self.device.destroy_pipeline(q.pipeline, None);
            self.device.destroy_pipeline_layout(q.layout, None);
            self.device.destroy_descriptor_set_layout(q.set_layout, None);
            self.device.destroy_render_pass(q.render_pass, None);
        }
    }

    /// Uploads `rgba` (`width` x `height`) as image `id`, readable by the quad shader, with its set.
    fn upload_image(&mut self, id: u64, width: u32, height: u32, rgba: &[u8]) -> Result<(), CrtError> {
        let extent = vk::Extent2D { width, height };
        let image = self.create_image(PICTURE_FORMAT, extent, vk::ImageUsageFlags::SAMPLED | vk::ImageUsageFlags::TRANSFER_DST)?;
        let host = vk::MemoryPropertyFlags::HOST_VISIBLE | vk::MemoryPropertyFlags::HOST_COHERENT;
        let (buffer, memory) = self.create_buffer(rgba.len(), vk::BufferUsageFlags::TRANSFER_SRC, host)?;
        // SAFETY: host-visible memory of at least `rgba.len()` bytes, mapped only here.
        unsafe {
            let ptr = self.device.map_memory(memory, 0, rgba.len() as u64, vk::MemoryMapFlags::empty()).at("map_memory(image)")? as *mut u8;
            std::ptr::copy_nonoverlapping(rgba.as_ptr(), ptr, rgba.len());
            self.device.unmap_memory(memory);
        }
        let target = image.image;
        let result = self.one_shot(|device, cb| {
            let range = vk::ImageSubresourceRange { aspect_mask: vk::ImageAspectFlags::COLOR, base_mip_level: 0, level_count: 1, base_array_layer: 0, layer_count: 1 };
            let barrier = |old: vk::ImageLayout, new: vk::ImageLayout, src: vk::AccessFlags, dst: vk::AccessFlags| {
                vk::ImageMemoryBarrier::default()
                    .src_access_mask(src)
                    .dst_access_mask(dst)
                    .old_layout(old)
                    .new_layout(new)
                    .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                    .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                    .image(target)
                    .subresource_range(range)
            };
            let layers = vk::ImageSubresourceLayers { aspect_mask: vk::ImageAspectFlags::COLOR, mip_level: 0, base_array_layer: 0, layer_count: 1 };
            let region = vk::BufferImageCopy::default().image_subresource(layers).image_extent(vk::Extent3D { width, height, depth: 1 });
            let (dst, read) = (vk::ImageLayout::TRANSFER_DST_OPTIMAL, vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL);
            // SAFETY: recorded into a live one-shot command buffer; neither the image nor the buffer is in
            // use elsewhere.
            unsafe {
                device.cmd_pipeline_barrier(cb, vk::PipelineStageFlags::TOP_OF_PIPE, vk::PipelineStageFlags::TRANSFER, vk::DependencyFlags::empty(), &[], &[], &[barrier(vk::ImageLayout::UNDEFINED, dst, vk::AccessFlags::empty(), vk::AccessFlags::TRANSFER_WRITE)]);
                device.cmd_copy_buffer_to_image(cb, buffer, target, dst, &[region]);
                device.cmd_pipeline_barrier(cb, vk::PipelineStageFlags::TRANSFER, vk::PipelineStageFlags::FRAGMENT_SHADER, vk::DependencyFlags::empty(), &[], &[], &[barrier(dst, read, vk::AccessFlags::TRANSFER_WRITE, vk::AccessFlags::SHADER_READ)]);
            }
        });
        // SAFETY: the one-shot submission has completed (it waits); the buffer is destroyed once.
        unsafe {
            self.device.destroy_buffer(buffer, None);
            self.device.free_memory(memory, None);
        }
        result?;
        let layouts = [self.quad_pass.set_layout];
        let alloc = vk::DescriptorSetAllocateInfo::default().descriptor_pool(self.quad_pass.pool).set_layouts(&layouts);
        // SAFETY: the pool has room (images beyond `KEPT_IMAGES` are let go first).
        let set = unsafe { self.device.allocate_descriptor_sets(&alloc) }.at("allocate_descriptor_sets(image)")?[0];
        let info = [vk::DescriptorImageInfo { sampler: self.quad_pass.sampler, image_view: image.view, image_layout: vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL }];
        let write = vk::WriteDescriptorSet::default().dst_set(set).dst_binding(0).descriptor_type(vk::DescriptorType::COMBINED_IMAGE_SAMPLER).image_info(&info);
        // SAFETY: the set is fresh and the view live.
        unsafe { self.device.update_descriptor_sets(&[write], &[]) };
        self.quad_pass.images.insert(id, (image, set));
        Ok(())
    }

    /// Makes sure every image `f` shows is on the GPU (and the white texel); lets go of the ones it does
    /// not show once too many are kept.
    pub(crate) fn ensure_images(&mut self, f: &Frame) -> Result<(), CrtError> {
        if !self.quad_pass.images.contains_key(&WHITE) {
            self.upload_image(WHITE, 1, 1, &[255; 4])?;
        }
        let shown: Vec<&Arc<Image>> = f.under.iter().chain(&f.over).filter_map(|q| q.image.as_ref()).collect();
        let new = shown.iter().filter(|i| !self.quad_pass.images.contains_key(&i.id())).count();
        if new > 0 && self.quad_pass.images.len() + new > KEPT_IMAGES {
            // SAFETY: wait before freeing what the GPU may still read.
            unsafe { self.device.device_wait_idle() }.at("device_wait_idle(images)")?;
            let keep: std::collections::HashSet<u64> = shown.iter().map(|i| i.id()).chain([WHITE]).collect();
            let gone: Vec<u64> = self.quad_pass.images.keys().copied().filter(|id| !keep.contains(id)).collect();
            for id in gone {
                let (image, set) = self.quad_pass.images.remove(&id).expect("listed");
                self.destroy_image(&image);
                // SAFETY: the pool allows freeing; the set is idle.
                unsafe { self.device.free_descriptor_sets(self.quad_pass.pool, &[set]) }.at("free_descriptor_sets")?;
            }
        }
        for image in shown {
            if !self.quad_pass.images.contains_key(&image.id()) {
                self.upload_image(image.id(), image.width, image.height, &image.rgba)?;
            }
        }
        Ok(())
    }

    /// Records the picture: the world's shadow maps, then the pass that clears the picture, draws the
    /// quads under the world, the world and the quads over it. The pass's dependencies order it after the
    /// previous frame's reads and before this frame's scan-out.
    pub(crate) fn record_picture(&self, cb: vk::CommandBuffer, si: usize, e: &Encoded) {
        let canvas = self.canvas.as_ref().expect("the canvas exists once the slots do");
        let s = &self.slots[si];
        let q = &self.quad_pass;
        let device = &self.device;
        if e.world {
            self.record_shadows(cb, si);
        }
        let extent = canvas.frame.extent;
        // Depth is reversed: 0 is infinitely far.
        let clear = [e.clear[0] as f32 / 255.0, e.clear[1] as f32 / 255.0, e.clear[2] as f32 / 255.0, 1.0];
        let clear_values = [vk::ClearValue { color: vk::ClearColorValue { float32: clear } }, vk::ClearValue { depth_stencil: vk::ClearDepthStencilValue { depth: 0.0, stencil: 0 } }];
        let rp = vk::RenderPassBeginInfo::default().render_pass(q.render_pass).framebuffer(canvas.frame_fb).render_area(vk::Rect2D { offset: vk::Offset2D { x: 0, y: 0 }, extent }).clear_values(&clear_values);
        let scale = [2.0 / extent.width as f32, 2.0 / extent.height as f32];
        let mut push = [0u8; 8];
        push[..4].copy_from_slice(&scale[0].to_le_bytes());
        push[4..].copy_from_slice(&scale[1].to_le_bytes());
        let quads = |runs: &[Run]| {
            if runs.is_empty() {
                return;
            }
            // SAFETY: inside the pass; the instance buffer holds the frame's quads and every run's image
            // was uploaded by `ensure_images`.
            unsafe {
                device.cmd_bind_pipeline(cb, vk::PipelineBindPoint::GRAPHICS, q.pipeline);
                device.cmd_push_constants(cb, q.layout, vk::ShaderStageFlags::VERTEX, 0, &push);
                device.cmd_bind_vertex_buffers(cb, 0, &[s.staging], &[0]);
                for run in runs {
                    let set = q.images.get(&run.image).expect("uploaded").1;
                    device.cmd_bind_descriptor_sets(cb, vk::PipelineBindPoint::GRAPHICS, q.layout, 0, &[set], &[]);
                    device.cmd_draw(cb, 4, run.count, 0, run.first);
                }
            }
        };
        // SAFETY: recorded into the slot's command buffer; every handle is live.
        unsafe {
            device.cmd_begin_render_pass(cb, &rp, vk::SubpassContents::INLINE);
            let viewport = vk::Viewport { x: 0.0, y: 0.0, width: extent.width as f32, height: extent.height as f32, min_depth: 0.0, max_depth: 1.0 };
            device.cmd_set_viewport(cb, 0, &[viewport]);
            device.cmd_set_scissor(cb, 0, &[vk::Rect2D { offset: vk::Offset2D { x: 0, y: 0 }, extent }]);
        }
        quads(&e.under);
        if e.world {
            self.record_world(cb, si);
        }
        quads(&e.over);
        // SAFETY: the pass begun above.
        unsafe { device.cmd_end_render_pass(cb) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::frame::Picture;

    #[test]
    fn quads_encode_into_runs_by_image() {
        let image = Image::new(2, 1, vec![1, 2, 3, 4, 5, 6, 7, 8]);
        let mut f = Frame::new(Picture { width: 640, height: 360, refresh_mhz: 60_000 }, [1, 2, 3]);
        f.under.push(Quad::fill([0.0, 0.0, 10.0, 10.0], [9, 9, 9, 255]));
        f.over.push(Quad::fill([1.0, 2.0, 3.0, 4.0], [10, 20, 30, 128]));
        f.over.push(Quad::fill([5.0, 6.0, 7.0, 8.0], [10, 20, 30, 255]));
        f.over.push(Quad::image([0.0, 0.0, 640.0, 360.0], &image, [255; 4]));
        let e = encode(&f);
        assert_eq!(e.quads(), 4);
        assert_eq!(e.under, [Run { first: 0, count: 1, image: WHITE }]);
        assert_eq!(e.over, [Run { first: 1, count: 2, image: WHITE }, Run { first: 3, count: 1, image: image.id() }]);
        assert_eq!(&e.bytes[QUAD_BYTES..QUAD_BYTES + 4], &1.0f32.to_le_bytes());
        assert_eq!(&e.bytes[2 * QUAD_BYTES - 4..2 * QUAD_BYTES], &[10, 20, 30, 128]);
        assert!(!e.world);
        assert_eq!(e.clear, [1, 2, 3]);
    }
}
