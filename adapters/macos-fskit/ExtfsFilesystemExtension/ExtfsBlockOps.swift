//
// ExtfsBlockOps.swift
//
// Bridges a read-only random-access byte source into the Rust `extfs_block_ops`
// C vtable (see crates/extfs-capi/include/extfs.h). This is the block layer
// the Rust core reads the filesystem through.
//
// The vtable is three `@convention(c)` functions plus an opaque `ctx` pointer.
// We keep the Swift backend alive for the whole handle lifetime and pass a
// borrowed (unretained) reference to it as `ctx`; the C functions recover the
// backend from `ctx` on every call. mirroring the ownership rule in the header
// ("the caller retains ownership of ctx").
//
// RULE: this file contains NO ext4 parsing. It only converts byte-range reads
// into `read_at` calls and reports length / sector size.
//
// UNVERIFIED: authorship happened on Linux with no Swift toolchain; the exact
// C-imported field labels / optionality of `extfs_block_ops` are confirmed on
// the first Mac build (TODO(swift-cabi)).
//

import Foundation

/// Abstract read-only random-access byte source. On macOS this is backed by an
/// `FSBlockDeviceResource` (see `MacBlockDevice.swift`). Kept as a protocol so
/// the block layer can be unit-tested against an in-memory byte array on Linux
/// semantics without touching FSKit. Thread-safe by contract: the Rust core
/// may issue reads from any of its threads.
protocol ExtfsByteSource: AnyObject {
    /// Total length of the device in bytes.
    var length: UInt64 { get }
    /// Sector size the device reports (informational; the Rust core reads at
    /// byte granularity and currently ignores it).
    var logicalSectorSize: UInt32 { get }
    /// Read exactly `dst.count` bytes of `dst` from `offset`. Throws on any
    /// failure and MUST NOT partially mutate `dst` on failure (the Rust core
    /// relies on this from the C ABI too).
    func read(into dst: UnsafeMutableRawBufferPointer, at offset: UInt64) throws
}

/// Owns a byte source and produces a C `extfs_block_ops` vtable pointing at it.
///
/// The vtable's `ctx` is an unretained `Unmanaged` reference to `self`, so the
/// caller must keep this object alive for as long as the vtable / the opened
/// handle is used. `ExtfsFilesystem` does exactly that (it retains its
/// `ExtfsBlockDevice` for the handle's lifetime).
final class ExtfsBlockDevice {
    let source: ExtfsByteSource

    init(source: ExtfsByteSource) {
        self.source = source
    }

    /// Build the C vtable for this device. The returned value is only valid
    /// while `self` is alive (it carries an unretained ctx pointer).
    func makeCOps() -> extfs_block_ops {
        var ops = extfs_block_ops()
        ops.len = blockOpsLen
        ops.logical_sector_size = blockOpsSectorSize
        ops.read_at = blockOpsReadAt
        ops.ctx = Unmanaged.passUnretained(self).toOpaque()
        return ops
    }
}

// MARK: - C vtable entry points (@convention(c))

/// extfs_block_ops.len: total device length in bytes.
private func blockOpsLen(_ ctx: UnsafeMutableRawPointer?) -> UInt64 {
    guard let ctx = ctx else { return 0 }
    let device = Unmanaged<ExtfsBlockDevice>.fromOpaque(ctx).takeUnretainedValue()
    return device.source.length
}

/// extfs_block_ops.logical_sector_size: informational sector size.
private func blockOpsSectorSize(_ ctx: UnsafeMutableRawPointer?) -> UInt32 {
    guard let ctx = ctx else { return 0 }
    let device = Unmanaged<ExtfsBlockDevice>.fromOpaque(ctx).takeUnretainedValue()
    return device.source.logicalSectorSize
}

/// extfs_block_ops.read_at: read exactly n bytes at offset into dst.
/// Returns 0 on success, nonzero on failure (dst must be untouched on failure).
private func blockOpsReadAt(_ ctx: UnsafeMutableRawPointer?,
                            _ offset: UInt64,
                            _ dst: UnsafeMutablePointer<UInt8>?,
                            _ n: Int) -> Int32 {
    guard let ctx = ctx, let dst = dst else { return -1 }
    let device = Unmanaged<ExtfsBlockDevice>.fromOpaque(ctx).takeUnretainedValue()
    let buf = UnsafeMutableRawBufferPointer(start: dst, count: n)
    do {
        // The Rust core also bounds-checks against length, but we reject an
        // out-of-range read here too and never touch dst on failure.
        if offset > device.source.length
            || n > Int(device.source.length - offset) {
            return -1
        }
        try device.source.read(into: buf, at: offset)
        return 0
    } catch {
        return -1
    }
}
