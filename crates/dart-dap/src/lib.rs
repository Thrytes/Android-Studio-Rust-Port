//! Debug Adapter Protocol (DAP) session engine for native Dart debugging.
//!
//! Provides Content-Length framed JSON DAP transport, breakpoint management,
//! stepping state machine, stack/variable inspection models, and request
//! dispatch decoupled from any specific VM backend (binds cleanly to `dart-vm`'s
//! `DebugHook`).

pub mod controller;
pub mod protocol;
pub mod vm_bridge;

pub use controller::{
    Breakpoint, BreakpointController, DebugAction, DebugSnapshot, FrameSnapshot, StepMode,
    VariableSnapshot,
};
pub use protocol::{read_dap_message, write_dap_message, DapSession};
pub use vm_bridge::DapVmHook;
