//! Typed error model for the extfs core.
//!
//! Errors are converted to CLI exit codes, FUSE errno values, and FSKit/POSIX
//! errors only at the adapter boundary. Errors identify the operation but must
//! not leak raw memory contents or unnecessary sensitive paths.

use core::fmt;

/// A typed, `no_std`-friendly error.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExtfsError {
    /// Underlying block device I/O failed.
    Io,
    /// On-disk structure was corrupt / violated an invariant.
    Corrupt(String),
    /// A feature referenced on disk is not supported by this build.
    UnsupportedFeature(String),
    /// The named object does not exist.
    NotFound,
    /// The object is not a directory.
    NotDirectory,
    /// The object is a directory (where a non-directory was expected).
    IsDirectory,
    /// Access was denied by policy / mode bits.
    PermissionDenied,
    /// The operation requires write access and is not available.
    ReadOnly,
    /// The name is invalid (empty, too long, contains `/`, or is `.`/`..` misuse).
    InvalidName,
    /// A checked integer arithmetic / offset operation overflowed.
    Overflow,
    /// The filesystem requires journal recovery and is not fully clean.
    JournalRecoveryRequired,
    /// The filesystem is not an ext2/ext3/ext4 filesystem we recognize.
    NotExt,
}

pub type ExtfsResult<T> = Result<T, ExtfsError>;

impl fmt::Display for ExtfsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ExtfsError::Io => write!(f, "I/O error reading block device"),
            ExtfsError::Corrupt(d) => write!(f, "corrupt filesystem: {d}"),
            ExtfsError::UnsupportedFeature(feat) => {
                write!(f, "unsupported filesystem feature: {feat}")
            }
            ExtfsError::NotFound => write!(f, "not found"),
            ExtfsError::NotDirectory => write!(f, "not a directory"),
            ExtfsError::IsDirectory => write!(f, "is a directory"),
            ExtfsError::PermissionDenied => write!(f, "permission denied"),
            ExtfsError::ReadOnly => write!(f, "operation is read-only"),
            ExtfsError::InvalidName => write!(f, "invalid name"),
            ExtfsError::Overflow => write!(f, "offset overflow"),
            ExtfsError::JournalRecoveryRequired => {
                write!(f, "journal recovery required (dirty filesystem)")
            }
            ExtfsError::NotExt => write!(f, "not an ext filesystem"),
        }
    }
}

impl std::error::Error for ExtfsError {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn error_displays_without_panicking() {
        for e in [
            ExtfsError::Io,
            ExtfsError::Corrupt("bad inode".into()),
            ExtfsError::UnsupportedFeature("encrypted".into()),
            ExtfsError::NotFound,
            ExtfsError::ReadOnly,
            ExtfsError::JournalRecoveryRequired,
        ] {
            let s = format!("{e}");
            assert!(!s.is_empty());
        }
    }
}
