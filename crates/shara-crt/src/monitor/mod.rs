//! The Monitor tier: the CRT monitor of Chopper 2 (`../chopper2/crates/chopper2-crt`), which is IMPACT
//! HD's "Monitor" tier (`../impactpihd/crates/ihd-crt`), itself the physical CRT of RayTracedGL1
//! restructured for the Raspberry Pi 5. Here it shows the card's frame in the presenter's window
//! (THIRD-PARTY.md).
//!
//! `monitor_rt.rs` (the settings, the shaders' constants, the mask, the face's regions) and the `mon_*`
//! shaders are Chopper 2's, but for the face's shape, which follows the picture's (this card's scan
//! pixels are not square); this file is the Vulkan around them: the images between the card's frame and
//! the window, the passes, and each frame's constants. `support.rs` is what it takes from the presenter.
//!
//! A frame's passes: the geometry and glass tables (an eighth of the window); the video signal (a texel
//! a pixel of the card's frame, through the amplifier); the three guns' spots; the glow (a sixteenth of
//! the signal: down, across, down); the beam's field (the signal's width by the picture's height) and
//! each gun's share under the mask; and the face, into the window: curved glass, shadow mask, halation,
//! room light and bezel.
use std::time::Instant;

use ash::vk;

use crate::gpu::{CrtError as GpuError, VkResultExt};

pub mod model;
pub mod monitor_rt;
pub(crate) mod support;

pub use monitor_rt::MonitorRt;
pub(crate) use support::{Shared, Stamps};
use support::{COLOR_LAYERS, COLOR_RANGE, Image, VERT_SPV, fullscreen_pipeline};

/// The raster's size (`MonitorRt::size`) that overscans: with the yoke's small errors and breathing the
/// picture still reaches the glass's edge all round, and about 2% of the frame is behind the bezel at
/// each edge.
pub const OVERSCAN: f32 = 1.04;
use monitor_rt::{FaceRegions, MonFrame, MonGlobals};

const SIGNAL_FRAG: &[u8] = include_bytes!("../../shaders/mon_signal.frag.spv");
const SPOT_FRAG: &[u8] = include_bytes!("../../shaders/mon_spot.frag.spv");
const DOWN_FRAG: &[u8] = include_bytes!("../../shaders/mon_down.frag.spv");
const GLOW_H_FRAG: &[u8] = include_bytes!("../../shaders/mon_glow_h.frag.spv");
const GLOW_V_FRAG: &[u8] = include_bytes!("../../shaders/mon_glow_v.frag.spv");
const BEAM_FRAG: &[u8] = include_bytes!("../../shaders/mon_beam.frag.spv");
const GEO_FRAG: &[u8] = include_bytes!("../../shaders/mon_geo.frag.spv");
const FACE_FRAG: &[u8] = include_bytes!("../../shaders/mon_face.frag.spv");
const FACE_INNER_FRAG: &[u8] = include_bytes!("../../shaders/mon_face_inner.frag.spv");
const FACE_BEZEL_FRAG: &[u8] = include_bytes!("../../shaders/mon_face_bezel.frag.spv");
const SIGNAL_CLEAN_FRAG: &[u8] = include_bytes!("../../shaders/mon_signal_clean.frag.spv");
const SPOT_CONVERGED_FRAG: &[u8] = include_bytes!("../../shaders/mon_spot_converged.frag.spv");
const TRACE_FRAG: &[u8] = include_bytes!("../../shaders/mon_trace.frag.spv");
const BEAM_TWO_FRAG: &[u8] = include_bytes!("../../shaders/mon_beam_two.frag.spv");

/// The glow and the two tables: beam currents that overshoot 1.0 at edges, small differences of
/// positions.
const HALF_FORMAT: vk::Format = vk::Format::R16G16B16A16_SFLOAT;
/// The signal, the spot and the beam's light: three small floats in 32 bits (every value is positive).
const SCAN_FORMAT: vk::Format = vk::Format::B10G11R11_UFLOAT_PACK32;
/// Each gun's share of the field's light that the mask modulates.
const SHARE_FORMAT: vk::Format = vk::Format::R5G6B5_UNORM_PACK16;
/// The shadow mask's texture: each dot's coverage of a pixel.
const MASK_FORMAT: vk::Format = vk::Format::R8G8B8A8_UNORM;
/// The glow images: the source, near and wide across, near, wide, and the halation.
const G_DOWN: usize = 0;
const G_NEAR_H: usize = 1;
const G_WIDE_H: usize = 2;
const G_NEAR: usize = 3;
const G_WIDE: usize = 4;
const G_SUM: usize = 5;

const TEX: vk::DescriptorType = vk::DescriptorType::COMBINED_IMAGE_SAMPLER;
const UBO: vk::DescriptorType = vk::DescriptorType::UNIFORM_BUFFER;

/// The monitor's cheaper passes, each a switch (chosen when the monitor is made): what the Raspberry
/// Pi 5 needs to draw the game and the monitor in a sixtieth of a second (todo_render.md, R7).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Lean {
    /// The signal without the amplifier's noise and the mains hum's bar (the game's dither is already
    /// noise in the picture, new each frame).
    pub clean: bool,
    /// The three guns converged: the spot pass reads the signal three times, not nine.
    pub converged: bool,
    /// The beam's light from the two nearest lines, not three (and the guns converged).
    pub two_lines: bool,
    /// The signal and the spot in one pass (`mon_trace.frag`: clean and converged too), where the
    /// amplifier's response is two scan pixels and the device filters the game's frame; the two passes
    /// otherwise.
    pub merged: bool,
}

impl Lean {
    pub const ALL: Lean = Lean { clean: true, converged: true, two_lines: true, merged: true };

    /// From a list of `clean`, `converged`, `two`, `merged` between commas; `full` or nothing is none of
    /// them, `lean` all.
    pub fn parse(list: &str) -> Result<Lean, String> {
        let mut lean = Lean::default();
        for word in list.split(',').map(str::trim).filter(|w| !w.is_empty()) {
            match word {
                "full" => lean = Lean::default(),
                "lean" => lean = Lean::ALL,
                "clean" => lean.clean = true,
                "converged" => lean.converged = true,
                "two" => lean.two_lines = true,
                "merged" => lean.merged = true,
                other => return Err(format!("{other}: not one of full, lean, clean, converged, two, merged")),
            }
        }
        Ok(lean)
    }
}

/// A pipeline with its layouts.
#[derive(Clone, Copy)]
struct Pass {
    set_layout: vk::DescriptorSetLayout,
    layout: vk::PipelineLayout,
    pipeline: vk::Pipeline,
}

/// A host-visible buffer kept mapped.
struct HostBuffer {
    buffer: vk::Buffer,
    memory: vk::DeviceMemory,
    ptr: *mut u8,
    size: usize,
}

/// The images whose sizes follow the picture and the window.
struct Sized {
    signal: Image,
    signal_fb: vk::Framebuffer,
    spot: Image,
    spot_fb: vk::Framebuffer,
    glow: [Image; 6],
    /// The source's, across (near and wide), down (near, wide, halation).
    glow_fb: [vk::Framebuffer; 3],
    field: Image,
    share: Image,
    field_fb: vk::Framebuffer,
    geo: Image,
    glass: Image,
    geo_fb: vk::Framebuffer,
    /// A host copy of the glow's source, for the average beam current (breathing).
    readback: HostBuffer,
    /// The readback holds a frame's glow source (written by the slot's last submission).
    read_valid: bool,
}

#[derive(Clone, Copy)]
struct Sets {
    globals: vk::DescriptorSet,
    signal: vk::DescriptorSet,
    spot: vk::DescriptorSet,
    down: vk::DescriptorSet,
    glow_h: vk::DescriptorSet,
    glow_v: vk::DescriptorSet,
    beam: vk::DescriptorSet,
    face: vk::DescriptorSet,
    geo: vk::DescriptorSet,
}

struct Slot {
    ubo: HostBuffer,
    sets: Sets,
    sized: Option<Sized>,
}

/// The monitor, drawn into the presenter's window.
pub struct Crt {
    /// The monitor's settings; changed between frames, they take effect at the next.
    pub settings: MonitorRt,
    lean: Lean,
    /// The game's frame's size, pixels: the picture the tube scans.
    frame: [u32; 2],
    half_pass: vk::RenderPass,
    scan_pass: vk::RenderPass,
    two_pass: vk::RenderPass,
    three_pass: vk::RenderPass,
    field_pass: vk::RenderPass,
    globals_layout: vk::DescriptorSetLayout,
    geo: Pass,
    signal: Pass,
    spot: Pass,
    /// The signal and the spot in one (`Lean::merged`), into the spot's image.
    trace: Pass,
    down: Pass,
    glow_h: Pass,
    glow_v: Pass,
    beam: Pass,
    /// The face in the window's pass: all of it, inside the glass only, the bezel only (one layout).
    face: Pass,
    face_inner: vk::Pipeline,
    face_bezel: vk::Pipeline,
    linear: vk::Sampler,
    mask_sampler: vk::Sampler,
    /// The game's frame's sampler where the device does not filter its format.
    nearest: Option<vk::Sampler>,
    pool: vk::DescriptorPool,
    slots: Vec<Slot>,
    /// The shadow mask's texture and the pixel size (in triad pitches) it was averaged for.
    mask: Option<(Image, f32)>,
    regions: FaceRegions,
    regions_key: Option<[u32; 10]>,
    /// The smoothed average beam current.
    beam_avg: f32,
    seed: u32,
    started: Instant,
    last: Option<Instant>,
}

/// A pass that writes images of `formats` that later fragment shaders read.
fn sampled_pass(shared: &Shared, formats: &[vk::Format]) -> Result<vk::RenderPass, GpuError> {
    let attachment: Vec<vk::AttachmentDescription> = formats
        .iter()
        .map(|&format| {
            vk::AttachmentDescription::default()
                .format(format)
                .samples(vk::SampleCountFlags::TYPE_1)
                .load_op(vk::AttachmentLoadOp::DONT_CARE)
                .store_op(vk::AttachmentStoreOp::STORE)
                .stencil_load_op(vk::AttachmentLoadOp::DONT_CARE)
                .stencil_store_op(vk::AttachmentStoreOp::DONT_CARE)
                .initial_layout(vk::ImageLayout::UNDEFINED)
                .final_layout(vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL)
        })
        .collect();
    let color_ref: Vec<vk::AttachmentReference> = (0..formats.len() as u32).map(|attachment| vk::AttachmentReference { attachment, layout: vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL }).collect();
    let subpass = [vk::SubpassDescription::default().pipeline_bind_point(vk::PipelineBindPoint::GRAPHICS).color_attachments(&color_ref)];
    let dependencies = [
        // Earlier shader reads of this image finish before it is written.
        vk::SubpassDependency::default()
            .src_subpass(vk::SUBPASS_EXTERNAL)
            .dst_subpass(0)
            .src_stage_mask(vk::PipelineStageFlags::FRAGMENT_SHADER)
            .dst_stage_mask(vk::PipelineStageFlags::COLOR_ATTACHMENT_OUTPUT)
            .src_access_mask(vk::AccessFlags::SHADER_READ)
            .dst_access_mask(vk::AccessFlags::COLOR_ATTACHMENT_WRITE),
        // The write is visible to the next pass's fragment shader.
        vk::SubpassDependency::default()
            .src_subpass(0)
            .dst_subpass(vk::SUBPASS_EXTERNAL)
            .src_stage_mask(vk::PipelineStageFlags::COLOR_ATTACHMENT_OUTPUT)
            .dst_stage_mask(vk::PipelineStageFlags::FRAGMENT_SHADER)
            .src_access_mask(vk::AccessFlags::COLOR_ATTACHMENT_WRITE)
            .dst_access_mask(vk::AccessFlags::SHADER_READ),
    ];
    let info = vk::RenderPassCreateInfo::default().attachments(&attachment).subpasses(&subpass).dependencies(&dependencies);
    // SAFETY: valid create info.
    unsafe { shared.device.create_render_pass(&info, None) }.at("create_render_pass(crt)")
}

fn set_layout(shared: &Shared, types: &[vk::DescriptorType]) -> Result<vk::DescriptorSetLayout, GpuError> {
    let bindings: Vec<vk::DescriptorSetLayoutBinding> =
        types.iter().enumerate().map(|(b, &ty)| vk::DescriptorSetLayoutBinding::default().binding(b as u32).descriptor_type(ty).descriptor_count(1).stage_flags(vk::ShaderStageFlags::FRAGMENT)).collect();
    // SAFETY: valid create info.
    unsafe { shared.device.create_descriptor_set_layout(&vk::DescriptorSetLayoutCreateInfo::default().bindings(&bindings), None) }.at("create_descriptor_set_layout(crt)")
}

/// A full-screen pass of `frag` writing `targets` attachments of `render_pass`: set 0 the globals unless
/// `globals` is `None`, then the pass's own `bindings`; `push_bytes` of push constants.
#[allow(clippy::too_many_arguments)]
fn create_pass(shared: &Shared, vert: vk::ShaderModule, frag: &[u8], render_pass: vk::RenderPass, targets: usize, globals: Option<vk::DescriptorSetLayout>, bindings: &[vk::DescriptorType], push_bytes: u32) -> Result<Pass, GpuError> {
    let own = set_layout(shared, bindings)?;
    let mut layouts = Vec::new();
    layouts.extend(globals);
    layouts.push(own);
    let push = [vk::PushConstantRange::default().stage_flags(vk::ShaderStageFlags::FRAGMENT).offset(0).size(push_bytes.max(4))];
    let mut info = vk::PipelineLayoutCreateInfo::default().set_layouts(&layouts);
    if push_bytes > 0 {
        info = info.push_constant_ranges(&push);
    }
    // SAFETY: valid create info on a live device; the fragment module is destroyed once the pipeline is
    // made.
    unsafe {
        let layout = shared.device.create_pipeline_layout(&info, None).at("create_pipeline_layout(crt)")?;
        let module = shared.shader_module(frag, "create_shader_module(crt)")?;
        let pipeline = fullscreen_pipeline(shared, vert, module, layout, render_pass, targets);
        shared.device.destroy_shader_module(module, None);
        Ok(Pass { set_layout: own, layout, pipeline: pipeline? })
    }
}

impl Crt {
    /// The monitor for a game's frame `frame_view` (`frame` pixels, read in `SHADER_READ_ONLY_OPTIMAL`),
    /// its last pass in `window_pass` (the window's). `slots` frames may be in flight. `lean`: the cheaper
    /// passes to use.
    pub fn new(shared: &Shared, frame_view: vk::ImageView, frame_format: vk::Format, frame: [u32; 2], window_pass: vk::RenderPass, slots: usize, settings: MonitorRt, lean: Lean) -> Result<Crt, GpuError> {
        let d = &shared.device;
        use vk::FormatFeatureFlags as F;
        for (format, what) in [(HALF_FORMAT, "RGBA16F images"), (SCAN_FORMAT, "B10G11R11 float images")] {
            if !shared.supports(format, F::COLOR_ATTACHMENT | F::SAMPLED_IMAGE | F::SAMPLED_IMAGE_FILTER_LINEAR) {
                return Err(GpuError::Unsupported(what));
            }
        }
        let half_pass = sampled_pass(shared, &[HALF_FORMAT])?;
        let scan_pass = sampled_pass(shared, &[SCAN_FORMAT])?;
        let field_pass = sampled_pass(shared, &[SCAN_FORMAT, SHARE_FORMAT])?;
        let two_pass = sampled_pass(shared, &[HALF_FORMAT; 2])?;
        let three_pass = sampled_pass(shared, &[HALF_FORMAT; 3])?;
        let globals_layout = set_layout(shared, &[UBO])?;
        let g = Some(globals_layout);
        let vert = shared.shader_module(VERT_SPV, "create_shader_module(fullscreen.vert)")?;
        let made = (|| -> Result<_, GpuError> {
            let geo = create_pass(shared, vert, GEO_FRAG, two_pass, 2, None, &[UBO], 0)?;
            let signal = create_pass(shared, vert, if lean.clean { SIGNAL_CLEAN_FRAG } else { SIGNAL_FRAG }, scan_pass, 1, g, &[TEX], 0)?;
            let spot = create_pass(shared, vert, if lean.converged || lean.two_lines { SPOT_CONVERGED_FRAG } else { SPOT_FRAG }, scan_pass, 1, g, &[TEX], 0)?;
            let trace = create_pass(shared, vert, TRACE_FRAG, scan_pass, 1, g, &[TEX], 0)?;
            let down = create_pass(shared, vert, DOWN_FRAG, half_pass, 1, None, &[TEX], 0)?;
            let glow_h = create_pass(shared, vert, GLOW_H_FRAG, two_pass, 2, None, &[TEX], 8)?;
            let glow_v = create_pass(shared, vert, GLOW_V_FRAG, three_pass, 3, None, &[TEX; 2], 8)?;
            let beam = create_pass(shared, vert, if lean.two_lines { BEAM_TWO_FRAG } else { BEAM_FRAG }, field_pass, 2, g, &[TEX; 2], 0)?;
            let face = create_pass(shared, vert, FACE_FRAG, window_pass, 1, g, &[TEX; 7], 0)?;
            let variant = |frag: &[u8]| -> Result<vk::Pipeline, GpuError> {
                let module = shared.shader_module(frag, "create_shader_module(crt face)")?;
                let pipeline = fullscreen_pipeline(shared, vert, module, face.layout, window_pass, 1);
                // SAFETY: the module is not needed once the pipeline exists (or failed).
                unsafe { d.destroy_shader_module(module, None) };
                pipeline
            };
            let (face_inner, face_bezel) = (variant(FACE_INNER_FRAG)?, variant(FACE_BEZEL_FRAG)?);
            Ok((geo, signal, spot, trace, down, glow_h, glow_v, beam, face, face_inner, face_bezel))
        })();
        // SAFETY: the vertex module is not needed once the pipelines exist (or failed).
        unsafe { d.destroy_shader_module(vert, None) };
        let (geo, signal, spot, trace, down, glow_h, glow_v, beam, face, face_inner, face_bezel) = made?;
        let sampler = |filter: vk::Filter, mode: vk::SamplerAddressMode| {
            let info = vk::SamplerCreateInfo::default().mag_filter(filter).min_filter(filter).mipmap_mode(vk::SamplerMipmapMode::NEAREST).address_mode_u(mode).address_mode_v(mode).address_mode_w(mode);
            // SAFETY: valid create info; destroyed in `destroy`.
            unsafe { d.create_sampler(&info, None) }.at("create_sampler(crt)")
        };
        let linear = sampler(vk::Filter::LINEAR, vk::SamplerAddressMode::CLAMP_TO_EDGE)?;
        let mask_sampler = sampler(vk::Filter::LINEAR, vk::SamplerAddressMode::REPEAT)?;
        // The game's frame is read at its texels' middles when the tube scans every line of it, between
        // them (filtered down) when it scans fewer: bilinear where the device filters the format.
        let nearest = if shared.supports(frame_format, F::SAMPLED_IMAGE_FILTER_LINEAR) { None } else { Some(sampler(vk::Filter::NEAREST, vk::SamplerAddressMode::CLAMP_TO_EDGE)?) };
        let frame_sampler = nearest.unwrap_or(linear);
        let n = slots as u32;
        let sizes = [vk::DescriptorPoolSize { ty: UBO, descriptor_count: 2 * n }, vk::DescriptorPoolSize { ty: TEX, descriptor_count: 15 * n }];
        // SAFETY: valid create info; destroyed in `destroy`.
        let pool = unsafe { d.create_descriptor_pool(&vk::DescriptorPoolCreateInfo::default().max_sets(9 * n).pool_sizes(&sizes), None) }.at("create_descriptor_pool(crt)")?;
        let mut crt = Crt {
            settings,
            lean,
            frame,
            half_pass,
            scan_pass,
            two_pass,
            three_pass,
            field_pass,
            globals_layout,
            geo,
            signal,
            spot,
            trace,
            down,
            glow_h,
            glow_v,
            beam,
            face,
            face_inner,
            face_bezel,
            linear,
            mask_sampler,
            nearest,
            pool,
            slots: Vec::new(),
            mask: None,
            regions: FaceRegions::default(),
            regions_key: None,
            beam_avg: 0.0,
            seed: 0,
            started: Instant::now(),
            last: None,
        };
        let layouts = [globals_layout, signal.set_layout, spot.set_layout, down.set_layout, glow_h.set_layout, glow_v.set_layout, beam.set_layout, face.set_layout, geo.set_layout];
        for _ in 0..slots {
            // SAFETY: the pool has room for every slot's sets.
            let s = unsafe { d.allocate_descriptor_sets(&vk::DescriptorSetAllocateInfo::default().descriptor_pool(pool).set_layouts(&layouts)) }.at("allocate_descriptor_sets(crt)")?;
            let sets = Sets { globals: s[0], signal: s[1], spot: s[2], down: s[3], glow_h: s[4], glow_v: s[5], beam: s[6], face: s[7], geo: s[8] };
            let size = std::mem::size_of::<MonGlobals>();
            let (buffer, memory) = shared.create_buffer(size, vk::BufferUsageFlags::UNIFORM_BUFFER, vk::MemoryPropertyFlags::HOST_VISIBLE | vk::MemoryPropertyFlags::HOST_COHERENT)?;
            // SAFETY: host-visible memory mapped for the buffer's lifetime (unmapped in `destroy`).
            let ptr = unsafe { d.map_memory(memory, 0, vk::WHOLE_SIZE, vk::MemoryMapFlags::empty()) }.at("map_memory(crt ubo)")? as *mut u8;
            let info = [vk::DescriptorBufferInfo { buffer, offset: 0, range: size as u64 }];
            let writes = [sets.globals, sets.geo].map(|set| vk::WriteDescriptorSet::default().dst_set(set).dst_binding(0).descriptor_type(UBO).buffer_info(&info));
            // SAFETY: the sets and the buffer are live.
            unsafe { d.update_descriptor_sets(&writes, &[]) };
            crt.write_textures(shared, sets.signal, &[(frame_view, frame_sampler)]);
            crt.slots.push(Slot { ubo: HostBuffer { buffer, memory, ptr, size }, sets, sized: None });
        }
        Ok(crt)
    }

    fn write_textures(&self, shared: &Shared, set: vk::DescriptorSet, views: &[(vk::ImageView, vk::Sampler)]) {
        let infos: Vec<[vk::DescriptorImageInfo; 1]> = views.iter().map(|&(image_view, sampler)| [vk::DescriptorImageInfo { sampler, image_view, image_layout: vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL }]).collect();
        let writes: Vec<vk::WriteDescriptorSet> = infos.iter().enumerate().map(|(b, info)| vk::WriteDescriptorSet::default().dst_set(set).dst_binding(b as u32).descriptor_type(TEX).image_info(info)).collect();
        // SAFETY: the set, the views and the samplers are live; the set is not in a frame in flight (the
        // callers wait for the device first).
        unsafe { shared.device.update_descriptor_sets(&writes, &[]) };
    }

    fn destroy_sized(&self, shared: &Shared, s: &Sized) {
        // SAFETY: the device is idle (callers wait first).
        unsafe {
            let d = &shared.device;
            for fb in [s.signal_fb, s.spot_fb, s.field_fb, s.geo_fb].into_iter().chain(s.glow_fb) {
                d.destroy_framebuffer(fb, None);
            }
            d.unmap_memory(s.readback.memory);
        }
        for image in [&s.signal, &s.spot, &s.field, &s.share, &s.geo, &s.glass].into_iter().chain(&s.glow) {
            shared.destroy_image(image);
        }
        shared.destroy_buffer((s.readback.buffer, s.readback.memory));
    }

    /// The signal, spot, glow, field and table images in every slot, with the sets that read them.
    /// `signal`: the scan's width by its lines; `field`: as wide, by the picture's height; `geo`: an
    /// eighth of the window.
    fn ensure_sized(&mut self, shared: &Shared, signal: vk::Extent2D, field: vk::Extent2D, geo: vk::Extent2D) -> Result<(), GpuError> {
        let current = self.slots.first().and_then(|s| s.sized.as_ref()).map(|s| (s.signal.extent, s.field.extent, s.geo.extent));
        if current == Some((signal, field, geo)) {
            return Ok(());
        }
        // Wait before replacing images the GPU may still read.
        shared.wait_idle()?;
        let glow_extent = vk::Extent2D { width: signal.width.div_ceil(monitor_rt::GLOW_BLOCK.0), height: signal.height.div_ceil(monitor_rt::GLOW_BLOCK.1) };
        let usage = vk::ImageUsageFlags::COLOR_ATTACHMENT | vk::ImageUsageFlags::SAMPLED;
        for i in 0..self.slots.len() {
            if let Some(old) = self.slots[i].sized.take() {
                self.destroy_sized(shared, &old);
            }
            let signal_image = shared.create_image(SCAN_FORMAT, signal, usage)?;
            let signal_fb = shared.create_framebuffer(self.scan_pass, &[signal_image.view], signal)?;
            let spot = shared.create_image(SCAN_FORMAT, signal, usage)?;
            let spot_fb = shared.create_framebuffer(self.scan_pass, &[spot.view], signal)?;
            let mut glow = Vec::new();
            for k in 0..6 {
                // The glow's source is also copied out (breathing).
                let usage = if k == G_DOWN { usage | vk::ImageUsageFlags::TRANSFER_SRC } else { usage };
                glow.push(shared.create_image(HALF_FORMAT, glow_extent, usage)?);
            }
            let glow: [Image; 6] = glow.try_into().ok().expect("six glow images");
            let glow_fb = [
                shared.create_framebuffer(self.half_pass, &[glow[G_DOWN].view], glow_extent)?,
                shared.create_framebuffer(self.two_pass, &[glow[G_NEAR_H].view, glow[G_WIDE_H].view], glow_extent)?,
                shared.create_framebuffer(self.three_pass, &[glow[G_NEAR].view, glow[G_WIDE].view, glow[G_SUM].view], glow_extent)?,
            ];
            let field_image = shared.create_image(SCAN_FORMAT, field, usage)?;
            let share = shared.create_image(SHARE_FORMAT, field, usage)?;
            let field_fb = shared.create_framebuffer(self.field_pass, &[field_image.view, share.view], field)?;
            let geo_image = shared.create_image(HALF_FORMAT, geo, usage)?;
            let glass = shared.create_image(HALF_FORMAT, geo, usage)?;
            let geo_fb = shared.create_framebuffer(self.two_pass, &[geo_image.view, glass.view], geo)?;
            let bytes = (glow_extent.width * glow_extent.height * 8) as usize;
            // Read by the CPU every frame: cached memory where the device has it.
            let host = vk::MemoryPropertyFlags::HOST_VISIBLE | vk::MemoryPropertyFlags::HOST_COHERENT;
            let (buffer, memory) = shared.create_buffer(bytes, vk::BufferUsageFlags::TRANSFER_DST, host | vk::MemoryPropertyFlags::HOST_CACHED).or_else(|_| shared.create_buffer(bytes, vk::BufferUsageFlags::TRANSFER_DST, host))?;
            // SAFETY: host-visible memory mapped for the buffer's lifetime (unmapped in `destroy_sized`).
            let ptr = unsafe { shared.device.map_memory(memory, 0, vk::WHOLE_SIZE, vk::MemoryMapFlags::empty()) }.at("map_memory(crt readback)")? as *mut u8;
            let readback = HostBuffer { buffer, memory, ptr, size: bytes };
            self.slots[i].sized = Some(Sized { signal: signal_image, signal_fb, spot, spot_fb, glow, glow_fb, field: field_image, share, field_fb, geo: geo_image, glass, geo_fb, readback, read_valid: false });
        }
        for s in &self.slots {
            let (z, l) = (s.sized.as_ref().unwrap(), self.linear);
            let g = &z.glow;
            self.write_textures(shared, s.sets.spot, &[(z.signal.view, l)]);
            self.write_textures(shared, s.sets.down, &[(z.spot.view, l)]);
            self.write_textures(shared, s.sets.glow_h, &[(g[G_DOWN].view, l)]);
            self.write_textures(shared, s.sets.glow_v, &[(g[G_NEAR_H].view, l), (g[G_WIDE_H].view, l)]);
            self.write_textures(shared, s.sets.beam, &[(z.spot.view, l), (g[G_SUM].view, l)]);
        }
        self.write_face_sets(shared);
        Ok(())
    }

    /// The face pass's bindings in every slot (once the fields and the mask exist).
    fn write_face_sets(&self, shared: &Shared) {
        let Some((mask, _)) = &self.mask else { return };
        for s in &self.slots {
            let Some(z) = s.sized.as_ref() else { continue };
            let (g, l) = (&z.glow, self.linear);
            self.write_textures(shared, s.sets.face, &[(z.field.view, l), (z.geo.view, l), (g[G_NEAR].view, l), (g[G_WIDE].view, l), (mask.view, self.mask_sampler), (z.glass.view, l), (z.share.view, l)]);
        }
    }

    /// The shadow mask's texture, averaged over a window pixel of `pixel_size` triad pitches (made again
    /// when the pitch changes).
    fn ensure_mask(&mut self, shared: &Shared, pixel_size: f32) -> Result<(), GpuError> {
        if self.mask.as_ref().is_some_and(|(_, key)| (key - pixel_size).abs() < 1e-4) {
            return Ok(());
        }
        shared.wait_idle()?;
        let texels = monitor_rt::mask_texels(pixel_size);
        let (w, h) = monitor_rt::MASK_SIZE;
        let image = shared.create_image(MASK_FORMAT, vk::Extent2D { width: w, height: h }, vk::ImageUsageFlags::SAMPLED | vk::ImageUsageFlags::TRANSFER_DST)?;
        let staging = shared.create_buffer(texels.len(), vk::BufferUsageFlags::TRANSFER_SRC, vk::MemoryPropertyFlags::HOST_VISIBLE | vk::MemoryPropertyFlags::HOST_COHERENT)?;
        // SAFETY: host-visible memory of at least `texels.len()` bytes, mapped only for this copy.
        unsafe {
            let ptr = shared.device.map_memory(staging.1, 0, vk::WHOLE_SIZE, vk::MemoryMapFlags::empty()).at("map_memory(mask)")? as *mut u8;
            std::ptr::copy_nonoverlapping(texels.as_ptr(), ptr, texels.len());
            shared.device.unmap_memory(staging.1);
        }
        let target = image.image;
        let result = shared.one_shot(|device, cb| {
            let barrier = |old: vk::ImageLayout, new: vk::ImageLayout, src: vk::AccessFlags, dst: vk::AccessFlags| {
                [vk::ImageMemoryBarrier::default()
                    .src_access_mask(src)
                    .dst_access_mask(dst)
                    .old_layout(old)
                    .new_layout(new)
                    .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                    .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                    .image(target)
                    .subresource_range(COLOR_RANGE)]
            };
            let (dst, read) = (vk::ImageLayout::TRANSFER_DST_OPTIMAL, vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL);
            let region = vk::BufferImageCopy::default().image_subresource(COLOR_LAYERS).image_extent(vk::Extent3D { width: w, height: h, depth: 1 });
            // SAFETY: recorded into a live one-shot command buffer; the image and buffer are not in use.
            unsafe {
                device.cmd_pipeline_barrier(cb, vk::PipelineStageFlags::TOP_OF_PIPE, vk::PipelineStageFlags::TRANSFER, vk::DependencyFlags::empty(), &[], &[], &barrier(vk::ImageLayout::UNDEFINED, dst, vk::AccessFlags::empty(), vk::AccessFlags::TRANSFER_WRITE));
                device.cmd_copy_buffer_to_image(cb, staging.0, target, dst, &[region]);
                device.cmd_pipeline_barrier(cb, vk::PipelineStageFlags::TRANSFER, vk::PipelineStageFlags::FRAGMENT_SHADER, vk::DependencyFlags::empty(), &[], &[], &barrier(dst, read, vk::AccessFlags::TRANSFER_WRITE, vk::AccessFlags::SHADER_READ));
            }
        });
        shared.destroy_buffer(staging);
        result?;
        if let Some((old, _)) = self.mask.replace((image, pixel_size)) {
            shared.destroy_image(&old);
        }
        self.write_face_sets(shared);
        Ok(())
    }

    /// Whether the signal and the spot are drawn as one pass this frame (`Lean::merged`, and what it
    /// needs: a filtered card, and an amplifier of two scan pixels).
    fn merged(&self) -> bool {
        self.lean.merged && self.nearest.is_none() && monitor_rt::trace_shift(&self.settings).is_some()
    }

    /// One full-screen pass.
    #[allow(clippy::too_many_arguments)]
    fn draw(&self, shared: &Shared, cb: vk::CommandBuffer, pass: &Pass, render_pass: vk::RenderPass, fb: vk::Framebuffer, extent: vk::Extent2D, sets: &[vk::DescriptorSet], push: Option<&[u8]>) {
        let d = &shared.device;
        let area = vk::Rect2D { offset: vk::Offset2D { x: 0, y: 0 }, extent };
        // SAFETY: recorded into the slot's command buffer outside any render pass; every handle is live.
        unsafe {
            d.cmd_begin_render_pass(cb, &vk::RenderPassBeginInfo::default().render_pass(render_pass).framebuffer(fb).render_area(area), vk::SubpassContents::INLINE);
            d.cmd_bind_pipeline(cb, vk::PipelineBindPoint::GRAPHICS, pass.pipeline);
            d.cmd_set_viewport(cb, 0, &[vk::Viewport { x: 0.0, y: 0.0, width: extent.width as f32, height: extent.height as f32, min_depth: 0.0, max_depth: 1.0 }]);
            d.cmd_set_scissor(cb, 0, &[area]);
            d.cmd_bind_descriptor_sets(cb, vk::PipelineBindPoint::GRAPHICS, pass.layout, 0, sets, &[]);
            if let Some(bytes) = push {
                d.cmd_push_constants(cb, pass.layout, vk::ShaderStageFlags::FRAGMENT, 0, bytes);
            }
            d.cmd_draw(cb, 3, 1, 0, 0);
            d.cmd_end_render_pass(cb);
        }
    }
}

impl Crt {
    /// This frame's constants and the images it needs, for slot `slot` (whose last frame has finished):
    /// `window` is the target's size and `picture` the rectangle (origin, size) the tube's face fills.
    pub fn prepare(&mut self, shared: &Shared, slot: usize, window: vk::Extent2D, picture: ([f32; 2], [f32; 2])) -> Result<(), GpuError> {
        let (origin, size) = picture;
        // The average beam current, from the glow source this slot's last submission copied out.
        let read_avg = self.slots[slot].sized.as_mut().filter(|z| z.read_valid).map(|z| {
            z.read_valid = false;
            // Copied out in one go first: the mapping may be write-combined memory, which is very slow
            // to read a byte at a time (20 ms a frame on a desktop card).
            let mut texels = vec![0u8; z.readback.size];
            // SAFETY: host-coherent memory the GPU wrote before the slot's fence signalled (waited for
            // by the window before this), `size` bytes long.
            unsafe { std::ptr::copy_nonoverlapping(z.readback.ptr, texels.as_mut_ptr(), z.readback.size) };
            monitor_rt::beam_average(&texels)
        });
        let scan = monitor_rt::scan_size(&self.settings, self.frame);
        let signal = vk::Extent2D { width: scan[0] * monitor_rt::SIGNAL_PER_SCAN, height: scan[1] };
        let field_rows = (size[1] as u32).max(1);
        self.ensure_mask(shared, 1.0 / monitor_rt::mask_pitch_px(&self.settings, size[1]))?;
        let geo = vk::Extent2D { width: window.width.div_ceil(monitor_rt::GEO_BLOCK), height: window.height.div_ceil(monitor_rt::GEO_BLOCK) };
        self.ensure_sized(shared, signal, vk::Extent2D { width: signal.width, height: field_rows }, geo)?;
        let now = Instant::now();
        let dt = self.last.map_or(1.0 / 60.0, |t| now.duration_since(t).as_secs_f32().clamp(1e-3, 0.1));
        self.last = Some(now);
        if let Some(avg) = read_avg {
            self.beam_avg += (avg - self.beam_avg) * (1.0 - (-dt / monitor_rt::BEAM_AVG_TIME_S).exp());
        }
        self.seed = self.seed.wrapping_add(1);
        let frame = MonFrame {
            picture_origin: origin,
            picture_size: size,
            scan,
            card: self.frame,
            field: [signal.width, field_rows],
            window: [window.width, window.height],
            time_s: self.started.elapsed().as_secs_f32() % 3600.0,
            seed: self.seed,
            beam_avg: self.beam_avg,
        };
        // The cheaper passes leave these out: the constants agree with them.
        let mut settings = self.settings.clone();
        let merged = self.merged();
        if self.lean.converged || self.lean.two_lines || merged {
            settings.convergence = 0.0;
        }
        if self.lean.clean || merged {
            (settings.noise, settings.hum) = (0.0, 0.0);
        }
        let mut globals = monitor_rt::mon_globals(&settings, &frame, model::Output::Sdr);
        if let Some(shift) = monitor_rt::trace_shift(&self.settings).filter(|_| merged) {
            // `mon_trace.frag` reads the amplifier as one fetch this far along (in place of its taps).
            globals.taps = [[shift, 0.0, 0.0, 0.0], [0.0; 4]];
        }
        let key = [self.settings.curvature.to_bits(), self.settings.bezel.to_bits(), origin[0].to_bits(), origin[1].to_bits(), size[0].to_bits(), size[1].to_bits(), window.width, window.height, scan[0], scan[1]];
        if self.regions_key != Some(key) {
            self.regions = monitor_rt::face_regions(&self.settings, &frame);
            self.regions_key = Some(key);
        }
        // SAFETY: the UBO is host-coherent, mapped for its lifetime and not read by the GPU (this slot's
        // last frame has finished).
        unsafe { std::ptr::copy_nonoverlapping(globals.as_bytes().as_ptr(), self.slots[slot].ubo.ptr, self.slots[slot].ubo.size) };
        Ok(())
    }

    /// Records the frame's passes into `cb` (outside any render pass; the card's frame is readable): the
    /// last is `pass` into `framebuffer`, the window's, which this begins and ends.
    #[allow(clippy::too_many_arguments)]
    pub fn record(&mut self, shared: &Shared, cb: vk::CommandBuffer, slot: usize, pass: vk::RenderPass, framebuffer: vk::Framebuffer, window: vk::Extent2D, stamps: &mut Stamps) {
        let d = &shared.device;
        let s = &self.slots[slot];
        let z = s.sized.as_ref().expect("prepare made the sized images");
        let (ms, g) = (s.sets, s.sets.globals);
        // This slot's last copy of the glow source (below) read the image the glow pass writes first: an
        // execution dependency orders the two.
        // SAFETY: recorded outside any render pass.
        unsafe { d.cmd_pipeline_barrier(cb, vk::PipelineStageFlags::TRANSFER, vk::PipelineStageFlags::COLOR_ATTACHMENT_OUTPUT, vk::DependencyFlags::empty(), &[], &[], &[]) };
        self.draw(shared, cb, &self.geo, self.two_pass, z.geo_fb, z.geo.extent, &[ms.geo], None);
        stamps.mark(shared, cb, "geo");
        if self.merged() {
            // The card straight into the spot's image (the signal's set is the card's).
            self.draw(shared, cb, &self.trace, self.scan_pass, z.spot_fb, z.spot.extent, &[g, ms.signal], None);
            stamps.mark(shared, cb, "trace");
        } else {
            self.draw(shared, cb, &self.signal, self.scan_pass, z.signal_fb, z.signal.extent, &[g, ms.signal], None);
            stamps.mark(shared, cb, "signal");
            self.draw(shared, cb, &self.spot, self.scan_pass, z.spot_fb, z.spot.extent, &[g, ms.spot], None);
            stamps.mark(shared, cb, "spot");
        }
        let glow_extent = z.glow[G_DOWN].extent;
        let (near, wide) = monitor_rt::glow_sigmas(&self.settings, glow_extent.height);
        let sigmas: Vec<u8> = [near, wide].iter().flat_map(|v| v.to_ne_bytes()).collect();
        self.draw(shared, cb, &self.down, self.half_pass, z.glow_fb[0], glow_extent, &[ms.down], None);
        self.draw(shared, cb, &self.glow_h, self.two_pass, z.glow_fb[1], glow_extent, &[ms.glow_h], Some(&sigmas));
        self.draw(shared, cb, &self.glow_v, self.three_pass, z.glow_fb[2], glow_extent, &[ms.glow_v], Some(&sigmas));
        stamps.mark(shared, cb, "glow");
        self.draw(shared, cb, &self.beam, self.field_pass, z.field_fb, z.field.extent, &[g, ms.beam], None);
        stamps.mark(shared, cb, "beam");

        // The face, in the window's pass: the rectangles inside the glass with the shader that has no edge
        // or bezel, those across its edge with the full one, those outside it with the bezel alone.
        let (w, h) = (window.width, window.height);
        let rect = |[x0, y0, x1, y1]: [u32; 4]| {
            let (x0, y0, x1, y1) = (x0.min(w), y0.min(h), x1.min(w), y1.min(h));
            vk::Rect2D { offset: vk::Offset2D { x: x0 as i32, y: y0 as i32 }, extent: vk::Extent2D { width: x1.saturating_sub(x0), height: y1.saturating_sub(y0) } }
        };
        let whole = FaceRegions { edge: vec![[0, 0, w, h]], ..Default::default() };
        let r = if self.regions.inner.is_empty() && self.regions.edge.is_empty() && self.regions.bezel.is_empty() { &whole } else { &self.regions };
        let clear = [vk::ClearValue { color: vk::ClearColorValue { float32: [0.0, 0.0, 0.0, 1.0] } }];
        let begin = vk::RenderPassBeginInfo::default().render_pass(pass).framebuffer(framebuffer).render_area(vk::Rect2D { offset: vk::Offset2D { x: 0, y: 0 }, extent: window }).clear_values(&clear);
        // SAFETY: recorded into the slot's command buffer; every handle is live and the three pipelines
        // share the layout the sets were made for.
        unsafe {
            d.cmd_begin_render_pass(cb, &begin, vk::SubpassContents::INLINE);
            d.cmd_set_viewport(cb, 0, &[vk::Viewport { x: 0.0, y: 0.0, width: w as f32, height: h as f32, min_depth: 0.0, max_depth: 1.0 }]);
            d.cmd_bind_descriptor_sets(cb, vk::PipelineBindPoint::GRAPHICS, self.face.layout, 0, &[g, ms.face], &[]);
            for (pipeline, list) in [(self.face_inner, &r.inner), (self.face.pipeline, &r.edge), (self.face_bezel, &r.bezel)] {
                let rects: Vec<vk::Rect2D> = list.iter().map(|&r| rect(r)).filter(|r| r.extent.width > 0 && r.extent.height > 0).collect();
                if rects.is_empty() {
                    continue;
                }
                d.cmd_bind_pipeline(cb, vk::PipelineBindPoint::GRAPHICS, pipeline);
                for r in rects {
                    d.cmd_set_scissor(cb, 0, &[r]);
                    d.cmd_draw(cb, 3, 1, 0, 0);
                }
            }
            d.cmd_end_render_pass(cb);
        }

        // The glow's source for the average beam current, read when this slot comes round again.
        let image = z.glow[G_DOWN].image;
        let to_transfer = vk::ImageMemoryBarrier::default()
            .src_access_mask(vk::AccessFlags::SHADER_READ)
            .dst_access_mask(vk::AccessFlags::TRANSFER_READ)
            .old_layout(vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL)
            .new_layout(vk::ImageLayout::TRANSFER_SRC_OPTIMAL)
            .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
            .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
            .image(image)
            .subresource_range(COLOR_RANGE);
        let region = vk::BufferImageCopy::default().image_subresource(COLOR_LAYERS).image_extent(vk::Extent3D { width: glow_extent.width, height: glow_extent.height, depth: 1 });
        let host = vk::BufferMemoryBarrier::default()
            .src_access_mask(vk::AccessFlags::TRANSFER_WRITE)
            .dst_access_mask(vk::AccessFlags::HOST_READ)
            .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
            .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
            .buffer(z.readback.buffer)
            .size(vk::WHOLE_SIZE);
        // SAFETY: recorded outside any render pass; the image was last read by the glow passes and the
        // buffer holds its texels.
        unsafe {
            d.cmd_pipeline_barrier(cb, vk::PipelineStageFlags::FRAGMENT_SHADER, vk::PipelineStageFlags::TRANSFER, vk::DependencyFlags::empty(), &[], &[], &[to_transfer]);
            d.cmd_copy_image_to_buffer(cb, image, vk::ImageLayout::TRANSFER_SRC_OPTIMAL, z.readback.buffer, &[region]);
            d.cmd_pipeline_barrier(cb, vk::PipelineStageFlags::TRANSFER, vk::PipelineStageFlags::HOST, vk::DependencyFlags::empty(), &[], &[host], &[]);
        }
        // (The face's time takes the copy's with it.)
        stamps.mark(shared, cb, "face");
        if let Some(z) = self.slots[slot].sized.as_mut() {
            z.read_valid = true;
        }
    }

    /// The device is idle.
    pub fn destroy(&mut self, shared: &Shared) {
        let slots = std::mem::take(&mut self.slots);
        for s in &slots {
            if let Some(z) = &s.sized {
                self.destroy_sized(shared, z);
            }
            // SAFETY: the device is idle (the caller's contract); mapped in `new`.
            unsafe { shared.device.unmap_memory(s.ubo.memory) };
            shared.destroy_buffer((s.ubo.buffer, s.ubo.memory));
        }
        if let Some((mask, _)) = self.mask.take() {
            shared.destroy_image(&mask);
        }
        // SAFETY: as above; everything here was made in `new`.
        unsafe {
            let d = &shared.device;
            d.destroy_descriptor_pool(self.pool, None);
            d.destroy_sampler(self.linear, None);
            d.destroy_sampler(self.mask_sampler, None);
            if let Some(s) = self.nearest.take() {
                d.destroy_sampler(s, None);
            }
            for p in [self.geo, self.signal, self.spot, self.trace, self.down, self.glow_h, self.glow_v, self.beam, self.face] {
                d.destroy_pipeline(p.pipeline, None);
                d.destroy_pipeline_layout(p.layout, None);
                d.destroy_descriptor_set_layout(p.set_layout, None);
            }
            d.destroy_pipeline(self.face_inner, None);
            d.destroy_pipeline(self.face_bezel, None);
            d.destroy_descriptor_set_layout(self.globals_layout, None);
            for pass in [self.half_pass, self.scan_pass, self.two_pass, self.three_pass, self.field_pass] {
                d.destroy_render_pass(pass, None);
            }
        }
    }
}
