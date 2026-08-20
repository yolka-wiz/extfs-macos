//! Portable read-only ext2/ext3/ext4 parser core.
//!
//! This crate is deliberately free of any platform dependency (no FSKit, no
//! FUSE, no BSD/macOS conventions). It consumes a random-access [`BlockDevice`]
//! (defined in `extfs-block`) and produces data + typed errors. Adapters
//! translate errors/panics at their own boundary.
//!
//! Invariants (see docs/security-model.md):
//! * Never read past the device length — all offset math is checked.
//! * Never silently accept an unsupported incompatible feature bit.
//! * Never mutate a source image.

pub mod block;
pub mod blockmap;
pub mod bytes;
pub mod directories;
pub mod error;
pub mod extents;
pub mod features;
pub mod groups;
pub mod inode;
pub mod read_only;
pub mod superblock;
pub mod types;
pub mod validation;

pub use block::Block;
pub use error::{ExtfsError, ExtfsResult};
pub use read_only::Filesystem;

/// The ext4 on-disk magic number ("\123\357").
pub const EXT_SUPER_MAGIC: u16 = 0xEF53;
