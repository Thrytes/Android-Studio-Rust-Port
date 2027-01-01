//! Original Rust-native Dart compiler IR, bytecode VM, and core stdlib subset.

pub mod compiler;
pub mod ir;
pub mod stdlib;
pub mod value;
pub mod vm;

pub use compiler::{compile, compile_source, CompileError};
pub use ir::{
    disassemble, Chunk, ClassProto, CompiledProgram, FieldProto, FunctionProto, OpCode,
    ParamInfo, UpvalueSource,
};
pub use value::{ClosureValue, Instance, Value};
pub use vm::{
    run_source, DebugAction, DebugFrame, DebugHook, RunOutput, RuntimeError, StackFrameInfo, Vm,
};

#[cfg(test)]
mod tests;
