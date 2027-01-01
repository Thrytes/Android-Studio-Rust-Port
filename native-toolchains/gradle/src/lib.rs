//! Rust Studio native Gradle integration plugin.
//!
//! Facade crate: the canonical implementation (Gradle wrapper resolution,
//! Kotlin DSL + Groovy script analysis, module/task discovery, JDK/toolchain
//! selection, build-output parsing, DSL completion) lives in the repository
//! root `src/` files. This crate wires the same sources through `#[path]`
//! includes so the sources in `src/` are the single source of truth for the
//! host crate and this plugin.
//!
//! Wired modules:
//! - `gradleparser` — build script assignment parser (Groovy + Kotlin DSL)
//! - `gradlestructure` — Android variant matrix (flavors × build types)
//! - `gradledsl` — build-script DSL completion
//! - `gradletasks` — module/task discovery and parsing
//! - `gradlejdk` — JDK resolution from properties / JAVA_HOME / PATH / wrapper
//! - `toolchain` — toolchain selection (version/vendor/path)
//! - `gradleflags` — offline build invocations and offline-failure detection
//! - `gradlehome` — effective Gradle user home resolution
//! - `buildoutput` — Gradle build-output diagnostics parsing

#[path = "../../../src/gradleparser.rs"]
pub mod gradleparser;
#[path = "../../../src/gradlestructure.rs"]
pub mod gradlestructure;
#[path = "../../../src/gradledsl.rs"]
pub mod gradledsl;
#[path = "../../../src/gradletasks.rs"]
pub mod gradletasks;
#[path = "../../../src/gradlejdk.rs"]
pub mod gradlejdk;
#[path = "../../../src/toolchain.rs"]
pub mod toolchain;
#[path = "../../../src/gradleflags.rs"]
pub mod gradleflags;
#[path = "../../../src/gradlehome.rs"]
pub mod gradlehome;
#[path = "../../../src/buildoutput.rs"]
pub mod buildoutput;
