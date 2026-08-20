//
// build.sh — build the macOS FSKit adapter with xcodebuild.
//
// Builds the adapter for the local Mac (arm64 default). This script is what the
// CI job calls; it is intentionally UNSIGNED so it works without a signing
// identity or provisioning, which also means it CANNOT validate FSKit
// activation (the module needs the FSKit entitlement + signing to be accepted
// by the runtime).
//
// It also cross-compiles the Rust core first so the Swift target has the FFI
// to link against. See the adapter README for the full manual sequence.
//
// UNVERIFIED: xcodebuild flags / project structure must be confirmed on a real
// Mac. Failures here do not imply the Rust core is broken (that is covered and
// verified by .github/workflows/macos-build.yml and the Linux CI).
//
set -euo pipefail

cd "$(dirname "$0")"
PROJECT="ExtfsMacOS.xcodeproj"

export PATH="$HOME/.cargo/bin:$PATH"

echo "==> (1/3) Cross-compile the Rust C ABI for this Mac (aarch64-apple-darwin)"
rustup target add aarch64-apple-darwin
# Staticlib, so Xcode links the extfs core directly into the appex (no dylib
# embedding / rpath games). Build with panic=unwind so the FFI's catch_unwind
# containment actually works (see crates/extfs-capi/src/lib.rs doc).
RUSTFLAGS="-C panic=unwind" \
  cargo build -p extfs-capi --target aarch64-apple-darwin --release

echo "==> (2/3) Locate the built staticlib for link flags"
STATICLIB="$(pwd)/../../target/aarch64-apple-darwin/release/libextfs_capi.a"
test -f "$STATICLIB" || { echo "staticlib not found: $STATICLIB"; exit 1; }

LIB_DIR="$(dirname "$STATICLIB")"

echo "==> (3/3) xcodebuild (UNSIGNED)"
xcodebuild \
  -project "$PROJECT" \
  -scheme ExtfsHost \
  -configuration Debug \
  -sdk macosx \
  CODE_SIGNING_ALLOWED=NO \
  CODE_SIGNING_REQUIRED=NO \
  OTHER_LDFLAGS="-L${LIB_DIR} -lextfs_capi" \
  HEADER_SEARCH_PATHS="$(pwd)/../../crates/extfs-capi/include" \
  build

echo "==> Done (unsigned build). FSKit runtime activation is NOT covered here;"
echo "==> validate on a real Mac / macOS VM per docs/macos-setup.md."
