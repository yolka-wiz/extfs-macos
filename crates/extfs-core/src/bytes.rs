//! Endian-safe readers and checked offset arithmetic.
//!
//! Ext filesystems are little-endian at the on-disk level, but we provide both
//! LE and BE readers so the helpers are reusable and auditable. Every read is
//! bounds-checked: a short buffer or an overflowing offset is an `Overflow` /
//! `Corrupt` error, never an out-of-bounds access or a Rust panic.

use crate::error::{ExtfsError, ExtfsResult};

/// Bounds-checked little-endian u16 read.
pub fn u16le(b: &[u8], off: usize) -> ExtfsResult<u16> {
    let s = sub(b, off, 2)?;
    Ok(u16::from_le_bytes([s[0], s[1]]))
}

/// Bounds-checked big-endian u16 read.
pub fn u16be(b: &[u8], off: usize) -> ExtfsResult<u16> {
    let s = sub(b, off, 2)?;
    Ok(u16::from_be_bytes([s[0], s[1]]))
}

/// Bounds-checked little-endian u32 read.
pub fn u32le(b: &[u8], off: usize) -> ExtfsResult<u32> {
    let s = sub(b, off, 4)?;
    Ok(u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
}

/// Bounds-checked big-endian u32 read.
pub fn u32be(b: &[u8], off: usize) -> ExtfsResult<u32> {
    let s = sub(b, off, 4)?;
    Ok(u32::from_be_bytes([s[0], s[1], s[2], s[3]]))
}

/// Bounds-checked little-endian u64 read.
pub fn u64le(b: &[u8], off: usize) -> ExtfsResult<u64> {
    let s = sub(b, off, 8)?;
    Ok(u64::from_le_bytes([
        s[0], s[1], s[2], s[3], s[4], s[5], s[6], s[7],
    ]))
}

/// Bounds-checked little-endian i32 read (used for negative timestamps).
pub fn i32le(b: &[u8], off: usize) -> ExtfsResult<i32> {
    let s = sub(b, off, 4)?;
    Ok(i32::from_le_bytes([s[0], s[1], s[2], s[3]]))
}

/// Return `&b[off..off+len]` only if the full range is in bounds.
pub fn sub(b: &[u8], off: usize, len: usize) -> ExtfsResult<&[u8]> {
    let end = off.checked_add(len).ok_or(ExtfsError::Overflow)?;
    b.get(off..end)
        .ok_or_else(|| ExtfsError::Corrupt("size overflow".into()))
}

/// Checked `offset + len` against `limit`; errs instead of overflowing.
pub fn checked_range(offset: u64, len: u64, limit: u64) -> ExtfsResult<()> {
    let end = offset.checked_add(len).ok_or(ExtfsError::Overflow)?;
    if end > limit {
        return Err(ExtfsError::Overflow);
    }
    Ok(())
}

/// Saturating-free, checked multiplication helper (returns Overflow on overflow).
pub fn checked_mul_u64(a: u64, b: u64) -> ExtfsResult<u64> {
    a.checked_mul(b).ok_or(ExtfsError::Overflow)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn le_reads_are_correct() {
        let b = [0x78, 0x56, 0x34, 0x12, 0xEF, 0xCD, 0xAB, 0x90];
        assert_eq!(u16le(&b, 0).unwrap(), 0x5678);
        assert_eq!(u32le(&b, 0).unwrap(), 0x1234_5678);
        assert_eq!(u64le(&b, 0).unwrap(), 0x90AB_CDEF_1234_5678);
    }

    #[test]
    fn be_reads_are_correct() {
        let b = [0x12, 0x34, 0x56, 0x78];
        assert_eq!(u16be(&b, 0).unwrap(), 0x1234);
        assert_eq!(u32be(&b, 0).unwrap(), 0x1234_5678);
    }

    #[test]
    fn zero_offset_be_read() {
        let b = [0x53, 0xEF];
        assert_eq!(u16le(&b, 0).unwrap(), 0xEF53);
    }

    #[test]
    fn short_buffer_is_error_not_panic() {
        let b = [0u8; 2];
        assert_eq!(
            u16le(&b, 1),
            Err(ExtfsError::Corrupt("size overflow".into()))
        );
        assert_eq!(
            u32le(&b, 0),
            Err(ExtfsError::Corrupt("size overflow".into()))
        );
        assert!(u16le(&b, 3).is_err());
    }

    #[test]
    fn offset_arithmetic_overflow_is_error() {
        assert_eq!(u16le(&[], usize::MAX), Err(ExtfsError::Overflow));
        assert_eq!(
            checked_range(u64::MAX, 2, u64::MAX),
            Err(ExtfsError::Overflow)
        );
        assert_eq!(checked_range(10, 5, 15), Ok(()));
        assert_eq!(checked_range(10, 6, 15), Err(ExtfsError::Overflow));
    }

    #[test]
    fn maximum_value_reads() {
        let b = [0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF];
        assert_eq!(u32le(&b, 0).unwrap(), u32::MAX);
        assert_eq!(u64le(&b, 0).unwrap(), u64::MAX);
    }

    #[test]
    fn i32_negative_read() {
        let b = (-5i32).to_le_bytes();
        assert_eq!(i32le(&b, 0).unwrap(), -5);
    }

    #[test]
    fn checked_mul_works() {
        assert_eq!(checked_mul_u64(4, 1024).unwrap(), 4096);
        assert_eq!(checked_mul_u64(u64::MAX, 2), Err(ExtfsError::Overflow));
    }
}
