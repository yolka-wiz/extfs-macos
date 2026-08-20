//
// ExtfsCoreBridge.swift
//
// Pure Swift marshalling layer over the Rust C ABI defined in
// `crates/extfs-capi/include/extfs.h`.
//
// RULE (per the plan, section 4.5): this Swift layer contains NO ext4 parsing
// logic. Every question about on-disk structure ("what inode is `foo` in this
// directory?", "what are the attributes of inode N?", "what bytes are in this
// file?") is delegated to the Rust core through the C ABI. Swift only:
//   * owns an opaque extfs_handle,
//   * maps C error codes to a Swift enum / NSError,
//   * converts C extfs_stat / extfs_dirent snapshots into Swift value types,
//   * marshals buffer reads and readlink targets.
//
// The C ABI is imported through the bridging header `ExtfsBridging.h`
// (and `module.modulemap`). The Swift symbols used below (extfs_open,
// extfs_stat_inode, extfs_lookup, extfs_readdir, extfs_read, extfs_readlink,
// extfs_close, plus the extfs_* value types) come from that import.
//
// UNVERIFIED: this file was authored on Linux where no Swift toolchain /
// macOS SDK exists, so it has NOT been compiled. It is written to be
// correct-by-construction against the extfs.h signatures, but the exact
// argument labels / optionality the Swift C importer generates for the C
// symbols must be confirmed the first time this is built on a real Mac
// (or a tart/Tahoe macOS VM). Seek-and-fix points are tagged TODO(swift-cabi).
//

import Foundation

/// Mirror of the C `extfs_error_t` codes (see include/extfs.h). Keeping the
/// values here matches the C header and lets us map negative returns
/// without trusting the importer to expose the C enum's cases.
enum ExtfsErrorCode: Int32 {
    case ok              = 0
    case eio             = -1
    case ecorrupt        = -2
    case eunsupported    = -3
    case enoent          = -4
    case enotdir         = -5
    case eisdir          = -6
    case eperm           = -7
    case erofs           = -8
    case einval          = -9
    case eoverflow       = -10
    case enotrecoverable = -11
    case enotext         = -12
    case epanic          = -13

    /// Human-readable description of a (negative) C error code.
    var label: String {
        switch self {
        case .ok:              return "ok"
        case .eio:             return "block device I/O failed"
        case .ecorrupt:        return "on-disk corruption / invariant violated"
        case .eunsupported:    return "unsupported on-disk feature"
        case .enoent:          return "not found"
        case .enotdir:         return "not a directory"
        case .eisdir:          return "is a directory"
        case .eperm:           return "permission denied"
        case .erofs:           return "read-only filesystem"
        case .einval:          return "invalid argument / name"
        case .eoverflow:       return "overflow"
        case .enotrecoverable: return "journal recovery required"
        case .enotext:         return "not an ext filesystem"
        case .epanic:          return "Rust panic contained at C boundary"
        }
    }
}

/// POSIX file-type bits mirrored from `sys/stat.h` + ext on-disk d_type.
/// The Rust core stores mode bits in `extfs_stat.mode` (S_IFMT in the top 4
/// bits); the d_type in `extfs_dirent.file_type` uses ext's 1..=7 convention.
enum ExtfsFileType {
    static let typeMask: UInt32 = 0o170000
    static let typeReg:  UInt32 = 0o100000
    static let typeDir:  UInt32 = 0o040000
    static let typeLnk:  UInt32 = 0o120000
    static let typeBlk:  UInt32 = 0o060000
    static let typeChr:  UInt32 = 0o020000
    static let typeFifo: UInt32 = 0o010000
    static let typeSock: UInt32 = 0o140000

    /// Map an on-disk d_type byte (1..=7) to a S_IFMT mode constant.
    /// d_type 2=dir, 1=reg, 7=symlink, 3=char, 4=block, 5=fifo, 6=socket.
    static func mode(fromDT dType: UInt8) -> UInt32 {
        switch dType {
        case 2: return typeDir
        case 7: return typeLnk
        case 3: return typeChr
        case 4: return typeBlk
        case 5: return typeFifo
        case 6: return typeSock
        default: return typeReg // 1 and unknown treat as regular file
        }
    }
}

/// A lightweight, POSIX-flavoured stat snapshot used by the FSKit mapping
/// layer. Fields are copied out of the C `extfs_stat` struct. This is pure
/// data — no FSKit types here.
struct ExtfsAttr {
    var ino: UInt64
    var mode: UInt32
    var nlink: UInt32
    var uid: UInt32
    var gid: UInt32
    var size: UInt64
    var blocks: UInt64
    var atime: Int64
    var mtime: Int64
    var ctime: Int64

    var isDirectory: Bool { (mode & ExtfsFileType.typeMask) == ExtfsFileType.typeDir }
    var isRegular: Bool   { (mode & ExtfsFileType.typeMask) == ExtfsFileType.typeReg }
}

/// A single directory entry as reported by the Rust `extfs_readdir` callback.
/// `name` is raw bytes, NOT NUL-terminated; we copy it into a Swift String.
struct ExtfsDirentView {
    var ino: UInt64
    var dType: UInt8
    var name: String
}

/// Read-only error thrown by `ExtfsFilesystem`. `code` is the original
/// negative `extfs_error_t` (so no information is lost); the NSError domain
/// is local to the adapter and does not pretend to be a real FSKit/POSIX code.
struct ExtfsError: Error, CustomStringConvertible {
    let code: Int32
    let description: String

    init(code: Int32) {
        self.code = code
        self.description = ExtfsErrorCode(rawValue: code)?.label
            ?? "unknown extfs error \(code)"
    }

    static func from(_ rc: Int32) -> ExtfsError? {
        rc < 0 ? ExtfsError(code: rc) : nil
    }
}

/// Owns an opened ext filesystem obtained from the Rust C ABI.
///
/// The lifetime rule from include/extfs.h: `extfs_open` COPIES the
/// `extfs_block_ops` it is handed, but keeps the caller's `ctx` pointer for the
/// lifetime of the handle. The `ExtfsBlockDevice` (which provides that ctx)
/// MUST therefore outlive this object; the FSKit layer is responsible for that
/// ordering.
final class ExtfsFilesystem {
    /// Opaque `extfs_handle*`. Never dereferenced — passed verbatim to C.
    private let handle: OpaquePointer?

    /// The block-ops vtable + backend this filesystem reads through. Retained
    /// for the lifetime of the handle so its `ctx` stays valid (see header).
    private let blockDevice: ExtfsBlockDevice

    init(blockDevice: ExtfsBlockDevice) throws {
        self.blockDevice = blockDevice
        var ops = blockDevice.makeCOps()
        // TODO(swift-cabi): confirm `extfs_open` imports as taking
        // `UnsafePointer<extfs_block_ops>`; the address-of is required.
        guard let h = extfs_open(&ops) else {
            throw ExtfsError(code: ExtfsErrorCode.enotext.rawValue)
        }
        self.handle = h
    }

    deinit {
        if let handle = handle {
            extfs_close(handle)
        }
    }

    /// Get attributes for `ino`. Throws ExtfsError on a negative return.
    func stat(ino: UInt64) throws -> ExtfsAttr {
        guard let handle = handle else { throw ExtfsError(code: ExtfsErrorCode.einval.rawValue) }
        var st = extfs_stat()
        let rc = extfs_stat_inode(handle, ino, &st)
        if let err = ExtfsError.from(rc) { throw err }
        return ExtfsAttr(ino: st.ino, mode: st.mode, nlink: st.nlink,
                         uid: st.uid, gid: st.gid, size: st.size,
                         blocks: st.blocks, atime: st.atime,
                         mtime: st.mtime, ctime: st.ctime)
    }

    /// Look up `name` inside directory `parent`; returns the found inode.
    func lookup(parent: UInt64, name: String) throws -> UInt64 {
        guard let handle = handle else { throw ExtfsError(code: ExtfsErrorCode.einval.rawValue) }
        let bytes = Array(name.utf8)
        var found: UInt64 = 0
        let rc = bytes.withUnsafeBufferPointer { buf -> Int32 in
            // TODO(swift-cabi): confirm the `name`/`name_len` labels that the
            // C importer generates for extfs_lookup.
            extfs_lookup(handle, parent, buf.baseAddress, buf.count, &found)
        }
        if let err = ExtfsError.from(rc) { throw err }
        return found
    }

    /// Read exactly one directory's entries from the Rust core.
    func readdir(ino: UInt64) throws -> [ExtfsDirentView] {
        guard let handle = handle else { throw ExtfsError(code: ExtfsErrorCode.einval.rawValue) }
        var out: [ExtfsDirentView] = []

        // The C ABI calls `cb(ent, ctx)` for each entry; name is not
        // NUL-terminated, so we copy it using the length field.
        // The callback must be @convention(c) so it can be handed to C.
        let cb: @convention(c) (UnsafePointer<extfs_dirent>?, UnsafeMutableRawPointer?) -> Int32 = {
            (ent, ctx) in
            guard let ent = ent, let ctx = ctx else { return 1 }
            let collector = Unmanaged<DirCollector>.fromOpaque(ctx).takeUnretainedValue()
            let nameLen = Int(ent.pointee.name_len)
            let nameBytes = UnsafeBufferPointer(start: ent.pointee.name, count: nameLen)
            let name = String(decoding: nameBytes, as: UTF8.self)
            collector.entries.append(
                ExtfsDirentView(ino: ent.pointee.ino,
                                dType: ent.pointee.file_type,
                                name: name))
            return 0 // continue
        }

        var collector = DirCollector()
        let rc = withUnsafeMutablePointer(to: &collector) {
            extfs_readdir(handle, ino, cb, UnsafeMutableRawPointer($0))
        }
        if let err = ExtfsError.from(rc) { throw err }
        return collector.entries
    }

    /// Read up to `len` bytes of file `ino` at `offset`. Returns the bytes
    /// actually read (may be fewer at end of file).
    func read(ino: UInt64, offset: UInt64, len: Int) throws -> [UInt8] {
        guard let handle = handle else { throw ExtfsError(code: ExtfsErrorCode.einval.rawValue) }
        var buf = [UInt8](repeating: 0, count: len)
        let n = buf.withUnsafeMutableBytes { raw -> Int in
            // TODO(swift-cabi): confirm extfs_read's void* / len parameter types.
            Int(extfs_read(handle, ino, offset, raw.baseAddress, len))
        }
        if n < 0 { throw ExtfsError(code: Int32(n)) }
        return Array(buf.prefix(n))
    }

    /// Read the symlink target of `ino`. Throws ExtfsError if `ino` is not a
    /// symlink (or the target cannot be read).
    func readlink(ino: UInt64) throws -> String {
        guard let handle = handle else { throw ExtfsError(code: ExtfsErrorCode.einval.rawValue) }
        // Probe with a fixed-size buffer; symlink targets are small on ext.
        var buf = [UInt8](repeating: 0, count: 4096)
        let n = buf.withUnsafeMutableBytes { raw -> Int in
            Int(extfs_readlink(handle, ino, raw.baseAddress, buf.count))
        }
        if n < 0 { throw ExtfsError(code: Int32(n)) }
        return String(decoding: buf.prefix(n), as: UTF8.self)
    }

    /// Small mutable box used to gather entries from the readdir callback.
    private final class DirCollector {
        var entries: [ExtfsDirentView] = []
    }
}
