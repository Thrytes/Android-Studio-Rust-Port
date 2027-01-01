//! Bytecode instruction set, chunk storage, prototypes, and disassembler.

use std::collections::HashMap;
use std::fmt::Write as _;

use crate::value::Value;

/// Where a closure's upvalue is captured from in its enclosing function.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UpvalueSource {
    /// `true` if capturing a local cell in the immediate parent frame;
    /// `false` if forwarding an existing upvalue from the immediate parent closure.
    pub is_local: bool,
    /// Slot index in the parent frame's local cells (if `is_local`) or parent's upvalues.
    pub index: usize,
}

/// Typed bytecode instructions for the Dart stack VM.
#[derive(Debug, Clone)]
pub enum OpCode {
    // Constants & stack manipulation
    Constant(usize),
    Null,
    True,
    False,
    Pop,
    Dup,

    // Variables (locals, boxed cells for captured locals, upvalues, globals)
    LoadLocal(usize),
    StoreLocal(usize),
    AllocCell(usize),
    LoadCell(usize),
    StoreCell(usize),
    LoadUpvalue(usize),
    StoreUpvalue(usize),
    LoadGlobal(String),
    StoreGlobal(String),
    DefineGlobal(String),

    // Collections
    BuildList(usize),
    BuildMap(usize),
    GetIndex,
    SetIndex,

    // Objects & classes
    LoadThis,
    NewInstance {
        class_name: String,
        ctor_name: String,
        arg_count: u8,
        arg_names: Vec<Option<String>>,
    },
    GetField(String),
    SetField(String),
    InitField(String),
    GetStaticField {
        class_name: String,
        name: String,
    },
    SetStaticField {
        class_name: String,
        name: String,
    },
    CallMethod {
        name: String,
        arg_count: u8,
        arg_names: Vec<Option<String>>,
    },
    CallSuper {
        name: String,
        arg_count: u8,
        arg_names: Vec<Option<String>>,
    },
    CallSuperCtor {
        ctor_name: String,
        arg_count: u8,
        arg_names: Vec<Option<String>>,
    },
    IsType {
        type_name: String,
        negated: bool,
    },
    AssertNonNull,

    // Arithmetic & bitwise operators
    Add,
    Sub,
    Mul,
    Div,
    IntDiv,
    Mod,
    Neg,
    Not,
    BitNot,
    BitAnd,
    BitOr,
    BitXor,
    Shl,
    Shr,
    UShr,

    // Comparisons
    Eq,
    Neq,
    Lt,
    Lte,
    Gt,
    Gte,

    // Control flow (absolute instruction indices inside the current Chunk)
    Jump(usize),
    JumpIfFalse(usize),
    JumpIfTrue(usize),
    JumpIfNull(usize),
    JumpIfNotNull(usize),

    // Functions & closures
    MakeClosure(usize, Vec<UpvalueSource>),
    Call {
        arg_count: u8,
        arg_names: Vec<Option<String>>,
    },
    Return,

    // String interpolation helper: pops N values and concatenates their `to_dart_string()`
    ConcatStrings(usize),

    // Exceptions
    PushTry {
        catch_ip: Option<usize>,
        finally_ip: Option<usize>,
    },
    PopTry,
    EnterFinally,
    EndFinally,
    Throw,
    LoadLastStackTrace,

    // Async / Future
    Await,
    MakeFuture,
}

/// Bytecode container with parallel line table and constant pool.
#[derive(Debug, Clone, Default)]
pub struct Chunk {
    pub code: Vec<OpCode>,
    pub lines: Vec<u32>,
    pub constants: Vec<Value>,
}

impl Chunk {
    pub fn new() -> Self {
        Self::default()
    }

    /// Emit an instruction with its 1-based source line number; returns instruction index.
    pub fn emit(&mut self, op: OpCode, line: u32) -> usize {
        let idx = self.code.len();
        self.code.push(op);
        self.lines.push(line);
        idx
    }

    /// Append a constant value to the pool and return its index.
    pub fn add_constant(&mut self, value: Value) -> usize {
        let idx = self.constants.len();
        self.constants.push(value);
        idx
    }

    /// Current instruction offset (next index to be emitted).
    pub fn len(&self) -> usize {
        self.code.len()
    }

    pub fn is_empty(&self) -> bool {
        self.code.is_empty()
    }
}

/// Parameter metadata supporting positional, optional positional, named, and `this.x` formals.
#[derive(Debug, Clone)]
pub struct ParamInfo {
    pub name: String,
    pub slot: usize,
    pub is_named: bool,
    pub is_optional: bool,
    pub is_required: bool,
    pub is_this_field: bool,
    pub default_value: Option<Value>,
}

/// Compiled function / method / constructor / closure prototype.
#[derive(Debug, Clone)]
pub struct FunctionProto {
    pub name: String,
    pub arity: usize,
    pub upvalue_count: usize,
    pub chunk: Chunk,
    pub param_names: Vec<String>,
    pub defaults: Vec<Option<Value>>,
    pub source_line: u32,
    pub params: Vec<ParamInfo>,
    pub local_count: usize,
    pub local_names: Vec<String>,
    pub cell_slots: Vec<bool>,
    pub is_method: bool,
    pub is_async: bool,
}

/// Compiled class field metadata.
#[derive(Debug, Clone)]
pub struct FieldProto {
    pub name: String,
    pub is_static: bool,
    pub is_final: bool,
    pub init_fn: Option<usize>,
}

/// Compiled Dart class prototype.
#[derive(Debug, Clone)]
pub struct ClassProto {
    pub name: String,
    pub super_class: Option<String>,
    pub mixins: Vec<String>,
    pub fields: Vec<FieldProto>,
    pub constructors: HashMap<String, usize>,
    pub factory_constructors: HashMap<String, usize>,
    pub methods: HashMap<String, usize>,
    pub getters: HashMap<String, usize>,
    pub setters: HashMap<String, usize>,
    pub static_methods: HashMap<String, usize>,
    pub static_fields: HashMap<String, Value>,
}

/// Compiled Dart extension declaration prototype.
#[derive(Debug, Clone)]
pub struct ExtensionProto {
    pub name: String,
    pub on_type: String,
    pub methods: HashMap<String, usize>,
    pub getters: HashMap<String, usize>,
    pub setters: HashMap<String, usize>,
    pub static_methods: HashMap<String, usize>,
}

/// Complete output of compiling a Dart source file.
#[derive(Debug, Clone)]
pub struct CompiledProgram {
    pub functions: Vec<FunctionProto>,
    pub classes: HashMap<String, ClassProto>,
    pub extensions: Vec<ExtensionProto>,
    pub globals: Vec<String>,
    pub entry: Option<usize>,
    pub top_level_init: Option<usize>,
}

/// Produce a readable disassembly of a compiled Dart program.
pub fn disassemble(program: &CompiledProgram) -> String {
    let mut out = String::new();

    if !program.globals.is_empty() {
        let _ = writeln!(out, "== globals ({}) ==", program.globals.len());
        for g in &program.globals {
            let _ = writeln!(out, "  {g}");
        }
        let _ = writeln!(out);
    }

    if !program.classes.is_empty() {
        let mut class_names: Vec<_> = program.classes.keys().collect();
        class_names.sort();
        let _ = writeln!(out, "== classes ({}) ==", class_names.len());
        for name in class_names {
            let cls = &program.classes[name];
            match &cls.super_class {
                Some(sup) => {
                    let _ = write!(out, "  class {name} extends {sup}");
                }
                None => {
                    let _ = write!(out, "  class {name}");
                }
            }
            if !cls.mixins.is_empty() {
                let _ = write!(out, " with {}", cls.mixins.join(", "));
            }
            let _ = writeln!(out);
            for f in &cls.fields {
                let kind = if f.is_static { "static field" } else { "field" };
                let fin = if f.is_final { "final " } else { "" };
                let _ = writeln!(out, "    {fin}{kind} {}", f.name);
            }
            let mut ctors: Vec<_> = cls.constructors.iter().collect();
            ctors.sort_by_key(|(k, _)| k.as_str());
            for (cname, idx) in ctors {
                let label = if cname.is_empty() {
                    name.as_str()
                } else {
                    cname.as_str()
                };
                let _ = writeln!(out, "    ctor {label} -> fn#{idx}");
            }
            let mut factories: Vec<_> = cls.factory_constructors.iter().collect();
            factories.sort_by_key(|(k, _)| k.as_str());
            for (fname, idx) in factories {
                let label = if fname.is_empty() {
                    name.as_str()
                } else {
                    fname.as_str()
                };
                let _ = writeln!(out, "    factory {label} -> fn#{idx}");
            }
            let mut methods: Vec<_> = cls.methods.iter().collect();
            methods.sort_by_key(|(k, _)| k.as_str());
            for (mname, idx) in methods {
                let _ = writeln!(out, "    method {mname} -> fn#{idx}");
            }
        }
        let _ = writeln!(out);
    }

    if !program.extensions.is_empty() {
        let _ = writeln!(out, "== extensions ({}) ==", program.extensions.len());
        for ext in &program.extensions {
            let _ = writeln!(out, "  extension {} on {}", ext.name, ext.on_type);
            let mut methods: Vec<_> = ext.methods.iter().collect();
            methods.sort_by_key(|(k, _)| k.as_str());
            for (mname, idx) in methods {
                let _ = writeln!(out, "    method {mname} -> fn#{idx}");
            }
        }
        let _ = writeln!(out);
    }

    for (idx, func) in program.functions.iter().enumerate() {
        let mut tag = if program.entry == Some(idx) {
            " [entry]".to_string()
        } else if program.top_level_init == Some(idx) {
            " [init]".to_string()
        } else {
            String::new()
        };
        if func.is_async {
            tag.push_str(" [async]");
        }
        let _ = writeln!(
            out,
            "== fn#{idx} {} (arity={}, upvalues={}, locals={}, line={}){} ==",
            func.name, func.arity, func.upvalue_count, func.local_count, func.source_line, tag
        );
        for (ip, op) in func.chunk.code.iter().enumerate() {
            let line = func.chunk.lines.get(ip).copied().unwrap_or(0);
            let _ = write!(out, "  {ip:04}  line {line:4}  ");
            match op {
                OpCode::Constant(ci) => {
                    let val = func
                        .chunk
                        .constants
                        .get(*ci)
                        .map(|v| format!("{v:?}"))
                        .unwrap_or_else(|| "<oob>".to_string());
                    let _ = writeln!(out, "Constant({ci}) ; {val}");
                }
                OpCode::MakeClosure(fi, caps) => {
                    let _ = writeln!(out, "MakeClosure(fn#{fi}, caps={caps:?})");
                }
                other => {
                    let _ = writeln!(out, "{other:?}");
                }
            }
        }
        let _ = writeln!(out);
    }

    out
}
