//! MADAM (graphics/display controller) initial implementation.
//!
//! Implemented:
//! * the 2048-word MADAM register file and PLUT,
//! * line-accurate VDL (display list) walking: one entry is loaded on the
//!   forced-transfer line and again when its persist counter expires, with
//!   per-field progression and per-line VINT gating,
//! * bitmap line rendering with the hardware's 16 bpp frame buffer layout
//!   (two scanlines interleaved in each 32-bit word) and per-pixel CLUT or
//!   direct-color selection,
//! * an RGB555 to ARGB framebuffer conversion,
//! * a CEL engine that walks the CCoB (cel control block) list and blits
//!   unscaled 1/2/4/6/8/16 bpp cels with PLUT lookup, skip/last handling,
//!   black-key transparency, overlay P-mode, clipping and per-cel
//!   diagnostics,
//! * the CEL pixel pipeline: source decode with average-magnitude values,
//!   the PPMPC pixel processor (mask scalar, fractional scale, foreground
//!   blend, AV signal, PXOR and PMODE), the projector's V/H bit selection
//!   (PLUTPOS, SWAPHV, B15POS, B0POS) and the read-modify-write of the
//!   destination through REGCTL2/REGCTL3,
//! * perspective CELs: per-texel quad rasterisation driven by HDDX/HDDY,
//!   plus ACW/ACCW backface culling.
//!
//! The NTSC picture occupies scanlines 21..261 and is stored in the
//! framebuffer starting at row 0, matching the visible output window.
//!
//! The processor and projector stages only engage once a CCoB latches a
//! PPMPC word (see [`Madam::pproc`]); a list that never programs PPMPC keeps
//! the decoded colour, which preserves the existing boot rendering.
//!
//! Not implemented (known issue): the corner engines (`CCB_ACE`, `CCB_LCE`,
//! `CCB_TWD`, the ENGAFETCH/ENGBFETCH windows), `CCB_MARIA`, the full CLUT
//! DMA path, PAL field timing and hires (4x) frame buffer modes. Unsupported
//! CCoBs are counted and skipped.

use serde::{Deserialize, Serialize};

/// Size of the MADAM register window in bytes.
pub const MADAM_REGISTER_WINDOW: u32 = 0x800;
/// Number of 32-bit MADAM registers.
pub const MADAM_REGISTER_COUNT: usize = (MADAM_REGISTER_WINDOW / 4) as usize;
/// Number of PLUT entries kept (hardware uses a smaller window).
pub const PLUT_ENTRIES: usize = 256;
/// Maximum output width.
pub const MAX_WIDTH: usize = 1024;
/// Maximum output height.
pub const MAX_HEIGHT: usize = 480;
/// Upper bound on work charged to one CEL: pixel writes on the literal paths
/// and token/pixel steps on the packed path. Four screenfuls leaves normal
/// CELs untouched while stopping guest-controlled degenerate geometry from
/// monopolising a frame.
const CEL_WORK_BUDGET: u64 = (MAX_WIDTH * MAX_HEIGHT * 4) as u64;

pub const REG_ID: u32 = 0x000;
pub const REG_MSYSBITS: u32 = 0x004;
pub const REG_MCTL: u32 = 0x008;
pub const REG_STATBITS: u32 = 0x028;
pub const REG_SPRSTRT: u32 = 0x100;
pub const REG_SPRSTOP: u32 = 0x104;
pub const REG_CECONTROL: u32 = 0x110;
pub const REG_REGCTL0: u32 = 0x130;
pub const REG_REGCTL1: u32 = 0x134;
pub const REG_REGCTL2: u32 = 0x138;
pub const REG_REGCTL3: u32 = 0x13C;
pub const REG_XYPOSH: u32 = 0x140;
pub const REG_XYPOSL: u32 = 0x144;
pub const REG_LINEDXYH: u32 = 0x148;
pub const REG_LINEDXYL: u32 = 0x14C;
pub const REG_DXYH: u32 = 0x150;
pub const REG_DXYL: u32 = 0x154;
pub const REG_DDXYH: u32 = 0x158;
pub const REG_DDXYL: u32 = 0x15C;
pub const REG_VDL_HEAD: u32 = 0x580;
pub const REG_CURRENT_CCB: u32 = 0x5A0;
pub const REG_NEXT_CCB: u32 = 0x5A4;
pub const REG_PLUTDATA: u32 = 0x5A8;
pub const REG_PDATA: u32 = 0x5AC;

pub const MADAM_ID_RED_HARDWARE: u32 = 0x0100_0000;
pub const MADAM_ID_GREEN_HARDWARE: u32 = 0x0102_0000;

/// First scanline on which the VDL walker transfers display data.
/// The first five scanlines are the display DMA setup delay.
pub const VDL_FORCE_LINE: u32 = 5;
/// NTSC field length in scanlines (including vertical blanking).
pub const NTSC_FIELD_LINES: u32 = 263;
/// First visible NTSC scanline; the picture occupies 21..261.
pub const NTSC_VISIBLE_START: u32 = 21;
/// Visible NTSC picture height in scanlines.
pub const NTSC_VISIBLE_HEIGHT: u32 = 240;
/// CLUT entries used by the VDL display.
pub const VDL_CLUT_ENTRIES: usize = 32;
/// Mask applied to every PLUT/CLUT index: the hardware palette window is
/// 32 entries, so index bits above the low five are ignored.
const PLUT_INDEX_MASK: usize = VDL_CLUT_ENTRIES - 1;
/// MADAM `MCTL` bit enabling CLUT/VDL DMA.
pub const MCTL_CLUTXEN: u32 = 0x0000_2000;
/// MADAM `MCTL` bit enabling video DMA.
pub const MCTL_VSCTXEN: u32 = 0x0000_4000;
/// MADAM `MCTL` bit enabling the DMA8 (control-port peripheral bus) transfer.
pub const MCTL_PLAYXEN: u32 = 0x0000_8000;
/// MADAM DMA8 destination register (RAM address, advanced by the transfer).
pub const REG_DMA8_DEST: u32 = 0x570;
/// MADAM DMA8 length register: byte count still to transfer, or the idle
/// sentinel `DMA8_IDLE_LEN` when no transfer is armed.
pub const REG_DMA8_LEN: u32 = 0x574;
/// MADAM DMA8 progress register (advanced alongside the destination).
pub const REG_DMA8_PROGRESS: u32 = 0x578;
/// DMA8 length value when idle (-4 signed).
pub const DMA8_IDLE_LEN: u32 = 0xFFFF_FFFC;
/// VDL DMA control word bit enabling bitmap DMA for the entry.
pub const CDW_ENVIDDMA: u32 = 1 << 21;

// CLUT DMA control word (first word of a VDL entry) fields.
const CDW_PERSIST_MASK: u32 = 0x1FF;
const CDW_CTRL_WORDS_SHIFT: u32 = 9;
const CDW_CTRL_WORDS_MASK: u32 = 0x3F;
const CDW_CURR_FBA_OVERRIDE: u32 = 1 << 16;
const CDW_NEXT_ADDR_REL: u32 = 1 << 18;
const CDW_FBA_INCR_MODULO_SHIFT: u32 = 23;
const CDW_FBA_INCR_MODULO_MASK: u32 = 7;
const CDW_ADDR_MASK: u32 = 0x00FF_FFFF;

// Display control word bits.
pub const VDL_VI_OFF_1_LINE: u32 = 1 << 0;
/// Only the color words that follow are honored; later display control
/// words in the same VDL entry are ignored.
pub const VDL_COLORS_ONLY: u32 = 1 << 1;
pub const VDL_VI_ON: u32 = 1 << 3;
pub const VDL_CLUT_BYPASS: u32 = 1 << 25;

// CCoB flag bits.
pub const CCB_SKIP: u32 = 0x8000_0000;
pub const CCB_LAST: u32 = 0x4000_0000;
pub const CCB_NPABS: u32 = 0x2000_0000;
pub const CCB_SPABS: u32 = 0x1000_0000;
pub const CCB_PPABS: u32 = 0x0800_0000;
pub const CCB_LDSIZE: u32 = 0x0400_0000;
pub const CCB_LDPRS: u32 = 0x0200_0000;
pub const CCB_LDPPMP: u32 = 0x0100_0000;
pub const CCB_LDPLUT: u32 = 0x0080_0000;
pub const CCB_CCBPRE: u32 = 0x0040_0000;
pub const CCB_YOXY: u32 = 0x0020_0000;
pub const CCB_ACSC: u32 = 0x0010_0000;
pub const CCB_ALSC: u32 = 0x0008_0000;
pub const CCB_ACW: u32 = 0x0004_0000;
pub const CCB_ACCW: u32 = 0x0002_0000;
pub const CCB_MARIA: u32 = 0x0000_1000;
pub const CCB_PXOR: u32 = 0x0000_0800;
pub const CCB_USEAV: u32 = 0x0000_0400;
pub const CCB_PACKED: u32 = 0x0000_0200;
pub const CCB_POVER_MASK: u32 = 0x0000_0180;
pub const CCB_POVER_SHIFT: u32 = 7;
pub const CCB_PLUTPOS: u32 = 0x0000_0040;
pub const CCB_BGND: u32 = 0x0000_0020;
pub const CCB_NOBLK: u32 = 0x0000_0010;
pub const CCB_PLUTA_MASK: u32 = 0x0000_000F;
pub const CCB_PLUTA_SHIFT: u32 = 0;

// PPMPC (pixel processor mode) fields of the word latched by CCB_LDPPMP.
// The word holds two 16-bit PPMPC values; bit 15 of the incoming pixel
// selects the upper one.
const PPMPC_1S: u32 = 0x0000_8000;
const PPMPC_MS_MASK: u32 = 0x0000_6000;
const PPMPC_MS_SHIFT: u32 = 13;
const PPMPC_MF_MASK: u32 = 0x0000_1C00;
const PPMPC_MF_SHIFT: u32 = 10;
const PPMPC_SF_MASK: u32 = 0x0000_0300;
const PPMPC_SF_SHIFT: u32 = 8;
const PPMPC_2S_MASK: u32 = 0x0000_00C0;
const PPMPC_2S_SHIFT: u32 = 6;
const PPMPC_AV_MASK: u32 = 0x0000_003E;
const PPMPC_AV_SHIFT: u32 = 1;
const PPMPC_2D: u32 = 0x0000_0001;

// AV signal bits (PPMPC bits 1..5).
const AV_NEG: u32 = 0x01;
const AV_XTEND: u32 = 0x02;
const AV_NCLIP: u32 = 0x04;
const AV_DV3_SHIFT: u32 = 3;

// CECONTROL fields.
const CECONTROL_B15POS_MASK: u32 = 0xC000_0000;
const CECONTROL_B0POS_MASK: u32 = 0x3000_0000;
const CECONTROL_SWAPHV: u32 = 0x0800_0000;
const CECONTROL_PDCLSB_MASK: u32 = 0x0030_0000;
const CECONTROL_PDCLSB_SHIFT: u32 = 20;
const B15POS_KEEP: u32 = 0xC000_0000;
const B15POS_ZERO: u32 = 0x0000_0000;
const B15POS_ONE: u32 = 0x4000_0000;
const B0POS_KEEP: u32 = 0x3000_0000;
const B0POS_ZERO: u32 = 0x0000_0000;
const B0POS_ONE: u32 = 0x1000_0000;
const B0POS_PIXC: u32 = 0x2000_0000;

// CEL preamble (PRE0/PRE1) bits.
const PRE0_SKIPX_MASK: u32 = 0x0F00_0000;
const PRE0_SKIPX_SHIFT: u32 = 24;
const PRE0_VCNT_MASK: u32 = 0x0000_FFC0;
const PRE0_VCNT_SHIFT: u32 = 6;
const PRE0_LINEAR: u32 = 0x0000_0010;
const PRE0_BPP_MASK: u32 = 0x0000_0007;
const PRE1_WOFFSET8_MASK: u32 = 0xFF00_0000;
const PRE1_WOFFSET8_SHIFT: u32 = 24;
const PRE1_WOFFSET10_MASK: u32 = 0x03FF_0000;
const PRE1_WOFFSET10_SHIFT: u32 = 16;
const PRE1_TLLSB_MASK: u32 = 0x0000_3000;
const PRE1_TLLSB_SHIFT: u32 = 12;
const PRE1_NOSWAP: u32 = 0x0000_4000;
const PRE1_LRFORM: u32 = 0x0000_0800;
const PRE1_TLHPCNT_MASK: u32 = 0x0000_07FF;

// Packed CEL control tokens.
const PACK_EOL: u32 = 0;
const PACK_LITERAL: u32 = 1;
const PACK_TRANSPARENT: u32 = 2;
const PACK_PACKED: u32 = 3;

/// Overlay P-mode values from the CCoB flags.
pub const PMODE_PDC: u32 = 0 << CCB_POVER_SHIFT;
pub const PMODE_ZERO: u32 = 2 << CCB_POVER_SHIFT;
pub const PMODE_ONE: u32 = 3 << CCB_POVER_SHIFT;

/// Value written instead of pure black by the processor unless `CCB_NOBLK`
/// is set, so a drawn pixel stays distinct from the transparent key.
const RGB555_NEAR_BLACK: u16 = 1 << 10;

/// Pixel pipeline configuration latched for one CCoB.
///
/// Mirrors the hardware stages configured by the CCoB flags, the PPMPC word
/// and CECONTROL: the decoder's PLUT bank and bit masks, the projector's V/H
/// bit source and the processor's blend controls.
#[derive(Debug, Clone, Copy)]
struct CelPipeline {
    flags: u32,
    /// Latched PPMPC word, or `None` while no CCoB of the list has set one.
    pixc: Option<u32>,
    pmode_or: u16,
    pmode_and: u16,
    /// Per-channel AND applied to colour 1 for the AOP operand.
    mask1: i32,
    /// Per-channel AND applied to colour 1 for the BOP operand.
    mask2: i32,
    /// V/H bits taken from the CEL origin position.
    origin_vh: u16,
    swap_hv: bool,
    b15pos: u32,
    b0pos: u32,
    plutpos: bool,
}

impl Default for CelPipeline {
    fn default() -> Self {
        Self {
            flags: 0,
            pixc: None,
            pmode_or: 0,
            pmode_and: 0xFFFF,
            mask1: 0xFF,
            mask2: 0,
            origin_vh: 0,
            swap_hv: false,
            b15pos: B15POS_ZERO,
            b0pos: B0POS_ZERO,
            plutpos: false,
        }
    }
}

/// Result of decoding one source texel.
struct PixDec {
    /// RGB555 colour after blue-LSB substitution.
    color: u16,
    /// Average magnitude value fed to the mask scalar.
    amv: u16,
    /// V/H bits carried by the decoded pixel (bit 15 = V, bit 0 = H).
    raw_vh: u16,
    /// Whether the pixel is the transparent key.
    transparent: bool,
}

/// Fractional shift of mask-scalar input `n`.
fn pdv(n: u32) -> u32 {
    ((n.wrapping_sub(1)) & 3) + 1
}

/// Mask scalar: scale a 5-bit channel by `(mxf + 1) / 2^dv`.
fn pscalar(mxf: u32, dv: u32, channel: i32) -> i32 {
    (channel * (mxf as i32 + 1)) >> pdv(dv)
}

/// Split an RGB555 value into 5-bit channels (red, green, blue).
fn rgb555_parts(c: u16) -> [i32; 3] {
    [
        ((c >> 10) & 31) as i32,
        ((c >> 5) & 31) as i32,
        (c & 31) as i32,
    ]
}

/// Pack 5-bit channels back into RGB555.
fn parts_rgb555(p: [i32; 3]) -> u16 {
    (((p[0] & 31) as u16) << 10) | (((p[1] & 31) as u16) << 5) | ((p[2] & 31) as u16)
}

/// Average magnitude value of an 8 bpp PLUT pixel.
fn amv_c8b(raw: u8) -> u16 {
    let magnitude = (((raw >> 6) & 3) as u16) << 1 | (((raw >> 5) & 1) as u16);
    magnitude * 73
}

/// Average magnitude value of a 16 bpp PLUT pixel.
fn amv_c16b(raw: u16) -> u16 {
    (((raw >> 11) & 7) << 6) | (((raw >> 8) & 7) << 3) | ((raw >> 5) & 7)
}

/// Whether a quad of the given winding survives the ACW/ACCW backface test.
///
/// A positive determinant is clockwise in the hardware's sense. When both
/// flags are set (or both are clear) every winding is accepted.
fn facing_selected(flags: u32, det_positive: bool) -> bool {
    if flags & (CCB_ACW | CCB_ACCW) == CCB_ACW | CCB_ACCW || flags & (CCB_ACW | CCB_ACCW) == 0 {
        return true;
    }
    if det_positive {
        flags & CCB_ACW != 0
    } else {
        flags & CCB_ACCW != 0
    }
}

/// Native frame-buffer line width in pixels: the visible NTSC picture is
/// 320x240 and [`Madam::display_width`] resets to this value.
const NATIVE_LINE_PIXELS: u32 = 320;

/// Line widths selected by FBA-increment-modulo codes 1..4.
///
/// INTEROPERABILITY_REQUIRED_VALUE: these are the 3DO's wider display modes.
/// No document in this repository specifies the width set, so they cannot be
/// derived from the native geometry; they are kept so software that programs
/// these modes keeps the same line stride.
const MODULO_WIDE_LINE_PIXELS: [u32; 4] = [384, 512, 640, 1024];

/// Decode the 3-bit FBA-increment-modulo field into a line width in pixels.
///
/// The value is a pixel count: [`Madam::render_line`] reads that many pixels
/// and [`Madam::fba_tick`] advances the bitmap by `width * 4` bytes per pair
/// of scanlines, which is exactly two interleaved 16 bpp lines.
///
/// * Code 0 selects the native 320-pixel width (derived: the visible window is
///   320x240 and `display_width` resets to 320).
/// * Codes 1..4 select [`MODULO_WIDE_LINE_PIXELS`] (interoperability data).
/// * Codes 5..7 are outside the defined set and keep the native width
///   (interoperability data for the reserved encoding).
const fn modulo_line_width(modulo: u32) -> u32 {
    match modulo {
        1 => MODULO_WIDE_LINE_PIXELS[0],
        2 => MODULO_WIDE_LINE_PIXELS[1],
        3 => MODULO_WIDE_LINE_PIXELS[2],
        4 => MODULO_WIDE_LINE_PIXELS[3],
        _ => NATIVE_LINE_PIXELS,
    }
}

/// Pixels per line for each frame buffer modulo setting.
///
/// Kept as a public table for compatibility; entries come from
/// [`modulo_line_width`], which the VDL walker uses directly.
pub const PIXELS_PER_LINE_MODULO: [u32; 8] = [
    modulo_line_width(0),
    modulo_line_width(1),
    modulo_line_width(2),
    modulo_line_width(3),
    modulo_line_width(4),
    modulo_line_width(5),
    modulo_line_width(6),
    modulo_line_width(7),
];

/// MADAM diagnostics.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct MadamStats {
    pub vdl_entries: u64,
    pub vdl_frames: u64,
    pub cel_lists: u64,
    pub cel_count: u64,
    pub cel_pixels: u64,
    pub cel_skipped: u64,
    pub cel_unsupported: u64,
    pub last_unsupported_ccb: u32,
    pub vdl_lines: u64,
    pub vdl_vints: u64,
    /// Diagnostics added after the save-state format was frozen; they are
    /// not serialized so existing states keep decoding.
    #[serde(skip)]
    pub cel_packed: u64,
    #[serde(skip)]
    pub cel_lrform: u64,
    #[serde(skip)]
    pub cel_affine: u64,
    #[serde(skip)]
    pub cel_clipped: u64,
    #[serde(skip)]
    pub cel_perspective: u64,
    #[serde(skip)]
    pub cel_culled: u64,
    #[serde(skip)]
    pub cel_ppmpc: u64,
    #[serde(skip)]
    pub cel_work: u64,
    #[serde(skip)]
    pub cel_budget_exceeded: u64,
}

/// VDL walker state for the field currently being rendered.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct VdlState {
    /// Address of the next VDL entry to load.
    pub next_entry: u32,
    /// Address of the entry currently being displayed.
    pub current_entry: u32,
    /// Scanline within the field.
    pub line: u32,
    /// Lines remaining for the current entry (persist counter).
    pub line_count: i32,
    /// Persist length of the current entry.
    pub persist: i32,
    /// Bitmap base address for the current scanline.
    pub bitmap: u32,
    /// Latched display control word.
    pub display_ctrl: u32,
    /// Field parity, toggled at the start of every field.
    pub field_parity: u8,
    /// Vertical interrupt asserted on the current line.
    pub vint: bool,
}

/// MADAM state.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Madam {
    pub regs: Vec<u32>,
    pub plut: Vec<u16>,
    pub cel_pending: bool,
    /// Display bitmap base latched by the VDL walker (VRAM byte address).
    pub display_base: u32,
    /// Display line width in pixels.
    pub display_width: u32,
    /// Bytes per pixel of the current display mode.
    pub display_bpp: u32,
    pub background_color: u32,
    pub clut_bypass: bool,
    pub frame_counter: u64,
    pub vdl: VdlState,
    pub framebuffer: Vec<u32>,
    pub stats: MadamStats,
    /// Bounding byte range `[start, end)` of VRAM pixels written by the most
    /// recent CEL list, for narrow direct-RAM write observation.
    /// Transient trace state: skipped in both directions by serde so save
    /// states keep their exact layout.
    #[serde(skip)]
    pub cel_write_bbox: Option<(u32, u32)>,
}

impl Default for Madam {
    fn default() -> Self {
        Self::new()
    }
}

/// Hardware MSYSBITS encoding: VRAM size at bit 0, DRAM size fields at
/// bits 3 and 5, plus the fixed RED base bit 0x20.
fn sysbits_for(dram_mb: u32, vram_mb: u32) -> u32 {
    let vram = match vram_mb {
        2 => 2,
        0 => 0,
        _ => 1,
    };
    let (set0, set1) = match dram_mb {
        0 | 1 => (0, 0),
        2 => (1, 1),
        4 => (2, 0),
        8 => (2, 2),
        14 => (0, 4),
        16 => (0, 4),
        _ => (1, 1),
    };
    0x20 | vram | (set0 << 5) | (set1 << 3)
}

impl Madam {
    pub fn new() -> Self {
        let mut regs = vec![0u32; MADAM_REGISTER_COUNT];
        regs[(REG_ID / 4) as usize] = MADAM_ID_GREEN_HARDWARE;
        // Memory configuration bits use the hardware encoding: a VRAM size
        // field at bit 0 and two DRAM size fields at bits 3 and 5.  A boot
        // ROM decodes them as
        //   ((1 << ((v >> 4) & 6)) >> 2) + ((1 << ((v >> 2) & 6)) >> 2)
        // in MiB, so 2 MiB DRAM + 1 MiB VRAM is 0x29, not a plain nibble pair.
        regs[(REG_MSYSBITS / 4) as usize] = sysbits_for(2, 1);
        regs[(REG_DMA8_LEN / 4) as usize] = DMA8_IDLE_LEN;
        Self {
            regs,
            plut: vec![0; PLUT_ENTRIES],
            cel_pending: false,
            display_base: 0,
            display_width: 320,
            display_bpp: 2,
            background_color: 0xFF00_0000,
            clut_bypass: false,
            frame_counter: 0,
            vdl: VdlState::default(),
            framebuffer: vec![0xFF00_0000; MAX_WIDTH * MAX_HEIGHT],
            stats: MadamStats::default(),
            cel_write_bbox: None,
        }
    }

    /// Set the memory-size bits reported in `MSYSBITS` (hardware encoding).
    pub fn set_memory_config(&mut self, dram_mb: u32, vram_mb: u32) {
        self.regs[(REG_MSYSBITS / 4) as usize] = sysbits_for(dram_mb, vram_mb);
    }

    /// Check the invariants a decoded save state must satisfy.
    ///
    /// The vector lengths must match the fixed hardware layout, and the
    /// scalar fields feed index arithmetic in the VDL walker and renderer:
    /// a zero or oversized width, a bitmap address that would overflow when
    /// a scanline offset is added, or an out-of-range VDL pointer must not be
    /// accepted from a crafted state.
    pub fn validate_state(&self) -> Result<(), String> {
        if self.regs.len() != MADAM_REGISTER_COUNT {
            return Err(format!(
                "regs has {} entries, expected {MADAM_REGISTER_COUNT}",
                self.regs.len()
            ));
        }
        if self.plut.len() != PLUT_ENTRIES {
            return Err(format!(
                "plut has {} entries, expected {PLUT_ENTRIES}",
                self.plut.len()
            ));
        }
        if self.framebuffer.len() != MAX_WIDTH * MAX_HEIGHT {
            return Err(format!(
                "framebuffer has {} pixels, expected {}",
                self.framebuffer.len(),
                MAX_WIDTH * MAX_HEIGHT
            ));
        }
        if self.display_width == 0 || self.display_width as usize > MAX_WIDTH {
            return Err(format!(
                "display_width {} is outside 1..={MAX_WIDTH}",
                self.display_width
            ));
        }
        // The VDL frame buffer is always 16 bpp (the CLUT only changes the
        // colour interpretation).
        if self.display_bpp != 2 {
            return Err(format!("display_bpp {} is not 16 bpp", self.display_bpp));
        }
        if self.vdl.bitmap > u32::MAX - 4 * MAX_WIDTH as u32 {
            return Err(format!(
                "vdl.bitmap {:#010x} is out of range",
                self.vdl.bitmap
            ));
        }
        // VDL entries live in the 24-bit VRAM address space.
        for (name, value) in [
            ("vdl.next_entry", self.vdl.next_entry),
            ("vdl.current_entry", self.vdl.current_entry),
            ("display_base", self.display_base),
        ] {
            if value > 0x00FF_FFFF {
                return Err(format!("{name} {value:#010x} is outside VRAM"));
            }
        }
        if self.vdl.field_parity > 1 {
            return Err(format!(
                "vdl.field_parity {} is not a bit",
                self.vdl.field_parity
            ));
        }
        if self.frame_counter == u64::MAX {
            return Err("frame_counter is saturated".into());
        }
        Ok(())
    }

    pub fn reset(&mut self) {
        let id = self.regs[(REG_ID / 4) as usize];
        let msys = self.regs[(REG_MSYSBITS / 4) as usize];
        self.regs.fill(0);
        self.regs[(REG_ID / 4) as usize] = id;
        self.regs[(REG_MSYSBITS / 4) as usize] = msys;
        self.regs[(REG_DMA8_LEN / 4) as usize] = DMA8_IDLE_LEN;
        self.plut.fill(0);
        self.cel_pending = false;
        self.cel_write_bbox = None;
        self.display_base = 0;
        self.display_width = 320;
        self.display_bpp = 2;
        self.background_color = 0xFF00_0000;
        self.clut_bypass = false;
        self.vdl = VdlState::default();
        self.framebuffer.fill(0xFF00_0000);
        self.frame_counter = 0;
        self.stats = MadamStats::default();
    }

    pub fn peek(&self, offset: u32) -> u32 {
        let i = ((offset as usize) / 4) % MADAM_REGISTER_COUNT;
        self.regs[i]
    }

    pub fn poke(&mut self, offset: u32, value: u32) {
        let i = ((offset as usize) / 4) % MADAM_REGISTER_COUNT;
        // The hardware ID register is read-only; the boot OS writes to this
        // offset repeatedly and must not be able to erase the ID.
        if i as u32 * 4 == REG_ID {
            return;
        }
        self.regs[i] = value;
        match i as u32 * 4 {
            REG_SPRSTRT => self.cel_pending = true,
            REG_PLUTDATA => {}
            _ => {}
        }
    }

    pub fn width(&self) -> u32 {
        self.display_width
    }

    pub fn height(&self) -> u32 {
        NTSC_VISIBLE_HEIGHT
    }

    /// Read a big-endian 32-bit word from VRAM.
    fn vram_read32(vram: &[u8], addr: u32) -> u32 {
        let a = (addr as usize) & !3;
        let slice = vram.get(a..a + 4).unwrap_or(&[0, 0, 0, 0]);
        u32::from_be_bytes([slice[0], slice[1], slice[2], slice[3]])
    }

    fn vram_read16(vram: &[u8], addr: u32) -> u16 {
        let a = addr as usize;
        match vram.get(a..a + 2) {
            Some(s) => u16::from_be_bytes([s[0], s[1]]),
            None => 0,
        }
    }

    fn vram_write16(vram: &mut [u8], addr: u32, value: u16) -> bool {
        let a = addr as usize;
        if let Some(s) = vram.get_mut(a..a.saturating_add(2)) {
            s.copy_from_slice(&value.to_be_bytes());
            true
        } else {
            false
        }
    }

    /// Expand a 5-bit-per-channel RGB555 value into opaque XRGB8888.
    ///
    /// The 5-bit value is placed in the high bits of each 8-bit channel,
    /// matching the 3DO video output path (no bit replication).
    fn rgb555_to_argb(c: u16) -> u32 {
        let r = ((c >> 10) & 0x1F) as u32;
        let g = ((c >> 5) & 0x1F) as u32;
        let b = (c & 0x1F) as u32;
        0xFF00_0000 | (r << 19) | (g << 11) | (b << 3)
    }

    /// Read a PLUT/CLUT entry through the hardware's 5-bit palette index.
    ///
    /// The palette window is 32 entries wide, so the upper index bits are
    /// ignored rather than selecting storage outside the window.
    fn plut_entry(&self, index: u32) -> u16 {
        self.plut[index as usize & PLUT_INDEX_MASK]
    }

    /// Compose a color from the 32-entry CLUT: each 5-bit field of the pixel
    /// selects the entry that supplies that channel.
    fn clut_lookup(&self, p: u16) -> u16 {
        let r = (self.plut_entry((p >> 10) as u32) >> 10) & 0x1F;
        let g = (self.plut_entry((p >> 5) as u32) >> 5) & 0x1F;
        let b = self.plut_entry(p as u32) & 0x1F;
        (r << 10) | (g << 5) | b
    }

    /// Convert one frame-buffer pixel to ARGB.
    ///
    /// With CLUT bypass a pixel with bit 15 set is a direct RGB555 value;
    /// otherwise (and always without bypass) the pixel is an index triple into
    /// the CLUT. Pixel 0 shows the background color.
    fn pixel_to_argb(&self, p: u16) -> u32 {
        if p == 0 {
            return self.background_color;
        }
        let color = if self.clut_bypass && p & 0x8000 != 0 {
            p & 0x7FFF
        } else {
            self.clut_lookup(p)
        };
        Self::rgb555_to_argb(color)
    }

    /// Decode a REGCTL0 MOD field into a frame-buffer byte stride.
    ///
    /// Each bit selects a pixel-width group, mirroring the reference's
    /// `DecodeREGCTLMod`. The result feeds [`Self::xy2off`] as the distance
    /// between two scanline pairs.
    fn decode_regctl_mod(val: u32) -> u32 {
        let mut m = 0u32;
        if val & 0x01 != 0 {
            m += 32 << 2;
        }
        if val & 0x02 != 0 {
            m += 512 << 2;
        }
        if val & 0x04 != 0 {
            m += 256 << 2;
        }
        if val & 0x08 != 0 {
            m += 1024 << 2;
        }
        if val & 0x10 != 0 {
            m += 64 << 2;
        }
        if val & 0x20 != 0 {
            m += 128 << 2;
        }
        if val & 0x40 != 0 {
            m += 256 << 2;
        }
        if val & 0x80 != 0 {
            m += 1024 << 2;
        }
        m
    }

    /// Byte stride between scanline pairs for CEL destination reads.
    ///
    /// REGCTL0 is zero at power-on. Until the guest programs it, use the VDL
    /// line width so a CEL still lands on distinct rows instead of folding
    /// every pair onto address 0.
    pub fn rmod(&self) -> u32 {
        let m = Self::decode_regctl_mod(self.regs[(REG_REGCTL0 / 4) as usize] & 0xFF);
        if m != 0 {
            m
        } else {
            self.display_width.max(1) * 4
        }
    }

    /// Byte stride between scanline pairs for CEL destination writes.
    pub fn wmod(&self) -> u32 {
        let m = Self::decode_regctl_mod((self.regs[(REG_REGCTL0 / 4) as usize] >> 8) & 0xFF);
        if m != 0 {
            m
        } else {
            self.display_width.max(1) * 4
        }
    }

    /// Horizontal clip limit from REGCTL1.
    pub fn clipx(&self) -> i32 {
        (self.regs[(REG_REGCTL1 / 4) as usize] & 0x3FF) as i32
    }

    /// Vertical clip limit from REGCTL1.
    pub fn clipy(&self) -> i32 {
        ((self.regs[(REG_REGCTL1 / 4) as usize] >> 16) & 0x3FF) as i32
    }

    /// Whether a destination pixel is inside the CEL clipping window.
    ///
    /// REGCTL1 is zero at power-on; that state is treated as an unconfigured
    /// window covering the visible frame buffer rather than a 1x1 window.
    fn pixel_in_clip(&self, x: i32, y: i32) -> bool {
        if x < 0 || y < 0 || x >= MAX_WIDTH as i32 || y >= MAX_HEIGHT as i32 {
            return false;
        }
        if self.regs[(REG_REGCTL1 / 4) as usize] == 0 {
            return true;
        }
        x <= self.clipx() && y <= self.clipy()
    }

    /// Interleaved frame-buffer offset of pixel (x, y).
    ///
    /// Two scanlines share each 32-bit word: `x` advances by one word and the
    /// odd line of a pair is the upper halfword. `mod` is the byte distance
    /// between scanline pairs (see [`Self::decode_regctl_mod`]).
    fn xy2off(x: i32, y: i32, m: i32) -> i32 {
        ((y >> 1) * m) + ((y & 1) << 1) + (x << 2)
    }

    /// Latch a CCoB X/Y position into the XYPOSH/XYPOSL registers.
    fn store_xy(&mut self, x: u32, y: u32) {
        self.regs[(REG_XYPOSH / 4) as usize] = (x & 0xFFFF_0000) | ((y >> 16) & 0xFFFF);
        self.regs[(REG_XYPOSL / 4) as usize] = ((x & 0xFFFF) << 16) | (y & 0xFFFF);
    }

    /// Current X/Y position in 16.16 from XYPOSH/XYPOSL.
    fn load_xy(&self) -> (i32, i32) {
        let hi = self.regs[(REG_XYPOSH / 4) as usize];
        let lo = self.regs[(REG_XYPOSL / 4) as usize];
        (
            ((hi & 0xFFFF_0000) | ((lo >> 16) & 0xFFFF)) as i32,
            (((hi & 0xFFFF) << 16) | (lo & 0xFFFF)) as i32,
        )
    }

    /// Advance the frame-buffer address by one scanline.
    ///
    /// The hardware interleaves pairs of scanlines in 32-bit words: the first
    /// line of a pair uses one 16-bit half of each word and the second line the
    /// other half. A line therefore advances by 2 bytes inside a pair and by
    /// the rest of the pair block (`width * 4 - 2`) when crossing to the next.
    fn fba_tick(bitmap: u32, width: u32) -> u32 {
        if bitmap & 2 != 0 {
            // Defensive: `width * 4 - 2` would underflow and panic in a
            // debug build for a zero width. The current VDL width decode and
            // save-state validation never produce zero, but this arithmetic
            // runs on every scanline and must not depend on that.
            bitmap.wrapping_add(width.saturating_mul(4).saturating_sub(2))
        } else {
            bitmap.wrapping_add(2)
        }
    }

    /// Video bitmap DMA is enabled by `MCTL` VSCTXEN and the entry's ENVIDDMA.
    fn bitmap_dma_enabled(&self, vram: &[u8]) -> bool {
        if self.vdl.current_entry == 0 {
            return false;
        }
        let mctl = self.regs[(REG_MCTL / 4) as usize];
        if mctl & MCTL_VSCTXEN == 0 {
            return false;
        }
        Self::vram_read32(vram, self.vdl.current_entry) & CDW_ENVIDDMA != 0
    }

    /// Walk the VDL and render one field from VRAM.
    ///
    /// The walker advances one scanline at a time. An entry is loaded on
    /// [`VDL_FORCE_LINE`] and then again when its persist counter expires, so
    /// an entry with persist length N covers N scanlines (a zero persist still
    /// displays one line). Optional color and display-control words take effect
    /// on the line that loads them. The display control word's VI ON /
    /// VI OFF 1 LINE bits gate the per-line vertical interrupt.
    pub fn render_frame(&mut self, vram: &[u8]) {
        let head = self.regs[(REG_VDL_HEAD / 4) as usize] & 0x00FF_FFFF;
        self.framebuffer.fill(self.background_color);
        self.stats.vdl_frames += 1;
        self.vdl.next_entry = head;
        self.vdl.line_count = 0;
        self.vdl.persist = 0;
        self.vdl.field_parity ^= 1;

        for line in 0..NTSC_FIELD_LINES {
            self.vdl.line = line;
            if line >= VDL_FORCE_LINE {
                let clut_dma = self.regs[(REG_MCTL / 4) as usize] & MCTL_CLUTXEN != 0;
                if clut_dma
                    && (line == VDL_FORCE_LINE
                        || (self.vdl.line_count <= 0
                            && self.vdl.persist != 0
                            && self.vdl.next_entry != 0))
                {
                    self.load_vdl_entry(vram);
                }

                let vi_on = self.vdl.display_ctrl & VDL_VI_ON != 0;
                let vi_off = self.vdl.display_ctrl & VDL_VI_OFF_1_LINE != 0;
                self.vdl.vint = vi_on && !vi_off;
                if self.vdl.vint {
                    self.stats.vdl_vints += 1;
                }
                self.vdl.display_ctrl &= !VDL_VI_OFF_1_LINE;

                if (NTSC_VISIBLE_START..NTSC_VISIBLE_START + NTSC_VISIBLE_HEIGHT).contains(&line) {
                    let row = (line - NTSC_VISIBLE_START) as usize;
                    self.render_line(vram, self.vdl.bitmap, row, self.display_width);
                }
                self.vdl.bitmap = Self::fba_tick(self.vdl.bitmap, self.display_width);
                if self.vdl.line_count > 0 {
                    self.vdl.line_count -= 1;
                }
            }
            self.stats.vdl_lines += 1;
        }
        self.frame_counter += 1;
    }

    /// Load and apply the VDL entry at `vdl.next_entry`.
    fn load_vdl_entry(&mut self, vram: &[u8]) {
        let vdl = self.vdl.next_entry;
        if vdl == 0 {
            return;
        }
        self.vdl.current_entry = vdl;
        let cdw = Self::vram_read32(vram, vdl);
        // Current frame buffer address override. Without it the bitmap keeps
        // advancing from the previous entry.
        if cdw & CDW_CURR_FBA_OVERRIDE != 0 {
            self.display_base = Self::vram_read32(vram, vdl + 4) & CDW_ADDR_MASK;
            self.vdl.bitmap = self.display_base;
        }
        let mut next = Self::vram_read32(vram, vdl + 12) & CDW_ADDR_MASK;
        // A relative next pointer is an offset from the word after the
        // entry's four-word header.
        if cdw & CDW_NEXT_ADDR_REL != 0 {
            next = next.wrapping_add(vdl + 16);
        }
        let ctrl_words = (cdw >> CDW_CTRL_WORDS_SHIFT) & CDW_CTRL_WORDS_MASK;
        let persist = (cdw & CDW_PERSIST_MASK) as i32;
        let width =
            modulo_line_width((cdw >> CDW_FBA_INCR_MODULO_SHIFT) & CDW_FBA_INCR_MODULO_MASK);

        // Optional control words: CLUT entries, display control and
        // background color. Once a display control word sets COLORS_ONLY,
        // later display control words in this entry are ignored.
        let mut colors_only = false;
        for i in 0..ctrl_words {
            let cmd = Self::vram_read32(vram, vdl + 16 + i * 4);
            match cmd >> 29 {
                0..=3 => {
                    let addr = ((cmd >> 24) & 0x1F) as usize;
                    if addr < VDL_CLUT_ENTRIES {
                        let r = ((cmd >> 16) & 0xFF) as u16 >> 3;
                        let g = ((cmd >> 8) & 0xFF) as u16 >> 3;
                        let b = (cmd & 0xFF) as u16 >> 3;
                        let entry = &mut self.plut[addr];
                        // Bits 29-30 select the channels to update:
                        // 00 = full RGB, 01 = blue, 10 = green, 11 = red.
                        match cmd >> 29 {
                            0 => *entry = (r << 10) | (g << 5) | b,
                            1 => *entry = (*entry & !0x001F) | b,
                            2 => *entry = (*entry & !0x03E0) | (g << 5),
                            3 => *entry = (*entry & !0x7C00) | (r << 10),
                            _ => unreachable!(),
                        }
                    }
                }
                6 => {
                    if colors_only {
                        continue;
                    }
                    self.vdl.display_ctrl = cmd;
                    self.clut_bypass = cmd & VDL_CLUT_BYPASS != 0;
                    colors_only = cmd & VDL_COLORS_ONLY != 0;
                }
                7 => {
                    // The background word carries 8-bit channels like the
                    // CLUT words; the displayed color is 5 bits per channel.
                    let r = ((cmd >> 16) & 0xFF) as u16 >> 3;
                    let g = ((cmd >> 8) & 0xFF) as u16 >> 3;
                    let b = (cmd & 0xFF) as u16 >> 3;
                    self.background_color = Self::rgb555_to_argb((r << 10) | (g << 5) | b);
                }
                _ => {}
            }
        }

        self.display_width = width;
        // The VDL frame buffer is always 16 bpp; CLUT bypass only changes
        // how each 16-bit pixel is interpreted.
        self.display_bpp = 2;
        self.vdl.persist = persist;
        self.vdl.line_count = persist;
        self.vdl.next_entry = next;
        self.stats.vdl_entries += 1;
    }

    fn render_line(&mut self, vram: &[u8], bitmap: u32, row: usize, width: u32) {
        let dst = row * MAX_WIDTH;
        let w = (width as usize).min(MAX_WIDTH);
        if !self.bitmap_dma_enabled(vram) {
            self.framebuffer[dst..dst + w].fill(0xFF00_0000);
            return;
        }
        // Pairs of scanlines share 32-bit words, so consecutive pixels of one
        // line are one word (4 bytes) apart.
        for x in 0..w {
            let p = Self::vram_read16(vram, bitmap.wrapping_add((x as u32).wrapping_mul(4)));
            self.framebuffer[dst + x] = self.pixel_to_argb(p);
        }
    }

    /// Run a pending CEL list. Called by the bus after a write to SPRSTRT.
    pub fn run_pending_cel(&mut self, vram: &mut [u8]) {
        if !self.cel_pending {
            return;
        }
        self.cel_pending = false;
        self.cel_write_bbox = None;
        self.run_cel_list(vram);
    }

    /// Take the bounding byte range of VRAM pixel writes from the last CEL
    /// list. Returns `None` when no pixels were written. CEL writes can be
    /// scattered across VRAM, so this is a bounding range, not a claim that
    /// every byte in it changed.
    pub fn take_cel_write_bbox(&mut self) -> Option<(u32, u32)> {
        self.cel_write_bbox.take()
    }

    fn run_cel_list(&mut self, vram: &mut [u8]) {
        let mut ccb = self.regs[(REG_SPRSTRT / 4) as usize] & 0x00FF_FFFC;
        let mut guard = 0;
        // PPMPC is a latched register: CCoBs that do not set CCB_LDPPMP reuse
        // the word loaded earlier in the list.
        let mut pixc: Option<u32> = None;
        self.stats.cel_lists += 1;
        while ccb != 0 && guard < 4096 {
            guard += 1;
            // A CCoB pointer outside the video memory window cannot be a
            // valid control block; stop instead of decoding unrelated data.
            if ccb as usize >= vram.len() {
                break;
            }
            self.regs[(REG_CURRENT_CCB / 4) as usize] = ccb;
            let flags = Self::vram_read32(vram, ccb);
            // Pointer fields are 24-bit VRAM addresses and are word aligned.
            let mut next = Self::vram_read32(vram, ccb + 4) & 0x00FF_FFFC;
            if flags & CCB_NPABS == 0 {
                next = next.wrapping_add(ccb + 8);
            }
            let mut source = Self::vram_read32(vram, ccb + 8) & 0x00FF_FFFC;
            if flags & CCB_SPABS == 0 {
                source = source.wrapping_add(ccb + 12);
            }
            let mut plut_ptr = Self::vram_read32(vram, ccb + 12) & 0x00FF_FFFC;
            if flags & CCB_PPABS == 0 {
                plut_ptr = plut_ptr.wrapping_add(ccb + 16);
            }
            // YOXY selects between latching this CCoB's X/Y into the position
            // registers and reusing the position left by an earlier CCoB. A
            // skipped CCoB does not update the registers.
            let x_word = Self::vram_read32(vram, ccb + 16);
            let y_word = Self::vram_read32(vram, ccb + 20);
            let (xf, yf) = if flags & CCB_SKIP != 0 {
                (0, 0)
            } else if flags & CCB_YOXY != 0 {
                self.store_xy(x_word, y_word);
                (x_word as i32, y_word as i32)
            } else {
                self.load_xy()
            };
            let mut cursor = ccb + 24;

            let mut hdx: i32 = 1 << 16;
            let mut hdy: i32 = 0;
            let mut vdx: i32 = 0;
            let mut vdy: i32 = 1 << 16;
            let mut hddx: i32 = 0;
            let mut hddy: i32 = 0;
            let pre0;
            let mut pre1 = 0u32;
            if flags & CCB_LDSIZE != 0 {
                hdx = (Self::vram_read32(vram, cursor) as i32) >> 4;
                hdy = (Self::vram_read32(vram, cursor + 4) as i32) >> 4;
                vdx = Self::vram_read32(vram, cursor + 8) as i32;
                vdy = Self::vram_read32(vram, cursor + 12) as i32;
                cursor += 16;
            }
            if flags & CCB_LDPRS != 0 {
                hddx = (Self::vram_read32(vram, cursor) as i32) >> 4;
                hddy = (Self::vram_read32(vram, cursor + 4) as i32) >> 4;
                cursor += 8;
            }
            if flags & CCB_LDPPMP != 0 {
                pixc = Some(Self::vram_read32(vram, cursor));
                cursor += 4;
            }
            if flags & CCB_CCBPRE != 0 {
                pre0 = Self::vram_read32(vram, cursor);
                cursor += 4;
                if flags & CCB_PACKED == 0 {
                    pre1 = Self::vram_read32(vram, cursor);
                }
            } else {
                pre0 = Self::vram_read32(vram, source);
                source = source.wrapping_add(4);
                if flags & CCB_PACKED == 0 {
                    pre1 = Self::vram_read32(vram, source);
                    source = source.wrapping_add(4);
                }
            }
            if flags & CCB_LDPLUT != 0 {
                let count = Self::plut_load_count(pre0);
                for (i, entry) in self.plut.iter_mut().take(count).enumerate() {
                    *entry = Self::vram_read16(vram, plut_ptr + (i as u32) * 2);
                }
            }

            self.regs[(REG_NEXT_CCB / 4) as usize] = next;
            self.regs[(REG_PDATA / 4) as usize] = source;

            if flags & CCB_SKIP != 0 {
                self.stats.cel_skipped += 1;
            } else {
                let cel = self.cel_pipeline(flags, pixc, pre1, xf, yf);
                if cel.pixc.is_some() {
                    self.stats.cel_ppmpc += 1;
                }
                self.blit_cel(
                    vram, source, pre0, pre1, &cel, xf, yf, hdx, hdy, vdx, vdy, hddx, hddy,
                );
            }

            ccb = next & 0x00FF_FFFC;
            if flags & CCB_LAST != 0 {
                break;
            }
        }
        self.regs[(REG_STATBITS / 4) as usize] &= !0x1;
    }

    /// Latch the pixel pipeline configuration for one CCoB.
    ///
    /// Combines the CCoB flags (PLUT bank, PXOR, PMODE, PLUTPOS), the latched
    /// PPMPC word and the CECONTROL projector settings. The V/H value derived
    /// from the CEL origin is the low bit of the 16.16 X and Y positions.
    fn cel_pipeline(
        &self,
        flags: u32,
        pixc: Option<u32>,
        pre1: u32,
        xf: i32,
        yf: i32,
    ) -> CelPipeline {
        let pmode = flags & CCB_POVER_MASK;
        let cecontrol = self.regs[(REG_CECONTROL / 4) as usize];
        let pxor = flags & CCB_PXOR != 0;
        CelPipeline {
            flags,
            pixc,
            pmode_or: if pmode == PMODE_ONE { 0x8000 } else { 0 },
            pmode_and: if pmode != PMODE_ZERO { 0xFFFF } else { 0x7FFF },
            mask1: if pxor { 0x00 } else { 0xFF },
            mask2: if pxor { 0x1F } else { 0x00 },
            origin_vh: ((xf & 1) as u16) | (((yf & 1) as u16) << 15),
            swap_hv: cecontrol & CECONTROL_SWAPHV != 0 && pre1 & PRE1_NOSWAP == 0,
            b15pos: cecontrol & CECONTROL_B15POS_MASK,
            b0pos: cecontrol & CECONTROL_B0POS_MASK,
            plutpos: flags & CCB_PLUTPOS != 0,
        }
    }

    /// Number of PLUT entries a CEL loads for its PRE0 bit depth.
    fn plut_load_count(pre0: u32) -> usize {
        match pre0 & 7 {
            0 | 1 => 2,
            2 => 4,
            3 => 16,
            _ => 32,
        }
    }

    /// Source row stride in bytes: a byte offset for sub-8 bpp sources and a
    /// 10-bit word offset otherwise, plus the hardware's two-word prefetch.
    fn source_row_bytes(pre1: u32, bpp: u32) -> usize {
        let offset = if bpp < 8 {
            (pre1 & PRE1_WOFFSET8_MASK) >> PRE1_WOFFSET8_SHIFT
        } else {
            (pre1 & PRE1_WOFFSET10_MASK) >> PRE1_WOFFSET10_SHIFT
        };
        ((offset + 2) * 4) as usize
    }

    /// Bit depth of a CEL source, or `None` for the reserved encoding.
    fn bpp_width(pre0: u32) -> Option<u32> {
        match pre0 & PRE0_BPP_MASK {
            0 | 1 => Some(1),
            2 => Some(2),
            3 => Some(4),
            4 => Some(6),
            5 => Some(8),
            6 => Some(16),
            _ => None,
        }
    }

    /// Expand an RGB332 byte into RGB555 (the `PRE0_LINEAR` 8 bpp format).
    fn map_u8b(v: u8) -> u16 {
        let b = (v & 3) as u16;
        let g = ((v >> 2) & 7) as u16;
        let r = ((v >> 5) & 7) as u16;
        let b5 = (b << 3) + (b << 1) + (b >> 1);
        let g5 = (g << 2) + (g >> 1);
        let r5 = (r << 2) + (r >> 1);
        (r5 << 10) | (g5 << 5) | b5
    }

    /// The pixel decoder's blue-LSB substitution (`PRE1_TLLSB`/`PDCLSB`).
    fn substitute_blue_lsb(pixel: u16, mode: u32) -> u16 {
        let lsb = match mode & 3 {
            0 => 0,
            1 => pixel & 1,
            2 => (pixel >> 4) & 1,
            _ => (pixel >> 5) & 1,
        };
        (pixel & !1) | lsb
    }

    /// Decode a source pixel value into an RGB555 color.
    ///
    /// The low-bit-depth formats index the PLUT at the CCoB's PLUTA bank;
    /// 6 bpp carries its p-mode bit in the source; 8 and 16 bpp are either
    /// direct color (`PRE0_LINEAR`) or PLUT/direct hybrid.
    /// Returns the decoded color, its average magnitude value, the V/H bits
    /// carried by the pixel and whether it is the transparent key.
    /// Transparency is decided before blue-LSB substitution, as in the
    /// reference pixel decoder.
    fn pdec(&self, flags: u32, pre0: u32, tllsb_mode: u32, raw: u16) -> PixDec {
        let bpp = pre0 & PRE0_BPP_MASK;
        let (pres, amv) = match bpp {
            0..=3 => {
                let (pluta_bits, mask) = match bpp {
                    0 | 1 => ((flags & CCB_PLUTA_MASK) * 4, 1u32),
                    2 => ((flags & 0xE) * 4, 3),
                    _ => ((flags & 0x8) * 4, 15),
                };
                let index = (pluta_bits + ((raw as u32 & mask) * 2)) >> 1;
                (self.plut_entry(index), 0x49)
            }
            4 => {
                let index = (raw & 0x1F) as u32;
                (
                    (self.plut_entry(index) & 0x7FFF) | (((raw >> 5) & 1) << 15),
                    0x49,
                )
            }
            5 => {
                if pre0 & PRE0_LINEAR != 0 {
                    (Self::map_u8b(raw as u8), 0x49)
                } else {
                    (self.plut_entry(raw as u32), amv_c8b(raw as u8))
                }
            }
            _ => {
                if pre0 & PRE0_LINEAR != 0 {
                    (raw, 0x49)
                } else {
                    (
                        (self.plut_entry(raw as u32) & 0x7FFF) | (raw & 0x8000),
                        amv_c16b(raw),
                    )
                }
            }
        };
        PixDec {
            color: Self::substitute_blue_lsb(pres, tllsb_mode),
            amv,
            raw_vh: pres & 0x8001,
            transparent: flags & CCB_BGND == 0 && pres & 0x7FFF == 0,
        }
    }

    /// Run the PPMPC pixel processor on one decoded texel.
    ///
    /// `pixel` is the decoder output, `fpix` the current frame buffer pixel at
    /// the destination and `amv` the decoder's average magnitude value. The
    /// processor selects its two inputs (CEL pixel, frame buffer, PPMPC),
    /// applies the mask scalar and fractional scale, blends them according to
    /// the AV signal and clamps the result to RGB555.
    ///
    /// The processor is bypassed until a CCoB latches a PPMPC word: PIXC
    /// powers up as zero and a zero PPMPC is not a pass-through (its mask
    /// scalar divides each channel by 16), so an unconfigured list keeps the
    /// decoded colour. Overlay P-mode is applied in both cases.
    fn pproc(cel: &CelPipeline, pixel_in: u16, fpix: u16, amv: u16) -> u16 {
        let pixel = (pixel_in | cel.pmode_or) & cel.pmode_and;
        let Some(pixc_word) = cel.pixc else {
            return pixel;
        };
        // The word holds two PPMPC settings; bit 15 of the pixel picks one.
        let pixc = if pixel & 0x8000 != 0 {
            pixc_word >> 16
        } else {
            pixc_word & 0xFFFF
        };
        let ms = (pixc & PPMPC_MS_MASK) >> PPMPC_MS_SHIFT;
        let mxf = (pixc & PPMPC_MF_MASK) >> PPMPC_MF_SHIFT;
        let dv1 = (pixc & PPMPC_SF_MASK) >> PPMPC_SF_SHIFT;
        let s2 = (pixc & PPMPC_2S_MASK) >> PPMPC_2S_SHIFT;
        let dv2 = pixc & PPMPC_2D;
        let av = if cel.flags & CCB_USEAV != 0 {
            (pixc & PPMPC_AV_MASK) >> PPMPC_AV_SHIFT
        } else {
            0
        };
        let av_neg = (av & AV_NEG) as i32;
        let av_xtend = av & AV_XTEND != 0;
        let av_nclip = av & AV_NCLIP != 0;
        let dv3 = (av >> AV_DV3_SHIFT) & 3;

        // Input 1 is either the CEL pixel or the frame buffer pixel.
        let input1 = rgb555_parts(if pixc & PPMPC_1S != 0 { fpix } else { pixel });

        // Input 2 (the blend colour).
        let color2 = match s2 {
            0 => [0i32; 3],
            1 => [(av >> dv3) as i32; 3],
            2 => rgb555_parts(fpix).map(|c| c >> dv3),
            _ => rgb555_parts(pixel).map(|c| c >> dv3),
        };

        // Mask scalar selects which magnitude drives each channel.
        let pixel_parts = rgb555_parts(pixel);
        let color1: [i32; 3] = std::array::from_fn(|k| match ms {
            0 => pscalar(mxf, dv1, input1[k]),
            1 => {
                let amv_mag = ((amv >> (6 - 3 * k as u32)) & 7) as u32;
                pscalar(amv_mag, dv1, input1[k])
            }
            2 => pscalar(
                (pixel_parts[k] >> 2) as u32,
                (pixel_parts[k] & 3) as u32,
                input1[k],
            ),
            _ => pscalar((pixel_parts[k] >> 2) as u32, dv1, input1[k]),
        });

        let aop: [i32; 3] = std::array::from_fn(|k| color1[k] & cel.mask1);
        let c1: [i32; 3] = std::array::from_fn(|k| color1[k] & cel.mask2);
        let mut bop: [i32; 3] = std::array::from_fn(|k| {
            let v = if av_neg != 0 {
                color2[k] ^ 0xFF
            } else {
                color2[k] ^ c1[k]
            };
            v as i8 as i32
        });
        if av_xtend {
            for v in bop.iter_mut() {
                *v = ((*v << 3) >> 3) as i8 as i32;
            }
        }
        let summed: [i32; 3] = std::array::from_fn(|k| {
            let v = ((aop[k] + bop[k] + av_neg) >> dv2) as i8 as i32;
            if av_nclip {
                v
            } else {
                v.clamp(0, 31)
            }
        });
        let mut out = parts_rgb555(summed);
        // A black result is biased to near black unless CCB_NOBLK is set, so
        // that the pixel stays distinguishable from the transparent key.
        if cel.flags & CCB_NOBLK == 0 && out & 0x7FFF == 0 {
            out = RGB555_NEAR_BLACK;
        }
        out
    }

    /// Project the processor output: choose the V/H bits and merge them in.
    fn pproj_output(cel: &CelPipeline, pproc_out: u16, raw_vh: u16) -> u16 {
        if cel.pixc.is_none() {
            return pproc_out;
        }
        let mut vh = if cel.plutpos { raw_vh } else { cel.origin_vh };
        if cel.swap_hv {
            vh = (vh >> 15) | ((vh & 1) << 15);
        }
        match cel.b15pos {
            B15POS_ZERO => vh &= !0x8000,
            B15POS_ONE => vh |= 0x8000,
            B15POS_KEEP => {}
            _ => {}
        }
        match cel.b0pos {
            B0POS_ZERO => vh &= !1,
            B0POS_ONE => vh |= 1,
            B0POS_PIXC => vh = (vh & !1) | (pproc_out & 1),
            B0POS_KEEP => {}
            _ => {}
        }
        (pproc_out & 0x7FFE) | vh
    }

    /// Read one source texel from an unpacked (literal) CEL.
    #[allow(clippy::too_many_arguments)]
    fn source_pixel(
        &self,
        ram: &[u8],
        source: u32,
        row_bytes: usize,
        bpp: u32,
        lrform: bool,
        sx: i64,
        sy: i64,
    ) -> u16 {
        if lrform {
            // Line-run format stores rows in the interleaved frame-buffer
            // layout: consecutive bytes of a pixel live in one 32-bit word.
            let base = source.wrapping_add(Self::xy2off(0, sy as i32, row_bytes as i32) as u32);
            let first_bit = sx * bpp as i64;
            let mut value = 0u32;
            for k in 0..bpp as i64 {
                let p = first_bit + k;
                let byte_index = p / 8;
                let bit_in_byte = 7 - (p % 8);
                let addr = base + ((byte_index & 1) + ((byte_index >> 1) << 2)) as u32;
                let byte = ram.get(addr as usize).copied().unwrap_or(0);
                value = (value << 1) | ((byte >> bit_in_byte) & 1) as u32;
            }
            return value as u16;
        }
        if bpp == 16 {
            let a = source as usize + sy as usize * row_bytes + sx as usize * 2;
            return Self::vram_read16(ram, a as u32);
        }
        let bit = sy as usize * row_bytes * 8 + sx as usize * bpp as usize;
        let byte = source as usize + bit / 8;
        // Read a 16-bit window so pixels that straddle a byte boundary
        // (notably 6 bpp) are extracted correctly.
        let raw = ((ram.get(byte).copied().unwrap_or(0) as u32) << 8)
            | ram.get(byte + 1).copied().unwrap_or(0) as u32;
        let shift = 16 - (bit % 8) - bpp as usize;
        ((raw >> shift) & ((1u32 << bpp) - 1)) as u16
    }

    /// Write one decoded texel through the pixel pipeline.
    ///
    /// The destination pixel is read from REGCTL2, processed by the PPMPC
    /// pixel processor and the projector, then written to REGCTL3 (and
    /// mirrored into the ARGB framebuffer). Both accesses use the
    /// interleaved XY2OFF layout with the read/write modulo strides.
    fn draw_texel(&mut self, ram: &mut [u8], cel: &CelPipeline, dec: &PixDec, x: i32, y: i32) {
        if !self.pixel_in_clip(x, y) {
            self.stats.cel_clipped += 1;
            return;
        }
        let src = self.regs[(REG_REGCTL2 / 4) as usize].wrapping_add(Self::xy2off(
            x,
            y,
            self.rmod() as i32,
        ) as u32);
        let fpix = Self::vram_read16(ram, src);
        let pixel = Self::pproc(cel, dec.color, fpix, dec.amv);
        let pixel = Self::pproj_output(cel, pixel, dec.raw_vh);
        let dst = self.regs[(REG_REGCTL3 / 4) as usize].wrapping_add(Self::xy2off(
            x,
            y,
            self.wmod() as i32,
        ) as u32);
        if Self::vram_write16(ram, dst, pixel) {
            self.cel_write_bbox = Some(match self.cel_write_bbox {
                Some((start, end)) => (start.min(dst), end.max(dst.saturating_add(2))),
                None => (dst, dst.saturating_add(2)),
            });
        }
        let row = y as usize * MAX_WIDTH + x as usize;
        self.framebuffer[row] = Self::rgb555_to_argb(pixel);
        self.stats.cel_pixels += 1;
    }

    #[allow(clippy::too_many_arguments)]
    fn blit_cel(
        &mut self,
        ram: &mut [u8],
        source: u32,
        pre0: u32,
        pre1: u32,
        cel: &CelPipeline,
        xf: i32,
        yf: i32,
        hdx: i32,
        hdy: i32,
        vdx: i32,
        vdy: i32,
        hddx: i32,
        hddy: i32,
    ) {
        let Some(bpp) = Self::bpp_width(pre0) else {
            self.stats.cel_unsupported += 1;
            self.stats.last_unsupported_ccb = pre0;
            return;
        };
        if cel.flags & CCB_PACKED != 0 {
            self.stats.cel_packed += 1;
            self.draw_packed_cel(
                ram,
                source,
                pre0,
                cel,
                xf >> 16,
                yf >> 16,
                hdx,
                hdy,
                vdx,
                vdy,
            );
            return;
        }

        let lrform = pre1 & PRE1_LRFORM != 0;
        if lrform {
            self.stats.cel_lrform += 1;
        }
        let src_w = ((pre1 & PRE1_TLHPCNT_MASK) + 1) as i64;
        let mut src_h = (((pre0 & PRE0_VCNT_MASK) >> PRE0_VCNT_SHIFT) + 1) as i64;
        if lrform {
            src_h *= 2;
        }
        if src_w > 1024 || src_h > 1024 {
            self.stats.cel_unsupported += 1;
            return;
        }
        let skipx = ((pre0 & PRE0_SKIPX_MASK) >> PRE0_SKIPX_SHIFT) as i64;
        if skipx >= src_w {
            return;
        }
        let src_w = src_w - skipx;
        let row_bytes = Self::source_row_bytes(pre1, bpp);
        let tllsb = (pre1 & PRE1_TLLSB_MASK) >> PRE1_TLLSB_SHIFT;
        self.stats.cel_count += 1;

        // HDDX/HDDY shear the H vector once per source row: the projection is
        // no longer a single affine matrix, so each texel's quad is filled.
        if hddx != 0 || hddy != 0 {
            self.stats.cel_perspective += 1;
            self.draw_literal_perspective(
                ram, source, pre0, cel, tllsb, bpp, lrform, src_w, src_h, skipx, row_bytes, xf, yf,
                hdx, hdy, vdx, vdy, hddx, hddy,
            );
            return;
        }

        let det = hdx as i64 * vdy as i64 - hdy as i64 * vdx as i64;
        if det == 0 {
            self.stats.cel_unsupported += 1;
            return;
        }
        // ACW/ACCW select which winding renders; a cel whose quad faces the
        // disabled way is dropped.
        if !facing_selected(cel.flags, det > 0) {
            self.stats.cel_culled += 1;
            return;
        }
        let (x, y) = (xf >> 16, yf >> 16);
        if hdx > 0 && hdy == 0 && vdx == 0 && vdy > 0 {
            self.draw_literal_axis_aligned(
                ram, source, pre0, cel, tllsb, bpp, lrform, src_w, src_h, skipx, row_bytes, x, y,
                hdx, vdy,
            );
        } else {
            self.stats.cel_affine += 1;
            self.draw_literal_affine(
                ram, source, pre0, cel, tllsb, bpp, lrform, src_w, src_h, skipx, row_bytes, x, y,
                hdx, hdy, vdx, vdy,
            );
        }
    }

    /// Draw a CEL whose H vector changes per source row (HDDX/HDDY), by
    /// walking the source texels and filling each texel's projected quad.
    #[allow(clippy::too_many_arguments)]
    fn draw_literal_perspective(
        &mut self,
        ram: &mut [u8],
        source: u32,
        pre0: u32,
        cel: &CelPipeline,
        tllsb: u32,
        bpp: u32,
        lrform: bool,
        src_w: i64,
        src_h: i64,
        skipx: i64,
        row_bytes: usize,
        xf: i32,
        yf: i32,
        hdx: i32,
        hdy: i32,
        vdx: i32,
        vdy: i32,
        hddx: i32,
        hddy: i32,
    ) {
        let xvert = xf as i64;
        let yvert = yf as i64;
        let mut work = 0u64;
        let mut row_hdx = hdx as i64;
        let mut row_hdy = hdy as i64;
        for sy in 0..src_h {
            let rx = xvert + sy * vdx as i64;
            let ry = yvert + sy * vdy as i64;
            let next_hdx = row_hdx + hddx as i64;
            let next_hdy = row_hdy + hddy as i64;
            for sx in 0..src_w {
                let ax = rx + sx * row_hdx;
                let ay = ry + sx * row_hdy;
                let a = (ax, ay);
                let b = (ax + row_hdx, ay + row_hdy);
                let d = (ax + vdx as i64, ay + vdy as i64);
                let c = (d.0 + next_hdx, d.1 + next_hdy);
                // Charge every texel, drawn or transparent, plus the scanline
                // rows its quad spans: the source fetch, the decode and the
                // four-edge row loop all run before a pixel can be charged.
                if !self.charge_cel_work(&mut work) {
                    return;
                }
                let top = [a.1, b.1, c.1, d.1].into_iter().min().unwrap() >> 16;
                let bottom = ([a.1, b.1, c.1, d.1].into_iter().max().unwrap() + 0xFFFF) >> 16;
                let rows = if bottom < 0 || top >= MAX_HEIGHT as i64 {
                    0
                } else {
                    (bottom.min(MAX_HEIGHT as i64 - 1) - top.max(0) + 1).clamp(0, MAX_HEIGHT as i64)
                };
                for _ in 0..rows {
                    if !self.charge_cel_work(&mut work) {
                        return;
                    }
                }
                let raw = self.source_pixel(ram, source, row_bytes, bpp, lrform, sx + skipx, sy);
                let dec = self.pdec(cel.flags, pre0, tllsb, raw);
                if dec.transparent {
                    continue;
                }
                self.fill_texel_quad(ram, cel, &dec, a, b, c, d, &mut work);
                if work >= CEL_WORK_BUDGET {
                    return;
                }
            }
            row_hdx = next_hdx;
            row_hdy = next_hdy;
        }
    }

    /// Charge one unit of CEL work, returning false once the per-CEL budget
    /// is exhausted.
    fn charge_cel_work(&mut self, work: &mut u64) -> bool {
        if *work >= CEL_WORK_BUDGET {
            self.stats.cel_budget_exceeded += 1;
            return false;
        }
        *work += 1;
        self.stats.cel_work += 1;
        true
    }

    /// Fill the quad spanned by one texel in 16.16 coordinates.
    ///
    /// `a` is the texel origin, `b = a + H`, `d = a + V` and `c = d + H'`
    /// (the next source row's H vector), so the quad is only a parallelogram
    /// while H is constant. Pixel centres are tested against the crossings of
    /// the four edges on each scanline.
    #[allow(clippy::too_many_arguments)]
    fn fill_texel_quad(
        &mut self,
        ram: &mut [u8],
        cel: &CelPipeline,
        dec: &PixDec,
        a: (i64, i64),
        b: (i64, i64),
        c: (i64, i64),
        d: (i64, i64),
        work: &mut u64,
    ) {
        let corners = [a, b, c, d];
        // Backface test from the projected quad's signed area
        // ((C - A) x (D - B)); a positive area is clockwise to the hardware.
        let ac = (c.0 - a.0, c.1 - a.1);
        let bd = (d.0 - b.0, d.1 - b.1);
        let area = ac.0 as i128 * bd.1 as i128 - ac.1 as i128 * bd.0 as i128;
        if area == 0 {
            return;
        }
        if !facing_selected(cel.flags, area > 0) {
            self.stats.cel_culled += 1;
            return;
        }
        let xmin = (corners.iter().map(|p| p.0).min().unwrap() >> 16).max(0);
        let ymin = (corners.iter().map(|p| p.1).min().unwrap() >> 16).max(0);
        let mut xmax =
            ((corners.iter().map(|p| p.0).max().unwrap() + 0xFFFF) >> 16).min(MAX_WIDTH as i64 - 1);
        let mut ymax = ((corners.iter().map(|p| p.1).max().unwrap() + 0xFFFF) >> 16)
            .min(MAX_HEIGHT as i64 - 1);
        if self.regs[(REG_REGCTL1 / 4) as usize] != 0 {
            xmax = xmax.min(self.clipx() as i64);
            ymax = ymax.min(self.clipy() as i64);
        }
        if xmin > xmax || ymin > ymax {
            return;
        }
        for py in ymin..=ymax {
            let yc = ((py as i128) << 16) + 0x8000;
            let mut lo = i128::MAX;
            let mut hi = i128::MIN;
            let mut crossings = 0;
            for i in 0..4 {
                let p = corners[i];
                let q = corners[(i + 1) & 3];
                let ((px, py0), (qx, qy)) =
                    ((p.0 as i128, p.1 as i128), (q.0 as i128, q.1 as i128));
                // Half-open crossing rule: an edge counts when the scanline
                // passes its upper end, so shared vertices are counted once.
                if (py0 <= yc) != (qy <= yc) {
                    let x = px + (qx - px) * (yc - py0) / (qy - py0);
                    lo = lo.min(x);
                    hi = hi.max(x);
                    crossings += 1;
                }
            }
            if crossings < 2 {
                continue;
            }
            // Pixel centres (px << 16) + 0x8000 inside [lo, hi].
            let first = (-(0x8000 - lo).div_euclid(65536)).max(xmin as i128);
            let last = ((hi - 0x8000).div_euclid(65536)).min(xmax as i128);
            for px in first..=last {
                if !self.charge_cel_work(work) {
                    return;
                }
                self.draw_texel(ram, cel, dec, px as i32, py as i32);
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_literal_axis_aligned(
        &mut self,
        ram: &mut [u8],
        source: u32,
        pre0: u32,
        cel: &CelPipeline,
        tllsb: u32,
        bpp: u32,
        lrform: bool,
        src_w: i64,
        src_h: i64,
        skipx: i64,
        row_bytes: usize,
        x: i32,
        y: i32,
        hdx: i32,
        vdy: i32,
    ) {
        let dst_w = ((src_w * hdx as i64) >> 16).clamp(1, MAX_WIDTH as i64);
        let dst_h = ((src_h * vdy as i64) >> 16).clamp(1, MAX_HEIGHT as i64);
        for dy in 0..dst_h {
            let sy = ((dy << 16) / vdy as i64).min(src_h - 1);
            let dy_abs = y as i64 + dy;
            if dy_abs < 0 || dy_abs >= MAX_HEIGHT as i64 {
                continue;
            }
            for dx in 0..dst_w {
                let sx = ((dx << 16) / hdx as i64).min(src_w - 1);
                let dx_abs = x as i64 + dx;
                if dx_abs < 0 || dx_abs >= MAX_WIDTH as i64 {
                    continue;
                }
                let raw = self.source_pixel(ram, source, row_bytes, bpp, lrform, sx + skipx, sy);
                let dec = self.pdec(cel.flags, pre0, tllsb, raw);
                if dec.transparent {
                    continue;
                }
                self.draw_texel(ram, cel, &dec, dx_abs as i32, dy_abs as i32);
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_literal_affine(
        &mut self,
        ram: &mut [u8],
        source: u32,
        pre0: u32,
        cel: &CelPipeline,
        tllsb: u32,
        bpp: u32,
        lrform: bool,
        src_w: i64,
        src_h: i64,
        skipx: i64,
        row_bytes: usize,
        x: i32,
        y: i32,
        hdx: i32,
        hdy: i32,
        vdx: i32,
        vdy: i32,
    ) {
        let det = hdx as i128 * vdy as i128 - hdy as i128 * vdx as i128;
        if det == 0 {
            self.stats.cel_unsupported += 1;
            return;
        }
        let corner = |sx: i64, sy: i64| -> (i64, i64) {
            (
                x as i64 + ((sx * hdx as i64 + sy * vdx as i64) >> 16),
                y as i64 + ((sx * hdy as i64 + sy * vdy as i64) >> 16),
            )
        };
        let corners = [
            corner(0, 0),
            corner(src_w, 0),
            corner(0, src_h),
            corner(src_w, src_h),
        ];
        let mut xmin = corners.iter().map(|p| p.0).min().unwrap();
        let mut xmax = corners.iter().map(|p| p.0).max().unwrap();
        let mut ymin = corners.iter().map(|p| p.1).min().unwrap();
        let mut ymax = corners.iter().map(|p| p.1).max().unwrap();
        // The quad edges are inclusive; widen by one pixel.
        xmin = xmin.max(0);
        ymin = ymin.max(0);
        xmax = (xmax + 1).min(MAX_WIDTH as i64 - 1);
        ymax = (ymax + 1).min(MAX_HEIGHT as i64 - 1);
        if self.regs[(REG_REGCTL1 / 4) as usize] != 0 {
            xmax = xmax.min(self.clipx() as i64);
            ymax = ymax.min(self.clipy() as i64);
        }
        if xmin > xmax || ymin > ymax {
            return;
        }
        for dy in ymin..=ymax {
            for dx in xmin..=xmax {
                let u = dx as i128 - x as i128;
                let v = dy as i128 - y as i128;
                let sx = (65536i128 * (vdy as i128 * u - vdx as i128 * v)).div_euclid(det);
                let sy = (65536i128 * (-(hdy as i128) * u + hdx as i128 * v)).div_euclid(det);
                if sx < 0 || sy < 0 || sx >= src_w as i128 || sy >= src_h as i128 {
                    continue;
                }
                let raw = self.source_pixel(
                    ram,
                    source,
                    row_bytes,
                    bpp,
                    lrform,
                    sx as i64 + skipx,
                    sy as i64,
                );
                let dec = self.pdec(cel.flags, pre0, tllsb, raw);
                if dec.transparent {
                    continue;
                }
                self.draw_texel(ram, cel, &dec, dx as i32, dy as i32);
            }
        }
    }

    /// Render a packed CEL: control tokens interleave literal runs,
    /// transparent runs and repeated (packed) pixels.
    #[allow(clippy::too_many_arguments)]
    fn draw_packed_cel(
        &mut self,
        ram: &mut [u8],
        source: u32,
        pre0: u32,
        cel: &CelPipeline,
        x: i32,
        y: i32,
        hdx: i32,
        hdy: i32,
        vdx: i32,
        vdy: i32,
    ) {
        let Some(bpp) = Self::bpp_width(pre0) else {
            self.stats.cel_unsupported += 1;
            self.stats.last_unsupported_ccb = pre0;
            return;
        };
        // Packed rows are consumed sequentially, so only the 1:1 mapping is
        // supported; scaled/rotated packed CELs need a random-access source.
        if hdx != 1 << 16 || hdy != 0 || vdx != 0 || vdy != 1 << 16 {
            self.stats.cel_unsupported += 1;
            self.stats.last_unsupported_ccb = pre0;
            return;
        }
        self.stats.cel_count += 1;
        let rows = ((pre0 & PRE0_VCNT_MASK) >> PRE0_VCNT_SHIFT) + 1;
        let offsetl = if bpp < 8 { 1 } else { 2 };
        let skipx_total = (pre0 & PRE0_SKIPX_MASK) >> PRE0_SKIPX_SHIFT;
        let tllsb = (self.regs[(REG_CECONTROL / 4) as usize] & CECONTROL_PDCLSB_MASK)
            >> CECONTROL_PDCLSB_SHIFT;
        let mut pdata = source;
        let mut ycur = y;
        let mut work = 0u64;
        'rows: for _ in 0..rows {
            let mut reader = VramBitReader {
                addr: pdata,
                bit: 0,
            };
            let offset = reader.read(ram, offsetl * 8);
            let lastaddr = pdata.wrapping_add((offset + 2) << 2);
            let mut xcur = x;
            let mut skipx = skipx_total;
            loop {
                if !self.charge_cel_work(&mut work) {
                    break 'rows;
                }
                let mut kind = reader.read(ram, 2);
                if reader.addr >= lastaddr {
                    kind = PACK_EOL;
                }
                let mut count = reader.read(ram, 6) + 1;
                if skipx > 0 && kind != PACK_EOL {
                    let skipped = skipx.min(count);
                    match kind {
                        PACK_LITERAL => reader.skip(bpp * skipped),
                        PACK_PACKED if skipped == count => reader.skip(bpp),
                        _ => {}
                    }
                    skipx -= skipped;
                    count -= skipped;
                    if count == 0 {
                        continue;
                    }
                }
                match kind {
                    PACK_EOL => break,
                    PACK_LITERAL => {
                        for _ in 0..count {
                            if !self.charge_cel_work(&mut work) {
                                break 'rows;
                            }
                            let raw = reader.read(ram, bpp) as u16;
                            self.draw_packed_texel(ram, cel, pre0, tllsb, raw, &mut xcur, ycur);
                        }
                    }
                    PACK_TRANSPARENT => xcur = xcur.saturating_add(count as i32),
                    PACK_PACKED => {
                        let raw = reader.read(ram, bpp) as u16;
                        for _ in 0..count {
                            if !self.charge_cel_work(&mut work) {
                                break 'rows;
                            }
                            self.draw_packed_texel(ram, cel, pre0, tllsb, raw, &mut xcur, ycur);
                        }
                    }
                    _ => {}
                }
            }
            pdata = lastaddr;
            ycur += 1;
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_packed_texel(
        &mut self,
        ram: &mut [u8],
        cel: &CelPipeline,
        pre0: u32,
        tllsb: u32,
        raw: u16,
        xcur: &mut i32,
        ycur: i32,
    ) {
        let dec = self.pdec(cel.flags, pre0, tllsb, raw);
        if !dec.transparent {
            self.draw_texel(ram, cel, &dec, *xcur, ycur);
        }
        *xcur = xcur.saturating_add(1);
    }
}

/// MSB-first bit reader over big-endian VRAM, used by packed CELs.
#[derive(Clone, Copy)]
struct VramBitReader {
    addr: u32,
    bit: u32,
}

impl VramBitReader {
    fn read(&mut self, ram: &[u8], n: u32) -> u32 {
        let mut value = 0u32;
        for _ in 0..n.min(32) {
            let byte = ram.get(self.addr as usize).copied().unwrap_or(0);
            value = (value << 1) | ((byte >> (7 - self.bit)) & 1) as u32;
            self.bit += 1;
            if self.bit == 8 {
                self.bit = 0;
                self.addr += 1;
            }
        }
        value
    }

    fn skip(&mut self, n: u32) {
        let total = self.bit + n;
        self.addr += total / 8;
        self.bit = total % 8;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registers_and_id() {
        let mut m = Madam::new();
        assert_eq!(m.peek(REG_ID), MADAM_ID_GREEN_HARDWARE);
        m.poke(REG_MCTL, 0x1234_5678);
        assert_eq!(m.peek(REG_MCTL), 0x1234_5678);
        // 2 MiB DRAM + 1 MiB VRAM.
        assert_eq!(m.peek(REG_MSYSBITS), 0x29);
    }

    #[test]
    fn id_register_is_read_only() {
        let mut m = Madam::new();
        // The boot OS writes this offset many times; the hardware ID stays.
        m.poke(REG_ID, 0xDEAD_BEEF);
        assert_eq!(m.peek(REG_ID), MADAM_ID_GREEN_HARDWARE);
    }

    #[test]
    fn rgb555_expands_into_high_channel_bits() {
        assert_eq!(Madam::rgb555_to_argb(0x7C00), 0xFFF8_0000);
        assert_eq!(Madam::rgb555_to_argb(0x03E0), 0xFF00_F800);
        assert_eq!(Madam::rgb555_to_argb(0x001F), 0xFF00_00F8);
        assert_eq!(Madam::rgb555_to_argb(0), 0xFF00_0000);
    }

    #[test]
    fn memory_size_bits_survive_reset() {
        let mut m = Madam::new();
        m.reset();
        assert_eq!(m.peek(REG_MSYSBITS), 0x29);
    }

    /// Configure MADAM so the VDL walker and bitmap DMA run.
    fn enable_video(m: &mut Madam) {
        m.poke(REG_MCTL, MCTL_CLUTXEN | MCTL_VSCTXEN);
    }

    /// Two-entry VDL: entry A covers scanlines 5..20, entry B starts on the
    /// first visible scanline (21) with a bitmap override at 0x100.
    fn write_visible_vdl(vram: &mut [u8], cdw_b: u32) {
        write_vdl_entry(vram, 0x40, 16 | CDW_ENVIDDMA, 0, 0x60);
        write_vdl_entry(vram, 0x60, cdw_b, 0x100, 0);
    }

    #[test]
    fn vdl_renders_visible_lines_with_interleaved_bitmap() {
        let mut m = Madam::new();
        enable_video(&mut m);
        m.clut_bypass = true;
        let mut vram = vec![0u8; 0x2000];
        write_visible_vdl(&mut vram, 200 | (1 << 16) | CDW_ENVIDDMA);
        // Even line of the pair: pixels 0 and 1 are one word apart.
        vram[0x100..0x102].copy_from_slice(&0xFC00u16.to_be_bytes());
        vram[0x104..0x106].copy_from_slice(&0x83E0u16.to_be_bytes());
        // Odd line of the pair shares the same 32-bit words.
        vram[0x102..0x104].copy_from_slice(&0x801Fu16.to_be_bytes());
        m.poke(REG_VDL_HEAD, 0x40);
        m.render_frame(&vram);
        assert_eq!(m.stats.vdl_frames, 1);
        // Scanline 21 is framebuffer row 0.
        assert_eq!(m.framebuffer[0], Madam::rgb555_to_argb(0x7C00));
        assert_eq!(m.framebuffer[1], Madam::rgb555_to_argb(0x03E0));
        assert_eq!(m.framebuffer[MAX_WIDTH], Madam::rgb555_to_argb(0x001F));
        // Rows outside the visible window keep the background.
        assert_eq!(
            m.framebuffer[NTSC_VISIBLE_HEIGHT as usize * MAX_WIDTH],
            m.background_color
        );
    }

    fn write_vdl_entry(vram: &mut [u8], addr: usize, cdw: u32, bitmap: u32, next: u32) {
        for (i, w) in [cdw, bitmap, 0, next].iter().enumerate() {
            let a = addr + i * 4;
            vram[a..a + 4].copy_from_slice(&w.to_be_bytes());
        }
    }

    #[test]
    fn vdl_requires_clut_and_video_dma() {
        // Without MCTL CLUTXEN the display list is not walked.
        let mut m = Madam::new();
        let mut vram = vec![0u8; 0x2000];
        write_visible_vdl(&mut vram, 200 | (1 << 16) | CDW_ENVIDDMA);
        m.poke(REG_VDL_HEAD, 0x40);
        m.render_frame(&vram);
        assert_eq!(m.stats.vdl_entries, 0);

        // With CLUT DMA but without ENVIDDMA the visible line is black.
        let mut m = Madam::new();
        m.poke(REG_MCTL, MCTL_CLUTXEN | MCTL_VSCTXEN);
        m.clut_bypass = true;
        let mut vram = vec![0u8; 0x2000];
        write_visible_vdl(&mut vram, 200 | (1 << 16));
        vram[0x100..0x102].copy_from_slice(&0xFC00u16.to_be_bytes());
        m.poke(REG_VDL_HEAD, 0x40);
        m.render_frame(&vram);
        assert_eq!(m.stats.vdl_entries, 2);
        assert_eq!(m.framebuffer[0], 0xFF00_0000);
    }

    #[test]
    fn vdl_entry_lasts_persist_lines() {
        let mut m = Madam::new();
        enable_video(&mut m);
        m.clut_bypass = true;
        let mut vram = vec![0u8; 0x2000];
        // Entry A covers 5..20, entry B one visible line, entry C the next.
        write_vdl_entry(&mut vram, 0x40, 16 | CDW_ENVIDDMA, 0, 0x60);
        write_vdl_entry(&mut vram, 0x60, 1 | (1 << 16) | CDW_ENVIDDMA, 0x100, 0x80);
        write_vdl_entry(&mut vram, 0x80, 1 | (1 << 16) | CDW_ENVIDDMA, 0x200, 0);
        vram[0x100..0x102].copy_from_slice(&0xFC00u16.to_be_bytes());
        vram[0x200..0x202].copy_from_slice(&0x83E0u16.to_be_bytes());
        m.poke(REG_VDL_HEAD, 0x40);
        m.render_frame(&vram);
        // B starts on row 0 (scanline 21) and C on row 1 (scanline 22).
        assert_eq!(m.framebuffer[0], Madam::rgb555_to_argb(0x7C00));
        assert_eq!(m.framebuffer[MAX_WIDTH], Madam::rgb555_to_argb(0x03E0));
    }

    #[test]
    fn vdl_zero_persist_entry_holds_the_walker() {
        let mut m = Madam::new();
        enable_video(&mut m);
        let mut vram = vec![0u8; 0x2000];
        write_vdl_entry(&mut vram, 0x40, 16 | CDW_ENVIDDMA, 0, 0x60);
        // A zero persist length means "display forever": the next entry is
        // never loaded (matching the hardware's line counter condition).
        write_vdl_entry(&mut vram, 0x60, (1 << 16) | CDW_ENVIDDMA, 0x100, 0x80);
        write_vdl_entry(&mut vram, 0x80, 10 | (1 << 16) | CDW_ENVIDDMA, 0x200, 0);
        m.poke(REG_VDL_HEAD, 0x40);
        m.render_frame(&vram);
        assert_eq!(m.vdl.current_entry, 0x60);
        assert_eq!(m.stats.vdl_entries, 2);
    }

    #[test]
    fn vdl_display_control_word_switches_clut_mode() {
        let mut m = Madam::new();
        enable_video(&mut m);
        let mut vram = vec![0u8; 0x2000];
        write_vdl_entry(&mut vram, 0x40, 16 | CDW_ENVIDDMA, 0, 0x60);
        // Entry B loads one display control word with CLUT bypass set.
        write_vdl_entry(
            &mut vram,
            0x60,
            200 | (1 << 16) | (1 << 9) | CDW_ENVIDDMA,
            0x100,
            0,
        );
        vram[0x70..0x74].copy_from_slice(&((6u32 << 29) | VDL_CLUT_BYPASS).to_be_bytes());
        m.poke(REG_VDL_HEAD, 0x40);
        m.render_frame(&vram);
        assert!(m.clut_bypass);
        // The VDL frame buffer is 16 bpp in both CLUT and bypass modes.
        assert_eq!(m.display_bpp, 2);
        assert_eq!(m.display_width, 320);
    }

    #[test]
    fn vdl_field_progression_restarts_walker() {
        let mut m = Madam::new();
        enable_video(&mut m);
        m.clut_bypass = true;
        let mut vram = vec![0u8; 0x2000];
        write_visible_vdl(&mut vram, 200 | (1 << 16) | CDW_ENVIDDMA);
        vram[0x100..0x102].copy_from_slice(&0xFC00u16.to_be_bytes());
        m.poke(REG_VDL_HEAD, 0x40);
        m.render_frame(&vram);
        assert_eq!(m.vdl.field_parity, 1);
        assert_eq!(m.stats.vdl_frames, 1);
        assert_eq!(m.stats.vdl_entries, 2);
        assert_eq!(m.stats.vdl_lines, NTSC_FIELD_LINES as u64);
        assert_eq!(m.framebuffer[0], Madam::rgb555_to_argb(0x7C00));
        m.render_frame(&vram);
        assert_eq!(m.vdl.field_parity, 0);
        assert_eq!(m.stats.vdl_frames, 2);
        assert_eq!(m.stats.vdl_entries, 4);
        assert_eq!(m.framebuffer[0], Madam::rgb555_to_argb(0x7C00));
    }

    #[test]
    fn vdl_vint_gating_from_display_control() {
        let mut m = Madam::new();
        enable_video(&mut m);
        let mut vram = vec![0u8; 0x1000];
        // One long entry with a display control word: VI ON, and VI off for
        // the first line only.
        write_vdl_entry(&mut vram, 0x40, 200 | (1 << 9), 0, 0);
        let ctrl = (6u32 << 29) | VDL_VI_ON | VDL_VI_OFF_1_LINE;
        vram[0x50..0x54].copy_from_slice(&ctrl.to_be_bytes());
        m.poke(REG_VDL_HEAD, 0x40);
        m.render_frame(&vram);
        // Lines 5..262 are 258 interrupt opportunities; line 5 is suppressed.
        assert_eq!(m.stats.vdl_vints, 257);
        assert_eq!(m.vdl.display_ctrl & VDL_VI_OFF_1_LINE, 0);
        assert!(m.vdl.vint);

        // Without VI ON no interrupt is asserted.
        let mut m = Madam::new();
        enable_video(&mut m);
        let mut vram = vec![0u8; 0x1000];
        write_vdl_entry(&mut vram, 0x40, 200 | (1 << 9), 0, 0);
        vram[0x50..0x54].copy_from_slice(&(6u32 << 29).to_be_bytes());
        m.poke(REG_VDL_HEAD, 0x40);
        m.render_frame(&vram);
        assert_eq!(m.stats.vdl_vints, 0);
        assert!(!m.vdl.vint);
    }

    #[test]
    fn cel_scales_two_by_two_to_four_by_four() {
        let mut m = Madam::new();
        let mut ram = vec![0u8; 0x1000];
        // Source: 2x2 16 bpp pixels (blue, green / red, white) with the
        // hardware's 8-byte source row stride.
        let pixels: [u16; 4] = [0x001F, 0x03E0, 0x7C00, 0x7FFF];
        for (i, p) in pixels.iter().enumerate() {
            let a = 0x400 + (i / 2) * 8 + (i % 2) * 2;
            ram[a..a + 2].copy_from_slice(&p.to_be_bytes());
        }
        // CCoB at 0x200: LAST | CCBPRE | LDSIZE.
        let flags = CCB_LAST | CCB_CCBPRE | CCB_LDSIZE | CCB_SPABS | CCB_PPABS;
        let words = [flags, 0, 0x400, 0, 0, 0];
        for (i, w) in words.iter().enumerate() {
            let a = 0x200 + i * 4;
            ram[a..a + 4].copy_from_slice(&w.to_be_bytes());
        }
        // LDSIZE: HDX=2.0, HDY=0, VDX=0, VDY=2.0 (16.16 shifted by 4 in the CCoB).
        let cursor = 0x200 + 24;
        for (i, w) in [2u32 << 20, 0, 0, 2u32 << 16].iter().enumerate() {
            let a = cursor + i * 4;
            ram[a..a + 4].copy_from_slice(&w.to_be_bytes());
        }
        // PRE0: 16 bpp direct color, height-1 = 1; PRE1: width-1 = 1 and
        // blue-LSB mode 1 (keep the decoded pixel's own LSB).
        let a = cursor + 16;
        ram[a..a + 4].copy_from_slice(&(0x46u32 | PRE0_LINEAR).to_be_bytes());
        ram[a + 4..a + 8].copy_from_slice(&(1u32 | (1 << 12)).to_be_bytes());

        m.poke(REG_SPRSTRT, 0x200);
        m.run_pending_cel(&mut ram);
        assert_eq!(m.stats.cel_count, 1);
        assert_eq!(m.stats.cel_pixels, 16);
        // 4x4 nearest-neighbour: each source pixel becomes a 2x2 block.
        assert_eq!(m.framebuffer[0], Madam::rgb555_to_argb(0x001F));
        assert_eq!(m.framebuffer[1], Madam::rgb555_to_argb(0x001F));
        assert_eq!(m.framebuffer[2], Madam::rgb555_to_argb(0x03E0));
        assert_eq!(m.framebuffer[MAX_WIDTH], Madam::rgb555_to_argb(0x001F));
        assert_eq!(m.framebuffer[2 * MAX_WIDTH], Madam::rgb555_to_argb(0x7C00));
        // Destination VRAM is written too.
        assert_eq!(u16::from_be_bytes([ram[0], ram[1]]), 0x001F);
    }

    #[test]
    fn cel_list_reports_bounding_range_of_direct_vram_writes() {
        // CR-R4-07 observation support: MADAM CEL blits mutate the shared
        // RAM slice directly. Report their bounding range once per list.
        let mut m = Madam::new();
        let mut ram = vec![0u8; 0x1000];
        ram[0x400..0x402].copy_from_slice(&0x001Fu16.to_be_bytes());
        let flags = CCB_LAST | CCB_CCBPRE | CCB_SPABS | CCB_PPABS;
        for (i, w) in [flags, 0, 0x400, 0, 0, 0].iter().enumerate() {
            let a = 0x200 + i * 4;
            ram[a..a + 4].copy_from_slice(&w.to_be_bytes());
        }
        let cursor = 0x200 + 24;
        ram[cursor..cursor + 4].copy_from_slice(&(0x46u32 | PRE0_LINEAR).to_be_bytes());
        ram[cursor + 4..cursor + 8].copy_from_slice(&(1u32 | (1 << 12)).to_be_bytes());
        assert_eq!(m.take_cel_write_bbox(), None);
        m.poke(REG_SPRSTRT, 0x200);
        m.run_pending_cel(&mut ram);
        assert!(m.stats.cel_pixels > 0);
        assert_eq!(m.take_cel_write_bbox(), Some((0, 2)), "pixels at VRAM 0");
        assert_eq!(m.take_cel_write_bbox(), None, "consumed once");
    }

    #[test]
    fn cel_bbox_ignores_out_of_range_vram_writes() {
        let mut m = Madam::new();
        let mut ram = vec![0u8; 0x1000];
        m.poke(REG_REGCTL3, ram.len() as u32);
        let cel = CelPipeline::default();
        let dec = PixDec {
            color: 0x1234,
            amv: 0,
            raw_vh: 0,
            transparent: false,
        };
        m.draw_texel(&mut ram, &cel, &dec, 0, 0);
        assert_eq!(m.take_cel_write_bbox(), None);
    }

    #[test]
    fn cel_list_is_walked_and_counted() {
        let mut m = Madam::new();
        let mut vram = vec![0u8; 0x4000];
        // CCoB at 0x200: LAST | CCBPRE
        let words = [CCB_LAST | CCB_CCBPRE, 0, 0, 0, 0, 0, 0x0000_0006, 0];
        for (i, w) in words.iter().enumerate() {
            let a = 0x200 + i * 4;
            vram[a..a + 4].copy_from_slice(&w.to_be_bytes());
        }
        m.poke(REG_SPRSTRT, 0x200);
        m.run_pending_cel(&mut vram);
        assert_eq!(m.stats.cel_count, 1);
    }

    fn write_cel(ram: &mut [u8], flags: u32, source: u32, pre0: u32, pre1: u32) {
        let words = [flags, 0, source, 0, 0, 0, pre0, pre1];
        for (i, w) in words.iter().enumerate() {
            let a = 0x200 + i * 4;
            ram[a..a + 4].copy_from_slice(&w.to_be_bytes());
        }
    }

    #[test]
    fn cel_source_row_stride_uses_woffset() {
        let mut m = Madam::new();
        let mut ram = vec![0u8; 0x1000];
        // 1x2 16 bpp: row 0 is red, row 1 is green.
        ram[0x400..0x402].copy_from_slice(&0x7C00u16.to_be_bytes());
        ram[0x410..0x412].copy_from_slice(&0x03E0u16.to_be_bytes());
        // PRE1 word offset 2 -> (2 + 2) * 4 = 16 byte row stride. Direct
        // color 16 bpp and blue-LSB mode 1 keep both source pixels intact.
        let pre0 = 6 | (1 << 6) | PRE0_LINEAR;
        write_cel(
            &mut ram,
            CCB_LAST | CCB_CCBPRE | CCB_SPABS,
            0x400,
            pre0,
            (2 << 16) | (1 << 12),
        );
        m.poke(REG_SPRSTRT, 0x200);
        m.run_pending_cel(&mut ram);
        assert_eq!(m.framebuffer[0], Madam::rgb555_to_argb(0x7C00));
        assert_eq!(m.framebuffer[MAX_WIDTH], Madam::rgb555_to_argb(0x03E0));
    }

    #[test]
    fn cel_plut_load_is_limited_to_the_bit_depth() {
        let mut m = Madam::new();
        let mut ram = vec![0u8; 0x1000];
        for i in 0..40u16 {
            let a = 0x600 + i as usize * 2;
            ram[a..a + 2].copy_from_slice(&i.to_be_bytes());
        }
        m.plut[40] = 0x1234;
        // 16 bpp loads 32 PLUT entries.
        write_cel(
            &mut ram,
            CCB_LAST | CCB_CCBPRE | CCB_SPABS | CCB_PPABS | CCB_LDPLUT,
            0x400,
            6,
            0,
        );
        ram[0x20c..0x210].copy_from_slice(&0x600u32.to_be_bytes());
        m.poke(REG_SPRSTRT, 0x200);
        m.run_pending_cel(&mut ram);
        assert_eq!(m.plut[0], 0);
        assert_eq!(m.plut[31], 31);
        assert_eq!(m.plut[32], 0);
        assert_eq!(m.plut[40], 0x1234);
    }

    #[test]
    fn cel_6bpp_pixels_cross_byte_boundaries() {
        let mut m = Madam::new();
        let mut ram = vec![0u8; 0x1000];
        // Four 6 bpp pixels 1,2,3,4: 000001 000010 000011 000100.
        ram[0x400..0x403].copy_from_slice(&[0x04, 0x20, 0xC4]);
        for i in 1..=4u16 {
            m.plut[i as usize] = i;
        }
        // PRE0: 6 bpp, height-1 = 0; PRE1: width-1 = 3, blue-LSB mode 1.
        write_cel(
            &mut ram,
            CCB_LAST | CCB_CCBPRE | CCB_SPABS,
            0x400,
            4,
            3 | (1 << 12),
        );
        m.poke(REG_SPRSTRT, 0x200);
        m.run_pending_cel(&mut ram);
        assert_eq!(m.stats.cel_pixels, 4);
        assert_eq!(
            &m.framebuffer[0..4],
            &[
                Madam::rgb555_to_argb(1),
                Madam::rgb555_to_argb(2),
                Madam::rgb555_to_argb(3),
                Madam::rgb555_to_argb(4)
            ]
        );
    }

    #[test]
    fn cel_bpp_zero_decodes_as_one_bpp() {
        let mut m = Madam::new();
        let mut ram = vec![0u8; 0x1000];
        // 1,0,1,0 in the high nibble of the source byte.
        ram[0x400] = 0b1010_0000;
        m.plut[1] = 0x001F;
        // PRE0 bpp field 0, height-1 = 0; PRE1 width-1 = 3, blue-LSB mode 1.
        write_cel(
            &mut ram,
            CCB_LAST | CCB_CCBPRE | CCB_SPABS,
            0x400,
            0,
            3 | (1 << 12),
        );
        m.poke(REG_SPRSTRT, 0x200);
        m.run_pending_cel(&mut ram);
        // Index 0 is the black transparent key, so only the two 1 bits draw.
        assert_eq!(m.stats.cel_pixels, 2);
        assert_eq!(m.framebuffer[0], Madam::rgb555_to_argb(0x001F));
        assert_eq!(m.framebuffer[1], 0xFF00_0000);
        assert_eq!(m.framebuffer[2], Madam::rgb555_to_argb(0x001F));
    }

    #[test]
    fn cel_black_pixels_are_transparent_unless_bgnd() {
        let mut m = Madam::new();
        let mut ram = vec![0u8; 0x1000];
        // 1x1 16 bpp black cel source.
        ram[0x400..0x402].copy_from_slice(&0x0000u16.to_be_bytes());
        m.framebuffer[0] = 0xFFFF_FFFF;
        write_cel(&mut ram, CCB_LAST | CCB_CCBPRE | CCB_SPABS, 0x400, 6, 0);
        m.poke(REG_SPRSTRT, 0x200);
        m.run_pending_cel(&mut ram);
        // Black without CCB_BGND is the transparent key: nothing is written.
        assert_eq!(m.framebuffer[0], 0xFFFF_FFFF);

        m.framebuffer[0] = 0xFFFF_FFFF;
        write_cel(
            &mut ram,
            CCB_LAST | CCB_CCBPRE | CCB_SPABS | CCB_BGND,
            0x400,
            6,
            0,
        );
        m.poke(REG_SPRSTRT, 0x200);
        m.run_pending_cel(&mut ram);
        // With CCB_BGND black is opaque.
        assert_eq!(m.framebuffer[0], 0xFF00_0000);
    }

    #[test]
    fn cel_overlay_pmode_controls_high_bit() {
        let mut m = Madam::new();
        let mut ram = vec![0u8; 0x1000];
        ram[0x400..0x402].copy_from_slice(&0x001Fu16.to_be_bytes());
        write_cel(
            &mut ram,
            CCB_LAST | CCB_CCBPRE | CCB_SPABS | PMODE_ONE,
            0x400,
            6 | PRE0_LINEAR,
            1 << 12,
        );
        m.poke(REG_SPRSTRT, 0x200);
        m.run_pending_cel(&mut ram);
        // PMODE_ONE forces the projector's high (P-mode) bit.
        assert_eq!(u16::from_be_bytes([ram[0], ram[1]]), 0x801F);

        ram[0x400..0x402].copy_from_slice(&0xFFFFu16.to_be_bytes());
        write_cel(
            &mut ram,
            CCB_LAST | CCB_CCBPRE | CCB_SPABS | PMODE_ZERO,
            0x400,
            6 | PRE0_LINEAR,
            1 << 12,
        );
        m.poke(REG_SPRSTRT, 0x200);
        m.run_pending_cel(&mut ram);
        // PMODE_ZERO clears it.
        assert_eq!(u16::from_be_bytes([ram[0], ram[1]]), 0x7FFF);
    }

    fn read_vram16(ram: &[u8], addr: usize) -> u16 {
        u16::from_be_bytes([ram[addr], ram[addr + 1]])
    }

    fn write_words(ram: &mut [u8], addr: usize, words: &[u32]) {
        for (i, w) in words.iter().enumerate() {
            let a = addr + i * 4;
            ram[a..a + 4].copy_from_slice(&w.to_be_bytes());
        }
    }

    #[test]
    fn regctl_decodes_modulo_and_clip() {
        let mut m = Madam::new();
        // MOD bits 0x14 = 256<<2 (bit 2) + 64<<2 (bit 4) = 1280 bytes.
        m.poke(REG_REGCTL0, 0x0000_0014);
        assert_eq!(m.rmod(), 1280);
        m.poke(REG_REGCTL0, 0x0000_1400);
        assert_eq!(m.wmod(), 1280);
        m.poke(REG_REGCTL1, (239 << 16) | 319);
        assert_eq!(m.clipx(), 319);
        assert_eq!(m.clipy(), 239);
        // With REGCTL1 untouched the window is the whole frame buffer.
        let m = Madam::new();
        assert!(m.pixel_in_clip(319, 239));
        assert!(!m.pixel_in_clip(MAX_WIDTH as i32, 0));
    }

    #[test]
    fn cel_writes_through_regctl3_with_interleaved_layout() {
        let mut m = Madam::new();
        let mut ram = vec![0u8; 0x2000];
        m.poke(REG_REGCTL0, 0x0000_1400); // wmod = 1280 (320 pixels)
        m.poke(REG_REGCTL3, 0x800);
        // 2x2 16 bpp direct color, row stride 16 bytes.
        let pixels = [0x7C00u16, 0x03E0, 0x001F, 0x7FFF];
        for (i, p) in pixels.iter().enumerate() {
            let a = 0x400 + (i / 2) * 16 + (i % 2) * 2;
            ram[a..a + 2].copy_from_slice(&p.to_be_bytes());
        }
        write_cel(
            &mut ram,
            CCB_LAST | CCB_CCBPRE | CCB_SPABS,
            0x400,
            6 | PRE0_LINEAR | (1 << 6),
            1 | (1 << 12) | (2 << 16),
        );
        m.poke(REG_SPRSTRT, 0x200);
        m.run_pending_cel(&mut ram);
        assert_eq!(m.stats.cel_pixels, 4);
        // x advances one 32-bit word; the odd line is the upper halfword.
        assert_eq!(read_vram16(&ram, 0x800), 0x7C00);
        assert_eq!(read_vram16(&ram, 0x804), 0x03E0);
        assert_eq!(read_vram16(&ram, 0x802), 0x001F);
        assert_eq!(read_vram16(&ram, 0x806), 0x7FFF);
    }

    #[test]
    fn cel_clips_to_the_regctl1_window() {
        let mut m = Madam::new();
        let mut ram = vec![0u8; 0x1000];
        m.poke(REG_REGCTL1, 1); // clipx = 1, clipy = 0
        for (i, p) in [0x7C00u16, 0x03E0, 0x001F, 0x7FFF].iter().enumerate() {
            let a = 0x400 + i * 2;
            ram[a..a + 2].copy_from_slice(&p.to_be_bytes());
        }
        write_cel(
            &mut ram,
            CCB_LAST | CCB_CCBPRE | CCB_SPABS,
            0x400,
            6 | PRE0_LINEAR,
            3 | (1 << 12),
        );
        m.poke(REG_SPRSTRT, 0x200);
        m.run_pending_cel(&mut ram);
        assert_eq!(m.framebuffer[0], Madam::rgb555_to_argb(0x7C00));
        assert_eq!(m.framebuffer[1], Madam::rgb555_to_argb(0x03E0));
        assert_eq!(m.framebuffer[2], m.background_color);
        assert_eq!(m.framebuffer[3], m.background_color);
        assert_eq!(m.stats.cel_clipped, 2);
    }

    #[test]
    fn cel_pluta_selects_the_plut_bank() {
        let mut m = Madam::new();
        let mut ram = vec![0u8; 0x1000];
        ram[0x400] = 0b0100_0000; // 1 bpp: pixels 0, 1
        m.plut[4] = 0x7C00;
        m.plut[5] = 0x03E0;
        write_cel(
            &mut ram,
            CCB_LAST | CCB_CCBPRE | CCB_SPABS | (2 << CCB_PLUTA_SHIFT),
            0x400,
            0,
            1 | (1 << 12),
        );
        m.poke(REG_SPRSTRT, 0x200);
        m.run_pending_cel(&mut ram);
        assert_eq!(m.framebuffer[0], Madam::rgb555_to_argb(0x7C00));
        assert_eq!(m.framebuffer[1], Madam::rgb555_to_argb(0x03E0));
    }

    #[test]
    fn cel_linear_8bpp_expands_rgb332() {
        let mut m = Madam::new();
        let mut ram = vec![0u8; 0x1000];
        ram[0x400] = 0xE3; // rrr ggg bb = 111 000 11
        ram[0x401] = 0x1C; // 000 111 00
        write_cel(
            &mut ram,
            CCB_LAST | CCB_CCBPRE | CCB_SPABS,
            0x400,
            5 | PRE0_LINEAR,
            1 | (1 << 12),
        );
        m.poke(REG_SPRSTRT, 0x200);
        m.run_pending_cel(&mut ram);
        assert_eq!(m.framebuffer[0], Madam::rgb555_to_argb(0x7C1F));
        assert_eq!(m.framebuffer[1], Madam::rgb555_to_argb(0x03E0));
    }

    #[test]
    fn cel_linear_16bpp_passes_direct_color() {
        let mut m = Madam::new();
        let mut ram = vec![0u8; 0x1000];
        ram[0x400..0x402].copy_from_slice(&0x7C1Fu16.to_be_bytes());
        ram[0x402..0x404].copy_from_slice(&0x83E0u16.to_be_bytes());
        write_cel(
            &mut ram,
            CCB_LAST | CCB_CCBPRE | CCB_SPABS,
            0x400,
            6 | PRE0_LINEAR,
            1 | (1 << 12),
        );
        m.poke(REG_SPRSTRT, 0x200);
        m.run_pending_cel(&mut ram);
        assert_eq!(m.framebuffer[0], Madam::rgb555_to_argb(0x7C1F));
        assert_eq!(m.framebuffer[1], Madam::rgb555_to_argb(0x83E0));
    }

    #[test]
    fn cel_16bpp_plut_preserves_the_pmode_bit() {
        let mut m = Madam::new();
        let mut ram = vec![0u8; 0x1000];
        m.plut[31] = 0x03E0;
        ram[0x400..0x402].copy_from_slice(&0x801Fu16.to_be_bytes());
        write_cel(
            &mut ram,
            CCB_LAST | CCB_CCBPRE | CCB_SPABS,
            0x400,
            6,
            1 << 12,
        );
        m.poke(REG_SPRSTRT, 0x200);
        m.run_pending_cel(&mut ram);
        assert_eq!(m.framebuffer[0], Madam::rgb555_to_argb(0x83E0));
    }

    #[test]
    fn cel_6bpp_uses_plut_and_the_pmode_bit() {
        let mut m = Madam::new();
        let mut ram = vec![0u8; 0x1000];
        // 6-bit pixel value 0x25: PLUT index 5, p-mode bit 1.
        ram[0x400] = 0x94;
        m.plut[5] = 0x7C00;
        write_cel(
            &mut ram,
            CCB_LAST | CCB_CCBPRE | CCB_SPABS,
            0x400,
            4,
            1 << 12,
        );
        m.poke(REG_SPRSTRT, 0x200);
        m.run_pending_cel(&mut ram);
        assert_eq!(m.framebuffer[0], Madam::rgb555_to_argb(0xFC00));
    }

    #[test]
    fn cel_lrform_reads_the_interleaved_row_pair() {
        let mut m = Madam::new();
        let mut ram = vec![0u8; 0x1000];
        // Row pair 0: even line at +0/+4, odd line at +2/+6.
        ram[0x400..0x402].copy_from_slice(&0x7C00u16.to_be_bytes());
        ram[0x404..0x406].copy_from_slice(&0x03E0u16.to_be_bytes());
        ram[0x402..0x404].copy_from_slice(&0x001Fu16.to_be_bytes());
        ram[0x406..0x408].copy_from_slice(&0x7FFFu16.to_be_bytes());
        write_cel(
            &mut ram,
            CCB_LAST | CCB_CCBPRE | CCB_SPABS,
            0x400,
            6 | PRE0_LINEAR,
            1 | PRE1_LRFORM | (1 << 12),
        );
        m.poke(REG_SPRSTRT, 0x200);
        m.run_pending_cel(&mut ram);
        assert_eq!(m.stats.cel_lrform, 1);
        assert_eq!(m.framebuffer[0], Madam::rgb555_to_argb(0x7C00));
        assert_eq!(m.framebuffer[1], Madam::rgb555_to_argb(0x03E0));
        assert_eq!(m.framebuffer[MAX_WIDTH], Madam::rgb555_to_argb(0x001F));
        assert_eq!(m.framebuffer[MAX_WIDTH + 1], Madam::rgb555_to_argb(0x7FFF));
    }

    /// One-row packed 16 bpp CEL whose stream starts at 0x400.
    fn run_packed(m: &mut Madam, ram: &mut [u8]) {
        write_cel(
            ram,
            CCB_LAST | CCB_CCBPRE | CCB_SPABS | CCB_PACKED,
            0x400,
            6 | PRE0_LINEAR,
            0,
        );
        m.poke(REG_SPRSTRT, 0x200);
        m.run_pending_cel(ram);
    }

    #[test]
    fn cel_packed_literal_run_draws_pixels() {
        let mut m = Madam::new();
        let mut ram = vec![0u8; 0x1000];
        // Offset 2 -> row ends at 0x410. Token: literal, 2 pixels.
        ram[0x400..0x408].copy_from_slice(&[0x00, 0x02, 0x41, 0x7C, 0x00, 0x03, 0xE0, 0x00]);
        run_packed(&mut m, &mut ram);
        assert_eq!(m.stats.cel_packed, 1);
        assert_eq!(m.framebuffer[0], Madam::rgb555_to_argb(0x7C00));
        assert_eq!(m.framebuffer[1], Madam::rgb555_to_argb(0x03E0));
    }

    #[test]
    fn cel_packed_transparent_run_skips_pixels() {
        let mut m = Madam::new();
        m.poke(REG_CECONTROL, 1 << 20); // blue-LSB mode 1
        let mut ram = vec![0u8; 0x1000];
        // Transparent run of 2, then one literal pixel.
        ram[0x400..0x407].copy_from_slice(&[0x00, 0x02, 0x81, 0x40, 0x00, 0x1F, 0x00]);
        run_packed(&mut m, &mut ram);
        assert_eq!(m.framebuffer[0], m.background_color);
        assert_eq!(m.framebuffer[1], m.background_color);
        assert_eq!(m.framebuffer[2], Madam::rgb555_to_argb(0x001F));
    }

    #[test]
    fn cel_packed_run_repeats_one_pixel() {
        let mut m = Madam::new();
        let mut ram = vec![0u8; 0x1000];
        // Packed run of 3 copies of red.
        ram[0x400..0x406].copy_from_slice(&[0x00, 0x02, 0xC2, 0x7C, 0x00, 0x00]);
        run_packed(&mut m, &mut ram);
        for pixel in m.framebuffer.iter().take(3) {
            assert_eq!(*pixel, Madam::rgb555_to_argb(0x7C00));
        }
    }

    #[test]
    fn cel_packed_runs_through_the_pixel_pipeline() {
        let mut m = Madam::new();
        let mut ram = vec![0u8; 0x1000];
        // The projector forces the V bit on both packed pixels.
        m.poke(REG_CECONTROL, B15POS_ONE | B0POS_KEEP);
        // Offset 2 -> row ends at 0x410. Token: literal, 2 pixels.
        ram[0x400..0x408].copy_from_slice(&[0x00, 0x02, 0x41, 0x7C, 0x00, 0x03, 0xE0, 0x00]);
        write_words(
            &mut ram,
            0x200,
            &[
                CCB_LAST | CCB_CCBPRE | CCB_SPABS | CCB_PACKED | CCB_LDPPMP,
                0,
                0x400,
                0,
                0,
                0,
                PPMPC_IDENTITY,
                6 | PRE0_LINEAR,
            ],
        );
        m.poke(REG_SPRSTRT, 0x200);
        m.run_pending_cel(&mut ram);
        assert_eq!(read_vram16(&ram, 0), 0xFC00);
        assert_eq!(read_vram16(&ram, 4), 0x83E0);
    }

    #[test]
    fn cel_affine_rotation_maps_source_pixels() {
        let mut m = Madam::new();
        let mut ram = vec![0u8; 0x1000];
        ram[0x400..0x402].copy_from_slice(&0x7C00u16.to_be_bytes());
        ram[0x402..0x404].copy_from_slice(&0x03E0u16.to_be_bytes());
        let flags = CCB_LAST | CCB_CCBPRE | CCB_LDSIZE | CCB_SPABS | CCB_YOXY;
        write_words(&mut ram, 0x200, &[flags, 0, 0x400, 0, 10 << 16, 10 << 16]);
        // HDX=0, HDY=1.0, VDX=-1.0, VDY=0: a quarter turn.
        write_words(
            &mut ram,
            0x218,
            &[
                0,
                1 << 20,
                (-(1i32 << 16)) as u32,
                0,
                6 | PRE0_LINEAR,
                1 | (1 << 12),
            ],
        );
        m.poke(REG_SPRSTRT, 0x200);
        m.run_pending_cel(&mut ram);
        assert_eq!(m.stats.cel_affine, 1);
        assert_eq!(
            m.framebuffer[10 * MAX_WIDTH + 10],
            Madam::rgb555_to_argb(0x7C00)
        );
        assert_eq!(
            m.framebuffer[11 * MAX_WIDTH + 10],
            Madam::rgb555_to_argb(0x03E0)
        );
    }

    #[test]
    fn cel_skipx_drops_leading_source_pixels() {
        let mut m = Madam::new();
        let mut ram = vec![0u8; 0x1000];
        ram[0x400] = 0b0100_0000;
        m.plut[1] = 0x7C00;
        write_cel(
            &mut ram,
            CCB_LAST | CCB_CCBPRE | CCB_SPABS,
            0x400,
            1 << PRE0_SKIPX_SHIFT,
            1 | (1 << 12),
        );
        m.poke(REG_SPRSTRT, 0x200);
        m.run_pending_cel(&mut ram);
        assert_eq!(m.framebuffer[0], Madam::rgb555_to_argb(0x7C00));
        assert_eq!(m.framebuffer[1], m.background_color);
    }

    #[test]
    fn cel_list_draws_in_order() {
        let mut m = Madam::new();
        let mut ram = vec![0u8; 0x1000];
        ram[0x400..0x402].copy_from_slice(&0x7C00u16.to_be_bytes());
        ram[0x420..0x422].copy_from_slice(&0x03E0u16.to_be_bytes());
        // First CCoB continues at 0x300, second is LAST.
        write_words(
            &mut ram,
            0x200,
            &[
                CCB_NPABS | CCB_CCBPRE | CCB_SPABS,
                0x300,
                0x400,
                0,
                0,
                0,
                6 | PRE0_LINEAR,
                1 << 12,
            ],
        );
        write_words(
            &mut ram,
            0x300,
            &[
                CCB_LAST | CCB_CCBPRE | CCB_SPABS,
                0,
                0x420,
                0,
                0,
                0,
                6 | PRE0_LINEAR,
                1 << 12,
            ],
        );
        m.poke(REG_SPRSTRT, 0x200);
        m.run_pending_cel(&mut ram);
        assert_eq!(m.stats.cel_count, 2);
        // The later CCoB wins at the same destination pixel.
        assert_eq!(m.framebuffer[0], Madam::rgb555_to_argb(0x03E0));
    }

    #[test]
    fn cel_next_pointer_is_word_aligned() {
        let mut m = Madam::new();
        let mut ram = vec![0u8; 0x1000];
        write_words(
            &mut ram,
            0x200,
            &[CCB_NPABS | CCB_CCBPRE | CCB_SKIP, 0x303, 0, 0, 0, 0, 0, 0],
        );
        write_words(
            &mut ram,
            0x300,
            &[CCB_LAST | CCB_CCBPRE | CCB_SKIP, 0, 0, 0, 0, 0, 0, 0],
        );
        m.poke(REG_SPRSTRT, 0x200);
        m.run_pending_cel(&mut ram);
        assert_eq!(m.stats.cel_skipped, 2);
        // The low pointer bits are ignored, not used as an address.
        assert_eq!(m.peek(REG_CURRENT_CCB), 0x300);
    }

    #[test]
    fn cel_yoxy_latches_and_reuses_the_position() {
        let mut m = Madam::new();
        let mut ram = vec![0u8; 0x1000];
        ram[0x400..0x402].copy_from_slice(&0x7C00u16.to_be_bytes());
        ram[0x420..0x422].copy_from_slice(&0x03E0u16.to_be_bytes());
        write_words(
            &mut ram,
            0x200,
            &[
                CCB_NPABS | CCB_CCBPRE | CCB_SPABS | CCB_YOXY,
                0x300,
                0x400,
                0,
                5 << 16,
                6 << 16,
                6 | PRE0_LINEAR,
                1 << 12,
            ],
        );
        // No YOXY: reuse the latched position (the X/Y words are ignored).
        write_words(
            &mut ram,
            0x300,
            &[
                CCB_LAST | CCB_CCBPRE | CCB_SPABS,
                0,
                0x420,
                0,
                0,
                0,
                6 | PRE0_LINEAR,
                1 << 12,
            ],
        );
        m.poke(REG_SPRSTRT, 0x200);
        m.run_pending_cel(&mut ram);
        assert_eq!(m.peek(REG_XYPOSH), (5 << 16) | 6);
        assert_eq!(m.peek(REG_XYPOSL), 0);
        assert_eq!(
            m.framebuffer[6 * MAX_WIDTH + 5],
            Madam::rgb555_to_argb(0x03E0)
        );
    }

    /// PPMPC setting that leaves 5-bit channels unchanged: mask scalar
    /// `x * 8 / 8`, foreground from the CEL pixel, no blend colour.
    const PPMPC_IDENTITY: u32 = (7 << 10) | (3 << 8);

    /// Write a CCoB at 0x200 that loads a PPMPC word and its preamble.
    fn write_ppmpc_cel(ram: &mut [u8], flags: u32, source: u32, ppmpc: u32, pre0: u32, pre1: u32) {
        write_words(
            ram,
            0x200,
            &[
                flags | CCB_LAST | CCB_CCBPRE | CCB_SPABS | CCB_LDPPMP,
                0,
                source,
                0,
                0,
                0,
                ppmpc,
                pre0,
                pre1,
            ],
        );
    }

    /// One 16 bpp direct-colour texel at 0x400 with blue-LSB mode 1.
    fn one_texel(ram: &mut [u8], pixel: u16) {
        ram[0x400..0x402].copy_from_slice(&pixel.to_be_bytes());
    }

    #[test]
    fn amv_maps_and_mask_scalar_match_hardware() {
        // The mask scalar multiplies by (mxf + 1) and shifts by PDV(dv):
        // dv 1..3 shift by 1..3, dv 0 shifts by 4.
        assert_eq!(pscalar(7, 3, 31), 31);
        assert_eq!(pscalar(0, 0, 31), 1);
        assert_eq!(pscalar(1, 2, 31), 15);
        assert_eq!([pdv(0), pdv(1), pdv(2), pdv(3)], [4, 1, 2, 3]);
        // 8 bpp AMV: magnitude 3 (m = 1, mpw = 1) scaled by 73.
        assert_eq!(amv_c8b(0b0110_0000), 219);
        assert_eq!(amv_c8b(0), 0);
        // 16 bpp AMV packs the 3-bit magnitudes as mr:mg:mb.
        assert_eq!(amv_c16b(0b0000_1001_0010_0000), (1 << 6) | (1 << 3) | 1);
    }

    #[test]
    fn cel_ppmpc_bypass_until_a_word_is_latched() {
        let mut m = Madam::new();
        let mut ram = vec![0u8; 0x1000];
        one_texel(&mut ram, 0x7C00);
        // No PPMPC word: the decoded colour reaches the frame buffer.
        write_cel(
            &mut ram,
            CCB_LAST | CCB_CCBPRE | CCB_SPABS,
            0x400,
            6 | PRE0_LINEAR,
            1 << 12,
        );
        m.poke(REG_SPRSTRT, 0x200);
        m.run_pending_cel(&mut ram);
        assert_eq!(m.framebuffer[0], Madam::rgb555_to_argb(0x7C00));

        // A latched zero PPMPC engages the processor: its mask scalar
        // divides each channel by 16, so red 31 becomes 1.
        let mut m = Madam::new();
        let mut ram = vec![0u8; 0x1000];
        one_texel(&mut ram, 0x7C00);
        write_ppmpc_cel(&mut ram, 0, 0x400, 0, 6 | PRE0_LINEAR, 1 << 12);
        m.poke(REG_SPRSTRT, 0x200);
        m.run_pending_cel(&mut ram);
        assert_eq!(m.stats.cel_ppmpc, 1);
        assert_eq!(m.framebuffer[0], Madam::rgb555_to_argb(0x0400));
    }

    #[test]
    fn cel_ppmpc_mask_scalar_multiplies_channels() {
        let mut m = Madam::new();
        let mut ram = vec![0u8; 0x1000];
        one_texel(&mut ram, 0x7C00);
        // mxf = 1, dv = 2: 31 * 2 >> 2 = 15.
        write_ppmpc_cel(
            &mut ram,
            0,
            0x400,
            (1 << 10) | (2 << 8),
            6 | PRE0_LINEAR,
            1 << 12,
        );
        m.poke(REG_SPRSTRT, 0x200);
        m.run_pending_cel(&mut ram);
        assert_eq!(m.framebuffer[0], Madam::rgb555_to_argb(15 << 10));
    }

    #[test]
    fn cel_ppmpc_av_blend_adds_colour() {
        let mut m = Madam::new();
        let mut ram = vec![0u8; 0x1000];
        one_texel(&mut ram, 0x7C00);
        // AV = 0b01000: dv3 = 1 so the blend colour is 8 >> 1 = 4 on every
        // channel; the CEL pixel is red (31, 0, 0).
        let av = 8u32;
        let ppmpc = PPMPC_IDENTITY | (1 << 6) | (av << 1);
        write_ppmpc_cel(&mut ram, CCB_USEAV, 0x400, ppmpc, 6 | PRE0_LINEAR, 1 << 12);
        m.poke(REG_SPRSTRT, 0x200);
        m.run_pending_cel(&mut ram);
        // (31, 0, 0) + (4, 4, 4), clamped: (31, 4, 4).
        assert_eq!(m.framebuffer[0], Madam::rgb555_to_argb(0x7C84));

        // With AV nCLIP set the sum is not clamped and wraps into 5 bits:
        // (31 + 6) & 31 = 5, giving (5, 6, 6).
        let mut m = Madam::new();
        let mut ram = vec![0u8; 0x1000];
        one_texel(&mut ram, 0x7C00);
        write_ppmpc_cel(
            &mut ram,
            CCB_USEAV,
            0x400,
            PPMPC_IDENTITY | (1 << 6) | (12 << 1),
            6 | PRE0_LINEAR,
            1 << 12,
        );
        m.poke(REG_SPRSTRT, 0x200);
        m.run_pending_cel(&mut ram);
        assert_eq!(m.framebuffer[0], Madam::rgb555_to_argb(0x14C6));
    }

    #[test]
    fn cel_ppmpc_reads_the_destination_pixel() {
        let mut m = Madam::new();
        let mut ram = vec![0u8; 0x1000];
        one_texel(&mut ram, 0x7C00);
        m.poke(REG_REGCTL2, 0x800);
        m.poke(REG_REGCTL3, 0x800);
        // Destination already holds green.
        ram[0x800..0x802].copy_from_slice(&0x03E0u16.to_be_bytes());
        // 1S selects the frame buffer as input 1 and the identity scalar.
        write_ppmpc_cel(
            &mut ram,
            0,
            0x400,
            PPMPC_IDENTITY | PPMPC_1S,
            6 | PRE0_LINEAR,
            1 << 12,
        );
        m.poke(REG_SPRSTRT, 0x200);
        m.run_pending_cel(&mut ram);
        // The CEL pixel is red, but the processor copied the destination.
        assert_eq!(read_vram16(&ram, 0x800), 0x03E0);
        assert_eq!(m.framebuffer[0], Madam::rgb555_to_argb(0x03E0));
    }

    #[test]
    fn cel_ppmpc_selects_the_word_by_pmode_bit() {
        // PMODE is applied to the pixel before it selects between the two
        // 16-bit PPMPC settings: PMODE_ONE forces bit 15, so the upper
        // (zero) word takes over.
        let run = |pmode: u32| {
            let mut m = Madam::new();
            let mut ram = vec![0u8; 0x1000];
            one_texel(&mut ram, 0x7C00);
            write_ppmpc_cel(
                &mut ram,
                pmode,
                0x400,
                PPMPC_IDENTITY,
                6 | PRE0_LINEAR,
                1 << 12,
            );
            m.poke(REG_SPRSTRT, 0x200);
            m.run_pending_cel(&mut ram);
            read_vram16(&ram, 0)
        };
        // Lower word: the identity scalar keeps red.
        assert_eq!(run(PMODE_PDC), 0x7C00);
        // Upper word is zero: its mask scalar divides by 16, so 31 becomes 1.
        assert_eq!(run(PMODE_ONE), 0x0400);
    }

    #[test]
    fn cel_projector_b15pos_b0pos_select_vh_bits() {
        let run = |cecontrol: u32, pre1: u32| {
            let mut m = Madam::new();
            let mut ram = vec![0u8; 0x1000];
            one_texel(&mut ram, 0x001F);
            m.poke(REG_CECONTROL, cecontrol);
            write_ppmpc_cel(&mut ram, 0, 0x400, PPMPC_IDENTITY, 6 | PRE0_LINEAR, pre1);
            m.poke(REG_SPRSTRT, 0x200);
            m.run_pending_cel(&mut ram);
            read_vram16(&ram, 0)
        };
        // The decoder clears the blue LSB (TLLSB mode 0); the projector then
        // forces V high and H low.
        assert_eq!(run(B15POS_ONE | B0POS_ZERO, 0), 0x801E);
        // TLLSB mode 1 keeps the pixel's own LSB, so B0POS decides it.
        assert_eq!(run(B15POS_KEEP | B0POS_ZERO, 1 << 12), 0x001E);
        assert_eq!(run(B15POS_KEEP | B0POS_ONE, 1 << 12), 0x001F);
        assert_eq!(run(B15POS_KEEP | B0POS_PIXC, 1 << 12), 0x001F);
    }

    #[test]
    fn cel_plutpos_selects_pixel_or_origin_vh() {
        // X = 1.0001 in 16.16: destination pixel 1 and an odd origin, so the
        // origin's H bit is 1.
        let run = |plutpos: bool| {
            let mut m = Madam::new();
            let mut ram = vec![0u8; 0x1000];
            one_texel(&mut ram, 0x7C00);
            m.poke(REG_CECONTROL, B15POS_KEEP | B0POS_KEEP);
            let flags = if plutpos { CCB_PLUTPOS } else { 0 } | CCB_YOXY;
            write_words(
                &mut ram,
                0x200,
                &[
                    flags | CCB_LAST | CCB_CCBPRE | CCB_SPABS | CCB_LDPPMP,
                    0,
                    0x400,
                    0,
                    (1 << 16) | 1,
                    0,
                    PPMPC_IDENTITY,
                    6 | PRE0_LINEAR,
                    0,
                ],
            );
            m.poke(REG_SPRSTRT, 0x200);
            m.run_pending_cel(&mut ram);
            read_vram16(&ram, 4)
        };
        // The origin's H bit reaches the output when PLUTPOS is clear; with
        // PLUTPOS the V/H bits come from the decoded pixel (both zero).
        assert_eq!(run(false), 0x7C01);
        assert_eq!(run(true), 0x7C00);
    }

    #[test]
    fn cel_swap_hv_exchanges_vh_bits() {
        let run = |pre1: u32| {
            let mut m = Madam::new();
            let mut ram = vec![0u8; 0x1000];
            one_texel(&mut ram, 0x7C00);
            m.poke(REG_CECONTROL, CECONTROL_SWAPHV | B15POS_KEEP | B0POS_KEEP);
            write_words(
                &mut ram,
                0x200,
                &[
                    CCB_YOXY | CCB_LAST | CCB_CCBPRE | CCB_SPABS | CCB_LDPPMP,
                    0,
                    0x400,
                    0,
                    (1 << 16) | 1,
                    0,
                    PPMPC_IDENTITY,
                    6 | PRE0_LINEAR,
                    pre1,
                ],
            );
            m.poke(REG_SPRSTRT, 0x200);
            m.run_pending_cel(&mut ram);
            read_vram16(&ram, 4)
        };
        // The origin H bit (bit 0) moves to the V position.
        assert_eq!(run(0), 0xFC00);
        // PRE1_NOSWAP keeps the bits in place.
        assert_eq!(run(PRE1_NOSWAP), 0x7C01);
    }

    #[test]
    fn cel_perspective_shear_draws_texel_quads() {
        let mut m = Madam::new();
        let mut ram = vec![0u8; 0x1000];
        one_texel(&mut ram, 0x7C00);
        // H = (1, 0), V = (0, 1) and HDDX = 2: the H vector grows by two
        // pixels per source row, so the single texel projects to a trapezoid
        // two pixels wide on its second half.
        let flags = CCB_YOXY | CCB_LAST | CCB_CCBPRE | CCB_SPABS | CCB_LDSIZE | CCB_LDPRS;
        write_words(
            &mut ram,
            0x200,
            &[
                flags,
                0,
                0x400,
                0,
                0,
                0,
                (1 << 16) << 4,
                0,
                0,
                1 << 16,
                (2 << 16) << 4,
                0,
                6 | PRE0_LINEAR,
                0,
            ],
        );
        m.poke(REG_SPRSTRT, 0x200);
        m.run_pending_cel(&mut ram);
        assert_eq!(m.stats.cel_perspective, 1);
        assert_eq!(m.stats.cel_unsupported, 0);
        assert_eq!(m.stats.cel_culled, 0);
        assert_eq!(m.stats.cel_pixels, 2);
        assert_eq!(m.framebuffer[0], Madam::rgb555_to_argb(0x7C00));
        assert_eq!(m.framebuffer[1], Madam::rgb555_to_argb(0x7C00));
        assert_eq!(m.framebuffer[2], m.background_color);
    }

    #[test]
    fn cel_perspective_work_stays_within_budget() {
        let mut m = Madam::new();
        let mut ram = vec![0u8; 0x1000];
        one_texel(&mut ram, 0x7C00);
        // A 1024x1024 CEL whose H vector grows every row: each texel's quad
        // covers an ever larger slice of the screen, so an unbudgeted fill
        // would perform ~1e11 pixel writes from one CCoB.
        let flags =
            CCB_YOXY | CCB_LAST | CCB_CCBPRE | CCB_SPABS | CCB_LDSIZE | CCB_LDPRS | CCB_BGND;
        write_words(
            &mut ram,
            0x200,
            &[
                flags,
                0,
                0x400,
                0,
                0,
                0,
                (1 << 16) << 4,
                (1 << 16) << 4,
                (1024 << 16),
                0,
                (4096 << 16) << 4,
                (480 << 16) << 4,
                6 | PRE0_LINEAR | (1023 << PRE0_VCNT_SHIFT),
                1023,
            ],
        );
        m.poke(REG_SPRSTRT, 0x200);
        m.run_pending_cel(&mut ram);
        assert_eq!(m.stats.cel_perspective, 1);
        assert_eq!(m.stats.cel_budget_exceeded, 1);
        assert!(m.stats.cel_work <= CEL_WORK_BUDGET);
    }

    #[test]
    fn cel_perspective_charges_transparent_texels_against_budget() {
        // Fully transparent source (all zero, no CCB_BGND) with HDDX = 1.
        // Before the fix a transparent texel was never charged, so a
        // 1024x1024 CEL ran ~1M uncharged iterations and the per-CEL budget
        // never fired.
        let run = |vcount: u32| {
            let mut m = Madam::new();
            let mut ram = vec![0u8; 0x1000];
            let flags = CCB_YOXY | CCB_LAST | CCB_CCBPRE | CCB_SPABS | CCB_LDSIZE | CCB_LDPRS;
            write_words(
                &mut ram,
                0x200,
                &[
                    flags,
                    0,
                    0x400,
                    0,
                    0,
                    0,
                    (1 << 16) << 4,
                    0,
                    0,
                    1 << 16,
                    (1 << 16) << 4,
                    0,
                    6 | PRE0_LINEAR | (vcount << PRE0_VCNT_SHIFT),
                    1023,
                ],
            );
            m.poke(REG_SPRSTRT, 0x200);
            m.run_pending_cel(&mut ram);
            (
                m.stats.cel_perspective,
                m.stats.cel_work,
                m.stats.cel_budget_exceeded,
                m.stats.cel_pixels,
            )
        };

        let (perspective, small_work, small_bail, _) = run(1);
        assert_eq!(perspective, 1);
        assert_eq!(small_bail, 0);
        // 1024 texels in two rows are charged (texel plus two scanline rows
        // each) even though none is drawn.
        assert_eq!(small_work, 2048 * 3);

        let (_, large_work, large_bail, pixels) = run(1023);
        assert!(large_work > small_work, "work grows with texel count");
        assert!(large_work <= CEL_WORK_BUDGET);
        assert_eq!(large_bail, 1, "the budget stops the uncharged-cost cel");
        assert_eq!(pixels, 0, "every texel is transparent");
    }

    #[test]
    fn cel_winding_culls_backfaces() {
        let run = |flags: u32| {
            let mut m = Madam::new();
            let mut ram = vec![0u8; 0x1000];
            one_texel(&mut ram, 0x7C00);
            write_cel(
                &mut ram,
                flags | CCB_LAST | CCB_CCBPRE | CCB_SPABS,
                0x400,
                6 | PRE0_LINEAR,
                1 << 12,
            );
            m.poke(REG_SPRSTRT, 0x200);
            m.run_pending_cel(&mut ram);
            (m.framebuffer[0], m.stats.cel_culled, m.background_color)
        };
        // H = (1, 0), V = (0, 1) is the ACW winding.
        assert_eq!(
            run(CCB_ACW),
            (Madam::rgb555_to_argb(0x7C00), 0, 0xFF00_0000)
        );
        assert_eq!(run(CCB_ACCW), (0xFF00_0000, 1, 0xFF00_0000));
        assert_eq!(
            run(CCB_ACW | CCB_ACCW),
            (Madam::rgb555_to_argb(0x7C00), 0, 0xFF00_0000)
        );
    }

    #[test]
    fn vdl_modulo_table_covers_the_three_bit_field() {
        // The field is three bits wide, so every encoding has an entry.
        assert_eq!(
            PIXELS_PER_LINE_MODULO.len(),
            CDW_FBA_INCR_MODULO_MASK as usize + 1
        );
        for (modulo, &width) in PIXELS_PER_LINE_MODULO.iter().enumerate() {
            // Every entry is a usable line width inside the frame buffer;
            // render_line clips to MAX_WIDTH.
            assert!(width > 0 && width <= MAX_WIDTH as u32, "modulo {modulo}");
            // Two interleaved 16 bpp scanlines occupy width * 4 bytes.
            let base = 0x1000;
            let after_pair = Madam::fba_tick(Madam::fba_tick(base, width), width);
            assert_eq!(after_pair, base + width * 4, "modulo {modulo}");
        }
        // Code 0 is the native width the display resets to.
        assert_eq!(PIXELS_PER_LINE_MODULO[0], Madam::new().display_width);
    }

    #[test]
    fn vdl_modulo_interoperability_widths_are_stable() {
        // Not hardware-derived: the wide-mode widths and the reserved-code
        // fallback are compatibility data (see modulo_line_width).
        assert_eq!(
            PIXELS_PER_LINE_MODULO,
            [320, 384, 512, 640, 1024, 320, 320, 320]
        );
    }

    #[test]
    fn vdl_modulo_path_renders_the_selected_line_width() {
        for (modulo, &width) in PIXELS_PER_LINE_MODULO.iter().enumerate() {
            let mut m = Madam::new();
            enable_video(&mut m);
            m.clut_bypass = true;
            let bitmap = 0x100u32;
            let mut vram = vec![0u8; 0x4000];
            // Entry A covers scanlines 5..20; entry B starts on the first
            // visible scanline so the bitmap base is fresh for row 0.
            write_visible_vdl(
                &mut vram,
                200 | CDW_CURR_FBA_OVERRIDE
                    | CDW_ENVIDDMA
                    | ((modulo as u32) << CDW_FBA_INCR_MODULO_SHIFT),
            );
            // Rows 0 and 1 share the same 32-bit words; row 2 starts
            // width * 4 bytes after row 0.
            let b = bitmap as usize;
            vram[b..b + 2].copy_from_slice(&0xFC00u16.to_be_bytes());
            vram[b + 2..b + 4].copy_from_slice(&0x83E0u16.to_be_bytes());
            let row2 = b + width as usize * 4;
            vram[row2..row2 + 2].copy_from_slice(&0x801Fu16.to_be_bytes());

            m.poke(REG_VDL_HEAD, 0x40);
            m.render_frame(&vram);

            assert_eq!(m.display_width, width, "modulo {modulo}");
            assert_eq!(
                m.framebuffer[0],
                Madam::rgb555_to_argb(0x7C00),
                "modulo {modulo}"
            );
            assert_eq!(
                m.framebuffer[MAX_WIDTH],
                Madam::rgb555_to_argb(0x03E0),
                "modulo {modulo}"
            );
            assert_eq!(
                m.framebuffer[2 * MAX_WIDTH],
                Madam::rgb555_to_argb(0x001F),
                "modulo {modulo}"
            );
            if width < MAX_WIDTH as u32 {
                assert_eq!(m.framebuffer[width as usize], m.background_color);
            }
        }
    }

    #[test]
    fn vdl_entry_fields_decode_from_the_control_word() {
        let mut m = Madam::new();
        let mut vram = vec![0u8; 0x200];
        let cdw = 7
            | (2 << CDW_CTRL_WORDS_SHIFT)
            | CDW_CURR_FBA_OVERRIDE
            | CDW_NEXT_ADDR_REL
            | (3 << CDW_FBA_INCR_MODULO_SHIFT)
            | CDW_ENVIDDMA;
        write_vdl_entry(&mut vram, 0x40, cdw, 0x180, 0x20);
        m.vdl.next_entry = 0x40;
        m.load_vdl_entry(&vram);
        assert_eq!(m.vdl.current_entry, 0x40);
        assert_eq!(m.vdl.persist, 7);
        assert_eq!(m.vdl.line_count, 7);
        assert_eq!(m.display_width, 640);
        assert_eq!(m.display_base, 0x180);
        assert_eq!(m.vdl.bitmap, 0x180);
        // A relative next pointer starts after the four-word header.
        assert_eq!(m.vdl.next_entry, 0x40 + 16 + 0x20);
    }

    #[test]
    fn vdl_colors_only_ignores_later_display_control_words() {
        let run = |first: u32| {
            let mut m = Madam::new();
            let mut vram = vec![0u8; 0x100];
            write_vdl_entry(&mut vram, 0x40, 1 | (2 << CDW_CTRL_WORDS_SHIFT), 0, 0);
            write_words(&mut vram, 0x50, &[first, 6 << 29]);
            m.vdl.next_entry = 0x40;
            m.load_vdl_entry(&vram);
            m.clut_bypass
        };
        // The second display control word would clear bypass, but the first
        // one set COLORS_ONLY, so it is ignored.
        assert!(run((6 << 29) | VDL_CLUT_BYPASS | VDL_COLORS_ONLY));
        // Without COLORS_ONLY the later word takes effect.
        assert!(!run((6 << 29) | VDL_CLUT_BYPASS));
    }

    #[test]
    fn vdl_background_word_uses_five_bit_channels() {
        let mut m = Madam::new();
        let mut vram = vec![0u8; 0x100];
        write_vdl_entry(&mut vram, 0x40, 1 | (1 << CDW_CTRL_WORDS_SHIFT), 0, 0);
        write_words(&mut vram, 0x50, &[(7 << 29) | 0x00FF_FFFF]);
        m.vdl.next_entry = 0x40;
        m.load_vdl_entry(&vram);
        // 8-bit channels are truncated to the 5-bit display format.
        assert_eq!(m.background_color, Madam::rgb555_to_argb(0x7FFF));
        assert_ne!(m.background_color, 0xFFFF_FFFF);
    }

    #[test]
    fn vdl_padding_bits_do_not_change_decoding() {
        let run = |extra: u32| {
            let mut m = Madam::new();
            let mut vram = vec![0u8; 0x100];
            let cdw = CDW_CURR_FBA_OVERRIDE | (1 << CDW_FBA_INCR_MODULO_SHIFT) | extra;
            write_vdl_entry(&mut vram, 0x40, cdw, 0x80, 0);
            m.vdl.next_entry = 0x40;
            m.load_vdl_entry(&vram);
            (
                m.display_width,
                m.vdl.next_entry,
                m.vdl.bitmap,
                m.vdl.persist,
                m.vdl.display_ctrl,
            )
        };
        // Bits 20, 22 and 26..31 are padding in the CLUT DMA control word.
        assert_eq!(run(0), run((1 << 20) | (1 << 22) | (0x3F << 26)));
    }

    #[test]
    fn plut_lookup_masks_to_the_hardware_window() {
        let mut m = Madam::new();
        for (i, entry) in m.plut.iter_mut().enumerate() {
            *entry = i as u16;
        }
        assert_eq!(m.plut_entry(0), 0);
        assert_eq!(m.plut_entry(31), 31);
        // The index is five bits wide: upper bits wrap inside the palette.
        assert_eq!(m.plut_entry(32), m.plut_entry(0));
        assert_eq!(m.plut_entry(0x1FF), m.plut_entry(31));
        assert_eq!(m.plut_entry(u32::MAX), m.plut_entry(31));
    }

    #[test]
    fn clut_lookup_selects_one_entry_per_channel() {
        let mut m = Madam::new();
        m.plut[1] = 0x7C00; // red
        m.plut[2] = 0x03E0; // green
        m.plut[3] = 0x001F; // blue
        let pixel = (1 << 10) | (2 << 5) | 3;
        assert_eq!(m.clut_lookup(pixel), 0x7FFF);
        // Pixel zero is the background color, not CLUT entry zero.
        m.background_color = 0xFF12_3456;
        assert_eq!(m.pixel_to_argb(0), 0xFF12_3456);
    }

    #[test]
    fn ppmpc_fields_cover_the_word_without_overlap() {
        let fields = [
            PPMPC_1S,
            PPMPC_MS_MASK,
            PPMPC_MF_MASK,
            PPMPC_SF_MASK,
            PPMPC_2S_MASK,
            PPMPC_AV_MASK,
            PPMPC_2D,
        ];
        let mut seen = 0u32;
        for field in fields {
            assert_eq!(seen & field, 0, "overlapping PPMPC field {field:#06x}");
            seen |= field;
        }
        assert_eq!(seen, 0xFFFF);
        assert_eq!(
            [
                PPMPC_MS_SHIFT,
                PPMPC_MF_SHIFT,
                PPMPC_SF_SHIFT,
                PPMPC_2S_SHIFT,
                PPMPC_AV_SHIFT
            ],
            [13, 10, 8, 6, 1]
        );
    }

    #[test]
    fn bpp_width_maps_every_pixel_size() {
        assert_eq!(
            [0, 1, 2, 3, 4, 5, 6].map(Madam::bpp_width),
            [
                Some(1),
                Some(1),
                Some(2),
                Some(4),
                Some(6),
                Some(8),
                Some(16)
            ]
        );
        assert_eq!(Madam::bpp_width(7), None);
    }

    #[test]
    fn cel_reserved_flag_bit_is_ignored() {
        let run = |flags: u32| {
            let mut m = Madam::new();
            let mut ram = vec![0u8; 0x1000];
            one_texel(&mut ram, 0x7C00);
            write_cel(
                &mut ram,
                flags | CCB_LAST | CCB_CCBPRE | CCB_SPABS,
                0x400,
                6 | PRE0_LINEAR,
                1 << 12,
            );
            m.poke(REG_SPRSTRT, 0x200);
            m.run_pending_cel(&mut ram);
            (m.framebuffer[0], m.stats.cel_count, m.stats.cel_pixels)
        };
        // Bit 13 is the reserved CCoB flag and selects no feature.
        assert_eq!(run(0), run(1 << 13));
    }
}
