//! Rust Studio native C++/NDK plugin.
//!
//! Facade crate: the canonical implementation (C/C++ lexer, error-tolerant
//! parser, symbol index, headless LSP server + NDK helpers) lives in the
//! repository root `src/` files. This crate wires the same sources through
//! `#[path]` includes so the sources in `src/` are the single source of truth
//! for the host crate, the shared crate and this plugin.
//!
//! Language server: `cpp` (C/C++/Objective-C++) — analysis + LSP over
//! `src/toolchain/`. NDK tooling: ndk-build / CMake / presets / cache /
//! targets / NDK discovery / Prefab / variant / flags / wizard.

#[path = "../../../src/toolchain/mod.rs"]
mod toolchain;

pub use toolchain::*;
pub use toolchain::diag;
pub use toolchain::source;
pub use toolchain::cpp;
pub use toolchain::server;

#[path = "../../../src/ndkbuild.rs"]
pub mod ndkbuild;
#[path = "../../../src/cmakeimport.rs"]
pub mod cmakeimport;
#[path = "../../../src/ndkversion.rs"]
pub mod ndkversion;
#[path = "../../../src/nativedeps.rs"]
pub mod nativedeps;
#[path = "../../../src/nativevariant.rs"]
pub mod nativevariant;
#[path = "../../../src/nativeintel.rs"]
pub mod nativeintel;
#[path = "../../../src/cxxsource.rs"]
pub mod cxxsource;
#[path = "../../../src/preprocessor.rs"]
pub mod preprocessor;
#[path = "../../../src/cmakecache.rs"]
pub mod cmakecache;
#[path = "../../../src/cmakepreset.rs"]
pub mod cmakepreset;
#[path = "../../../src/cmaketarget.rs"]
pub mod cmaketarget;
#[path = "../../../src/nativesymbols.rs"]
pub mod nativesymbols;
#[path = "../../../src/nativealloc.rs"]
pub mod nativealloc;
#[path = "../../../src/nativearchive.rs"]
pub mod nativearchive;
#[path = "../../../src/nativewizard.rs"]
pub mod nativewizard;
