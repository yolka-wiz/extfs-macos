//! Read-only block-device abstraction.
//!
//! The extfs core needs a random-access, read-only block device. This crate
//! defines the trait the core consumes, plus a file-backed implementation for
//! regular image files and an in-memory implementation for tests/fuzzing.
//! Adaptations to real block devices on macOS (via FSKit) or Linux
//! (`/dev/loop*`) implement this trait at their boundary, keeping the core
//! platform-independent.

use std::fs::File;
use std::io::{Read as _, Seek as _, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// Error returned by a block device.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BlockError {
    /// Underlying I/O failed.
    Io(String),
    /// The requested read range exceeds the device length.
    OutOfRange,
}

impl std::fmt::Display for BlockError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            BlockError::Io(s) => write!(f, "block I/O error: {s}"),
            BlockError::OutOfRange => write!(f, "read out of range"),
        }
    }
}

impl std::error::Error for BlockError {}

/// A random-access, read-only block device.
///
/// Implementors must guarantee that `read_at` never writes more than
/// `dst.len()` bytes and returns an error (not partial silence) on failure.
pub trait BlockDevice {
    /// Total device length in bytes.
    fn len(&self) -> u64;
    /// True if the device is empty.
    fn is_empty(&self) -> bool {
        self.len() == 0
    }
    /// Logical sector size in bytes (informational).
    fn log_sector_size(&self) -> u32;
    /// Read exactly `dst.len()` bytes at `offset` into `dst`.
    ///
    /// Contract: if `[offset, offset+dst.len())` is not fully within the
    /// device, this returns `Err(BlockError::OutOfRange)` and does not
    /// partially mutate `dst`.
    fn read_at(&self, offset: u64, dst: &mut [u8]) -> Result<(), BlockError>;
}

/// A file-backed [`BlockDevice`] for regular ext4 image files.
///
/// This is the primary implementation used by the CLI tools and tests. The
/// file handle is shared via an interior `Mutex` so the device can be `Send`
/// + `Sync` while keeping reads serialized (only one in-flight read at a time).
pub struct FileBlockDevice {
    file: Mutex<File>,
    len: u64,
}

impl FileBlockDevice {
    /// Open a regular file as a read-only block device.
    pub fn open<P: AsRef<Path>>(path: P) -> Result<Self, BlockError> {
        let f = File::open(path).map_err(|e| BlockError::Io(e.to_string()))?;
        let len = f
            .metadata()
            .map_err(|e| BlockError::Io(e.to_string()))?
            .len();
        Ok(Self {
            file: Mutex::new(f),
            len,
        })
    }
}

impl BlockDevice for FileBlockDevice {
    fn len(&self) -> u64 {
        self.len
    }

    fn log_sector_size(&self) -> u32 {
        512
    }

    fn read_at(&self, offset: u64, dst: &mut [u8]) -> Result<(), BlockError> {
        if dst.is_empty() {
            return Ok(());
        }
        let end = offset
            .checked_add(dst.len() as u64)
            .ok_or(BlockError::OutOfRange)?;
        if end > self.len {
            return Err(BlockError::OutOfRange);
        }
        let mut f = self
            .file
            .lock()
            .map_err(|e| BlockError::Io(e.to_string()))?;
        f.seek(SeekFrom::Start(offset))
            .map_err(|e| BlockError::Io(e.to_string()))?;
        f.read_exact(dst)
            .map_err(|e| BlockError::Io(e.to_string()))?;
        Ok(())
    }
}

impl extfs_core::Block for FileBlockDevice {
    fn len(&self) -> u64 {
        self.len
    }
    fn read_exact_at(&self, offset: u64, dst: &mut [u8]) -> extfs_core::ExtfsResult<()> {
        self.read_at(offset, dst)
            .map_err(|_| extfs_core::ExtfsError::Io)
    }
}

impl extfs_core::Block for MemoryBlockDevice {
    fn len(&self) -> u64 {
        self.bytes.len() as u64
    }
    fn read_exact_at(&self, offset: u64, dst: &mut [u8]) -> extfs_core::ExtfsResult<()> {
        self.read_at(offset, dst)
            .map_err(|_| extfs_core::ExtfsError::Io)
    }
}

/// An in-memory [`BlockDevice`] for tests and fuzzing. Cheap to construct from
/// raw image bytes.
pub struct MemoryBlockDevice {
    bytes: Vec<u8>,
}

impl MemoryBlockDevice {
    pub fn new(bytes: Vec<u8>) -> Self {
        Self { bytes }
    }
}

impl BlockDevice for MemoryBlockDevice {
    fn len(&self) -> u64 {
        self.bytes.len() as u64
    }

    fn log_sector_size(&self) -> u32 {
        512
    }

    fn read_at(&self, offset: u64, dst: &mut [u8]) -> Result<(), BlockError> {
        if dst.is_empty() {
            return Ok(());
        }
        let start = usize::try_from(offset).map_err(|_| BlockError::OutOfRange)?;
        let end = start.checked_add(dst.len()).ok_or(BlockError::OutOfRange)?;
        let slice = self.bytes.get(start..end).ok_or(BlockError::OutOfRange)?;
        dst.copy_from_slice(slice);
        Ok(())
    }
}

/// Write bytes to a fresh temp file and return a [`FileBlockDevice`] over it.
/// Used by tests only.
#[allow(dead_code)]
pub fn file_device_from(bytes: &[u8]) -> (FileBlockDevice, PathBuf) {
    let path = std::env::temp_dir().join(format!(
        "extfs_block_{}_{}.img",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    ));
    std::fs::write(&path, bytes).unwrap();
    let dev = FileBlockDevice::open(&path).unwrap();
    (dev, path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::sync::atomic::{AtomicU64, Ordering};

    static COUNTER: AtomicU64 = AtomicU64::new(0);

    fn temp_path() -> PathBuf {
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        std::env::temp_dir().join(format!("extfs_block_test_{}_{}.tmp", std::process::id(), n))
    }

    fn tempfile_with(bytes: &[u8]) -> PathBuf {
        let path = temp_path();
        let mut f = std::fs::File::create(&path).unwrap();
        f.write_all(bytes).unwrap();
        path
    }

    #[test]
    fn file_device_reads_exact() {
        let path = tempfile_with(b"hello world");
        let dev = FileBlockDevice::open(&path).unwrap();
        let mut buf = [0u8; 5];
        dev.read_at(6, &mut buf).unwrap();
        assert_eq!(&buf, b"world");
    }

    #[test]
    fn file_device_partial_read_at_offset() {
        let path = tempfile_with(b"abcdef");
        let dev = FileBlockDevice::open(&path).unwrap();
        let mut buf = [0u8; 3];
        dev.read_at(2, &mut buf).unwrap();
        assert_eq!(&buf, b"cde");
    }

    #[test]
    fn file_device_eof_is_out_of_range() {
        let path = tempfile_with(b"abc");
        let dev = FileBlockDevice::open(&path).unwrap();
        let mut buf = [0u8; 4];
        assert_eq!(dev.read_at(0, &mut buf), Err(BlockError::OutOfRange));
    }

    #[test]
    fn file_device_out_of_bounds_at_eof() {
        let path = tempfile_with(b"abcdef");
        let dev = FileBlockDevice::open(&path).unwrap();
        let mut buf = [0u8; 1];
        assert_eq!(dev.read_at(6, &mut buf), Err(BlockError::OutOfRange));
    }

    #[test]
    fn zero_length_read_ok_even_at_eof() {
        let path = tempfile_with(b"");
        let dev = FileBlockDevice::open(&path).unwrap();
        assert!(dev.read_at(0, &mut []).is_ok());
        assert_eq!(dev.len(), 0);
        assert!(dev.read_at(1, &mut []).is_ok());
    }

    #[test]
    fn offset_overflow_is_out_of_range() {
        let path = tempfile_with(b"hello");
        let dev = FileBlockDevice::open(&path).unwrap();
        let mut buf = [0u8; 2];
        assert_eq!(
            dev.read_at(u64::MAX - 1, &mut buf),
            Err(BlockError::OutOfRange)
        );
    }

    #[test]
    fn memory_device_reads() {
        let dev = MemoryBlockDevice::new(b"abcdef".to_vec());
        let mut buf = [0u8; 3];
        dev.read_at(1, &mut buf).unwrap();
        assert_eq!(&buf, b"bcd");
        let mut buf2 = [0u8; 10];
        assert!(dev.read_at(0, &mut buf2).is_err());
        assert_eq!(dev.len(), 6);
        assert_eq!(dev.log_sector_size(), 512);
    }

    #[test]
    fn empty_read_on_memory_device() {
        let dev = MemoryBlockDevice::new(vec![0u8; 8]);
        assert!(dev.read_at(0, &mut []).is_ok());
    }
}
