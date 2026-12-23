//! libretro core for RePlay3DO.
//!
//! Implements the libretro C ABI on top of the Rust emulation core:
//! initialization, content loading, `retro_run`, video/audio/input callbacks,
//! save states, NVRAM (system RAM memory interface), the disk control
//! interface (basic and extended), core options and BIOS search in the system
//! directory.
//!
//! BIOS files are never bundled: the core looks for a user-provided
//! `panafz*.bin` (or similar) file in the frontend's system directory.

#![allow(non_camel_case_types)]
#![allow(clippy::missing_safety_doc)]

use std::ffi::CStr;
use std::os::raw::{c_char, c_uint, c_void};
use std::path::PathBuf;
use std::ptr;
use std::sync::{Mutex, OnceLock};

use replay3do_core::{
    Machine, MachineConfig, SwapPolicy, AUDIO_SAMPLE_RATE, PAD_A, PAD_B, PAD_C, PAD_DOWN, PAD_LEFT,
    PAD_RIGHT, PAD_START, PAD_UP, SCREEN_MAX_HEIGHT, SCREEN_MAX_WIDTH,
};
// Not re-exported at the crate root (only the 8-button pad is); the module is
// public, so the extra 3DO pad bits are reachable here.
use replay3do_core::input::{PAD_L1, PAD_P, PAD_R1};

pub const RETRO_API_VERSION: c_uint = 1;

pub const RETRO_DEVICE_JOYPAD: c_uint = 1;

pub const RETRO_MEMORY_SAVE_RAM: c_uint = 0;
pub const RETRO_MEMORY_RTC: c_uint = 1;
pub const RETRO_MEMORY_SYSTEM_RAM: c_uint = 2;
pub const RETRO_MEMORY_VIDEO_RAM: c_uint = 3;

pub const RETRO_ENVIRONMENT_SET_ROTATION: c_uint = 1;
pub const RETRO_ENVIRONMENT_GET_CAN_DUPE: c_uint = 3;
pub const RETRO_ENVIRONMENT_SET_PERFORMANCE_LEVEL: c_uint = 8;
pub const RETRO_ENVIRONMENT_GET_SYSTEM_DIRECTORY: c_uint = 9;
pub const RETRO_ENVIRONMENT_SET_PIXEL_FORMAT: c_uint = 10;
pub const RETRO_ENVIRONMENT_SET_INPUT_DESCRIPTORS: c_uint = 11;
pub const RETRO_ENVIRONMENT_SET_DISK_CONTROL_INTERFACE: c_uint = 13;
pub const RETRO_ENVIRONMENT_GET_VARIABLE: c_uint = 15;
pub const RETRO_ENVIRONMENT_SET_VARIABLES: c_uint = 16;
pub const RETRO_ENVIRONMENT_GET_VARIABLE_UPDATE: c_uint = 17;
pub const RETRO_ENVIRONMENT_SET_SUPPORT_NO_GAME: c_uint = 18;
pub const RETRO_ENVIRONMENT_GET_LOG_INTERFACE: c_uint = 27;
pub const RETRO_ENVIRONMENT_GET_SAVE_DIRECTORY: c_uint = 31;
pub const RETRO_ENVIRONMENT_SET_CONTROLLER_INFO: c_uint = 35;
pub const RETRO_ENVIRONMENT_SET_DISK_CONTROL_EXT_INTERFACE: c_uint = 58;

pub const RETRO_PIXEL_FORMAT_0RGB1555: c_uint = 0;
pub const RETRO_PIXEL_FORMAT_XRGB8888: c_uint = 1;
pub const RETRO_PIXEL_FORMAT_RGB565: c_uint = 2;

pub const RETRO_REGION_NTSC: c_uint = 0;

#[repr(C)]
#[derive(Clone, Copy)]
pub struct retro_system_info {
    pub library_name: *const c_char,
    pub library_version: *const c_char,
    pub valid_extensions: *const c_char,
    pub need_fullpath: bool,
    pub block_extract: bool,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct retro_game_geometry {
    pub base_width: c_uint,
    pub base_height: c_uint,
    pub max_width: c_uint,
    pub max_height: c_uint,
    pub aspect_ratio: f32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct retro_system_timing {
    pub fps: f64,
    pub sample_rate: f64,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct retro_system_av_info {
    pub geometry: retro_game_geometry,
    pub timing: retro_system_timing,
}

#[repr(C)]
pub struct retro_game_info {
    pub path: *const c_char,
    pub data: *const c_void,
    pub size: usize,
    pub meta: *const c_char,
}

#[repr(C)]
pub struct retro_variable {
    pub key: *const c_char,
    pub value: *const c_char,
}

pub type retro_environment_t = unsafe extern "C" fn(c_uint, *mut c_void) -> bool;
pub type retro_video_refresh_t = unsafe extern "C" fn(*const c_void, c_uint, c_uint, usize);
pub type retro_audio_sample_t = unsafe extern "C" fn(i16, i16);
pub type retro_audio_sample_batch_t = unsafe extern "C" fn(*const i16, usize) -> usize;
pub type retro_input_poll_t = unsafe extern "C" fn();
pub type retro_input_state_t = unsafe extern "C" fn(c_uint, c_uint, c_uint, c_uint) -> i16;

#[repr(C)]
pub struct retro_disk_control_callback {
    pub set_eject_state: Option<unsafe extern "C" fn(bool) -> bool>,
    pub get_eject_state: Option<unsafe extern "C" fn() -> bool>,
    pub get_image_index: Option<unsafe extern "C" fn() -> c_uint>,
    pub set_image_index: Option<unsafe extern "C" fn(c_uint) -> bool>,
    pub get_num_images: Option<unsafe extern "C" fn() -> c_uint>,
    pub replace_image_index: Option<unsafe extern "C" fn(c_uint, *const retro_game_info) -> bool>,
    pub add_image_index: Option<unsafe extern "C" fn() -> bool>,
}

#[repr(C)]
pub struct retro_disk_control_ext_callback {
    pub base: retro_disk_control_callback,
    pub set_initial_image: Option<unsafe extern "C" fn(c_uint, *const c_char) -> bool>,
    pub get_image_path: Option<unsafe extern "C" fn(c_uint, *mut c_char, usize) -> bool>,
}

struct Callbacks {
    environment: Option<retro_environment_t>,
    video_refresh: Option<retro_video_refresh_t>,
    audio_sample: Option<retro_audio_sample_t>,
    audio_sample_batch: Option<retro_audio_sample_batch_t>,
    input_poll: Option<retro_input_poll_t>,
    input_state: Option<retro_input_state_t>,
    system_directory: Option<PathBuf>,
    save_directory: Option<PathBuf>,
}

impl Callbacks {
    fn new() -> Self {
        Self {
            environment: None,
            video_refresh: None,
            audio_sample: None,
            audio_sample_batch: None,
            input_poll: None,
            input_state: None,
            system_directory: None,
            save_directory: None,
        }
    }
}

/// Pixel format negotiated with the frontend in `retro_load_game`.
///
/// The MADAM framebuffer is XRGB8888; the other formats are produced by
/// converting it when the frontend rejects the 32-bit format.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PixelFormat {
    Xrgb8888,
    Rgb565,
    Rgb1555,
}

impl PixelFormat {
    fn from_libretro(id: c_uint) -> Option<Self> {
        match id {
            RETRO_PIXEL_FORMAT_XRGB8888 => Some(Self::Xrgb8888),
            RETRO_PIXEL_FORMAT_RGB565 => Some(Self::Rgb565),
            RETRO_PIXEL_FORMAT_0RGB1555 => Some(Self::Rgb1555),
            _ => None,
        }
    }

    fn bytes_per_pixel(self) -> usize {
        match self {
            Self::Xrgb8888 => 4,
            Self::Rgb565 | Self::Rgb1555 => 2,
        }
    }
}

struct Core {
    callbacks: Callbacks,
    machine: Option<Machine>,
    nvram_path: Option<PathBuf>,
    pixel_format: PixelFormat,
    initialized: bool,
}

impl Core {
    fn new() -> Self {
        Self {
            callbacks: Callbacks::new(),
            machine: None,
            nvram_path: None,
            // libretro's default until `SET_PIXEL_FORMAT` succeeds.
            pixel_format: PixelFormat::Rgb1555,
            initialized: false,
        }
    }
}

static CORE: OnceLock<Mutex<Core>> = OnceLock::new();

fn core() -> &'static Mutex<Core> {
    CORE.get_or_init(|| Mutex::new(Core::new()))
}

fn lock() -> std::sync::MutexGuard<'static, Core> {
    core().lock().unwrap_or_else(|e| e.into_inner())
}

// ---------------------------------------------------------------------------
// Callback registration
// ---------------------------------------------------------------------------

#[no_mangle]
pub unsafe extern "C" fn retro_set_environment(cb: Option<retro_environment_t>) {
    lock().callbacks.environment = cb;
}

#[no_mangle]
pub unsafe extern "C" fn retro_set_video_refresh(cb: Option<retro_video_refresh_t>) {
    lock().callbacks.video_refresh = cb;
}

#[no_mangle]
pub unsafe extern "C" fn retro_set_audio_sample(cb: Option<retro_audio_sample_t>) {
    lock().callbacks.audio_sample = cb;
}

#[no_mangle]
pub unsafe extern "C" fn retro_set_audio_sample_batch(cb: Option<retro_audio_sample_batch_t>) {
    lock().callbacks.audio_sample_batch = cb;
}

#[no_mangle]
pub unsafe extern "C" fn retro_set_input_poll(cb: Option<retro_input_poll_t>) {
    lock().callbacks.input_poll = cb;
}

#[no_mangle]
pub unsafe extern "C" fn retro_set_input_state(cb: Option<retro_input_state_t>) {
    lock().callbacks.input_state = cb;
}

#[no_mangle]
pub extern "C" fn retro_api_version() -> c_uint {
    RETRO_API_VERSION
}

#[no_mangle]
pub extern "C" fn retro_init() {
    lock().initialized = true;
}

#[no_mangle]
pub extern "C" fn retro_deinit() {
    let mut c = lock();
    if let Some(m) = c.machine.as_mut() {
        let _ = m.save_nvram_if_dirty();
    }
    c.machine = None;
    c.initialized = false;
}

// ---------------------------------------------------------------------------
// System information
// ---------------------------------------------------------------------------

static LIBRARY_NAME: &[u8] = b"RePlay3DO\0";
static LIBRARY_VERSION: &[u8] = concat!(env!("CARGO_PKG_VERSION"), "\0").as_bytes();
static VALID_EXTENSIONS: &[u8] = b"cue|iso|zmd|m3u\0";

#[no_mangle]
pub unsafe extern "C" fn retro_get_system_info(info: *mut retro_system_info) {
    if info.is_null() {
        return;
    }
    *info = retro_system_info {
        library_name: LIBRARY_NAME.as_ptr() as *const c_char,
        library_version: LIBRARY_VERSION.as_ptr() as *const c_char,
        valid_extensions: VALID_EXTENSIONS.as_ptr() as *const c_char,
        need_fullpath: true,
        block_extract: false,
    };
}

#[no_mangle]
pub unsafe extern "C" fn retro_get_system_av_info(info: *mut retro_system_av_info) {
    if info.is_null() {
        return;
    }
    *info = retro_system_av_info {
        geometry: retro_game_geometry {
            base_width: 320,
            base_height: 240,
            max_width: SCREEN_MAX_WIDTH as c_uint,
            max_height: SCREEN_MAX_HEIGHT as c_uint,
            aspect_ratio: 4.0 / 3.0,
        },
        timing: retro_system_timing {
            fps: 60.0,
            sample_rate: AUDIO_SAMPLE_RATE as f64,
        },
    };
}

#[no_mangle]
pub extern "C" fn retro_get_region() -> c_uint {
    RETRO_REGION_NTSC
}

#[no_mangle]
pub extern "C" fn retro_set_controller_port_device(_port: c_uint, _device: c_uint) {}

// ---------------------------------------------------------------------------
// Helper: read a C string
// ---------------------------------------------------------------------------

unsafe fn cstr_opt(p: *const c_char) -> Option<String> {
    if p.is_null() {
        None
    } else {
        Some(CStr::from_ptr(p).to_string_lossy().into_owned())
    }
}

fn find_bios(system_dir: &std::path::Path) -> Option<PathBuf> {
    let entries = std::fs::read_dir(system_dir).ok()?;
    let mut candidates: Vec<PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            let name = p
                .file_name()
                .map(|n| n.to_string_lossy().to_ascii_lowercase())
                .unwrap_or_default();
            p.is_file()
                && p.metadata()
                    .map(|m| replay3do_core::bios::BIOS_SIZES.contains(&(m.len() as usize)))
                    .unwrap_or(false)
                && (name.starts_with("panafz")
                    || name.contains("3do")
                    || name.contains("opera")
                    || name.contains("bios"))
                && (name.ends_with(".bin") || name.ends_with(".rom") || name.ends_with(".3do"))
        })
        .collect();
    candidates.sort();
    candidates.into_iter().next()
}

// ---------------------------------------------------------------------------
// Disk control (callbacks provided to the frontend)
// ---------------------------------------------------------------------------

unsafe extern "C" fn disk_set_eject_state(ejected: bool) -> bool {
    let mut c = lock();
    let Some(m) = c.machine.as_mut() else {
        return false;
    };
    if ejected {
        m.eject_disc();
        true
    } else if let Some(i) = m.bus.media.current_index() {
        m.insert_disc_index(i).is_ok()
    } else {
        // Nothing is selected, so the tray cannot be closed.
        false
    }
}

unsafe extern "C" fn disk_get_eject_state() -> bool {
    let c = lock();
    c.machine
        .as_ref()
        .map(|m| !m.bus.media.has_disc())
        .unwrap_or(true)
}

unsafe extern "C" fn disk_get_image_index() -> c_uint {
    let c = lock();
    c.machine
        .as_ref()
        .and_then(|m| m.bus.media.current_index())
        .unwrap_or(0) as c_uint
}

unsafe extern "C" fn disk_set_image_index(index: c_uint) -> bool {
    let mut c = lock();
    match c.machine.as_mut() {
        Some(m) => {
            if m.bus.media.has_disc() {
                m.insert_disc_index(index as usize).is_ok()
            } else {
                // Tray open: only select the image, do not insert or reset.
                m.bus.media.select_index(index as usize).is_ok()
            }
        }
        None => false,
    }
}

unsafe extern "C" fn disk_get_num_images() -> c_uint {
    let c = lock();
    c.machine
        .as_ref()
        .map(|m| m.bus.media.disc_count())
        .unwrap_or(0) as c_uint
}

unsafe extern "C" fn disk_replace_image_index(index: c_uint, info: *const retro_game_info) -> bool {
    let Some(info) = info.as_ref() else {
        return false;
    };
    let Some(path) = cstr_opt(info.path) else {
        return false;
    };
    let mut c = lock();
    match c.machine.as_mut() {
        Some(m) => {
            let index = index as usize;
            if m.bus.media.replace_index(index, &path).is_err() {
                return false;
            }
            // If the replaced image is the selected one and the tray is
            // closed, reopen it (swap policy applies).
            if m.bus.media.current_index() == Some(index) && m.bus.media.has_disc() {
                m.insert_disc_index(index).is_ok()
            } else {
                true
            }
        }
        None => false,
    }
}

unsafe extern "C" fn disk_add_image_index() -> bool {
    let mut c = lock();
    match c.machine.as_mut() {
        Some(m) => {
            m.bus.media.add_slot();
            true
        }
        None => false,
    }
}

unsafe extern "C" fn disk_set_initial_image(index: c_uint, path: *const c_char) -> bool {
    let Some(path) = cstr_opt(path) else {
        return false;
    };
    let mut c = lock();
    let Some(m) = c.machine.as_mut() else {
        return false;
    };
    let labels = m.bus.media.labels();
    if labels
        .get(index as usize)
        .map(|l| l == &path)
        .unwrap_or(false)
    {
        m.bus.media.select_index(index as usize).is_ok()
    } else {
        false
    }
}

unsafe extern "C" fn disk_get_image_path(index: c_uint, path: *mut c_char, len: usize) -> bool {
    if path.is_null() || len == 0 {
        return false;
    }
    let c = lock();
    let Some(m) = c.machine.as_ref() else {
        return false;
    };
    let labels = m.bus.media.labels();
    let Some(label) = labels.get(index as usize) else {
        return false;
    };
    let bytes = label.as_bytes();
    // `len - 1` is safe because `len != 0` was rejected above.
    let n = bytes.len().min(len - 1);
    std::ptr::copy_nonoverlapping(bytes.as_ptr() as *const c_char, path, n);
    *path.add(n) = 0;
    true
}

fn disk_control_callback() -> retro_disk_control_callback {
    retro_disk_control_callback {
        set_eject_state: Some(disk_set_eject_state),
        get_eject_state: Some(disk_get_eject_state),
        get_image_index: Some(disk_get_image_index),
        set_image_index: Some(disk_set_image_index),
        get_num_images: Some(disk_get_num_images),
        replace_image_index: Some(disk_replace_image_index),
        add_image_index: Some(disk_add_image_index),
    }
}

// ---------------------------------------------------------------------------
// Loading
// ---------------------------------------------------------------------------

#[no_mangle]
pub unsafe extern "C" fn retro_load_game(info: *const retro_game_info) -> bool {
    let Some(info) = info.as_ref() else {
        return false;
    };
    let disc_path = cstr_opt(info.path).map(PathBuf::from);

    // Collect the environment callback without holding the lock while
    // calling into the frontend.
    let env = lock().callbacks.environment;
    let mut system_dir: Option<PathBuf> = None;
    let mut save_dir: Option<PathBuf> = None;
    let mut options = (SwapPolicy::AutoReset, true);
    // libretro's default is 0RGB1555; `SET_PIXEL_FORMAT` is only called when
    // the frontend provided an environment callback.
    let mut pixel_format = PixelFormat::Rgb1555;
    if let Some(env) = env {
        unsafe {
            // Prefer the native 32-bit framebuffer format and fall back to the
            // 16-bit formats when the frontend rejects it.
            let mut fmt = RETRO_PIXEL_FORMAT_XRGB8888;
            if env(
                RETRO_ENVIRONMENT_SET_PIXEL_FORMAT,
                &mut fmt as *mut c_uint as *mut c_void,
            ) {
                pixel_format = PixelFormat::from_libretro(fmt).unwrap_or(PixelFormat::Xrgb8888);
            } else {
                let mut fmt = RETRO_PIXEL_FORMAT_RGB565;
                if env(
                    RETRO_ENVIRONMENT_SET_PIXEL_FORMAT,
                    &mut fmt as *mut c_uint as *mut c_void,
                ) {
                    pixel_format = PixelFormat::Rgb565;
                } else {
                    eprintln!(
                        "replay3do: frontend accepted no 32-bit/16-bit pixel format; using 0RGB1555"
                    );
                }
            }
            let mut no_game = true;
            env(
                RETRO_ENVIRONMENT_SET_SUPPORT_NO_GAME,
                &mut no_game as *mut bool as *mut c_void,
            );
            let mut p: *const c_char = ptr::null();
            if env(
                RETRO_ENVIRONMENT_GET_SYSTEM_DIRECTORY,
                &mut p as *mut *const c_char as *mut c_void,
            ) {
                if let Some(s) = cstr_opt(p) {
                    system_dir = Some(PathBuf::from(s));
                }
            }
            let mut p: *const c_char = ptr::null();
            if env(
                RETRO_ENVIRONMENT_GET_SAVE_DIRECTORY,
                &mut p as *mut *const c_char as *mut c_void,
            ) {
                if let Some(s) = cstr_opt(p) {
                    save_dir = Some(PathBuf::from(s));
                }
            }
            let mut dc = disk_control_callback();
            env(
                RETRO_ENVIRONMENT_SET_DISK_CONTROL_INTERFACE,
                &mut dc as *mut _ as *mut c_void,
            );
            let mut dce = retro_disk_control_ext_callback {
                base: disk_control_callback(),
                set_initial_image: Some(disk_set_initial_image),
                get_image_path: Some(disk_get_image_path),
            };
            env(
                RETRO_ENVIRONMENT_SET_DISK_CONTROL_EXT_INTERFACE,
                &mut dce as *mut _ as *mut c_void,
            );
            let variables = [
                retro_variable {
                    key: b"replay3do_swap_policy\0".as_ptr() as *const c_char,
                    value: b"Disc Swap Policy; auto-reset|no-reset|manual-reset\0".as_ptr()
                        as *const c_char,
                },
                retro_variable {
                    key: b"replay3do_dsp_audio\0".as_ptr() as *const c_char,
                    value: b"DSP Audio; enabled|disabled\0".as_ptr() as *const c_char,
                },
                retro_variable {
                    key: ptr::null(),
                    value: ptr::null(),
                },
            ];
            env(
                RETRO_ENVIRONMENT_SET_VARIABLES,
                variables.as_ptr() as *mut c_void,
            );
            let mut swap_policy = SwapPolicy::AutoReset;
            let mut dsp_audio = true;
            let mut var = retro_variable {
                key: b"replay3do_swap_policy\0".as_ptr() as *const c_char,
                value: ptr::null(),
            };
            if env(
                RETRO_ENVIRONMENT_GET_VARIABLE,
                &mut var as *mut _ as *mut c_void,
            ) {
                if let Some(v) = cstr_opt(var.value) {
                    swap_policy = SwapPolicy::parse(v.split(';').next_back().unwrap_or(&v))
                        .unwrap_or(SwapPolicy::AutoReset);
                }
            }
            let mut var = retro_variable {
                key: b"replay3do_dsp_audio\0".as_ptr() as *const c_char,
                value: ptr::null(),
            };
            if env(
                RETRO_ENVIRONMENT_GET_VARIABLE,
                &mut var as *mut _ as *mut c_void,
            ) {
                if let Some(v) = cstr_opt(var.value) {
                    dsp_audio = !v.to_ascii_lowercase().contains("disabled");
                }
            }
            options = (swap_policy, dsp_audio);
            let controller_types = [
                retro_controller_description {
                    desc: b"3DO Gamepad\0".as_ptr() as *const c_char,
                    id: 1,
                },
                retro_controller_description {
                    desc: ptr::null(),
                    id: 0,
                },
            ];
            let controller_info = [
                retro_controller_info {
                    types: controller_types.as_ptr(),
                    num_types: 1,
                },
                retro_controller_info {
                    types: ptr::null(),
                    num_types: 0,
                },
            ];
            env(
                RETRO_ENVIRONMENT_SET_CONTROLLER_INFO,
                controller_info.as_ptr() as *mut c_void,
            );
        }
    }

    let nvram_path = save_dir.as_ref().map(|d| d.join("replay3do.nvram"));
    let config = MachineConfig {
        bios_path: system_dir.as_deref().and_then(find_bios),
        disc_path,
        nvram_path: nvram_path.clone(),
        swap_policy: options.0,
        audio_enabled: options.1,
        debug: false,
        allowed_root: None,
    };
    let machine = match Machine::new(config) {
        Ok(m) => m,
        Err(_) => return false,
    };
    if !machine.bios_present() {
        eprintln!("replay3do: no 3DO BIOS found in the system directory; boot is not possible");
        if let Some(env) = env {
            let msg = b"No 3DO BIOS found in the system directory\0";
            #[repr(C)]
            struct RetroMessage {
                msg: *const c_char,
                frames: c_uint,
            }
            let mut message = RetroMessage {
                msg: msg.as_ptr() as *const c_char,
                frames: 180,
            };
            unsafe {
                env(
                    6, // RETRO_ENVIRONMENT_SET_MESSAGE
                    &mut message as *mut _ as *mut c_void,
                );
            }
        }
    }
    let mut c = lock();
    c.machine = Some(machine);
    c.nvram_path = nvram_path;
    c.pixel_format = pixel_format;
    c.callbacks.system_directory = system_dir;
    c.callbacks.save_directory = save_dir;
    true
}

#[repr(C)]
struct retro_controller_description {
    desc: *const c_char,
    id: c_uint,
}

#[repr(C)]
struct retro_controller_info {
    types: *const retro_controller_description,
    num_types: c_uint,
}

#[no_mangle]
pub unsafe extern "C" fn retro_load_game_special(
    _game_type: c_uint,
    _info: *const retro_game_info,
    _num_info: usize,
) -> bool {
    false
}

#[no_mangle]
pub extern "C" fn retro_unload_game() {
    let mut c = lock();
    if let Some(m) = c.machine.as_mut() {
        let _ = m.save_nvram_if_dirty();
    }
    c.machine = None;
}

#[no_mangle]
pub extern "C" fn retro_reset() {
    if let Some(m) = lock().machine.as_mut() {
        m.reset();
    }
}

// ---------------------------------------------------------------------------
// Input
// ---------------------------------------------------------------------------

/// Translate the RetroPad state into the 3DO pad bitmask.
///
/// The 3DO pad has the D-pad, A/B/C, Start and Pause plus the L/R shoulder
/// buttons; RetroPad's A/Y pair carries 3DO A/C so the common
/// "A = primary, Y = third" convention holds.
fn joypad_mask(state: unsafe extern "C" fn(c_uint, c_uint, c_uint, c_uint) -> i16) -> u16 {
    // libretro joypad ids: B=0, Y=1, Select=2, Start=3, Up=4, Down=5,
    // Left=6, Right=7, A=8, X=9, L=10, R=11.
    const JOYPAD_BINDINGS: [(c_uint, u16); 11] = [
        (4, PAD_UP),
        (5, PAD_DOWN),
        (6, PAD_LEFT),
        (7, PAD_RIGHT),
        (8, PAD_A),
        (0, PAD_B),
        (1, PAD_C),
        (3, PAD_START),
        (2, PAD_P),
        (10, PAD_L1),
        (11, PAD_R1),
    ];
    let mut mask = 0u16;
    for (id, button) in JOYPAD_BINDINGS {
        if unsafe { state(0, RETRO_DEVICE_JOYPAD, 0, id) != 0 } {
            mask |= button;
        }
    }
    mask
}

// ---------------------------------------------------------------------------
// Execution
// ---------------------------------------------------------------------------

/// Copy the visible region out of the 1024-wide MADAM framebuffer.
///
/// The framebuffer stride is always [`SCREEN_MAX_WIDTH`]; the returned frame
/// uses the clamped width as its stride so a 640-pixel VDL line is not cut in
/// half. The clamped dimensions are returned too: they are the only valid
/// size for the buffer handed to the video callback.
fn visible_frame(fb: &[u32], width: usize, height: usize) -> (Vec<u32>, usize, usize) {
    let width = width.clamp(1, SCREEN_MAX_WIDTH);
    let height = height.min(SCREEN_MAX_HEIGHT);
    let mut out = vec![0u32; width * height];
    for y in 0..height {
        let src = y * SCREEN_MAX_WIDTH;
        let Some(row) = fb.get(src..src + width) else {
            break;
        };
        out[y * width..(y + 1) * width].copy_from_slice(row);
    }
    (out, width, height)
}

/// Convert one opaque XRGB8888 pixel to RGB565.
fn argb_to_rgb565(p: u32) -> u16 {
    let r = ((p >> 19) & 0x1F) as u16;
    let g = ((p >> 11) & 0x1F) as u16;
    let b = ((p >> 3) & 0x1F) as u16;
    // The green channel has six bits; replicate its most significant bit.
    let g = (g << 1) | (g >> 4);
    (r << 11) | (g << 5) | b
}

/// Convert one opaque XRGB8888 pixel to 0RGB1555.
fn argb_to_rgb1555(p: u32) -> u16 {
    let r = ((p >> 19) & 0x1F) as u16;
    let g = ((p >> 11) & 0x1F) as u16;
    let b = ((p >> 3) & 0x1F) as u16;
    (r << 10) | (g << 5) | b
}

/// Why the last frame did or did not contain a picture.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ScreenState {
    /// The CPU has not executed anything yet.
    NoCpu,
    /// No VDL entry was processed: the display list is not configured.
    VdlNotConfigured,
    /// CEL lists ran but drew no pixels and the frame is uniform.
    CelDrawFailed,
    /// The VDL is running but the frame is a single color (VRAM empty or
    /// palette/background only).
    BlankFrame,
    /// The frame contains more than one color.
    Rendered,
}

fn classify_screen(
    cpu_instructions: u64,
    vdl_entries: u64,
    cel_lists: u64,
    cel_pixels: u64,
    frame: &[u32],
) -> ScreenState {
    if cpu_instructions == 0 {
        return ScreenState::NoCpu;
    }
    if vdl_entries == 0 {
        return ScreenState::VdlNotConfigured;
    }
    let uniform = match frame.first() {
        Some(&first) => frame.iter().all(|&p| p == first),
        None => true,
    };
    if !uniform {
        return ScreenState::Rendered;
    }
    if cel_lists > 0 && cel_pixels == 0 {
        return ScreenState::CelDrawFailed;
    }
    ScreenState::BlankFrame
}

static BLANK_FRAMES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Report a blank screen periodically instead of every frame.
fn note_screen_state(state: ScreenState, summary: &str) {
    use std::sync::atomic::Ordering;
    if state == ScreenState::Rendered {
        BLANK_FRAMES.store(0, Ordering::Relaxed);
        return;
    }
    let n = BLANK_FRAMES.fetch_add(1, Ordering::Relaxed) + 1;
    if n % 300 == 0 {
        eprintln!("replay3do: screen still blank after {n} frames ({state:?}): {summary}");
    }
}

#[no_mangle]
pub extern "C" fn retro_run() {
    // Frontend callbacks must not be invoked while the core lock is held.
    let (input_poll, input_state, video, audio_batch, audio_sample, pixel_format) = {
        let c = lock();
        (
            c.callbacks.input_poll,
            c.callbacks.input_state,
            c.callbacks.video_refresh,
            c.callbacks.audio_sample_batch,
            c.callbacks.audio_sample,
            c.pixel_format,
        )
    };
    if let Some(poll) = input_poll {
        unsafe { poll() };
    }
    let pad = input_state.map(|state| joypad_mask(state)).unwrap_or(0);

    let (samples, frame, width, height, screen, summary) = {
        let mut c = lock();
        let Some(m) = c.machine.as_mut() else {
            return;
        };
        // `set_buttons` also marks the port connected; writing the field
        // directly would leave a disconnected port reporting no input.
        m.bus.input.set_buttons(0, pad);
        if let Err(e) = m.run_frame() {
            eprintln!("replay3do: libretro frame error: {e}");
        }
        let samples = std::mem::take(&mut m.audio);
        let (fb, _, _) = m.screenshot();
        let (frame, width, height) = visible_frame(
            fb,
            m.bus.madam.width() as usize,
            m.bus.madam.height() as usize,
        );
        let screen = classify_screen(
            m.performance().cpu_instructions,
            m.bus.madam.stats.vdl_entries,
            m.bus.madam.stats.cel_lists,
            m.bus.madam.stats.cel_pixels,
            &frame,
        );
        let summary = format!(
            "frame {} pc {:08x} display {}x{} clut_bypass {} vdl_entries {} cel_lists {} cel_pixels {} cel_packed {} cel_lrform {} cel_affine {} cel_perspective {} cel_culled {} cel_clipped {} cel_ppmpc {} cel_unsupported {} madam_writes {}",
            m.frames,
            m.cpu.pc(),
            m.bus.madam.width(),
            m.bus.madam.height(),
            m.bus.madam.clut_bypass,
            m.bus.madam.stats.vdl_entries,
            m.bus.madam.stats.cel_lists,
            m.bus.madam.stats.cel_pixels,
            m.bus.madam.stats.cel_packed,
            m.bus.madam.stats.cel_lrform,
            m.bus.madam.stats.cel_affine,
            m.bus.madam.stats.cel_perspective,
            m.bus.madam.stats.cel_culled,
            m.bus.madam.stats.cel_clipped,
            m.bus.madam.stats.cel_ppmpc,
            m.bus.madam.stats.cel_unsupported,
            m.bus.stats.madam_writes,
        );
        (
            samples,
            frame,
            width as c_uint,
            height as c_uint,
            screen,
            summary,
        )
    };
    note_screen_state(screen, &summary);

    if let Some(video) = video {
        let pitch = width as usize * pixel_format.bytes_per_pixel();
        unsafe {
            match pixel_format {
                PixelFormat::Xrgb8888 => {
                    video(frame.as_ptr() as *const c_void, width, height, pitch)
                }
                PixelFormat::Rgb565 => {
                    let buffer: Vec<u16> = frame.iter().map(|&p| argb_to_rgb565(p)).collect();
                    video(buffer.as_ptr() as *const c_void, width, height, pitch);
                }
                PixelFormat::Rgb1555 => {
                    let buffer: Vec<u16> = frame.iter().map(|&p| argb_to_rgb1555(p)).collect();
                    video(buffer.as_ptr() as *const c_void, width, height, pitch);
                }
            }
        }
    }
    if let Some(batch) = audio_batch {
        // The callback may consume fewer frames than offered; keep feeding it
        // the rest instead of dropping audio. A zero return would otherwise
        // loop forever, so it ends the frame.
        let frames = samples.len() / 2;
        let mut offset = 0;
        while offset < frames {
            let consumed = unsafe { batch(samples.as_ptr().add(offset * 2), frames - offset) };
            if consumed == 0 {
                break;
            }
            offset += consumed;
        }
    } else if let Some(sample) = audio_sample {
        for s in samples.chunks_exact(2) {
            unsafe { sample(s[0], s[1]) };
        }
    }
}

// ---------------------------------------------------------------------------
// Save states
// ---------------------------------------------------------------------------

#[no_mangle]
pub extern "C" fn retro_serialize_size() -> usize {
    match lock().machine.as_ref() {
        Some(m) => m.state_bytes().len(),
        None => 0,
    }
}

#[no_mangle]
pub unsafe extern "C" fn retro_serialize(data: *mut c_void, size: usize) -> bool {
    let binding = lock();
    let Some(m) = binding.machine.as_ref() else {
        return false;
    };
    let bytes = m.state_bytes();
    if bytes.len() > size || data.is_null() {
        return false;
    }
    std::ptr::copy_nonoverlapping(bytes.as_ptr(), data as *mut u8, bytes.len());
    true
}

#[no_mangle]
pub unsafe extern "C" fn retro_unserialize(data: *const c_void, size: usize) -> bool {
    let mut binding = lock();
    let Some(m) = binding.machine.as_mut() else {
        return false;
    };
    if data.is_null() || size > isize::MAX as usize {
        return false;
    }
    let bytes = std::slice::from_raw_parts(data as *const u8, size);
    m.load_state_bytes(bytes).is_ok()
}

#[no_mangle]
pub extern "C" fn retro_cheat_reset() {}

#[no_mangle]
pub extern "C" fn retro_cheat_set(_index: c_uint, _enabled: bool, _code: *const c_char) {}

// ---------------------------------------------------------------------------
// Memory interface
// ---------------------------------------------------------------------------

#[no_mangle]
pub unsafe extern "C" fn retro_get_memory_data(id: c_uint) -> *mut c_void {
    let mut c = lock();
    let Some(m) = c.machine.as_mut() else {
        return ptr::null_mut();
    };
    match id {
        RETRO_MEMORY_SYSTEM_RAM => m.bus.ram.as_mut_ptr() as *mut c_void,
        RETRO_MEMORY_SAVE_RAM => m.bus.nvram.data.as_mut_ptr() as *mut c_void,
        RETRO_MEMORY_VIDEO_RAM => m
            .bus
            .ram
            .get_mut(replay3do_core::DRAM_SIZE..)
            .map(|vram| vram.as_mut_ptr() as *mut c_void)
            .unwrap_or(ptr::null_mut()),
        _ => ptr::null_mut(),
    }
}

#[no_mangle]
pub unsafe extern "C" fn retro_get_memory_size(id: c_uint) -> usize {
    let c = lock();
    let Some(m) = c.machine.as_ref() else {
        return 0;
    };
    match id {
        RETRO_MEMORY_SYSTEM_RAM => m.bus.ram.len(),
        RETRO_MEMORY_SAVE_RAM => m.bus.nvram.data.len(),
        RETRO_MEMORY_VIDEO_RAM => m.bus.ram.len().saturating_sub(replay3do_core::DRAM_SIZE),
        _ => 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn api_version_is_one() {
        assert_eq!(retro_api_version(), 1);
    }

    #[test]
    fn system_info_is_populated() {
        let mut info = retro_system_info {
            library_name: ptr::null(),
            library_version: ptr::null(),
            valid_extensions: ptr::null(),
            need_fullpath: false,
            block_extract: false,
        };
        unsafe { retro_get_system_info(&mut info) };
        assert!(info.need_fullpath);
        let name = unsafe { CStr::from_ptr(info.library_name) };
        assert_eq!(name.to_str().unwrap(), "RePlay3DO");
    }

    #[test]
    fn av_info_and_region() {
        let mut av = retro_system_av_info::default();
        unsafe { retro_get_system_av_info(&mut av) };
        assert_eq!(av.geometry.base_width, 320);
        assert_eq!(av.timing.fps, 60.0);
        assert_eq!(av.timing.sample_rate, 44100.0);
        assert_eq!(retro_get_region(), RETRO_REGION_NTSC);
    }

    #[test]
    fn visible_frame_uses_the_framebuffer_stride() {
        let mut fb = vec![0u32; SCREEN_MAX_WIDTH * SCREEN_MAX_HEIGHT];
        for y in 0..SCREEN_MAX_HEIGHT {
            for x in 0..SCREEN_MAX_WIDTH {
                fb[y * SCREEN_MAX_WIDTH + x] = (y * 1000 + x) as u32;
            }
        }
        let (frame, width, height) = visible_frame(&fb, 320, 240);
        assert_eq!((width, height), (320, 240));
        assert_eq!(frame.len(), 320 * 240);
        assert_eq!(frame[0], 0);
        assert_eq!(frame[319], 319);
        // Row 1 comes from framebuffer row 1, not from offset 320 of row 0.
        assert_eq!(frame[320], 1000);
    }

    #[test]
    fn visible_frame_keeps_wide_vdl_lines() {
        let mut fb = vec![0u32; SCREEN_MAX_WIDTH * SCREEN_MAX_HEIGHT];
        fb[0] = 0xDEAD_BEEF;
        fb[SCREEN_MAX_WIDTH] = 0x1234_5678;
        let (frame, width, height) = visible_frame(&fb, 640, 240);
        assert_eq!((width, height), (640, 240));
        assert_eq!(frame.len(), 640 * 240);
        assert_eq!(frame[0], 0xDEAD_BEEF);
        assert_eq!(frame[640], 0x1234_5678);
    }

    #[test]
    fn visible_frame_clamps_to_the_supported_area() {
        let fb = vec![1u32; SCREEN_MAX_WIDTH * SCREEN_MAX_HEIGHT];
        let (frame, width, height) = visible_frame(&fb, 0, SCREEN_MAX_HEIGHT + 10);
        assert_eq!((width, height), (1, SCREEN_MAX_HEIGHT));
        // The returned dimensions always describe the buffer exactly.
        assert_eq!(frame.len(), width * height);
    }

    #[test]
    fn visible_frame_dimensions_match_the_buffer_for_oversized_input() {
        let fb = vec![0u32; SCREEN_MAX_WIDTH * SCREEN_MAX_HEIGHT];
        let (frame, width, height) =
            visible_frame(&fb, SCREEN_MAX_WIDTH + 100, SCREEN_MAX_HEIGHT + 100);
        assert_eq!((width, height), (SCREEN_MAX_WIDTH, SCREEN_MAX_HEIGHT));
        assert_eq!(frame.len(), width * height);
    }

    #[test]
    fn visible_frame_handles_a_short_framebuffer() {
        let fb = vec![7u32; SCREEN_MAX_WIDTH];
        let (frame, width, height) = visible_frame(&fb, 320, 240);
        assert_eq!((width, height), (320, 240));
        // Only the first row exists; the rest stays zero-filled, no panic.
        assert_eq!(frame[0], 7);
        assert_eq!(frame[320], 0);
    }

    #[test]
    fn joypad_mapping_covers_the_3do_pad() {
        use std::sync::atomic::{AtomicU32, Ordering};
        static QUERY_ID: AtomicU32 = AtomicU32::new(0);
        unsafe extern "C" fn queried(_: c_uint, _: c_uint, _: c_uint, id: c_uint) -> i16 {
            (id == QUERY_ID.load(Ordering::Relaxed)) as i16
        }
        unsafe extern "C" fn all(_: c_uint, _: c_uint, _: c_uint, _: c_uint) -> i16 {
            1
        }
        unsafe extern "C" fn none(_: c_uint, _: c_uint, _: c_uint, _: c_uint) -> i16 {
            0
        }

        // Every RetroPad id the core maps, and the resulting 3DO bitmask.
        const EXPECTED: [(c_uint, u16); 11] = [
            (4, PAD_UP),
            (5, PAD_DOWN),
            (6, PAD_LEFT),
            (7, PAD_RIGHT),
            (8, PAD_A),
            (0, PAD_B),
            (1, PAD_C),
            (3, PAD_START),
            (2, PAD_P),
            (10, PAD_L1),
            (11, PAD_R1),
        ];
        for (id, expected) in EXPECTED {
            QUERY_ID.store(id, Ordering::Relaxed);
            assert_eq!(joypad_mask(queried), expected, "RetroPad id {id}");
        }
        assert_eq!(joypad_mask(all).count_ones(), EXPECTED.len() as u32);
        assert_eq!(joypad_mask(none), 0);
    }

    #[test]
    fn pixel_conversions_preserve_the_5_bit_channels() {
        let white = 0xFFFF_FFFF;
        let red = 0xFF00_0000 | (0x1F << 19);
        let green = 0xFF00_0000 | (0x1F << 11);
        let blue = 0xFF00_0000 | (0x1F << 3);
        assert_eq!(argb_to_rgb1555(white), 0x7FFF);
        assert_eq!(argb_to_rgb1555(red), 0x7C00);
        assert_eq!(argb_to_rgb1555(green), 0x03E0);
        assert_eq!(argb_to_rgb1555(blue), 0x001F);
        assert_eq!(argb_to_rgb565(white), 0xFFFF);
        assert_eq!(argb_to_rgb565(red), 0xF800);
        assert_eq!(argb_to_rgb565(green), 0x07E0);
        assert_eq!(argb_to_rgb565(blue), 0x001F);
    }

    #[test]
    fn pixel_format_negotiation_maps_libretro_ids() {
        assert_eq!(
            PixelFormat::from_libretro(RETRO_PIXEL_FORMAT_XRGB8888),
            Some(PixelFormat::Xrgb8888)
        );
        assert_eq!(
            PixelFormat::from_libretro(RETRO_PIXEL_FORMAT_RGB565),
            Some(PixelFormat::Rgb565)
        );
        assert_eq!(
            PixelFormat::from_libretro(RETRO_PIXEL_FORMAT_0RGB1555),
            Some(PixelFormat::Rgb1555)
        );
        assert_eq!(PixelFormat::from_libretro(99), None);
        assert_eq!(PixelFormat::Xrgb8888.bytes_per_pixel(), 4);
        assert_eq!(PixelFormat::Rgb565.bytes_per_pixel(), 2);
    }

    #[test]
    fn null_arguments_are_rejected_by_ffi_helpers() {
        assert!(unsafe { cstr_opt(ptr::null()) }.is_none());
        // No machine is loaded in the test process, so these all fail safely.
        assert_eq!(retro_serialize_size(), 0);
        assert!(!unsafe { retro_serialize(ptr::null_mut(), 0) });
        assert!(!unsafe { retro_unserialize(ptr::null(), 0) });
        assert!(unsafe { retro_get_memory_data(RETRO_MEMORY_SYSTEM_RAM).is_null() });
        assert_eq!(unsafe { retro_get_memory_size(RETRO_MEMORY_SYSTEM_RAM) }, 0);
        assert!(!unsafe { disk_get_image_path(0, ptr::null_mut(), 0) });
        assert!(!unsafe { disk_set_eject_state(false) });
        assert_eq!(unsafe { disk_get_num_images() }, 0);
        assert!(unsafe { disk_get_eject_state() });
    }

    #[test]
    fn screen_classification_distinguishes_stages() {
        let blank = [0xFF00_0000u32; 16];
        let varied = [0xFF00_0000u32, 0xFFFF_0000];
        assert_eq!(classify_screen(0, 0, 0, 0, &blank), ScreenState::NoCpu);
        assert_eq!(
            classify_screen(10, 0, 0, 0, &blank),
            ScreenState::VdlNotConfigured
        );
        assert_eq!(
            classify_screen(10, 3, 1, 0, &blank),
            ScreenState::CelDrawFailed
        );
        assert_eq!(
            classify_screen(10, 3, 0, 0, &blank),
            ScreenState::BlankFrame
        );
        assert_eq!(classify_screen(10, 3, 1, 8, &varied), ScreenState::Rendered);
        // An empty frame must not panic.
        assert_eq!(classify_screen(1, 1, 0, 0, &[]), ScreenState::BlankFrame);
    }
}
