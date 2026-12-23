//! ARM Image Format (AIF) header parsing.
//!
//! AIF is the executable container the 3DO operating system uses for its
//! modules. The layout used here is the documented one shared with
//! oss-3do-bios: four initial words (a branch to the entry point followed by
//! reserved words), then the marker `SWI OS_Exit` (`0xEF000011`) at `+0x10`,
//! sizes and bases, and the 3DO extension at `+0x80` (major version at
//! `+0x94`, NUL-terminated module name at `+0xC0`).
//!
//! The parser is defensive: a header is only accepted when the marker is
//! present, and every field is bounds checked. It never guesses.

/// `SWI OS_Exit` word at AIF offset `+0x10`.
pub const AIF_MAGIC: u32 = 0xEF00_0011;
/// Size of the AIF header in bytes.
pub const AIF_HEADER_SIZE: u32 = 0x80;
/// Offset of the 3DO extension inside the header.
pub const THREE_DO_HEADER_OFFSET: u32 = AIF_HEADER_SIZE;
/// Offset of the 3DO major version.
pub const THREE_DO_MAJOR_OFFSET: u32 = 0x94;
/// Offset of the NUL-terminated module name.
pub const THREE_DO_NAME_OFFSET: u32 = 0xC0;

/// Parsed AIF header.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AifHeader {
    /// Address the image was read from.
    pub base: u32,
    /// Branch target of the first instruction (or `base` if it is not a
    /// branch).
    pub entry: u32,
    pub image_size: u32,
    pub zero_init_size: u32,
    pub debug_size: u32,
    pub image_base: u32,
    pub zero_init_base: u32,
    pub debug_base: u32,
    /// 3DO major version at `+0x94`, when the header is long enough.
    pub three_do_major: Option<u8>,
    /// Module name from `+0xC0`, when printable.
    pub name: Option<String>,
}

fn be32(bytes: &[u8], offset: usize) -> Option<u32> {
    let slice = bytes.get(offset..offset + 4)?;
    Some(u32::from_be_bytes(slice.try_into().ok()?))
}

impl AifHeader {
    /// Parse a header read from `base`.
    ///
    /// `bytes` must start at the header. Returns `None` when the AIF marker is
    /// missing or the minimum header is truncated.
    pub fn parse(base: u32, bytes: &[u8]) -> Option<Self> {
        let magic = be32(bytes, 0x10)?;
        if magic != AIF_MAGIC {
            return None;
        }
        let first = be32(bytes, 0)?;
        let entry = if (first >> 25) & 0b111 == 0b101 {
            let offset = ((first & 0x00FF_FFFF) << 8) as i32 >> 6;
            base.wrapping_add(8).wrapping_add(offset as u32)
        } else {
            base
        };
        let three_do_major = bytes.get(THREE_DO_MAJOR_OFFSET as usize).copied();
        let name = bytes
            .get(THREE_DO_NAME_OFFSET as usize..THREE_DO_NAME_OFFSET as usize + 32)
            .and_then(|raw| {
                let end = raw
                    .iter()
                    .position(|b| !(0x20..0x7F).contains(b))
                    .unwrap_or(raw.len());
                if end == 0 {
                    None
                } else {
                    Some(String::from_utf8_lossy(&raw[..end]).into_owned())
                }
            });
        Some(Self {
            base,
            entry,
            image_size: be32(bytes, 0x14)?,
            zero_init_size: be32(bytes, 0x18).unwrap_or(0),
            debug_size: be32(bytes, 0x1C).unwrap_or(0),
            image_base: be32(bytes, 0x20).unwrap_or(0),
            zero_init_base: be32(bytes, 0x24).unwrap_or(0),
            debug_base: be32(bytes, 0x28).unwrap_or(0),
            three_do_major,
            name,
        })
    }

    /// Whether `bytes` starts with a valid AIF marker.
    pub fn looks_like_aif(bytes: &[u8]) -> bool {
        be32(bytes, 0x10) == Some(AIF_MAGIC)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn header() -> Vec<u8> {
        let mut bytes = vec![0u8; 0x100];
        // b entry (+0x40) from base 0x1000: offset = (0x1040 - 0x1008) / 4 = 0x0E
        bytes[0..4].copy_from_slice(&0xEA00_000Eu32.to_be_bytes());
        bytes[0x10..0x14].copy_from_slice(&AIF_MAGIC.to_be_bytes());
        bytes[0x14..0x18].copy_from_slice(&0x2000u32.to_be_bytes());
        bytes[0x94] = 24;
        bytes[0xC0..0xC6].copy_from_slice(b"kernel");
        bytes
    }

    #[test]
    fn parses_entry_size_version_and_name() {
        let parsed = AifHeader::parse(0x1000, &header()).unwrap();
        assert_eq!(parsed.entry, 0x1040);
        assert_eq!(parsed.image_size, 0x2000);
        assert_eq!(parsed.three_do_major, Some(24));
        assert_eq!(parsed.name.as_deref(), Some("kernel"));
    }

    #[test]
    fn rejects_a_missing_marker_or_truncated_header() {
        let mut bytes = header();
        assert!(AifHeader::looks_like_aif(&bytes));
        bytes[0x10] = 0;
        assert!(AifHeader::parse(0x1000, &bytes).is_none());
        assert!(!AifHeader::looks_like_aif(&[0u8; 4]));
    }

    #[test]
    fn non_branch_first_word_means_entry_equals_base() {
        let mut bytes = header();
        bytes[0..4].copy_from_slice(&0xE1A0_0000u32.to_be_bytes());
        assert_eq!(AifHeader::parse(0x2000, &bytes).unwrap().entry, 0x2000);
    }
}
