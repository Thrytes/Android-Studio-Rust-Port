//! Runtime value representation for the Rust-native Dart bytecode VM.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::fmt;
use std::rc::Rc;

/// An instance of a Dart class.
#[derive(Debug, Clone)]
pub struct Instance {
    pub class_name: String,
    pub fields: HashMap<String, Value>,
}

impl Instance {
    pub fn new(class_name: impl Into<String>) -> Self {
        Self {
            class_name: class_name.into(),
            fields: HashMap::new(),
        }
    }
}

/// A compiled function paired with its captured lexical cells (upvalues).
#[derive(Debug, Clone)]
pub struct ClosureValue {
    pub func_idx: usize,
    pub upvalues: Vec<Rc<RefCell<Value>>>,
}

/// Resolution state of a cooperative Dart `Future`.
#[derive(Debug, Clone)]
pub enum FutureState {
    Pending,
    Completed(Value),
    Failed(Value),
}

/// Runtime value in the Dart VM.
#[derive(Clone)]
pub enum Value {
    Null,
    Bool(bool),
    Int(i64),
    Double(f64),
    String(String),
    List(Rc<RefCell<Vec<Value>>>),
    Map(Rc<RefCell<Vec<(Value, Value)>>>),
    Object(Rc<RefCell<Instance>>),
    Closure(Rc<ClosureValue>),
    NativeFn(String),
    Future(Rc<RefCell<FutureState>>),
}

impl Value {
    /// Construct a new mutable Dart `List`.
    pub fn new_list(items: Vec<Value>) -> Self {
        Value::List(Rc::new(RefCell::new(items)))
    }

    /// Construct a new mutable Dart `Map` (insertion-ordered key-value pairs).
    pub fn new_map(entries: Vec<(Value, Value)>) -> Self {
        Value::Map(Rc::new(RefCell::new(entries)))
    }

    /// Construct a new Dart class instance.
    pub fn new_object(class_name: impl Into<String>, fields: HashMap<String, Value>) -> Self {
        Value::Object(Rc::new(RefCell::new(Instance {
            class_name: class_name.into(),
            fields,
        })))
    }

    /// Construct a new pending Dart `Future`.
    pub fn new_pending_future() -> Self {
        Value::Future(Rc::new(RefCell::new(FutureState::Pending)))
    }

    /// Construct a new completed Dart `Future`.
    pub fn completed_future(val: Value) -> Self {
        Value::Future(Rc::new(RefCell::new(FutureState::Completed(val))))
    }

    /// Construct a new failed Dart `Future`.
    pub fn failed_future(err: Value) -> Self {
        Value::Future(Rc::new(RefCell::new(FutureState::Failed(err))))
    }

    /// Dart truthiness: strictly only `bool == true` is truthy.
    #[inline]
    pub fn is_truthy(&self) -> bool {
        matches!(self, Value::Bool(true))
    }

    /// Returns the Dart runtime type name of this value.
    pub fn type_name(&self) -> String {
        match self {
            Value::Null => "Null".to_string(),
            Value::Bool(_) => "bool".to_string(),
            Value::Int(_) => "int".to_string(),
            Value::Double(_) => "double".to_string(),
            Value::String(_) => "String".to_string(),
            Value::List(_) => "List".to_string(),
            Value::Map(_) => "Map".to_string(),
            Value::Object(inst) => inst.borrow().class_name.clone(),
            Value::Closure(_) | Value::NativeFn(_) => "Function".to_string(),
            Value::Future(_) => "Future".to_string(),
        }
    }

    /// Returns numeric value as `f64` if this is `Int` or `Double`.
    #[inline]
    pub fn as_f64(&self) -> Option<f64> {
        match self {
            Value::Int(n) => Some(*n as f64),
            Value::Double(d) => Some(*d),
            _ => None,
        }
    }

    /// Dart `==` equality semantics.
    ///
    /// Note: `int` and `double` compare numerically (`1 == 1.0` is `true`).
    /// Collections, instances, and closures use reference identity by default.
    pub fn dart_eq(&self, other: &Value) -> bool {
        match (self, other) {
            (Value::Null, Value::Null) => true,
            (Value::Bool(a), Value::Bool(b)) => a == b,
            (Value::Int(a), Value::Int(b)) => a == b,
            (Value::Double(a), Value::Double(b)) => a == b,
            (Value::Int(a), Value::Double(b)) => (*a as f64) == *b,
            (Value::Double(a), Value::Int(b)) => *a == (*b as f64),
            (Value::String(a), Value::String(b)) => a == b,
            (Value::List(a), Value::List(b)) => Rc::ptr_eq(a, b),
            (Value::Map(a), Value::Map(b)) => Rc::ptr_eq(a, b),
            (Value::Object(a), Value::Object(b)) => Rc::ptr_eq(a, b),
            (Value::Closure(a), Value::Closure(b)) => Rc::ptr_eq(a, b),
            (Value::NativeFn(a), Value::NativeFn(b)) => a == b,
            (Value::Future(a), Value::Future(b)) => Rc::ptr_eq(a, b),
            _ => false,
        }
    }

    /// Format this value following Dart's default `toString()` rules.
    pub fn to_dart_string(&self) -> String {
        let mut visited = HashSet::new();
        self.format_with_visited(&mut visited)
    }

    fn format_with_visited(&self, visited: &mut HashSet<usize>) -> String {
        match self {
            Value::Null => "null".to_string(),
            Value::Bool(true) => "true".to_string(),
            Value::Bool(false) => "false".to_string(),
            Value::Int(n) => n.to_string(),
            Value::Double(d) => format_dart_double(*d),
            Value::String(s) => s.clone(),
            Value::List(rc) => {
                let ptr = Rc::as_ptr(rc) as usize;
                if !visited.insert(ptr) {
                    return "[...]".to_string();
                }
                let out = {
                    let items = rc.borrow();
                    let parts: Vec<String> = items
                        .iter()
                        .map(|v| v.format_with_visited(visited))
                        .collect();
                    format!("[{}]", parts.join(", "))
                };
                visited.remove(&ptr);
                out
            }
            Value::Map(rc) => {
                let ptr = Rc::as_ptr(rc) as usize;
                if !visited.insert(ptr) {
                    return "{...}".to_string();
                }
                let out = {
                    let entries = rc.borrow();
                    let parts: Vec<String> = entries
                        .iter()
                        .map(|(k, v)| {
                            format!(
                                "{}: {}",
                                k.format_with_visited(visited),
                                v.format_with_visited(visited)
                            )
                        })
                        .collect();
                    format!("{{{}}}", parts.join(", "))
                };
                visited.remove(&ptr);
                out
            }
            Value::Object(inst) => format!("Instance of '{}'", inst.borrow().class_name),
            Value::Closure(cl) => format!("Closure: (fn #{})", cl.func_idx),
            Value::NativeFn(name) => format!("Function '{name}'"),
            Value::Future(_) => "Instance of 'Future'".to_string(),
        }
    }
}

/// Format an `f64` the way Dart does (`1.0` keeps `.0`, `Infinity`, `-Infinity`, `NaN`).
pub fn format_dart_double(d: f64) -> String {
    if d.is_nan() {
        return "NaN".to_string();
    }
    if d.is_infinite() {
        return if d.is_sign_positive() {
            "Infinity".to_string()
        } else {
            "-Infinity".to_string()
        };
    }
    let s = format!("{d}");
    if !s.contains('.') && !s.contains('e') && !s.contains('E') {
        format!("{s}.0")
    } else {
        s
    }
}

impl PartialEq for Value {
    fn eq(&self, other: &Self) -> bool {
        self.dart_eq(other)
    }
}

impl fmt::Debug for Value {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Value::Null => write!(f, "Null"),
            Value::Bool(b) => write!(f, "Bool({b})"),
            Value::Int(n) => write!(f, "Int({n})"),
            Value::Double(d) => write!(f, "Double({d})"),
            Value::String(s) => write!(f, "String({s:?})"),
            Value::List(rc) => write!(f, "List(len={})", rc.borrow().len()),
            Value::Map(rc) => write!(f, "Map(len={})", rc.borrow().len()),
            Value::Object(rc) => write!(f, "Object({})", rc.borrow().class_name),
            Value::Closure(cl) => {
                write!(f, "Closure(fn={}, upvalues={})", cl.func_idx, cl.upvalues.len())
            }
            Value::NativeFn(name) => write!(f, "NativeFn({name:?})"),
            Value::Future(rc) => match &*rc.borrow() {
                FutureState::Pending => write!(f, "Future(Pending)"),
                FutureState::Completed(v) => write!(f, "Future(Completed({v:?}))"),
                FutureState::Failed(e) => write!(f, "Future(Failed({e:?}))"),
            },
        }
    }
}

impl fmt::Display for Value {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.to_dart_string())
    }
}
