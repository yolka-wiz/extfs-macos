//! Narrow panic-safe C ABI for the extfs core.
//!
//! Swift (FSKit) and FUSE adapters call this boundary. Rust panics must never
//! cross it, so every exported function wraps its body in `catch_unwind`.

pub mod types;
