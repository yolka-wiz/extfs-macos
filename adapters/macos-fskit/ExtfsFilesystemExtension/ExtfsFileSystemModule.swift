//
// ExtfsFileSystemModule.swift
//
// Entry point for the FSKit extension. FSKit loads the extension process and
// instantiates the principal class named by the extension's Info.plist
// (`NSPrincipalClass`); that class conforms to `FSFileSystemModule` and hands
// FSKit `FSFileSystemExtension` instances that answer for our ext filesystem.
//
// UNVERIFIED: FSKit API signatures below are written from Apple's documented
// FSKit model; the exact argument/closure types must be confirmed against the
// SDK / stock FSKit sample on a real Mac. Tags please fix: TODO(FSKit).
//
import Foundation
import FSKit   // UNVERIFIED availability

/// FSKit module-so entry point (the extension's principal class).
///
/// produces and owns the `ExtfsFileSystemExtension` instances FSKit asks for.
final class ExtfsFileSystemModule: NSObject, FSFileSystemModule {

    // TODO(FSKit): FSFileSystemModule may require conformance whose exact
    // requirements differ by SDK. Kept minimal; confirm on target OS.

    /// Called once when the extension process has finished launching.
    func didFinishLaunching(_ completionHandler: @escaping (Error?) -> Void) {
        // Nothing to do yet; the filesystem extension is created on demand.
        // TODO(FSKit): confirm required signature; register any filters here.
        completionHandler(nil)
    }

    /// Create a new filesystem extension to answer FSKit requests.
    func newFileSystemExtension(_ params: Any?,
                                completionHandler: @escaping
                                (FSFileSystemExtension?, Error?) -> Void) {
        completionHandler(ExtfsFileSystemExtension(), nil)
    }
}
