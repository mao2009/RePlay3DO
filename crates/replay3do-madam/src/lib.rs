//! MADAM (graphics/display controller) initial implementation.
//!
//! Implemented:
//! * the 2048-word MADAM register file and PLUT,
//! * VDL (display list) walking with bitmap line rendering for 16 bpp
//!   direct-color and 8 bpp CLUT modes,
//! * an RGB555/565 to ARGB framebuffer,
//! * a CEL engine that walks the CCoB (cel control block) list and blits
//!   unscaled 1/2/4/6/8/16 bpp cels with PLUT lookup, skip/last handling,
//!   clipping and per-cel diagnostics.
//!
//! Not implemented (known issue): scaled/rotated/surface-mapped cels,
//! perspective correction, transparency/overlay modes beyond direct copy,
//! and the full CLUT DMA path. Unsupported CCoBs are counted and skipped.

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
pub const CCB_BGND: u32 = 0x0000_0020;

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
            background_color: 0,
            clut_bypass: true,
            frame_counter: 0,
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
        self.background_color = 0;
        self.clut_bypass = true;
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

    fn rgb555_to_argb(c: u16) -> u32 {
        let r = ((c >> 10) & 0x1F) as u32;
        let g = ((c >> 5) & 0x1F) as u32;
        let b = (c & 0x1F) as u32;
        let r = (r << 3) | (r >> 2);
        let g = (g << 3) | (g >> 2);
        let b = (b << 3) | (b >> 2);
        0xFF00_0000 | (r << 16) | (g << 8) | b
    }

    /// Walk the VDL and render one frame from VRAM.
    pub fn render_frame(&mut self, vram: &[u8]) {
        let head = self.regs[(REG_VDL_HEAD / 4) as usize] & 0x00FF_FFFF;
        let mut vdl = head;
        let mut line = 0usize;
        let mut visited = 0;
        let bg = self.background_color;
        self.framebuffer.fill(bg);
        self.stats.vdl_frames += 1;

        while vdl != 0 && visited < 256 && line < MAX_HEIGHT {
            visited += 1;
            let cdw = Self::vram_read32(vram, vdl);
            let mut bitmap = self.display_base;
            if cdw & (1 << 16) != 0 {
                bitmap = Self::vram_read32(vram, vdl + 4) & 0x00FF_FFFF;
            }
            let mut next = Self::vram_read32(vram, vdl + 12) & 0x00FF_FFFF;
            if cdw & (1 << 18) != 0 {
                next = next.wrapping_add(vdl + 16);
            }
            let ctrl_words = (cdw >> 9) & 0x3F;
            let persist = (cdw & 0x1FF) as usize;
            let width = PIXELS_PER_LINE_MODULO[((cdw >> 23) & 7) as usize];

            // Optional control words: CLUT entries, display control and
            // background color. We keep the CLUT and the display control.
            for i in 0..ctrl_words {
                let cmd = Self::vram_read32(vram, vdl + 16 + i * 4);
                match cmd >> 29 {
                    0..=3 => {
                        let addr = ((cmd >> 24) & 0x1F) as usize;
                        if addr < PLUT_ENTRIES {
                            let r = ((cmd >> 16) & 0xFF) as u16;
                            let g = ((cmd >> 8) & 0xFF) as u16;
                            let b = (cmd & 0xFF) as u16;
                            self.plut[addr] = ((r >> 3) << 10) | ((g >> 3) << 5) | (b >> 3);
                        }
                    }
                    6 => {
                        self.clut_bypass = cmd & (1 << 25) != 0;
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

            self.display_base = bitmap;
            self.display_width = width;
            self.display_bpp = if self.clut_bypass { 2 } else { 1 };
            self.stats.vdl_entries += 1;

            let lines = persist.max(1);
            for _ in 0..lines {
                if line >= MAX_HEIGHT {
                    break;
                }
                self.render_line(vram, bitmap, line, width);
                bitmap = bitmap.wrapping_add(width * self.display_bpp);
                line += 1;
            }
            vdl = next;
        }

        // Unrendered lines stay at the background color.
        let _ = bg;
        self.frame_counter += 1;
    }

    fn render_line(&mut self, vram: &[u8], bitmap: u32, line: usize, width: u32) {
        let dst = line * MAX_WIDTH;
        let w = (width as usize).min(MAX_WIDTH);
        if self.clut_bypass {
            for x in 0..w {
                let c = Self::vram_read16(vram, bitmap + (x as u32) * 2);
                self.framebuffer[dst + x] = Madam::rgb555_to_argb(c);
            }
        } else {
            for x in 0..w {
                let idx = vram.get((bitmap as usize) + x).copied().unwrap_or(0) as usize;
                let c = self.plut[idx % PLUT_ENTRIES];
                self.framebuffer[dst + x] = Madam::rgb555_to_argb(c);
            }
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
            if flags & CCB_LDPLUT != 0 {
                for i in 0..PLUT_ENTRIES {
                    self.plut[i] = Self::vram_read16(vram, plut_ptr + (i as u32) * 2);
                }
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

            self.regs[(REG_NEXT_CCB / 4) as usize] = next;
            self.regs[(REG_PDATA / 4) as usize] = source;

            if flags & CCB_SKIP != 0 {
                self.stats.cel_skipped += 1;
            } else {
                self.blit_cel(vram, source, pre0, pre1, x, y, hdx, hdy, vdx, vdy);
            }

            ccb = next;
            if flags & CCB_LAST != 0 {
                break;
            }
        }
        self.regs[(REG_STATBITS / 4) as usize] &= !0x1;
    }

    #[allow(clippy::too_many_arguments)]
    fn blit_cel(
        &mut self,
        ram: &mut [u8],
        source: u32,
        pre0: u32,
        pre1: u32,
        x: i32,
        y: i32,
        hdx: i32,
        hdy: i32,
        vdx: i32,
        vdy: i32,
    ) {
        let bpp = match pre0 & 7 {
            1 => 1u32,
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
        let row_bits = src_w as usize * bpp as usize;
        let linear = pre0 & (1 << 4) != 0;
        let src_stride = if linear {
            row_bits.div_ceil(8)
        } else {
            let words = ((pre1 >> 16) & 0x3FF) as usize;
            if words == 0 {
                row_bits.div_ceil(8)
            } else {
                words * 2
            }
        };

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
                let argb = Madam::rgb555_to_argb(color);
                let row_off = dy_abs as usize * MAX_WIDTH + dx_abs as usize;
                self.framebuffer[row_off] = argb;
                if dst_bpp == 2 {
                    let addr = self.display_base
                        + dy_abs as u32 * dst_width as u32 * 2
                        + dx_abs as u32 * 2;
                    Self::vram_write16(ram, addr, color);
                } else if dst_bpp == 1 {
                    let addr = self.display_base + dy_abs as u32 * dst_width as u32 + dx_abs as u32;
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
        let raw = ram.get(byte).copied().unwrap_or(0) as u32;
        let shift = 8usize.saturating_sub(bit % 8).saturating_sub(bpp as usize);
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
    fn memory_size_bits_survive_reset() {
        let mut m = Madam::new();
        m.reset();
        assert_eq!(m.peek(REG_MSYSBITS), 0x21);
    }

    #[test]
    fn vdl_renders_16bpp_line() {
        let mut m = Madam::new();
        let mut vram = vec![0u8; 0x1000];
        // VDL entry at 0x40: cdw (persist 2, modulo 0), bitmap 0x100,
        // prev bitmap, next VDL = 0.
        let cdw: u32 = 2 | (1 << 16);
        for (i, w) in [cdw, 0x100, 0, 0].iter().enumerate() {
            let a = 0x40 + i * 4;
            vram[a..a + 4].copy_from_slice(&w.to_be_bytes());
        }
        // Two red pixels at the start of the bitmap.
        vram[0x100..0x102].copy_from_slice(&0x7C00u16.to_be_bytes());
        vram[0x102..0x104].copy_from_slice(&0x03E0u16.to_be_bytes());
        m.poke(REG_VDL_HEAD, 0x40);
        m.render_frame(&vram);
        assert_eq!(m.stats.vdl_frames, 1);
        assert_eq!(m.framebuffer[0], 0xFFFF_0000);
        assert_eq!(m.framebuffer[1], 0xFF00_FF00);
    }

    #[test]
    fn cel_scales_two_by_two_to_four_by_four() {
        let mut m = Madam::new();
        let mut ram = vec![0u8; 0x1000];
        // Source: 2x2 16 bpp pixels (blue, green / red, white).
        let pixels: [u16; 4] = [0x001F, 0x03E0, 0x7C00, 0x7FFF];
        for (i, p) in pixels.iter().enumerate() {
            ram[0x400 + i * 2..0x400 + i * 2 + 2].copy_from_slice(&p.to_be_bytes());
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
}
