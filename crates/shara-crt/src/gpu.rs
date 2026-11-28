//! The Vulkan plumbing: instance, device, swapchain or offscreen target, the card (its frame, its bitmap
//! store and its palette as textures, and the pass that draws a frame's commands as quads, `card.rs`), the
//! pass graph that shows the frame (Off: straight to the window; Crt: decode, glow, beam and composite,
//! docs/crt.md) and the frame loop. Everything here is `unsafe` ash calls behind a safe `Gpu`; resources
//! are destroyed in `Drop` after `device_wait_idle`.
use std::ffi::{CStr, CString, c_void};
use std::fmt;
use std::time::Instant;

use ash::vk;
use shara_gsp::{Frame, Mode, PALETTE_COLUMNS};

use crate::card::{self, LAYER_BYTES, PALETTE_BYTES, STORE_ROWS, STORE_WIDTH};
use crate::model::{self, Globals, Monitor, Timing};
use crate::monitor::{self, Lean, MonitorRt};
use crate::{CrtConfig, HdrMode, Tier};

/// Creates the window surface for a Vulkan instance (SDL's `vulkan_create_surface`).
pub type SurfaceMaker<'a> = &'a dyn Fn(vk::Instance) -> Result<vk::SurfaceKHR, String>;

/// A slot's first frame buffer; it grows when a frame needs more.
const FRAME_BUFFER_BYTES: usize = 1 << 20;
const FRAMES_IN_FLIGHT: usize = 2;
/// Every image between the card's frame and the window: ten bits a gun in a 32-bit pixel (the video
/// signal as the cube root of the light, the beam's field as the display's code or the light's square
/// root, the glow and the two tables as they are). Nothing in the presenter is wider than 32 bits a pixel.
const INTERMEDIATE_FORMAT: vk::Format = vk::Format::A2B10G10R10_UNORM_PACK32;
/// The card's frame and palette: eight bits per channel, the palette's bytes unchanged.
const CARD_FORMAT: vk::Format = vk::Format::R8G8B8A8_UNORM;
const STORE_FORMAT: vk::Format = vk::Format::R8_UINT;
/// Timestamps per slot: before the card's pass, after it, and after each pass of the tier.
pub(crate) const MAX_TIER_PASSES: usize = 6;
/// What the Crt tier's passes are called in `PresentReport::pass_names`.
const CRT_PASS_NAMES: [&str; MAX_TIER_PASSES] = ["decode", "downsample", "blur-h", "blur-v", "beam", "composite"];
const STAMPS: u32 = 2 + MAX_TIER_PASSES as u32;
const CARD_VERT_SPV: &[u8] = include_bytes!("../shaders/card.vert.spv");
const CARD_FRAG_SPV: &[u8] = include_bytes!("../shaders/card.frag.spv");
const VERT_SPV: &[u8] = include_bytes!("../shaders/fullscreen.vert.spv");
const OFF_FRAG_SPV: &[u8] = include_bytes!("../shaders/off.frag.spv");
const DECODE_FRAG_SPV: &[u8] = include_bytes!("../shaders/decode.frag.spv");
const DECODE_WIDE_FRAG_SPV: &[u8] = include_bytes!("../shaders/decode_wide.frag.spv");
const BEAM_FRAG_SPV: &[u8] = include_bytes!("../shaders/beam.frag.spv");
const BEAM_HDR_FRAG_SPV: &[u8] = include_bytes!("../shaders/beam_hdr.frag.spv");
const BEAM_LIGHT_FRAG_SPV: &[u8] = include_bytes!("../shaders/beam_light.frag.spv");
const BEAM_LUT_FRAG_SPV: &[u8] = include_bytes!("../shaders/beam_lut.frag.spv");
/// Columns of the beam's weight table: four blocks of `LUT_COLUMNS` (`shaders/globals.glsl`).
pub(crate) const LUT_WIDTH: u32 = 4 * 32;
const TONE_LUT_FRAG_SPV: &[u8] = include_bytes!("../shaders/tone_lut.frag.spv");
/// Texels of the sRGB output's code table: `TONE_SIZE` (`shaders/globals.glsl`).
pub(crate) const TONE_WIDTH: u32 = 4096;
const MASK_LUT_FRAG_SPV: &[u8] = include_bytes!("../shaders/mask_lut.frag.spv");
/// Texels of the shadow mask's table: `MASK_SIZE` (`shaders/globals.glsl`).
pub(crate) const MASK_SIZE: (u32, u32) = (64, 32);
const DOWNSAMPLE_FRAG_SPV: &[u8] = include_bytes!("../shaders/downsample.frag.spv");
const BLUR_FRAG_SPV: &[u8] = include_bytes!("../shaders/blur.frag.spv");
const COMPOSITE_FRAG_SPV: &[u8] = include_bytes!("../shaders/composite.frag.spv");
const SHOW_FRAG_SPV: &[u8] = include_bytes!("../shaders/show.frag.spv");
const OFF_HDR_FRAG_SPV: &[u8] = include_bytes!("../shaders/off_hdr.frag.spv");
const COMPOSITE_HDR_FRAG_SPV: &[u8] = include_bytes!("../shaders/composite_hdr.frag.spv");
/// The HDR10 target: ten bits a channel on the PQ curve, 32 bits a pixel.
const HDR_FORMAT: vk::Format = vk::Format::A2B10G10R10_UNORM_PACK32;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PresentMode {
    /// Vertical sync, never tears (every Vulkan device offers it).
    Fifo,
    /// Lowest latency when offered, else FIFO.
    Mailbox,
}

#[derive(Debug)]
pub enum CrtError {
    NoVulkan(String),
    NoSuitableDevice,
    Vk { result: vk::Result, at: &'static str },
    Unsupported(&'static str),
    Surface(String),
    Headless(&'static str),
    /// The card's frames arrived out of order (a frame was skipped: its commands would be missing).
    Card(&'static str),
}

impl fmt::Display for CrtError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CrtError::NoVulkan(e) => write!(f, "Vulkan is not available: {e}"),
            CrtError::NoSuitableDevice => write!(f, "no Vulkan device with a graphics queue that can present"),
            CrtError::Vk { result, at } => write!(f, "{at}: {result:?}"),
            CrtError::Unsupported(what) => write!(f, "unsupported: {what}"),
            CrtError::Surface(e) => write!(f, "surface: {e}"),
            CrtError::Headless(what) => write!(f, "{what}"),
            CrtError::Card(what) => write!(f, "card: {what}"),
        }
    }
}

impl std::error::Error for CrtError {}

pub(crate) trait VkResultExt<T> {
    fn at(self, at: &'static str) -> Result<T, CrtError>;
}

impl<T> VkResultExt<T> for Result<T, vk::Result> {
    fn at(self, at: &'static str) -> Result<T, CrtError> {
        self.map_err(|result| CrtError::Vk { result, at })
    }
}

/// What `present` did.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PresentReport {
    /// Nothing was presented and the frame was not applied: the window has no area (minimized). Present
    /// the same frame again when it is back.
    pub hidden: bool,
    /// The swapchain was recreated (resize or out-of-date surface).
    pub recreated: bool,
    /// Bytes written for the frame: its commands and bins, and its bitmap uploads (0 on a repeat).
    pub uploaded: u32,
    /// Image and overlay commands the card drew (0 on a repeat).
    pub commands: u32,
    /// GPU time of the card (uploads and the pass that draws the commands) for the frame this slot
    /// carried two presents ago, when the device has timestamps and that present drew a new frame.
    pub card_ns: Option<u64>,
    /// GPU time of each pass of the tier in that submission, in order (Off: the scan-out; Crt: decode,
    /// downsample, blur, blur, beam, composite; Monitor: the tables, signal, spot, glow, beam, face): the
    /// first `passes` are valid (0 without timestamps).
    pub pass_ns: [u64; MAX_TIER_PASSES],
    pub passes: u8,
    /// What each of those passes is called.
    pub pass_names: [&'static str; MAX_TIER_PASSES],
}

/// The Monitor tier on this device: the monitor, the view of the device it was made with, and the
/// output it draws into (its last pipelines were made for that render pass and format).
struct MonitorHost {
    shared: monitor::Shared,
    crt: monitor::Crt,
    output: (vk::RenderPass, vk::Format),
}

struct Image {
    image: vk::Image,
    memory: vk::DeviceMemory,
    view: vk::ImageView,
    extent: vk::Extent2D,
}

/// A pipeline with its layouts.
#[derive(Clone, Copy)]
struct Pass {
    set_layout: vk::DescriptorSetLayout,
    layout: vk::PipelineLayout,
    pipeline: vk::Pipeline,
}

/// The layouts of a pass whose pipelines belong to an `Output`.
struct PassLayout {
    set_layout: vk::DescriptorSetLayout,
    layout: vk::PipelineLayout,
}

/// What the tier's last pass writes to: the format and colour space of the window's swapchain (or of the
/// headless image), the render pass of that format, and the two pipelines that end a tier in it (the Off
/// tier's scan-out and the CRT's composite; their layouts are `Pipelines::off` and `composite`).
/// `hdr`: HDR10, so the HDR variants of the two shaders.
struct Output {
    format: vk::Format,
    color_space: vk::ColorSpaceKHR,
    hdr: bool,
    render_pass: vk::RenderPass,
    off: Pass,
    composite: Pass,
    /// The composite pass where the tube is flat and has no mask: the field stretched over the picture
    /// (`show.frag`; the composite's bindings).
    show: Pass,
}

/// The card's pass: its render pass (the frame, cleared), the bindings (the store, the palette) and the
/// pipelines its commands are drawn with (indexed by `card::Pipe`).
struct CardPass {
    render_pass: vk::RenderPass,
    set_layout: vk::DescriptorSetLayout,
    layout: vk::PipelineLayout,
    pipes: [vk::Pipeline; card::PIPES],
}

struct Pipelines {
    globals_layout: vk::DescriptorSetLayout,
    off: PassLayout,
    decode: Pass,
    /// The video path with the wide kernel, for a defocused spot (`model::wide_video_path`).
    decode_wide: Pass,
    beam_lut: Pass,
    tone_lut: Pass,
    mask_lut: Pass,
    beam: Pass,
    /// The beam pass writing HDR10's code (same bindings as `beam`).
    beam_hdr: Pass,
    /// The beam pass writing the guns' light, for the composite pass of a tube with its mask or its
    /// curvature on (same bindings as `beam`).
    beam_light: Pass,
    downsample: Pass,
    blur: Pass,
    composite: PassLayout,
}

/// What the beam's weight table was drawn for: the field's height, the lines, the picture's height in mm
/// and the spot's sigma, bloom and focus loss.
type LutKey = [f32; 6];

/// What the mask's table was drawn for: a window pixel in mm, the mask's pitches and dot, the table's
/// scale.
type MaskKey = [f32; 6];

/// Resources whose size follows the picture rectangle or the mode: the video signal (a column per column
/// of the field, a row per scanline), the beam's weight table (a row per row of the field), the beam's
/// field (as wide as the scan-out, as tall as the picture) and the glow's two images (a texel for four
/// scan pixels by four scanlines).
struct Sized {
    lut: Image,
    lut_fb: vk::Framebuffer,
    /// What the table holds (`None`: not drawn yet).
    lut_key: Option<LutKey>,
    video: Image,
    video_fb: vk::Framebuffer,
    field: Image,
    field_fb: vk::Framebuffer,
    glow_a: Image,
    glow_a_fb: vk::Framebuffer,
    glow_b: Image,
    glow_b_fb: vk::Framebuffer,
}

#[derive(Clone, Copy)]
struct Sets {
    off: vk::DescriptorSet,
    globals: vk::DescriptorSet,
    decode: vk::DescriptorSet,
    beam: vk::DescriptorSet,
    downsample: vk::DescriptorSet,
    blur_h: vk::DescriptorSet,
    blur_v: vk::DescriptorSet,
    composite: vk::DescriptorSet,
    card: vk::DescriptorSet,
}

struct Slot {
    command_buffer: vk::CommandBuffer,
    /// The frame buffer: the encoded frame (the commands' instance words, the palette, the uploads).
    staging: vk::Buffer,
    staging_memory: vk::DeviceMemory,
    staging_ptr: *mut u8,
    staging_size: usize,
    ubo: vk::Buffer,
    ubo_memory: vk::DeviceMemory,
    ubo_ptr: *mut u8,
    sized: Option<Sized>,
    sets: Sets,
    image_available: vk::Semaphore,
    in_flight: vk::Fence,
    /// Tier passes the last submission timed (0: it wrote no timestamps), and whether it drew a card
    /// frame.
    timed_passes: u8,
    timed_card: bool,
    timed_names: [&'static str; MAX_TIER_PASSES],
}

/// The bitmap store: an array texture of one-byte texels (`card::STORE_WIDTH` x `STORE_ROWS` a layer).
#[derive(Clone, Copy)]
struct Store {
    image: vk::Image,
    memory: vk::DeviceMemory,
    view: vk::ImageView,
    layers: u32,
}

/// The card on the GPU: the frame its pass draws (the scan-out's size, read by the tier's first pass),
/// the bitmap store and the palette, one instance shared by every slot (the queue orders one frame's
/// writes after the previous frame's reads).
struct Card {
    frame: Image,
    frame_fb: vk::Framebuffer,
    store: Store,
    palette: Image,
    /// The palette the texture holds (`None` before the first frame).
    palette_bytes: Option<[u8; PALETTE_BYTES]>,
}

/// The timestamp queries: `STAMPS` per slot.
struct Timestamps {
    pool: vk::QueryPool,
    period_ns: f32,
    mask: u64,
}

struct Target {
    extent: vk::Extent2D,
    format: vk::Format,
    swapchain: vk::SwapchainKHR,
    images: Vec<vk::Image>,
    views: Vec<vk::ImageView>,
    framebuffers: Vec<vk::Framebuffer>,
    /// One per target image: signalled by the submit that renders to it, waited on by its present.
    render_finished: Vec<vk::Semaphore>,
    /// Headless only: the offscreen colour image and its memory.
    offscreen: Option<Image>,
}

struct Validation {
    loader: ash::ext::debug_utils::Instance,
    messenger: vk::DebugUtilsMessengerEXT,
    count: Box<std::sync::atomic::AtomicU32>,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct OffPush {
    picture_origin: [f32; 2],
    picture_size: [f32; 2],
    scan: [f32; 2],
    /// off_hdr.frag only: paper white in units of 10000 nits.
    white: f32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct CardPush {
    /// 2 / the frame's size in scan pixels.
    scale: [f32; 2],
    /// log2 of the scan pixels per image pixel.
    shift: u32,
}

/// The device and everything on it.
pub struct Gpu {
    _entry: ash::Entry,
    instance: ash::Instance,
    validation: Option<Validation>,
    surface_loader: Option<ash::khr::surface::Instance>,
    surface: vk::SurfaceKHR,
    physical: vk::PhysicalDevice,
    device_name: String,
    memory_properties: vk::PhysicalDeviceMemoryProperties,
    device: ash::Device,
    queue: vk::Queue,
    swapchain_loader: Option<ash::khr::swapchain::Device>,
    present_mode: vk::PresentModeKHR,
    integer_scale: bool,
    supersample: u32,
    pub tier: Tier,
    /// The tier this present draws: `tier`, or Crt where the Monitor tier cannot be (an HDR10 output, a
    /// device without its image formats).
    live: Tier,
    pub monitor: Monitor,
    /// The Monitor tier's settings (taken at each present) and its cheaper passes (taken when it is made).
    pub monitor_rt: MonitorRt,
    lean: Lean,
    monitor_host: Option<MonitorHost>,
    /// The device cannot draw the Monitor tier (said once).
    monitor_unsupported: bool,
    size: (u32, u32),
    target: Option<Target>,
    output: Output,
    /// Windowed only: an eight-bit sRGB output that ends readable, for `capture`.
    capture: Option<Output>,
    /// HDR10 may be chosen when the surface offers it (the configuration allows it and the instance has
    /// VK_EXT_swapchain_colorspace).
    allow_hdr: bool,
    hdr_white_nits: f32,
    hdr_peak_nits: f32,
    /// The size of a swapchain that was already rebuilt once for being suboptimal.
    rebuilt_suboptimal: Option<vk::Extent2D>,
    hdr_metadata: Option<ash::ext::hdr_metadata::Device>,
    offscreen_pass: vk::RenderPass,
    pipelines: Pipelines,
    /// The sRGB output's code table (`tone_lut.frag`): made with the first sized resources, drawn once
    /// (`tone_drawn`) and the same for every size and slot.
    tone: Option<(Image, vk::Framebuffer)>,
    tone_drawn: bool,
    /// The shadow mask's table (`mask_lut.frag`), made with the first sized resources and the same for
    /// every slot; `mask_key` is what it holds (`None`: not drawn yet).
    mask: Option<(Image, vk::Framebuffer)>,
    mask_key: Option<MaskKey>,
    descriptor_pool: vk::DescriptorPool,
    nearest: vk::Sampler,
    linear: vk::Sampler,
    /// Linear and repeating: the mask's table.
    repeat: vk::Sampler,
    command_pool: vk::CommandPool,
    slots: Vec<Slot>,
    slot_index: usize,
    card: Option<Card>,
    card_pass: CardPass,
    /// The serial of the last frame the card drew, and its mode.
    applied: Option<u64>,
    mode: Option<Mode>,
    /// Tests: the next `write_frame` fails, as an allocation might.
    #[cfg(test)]
    pub(crate) fail_next_write: bool,
    timestamps: Option<Timestamps>,
    mode_dims: (u32, u32, u32, u32),
    readback: Option<(vk::Buffer, vk::DeviceMemory, usize)>,
    last_present: Option<Instant>,
    virtual_dt_s: f32,
}

unsafe extern "system" fn debug_callback(
    severity: vk::DebugUtilsMessageSeverityFlagsEXT,
    _types: vk::DebugUtilsMessageTypeFlagsEXT,
    data: *const vk::DebugUtilsMessengerCallbackDataEXT<'_>,
    user: *mut c_void,
) -> vk::Bool32 {
    if severity.intersects(vk::DebugUtilsMessageSeverityFlagsEXT::WARNING | vk::DebugUtilsMessageSeverityFlagsEXT::ERROR) {
        // SAFETY: `user` is the AtomicU32 the messenger was created with and outlives it; `data` is valid
        // for the duration of the callback, as the extension guarantees.
        unsafe {
            let count = &*(user as *const std::sync::atomic::AtomicU32);
            count.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            if !data.is_null() && !(*data).p_message.is_null() {
                eprintln!("vulkan {severity:?}: {}", CStr::from_ptr((*data).p_message).to_string_lossy());
            }
        }
    }
    vk::FALSE
}

const COLOR_RANGE: vk::ImageSubresourceRange =
    vk::ImageSubresourceRange { aspect_mask: vk::ImageAspectFlags::COLOR, base_mip_level: 0, level_count: 1, base_array_layer: 0, layer_count: 1 };
const COLOR_LAYERS: vk::ImageSubresourceLayers =
    vk::ImageSubresourceLayers { aspect_mask: vk::ImageAspectFlags::COLOR, mip_level: 0, base_array_layer: 0, layer_count: 1 };

impl Gpu {
    pub fn new(config: &CrtConfig, window: Option<(&[String], SurfaceMaker<'_>)>, size: (u32, u32)) -> Result<Gpu, CrtError> {
        // SAFETY: loading the Vulkan library has no preconditions beyond its presence.
        let entry = unsafe { ash::Entry::load() }.map_err(|e| CrtError::NoVulkan(e.to_string()))?;
        let (instance, validation, colorspace) = create_instance(&entry, config.validation, config.sync_validation, window.map(|w| w.0))?;
        let surface_loader = window.map(|_| ash::khr::surface::Instance::new(&entry, &instance));
        let surface = match window {
            Some((_, make_surface)) => make_surface(instance.handle()).map_err(CrtError::Surface)?,
            None => vk::SurfaceKHR::null(),
        };
        let (physical, queue_family, device_name) = pick_device(&instance, surface_loader.as_ref(), surface, config.device_filter.as_deref())?;
        // SAFETY: `physical` came from this instance.
        let memory_properties = unsafe { instance.get_physical_device_memory_properties(physical) };
        let (device, has_hdr_metadata) = create_device(&instance, physical, queue_family, window.is_some())?;
        let hdr_metadata = has_hdr_metadata.then(|| ash::ext::hdr_metadata::Device::new(&instance, &device));
        // SAFETY: the queue family was used to create the device.
        let queue = unsafe { device.get_device_queue(queue_family, 0) };
        let swapchain_loader = window.map(|_| ash::khr::swapchain::Device::new(&instance, &device));
        let present_mode = match config.present_mode {
            PresentMode::Fifo => vk::PresentModeKHR::FIFO,
            PresentMode::Mailbox => vk::PresentModeKHR::MAILBOX,
        };
        let allow_hdr = window.is_some() && colorspace && config.hdr != HdrMode::Off;
        let picked = match &surface_loader {
            Some(loader) => pick_surface_format(loader, physical, surface, allow_hdr)?,
            // Headless: the golden pictures' eight bits, or HDR10 when a test asks for it.
            None if config.hdr == HdrMode::On => (HDR_FORMAT, vk::ColorSpaceKHR::HDR10_ST2084_EXT, true),
            None => (vk::Format::R8G8B8A8_UNORM, vk::ColorSpaceKHR::SRGB_NONLINEAR, false),
        };
        let offscreen_pass = create_offscreen_pass(&device)?;
        let pipelines = create_pipelines(&device, offscreen_pass)?;
        let output = create_output(&device, &pipelines, picked, window.is_some())?;
        let capture = if window.is_some() { Some(create_output(&device, &pipelines, capture_format(picked), false)?) } else { None };
        let card_pass = create_card_pass(&device)?;
        // SAFETY: plain queries of the physical device this instance enumerated.
        let (family, limits) = unsafe { (instance.get_physical_device_queue_family_properties(physical)[queue_family as usize], instance.get_physical_device_properties(physical).limits) };
        let timestamps = if family.timestamp_valid_bits > 0 && limits.timestamp_period > 0.0 {
            let info = vk::QueryPoolCreateInfo::default().query_type(vk::QueryType::TIMESTAMP).query_count(STAMPS * FRAMES_IN_FLIGHT as u32);
            // SAFETY: valid create info; destroyed in `Drop`.
            let pool = unsafe { device.create_query_pool(&info, None) }.at("create_query_pool")?;
            let mask = if family.timestamp_valid_bits >= 64 { u64::MAX } else { (1u64 << family.timestamp_valid_bits) - 1 };
            Some(Timestamps { pool, period_ns: limits.timestamp_period, mask })
        } else {
            None
        };
        let nearest = create_sampler(&device, vk::Filter::NEAREST, vk::SamplerAddressMode::CLAMP_TO_EDGE)?;
        let linear = create_sampler(&device, vk::Filter::LINEAR, vk::SamplerAddressMode::CLAMP_TO_EDGE)?;
        let repeat = create_sampler(&device, vk::Filter::LINEAR, vk::SamplerAddressMode::REPEAT)?;
        let command_pool = {
            let info = vk::CommandPoolCreateInfo::default().queue_family_index(queue_family).flags(vk::CommandPoolCreateFlags::RESET_COMMAND_BUFFER);
            // SAFETY: valid create info on a live device.
            unsafe { device.create_command_pool(&info, None) }.at("create_command_pool")?
        };
        let pool_sizes = [
            vk::DescriptorPoolSize::default().ty(vk::DescriptorType::COMBINED_IMAGE_SAMPLER).descriptor_count(16 * FRAMES_IN_FLIGHT as u32),
            vk::DescriptorPoolSize::default().ty(vk::DescriptorType::UNIFORM_BUFFER).descriptor_count(FRAMES_IN_FLIGHT as u32),
        ];
        let pool_info = vk::DescriptorPoolCreateInfo::default().max_sets(12 * FRAMES_IN_FLIGHT as u32).pool_sizes(&pool_sizes);
        // SAFETY: valid create info on a live device.
        let descriptor_pool = unsafe { device.create_descriptor_pool(&pool_info, None) }.at("create_descriptor_pool")?;
        let mut gpu = Gpu {
            _entry: entry,
            instance,
            validation,
            surface_loader,
            surface,
            physical,
            device_name,
            memory_properties,
            device,
            queue,
            swapchain_loader,
            present_mode,
            integer_scale: config.integer_scale,
            supersample: config.supersample.clamp(1, 4),
            tier: config.tier,
            live: config.tier,
            monitor: config.monitor.clone(),
            monitor_rt: config.monitor_rt.clone(),
            lean: config.lean,
            monitor_host: None,
            monitor_unsupported: false,
            size,
            target: None,
            output,
            capture,
            allow_hdr,
            hdr_white_nits: config.hdr_white_nits.clamp(40.0, 10_000.0),
            hdr_peak_nits: config.hdr_peak_nits.clamp(100.0, 10_000.0),
            rebuilt_suboptimal: None,
            hdr_metadata,
            offscreen_pass,
            pipelines,
            tone: None,
            tone_drawn: false,
            mask: None,
            mask_key: None,
            descriptor_pool,
            nearest,
            repeat,
            linear,
            command_pool,
            slots: Vec::new(),
            slot_index: 0,
            card: None,
            card_pass,
            applied: None,
            #[cfg(test)]
            fail_next_write: false,
            mode: None,
            timestamps,
            mode_dims: (0, 0, 0, 0),
            readback: None,
            last_present: None,
            virtual_dt_s: 1.0 / 60.0,
        };
        gpu.create_target()?;
        Ok(gpu)
    }

    pub fn device_name(&self) -> &str { &self.device_name }
    /// The output is HDR10 (the surface offered it, or a headless presenter was asked for it).
    pub fn hdr(&self) -> bool { self.output.hdr }
    pub fn size(&self) -> (u32, u32) { self.size }
    pub fn validation_messages(&self) -> u32 {
        self.validation.as_ref().map_or(0, |v| v.count.load(std::sync::atomic::Ordering::Relaxed))
    }

    pub fn resize(&mut self, size: (u32, u32)) {
        if size != self.size && size.0 > 0 && size.1 > 0 {
            self.size = size;
            // Recreated lazily by the next present.
            self.destroy_target();
        }
    }

    /// The surface's own extent, where it has one (`None` when headless, or where the swapchain decides).
    fn surface_extent(&self) -> Result<Option<vk::Extent2D>, CrtError> {
        let Some(surface_loader) = &self.surface_loader else { return Ok(None) };
        // SAFETY: the surface belongs to this instance and the physical device supports it.
        let caps = unsafe { surface_loader.get_physical_device_surface_capabilities(self.physical, self.surface) }.at("get_physical_device_surface_capabilities")?;
        Ok((caps.current_extent.width != u32::MAX).then_some(caps.current_extent))
    }

    fn find_memory_type(&self, type_bits: u32, flags: vk::MemoryPropertyFlags) -> Result<u32, CrtError> {
        (0..self.memory_properties.memory_type_count)
            .find(|&i| type_bits & (1 << i) != 0 && self.memory_properties.memory_types[i as usize].property_flags.contains(flags))
            .ok_or(CrtError::Unsupported("no suitable memory type"))
    }

    fn create_image(&self, format: vk::Format, extent: vk::Extent2D, usage: vk::ImageUsageFlags) -> Result<Image, CrtError> {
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
            let image = self.device.create_image(&info, None).at("create_image")?;
            let req = self.device.get_image_memory_requirements(image);
            let alloc = vk::MemoryAllocateInfo::default()
                .allocation_size(req.size)
                .memory_type_index(self.find_memory_type(req.memory_type_bits, vk::MemoryPropertyFlags::DEVICE_LOCAL)?);
            let memory = self.device.allocate_memory(&alloc, None).at("allocate_memory(image)")?;
            self.device.bind_image_memory(image, memory, 0).at("bind_image_memory")?;
            let view_info = vk::ImageViewCreateInfo::default().image(image).view_type(vk::ImageViewType::TYPE_2D).format(format).subresource_range(COLOR_RANGE);
            let view = self.device.create_image_view(&view_info, None).at("create_image_view")?;
            Ok(Image { image, memory, view, extent })
        }
    }

    fn destroy_image(&self, image: &Image) {
        // SAFETY: the device is idle when images are destroyed (callers wait first).
        unsafe {
            self.device.destroy_image_view(image.view, None);
            self.device.destroy_image(image.image, None);
            self.device.free_memory(image.memory, None);
        }
    }

    fn create_framebuffer(&self, pass: vk::RenderPass, view: vk::ImageView, extent: vk::Extent2D) -> Result<vk::Framebuffer, CrtError> {
        let attachments = [view];
        let info = vk::FramebufferCreateInfo::default().render_pass(pass).attachments(&attachments).width(extent.width).height(extent.height).layers(1);
        // SAFETY: the view and render pass are live and compatible.
        unsafe { self.device.create_framebuffer(&info, None) }.at("create_framebuffer")
    }

    fn create_buffer(&self, size: usize, usage: vk::BufferUsageFlags, flags: vk::MemoryPropertyFlags) -> Result<(vk::Buffer, vk::DeviceMemory), CrtError> {
        let info = vk::BufferCreateInfo::default().size(size as u64).usage(usage).sharing_mode(vk::SharingMode::EXCLUSIVE);
        // SAFETY: valid create info; the buffer and memory are freed together by the caller.
        unsafe {
            let buffer = self.device.create_buffer(&info, None).at("create_buffer")?;
            let req = self.device.get_buffer_memory_requirements(buffer);
            let alloc = vk::MemoryAllocateInfo::default().allocation_size(req.size).memory_type_index(self.find_memory_type(req.memory_type_bits, flags)?);
            let memory = self.device.allocate_memory(&alloc, None).at("allocate_memory(buffer)")?;
            self.device.bind_buffer_memory(buffer, memory, 0).at("bind_buffer_memory")?;
            Ok((buffer, memory))
        }
    }

    /// Runs `record` in a one-shot command buffer and waits for it.
    fn one_shot(&self, record: impl FnOnce(&ash::Device, vk::CommandBuffer)) -> Result<(), CrtError> {
        let alloc = vk::CommandBufferAllocateInfo::default().command_pool(self.command_pool).level(vk::CommandBufferLevel::PRIMARY).command_buffer_count(1);
        // SAFETY: a fresh command buffer from this pool, submitted once and freed after the wait.
        unsafe {
            let cb = self.device.allocate_command_buffers(&alloc).at("allocate_command_buffers(one_shot)")?[0];
            let begin = vk::CommandBufferBeginInfo::default().flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT);
            self.device.begin_command_buffer(cb, &begin).at("begin_command_buffer(one_shot)")?;
            record(&self.device, cb);
            self.device.end_command_buffer(cb).at("end_command_buffer(one_shot)")?;
            let buffers = [cb];
            let submit = vk::SubmitInfo::default().command_buffers(&buffers);
            self.device.queue_submit(self.queue, &[submit], vk::Fence::null()).at("queue_submit(one_shot)")?;
            self.device.queue_wait_idle(self.queue).at("queue_wait_idle")?;
            self.device.free_command_buffers(self.command_pool, &buffers);
        }
        Ok(())
    }

    fn write_textures(&self, set: vk::DescriptorSet, views: &[(vk::ImageView, vk::Sampler)]) {
        let infos: Vec<vk::DescriptorImageInfo> = views
            .iter()
            .map(|(view, sampler)| vk::DescriptorImageInfo { sampler: *sampler, image_view: *view, image_layout: vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL })
            .collect();
        let writes: Vec<vk::WriteDescriptorSet> = infos
            .iter()
            .enumerate()
            .map(|(b, info)| {
                vk::WriteDescriptorSet::default().dst_set(set).dst_binding(b as u32).descriptor_type(vk::DescriptorType::COMBINED_IMAGE_SAMPLER).image_info(std::slice::from_ref(info))
            })
            .collect();
        // SAFETY: the set is allocated and not in use (callers wait for the device when rebinding).
        unsafe { self.device.update_descriptor_sets(&writes, &[]) };
    }

    /// A bitmap store of `layers` layers, zero-filled, holding `from`'s contents when given (the device is
    /// idle then), readable by shaders.
    fn create_store(&self, layers: u32, from: Option<&Store>) -> Result<Store, CrtError> {
        let info = vk::ImageCreateInfo::default()
            .image_type(vk::ImageType::TYPE_2D)
            .format(STORE_FORMAT)
            .extent(vk::Extent3D { width: STORE_WIDTH, height: STORE_ROWS, depth: 1 })
            .mip_levels(1)
            .array_layers(layers)
            .samples(vk::SampleCountFlags::TYPE_1)
            .tiling(vk::ImageTiling::OPTIMAL)
            .usage(vk::ImageUsageFlags::SAMPLED | vk::ImageUsageFlags::TRANSFER_DST | vk::ImageUsageFlags::TRANSFER_SRC)
            .sharing_mode(vk::SharingMode::EXCLUSIVE)
            .initial_layout(vk::ImageLayout::UNDEFINED);
        let range = |layers: u32| vk::ImageSubresourceRange { aspect_mask: vk::ImageAspectFlags::COLOR, base_mip_level: 0, level_count: 1, base_array_layer: 0, layer_count: layers };
        // SAFETY: valid create info; the image, memory and view are destroyed together in `destroy_store`.
        let store = unsafe {
            let image = self.device.create_image(&info, None).at("create_image(store)")?;
            let req = self.device.get_image_memory_requirements(image);
            let alloc = vk::MemoryAllocateInfo::default()
                .allocation_size(req.size)
                .memory_type_index(self.find_memory_type(req.memory_type_bits, vk::MemoryPropertyFlags::DEVICE_LOCAL)?);
            let memory = self.device.allocate_memory(&alloc, None).at("allocate_memory(store)")?;
            self.device.bind_image_memory(image, memory, 0).at("bind_image_memory(store)")?;
            let view_info = vk::ImageViewCreateInfo::default().image(image).view_type(vk::ImageViewType::TYPE_2D_ARRAY).format(STORE_FORMAT).subresource_range(range(layers));
            let view = self.device.create_image_view(&view_info, None).at("create_image_view(store)")?;
            Store { image, memory, view, layers }
        };
        let from = from.copied();
        self.one_shot(|device, cb| {
            let barrier = |image: vk::Image, layers: u32, old: vk::ImageLayout, new: vk::ImageLayout, src: vk::AccessFlags, dst: vk::AccessFlags| {
                vk::ImageMemoryBarrier::default()
                    .src_access_mask(src)
                    .dst_access_mask(dst)
                    .old_layout(old)
                    .new_layout(new)
                    .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                    .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                    .image(image)
                    .subresource_range(range(layers))
            };
            let (undefined, dst, src, read) = (vk::ImageLayout::UNDEFINED, vk::ImageLayout::TRANSFER_DST_OPTIMAL, vk::ImageLayout::TRANSFER_SRC_OPTIMAL, vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL);
            let (none, write, tread, sread) = (vk::AccessFlags::empty(), vk::AccessFlags::TRANSFER_WRITE, vk::AccessFlags::TRANSFER_READ, vk::AccessFlags::SHADER_READ);
            let (top, transfer, fragment) = (vk::PipelineStageFlags::TOP_OF_PIPE, vk::PipelineStageFlags::TRANSFER, vk::PipelineStageFlags::FRAGMENT_SHADER);
            // SAFETY: recorded into a live one-shot command buffer; neither image is in use.
            unsafe {
                device.cmd_pipeline_barrier(cb, top, transfer, vk::DependencyFlags::empty(), &[], &[], &[barrier(store.image, layers, undefined, dst, none, write)]);
                device.cmd_clear_color_image(cb, store.image, dst, &vk::ClearColorValue { uint32: [0; 4] }, &[range(layers)]);
                if let Some(old) = from {
                    device.cmd_pipeline_barrier(cb, fragment, transfer, vk::DependencyFlags::empty(), &[], &[], &[barrier(old.image, old.layers, read, src, sread, tread)]);
                    device.cmd_pipeline_barrier(cb, transfer, transfer, vk::DependencyFlags::empty(), &[], &[], &[barrier(store.image, layers, dst, dst, write, write)]);
                    let layers_of = vk::ImageSubresourceLayers { aspect_mask: vk::ImageAspectFlags::COLOR, mip_level: 0, base_array_layer: 0, layer_count: old.layers };
                    let copy = vk::ImageCopy::default().src_subresource(layers_of).dst_subresource(layers_of).extent(vk::Extent3D { width: STORE_WIDTH, height: STORE_ROWS, depth: 1 });
                    device.cmd_copy_image(cb, old.image, src, store.image, dst, &[copy]);
                }
                device.cmd_pipeline_barrier(cb, transfer, fragment, vk::DependencyFlags::empty(), &[], &[], &[barrier(store.image, layers, dst, read, write, sread)]);
            }
        })?;
        Ok(store)
    }

    fn destroy_store(&self, store: &Store) {
        // SAFETY: the device is idle when the store is destroyed (callers wait first).
        unsafe {
            self.device.destroy_image_view(store.view, None);
            self.device.destroy_image(store.image, None);
            self.device.free_memory(store.memory, None);
        }
    }

    /// Per-slot resources sized for the card's mode, and the card: the bitmap store is created on the
    /// first present and kept across mode switches (`kept`); the frame is the mode's scan-out size.
    fn create_slots(&mut self, mode: &shara_gsp::Mode, kept: Option<Store>) -> Result<(), CrtError> {
        let scan_extent = vk::Extent2D { width: mode.overlay_width as u32, height: mode.height as u32 };
        let fresh = kept.is_none();
        let store = match kept {
            Some(store) => store,
            None => self.create_store(1, None)?,
        };
        let frame = self.create_image(CARD_FORMAT, scan_extent, vk::ImageUsageFlags::COLOR_ATTACHMENT | vk::ImageUsageFlags::SAMPLED)?;
        let frame_fb = self.create_framebuffer(self.card_pass.render_pass, frame.view, scan_extent)?;
        let palette = self.create_image(CARD_FORMAT, vk::Extent2D { width: PALETTE_COLUMNS as u32, height: 1 }, vk::ImageUsageFlags::SAMPLED | vk::ImageUsageFlags::TRANSFER_DST)?;
        let (frame_view, store_view, palette_view) = (frame.view, store.view, palette.view);
        self.card = Some(Card { frame, frame_fb, store, palette, palette_bytes: None });
        if fresh {
            self.applied = None;
        }
        let staging_size = FRAME_BUFFER_BYTES;
        let alloc = vk::CommandBufferAllocateInfo::default().command_pool(self.command_pool).level(vk::CommandBufferLevel::PRIMARY).command_buffer_count(FRAMES_IN_FLIGHT as u32);
        // SAFETY: valid allocation from this device's pool.
        let command_buffers = unsafe { self.device.allocate_command_buffers(&alloc) }.at("allocate_command_buffers")?;
        let p = &self.pipelines;
        let layouts = [
            p.off.set_layout,
            p.globals_layout,
            p.decode.set_layout,
            p.beam.set_layout,
            p.downsample.set_layout,
            p.blur.set_layout,
            p.blur.set_layout,
            p.composite.set_layout,
            self.card_pass.set_layout,
        ];
        let ubo_size = std::mem::size_of::<Globals>();
        for &command_buffer in &command_buffers {
            let set_info = vk::DescriptorSetAllocateInfo::default().descriptor_pool(self.descriptor_pool).set_layouts(&layouts);
            // SAFETY: the pool was sized for these sets.
            let s = unsafe { self.device.allocate_descriptor_sets(&set_info) }.at("allocate_descriptor_sets")?;
            let sets = Sets { off: s[0], globals: s[1], decode: s[2], beam: s[3], downsample: s[4], blur_h: s[5], blur_v: s[6], composite: s[7], card: s[8] };
            let host = vk::MemoryPropertyFlags::HOST_VISIBLE | vk::MemoryPropertyFlags::HOST_COHERENT;
            let (staging, staging_memory) = self.create_buffer(staging_size, vk::BufferUsageFlags::VERTEX_BUFFER | vk::BufferUsageFlags::TRANSFER_SRC, host)?;
            let (ubo, ubo_memory) = self.create_buffer(ubo_size, vk::BufferUsageFlags::UNIFORM_BUFFER, host)?;
            // SAFETY: host-visible memory mapped for the buffers' lifetime.
            let (staging_ptr, ubo_ptr) = unsafe {
                (
                    self.device.map_memory(staging_memory, 0, staging_size as u64, vk::MemoryMapFlags::empty()).at("map_memory")? as *mut u8,
                    self.device.map_memory(ubo_memory, 0, ubo_size as u64, vk::MemoryMapFlags::empty()).at("map_memory(ubo)")? as *mut u8,
                )
            };
            self.write_textures(sets.off, &[(frame_view, self.nearest)]);
            self.write_textures(sets.decode, &[(frame_view, self.nearest)]);
            self.write_textures(sets.card, &[(store_view, self.nearest), (palette_view, self.nearest)]);
            let ubo_info = [vk::DescriptorBufferInfo { buffer: ubo, offset: 0, range: ubo_size as u64 }];
            let ubo_write = vk::WriteDescriptorSet::default().dst_set(sets.globals).dst_binding(0).descriptor_type(vk::DescriptorType::UNIFORM_BUFFER).buffer_info(&ubo_info);
            // SAFETY: the set and buffer are live.
            unsafe { self.device.update_descriptor_sets(&[ubo_write], &[]) };
            let sem = vk::SemaphoreCreateInfo::default();
            let fence = vk::FenceCreateInfo::default().flags(vk::FenceCreateFlags::SIGNALED);
            // SAFETY: valid create infos.
            let (image_available, in_flight) = unsafe { (self.device.create_semaphore(&sem, None).at("create_semaphore")?, self.device.create_fence(&fence, None).at("create_fence")?) };
            self.slots.push(Slot {
                command_buffer,
                staging,
                staging_memory,
                staging_ptr,
                staging_size,
                ubo,
                ubo_memory,
                ubo_ptr,
                sized: None,
                sets,
                image_available,
                in_flight,
                timed_passes: 0,
                timed_card: false,
                timed_names: [""; MAX_TIER_PASSES],
            });
        }
        self.mode_dims = (mode.width as u32, mode.height as u32, mode.overlay_width as u32, mode.pixel_aspect as u32);
        self.virtual_dt_s = 1000.0 / mode.refresh_mhz().max(1) as f32;
        Ok(())
    }

    /// Destroys the per-slot resources and the card; with `keep_store`, the bitmap store survives and is
    /// returned (a mode switch).
    fn destroy_slots(&mut self, keep_store: bool) -> Option<Store> {
        // The monitor reads the card's frame.
        self.destroy_monitor();
        let slots = std::mem::take(&mut self.slots);
        for s in &slots {
            if let Some(sized) = &s.sized {
                self.destroy_sized(sized);
            }
            // SAFETY: the device is idle; each handle was created by it and is destroyed once.
            unsafe {
                self.device.unmap_memory(s.staging_memory);
                self.device.destroy_buffer(s.staging, None);
                self.device.free_memory(s.staging_memory, None);
                self.device.unmap_memory(s.ubo_memory);
                self.device.destroy_buffer(s.ubo, None);
                self.device.free_memory(s.ubo_memory, None);
                self.device.destroy_semaphore(s.image_available, None);
                self.device.destroy_fence(s.in_flight, None);
            }
        }
        let mut kept = None;
        if let Some(card) = self.card.take() {
            // SAFETY: the device is idle; the framebuffer is destroyed once.
            unsafe { self.device.destroy_framebuffer(card.frame_fb, None) };
            self.destroy_image(&card.frame);
            self.destroy_image(&card.palette);
            if keep_store {
                kept = Some(card.store);
            } else {
                self.destroy_store(&card.store);
            }
        }
        if !slots.is_empty() {
            let buffers: Vec<vk::CommandBuffer> = slots.iter().map(|s| s.command_buffer).collect();
            // SAFETY: the buffers came from this pool; the descriptor sets are released by resetting the pool.
            unsafe {
                self.device.free_command_buffers(self.command_pool, &buffers);
                let _ = self.device.reset_descriptor_pool(self.descriptor_pool, vk::DescriptorPoolResetFlags::empty());
            }
        }
        kept
    }

    /// The device is idle.
    fn destroy_monitor(&mut self) {
        if let Some(mut host) = self.monitor_host.take() {
            host.crt.destroy(&host.shared);
        }
    }

    /// The Monitor tier for the card's frame and the live output, made (again) when either is new.
    fn ensure_monitor(&mut self) -> Result<(), CrtError> {
        let output = (self.output.render_pass, self.output.format);
        if self.monitor_host.as_ref().is_some_and(|h| h.output == output) {
            return Ok(());
        }
        // SAFETY: wait before destroying what the GPU may still read.
        unsafe { self.device.device_wait_idle() }.at("device_wait_idle(monitor)")?;
        self.destroy_monitor();
        let frame = &self.card.as_ref().expect("the card exists once the slots do").frame;
        let shared = monitor::Shared {
            instance: self.instance.clone(),
            physical: self.physical,
            device: self.device.clone(),
            queue: self.queue,
            command_pool: self.command_pool,
            memory_properties: self.memory_properties,
        };
        let crt = monitor::Crt::new(&shared, frame.view, CARD_FORMAT, [frame.extent.width, frame.extent.height], output.0, FRAMES_IN_FLIGHT, self.monitor_rt.clone(), self.lean)?;
        self.monitor_host = Some(MonitorHost { shared, crt, output });
        Ok(())
    }

    fn destroy_sized(&self, sized: &Sized) {
        // SAFETY: the device is idle (callers wait first).
        unsafe {
            self.device.destroy_framebuffer(sized.video_fb, None);
            self.device.destroy_framebuffer(sized.lut_fb, None);
            self.device.destroy_framebuffer(sized.field_fb, None);
            self.device.destroy_framebuffer(sized.glow_a_fb, None);
            self.device.destroy_framebuffer(sized.glow_b_fb, None);
        }
        self.destroy_image(&sized.video);
        self.destroy_image(&sized.lut);
        self.destroy_image(&sized.field);
        self.destroy_image(&sized.glow_a);
        self.destroy_image(&sized.glow_b);
    }

    /// The video, field and glow images for the current picture size, in every slot, with the descriptor
    /// sets that read them.
    fn ensure_sized(&mut self, field_extent: vk::Extent2D, glow_extent: vk::Extent2D) -> Result<(), CrtError> {
        let current = self.slots.first().and_then(|s| s.sized.as_ref()).map(|s| (s.field.extent, s.glow_a.extent));
        if current == Some((field_extent, glow_extent)) {
            return Ok(());
        }
        // SAFETY: wait before replacing images the GPU may still read.
        unsafe { self.device.device_wait_idle() }.at("device_wait_idle(sized)")?;
        let usage = vk::ImageUsageFlags::COLOR_ATTACHMENT | vk::ImageUsageFlags::SAMPLED | vk::ImageUsageFlags::TRANSFER_DST;
        if self.tone.is_none() {
            let extent = vk::Extent2D { width: TONE_WIDTH, height: 1 };
            let tone = self.create_image(INTERMEDIATE_FORMAT, extent, vk::ImageUsageFlags::COLOR_ATTACHMENT | vk::ImageUsageFlags::SAMPLED)?;
            let fb = self.create_framebuffer(self.offscreen_pass, tone.view, extent)?;
            self.tone = Some((tone, fb));
        }
        let tone_view = self.tone.as_ref().expect("made above").0.view;
        if self.mask.is_none() {
            let extent = vk::Extent2D { width: MASK_SIZE.0, height: MASK_SIZE.1 };
            let mask = self.create_image(INTERMEDIATE_FORMAT, extent, vk::ImageUsageFlags::COLOR_ATTACHMENT | vk::ImageUsageFlags::SAMPLED)?;
            let fb = self.create_framebuffer(self.offscreen_pass, mask.view, extent)?;
            self.mask = Some((mask, fb));
        }
        let mask_view = self.mask.as_ref().expect("made above").0.view;
        for i in 0..self.slots.len() {
            if let Some(old) = self.slots[i].sized.take() {
                self.destroy_sized(&old);
            }
            let video_extent = vk::Extent2D { width: field_extent.width, height: self.mode_dims.1 };
            let video = self.create_image(INTERMEDIATE_FORMAT, video_extent, vk::ImageUsageFlags::COLOR_ATTACHMENT | vk::ImageUsageFlags::SAMPLED)?;
            let video_fb = self.create_framebuffer(self.offscreen_pass, video.view, video_extent)?;
            let lut_extent = vk::Extent2D { width: LUT_WIDTH, height: field_extent.height };
            let lut = self.create_image(INTERMEDIATE_FORMAT, lut_extent, vk::ImageUsageFlags::COLOR_ATTACHMENT | vk::ImageUsageFlags::SAMPLED)?;
            let lut_fb = self.create_framebuffer(self.offscreen_pass, lut.view, lut_extent)?;
            let field = self.create_image(INTERMEDIATE_FORMAT, field_extent, usage)?;
            let glow_a = self.create_image(INTERMEDIATE_FORMAT, glow_extent, usage)?;
            let glow_b = self.create_image(INTERMEDIATE_FORMAT, glow_extent, usage)?;
            let field_fb = self.create_framebuffer(self.offscreen_pass, field.view, field_extent)?;
            let glow_a_fb = self.create_framebuffer(self.offscreen_pass, glow_a.view, glow_extent)?;
            let glow_b_fb = self.create_framebuffer(self.offscreen_pass, glow_b.view, glow_extent)?;
            self.slots[i].sized = Some(Sized { lut, lut_fb, lut_key: None, video, video_fb, field, field_fb, glow_a, glow_a_fb, glow_b, glow_b_fb });
        }
        for s in &self.slots {
            let sized = s.sized.as_ref().unwrap();
            self.write_textures(s.sets.downsample, &[(sized.video.view, self.nearest)]);
            self.write_textures(s.sets.blur_h, &[(sized.glow_a.view, self.linear)]);
            self.write_textures(s.sets.blur_v, &[(sized.glow_b.view, self.linear)]);
            self.write_textures(s.sets.beam, &[(sized.video.view, self.nearest), (sized.glow_a.view, self.linear), (sized.lut.view, self.linear), (tone_view, self.linear)]);
            self.write_textures(s.sets.composite, &[(sized.field.view, self.linear), (mask_view, self.repeat)]);
        }
        Ok(())
    }

    /// Makes the target. `false`: the window has no area (minimized), so there is nothing to present to
    /// and no target yet.
    fn create_target(&mut self) -> Result<bool, CrtError> {
        let extent = vk::Extent2D { width: self.size.0.max(1), height: self.size.1.max(1) };
        // The surface's format is chosen anew with every swapchain: HDR can be switched on or off in the
        // system while the game runs, and the output's pass and pipelines follow it.
        if let (Some(surface_loader), true) = (&self.surface_loader, self.swapchain_loader.is_some()) {
            let picked = pick_surface_format(surface_loader, self.physical, self.surface, self.allow_hdr)?;
            if (picked.0, picked.1) != (self.output.format, self.output.color_space) {
                // SAFETY: nothing may still be drawing with the pipelines replaced below.
                unsafe { self.device.device_wait_idle() }.at("device_wait_idle(output)")?;
                let output = create_output(&self.device, &self.pipelines, picked, true)?;
                let capture = create_output(&self.device, &self.pipelines, capture_format(picked), false)?;
                destroy_output(&self.device, &std::mem::replace(&mut self.output, output));
                if let Some(old) = self.capture.replace(capture) {
                    destroy_output(&self.device, &old);
                }
            }
        }
        let mut target = if let (Some(loader), Some(surface_loader)) = (&self.swapchain_loader, &self.surface_loader) {
            // SAFETY: the surface belongs to this instance and the physical device supports it.
            let caps = unsafe { surface_loader.get_physical_device_surface_capabilities(self.physical, self.surface) }.at("get_physical_device_surface_capabilities")?;
            let extent = if caps.current_extent.width != u32::MAX {
                caps.current_extent
            } else {
                vk::Extent2D {
                    width: extent.width.clamp(caps.min_image_extent.width, caps.max_image_extent.width),
                    height: extent.height.clamp(caps.min_image_extent.height, caps.max_image_extent.height),
                }
            };
            if extent.width == 0 || extent.height == 0 {
                return Ok(false);
            }
            // SAFETY: as above.
            let modes = unsafe { surface_loader.get_physical_device_surface_present_modes(self.physical, self.surface) }.at("get_physical_device_surface_present_modes")?;
            let present_mode = if modes.contains(&self.present_mode) { self.present_mode } else { vk::PresentModeKHR::FIFO };
            let format = self.output.format;
            let mut count = caps.min_image_count + 1;
            if caps.max_image_count > 0 {
                count = count.min(caps.max_image_count);
            }
            let info = vk::SwapchainCreateInfoKHR::default()
                .surface(self.surface)
                .min_image_count(count)
                .image_format(format)
                .image_color_space(self.output.color_space)
                .image_extent(extent)
                .image_array_layers(1)
                .image_usage(vk::ImageUsageFlags::COLOR_ATTACHMENT)
                .image_sharing_mode(vk::SharingMode::EXCLUSIVE)
                .pre_transform(caps.current_transform)
                .composite_alpha(vk::CompositeAlphaFlagsKHR::OPAQUE)
                .present_mode(present_mode)
                .clipped(true);
            // SAFETY: valid create info for a surface this device can present to.
            let swapchain = unsafe { loader.create_swapchain(&info, None) }.at("create_swapchain")?;
            if let (true, Some(ext)) = (self.output.hdr, &self.hdr_metadata) {
                // What the picture was made for: BT.2020, the configured peak, and a full white's mean.
                let xy = |(x, y): (f64, f64)| vk::XYColorEXT { x: x as f32, y: y as f32 };
                let [r, g, b] = model::BT2020;
                let metadata = vk::HdrMetadataEXT::default()
                    .display_primary_red(xy(r))
                    .display_primary_green(xy(g))
                    .display_primary_blue(xy(b))
                    .white_point(xy((0.3127, 0.3290)))
                    .max_luminance(self.hdr_peak_nits)
                    .min_luminance(0.0)
                    .max_content_light_level(self.hdr_peak_nits)
                    .max_frame_average_light_level(self.hdr_white_nits.min(self.hdr_peak_nits));
                // SAFETY: the swapchain was just created on this device, which has the extension.
                unsafe { ext.set_hdr_metadata(&[swapchain], &[metadata]) };
            }
            // SAFETY: the swapchain was just created.
            let images = unsafe { loader.get_swapchain_images(swapchain) }.at("get_swapchain_images")?;
            Target { extent, format, swapchain, images, views: Vec::new(), framebuffers: Vec::new(), render_finished: Vec::new(), offscreen: None }
        } else {
            let offscreen = self.create_image(self.output.format, extent, vk::ImageUsageFlags::COLOR_ATTACHMENT | vk::ImageUsageFlags::TRANSFER_SRC)?;
            let images = vec![offscreen.image];
            Target { extent, format: self.output.format, swapchain: vk::SwapchainKHR::null(), images, views: Vec::new(), framebuffers: Vec::new(), render_finished: Vec::new(), offscreen: Some(offscreen) }
        };
        for &image in &target.images {
            let view_info = vk::ImageViewCreateInfo::default().image(image).view_type(vk::ImageViewType::TYPE_2D).format(target.format).subresource_range(COLOR_RANGE);
            // SAFETY: the image is live.
            let view = unsafe { self.device.create_image_view(&view_info, None) }.at("create_image_view(target)")?;
            let framebuffer = self.create_framebuffer(self.output.render_pass, view, target.extent)?;
            // SAFETY: valid create info.
            let semaphore = unsafe { self.device.create_semaphore(&vk::SemaphoreCreateInfo::default(), None) }.at("create_semaphore(target)")?;
            target.views.push(view);
            target.framebuffers.push(framebuffer);
            target.render_finished.push(semaphore);
        }
        self.target = Some(target);
        Ok(true)
    }

    fn destroy_target(&mut self) {
        if let Some(target) = self.target.take() {
            // SAFETY: wait for the GPU before destroying anything it may read.
            unsafe {
                let _ = self.device.device_wait_idle();
                for fb in target.framebuffers {
                    self.device.destroy_framebuffer(fb, None);
                }
                for view in target.views {
                    self.device.destroy_image_view(view, None);
                }
                for semaphore in target.render_finished {
                    self.device.destroy_semaphore(semaphore, None);
                }
                if let Some(offscreen) = &target.offscreen {
                    // `create_image` made its own view besides the attachment view destroyed above.
                    self.destroy_image(offscreen);
                }
                if let Some(loader) = &self.swapchain_loader
                    && target.swapchain != vk::SwapchainKHR::null()
                {
                    loader.destroy_swapchain(target.swapchain, None);
                }
            }
        }
    }

    /// The picture rectangle (window pixels): the scan-out (square scan pixels, or the monitor's
    /// `display_aspect`) fitted into the target
    /// and centred. The Off tier scales by whole numbers when `integer_scale` is set and the picture fits
    /// at least once (sharp pixels, letterboxed); the CRT tier always fills the fit, since the beam
    /// resamples the scanlines at any scale.
    fn picture_rect(&self, extent: vk::Extent2D) -> ([f32; 2], [f32; 2]) {
        let sh = self.mode_dims.1 as f32;
        let sw = self.monitor.display_aspect.map_or(self.mode_dims.2 as f32, |a| sh * a);
        let mut scale = (extent.width as f32 / sw).min(extent.height as f32 / sh);
        if self.integer_scale && self.live == Tier::Off && scale >= 1.0 {
            scale = scale.floor();
        }
        let size = [sw * scale, sh * scale];
        let origin = [((extent.width as f32 - size[0]) / 2.0).floor(), ((extent.height as f32 - size[1]) / 2.0).floor()];
        (origin, size)
    }

    /// Applies `frame` (once: a frame already applied, or `None`, repeats the picture at a new host
    /// refresh) and draws it.
    pub fn present(&mut self, frame: Option<&Frame>) -> Result<PresentReport, CrtError> {
        let mode = match (frame, self.mode) {
            (Some(f), _) => f.mode,
            (None, Some(m)) => m,
            (None, None) => return Err(CrtError::Headless("nothing to repeat: no frame presented yet")),
        };
        let dims = (mode.width as u32, mode.height as u32, mode.overlay_width as u32, mode.pixel_aspect as u32);
        if self.slots.is_empty() {
            self.create_slots(&mode, None)?;
        } else if self.mode_dims != dims {
            // A mode switch (shara_gsp::Gsp::set_mode): the store keeps its contents; the frame that
            // switched draws the whole of the new frame.
            // SAFETY: wait before replacing the images the GPU may still read.
            unsafe { self.device.device_wait_idle() }.at("device_wait_idle")?;
            let kept = self.destroy_slots(true);
            self.create_slots(&mode, kept)?;
        }
        // A card's first frame (`previous == 0`) may be applied again at any time; any other frame applies
        // once, right after its predecessor (its uploads are in the store exactly once, in order).
        let execute = frame.filter(|f| f.previous == 0 || self.applied != Some(f.serial));
        if let Some(f) = execute
            && f.previous != 0
            && self.applied != Some(f.previous)
        {
            return Err(CrtError::Card("a frame was skipped or presented out of order"));
        }
        let mut report = PresentReport::default();
        if self.target.is_none() {
            if !self.create_target()? {
                report.hidden = true;
                return Ok(report);
            }
            report.recreated = true;
        }
        // The Monitor tier shows sRGB only, and needs image formats not every device has: the Crt tier
        // stands in.
        self.live = self.tier;
        if self.tier == Tier::Monitor {
            if self.output.hdr || self.monitor_unsupported {
                self.live = Tier::Crt;
            } else if let Err(e) = self.ensure_monitor() {
                let CrtError::Unsupported(what) = e else { return Err(e) };
                eprintln!("the Monitor tier needs {what}: showing the Crt tier");
                self.monitor_unsupported = true;
                self.live = Tier::Crt;
            }
        }
        let si = self.slot_index;
        // SAFETY: the fence belongs to this slot.
        unsafe { self.device.wait_for_fences(&[self.slots[si].in_flight], true, u64::MAX) }.at("wait_for_fences")?;
        self.read_times(si, &mut report);
        // The frame goes into the slot's buffers before anything is acquired or reset: a failure here
        // leaves the fence signalled and the card as it was, so the frame can be presented again.
        let encoded = match execute {
            Some(f) => {
                let e = card::encode(f);
                self.write_frame(si, &e, f)?;
                report.uploaded = e.bytes as u32;
                report.commands = e.commands;
                Some(e)
            }
            None => None,
        };
        // Acquire the target image.
        let acquire = |gpu: &Gpu| -> Result<u32, vk::Result> {
            let loader = gpu.swapchain_loader.as_ref().unwrap();
            let target = gpu.target.as_ref().unwrap();
            // SAFETY: the swapchain and semaphore are live.
            unsafe { loader.acquire_next_image(target.swapchain, u64::MAX, gpu.slots[si].image_available, vk::Fence::null()) }.map(|(index, _)| index)
        };
        let image_index = if self.swapchain_loader.is_some() {
            match acquire(self) {
                Ok(index) => index,
                Err(vk::Result::ERROR_OUT_OF_DATE_KHR) => {
                    self.destroy_target();
                    // Nothing is acquired or submitted yet: the card is as it was.
                    if !self.create_target()? {
                        report.hidden = true;
                        return Ok(report);
                    }
                    report.recreated = true;
                    acquire(self).at("acquire_next_image")?
                }
                Err(e) => return Err(CrtError::Vk { result: e, at: "acquire_next_image" }),
            }
        } else {
            0
        };
        let extent = self.target.as_ref().unwrap().extent;
        let (origin, size) = self.picture_rect(extent);
        // The glow has a texel for four scan pixels by four scanlines, whatever the window's size. The
        // beam's field is as tall as the picture, where the scanlines need every row, and only as wide as
        // the scan-out: along the line the video path has already band-limited the signal, and the
        // composite pass interpolates it.
        let glow_extent = vk::Extent2D { width: self.mode_dims.2.div_ceil(4), height: self.mode_dims.1.div_ceil(4) };
        if self.live == Tier::Crt {
            let field_extent = vk::Extent2D { width: self.mode_dims.2 * self.supersample, height: (size[1] as u32 * self.supersample).max(1) };
            self.ensure_sized(field_extent, glow_extent)?;
        }
        if self.live == Tier::Monitor {
            let host = self.monitor_host.as_mut().expect("made above");
            host.crt.settings = self.monitor_rt.clone();
            host.crt.prepare(&host.shared, si, extent, (origin, size))?;
        }
        let new_frame = encoded.is_some();
        // The shader constants for this frame.
        let now = Instant::now();
        let host_dt = self.last_present.map_or(self.virtual_dt_s, |t| now.duration_since(t).as_secs_f32().clamp(1e-3, 0.1));
        self.last_present = Some(now);
        let field_extent = self.slots[si].sized.as_ref().map_or(vk::Extent2D { width: 1, height: 1 }, |s| s.field.extent);
        let globals = model::globals(
            &self.monitor,
            origin,
            size,
            [self.mode_dims.2, self.mode_dims.1],
            self.mode_dims.3,
            [field_extent.width, field_extent.height],
            [glow_extent.width, glow_extent.height],
            Timing { host_dt_s: host_dt, virtual_dt_s: self.virtual_dt_s, new_frame },
            if self.output.hdr { model::Output::Hdr { white_nits: self.hdr_white_nits, peak_nits: self.hdr_peak_nits } } else { model::Output::Sdr },
        );
        // SAFETY: the UBO is host-coherent, mapped for its lifetime and not read by the GPU (this slot's
        // fence was waited on).
        unsafe { std::ptr::copy_nonoverlapping(globals.as_bytes().as_ptr(), self.slots[si].ubo_ptr, std::mem::size_of::<Globals>()) };
        let lut_key = [globals.field_size[1], globals.lines as f32, globals.picture_mm[1], globals.spot_sigma_mm, globals.spot_bloom_k, globals.spot_focus_k];
        let plain = globals.mask_strength == 0.0 && globals.curvature == 0.0;
        // The mask's table is drawn for the mask route only, when the window's pixels or the mask change.
        let mask_key = (globals.mask_strength > 0.0).then_some([
            globals.picture_mm[0] / globals.picture_size[0],
            globals.picture_mm[1] / globals.picture_size[1],
            globals.mask_pitch_mm[0],
            globals.mask_pitch_mm[1],
            globals.mask_dot_mm,
            globals.mask_table[3],
        ]);
        self.record(si, image_index, (origin, size), (lut_key, mask_key), (plain, model::wide_video_path(&globals)), encoded.as_ref())?;
        let s = &self.slots[si];
        let wait = [s.image_available];
        let stages = [vk::PipelineStageFlags::COLOR_ATTACHMENT_OUTPUT];
        let signal = [self.target.as_ref().map_or(vk::Semaphore::null(), |t| t.render_finished.get(image_index as usize).copied().unwrap_or(vk::Semaphore::null()))];
        let buffers = [s.command_buffer];
        let mut submit = vk::SubmitInfo::default().command_buffers(&buffers);
        if self.swapchain_loader.is_some() {
            submit = submit.wait_semaphores(&wait).wait_dst_stage_mask(&stages).signal_semaphores(&signal);
        }
        // SAFETY: the fence was waited on above; it is reset only here, right before the submission that
        // signals it. (A failed submission leaves it unsignalled: the presenter is not usable after one.)
        unsafe { self.device.reset_fences(&[s.in_flight]) }.at("reset_fences")?;
        // SAFETY: the command buffer was recorded for this submission; the fence is reset.
        unsafe { self.device.queue_submit(self.queue, &[submit], s.in_flight) }.at("queue_submit")?;
        // The card's state changes only once its frame is on the queue.
        if let (Some(f), Some(e)) = (execute, &encoded) {
            (self.applied, self.mode) = (Some(f.serial), Some(f.mode));
            self.card.as_mut().expect("the card exists once the slots do").palette_bytes = Some(e.palette);
        }
        if let Some(loader) = &self.swapchain_loader {
            let target = self.target.as_ref().unwrap();
            let swapchains = [target.swapchain];
            let indices = [image_index];
            let present = vk::PresentInfoKHR::default().wait_semaphores(&signal).swapchains(&swapchains).image_indices(&indices);
            // SAFETY: the image was acquired from this swapchain.
            match unsafe { loader.queue_present(self.queue, &present) } {
                Ok(false) => {}
                // Suboptimal (ash reports it as `Ok(true)`; the acquire reports the same and is left to this
                // one): the picture arrived, but the surface would take another swapchain better. Its size
                // has changed, or the compositor has offered buffers its display can show without copying
                // them (a fullscreen window on Wayland: a copy of 1920 x 1080 costs the Raspberry Pi 5
                // 4.5 ms of GPU time a frame). Rebuild for a new size, and once for each size otherwise,
                // so a surface that stays suboptimal does not rebuild its swapchain every frame. (Going
                // fullscreen can take both in turn: the new size, then the buffers offered for it.) A
                // surface without an area, or one that cannot be asked, is left alone: the window is
                // going away or being minimized.
                Ok(true) => {
                    let extent = target.extent;
                    if let Ok(Some(now)) = self.surface_extent()
                        && now.width > 0
                        && now.height > 0
                    {
                        let resized = now != extent;
                        if resized || self.rebuilt_suboptimal != Some(extent) {
                            self.rebuilt_suboptimal = (!resized).then_some(extent);
                            self.destroy_target();
                            report.recreated = true;
                        }
                    }
                }
                Err(vk::Result::ERROR_OUT_OF_DATE_KHR) => {
                    self.destroy_target();
                    report.recreated = true;
                }
                Err(e) => return Err(CrtError::Vk { result: e, at: "queue_present" }),
            }
        } else {
            // SAFETY: the fence was just submitted.
            unsafe { self.device.wait_for_fences(&[s.in_flight], true, u64::MAX) }.at("wait_for_fences(headless)")?;
        }
        self.slot_index = (si + 1) % FRAMES_IN_FLIGHT;
        Ok(report)
    }

    /// The GPU times of the slot's last submission (its fence has been waited on) into `report`.
    fn read_times(&mut self, si: usize, report: &mut PresentReport) {
        let s = &mut self.slots[si];
        let (passes, card) = (std::mem::take(&mut s.timed_passes) as usize, std::mem::take(&mut s.timed_card));
        let names = s.timed_names;
        let Some(t) = self.timestamps.as_ref() else { return };
        if passes == 0 {
            return;
        }
        let mut ticks = [0u64; STAMPS as usize];
        // SAFETY: the queries were written by the slot's last submission, which has completed.
        if unsafe { self.device.get_query_pool_results(t.pool, si as u32 * STAMPS, &mut ticks[..2 + passes], vk::QueryResultFlags::TYPE_64) }.is_err() {
            return;
        }
        let ns = |a: u64, b: u64| (((b & t.mask).wrapping_sub(a & t.mask) & t.mask) as f64 * t.period_ns as f64) as u64;
        report.card_ns = card.then(|| ns(ticks[0], ticks[1]));
        for k in 0..passes {
            report.pass_ns[k] = ns(ticks[1 + k], ticks[2 + k]);
        }
        report.passes = passes as u8;
        report.pass_names = names;
    }

    /// Writes the encoded frame and its uploads into the slot's frame buffer, growing it and the store
    /// first when they are too small.
    fn write_frame(&mut self, si: usize, e: &card::Encoded, f: &Frame) -> Result<(), CrtError> {
        #[cfg(test)]
        if std::mem::take(&mut self.fail_next_write) {
            return Err(CrtError::Card("the frame could not be written (test)"));
        }
        if e.store_end > self.card.as_ref().expect("the card exists once the slots do").store.layers as u64 * LAYER_BYTES {
            self.grow_store(e.store_end)?;
        }
        if e.bytes as usize > self.slots[si].staging_size {
            self.grow_frame_buffer(si, e.bytes as usize)?;
        }
        let s = &self.slots[si];
        // SAFETY: the frame buffer maps `staging_size` bytes of host-coherent memory that the GPU is not
        // reading (this slot's fence was waited on).
        let out = unsafe { std::slice::from_raw_parts_mut(s.staging_ptr, s.staging_size) };
        card::write(e, f, out);
        Ok(())
    }

    /// Replaces the slot's frame buffer with one of at least `bytes` (the slot is idle).
    fn grow_frame_buffer(&mut self, si: usize, bytes: usize) -> Result<(), CrtError> {
        let size = bytes.next_power_of_two();
        let host = vk::MemoryPropertyFlags::HOST_VISIBLE | vk::MemoryPropertyFlags::HOST_COHERENT;
        let (buffer, memory) = self.create_buffer(size, vk::BufferUsageFlags::VERTEX_BUFFER | vk::BufferUsageFlags::TRANSFER_SRC, host)?;
        // SAFETY: host-visible memory mapped for the buffer's lifetime; the old buffer is idle (this slot's
        // fence was waited on) and destroyed once.
        let ptr = unsafe {
            let ptr = self.device.map_memory(memory, 0, size as u64, vk::MemoryMapFlags::empty()).at("map_memory(frame)")? as *mut u8;
            let s = &self.slots[si];
            self.device.unmap_memory(s.staging_memory);
            self.device.destroy_buffer(s.staging, None);
            self.device.free_memory(s.staging_memory, None);
            ptr
        };
        let s = &mut self.slots[si];
        (s.staging, s.staging_memory, s.staging_ptr, s.staging_size) = (buffer, memory, ptr, size);
        Ok(())
    }

    /// Replaces the bitmap store with one of at least `end` bytes holding the same contents.
    fn grow_store(&mut self, end: u64) -> Result<(), CrtError> {
        // SAFETY: wait before replacing an image the GPU may still read.
        unsafe { self.device.device_wait_idle() }.at("device_wait_idle(store)")?;
        let old = self.card.as_ref().unwrap().store;
        let new = self.create_store((end.div_ceil(LAYER_BYTES) as u32).max(old.layers * 2), Some(&old))?;
        self.destroy_store(&old);
        let card = self.card.as_mut().unwrap();
        card.store = new;
        let palette_view = card.palette.view;
        for i in 0..self.slots.len() {
            self.write_textures(self.slots[i].sets.card, &[(new.view, self.nearest), (palette_view, self.nearest)]);
        }
        Ok(())
    }

    /// Records the card: the frame's uploads into the store, the palette when it changed, then the pass
    /// that clears the frame to palette entry 0 and draws one quad per command, run by run. The pass's
    /// dependencies order it after the previous frame's reads and before this frame's scan-out.
    fn record_card(&self, cb: vk::CommandBuffer, si: usize, e: &card::Encoded) {
        let card = self.card.as_ref().expect("the card exists once the slots do");
        let s = &self.slots[si];
        let cp = &self.card_pass;
        let device = &self.device;
        let (transfer, fragment) = (vk::PipelineStageFlags::TRANSFER, vk::PipelineStageFlags::FRAGMENT_SHADER);
        let (dst, read) = (vk::ImageLayout::TRANSFER_DST_OPTIMAL, vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL);
        // Copies frame-buffer bytes into an image the shaders read, between two layout transitions.
        let upload = |image: vk::Image, layers: u32, old: vk::ImageLayout, regions: &[vk::BufferImageCopy]| {
            let range = vk::ImageSubresourceRange { aspect_mask: vk::ImageAspectFlags::COLOR, base_mip_level: 0, level_count: 1, base_array_layer: 0, layer_count: layers };
            let barrier = |old: vk::ImageLayout, new: vk::ImageLayout, src: vk::AccessFlags, dst: vk::AccessFlags| {
                [vk::ImageMemoryBarrier::default()
                    .src_access_mask(src)
                    .dst_access_mask(dst)
                    .old_layout(old)
                    .new_layout(new)
                    .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                    .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                    .image(image)
                    .subresource_range(range)]
            };
            // SAFETY: recorded into the slot's command buffer outside any render pass; the regions lie
            // inside the frame buffer and the image (`write_frame` grew them).
            unsafe {
                device.cmd_pipeline_barrier(cb, fragment, transfer, vk::DependencyFlags::empty(), &[], &[], &barrier(old, dst, vk::AccessFlags::SHADER_READ, vk::AccessFlags::TRANSFER_WRITE));
                device.cmd_copy_buffer_to_image(cb, s.staging, image, dst, regions);
                device.cmd_pipeline_barrier(cb, transfer, fragment, vk::DependencyFlags::empty(), &[], &[], &barrier(dst, read, vk::AccessFlags::TRANSFER_WRITE, vk::AccessFlags::SHADER_READ));
            }
        };
        let layers = |layer: u32| vk::ImageSubresourceLayers { aspect_mask: vk::ImageAspectFlags::COLOR, mip_level: 0, base_array_layer: layer, layer_count: 1 };
        if !e.uploads.is_empty() {
            let regions: Vec<vk::BufferImageCopy> = e
                .uploads
                .iter()
                .flat_map(|&(base, at, len)| card::store_regions(base, at, len))
                .map(|r| {
                    vk::BufferImageCopy::default()
                        .buffer_offset(r.at)
                        .image_subresource(layers(r.layer))
                        .image_offset(vk::Offset3D { x: r.x as i32, y: r.y as i32, z: 0 })
                        .image_extent(vk::Extent3D { width: r.w, height: r.h, depth: 1 })
                })
                .collect();
            upload(card.store.image, card.store.layers, read, &regions);
        }
        if card.palette_bytes != Some(e.palette) {
            let region = vk::BufferImageCopy::default().buffer_offset(e.palette_at).image_subresource(layers(0)).image_extent(vk::Extent3D { width: PALETTE_COLUMNS as u32, height: 1, depth: 1 });
            // The whole palette is rewritten: its old contents (none, the first time) are not kept.
            upload(card.palette.image, 1, vk::ImageLayout::UNDEFINED, &[region]);
        }
        let extent = card.frame.extent;
        // Alpha is the protected bit (`card::Pipe`): clear.
        let key = [e.palette[0] as f32 / 255.0, e.palette[1] as f32 / 255.0, e.palette[2] as f32 / 255.0, 0.0];
        let clear_values = [vk::ClearValue { color: vk::ClearColorValue { float32: key } }];
        let rp = vk::RenderPassBeginInfo::default().render_pass(cp.render_pass).framebuffer(card.frame_fb).render_area(vk::Rect2D { offset: vk::Offset2D { x: 0, y: 0 }, extent }).clear_values(&clear_values);
        let push = CardPush { scale: [2.0 / extent.width as f32, 2.0 / extent.height as f32], shift: self.mode_dims.3.trailing_zeros() };
        // SAFETY: recorded into the slot's command buffer; every handle is live, the set matches the
        // pipelines' layout, the instance buffer holds `e.words`, and `CardPush` is plain `repr(C)` data
        // read for upload only.
        unsafe {
            device.cmd_begin_render_pass(cb, &rp, vk::SubpassContents::INLINE);
            let viewport = vk::Viewport { x: 0.0, y: 0.0, width: extent.width as f32, height: extent.height as f32, min_depth: 0.0, max_depth: 1.0 };
            device.cmd_set_viewport(cb, 0, &[viewport]);
            device.cmd_set_scissor(cb, 0, &[vk::Rect2D { offset: vk::Offset2D { x: 0, y: 0 }, extent }]);
            device.cmd_bind_descriptor_sets(cb, vk::PipelineBindPoint::GRAPHICS, cp.layout, 0, &[s.sets.card], &[]);
            let bytes = std::slice::from_raw_parts((&push as *const CardPush).cast::<u8>(), std::mem::size_of::<CardPush>());
            device.cmd_push_constants(cb, cp.layout, vk::ShaderStageFlags::VERTEX | vk::ShaderStageFlags::FRAGMENT, 0, bytes);
            device.cmd_bind_vertex_buffers(cb, 0, &[s.staging], &[0]);
            for run in &e.runs {
                device.cmd_bind_pipeline(cb, vk::PipelineBindPoint::GRAPHICS, cp.pipes[run.pipe as usize]);
                device.cmd_draw(cb, 4, run.count, 0, run.first);
            }
            device.cmd_end_render_pass(cb);
        }
    }

    /// A full-screen pass: bind, viewport/scissor, descriptors, optional push constants, one triangle.
    #[allow(clippy::too_many_arguments)]
    fn draw_pass(&self, cb: vk::CommandBuffer, pass: &Pass, render_pass: vk::RenderPass, fb: vk::Framebuffer, extent: vk::Extent2D, sets: &[vk::DescriptorSet], push: Option<&[u8]>, clear: bool) {
        self.draw_pass_in(cb, pass, render_pass, fb, extent, None, sets, push, clear);
    }

    /// As `draw_pass`, the triangle covering `view` only (origin and size in pixels: the pixels whose
    /// centres lie inside), or the whole target.
    #[allow(clippy::too_many_arguments)]
    fn draw_pass_in(&self, cb: vk::CommandBuffer, pass: &Pass, render_pass: vk::RenderPass, fb: vk::Framebuffer, extent: vk::Extent2D, view: Option<([f32; 2], [f32; 2])>, sets: &[vk::DescriptorSet], push: Option<&[u8]>, clear: bool) {
        let (origin, size) = view.unwrap_or(([0.0; 2], [extent.width as f32, extent.height as f32]));
        // Pixel i is inside when its centre is: origin <= i + 0.5 < origin + size.
        let first = [(origin[0] - 0.5).ceil().max(0.0), (origin[1] - 0.5).ceil().max(0.0)];
        let end = [(origin[0] + size[0] - 0.5).ceil().min(extent.width as f32), (origin[1] + size[1] - 0.5).ceil().min(extent.height as f32)];
        let scissor = vk::Rect2D {
            offset: vk::Offset2D { x: first[0] as i32, y: first[1] as i32 },
            extent: vk::Extent2D { width: (end[0] - first[0]).max(0.0) as u32, height: (end[1] - first[1]).max(0.0) as u32 },
        };
        let clear_values = [vk::ClearValue { color: vk::ClearColorValue { float32: [0.0, 0.0, 0.0, 1.0] } }];
        let mut rp = vk::RenderPassBeginInfo::default().render_pass(render_pass).framebuffer(fb).render_area(vk::Rect2D { offset: vk::Offset2D { x: 0, y: 0 }, extent });
        if clear {
            rp = rp.clear_values(&clear_values);
        }
        // SAFETY: recorded into the slot's command buffer between begin and end; every handle is live.
        unsafe {
            self.device.cmd_begin_render_pass(cb, &rp, vk::SubpassContents::INLINE);
            self.device.cmd_bind_pipeline(cb, vk::PipelineBindPoint::GRAPHICS, pass.pipeline);
            let viewport = vk::Viewport { x: origin[0], y: origin[1], width: size[0], height: size[1], min_depth: 0.0, max_depth: 1.0 };
            self.device.cmd_set_viewport(cb, 0, &[viewport]);
            self.device.cmd_set_scissor(cb, 0, &[scissor]);
            self.device.cmd_bind_descriptor_sets(cb, vk::PipelineBindPoint::GRAPHICS, pass.layout, 0, sets, &[]);
            if let Some(bytes) = push {
                self.device.cmd_push_constants(cb, pass.layout, vk::ShaderStageFlags::FRAGMENT, 0, bytes);
            }
            self.device.cmd_draw(cb, 3, 1, 0, 0);
            self.device.cmd_end_render_pass(cb);
        }
    }

    fn record(&mut self, si: usize, image_index: u32, picture: ([f32; 2], [f32; 2]), tables: (LutKey, Option<MaskKey>), route: (bool, bool), execute: Option<&card::Encoded>) -> Result<(), CrtError> {
        let (origin, size) = picture;
        let (lut_key, mask_key) = tables;
        let (plain, wide) = route;
        let target = self.target.as_ref().unwrap();
        let extent = target.extent;
        let framebuffer = target.framebuffers[image_index as usize];
        let target_image = target.images[image_index as usize];
        let headless = self.swapchain_loader.is_none();
        let (h, ow) = (self.mode_dims.1, self.mode_dims.2);
        let cb = self.slots[si].command_buffer;
        let device = &self.device;
        // SAFETY: the command buffer is idle (its fence was waited on) and every handle is live.
        unsafe {
            device.reset_command_buffer(cb, vk::CommandBufferResetFlags::empty()).at("reset_command_buffer")?;
            let begin = vk::CommandBufferBeginInfo::default().flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT);
            device.begin_command_buffer(cb, &begin).at("begin_command_buffer")?;
        }
        // Timestamps: one before the card, one after it and one after each pass of the tier.
        let pool = self.timestamps.as_ref().map(|t| t.pool);
        let mut stamps = 0u32;
        let mut stamp = |device: &ash::Device| {
            if let Some(pool) = pool {
                // SAFETY: one of the slot's queries, reset below before the first is written.
                unsafe { device.cmd_write_timestamp(cb, vk::PipelineStageFlags::BOTTOM_OF_PIPE, pool, si as u32 * STAMPS + stamps) };
                stamps += 1;
            }
        };
        if let Some(pool) = pool {
            // SAFETY: the slot's queries are not in use (its fence was waited on).
            unsafe { device.cmd_reset_query_pool(cb, pool, si as u32 * STAMPS, STAMPS) };
        }
        stamp(device);
        if let Some(e) = execute {
            self.record_card(cb, si, e);
        }
        stamp(device);
        let s = &self.slots[si];
        let mut names = CRT_PASS_NAMES;
        match self.live {
            Tier::Monitor => {
                let host = self.monitor_host.as_mut().expect("the monitor exists in the Monitor tier");
                let mut marks = monitor::Stamps::new(pool, si as u32 * STAMPS + stamps, STAMPS.saturating_sub(stamps));
                host.crt.record(&host.shared, cb, si, self.output.render_pass, framebuffer, extent, &mut marks);
                stamps += marks.written;
                names = marks.names;
            }
            Tier::Off => {
                names[0] = "off";
                let push = OffPush { picture_origin: origin, picture_size: size, scan: [ow as f32, h as f32], white: self.hdr_white_nits / 10_000.0 };
                // SAFETY: `OffPush` is plain `repr(C)` data read for upload only.
                let bytes = unsafe { std::slice::from_raw_parts((&push as *const OffPush).cast::<u8>(), std::mem::size_of::<OffPush>()) };
                self.draw_pass(cb, &self.output.off, self.output.render_pass, framebuffer, extent, &[s.sets.off], Some(bytes), true);
                stamp(device);
            }
            Tier::Crt => {
                let sized = s.sized.as_ref().expect("sized resources exist in the Crt tier");
                let glow_extent = sized.glow_a.extent;
                let g = s.sets.globals;
                // The tables first (their rare frames count as the decode pass's): the beam's weights when
                // the picture or the spot they were drawn for has changed, the sRGB code table once.
                if sized.lut_key != Some(lut_key) {
                    self.draw_pass(cb, &self.pipelines.beam_lut, self.offscreen_pass, sized.lut_fb, sized.lut.extent, &[g], None, false);
                }
                if let (false, Some((tone, tone_fb))) = (self.tone_drawn, &self.tone) {
                    self.draw_pass(cb, &self.pipelines.tone_lut, self.offscreen_pass, *tone_fb, tone.extent, &[g], None, false);
                }
                if let (Some(key), Some((mask, mask_fb))) = (mask_key, &self.mask)
                    && self.mask_key != Some(key)
                {
                    self.draw_pass(cb, &self.pipelines.mask_lut, self.offscreen_pass, *mask_fb, mask.extent, &[g], None, false);
                }
                let decode = if wide { &self.pipelines.decode_wide } else { &self.pipelines.decode };
                self.draw_pass(cb, decode, self.offscreen_pass, sized.video_fb, sized.video.extent, &[g, s.sets.decode], None, false);
                stamp(device);
                let h_dir: [f32; 2] = [1.0, 0.0];
                let v_dir: [f32; 2] = [0.0, 1.0];
                // SAFETY: plain f32 pairs read for upload only.
                let (hb, vb) = unsafe { (std::slice::from_raw_parts(h_dir.as_ptr().cast::<u8>(), 8), std::slice::from_raw_parts(v_dir.as_ptr().cast::<u8>(), 8)) };
                self.draw_pass(cb, &self.pipelines.downsample, self.offscreen_pass, sized.glow_a_fb, glow_extent, &[g, s.sets.downsample], None, false);
                stamp(device);
                self.draw_pass(cb, &self.pipelines.blur, self.offscreen_pass, sized.glow_b_fb, glow_extent, &[g, s.sets.blur_h], Some(hb), false);
                stamp(device);
                self.draw_pass(cb, &self.pipelines.blur, self.offscreen_pass, sized.glow_a_fb, glow_extent, &[g, s.sets.blur_v], Some(vb), false);
                stamp(device);
                // A flat tube without a mask: the beam writes the output's code (the HDR10 variant where
                // the output is), and the field is stretched over the picture without arithmetic per
                // window pixel. With the mask or the curvature on, the beam writes the guns' light and the
                // composite pass does the mask, the colours and the output's curve per window pixel.
                let beam = match (plain, self.output.hdr) {
                    (false, _) => &self.pipelines.beam_light,
                    (true, true) => &self.pipelines.beam_hdr,
                    (true, false) => &self.pipelines.beam,
                };
                self.draw_pass(cb, beam, self.offscreen_pass, sized.field_fb, sized.field.extent, &[g, s.sets.beam], None, false);
                stamp(device);
                if plain {
                    self.draw_pass_in(cb, &self.output.show, self.output.render_pass, framebuffer, extent, Some((origin, size)), &[g, s.sets.composite], None, true);
                } else {
                    self.draw_pass(cb, &self.output.composite, self.output.render_pass, framebuffer, extent, &[g, s.sets.composite], None, true);
                }
                stamp(device);
            }
        }
        let timed = (stamps.saturating_sub(2) as u8, execute.is_some() && stamps > 0);
        (self.slots[si].timed_passes, self.slots[si].timed_card) = timed;
        self.slots[si].timed_names = names;
        if self.live == Tier::Crt
            && let Some(sized) = self.slots[si].sized.as_mut()
        {
            sized.lut_key = Some(lut_key);
            self.tone_drawn = true;
            if mask_key.is_some() {
                self.mask_key = mask_key;
            }
        }
        // SAFETY: as above; the readback buffer is created on demand and outlives its use.
        unsafe {
            if headless {
                let bytes = (extent.width * extent.height * 4) as usize;
                if self.readback.is_none_or(|(_, _, size)| size < bytes) {
                    if let Some((buffer, memory, _)) = self.readback.take() {
                        device.destroy_buffer(buffer, None);
                        device.free_memory(memory, None);
                    }
                    let (buffer, memory) = self.create_buffer(bytes, vk::BufferUsageFlags::TRANSFER_DST, vk::MemoryPropertyFlags::HOST_VISIBLE | vk::MemoryPropertyFlags::HOST_COHERENT)?;
                    self.readback = Some((buffer, memory, bytes));
                }
                let (buffer, _, _) = self.readback.unwrap();
                let region = vk::BufferImageCopy::default().image_subresource(COLOR_LAYERS).image_extent(vk::Extent3D { width: extent.width, height: extent.height, depth: 1 });
                device.cmd_copy_image_to_buffer(cb, target_image, vk::ImageLayout::TRANSFER_SRC_OPTIMAL, buffer, &[region]);
                let host = vk::BufferMemoryBarrier::default()
                    .src_access_mask(vk::AccessFlags::TRANSFER_WRITE)
                    .dst_access_mask(vk::AccessFlags::HOST_READ)
                    .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                    .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                    .buffer(buffer)
                    .size(vk::WHOLE_SIZE);
                device.cmd_pipeline_barrier(cb, vk::PipelineStageFlags::TRANSFER, vk::PipelineStageFlags::HOST, vk::DependencyFlags::empty(), &[], &[host], &[]);
            }
            device.end_command_buffer(cb).at("end_command_buffer")?;
        }
        Ok(())
    }

    /// The last rendered image as RGBA8 (headless, eight-bit outputs).
    pub fn read_back(&mut self) -> Result<Vec<u8>, CrtError> {
        let mut out = self.read_target()?;
        match self.target.as_ref().unwrap().format {
            vk::Format::B8G8R8A8_UNORM => out.chunks_exact_mut(4).for_each(|p| p.swap(0, 2)),
            vk::Format::R8G8B8A8_UNORM => {}
            _ => return Err(CrtError::Unsupported("read_back reads eight-bit RGBA or BGRA targets only")),
        }
        Ok(out)
    }

    /// The last rendered image of a headless HDR10 presenter: the ten-bit PQ codes of R, G and B.
    pub fn read_back_hdr10(&mut self) -> Result<Vec<[u16; 3]>, CrtError> {
        let out = self.read_target()?;
        if self.target.as_ref().unwrap().format != HDR_FORMAT {
            return Err(CrtError::Unsupported("read_back_hdr10 reads the HDR10 target only"));
        }
        let code = |p: &[u8]| {
            let v = u32::from_le_bytes([p[0], p[1], p[2], p[3]]);
            [(v & 0x3FF) as u16, (v >> 10 & 0x3FF) as u16, (v >> 20 & 0x3FF) as u16]
        };
        Ok(out.chunks_exact(4).map(code).collect())
    }

    /// The target's texels as they lie in memory, four bytes each.
    fn read_target(&mut self) -> Result<Vec<u8>, CrtError> {
        if self.swapchain_loader.is_some() {
            return Err(CrtError::Headless("read_back needs a headless presenter"));
        }
        let (_, memory, size) = self.readback.ok_or(CrtError::Headless("nothing rendered yet"))?;
        let extent = self.target.as_ref().unwrap().extent;
        let bytes = (extent.width * extent.height * 4) as usize;
        // SAFETY: the readback memory is host-visible, the copy into it has completed (the headless
        // present waited on its fence), and it is unmapped before returning.
        unsafe {
            self.device.device_wait_idle().at("device_wait_idle")?;
            let ptr = self.device.map_memory(memory, 0, size as u64, vk::MemoryMapFlags::empty()).at("map_memory(readback)")? as *const u8;
            let out = std::slice::from_raw_parts(ptr, bytes).to_vec();
            self.device.unmap_memory(memory);
            Ok(out)
        }
    }

    /// Renders the card's current picture at `size` through the live tier and monitor settings into an
    /// offscreen image and reads it back as RGBA8 (the window's screenshot; sRGB also when the window
    /// shows HDR10).
    pub fn capture(&mut self, size: (u32, u32)) -> Result<Vec<u8>, CrtError> {
        if self.capture.is_none() {
            let saved = self.size;
            self.resize(size);
            let out = self.present(None).and_then(|_| self.read_back());
            self.resize(saved);
            return out;
        }
        // SAFETY: wait before borrowing the slots for an offscreen render.
        unsafe { self.device.device_wait_idle() }.at("device_wait_idle(capture)")?;
        let loader = self.swapchain_loader.take();
        let target = self.target.take();
        let saved = self.size;
        self.size = size;
        std::mem::swap(&mut self.output, self.capture.as_mut().expect("checked above"));
        let out = self.present(None).and_then(|_| self.read_back());
        self.destroy_target();
        std::mem::swap(&mut self.output, self.capture.as_mut().expect("checked above"));
        self.size = saved;
        self.swapchain_loader = loader;
        self.target = target;
        out
    }
}

impl Drop for Gpu {
    fn drop(&mut self) {

        // SAFETY: every handle was created by this instance/device and is destroyed exactly once after
        // the device is idle.
        unsafe {
            let _ = self.device.device_wait_idle();
            self.destroy_monitor();
            self.destroy_slots(false);
            for (table, fb) in self.tone.take().into_iter().chain(self.mask.take()) {
                self.device.destroy_framebuffer(fb, None);
                self.destroy_image(&table);
            }
            self.destroy_target();
            if let Some((buffer, memory, _)) = self.readback.take() {
                self.device.destroy_buffer(buffer, None);
                self.device.free_memory(memory, None);
            }
            let cp = &self.card_pass;
            for &pipe in &cp.pipes {
                self.device.destroy_pipeline(pipe, None);
            }
            self.device.destroy_pipeline_layout(cp.layout, None);
            self.device.destroy_descriptor_set_layout(cp.set_layout, None);
            self.device.destroy_render_pass(cp.render_pass, None);
            destroy_output(&self.device, &self.output);
            if let Some(capture) = &self.capture {
                destroy_output(&self.device, capture);
            }
            if let Some(t) = &self.timestamps {
                self.device.destroy_query_pool(t.pool, None);
            }
            self.device.destroy_descriptor_pool(self.descriptor_pool, None);
            self.device.destroy_command_pool(self.command_pool, None);
            self.device.destroy_sampler(self.nearest, None);
            self.device.destroy_sampler(self.linear, None);
            self.device.destroy_sampler(self.repeat, None);
            for pass in [&self.pipelines.decode, &self.pipelines.decode_wide, &self.pipelines.beam_lut, &self.pipelines.tone_lut, &self.pipelines.mask_lut, &self.pipelines.beam, &self.pipelines.beam_hdr, &self.pipelines.beam_light, &self.pipelines.downsample, &self.pipelines.blur] {
                self.device.destroy_pipeline(pass.pipeline, None);
                self.device.destroy_pipeline_layout(pass.layout, None);
                self.device.destroy_descriptor_set_layout(pass.set_layout, None);
            }
            for pass in [&self.pipelines.off, &self.pipelines.composite] {
                self.device.destroy_pipeline_layout(pass.layout, None);
                self.device.destroy_descriptor_set_layout(pass.set_layout, None);
            }
            self.device.destroy_descriptor_set_layout(self.pipelines.globals_layout, None);
            self.device.destroy_render_pass(self.offscreen_pass, None);
            self.device.destroy_device(None);
            if let Some(loader) = &self.surface_loader
                && self.surface != vk::SurfaceKHR::null()
            {
                loader.destroy_surface(self.surface, None);
            }
            if let Some(v) = &self.validation {
                v.loader.destroy_debug_utils_messenger(v.messenger, None);
            }
            self.instance.destroy_instance(None);
        }
    }
}

/// The instance, the validation messenger, and whether VK_EXT_swapchain_colorspace is enabled (windowed,
/// where the loader has it: the surface may then offer HDR10).
fn create_instance(entry: &ash::Entry, validation: bool, sync_validation: bool, window_extensions: Option<&[String]>) -> Result<(ash::Instance, Option<Validation>, bool), CrtError> {
    // SAFETY: plain queries on a loaded entry.
    let layers_available = unsafe { entry.enumerate_instance_layer_properties() }.at("enumerate_instance_layer_properties")?;
    // SAFETY: as above.
    let extensions_available = unsafe { entry.enumerate_instance_extension_properties(None) }.at("enumerate_instance_extension_properties")?;
    let has_ext = |name: &CStr| extensions_available.iter().any(|e| e.extension_name_as_c_str().is_ok_and(|n| n == name));
    let validation_layer = c"VK_LAYER_KHRONOS_validation";
    let use_validation = validation
        && layers_available.iter().any(|l| l.layer_name_as_c_str().is_ok_and(|n| n == validation_layer))
        && has_ext(ash::ext::debug_utils::NAME);
    let mut extensions: Vec<CString> = window_extensions.unwrap_or(&[]).iter().map(|s| CString::new(s.as_str()).unwrap()).collect();
    if use_validation {
        extensions.push(ash::ext::debug_utils::NAME.to_owned());
    }
    let colorspace = window_extensions.is_some() && has_ext(ash::ext::swapchain_colorspace::NAME);
    if colorspace && !extensions.iter().any(|e| e.as_c_str() == ash::ext::swapchain_colorspace::NAME) {
        extensions.push(ash::ext::swapchain_colorspace::NAME.to_owned());
    }
    // The layer provides VK_EXT_validation_features.
    // SAFETY: a plain query on a loaded entry.
    let layer_extensions = if use_validation { unsafe { entry.enumerate_instance_extension_properties(Some(validation_layer)) }.unwrap_or_default() } else { Vec::new() };
    let use_sync = sync_validation && layer_extensions.iter().any(|e| e.extension_name_as_c_str().is_ok_and(|n| n == ash::ext::validation_features::NAME));
    if use_sync {
        extensions.push(ash::ext::validation_features::NAME.to_owned());
    }
    let mut flags = vk::InstanceCreateFlags::empty();
    if cfg!(target_os = "macos") && has_ext(ash::khr::portability_enumeration::NAME) {
        extensions.push(ash::khr::portability_enumeration::NAME.to_owned());
        flags |= vk::InstanceCreateFlags::ENUMERATE_PORTABILITY_KHR;
    }
    let extension_ptrs: Vec<*const std::ffi::c_char> = extensions.iter().map(|e| e.as_ptr()).collect();
    let layer_ptrs: Vec<*const std::ffi::c_char> = if use_validation { vec![validation_layer.as_ptr()] } else { Vec::new() };
    let app = vk::ApplicationInfo::default()
        .application_name(c"Seven Heavens of Shara")
        .application_version(1)
        .engine_name(c"shara-crt")
        .api_version(vk::make_api_version(0, 1, 1, 0));
    let mut info = vk::InstanceCreateInfo::default().application_info(&app).enabled_extension_names(&extension_ptrs).enabled_layer_names(&layer_ptrs).flags(flags);
    // Synchronization validation: hazards between the executor, the copies and the scan-out are errors.
    let sync = [vk::ValidationFeatureEnableEXT::SYNCHRONIZATION_VALIDATION];
    let mut features = vk::ValidationFeaturesEXT::default().enabled_validation_features(&sync);
    if use_sync {
        info = info.push_next(&mut features);
    }
    // SAFETY: valid create info; the instance is destroyed in `Gpu::drop`.
    let instance = unsafe { entry.create_instance(&info, None) }.at("create_instance")?;
    let validation = if use_validation {
        let loader = ash::ext::debug_utils::Instance::new(entry, &instance);
        let count = Box::new(std::sync::atomic::AtomicU32::new(0));
        let info = vk::DebugUtilsMessengerCreateInfoEXT::default()
            .message_severity(vk::DebugUtilsMessageSeverityFlagsEXT::WARNING | vk::DebugUtilsMessageSeverityFlagsEXT::ERROR)
            .message_type(vk::DebugUtilsMessageTypeFlagsEXT::GENERAL | vk::DebugUtilsMessageTypeFlagsEXT::VALIDATION | vk::DebugUtilsMessageTypeFlagsEXT::PERFORMANCE)
            .pfn_user_callback(Some(debug_callback))
            .user_data(&*count as *const std::sync::atomic::AtomicU32 as *mut c_void);
        // SAFETY: the user data outlives the messenger (both live in `Validation`).
        let messenger = unsafe { loader.create_debug_utils_messenger(&info, None) }.at("create_debug_utils_messenger")?;
        Some(Validation { loader, messenger, count })
    } else {
        None
    };
    Ok((instance, validation, colorspace))
}

fn pick_device(
    instance: &ash::Instance,
    surface_loader: Option<&ash::khr::surface::Instance>,
    surface: vk::SurfaceKHR,
    filter: Option<&str>,
) -> Result<(vk::PhysicalDevice, u32, String), CrtError> {
    // SAFETY: a live instance.
    let devices = unsafe { instance.enumerate_physical_devices() }.at("enumerate_physical_devices")?;
    let mut best: Option<(i32, vk::PhysicalDevice, u32, String)> = None;
    for pd in devices {
        // SAFETY: `pd` came from this instance.
        let props = unsafe { instance.get_physical_device_properties(pd) };
        // SAFETY: as above.
        let families = unsafe { instance.get_physical_device_queue_family_properties(pd) };
        let family = families.iter().enumerate().find_map(|(i, f)| {
            let graphics = f.queue_flags.contains(vk::QueueFlags::GRAPHICS);
            let present = match surface_loader {
                Some(loader) => {
                    // SAFETY: `pd` and `surface` belong to the loader's instance.
                    unsafe { loader.get_physical_device_surface_support(pd, i as u32, surface) }.unwrap_or(false)
                }
                None => true,
            };
            (graphics && present).then_some(i as u32)
        });
        let Some(family) = family else { continue };
        let name = props.device_name_as_c_str().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let mut score = match props.device_type {
            vk::PhysicalDeviceType::DISCRETE_GPU => 3,
            vk::PhysicalDeviceType::INTEGRATED_GPU => 2,
            vk::PhysicalDeviceType::VIRTUAL_GPU => 1,
            _ => 0,
        };
        if filter.is_some_and(|f| name.to_lowercase().contains(&f.to_lowercase())) {
            score += 10;
        }
        if best.as_ref().is_none_or(|b| score > b.0) {
            best = Some((score, pd, family, name));
        }
    }
    best.map(|(_, pd, family, name)| (pd, family, name)).ok_or(CrtError::NoSuitableDevice)
}

/// The device, and whether it has VK_EXT_hdr_metadata enabled (windowed, where the device has it).
fn create_device(instance: &ash::Instance, physical: vk::PhysicalDevice, queue_family: u32, windowed: bool) -> Result<(ash::Device, bool), CrtError> {
    // SAFETY: `physical` came from this instance.
    let available = unsafe { instance.enumerate_device_extension_properties(physical) }.at("enumerate_device_extension_properties")?;
    let has = |name: &CStr| available.iter().any(|e| e.extension_name_as_c_str().is_ok_and(|n| n == name));
    let mut extensions: Vec<*const std::ffi::c_char> = Vec::new();
    if windowed {
        if !has(ash::khr::swapchain::NAME) {
            return Err(CrtError::Unsupported("VK_KHR_swapchain"));
        }
        extensions.push(ash::khr::swapchain::NAME.as_ptr());
    }
    let hdr_metadata = windowed && has(ash::ext::hdr_metadata::NAME);
    if hdr_metadata {
        extensions.push(ash::ext::hdr_metadata::NAME.as_ptr());
    }
    if has(ash::khr::portability_subset::NAME) {
        extensions.push(ash::khr::portability_subset::NAME.as_ptr());
    }
    let priorities = [1.0f32];
    let queue = [vk::DeviceQueueCreateInfo::default().queue_family_index(queue_family).queue_priorities(&priorities)];
    let info = vk::DeviceCreateInfo::default().queue_create_infos(&queue).enabled_extension_names(&extensions);
    // SAFETY: valid create info; destroyed in `Gpu::drop`.
    let device = unsafe { instance.create_device(physical, &info, None) }.at("create_device")?;
    Ok((device, hdr_metadata))
}

/// The surface's format, its colour space and whether that is HDR10. The same rule on every device: HDR10
/// (ten bits a channel in 32, BT.2020 on the PQ curve) where the surface offers it and `allow_hdr`,
/// else eight-bit sRGB.
fn pick_surface_format(loader: &ash::khr::surface::Instance, physical: vk::PhysicalDevice, surface: vk::SurfaceKHR, allow_hdr: bool) -> Result<(vk::Format, vk::ColorSpaceKHR, bool), CrtError> {
    // SAFETY: the surface belongs to the loader's instance.
    let formats = unsafe { loader.get_physical_device_surface_formats(physical, surface) }.at("get_physical_device_surface_formats")?;
    let offered = |format: vk::Format, space: vk::ColorSpaceKHR| formats.iter().any(|f| f.format == format && f.color_space == space);
    let hdr10 = vk::ColorSpaceKHR::HDR10_ST2084_EXT;
    if allow_hdr && let Some(format) = [HDR_FORMAT, vk::Format::A2R10G10B10_UNORM_PACK32].into_iter().find(|&w| offered(w, hdr10)) {
        return Ok((format, hdr10, true));
    }
    // Eight-bit UNORM in the sRGB colour space: the shaders write encoded bytes themselves, and
    // `read_back` (the screenshot) reads these two layouts only.
    let srgb = vk::ColorSpaceKHR::SRGB_NONLINEAR;
    [vk::Format::B8G8R8A8_UNORM, vk::Format::R8G8B8A8_UNORM]
        .into_iter()
        .find(|&w| offered(w, srgb))
        .map(|format| (format, srgb, false))
        .ok_or(CrtError::Unsupported("the surface offers no eight-bit UNORM RGBA or BGRA format in sRGB"))
}

/// The screenshot's output for a window showing `picked`: the window's own eight-bit format, or RGBA8
/// when the window shows HDR10.
fn capture_format(picked: (vk::Format, vk::ColorSpaceKHR, bool)) -> (vk::Format, vk::ColorSpaceKHR, bool) {
    (if picked.2 { vk::Format::R8G8B8A8_UNORM } else { picked.0 }, vk::ColorSpaceKHR::SRGB_NONLINEAR, false)
}

/// An output of `picked`'s format: its render pass (`windowed`: ends presentable, else readable) and the
/// two pipelines that write it.
fn create_output(device: &ash::Device, p: &Pipelines, picked: (vk::Format, vk::ColorSpaceKHR, bool), windowed: bool) -> Result<Output, CrtError> {
    let (format, color_space, hdr) = picked;
    let render_pass = create_target_pass(device, format, windowed)?;
    let vert = shader_module(device, VERT_SPV, "create_shader_module(vert)")?;
    let (off_frag, composite_frag) = if hdr { (OFF_HDR_FRAG_SPV, COMPOSITE_HDR_FRAG_SPV) } else { (OFF_FRAG_SPV, COMPOSITE_FRAG_SPV) };
    let off = create_pipeline(device, vert, off_frag, p.off.layout, render_pass);
    let composite = create_pipeline(device, vert, composite_frag, p.composite.layout, render_pass);
    let show = create_pipeline(device, vert, SHOW_FRAG_SPV, p.composite.layout, render_pass);
    // SAFETY: the module is not needed once the pipelines exist (or failed).
    unsafe { device.destroy_shader_module(vert, None) };
    Ok(Output {
        format,
        color_space,
        hdr,
        render_pass,
        off: Pass { set_layout: p.off.set_layout, layout: p.off.layout, pipeline: off? },
        composite: Pass { set_layout: p.composite.set_layout, layout: p.composite.layout, pipeline: composite? },
        show: Pass { set_layout: p.composite.set_layout, layout: p.composite.layout, pipeline: show? },
    })
}

/// Destroys an output's pass and pipelines (its layouts belong to `Pipelines`). The device must be idle.
fn destroy_output(device: &ash::Device, output: &Output) {
    // SAFETY: created by `create_output` on this device and no longer in use.
    unsafe {
        device.destroy_pipeline(output.off.pipeline, None);
        device.destroy_pipeline(output.composite.pipeline, None);
        device.destroy_pipeline(output.show.pipeline, None);
        device.destroy_render_pass(output.render_pass, None);
    }
}

/// The pass that writes the window (or the headless image): cleared, then presented or copied out.
fn create_target_pass(device: &ash::Device, format: vk::Format, windowed: bool) -> Result<vk::RenderPass, CrtError> {
    let attachment = [vk::AttachmentDescription::default()
        .format(format)
        .samples(vk::SampleCountFlags::TYPE_1)
        .load_op(vk::AttachmentLoadOp::CLEAR)
        .store_op(vk::AttachmentStoreOp::STORE)
        .stencil_load_op(vk::AttachmentLoadOp::DONT_CARE)
        .stencil_store_op(vk::AttachmentStoreOp::DONT_CARE)
        .initial_layout(vk::ImageLayout::UNDEFINED)
        .final_layout(if windowed { vk::ImageLayout::PRESENT_SRC_KHR } else { vk::ImageLayout::TRANSFER_SRC_OPTIMAL })];
    let color_ref = [vk::AttachmentReference { attachment: 0, layout: vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL }];
    let subpass = [vk::SubpassDescription::default().pipeline_bind_point(vk::PipelineBindPoint::GRAPHICS).color_attachments(&color_ref)];
    let into = vk::SubpassDependency::default()
        .src_subpass(vk::SUBPASS_EXTERNAL)
        .dst_subpass(0)
        .src_stage_mask(vk::PipelineStageFlags::COLOR_ATTACHMENT_OUTPUT)
        .dst_stage_mask(vk::PipelineStageFlags::COLOR_ATTACHMENT_OUTPUT)
        .src_access_mask(vk::AccessFlags::empty())
        .dst_access_mask(vk::AccessFlags::COLOR_ATTACHMENT_WRITE);
    // Offscreen, the picture is copied out after the pass: the copy waits for the writes and the final
    // layout transition.
    let out_of = vk::SubpassDependency::default()
        .src_subpass(0)
        .dst_subpass(vk::SUBPASS_EXTERNAL)
        .src_stage_mask(vk::PipelineStageFlags::COLOR_ATTACHMENT_OUTPUT)
        .dst_stage_mask(vk::PipelineStageFlags::TRANSFER)
        .src_access_mask(vk::AccessFlags::COLOR_ATTACHMENT_WRITE)
        .dst_access_mask(vk::AccessFlags::TRANSFER_READ);
    // Every target pass has both dependencies: a pipeline is compatible only with identical ones (the
    // window's pass and the capture pass share the pipelines).
    let dependencies = [into, out_of];
    let info = vk::RenderPassCreateInfo::default().attachments(&attachment).subpasses(&subpass).dependencies(&dependencies);
    // SAFETY: valid create info.
    unsafe { device.create_render_pass(&info, None) }.at("create_render_pass(target)")
}

/// The pass that writes an intermediate read by a later fragment shader.
fn create_offscreen_pass(device: &ash::Device) -> Result<vk::RenderPass, CrtError> { create_sampled_pass(device, INTERMEDIATE_FORMAT, vk::AttachmentLoadOp::DONT_CARE) }

/// A pass that writes an image of `format` (cleared or not, `load`) that later fragment shaders read.
fn create_sampled_pass(device: &ash::Device, format: vk::Format, load: vk::AttachmentLoadOp) -> Result<vk::RenderPass, CrtError> {
    let attachment = [vk::AttachmentDescription::default()
        .format(format)
        .samples(vk::SampleCountFlags::TYPE_1)
        .load_op(load)
        .store_op(vk::AttachmentStoreOp::STORE)
        .stencil_load_op(vk::AttachmentLoadOp::DONT_CARE)
        .stencil_store_op(vk::AttachmentStoreOp::DONT_CARE)
        .initial_layout(vk::ImageLayout::UNDEFINED)
        .final_layout(vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL)];
    let color_ref = [vk::AttachmentReference { attachment: 0, layout: vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL }];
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
    unsafe { device.create_render_pass(&info, None) }.at("create_render_pass(offscreen)")
}

pub(crate) fn shader_module(device: &ash::Device, spv: &[u8], at: &'static str) -> Result<vk::ShaderModule, CrtError> {
    let words = ash::util::read_spv(&mut std::io::Cursor::new(spv)).map_err(|_| CrtError::Unsupported("malformed SPIR-V"))?;
    let info = vk::ShaderModuleCreateInfo::default().code(&words);
    // SAFETY: valid SPIR-V words.
    unsafe { device.create_shader_module(&info, None) }.at(at)
}

fn set_layout(device: &ash::Device, types: &[vk::DescriptorType]) -> Result<vk::DescriptorSetLayout, CrtError> {
    let bindings: Vec<vk::DescriptorSetLayoutBinding> = types
        .iter()
        .enumerate()
        .map(|(b, &ty)| vk::DescriptorSetLayoutBinding::default().binding(b as u32).descriptor_type(ty).descriptor_count(1).stage_flags(vk::ShaderStageFlags::FRAGMENT))
        .collect();
    let info = vk::DescriptorSetLayoutCreateInfo::default().bindings(&bindings);
    // SAFETY: valid create info.
    unsafe { device.create_descriptor_set_layout(&info, None) }.at("create_descriptor_set_layout")
}

/// One full-screen pipeline: the shared vertex shader, `frag`, the descriptor set layouts (set 0 the
/// globals unless `globals` is `None`, then the pass's own bindings) and an optional push-constant range.
#[allow(clippy::too_many_arguments)]
fn create_pass(device: &ash::Device, vert: vk::ShaderModule, frag: &[u8], render_pass: vk::RenderPass, globals: Option<vk::DescriptorSetLayout>, bindings: &[vk::DescriptorType], push_bytes: u32) -> Result<Pass, CrtError> {
    let PassLayout { set_layout, layout } = create_pass_layout(device, globals, bindings, push_bytes)?;
    let pipeline = create_pipeline(device, vert, frag, layout, render_pass)?;
    Ok(Pass { set_layout, layout, pipeline })
}

/// A pass's own descriptor set layout and its pipeline layout (set 0 the globals unless `globals` is
/// `None`, then the pass's bindings; an optional push-constant range).
fn create_pass_layout(device: &ash::Device, globals: Option<vk::DescriptorSetLayout>, bindings: &[vk::DescriptorType], push_bytes: u32) -> Result<PassLayout, CrtError> {
    let set_layout = set_layout(device, bindings)?;
    let mut layouts = Vec::new();
    if let Some(g) = globals {
        layouts.push(g);
    }
    layouts.push(set_layout);
    let push = [vk::PushConstantRange::default().stage_flags(vk::ShaderStageFlags::FRAGMENT).offset(0).size(push_bytes.max(4))];
    let mut pl_info = vk::PipelineLayoutCreateInfo::default().set_layouts(&layouts);
    if push_bytes > 0 {
        pl_info = pl_info.push_constant_ranges(&push);
    }
    // SAFETY: valid create info on a live device.
    let layout = unsafe { device.create_pipeline_layout(&pl_info, None) }.at("create_pipeline_layout")?;
    Ok(PassLayout { set_layout, layout })
}

/// A full-screen pipeline of `frag` for `render_pass`.
fn create_pipeline(device: &ash::Device, vert: vk::ShaderModule, frag: &[u8], layout: vk::PipelineLayout, render_pass: vk::RenderPass) -> Result<vk::Pipeline, CrtError> {
    // SAFETY: valid create infos on a live device; the fragment module is destroyed after pipeline creation.
    unsafe {
        let frag_module = shader_module(device, frag, "create_shader_module(frag)")?;
        let stages = [
            vk::PipelineShaderStageCreateInfo::default().stage(vk::ShaderStageFlags::VERTEX).module(vert).name(c"main"),
            vk::PipelineShaderStageCreateInfo::default().stage(vk::ShaderStageFlags::FRAGMENT).module(frag_module).name(c"main"),
        ];
        let vertex_input = vk::PipelineVertexInputStateCreateInfo::default();
        let assembly = vk::PipelineInputAssemblyStateCreateInfo::default().topology(vk::PrimitiveTopology::TRIANGLE_LIST);
        let viewport = vk::PipelineViewportStateCreateInfo::default().viewport_count(1).scissor_count(1);
        let raster = vk::PipelineRasterizationStateCreateInfo::default().polygon_mode(vk::PolygonMode::FILL).cull_mode(vk::CullModeFlags::NONE).front_face(vk::FrontFace::COUNTER_CLOCKWISE).line_width(1.0);
        let multisample = vk::PipelineMultisampleStateCreateInfo::default().rasterization_samples(vk::SampleCountFlags::TYPE_1);
        let blend_attachment = [vk::PipelineColorBlendAttachmentState::default().color_write_mask(vk::ColorComponentFlags::RGBA).blend_enable(false)];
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
            .render_pass(render_pass)
            .subpass(0);
        let pipeline = device.create_graphics_pipelines(vk::PipelineCache::null(), &[info], None).map_err(|(_, e)| CrtError::Vk { result: e, at: "create_graphics_pipelines" });
        device.destroy_shader_module(frag_module, None);
        Ok(pipeline?[0])
    }
}

fn create_pipelines(device: &ash::Device, offscreen_pass: vk::RenderPass) -> Result<Pipelines, CrtError> {
    let globals_binding = [vk::DescriptorSetLayoutBinding::default().binding(0).descriptor_type(vk::DescriptorType::UNIFORM_BUFFER).descriptor_count(1).stage_flags(vk::ShaderStageFlags::FRAGMENT)];
    let globals_info = vk::DescriptorSetLayoutCreateInfo::default().bindings(&globals_binding);
    // SAFETY: valid create info; the vertex module is destroyed after every pipeline is built.
    unsafe {
        let globals_layout = device.create_descriptor_set_layout(&globals_info, None).at("create_descriptor_set_layout(globals)")?;
        let vert = shader_module(device, VERT_SPV, "create_shader_module(vert)")?;
        let tex = vk::DescriptorType::COMBINED_IMAGE_SAMPLER;
        let off = create_pass_layout(device, None, &[tex], std::mem::size_of::<OffPush>() as u32)?;
        let decode = create_pass(device, vert, DECODE_FRAG_SPV, offscreen_pass, Some(globals_layout), &[tex], 0)?;
        let decode_wide = create_pass(device, vert, DECODE_WIDE_FRAG_SPV, offscreen_pass, Some(globals_layout), &[tex], 0)?;
        let beam_lut = create_pass(device, vert, BEAM_LUT_FRAG_SPV, offscreen_pass, Some(globals_layout), &[], 0)?;
        let tone_lut = create_pass(device, vert, TONE_LUT_FRAG_SPV, offscreen_pass, Some(globals_layout), &[], 0)?;
        let mask_lut = create_pass(device, vert, MASK_LUT_FRAG_SPV, offscreen_pass, Some(globals_layout), &[], 0)?;
        let beam = create_pass(device, vert, BEAM_FRAG_SPV, offscreen_pass, Some(globals_layout), &[tex; 4], 0)?;
        let beam_hdr = create_pass(device, vert, BEAM_HDR_FRAG_SPV, offscreen_pass, Some(globals_layout), &[tex; 4], 0)?;
        let beam_light = create_pass(device, vert, BEAM_LIGHT_FRAG_SPV, offscreen_pass, Some(globals_layout), &[tex; 4], 0)?;
        let downsample = create_pass(device, vert, DOWNSAMPLE_FRAG_SPV, offscreen_pass, Some(globals_layout), &[tex], 0)?;
        let blur = create_pass(device, vert, BLUR_FRAG_SPV, offscreen_pass, Some(globals_layout), &[tex], 8)?;
        let composite = create_pass_layout(device, Some(globals_layout), &[tex; 2], 0)?;
        device.destroy_shader_module(vert, None);
        Ok(Pipelines { globals_layout, off, decode, decode_wide, beam_lut, tone_lut, mask_lut, beam, beam_hdr, beam_light, downsample, blur, composite })
    }
}

fn create_sampler(device: &ash::Device, filter: vk::Filter, address: vk::SamplerAddressMode) -> Result<vk::Sampler, CrtError> {
    let info = vk::SamplerCreateInfo::default()
        .mag_filter(filter)
        .min_filter(filter)
        .mipmap_mode(vk::SamplerMipmapMode::NEAREST)
        .address_mode_u(address)
        .address_mode_v(address)
        .address_mode_w(address);
    // SAFETY: valid create info.
    unsafe { device.create_sampler(&info, None) }.at("create_sampler")
}

/// The card's pass and pipelines (`shaders/card.vert`, `card.frag`): a triangle strip per instance, the
/// instance a command's sixteen words; Replace writes the colour, Blend mixes it over the frame by its
/// alpha. The frame's own alpha is each pixel's protected bit: only Set writes it (1), and Respect mixes
/// its colour in by one minus it, so protected pixels keep theirs.
fn create_card_pass(device: &ash::Device) -> Result<CardPass, CrtError> {
    let render_pass = create_sampled_pass(device, CARD_FORMAT, vk::AttachmentLoadOp::CLEAR)?;
    let set_layout = set_layout(device, &[vk::DescriptorType::COMBINED_IMAGE_SAMPLER; 2])?;
    let layouts = [set_layout];
    let stages_of_push = vk::ShaderStageFlags::VERTEX | vk::ShaderStageFlags::FRAGMENT;
    let push = [vk::PushConstantRange::default().stage_flags(stages_of_push).offset(0).size(std::mem::size_of::<CardPush>() as u32)];
    let pl_info = vk::PipelineLayoutCreateInfo::default().set_layouts(&layouts).push_constant_ranges(&push);
    // SAFETY: valid create infos on a live device; the modules are destroyed after the pipelines are built.
    unsafe {
        let layout = device.create_pipeline_layout(&pl_info, None).at("create_pipeline_layout(card)")?;
        let vert = shader_module(device, CARD_VERT_SPV, "create_shader_module(card.vert)")?;
        let frag = shader_module(device, CARD_FRAG_SPV, "create_shader_module(card.frag)")?;
        let stages = [
            vk::PipelineShaderStageCreateInfo::default().stage(vk::ShaderStageFlags::VERTEX).module(vert).name(c"main"),
            vk::PipelineShaderStageCreateInfo::default().stage(vk::ShaderStageFlags::FRAGMENT).module(frag).name(c"main"),
        ];
        let stride = (shara_gsp::op::CMD_WORDS * 4) as u32;
        let bindings = [vk::VertexInputBindingDescription::default().binding(0).stride(stride).input_rate(vk::VertexInputRate::INSTANCE)];
        let attributes: Vec<vk::VertexInputAttributeDescription> =
            (0..4).map(|i| vk::VertexInputAttributeDescription::default().location(i).binding(0).format(vk::Format::R32G32B32A32_UINT).offset(i * 16)).collect();
        let vertex_input = vk::PipelineVertexInputStateCreateInfo::default().vertex_binding_descriptions(&bindings).vertex_attribute_descriptions(&attributes);
        let assembly = vk::PipelineInputAssemblyStateCreateInfo::default().topology(vk::PrimitiveTopology::TRIANGLE_STRIP);
        let viewport = vk::PipelineViewportStateCreateInfo::default().viewport_count(1).scissor_count(1);
        let raster = vk::PipelineRasterizationStateCreateInfo::default().polygon_mode(vk::PolygonMode::FILL).cull_mode(vk::CullModeFlags::NONE).front_face(vk::FrontFace::COUNTER_CLOCKWISE).line_width(1.0);
        let multisample = vk::PipelineMultisampleStateCreateInfo::default().rasterization_samples(vk::SampleCountFlags::TYPE_1);
        let dynamic_states = [vk::DynamicState::VIEWPORT, vk::DynamicState::SCISSOR];
        let dynamic = vk::PipelineDynamicStateCreateInfo::default().dynamic_states(&dynamic_states);
        let pipeline = |pipe: card::Pipe| -> Result<vk::Pipeline, CrtError> {
            let rgb = vk::ColorComponentFlags::R | vk::ColorComponentFlags::G | vk::ColorComponentFlags::B;
            let (mask, blend, src, dst) = match pipe {
                card::Pipe::Replace => (rgb, false, vk::BlendFactor::ONE, vk::BlendFactor::ZERO),
                card::Pipe::Blend => (rgb, true, vk::BlendFactor::SRC_ALPHA, vk::BlendFactor::ONE_MINUS_SRC_ALPHA),
                card::Pipe::Set => (vk::ColorComponentFlags::RGBA, false, vk::BlendFactor::ONE, vk::BlendFactor::ZERO),
                card::Pipe::Respect => (rgb, true, vk::BlendFactor::ONE_MINUS_DST_ALPHA, vk::BlendFactor::DST_ALPHA),
            };
            let attachment = [vk::PipelineColorBlendAttachmentState::default()
                .color_write_mask(mask)
                .blend_enable(blend)
                .src_color_blend_factor(src)
                .dst_color_blend_factor(dst)
                .color_blend_op(vk::BlendOp::ADD)
                .src_alpha_blend_factor(vk::BlendFactor::ONE)
                .dst_alpha_blend_factor(vk::BlendFactor::ONE_MINUS_SRC_ALPHA)
                .alpha_blend_op(vk::BlendOp::ADD)];
            let blend_state = vk::PipelineColorBlendStateCreateInfo::default().attachments(&attachment);
            let info = vk::GraphicsPipelineCreateInfo::default()
                .stages(&stages)
                .vertex_input_state(&vertex_input)
                .input_assembly_state(&assembly)
                .viewport_state(&viewport)
                .rasterization_state(&raster)
                .multisample_state(&multisample)
                .color_blend_state(&blend_state)
                .dynamic_state(&dynamic)
                .layout(layout)
                .render_pass(render_pass)
                .subpass(0);
            Ok(device.create_graphics_pipelines(vk::PipelineCache::null(), &[info], None).map_err(|(_, e)| CrtError::Vk { result: e, at: "create_graphics_pipelines(card)" })?[0])
        };
        let pipes = [pipeline(card::Pipe::Replace)?, pipeline(card::Pipe::Blend)?, pipeline(card::Pipe::Set)?, pipeline(card::Pipe::Respect)?];
        device.destroy_shader_module(vert, None);
        device.destroy_shader_module(frag, None);
        Ok(CardPass { render_pass, set_layout, layout, pipes })
    }
}
