//
// MacBlockDevice.swift
//
// Backs `ExtfsBlockDevice` (the C `extfs_block_ops` vtable) with Apple's FSKit
// `FSBlockDeviceResource`. This is the only place FSKit storage types touch the
// block layer; it satisfies plan section 4.5's "FSBlockDeviceResource backend".
//
// TODO(FSKit): Verify the exact FSKit API to read from an
// `FSBlockDeviceResource`. The concrete calls below are plausible but NOT
// validated — there is no Swift/FSKit toolchain in the authoring environment,
// and FSKit changed between macOS releases. Confirm against Apple's FSKit
// documentation / the stock FSKit sample on a real Mac (or tart/Tahoe VM)
// before relying on any of it. See the adapter README.
//
import Foundation
import FSKit   // UNVERIFIED: availability of `import FSKit` on this SDK/OS.

/// An `ExtfsByteSource` backed by an FSKit `FSBlockDeviceResource`.
///
/// FSKit hands the extension a resource (a disk / partition / raw image) after
/// the module matches the media (see Info.plist). We adapt it to the byte-range
/// reads the Rust core needs, preserving the read-only guarantee: this source
/// never issues a write.
final class FSKitBlockByteSource: ExtfsByteSource {

    let length: UInt64
    let logicalSectorSize: UInt32

    /// TODO(FSKit): keep a strong reference to the `FSBlockDeviceResource`
    /// that FSKit delivered. Exact type/lifetime TBD.
    private let resource: Any

    init(resource: Any, length: UInt64, logicalSectorSize: UInt32) {
        self.resource = resource
        self.length = length
        self.logicalSectorSize = logicalSectorSize
    }

    func read(into dst: UnsafeMutableRawBufferPointer, at offset: UInt64) throws {
        // TODO(FSKit): call the FSBlockDeviceResource read API to fill `dst`
        // with `dst.count` bytes at `offset`. Deterministic candidates from the
        // FSKit docs (to be verified):
        //   resource.read(offset, into: dstBaseAddress, length: dst.count)
        // The exact selector / availability is UNVERIFIED. Until this is wired,
        // synthesize a hard failure so the Rust core sees EIO rather than
        // garbage, keeping the read-only contract safe.
        throw ExtfsError(code: ExtfsErrorCode.eio.rawValue)
    }
}

/// Convenience: build an `ExtfsBlockDevice` from an FSKit block resource.
/// TODO(FSKit): obtain `length`/`logicalSectorSize` from the resource's
/// block-device metadata (UNVERIFIED field names) once the real API is known.
func makeFSKitBlockDevice(resource: Any,
                          length: UInt64,
                          logicalSectorSize: UInt32 = 512) -> ExtfsBlockDevice {
    let source = FSKitBlockByteSource(resource: resource,
                                      length: length,
                                      logicalSectorSize: logicalSectorSize)
    return ExtfsBlockDevice(source: source)
}
