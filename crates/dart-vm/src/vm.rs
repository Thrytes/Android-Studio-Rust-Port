//! Stack-based bytecode VM for the Rust-native Dart subset with DAP-ready DebugHook.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::fmt;
use std::rc::{Rc, Weak};

use crate::compiler::{compile_source, CompileError};
use crate::ir::{ClassProto, CompiledProgram, FunctionProto, OpCode, ParamInfo};
use crate::stdlib;
use crate::value::{ClosureValue, FutureState, Instance, Value};

/// Maximum call stack depth before raising a stack overflow error.
pub const DEFAULT_MAX_CALL_DEPTH: usize = 256;

/// Maximum bytecode instructions executed before aborting (loop guard).
pub const DEFAULT_MAX_STEPS: u64 = 10_000_000;

/// Single frame entry in a runtime stack trace.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StackFrameInfo {
    pub function: String,
    pub line: u32,
}

/// Runtime error with a captured Dart-style call stack trace.
#[derive(Debug, Clone)]
pub struct RuntimeError {
    pub message: String,
    pub stack_trace: Vec<StackFrameInfo>,
}

impl RuntimeError {
    pub fn new(message: impl Into<String>, stack_trace: Vec<StackFrameInfo>) -> Self {
        Self {
            message: message.into(),
            stack_trace,
        }
    }

    pub fn format_trace(&self) -> String {
        let mut s = format!("Unhandled exception: {}\n", self.message);
        for frame in &self.stack_trace {
            s.push_str(&format!("  at {} (line {})\n", frame.function, frame.line));
        }
        s
    }
}

impl fmt::Display for RuntimeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.format_trace())
    }
}

impl std::error::Error for RuntimeError {}

/// Debugger inspection snapshot of a single active call frame.
#[derive(Debug, Clone)]
pub struct DebugFrame {
    pub function: String,
    pub line: u32,
    pub locals: Vec<(String, Value)>,
}

/// Control decision returned by [`DebugHook::on_instruction`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DebugAction {
    Continue,
    Pause,
    StepOver,
    StepInto,
    StepOut,
    Stop,
}

/// Pluggable debugger hook for breakpoints, stepping, and frame/local inspection.
pub trait DebugHook {
    fn on_instruction(&mut self, line: u32, func: &str, frames: &[DebugFrame]) -> DebugAction;
}

/// Output returned by [`run_source`].
#[derive(Debug, Clone)]
pub struct RunOutput {
    pub stdout: Vec<String>,
    pub result: Value,
}

/// Convenience helper: compile and execute Dart source code, capturing stdout.
pub fn run_source(src: &str) -> Result<RunOutput, String> {
    let program = compile_source(src).map_err(|e| format!("Compile error: {e}"))?;
    let mut vm = Vm::new(program);
    let result = vm.run().map_err(|e| e.to_string())?;
    Ok(RunOutput {
        stdout: vm.take_stdout(),
        result,
    })
}

/// Compile and execute Dart source code returning typed `CompileError` / `RuntimeError`.
pub fn run_source_with_program(src: &str) -> Result<(RunOutput, CompiledProgram), String> {
    let program = compile_source(src).map_err(|e: CompileError| format!("Compile error: {e}"))?;
    let mut vm = Vm::new(program.clone());
    let result = vm.run().map_err(|e| e.to_string())?;
    Ok((
        RunOutput {
            stdout: vm.take_stdout(),
            result,
        },
        program,
    ))
}

#[derive(Clone)]
enum LocalSlot {
    Plain(Value),
    Cell(Rc<RefCell<Value>>),
}

impl LocalSlot {
    fn get(&self) -> Value {
        match self {
            LocalSlot::Plain(v) => v.clone(),
            LocalSlot::Cell(c) => c.borrow().clone(),
        }
    }

    fn set(&mut self, val: Value) {
        match self {
            LocalSlot::Plain(v) => *v = val,
            LocalSlot::Cell(c) => *c.borrow_mut() = val,
        }
    }

    fn as_cell(&mut self) -> Rc<RefCell<Value>> {
        match self {
            LocalSlot::Cell(c) => Rc::clone(c),
            LocalSlot::Plain(v) => {
                let c = Rc::new(RefCell::new(v.clone()));
                *self = LocalSlot::Cell(Rc::clone(&c));
                c
            }
        }
    }
}

struct CallFrame {
    func_idx: usize,
    ip: usize,
    locals: Vec<LocalSlot>,
    upvalues: Vec<Rc<RefCell<Value>>>,
    /// Defining class of the currently executing method/constructor (for `super` dispatch).
    defining_class: Option<String>,
}

#[derive(Clone)]
enum PendingFinally {
    None,
    Return(Value),
    Throw(Value, Vec<StackFrameInfo>),
}

struct TryHandler {
    frame_depth: usize,
    stack_len: usize,
    catch_ip: Option<usize>,
    finally_ip: Option<usize>,
    in_catch_or_finally: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum StepState {
    Running,
    StepInto,
    StepOver { target_depth: usize, start_line: u32 },
    StepOut { target_depth: usize },
}

enum HeapEntry {
    List(Weak<RefCell<Vec<Value>>>),
    Map(Weak<RefCell<Vec<(Value, Value)>>>),
    Object(Weak<RefCell<Instance>>),
    Closure(Weak<ClosureValue>),
    Future(Weak<RefCell<FutureState>>),
    Cell(Weak<RefCell<Value>>),
}

struct ScheduledTask {
    delay_ms: i64,
    seq: u64,
    source_future: Option<Rc<RefCell<FutureState>>>,
    callback: Option<Value>,
    target: Rc<RefCell<FutureState>>,
    is_error_handler: bool,
}

/// Stack-based Dart bytecode virtual machine.
pub struct Vm {
    program: CompiledProgram,
    globals: HashMap<String, Value>,
    stack: Vec<Value>,
    frames: Vec<CallFrame>,
    try_handlers: Vec<TryHandler>,
    finally_pending: Vec<PendingFinally>,
    last_stack_trace: String,
    pub stdout: Vec<String>,
    max_steps: u64,
    max_call_depth: usize,
    steps: u64,
    debug_hook: Option<Box<dyn DebugHook>>,
    step_state: StepState,
    last_debug_line: u32,
    microtasks: Vec<ScheduledTask>,
    next_task_seq: u64,
    heap: Vec<HeapEntry>,
}

impl Vm {
    /// Create a new VM instance loaded with `program`.
    pub fn new(program: CompiledProgram) -> Self {
        let mut globals = HashMap::new();
        stdlib::register_globals(&mut globals);
        // Pre-bind top-level functions as closures in globals.
        for (idx, func) in program.functions.iter().enumerate() {
            if !func.name.contains('.') && func.name != "<closure>" && func.name != "<init>" {
                globals.insert(
                    func.name.clone(),
                    Value::Closure(Rc::new(ClosureValue {
                        func_idx: idx,
                        upvalues: Vec::new(),
                    })),
                );
            }
        }
        Self {
            program,
            globals,
            stack: Vec::with_capacity(256),
            frames: Vec::with_capacity(64),
            try_handlers: Vec::new(),
            finally_pending: Vec::new(),
            last_stack_trace: String::new(),
            stdout: Vec::new(),
            max_steps: DEFAULT_MAX_STEPS,
            max_call_depth: DEFAULT_MAX_CALL_DEPTH,
            steps: 0,
            debug_hook: None,
            step_state: StepState::Running,
            last_debug_line: 0,
            microtasks: Vec::new(),
            next_task_seq: 0,
            heap: Vec::new(),
        }
    }

    /// Configure the instruction execution limit (prevents infinite loops).
    pub fn set_max_steps(&mut self, max_steps: u64) {
        self.max_steps = max_steps;
    }

    /// Configure the maximum call stack depth.
    pub fn set_max_call_depth(&mut self, max_depth: usize) {
        self.max_call_depth = max_depth;
    }

    /// Attach a [`DebugHook`] for breakpoints, stepping, and frame inspection.
    pub fn set_debug_hook(&mut self, hook: Box<dyn DebugHook>) {
        self.debug_hook = Some(hook);
    }

    /// Remove any attached [`DebugHook`].
    pub fn clear_debug_hook(&mut self) {
        self.debug_hook = None;
    }

    /// Consume and return all lines written to `print()`.
    pub fn take_stdout(&mut self) -> Vec<String> {
        std::mem::take(&mut self.stdout)
    }

    /// Execute the program's top-level initializers and `main()` entry point,
    /// then drain any queued cooperative microtasks / `Future.delayed` callbacks.
    pub fn run(&mut self) -> Result<Value, RuntimeError> {
        if let Some(init_idx) = self.program.top_level_init {
            self.push_frame(init_idx, Vec::new(), Vec::new(), None, None, &[])?;
            self.execute_until_depth(0)?;
            // Discard init return value.
            self.stack.pop();
        }
        let result = if let Some(entry_idx) = self.program.entry {
            self.push_frame(entry_idx, Vec::new(), Vec::new(), None, None, &[])?;
            self.execute_until_depth(0)?;
            self.stack.pop().unwrap_or(Value::Null)
        } else {
            Value::Null
        };
        self.drain_microtasks()?;
        Ok(result)
    }

    fn track_value(&mut self, val: &Value) {
        match val {
            Value::List(rc) => self.heap.push(HeapEntry::List(Rc::downgrade(rc))),
            Value::Map(rc) => self.heap.push(HeapEntry::Map(Rc::downgrade(rc))),
            Value::Object(rc) => self.heap.push(HeapEntry::Object(Rc::downgrade(rc))),
            Value::Closure(rc) => self.heap.push(HeapEntry::Closure(Rc::downgrade(rc))),
            Value::Future(rc) => self.heap.push(HeapEntry::Future(Rc::downgrade(rc))),
            _ => {}
        }
    }

    fn track_cell(&mut self, cell: &Rc<RefCell<Value>>) {
        self.heap.push(HeapEntry::Cell(Rc::downgrade(cell)));
    }

    /// Run a mark-and-break-cycles pass over all VM-tracked heap objects.
    ///
    /// Returns the number of unreachable objects whose references were cleared/reclaimed.
    pub fn collect_garbage(&mut self) -> usize {
        let mut reachable_lists: HashSet<usize> = HashSet::new();
        let mut reachable_maps: HashSet<usize> = HashSet::new();
        let mut reachable_objs: HashSet<usize> = HashSet::new();
        let mut reachable_closures: HashSet<usize> = HashSet::new();
        let mut reachable_futures: HashSet<usize> = HashSet::new();
        let mut reachable_cells: HashSet<usize> = HashSet::new();

        let mut work_vals: Vec<Value> = Vec::new();
        for v in self.globals.values() {
            work_vals.push(v.clone());
        }
        for v in &self.stack {
            work_vals.push(v.clone());
        }
        for frame in &self.frames {
            for ls in &frame.locals {
                match ls {
                    LocalSlot::Plain(v) => work_vals.push(v.clone()),
                    LocalSlot::Cell(c) => {
                        let ptr = Rc::as_ptr(c) as usize;
                        if reachable_cells.insert(ptr) {
                            work_vals.push(c.borrow().clone());
                        }
                    }
                }
            }
            for uv in &frame.upvalues {
                let ptr = Rc::as_ptr(uv) as usize;
                if reachable_cells.insert(ptr) {
                    work_vals.push(uv.borrow().clone());
                }
            }
        }
        for pf in &self.finally_pending {
            match pf {
                PendingFinally::None => {}
                PendingFinally::Return(v) | PendingFinally::Throw(v, _) => {
                    work_vals.push(v.clone());
                }
            }
        }
        for cls in self.program.classes.values() {
            for v in cls.static_fields.values() {
                work_vals.push(v.clone());
            }
        }
        for task in &self.microtasks {
            if let Some(cb) = &task.callback {
                work_vals.push(cb.clone());
            }
            if let Some(src) = &task.source_future {
                work_vals.push(Value::Future(Rc::clone(src)));
            }
            work_vals.push(Value::Future(Rc::clone(&task.target)));
        }
        for func in &self.program.functions {
            for c in &func.chunk.constants {
                work_vals.push(c.clone());
            }
            for d in func.params.iter().filter_map(|p| p.default_value.as_ref()) {
                work_vals.push(d.clone());
            }
        }

        while let Some(val) = work_vals.pop() {
            match val {
                Value::List(rc) => {
                    let ptr = Rc::as_ptr(&rc) as usize;
                    if reachable_lists.insert(ptr) {
                        for item in rc.borrow().iter() {
                            work_vals.push(item.clone());
                        }
                    }
                }
                Value::Map(rc) => {
                    let ptr = Rc::as_ptr(&rc) as usize;
                    if reachable_maps.insert(ptr) {
                        for (k, v) in rc.borrow().iter() {
                            work_vals.push(k.clone());
                            work_vals.push(v.clone());
                        }
                    }
                }
                Value::Object(rc) => {
                    let ptr = Rc::as_ptr(&rc) as usize;
                    if reachable_objs.insert(ptr) {
                        for v in rc.borrow().fields.values() {
                            work_vals.push(v.clone());
                        }
                    }
                }
                Value::Closure(rc) => {
                    let ptr = Rc::as_ptr(&rc) as usize;
                    if reachable_closures.insert(ptr) {
                        for uv in &rc.upvalues {
                            let cptr = Rc::as_ptr(uv) as usize;
                            if reachable_cells.insert(cptr) {
                                work_vals.push(uv.borrow().clone());
                            }
                        }
                    }
                }
                Value::Future(rc) => {
                    let ptr = Rc::as_ptr(&rc) as usize;
                    if reachable_futures.insert(ptr) {
                        match &*rc.borrow() {
                            FutureState::Pending => {}
                            FutureState::Completed(v) | FutureState::Failed(v) => {
                                work_vals.push(v.clone());
                            }
                        }
                    }
                }
                Value::Null
                | Value::Bool(_)
                | Value::Int(_)
                | Value::Double(_)
                | Value::String(_)
                | Value::NativeFn(_) => {}
            }
        }

        let mut reclaimed = 0usize;
        let mut surviving = Vec::with_capacity(self.heap.len());
        let old_heap = std::mem::take(&mut self.heap);

        for entry in old_heap {
            match &entry {
                HeapEntry::List(w) => {
                    if let Some(rc) = w.upgrade() {
                        let ptr = Rc::as_ptr(&rc) as usize;
                        if !reachable_lists.contains(&ptr) {
                            rc.borrow_mut().clear();
                            reclaimed += 1;
                        } else {
                            surviving.push(entry);
                        }
                    }
                }
                HeapEntry::Map(w) => {
                    if let Some(rc) = w.upgrade() {
                        let ptr = Rc::as_ptr(&rc) as usize;
                        if !reachable_maps.contains(&ptr) {
                            rc.borrow_mut().clear();
                            reclaimed += 1;
                        } else {
                            surviving.push(entry);
                        }
                    }
                }
                HeapEntry::Object(w) => {
                    if let Some(rc) = w.upgrade() {
                        let ptr = Rc::as_ptr(&rc) as usize;
                        if !reachable_objs.contains(&ptr) {
                            rc.borrow_mut().fields.clear();
                            reclaimed += 1;
                        } else {
                            surviving.push(entry);
                        }
                    }
                }
                HeapEntry::Closure(w) => {
                    if let Some(rc) = w.upgrade() {
                        let ptr = Rc::as_ptr(&rc) as usize;
                        if !reachable_closures.contains(&ptr) {
                            for uv in &rc.upvalues {
                                let cptr = Rc::as_ptr(uv) as usize;
                                if !reachable_cells.contains(&cptr) {
                                    *uv.borrow_mut() = Value::Null;
                                }
                            }
                            reclaimed += 1;
                        } else {
                            surviving.push(entry);
                        }
                    }
                }
                HeapEntry::Future(w) => {
                    if let Some(rc) = w.upgrade() {
                        let ptr = Rc::as_ptr(&rc) as usize;
                        if !reachable_futures.contains(&ptr) {
                            *rc.borrow_mut() = FutureState::Pending;
                            reclaimed += 1;
                        } else {
                            surviving.push(entry);
                        }
                    }
                }
                HeapEntry::Cell(w) => {
                    if let Some(rc) = w.upgrade() {
                        let ptr = Rc::as_ptr(&rc) as usize;
                        if !reachable_cells.contains(&ptr) {
                            *rc.borrow_mut() = Value::Null;
                            reclaimed += 1;
                        } else {
                            surviving.push(entry);
                        }
                    }
                }
            }
        }
        self.heap = surviving;
        reclaimed
    }

    fn schedule_task(
        &mut self,
        delay_ms: i64,
        source_future: Option<Rc<RefCell<FutureState>>>,
        callback: Option<Value>,
        target: Rc<RefCell<FutureState>>,
        is_error_handler: bool,
    ) {
        let seq = self.next_task_seq;
        self.next_task_seq += 1;
        self.microtasks.push(ScheduledTask {
            delay_ms,
            seq,
            source_future,
            callback,
            target,
            is_error_handler,
        });
    }

    fn drain_microtasks(&mut self) -> Result<(), RuntimeError> {
        while !self.microtasks.is_empty() {
            self.step_next_microtask()?;
        }
        Ok(())
    }

    fn step_next_microtask(&mut self) -> Result<(), RuntimeError> {
        if self.microtasks.is_empty() {
            return Ok(());
        }
        // Pick the ready task with smallest (delay_ms, seq).
        // Prefer tasks whose source_future (if any) is no longer Pending.
        let mut best_idx: Option<usize> = None;
        for (i, t) in self.microtasks.iter().enumerate() {
            let ready = t
                .source_future
                .as_ref()
                .is_none_or(|sf| !matches!(*sf.borrow(), FutureState::Pending));
            if !ready {
                continue;
            }
            match best_idx {
                None => best_idx = Some(i),
                Some(bi) => {
                    let b = &self.microtasks[bi];
                    if (t.delay_ms, t.seq) < (b.delay_ms, b.seq) {
                        best_idx = Some(i);
                    }
                }
            }
        }
        let Some(idx) = best_idx else {
            // No ready task (deadlocked pending futures).
            self.microtasks.clear();
            return Ok(());
        };
        let task = self.microtasks.remove(idx);

        // If chained onto a source future, inspect its resolution.
        if let Some(sf) = task.source_future {
            let state = sf.borrow().clone();
            match (state, task.is_error_handler) {
                (FutureState::Completed(val), false) => {
                    if let Some(cb) = task.callback {
                        match self.invoke_value(&cb, vec![val], &[None]) {
                            Ok(res) => self.resolve_future(&task.target, res),
                            Err(rt) => {
                                *task.target.borrow_mut() =
                                    FutureState::Failed(Value::String(rt.message));
                            }
                        }
                    } else {
                        *task.target.borrow_mut() = FutureState::Completed(val);
                    }
                }
                (FutureState::Failed(err), false) => {
                    *task.target.borrow_mut() = FutureState::Failed(err);
                }
                (FutureState::Completed(val), true) => {
                    *task.target.borrow_mut() = FutureState::Completed(val);
                }
                (FutureState::Failed(err), true) => {
                    if let Some(cb) = task.callback {
                        match self.invoke_value(&cb, vec![err], &[None]) {
                            Ok(res) => self.resolve_future(&task.target, res),
                            Err(rt) => {
                                *task.target.borrow_mut() =
                                    FutureState::Failed(Value::String(rt.message));
                            }
                        }
                    } else {
                        *task.target.borrow_mut() = FutureState::Failed(err);
                    }
                }
                (FutureState::Pending, _) => {}
            }
        } else if let Some(cb) = task.callback {
            match self.invoke_value(&cb, Vec::new(), &[]) {
                Ok(res) => self.resolve_future(&task.target, res),
                Err(rt) => {
                    *task.target.borrow_mut() = FutureState::Failed(Value::String(rt.message));
                }
            }
        } else {
            *task.target.borrow_mut() = FutureState::Completed(Value::Null);
        }
        Ok(())
    }

    fn resolve_future(&mut self, target: &Rc<RefCell<FutureState>>, val: Value) {
        if let Value::Future(inner) = val {
            if Rc::ptr_eq(target, &inner) {
                *target.borrow_mut() = FutureState::Completed(Value::Null);
                return;
            }
            let st = inner.borrow().clone();
            match st {
                FutureState::Pending => {
                    self.schedule_task(0, Some(inner), None, Rc::clone(target), false);
                }
                other => {
                    *target.borrow_mut() = other;
                }
            }
        } else {
            *target.borrow_mut() = FutureState::Completed(val);
        }
    }

    /// Invoke a compiled function by index with positional arguments (utility for tests/DAP).
    pub fn call_function_by_index(
        &mut self,
        func_idx: usize,
        args: Vec<Value>,
    ) -> Result<Value, RuntimeError> {
        let base_depth = self.frames.len();
        let arg_names = vec![None; args.len()];
        self.push_frame(func_idx, Vec::new(), args, None, None, &arg_names)?;
        self.execute_until_depth(base_depth)?;
        Ok(self.stack.pop().unwrap_or(Value::Null))
    }

    fn current_trace(&self) -> Vec<StackFrameInfo> {
        self.frames
            .iter()
            .rev()
            .map(|f| {
                let proto = &self.program.functions[f.func_idx];
                let ip = f.ip.saturating_sub(1);
                let line = proto
                    .chunk
                    .lines
                    .get(ip)
                    .copied()
                    .unwrap_or(proto.source_line);
                StackFrameInfo {
                    function: proto.name.clone(),
                    line,
                }
            })
            .collect()
    }

    fn debug_frames(&self) -> Vec<DebugFrame> {
        self.frames
            .iter()
            .rev()
            .map(|f| {
                let proto = &self.program.functions[f.func_idx];
                let ip = f.ip.saturating_sub(1);
                let line = proto
                    .chunk
                    .lines
                    .get(ip)
                    .copied()
                    .unwrap_or(proto.source_line);
                let mut locals = Vec::new();
                for (slot, name) in proto.local_names.iter().enumerate() {
                    if name.starts_with("$tmp") {
                        continue;
                    }
                    if let Some(ls) = f.locals.get(slot) {
                        locals.push((name.clone(), ls.get()));
                    }
                }
                DebugFrame {
                    function: proto.name.clone(),
                    line,
                    locals,
                }
            })
            .collect()
    }

    fn err(&self, message: impl Into<String>) -> RuntimeError {
        RuntimeError::new(message, self.current_trace())
    }

    fn pop(&mut self) -> Result<Value, RuntimeError> {
        self.stack
            .pop()
            .ok_or_else(|| self.err("VM internal error: stack underflow"))
    }

    fn push_frame(
        &mut self,
        func_idx: usize,
        upvalues: Vec<Rc<RefCell<Value>>>,
        args: Vec<Value>,
        this_val: Option<Value>,
        defining_class: Option<String>,
        arg_names: &[Option<String>],
    ) -> Result<(), RuntimeError> {
        if self.frames.len() >= self.max_call_depth {
            return Err(self.err("StackOverflowError: maximum call depth exceeded"));
        }
        let proto = self
            .program
            .functions
            .get(func_idx)
            .ok_or_else(|| self.err(format!("Invalid function index {func_idx}")))?
            .clone();

        let local_count = proto.local_count.max(proto.params.len() + usize::from(proto.is_method));
        let mut locals = Vec::with_capacity(local_count);
        for i in 0..local_count {
            let is_cell = proto.cell_slots.get(i).copied().unwrap_or(false);
            if is_cell {
                let c = Rc::new(RefCell::new(Value::Null));
                self.track_cell(&c);
                locals.push(LocalSlot::Cell(c));
            } else {
                locals.push(LocalSlot::Plain(Value::Null));
            }
        }

        if let Some(tv) = this_val {
            if !locals.is_empty() {
                locals[0].set(tv);
            }
        }

        bind_parameters(&proto.params, &args, arg_names, &mut locals)
            .map_err(|m| self.err(m))?;

        self.frames.push(CallFrame {
            func_idx,
            ip: 0,
            locals,
            upvalues,
            defining_class,
        });
        Ok(())
    }

    fn value_to_string(&mut self, val: &Value) -> Result<String, RuntimeError> {
        if let Value::Object(rc) = val {
            let class_name = rc.borrow().class_name.clone();
            if let Some((method_idx, def_cls)) = self.find_method(&class_name, "toString") {
                let base = self.frames.len();
                self.push_frame(
                    method_idx,
                    Vec::new(),
                    Vec::new(),
                    Some(val.clone()),
                    Some(def_cls),
                    &[],
                )?;
                self.execute_until_depth(base)?;
                let res = self.pop()?;
                return Ok(res.to_dart_string());
            }
        }
        Ok(val.to_dart_string())
    }

    fn call_native_fn(
        &mut self,
        name: &str,
        args: &[Value],
        arg_names: &[Option<String>],
    ) -> Result<Value, RuntimeError> {
        match name {
            "print" => {
                let line = if let Some(arg) = args.first() {
                    self.value_to_string(arg)?
                } else {
                    String::new()
                };
                self.stdout.push(line);
                Ok(Value::Null)
            }
            "Future.value" => {
                let v = args.first().cloned().unwrap_or(Value::Null);
                let f = if matches!(v, Value::Future(_)) {
                    v
                } else {
                    let f = Value::completed_future(v);
                    self.track_value(&f);
                    f
                };
                Ok(f)
            }
            "Future.error" => {
                let e = args.first().cloned().unwrap_or(Value::Null);
                let f = Value::failed_future(e);
                self.track_value(&f);
                Ok(f)
            }
            "Future.wait" => {
                let items = match args.first() {
                    Some(Value::List(rc)) => rc.borrow().clone(),
                    Some(other) => {
                        return Err(self.err(format!(
                            "Future.wait() expects List<Future>, got {}",
                            other.type_name()
                        )))
                    }
                    None => Vec::new(),
                };
                let mut results = Vec::with_capacity(items.len());
                for item in items {
                    let resolved = match item {
                        Value::Future(rc) => {
                            let state = rc.borrow().clone();
                            match state {
                                FutureState::Completed(v) => v,
                                FutureState::Failed(err) => {
                                    let f = Value::failed_future(err);
                                    self.track_value(&f);
                                    return Ok(f);
                                }
                                FutureState::Pending => Value::Null,
                            }
                        }
                        other => other,
                    };
                    results.push(resolved);
                }
                let list = Value::new_list(results);
                let f = Value::completed_future(list);
                self.track_value(&f);
                Ok(f)
            }
            "Future.microtask" => {
                let cb = args.first().cloned();
                let target = Rc::new(RefCell::new(FutureState::Pending));
                let fv = Value::Future(Rc::clone(&target));
                self.track_value(&fv);
                self.schedule_task(0, None, cb, target, false);
                Ok(fv)
            }
            "Future.delayed" => {
                let delay_ms = match args.first() {
                    Some(Value::Int(ms)) => *ms,
                    Some(Value::Object(rc)) => {
                        let f = &rc.borrow().fields;
                        f.get("inMilliseconds")
                            .and_then(|v| match v {
                                Value::Int(n) => Some(*n),
                                _ => None,
                            })
                            .unwrap_or(0)
                    }
                    _ => 0,
                };
                let cb = args.get(1).cloned();
                let target = Rc::new(RefCell::new(FutureState::Pending));
                let fv = Value::Future(Rc::clone(&target));
                self.track_value(&fv);
                self.schedule_task(delay_ms, None, cb, target, false);
                Ok(fv)
            }
            "Duration" => {
                let mut total_ms: i64 = 0;
                for (i, arg) in args.iter().enumerate() {
                    let label = arg_names.get(i).and_then(|o| o.as_deref()).unwrap_or("");
                    if let Value::Int(n) = arg {
                        match label {
                            "days" => total_ms = total_ms.wrapping_add(n.wrapping_mul(86_400_000)),
                            "hours" => total_ms = total_ms.wrapping_add(n.wrapping_mul(3_600_000)),
                            "minutes" => total_ms = total_ms.wrapping_add(n.wrapping_mul(60_000)),
                            "seconds" => total_ms = total_ms.wrapping_add(n.wrapping_mul(1_000)),
                            "milliseconds" => total_ms = total_ms.wrapping_add(*n),
                            "microseconds" => total_ms = total_ms.wrapping_add(n / 1_000),
                            _ => total_ms = total_ms.wrapping_add(*n),
                        }
                    }
                }
                let mut fields = HashMap::new();
                fields.insert("inMilliseconds".to_string(), Value::Int(total_ms));
                fields.insert("inSeconds".to_string(), Value::Int(total_ms / 1_000));
                let obj = Value::new_object("Duration", fields);
                self.track_value(&obj);
                Ok(obj)
            }
            _ => stdlib::call_native(name, args, &mut self.stdout).map_err(|m| self.err(m)),
        }
    }

    fn invoke_value(
        &mut self,
        callee: &Value,
        args: Vec<Value>,
        arg_names: &[Option<String>],
    ) -> Result<Value, RuntimeError> {
        match callee {
            Value::NativeFn(name) => self.call_native_fn(name, &args, arg_names),
            Value::Closure(cl) => {
                let base = self.frames.len();
                self.push_frame(
                    cl.func_idx,
                    cl.upvalues.clone(),
                    args,
                    None,
                    None,
                    arg_names,
                )?;
                self.execute_until_depth(base)?;
                self.pop()
            }
            other => Err(self.err(format!(
                "TypeError: {} is not callable",
                other.type_name()
            ))),
        }
    }

    fn execute_until_depth(&mut self, target_depth: usize) -> Result<(), RuntimeError> {
        while self.frames.len() > target_depth {
            self.steps += 1;
            if self.steps > self.max_steps {
                return Err(self.err("Execution limit exceeded (possible infinite loop)"));
            }

            let (op, line, func_name, cur_depth) = {
                let frame = self.frames.last_mut().unwrap();
                let proto = &self.program.functions[frame.func_idx];
                if frame.ip >= proto.chunk.code.len() {
                    // Implicit return null if execution falls off the end.
                    (OpCode::Null, proto.source_line, proto.name.clone(), self.frames.len())
                } else {
                    let ip = frame.ip;
                    frame.ip += 1;
                    let op = proto.chunk.code[ip].clone();
                    let line = proto.chunk.lines.get(ip).copied().unwrap_or(proto.source_line);
                    (op, line, proto.name.clone(), self.frames.len())
                }
            };

            // DebugHook notification (per source-line transition or while stepping).
            if self.debug_hook.is_some() && line > 0 && line != self.last_debug_line {
                let should_notify = match self.step_state {
                    StepState::Running | StepState::StepInto => true,
                    StepState::StepOver {
                        target_depth: td,
                        start_line,
                    } => cur_depth < td || (cur_depth == td && line != start_line),
                    StepState::StepOut { target_depth: td } => cur_depth < td,
                };
                if should_notify {
                    self.last_debug_line = line;
                    let snapshot = self.debug_frames();
                    let action = self
                        .debug_hook
                        .as_mut()
                        .unwrap()
                        .on_instruction(line, &func_name, &snapshot);
                    match action {
                        DebugAction::Continue => self.step_state = StepState::Running,
                        DebugAction::Pause => self.step_state = StepState::StepInto,
                        DebugAction::StepInto => self.step_state = StepState::StepInto,
                        DebugAction::StepOver => {
                            self.step_state = StepState::StepOver {
                                target_depth: cur_depth,
                                start_line: line,
                            };
                        }
                        DebugAction::StepOut => {
                            self.step_state = StepState::StepOut {
                                target_depth: cur_depth,
                            };
                        }
                        DebugAction::Stop => {
                            return Err(self.err("Execution stopped by debugger"));
                        }
                    }
                }
            }

            if let Err(err_val_or_rt) = self.exec_op(op) {
                match err_val_or_rt {
                    ExecError::Thrown(val) => {
                        let trace = self.current_trace();
                        self.last_stack_trace = trace
                            .iter()
                            .map(|f| format!("  at {} (line {})", f.function, f.line))
                            .collect::<Vec<_>>()
                            .join("\n");
                        if !self.unwind_exception(val.clone(), trace.clone(), target_depth) {
                            return Err(RuntimeError::new(val.to_dart_string(), trace));
                        }
                    }
                    ExecError::Runtime(rt) => {
                        let val = Value::String(rt.message.clone());
                        self.last_stack_trace = rt
                            .stack_trace
                            .iter()
                            .map(|f| format!("  at {} (line {})", f.function, f.line))
                            .collect::<Vec<_>>()
                            .join("\n");
                        if !self.unwind_exception(val, rt.stack_trace.clone(), target_depth) {
                            return Err(rt);
                        }
                    }
                }
            }
        }
        Ok(())
    }

    fn unwind_exception(
        &mut self,
        err_val: Value,
        trace: Vec<StackFrameInfo>,
        min_depth: usize,
    ) -> bool {
        // Check whether an async frame catches this exception before leaving the frame.
        let async_boundary_depth = self
            .frames
            .iter()
            .enumerate()
            .skip(min_depth)
            .rev()
            .find(|(_, f)| self.program.functions[f.func_idx].is_async)
            .map(|(idx, _)| idx + 1);

        while let Some(handler) = self.try_handlers.pop() {
            if handler.frame_depth <= min_depth {
                // Don't unwind past host call boundary!
                self.try_handlers.push(handler);
                break;
            }
            if let Some(ad) = async_boundary_depth {
                if handler.frame_depth < ad {
                    // Leave handler intact; the async frame turns this throw into a failed Future.
                    self.try_handlers.push(handler);
                    break;
                }
            }
            if handler.in_catch_or_finally {
                // Already inside catch; if finally exists, run finally then rethrow.
                if let Some(fip) = handler.finally_ip {
                    self.frames.truncate(handler.frame_depth);
                    self.stack.truncate(handler.stack_len);
                    self.finally_pending.push(PendingFinally::Throw(err_val, trace));
                    if let Some(frame) = self.frames.last_mut() {
                        frame.ip = fip;
                    }
                    return true;
                }
                continue;
            }
            self.frames.truncate(handler.frame_depth);
            self.stack.truncate(handler.stack_len);
            if let Some(cip) = handler.catch_ip {
                if handler.finally_ip.is_some() {
                    // Keep finally active during catch block.
                    self.try_handlers.push(TryHandler {
                        frame_depth: handler.frame_depth,
                        stack_len: handler.stack_len,
                        catch_ip: None,
                        finally_ip: handler.finally_ip,
                        in_catch_or_finally: true,
                    });
                }
                self.stack.push(err_val);
                if let Some(frame) = self.frames.last_mut() {
                    frame.ip = cip;
                }
                return true;
            }
            if let Some(fip) = handler.finally_ip {
                self.finally_pending.push(PendingFinally::Throw(err_val, trace));
                if let Some(frame) = self.frames.last_mut() {
                    frame.ip = fip;
                }
                return true;
            }
        }
        if let Some(ad) = async_boundary_depth {
            self.try_handlers.retain(|h| h.frame_depth < ad);
            self.frames.truncate(ad - 1);
            let failed = Value::failed_future(err_val);
            self.track_value(&failed);
            self.stack.push(failed);
            return true;
        }
        false
    }

    fn exec_op(&mut self, op: OpCode) -> Result<(), ExecError> {
        match op {
            OpCode::Constant(idx) => {
                let val = {
                    let frame = self.frames.last().unwrap();
                    self.program.functions[frame.func_idx].chunk.constants[idx].clone()
                };
                self.stack.push(val);
            }
            OpCode::Null => self.stack.push(Value::Null),
            OpCode::True => self.stack.push(Value::Bool(true)),
            OpCode::False => self.stack.push(Value::Bool(false)),
            OpCode::Pop => {
                self.pop().map_err(ExecError::Runtime)?;
            }
            OpCode::Dup => {
                let top = self
                    .stack
                    .last()
                    .cloned()
                    .ok_or_else(|| ExecError::Runtime(self.err("Stack underflow on Dup")))?;
                self.stack.push(top);
            }
            OpCode::LoadLocal(slot) => {
                let val = self
                    .frames
                    .last()
                    .and_then(|f| f.locals.get(slot))
                    .map(LocalSlot::get)
                    .ok_or_else(|| ExecError::Runtime(self.err(format!("Invalid local slot {slot}"))))?;
                self.stack.push(val);
            }
            OpCode::StoreLocal(slot) => {
                let val = self
                    .stack
                    .last()
                    .cloned()
                    .ok_or_else(|| ExecError::Runtime(self.err("Stack underflow on StoreLocal")))?;
                if let Some(frame) = self.frames.last_mut() {
                    if let Some(ls) = frame.locals.get_mut(slot) {
                        ls.set(val);
                    }
                }
            }
            OpCode::AllocCell(slot) => {
                let cell = Rc::new(RefCell::new(Value::Null));
                self.track_cell(&cell);
                if let Some(frame) = self.frames.last_mut() {
                    if let Some(ls) = frame.locals.get_mut(slot) {
                        *ls = LocalSlot::Cell(cell);
                    }
                }
            }
            OpCode::LoadCell(slot) => {
                let val = self
                    .frames
                    .last()
                    .and_then(|f| f.locals.get(slot))
                    .map(LocalSlot::get)
                    .ok_or_else(|| ExecError::Runtime(self.err(format!("Invalid cell slot {slot}"))))?;
                self.stack.push(val);
            }
            OpCode::StoreCell(slot) => {
                let val = self
                    .stack
                    .last()
                    .cloned()
                    .ok_or_else(|| ExecError::Runtime(self.err("Stack underflow on StoreCell")))?;
                if let Some(frame) = self.frames.last_mut() {
                    if let Some(ls) = frame.locals.get_mut(slot) {
                        ls.set(val);
                    }
                }
            }
            OpCode::LoadUpvalue(idx) => {
                let val = self
                    .frames
                    .last()
                    .and_then(|f| f.upvalues.get(idx))
                    .map(|c| c.borrow().clone())
                    .ok_or_else(|| ExecError::Runtime(self.err(format!("Invalid upvalue index {idx}"))))?;
                self.stack.push(val);
            }
            OpCode::StoreUpvalue(idx) => {
                let val = self
                    .stack
                    .last()
                    .cloned()
                    .ok_or_else(|| ExecError::Runtime(self.err("Stack underflow on StoreUpvalue")))?;
                if let Some(cell) = self.frames.last().and_then(|f| f.upvalues.get(idx)) {
                    *cell.borrow_mut() = val;
                }
            }
            OpCode::LoadGlobal(name) => {
                let val = self
                    .globals
                    .get(&name)
                    .cloned()
                    .ok_or_else(|| ExecError::Runtime(self.err(format!("Undefined identifier '{name}'"))))?;
                self.stack.push(val);
            }
            OpCode::StoreGlobal(name) => {
                let val = self
                    .stack
                    .last()
                    .cloned()
                    .ok_or_else(|| ExecError::Runtime(self.err("Stack underflow on StoreGlobal")))?;
                self.globals.insert(name, val);
            }
            OpCode::DefineGlobal(name) => {
                let val = self.pop().map_err(ExecError::Runtime)?;
                self.globals.insert(name, val);
            }
            OpCode::BuildList(count) => {
                let start = self.stack.len().saturating_sub(count);
                let items = self.stack.split_off(start);
                let list = Value::new_list(items);
                self.track_value(&list);
                self.stack.push(list);
            }
            OpCode::BuildMap(count) => {
                let start = self.stack.len().saturating_sub(count * 2);
                let flat = self.stack.split_off(start);
                let mut entries: Vec<(Value, Value)> = Vec::with_capacity(count);
                let mut it = flat.into_iter();
                while let (Some(k), Some(v)) = (it.next(), it.next()) {
                    if let Some((_, slot)) = entries.iter_mut().find(|(ek, _)| ek.dart_eq(&k)) {
                        *slot = v;
                    } else {
                        entries.push((k, v));
                    }
                }
                let map = Value::new_map(entries);
                self.track_value(&map);
                self.stack.push(map);
            }
            OpCode::GetIndex => {
                let key = self.pop().map_err(ExecError::Runtime)?;
                let target = self.pop().map_err(ExecError::Runtime)?;
                let val = match (target, key) {
                    (Value::Object(ref rc), key) => {
                        let class_name = rc.borrow().class_name.clone();
                        if let Some((method_idx, def_cls)) = self.find_method(&class_name, "[]") {
                            let base = self.frames.len();
                            self.push_frame(
                                method_idx,
                                Vec::new(),
                                vec![key],
                                Some(Value::Object(Rc::clone(rc))),
                                Some(def_cls),
                                &[None],
                            )
                            .map_err(ExecError::Runtime)?;
                            self.execute_until_depth(base).map_err(ExecError::Runtime)?;
                            self.pop().map_err(ExecError::Runtime)?
                        } else {
                            return Err(ExecError::Runtime(self.err(format!(
                                "NoSuchMethodError: class '{class_name}' has no operator '[]'"
                            ))));
                        }
                    }
                    (Value::List(rc), Value::Int(idx)) => {
                        let list = rc.borrow();
                        if idx < 0 || (idx as usize) >= list.len() {
                            return Err(ExecError::Runtime(self.err(format!(
                                "RangeError: index {idx} out of range (length {})",
                                list.len()
                            ))));
                        }
                        list[idx as usize].clone()
                    }
                    (Value::Map(rc), key) => rc
                        .borrow()
                        .iter()
                        .find(|(k, _)| k.dart_eq(&key))
                        .map(|(_, v)| v.clone())
                        .unwrap_or(Value::Null),
                    (Value::String(s), Value::Int(idx)) => {
                        if idx < 0 {
                            return Err(ExecError::Runtime(self.err(format!(
                                "RangeError: negative string index {idx}"
                            ))));
                        }
                        s.chars()
                            .nth(idx as usize)
                            .map(|c| Value::String(c.to_string()))
                            .ok_or_else(|| {
                                ExecError::Runtime(self.err(format!(
                                    "RangeError: string index {idx} out of range"
                                )))
                            })?
                    }
                    (t, k) => {
                        return Err(ExecError::Runtime(self.err(format!(
                            "TypeError: cannot index {} with {}",
                            t.type_name(),
                            k.type_name()
                        ))));
                    }
                };
                self.stack.push(val);
            }
            OpCode::SetIndex => {
                let val = self.pop().map_err(ExecError::Runtime)?;
                let key = self.pop().map_err(ExecError::Runtime)?;
                let target = self.pop().map_err(ExecError::Runtime)?;
                match (target, key) {
                    (Value::Object(ref rc), key) => {
                        let class_name = rc.borrow().class_name.clone();
                        if let Some((method_idx, def_cls)) = self.find_method(&class_name, "[]=") {
                            let base = self.frames.len();
                            self.push_frame(
                                method_idx,
                                Vec::new(),
                                vec![key, val.clone()],
                                Some(Value::Object(Rc::clone(rc))),
                                Some(def_cls),
                                &[None, None],
                            )
                            .map_err(ExecError::Runtime)?;
                            self.execute_until_depth(base).map_err(ExecError::Runtime)?;
                            let _ = self.pop();
                        } else {
                            return Err(ExecError::Runtime(self.err(format!(
                                "NoSuchMethodError: class '{class_name}' has no operator '[]='"
                            ))));
                        }
                    }
                    (Value::List(rc), Value::Int(idx)) => {
                        let mut list = rc.borrow_mut();
                        if idx < 0 || (idx as usize) >= list.len() {
                            return Err(ExecError::Runtime(self.err(format!(
                                "RangeError: index {idx} out of range (length {})",
                                list.len()
                            ))));
                        }
                        list[idx as usize] = val.clone();
                    }
                    (Value::Map(rc), key) => {
                        let mut map = rc.borrow_mut();
                        if let Some((_, vslot)) = map.iter_mut().find(|(k, _)| k.dart_eq(&key)) {
                            *vslot = val.clone();
                        } else {
                            map.push((key, val.clone()));
                        }
                    }
                    (t, k) => {
                        return Err(ExecError::Runtime(self.err(format!(
                            "TypeError: cannot assign index on {} with {}",
                            t.type_name(),
                            k.type_name()
                        ))));
                    }
                }
                self.stack.push(val);
            }
            OpCode::LoadThis => {
                let this_val = self
                    .frames
                    .last()
                    .and_then(|f| f.locals.first())
                    .map(LocalSlot::get)
                    .ok_or_else(|| ExecError::Runtime(self.err("'this' not available")))?;
                self.stack.push(this_val);
            }
            OpCode::NewInstance {
                class_name,
                ctor_name,
                arg_count,
                arg_names,
            } => {
                let start = self.stack.len().saturating_sub(arg_count as usize);
                let args = self.stack.split_off(start);
                let inst = self
                    .instantiate_class(&class_name, &ctor_name, args, &arg_names)
                    .map_err(ExecError::Runtime)?;
                self.stack.push(inst);
            }
            OpCode::GetField(name) => {
                let target = self.pop().map_err(ExecError::Runtime)?;
                let val = self.get_property(target, &name)?;
                self.stack.push(val);
            }
            OpCode::InitField(name) => {
                let val = self.pop().map_err(ExecError::Runtime)?;
                let target = self.pop().map_err(ExecError::Runtime)?;
                match target {
                    Value::Object(ref rc) => {
                        rc.borrow_mut().fields.insert(name, val.clone());
                        self.stack.push(val);
                    }
                    other => {
                        return Err(ExecError::Runtime(self.err(format!(
                            "TypeError: cannot initialize field '{name}' on {}",
                            other.type_name()
                        ))));
                    }
                }
            }
            OpCode::GetStaticField { class_name, name } => {
                let val = self
                    .get_static_field(&class_name, &name)
                    .map_err(ExecError::Runtime)?;
                self.stack.push(val);
            }
            OpCode::SetStaticField { class_name, name } => {
                let val = self.pop().map_err(ExecError::Runtime)?;
                self.set_static_field(&class_name, &name, val.clone())
                    .map_err(ExecError::Runtime)?;
                self.stack.push(val);
            }
            OpCode::SetField(name) => {
                let val = self.pop().map_err(ExecError::Runtime)?;
                let target = self.pop().map_err(ExecError::Runtime)?;
                match target {
                    Value::Object(ref rc) => {
                        let class_name = rc.borrow().class_name.clone();
                        if let Some((setter_idx, def_cls)) = self.find_setter(&class_name, &name) {
                            let base = self.frames.len();
                            self.push_frame(
                                setter_idx,
                                Vec::new(),
                                vec![val.clone()],
                                Some(target),
                                Some(def_cls),
                                &[None],
                            )
                            .map_err(ExecError::Runtime)?;
                            self.execute_until_depth(base).map_err(ExecError::Runtime)?;
                            self.pop().map_err(ExecError::Runtime)?;
                        } else if self.is_field_final(&class_name, &name) {
                            return Err(ExecError::Runtime(self.err(format!(
                                "Cannot assign to final field '{class_name}.{name}'"
                            ))));
                        } else if rc.borrow().fields.contains_key(&name) {
                            rc.borrow_mut().fields.insert(name, val.clone());
                        } else if let Some(ext_setter) = self.find_extension_setter(&target, &name) {
                            let base = self.frames.len();
                            self.push_frame(
                                ext_setter,
                                Vec::new(),
                                vec![val.clone()],
                                Some(target),
                                None,
                                &[None],
                            )
                            .map_err(ExecError::Runtime)?;
                            self.execute_until_depth(base).map_err(ExecError::Runtime)?;
                            self.pop().map_err(ExecError::Runtime)?;
                        } else {
                            rc.borrow_mut().fields.insert(name, val.clone());
                        }
                        self.stack.push(val);
                    }
                    other => {
                        if let Some(ext_setter) = self.find_extension_setter(&other, &name) {
                            let base = self.frames.len();
                            self.push_frame(
                                ext_setter,
                                Vec::new(),
                                vec![val.clone()],
                                Some(other),
                                None,
                                &[None],
                            )
                            .map_err(ExecError::Runtime)?;
                            self.execute_until_depth(base).map_err(ExecError::Runtime)?;
                            self.pop().map_err(ExecError::Runtime)?;
                            self.stack.push(val);
                        } else {
                            return Err(ExecError::Runtime(self.err(format!(
                                "TypeError: cannot set field '{name}' on {}",
                                other.type_name()
                            ))));
                        }
                    }
                }
            }
            OpCode::CallMethod {
                name,
                arg_count,
                arg_names,
            } => {
                let start = self.stack.len().saturating_sub(arg_count as usize);
                let args = self.stack.split_off(start);
                let receiver = self.pop().map_err(ExecError::Runtime)?;
                self.call_method(receiver, &name, args, &arg_names)?;
            }
            OpCode::CallSuper {
                name,
                arg_count,
                arg_names,
            } => {
                let start = self.stack.len().saturating_sub(arg_count as usize);
                let args = self.stack.split_off(start);
                let (this_val, def_cls) = {
                    let frame = self.frames.last().unwrap();
                    (
                        frame.locals.first().map(LocalSlot::get).unwrap_or(Value::Null),
                        frame.defining_class.clone(),
                    )
                };
                let cur_cls = def_cls
                    .ok_or_else(|| ExecError::Runtime(self.err("'super' outside class method")))?;
                let sup_name = self
                    .program
                    .classes
                    .get(&cur_cls)
                    .and_then(|c| c.super_class.clone())
                    .ok_or_else(|| {
                        ExecError::Runtime(self.err(format!("Class '{cur_cls}' has no superclass")))
                    })?;
                if let Some((method_idx, found_cls)) = self.find_method(&sup_name, &name) {
                    self.push_frame(
                        method_idx,
                        Vec::new(),
                        args,
                        Some(this_val),
                        Some(found_cls),
                        &arg_names,
                    )
                    .map_err(ExecError::Runtime)?;
                } else {
                    return Err(ExecError::Runtime(self.err(format!(
                        "NoSuchMethodError: super class '{sup_name}' has no method '{name}'"
                    ))));
                }
            }
            OpCode::CallSuperCtor {
                ctor_name,
                arg_count,
                arg_names,
            } => {
                let start = self.stack.len().saturating_sub(arg_count as usize);
                let args = self.stack.split_off(start);
                let (this_val, def_cls) = {
                    let frame = self.frames.last().unwrap();
                    (
                        frame.locals.first().map(LocalSlot::get).unwrap_or(Value::Null),
                        frame.defining_class.clone(),
                    )
                };
                let cur_cls = def_cls
                    .ok_or_else(|| ExecError::Runtime(self.err("'super()' outside constructor")))?;
                let sup_name = self
                    .program
                    .classes
                    .get(&cur_cls)
                    .and_then(|c| c.super_class.clone())
                    .ok_or_else(|| {
                        ExecError::Runtime(self.err(format!("Class '{cur_cls}' has no superclass")))
                    })?;
                if let Some(cls) = self.program.classes.get(&sup_name) {
                    if let Some(&ctor_idx) = cls.constructors.get(&ctor_name) {
                        self.push_frame(
                            ctor_idx,
                            Vec::new(),
                            args,
                            Some(this_val),
                            Some(sup_name),
                            &arg_names,
                        )
                        .map_err(ExecError::Runtime)?;
                    } else {
                        return Err(ExecError::Runtime(self.err(format!(
                            "Superclass '{sup_name}' has no constructor '{ctor_name}'"
                        ))));
                    }
                } else {
                    return Err(ExecError::Runtime(self.err(format!(
                        "Unknown superclass '{sup_name}'"
                    ))));
                }
            }
            OpCode::IsType { type_name, negated } => {
                let val = self.pop().map_err(ExecError::Runtime)?;
                let matches = self.value_is_type(&val, &type_name);
                self.stack.push(Value::Bool(if negated { !matches } else { matches }));
            }
            OpCode::AssertNonNull => {
                let val = self.pop().map_err(ExecError::Runtime)?;
                if matches!(val, Value::Null) {
                    return Err(ExecError::Thrown(Value::String(
                        "TypeError: Null check operator used on a null value".to_string(),
                    )));
                }
                self.stack.push(val);
            }
            OpCode::Add => {
                let b = self.pop().map_err(ExecError::Runtime)?;
                let a = self.pop().map_err(ExecError::Runtime)?;
                if let Some(res) = self.try_call_binary_operator(&a, "+", &b)? {
                    self.stack.push(res);
                    return Ok(());
                }
                let res = match (a, b) {
                    (Value::Int(x), Value::Int(y)) => Value::Int(x.wrapping_add(y)),
                    (Value::Double(x), Value::Double(y)) => Value::Double(x + y),
                    (Value::Int(x), Value::Double(y)) => Value::Double(x as f64 + y),
                    (Value::Double(x), Value::Int(y)) => Value::Double(x + y as f64),
                    (Value::String(x), Value::String(y)) => Value::String(format!("{x}{y}")),
                    (l, r) => {
                        return Err(ExecError::Runtime(self.err(format!(
                            "TypeError: cannot add {} and {}",
                            l.type_name(),
                            r.type_name()
                        ))));
                    }
                };
                self.stack.push(res);
            }
            OpCode::Sub => self.numeric_binop(|a, b| a.wrapping_sub(b), |a, b| a - b, "-")?,
            OpCode::Mul => self.numeric_binop(|a, b| a.wrapping_mul(b), |a, b| a * b, "*")?,
            OpCode::Div => {
                let b = self.pop().map_err(ExecError::Runtime)?;
                let a = self.pop().map_err(ExecError::Runtime)?;
                if let Some(res) = self.try_call_binary_operator(&a, "/", &b)? {
                    self.stack.push(res);
                    return Ok(());
                }
                let fa = a.as_f64().ok_or_else(|| {
                    ExecError::Runtime(self.err(format!("TypeError: '/' expects num, got {}", a.type_name())))
                })?;
                let fb = b.as_f64().ok_or_else(|| {
                    ExecError::Runtime(self.err(format!("TypeError: '/' expects num, got {}", b.type_name())))
                })?;
                self.stack.push(Value::Double(fa / fb));
            }
            OpCode::IntDiv => {
                let b = self.pop().map_err(ExecError::Runtime)?;
                let a = self.pop().map_err(ExecError::Runtime)?;
                if let Some(res) = self.try_call_binary_operator(&a, "~/", &b)? {
                    self.stack.push(res);
                    return Ok(());
                }
                let res = match (a, b) {
                    (Value::Int(x), Value::Int(y)) => {
                        if y == 0 {
                            return Err(ExecError::Thrown(Value::String(
                                "IntegerDivisionByZeroException".to_string(),
                            )));
                        }
                        Value::Int(x / y)
                    }
                    (x, y) => {
                        let fx = x.as_f64().ok_or_else(|| {
                            ExecError::Runtime(self.err(format!("TypeError: '~/' expects num, got {}", x.type_name())))
                        })?;
                        let fy = y.as_f64().ok_or_else(|| {
                            ExecError::Runtime(self.err(format!("TypeError: '~/' expects num, got {}", y.type_name())))
                        })?;
                        if fy == 0.0 {
                            return Err(ExecError::Thrown(Value::String(
                                "IntegerDivisionByZeroException".to_string(),
                            )));
                        }
                        Value::Int((fx / fy).trunc() as i64)
                    }
                };
                self.stack.push(res);
            }
            OpCode::Mod => {
                let b = self.pop().map_err(ExecError::Runtime)?;
                let a = self.pop().map_err(ExecError::Runtime)?;
                if let Some(res) = self.try_call_binary_operator(&a, "%", &b)? {
                    self.stack.push(res);
                    return Ok(());
                }
                let res = match (a, b) {
                    (Value::Int(x), Value::Int(y)) => {
                        if y == 0 {
                            return Err(ExecError::Thrown(Value::String(
                                "IntegerDivisionByZeroException".to_string(),
                            )));
                        }
                        // Dart `%` is Euclidean modulo (non-negative for positive divisor).
                        Value::Int(x.rem_euclid(y))
                    }
                    (x, y) => {
                        let fx = x.as_f64().ok_or_else(|| {
                            ExecError::Runtime(self.err(format!("TypeError: '%' expects num, got {}", x.type_name())))
                        })?;
                        let fy = y.as_f64().ok_or_else(|| {
                            ExecError::Runtime(self.err(format!("TypeError: '%' expects num, got {}", y.type_name())))
                        })?;
                        Value::Double(fx.rem_euclid(fy))
                    }
                };
                self.stack.push(res);
            }
            OpCode::Neg => {
                let v = self.pop().map_err(ExecError::Runtime)?;
                if let Value::Object(ref rc) = v {
                    let class_name = rc.borrow().class_name.clone();
                    if let Some((method_idx, def_cls)) = self.find_method(&class_name, "unary-") {
                        let base = self.frames.len();
                        self.push_frame(
                            method_idx,
                            Vec::new(),
                            Vec::new(),
                            Some(v),
                            Some(def_cls),
                            &[],
                        )
                        .map_err(ExecError::Runtime)?;
                        self.execute_until_depth(base).map_err(ExecError::Runtime)?;
                        let res = self.pop().map_err(ExecError::Runtime)?;
                        self.stack.push(res);
                        return Ok(());
                    }
                }
                let res = match v {
                    Value::Int(n) => Value::Int(n.wrapping_neg()),
                    Value::Double(d) => Value::Double(-d),
                    other => {
                        return Err(ExecError::Runtime(self.err(format!(
                            "TypeError: unary '-' expects num, got {}",
                            other.type_name()
                        ))));
                    }
                };
                self.stack.push(res);
            }
            OpCode::Not => {
                let v = self.pop().map_err(ExecError::Runtime)?;
                match v {
                    Value::Bool(b) => self.stack.push(Value::Bool(!b)),
                    other => {
                        return Err(ExecError::Runtime(self.err(format!(
                            "TypeError: '!' expects bool, got {}",
                            other.type_name()
                        ))));
                    }
                }
            }
            OpCode::BitNot => {
                let v = self.pop().map_err(ExecError::Runtime)?;
                match v {
                    Value::Int(n) => self.stack.push(Value::Int(!n)),
                    other => {
                        return Err(ExecError::Runtime(self.err(format!(
                            "TypeError: '~' expects int, got {}",
                            other.type_name()
                        ))));
                    }
                }
            }
            OpCode::BitAnd => self.int_binop(|a, b| a & b, "&")?,
            OpCode::BitOr => self.int_binop(|a, b| a | b, "|")?,
            OpCode::BitXor => self.int_binop(|a, b| a ^ b, "^")?,
            OpCode::Shl => self.int_binop(|a, b| a.wrapping_shl(b as u32), "<<")?,
            OpCode::Shr => self.int_binop(|a, b| a.wrapping_shr(b as u32), ">>")?,
            OpCode::UShr => {
                self.int_binop(|a, b| ((a as u64).wrapping_shr(b as u32)) as i64, ">>>")?
            }
            OpCode::Eq => {
                let b = self.pop().map_err(ExecError::Runtime)?;
                let a = self.pop().map_err(ExecError::Runtime)?;
                let eq = self.values_equal(&a, &b)?;
                self.stack.push(Value::Bool(eq));
            }
            OpCode::Neq => {
                let b = self.pop().map_err(ExecError::Runtime)?;
                let a = self.pop().map_err(ExecError::Runtime)?;
                let eq = self.values_equal(&a, &b)?;
                self.stack.push(Value::Bool(!eq));
            }
            OpCode::Lt => self.cmp_binop(|a, b| a < b, |a, b| a < b, "<")?,
            OpCode::Lte => self.cmp_binop(|a, b| a <= b, |a, b| a <= b, "<=")?,
            OpCode::Gt => self.cmp_binop(|a, b| a > b, |a, b| a > b, ">")?,
            OpCode::Gte => self.cmp_binop(|a, b| a >= b, |a, b| a >= b, ">=")?,
            OpCode::Jump(target) => {
                if let Some(frame) = self.frames.last_mut() {
                    frame.ip = target;
                }
            }
            OpCode::JumpIfFalse(target) => {
                let cond = self.pop().map_err(ExecError::Runtime)?;
                match cond {
                    Value::Bool(false) => {
                        if let Some(frame) = self.frames.last_mut() {
                            frame.ip = target;
                        }
                    }
                    Value::Bool(true) => {}
                    other => {
                        return Err(ExecError::Runtime(self.err(format!(
                            "TypeError: condition must be bool, got {}",
                            other.type_name()
                        ))));
                    }
                }
            }
            OpCode::JumpIfTrue(target) => {
                let cond = self.pop().map_err(ExecError::Runtime)?;
                match cond {
                    Value::Bool(true) => {
                        if let Some(frame) = self.frames.last_mut() {
                            frame.ip = target;
                        }
                    }
                    Value::Bool(false) => {}
                    other => {
                        return Err(ExecError::Runtime(self.err(format!(
                            "TypeError: condition must be bool, got {}",
                            other.type_name()
                        ))));
                    }
                }
            }
            OpCode::JumpIfNull(target) => {
                let val = self.pop().map_err(ExecError::Runtime)?;
                if matches!(val, Value::Null) {
                    if let Some(frame) = self.frames.last_mut() {
                        frame.ip = target;
                    }
                }
            }
            OpCode::JumpIfNotNull(target) => {
                let val = self.pop().map_err(ExecError::Runtime)?;
                if !matches!(val, Value::Null) {
                    if let Some(frame) = self.frames.last_mut() {
                        frame.ip = target;
                    }
                }
            }
            OpCode::MakeClosure(fn_idx, captures) => {
                let mut upvalues = Vec::with_capacity(captures.len());
                let mut new_cells = Vec::new();
                if let Some(frame) = self.frames.last_mut() {
                    for cap in captures {
                        if cap.is_local {
                            let was_plain = matches!(frame.locals[cap.index], LocalSlot::Plain(_));
                            let cell = frame.locals[cap.index].as_cell();
                            if was_plain {
                                new_cells.push(Rc::clone(&cell));
                            }
                            upvalues.push(cell);
                        } else {
                            upvalues.push(Rc::clone(&frame.upvalues[cap.index]));
                        }
                    }
                }
                for c in &new_cells {
                    self.track_cell(c);
                }
                let closure = Value::Closure(Rc::new(ClosureValue {
                    func_idx: fn_idx,
                    upvalues,
                }));
                self.track_value(&closure);
                self.stack.push(closure);
            }
            OpCode::Call {
                arg_count,
                arg_names,
            } => {
                let start = self.stack.len().saturating_sub(arg_count as usize);
                let args = self.stack.split_off(start);
                let callee = self.pop().map_err(ExecError::Runtime)?;
                match callee {
                    Value::NativeFn(name) => {
                        let res = self
                            .call_native_fn(&name, &args, &arg_names)
                            .map_err(ExecError::Runtime)?;
                        self.stack.push(res);
                    }
                    Value::Closure(cl) => {
                        self.push_frame(
                            cl.func_idx,
                            cl.upvalues.clone(),
                            args,
                            None,
                            None,
                            &arg_names,
                        )
                        .map_err(ExecError::Runtime)?;
                    }
                    other => {
                        return Err(ExecError::Runtime(self.err(format!(
                            "TypeError: {} is not callable",
                            other.type_name()
                        ))));
                    }
                }
            }
            OpCode::Return => {
                let ret_val = self.pop().map_err(ExecError::Runtime)?;
                let cur_depth = self.frames.len();
                // Check if current frame has an active finally block before returning.
                if let Some(pos) = self
                    .try_handlers
                    .iter()
                    .rposition(|h| h.frame_depth == cur_depth && h.finally_ip.is_some())
                {
                    let handler = self.try_handlers.remove(pos);
                    if let Some(fip) = handler.finally_ip {
                        self.stack.truncate(handler.stack_len);
                        self.finally_pending.push(PendingFinally::Return(ret_val));
                        if let Some(frame) = self.frames.last_mut() {
                            frame.ip = fip;
                        }
                        return Ok(());
                    }
                }
                // Drop any remaining try handlers belonging to this frame.
                self.try_handlers.retain(|h| h.frame_depth < cur_depth);
                let popped = self.frames.pop();
                let final_val = if let Some(f) = popped {
                    if self.program.functions[f.func_idx].is_async {
                        if matches!(ret_val, Value::Future(_)) {
                            ret_val
                        } else {
                            let fv = Value::completed_future(ret_val);
                            self.track_value(&fv);
                            fv
                        }
                    } else {
                        ret_val
                    }
                } else {
                    ret_val
                };
                self.stack.push(final_val);
            }
            OpCode::ConcatStrings(count) => {
                let start = self.stack.len().saturating_sub(count);
                let parts = self.stack.split_off(start);
                let mut s = String::new();
                for p in parts {
                    s.push_str(&self.value_to_string(&p).map_err(ExecError::Runtime)?);
                }
                self.stack.push(Value::String(s));
            }
            OpCode::PushTry {
                catch_ip,
                finally_ip,
            } => {
                self.try_handlers.push(TryHandler {
                    frame_depth: self.frames.len(),
                    stack_len: self.stack.len(),
                    catch_ip,
                    finally_ip,
                    in_catch_or_finally: false,
                });
            }
            OpCode::PopTry => {
                let cur_depth = self.frames.len();
                if let Some(pos) = self
                    .try_handlers
                    .iter()
                    .rposition(|h| h.frame_depth == cur_depth)
                {
                    self.try_handlers.remove(pos);
                }
            }
            OpCode::EnterFinally => {
                // If reached via normal fallthrough (not throw/return), push PendingFinally::None.
                let cur_depth = self.frames.len();
                // Clear any handler for this exact try that's still on the stack.
                if let Some(pos) = self
                    .try_handlers
                    .iter()
                    .rposition(|h| h.frame_depth == cur_depth && h.in_catch_or_finally)
                {
                    self.try_handlers.remove(pos);
                }
                if self.finally_pending.is_empty() {
                    self.finally_pending.push(PendingFinally::None);
                }
            }
            OpCode::EndFinally => {
                if let Some(pending) = self.finally_pending.pop() {
                    match pending {
                        PendingFinally::None => {}
                        PendingFinally::Throw(val, _trace) => {
                            return Err(ExecError::Thrown(val));
                        }
                        PendingFinally::Return(ret_val) => {
                            let cur_depth = self.frames.len();
                            self.try_handlers.retain(|h| h.frame_depth < cur_depth);
                            let popped = self.frames.pop();
                            let final_val = if let Some(f) = popped {
                                if self.program.functions[f.func_idx].is_async {
                                    if matches!(ret_val, Value::Future(_)) {
                                        ret_val
                                    } else {
                                        let fv = Value::completed_future(ret_val);
                                        self.track_value(&fv);
                                        fv
                                    }
                                } else {
                                    ret_val
                                }
                            } else {
                                ret_val
                            };
                            self.stack.push(final_val);
                        }
                    }
                }
            }
            OpCode::Throw => {
                let val = self.pop().map_err(ExecError::Runtime)?;
                return Err(ExecError::Thrown(val));
            }
            OpCode::LoadLastStackTrace => {
                self.stack.push(Value::String(self.last_stack_trace.clone()));
            }
            OpCode::Await => {
                let val = self.pop().map_err(ExecError::Runtime)?;
                if let Value::Future(rc) = val {
                    while matches!(*rc.borrow(), FutureState::Pending) && !self.microtasks.is_empty()
                    {
                        self.step_next_microtask().map_err(ExecError::Runtime)?;
                    }
                    let state = rc.borrow().clone();
                    match state {
                        FutureState::Completed(v) => self.stack.push(v),
                        FutureState::Failed(err) => return Err(ExecError::Thrown(err)),
                        FutureState::Pending => self.stack.push(Value::Null),
                    }
                } else {
                    // Non-Future value passes straight through in Dart `await`.
                    self.stack.push(val);
                }
            }
            OpCode::MakeFuture => {
                let val = self.pop().map_err(ExecError::Runtime)?;
                let fv = Value::completed_future(val);
                self.track_value(&fv);
                self.stack.push(fv);
            }
        }
        Ok(())
    }

    fn try_call_binary_operator(
        &mut self,
        lhs: &Value,
        op_name: &str,
        rhs: &Value,
    ) -> Result<Option<Value>, ExecError> {
        if let Value::Object(rc) = lhs {
            let class_name = rc.borrow().class_name.clone();
            if let Some((method_idx, def_cls)) = self.find_method(&class_name, op_name) {
                let base = self.frames.len();
                self.push_frame(
                    method_idx,
                    Vec::new(),
                    vec![rhs.clone()],
                    Some(lhs.clone()),
                    Some(def_cls),
                    &[None],
                )
                .map_err(ExecError::Runtime)?;
                self.execute_until_depth(base).map_err(ExecError::Runtime)?;
                let res = self.pop().map_err(ExecError::Runtime)?;
                return Ok(Some(res));
            }
        }
        Ok(None)
    }

    fn values_equal(&mut self, a: &Value, b: &Value) -> Result<bool, ExecError> {
        if let Value::Object(rc) = a {
            // In Dart, `a == null` is always false for non-null objects without invoking operator ==.
            if matches!(b, Value::Null) {
                return Ok(false);
            }
            let class_name = rc.borrow().class_name.clone();
            if let Some((method_idx, def_cls)) = self.find_method(&class_name, "==") {
                let base = self.frames.len();
                self.push_frame(
                    method_idx,
                    Vec::new(),
                    vec![b.clone()],
                    Some(a.clone()),
                    Some(def_cls),
                    &[None],
                )
                .map_err(ExecError::Runtime)?;
                self.execute_until_depth(base).map_err(ExecError::Runtime)?;
                let res = self.pop().map_err(ExecError::Runtime)?;
                return Ok(res.is_truthy());
            }
        }
        Ok(a.dart_eq(b))
    }

    fn numeric_binop(
        &mut self,
        int_op: impl Fn(i64, i64) -> i64,
        float_op: impl Fn(f64, f64) -> f64,
        sym: &str,
    ) -> Result<(), ExecError> {
        let b = self.pop().map_err(ExecError::Runtime)?;
        let a = self.pop().map_err(ExecError::Runtime)?;
        if let Some(res) = self.try_call_binary_operator(&a, sym, &b)? {
            self.stack.push(res);
            return Ok(());
        }
        let res = match (a, b) {
            (Value::Int(x), Value::Int(y)) => Value::Int(int_op(x, y)),
            (Value::Double(x), Value::Double(y)) => Value::Double(float_op(x, y)),
            (Value::Int(x), Value::Double(y)) => Value::Double(float_op(x as f64, y)),
            (Value::Double(x), Value::Int(y)) => Value::Double(float_op(x, y as f64)),
            (l, r) => {
                return Err(ExecError::Runtime(self.err(format!(
                    "TypeError: '{sym}' expects num, got {} and {}",
                    l.type_name(),
                    r.type_name()
                ))));
            }
        };
        self.stack.push(res);
        Ok(())
    }

    fn int_binop(&mut self, op: impl Fn(i64, i64) -> i64, sym: &str) -> Result<(), ExecError> {
        let b = self.pop().map_err(ExecError::Runtime)?;
        let a = self.pop().map_err(ExecError::Runtime)?;
        match (a, b) {
            (Value::Int(x), Value::Int(y)) => {
                self.stack.push(Value::Int(op(x, y)));
                Ok(())
            }
            (l, r) => Err(ExecError::Runtime(self.err(format!(
                "TypeError: '{sym}' expects int, got {} and {}",
                l.type_name(),
                r.type_name()
            )))),
        }
    }

    fn cmp_binop(
        &mut self,
        int_cmp: impl Fn(i64, i64) -> bool,
        float_cmp: impl Fn(f64, f64) -> bool,
        sym: &str,
    ) -> Result<(), ExecError> {
        let b = self.pop().map_err(ExecError::Runtime)?;
        let a = self.pop().map_err(ExecError::Runtime)?;
        if let Some(res) = self.try_call_binary_operator(&a, sym, &b)? {
            self.stack.push(res);
            return Ok(());
        }
        let res = match (a, b) {
            (Value::Int(x), Value::Int(y)) => int_cmp(x, y),
            (Value::Double(x), Value::Double(y)) => float_cmp(x, y),
            (Value::Int(x), Value::Double(y)) => float_cmp(x as f64, y),
            (Value::Double(x), Value::Int(y)) => float_cmp(x, y as f64),
            (l, r) => {
                return Err(ExecError::Runtime(self.err(format!(
                    "TypeError: '{sym}' expects num, got {} and {}",
                    l.type_name(),
                    r.type_name()
                ))));
            }
        };
        self.stack.push(Value::Bool(res));
        Ok(())
    }

    fn instantiate_class(
        &mut self,
        class_name: &str,
        ctor_name: &str,
        args: Vec<Value>,
        arg_names: &[Option<String>],
    ) -> Result<Value, RuntimeError> {
        // Check factory constructors first (they do NOT pre-allocate an instance).
        if let Some(&factory_idx) = self
            .program
            .classes
            .get(class_name)
            .and_then(|c| c.factory_constructors.get(ctor_name))
        {
            let base = self.frames.len();
            self.push_frame(
                factory_idx,
                Vec::new(),
                args,
                None,
                Some(class_name.to_string()),
                arg_names,
            )?;
            self.execute_until_depth(base)?;
            return self.pop();
        }

        let chain = self.class_hierarchy_top_down(class_name)?;
        let mut fields = HashMap::new();
        for cls in &chain {
            for f in &cls.fields {
                if !f.is_static {
                    fields.insert(f.name.clone(), Value::Null);
                }
            }
        }
        let instance = Value::Object(Rc::new(RefCell::new(Instance {
            class_name: class_name.to_string(),
            fields,
        })));
        self.track_value(&instance);

        // Run instance field initializers from base class down to concrete class.
        for cls in &chain {
            for f in &cls.fields {
                if !f.is_static {
                    if let Some(init_fn) = f.init_fn {
                        let base = self.frames.len();
                        self.push_frame(
                            init_fn,
                            Vec::new(),
                            Vec::new(),
                            Some(instance.clone()),
                            Some(cls.name.clone()),
                            &[],
                        )?;
                        self.execute_until_depth(base)?;
                        let val = self.pop()?;
                        if let Value::Object(ref rc) = instance {
                            rc.borrow_mut().fields.insert(f.name.clone(), val);
                        }
                    }
                }
            }
        }

        // Invoke constructor.
        let ctor_idx = self
            .program
            .classes
            .get(class_name)
            .and_then(|c| c.constructors.get(ctor_name).copied())
            .ok_or_else(|| {
                let label = if ctor_name.is_empty() {
                    class_name.to_string()
                } else {
                    format!("{class_name}.{ctor_name}")
                };
                self.err(format!("Undefined constructor '{label}'"))
            })?;
        let base = self.frames.len();
        self.push_frame(
            ctor_idx,
            Vec::new(),
            args,
            Some(instance.clone()),
            Some(class_name.to_string()),
            arg_names,
        )?;
        self.execute_until_depth(base)?;
        let _ = self.pop();
        Ok(instance)
    }

    fn get_static_field(&mut self, class_name: &str, name: &str) -> Result<Value, RuntimeError> {
        // Walk hierarchy for cached static field value or lazy initializer.
        let mut cur = Some(class_name.to_string());
        let mut guard = 0;
        while let Some(cname) = cur {
            guard += 1;
            if guard > 64 {
                break;
            }
            if let Some(cls) = self.program.classes.get(&cname) {
                if let Some(val) = cls.static_fields.get(name).cloned() {
                    return Ok(val);
                }
                if let Some(init_fn) = cls
                    .fields
                    .iter()
                    .find(|f| f.is_static && f.name == name)
                    .and_then(|f| f.init_fn)
                {
                    let base = self.frames.len();
                    self.push_frame(init_fn, Vec::new(), Vec::new(), None, Some(cname.clone()), &[])?;
                    self.execute_until_depth(base)?;
                    let val = self.pop()?;
                    if let Some(cls_mut) = self.program.classes.get_mut(&cname) {
                        cls_mut.static_fields.insert(name.to_string(), val.clone());
                    }
                    return Ok(val);
                }
                cur = cls.super_class.clone();
            } else {
                break;
            }
        }
        Err(self.err(format!("NoSuchMethodError: class '{class_name}' has no static field '{name}'")))
    }

    fn set_static_field(
        &mut self,
        class_name: &str,
        name: &str,
        val: Value,
    ) -> Result<(), RuntimeError> {
        let mut cur = Some(class_name.to_string());
        let mut guard = 0;
        while let Some(cname) = cur {
            guard += 1;
            if guard > 64 {
                break;
            }
            let field_info = self
                .program
                .classes
                .get(&cname)
                .and_then(|c| c.fields.iter().find(|f| f.is_static && f.name == name))
                .map(|f| f.is_final);
            if let Some(is_final) = field_info {
                if is_final {
                    return Err(self.err(format!(
                        "Cannot assign to final field '{cname}.{name}'"
                    )));
                }
                if let Some(cls_mut) = self.program.classes.get_mut(&cname) {
                    cls_mut.static_fields.insert(name.to_string(), val);
                }
                return Ok(());
            }
            cur = self
                .program
                .classes
                .get(&cname)
                .and_then(|c| c.super_class.clone());
        }
        Err(self.err(format!(
            "NoSuchMethodError: class '{class_name}' has no static field '{name}'"
        )))
    }

    fn is_field_final(&self, class_name: &str, name: &str) -> bool {
        let mut cur = Some(class_name.to_string());
        let mut guard = 0;
        while let Some(cname) = cur {
            guard += 1;
            if guard > 64 {
                break;
            }
            if let Some(cls) = self.program.classes.get(&cname) {
                if let Some(f) = cls.fields.iter().find(|f| !f.is_static && f.name == name) {
                    return f.is_final;
                }
                cur = cls.super_class.clone();
            } else {
                break;
            }
        }
        false
    }

    fn get_property(&mut self, target: Value, name: &str) -> Result<Value, ExecError> {
        if let Value::Object(ref rc) = target {
            if let Some(val) = rc.borrow().fields.get(name).cloned() {
                return Ok(val);
            }
            let class_name = rc.borrow().class_name.clone();
            if let Some((getter_idx, def_cls)) = self.find_getter(&class_name, name) {
                let base = self.frames.len();
                self.push_frame(
                    getter_idx,
                    Vec::new(),
                    Vec::new(),
                    Some(target),
                    Some(def_cls),
                    &[],
                )
                .map_err(ExecError::Runtime)?;
                self.execute_until_depth(base).map_err(ExecError::Runtime)?;
                return self.pop().map_err(ExecError::Runtime);
            }
            if let Some(ext_getter) = self.find_extension_getter(&target, name) {
                let base = self.frames.len();
                self.push_frame(ext_getter, Vec::new(), Vec::new(), Some(target), None, &[])
                    .map_err(ExecError::Runtime)?;
                self.execute_until_depth(base).map_err(ExecError::Runtime)?;
                return self.pop().map_err(ExecError::Runtime);
            }
            return Err(ExecError::Runtime(self.err(format!(
                "NoSuchMethodError: class '{class_name}' has no field or getter '{name}'"
            ))));
        }

        match stdlib::get_builtin_property(&target, name) {
            Ok(Some(v)) => Ok(v),
            Ok(None) => {
                if let Some(ext_getter) = self.find_extension_getter(&target, name) {
                    let base = self.frames.len();
                    self.push_frame(ext_getter, Vec::new(), Vec::new(), Some(target), None, &[])
                        .map_err(ExecError::Runtime)?;
                    self.execute_until_depth(base).map_err(ExecError::Runtime)?;
                    return self.pop().map_err(ExecError::Runtime);
                }
                Err(ExecError::Runtime(self.err(format!(
                    "NoSuchMethodError: {} has no getter '{name}'",
                    target.type_name()
                ))))
            }
            Err(m) => Err(ExecError::Runtime(self.err(m))),
        }
    }

    fn call_method(
        &mut self,
        receiver: Value,
        method: &str,
        args: Vec<Value>,
        arg_names: &[Option<String>],
    ) -> Result<(), ExecError> {
        if let Value::Future(ref rc) = receiver {
            match method {
                "then" => {
                    let cb = args.first().cloned();
                    let target = Rc::new(RefCell::new(FutureState::Pending));
                    let fv = Value::Future(Rc::clone(&target));
                    self.track_value(&fv);
                    self.schedule_task(0, Some(Rc::clone(rc)), cb, target, false);
                    self.stack.push(fv);
                    return Ok(());
                }
                "catchError" => {
                    let cb = args.first().cloned();
                    let target = Rc::new(RefCell::new(FutureState::Pending));
                    let fv = Value::Future(Rc::clone(&target));
                    self.track_value(&fv);
                    self.schedule_task(0, Some(Rc::clone(rc)), cb, target, true);
                    self.stack.push(fv);
                    return Ok(());
                }
                _ => {}
            }
        }

        if let Value::Object(ref rc) = receiver {
            let class_name = rc.borrow().class_name.clone();
            if let Some((method_idx, def_cls)) = self.find_method(&class_name, method) {
                self.push_frame(
                    method_idx,
                    Vec::new(),
                    args,
                    Some(receiver),
                    Some(def_cls),
                    arg_names,
                )
                .map_err(ExecError::Runtime)?;
                return Ok(());
            }
            // Fallback: Object.toString() default.
            if method == "toString" && args.is_empty() {
                self.stack.push(Value::String(receiver.to_dart_string()));
                return Ok(());
            }
            // Field holding a closure: `obj.cb(args)`.
            if let Some(field_val) = rc.borrow().fields.get(method).cloned() {
                let res = self
                    .invoke_value(&field_val, args, arg_names)
                    .map_err(ExecError::Runtime)?;
                self.stack.push(res);
                return Ok(());
            }
            // Extension method fallback.
            if let Some(ext_idx) = self.find_extension_method(&receiver, method) {
                self.push_frame(ext_idx, Vec::new(), args, Some(receiver), None, arg_names)
                    .map_err(ExecError::Runtime)?;
                return Ok(());
            }
            return Err(ExecError::Runtime(self.err(format!(
                "NoSuchMethodError: class '{class_name}' has no method '{method}'"
            ))));
        }

        // Built-in stdlib method on String / List / Map / int / double / bool / Null.
        let mut invoke_err: Option<RuntimeError> = None;
        let res = stdlib::call_builtin_method(&receiver, method, &args, |cb, cb_args| {
            let empty_names = vec![None; cb_args.len()];
            match self.invoke_value(cb, cb_args, &empty_names) {
                Ok(v) => Ok(v),
                Err(rt) => {
                    let msg = rt.message.clone();
                    invoke_err = Some(rt);
                    Err(msg)
                }
            }
        });
        if let Some(rt) = invoke_err {
            return Err(ExecError::Runtime(rt));
        }
        match res {
            Ok(Some(v)) => {
                self.stack.push(v);
                Ok(())
            }
            Ok(None) => {
                // Extension method fallback for primitive/built-in receivers.
                if let Some(ext_idx) = self.find_extension_method(&receiver, method) {
                    self.push_frame(ext_idx, Vec::new(), args, Some(receiver), None, arg_names)
                        .map_err(ExecError::Runtime)?;
                    return Ok(());
                }
                Err(ExecError::Runtime(self.err(format!(
                    "NoSuchMethodError: {} has no method '{method}'",
                    receiver.type_name()
                ))))
            }
            Err(m) => Err(ExecError::Runtime(self.err(m))),
        }
    }

    fn find_extension_method(&self, receiver: &Value, name: &str) -> Option<usize> {
        for ext in &self.program.extensions {
            if self.value_is_type(receiver, &ext.on_type) {
                if let Some(&idx) = ext.methods.get(name) {
                    return Some(idx);
                }
            }
        }
        None
    }

    fn find_extension_getter(&self, receiver: &Value, name: &str) -> Option<usize> {
        for ext in &self.program.extensions {
            if self.value_is_type(receiver, &ext.on_type) {
                if let Some(&idx) = ext.getters.get(name) {
                    return Some(idx);
                }
            }
        }
        None
    }

    fn find_extension_setter(&self, receiver: &Value, name: &str) -> Option<usize> {
        for ext in &self.program.extensions {
            if self.value_is_type(receiver, &ext.on_type) {
                if let Some(&idx) = ext.setters.get(name) {
                    return Some(idx);
                }
            }
        }
        None
    }

    fn class_hierarchy_top_down(&self, class_name: &str) -> Result<Vec<ClassProto>, RuntimeError> {
        let mut chain = Vec::new();
        let mut cur = Some(class_name.to_string());
        let mut depth = 0;
        while let Some(name) = cur {
            depth += 1;
            if depth > 64 {
                return Err(self.err(format!("Cyclic inheritance detected for '{class_name}'")));
            }
            let cls = self
                .program
                .classes
                .get(&name)
                .ok_or_else(|| self.err(format!("Unknown class '{name}'")))?
                .clone();
            cur = cls.super_class.clone();
            chain.push(cls);
        }
        chain.reverse();
        Ok(chain)
    }

    fn find_method(&self, class_name: &str, method: &str) -> Option<(usize, String)> {
        let mut cur = Some(class_name.to_string());
        let mut guard = 0;
        while let Some(name) = cur {
            guard += 1;
            if guard > 64 {
                return None;
            }
            let cls = self.program.classes.get(&name)?;
            if let Some(&idx) = cls.methods.get(method) {
                return Some((idx, name));
            }
            cur = cls.super_class.clone();
        }
        None
    }

    fn find_getter(&self, class_name: &str, name: &str) -> Option<(usize, String)> {
        let mut cur = Some(class_name.to_string());
        let mut guard = 0;
        while let Some(cname) = cur {
            guard += 1;
            if guard > 64 {
                return None;
            }
            let cls = self.program.classes.get(&cname)?;
            if let Some(&idx) = cls.getters.get(name) {
                return Some((idx, cname));
            }
            cur = cls.super_class.clone();
        }
        None
    }

    fn find_setter(&self, class_name: &str, name: &str) -> Option<(usize, String)> {
        let mut cur = Some(class_name.to_string());
        let mut guard = 0;
        while let Some(cname) = cur {
            guard += 1;
            if guard > 64 {
                return None;
            }
            let cls = self.program.classes.get(&cname)?;
            if let Some(&idx) = cls.setters.get(name) {
                return Some((idx, cname));
            }
            cur = cls.super_class.clone();
        }
        None
    }

    fn value_is_type(&self, val: &Value, type_name: &str) -> bool {
        if type_name == "Object" || type_name == "dynamic" {
            return type_name == "dynamic" || !matches!(val, Value::Null);
        }
        match val {
            Value::Null => type_name == "Null",
            Value::Bool(_) => type_name == "bool",
            Value::Int(_) => type_name == "int" || type_name == "num",
            Value::Double(_) => type_name == "double" || type_name == "num",
            Value::String(_) => type_name == "String",
            Value::List(_) => type_name == "List",
            Value::Map(_) => type_name == "Map",
            Value::Closure(_) | Value::NativeFn(_) => type_name == "Function",
            Value::Future(_) => type_name == "Future",
            Value::Object(rc) => {
                let mut cur = Some(rc.borrow().class_name.clone());
                let mut guard = 0;
                while let Some(cname) = cur {
                    if guard > 64 {
                        break;
                    }
                    guard += 1;
                    if cname == type_name {
                        return true;
                    }
                    if let Some(cls) = self.program.classes.get(&cname) {
                        if cls.mixins.iter().any(|m| m == type_name) {
                            return true;
                        }
                        cur = cls.super_class.clone();
                    } else {
                        break;
                    }
                }
                false
            }
        }
    }

    /// Expose a reference to a function prototype (useful for debuggers inspecting metadata).
    pub fn function_proto(&self, idx: usize) -> Option<&FunctionProto> {
        self.program.functions.get(idx)
    }
}

impl Drop for Vm {
    fn drop(&mut self) {
        self.globals.clear();
        self.stack.clear();
        self.frames.clear();
        self.try_handlers.clear();
        self.finally_pending.clear();
        self.microtasks.clear();
        for cls in self.program.classes.values_mut() {
            cls.static_fields.clear();
        }
        let _ = self.collect_garbage();
    }
}

enum ExecError {
    Thrown(Value),
    Runtime(RuntimeError),
}

fn bind_parameters(
    params: &[ParamInfo],
    args: &[Value],
    arg_names: &[Option<String>],
    locals: &mut [LocalSlot],
) -> Result<(), String> {
    let mut pos_idx = 0usize;
    let mut named_args: HashMap<&str, &Value> = HashMap::new();
    let mut pos_args: Vec<&Value> = Vec::new();

    for (i, arg) in args.iter().enumerate() {
        if let Some(Some(label)) = arg_names.get(i) {
            named_args.insert(label.as_str(), arg);
        } else {
            pos_args.push(arg);
        }
    }

    for p in params {
        if p.is_named {
            if let Some(val) = named_args.remove(p.name.as_str()) {
                locals[p.slot].set(val.clone());
            } else if let Some(default) = &p.default_value {
                locals[p.slot].set(default.clone());
            } else if p.is_required {
                return Err(format!("Missing required named argument '{}'", p.name));
            } else {
                locals[p.slot].set(Value::Null);
            }
        } else if pos_idx < pos_args.len() {
            locals[p.slot].set(pos_args[pos_idx].clone());
            pos_idx += 1;
        } else if p.is_optional {
            if let Some(default) = &p.default_value {
                locals[p.slot].set(default.clone());
            } else {
                locals[p.slot].set(Value::Null);
            }
        } else {
            return Err(format!("Missing required positional argument '{}'", p.name));
        }
    }

    if pos_idx < pos_args.len() {
        return Err(format!(
            "Too many positional arguments: expected at most {}, got {}",
            pos_idx,
            pos_args.len()
        ));
    }
    if let Some((extra, _)) = named_args.into_iter().next() {
        return Err(format!("Unknown named argument '{extra}'"));
    }

    Ok(())
}
