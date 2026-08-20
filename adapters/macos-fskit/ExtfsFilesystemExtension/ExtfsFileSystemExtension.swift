//
// ExtfsFileSystemExtension.swift
//
// FSKit filesystem extension skeleton. Translates FSKit lookups/reads to the
// Rust C ABI (via `ExtfsFilesystem` / `ExtfsBlockDevice`) and returns read-only
// errors for every mutation operation.
//
// This file is the FSKit-facing layer. The FSKit API (exact class hierarchy,
// delegate methods, FSItem/FSVolume/FSFileName types, timestamps) is NOT
// validated here — there is no Swift/FSKit toolchain in this environment.
// Every FSKit-proprietary call below is marked TODO(FSKit) and must be checked
// against Apple's FSKit docs and the stock FSKit sample on a real Mac.
// The only code we are confident about is the delegation to `ExtfsFilesystem`,
// which is pure C-ABI marshalling (see ExtfsCoreBridge.swift).
//
import Foundation
import FSKit   // UNVERIFIED availability

/// The filesystem extension: one per matched block resource. Owns the open
/// Rust handle and the block device that feeds it.
final class ExtfsFileSystemExtension: FSFileSystemExtension {

    private var fs: ExtfsFilesystem?

    // MARK: - Open / create the filesystem over a matched resource

    /// Called by FSKit when it has a block device resource to attach.
    /// TODO(FSKit): confirm exact override signature (units: options,
    /// completionHandler) — differs by SDK. This skeleton only documents intent.
    func openFileSystem(withResource resource: FSResource,
                        options: [String: Any],
                        completionHandler: @escaping (Error?) -> Void) {
        // Build the block device from the FSKit resource, then open the Rust
        // core over it.
        // TODO(FSKit): derive length / sector size from `resource`
        // (an FSBlockDeviceResource). Values are placeholders; see
        // MacBlockDevice.swift.
        let blockDevice = makeFSKitBlockDevice(resource: resource,
                                               length: 0 /* TODO(FSKit) */)
        do {
            self.fs = try ExtfsFilesystem(blockDevice: blockDevice)
            completionHandler(nil)
        } catch {
            completionHandler(error)
        }
    }

    // MARK: - Operations

    /// Look up a child item by name in a directory.
    /// TODO(FSKit): confirm the FSItem/FSVolume result shape and how FSKit
    /// expects the found item id back. The Rust lookup below returns the ext
    /// inode which must be boxed into FSKit's `FSItemIdentifier`.
    func lookupItem(_ parent: FSItemIdentifier?,
                    fileName: String,
                    reply: @escaping (FSItemIdentifier?, Error?) -> Void) {
        guard let fs = fs else { reply(nil, ExtfsError(code: ExtfsErrorCode.erois.rawValue)); return }
        guard let parent = parent else {
            reply(nil, ExtfsError(code: ExtfsErrorCode.einval.rawValue))
            return
        }
        do {
            let ino = try fs.lookup(parent: parent,
                                    name: fileName)
            reply(ino, nil) // TODO(FSKit): wrap UInt64 inow in FSItemIdentifier.
        } catch {
            reply(nil, error)
        }
    }

    /// Fetch attributes for an item.
    /// TODO(FSKit): map ExtfsAttr into FSKit's attribute/FSItem result type.
    func getAttributes(_ item: FSItemIdentifier?,
                       reply: @escaping (FSItem?, Error?) -> Void) {
        guard let fs = fs, let item = item else {
            reply(nil, ExtfsError(code: ExtfsErrorCode.einval.rawValue))
            return
        }
        do {
            let attrs = try fs.stat(ino: item) // TODO(FSKit) wrap id -> UInt64
            // TODO(FSKit): build the FSItem/attributes from attrs.
            reply(makeItem(from: attrs), nil)
        } catch {
            reply(nil, error)
        }
    }

    /// Enumerate a directory.
    /// TODO(FSKit): convert [ExtfsDirentView] into FSKit's directory listing
    /// callback API (which may be streaming rather than array-based).
    func readDirectory(_ directory: FSItemIdentifier?,
                       reply: @escaping ([ExtfsDirentView]?, Error?) -> Void) {
        guard let fs = fs, let directory = directory else {
            reply(nil, ExtfsError(code: ExtfsErrorCode.einval.rawValue))
            return
        }
        do {
            let entries = try fs.readdir(ino: directory) // TODO(FSKit) wrap id
            reply(entries, nil)
        } catch {
            reply(nil, error)
        }
    }

    /// Read bytes from a file.
    /// TODO(FSKit): confirm the FSKit read request/callback shape. Below
    /// returns the raw bytes; the FSKit layer must splice into its buffer.
    func read(_ item: FSItemIdentifier?,
              offset: UInt64,
              length: Int,
              reply: @escaping ([UInt8]?, Error?) -> Void) {
        guard let fs = fs, let item = item else {
            reply(nil, ExtfsError(code: ExtfsErrorCode.einval.rawValue))
            return
        }
        do {
            let data = try fs.read(ino: item, offset: offset, len: length)
            reply(data, nil)
        } catch {
            reply(nil, error)
        }
    }

    /// Read a symlink target.
    /// TODO(FSKit): map the symlink String back to the FSKit reply type.
    func readLink(_ item: FSItemIdentifier?,
                  reply: @escaping (String?, Error?) -> Void) {
        guard let fs = fs, let item = item else {
            reply(nil, ExtfsError(code: ExtfsErrorCode.einval.rawValue))
            return
        }
        do {
            reply(try fs.readlink(ino: item), nil) // TODO(FSKit) wrap id
        } catch {
            reply(nil, error)
        }
    }

    /// Report filesystem statistics.
    /// TODO(FSKit): fill FSKit's stats type from the Rust superblock.
    func statfs(_ reply: @escaping (Any?, Error?) -> Void) {
        reply(nil, ExtfsError(code: ExtfsErrorCode.enotsup.rawValue))
    }

    // MARK: - Read-only enforcement (mutations MUST fail)

    /// Every mutation on this read-only filesystem returns EROFS
    /// (extfs_error_t EXTFS_EROFS = -8). None are implemented against the
    /// Rust core; the core is read-only by construction.
    func createItem(_ parent: FSItemIdentifier?,
                    reply: @escaping (Error?) -> Void) {
        reply(ExtfsError(code: ExtfsErrorCode.erofs.rawValue))
    }

    func write(_ item: FSItemIdentifier?,
               data: Data,
               offset: UInt64,
               reply: @escaping (Error?) -> Void) {
        reply(ExtfsError(code: ExtfsErrorCode.erofs.rawValue))
    }

    func deleteItem(_ item: FSItemIdentifier?,
                    reply: @escaping (Error?) -> Void) {
        reply(ExtfsError(code: ExtfsErrorCode.erofs.rawValue))
    }

    /// TODO(FSKit): confirm the FSKit rename signature — it MUST return EROFS.
    func rename(_ source: FSItemIdentifier?,
                in parent: FSItemIdentifier?,
                to newName: String,
                reply: @escaping (Error?) -> Void) {
        reply(ExtfsError(code: ExtfsErrorCode.erofs.rawValue))
    }

    // MARK: - Small helpers

    private func makeItem(from attrs: ExtfsAttr) -> FSItem? {
        // TODO(FSKit): build a real FSItem from attrs (mode, size, timestamps).
        // Returning nil keeps the scaffold honest: FSKit types are unverified.
        return nil
    }

    /// TODO(FSKit): convert an FSKit item id back into the ext inode (UInt64)
    /// that the Rust ABI expects. Individual ops above use the raw identifier
    /// and must route through this once the FSItemIdentifier<->inode mapping
    /// (plan 4.5 "inode-to-FSItemIdentifier mapping") is implemented.
    private func inode(for item: FSItemIdentifier) -> UInt64? {
        return nil
    }
}
