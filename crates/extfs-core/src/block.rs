//! The minimal random-access block-device trait the core consumes.
//!
//! This trait lives in the core so the core has zero dependency on the
//! concrete `extfs-block` crate (or FSKit / FUSE backends). Adapters implement
//! this trait against their platform device. We deliberately mirror the small
//! surface (read-only, bounds-checked) from the plan's `extfs-block` design.

use crate::error::ExtfsResult;

/// Superblock lives at byte offset 1024 within the image.
pub const SUPERBLOCK_OFFSET: u64 = 1024;

/// A random-access, read-only block device.
pub trait Block {
    /// Total device length in bytes.
    fn len(&self) -> u64;
    /// True if the device is empty.
    fn is_empty(&self) -> bool {
        self.len() == 0
    }
    /// Read exactly `dst.len()` bytes at `offset` into `dst`.
    ///
    /// Must return an error if the range is not fully within the device, and
    /// must not partially mutate `dst` on failure. Bounds checks here are the
    /// last line of defence for the core's read path.
    fn read_exact_at(&self, offset: u64, dst: &mut [u8]) -> ExtfsResult<()>;
}

/// Helper: read `n` bytes at `offset`, returning them as a boxed slice of at
/// most `cap` bytes (for on-disk variable-size structures).
pub fn read_slice<B: Block>(dev: &B, offset: u64, len: usize) -> ExtfsResult<Vec<u8>> {
    let mut buf = vec![0u8; len];
    dev.read_exact_at(offset, &mut buf)?;
    Ok(buf)
}

/// An in-memory [`Block`] used by unit tests and fuzzing harnesses.
pub struct MemoryBlock {
    bytes: Vec<u8>,
}

impl MemoryBlock {
    pub fn new(bytes: Vec<u8>) -> Self {
        Self { bytes }
    }
}

impl Block for MemoryBlock {
    fn len(&self) -> u64 {
        self.bytes.len() as u64
    }
    fn read_exact_at(&self, offset: u64, dst: &mut [u8]) -> ExtfsResult<()> {
        let start = usize::try_from(offset).map_err(|_| crate::error::ExtfsError::Overflow)?;
        let end = start
            .checked_add(dst.len())
            .ok_or(crate::error::ExtfsError::Overflow)?;
        let slice = self
            .bytes
            .get(start..end)
            .ok_or(crate::error::ExtfsError::Io)?;
        dst.copy_from_slice(slice);
        Ok(())
    }
}

/// Convenience for tests.
pub fn testdev(bytes: &[u8]) -> MemoryBlock {
    MemoryBlock::new(bytes.to_vec())
}

/// Blanket: any type that derefs to something implementing `Block` can be used
/// where a `Block` is expected (avoids boilerplate in adapters).
impl<T: std::ops::Deref<Target = B>, B: Block + ?Sized> Block for T {
    fn len(&self) -> u64 {
        (**self).len()
    }
    fn read_exact_at(&self, offset: u64, dst: &mut [u8]) -> ExtfsResult<()> {
        (**self).read_exact_at(offset, dst)
    }
}
