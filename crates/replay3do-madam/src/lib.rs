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
//!   diagnostics.
//!
//! The NTSC picture occupies scanlines 21..261 and is stored in the
//! framebuffer starting at row 0, matching the visible output window.
//!
//! Not implemented (known issue): scaled/rotated/surface-mapped cels,
//! perspective correction, the PPMPC pixel processor, the full CLUT DMA
//! path, PAL field timing and hires (4x) frame buffer modes. Unsupported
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

pub const REG_ID: u32 = 0x000;
pub const REG_MSYSBITS: u32 = 0x004;
pub const REG_MCTL: u32 = 0x008;
pub const REG_STATBITS: u32 = 0x028;
pub const REG_SPRSTRT: u32 = 0x100;
pub const REG_SPRSTOP: u32 = 0x104;
pub const REG_CECONTROL: u32 = 0x110;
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
/// MADAM `MCTL` bit enabling CLUT/VDL DMA.
pub const MCTL_CLUTXEN: u32 = 0x0000_2000;
/// MADAM `MCTL` bit enabling video DMA.
pub const MCTL_VSCTXEN: u32 = 0x0000_4000;
/// VDL DMA control word bit enabling bitmap DMA for the entry.
pub const CDW_ENVIDDMA: u32 = 1 << 21;

// Display control word bits.
pub const VDL_VI_OFF_1_LINE: u32 = 1 << 0;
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
pub const CCB_PACKED: u32 = 0x0000_0200;
pub const CCB_POVER_MASK: u32 = 0x0000_0180;
pub const CCB_POVER_SHIFT: u32 = 7;
pub const CCB_BGND: u32 = 0x0000_0020;

/// Overlay P-mode values from the CCoB flags.
pub const PMODE_PDC: u32 = 0 << CCB_POVER_SHIFT;
pub const PMODE_ZERO: u32 = 2 << CCB_POVER_SHIFT;
pub const PMODE_ONE: u32 = 3 << CCB_POVER_SHIFT;

/// Pixels per line for each frame buffer modulo setting.
pub const PIXELS_PER_LINE_MODULO: [u32; 8] = [320, 384, 512, 640, 1024, 320, 320, 320];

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
}

impl Default for Madam {
    fn default() -> Self {
        Self::new()
    }
}

impl Madam {
    pub fn new() -> Self {
        let mut regs = vec![0u32; MADAM_REGISTER_COUNT];
        regs[(REG_ID / 4) as usize] = MADAM_ID_GREEN_HARDWARE;
        // Memory configuration: high nibble DRAM MiB, low nibble VRAM MiB.
        // The boot ROM derives its stack pointer from these bits.
        regs[(REG_MSYSBITS / 4) as usize] = (2 << 4) | 1;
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
        }
    }

    /// Set the memory-size bits reported in `MSYSBITS`.
    pub fn set_memory_config(&mut self, dram_mb: u32, vram_mb: u32) {
        self.regs[(REG_MSYSBITS / 4) as usize] = ((dram_mb & 0xF) << 4) | (vram_mb & 0xF);
    }

    pub fn reset(&mut self) {
        let id = self.regs[(REG_ID / 4) as usize];
        let msys = self.regs[(REG_MSYSBITS / 4) as usize];
        self.regs.fill(0);
        self.regs[(REG_ID / 4) as usize] = id;
        self.regs[(REG_MSYSBITS / 4) as usize] = msys;
        self.plut.fill(0);
        self.cel_pending = false;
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
        240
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

    fn vram_write16(vram: &mut [u8], addr: u32, value: u16) {
        let a = addr as usize;
        if let Some(s) = vram.get_mut(a..a + 2) {
            s.copy_from_slice(&value.to_be_bytes());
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

    /// Compose a color from the 32-entry CLUT: each 5-bit field of the pixel
    /// selects the entry that supplies that channel.
    fn clut_lookup(&self, p: u16) -> u16 {
        let r = (self.plut[((p >> 10) & 0x1F) as usize] >> 10) & 0x1F;
        let g = (self.plut[((p >> 5) & 0x1F) as usize] >> 5) & 0x1F;
        let b = self.plut[(p & 0x1F) as usize] & 0x1F;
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

    /// Advance the frame-buffer address by one scanline.
    ///
    /// The hardware interleaves pairs of scanlines in 32-bit words: the first
    /// line of a pair uses one 16-bit half of each word and the second line the
    /// other half. A line therefore advances by 2 bytes inside a pair and by
    /// the rest of the pair block (`width * 4 - 2`) when crossing to the next.
    fn fba_tick(bitmap: u32, width: u32) -> u32 {
        if bitmap & 2 != 0 {
            bitmap.wrapping_add(width * 4 - 2)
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
        // Current frame buffer address override (bit 16). Without it the
        // bitmap keeps advancing from the previous entry.
        if cdw & (1 << 16) != 0 {
            self.display_base = Self::vram_read32(vram, vdl + 4) & 0x00FF_FFFF;
            self.vdl.bitmap = self.display_base;
        }
        let mut next = Self::vram_read32(vram, vdl + 12) & 0x00FF_FFFF;
        if cdw & (1 << 18) != 0 {
            next = next.wrapping_add(vdl + 16);
        }
        let ctrl_words = (cdw >> 9) & 0x3F;
        let persist = (cdw & 0x1FF) as i32;
        let width = PIXELS_PER_LINE_MODULO[((cdw >> 23) & 7) as usize];

        // Optional control words: CLUT entries, display control and
        // background color.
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
                    self.vdl.display_ctrl = cmd;
                    self.clut_bypass = cmd & VDL_CLUT_BYPASS != 0;
                }
                7 => {
                    let r = (cmd >> 16) & 0xFF;
                    let g = (cmd >> 8) & 0xFF;
                    let b = cmd & 0xFF;
                    self.background_color = 0xFF00_0000 | (r << 16) | (g << 8) | b;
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
            let p = Self::vram_read16(vram, bitmap + (x as u32) * 4);
            self.framebuffer[dst + x] = self.pixel_to_argb(p);
        }
    }

    /// Run a pending CEL list. Called by the bus after a write to SPRSTRT.
    pub fn run_pending_cel(&mut self, vram: &mut [u8]) {
        if !self.cel_pending {
            return;
        }
        self.cel_pending = false;
        self.run_cel_list(vram);
    }

    fn run_cel_list(&mut self, vram: &mut [u8]) {
        let mut ccb = self.regs[(REG_SPRSTRT / 4) as usize] & 0x00FF_FFFF;
        let mut guard = 0;
        self.stats.cel_lists += 1;
        while ccb != 0 && guard < 4096 {
            guard += 1;
            self.regs[(REG_CURRENT_CCB / 4) as usize] = ccb;
            let flags = Self::vram_read32(vram, ccb);
            let mut next = Self::vram_read32(vram, ccb + 4) & 0x00FF_FFFF;
            if flags & CCB_NPABS == 0 {
                next = next.wrapping_add(ccb + 8);
            }
            let mut source = Self::vram_read32(vram, ccb + 8) & 0x00FF_FFFF;
            if flags & CCB_SPABS == 0 {
                source = source.wrapping_add(ccb + 12);
            }
            let mut plut_ptr = Self::vram_read32(vram, ccb + 12) & 0x00FF_FFFF;
            if flags & CCB_PPABS == 0 {
                plut_ptr = plut_ptr.wrapping_add(ccb + 16);
            }
            let x = Self::vram_read32(vram, ccb + 16) as i32 >> 16;
            let y = Self::vram_read32(vram, ccb + 20) as i32 >> 16;
            let mut cursor = ccb + 24;

            let mut hdx: i32 = 1 << 16;
            let mut hdy: i32 = 0;
            let mut vdx: i32 = 0;
            let mut vdy: i32 = 1 << 16;
            let mut pre0 = 0u32;
            let mut pre1 = 0u32;
            if flags & CCB_LDSIZE != 0 {
                hdx = (Self::vram_read32(vram, cursor) as i32) >> 4;
                hdy = (Self::vram_read32(vram, cursor + 4) as i32) >> 4;
                vdx = Self::vram_read32(vram, cursor + 8) as i32;
                vdy = Self::vram_read32(vram, cursor + 12) as i32;
                cursor += 16;
            }
            if flags & CCB_LDPRS != 0 {
                cursor += 8;
            }
            if flags & CCB_LDPPMP != 0 {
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
                self.blit_cel(vram, source, pre0, pre1, flags, x, y, hdx, hdy, vdx, vdy);
            }

            ccb = next;
            if flags & CCB_LAST != 0 {
                break;
            }
        }
        self.regs[(REG_STATBITS / 4) as usize] &= !0x1;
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

    #[allow(clippy::too_many_arguments)]
    fn blit_cel(
        &mut self,
        ram: &mut [u8],
        source: u32,
        pre0: u32,
        pre1: u32,
        flags: u32,
        x: i32,
        y: i32,
        hdx: i32,
        hdy: i32,
        vdx: i32,
        vdy: i32,
    ) {
        let bpp = match pre0 & 7 {
            0 | 1 => 1u32,
            2 => 2,
            3 => 4,
            4 => 6,
            5 => 8,
            6 => 16,
            _ => {
                self.stats.cel_unsupported += 1;
                self.stats.last_unsupported_ccb = pre0;
                return;
            }
        };
        let src_w = ((pre1 & 0x7FF) + 1) as i64;
        let src_h = (((pre0 >> 6) & 0x3FF) + 1) as i64;
        if src_w <= 0 || src_h <= 0 || src_w > 1024 || src_h > 1024 {
            self.stats.cel_unsupported += 1;
            return;
        }
        // Axis-aligned nearest-neighbour scaling. Rotation/shear needs the
        // inverse affine transform and is not implemented.
        if hdy != 0 || vdx != 0 || hdx <= 0 || vdy <= 0 {
            self.stats.cel_unsupported += 1;
            self.stats.last_unsupported_ccb = pre0;
            return;
        }
        // Guest-controlled scale factors: clip to the visible area so a
        // crafted CCoB cannot make the blitter loop for hours.
        let dst_w = ((src_w * hdx as i64) >> 16).clamp(1, MAX_WIDTH as i64);
        let dst_h = ((src_h * vdy as i64) >> 16).clamp(1, MAX_HEIGHT as i64);
        let dst_bpp = self.display_bpp.max(1);
        let dst_width = self.display_width.max(1) as i32;
        // PRE1 word offset selects the source row stride: a byte offset for
        // sub-8 bpp sources and a 10-bit word offset otherwise, plus the
        // hardware's two-word prefetch.
        let offset = if bpp < 8 {
            (pre1 >> 24) & 0xFF
        } else {
            (pre1 >> 16) & 0x3FF
        };
        let src_stride = ((offset + 2) * 4) as usize;

        self.stats.cel_count += 1;
        for dy in 0..dst_h {
            let sy = ((dy << 16) / vdy as i64).min(src_h - 1);
            let dy_abs = y as i64 + dy;
            if dy_abs < 0 || dy_abs >= MAX_HEIGHT as i64 {
                continue;
            }
            for dx in 0..dst_w {
                let sx = ((dx << 16) / hdx as i64).min(src_w - 1);
                let dx_abs = x as i64 + dx;
                if dx_abs < 0 || dx_abs >= dst_width as i64 {
                    continue;
                }
                let color = self.cel_pixel(ram, source, src_stride, bpp, sx, sy);
                // Black (RGB15 0) is the transparent key unless the CCoB
                // sets CCB_BGND. The test uses the decoded color before the
                // projector's overlay P-mode is applied.
                if flags & CCB_BGND == 0 && color & 0x7FFF == 0 {
                    continue;
                }
                let color = match flags & CCB_POVER_MASK {
                    PMODE_ZERO => color & 0x7FFF,
                    PMODE_ONE => color | 0x8000,
                    _ => color,
                };
                let argb = Madam::rgb555_to_argb(color);
                let row_off = dy_abs as usize * MAX_WIDTH + dx_abs as usize;
                self.framebuffer[row_off] = argb;
                // Write-back base: `display_base` is the last VDL entry's
                // bitmap override. `vdl.bitmap` is a per-line cursor advanced
                // at field end, so it is not usable here. The reference uses
                // MADAM REGCTL3 + XY2OFF; that addressing is KI-033.
                let base = self.display_base;
                if dst_bpp == 2 {
                    let addr = base + dy_abs as u32 * dst_width as u32 * 2 + dx_abs as u32 * 2;
                    Self::vram_write16(ram, addr, color);
                } else if dst_bpp == 1 {
                    let addr = base + dy_abs as u32 * dst_width as u32 + dx_abs as u32;
                    if let Some(b) = ram.get_mut(addr as usize) {
                        *b = color as u8;
                    }
                }
                self.stats.cel_pixels += 1;
            }
        }
    }

    fn cel_pixel(
        &self,
        ram: &[u8],
        source: u32,
        src_stride: usize,
        bpp: u32,
        sx: i64,
        sy: i64,
    ) -> u16 {
        if bpp == 16 {
            let a = source as usize + sy as usize * src_stride + sx as usize * 2;
            return Self::vram_read16(ram, a as u32);
        }
        let bit = sy as usize * src_stride * 8 + sx as usize * bpp as usize;
        let byte = source as usize + bit / 8;
        // Read a 16-bit window so pixels that straddle a byte boundary
        // (notably 6 bpp) are extracted correctly.
        let raw = ((ram.get(byte).copied().unwrap_or(0) as u32) << 8)
            | ram.get(byte + 1).copied().unwrap_or(0) as u32;
        let shift = 16 - (bit % 8) - bpp as usize;
        let index = (raw >> shift) & ((1u32 << bpp) - 1);
        self.plut[(index as usize) % PLUT_ENTRIES]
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
        assert_eq!(m.peek(REG_MSYSBITS), 0x21);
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
        assert_eq!(m.peek(REG_MSYSBITS), 0x21);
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
        // PRE0: 16 bpp, height-1 = 1; PRE1: width-1 = 1.
        let a = cursor + 16;
        ram[a..a + 4].copy_from_slice(&0x46u32.to_be_bytes());
        ram[a + 4..a + 8].copy_from_slice(&1u32.to_be_bytes());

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
        // PRE1 word offset 2 -> (2 + 2) * 4 = 16 byte row stride.
        let pre0 = 6 | (1 << 6);
        write_cel(
            &mut ram,
            CCB_LAST | CCB_CCBPRE | CCB_SPABS,
            0x400,
            pre0,
            2 << 16,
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
        // PRE0: 6 bpp, height-1 = 0; PRE1: width-1 = 3.
        write_cel(&mut ram, CCB_LAST | CCB_CCBPRE | CCB_SPABS, 0x400, 4, 3);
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
        // PRE0 bpp field 0, height-1 = 0; PRE1 width-1 = 3.
        write_cel(&mut ram, CCB_LAST | CCB_CCBPRE | CCB_SPABS, 0x400, 0, 3);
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
            6,
            0,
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
            6,
            0,
        );
        m.poke(REG_SPRSTRT, 0x200);
        m.run_pending_cel(&mut ram);
        // PMODE_ZERO clears it.
        assert_eq!(u16::from_be_bytes([ram[0], ram[1]]), 0x7FFF);
    }
}
