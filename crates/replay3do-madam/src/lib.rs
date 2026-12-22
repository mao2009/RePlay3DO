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

    pub fn reset(&mut self) {
        let id = self.regs[(REG_ID / 4) as usize];
        self.regs.fill(0);
        self.regs[(REG_ID / 4) as usize] = id;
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
                self.framebuffer[dst + x] = Self::rgb555_to_argb(c);
            }
        } else {
            for x in 0..w {
                let idx = vram.get((bitmap as usize) + x).copied().unwrap_or(0) as usize;
                let c = self.plut[idx % PLUT_ENTRIES];
                self.framebuffer[dst + x] = Self::rgb555_to_argb(c);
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
            let mut vdy: i32 = 1 << 16;
            let mut pre0 = 0u32;
            let mut pre1 = 0u32;
            if flags & CCB_LDSIZE != 0 {
                hdx = (Self::vram_read32(vram, cursor) as i32) >> 4;
                cursor += 4; // HDY
                vdy = Self::vram_read32(vram, cursor + 4) as i32;
                cursor += 12;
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
            } else if hdx != 1 << 16 || vdy != 1 << 16 {
                self.stats.cel_unsupported += 1;
                self.stats.last_unsupported_ccb = flags;
            } else {
                self.blit_cel(vram, source, pre0, pre1, x, y);
            }

            ccb = next;
            if flags & CCB_LAST != 0 {
                break;
            }
        }
        self.regs[(REG_STATBITS / 4) as usize] &= !0x1;
    }

    #[allow(clippy::too_many_arguments)]
    fn blit_cel(&mut self, vram: &mut [u8], source: u32, pre0: u32, pre1: u32, x: i32, y: i32) {
        let bpp = match pre0 & 7 {
            1 => 1,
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
        let width = ((pre1 & 0x7FF) + 1) as i32;
        let height = (((pre0 >> 6) & 0x3FF) + 1) as i32;
        if width <= 0 || height <= 0 || width > 1024 || height > 1024 {
            self.stats.cel_unsupported += 1;
            return;
        }
        let dst_bpp = self.display_bpp.max(1);
        let dst_width = self.display_width.max(1) as i32;
        let row_bits = width as usize * bpp as usize;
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
        for row in 0..height {
            let dy = y + row;
            if dy < 0 || dy >= MAX_HEIGHT as i32 {
                continue;
            }
            for col in 0..width {
                let dx = x + col;
                if dx < 0 || dx >= dst_width {
                    continue;
                }
                let idx = if bpp == 16 {
                    // 16 bpp: read a big-endian halfword.
                    let a = source as usize + (row as usize * src_stride) + col as usize * 2;
                    Self::vram_read16(vram, a as u32) as u32
                } else {
                    let bit = row as usize * src_stride * 8 + col as usize * bpp as usize;
                    let byte = source as usize + bit / 8;
                    let raw = vram.get(byte).copied().unwrap_or(0) as u32;
                    let shift = 8usize.saturating_sub(bit % 8).saturating_sub(bpp as usize);
                    (raw >> shift) & ((1u32 << bpp) - 1)
                };
                let color = if bpp == 16 {
                    idx as u16
                } else {
                    self.plut[(idx as usize) % PLUT_ENTRIES]
                };
                let argb = Self::rgb555_to_argb(color);
                // Mirror the pixel into the display framebuffer for immediate
                // visibility and into VRAM so the VDL pass sees it too.
                let dst_line = dy as usize;
                let row_off = dst_line * MAX_WIDTH + dx as usize;
                self.framebuffer[row_off] = argb;
                if dst_bpp == 2 {
                    let addr = self.display_base + dy as u32 * dst_width as u32 * 2 + dx as u32 * 2;
                    Self::vram_write16(vram, addr, color);
                }
                self.stats.cel_pixels += 1;
            }
        }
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
