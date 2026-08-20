//
// ExtfsBridging.h
//
// Swift↔C bridging header for the adapter. Pulls in the single FFI surface used
// by every adapter: `crates/extfs-capi/include/extfs.h`.
//
// The header lives outside this target's directory (it is shared with the Rust
// crate), so the include search path must contain
// `$(SRCROOT)/../../crates/extfs-capi/include`. That is set in the Xcode
// build settings (see ExtfsMacOS.xcodeproj / Config) and in build.sh.
//
// The import is guarded so the same header can be included from both the
// Swift bridging mechanism and the C module map without double declaration.
//
#ifndef EXTFS_BRIDGING_H
#define EXTFS_BRIDGING_H

// Location is relative to the crate so it stays correct wherever the repo is
// checked out: the preprocessor resolves it against HEADER_SEARCH_PATHS.
#include <extfs.h>

#endif /* EXTFS_BRIDGING_H */
