//! Memory bus interface used by the ARM60 interpreter.
//!
//! The 3DO main memory is big-endian (BE-32), so the CPU works on
//! big-endian values and the bus implementation is responsible for the
//! endianness of its backing storage.

/// Byte/half/word access interface implemented by the machine.
pub trait Bus {
    fn read8(&mut self, addr: u32) -> u32;
    fn read16(&mut self, addr: u32) -> u32;
    fn read32(&mut self, addr: u32) -> u32;
    fn write8(&mut self, addr: u32, value: u32);
    fn write16(&mut self, addr: u32, value: u32);
    fn write32(&mut self, addr: u32, value: u32);

    /// Instruction fetch. Defaults to a word read.
    fn fetch32(&mut self, addr: u32) -> u32 {
        self.read32(addr)
    }

    /// Cost, in ARM cycles, of fetching one instruction from `addr`.
    ///
    /// The 3DO has no instruction cache: a fetch from ROM is much slower than
    /// from DRAM (Opera models ROM at 35/2 and RAM at 1 cycle units).
    fn fetch_cycles(&mut self, _addr: u32) -> u32 {
        1
    }

    /// Account for memory wait states. The default bus is zero-wait.
    fn tick(&mut self, _cycles: u32) {}
}

#[cfg(test)]
pub mod testbus {
    use super::Bus;

    /// Flat little-endian-free (big-endian) memory bus for CPU tests.
    pub struct FlatBus {
        pub mem: Vec<u8>,
        pub aborted: bool,
    }

    impl FlatBus {
        pub fn new(size: usize) -> Self {
            Self {
                mem: vec![0; size],
                aborted: false,
            }
        }

        pub fn write_word(&mut self, addr: u32, value: u32) {
            let a = addr as usize;
            self.mem[a..a + 4].copy_from_slice(&value.to_be_bytes());
        }

        pub fn read_word(&self, addr: u32) -> u32 {
            let a = addr as usize;
            u32::from_be_bytes(self.mem[a..a + 4].try_into().unwrap())
        }
    }

    impl Bus for FlatBus {
        fn read8(&mut self, addr: u32) -> u32 {
            self.mem.get(addr as usize).copied().unwrap_or(0) as u32
        }
        fn read16(&mut self, addr: u32) -> u32 {
            let a = addr as usize;
            match self.mem.get(a..a + 2) {
                Some(b) => u16::from_be_bytes([b[0], b[1]]) as u32,
                None => 0,
            }
        }
        fn read32(&mut self, addr: u32) -> u32 {
            let a = addr as usize;
            match self.mem.get(a..a + 4) {
                Some(b) => u32::from_be_bytes([b[0], b[1], b[2], b[3]]),
                None => 0,
            }
        }
        fn write8(&mut self, addr: u32, value: u32) {
            if let Some(b) = self.mem.get_mut(addr as usize) {
                *b = value as u8;
            }
        }
        fn write16(&mut self, addr: u32, value: u32) {
            let a = addr as usize;
            if let Some(b) = self.mem.get_mut(a..a + 2) {
                b.copy_from_slice(&(value as u16).to_be_bytes());
            }
        }
        fn write32(&mut self, addr: u32, value: u32) {
            let a = addr as usize;
            if let Some(b) = self.mem.get_mut(a..a + 4) {
                b.copy_from_slice(&value.to_be_bytes());
            }
        }
    }
}
