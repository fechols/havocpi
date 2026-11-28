//! A frame's 3D world (`crate::frame::World`): the game's triangles drawn in camera space with a 32-bit
//! depth buffer (reversed: near / z, cleared to 0, nearer wins), in the picture between the quads under
//! it and those over it, and shadowed from one sun by maps of 32-bit depth: three cascades that split the view's
//! depth (each a box fitted around its slice of the view, reaching toward the sun far enough to take in
//! what casts into it; the nearest, around the ship, 2048 x 2048, the two beyond it 1024 x 1024) and a
//! 1024 x 1024 map of the far backdrop (whose texels are still finer than the picture's pixels out
//! there), drawn in the backdrop's own frame of reference and only when its shape changes.
//!
//! The maps' cost is in clearing and storing them, not in the few hundred triangles they hold: on the
//! Raspberry Pi 5 a 2048 x 2048 map of 32-bit depth takes 1.3 to 2.2 ms of GPU time a frame, which is
//! why the cascades beyond the nearest are a quarter of its size (where each starts, a texel is one and
//! a half to two of the picture's pixels) and why there are three, not four. Each cascade's map covers only as much
//! of its slice of the view as the faces drawn do: most of a slice is sky.
//!
//! Every face that is drawn also casts, and so do the faces that look away from the camera: every object
//! shadows the others and itself. A face that looks away from the sun is in its own shadow
//! (`shaders/world.frag`).
use ash::vk;
use crate::frame::{World, WorldVertex};

use super::{CrtError, Gpu, Image, VkResultExt, shader_module};

/// The depth of the picture and of the shadow maps.
pub(crate) const DEPTH_FORMAT: vk::Format = vk::Format::D32_SFLOAT;
pub(crate) const CASCADES: usize = 3;
/// The maps, by their index in `WorldUbo::light` (the cascades, then the backdrop's): which image
/// (0: the 2048 x 2048 array, 1: the 1024 x 1024 one), the layer in it and its size.
pub(crate) const MAPS: [(usize, u32, u32); CASCADES + 1] = [(0, 0, 2048), (1, 0, 1024), (1, 1, 1024), (1, 2, 1024)];
/// The layers of the two images.
const IMAGE_LAYERS: [(u32, u32); 2] = [(2048, 1), (1024, 3)];
const BACKDROP_MAP: usize = CASCADES;
/// The share of the cascades' splits that is logarithmic (the rest uniform).
const SPLIT_LAMBDA: f32 = 0.75;
/// How far beyond a cascade's slice toward the sun its map takes in what casts into it (world units).
const CASTER_REACH: f32 = 4000.0;
/// The relative depth a face's order within its model brings it toward the eye.
const ORDER_BIAS: f32 = 1.0e-6;
/// The constant bias of a shadow comparison, in world units along the light (the slope-scaled part is
/// drawn into the maps, the normal offset is applied where they are read).
const SHADOW_BIAS_UNITS: f32 = 0.6;
/// The slope-scaled bias the maps are drawn with.
const SHADOW_SLOPE_BIAS: f32 = 2.5;
const VERTEX_BYTES: usize = 1 << 18;
const WORLD_VERT_SPV: &[u8] = include_bytes!("../../shaders/world.vert.spv");
const WORLD_FRAG_SPV: &[u8] = include_bytes!("../../shaders/world.frag.spv");
const SHADOW_VERT_SPV: &[u8] = include_bytes!("../../shaders/shadow.vert.spv");

/// `shaders/world_globals.glsl`'s `World` (std140).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct WorldUbo {
    pub proj: [f32; 4],
    pub depth: [f32; 4],
    pub sun: [f32; 4],
    pub splits: [f32; 4],
    pub texel: [f32; 4],
    pub backdrop: [f32; 4],
    pub light: [[f32; 16]; CASCADES + 1],
}
const _: () = assert!(std::mem::size_of::<WorldUbo>() == 352);

fn dot(a: [f32; 3], b: [f32; 3]) -> f32 { a[0] * b[0] + a[1] * b[1] + a[2] * b[2] }

fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] { [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]] }

fn normalized(v: [f32; 3]) -> [f32; 3] {
    let l = dot(v, v).sqrt();
    [v[0] / l, v[1] / l, v[2] / l]
}

/// The sun's frame: right and up across its rays, and toward the sun.
pub(crate) fn light_basis(sun: [f32; 3]) -> [[f32; 3]; 3] {
    let toward = normalized(sun);
    let reference = if toward[2].abs() < 0.9 { [0.0, 0.0, 1.0] } else { [1.0, 0.0, 0.0] };
    let right = normalized(cross(reference, toward));
    let up = cross(toward, right);
    [right, up, toward]
}

/// A shadow map's box in the sun's frame: across (`centre` +- `half` on both axes) and along the rays
/// (`near_sun`, the highest point toward the sun, to `far_sun`), as camera space to the map's clip space
/// (column-major), with the size of one of its texels in world units for a map `size` texels across.
pub(crate) fn light_matrix(basis: [[f32; 3]; 3], centre: [f32; 2], half: f32, near_sun: f32, far_sun: f32, size: u32) -> ([f32; 16], f32) {
    let [r, u, t] = basis;
    let (sx, depth) = (1.0 / half, near_sun - far_sun);
    // Rows: x = (r.p - cx) / half, y = (u.p - cy) / half, z = (near_sun - t.p) / depth.
    let rows = [[r[0] * sx, r[1] * sx, r[2] * sx, -centre[0] * sx], [u[0] * sx, u[1] * sx, u[2] * sx, -centre[1] * sx], [-t[0] / depth, -t[1] / depth, -t[2] / depth, near_sun / depth], [0.0, 0.0, 0.0, 1.0]];
    let mut m = [0.0; 16];
    for (row, values) in rows.iter().enumerate() {
        for (col, v) in values.iter().enumerate() {
            m[col * 4 + row] = *v;
        }
    }
    (m, 2.0 * half / size as f32)
}

/// A map that holds nothing yet (its box is a unit around the origin).
pub(crate) fn empty_matrix(sun: [f32; 3]) -> ([f32; 16], f32) { light_matrix(light_basis(sun), [0.0; 2], 1.0, 1.0, 0.0, 2048) }

/// The bounds of `points` in the sun's frame (across, across, toward the sun).
fn bounds(basis: [[f32; 3]; 3], points: impl Iterator<Item = [f32; 3]>) -> ([f32; 3], [f32; 3]) {
    let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
    for p in points {
        for k in 0..3 {
            let v = dot(basis[k], p);
            lo[k] = lo[k].min(v);
            hi[k] = hi[k].max(v);
        }
    }
    (lo, hi)
}

/// The box around `points` in the sun's frame for a map `size` texels across, across no wider than
/// `within` (the bounds of what can receive a shadow at all), a few texels wider for the filter,
/// reaching `reach` further toward the sun.
fn fit(basis: [[f32; 3]; 3], points: impl Iterator<Item = [f32; 3]>, within: Option<([f32; 3], [f32; 3])>, reach: f32, size: u32) -> ([f32; 16], f32) {
    let (mut lo, mut hi) = bounds(basis, points);
    if let Some((wlo, whi)) = within {
        for k in 0..2 {
            (lo[k], hi[k]) = (lo[k].max(wlo[k]), hi[k].min(whi[k]));
        }
    }
    if lo[0] > hi[0] || lo[1] > hi[1] {
        return light_matrix(basis, [0.0; 2], 1.0, 1.0, 0.0, size);
    }
    let half = 0.5 * (hi[0] - lo[0]).max(hi[1] - lo[1]).max(1.0) * size as f32 / (size as f32 - 6.0);
    let centre = [0.5 * (lo[0] + hi[0]), 0.5 * (lo[1] + hi[1])];
    light_matrix(basis, centre, half, hi[2] + reach, lo[2] - 1.0, size)
}

/// Where the cascades end: from the near plane to `far`, a mix of logarithmic and uniform splits.
pub(crate) fn splits(near: f32, far: f32) -> [f32; CASCADES] {
    let mut out = [far; CASCADES];
    for (i, z) in out.iter_mut().enumerate().take(CASCADES - 1) {
        let f = (i + 1) as f32 / CASCADES as f32;
        let log = near * (far / near).powf(f);
        let uniform = near + (far - near) * f;
        *z = SPLIT_LAMBDA * log + (1.0 - SPLIT_LAMBDA) * uniform;
    }
    out
}

/// The corners of the view's slice from depth `z0` to `z1`, for a picture `size` pixels: the pixels'
/// rays through its corners.
fn slice(world: &World, size: [f32; 2], z0: f32, z1: f32) -> impl Iterator<Item = [f32; 3]> {
    let v = world.view;
    (0..8).map(move |i| {
        let z = if i & 4 == 0 { z0 } else { z1 };
        let px = if i & 1 == 0 { 0.0 } else { size[0] };
        let py = if i & 2 == 0 { 0.0 } else { size[1] };
        [(px - v.centre[0]) * z / v.scale[0], (v.centre[1] - py) * z / v.scale[1], z]
    })
}

/// The backdrop's map: a box around its faces where they were laid out (their places less the offset).
pub(crate) fn backdrop_matrix(world: &World) -> ([f32; 16], f32) {
    let basis = light_basis(world.sun);
    let first = (world.sky + world.drawn + world.cast) as usize * 3;
    let o = world.backdrop_offset;
    fit(basis, world.vertices[first..].iter().map(|v| [v.pos[0] - o[0], v.pos[1] - o[1], v.pos[2] - o[2]]), None, 1.0, MAPS[BACKDROP_MAP].2)
}

/// The frame's constants for a picture `size` image pixels, the backdrop's map as it was drawn.
pub(crate) fn world_ubo(world: &World, size: [f32; 2], backdrop: ([f32; 16], f32)) -> WorldUbo {
    let v = world.view;
    let basis = light_basis(world.sun);
    let ends = splits(v.near, world.shadow_far.max(v.near * 2.0));
    let mut ubo = WorldUbo {
        proj: [2.0 * v.scale[0] / size[0], -2.0 * v.scale[1] / size[1], 2.0 * v.centre[0] / size[0] - 1.0, 2.0 * v.centre[1] / size[1] - 1.0],
        sun: { let s = normalized(world.sun); [s[0], s[1], s[2], 0.0] },
        splits: [ends[0], ends[1], ends[2], f32::MAX],
        backdrop: [world.backdrop_offset[0], world.backdrop_offset[1], world.backdrop_offset[2], backdrop.1],
        ..WorldUbo::default()
    };
    // Only the faces drawn can receive a shadow: a cascade's map need cover no more of its slice of the
    // view than they do (most of a slice is sky).
    let first = world.sky as usize * 3;
    let receivers = bounds(basis, world.vertices[first..first + world.drawn as usize * 3].iter().map(|v| v.pos));
    let mut start = v.near;
    let mut bias = 0.0f32;
    for (c, &end) in ends.iter().enumerate() {
        let (m, texel) = fit(basis, slice(world, size, start, end), Some(receivers), CASTER_REACH, MAPS[c].2);
        ubo.light[c] = m;
        ubo.texel[c] = texel;
        // The constant bias in the map's depth: units along the light over the box's length (the z row
        // is the rays' direction over that length).
        bias = bias.max(SHADOW_BIAS_UNITS * (m[2] * m[2] + m[6] * m[6] + m[10] * m[10]).sqrt());
        start = end;
    }
    ubo.light[BACKDROP_MAP] = backdrop.0;
    ubo.depth = [v.near, world.shade, ORDER_BIAS, bias];
    ubo
}

/// The world's device objects: the pipelines that draw it in the picture's pass, the shadow maps and the
/// pass that draws them.
pub(crate) struct WorldPass {
    pub(crate) set_layout: vk::DescriptorSetLayout,
    layout: vk::PipelineLayout,
    world_pipe: vk::Pipeline,
    sky_pipe: vk::Pipeline,
    shadow_pass: vk::RenderPass,
    shadow_layout: vk::PipelineLayout,
    shadow_pipe: vk::Pipeline,
    /// The two images of maps (`MAPS`), each with its array view for the shaders.
    images: [(vk::Image, vk::DeviceMemory, vk::ImageView); 2],
    /// Each map's layer view and framebuffer, by its index in `MAPS`.
    map_views: Vec<vk::ImageView>,
    map_fbs: Vec<vk::Framebuffer>,
    sampler: vk::Sampler,
    /// The backdrop's map: the version of the backdrop it holds, its matrix and texel (`None`: never
    /// drawn, so not even cleared).
    backdrop: Option<(u64, [f32; 16], f32)>,
}

/// One slot's world: the triangles' vertex buffer, the constants, the descriptor set, and what the frame
/// the slot carries draws.
pub(crate) struct WorldSlot {
    pub(crate) set: vk::DescriptorSet,
    vertices: vk::Buffer,
    vertex_memory: vk::DeviceMemory,
    vertex_ptr: *mut u8,
    vertex_size: usize,
    ubo: vk::Buffer,
    ubo_memory: vk::DeviceMemory,
    ubo_ptr: *mut u8,
    draw: Option<Draw>,
}

/// The ranges of a frame's triangles, and whether the backdrop's map is drawn anew with it.
#[derive(Clone, Copy, Debug)]
struct Draw {
    sky: u32,
    drawn: u32,
    cast: u32,
    backdrop: u32,
    backdrop_cast: u32,
    backdrop_map: bool,
}

/// A depth image's view of `layers` layers from `base`.
fn depth_view(device: &ash::Device, image: vk::Image, view_type: vk::ImageViewType, base: u32, layers: u32) -> Result<vk::ImageView, CrtError> {
    let range = vk::ImageSubresourceRange { aspect_mask: vk::ImageAspectFlags::DEPTH, base_mip_level: 0, level_count: 1, base_array_layer: base, layer_count: layers };
    let info = vk::ImageViewCreateInfo::default().image(image).view_type(view_type).format(DEPTH_FORMAT).subresource_range(range);
    // SAFETY: valid create info for a live image.
    unsafe { device.create_image_view(&info, None) }.at("create_image_view(depth)")
}

/// The pass that draws one shadow map: depth only, cleared to the farthest, read by the world's fragment
/// shader afterwards (`load`: CLEAR, or LOAD for a map kept from earlier frames).
fn create_shadow_pass(device: &ash::Device) -> Result<vk::RenderPass, CrtError> {
    let attachment = [vk::AttachmentDescription::default()
        .format(DEPTH_FORMAT)
        .samples(vk::SampleCountFlags::TYPE_1)
        .load_op(vk::AttachmentLoadOp::CLEAR)
        .store_op(vk::AttachmentStoreOp::STORE)
        .stencil_load_op(vk::AttachmentLoadOp::DONT_CARE)
        .stencil_store_op(vk::AttachmentStoreOp::DONT_CARE)
        .initial_layout(vk::ImageLayout::UNDEFINED)
        .final_layout(vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL)];
    let depth_ref = vk::AttachmentReference { attachment: 0, layout: vk::ImageLayout::DEPTH_STENCIL_ATTACHMENT_OPTIMAL };
    let subpass = [vk::SubpassDescription::default().pipeline_bind_point(vk::PipelineBindPoint::GRAPHICS).depth_stencil_attachment(&depth_ref)];
    let tests = vk::PipelineStageFlags::EARLY_FRAGMENT_TESTS | vk::PipelineStageFlags::LATE_FRAGMENT_TESTS;
    let dependencies = [
        // The previous frame's reads of the map finish before it is drawn again.
        vk::SubpassDependency::default()
            .src_subpass(vk::SUBPASS_EXTERNAL)
            .dst_subpass(0)
            .src_stage_mask(vk::PipelineStageFlags::FRAGMENT_SHADER)
            .dst_stage_mask(tests)
            .src_access_mask(vk::AccessFlags::SHADER_READ)
            .dst_access_mask(vk::AccessFlags::DEPTH_STENCIL_ATTACHMENT_READ | vk::AccessFlags::DEPTH_STENCIL_ATTACHMENT_WRITE),
        // The map is complete before the world's fragment shader reads it.
        vk::SubpassDependency::default()
            .src_subpass(0)
            .dst_subpass(vk::SUBPASS_EXTERNAL)
            .src_stage_mask(tests)
            .dst_stage_mask(vk::PipelineStageFlags::FRAGMENT_SHADER)
            .src_access_mask(vk::AccessFlags::DEPTH_STENCIL_ATTACHMENT_WRITE)
            .dst_access_mask(vk::AccessFlags::SHADER_READ),
    ];
    let info = vk::RenderPassCreateInfo::default().attachments(&attachment).subpasses(&subpass).dependencies(&dependencies);
    // SAFETY: valid create info.
    unsafe { device.create_render_pass(&info, None) }.at("create_render_pass(shadow)")
}

/// The vertex input of a world triangle's corners (`WorldVertex`): position, normal, info; the shadow
/// pass reads the position only.
fn vertex_input(full: bool) -> (Vec<vk::VertexInputBindingDescription>, Vec<vk::VertexInputAttributeDescription>) {
    let stride = std::mem::size_of::<WorldVertex>() as u32;
    let bindings = vec![vk::VertexInputBindingDescription::default().binding(0).stride(stride).input_rate(vk::VertexInputRate::VERTEX)];
    let mut attributes = vec![vk::VertexInputAttributeDescription::default().location(0).binding(0).format(vk::Format::R32G32B32_SFLOAT).offset(0)];
    if full {
        attributes.push(vk::VertexInputAttributeDescription::default().location(1).binding(0).format(vk::Format::R32G32B32_SFLOAT).offset(12));
        attributes.push(vk::VertexInputAttributeDescription::default().location(2).binding(0).format(vk::Format::R8G8B8A8_UNORM).offset(24));
        attributes.push(vk::VertexInputAttributeDescription::default().location(3).binding(0).format(vk::Format::R32_UINT).offset(28));
    }
    (bindings, attributes)
}

/// A pipeline of the world: `shadow` the shadow maps' (depth only, biased by slope), else the picture
/// pass's world (`depth` tested and written, nearer wins) or sky (painted in order).
#[allow(clippy::too_many_arguments)]
fn create_world_pipeline(device: &ash::Device, vert: vk::ShaderModule, frag: Option<vk::ShaderModule>, layout: vk::PipelineLayout, render_pass: vk::RenderPass, depth: bool, shadow: bool) -> Result<vk::Pipeline, CrtError> {
    let mut stages = vec![vk::PipelineShaderStageCreateInfo::default().stage(vk::ShaderStageFlags::VERTEX).module(vert).name(c"main")];
    if let Some(frag) = frag {
        stages.push(vk::PipelineShaderStageCreateInfo::default().stage(vk::ShaderStageFlags::FRAGMENT).module(frag).name(c"main"));
    }
    let (bindings, attributes) = vertex_input(!shadow);
    let vertex_input = vk::PipelineVertexInputStateCreateInfo::default().vertex_binding_descriptions(&bindings).vertex_attribute_descriptions(&attributes);
    let assembly = vk::PipelineInputAssemblyStateCreateInfo::default().topology(vk::PrimitiveTopology::TRIANGLE_LIST);
    let viewport = vk::PipelineViewportStateCreateInfo::default().viewport_count(1).scissor_count(1);
    // The CPU chose which faces are drawn (their fronts) and which only cast: nothing is culled here.
    let mut raster = vk::PipelineRasterizationStateCreateInfo::default().polygon_mode(vk::PolygonMode::FILL).cull_mode(vk::CullModeFlags::NONE).front_face(vk::FrontFace::COUNTER_CLOCKWISE).line_width(1.0);
    if shadow {
        raster = raster.depth_bias_enable(true).depth_bias_constant_factor(1.0).depth_bias_slope_factor(SHADOW_SLOPE_BIAS);
    }
    let multisample = vk::PipelineMultisampleStateCreateInfo::default().rasterization_samples(vk::SampleCountFlags::TYPE_1);
    let compare = if shadow { vk::CompareOp::LESS } else { vk::CompareOp::GREATER };
    let depth_state = vk::PipelineDepthStencilStateCreateInfo::default().depth_test_enable(depth).depth_write_enable(depth).depth_compare_op(compare);
    // The world writes colour only.
    let rgb = vk::ColorComponentFlags::R | vk::ColorComponentFlags::G | vk::ColorComponentFlags::B;
    let blend_attachment = [vk::PipelineColorBlendAttachmentState::default().color_write_mask(rgb).blend_enable(false)];
    let blend = vk::PipelineColorBlendStateCreateInfo::default().attachments(&blend_attachment[..usize::from(!shadow)]);
    let dynamic_states = [vk::DynamicState::VIEWPORT, vk::DynamicState::SCISSOR];
    let dynamic = vk::PipelineDynamicStateCreateInfo::default().dynamic_states(&dynamic_states);
    let info = vk::GraphicsPipelineCreateInfo::default()
        .stages(&stages)
        .vertex_input_state(&vertex_input)
        .input_assembly_state(&assembly)
        .viewport_state(&viewport)
        .rasterization_state(&raster)
        .multisample_state(&multisample)
        .depth_stencil_state(&depth_state)
        .color_blend_state(&blend)
        .dynamic_state(&dynamic)
        .layout(layout)
        .render_pass(render_pass)
        .subpass(0);
    // SAFETY: valid create info on a live device.
    unsafe { device.create_graphics_pipelines(vk::PipelineCache::null(), &[info], None) }.map(|p| p[0]).map_err(|(_, e)| CrtError::Vk { result: e, at: "create_graphics_pipelines(world)" })
}

impl Gpu {
    /// The device can draw the world: 32-bit depth it can render to and sample.
    pub(crate) fn check_depth_format(&self) -> Result<(), CrtError> {
        // SAFETY: a plain query of the physical device this instance enumerated.
        let props = unsafe { self.instance.get_physical_device_format_properties(self.physical, DEPTH_FORMAT) };
        let need = vk::FormatFeatureFlags::DEPTH_STENCIL_ATTACHMENT | vk::FormatFeatureFlags::SAMPLED_IMAGE;
        if !props.optimal_tiling_features.contains(need) {
            return Err(CrtError::Unsupported("32-bit depth (D32_SFLOAT) as an attachment that shaders read"));
        }
        Ok(())
    }

    /// The world's pipelines in the picture's pass, the shadow maps and their pass.
    pub(crate) fn create_world_pass(&self) -> Result<WorldPass, CrtError> {
        self.check_depth_format()?;
        let device = &self.device;
        let bindings = [
            vk::DescriptorSetLayoutBinding::default().binding(0).descriptor_type(vk::DescriptorType::UNIFORM_BUFFER).descriptor_count(1).stage_flags(vk::ShaderStageFlags::VERTEX | vk::ShaderStageFlags::FRAGMENT),
            vk::DescriptorSetLayoutBinding::default().binding(1).descriptor_type(vk::DescriptorType::COMBINED_IMAGE_SAMPLER).descriptor_count(1).stage_flags(vk::ShaderStageFlags::FRAGMENT),
            vk::DescriptorSetLayoutBinding::default().binding(2).descriptor_type(vk::DescriptorType::COMBINED_IMAGE_SAMPLER).descriptor_count(1).stage_flags(vk::ShaderStageFlags::FRAGMENT),
        ];
        // SAFETY: valid create infos on a live device; the modules are destroyed once the pipelines exist.
        unsafe {
            let set_layout = device.create_descriptor_set_layout(&vk::DescriptorSetLayoutCreateInfo::default().bindings(&bindings), None).at("create_descriptor_set_layout(world)")?;
            let sets = [set_layout];
            let layout = device.create_pipeline_layout(&vk::PipelineLayoutCreateInfo::default().set_layouts(&sets), None).at("create_pipeline_layout(world)")?;
            let push = [vk::PushConstantRange::default().stage_flags(vk::ShaderStageFlags::VERTEX).offset(0).size(4)];
            let shadow_layout = device.create_pipeline_layout(&vk::PipelineLayoutCreateInfo::default().set_layouts(&sets).push_constant_ranges(&push), None).at("create_pipeline_layout(shadow)")?;
            let shadow_pass = create_shadow_pass(device)?;
            let vert = shader_module(device, WORLD_VERT_SPV, "create_shader_module(world.vert)")?;
            let frag = shader_module(device, WORLD_FRAG_SPV, "create_shader_module(world.frag)")?;
            let shadow_vert = shader_module(device, SHADOW_VERT_SPV, "create_shader_module(shadow.vert)")?;
            let world_pipe = create_world_pipeline(device, vert, Some(frag), layout, self.quad_pass.render_pass, true, false)?;
            let sky_pipe = create_world_pipeline(device, vert, Some(frag), layout, self.quad_pass.render_pass, false, false)?;
            let shadow_pipe = create_world_pipeline(device, shadow_vert, None, shadow_layout, shadow_pass, true, true)?;
            device.destroy_shader_module(vert, None);
            device.destroy_shader_module(frag, None);
            device.destroy_shader_module(shadow_vert, None);

            let mut images = [(vk::Image::null(), vk::DeviceMemory::null(), vk::ImageView::null()); 2];
            for (k, &(size, layers)) in IMAGE_LAYERS.iter().enumerate() {
                let info = vk::ImageCreateInfo::default()
                    .image_type(vk::ImageType::TYPE_2D)
                    .format(DEPTH_FORMAT)
                    .extent(vk::Extent3D { width: size, height: size, depth: 1 })
                    .mip_levels(1)
                    .array_layers(layers)
                    .samples(vk::SampleCountFlags::TYPE_1)
                    .tiling(vk::ImageTiling::OPTIMAL)
                    .usage(vk::ImageUsageFlags::DEPTH_STENCIL_ATTACHMENT | vk::ImageUsageFlags::SAMPLED)
                    .sharing_mode(vk::SharingMode::EXCLUSIVE)
                    .initial_layout(vk::ImageLayout::UNDEFINED);
                let image = device.create_image(&info, None).at("create_image(shadows)")?;
                let req = device.get_image_memory_requirements(image);
                let alloc = vk::MemoryAllocateInfo::default().allocation_size(req.size).memory_type_index(self.find_memory_type(req.memory_type_bits, vk::MemoryPropertyFlags::DEVICE_LOCAL)?);
                let memory = device.allocate_memory(&alloc, None).at("allocate_memory(shadows)")?;
                device.bind_image_memory(image, memory, 0).at("bind_image_memory(shadows)")?;
                images[k] = (image, memory, depth_view(device, image, vk::ImageViewType::TYPE_2D_ARRAY, 0, layers)?);
            }
            let mut map_views = Vec::new();
            let mut map_fbs = Vec::new();
            for &(k, layer, size) in &MAPS {
                let view = depth_view(device, images[k].0, vk::ImageViewType::TYPE_2D, layer, 1)?;
                let attachments = [view];
                let fb_info = vk::FramebufferCreateInfo::default().render_pass(shadow_pass).attachments(&attachments).width(size).height(size).layers(1);
                map_fbs.push(device.create_framebuffer(&fb_info, None).at("create_framebuffer(shadow)")?);
                map_views.push(view);
            }
            let sampler_info = vk::SamplerCreateInfo::default()
                .mag_filter(vk::Filter::NEAREST)
                .min_filter(vk::Filter::NEAREST)
                .mipmap_mode(vk::SamplerMipmapMode::NEAREST)
                .address_mode_u(vk::SamplerAddressMode::CLAMP_TO_EDGE)
                .address_mode_v(vk::SamplerAddressMode::CLAMP_TO_EDGE)
                .address_mode_w(vk::SamplerAddressMode::CLAMP_TO_EDGE);
            let sampler = device.create_sampler(&sampler_info, None).at("create_sampler(shadows)")?;
            Ok(WorldPass { set_layout, layout, world_pipe, sky_pipe, shadow_pass, shadow_layout, shadow_pipe, images, map_views, map_fbs, sampler, backdrop: None })
        }
    }

    pub(crate) fn destroy_world_pass(&self, w: &WorldPass) {
        // SAFETY: the device is idle; each handle was created by it and is destroyed once.
        unsafe {
            let d = &self.device;
            for &fb in &w.map_fbs {
                d.destroy_framebuffer(fb, None);
            }
            for &view in &w.map_views {
                d.destroy_image_view(view, None);
            }
            for &(image, memory, view) in &w.images {
                d.destroy_image_view(view, None);
                d.destroy_image(image, None);
                d.free_memory(memory, None);
            }
            d.destroy_sampler(w.sampler, None);
            for pipe in [w.world_pipe, w.sky_pipe, w.shadow_pipe] {
                d.destroy_pipeline(pipe, None);
            }
            d.destroy_pipeline_layout(w.layout, None);
            d.destroy_pipeline_layout(w.shadow_layout, None);
            d.destroy_render_pass(w.shadow_pass, None);
            d.destroy_descriptor_set_layout(w.set_layout, None);
        }
    }

    /// The picture's depth: reversed, as large as the picture.
    pub(super) fn create_depth(&self, extent: vk::Extent2D) -> Result<Image, CrtError> {
        let info = vk::ImageCreateInfo::default()
            .image_type(vk::ImageType::TYPE_2D)
            .format(DEPTH_FORMAT)
            .extent(vk::Extent3D { width: extent.width.max(1), height: extent.height.max(1), depth: 1 })
            .mip_levels(1)
            .array_layers(1)
            .samples(vk::SampleCountFlags::TYPE_1)
            .tiling(vk::ImageTiling::OPTIMAL)
            .usage(vk::ImageUsageFlags::DEPTH_STENCIL_ATTACHMENT)
            .sharing_mode(vk::SharingMode::EXCLUSIVE)
            .initial_layout(vk::ImageLayout::UNDEFINED);
        // SAFETY: valid create info; destroyed with `destroy_image`.
        unsafe {
            let image = self.device.create_image(&info, None).at("create_image(depth)")?;
            let req = self.device.get_image_memory_requirements(image);
            let alloc = vk::MemoryAllocateInfo::default().allocation_size(req.size).memory_type_index(self.find_memory_type(req.memory_type_bits, vk::MemoryPropertyFlags::DEVICE_LOCAL)?);
            let memory = self.device.allocate_memory(&alloc, None).at("allocate_memory(depth)")?;
            self.device.bind_image_memory(image, memory, 0).at("bind_image_memory(depth)")?;
            let view = depth_view(&self.device, image, vk::ImageViewType::TYPE_2D, 0, 1)?;
            Ok(Image { image, memory, view, extent })
        }
    }

    /// A slot's world resources, its set allocated from the pool.
    pub(crate) fn create_world_slot(&self) -> Result<WorldSlot, CrtError> {
        let w = self.world.as_ref().expect("the world pass exists");
        let layouts = [w.set_layout];
        let set_info = vk::DescriptorSetAllocateInfo::default().descriptor_pool(self.descriptor_pool).set_layouts(&layouts);
        // SAFETY: the pool was sized for these sets.
        let set = unsafe { self.device.allocate_descriptor_sets(&set_info) }.at("allocate_descriptor_sets(world)")?[0];
        let host = vk::MemoryPropertyFlags::HOST_VISIBLE | vk::MemoryPropertyFlags::HOST_COHERENT;
        let ubo_size = std::mem::size_of::<WorldUbo>();
        let (vertices, vertex_memory) = self.create_buffer(VERTEX_BYTES, vk::BufferUsageFlags::VERTEX_BUFFER, host)?;
        let (ubo, ubo_memory) = self.create_buffer(ubo_size, vk::BufferUsageFlags::UNIFORM_BUFFER, host)?;
        // SAFETY: host-visible memory mapped for the buffers' lifetime; the set and buffers are live.
        unsafe {
            let vertex_ptr = self.device.map_memory(vertex_memory, 0, VERTEX_BYTES as u64, vk::MemoryMapFlags::empty()).at("map_memory(world)")? as *mut u8;
            let ubo_ptr = self.device.map_memory(ubo_memory, 0, ubo_size as u64, vk::MemoryMapFlags::empty()).at("map_memory(world ubo)")? as *mut u8;
            let ubo_info = [vk::DescriptorBufferInfo { buffer: ubo, offset: 0, range: ubo_size as u64 }];
            let image_info = w.images.map(|(_, _, view)| [vk::DescriptorImageInfo { sampler: w.sampler, image_view: view, image_layout: vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL }]);
            let writes = [
                vk::WriteDescriptorSet::default().dst_set(set).dst_binding(0).descriptor_type(vk::DescriptorType::UNIFORM_BUFFER).buffer_info(&ubo_info),
                vk::WriteDescriptorSet::default().dst_set(set).dst_binding(1).descriptor_type(vk::DescriptorType::COMBINED_IMAGE_SAMPLER).image_info(&image_info[0]),
                vk::WriteDescriptorSet::default().dst_set(set).dst_binding(2).descriptor_type(vk::DescriptorType::COMBINED_IMAGE_SAMPLER).image_info(&image_info[1]),
            ];
            self.device.update_descriptor_sets(&writes, &[]);
            Ok(WorldSlot { set, vertices, vertex_memory, vertex_ptr, vertex_size: VERTEX_BYTES, ubo, ubo_memory, ubo_ptr, draw: None })
        }
    }

    pub(crate) fn destroy_world_slot(&self, s: &WorldSlot) {
        // SAFETY: the device is idle; each handle is destroyed once (the set goes with the pool's reset).
        unsafe {
            self.device.unmap_memory(s.vertex_memory);
            self.device.destroy_buffer(s.vertices, None);
            self.device.free_memory(s.vertex_memory, None);
            self.device.unmap_memory(s.ubo_memory);
            self.device.destroy_buffer(s.ubo, None);
            self.device.free_memory(s.ubo_memory, None);
        }
    }

    /// Writes the frame's world (or its absence) into the slot (idle: its fence was waited on).
    pub(crate) fn write_world(&mut self, si: usize, world: Option<&World>) -> Result<(), CrtError> {
        let Some(world) = world.filter(|w| w.triangles() > 0) else {
            self.slots[si].world.draw = None;
            return Ok(());
        };
        let bytes = std::mem::size_of_val(world.vertices.as_slice());
        if bytes > self.slots[si].world.vertex_size {
            let size = bytes.next_power_of_two();
            let host = vk::MemoryPropertyFlags::HOST_VISIBLE | vk::MemoryPropertyFlags::HOST_COHERENT;
            let (buffer, memory) = self.create_buffer(size, vk::BufferUsageFlags::VERTEX_BUFFER, host)?;
            // SAFETY: the old buffer is idle (this slot's fence was waited on) and destroyed once.
            unsafe {
                let ptr = self.device.map_memory(memory, 0, size as u64, vk::MemoryMapFlags::empty()).at("map_memory(world)")? as *mut u8;
                let s = &self.slots[si].world;
                self.device.unmap_memory(s.vertex_memory);
                self.device.destroy_buffer(s.vertices, None);
                self.device.free_memory(s.vertex_memory, None);
                let s = &mut self.slots[si].world;
                (s.vertices, s.vertex_memory, s.vertex_ptr, s.vertex_size) = (buffer, memory, ptr, size);
            }
        }
        // The backdrop's map is drawn anew when its shape changed (or it never was).
        let pass = self.world.as_mut().expect("the world pass exists");
        let has_backdrop = world.backdrop + world.backdrop_cast > 0;
        let backdrop_map = match pass.backdrop {
            None => true,
            Some((version, _, _)) => has_backdrop && version != world.backdrop_version,
        };
        if backdrop_map {
            let (m, texel) = if has_backdrop { backdrop_matrix(world) } else { empty_matrix(world.sun) };
            pass.backdrop = Some((world.backdrop_version, m, texel));
        }
        let (_, m, texel) = pass.backdrop.expect("set above");
        let size = [self.mode_dims.0 as f32, self.mode_dims.1 as f32];
        let ubo = world_ubo(world, size, (m, texel));
        let s = &mut self.slots[si].world;
        // SAFETY: both buffers map at least these bytes of host-coherent memory the GPU is not reading.
        unsafe {
            std::ptr::copy_nonoverlapping(world.vertices.as_ptr().cast::<u8>(), s.vertex_ptr, bytes);
            std::ptr::copy_nonoverlapping((&ubo as *const WorldUbo).cast::<u8>(), s.ubo_ptr, std::mem::size_of::<WorldUbo>());
        }
        s.draw = Some(Draw { sky: world.sky, drawn: world.drawn, cast: world.cast, backdrop: world.backdrop, backdrop_cast: world.backdrop_cast, backdrop_map });
        Ok(())
    }

    /// Records the frame's shadow maps (outside any render pass, before the picture's): the cascades every
    /// frame, the backdrop's when its shape changed.
    pub(crate) fn record_shadows(&self, cb: vk::CommandBuffer, si: usize) {
        let s = &self.slots[si].world;
        let Some(draw) = s.draw else { return };
        let w = self.world.as_ref().expect("the world pass exists");
        let device = &self.device;
        let clear = [vk::ClearValue { depth_stencil: vk::ClearDepthStencilValue { depth: 1.0, stencil: 0 } }];
        let layers: Vec<(usize, u32, u32)> = {
            let first_play = draw.sky;
            let first_backdrop = draw.sky + draw.drawn + draw.cast;
            let mut l: Vec<(usize, u32, u32)> = (0..CASCADES).map(|c| (c, first_play, draw.drawn + draw.cast)).collect();
            if draw.backdrop_map {
                l.push((BACKDROP_MAP, first_backdrop, draw.backdrop + draw.backdrop_cast));
            }
            l
        };
        // SAFETY: recorded outside any render pass into the slot's command buffer; every handle is live,
        // the vertex buffer holds the frame's corners and the set is the slot's.
        unsafe {
            for (map, first, count) in layers {
                let size = MAPS[map].2;
                let extent = vk::Extent2D { width: size, height: size };
                let rp = vk::RenderPassBeginInfo::default().render_pass(w.shadow_pass).framebuffer(w.map_fbs[map]).render_area(vk::Rect2D { offset: vk::Offset2D { x: 0, y: 0 }, extent }).clear_values(&clear);
                device.cmd_begin_render_pass(cb, &rp, vk::SubpassContents::INLINE);
                if count > 0 {
                    device.cmd_bind_pipeline(cb, vk::PipelineBindPoint::GRAPHICS, w.shadow_pipe);
                    let viewport = vk::Viewport { x: 0.0, y: 0.0, width: size as f32, height: size as f32, min_depth: 0.0, max_depth: 1.0 };
                    device.cmd_set_viewport(cb, 0, &[viewport]);
                    device.cmd_set_scissor(cb, 0, &[vk::Rect2D { offset: vk::Offset2D { x: 0, y: 0 }, extent }]);
                    device.cmd_bind_descriptor_sets(cb, vk::PipelineBindPoint::GRAPHICS, w.shadow_layout, 0, &[s.set], &[]);
                    device.cmd_push_constants(cb, w.shadow_layout, vk::ShaderStageFlags::VERTEX, 0, &(map as i32).to_le_bytes());
                    device.cmd_bind_vertex_buffers(cb, 0, &[s.vertices], &[0]);
                    device.cmd_draw(cb, count * 3, 1, first * 3, 0);
                }
                device.cmd_end_render_pass(cb);
            }
        }
    }

    /// Records the world inside the picture's pass: the sky painted in order, then the rest with depth and
    /// shadows.
    pub(crate) fn record_world(&self, cb: vk::CommandBuffer, si: usize) {
        let s = &self.slots[si].world;
        let Some(draw) = s.draw else { return };
        let w = self.world.as_ref().expect("the world pass exists");
        let device = &self.device;
        // SAFETY: recorded inside the picture's pass, whose viewport and scissor are set; the set matches
        // the layout and the vertex buffer holds the frame's corners.
        unsafe {
            device.cmd_bind_descriptor_sets(cb, vk::PipelineBindPoint::GRAPHICS, w.layout, 0, &[s.set], &[]);
            device.cmd_bind_vertex_buffers(cb, 0, &[s.vertices], &[0]);
            if draw.sky > 0 {
                device.cmd_bind_pipeline(cb, vk::PipelineBindPoint::GRAPHICS, w.sky_pipe);
                device.cmd_draw(cb, draw.sky * 3, 1, 0, 0);
            }
            device.cmd_bind_pipeline(cb, vk::PipelineBindPoint::GRAPHICS, w.world_pipe);
            if draw.drawn > 0 {
                device.cmd_draw(cb, draw.drawn * 3, 1, draw.sky * 3, 0);
            }
            if draw.backdrop > 0 {
                device.cmd_draw(cb, draw.backdrop * 3, 1, (draw.sky + draw.drawn + draw.cast) * 3, 0);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::frame::WorldView;

    /// The valley floor, 150 below the eye, and its two slopes rising to 250 above it, out to 3000 deep:
    /// the corners of a heightfield at (x, z).
    fn height(x: f32) -> f32 { if x.abs() <= 1200.0 { -150.0 } else { -150.0 + (x.abs() - 1200.0) * 400.0 / 1300.0 } }

    const XS: [f32; 4] = [-2500.0, -1200.0, 1200.0, 2500.0];

    fn world() -> World {
        let mut w = World::new(WorldView { scale: [272.0, 239.4], centre: [320.0, 180.0], near: 8.0 });
        w.sun = [-0.42, 1.0, -0.38];
        w.shadow_far = 3000.0;
        let info = WorldVertex::info(0, 0);
        let v = |x: f32, z: f32| WorldVertex { pos: [x, height(x), z], normal: [0.0, 1.0, 0.0], rgba: [90, 90, 90, 255], info };
        for k in 0..3 {
            let (x0, x1) = (XS[k], XS[k + 1]);
            w.vertices.extend([v(x0, -300.0), v(x0, 3000.0), v(x1, 3000.0), v(x0, -300.0), v(x1, 3000.0), v(x1, -300.0)]);
        }
        w.drawn = 6;
        w
    }

    fn apply(m: &[f32; 16], p: [f32; 3]) -> [f32; 4] {
        let mut out = [0.0; 4];
        for (row, o) in out.iter_mut().enumerate() {
            *o = m[row] * p[0] + m[4 + row] * p[1] + m[8 + row] * p[2] + m[12 + row];
        }
        out
    }

    #[test]
    fn the_projection_is_the_game_s() {
        let w = world();
        let ubo = world_ubo(&w, [640.0, 360.0], empty_matrix(w.sun));
        for p in [[0.0, 0.0, 500.0], [130.0, -40.0, 220.0], [-900.0, 300.0, 2500.0]] {
            let clip = [ubo.proj[0] * p[0] + ubo.proj[2] * p[2], ubo.proj[1] * p[1] + ubo.proj[3] * p[2]];
            let pixel = [(clip[0] / p[2] + 1.0) * 320.0, (clip[1] / p[2] + 1.0) * 180.0];
            let game = [320.0 + p[0] * 272.0 / p[2], 180.0 - p[1] * 239.4 / p[2]];
            assert!((pixel[0] - game[0]).abs() < 1e-3 && (pixel[1] - game[1]).abs() < 1e-3, "{pixel:?} {game:?}");
        }
        assert_eq!(ubo.depth[0], 8.0, "depth is near / z: 1 at the near plane");
    }

    /// Every point of the ground the eye sees lies inside the map of the cascade its depth falls in, as
    /// does a caster high above it toward the sun, nearer the sun along the same ray.
    #[test]
    fn each_cascade_holds_its_ground_and_its_casters() {
        let w = world();
        let ubo = world_ubo(&w, [640.0, 360.0], empty_matrix(w.sun));
        assert_eq!(ubo.splits[CASCADES - 1], 3000.0);
        let mut seen = [0; CASCADES];
        for i in 0..=200 {
            for j in 0..=200 {
                let x = -2500.0 + 25.0 * i as f32;
                let z = 8.0 + 14.96 * j as f32;
                let p = [x, height(x), z];
                let (px, py) = (320.0 + p[0] * 272.0 / z, 180.0 - p[1] * 239.4 / z);
                if !(0.0..640.0).contains(&px) || !(0.0..360.0).contains(&py) {
                    continue;
                }
                let c = (0..CASCADES).find(|&c| z <= ubo.splits[c]).unwrap();
                seen[c] += 1;
                let l = apply(&ubo.light[c], p);
                assert!(l[0].abs() <= 1.0 && l[1].abs() <= 1.0 && (0.0..=1.0).contains(&l[2]), "cascade {c}: {p:?} -> {l:?}");
                let s = normalized(w.sun);
                let above = [p[0] + s[0] * 2000.0, p[1] + s[1] * 2000.0, p[2] + s[2] * 2000.0];
                let la = apply(&ubo.light[c], above);
                assert!(la[2] >= 0.0 && la[2] < l[2], "a caster toward the sun is nearer it: {la:?} {l:?}");
                assert!((la[0] - l[0]).abs() < 1e-3 && (la[1] - l[1]).abs() < 1e-3, "along one ray");
            }
        }
        assert!(seen.iter().all(|&n| n > 100), "{seen:?}");
    }

    /// The nearest cascade's texels are finer than the picture's pixels where the player flies (the ship
    /// is about 180 units ahead of the eye): its hull can shadow itself in detail. The two beyond, a
    /// quarter of its size, are two and one and a half of the picture's pixels where they start.
    #[test]
    fn the_cascades_are_about_as_fine_as_the_picture() {
        let w = world();
        let ubo = world_ubo(&w, [640.0, 360.0], empty_matrix(w.sun));
        assert!(ubo.splits[0] > 240.0, "the ship and what is just ahead of it are in the nearest: {:?}", ubo.splits);
        let pixel_at_player = 180.0 / 272.0;
        let ratios: Vec<f32> = (1..CASCADES).map(|c| ubo.texel[c] / (ubo.splits[c - 1] / 272.0)).collect();
        println!("texels {:?} splits {:?}: cascade 0 {} of a pixel at the player, then {ratios:?} pixels", ubo.texel, ubo.splits, ubo.texel[0] / pixel_at_player);
        assert!(ubo.texel[0] < pixel_at_player * 0.75, "texel {} vs pixel {pixel_at_player}", ubo.texel[0]);
        assert!(ratios[0] < 2.2 && ratios[1] < 1.7, "{ratios:?}");
    }
}
