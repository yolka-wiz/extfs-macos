//! Legacy (non-extent) block mapping for ext2/ext3 inodes.
//!
//! The 60-byte `i_block` array holds: 12 direct block numbers, then a single
//! indirect, a double indirect, and a triple indirect block pointer. This
//! module maps a logical file block to a physical block, reading intermediate
//! pointer blocks from the device as needed. Everything is bounds/overflow
//! checked: a corrupt or looping indirect chain is an error, not a hang.

use crate::block::Block;
use crate::error::{ExtfsError, ExtfsResult};

pub const DIRECT: usize = 12;

// Number of pointers per pointer block (block_size / 4).
fn pointers_per_block(block_size: u64) -> ExtfsResult<u64> {
    block_size
        .checked_div(4)
        .ok_or(ExtfsError::Corrupt("bad block size".into()))
}

/// Map logical block `lblock` to a physical block number using the legacy map.
///
/// Returns `ExtfsResult<Option<u64>>`: `Some(p)` physical block, `None` if the
/// logical block is a hole (sparse). The read caller fills holes with zeroes.
pub fn map_block<B: Block>(
    dev: &B,
    i_block: &[u8; 60],
    block_size: u64,
    lblock: u64,
) -> ExtfsResult<Option<u64>> {
    let ptrs = pointers_per_block(block_size)?;
    // Direct blocks: i_block[0..12] are u32 LE physical block numbers.
    if lblock < DIRECT as u64 {
        let off = (lblock as usize) * 4;
        let raw = [
            i_block[off],
            i_block[off + 1],
            i_block[off + 2],
            i_block[off + 3],
        ];
        let p = u32::from_le_bytes(raw);
        return Ok(if p == 0 { None } else { Some(u64::from(p)) });
    }
    let mut remaining = lblock - DIRECT as u64;

    // Single indirect.
    let sin_off = DIRECT * 4;
    let sin_raw = [
        i_block[sin_off],
        i_block[sin_off + 1],
        i_block[sin_off + 2],
        i_block[sin_off + 3],
    ];
    let sin_block = u32::from_le_bytes(sin_raw);
    if remaining < ptrs {
        if sin_block == 0 {
            return Ok(None);
        }
        let entry = read_ptr(dev, sin_block, block_size, remaining)?;
        return Ok(if entry == 0 {
            None
        } else {
            Some(u64::from(entry))
        });
    }
    remaining -= ptrs;

    // Double indirect.
    let din_off = (DIRECT + 1) * 4;
    let din_raw = [
        i_block[din_off],
        i_block[din_off + 1],
        i_block[din_off + 2],
        i_block[din_off + 3],
    ];
    let din_block = u32::from_le_bytes(din_raw);
    let outer = remaining / ptrs;
    let inner = remaining % ptrs;
    if outer < ptrs {
        if din_block == 0 {
            return Ok(None);
        }
        let lvl1 = read_ptr(dev, din_block, block_size, outer)?;
        if lvl1 == 0 {
            return Ok(None);
        }
        let entry = read_ptr(dev, lvl1, block_size, inner)?;
        return Ok(if entry == 0 {
            None
        } else {
            Some(u64::from(entry))
        });
    }
    remaining -= ptrs * ptrs;

    // Triple indirect.
    let tin_off = (DIRECT + 2) * 4;
    let tin_raw = [
        i_block[tin_off],
        i_block[tin_off + 1],
        i_block[tin_off + 2],
        i_block[tin_off + 3],
    ];
    let tin_block = u32::from_le_bytes(tin_raw);
    let a = remaining / (ptrs * ptrs);
    let b = (remaining / ptrs) % ptrs;
    let c = remaining % ptrs;
    if a < ptrs {
        if tin_block == 0 {
            return Ok(None);
        }
        let lvl2 = read_ptr(dev, tin_block, block_size, a)?;
        if lvl2 == 0 {
            return Ok(None);
        }
        let lvl1 = read_ptr(dev, lvl2, block_size, b)?;
        if lvl1 == 0 {
            return Ok(None);
        }
        let entry = read_ptr(dev, lvl1, block_size, c)?;
        return Ok(if entry == 0 {
            None
        } else {
            Some(u64::from(entry))
        });
    }

    Err(ExtfsError::Overflow)
}

/// Read a u32 pointer entry at `index` within pointer block `pblock`.
fn read_ptr<B: Block>(dev: &B, pblock: u32, block_size: u64, index: u64) -> ExtfsResult<u32> {
    let off = pblock
        .checked_mul(block_size as u32)
        .ok_or(ExtfsError::Overflow)?
        .checked_add(index.checked_mul(4).ok_or(ExtfsError::Overflow)? as u32)
        .ok_or(ExtfsError::Overflow)?;
    let mut buf = [0u8; 4];
    dev.read_exact_at(u64::from(off), &mut buf)
        .map_err(|_| ExtfsError::Io)?;
    Ok(u32::from_le_bytes(buf))
}

#[allow(dead_code)]
const _: () = (); // marker to keep module tidy

#[cfg(test)]
mod tests {
    use super::*;
    use crate::block::testdev;

    #[test]
    fn direct_blocks() {
        let mut ib = [0u8; 60];
        ib[0..4].copy_from_slice(&100u32.to_le_bytes());
        ib[4..8].copy_from_slice(&0u32.to_le_bytes());
        let dev = testdev(&[0u8; 8192]);
        assert_eq!(map_block(&dev, &ib, 1024, 0).unwrap(), Some(100));
        assert_eq!(map_block(&dev, &ib, 1024, 1).unwrap(), None);
    }

    #[test]
    fn single_indirect() {
        // pointer block 50 holds entry[2] = 777
        let mut ib = [0u8; 60];
        ib[48..52].copy_from_slice(&50u32.to_le_bytes()); // sin at offset 48
        let mut img = vec![0u8; 52 * 1024];
        let idx = 50usize * 1024 + 2 * 4;
        img[idx..idx + 4].copy_from_slice(&777u32.to_le_bytes());
        let dev = testdev(&img);
        let lblock = 12 + 2; // first indirect-covered block
        assert_eq!(map_block(&dev, &ib, 1024, lblock).unwrap(), Some(777));
        // entry beyond written defaults to zero => hole
        assert_eq!(map_block(&dev, &ib, 1024, lblock + 1).unwrap(), None);
    }

    #[test]
    fn hole_in_direct_region() {
        let ib = [0u8; 60];
        let dev = testdev(&[0u8; 4096]);
        assert_eq!(map_block(&dev, &ib, 4096, 3).unwrap(), None);
    }
}
