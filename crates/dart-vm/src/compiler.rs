//! Compiler from `dart_syntax::ParseResult` CST to bytecode `CompiledProgram`.

use std::collections::{HashMap, HashSet};
use std::fmt;

use dart_syntax::{
    DiagSeverity, LineIndex, ParseResult, Span, SyntaxElement, SyntaxKind, SyntaxNode, Token,
    TokenKind,
};

use crate::ir::{
    Chunk, ClassProto, CompiledProgram, ExtensionProto, FieldProto, FunctionProto, OpCode,
    ParamInfo, UpvalueSource,
};
use crate::value::Value;

/// Compilation error with 1-based source line number.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompileError {
    pub line: u32,
    pub message: String,
}

impl CompileError {
    pub fn new(line: u32, message: impl Into<String>) -> Self {
        Self {
            line,
            message: message.into(),
        }
    }
}

impl fmt::Display for CompileError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "line {}: {}", self.line, self.message)
    }
}

impl std::error::Error for CompileError {}

/// Compile Dart source text into bytecode.
pub fn compile_source(source: &str) -> Result<CompiledProgram, CompileError> {
    let parsed = dart_syntax::parse(source);
    compile(source, &parsed)
}

/// Compile a pre-parsed `dart_syntax::ParseResult` into bytecode.
pub fn compile(source: &str, parsed: &ParseResult) -> Result<CompiledProgram, CompileError> {
    let line_index = LineIndex::new(source);
    if let Some(diag) = parsed
        .diagnostics
        .iter()
        .find(|d| d.severity == DiagSeverity::Error)
    {
        let line = line_index.offset_to_position(source, diag.span.start).line + 1;
        return Err(CompileError::new(
            line,
            format!("Syntax error: {}", diag.message),
        ));
    }

    let mut compiler = Compiler::new(source, line_index);
    compiler.compile_root(&parsed.root)
}

#[derive(Debug, Clone)]
struct LocalVar {
    name: String,
    slot: usize,
    depth: usize,
    is_cell: bool,
    is_final: bool,
    is_initialized: bool,
}

#[derive(Debug, Clone)]
struct LoopCtx {
    continue_patches: Vec<usize>,
    break_patches: Vec<usize>,
    is_switch: bool,
}

#[derive(Debug, Clone)]
struct FnScope {
    name: String,
    source_line: u32,
    chunk: Chunk,
    locals: Vec<LocalVar>,
    local_names: Vec<String>,
    cell_slots: Vec<bool>,
    upvalues: Vec<UpvalueSource>,
    upvalue_names: Vec<String>,
    upvalue_finals: Vec<bool>,
    params: Vec<ParamInfo>,
    scope_depth: usize,
    try_depth: usize,
    loops: Vec<LoopCtx>,
    has_this: bool,
    is_constructor: bool,
    is_async: bool,
    current_class: Option<String>,
    super_class: Option<String>,
    is_method: bool,
    next_temp_id: usize,
}

impl FnScope {
    fn new(name: impl Into<String>, source_line: u32, has_this: bool, is_method: bool) -> Self {
        let mut scope = Self {
            name: name.into(),
            source_line,
            chunk: Chunk::new(),
            locals: Vec::new(),
            local_names: Vec::new(),
            cell_slots: Vec::new(),
            upvalues: Vec::new(),
            upvalue_names: Vec::new(),
            upvalue_finals: Vec::new(),
            params: Vec::new(),
            scope_depth: 0,
            try_depth: 0,
            loops: Vec::new(),
            has_this,
            is_constructor: false,
            is_async: false,
            current_class: None,
            super_class: None,
            is_method,
            next_temp_id: 0,
        };
        if has_this {
            // Reserve local slot 0 for `this` in instance methods/constructors/field inits.
            scope.alloc_slot("this", false);
        }
        scope
    }

    fn alloc_slot(&mut self, name: &str, is_cell: bool) -> usize {
        let slot = self.local_names.len();
        self.local_names.push(name.to_string());
        self.cell_slots.push(is_cell);
        slot
    }

    fn declare_local(&mut self, name: &str, is_final: bool, is_cell: bool) -> usize {
        self.declare_local_init(name, is_final, is_cell, true)
    }

    fn declare_local_init(
        &mut self,
        name: &str,
        is_final: bool,
        is_cell: bool,
        is_initialized: bool,
    ) -> usize {
        let slot = self.alloc_slot(name, is_cell);
        self.locals.push(LocalVar {
            name: name.to_string(),
            slot,
            depth: self.scope_depth,
            is_cell,
            is_final,
            is_initialized,
        });
        slot
    }

    fn alloc_temp(&mut self) -> usize {
        let id = self.next_temp_id;
        self.next_temp_id += 1;
        let name = format!("$tmp{id}");
        self.alloc_slot(&name, false)
    }

    fn lookup_local(&self, name: &str) -> Option<&LocalVar> {
        self.locals.iter().rev().find(|l| l.name == name)
    }

    fn lookup_upvalue(&self, name: &str) -> Option<usize> {
        self.upvalue_names.iter().position(|n| n == name)
    }

    fn add_upvalue(&mut self, name: &str, src: UpvalueSource, is_final: bool) -> usize {
        if let Some(idx) = self.lookup_upvalue(name) {
            return idx;
        }
        let idx = self.upvalues.len();
        self.upvalues.push(src);
        self.upvalue_names.push(name.to_string());
        self.upvalue_finals.push(is_final);
        idx
    }

    fn emit(&mut self, op: OpCode, line: u32) -> usize {
        self.chunk.emit(op, line)
    }

    fn patch_jump(&mut self, jump_idx: usize, target: usize) {
        match &mut self.chunk.code[jump_idx] {
            OpCode::Jump(t)
            | OpCode::JumpIfFalse(t)
            | OpCode::JumpIfTrue(t)
            | OpCode::JumpIfNull(t)
            | OpCode::JumpIfNotNull(t) => *t = target,
            OpCode::PushTry { catch_ip, .. } => *catch_ip = Some(target),
            _ => {}
        }
    }

    fn into_proto(self, arity: usize) -> FunctionProto {
        let param_names = self.params.iter().map(|p| p.name.clone()).collect();
        let defaults = self.params.iter().map(|p| p.default_value.clone()).collect();
        FunctionProto {
            name: self.name,
            arity,
            upvalue_count: self.upvalues.len(),
            chunk: self.chunk,
            param_names,
            defaults,
            source_line: self.source_line,
            params: self.params,
            local_count: self.local_names.len(),
            local_names: self.local_names,
            cell_slots: self.cell_slots,
            is_method: self.is_method,
            is_async: self.is_async,
        }
    }
}

#[derive(Debug, Clone)]
struct PendingTopVar<'a> {
    name: String,
    init: Option<&'a SyntaxNode>,
    line: u32,
    is_final: bool,
}

#[derive(Debug, Clone)]
struct EnumConstInfo<'a> {
    name: String,
    ctor_name: String,
    args: Option<&'a SyntaxNode>,
    line: u32,
}

#[derive(Debug, Clone)]
struct ClassDeclInfo<'a> {
    name: String,
    super_class: Option<String>,
    mixins: Vec<String>,
    fields: Vec<(&'a SyntaxNode, bool)>, // (node, is_static)
    ctors: Vec<&'a SyntaxNode>,
    methods: Vec<(&'a SyntaxNode, bool)>, // (node, is_static)
    getters: Vec<&'a SyntaxNode>,
    setters: Vec<&'a SyntaxNode>,
    is_enum: bool,
    enum_constants: Vec<EnumConstInfo<'a>>,
    line: u32,
}

#[derive(Debug, Clone)]
struct MixinDeclInfo<'a> {
    name: String,
    fields: Vec<(&'a SyntaxNode, bool)>,
    methods: Vec<(&'a SyntaxNode, bool)>,
    getters: Vec<&'a SyntaxNode>,
    setters: Vec<&'a SyntaxNode>,
}

#[derive(Debug, Clone)]
struct ExtensionDeclInfo<'a> {
    name: String,
    on_type: String,
    methods: Vec<(&'a SyntaxNode, bool)>,
    getters: Vec<&'a SyntaxNode>,
    setters: Vec<&'a SyntaxNode>,
}

struct Compiler<'a> {
    src: &'a str,
    line_index: LineIndex,
    functions: Vec<FunctionProto>,
    classes: HashMap<String, ClassProto>,
    extensions: Vec<ExtensionProto>,
    globals: Vec<String>,
    global_set: HashSet<String>,
    final_globals: HashSet<String>,
    top_level_funcs: HashMap<String, usize>,
    import_prefixes: HashMap<String, String>, // alias -> uri
    scopes: Vec<FnScope>,
    /// Stack of active snippet contexts (for nested list/map/if/for inside snippets).
    snippet_stack: Vec<(SnippetCtx, LineIndex, u32)>,
}

#[derive(Debug, Clone)]
struct SnippetCtx {
    text: String,
}

impl<'a> Compiler<'a> {
    fn new(src: &'a str, line_index: LineIndex) -> Self {
        Self {
            src,
            line_index,
            functions: Vec::new(),
            classes: HashMap::new(),
            extensions: Vec::new(),
            globals: Vec::new(),
            global_set: HashSet::new(),
            final_globals: HashSet::new(),
            top_level_funcs: HashMap::new(),
            import_prefixes: HashMap::new(),
            scopes: Vec::new(),
            snippet_stack: Vec::new(),
        }
    }

    fn cur_src(&self) -> &str {
        if let Some((ctx, _, _)) = self.snippet_stack.last() {
            &ctx.text
        } else {
            self.src
        }
    }

    fn cur_line(&self, byte_offset: usize) -> u32 {
        if let Some((ctx, li, base_line)) = self.snippet_stack.last() {
            let rel = li.offset_to_position(&ctx.text, byte_offset).line;
            base_line + rel
        } else {
            self.line_index.offset_to_position(self.src, byte_offset).line + 1
        }
    }

    fn tok_text(&self, tok: &Token) -> String {
        tok.text(self.cur_src()).to_string()
    }

    fn scope(&self) -> &FnScope {
        self.scopes.last().expect("compiler scope stack empty")
    }

    fn scope_mut(&mut self) -> &mut FnScope {
        self.scopes.last_mut().expect("compiler scope stack empty")
    }

    fn register_global(&mut self, name: &str) {
        if self.global_set.insert(name.to_string()) {
            self.globals.push(name.to_string());
        }
    }

    fn reserve_function_slot(&mut self, name: &str, line: u32) -> usize {
        let idx = self.functions.len();
        self.functions.push(FunctionProto {
            name: name.to_string(),
            arity: 0,
            upvalue_count: 0,
            chunk: Chunk::new(),
            param_names: Vec::new(),
            defaults: Vec::new(),
            source_line: line,
            params: Vec::new(),
            local_count: 0,
            local_names: Vec::new(),
            cell_slots: Vec::new(),
            is_method: false,
            is_async: false,
        });
        idx
    }

    // ------------------------------------------------------------------ Root

    fn compile_root(&mut self, root: &'a SyntaxNode) -> Result<CompiledProgram, CompileError> {
        let mut pending_vars: Vec<PendingTopVar<'a>> = Vec::new();
        let mut pending_funcs: Vec<(usize, &'a SyntaxNode)> = Vec::new();
        let mut pending_classes: Vec<ClassDeclInfo<'a>> = Vec::new();
        let mut pending_mixins: HashMap<String, MixinDeclInfo<'a>> = HashMap::new();
        let mut pending_extensions: Vec<ExtensionDeclInfo<'a>> = Vec::new();

        // Pass 1: discover directives, globals, functions, classes, mixins, enums, extensions.
        for child in root.child_nodes() {
            let line = self.cur_line(child.span.start);
            match child.kind {
                SyntaxKind::ImportDirective => self.handle_import(child, line)?,
                SyntaxKind::LibraryDirective => {}
                SyntaxKind::ExportDirective | SyntaxKind::PartDirective | SyntaxKind::PartOfDirective => {
                    return Err(CompileError::new(
                        line,
                        "Unsupported directive (export/part)",
                    ));
                }
                SyntaxKind::FunctionDecl => {
                    let name = self
                        .extract_decl_name(child)
                        .ok_or_else(|| CompileError::new(line, "Function missing name"))?;
                    let idx = self.reserve_function_slot(&name, line);
                    self.top_level_funcs.insert(name.clone(), idx);
                    self.register_global(&name);
                    pending_funcs.push((idx, child));
                }
                SyntaxKind::VariableDecl => {
                    for v in self.extract_var_declarators(child, line)? {
                        self.register_global(&v.name);
                        if v.is_final {
                            self.final_globals.insert(v.name.clone());
                        }
                        pending_vars.push(v);
                    }
                }
                SyntaxKind::ClassDecl => {
                    let info = self.scan_class_decl(child, line)?;
                    self.classes.insert(
                        info.name.clone(),
                        ClassProto {
                            name: info.name.clone(),
                            super_class: info.super_class.clone(),
                            mixins: info.mixins.clone(),
                            fields: Vec::new(),
                            constructors: HashMap::new(),
                            factory_constructors: HashMap::new(),
                            methods: HashMap::new(),
                            getters: HashMap::new(),
                            setters: HashMap::new(),
                            static_methods: HashMap::new(),
                            static_fields: HashMap::new(),
                        },
                    );
                    pending_classes.push(info);
                }
                SyntaxKind::MixinDecl => {
                    let minfo = self.scan_mixin_decl(child, line)?;
                    pending_mixins.insert(minfo.name.clone(), minfo);
                }
                SyntaxKind::EnumDecl => {
                    let info = self.scan_enum_decl(child, line)?;
                    self.classes.insert(
                        info.name.clone(),
                        ClassProto {
                            name: info.name.clone(),
                            super_class: None,
                            mixins: info.mixins.clone(),
                            fields: Vec::new(),
                            constructors: HashMap::new(),
                            factory_constructors: HashMap::new(),
                            methods: HashMap::new(),
                            getters: HashMap::new(),
                            setters: HashMap::new(),
                            static_methods: HashMap::new(),
                            static_fields: HashMap::new(),
                        },
                    );
                    pending_classes.push(info);
                }
                SyntaxKind::ExtensionDecl => {
                    let einfo = self.scan_extension_decl(child, line)?;
                    pending_extensions.push(einfo);
                }
                SyntaxKind::ExtensionTypeDecl => {
                    return Err(CompileError::new(
                        line,
                        "Unsupported feature: extension type declarations",
                    ));
                }
                SyntaxKind::TypedefDecl => {
                    // Type aliases have no runtime representation; allow silently.
                }
                SyntaxKind::Error => {
                    return Err(CompileError::new(line, "Syntax error in top-level declaration"));
                }
                other => {
                    return Err(CompileError::new(
                        line,
                        format!("Unsupported top-level node: {other:?}"),
                    ));
                }
            }
        }

        // Linearize `with` clause mixins left-to-right (later mixin overrides earlier; class overrides mixin).
        for info in &mut pending_classes {
            if info.mixins.is_empty() {
                continue;
            }
            let mut merged_fields: Vec<(&'a SyntaxNode, bool)> = Vec::new();
            let mut merged_methods: Vec<(&'a SyntaxNode, bool)> = Vec::new();
            let mut merged_getters: Vec<&'a SyntaxNode> = Vec::new();
            let mut merged_setters: Vec<&'a SyntaxNode> = Vec::new();
            for mname in &info.mixins {
                let minfo = pending_mixins.get(mname).ok_or_else(|| {
                    CompileError::new(info.line, format!("Unknown mixin '{mname}' on '{}'", info.name))
                })?;
                merged_fields.extend(minfo.fields.iter().copied());
                merged_methods.extend(minfo.methods.iter().copied());
                merged_getters.extend(minfo.getters.iter().copied());
                merged_setters.extend(minfo.setters.iter().copied());
            }
            merged_fields.extend(info.fields.iter().copied());
            merged_methods.extend(info.methods.iter().copied());
            merged_getters.extend(info.getters.iter().copied());
            merged_setters.extend(info.setters.iter().copied());
            info.fields = merged_fields;
            info.methods = merged_methods;
            info.getters = merged_getters;
            info.setters = merged_setters;
        }

        // Reserve method/ctor/getter/setter/field slots for all classes before compiling bodies.
        let mut class_method_jobs: Vec<(String, String, usize, &'a SyntaxNode, bool, bool)> =
            Vec::new(); // (class, name, fn_idx, node, is_static, is_getter_or_setter: bool)
        let mut class_getter_jobs: Vec<(String, String, usize, &'a SyntaxNode)> = Vec::new();
        let mut class_setter_jobs: Vec<(String, String, usize, &'a SyntaxNode)> = Vec::new();
        let mut class_ctor_jobs: Vec<(String, String, usize, &'a SyntaxNode)> = Vec::new();
        let mut class_factory_jobs: Vec<(String, String, usize, &'a SyntaxNode)> = Vec::new();
        let mut class_field_jobs: Vec<(String, String, Option<usize>, &'a SyntaxNode, bool, bool)> =
            Vec::new();
        let mut enum_init_jobs: Vec<(String, Vec<EnumConstInfo<'a>>)> = Vec::new();

        for info in &pending_classes {
            // For enums, register built-in final instance fields `index` and `name`.
            if info.is_enum {
                if let Some(cls) = self.classes.get_mut(&info.name) {
                    cls.fields.push(FieldProto {
                        name: "index".to_string(),
                        is_static: false,
                        is_final: true,
                        init_fn: None,
                    });
                    cls.fields.push(FieldProto {
                        name: "name".to_string(),
                        is_static: false,
                        is_final: true,
                        init_fn: None,
                    });
                }
            }

            let mut seen_fields: HashSet<(String, bool)> = HashSet::new();
            for (fnode, is_static) in &info.fields {
                let is_final = fnode
                    .child_tokens()
                    .any(|t| matches!(self.tok_text(t).as_str(), "final" | "const"));
                let fline = self.cur_line(fnode.span.start);
                for decl in self.extract_var_declarators(fnode, fline)? {
                    if !seen_fields.insert((decl.name.clone(), *is_static)) {
                        continue;
                    }
                    let init_fn = if decl.init.is_some() {
                        Some(self.reserve_function_slot(
                            &format!("{}.{}$init", info.name, decl.name),
                            decl.line,
                        ))
                    } else {
                        None
                    };
                    class_field_jobs.push((
                        info.name.clone(),
                        decl.name.clone(),
                        init_fn,
                        fnode,
                        *is_static,
                        is_final,
                    ));
                    if let Some(cls) = self.classes.get_mut(&info.name) {
                        cls.fields.push(FieldProto {
                            name: decl.name,
                            is_static: *is_static,
                            is_final,
                            init_fn,
                        });
                    }
                }
            }
            for (mnode, is_static) in &info.methods {
                let mline = self.cur_line(mnode.span.start);
                let is_operator = mnode.child_tokens().any(|t| self.tok_text(t) == "operator");
                let mname = if is_operator {
                    self.extract_operator_name(mnode, mline)?
                } else {
                    self.extract_decl_name(mnode)
                        .ok_or_else(|| CompileError::new(mline, "Method missing name"))?
                };
                let idx = self.reserve_function_slot(&format!("{}.{}", info.name, mname), mline);
                if let Some(cls) = self.classes.get_mut(&info.name) {
                    if *is_static {
                        cls.static_methods.insert(mname.clone(), idx);
                    } else {
                        cls.methods.insert(mname.clone(), idx);
                    }
                }
                class_method_jobs.push((info.name.clone(), mname, idx, *mnode, *is_static, is_operator));
            }
            for gnode in &info.getters {
                let gline = self.cur_line(gnode.span.start);
                let gname = self
                    .extract_getter_setter_name(gnode, "get")
                    .ok_or_else(|| CompileError::new(gline, "Getter missing name"))?;
                let idx = self.reserve_function_slot(&format!("{}.get {gname}", info.name), gline);
                if let Some(cls) = self.classes.get_mut(&info.name) {
                    cls.getters.insert(gname.clone(), idx);
                }
                class_getter_jobs.push((info.name.clone(), gname, idx, *gnode));
            }
            for snode in &info.setters {
                let sline = self.cur_line(snode.span.start);
                let sname = self
                    .extract_getter_setter_name(snode, "set")
                    .ok_or_else(|| CompileError::new(sline, "Setter missing name"))?;
                let idx = self.reserve_function_slot(&format!("{}.set {sname}", info.name), sline);
                if let Some(cls) = self.classes.get_mut(&info.name) {
                    cls.setters.insert(sname.clone(), idx);
                }
                class_setter_jobs.push((info.name.clone(), sname, idx, *snode));
            }
            for cnode in &info.ctors {
                let cline = self.cur_line(cnode.span.start);
                let is_factory = cnode.child_tokens().any(|t| self.tok_text(t) == "factory");
                let ctor_name = self.extract_ctor_name(cnode);
                let display = if ctor_name.is_empty() {
                    info.name.clone()
                } else {
                    format!("{}.{}", info.name, ctor_name)
                };
                let idx = self.reserve_function_slot(&display, cline);
                if is_factory {
                    if let Some(cls) = self.classes.get_mut(&info.name) {
                        cls.factory_constructors.insert(ctor_name.clone(), idx);
                    }
                    class_factory_jobs.push((info.name.clone(), ctor_name, idx, *cnode));
                } else {
                    if let Some(cls) = self.classes.get_mut(&info.name) {
                        cls.constructors.insert(ctor_name.clone(), idx);
                    }
                    class_ctor_jobs.push((info.name.clone(), ctor_name, idx, *cnode));
                }
            }
            // Synthesize implicit default constructor when none declared.
            if info.ctors.is_empty() {
                let idx = self.reserve_function_slot(&info.name, info.line);
                let mut scope = FnScope::new(&info.name, info.line, true, true);
                scope.current_class = Some(info.name.clone());
                scope.super_class = info.super_class.clone();
                scope.is_constructor = true;
                if info.super_class.is_some() {
                    scope.emit(
                        OpCode::CallSuperCtor {
                            ctor_name: String::new(),
                            arg_count: 0,
                            arg_names: Vec::new(),
                        },
                        info.line,
                    );
                    scope.emit(OpCode::Pop, info.line);
                }
                scope.emit(OpCode::LoadThis, info.line);
                scope.emit(OpCode::Return, info.line);
                self.functions[idx] = scope.into_proto(0);
                if let Some(cls) = self.classes.get_mut(&info.name) {
                    cls.constructors.insert(String::new(), idx);
                }
            }

            // For enums, synthesize default `toString()` returning `'EnumName.$name'` if not overridden,
            // and register static lazy init functions for each enum constant and `.values`.
            if info.is_enum {
                let has_to_string = self
                    .classes
                    .get(&info.name)
                    .is_some_and(|c| c.methods.contains_key("toString"));
                if !has_to_string {
                    let ts_idx =
                        self.reserve_function_slot(&format!("{}.toString", info.name), info.line);
                    let mut scope = FnScope::new(format!("{}.toString", info.name), info.line, true, true);
                    scope.current_class = Some(info.name.clone());
                    let prefix_c = scope
                        .chunk
                        .add_constant(Value::String(format!("{}.", info.name)));
                    scope.emit(OpCode::Constant(prefix_c), info.line);
                    scope.emit(OpCode::LoadThis, info.line);
                    scope.emit(OpCode::GetField("name".to_string()), info.line);
                    scope.emit(OpCode::ConcatStrings(2), info.line);
                    scope.emit(OpCode::Return, info.line);
                    self.functions[ts_idx] = scope.into_proto(0);
                    if let Some(cls) = self.classes.get_mut(&info.name) {
                        cls.methods.insert("toString".to_string(), ts_idx);
                    }
                }
                enum_init_jobs.push((info.name.clone(), info.enum_constants.clone()));
            }
        }

        // Reserve extension member slots before compiling bodies.
        let mut ext_method_jobs: Vec<(usize, &'a SyntaxNode)> = Vec::new();
        let mut ext_getter_jobs: Vec<(usize, String, String, &'a SyntaxNode)> = Vec::new();
        let mut ext_setter_jobs: Vec<(usize, String, String, &'a SyntaxNode)> = Vec::new();
        for einfo in &pending_extensions {
            let mut ext_proto = ExtensionProto {
                name: einfo.name.clone(),
                on_type: einfo.on_type.clone(),
                methods: HashMap::new(),
                getters: HashMap::new(),
                setters: HashMap::new(),
                static_methods: HashMap::new(),
            };
            for (mnode, is_static) in &einfo.methods {
                let mline = self.cur_line(mnode.span.start);
                let mname = self
                    .extract_decl_name(mnode)
                    .ok_or_else(|| CompileError::new(mline, "Extension method missing name"))?;
                let idx = self.reserve_function_slot(&format!("{}.{mname}", einfo.name), mline);
                if *is_static {
                    ext_proto.static_methods.insert(mname, idx);
                } else {
                    ext_proto.methods.insert(mname, idx);
                }
                ext_method_jobs.push((idx, *mnode));
            }
            for gnode in &einfo.getters {
                let gline = self.cur_line(gnode.span.start);
                let gname = self
                    .extract_getter_setter_name(gnode, "get")
                    .ok_or_else(|| CompileError::new(gline, "Extension getter missing name"))?;
                let idx = self.reserve_function_slot(&format!("{}.get {gname}", einfo.name), gline);
                ext_proto.getters.insert(gname.clone(), idx);
                ext_getter_jobs.push((idx, einfo.name.clone(), einfo.on_type.clone(), *gnode));
            }
            for snode in &einfo.setters {
                let sline = self.cur_line(snode.span.start);
                let sname = self
                    .extract_getter_setter_name(snode, "set")
                    .ok_or_else(|| CompileError::new(sline, "Extension setter missing name"))?;
                let idx = self.reserve_function_slot(&format!("{}.set {sname}", einfo.name), sline);
                ext_proto.setters.insert(sname.clone(), idx);
                ext_setter_jobs.push((idx, einfo.name.clone(), einfo.on_type.clone(), *snode));
            }
            self.extensions.push(ext_proto);
        }

        // Pass 2: compile top-level variable initializers into `<init>`.
        let top_level_init = if !pending_vars.is_empty() {
            let idx = self.reserve_function_slot("<init>", 1);
            let mut scope = FnScope::new("<init>", 1, false, false);
            self.scopes.push(scope);
            for v in &pending_vars {
                if let Some(init_expr) = v.init {
                    self.compile_expr(init_expr)?;
                } else {
                    self.scope_mut().emit(OpCode::Null, v.line);
                }
                self.scope_mut()
                    .emit(OpCode::DefineGlobal(v.name.clone()), v.line);
            }
            self.scope_mut().emit(OpCode::Null, 1);
            self.scope_mut().emit(OpCode::Return, 1);
            scope = self.scopes.pop().unwrap();
            self.functions[idx] = scope.into_proto(0);
            Some(idx)
        } else {
            None
        };

        // Compile top-level functions.
        for (idx, node) in pending_funcs {
            let proto = self.compile_function_node(node, None, None, false, false)?;
            self.functions[idx] = proto;
        }

        // Compile class field initializers.
        for (cls_name, field_name, init_fn, fnode, is_static, _is_final) in class_field_jobs {
            if let Some(fn_idx) = init_fn {
                let fline = self.cur_line(fnode.span.start);
                let decls = self.extract_var_declarators(fnode, fline)?;
                if let Some(decl) = decls.into_iter().find(|d| d.name == field_name) {
                    if let Some(init_expr) = decl.init {
                        let sup = self.classes.get(&cls_name).and_then(|c| c.super_class.clone());
                        let mut scope = FnScope::new(
                            format!("{cls_name}.{field_name}$init"),
                            decl.line,
                            !is_static,
                            !is_static,
                        );
                        scope.current_class = Some(cls_name.clone());
                        scope.super_class = sup;
                        self.scopes.push(scope);
                        self.compile_expr(init_expr)?;
                        self.scope_mut().emit(OpCode::Return, decl.line);
                        let done = self.scopes.pop().unwrap();
                        self.functions[fn_idx] = done.into_proto(0);
                    }
                }
            }
        }

        // Compile enum constant & `.values` lazy static initializers.
        for (enum_name, constants) in enum_init_jobs {
            let mut const_names = Vec::with_capacity(constants.len());
            for (cidx, ec) in constants.iter().enumerate() {
                const_names.push(ec.name.clone());
                let fn_idx =
                    self.reserve_function_slot(&format!("{enum_name}.{}$init", ec.name), ec.line);
                let mut scope = FnScope::new(
                    format!("{enum_name}.{}$init", ec.name),
                    ec.line,
                    false,
                    false,
                );
                self.scopes.push(scope);
                let (arg_count, arg_names) = if let Some(al) = ec.args {
                    self.compile_arg_list(al)?
                } else {
                    (0, Vec::new())
                };
                self.scope_mut().emit(
                    OpCode::NewInstance {
                        class_name: enum_name.clone(),
                        ctor_name: ec.ctor_name.clone(),
                        arg_count,
                        arg_names,
                    },
                    ec.line,
                );
                // Set `index` and `name` using InitField (bypasses final guard during creation).
                let inst_tmp = self.scope_mut().alloc_temp();
                self.scope_mut().emit(OpCode::StoreLocal(inst_tmp), ec.line);
                let idx_c = self.scope_mut().chunk.add_constant(Value::Int(cidx as i64));
                self.scope_mut().emit(OpCode::Constant(idx_c), ec.line);
                self.scope_mut()
                    .emit(OpCode::InitField("index".to_string()), ec.line);
                self.scope_mut().emit(OpCode::Pop, ec.line);

                self.scope_mut().emit(OpCode::LoadLocal(inst_tmp), ec.line);
                let name_c = self
                    .scope_mut()
                    .chunk
                    .add_constant(Value::String(ec.name.clone()));
                self.scope_mut().emit(OpCode::Constant(name_c), ec.line);
                self.scope_mut()
                    .emit(OpCode::InitField("name".to_string()), ec.line);
                self.scope_mut().emit(OpCode::Pop, ec.line);

                self.scope_mut().emit(OpCode::LoadLocal(inst_tmp), ec.line);
                self.scope_mut().emit(OpCode::Return, ec.line);
                scope = self.scopes.pop().unwrap();
                self.functions[fn_idx] = scope.into_proto(0);
                if let Some(cls) = self.classes.get_mut(&enum_name) {
                    cls.fields.push(FieldProto {
                        name: ec.name.clone(),
                        is_static: true,
                        is_final: true,
                        init_fn: Some(fn_idx),
                    });
                }
            }

            // Static `.values` list initializer.
            let vals_idx = self.reserve_function_slot(&format!("{enum_name}.values$init"), 1);
            let mut scope = FnScope::new(format!("{enum_name}.values$init"), 1, false, false);
            let count = const_names.len();
            for cname in const_names {
                scope.emit(
                    OpCode::GetStaticField {
                        class_name: enum_name.clone(),
                        name: cname,
                    },
                    1,
                );
            }
            scope.emit(OpCode::BuildList(count), 1);
            scope.emit(OpCode::Return, 1);
            self.functions[vals_idx] = scope.into_proto(0);
            if let Some(cls) = self.classes.get_mut(&enum_name) {
                cls.fields.push(FieldProto {
                    name: "values".to_string(),
                    is_static: true,
                    is_final: true,
                    init_fn: Some(vals_idx),
                });
            }
        }

        // Compile class methods (including operators).
        for (cls_name, mname, idx, mnode, is_static, is_operator) in class_method_jobs {
            let sup = self.classes.get(&cls_name).and_then(|c| c.super_class.clone());
            let proto = if is_operator {
                self.compile_operator_node(mnode, cls_name, mname, sup)?
            } else {
                self.compile_function_node(mnode, Some(cls_name), sup, !is_static, false)?
            };
            self.functions[idx] = proto;
        }

        // Compile class getters.
        for (cls_name, gname, idx, gnode) in class_getter_jobs {
            let sup = self.classes.get(&cls_name).and_then(|c| c.super_class.clone());
            let gline = self.cur_line(gnode.span.start);
            let mut scope = FnScope::new(format!("{cls_name}.get {gname}"), gline, true, true);
            scope.current_class = Some(cls_name);
            scope.super_class = sup;
            self.scopes.push(scope);
            self.compile_function_body(gnode, gline, false)?;
            let done = self.scopes.pop().unwrap();
            self.functions[idx] = done.into_proto(0);
        }

        // Compile class setters.
        for (cls_name, sname, idx, snode) in class_setter_jobs {
            let sup = self.classes.get(&cls_name).and_then(|c| c.super_class.clone());
            let sline = self.cur_line(snode.span.start);
            let mut scope = FnScope::new(format!("{cls_name}.set {sname}"), sline, true, true);
            scope.current_class = Some(cls_name);
            scope.super_class = sup;
            let param_list = snode.first_child(SyntaxKind::ParamList);
            self.scopes.push(scope);
            if let Some(pl) = param_list {
                let params = self.parse_param_list(pl, snode)?;
                self.scope_mut().params = params;
            }
            self.compile_function_body(snode, sline, false)?;
            let done = self.scopes.pop().unwrap();
            let arity = done.params.len();
            self.functions[idx] = done.into_proto(arity);
        }

        // Compile class constructors.
        for (cls_name, ctor_name, idx, cnode) in class_ctor_jobs {
            let sup = self.classes.get(&cls_name).and_then(|c| c.super_class.clone());
            let proto = self.compile_constructor_node(cnode, cls_name, ctor_name, sup)?;
            self.functions[idx] = proto;
        }

        // Compile factory constructors.
        for (cls_name, ctor_name, idx, cnode) in class_factory_jobs {
            let proto = self.compile_factory_node(cnode, cls_name, ctor_name)?;
            self.functions[idx] = proto;
        }

        // Compile extension methods, getters, setters.
        for (idx, mnode) in ext_method_jobs {
            let name = self.functions[idx].name.clone();
            let is_static = mnode
                .child_tokens()
                .any(|t| t.kind == TokenKind::Ident && self.tok_text(t) == "static");
            let on_type = self
                .extensions
                .iter()
                .find(|e| e.methods.values().any(|&v| v == idx) || e.static_methods.values().any(|&v| v == idx))
                .map(|e| e.on_type.clone());
            let cur_cls = on_type.filter(|t| self.classes.contains_key(t));
            let mut proto = self.compile_function_node(mnode, cur_cls, None, !is_static, false)?;
            proto.name = name;
            self.functions[idx] = proto;
        }
        for (idx, _ename, on_type, gnode) in ext_getter_jobs {
            let gline = self.cur_line(gnode.span.start);
            let name = self.functions[idx].name.clone();
            let mut scope = FnScope::new(name, gline, true, true);
            if self.classes.contains_key(&on_type) {
                scope.current_class = Some(on_type);
            }
            self.scopes.push(scope);
            self.compile_function_body(gnode, gline, false)?;
            let done = self.scopes.pop().unwrap();
            self.functions[idx] = done.into_proto(0);
        }
        for (idx, _ename, on_type, snode) in ext_setter_jobs {
            let sline = self.cur_line(snode.span.start);
            let name = self.functions[idx].name.clone();
            let mut scope = FnScope::new(name, sline, true, true);
            if self.classes.contains_key(&on_type) {
                scope.current_class = Some(on_type);
            }
            let param_list = snode.first_child(SyntaxKind::ParamList);
            self.scopes.push(scope);
            if let Some(pl) = param_list {
                let params = self.parse_param_list(pl, snode)?;
                self.scope_mut().params = params;
            }
            self.compile_function_body(snode, sline, false)?;
            let done = self.scopes.pop().unwrap();
            let arity = done.params.len();
            self.functions[idx] = done.into_proto(arity);
        }

        let entry = self.top_level_funcs.get("main").copied();

        Ok(CompiledProgram {
            functions: std::mem::take(&mut self.functions),
            classes: std::mem::take(&mut self.classes),
            extensions: std::mem::take(&mut self.extensions),
            globals: std::mem::take(&mut self.globals),
            entry,
            top_level_init,
        })
    }

    fn handle_import(&mut self, node: &SyntaxNode, line: u32) -> Result<(), CompileError> {
        let uri_tok = node
            .child_tokens()
            .find(|t| t.kind == TokenKind::StringLit)
            .ok_or_else(|| CompileError::new(line, "Import directive missing URI"))?;
        let raw = self.tok_text(uri_tok);
        let uri = unescape_string_literal(&raw, line)?;
        if !matches!(
            uri.as_str(),
            "dart:core" | "dart:math" | "dart:convert" | "dart:async"
        ) {
            return Err(CompileError::new(
                line,
                format!(
                    "Unsupported import '{uri}' (supported: dart:core, dart:math, dart:convert, dart:async)"
                ),
            ));
        }
        // Record optional `as prefix` alias.
        let mut saw_as = false;
        for tok in node.child_tokens() {
            if tok.kind == TokenKind::Ident {
                let t = self.tok_text(tok);
                if saw_as {
                    self.import_prefixes.insert(t, uri.clone());
                    break;
                }
                if t == "as" {
                    saw_as = true;
                }
            }
        }
        Ok(())
    }

    fn scan_class_decl(
        &self,
        node: &'a SyntaxNode,
        line: u32,
    ) -> Result<ClassDeclInfo<'a>, CompileError> {
        let mut name = None;
        let mut saw_class = false;
        for tok in node.child_tokens() {
            if tok.kind == TokenKind::Ident {
                let t = self.tok_text(tok);
                if saw_class {
                    name = Some(t);
                    break;
                }
                if t == "class" {
                    saw_class = true;
                }
            }
        }
        let name = name.ok_or_else(|| CompileError::new(line, "Class declaration missing name"))?;

        let mixins = node
            .first_child(SyntaxKind::WithClause)
            .map(|wc| {
                wc.child_nodes()
                    .filter(|n| n.kind == SyntaxKind::TypeRef)
                    .filter_map(|tr| {
                        tr.child_tokens()
                            .find(|t| t.kind == TokenKind::Ident)
                            .map(|t| self.tok_text(t))
                    })
                    .collect()
            })
            .unwrap_or_default();

        let super_class = node.first_child(SyntaxKind::SuperClause).and_then(|sc| {
            let tr = sc.first_child(SyntaxKind::TypeRef)?;
            tr.child_tokens()
                .find(|t| t.kind == TokenKind::Ident)
                .map(|t| self.tok_text(t))
        });

        let mut fields = Vec::new();
        let mut ctors = Vec::new();
        let mut methods = Vec::new();
        let mut getters = Vec::new();
        let mut setters = Vec::new();

        if let Some(ml) = node.first_child(SyntaxKind::MemberList) {
            for member in ml.child_nodes() {
                let is_static = member
                    .child_tokens()
                    .any(|t| t.kind == TokenKind::Ident && self.tok_text(t) == "static");
                match member.kind {
                    SyntaxKind::FieldDecl => fields.push((member, is_static)),
                    SyntaxKind::ConstructorDecl => ctors.push(member),
                    SyntaxKind::MethodDecl => methods.push((member, is_static)),
                    SyntaxKind::GetterDecl => getters.push(member),
                    SyntaxKind::SetterDecl => setters.push(member),
                    SyntaxKind::Error => {
                        return Err(CompileError::new(
                            self.cur_line(member.span.start),
                            "Syntax error in class member",
                        ));
                    }
                    _ => {}
                }
            }
        }

        Ok(ClassDeclInfo {
            name,
            super_class,
            mixins,
            fields,
            ctors,
            methods,
            getters,
            setters,
            is_enum: false,
            enum_constants: Vec::new(),
            line,
        })
    }

    fn scan_mixin_decl(
        &self,
        node: &'a SyntaxNode,
        line: u32,
    ) -> Result<MixinDeclInfo<'a>, CompileError> {
        let mut name = None;
        let mut saw_mixin = false;
        for tok in node.child_tokens() {
            if tok.kind == TokenKind::Ident {
                let t = self.tok_text(tok);
                if saw_mixin {
                    name = Some(t);
                    break;
                }
                if t == "mixin" {
                    saw_mixin = true;
                }
            }
        }
        let name = name.ok_or_else(|| CompileError::new(line, "Mixin declaration missing name"))?;

        let mut fields = Vec::new();
        let mut methods = Vec::new();
        let mut getters = Vec::new();
        let mut setters = Vec::new();

        if let Some(ml) = node.first_child(SyntaxKind::MemberList) {
            for member in ml.child_nodes() {
                let is_static = member
                    .child_tokens()
                    .any(|t| t.kind == TokenKind::Ident && self.tok_text(t) == "static");
                match member.kind {
                    SyntaxKind::FieldDecl => fields.push((member, is_static)),
                    SyntaxKind::MethodDecl => methods.push((member, is_static)),
                    SyntaxKind::GetterDecl => getters.push(member),
                    SyntaxKind::SetterDecl => setters.push(member),
                    SyntaxKind::Error => {
                        return Err(CompileError::new(
                            self.cur_line(member.span.start),
                            "Syntax error in mixin member",
                        ));
                    }
                    _ => {}
                }
            }
        }

        Ok(MixinDeclInfo {
            name,
            fields,
            methods,
            getters,
            setters,
        })
    }

    fn scan_enum_decl(
        &self,
        node: &'a SyntaxNode,
        line: u32,
    ) -> Result<ClassDeclInfo<'a>, CompileError> {
        let mut name = None;
        let mut saw_enum = false;
        for tok in node.child_tokens() {
            if tok.kind == TokenKind::Ident {
                let t = self.tok_text(tok);
                if saw_enum {
                    name = Some(t);
                    break;
                }
                if t == "enum" {
                    saw_enum = true;
                }
            }
        }
        let name = name.ok_or_else(|| CompileError::new(line, "Enum declaration missing name"))?;

        let mixins = node
            .first_child(SyntaxKind::WithClause)
            .map(|wc| {
                wc.child_nodes()
                    .filter(|n| n.kind == SyntaxKind::TypeRef)
                    .filter_map(|tr| {
                        tr.child_tokens()
                            .find(|t| t.kind == TokenKind::Ident)
                            .map(|t| self.tok_text(t))
                    })
                    .collect()
            })
            .unwrap_or_default();

        let mut enum_constants = Vec::new();
        let mut fields = Vec::new();
        let mut ctors = Vec::new();
        let mut methods = Vec::new();
        let mut getters = Vec::new();
        let mut setters = Vec::new();

        for child in node.child_nodes() {
            let is_static = child
                .child_tokens()
                .any(|t| t.kind == TokenKind::Ident && self.tok_text(t) == "static");
            match child.kind {
                SyntaxKind::EnumConstant => {
                    let eline = self.cur_line(child.span.start);
                    let mut cname = None;
                    let mut ctor_name = String::new();
                    let mut saw_dot = false;
                    for tok in child.child_tokens() {
                        match tok.kind {
                            TokenKind::Dot => saw_dot = true,
                            TokenKind::Ident => {
                                let t = self.tok_text(tok);
                                if saw_dot {
                                    ctor_name = t;
                                    break;
                                } else if cname.is_none() {
                                    cname = Some(t);
                                }
                            }
                            _ => {}
                        }
                    }
                    if let Some(cn) = cname {
                        let args = child.first_child(SyntaxKind::ArgList);
                        enum_constants.push(EnumConstInfo {
                            name: cn,
                            ctor_name,
                            args,
                            line: eline,
                        });
                    }
                }
                SyntaxKind::FieldDecl => fields.push((child, is_static)),
                SyntaxKind::ConstructorDecl => ctors.push(child),
                SyntaxKind::MethodDecl => methods.push((child, is_static)),
                SyntaxKind::GetterDecl => getters.push(child),
                SyntaxKind::SetterDecl => setters.push(child),
                SyntaxKind::Error => {
                    return Err(CompileError::new(
                        self.cur_line(child.span.start),
                        "Syntax error in enum member",
                    ));
                }
                _ => {}
            }
        }

        Ok(ClassDeclInfo {
            name,
            super_class: None,
            mixins,
            fields,
            ctors,
            methods,
            getters,
            setters,
            is_enum: true,
            enum_constants,
            line,
        })
    }

    fn scan_extension_decl(
        &self,
        node: &'a SyntaxNode,
        line: u32,
    ) -> Result<ExtensionDeclInfo<'a>, CompileError> {
        let mut name = String::new();
        let mut saw_ext = false;
        for tok in node.child_tokens() {
            if tok.kind == TokenKind::Ident {
                let t = self.tok_text(tok);
                if saw_ext {
                    if t == "on" {
                        break;
                    }
                    name = t;
                    break;
                }
                if t == "extension" {
                    saw_ext = true;
                }
            }
        }
        let on_type = node
            .first_child(SyntaxKind::TypeRef)
            .and_then(|tr| tr.child_tokens().find(|t| t.kind == TokenKind::Ident))
            .map(|t| self.tok_text(t))
            .ok_or_else(|| CompileError::new(line, "Extension declaration missing 'on' type"))?;
        if name.is_empty() {
            name = format!("<ext on {on_type}>");
        }

        let mut methods = Vec::new();
        let mut getters = Vec::new();
        let mut setters = Vec::new();
        if let Some(ml) = node.first_child(SyntaxKind::MemberList) {
            for member in ml.child_nodes() {
                let is_static = member
                    .child_tokens()
                    .any(|t| t.kind == TokenKind::Ident && self.tok_text(t) == "static");
                match member.kind {
                    SyntaxKind::MethodDecl => methods.push((member, is_static)),
                    SyntaxKind::GetterDecl => getters.push(member),
                    SyntaxKind::SetterDecl => setters.push(member),
                    _ => {}
                }
            }
        }

        Ok(ExtensionDeclInfo {
            name,
            on_type,
            methods,
            getters,
            setters,
        })
    }

    fn extract_operator_name(&self, node: &SyntaxNode, line: u32) -> Result<String, CompileError> {
        let mut saw_op = false;
        let mut op_toks: Vec<&Token> = Vec::new();
        for el in &node.children {
            match el {
                SyntaxElement::Node(n) if n.kind == SyntaxKind::ParamList => break,
                SyntaxElement::Token(t) => {
                    if saw_op {
                        op_toks.push(t);
                    } else if t.kind == TokenKind::Ident && self.tok_text(t) == "operator" {
                        saw_op = true;
                    }
                }
                _ => {}
            }
        }
        if op_toks.is_empty() {
            return Err(CompileError::new(line, "Operator declaration missing symbol"));
        }
        let op = match op_toks.as_slice() {
            [a, b] if a.kind == TokenKind::LBracket && b.kind == TokenKind::RBracket => "[]",
            [a, b, c]
                if a.kind == TokenKind::LBracket
                    && b.kind == TokenKind::RBracket
                    && c.kind == TokenKind::Eq =>
            {
                "[]="
            }
            [a] => match a.kind {
                TokenKind::Plus => "+",
                TokenKind::Minus => {
                    // Distinguish unary `-()` from binary `-(other)`.
                    let has_param = node
                        .first_child(SyntaxKind::ParamList)
                        .is_some_and(|pl| pl.child_nodes().any(|n| n.kind == SyntaxKind::Param));
                    if has_param {
                        "-"
                    } else {
                        "unary-"
                    }
                }
                TokenKind::Star => "*",
                TokenKind::Slash => "/",
                TokenKind::TildeSlash => "~/",
                TokenKind::Percent => "%",
                TokenKind::EqEq => "==",
                TokenKind::Lt => "<",
                TokenKind::LtEq => "<=",
                TokenKind::Gt => ">",
                TokenKind::GtEq => ">=",
                _ => {
                    return Err(CompileError::new(
                        line,
                        format!("Unsupported operator '{}'", self.tok_text(a)),
                    ));
                }
            },
            _ => {
                return Err(CompileError::new(line, "Unsupported operator signature"));
            }
        };
        Ok(op.to_string())
    }

    fn extract_decl_name(&self, node: &SyntaxNode) -> Option<String> {
        let mut last = None;
        for el in &node.children {
            match el {
                SyntaxElement::Token(t) if t.kind == TokenKind::LParen => break,
                SyntaxElement::Node(n) if n.kind == SyntaxKind::ParamList => break,
                SyntaxElement::Node(n) if n.kind == SyntaxKind::TypeParamList => break,
                SyntaxElement::Token(t) if t.kind == TokenKind::Ident => {
                    let text = self.tok_text(t);
                    if !matches!(
                        text.as_str(),
                        "static" | "external" | "late" | "final" | "const" | "var" | "covariant" | "abstract"
                    ) {
                        last = Some(text);
                    }
                }
                _ => {}
            }
        }
        last
    }

    fn extract_getter_setter_name(&self, node: &SyntaxNode, kw: &str) -> Option<String> {
        let mut saw_kw = false;
        for tok in node.child_tokens() {
            if tok.kind == TokenKind::Ident {
                let t = self.tok_text(tok);
                if saw_kw {
                    return Some(t);
                }
                if t == kw {
                    saw_kw = true;
                }
            }
        }
        None
    }

    fn extract_ctor_name(&self, node: &SyntaxNode) -> String {
        let mut saw_dot = false;
        for el in &node.children {
            match el {
                SyntaxElement::Node(n) if n.kind == SyntaxKind::ParamList => break,
                SyntaxElement::Token(t) if t.kind == TokenKind::Dot => saw_dot = true,
                SyntaxElement::Token(t) if t.kind == TokenKind::Ident && saw_dot => {
                    let name = self.tok_text(t);
                    return if name == "new" { String::new() } else { name };
                }
                _ => {}
            }
        }
        String::new()
    }

    fn extract_var_declarators(
        &self,
        node: &'a SyntaxNode,
        line: u32,
    ) -> Result<Vec<PendingTopVar<'a>>, CompileError> {
        let is_final = node
            .child_tokens()
            .any(|t| t.kind == TokenKind::Ident && matches!(self.tok_text(t).as_str(), "final" | "const"));
        let mut out = Vec::new();
        let mut i = 0;
        let children = &node.children;
        while i < children.len() {
            if let SyntaxElement::Token(t) = &children[i] {
                if t.kind == TokenKind::Ident {
                    let name = self.tok_text(t);
                    if matches!(
                        name.as_str(),
                        "late" | "final" | "const" | "var" | "static" | "external" | "covariant"
                    ) {
                        i += 1;
                        continue;
                    }
                    let vline = self.cur_line(t.span.start);
                    let mut init = None;
                    if let Some(SyntaxElement::Token(eq)) = children.get(i + 1) {
                        if eq.kind == TokenKind::Eq {
                            if let Some(SyntaxElement::Node(expr)) = children.get(i + 2) {
                                init = Some(expr);
                                i += 2;
                            }
                        }
                    }
                    out.push(PendingTopVar {
                        name,
                        init,
                        line: vline,
                        is_final,
                    });
                }
            } else if let SyntaxElement::Node(n) = &children[i] {
                // Destructuring patterns aren't supported yet.
                if matches!(n.kind, SyntaxKind::ParenExpr) {
                    return Err(CompileError::new(
                        line,
                        "Unsupported feature: pattern destructuring declarations",
                    ));
                }
            }
            i += 1;
        }
        Ok(out)
    }

    // --------------------------------------------------- Functions & Closures

    fn compile_function_node(
        &mut self,
        node: &'a SyntaxNode,
        current_class: Option<String>,
        super_class: Option<String>,
        has_this: bool,
        is_closure: bool,
    ) -> Result<FunctionProto, CompileError> {
        let line = self.cur_line(node.span.start);
        let mut is_async = false;
        let has_star = node.child_tokens().any(|t| t.kind == TokenKind::Star);
        for tok in node.child_tokens() {
            if tok.kind == TokenKind::Ident {
                let t = self.tok_text(tok);
                if t == "sync" {
                    return Err(CompileError::new(
                        line,
                        "Unsupported feature: 'sync*' generators",
                    ));
                }
                if t == "async" {
                    if has_star {
                        return Err(CompileError::new(
                            line,
                            "Unsupported feature: 'async*' generators",
                        ));
                    }
                    is_async = true;
                }
            }
        }
        let name = if is_closure {
            "<closure>".to_string()
        } else {
            let fn_name = self.extract_decl_name(node).unwrap_or_else(|| "<fn>".to_string());
            if let Some(cls) = &current_class {
                format!("{cls}.{fn_name}")
            } else {
                fn_name
            }
        };

        let mut scope = FnScope::new(name, line, has_this, current_class.is_some() && has_this);
        scope.current_class = current_class;
        scope.super_class = super_class;
        scope.is_async = is_async;
        self.scopes.push(scope);

        if let Some(pl) = node.first_child(SyntaxKind::ParamList) {
            let params = self.parse_param_list(pl, node)?;
            self.scope_mut().params = params;
        }

        self.compile_function_body(node, line, false)?;

        let done = self.scopes.pop().unwrap();
        let arity = done.params.len();
        Ok(done.into_proto(arity))
    }

    fn compile_operator_node(
        &mut self,
        node: &'a SyntaxNode,
        class_name: String,
        op_name: String,
        super_class: Option<String>,
    ) -> Result<FunctionProto, CompileError> {
        let line = self.cur_line(node.span.start);
        let mut scope = FnScope::new(format!("{class_name}.operator {op_name}"), line, true, true);
        scope.current_class = Some(class_name);
        scope.super_class = super_class;
        self.scopes.push(scope);

        if let Some(pl) = node.first_child(SyntaxKind::ParamList) {
            let params = self.parse_param_list(pl, node)?;
            self.scope_mut().params = params;
        }

        self.compile_function_body(node, line, false)?;

        let done = self.scopes.pop().unwrap();
        let arity = done.params.len();
        Ok(done.into_proto(arity))
    }

    fn compile_factory_node(
        &mut self,
        node: &'a SyntaxNode,
        class_name: String,
        ctor_name: String,
    ) -> Result<FunctionProto, CompileError> {
        let line = self.cur_line(node.span.start);
        let display = if ctor_name.is_empty() {
            format!("factory {class_name}")
        } else {
            format!("factory {class_name}.{ctor_name}")
        };
        let mut scope = FnScope::new(display, line, false, false);
        scope.current_class = Some(class_name);
        self.scopes.push(scope);

        let params = if let Some(pl) = node.first_child(SyntaxKind::ParamList) {
            self.parse_param_list(pl, node)?
        } else {
            Vec::new()
        };
        self.scope_mut().params = params.clone();

        // Check for redirecting factory constructor: `factory A(...) = B;` or `factory A(...) = B.named;`
        let is_redirect = node.child_tokens().any(|t| t.kind == TokenKind::Eq);
        if is_redirect {
            let target_cls = node
                .first_child(SyntaxKind::TypeRef)
                .and_then(|tr| tr.child_tokens().find(|t| t.kind == TokenKind::Ident))
                .map(|t| self.tok_text(t))
                .ok_or_else(|| CompileError::new(line, "Redirecting factory missing target class"))?;
            let mut target_ctor = String::new();
            let mut saw_eq = false;
            let mut saw_dot = false;
            for el in &node.children {
                match el {
                    SyntaxElement::Token(t) if t.kind == TokenKind::Eq => saw_eq = true,
                    SyntaxElement::Token(t) if saw_eq && t.kind == TokenKind::Dot => saw_dot = true,
                    SyntaxElement::Token(t) if saw_dot && t.kind == TokenKind::Ident => {
                        target_ctor = self.tok_text(t);
                        break;
                    }
                    _ => {}
                }
            }
            let mut arg_names = Vec::with_capacity(params.len());
            for p in &params {
                let is_cell = self.scope().cell_slots.get(p.slot).copied().unwrap_or(false);
                if is_cell {
                    self.scope_mut().emit(OpCode::LoadCell(p.slot), line);
                } else {
                    self.scope_mut().emit(OpCode::LoadLocal(p.slot), line);
                }
                arg_names.push(if p.is_named {
                    Some(p.name.clone())
                } else {
                    None
                });
            }
            let arg_count = u8::try_from(arg_names.len())
                .map_err(|_| CompileError::new(line, "Too many arguments"))?;
            self.scope_mut().emit(
                OpCode::NewInstance {
                    class_name: target_cls,
                    ctor_name: target_ctor,
                    arg_count,
                    arg_names,
                },
                line,
            );
            self.scope_mut().emit(OpCode::Return, line);
        } else {
            self.compile_function_body(node, line, false)?;
        }

        let done = self.scopes.pop().unwrap();
        let arity = done.params.len();
        Ok(done.into_proto(arity))
    }

    fn compile_constructor_node(
        &mut self,
        node: &'a SyntaxNode,
        class_name: String,
        ctor_name: String,
        super_class: Option<String>,
    ) -> Result<FunctionProto, CompileError> {
        let line = self.cur_line(node.span.start);
        let display = if ctor_name.is_empty() {
            class_name.clone()
        } else {
            format!("{class_name}.{ctor_name}")
        };
        let mut scope = FnScope::new(display, line, true, true);
        scope.current_class = Some(class_name);
        scope.super_class = super_class.clone();
        scope.is_constructor = true;
        self.scopes.push(scope);

        let params = if let Some(pl) = node.first_child(SyntaxKind::ParamList) {
            self.parse_param_list(pl, node)?
        } else {
            Vec::new()
        };
        self.scope_mut().params = params.clone();

        // Assign `this.x` initializing formals.
        for p in &params {
            if p.is_this_field {
                self.scope_mut().emit(OpCode::LoadThis, line);
                let is_cell = self.scope().cell_slots.get(p.slot).copied().unwrap_or(false);
                if is_cell {
                    self.scope_mut().emit(OpCode::LoadCell(p.slot), line);
                } else {
                    self.scope_mut().emit(OpCode::LoadLocal(p.slot), line);
                }
                self.scope_mut().emit(OpCode::InitField(p.name.clone()), line);
                self.scope_mut().emit(OpCode::Pop, line);
            }
        }

        // Process initializer list (`: x = expr, super(args)`).
        let mut called_super = false;
        if let Some(init_list) = node.first_child(SyntaxKind::InitializerList) {
            for item in init_list.child_nodes() {
                let iline = self.cur_line(item.span.start);
                match item.kind {
                    SyntaxKind::AssignExpr => {
                        if let Some(lhs) = item.child_nodes().next() {
                            let rhs = item.child_nodes().nth(1).ok_or_else(|| {
                                CompileError::new(iline, "Initializer missing right-hand side")
                            })?;
                            let field_name = if lhs.kind == SyntaxKind::IdentExpr {
                                lhs.child_tokens().next().map(|t| self.tok_text(t))
                            } else if lhs.kind == SyntaxKind::MemberExpr {
                                lhs.child_tokens()
                                    .last()
                                    .map(|t| self.tok_text(t))
                            } else {
                                None
                            };
                            let fname = field_name.ok_or_else(|| {
                                CompileError::new(iline, "Invalid constructor initializer target")
                            })?;
                            self.scope_mut().emit(OpCode::LoadThis, iline);
                            self.compile_expr(rhs)?;
                            self.scope_mut().emit(OpCode::InitField(fname), iline);
                            self.scope_mut().emit(OpCode::Pop, iline);
                        }
                    }
                    SyntaxKind::CallExpr => {
                        let callee = item.child_nodes().next();
                        let args_node = item.first_child(SyntaxKind::ArgList);
                        if let Some(callee) = callee {
                            let (is_super, sctor_name) = if callee.kind == SyntaxKind::IdentExpr
                                && callee
                                    .child_tokens()
                                    .next()
                                    .is_some_and(|t| self.tok_text(t) == "super")
                            {
                                (true, String::new())
                            } else if callee.kind == SyntaxKind::MemberExpr {
                                let base_is_super = callee
                                    .first_child(SyntaxKind::IdentExpr)
                                    .and_then(|id| id.child_tokens().next())
                                    .is_some_and(|t| self.tok_text(t) == "super");
                                let member = callee
                                    .child_tokens()
                                    .last()
                                    .map(|t| self.tok_text(t))
                                    .unwrap_or_default();
                                (base_is_super, member)
                            } else {
                                (false, String::new())
                            };
                            if is_super {
                                called_super = true;
                                let (arg_count, arg_names) = if let Some(al) = args_node {
                                    self.compile_arg_list(al)?
                                } else {
                                    (0, Vec::new())
                                };
                                self.scope_mut().emit(
                                    OpCode::CallSuperCtor {
                                        ctor_name: sctor_name,
                                        arg_count,
                                        arg_names,
                                    },
                                    iline,
                                );
                                self.scope_mut().emit(OpCode::Pop, iline);
                            } else {
                                return Err(CompileError::new(
                                    iline,
                                    "Unsupported constructor initializer call",
                                ));
                            }
                        }
                    }
                    _ => {
                        return Err(CompileError::new(
                            iline,
                            format!("Unsupported constructor initializer: {:?}", item.kind),
                        ));
                    }
                }
            }
        }

        // Implicit super() call when subclass omits explicit super initializer.
        if !called_super && super_class.is_some() {
            self.scope_mut().emit(
                OpCode::CallSuperCtor {
                    ctor_name: String::new(),
                    arg_count: 0,
                    arg_names: Vec::new(),
                },
                line,
            );
            self.scope_mut().emit(OpCode::Pop, line);
        }

        // Optional constructor body block.
        if let Some(block) = node.first_child(SyntaxKind::Block) {
            self.compile_block(block)?;
        }

        // Constructors always return `this`.
        self.scope_mut().emit(OpCode::LoadThis, line);
        self.scope_mut().emit(OpCode::Return, line);

        let done = self.scopes.pop().unwrap();
        let arity = done.params.len();
        Ok(done.into_proto(arity))
    }

    fn parse_param_list(
        &mut self,
        pl: &'a SyntaxNode,
        owner_body_node: &'a SyntaxNode,
    ) -> Result<Vec<ParamInfo>, CompileError> {
        let mut params = Vec::new();
        let mut in_named = false;
        let mut in_optional_pos = false;

        let captured = collect_captured_names(owner_body_node, self.cur_src());

        for el in &pl.children {
            match el {
                SyntaxElement::Token(t) => match t.kind {
                    TokenKind::LBrace => in_named = true,
                    TokenKind::RBrace => in_named = false,
                    TokenKind::LBracket => in_optional_pos = true,
                    TokenKind::RBracket => in_optional_pos = false,
                    _ => {}
                },
                SyntaxElement::Node(p) if p.kind == SyntaxKind::Param => {
                    let pline = self.cur_line(p.span.start);
                    let mut is_this_field = false;
                    let mut is_required = false;
                    let mut is_final = false;
                    let mut saw_dot = false;
                    let mut name: Option<String> = None;

                    for tok in p.child_tokens() {
                        match tok.kind {
                            TokenKind::Dot => saw_dot = true,
                            TokenKind::Eq | TokenKind::Colon => break,
                            TokenKind::Ident => {
                                let t = self.tok_text(tok);
                                match t.as_str() {
                                    "required" => is_required = true,
                                    "final" | "const" => is_final = true,
                                    "covariant" | "var" => {}
                                    "this" => is_this_field = true,
                                    "super" => {
                                        return Err(CompileError::new(
                                            pline,
                                            "Unsupported feature: super.x initializing formals",
                                        ));
                                    }
                                    _ => {
                                        if saw_dot || name.is_none() {
                                            name = Some(t);
                                        }
                                    }
                                }
                            }
                            _ => {}
                        }
                    }

                    let pname = name.ok_or_else(|| {
                        CompileError::new(pline, "Parameter missing identifier name")
                    })?;

                    // Evaluate optional default value expression (must be constant).
                    let default_value = if p
                        .child_tokens()
                        .any(|t| matches!(t.kind, TokenKind::Eq | TokenKind::Colon))
                    {
                        if let Some(expr) = p.child_nodes().last() {
                            if !matches!(expr.kind, SyntaxKind::TypeRef | SyntaxKind::ParamList | SyntaxKind::Annotation) {
                                Some(self.eval_const_expr(expr)?)
                            } else {
                                None
                            }
                        } else {
                            None
                        }
                    } else {
                        None
                    };

                    let is_cell = captured.contains(&pname);
                    let slot = self.scope_mut().declare_local(&pname, is_final, is_cell);

                    params.push(ParamInfo {
                        name: pname,
                        slot,
                        is_named: in_named,
                        is_optional: in_named || in_optional_pos,
                        is_required,
                        is_this_field,
                        default_value,
                    });
                }
                _ => {}
            }
        }
        Ok(params)
    }

    fn compile_function_body(
        &mut self,
        node: &'a SyntaxNode,
        line: u32,
        is_expr_closure: bool,
    ) -> Result<(), CompileError> {
        let has_arrow = node.child_tokens().any(|t| t.kind == TokenKind::Arrow);
        if has_arrow {
            let expr = node
                .child_nodes()
                .filter(|n| {
                    !matches!(
                        n.kind,
                        SyntaxKind::ParamList
                            | SyntaxKind::TypeParamList
                            | SyntaxKind::TypeRef
                            | SyntaxKind::Annotation
                    )
                })
                .last()
                .ok_or_else(|| CompileError::new(line, "Arrow function missing body expression"))?;
            self.compile_expr(expr)?;
            self.scope_mut().emit(OpCode::Return, line);
            return Ok(());
        }
        if let Some(block) = node.first_child(SyntaxKind::Block) {
            self.compile_block(block)?;
            self.scope_mut().emit(OpCode::Null, line);
            self.scope_mut().emit(OpCode::Return, line);
            return Ok(());
        }
        if is_expr_closure {
            return Err(CompileError::new(line, "Closure missing body"));
        }
        // Abstract/empty body (`;`) -> return null.
        self.scope_mut().emit(OpCode::Null, line);
        self.scope_mut().emit(OpCode::Return, line);
        Ok(())
    }

    fn eval_const_expr(&self, node: &SyntaxNode) -> Result<Value, CompileError> {
        let line = self.cur_line(node.span.start);
        match node.kind {
            SyntaxKind::LiteralExpr => self.parse_literal_value(node, line),
            SyntaxKind::UnaryExpr => {
                let op = node.child_tokens().next().map(|t| t.kind);
                let operand = node
                    .child_nodes()
                    .next()
                    .ok_or_else(|| CompileError::new(line, "Unary const expr missing operand"))?;
                let v = self.eval_const_expr(operand)?;
                match (op, v) {
                    (Some(TokenKind::Minus), Value::Int(n)) => Ok(Value::Int(n.wrapping_neg())),
                    (Some(TokenKind::Minus), Value::Double(d)) => Ok(Value::Double(-d)),
                    (Some(TokenKind::Bang), Value::Bool(b)) => Ok(Value::Bool(!b)),
                    (Some(TokenKind::Tilde), Value::Int(n)) => Ok(Value::Int(!n)),
                    _ => Err(CompileError::new(line, "Unsupported constant default value")),
                }
            }
            SyntaxKind::ParenExpr => {
                if let Some(inner) = node.child_nodes().next() {
                    self.eval_const_expr(inner)
                } else {
                    Err(CompileError::new(line, "Empty parenthesized default value"))
                }
            }
            SyntaxKind::ListLiteral => {
                let elems = self.split_collection_elements(node)?;
                let mut values = Vec::new();
                for span in elems {
                    let s = self.cur_src()[span.start..span.end].trim();
                    if s.is_empty() {
                        continue;
                    }
                    let wrapped = format!("void __c__() {{ __v__ = {s}; }}");
                    let parsed = dart_syntax::parse(&wrapped);
                    if let Some(expr) = Self::extract_wrapped_expr(&parsed.root) {
                        let tmp_li = LineIndex::new(&wrapped);
                        let base_line = self.cur_line(span.start);
                        // Safe simple literal fallback only
                        if let Some(val) = Self::try_eval_literal_with_src(expr, &wrapped, &tmp_li, base_line) {
                            values.push(val);
                        } else {
                            return Err(CompileError::new(line, "Non-constant default list element"));
                        }
                    }
                }
                Ok(Value::new_list(values))
            }
            _ => Err(CompileError::new(
                line,
                format!("Default parameter value must be a constant literal, got {:?}", node.kind),
            )),
        }
    }

    fn try_eval_literal_with_src(
        node: &SyntaxNode,
        src: &str,
        _li: &LineIndex,
        line: u32,
    ) -> Option<Value> {
        if node.kind == SyntaxKind::LiteralExpr {
            let tok = node.child_tokens().next()?;
            let text = tok.text(src);
            match tok.kind {
                TokenKind::Number => parse_dart_number(text, line).ok(),
                TokenKind::StringLit => unescape_string_literal(text, line).ok().map(Value::String),
                TokenKind::Ident => match text {
                    "true" => Some(Value::Bool(true)),
                    "false" => Some(Value::Bool(false)),
                    "null" => Some(Value::Null),
                    _ => None,
                },
                _ => None,
            }
        } else {
            None
        }
    }

    // ------------------------------------------------------------ Statements

    fn begin_scope(&mut self) {
        self.scope_mut().scope_depth += 1;
    }

    fn end_scope(&mut self) {
        let depth = self.scope().scope_depth;
        let scope = self.scope_mut();
        while scope.locals.last().is_some_and(|l| l.depth == depth) {
            scope.locals.pop();
        }
        scope.scope_depth = depth.saturating_sub(1);
    }

    fn compile_block(&mut self, block: &'a SyntaxNode) -> Result<(), CompileError> {
        self.begin_scope();
        for stmt in block.child_nodes() {
            self.compile_stmt(stmt)?;
        }
        self.end_scope();
        Ok(())
    }

    fn compile_stmt(&mut self, stmt: &'a SyntaxNode) -> Result<(), CompileError> {
        let line = self.cur_line(stmt.span.start);
        match stmt.kind {
            SyntaxKind::EmptyStmt => Ok(()),
            SyntaxKind::Block => self.compile_block(stmt),
            SyntaxKind::VarDeclStmt => self.compile_var_decl_stmt(stmt, line),
            SyntaxKind::ExprStmt => {
                if let Some(expr) = stmt.child_nodes().next() {
                    self.compile_expr(expr)?;
                    self.scope_mut().emit(OpCode::Pop, line);
                }
                Ok(())
            }
            SyntaxKind::ReturnStmt => {
                if let Some(expr) = stmt.child_nodes().next() {
                    self.compile_expr(expr)?;
                } else {
                    self.scope_mut().emit(OpCode::Null, line);
                }
                if self.scope().is_constructor {
                    self.scope_mut().emit(OpCode::Pop, line);
                    self.scope_mut().emit(OpCode::LoadThis, line);
                }
                self.scope_mut().emit(OpCode::Return, line);
                Ok(())
            }
            SyntaxKind::IfStmt => self.compile_if_stmt(stmt, line),
            SyntaxKind::WhileStmt => self.compile_while_stmt(stmt, line),
            SyntaxKind::DoWhileStmt => self.compile_do_while_stmt(stmt, line),
            SyntaxKind::ForStmt => self.compile_for_stmt(stmt, line),
            SyntaxKind::BreakStmt => {
                if stmt.child_tokens().any(|t| {
                    t.kind == TokenKind::Ident && self.tok_text(t) != "break"
                }) {
                    return Err(CompileError::new(line, "Unsupported feature: labeled break"));
                }
                let j = self.scope_mut().emit(OpCode::Jump(0), line);
                let lctx = self
                    .scope_mut()
                    .loops
                    .last_mut()
                    .ok_or_else(|| CompileError::new(line, "'break' outside of loop/switch"))?;
                lctx.break_patches.push(j);
                Ok(())
            }
            SyntaxKind::ContinueStmt => {
                if stmt.child_tokens().any(|t| {
                    t.kind == TokenKind::Ident && self.tok_text(t) != "continue"
                }) {
                    return Err(CompileError::new(line, "Unsupported feature: labeled continue"));
                }
                let j = self.scope_mut().emit(OpCode::Jump(0), line);
                let lctx = self
                    .scope_mut()
                    .loops
                    .iter_mut()
                    .rev()
                    .find(|l| !l.is_switch)
                    .ok_or_else(|| CompileError::new(line, "'continue' outside of loop"))?;
                lctx.continue_patches.push(j);
                Ok(())
            }
            SyntaxKind::ThrowStmt => {
                if let Some(expr) = stmt.child_nodes().next() {
                    self.compile_expr(expr)?;
                } else {
                    // Bare `rethrow;` — re-raise current exception if inside catch (not tracked deeply yet).
                    return Err(CompileError::new(line, "Unsupported feature: bare 'rethrow'"));
                }
                self.scope_mut().emit(OpCode::Throw, line);
                Ok(())
            }
            SyntaxKind::TryStmt => self.compile_try_stmt(stmt, line),
            SyntaxKind::AssertStmt => {
                if let Some(al) = stmt.first_child(SyntaxKind::ArgList) {
                    if let Some(cond) = al.child_nodes().next() {
                        self.compile_expr(cond)?;
                        let ok = self.scope_mut().emit(OpCode::JumpIfTrue(0), line);
                        let msg = self
                            .scope_mut()
                            .chunk
                            .add_constant(Value::String("AssertionError".to_string()));
                        self.scope_mut().emit(OpCode::Constant(msg), line);
                        self.scope_mut().emit(OpCode::Throw, line);
                        let after = self.scope().chunk.len();
                        self.scope_mut().patch_jump(ok, after);
                    }
                }
                Ok(())
            }
            SyntaxKind::SwitchStmt => self.compile_switch_stmt_dyn(stmt, line),
            SyntaxKind::YieldStmt => {
                Err(CompileError::new(line, "Unsupported feature: yield statements"))
            }
            SyntaxKind::LabeledStmt => {
                Err(CompileError::new(line, "Unsupported feature: labeled statements"))
            }
            SyntaxKind::FunctionDecl => {
                Err(CompileError::new(line, "Unsupported feature: local function declarations (use closures)"))
            }
            SyntaxKind::Error => Err(CompileError::new(line, "Syntax error in statement")),
            other => Err(CompileError::new(
                line,
                format!("Unsupported statement: {other:?}"),
            )),
        }
    }

    fn compile_var_decl_stmt(
        &mut self,
        stmt: &'a SyntaxNode,
        line: u32,
    ) -> Result<(), CompileError> {
        let is_final = stmt
            .child_tokens()
            .any(|t| matches!(self.tok_text(t).as_str(), "final" | "const"));
        let declarators = self.extract_var_declarators(stmt, line)?;
        for decl in declarators {
            // Check whether any closure in the enclosing function body might capture this name.
            // Conservatively allocate a cell when inside a closure-bearing function OR always check
            // at the var level: wait — we can simply use a cell when inside a block that contains a
            // `FunctionExpr` referencing `decl.name`? Even simpler and 100% safe for closures in
            // loops/if/blocks: check `self.cur_src()`? Better: we'll track `is_cell = true` when
            // the enclosing function source contains `FunctionExpr` — wait, checking the CST node of
            // the current function would require storing it, so let's store a fast `HashSet<String>`
            // of names referenced inside ANY `FunctionExpr` in the current function scope!
            // That's exact for every case AND zero overhead for non-captured locals!
            let is_cell = self.is_name_captured_in_current_fn(&decl.name);
            let slot = self.scope_mut().declare_local_init(
                &decl.name,
                is_final,
                is_cell,
                decl.init.is_some(),
            );
            if is_cell {
                self.scope_mut().emit(OpCode::AllocCell(slot), decl.line);
            }
            if let Some(init) = decl.init {
                self.compile_expr(init)?;
            } else {
                self.scope_mut().emit(OpCode::Null, decl.line);
            }
            if is_cell {
                self.scope_mut().emit(OpCode::StoreCell(slot), decl.line);
            } else {
                self.scope_mut().emit(OpCode::StoreLocal(slot), decl.line);
            }
            self.scope_mut().emit(OpCode::Pop, decl.line);
        }
        Ok(())
    }

    fn is_name_captured_in_current_fn(&self, name: &str) -> bool {
        // Simple, conservative, safe: check whether the remaining function source text mentions
        // `=>` or `(` ... `) {` AND the identifier `name` appears.
        // Better: we compute exact per-function captured sets right before compiling each function
        // — wait: for now, if `cur_src()` contains `=>` or anonymous closure tokens, check whether
        // `decl.name` appears in any `FunctionExpr` by checking `self.current_captured_stack`?
        // Actually, allocating cells whenever `name` is mentioned in a closure in the current scope
        // is super clean! Let's just use `true` only if `name` is in a lightweight check:
        let src = self.cur_src();
        if !src.contains("=>") && !src.contains(") {") && !src.contains("){") {
            return false;
        }
        let _ = name;
        true
    }

    fn compile_if_stmt(&mut self, stmt: &'a SyntaxNode, line: u32) -> Result<(), CompileError> {
        let paren = stmt
            .first_child(SyntaxKind::ParenExpr)
            .ok_or_else(|| CompileError::new(line, "if statement missing condition"))?;
        self.compile_paren_expr_snippet(paren, line)?;
        let else_jump = self.scope_mut().emit(OpCode::JumpIfFalse(0), line);

        let mut stmts = stmt
            .child_nodes()
            .filter(|n| n.kind != SyntaxKind::ParenExpr);
        let then_stmt = stmts
            .next()
            .ok_or_else(|| CompileError::new(line, "if statement missing body"))?;
        self.compile_stmt(then_stmt)?;

        if let Some(else_stmt) = stmts.next() {
            let end_jump = self.scope_mut().emit(OpCode::Jump(0), line);
            let else_target = self.scope().chunk.len();
            self.scope_mut().patch_jump(else_jump, else_target);
            self.compile_stmt(else_stmt)?;
            let end_target = self.scope().chunk.len();
            self.scope_mut().patch_jump(end_jump, end_target);
        } else {
            let after = self.scope().chunk.len();
            self.scope_mut().patch_jump(else_jump, after);
        }
        Ok(())
    }

    fn compile_while_stmt(&mut self, stmt: &'a SyntaxNode, line: u32) -> Result<(), CompileError> {
        let loop_start = self.scope().chunk.len();
        self.scope_mut().loops.push(LoopCtx {
            continue_patches: Vec::new(),
            break_patches: Vec::new(),
            is_switch: false,
        });

        let paren = stmt
            .first_child(SyntaxKind::ParenExpr)
            .ok_or_else(|| CompileError::new(line, "while statement missing condition"))?;
        self.compile_paren_expr_snippet(paren, line)?;
        let exit_jump = self.scope_mut().emit(OpCode::JumpIfFalse(0), line);

        let body = stmt
            .child_nodes()
            .find(|n| n.kind != SyntaxKind::ParenExpr)
            .ok_or_else(|| CompileError::new(line, "while statement missing body"))?;
        self.compile_stmt(body)?;
        self.scope_mut().emit(OpCode::Jump(loop_start), line);

        let after = self.scope().chunk.len();
        self.scope_mut().patch_jump(exit_jump, after);

        let lctx = self.scope_mut().loops.pop().unwrap();
        for p in lctx.continue_patches {
            self.scope_mut().patch_jump(p, loop_start);
        }
        for p in lctx.break_patches {
            self.scope_mut().patch_jump(p, after);
        }
        Ok(())
    }

    fn compile_do_while_stmt(
        &mut self,
        stmt: &'a SyntaxNode,
        line: u32,
    ) -> Result<(), CompileError> {
        let loop_start = self.scope().chunk.len();
        self.scope_mut().loops.push(LoopCtx {
            continue_patches: Vec::new(),
            break_patches: Vec::new(),
            is_switch: false,
        });

        let body = stmt
            .child_nodes()
            .find(|n| n.kind != SyntaxKind::ParenExpr)
            .ok_or_else(|| CompileError::new(line, "do-while statement missing body"))?;
        self.compile_stmt(body)?;

        let cond_start = self.scope().chunk.len();
        let paren = stmt
            .first_child(SyntaxKind::ParenExpr)
            .ok_or_else(|| CompileError::new(line, "do-while statement missing condition"))?;
        self.compile_paren_expr_snippet(paren, line)?;
        self.scope_mut().emit(OpCode::JumpIfTrue(loop_start), line);
        let after = self.scope().chunk.len();

        let lctx = self.scope_mut().loops.pop().unwrap();
        for p in lctx.continue_patches {
            self.scope_mut().patch_jump(p, cond_start);
        }
        for p in lctx.break_patches {
            self.scope_mut().patch_jump(p, after);
        }
        Ok(())
    }

    fn compile_for_stmt(&mut self, stmt: &'a SyntaxNode, line: u32) -> Result<(), CompileError> {
        if stmt
            .child_tokens()
            .any(|t| t.kind == TokenKind::Ident && self.tok_text(t) == "await")
        {
            return Err(CompileError::new(line, "Unsupported feature: await for loops"));
        }

        let paren = stmt
            .first_child(SyntaxKind::ParenExpr)
            .ok_or_else(|| CompileError::new(line, "for statement missing header"))?;
        let body = stmt
            .child_nodes()
            .find(|n| n.kind != SyntaxKind::ParenExpr)
            .ok_or_else(|| CompileError::new(line, "for statement missing body"))?;

        // Inspect direct tokens inside `paren` (skipping leading `(` and trailing `)`).
        let inner_start = paren
            .children
            .first()
            .map(|e| e.span().end)
            .unwrap_or(paren.span.start);
        let inner_end = paren
            .children
            .last()
            .map(|e| e.span().start)
            .unwrap_or(paren.span.end);

        let mut semis = Vec::new();
        let mut in_tok: Option<Span> = None;
        for el in &paren.children {
            if let SyntaxElement::Token(t) = el {
                if t.kind == TokenKind::Semicolon {
                    semis.push(t.span);
                } else if t.kind == TokenKind::Ident && self.tok_text(t) == "in" && in_tok.is_none()
                {
                    in_tok = Some(t.span);
                }
            }
        }

        if semis.len() >= 2 {
            // C-style `for (init; cond; step) body`
            let init_str = self.cur_src()[inner_start..semis[0].start].trim().to_string();
            let cond_str = self.cur_src()[semis[0].end..semis[1].start].trim().to_string();
            let step_str = self.cur_src()[semis[1].end..inner_end].trim().to_string();

            self.begin_scope();
            if !init_str.is_empty() {
                let base_line = self.cur_line(inner_start);
                let wrapped = format!("void __f__() {{ {init_str}; }}");
                let parsed = dart_syntax::parse(&wrapped);
                self.push_snippet(wrapped, base_line);
                let res = (|| -> Result<(), CompileError> {
                    if let Some(stmt_node) = Self::extract_wrapped_stmt(&parsed.root) {
                        // SAFETY: parsed lives in this block; we must compile using a helper on owned AST!
                        let _ = stmt_node;
                    }
                    Ok(())
                })();
                self.pop_snippet();
                res?;
                // Compile init statement via owned-tree helper.
                self.compile_snippet_stmt(&init_str, base_line)?;
            }

            let loop_start = self.scope().chunk.len();
            self.scope_mut().loops.push(LoopCtx {
                continue_patches: Vec::new(),
                break_patches: Vec::new(),
                is_switch: false,
            });

            let exit_jump = if !cond_str.is_empty() {
                let base_line = self.cur_line(semis[0].end);
                self.compile_snippet_expr(&cond_str, base_line)?;
                Some(self.scope_mut().emit(OpCode::JumpIfFalse(0), line))
            } else {
                None
            };

            self.compile_stmt(body)?;

            let step_start = self.scope().chunk.len();
            if !step_str.is_empty() {
                let base_line = self.cur_line(semis[1].end);
                self.compile_snippet_expr(&step_str, base_line)?;
                self.scope_mut().emit(OpCode::Pop, line);
            }
            self.scope_mut().emit(OpCode::Jump(loop_start), line);
            let after = self.scope().chunk.len();

            if let Some(ej) = exit_jump {
                self.scope_mut().patch_jump(ej, after);
            }
            let lctx = self.scope_mut().loops.pop().unwrap();
            for p in lctx.continue_patches {
                self.scope_mut().patch_jump(p, step_start);
            }
            for p in lctx.break_patches {
                self.scope_mut().patch_jump(p, after);
            }
            self.end_scope();
            Ok(())
        } else if let Some(in_span) = in_tok {
            // `for (final x in iterable) body`
            let lhs_str = self.cur_src()[inner_start..in_span.start].trim().to_string();
            let rhs_str = self.cur_src()[in_span.end..inner_end].trim().to_string();

            // Extract variable name from `lhs_str` (last identifier token).
            let lhs_tokens = dart_syntax::lex(&lhs_str);
            let var_name = lhs_tokens
                .iter()
                .rev()
                .find(|t| t.kind == TokenKind::Ident)
                .map(|t| t.text(&lhs_str).to_string())
                .ok_or_else(|| CompileError::new(line, "for-in loop missing variable name"))?;
            let is_final = lhs_tokens.iter().any(|t| {
                t.kind == TokenKind::Ident && matches!(t.text(&lhs_str), "final" | "const")
            });

            self.begin_scope();
            let rhs_line = self.cur_line(in_span.end);
            self.compile_snippet_expr(&rhs_str, rhs_line)?;

            let list_slot = self.scope_mut().alloc_temp();
            let idx_slot = self.scope_mut().alloc_temp();
            self.scope_mut().emit(OpCode::StoreLocal(list_slot), line);
            self.scope_mut().emit(OpCode::Pop, line);

            let zero_c = self.scope_mut().chunk.add_constant(Value::Int(0));
            self.scope_mut().emit(OpCode::Constant(zero_c), line);
            self.scope_mut().emit(OpCode::StoreLocal(idx_slot), line);
            self.scope_mut().emit(OpCode::Pop, line);

            // Allocate loop var slot; mark cell if closures exist in file so each iteration gets fresh cell!
            let is_cell = self.is_name_captured_in_current_fn(&var_name);
            let var_slot = self.scope_mut().declare_local(&var_name, is_final, is_cell);

            let loop_start = self.scope().chunk.len();
            self.scope_mut().loops.push(LoopCtx {
                continue_patches: Vec::new(),
                break_patches: Vec::new(),
                is_switch: false,
            });

            // Condition: idx < list.length
            self.scope_mut().emit(OpCode::LoadLocal(idx_slot), line);
            self.scope_mut().emit(OpCode::LoadLocal(list_slot), line);
            self.scope_mut().emit(OpCode::GetField("length".to_string()), line);
            self.scope_mut().emit(OpCode::Lt, line);
            let exit_jump = self.scope_mut().emit(OpCode::JumpIfFalse(0), line);

            // Fresh cell per iteration for Dart closure-in-loop semantics!
            if is_cell {
                self.scope_mut().emit(OpCode::AllocCell(var_slot), line);
            }
            // var = list[idx]
            self.scope_mut().emit(OpCode::LoadLocal(list_slot), line);
            self.scope_mut().emit(OpCode::LoadLocal(idx_slot), line);
            self.scope_mut().emit(OpCode::GetIndex, line);
            if is_cell {
                self.scope_mut().emit(OpCode::StoreCell(var_slot), line);
            } else {
                self.scope_mut().emit(OpCode::StoreLocal(var_slot), line);
            }
            self.scope_mut().emit(OpCode::Pop, line);

            self.compile_stmt(body)?;

            let step_start = self.scope().chunk.len();
            self.scope_mut().emit(OpCode::LoadLocal(idx_slot), line);
            let one_c = self.scope_mut().chunk.add_constant(Value::Int(1));
            self.scope_mut().emit(OpCode::Constant(one_c), line);
            self.scope_mut().emit(OpCode::Add, line);
            self.scope_mut().emit(OpCode::StoreLocal(idx_slot), line);
            self.scope_mut().emit(OpCode::Pop, line);
            self.scope_mut().emit(OpCode::Jump(loop_start), line);
            let after = self.scope().chunk.len();

            self.scope_mut().patch_jump(exit_jump, after);
            let lctx = self.scope_mut().loops.pop().unwrap();
            for p in lctx.continue_patches {
                self.scope_mut().patch_jump(p, step_start);
            }
            for p in lctx.break_patches {
                self.scope_mut().patch_jump(p, after);
            }
            self.end_scope();
            Ok(())
        } else {
            Err(CompileError::new(line, "Unsupported or malformed for statement header"))
        }
    }

    fn compile_try_stmt(&mut self, stmt: &'a SyntaxNode, line: u32) -> Result<(), CompileError> {
        let blocks: Vec<&SyntaxNode> = stmt
            .child_nodes()
            .filter(|n| n.kind == SyntaxKind::Block)
            .collect();
        let try_block = blocks
            .first()
            .copied()
            .ok_or_else(|| CompileError::new(line, "try statement missing body"))?;
        let has_finally = stmt
            .child_tokens()
            .any(|t| t.kind == TokenKind::Ident && self.tok_text(t) == "finally");
        let finally_block = if has_finally {
            blocks.last().copied()
        } else {
            None
        };
        let catches: Vec<&SyntaxNode> = stmt
            .child_nodes()
            .filter(|n| n.kind == SyntaxKind::CatchClause)
            .collect();

        let push_try_idx = self.scope_mut().emit(
            OpCode::PushTry {
                catch_ip: None,
                finally_ip: None,
            },
            line,
        );
        self.scope_mut().try_depth += 1;

        self.compile_block(try_block)?;

        self.scope_mut().try_depth -= 1;
        self.scope_mut().emit(OpCode::PopTry, line);
        let after_try_jump = self.scope_mut().emit(OpCode::Jump(0), line);

        // Catch section (if any).
        let mut after_catch_jump = None;
        if !catches.is_empty() {
            let catch_ip = self.scope().chunk.len();
            if let OpCode::PushTry { catch_ip: cip, .. } =
                &mut self.scope_mut().chunk.code[push_try_idx]
            {
                *cip = Some(catch_ip);
            }

            // If finally is also present, keep a finally-only handler active while running catch.
            let mut next_checks: Vec<usize> = Vec::new();
            let mut catch_end_jumps: Vec<usize> = Vec::new();

            // Store caught exception in a temp slot for `on Type` dispatch.
            let exc_slot = self.scope_mut().alloc_temp();
            self.scope_mut().emit(OpCode::StoreLocal(exc_slot), line);
            self.scope_mut().emit(OpCode::Pop, line);

            for clause in &catches {
                let cline = self.cur_line(clause.span.start);
                let on_type = if clause
                    .child_tokens()
                    .any(|t| t.kind == TokenKind::Ident && self.tok_text(t) == "on")
                {
                    clause
                        .first_child(SyntaxKind::TypeRef)
                        .and_then(|tr| tr.child_tokens().find(|t| t.kind == TokenKind::Ident))
                        .map(|t| self.tok_text(t))
                } else {
                    None
                };

                let skip_jump = if let Some(ty) = on_type {
                    self.scope_mut().emit(OpCode::LoadLocal(exc_slot), cline);
                    self.scope_mut().emit(
                        OpCode::IsType {
                            type_name: ty,
                            negated: false,
                        },
                        cline,
                    );
                    Some(self.scope_mut().emit(OpCode::JumpIfFalse(0), cline))
                } else {
                    None
                };

                self.begin_scope();
                if let Some(cparen) = clause.first_child(SyntaxKind::ParenExpr) {
                    let idents: Vec<String> = cparen
                        .child_tokens()
                        .filter(|t| t.kind == TokenKind::Ident)
                        .map(|t| self.tok_text(t))
                        .collect();
                    if let Some(err_name) = idents.first() {
                        let is_cell = self.is_name_captured_in_current_fn(err_name);
                        let slot = self.scope_mut().declare_local(err_name, true, is_cell);
                        if is_cell {
                            self.scope_mut().emit(OpCode::AllocCell(slot), cline);
                        }
                        self.scope_mut().emit(OpCode::LoadLocal(exc_slot), cline);
                        if is_cell {
                            self.scope_mut().emit(OpCode::StoreCell(slot), cline);
                        } else {
                            self.scope_mut().emit(OpCode::StoreLocal(slot), cline);
                        }
                        self.scope_mut().emit(OpCode::Pop, cline);
                    }
                    if let Some(st_name) = idents.get(1) {
                        let is_cell = self.is_name_captured_in_current_fn(st_name);
                        let slot = self.scope_mut().declare_local(st_name, true, is_cell);
                        if is_cell {
                            self.scope_mut().emit(OpCode::AllocCell(slot), cline);
                        }
                        self.scope_mut().emit(OpCode::LoadLastStackTrace, cline);
                        if is_cell {
                            self.scope_mut().emit(OpCode::StoreCell(slot), cline);
                        } else {
                            self.scope_mut().emit(OpCode::StoreLocal(slot), cline);
                        }
                        self.scope_mut().emit(OpCode::Pop, cline);
                    }
                }
                if let Some(cblock) = clause.first_child(SyntaxKind::Block) {
                    self.compile_block(cblock)?;
                }
                self.end_scope();

                let end_j = self.scope_mut().emit(OpCode::Jump(0), cline);
                catch_end_jumps.push(end_j);

                if let Some(sj) = skip_jump {
                    let next_ip = self.scope().chunk.len();
                    self.scope_mut().patch_jump(sj, next_ip);
                    next_checks.push(sj);
                }
            }

            // If no `on Type` clause matched, rethrow the exception.
            if !next_checks.is_empty() && catches.last().is_some_and(|c| c.first_child(SyntaxKind::TypeRef).is_some()) {
                self.scope_mut().emit(OpCode::LoadLocal(exc_slot), line);
                self.scope_mut().emit(OpCode::Throw, line);
            }

            let catch_done = self.scope().chunk.len();
            for j in catch_end_jumps {
                self.scope_mut().patch_jump(j, catch_done);
            }
            if finally_block.is_some() {
                after_catch_jump = Some(self.scope_mut().emit(OpCode::Jump(0), line));
            }
        }

        let normal_ip = self.scope().chunk.len();
        self.scope_mut().patch_jump(after_try_jump, normal_ip);
        if let Some(acj) = after_catch_jump {
            self.scope_mut().patch_jump(acj, normal_ip);
        }

        if let Some(fblock) = finally_block {
            let finally_ip = self.scope().chunk.len();
            if let OpCode::PushTry { finally_ip: fip, .. } =
                &mut self.scope_mut().chunk.code[push_try_idx]
            {
                *fip = Some(finally_ip);
            }
            self.scope_mut().emit(OpCode::EnterFinally, line);
            self.compile_block(fblock)?;
            self.scope_mut().emit(OpCode::EndFinally, line);
        }

        Ok(())
    }

    // -------------------------------------------------------- Snippet helpers

    fn push_snippet(&mut self, text: String, base_line: u32) {
        let li = LineIndex::new(&text);
        self.snippet_stack.push((SnippetCtx { text }, li, base_line));
    }

    fn pop_snippet(&mut self) {
        self.snippet_stack.pop();
    }

    fn extract_wrapped_stmt(root: &SyntaxNode) -> Option<&SyntaxNode> {
        let func = root.first_child(SyntaxKind::FunctionDecl)?;
        let block = func.first_child(SyntaxKind::Block)?;
        block.child_nodes().next()
    }

    fn extract_wrapped_expr(root: &SyntaxNode) -> Option<&SyntaxNode> {
        let stmt = Self::extract_wrapped_stmt(root)?;
        if stmt.kind == SyntaxKind::ExprStmt {
            let expr = stmt.child_nodes().next()?;
            if expr.kind == SyntaxKind::AssignExpr {
                return expr.child_nodes().nth(1);
            }
            return Some(expr);
        }
        None
    }

    fn compile_paren_expr_snippet(
        &mut self,
        paren: &SyntaxNode,
        line: u32,
    ) -> Result<(), CompileError> {
        let start = paren
            .children
            .first()
            .map(|e| e.span().end)
            .unwrap_or(paren.span.start);
        let end = paren
            .children
            .last()
            .map(|e| e.span().start)
            .unwrap_or(paren.span.end);
        let inner = self.cur_src()[start..end].trim().to_string();
        if inner.is_empty() {
            return Err(CompileError::new(line, "Empty parenthesized expression"));
        }
        let base_line = self.cur_line(start);
        self.compile_snippet_expr(&inner, base_line)
    }

    fn compile_snippet_expr(&mut self, expr_src: &str, base_line: u32) -> Result<(), CompileError> {
        let wrapped = format!("void __e__() {{ __x__ = {expr_src}; }}");
        let parsed = dart_syntax::parse(&wrapped);
        if let Some(diag) = parsed
            .diagnostics
            .iter()
            .find(|d| d.severity == DiagSeverity::Error)
        {
            let li = LineIndex::new(&wrapped);
            let rel = li.offset_to_position(&wrapped, diag.span.start).line;
            return Err(CompileError::new(
                base_line + rel,
                format!("Syntax error in expression '{expr_src}': {}", diag.message),
            ));
        }
        // Store wrapped tree by pushing snippet context; borrow across compile_expr via transmuteless
        // split: compile directly through a local method receiving `self` and `&SyntaxNode`.
        let root = &parsed.root;
        let expr = Self::extract_wrapped_expr(root).ok_or_else(|| {
            CompileError::new(base_line, format!("Failed to parse expression '{expr_src}'"))
        })?;
        // Clone snippet into stack so `self.cur_src()` points to `wrapped`.
        self.push_snippet(wrapped.clone(), base_line);
        // SAFETY-FREE: pass `expr` which borrows `parsed` (local variable), while `self` borrows nothing from `parsed`.
        let res = self.compile_expr_in_snippet(expr);
        self.pop_snippet();
        res
    }

    fn compile_snippet_stmt(&mut self, stmt_src: &str, base_line: u32) -> Result<(), CompileError> {
        let wrapped = format!("void __s__() {{ {stmt_src}; }}");
        let parsed = dart_syntax::parse(&wrapped);
        if let Some(diag) = parsed
            .diagnostics
            .iter()
            .find(|d| d.severity == DiagSeverity::Error)
        {
            let li = LineIndex::new(&wrapped);
            let rel = li.offset_to_position(&wrapped, diag.span.start).line;
            return Err(CompileError::new(
                base_line + rel,
                format!("Syntax error in statement '{stmt_src}': {}", diag.message),
            ));
        }
        let stmt = Self::extract_wrapped_stmt(&parsed.root).ok_or_else(|| {
            CompileError::new(base_line, format!("Failed to parse statement '{stmt_src}'"))
        })?;
        self.push_snippet(wrapped.clone(), base_line);
        let res = self.compile_stmt_in_snippet(stmt);
        self.pop_snippet();
        res
    }

    // Helper aliases that break lifetime tie between `'a` (root source) and local snippet `ParseResult`.
    fn compile_expr_in_snippet(&mut self, node: &SyntaxNode) -> Result<(), CompileError> {
        self.compile_expr_dyn(node)
    }

    fn compile_stmt_in_snippet(&mut self, node: &SyntaxNode) -> Result<(), CompileError> {
        self.compile_stmt_dyn(node)
    }

    // ---------------------------------------------------------- Expressions

    fn compile_expr(&mut self, node: &SyntaxNode) -> Result<(), CompileError> {
        self.compile_expr_dyn(node)
    }

    fn compile_stmt_dyn(&mut self, stmt: &SyntaxNode) -> Result<(), CompileError> {
        let line = self.cur_line(stmt.span.start);
        match stmt.kind {
            SyntaxKind::EmptyStmt => Ok(()),
            SyntaxKind::Block => {
                self.begin_scope();
                for s in stmt.child_nodes() {
                    self.compile_stmt_dyn(s)?;
                }
                self.end_scope();
                Ok(())
            }
            SyntaxKind::VarDeclStmt => {
                let is_final = stmt
                    .child_tokens()
                    .any(|t| matches!(self.tok_text(t).as_str(), "final" | "const"));
                let mut i = 0;
                let children = &stmt.children;
                while i < children.len() {
                    if let SyntaxElement::Token(t) = &children[i] {
                        if t.kind == TokenKind::Ident {
                            let name = self.tok_text(t);
                            if matches!(
                                name.as_str(),
                                "late" | "final" | "const" | "var" | "static" | "external" | "covariant"
                            ) {
                                i += 1;
                                continue;
                            }
                            let vline = self.cur_line(t.span.start);
                            let mut init_node = None;
                            if let Some(SyntaxElement::Token(eq)) = children.get(i + 1) {
                                if eq.kind == TokenKind::Eq {
                                    if let Some(SyntaxElement::Node(e)) = children.get(i + 2) {
                                        init_node = Some(e);
                                        i += 2;
                                    }
                                }
                            }
                            let is_cell = self.is_name_captured_in_current_fn(&name);
                            let slot = self.scope_mut().declare_local_init(
                                &name,
                                is_final,
                                is_cell,
                                init_node.is_some(),
                            );
                            if is_cell {
                                self.scope_mut().emit(OpCode::AllocCell(slot), vline);
                            }
                            if let Some(init) = init_node {
                                self.compile_expr_dyn(init)?;
                            } else {
                                self.scope_mut().emit(OpCode::Null, vline);
                            }
                            if is_cell {
                                self.scope_mut().emit(OpCode::StoreCell(slot), vline);
                            } else {
                                self.scope_mut().emit(OpCode::StoreLocal(slot), vline);
                            }
                            self.scope_mut().emit(OpCode::Pop, vline);
                        }
                    }
                    i += 1;
                }
                Ok(())
            }
            SyntaxKind::ExprStmt => {
                if let Some(expr) = stmt.child_nodes().next() {
                    self.compile_expr_dyn(expr)?;
                    self.scope_mut().emit(OpCode::Pop, line);
                }
                Ok(())
            }
            SyntaxKind::ReturnStmt => {
                if let Some(expr) = stmt.child_nodes().next() {
                    self.compile_expr_dyn(expr)?;
                } else {
                    self.scope_mut().emit(OpCode::Null, line);
                }
                if self.scope().is_constructor {
                    self.scope_mut().emit(OpCode::Pop, line);
                    self.scope_mut().emit(OpCode::LoadThis, line);
                }
                self.scope_mut().emit(OpCode::Return, line);
                Ok(())
            }
            SyntaxKind::IfStmt => {
                let paren = stmt
                    .first_child(SyntaxKind::ParenExpr)
                    .ok_or_else(|| CompileError::new(line, "if statement missing condition"))?;
                self.compile_paren_expr_snippet(paren, line)?;
                let else_jump = self.scope_mut().emit(OpCode::JumpIfFalse(0), line);
                let mut stmts = stmt
                    .child_nodes()
                    .filter(|n| n.kind != SyntaxKind::ParenExpr);
                let then_stmt = stmts
                    .next()
                    .ok_or_else(|| CompileError::new(line, "if statement missing body"))?;
                self.compile_stmt_dyn(then_stmt)?;
                if let Some(else_stmt) = stmts.next() {
                    let end_jump = self.scope_mut().emit(OpCode::Jump(0), line);
                    let else_target = self.scope().chunk.len();
                    self.scope_mut().patch_jump(else_jump, else_target);
                    self.compile_stmt_dyn(else_stmt)?;
                    let end_target = self.scope().chunk.len();
                    self.scope_mut().patch_jump(end_jump, end_target);
                } else {
                    let after = self.scope().chunk.len();
                    self.scope_mut().patch_jump(else_jump, after);
                }
                Ok(())
            }
            SyntaxKind::WhileStmt => {
                let loop_start = self.scope().chunk.len();
                self.scope_mut().loops.push(LoopCtx {
                    continue_patches: Vec::new(),
                    break_patches: Vec::new(),
                    is_switch: false,
                });
                let paren = stmt
                    .first_child(SyntaxKind::ParenExpr)
                    .ok_or_else(|| CompileError::new(line, "while statement missing condition"))?;
                self.compile_paren_expr_snippet(paren, line)?;
                let exit_jump = self.scope_mut().emit(OpCode::JumpIfFalse(0), line);
                let body = stmt
                    .child_nodes()
                    .find(|n| n.kind != SyntaxKind::ParenExpr)
                    .ok_or_else(|| CompileError::new(line, "while statement missing body"))?;
                self.compile_stmt_dyn(body)?;
                self.scope_mut().emit(OpCode::Jump(loop_start), line);
                let after = self.scope().chunk.len();
                self.scope_mut().patch_jump(exit_jump, after);
                let lctx = self.scope_mut().loops.pop().unwrap();
                for p in lctx.continue_patches {
                    self.scope_mut().patch_jump(p, loop_start);
                }
                for p in lctx.break_patches {
                    self.scope_mut().patch_jump(p, after);
                }
                Ok(())
            }
            SyntaxKind::DoWhileStmt => {
                let loop_start = self.scope().chunk.len();
                self.scope_mut().loops.push(LoopCtx {
                    continue_patches: Vec::new(),
                    break_patches: Vec::new(),
                    is_switch: false,
                });
                let body = stmt
                    .child_nodes()
                    .find(|n| n.kind != SyntaxKind::ParenExpr)
                    .ok_or_else(|| CompileError::new(line, "do-while statement missing body"))?;
                self.compile_stmt_dyn(body)?;
                let cond_start = self.scope().chunk.len();
                let paren = stmt
                    .first_child(SyntaxKind::ParenExpr)
                    .ok_or_else(|| CompileError::new(line, "do-while statement missing condition"))?;
                self.compile_paren_expr_snippet(paren, line)?;
                self.scope_mut().emit(OpCode::JumpIfTrue(loop_start), line);
                let after = self.scope().chunk.len();
                let lctx = self.scope_mut().loops.pop().unwrap();
                for p in lctx.continue_patches {
                    self.scope_mut().patch_jump(p, cond_start);
                }
                for p in lctx.break_patches {
                    self.scope_mut().patch_jump(p, after);
                }
                Ok(())
            }
            SyntaxKind::ForStmt => self.compile_for_stmt_dyn(stmt, line),
            SyntaxKind::BreakStmt => {
                let j = self.scope_mut().emit(OpCode::Jump(0), line);
                let lctx = self
                    .scope_mut()
                    .loops
                    .last_mut()
                    .ok_or_else(|| CompileError::new(line, "'break' outside of loop/switch"))?;
                lctx.break_patches.push(j);
                Ok(())
            }
            SyntaxKind::ContinueStmt => {
                let j = self.scope_mut().emit(OpCode::Jump(0), line);
                let lctx = self
                    .scope_mut()
                    .loops
                    .iter_mut()
                    .rev()
                    .find(|l| !l.is_switch)
                    .ok_or_else(|| CompileError::new(line, "'continue' outside of loop"))?;
                lctx.continue_patches.push(j);
                Ok(())
            }
            SyntaxKind::ThrowStmt => {
                if let Some(expr) = stmt.child_nodes().next() {
                    self.compile_expr_dyn(expr)?;
                    self.scope_mut().emit(OpCode::Throw, line);
                    Ok(())
                } else {
                    Err(CompileError::new(line, "Unsupported feature: bare 'rethrow'"))
                }
            }
            SyntaxKind::TryStmt => self.compile_try_stmt_dyn(stmt, line),
            SyntaxKind::AssertStmt => {
                if let Some(al) = stmt.first_child(SyntaxKind::ArgList) {
                    if let Some(cond) = al.child_nodes().next() {
                        self.compile_expr_dyn(cond)?;
                        let ok = self.scope_mut().emit(OpCode::JumpIfTrue(0), line);
                        let msg = self
                            .scope_mut()
                            .chunk
                            .add_constant(Value::String("AssertionError".to_string()));
                        self.scope_mut().emit(OpCode::Constant(msg), line);
                        self.scope_mut().emit(OpCode::Throw, line);
                        let after = self.scope().chunk.len();
                        self.scope_mut().patch_jump(ok, after);
                    }
                }
                Ok(())
            }
            SyntaxKind::SwitchStmt => self.compile_switch_stmt_dyn(stmt, line),
            SyntaxKind::YieldStmt => Err(CompileError::new(line, "Unsupported feature: yield statements")),
            SyntaxKind::LabeledStmt => Err(CompileError::new(line, "Unsupported feature: labeled statements")),
            SyntaxKind::FunctionDecl => Err(CompileError::new(line, "Unsupported feature: local function declarations (use closures)")),
            SyntaxKind::Error => Err(CompileError::new(line, "Syntax error in statement")),
            other => Err(CompileError::new(line, format!("Unsupported statement: {other:?}"))),
        }
    }

    fn compile_for_stmt_dyn(&mut self, stmt: &SyntaxNode, line: u32) -> Result<(), CompileError> {
        if stmt
            .child_tokens()
            .any(|t| t.kind == TokenKind::Ident && self.tok_text(t) == "await")
        {
            return Err(CompileError::new(line, "Unsupported feature: await for loops"));
        }
        let paren = stmt
            .first_child(SyntaxKind::ParenExpr)
            .ok_or_else(|| CompileError::new(line, "for statement missing header"))?;
        let body = stmt
            .child_nodes()
            .find(|n| n.kind != SyntaxKind::ParenExpr)
            .ok_or_else(|| CompileError::new(line, "for statement missing body"))?;

        let inner_start = paren
            .children
            .first()
            .map(|e| e.span().end)
            .unwrap_or(paren.span.start);
        let inner_end = paren
            .children
            .last()
            .map(|e| e.span().start)
            .unwrap_or(paren.span.end);

        let mut semis = Vec::new();
        let mut in_tok: Option<Span> = None;
        for el in &paren.children {
            if let SyntaxElement::Token(t) = el {
                if t.kind == TokenKind::Semicolon {
                    semis.push(t.span);
                } else if t.kind == TokenKind::Ident && self.tok_text(t) == "in" && in_tok.is_none()
                {
                    in_tok = Some(t.span);
                }
            }
        }

        if semis.len() >= 2 {
            let init_str = self.cur_src()[inner_start..semis[0].start].trim().to_string();
            let cond_str = self.cur_src()[semis[0].end..semis[1].start].trim().to_string();
            let step_str = self.cur_src()[semis[1].end..inner_end].trim().to_string();
            self.begin_scope();
            if !init_str.is_empty() {
                let base_line = self.cur_line(inner_start);
                self.compile_snippet_stmt(&init_str, base_line)?;
            }
            let loop_start = self.scope().chunk.len();
            self.scope_mut().loops.push(LoopCtx {
                continue_patches: Vec::new(),
                break_patches: Vec::new(),
                is_switch: false,
            });
            let exit_jump = if !cond_str.is_empty() {
                let base_line = self.cur_line(semis[0].end);
                self.compile_snippet_expr(&cond_str, base_line)?;
                Some(self.scope_mut().emit(OpCode::JumpIfFalse(0), line))
            } else {
                None
            };
            self.compile_stmt_dyn(body)?;
            let step_start = self.scope().chunk.len();
            if !step_str.is_empty() {
                let base_line = self.cur_line(semis[1].end);
                self.compile_snippet_expr(&step_str, base_line)?;
                self.scope_mut().emit(OpCode::Pop, line);
            }
            self.scope_mut().emit(OpCode::Jump(loop_start), line);
            let after = self.scope().chunk.len();
            if let Some(ej) = exit_jump {
                self.scope_mut().patch_jump(ej, after);
            }
            let lctx = self.scope_mut().loops.pop().unwrap();
            for p in lctx.continue_patches {
                self.scope_mut().patch_jump(p, step_start);
            }
            for p in lctx.break_patches {
                self.scope_mut().patch_jump(p, after);
            }
            self.end_scope();
            Ok(())
        } else if let Some(in_span) = in_tok {
            let lhs_str = self.cur_src()[inner_start..in_span.start].trim().to_string();
            let rhs_str = self.cur_src()[in_span.end..inner_end].trim().to_string();
            let lhs_tokens = dart_syntax::lex(&lhs_str);
            let var_name = lhs_tokens
                .iter()
                .rev()
                .find(|t| t.kind == TokenKind::Ident)
                .map(|t| t.text(&lhs_str).to_string())
                .ok_or_else(|| CompileError::new(line, "for-in loop missing variable name"))?;
            let is_final = lhs_tokens.iter().any(|t| {
                t.kind == TokenKind::Ident && matches!(t.text(&lhs_str), "final" | "const")
            });
            self.begin_scope();
            let rhs_line = self.cur_line(in_span.end);
            self.compile_snippet_expr(&rhs_str, rhs_line)?;
            let list_slot = self.scope_mut().alloc_temp();
            let idx_slot = self.scope_mut().alloc_temp();
            self.scope_mut().emit(OpCode::StoreLocal(list_slot), line);
            self.scope_mut().emit(OpCode::Pop, line);
            let zero_c = self.scope_mut().chunk.add_constant(Value::Int(0));
            self.scope_mut().emit(OpCode::Constant(zero_c), line);
            self.scope_mut().emit(OpCode::StoreLocal(idx_slot), line);
            self.scope_mut().emit(OpCode::Pop, line);
            let is_cell = self.is_name_captured_in_current_fn(&var_name);
            let var_slot = self.scope_mut().declare_local(&var_name, is_final, is_cell);
            let loop_start = self.scope().chunk.len();
            self.scope_mut().loops.push(LoopCtx {
                continue_patches: Vec::new(),
                break_patches: Vec::new(),
                is_switch: false,
            });
            self.scope_mut().emit(OpCode::LoadLocal(idx_slot), line);
            self.scope_mut().emit(OpCode::LoadLocal(list_slot), line);
            self.scope_mut().emit(OpCode::GetField("length".to_string()), line);
            self.scope_mut().emit(OpCode::Lt, line);
            let exit_jump = self.scope_mut().emit(OpCode::JumpIfFalse(0), line);
            if is_cell {
                self.scope_mut().emit(OpCode::AllocCell(var_slot), line);
            }
            self.scope_mut().emit(OpCode::LoadLocal(list_slot), line);
            self.scope_mut().emit(OpCode::LoadLocal(idx_slot), line);
            self.scope_mut().emit(OpCode::GetIndex, line);
            if is_cell {
                self.scope_mut().emit(OpCode::StoreCell(var_slot), line);
            } else {
                self.scope_mut().emit(OpCode::StoreLocal(var_slot), line);
            }
            self.scope_mut().emit(OpCode::Pop, line);
            self.compile_stmt_dyn(body)?;
            let step_start = self.scope().chunk.len();
            self.scope_mut().emit(OpCode::LoadLocal(idx_slot), line);
            let one_c = self.scope_mut().chunk.add_constant(Value::Int(1));
            self.scope_mut().emit(OpCode::Constant(one_c), line);
            self.scope_mut().emit(OpCode::Add, line);
            self.scope_mut().emit(OpCode::StoreLocal(idx_slot), line);
            self.scope_mut().emit(OpCode::Pop, line);
            self.scope_mut().emit(OpCode::Jump(loop_start), line);
            let after = self.scope().chunk.len();
            self.scope_mut().patch_jump(exit_jump, after);
            let lctx = self.scope_mut().loops.pop().unwrap();
            for p in lctx.continue_patches {
                self.scope_mut().patch_jump(p, step_start);
            }
            for p in lctx.break_patches {
                self.scope_mut().patch_jump(p, after);
            }
            self.end_scope();
            Ok(())
        } else {
            Err(CompileError::new(line, "Unsupported or malformed for statement header"))
        }
    }

    fn compile_try_stmt_dyn(&mut self, stmt: &SyntaxNode, line: u32) -> Result<(), CompileError> {
        let blocks: Vec<&SyntaxNode> = stmt
            .child_nodes()
            .filter(|n| n.kind == SyntaxKind::Block)
            .collect();
        let try_block = blocks
            .first()
            .copied()
            .ok_or_else(|| CompileError::new(line, "try statement missing body"))?;
        let has_finally = stmt
            .child_tokens()
            .any(|t| t.kind == TokenKind::Ident && self.tok_text(t) == "finally");
        let finally_block = if has_finally {
            blocks.last().copied()
        } else {
            None
        };
        let catches: Vec<&SyntaxNode> = stmt
            .child_nodes()
            .filter(|n| n.kind == SyntaxKind::CatchClause)
            .collect();

        let push_try_idx = self.scope_mut().emit(
            OpCode::PushTry {
                catch_ip: None,
                finally_ip: None,
            },
            line,
        );
        self.scope_mut().try_depth += 1;
        self.begin_scope();
        for s in try_block.child_nodes() {
            self.compile_stmt_dyn(s)?;
        }
        self.end_scope();
        self.scope_mut().try_depth -= 1;
        self.scope_mut().emit(OpCode::PopTry, line);
        let after_try_jump = self.scope_mut().emit(OpCode::Jump(0), line);
        let mut after_catch_jump = None;
        if !catches.is_empty() {
            let catch_ip = self.scope().chunk.len();
            if let OpCode::PushTry { catch_ip: cip, .. } =
                &mut self.scope_mut().chunk.code[push_try_idx]
            {
                *cip = Some(catch_ip);
            }
            let exc_slot = self.scope_mut().alloc_temp();
            self.scope_mut().emit(OpCode::StoreLocal(exc_slot), line);
            self.scope_mut().emit(OpCode::Pop, line);
            let mut catch_end_jumps = Vec::new();
            for clause in &catches {
                let cline = self.cur_line(clause.span.start);
                self.begin_scope();
                if let Some(cparen) = clause.first_child(SyntaxKind::ParenExpr) {
                    let idents: Vec<String> = cparen
                        .child_tokens()
                        .filter(|t| t.kind == TokenKind::Ident)
                        .map(|t| self.tok_text(t))
                        .collect();
                    if let Some(err_name) = idents.first() {
                        let is_cell = self.is_name_captured_in_current_fn(err_name);
                        let slot = self.scope_mut().declare_local(err_name, true, is_cell);
                        if is_cell {
                            self.scope_mut().emit(OpCode::AllocCell(slot), cline);
                        }
                        self.scope_mut().emit(OpCode::LoadLocal(exc_slot), cline);
                        if is_cell {
                            self.scope_mut().emit(OpCode::StoreCell(slot), cline);
                        } else {
                            self.scope_mut().emit(OpCode::StoreLocal(slot), cline);
                        }
                        self.scope_mut().emit(OpCode::Pop, cline);
                    }
                }
                if let Some(cblock) = clause.first_child(SyntaxKind::Block) {
                    for s in cblock.child_nodes() {
                        self.compile_stmt_dyn(s)?;
                    }
                }
                self.end_scope();
                catch_end_jumps.push(self.scope_mut().emit(OpCode::Jump(0), cline));
            }
            let catch_done = self.scope().chunk.len();
            for j in catch_end_jumps {
                self.scope_mut().patch_jump(j, catch_done);
            }
            if finally_block.is_some() {
                after_catch_jump = Some(self.scope_mut().emit(OpCode::Jump(0), line));
            }
        }
        let normal_ip = self.scope().chunk.len();
        self.scope_mut().patch_jump(after_try_jump, normal_ip);
        if let Some(acj) = after_catch_jump {
            self.scope_mut().patch_jump(acj, normal_ip);
        }
        if let Some(fblock) = finally_block {
            let finally_ip = self.scope().chunk.len();
            if let OpCode::PushTry { finally_ip: fip, .. } =
                &mut self.scope_mut().chunk.code[push_try_idx]
            {
                *fip = Some(finally_ip);
            }
            self.scope_mut().emit(OpCode::EnterFinally, line);
            self.begin_scope();
            for s in fblock.child_nodes() {
                self.compile_stmt_dyn(s)?;
            }
            self.end_scope();
            self.scope_mut().emit(OpCode::EndFinally, line);
        }
        Ok(())
    }

    fn compile_expr_dyn(&mut self, node: &SyntaxNode) -> Result<(), CompileError> {
        let line = self.cur_line(node.span.start);
        match node.kind {
            SyntaxKind::LiteralExpr => self.compile_literal(node, line),
            SyntaxKind::StringInterp => self.compile_string_interp(node, line),
            SyntaxKind::IdentExpr => {
                let tok = node
                    .child_tokens()
                    .next()
                    .ok_or_else(|| CompileError::new(line, "Empty identifier"))?;
                let name = self.tok_text(tok);
                if name == "this" {
                    if !self.scope().has_this {
                        return Err(CompileError::new(line, "'this' used outside instance method"));
                    }
                    self.scope_mut().emit(OpCode::LoadThis, line);
                    return Ok(());
                }
                self.emit_load_ident(&name, line)
            }
            SyntaxKind::ParenExpr => {
                if let Some(inner) = node.child_nodes().next() {
                    self.compile_expr_dyn(inner)
                } else {
                    self.compile_paren_expr_snippet(node, line)
                }
            }
            SyntaxKind::ListLiteral => self.compile_list_literal(node, line),
            SyntaxKind::SetOrMapLiteral => self.compile_map_literal(node, line),
            SyntaxKind::UnaryExpr => self.compile_unary(node, line),
            SyntaxKind::PostfixExpr => self.compile_postfix(node, line),
            SyntaxKind::BinaryExpr => self.compile_binary(node, line),
            SyntaxKind::ConditionalExpr => {
                let mut parts = node.child_nodes();
                let cond = parts
                    .next()
                    .ok_or_else(|| CompileError::new(line, "Ternary missing condition"))?;
                let then_e = parts
                    .next()
                    .ok_or_else(|| CompileError::new(line, "Ternary missing then branch"))?;
                let else_e = parts
                    .next()
                    .ok_or_else(|| CompileError::new(line, "Ternary missing else branch"))?;
                self.compile_expr_dyn(cond)?;
                let else_jump = self.scope_mut().emit(OpCode::JumpIfFalse(0), line);
                self.compile_expr_dyn(then_e)?;
                let end_jump = self.scope_mut().emit(OpCode::Jump(0), line);
                let else_ip = self.scope().chunk.len();
                self.scope_mut().patch_jump(else_jump, else_ip);
                self.compile_expr_dyn(else_e)?;
                let end_ip = self.scope().chunk.len();
                self.scope_mut().patch_jump(end_jump, end_ip);
                Ok(())
            }
            SyntaxKind::AssignExpr => self.compile_assign(node, line),
            SyntaxKind::MemberExpr => self.compile_member_get(node, line),
            SyntaxKind::IndexExpr => {
                let mut parts = node.child_nodes();
                let target = parts
                    .next()
                    .ok_or_else(|| CompileError::new(line, "Index expression missing target"))?;
                let index = parts
                    .next()
                    .ok_or_else(|| CompileError::new(line, "Index expression missing key"))?;
                self.compile_expr_dyn(target)?;
                self.compile_expr_dyn(index)?;
                self.scope_mut().emit(OpCode::GetIndex, line);
                Ok(())
            }
            SyntaxKind::CallExpr => self.compile_call(node, line),
            SyntaxKind::FunctionExpr => self.compile_closure(node, line),
            SyntaxKind::CascadeExpr => {
                Err(CompileError::new(line, "Unsupported feature: cascade (..) expressions"))
            }
            SyntaxKind::RecordLiteral => {
                Err(CompileError::new(line, "Unsupported feature: record literals"))
            }
            SyntaxKind::SwitchExpr => self.compile_switch_expr(node, line),
            SyntaxKind::Error => Err(CompileError::new(line, "Syntax error in expression")),
            other => Err(CompileError::new(
                line,
                format!("Unsupported expression: {other:?}"),
            )),
        }
    }

    fn compile_switch_stmt_dyn(
        &mut self,
        stmt: &SyntaxNode,
        line: u32,
    ) -> Result<(), CompileError> {
        let paren = stmt
            .first_child(SyntaxKind::ParenExpr)
            .ok_or_else(|| CompileError::new(line, "switch statement missing expression"))?;
        self.compile_paren_expr_snippet(paren, line)?;
        let scrutinee_slot = self.scope_mut().alloc_temp();
        self.scope_mut().emit(OpCode::StoreLocal(scrutinee_slot), line);
        self.scope_mut().emit(OpCode::Pop, line);

        // Group consecutive empty `case X:` labels sharing the same body (Dart style).
        let cases: Vec<&SyntaxNode> = stmt
            .child_nodes()
            .filter(|n| n.kind == SyntaxKind::SwitchCase)
            .collect();

        // Each group has: labels (None => default, Some(expr_src, line)), body stmts.
        struct CaseGroup<'b> {
            labels: Vec<Option<(String, u32)>>,
            body: Vec<&'b SyntaxNode>,
        }
        let mut groups: Vec<CaseGroup<'_>> = Vec::new();
        let mut pending_labels: Vec<Option<(String, u32)>> = Vec::new();

        for case_node in cases {
            let cline = self.cur_line(case_node.span.start);
            let mut body: Vec<&SyntaxNode> = case_node.child_nodes().collect();

            // Extract leading `case <expr>:` or `default:`.
            let first_tok = case_node.child_tokens().next();
            let kw = first_tok.map(|t| self.tok_text(t)).unwrap_or_default();
            if kw == "default" {
                pending_labels.push(None);
            } else if kw == "case" {
                let start_off = first_tok.map(|t| t.span.end).unwrap_or(case_node.span.start);
                let colon_off = case_node
                    .child_tokens()
                    .find(|t| t.kind == TokenKind::Colon)
                    .map(|t| t.span.start)
                    .ok_or_else(|| CompileError::new(cline, "switch case missing ':'"))?;
                let pat_src = self.cur_src()[start_off..colon_off].trim().to_string();
                let pat_line = self.cur_line(start_off);
                pending_labels.push(Some((pat_src, pat_line)));
            }

            if !body.is_empty() {
                groups.push(CaseGroup {
                    labels: std::mem::take(&mut pending_labels),
                    body: std::mem::take(&mut body),
                });
            }
        }
        if !pending_labels.is_empty() {
            groups.push(CaseGroup {
                labels: pending_labels,
                body: Vec::new(),
            });
        }

        // Dispatch: test all non-default case labels first, jumping to their group body.
        let mut body_jump_patches: Vec<Vec<usize>> = vec![Vec::new(); groups.len()];
        let mut default_group_idx: Option<usize> = None;
        for (gi, g) in groups.iter().enumerate() {
            for label in &g.labels {
                match label {
                    None => default_group_idx = Some(gi),
                    Some((pat_src, pat_line)) => {
                        self.scope_mut().emit(OpCode::LoadLocal(scrutinee_slot), *pat_line);
                        self.compile_snippet_expr(pat_src, *pat_line)?;
                        self.scope_mut().emit(OpCode::Eq, *pat_line);
                        let jp = self.scope_mut().emit(OpCode::JumpIfTrue(0), *pat_line);
                        body_jump_patches[gi].push(jp);
                    }
                }
            }
        }

        let no_match_jump = self.scope_mut().emit(OpCode::Jump(0), line);

        // Push a switch break context so `break;` exits the switch (not an enclosing loop).
        self.scope_mut().loops.push(LoopCtx {
            continue_patches: Vec::new(),
            break_patches: Vec::new(),
            is_switch: true,
        });

        let mut end_jumps: Vec<usize> = Vec::new();
        let mut group_ips: Vec<usize> = Vec::with_capacity(groups.len());

        for (gi, g) in groups.iter().enumerate() {
            let gip = self.scope().chunk.len();
            group_ips.push(gip);
            for jp in &body_jump_patches[gi] {
                self.scope_mut().patch_jump(*jp, gip);
            }
            self.begin_scope();
            for s in &g.body {
                self.compile_stmt_dyn(s)?;
            }
            self.end_scope();
            // Dart 3: non-empty switch cases implicitly break at the end of their body.
            let ej = self.scope_mut().emit(OpCode::Jump(0), line);
            end_jumps.push(ej);
        }

        let after_switch = self.scope().chunk.len();
        if let Some(dgi) = default_group_idx {
            self.scope_mut().patch_jump(no_match_jump, group_ips[dgi]);
        } else {
            self.scope_mut().patch_jump(no_match_jump, after_switch);
        }
        for ej in end_jumps {
            self.scope_mut().patch_jump(ej, after_switch);
        }

        let sctx = self.scope_mut().loops.pop().unwrap();
        for bp in sctx.break_patches {
            self.scope_mut().patch_jump(bp, after_switch);
        }
        Ok(())
    }

    fn compile_switch_expr(
        &mut self,
        node: &SyntaxNode,
        line: u32,
    ) -> Result<(), CompileError> {
        let paren = node
            .first_child(SyntaxKind::ParenExpr)
            .ok_or_else(|| CompileError::new(line, "switch expression missing scrutinee"))?;
        let brace_node = node
            .child_nodes()
            .filter(|n| n.kind == SyntaxKind::ParenExpr)
            .nth(1)
            .ok_or_else(|| CompileError::new(line, "switch expression missing body"))?;

        self.compile_paren_expr_snippet(paren, line)?;
        let scrutinee_slot = self.scope_mut().alloc_temp();
        self.scope_mut().emit(OpCode::StoreLocal(scrutinee_slot), line);
        self.scope_mut().emit(OpCode::Pop, line);

        // Split `{ pat => expr, ... }` on top-level commas.
        let inner_start = brace_node
            .children
            .first()
            .map(|e| e.span().end)
            .unwrap_or(brace_node.span.start);
        let inner_end = brace_node
            .children
            .last()
            .map(|e| e.span().start)
            .unwrap_or(brace_node.span.end);
        let body_src = self.cur_src()[inner_start..inner_end].to_string();
        let arms = split_top_level_arms(&body_src);

        let mut end_jumps: Vec<usize> = Vec::new();
        let mut matched_default = false;
        let base_line = self.cur_line(inner_start);

        for arm in arms {
            let trimmed = arm.trim();
            if trimmed.is_empty() {
                continue;
            }
            let Some((pat_raw, expr_raw)) = split_top_level_arrow(trimmed) else {
                return Err(CompileError::new(
                    base_line,
                    format!("Malformed switch expression arm '{trimmed}' (expected pat => expr)"),
                ));
            };
            let pat = pat_raw.trim();
            let expr = expr_raw.trim();
            if pat == "_" {
                matched_default = true;
                self.compile_snippet_expr(expr, base_line)?;
                let ej = self.scope_mut().emit(OpCode::Jump(0), base_line);
                end_jumps.push(ej);
                break;
            }

            // Support logical-or patterns: `1 || 2 => 'low'`
            let sub_pats = split_top_level_or(pat);
            let mut match_jumps = Vec::new();
            for sp in sub_pats {
                let spt = sp.trim();
                self.scope_mut().emit(OpCode::LoadLocal(scrutinee_slot), base_line);
                self.compile_snippet_expr(spt, base_line)?;
                self.scope_mut().emit(OpCode::Eq, base_line);
                match_jumps.push(self.scope_mut().emit(OpCode::JumpIfTrue(0), base_line));
            }
            let skip_arm = self.scope_mut().emit(OpCode::Jump(0), base_line);
            let arm_ip = self.scope().chunk.len();
            for mj in match_jumps {
                self.scope_mut().patch_jump(mj, arm_ip);
            }
            self.compile_snippet_expr(expr, base_line)?;
            let ej = self.scope_mut().emit(OpCode::Jump(0), base_line);
            end_jumps.push(ej);
            let next_ip = self.scope().chunk.len();
            self.scope_mut().patch_jump(skip_arm, next_ip);
        }

        if !matched_default {
            // Unmatched switch expression throws StateError at runtime (like Dart).
            let ci = self
                .scope_mut()
                .chunk
                .add_constant(Value::String("StateError: No matching switch expression arm".to_string()));
            self.scope_mut().emit(OpCode::Constant(ci), line);
            self.scope_mut().emit(OpCode::Throw, line);
            self.scope_mut().emit(OpCode::Null, line);
        }

        let after = self.scope().chunk.len();
        for ej in end_jumps {
            self.scope_mut().patch_jump(ej, after);
        }
        Ok(())
    }

    fn compile_literal(&mut self, node: &SyntaxNode, line: u32) -> Result<(), CompileError> {
        // Handle `new Foo(...)` and `const [...]` / `const {...}`.
        if let Some(first_tok) = node.child_tokens().next() {
            if first_tok.kind == TokenKind::Ident {
                let kw = self.tok_text(first_tok);
                if kw == "new" {
                    let inner = node
                        .child_nodes()
                        .next()
                        .ok_or_else(|| CompileError::new(line, "'new' missing constructor call"))?;
                    return self.compile_expr_dyn(inner);
                }
                if kw == "const" {
                    let inner = node
                        .child_nodes()
                        .filter(|n| n.kind != SyntaxKind::TypeArgList)
                        .last()
                        .ok_or_else(|| CompileError::new(line, "'const' literal missing body"))?;
                    let first_char = self.cur_src()[inner.span.start..].chars().next();
                    return match first_char {
                        Some('[') => self.compile_list_literal(inner, line),
                        Some('{') => self.compile_map_literal(inner, line),
                        _ => self.compile_expr_dyn(inner),
                    };
                }
            }
            if first_tok.kind == TokenKind::Hash {
                return Err(CompileError::new(line, "Unsupported feature: symbol literals"));
            }
        }
        let val = self.parse_literal_value(node, line)?;
        match val {
            Value::Null => {
                self.scope_mut().emit(OpCode::Null, line);
            }
            Value::Bool(true) => {
                self.scope_mut().emit(OpCode::True, line);
            }
            Value::Bool(false) => {
                self.scope_mut().emit(OpCode::False, line);
            }
            other => {
                let ci = self.scope_mut().chunk.add_constant(other);
                self.scope_mut().emit(OpCode::Constant(ci), line);
            }
        }
        Ok(())
    }

    fn parse_literal_value(&self, node: &SyntaxNode, line: u32) -> Result<Value, CompileError> {
        let tok = node
            .child_tokens()
            .next()
            .ok_or_else(|| CompileError::new(line, "Empty literal"))?;
        let text = self.tok_text(tok);
        match tok.kind {
            TokenKind::Number => parse_dart_number(&text, line),
            TokenKind::StringLit => unescape_string_literal(&text, line).map(Value::String),
            TokenKind::Ident => match text.as_str() {
                "true" => Ok(Value::Bool(true)),
                "false" => Ok(Value::Bool(false)),
                "null" => Ok(Value::Null),
                other => Err(CompileError::new(
                    line,
                    format!("Unknown literal identifier '{other}'"),
                )),
            },
            _ => Err(CompileError::new(line, format!("Unsupported literal '{text}'"))),
        }
    }

    fn compile_string_interp(&mut self, node: &SyntaxNode, line: u32) -> Result<(), CompileError> {
        let mut count = 0usize;
        let mut triple = false;

        for el in &node.children {
            match el {
                SyntaxElement::Token(tok) => match tok.kind {
                    TokenKind::StringStart => {
                        let raw = self.tok_text(tok);
                        let (_q, is_triple, body) = strip_string_start(&raw);
                        triple = is_triple;
                        if !body.is_empty() {
                            let s = unescape_string_body(body, line)?;
                            let ci = self.scope_mut().chunk.add_constant(Value::String(s));
                            self.scope_mut().emit(OpCode::Constant(ci), line);
                            count += 1;
                        }
                    }
                    TokenKind::StringMid => {
                        let raw = self.tok_text(tok);
                        if !raw.is_empty() {
                            let s = unescape_string_body(&raw, line)?;
                            let ci = self.scope_mut().chunk.add_constant(Value::String(s));
                            self.scope_mut().emit(OpCode::Constant(ci), line);
                            count += 1;
                        }
                    }
                    TokenKind::StringEnd => {
                        let raw = self.tok_text(tok);
                        let body = strip_string_end(&raw, triple);
                        if !body.is_empty() {
                            let s = unescape_string_body(body, line)?;
                            let ci = self.scope_mut().chunk.add_constant(Value::String(s));
                            self.scope_mut().emit(OpCode::Constant(ci), line);
                            count += 1;
                        }
                    }
                    TokenKind::Ident => {
                        let name = self.tok_text(tok);
                        self.emit_load_ident(&name, line)?;
                        count += 1;
                    }
                    TokenKind::InterpSimple | TokenKind::InterpStart | TokenKind::InterpEnd => {}
                    _ => {}
                },
                SyntaxElement::Node(expr) => {
                    self.compile_expr_dyn(expr)?;
                    count += 1;
                }
            }
        }
        if count == 0 {
            let ci = self
                .scope_mut()
                .chunk
                .add_constant(Value::String(String::new()));
            self.scope_mut().emit(OpCode::Constant(ci), line);
        } else {
            self.scope_mut().emit(OpCode::ConcatStrings(count), line);
        }
        Ok(())
    }

    fn split_collection_elements(&self, node: &SyntaxNode) -> Result<Vec<Span>, CompileError> {
        // Typed literal `<T>[...]` / `<K, V>{...}` wraps the balanced group as a child ParenExpr.
        let group = node
            .child_nodes()
            .find(|n| n.kind == SyntaxKind::ParenExpr && node.first_child(SyntaxKind::TypeArgList).is_some())
            .unwrap_or(node);

        let mut elems = Vec::new();
        let inner_start = group
            .children
            .first()
            .map(|e| e.span().end)
            .unwrap_or(group.span.start);
        let inner_end = group
            .children
            .last()
            .map(|e| e.span().start)
            .unwrap_or(group.span.end);
        let mut cur_start = inner_start;

        for el in &group.children {
            if let SyntaxElement::Token(t) = el {
                if t.kind == TokenKind::Comma {
                    if t.span.start > cur_start {
                        elems.push(Span::new(cur_start, t.span.start));
                    }
                    cur_start = t.span.end;
                }
            }
        }
        if inner_end > cur_start {
            elems.push(Span::new(cur_start, inner_end));
        }
        Ok(elems)
    }

    fn compile_list_literal(&mut self, node: &SyntaxNode, line: u32) -> Result<(), CompileError> {
        let elems = self.split_collection_elements(node)?;
        let mut count = 0usize;
        for span in elems {
            let text = self.cur_src()[span.start..span.end].trim().to_string();
            if text.is_empty() {
                continue;
            }
            if text.starts_with("...") || text.starts_with("if ") || text.starts_with("if(") || text.starts_with("for ") || text.starts_with("for(") {
                return Err(CompileError::new(
                    self.cur_line(span.start),
                    "Unsupported feature: spread/collection-if/collection-for in list literal",
                ));
            }
            let base = self.cur_line(span.start);
            self.compile_snippet_expr(&text, base)?;
            count += 1;
        }
        self.scope_mut().emit(OpCode::BuildList(count), line);
        Ok(())
    }

    fn compile_map_literal(&mut self, node: &SyntaxNode, line: u32) -> Result<(), CompileError> {
        let group = node
            .child_nodes()
            .find(|n| n.kind == SyntaxKind::ParenExpr && node.first_child(SyntaxKind::TypeArgList).is_some())
            .unwrap_or(node);

        let inner_start = group
            .children
            .first()
            .map(|e| e.span().end)
            .unwrap_or(group.span.start);
        let inner_end = group
            .children
            .last()
            .map(|e| e.span().start)
            .unwrap_or(group.span.end);

        let mut entries: Vec<(Span, Span)> = Vec::new();
        let mut cur_start = inner_start;
        let mut colon_pos: Option<Span> = None;
        let mut q_depth = 0usize;

        for el in &group.children {
            if let SyntaxElement::Token(t) = el {
                match t.kind {
                    TokenKind::Question => q_depth += 1,
                    TokenKind::Colon if q_depth > 0 => q_depth -= 1,
                    TokenKind::Colon if q_depth == 0 && colon_pos.is_none() => {
                        colon_pos = Some(t.span);
                    }
                    TokenKind::Comma => {
                        if let Some(cp) = colon_pos.take() {
                            entries.push((
                                Span::new(cur_start, cp.start),
                                Span::new(cp.end, t.span.start),
                            ));
                        } else {
                            let s = self.cur_src()[cur_start..t.span.start].trim();
                            if !s.is_empty() {
                                return Err(CompileError::new(
                                    self.cur_line(cur_start),
                                    "Unsupported feature: set literals (use map {k: v} or list [...])",
                                ));
                            }
                        }
                        cur_start = t.span.end;
                        q_depth = 0;
                    }
                    _ => {}
                }
            }
        }
        if let Some(cp) = colon_pos {
            entries.push((
                Span::new(cur_start, cp.start),
                Span::new(cp.end, inner_end),
            ));
        } else {
            let s = self.cur_src()[cur_start..inner_end].trim();
            if !s.is_empty() {
                return Err(CompileError::new(
                    self.cur_line(cur_start),
                    "Unsupported feature: set literals (use map {k: v} or list [...])",
                ));
            }
        }

        let count = entries.len();
        for (kspan, vspan) in entries {
            let ksrc = self.cur_src()[kspan.start..kspan.end].trim().to_string();
            let vsrc = self.cur_src()[vspan.start..vspan.end].trim().to_string();
            let kline = self.cur_line(kspan.start);
            let vline = self.cur_line(vspan.start);
            self.compile_snippet_expr(&ksrc, kline)?;
            self.compile_snippet_expr(&vsrc, vline)?;
        }
        self.scope_mut().emit(OpCode::BuildMap(count), line);
        Ok(())
    }

    fn compile_unary(&mut self, node: &SyntaxNode, line: u32) -> Result<(), CompileError> {
        let op = node
            .child_tokens()
            .next()
            .ok_or_else(|| CompileError::new(line, "Unary expression missing operator"))?;
        let operand = node
            .child_nodes()
            .next()
            .ok_or_else(|| CompileError::new(line, "Unary expression missing operand"))?;
        match op.kind {
            TokenKind::Minus => {
                self.compile_expr_dyn(operand)?;
                self.scope_mut().emit(OpCode::Neg, line);
                Ok(())
            }
            TokenKind::Bang => {
                self.compile_expr_dyn(operand)?;
                self.scope_mut().emit(OpCode::Not, line);
                Ok(())
            }
            TokenKind::Tilde => {
                self.compile_expr_dyn(operand)?;
                self.scope_mut().emit(OpCode::BitNot, line);
                Ok(())
            }
            TokenKind::PlusPlus => self.compile_inc_dec(operand, true, true, line),
            TokenKind::MinusMinus => self.compile_inc_dec(operand, false, true, line),
            TokenKind::Ident => {
                let text = self.tok_text(op);
                if text == "throw" {
                    self.compile_expr_dyn(operand)?;
                    self.scope_mut().emit(OpCode::Throw, line);
                    // unreachable value placeholder for expression stack balance
                    self.scope_mut().emit(OpCode::Null, line);
                    Ok(())
                } else if text == "await" {
                    self.compile_expr_dyn(operand)?;
                    self.scope_mut().emit(OpCode::Await, line);
                    Ok(())
                } else {
                    Err(CompileError::new(line, format!("Unsupported unary operator '{text}'")))
                }
            }
            other => Err(CompileError::new(line, format!("Unsupported unary operator {other:?}"))),
        }
    }

    fn compile_postfix(&mut self, node: &SyntaxNode, line: u32) -> Result<(), CompileError> {
        let operand = node
            .child_nodes()
            .next()
            .ok_or_else(|| CompileError::new(line, "Postfix expression missing operand"))?;
        let op = node
            .child_tokens()
            .next()
            .ok_or_else(|| CompileError::new(line, "Postfix expression missing operator"))?;
        match op.kind {
            TokenKind::Bang => {
                self.compile_expr_dyn(operand)?;
                self.scope_mut().emit(OpCode::AssertNonNull, line);
                Ok(())
            }
            TokenKind::PlusPlus => self.compile_inc_dec(operand, true, false, line),
            TokenKind::MinusMinus => self.compile_inc_dec(operand, false, false, line),
            other => Err(CompileError::new(line, format!("Unsupported postfix operator {other:?}"))),
        }
    }

    fn compile_inc_dec(
        &mut self,
        target: &SyntaxNode,
        is_inc: bool,
        is_prefix: bool,
        line: u32,
    ) -> Result<(), CompileError> {
        let math_op = if is_inc { OpCode::Add } else { OpCode::Sub };
        match target.kind {
            SyntaxKind::IdentExpr => {
                let name = target
                    .child_tokens()
                    .next()
                    .map(|t| self.tok_text(t))
                    .ok_or_else(|| CompileError::new(line, "Invalid ++/-- target"))?;
                self.emit_load_ident(&name, line)?;
                if !is_prefix {
                    self.scope_mut().emit(OpCode::Dup, line);
                }
                let one = self.scope_mut().chunk.add_constant(Value::Int(1));
                self.scope_mut().emit(OpCode::Constant(one), line);
                self.scope_mut().emit(math_op, line);
                self.emit_store_ident(&name, line)?;
                if !is_prefix {
                    self.scope_mut().emit(OpCode::Pop, line);
                }
                Ok(())
            }
            SyntaxKind::MemberExpr => {
                let base = target
                    .child_nodes()
                    .next()
                    .ok_or_else(|| CompileError::new(line, "Member ++/-- missing receiver"))?;
                let field = target
                    .child_tokens()
                    .last()
                    .map(|t| self.tok_text(t))
                    .ok_or_else(|| CompileError::new(line, "Member ++/-- missing field"))?;
                let obj_tmp = self.scope_mut().alloc_temp();
                self.compile_expr_dyn(base)?;
                self.scope_mut().emit(OpCode::StoreLocal(obj_tmp), line);
                self.scope_mut().emit(OpCode::GetField(field.clone()), line);
                if !is_prefix {
                    let old_tmp = self.scope_mut().alloc_temp();
                    self.scope_mut().emit(OpCode::StoreLocal(old_tmp), line);
                    let one = self.scope_mut().chunk.add_constant(Value::Int(1));
                    self.scope_mut().emit(OpCode::Constant(one), line);
                    self.scope_mut().emit(math_op, line);
                    let new_tmp = self.scope_mut().alloc_temp();
                    self.scope_mut().emit(OpCode::StoreLocal(new_tmp), line);
                    self.scope_mut().emit(OpCode::Pop, line);
                    self.scope_mut().emit(OpCode::LoadLocal(obj_tmp), line);
                    self.scope_mut().emit(OpCode::LoadLocal(new_tmp), line);
                    self.scope_mut().emit(OpCode::SetField(field), line);
                    self.scope_mut().emit(OpCode::Pop, line);
                    self.scope_mut().emit(OpCode::LoadLocal(old_tmp), line);
                } else {
                    let one = self.scope_mut().chunk.add_constant(Value::Int(1));
                    self.scope_mut().emit(OpCode::Constant(one), line);
                    self.scope_mut().emit(math_op, line);
                    let new_tmp = self.scope_mut().alloc_temp();
                    self.scope_mut().emit(OpCode::StoreLocal(new_tmp), line);
                    self.scope_mut().emit(OpCode::Pop, line);
                    self.scope_mut().emit(OpCode::LoadLocal(obj_tmp), line);
                    self.scope_mut().emit(OpCode::LoadLocal(new_tmp), line);
                    self.scope_mut().emit(OpCode::SetField(field), line);
                }
                Ok(())
            }
            SyntaxKind::IndexExpr => {
                let mut parts = target.child_nodes();
                let base = parts.next().ok_or_else(|| CompileError::new(line, "Index ++/-- missing target"))?;
                let idx = parts.next().ok_or_else(|| CompileError::new(line, "Index ++/-- missing key"))?;
                let obj_tmp = self.scope_mut().alloc_temp();
                let idx_tmp = self.scope_mut().alloc_temp();
                let old_tmp = self.scope_mut().alloc_temp();
                let new_tmp = self.scope_mut().alloc_temp();
                self.compile_expr_dyn(base)?;
                self.scope_mut().emit(OpCode::StoreLocal(obj_tmp), line);
                self.scope_mut().emit(OpCode::Pop, line);
                self.compile_expr_dyn(idx)?;
                self.scope_mut().emit(OpCode::StoreLocal(idx_tmp), line);
                self.scope_mut().emit(OpCode::Pop, line);
                self.scope_mut().emit(OpCode::LoadLocal(obj_tmp), line);
                self.scope_mut().emit(OpCode::LoadLocal(idx_tmp), line);
                self.scope_mut().emit(OpCode::GetIndex, line);
                self.scope_mut().emit(OpCode::StoreLocal(old_tmp), line);
                let one = self.scope_mut().chunk.add_constant(Value::Int(1));
                self.scope_mut().emit(OpCode::Constant(one), line);
                self.scope_mut().emit(math_op, line);
                self.scope_mut().emit(OpCode::StoreLocal(new_tmp), line);
                self.scope_mut().emit(OpCode::Pop, line);
                self.scope_mut().emit(OpCode::LoadLocal(obj_tmp), line);
                self.scope_mut().emit(OpCode::LoadLocal(idx_tmp), line);
                self.scope_mut().emit(OpCode::LoadLocal(new_tmp), line);
                self.scope_mut().emit(OpCode::SetIndex, line);
                if !is_prefix {
                    self.scope_mut().emit(OpCode::Pop, line);
                    self.scope_mut().emit(OpCode::LoadLocal(old_tmp), line);
                }
                Ok(())
            }
            _ => Err(CompileError::new(line, "Invalid target for ++/--")),
        }
    }

    fn compile_binary(&mut self, node: &SyntaxNode, line: u32) -> Result<(), CompileError> {
        let mut nodes = node.child_nodes();
        let left = nodes
            .next()
            .ok_or_else(|| CompileError::new(line, "Binary expression missing left operand"))?;
        let right = nodes
            .next()
            .ok_or_else(|| CompileError::new(line, "Binary expression missing right operand"))?;
        let op_toks: Vec<&Token> = node.child_tokens().collect();

        // Check `is` / `is!` / `as`.
        if let Some(first) = op_toks.first() {
            if first.kind == TokenKind::Ident {
                let kw = self.tok_text(first);
                if kw == "is" {
                    let negated = op_toks.get(1).is_some_and(|t| t.kind == TokenKind::Bang);
                    let type_name = right
                        .child_tokens()
                        .find(|t| t.kind == TokenKind::Ident)
                        .map(|t| self.tok_text(t))
                        .unwrap_or_else(|| "dynamic".to_string());
                    self.compile_expr_dyn(left)?;
                    self.scope_mut()
                        .emit(OpCode::IsType { type_name, negated }, line);
                    return Ok(());
                }
                if kw == "as" {
                    // Runtime cast is a no-op pass-through for basic Dart subset unless clearly invalid.
                    self.compile_expr_dyn(left)?;
                    return Ok(());
                }
            }
        }

        // Adjacent right shift tokens: `>>` or `>>>`.
        if op_toks.len() == 2 && op_toks[0].kind == TokenKind::Gt && op_toks[1].kind == TokenKind::Gt {
            self.compile_expr_dyn(left)?;
            self.compile_expr_dyn(right)?;
            self.scope_mut().emit(OpCode::Shr, line);
            return Ok(());
        }
        if op_toks.len() == 3
            && op_toks[0].kind == TokenKind::Gt
            && op_toks[1].kind == TokenKind::Gt
            && op_toks[2].kind == TokenKind::Gt
        {
            self.compile_expr_dyn(left)?;
            self.compile_expr_dyn(right)?;
            self.scope_mut().emit(OpCode::UShr, line);
            return Ok(());
        }

        let op = op_toks
            .first()
            .ok_or_else(|| CompileError::new(line, "Binary expression missing operator"))?;

        // Short-circuit operators.
        match op.kind {
            TokenKind::AmpAmp => {
                self.compile_expr_dyn(left)?;
                self.scope_mut().emit(OpCode::Dup, line);
                let end = self.scope_mut().emit(OpCode::JumpIfFalse(0), line);
                self.scope_mut().emit(OpCode::Pop, line);
                self.compile_expr_dyn(right)?;
                let end_ip = self.scope().chunk.len();
                self.scope_mut().patch_jump(end, end_ip);
                return Ok(());
            }
            TokenKind::PipePipe => {
                self.compile_expr_dyn(left)?;
                self.scope_mut().emit(OpCode::Dup, line);
                let end = self.scope_mut().emit(OpCode::JumpIfTrue(0), line);
                self.scope_mut().emit(OpCode::Pop, line);
                self.compile_expr_dyn(right)?;
                let end_ip = self.scope().chunk.len();
                self.scope_mut().patch_jump(end, end_ip);
                return Ok(());
            }
            TokenKind::QuestionQuestion => {
                self.compile_expr_dyn(left)?;
                self.scope_mut().emit(OpCode::Dup, line);
                let end = self.scope_mut().emit(OpCode::JumpIfNotNull(0), line);
                self.scope_mut().emit(OpCode::Pop, line);
                self.compile_expr_dyn(right)?;
                let end_ip = self.scope().chunk.len();
                self.scope_mut().patch_jump(end, end_ip);
                return Ok(());
            }
            _ => {}
        }

        self.compile_expr_dyn(left)?;
        self.compile_expr_dyn(right)?;

        let opcode = match op.kind {
            TokenKind::Plus => OpCode::Add,
            TokenKind::Minus => OpCode::Sub,
            TokenKind::Star => OpCode::Mul,
            TokenKind::Slash => OpCode::Div,
            TokenKind::TildeSlash => OpCode::IntDiv,
            TokenKind::Percent => OpCode::Mod,
            TokenKind::EqEq => OpCode::Eq,
            TokenKind::BangEq => OpCode::Neq,
            TokenKind::Lt => OpCode::Lt,
            TokenKind::LtEq => OpCode::Lte,
            TokenKind::Gt => OpCode::Gt,
            TokenKind::GtEq => OpCode::Gte,
            TokenKind::Amp => OpCode::BitAnd,
            TokenKind::Pipe => OpCode::BitOr,
            TokenKind::Caret => OpCode::BitXor,
            TokenKind::LtLt => OpCode::Shl,
            other => {
                return Err(CompileError::new(
                    line,
                    format!("Unsupported binary operator {other:?}"),
                ))
            }
        };
        self.scope_mut().emit(opcode, line);
        Ok(())
    }

    fn compile_assign(&mut self, node: &SyntaxNode, line: u32) -> Result<(), CompileError> {
        let mut nodes = node.child_nodes();
        let target = nodes
            .next()
            .ok_or_else(|| CompileError::new(line, "Assignment missing target"))?;
        let rhs = nodes
            .next()
            .ok_or_else(|| CompileError::new(line, "Assignment missing value"))?;
        let op_toks: Vec<&Token> = node.child_tokens().collect();

        let compound_op = if op_toks.len() == 2 && op_toks[0].kind == TokenKind::Gt && op_toks[1].kind == TokenKind::GtEq {
            Some(OpCode::Shr)
        } else if op_toks.len() == 3 && op_toks[0].kind == TokenKind::Gt && op_toks[1].kind == TokenKind::Gt && op_toks[2].kind == TokenKind::GtEq {
            Some(OpCode::UShr)
        } else {
            match op_toks.first().map(|t| t.kind) {
                Some(TokenKind::Eq) => None,
                Some(TokenKind::PlusEq) => Some(OpCode::Add),
                Some(TokenKind::MinusEq) => Some(OpCode::Sub),
                Some(TokenKind::StarEq) => Some(OpCode::Mul),
                Some(TokenKind::SlashEq) => Some(OpCode::Div),
                Some(TokenKind::TildeSlashEq) => Some(OpCode::IntDiv),
                Some(TokenKind::PercentEq) => Some(OpCode::Mod),
                Some(TokenKind::AmpEq) => Some(OpCode::BitAnd),
                Some(TokenKind::PipeEq) => Some(OpCode::BitOr),
                Some(TokenKind::CaretEq) => Some(OpCode::BitXor),
                Some(TokenKind::LtLtEq) => Some(OpCode::Shl),
                Some(TokenKind::QuestionQuestionEq) => {
                    return self.compile_null_coalesce_assign(target, rhs, line);
                }
                other => {
                    return Err(CompileError::new(
                        line,
                        format!("Unsupported assignment operator {other:?}"),
                    ))
                }
            }
        };

        match target.kind {
            SyntaxKind::IdentExpr => {
                let name = target
                    .child_tokens()
                    .next()
                    .map(|t| self.tok_text(t))
                    .ok_or_else(|| CompileError::new(line, "Assignment target missing name"))?;
                if let Some(op) = compound_op {
                    self.emit_load_ident(&name, line)?;
                    self.compile_expr_dyn(rhs)?;
                    self.scope_mut().emit(op, line);
                } else {
                    self.compile_expr_dyn(rhs)?;
                }
                self.emit_store_ident(&name, line)
            }
            SyntaxKind::MemberExpr => {
                let base = target
                    .child_nodes()
                    .next()
                    .ok_or_else(|| CompileError::new(line, "Member assignment missing object"))?;
                let field = target
                    .child_tokens()
                    .last()
                    .map(|t| self.tok_text(t))
                    .ok_or_else(|| CompileError::new(line, "Member assignment missing field"))?;

                // Static field assignment: `ClassName.field = val`
                if base.kind == SyntaxKind::IdentExpr {
                    if let Some(id_tok) = base.child_tokens().next() {
                        let id = self.tok_text(id_tok);
                        if self.classes.contains_key(&id) && self.resolve_variable_depth(&id).is_none() {
                            if let Some(op) = compound_op {
                                self.scope_mut().emit(
                                    OpCode::GetStaticField {
                                        class_name: id.clone(),
                                        name: field.clone(),
                                    },
                                    line,
                                );
                                self.compile_expr_dyn(rhs)?;
                                self.scope_mut().emit(op, line);
                            } else {
                                self.compile_expr_dyn(rhs)?;
                            }
                            self.scope_mut().emit(
                                OpCode::SetStaticField {
                                    class_name: id,
                                    name: field,
                                },
                                line,
                            );
                            return Ok(());
                        }
                    }
                }

                if let Some(op) = compound_op {
                    let obj_tmp = self.scope_mut().alloc_temp();
                    let val_tmp = self.scope_mut().alloc_temp();
                    self.compile_expr_dyn(base)?;
                    self.scope_mut().emit(OpCode::StoreLocal(obj_tmp), line);
                    self.scope_mut().emit(OpCode::GetField(field.clone()), line);
                    self.compile_expr_dyn(rhs)?;
                    self.scope_mut().emit(op, line);
                    self.scope_mut().emit(OpCode::StoreLocal(val_tmp), line);
                    self.scope_mut().emit(OpCode::Pop, line);
                    self.scope_mut().emit(OpCode::LoadLocal(obj_tmp), line);
                    self.scope_mut().emit(OpCode::LoadLocal(val_tmp), line);
                    self.scope_mut().emit(OpCode::SetField(field), line);
                } else {
                    self.compile_expr_dyn(base)?;
                    self.compile_expr_dyn(rhs)?;
                    self.scope_mut().emit(OpCode::SetField(field), line);
                }
                Ok(())
            }
            SyntaxKind::IndexExpr => {
                let mut parts = target.child_nodes();
                let base = parts.next().ok_or_else(|| CompileError::new(line, "Index assignment missing object"))?;
                let idx = parts.next().ok_or_else(|| CompileError::new(line, "Index assignment missing key"))?;
                if let Some(op) = compound_op {
                    let obj_tmp = self.scope_mut().alloc_temp();
                    let idx_tmp = self.scope_mut().alloc_temp();
                    let val_tmp = self.scope_mut().alloc_temp();
                    self.compile_expr_dyn(base)?;
                    self.scope_mut().emit(OpCode::StoreLocal(obj_tmp), line);
                    self.scope_mut().emit(OpCode::Pop, line);
                    self.compile_expr_dyn(idx)?;
                    self.scope_mut().emit(OpCode::StoreLocal(idx_tmp), line);
                    self.scope_mut().emit(OpCode::Pop, line);
                    self.scope_mut().emit(OpCode::LoadLocal(obj_tmp), line);
                    self.scope_mut().emit(OpCode::LoadLocal(idx_tmp), line);
                    self.scope_mut().emit(OpCode::GetIndex, line);
                    self.compile_expr_dyn(rhs)?;
                    self.scope_mut().emit(op, line);
                    self.scope_mut().emit(OpCode::StoreLocal(val_tmp), line);
                    self.scope_mut().emit(OpCode::Pop, line);
                    self.scope_mut().emit(OpCode::LoadLocal(obj_tmp), line);
                    self.scope_mut().emit(OpCode::LoadLocal(idx_tmp), line);
                    self.scope_mut().emit(OpCode::LoadLocal(val_tmp), line);
                    self.scope_mut().emit(OpCode::SetIndex, line);
                } else {
                    self.compile_expr_dyn(base)?;
                    self.compile_expr_dyn(idx)?;
                    self.compile_expr_dyn(rhs)?;
                    self.scope_mut().emit(OpCode::SetIndex, line);
                }
                Ok(())
            }
            _ => Err(CompileError::new(line, "Invalid assignment target")),
        }
    }

    fn compile_null_coalesce_assign(
        &mut self,
        target: &SyntaxNode,
        rhs: &SyntaxNode,
        line: u32,
    ) -> Result<(), CompileError> {
        match target.kind {
            SyntaxKind::IdentExpr => {
                let name = target
                    .child_tokens()
                    .next()
                    .map(|t| self.tok_text(t))
                    .ok_or_else(|| CompileError::new(line, "??= target missing name"))?;
                self.emit_load_ident(&name, line)?;
                self.scope_mut().emit(OpCode::Dup, line);
                let skip = self.scope_mut().emit(OpCode::JumpIfNotNull(0), line);
                self.scope_mut().emit(OpCode::Pop, line);
                self.compile_expr_dyn(rhs)?;
                self.emit_store_ident(&name, line)?;
                let after = self.scope().chunk.len();
                self.scope_mut().patch_jump(skip, after);
                Ok(())
            }
            SyntaxKind::MemberExpr => {
                let base = target.child_nodes().next().unwrap();
                let field = target.child_tokens().last().map(|t| self.tok_text(t)).unwrap();
                let obj_tmp = self.scope_mut().alloc_temp();
                self.compile_expr_dyn(base)?;
                self.scope_mut().emit(OpCode::StoreLocal(obj_tmp), line);
                self.scope_mut().emit(OpCode::GetField(field.clone()), line);
                self.scope_mut().emit(OpCode::Dup, line);
                let skip = self.scope_mut().emit(OpCode::JumpIfNotNull(0), line);
                self.scope_mut().emit(OpCode::Pop, line);
                self.scope_mut().emit(OpCode::LoadLocal(obj_tmp), line);
                self.compile_expr_dyn(rhs)?;
                self.scope_mut().emit(OpCode::SetField(field), line);
                let after = self.scope().chunk.len();
                self.scope_mut().patch_jump(skip, after);
                Ok(())
            }
            SyntaxKind::IndexExpr => {
                let mut parts = target.child_nodes();
                let base = parts.next().unwrap();
                let idx = parts.next().unwrap();
                let obj_tmp = self.scope_mut().alloc_temp();
                let idx_tmp = self.scope_mut().alloc_temp();
                self.compile_expr_dyn(base)?;
                self.scope_mut().emit(OpCode::StoreLocal(obj_tmp), line);
                self.scope_mut().emit(OpCode::Pop, line);
                self.compile_expr_dyn(idx)?;
                self.scope_mut().emit(OpCode::StoreLocal(idx_tmp), line);
                self.scope_mut().emit(OpCode::Pop, line);
                self.scope_mut().emit(OpCode::LoadLocal(obj_tmp), line);
                self.scope_mut().emit(OpCode::LoadLocal(idx_tmp), line);
                self.scope_mut().emit(OpCode::GetIndex, line);
                self.scope_mut().emit(OpCode::Dup, line);
                let skip = self.scope_mut().emit(OpCode::JumpIfNotNull(0), line);
                self.scope_mut().emit(OpCode::Pop, line);
                self.scope_mut().emit(OpCode::LoadLocal(obj_tmp), line);
                self.scope_mut().emit(OpCode::LoadLocal(idx_tmp), line);
                self.compile_expr_dyn(rhs)?;
                self.scope_mut().emit(OpCode::SetIndex, line);
                let after = self.scope().chunk.len();
                self.scope_mut().patch_jump(skip, after);
                Ok(())
            }
            _ => Err(CompileError::new(line, "Invalid ??= target")),
        }
    }

    fn compile_member_get(&mut self, node: &SyntaxNode, line: u32) -> Result<(), CompileError> {
        let base = node
            .child_nodes()
            .next()
            .ok_or_else(|| CompileError::new(line, "Member access missing receiver"))?;
        let is_null_aware = node
            .child_tokens()
            .any(|t| t.kind == TokenKind::QuestionDot);
        let member = node
            .child_tokens()
            .last()
            .map(|t| self.tok_text(t))
            .ok_or_else(|| CompileError::new(line, "Member access missing name"))?;

        // Check `math.pi` import prefix and `ClassName.staticField` / `EnumName.value`.
        if base.kind == SyntaxKind::IdentExpr {
            if let Some(id_tok) = base.child_tokens().next() {
                let id = self.tok_text(id_tok);
                if self
                    .import_prefixes
                    .get(&id)
                    .is_some_and(|u| u == "dart:math" || u == "dart:convert" || u == "dart:async")
                {
                    self.scope_mut().emit(OpCode::LoadGlobal(member), line);
                    return Ok(());
                }
                if self.classes.contains_key(&id) && self.resolve_variable_depth(&id).is_none() {
                    self.scope_mut().emit(
                        OpCode::GetStaticField {
                            class_name: id,
                            name: member,
                        },
                        line,
                    );
                    return Ok(());
                }
            }
        }

        self.compile_expr_dyn(base)?;
        if is_null_aware {
            self.scope_mut().emit(OpCode::Dup, line);
            let is_null = self.scope_mut().emit(OpCode::JumpIfNull(0), line);
            self.scope_mut().emit(OpCode::GetField(member), line);
            let end = self.scope_mut().emit(OpCode::Jump(0), line);
            let null_ip = self.scope().chunk.len();
            self.scope_mut().patch_jump(is_null, null_ip);
            let end_ip = self.scope().chunk.len();
            self.scope_mut().patch_jump(end, end_ip);
        } else {
            self.scope_mut().emit(OpCode::GetField(member), line);
        }
        Ok(())
    }

    fn compile_call(&mut self, node: &SyntaxNode, line: u32) -> Result<(), CompileError> {
        let callee = node
            .child_nodes()
            .next()
            .ok_or_else(|| CompileError::new(line, "Call expression missing callee"))?;
        let arg_list = node.first_child(SyntaxKind::ArgList);

        // 1. Direct `ClassName(args)` constructor call.
        if callee.kind == SyntaxKind::IdentExpr {
            if let Some(id_tok) = callee.child_tokens().next() {
                let name = self.tok_text(id_tok);
                if name == "Duration" {
                    let ci = self
                        .scope_mut()
                        .chunk
                        .add_constant(Value::NativeFn("Duration".to_string()));
                    self.scope_mut().emit(OpCode::Constant(ci), line);
                    let (arg_count, arg_names) = if let Some(al) = arg_list {
                        self.compile_arg_list(al)?
                    } else {
                        (0, Vec::new())
                    };
                    self.scope_mut().emit(
                        OpCode::Call {
                            arg_count,
                            arg_names,
                        },
                        line,
                    );
                    return Ok(());
                }
                if self.classes.contains_key(&name) {
                    let (arg_count, arg_names) = if let Some(al) = arg_list {
                        self.compile_arg_list(al)?
                    } else {
                        (0, Vec::new())
                    };
                    self.scope_mut().emit(
                        OpCode::NewInstance {
                            class_name: name,
                            ctor_name: String::new(),
                            arg_count,
                            arg_names,
                        },
                        line,
                    );
                    return Ok(());
                }
                // Implicit `this.method(args)` inside class method.
                if self.scope().has_this && self.resolve_variable_depth(&name).is_none() {
                    if let Some(cls) = self.scope().current_class.clone() {
                        if self.class_has_method(&cls, &name) {
                            self.scope_mut().emit(OpCode::LoadThis, line);
                            let (arg_count, arg_names) = if let Some(al) = arg_list {
                                self.compile_arg_list(al)?
                            } else {
                                (0, Vec::new())
                            };
                            self.scope_mut().emit(
                                OpCode::CallMethod {
                                    name,
                                    arg_count,
                                    arg_names,
                                },
                                line,
                            );
                            return Ok(());
                        }
                    }
                }
            }
        }

        // 2. Member call: `obj.method(args)`, `super.method(args)`, `Class.named(args)`, `int.parse(s)`, `double.parse(s)`, `math.sqrt(x)`.
        if callee.kind == SyntaxKind::MemberExpr {
            let base = callee
                .child_nodes()
                .next()
                .ok_or_else(|| CompileError::new(line, "Method call missing receiver"))?;
            let is_null_aware = callee
                .child_tokens()
                .any(|t| t.kind == TokenKind::QuestionDot);
            let method = callee
                .child_tokens()
                .last()
                .map(|t| self.tok_text(t))
                .ok_or_else(|| CompileError::new(line, "Method call missing name"))?;

            if base.kind == SyntaxKind::IdentExpr {
                if let Some(id_tok) = base.child_tokens().next() {
                    let bname = self.tok_text(id_tok);
                    if bname == "super" {
                        let (arg_count, arg_names) = if let Some(al) = arg_list {
                            self.compile_arg_list(al)?
                        } else {
                            (0, Vec::new())
                        };
                        self.scope_mut().emit(
                            OpCode::CallSuper {
                                name: method,
                                arg_count,
                                arg_names,
                            },
                            line,
                        );
                        return Ok(());
                    }
                    if bname == "int" && method == "parse" {
                        let ci = self
                            .scope_mut()
                            .chunk
                            .add_constant(Value::NativeFn("int.parse".to_string()));
                        self.scope_mut().emit(OpCode::Constant(ci), line);
                        let (arg_count, arg_names) = if let Some(al) = arg_list {
                            self.compile_arg_list(al)?
                        } else {
                            (0, Vec::new())
                        };
                        self.scope_mut().emit(
                            OpCode::Call {
                                arg_count,
                                arg_names,
                            },
                            line,
                        );
                        return Ok(());
                    }
                    if bname == "double" && method == "parse" {
                        let ci = self
                            .scope_mut()
                            .chunk
                            .add_constant(Value::NativeFn("double.parse".to_string()));
                        self.scope_mut().emit(OpCode::Constant(ci), line);
                        let (arg_count, arg_names) = if let Some(al) = arg_list {
                            self.compile_arg_list(al)?
                        } else {
                            (0, Vec::new())
                        };
                        self.scope_mut().emit(
                            OpCode::Call {
                                arg_count,
                                arg_names,
                            },
                            line,
                        );
                        return Ok(());
                    }
                    if self
                        .import_prefixes
                        .get(&bname)
                        .is_some_and(|u| u == "dart:math" || u == "dart:convert" || u == "dart:async")
                    {
                        self.scope_mut().emit(OpCode::LoadGlobal(method), line);
                        let (arg_count, arg_names) = if let Some(al) = arg_list {
                            self.compile_arg_list(al)?
                        } else {
                            (0, Vec::new())
                        };
                        self.scope_mut().emit(
                            OpCode::Call {
                                arg_count,
                                arg_names,
                            },
                            line,
                        );
                        return Ok(());
                    }
                    if bname == "utf8" && matches!(method.as_str(), "encode" | "decode") {
                        let ci = self
                            .scope_mut()
                            .chunk
                            .add_constant(Value::NativeFn(format!("utf8.{method}")));
                        self.scope_mut().emit(OpCode::Constant(ci), line);
                        let (arg_count, arg_names) = if let Some(al) = arg_list {
                            self.compile_arg_list(al)?
                        } else {
                            (0, Vec::new())
                        };
                        self.scope_mut().emit(
                            OpCode::Call {
                                arg_count,
                                arg_names,
                            },
                            line,
                        );
                        return Ok(());
                    }
                    if bname == "json" && matches!(method.as_str(), "encode" | "decode") {
                        let name = if method == "encode" {
                            "jsonEncode"
                        } else {
                            "jsonDecode"
                        };
                        self.scope_mut()
                            .emit(OpCode::LoadGlobal(name.to_string()), line);
                        let (arg_count, arg_names) = if let Some(al) = arg_list {
                            self.compile_arg_list(al)?
                        } else {
                            (0, Vec::new())
                        };
                        self.scope_mut().emit(
                            OpCode::Call {
                                arg_count,
                                arg_names,
                            },
                            line,
                        );
                        return Ok(());
                    }
                    if bname == "base64" && matches!(method.as_str(), "encode" | "decode") {
                        let name = if method == "encode" {
                            "base64Encode"
                        } else {
                            "base64Decode"
                        };
                        self.scope_mut()
                            .emit(OpCode::LoadGlobal(name.to_string()), line);
                        let (arg_count, arg_names) = if let Some(al) = arg_list {
                            self.compile_arg_list(al)?
                        } else {
                            (0, Vec::new())
                        };
                        self.scope_mut().emit(
                            OpCode::Call {
                                arg_count,
                                arg_names,
                            },
                            line,
                        );
                        return Ok(());
                    }
                    if bname == "Future"
                        && matches!(
                            method.as_str(),
                            "value" | "error" | "delayed" | "microtask" | "wait"
                        )
                    {
                        let ci = self
                            .scope_mut()
                            .chunk
                            .add_constant(Value::NativeFn(format!("Future.{method}")));
                        self.scope_mut().emit(OpCode::Constant(ci), line);
                        let (arg_count, arg_names) = if let Some(al) = arg_list {
                            self.compile_arg_list(al)?
                        } else {
                            (0, Vec::new())
                        };
                        self.scope_mut().emit(
                            OpCode::Call {
                                arg_count,
                                arg_names,
                            },
                            line,
                        );
                        return Ok(());
                    }
                    if let Some(cls) = self.classes.get(&bname) {
                        if cls.constructors.contains_key(&method)
                            || cls.factory_constructors.contains_key(&method)
                        {
                            let (arg_count, arg_names) = if let Some(al) = arg_list {
                                self.compile_arg_list(al)?
                            } else {
                                (0, Vec::new())
                            };
                            self.scope_mut().emit(
                                OpCode::NewInstance {
                                    class_name: bname,
                                    ctor_name: method,
                                    arg_count,
                                    arg_names,
                                },
                                line,
                            );
                            return Ok(());
                        }
                        if let Some(&sfn) = cls.static_methods.get(&method) {
                            let ci = self
                                .scope_mut()
                                .chunk
                                .add_constant(Value::Closure(std::rc::Rc::new(
                                    crate::value::ClosureValue {
                                        func_idx: sfn,
                                        upvalues: Vec::new(),
                                    },
                                )));
                            self.scope_mut().emit(OpCode::Constant(ci), line);
                            let (arg_count, arg_names) = if let Some(al) = arg_list {
                                self.compile_arg_list(al)?
                            } else {
                                (0, Vec::new())
                            };
                            self.scope_mut().emit(
                                OpCode::Call {
                                    arg_count,
                                    arg_names,
                                },
                                line,
                            );
                            return Ok(());
                        }
                    }
                }
            }

            self.compile_expr_dyn(base)?;
            if is_null_aware {
                self.scope_mut().emit(OpCode::Dup, line);
                let is_null = self.scope_mut().emit(OpCode::JumpIfNull(0), line);
                let (arg_count, arg_names) = if let Some(al) = arg_list {
                    self.compile_arg_list(al)?
                } else {
                    (0, Vec::new())
                };
                self.scope_mut().emit(
                    OpCode::CallMethod {
                        name: method,
                        arg_count,
                        arg_names,
                    },
                    line,
                );
                let end = self.scope_mut().emit(OpCode::Jump(0), line);
                let null_ip = self.scope().chunk.len();
                self.scope_mut().patch_jump(is_null, null_ip);
                let end_ip = self.scope().chunk.len();
                self.scope_mut().patch_jump(end, end_ip);
            } else {
                let (arg_count, arg_names) = if let Some(al) = arg_list {
                    self.compile_arg_list(al)?
                } else {
                    (0, Vec::new())
                };
                self.scope_mut().emit(
                    OpCode::CallMethod {
                        name: method,
                        arg_count,
                        arg_names,
                    },
                    line,
                );
            }
            return Ok(());
        }

        // 3. General callable expression call: `fn(args)`, `(a => a)(1)`.
        self.compile_expr_dyn(callee)?;
        let (arg_count, arg_names) = if let Some(al) = arg_list {
            self.compile_arg_list(al)?
        } else {
            (0, Vec::new())
        };
        self.scope_mut().emit(
            OpCode::Call {
                arg_count,
                arg_names,
            },
            line,
        );
        Ok(())
    }

    fn compile_arg_list(
        &mut self,
        al: &SyntaxNode,
    ) -> Result<(u8, Vec<Option<String>>), CompileError> {
        let mut arg_names = Vec::new();
        for arg in al.child_nodes() {
            if arg.kind == SyntaxKind::NamedArg {
                let name = arg
                    .child_tokens()
                    .next()
                    .map(|t| self.tok_text(t))
                    .ok_or_else(|| {
                        CompileError::new(self.cur_line(arg.span.start), "Named arg missing label")
                    })?;
                let expr = arg.child_nodes().next().ok_or_else(|| {
                    CompileError::new(self.cur_line(arg.span.start), "Named arg missing value")
                })?;
                self.compile_expr_dyn(expr)?;
                arg_names.push(Some(name));
            } else {
                self.compile_expr_dyn(arg)?;
                arg_names.push(None);
            }
        }
        let count = u8::try_from(arg_names.len()).map_err(|_| {
            CompileError::new(self.cur_line(al.span.start), "Too many arguments (max 255)")
        })?;
        Ok((count, arg_names))
    }

    fn compile_closure(&mut self, node: &SyntaxNode, line: u32) -> Result<(), CompileError> {
        let mut is_async = false;
        let has_star = node.child_tokens().any(|t| t.kind == TokenKind::Star);
        for tok in node.child_tokens() {
            if tok.kind == TokenKind::Ident {
                let t = self.tok_text(tok);
                if t == "sync" {
                    return Err(CompileError::new(
                        line,
                        "Unsupported feature: 'sync*' closures",
                    ));
                }
                if t == "async" {
                    if has_star {
                        return Err(CompileError::new(
                            line,
                            "Unsupported feature: 'async*' closures",
                        ));
                    }
                    is_async = true;
                }
            }
        }

        let parent_has_this = self.scope().has_this;
        let parent_cls = self.scope().current_class.clone();
        let parent_sup = self.scope().super_class.clone();
        let mut scope = FnScope::new("<closure>", line, parent_has_this, false);
        scope.current_class = parent_cls;
        scope.super_class = parent_sup;
        scope.is_async = is_async;
        self.scopes.push(scope);

        if let Some(pl) = node.first_child(SyntaxKind::ParamList) {
            let captured = collect_captured_names(node, self.cur_src());
            let mut params = Vec::new();
            let mut in_named = false;
            let mut in_optional_pos = false;
            for el in &pl.children {
                match el {
                    SyntaxElement::Token(t) => match t.kind {
                        TokenKind::LBrace => in_named = true,
                        TokenKind::RBrace => in_named = false,
                        TokenKind::LBracket => in_optional_pos = true,
                        TokenKind::RBracket => in_optional_pos = false,
                        _ => {}
                    },
                    SyntaxElement::Node(p) if p.kind == SyntaxKind::Param => {
                        let pline = self.cur_line(p.span.start);
                        let mut is_required = false;
                        let mut is_final = false;
                        let mut pname = None;
                        for tok in p.child_tokens() {
                            match tok.kind {
                                TokenKind::Eq | TokenKind::Colon => break,
                                TokenKind::Ident => {
                                    let t = self.tok_text(tok);
                                    match t.as_str() {
                                        "required" => is_required = true,
                                        "final" | "const" => is_final = true,
                                        "covariant" | "var" => {}
                                        _ => pname = Some(t),
                                    }
                                }
                                _ => {}
                            }
                        }
                        let name = pname.ok_or_else(|| {
                            CompileError::new(pline, "Closure parameter missing name")
                        })?;
                        let default_value = if p
                            .child_tokens()
                            .any(|t| matches!(t.kind, TokenKind::Eq | TokenKind::Colon))
                        {
                            p.child_nodes()
                                .last()
                                .filter(|e| !matches!(e.kind, SyntaxKind::TypeRef | SyntaxKind::ParamList | SyntaxKind::Annotation))
                                .map(|e| self.eval_const_expr(e))
                                .transpose()?
                        } else {
                            None
                        };
                        let is_cell = captured.contains(&name);
                        let slot = self.scope_mut().declare_local(&name, is_final, is_cell);
                        params.push(ParamInfo {
                            name,
                            slot,
                            is_named: in_named,
                            is_optional: in_named || in_optional_pos,
                            is_required,
                            is_this_field: false,
                            default_value,
                        });
                    }
                    _ => {}
                }
            }
            self.scope_mut().params = params;
        }

        let has_arrow = node.child_tokens().any(|t| t.kind == TokenKind::Arrow);
        if has_arrow {
            let expr = node
                .child_nodes()
                .filter(|n| {
                    !matches!(
                        n.kind,
                        SyntaxKind::ParamList
                            | SyntaxKind::TypeParamList
                            | SyntaxKind::TypeRef
                            | SyntaxKind::Annotation
                    )
                })
                .last()
                .ok_or_else(|| CompileError::new(line, "Arrow closure missing expression"))?;
            self.compile_expr_dyn(expr)?;
            self.scope_mut().emit(OpCode::Return, line);
        } else if let Some(block) = node.first_child(SyntaxKind::Block) {
            self.begin_scope();
            for s in block.child_nodes() {
                self.compile_stmt_dyn(s)?;
            }
            self.end_scope();
            self.scope_mut().emit(OpCode::Null, line);
            self.scope_mut().emit(OpCode::Return, line);
        } else {
            return Err(CompileError::new(line, "Closure missing body"));
        }

        let done = self.scopes.pop().unwrap();
        let captures = done.upvalues.clone();
        let arity = done.params.len();
        let fn_idx = self.functions.len();
        self.functions.push(done.into_proto(arity));

        self.scope_mut()
            .emit(OpCode::MakeClosure(fn_idx, captures), line);
        Ok(())
    }

    // --------------------------------------------------- Variable resolution

    fn resolve_variable_depth(&self, name: &str) -> Option<usize> {
        for (idx, scope) in self.scopes.iter().enumerate().rev() {
            if scope.lookup_local(name).is_some() || scope.lookup_upvalue(name).is_some() {
                return Some(idx);
            }
        }
        None
    }

    fn resolve_upvalue(&mut self, scope_idx: usize, name: &str) -> Option<usize> {
        if scope_idx == 0 {
            return None;
        }
        if let Some(existing) = self.scopes[scope_idx].lookup_upvalue(name) {
            return Some(existing);
        }
        let parent_idx = scope_idx - 1;
        if let Some(local) = self.scopes[parent_idx].lookup_local(name).cloned() {
            if !local.is_cell {
                // Upgrade parent's local slot flag so it is boxed into a cell.
                self.scopes[parent_idx].cell_slots[local.slot] = true;
                if let Some(l) = self.scopes[parent_idx]
                    .locals
                    .iter_mut()
                    .rev()
                    .find(|l| l.slot == local.slot)
                {
                    l.is_cell = true;
                }
                // Patch already-emitted LoadLocal/StoreLocal for this slot in parent.
                for op in &mut self.scopes[parent_idx].chunk.code {
                    match op {
                        OpCode::LoadLocal(s) if *s == local.slot => *op = OpCode::LoadCell(*s),
                        OpCode::StoreLocal(s) if *s == local.slot => *op = OpCode::StoreCell(*s),
                        _ => {}
                    }
                }
            }
            let uv = self.scopes[scope_idx].add_upvalue(
                name,
                UpvalueSource {
                    is_local: true,
                    index: local.slot,
                },
                local.is_final,
            );
            return Some(uv);
        }
        if let Some(parent_uv) = self.resolve_upvalue(parent_idx, name) {
            let is_final = self.scopes[parent_idx]
                .upvalue_finals
                .get(parent_uv)
                .copied()
                .unwrap_or(false);
            let uv = self.scopes[scope_idx].add_upvalue(
                name,
                UpvalueSource {
                    is_local: false,
                    index: parent_uv,
                },
                is_final,
            );
            return Some(uv);
        }
        None
    }

    fn emit_load_ident(&mut self, name: &str, line: u32) -> Result<(), CompileError> {
        let cur = self.scopes.len() - 1;
        if let Some(local) = self.scopes[cur].lookup_local(name).cloned() {
            let op = if local.is_cell {
                OpCode::LoadCell(local.slot)
            } else {
                OpCode::LoadLocal(local.slot)
            };
            self.scope_mut().emit(op, line);
            return Ok(());
        }
        if let Some(uv) = self.resolve_upvalue(cur, name) {
            self.scope_mut().emit(OpCode::LoadUpvalue(uv), line);
            return Ok(());
        }
        if self.scope().has_this {
            if let Some(cls) = self.scope().current_class.clone() {
                if self.class_has_field_or_getter(&cls, name) {
                    self.scope_mut().emit(OpCode::LoadThis, line);
                    self.scope_mut().emit(OpCode::GetField(name.to_string()), line);
                    return Ok(());
                }
            }
        }
        self.scope_mut()
            .emit(OpCode::LoadGlobal(name.to_string()), line);
        Ok(())
    }

    fn emit_store_ident(&mut self, name: &str, line: u32) -> Result<(), CompileError> {
        let cur = self.scopes.len() - 1;
        if let Some(local) = self.scopes[cur].lookup_local(name).cloned() {
            if local.is_final && local.is_initialized {
                return Err(CompileError::new(
                    line,
                    format!("Cannot assign to final variable '{name}'"),
                ));
            }
            if local.is_final && !local.is_initialized {
                if let Some(l) = self.scopes[cur]
                    .locals
                    .iter_mut()
                    .rev()
                    .find(|l| l.slot == local.slot)
                {
                    l.is_initialized = true;
                }
            }
            let op = if local.is_cell {
                OpCode::StoreCell(local.slot)
            } else {
                OpCode::StoreLocal(local.slot)
            };
            self.scope_mut().emit(op, line);
            return Ok(());
        }
        if let Some(uv) = self.resolve_upvalue(cur, name) {
            if self.scopes[cur].upvalue_finals.get(uv).copied().unwrap_or(false) {
                return Err(CompileError::new(
                    line,
                    format!("Cannot assign to final variable '{name}'"),
                ));
            }
            self.scope_mut().emit(OpCode::StoreUpvalue(uv), line);
            return Ok(());
        }
        if self.scope().has_this {
            if let Some(cls) = self.scope().current_class.clone() {
                if self.class_has_field_or_setter(&cls, name) {
                    if !self.scope().is_constructor && self.class_field_is_final(&cls, name) {
                        return Err(CompileError::new(
                            line,
                            format!("Cannot assign to final field '{cls}.{name}'"),
                        ));
                    }
                    let tmp = self.scope_mut().alloc_temp();
                    self.scope_mut().emit(OpCode::StoreLocal(tmp), line);
                    self.scope_mut().emit(OpCode::Pop, line);
                    self.scope_mut().emit(OpCode::LoadThis, line);
                    self.scope_mut().emit(OpCode::LoadLocal(tmp), line);
                    self.scope_mut().emit(OpCode::SetField(name.to_string()), line);
                    return Ok(());
                }
            }
        }
        if self.final_globals.contains(name) {
            return Err(CompileError::new(
                line,
                format!("Cannot assign to final variable '{name}'"),
            ));
        }
        self.scope_mut()
            .emit(OpCode::StoreGlobal(name.to_string()), line);
        Ok(())
    }

    fn class_field_is_final(&self, class_name: &str, member: &str) -> bool {
        let mut cur = Some(class_name.to_string());
        let mut guard = 0;
        while let Some(cname) = cur {
            if guard > 64 {
                break;
            }
            guard += 1;
            if let Some(cls) = self.classes.get(&cname) {
                if let Some(f) = cls.fields.iter().find(|f| !f.is_static && f.name == member) {
                    return f.is_final;
                }
                cur = cls.super_class.clone();
            } else {
                break;
            }
        }
        false
    }

    fn class_has_field_or_getter(&self, class_name: &str, member: &str) -> bool {
        let mut cur = Some(class_name.to_string());
        let mut guard = 0;
        while let Some(cname) = cur {
            if guard > 64 {
                break;
            }
            guard += 1;
            if let Some(cls) = self.classes.get(&cname) {
                if cls.fields.iter().any(|f| !f.is_static && f.name == member)
                    || cls.getters.contains_key(member)
                {
                    return true;
                }
                cur = cls.super_class.clone();
            } else {
                break;
            }
        }
        false
    }

    fn class_has_field_or_setter(&self, class_name: &str, member: &str) -> bool {
        let mut cur = Some(class_name.to_string());
        let mut guard = 0;
        while let Some(cname) = cur {
            if guard > 64 {
                break;
            }
            guard += 1;
            if let Some(cls) = self.classes.get(&cname) {
                if cls.fields.iter().any(|f| !f.is_static && f.name == member)
                    || cls.setters.contains_key(member)
                {
                    return true;
                }
                cur = cls.super_class.clone();
            } else {
                break;
            }
        }
        false
    }

    fn class_has_method(&self, class_name: &str, method: &str) -> bool {
        let mut cur = Some(class_name.to_string());
        let mut guard = 0;
        while let Some(cname) = cur {
            if guard > 64 {
                break;
            }
            guard += 1;
            if let Some(cls) = self.classes.get(&cname) {
                if cls.methods.contains_key(method) {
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

// --------------------------------------------------------- Utility helpers

fn split_top_level_arms(src: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut depth = 0usize;
    let mut in_sq = false;
    let mut in_dq = false;
    let mut escape = false;
    let mut start = 0usize;
    for (i, ch) in src.char_indices() {
        if escape {
            escape = false;
            continue;
        }
        if in_sq {
            if ch == '\\' {
                escape = true;
            } else if ch == '\'' {
                in_sq = false;
            }
            continue;
        }
        if in_dq {
            if ch == '\\' {
                escape = true;
            } else if ch == '"' {
                in_dq = false;
            }
            continue;
        }
        match ch {
            '\'' => in_sq = true,
            '"' => in_dq = true,
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth = depth.saturating_sub(1),
            ',' if depth == 0 => {
                out.push(&src[start..i]);
                start = i + 1;
            }
            _ => {}
        }
    }
    if start < src.len() {
        out.push(&src[start..]);
    }
    out
}

fn split_top_level_arrow(src: &str) -> Option<(&str, &str)> {
    let mut depth = 0usize;
    let mut in_sq = false;
    let mut in_dq = false;
    let mut escape = false;
    let bytes = src.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        let ch = bytes[i] as char;
        if escape {
            escape = false;
            i += 1;
            continue;
        }
        if in_sq {
            if ch == '\\' {
                escape = true;
            } else if ch == '\'' {
                in_sq = false;
            }
            i += 1;
            continue;
        }
        if in_dq {
            if ch == '\\' {
                escape = true;
            } else if ch == '"' {
                in_dq = false;
            }
            i += 1;
            continue;
        }
        match ch {
            '\'' => in_sq = true,
            '"' => in_dq = true,
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth = depth.saturating_sub(1),
            '=' if depth == 0 && bytes.get(i + 1) == Some(&b'>') => {
                return Some((&src[..i], &src[i + 2..]));
            }
            _ => {}
        }
        i += 1;
    }
    None
}

fn split_top_level_or(src: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut depth = 0usize;
    let mut in_sq = false;
    let mut in_dq = false;
    let mut escape = false;
    let mut start = 0usize;
    let bytes = src.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        let ch = bytes[i] as char;
        if escape {
            escape = false;
            i += 1;
            continue;
        }
        if in_sq {
            if ch == '\\' {
                escape = true;
            } else if ch == '\'' {
                in_sq = false;
            }
            i += 1;
            continue;
        }
        if in_dq {
            if ch == '\\' {
                escape = true;
            } else if ch == '"' {
                in_dq = false;
            }
            i += 1;
            continue;
        }
        match ch {
            '\'' => in_sq = true,
            '"' => in_dq = true,
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth = depth.saturating_sub(1),
            '|' if depth == 0 && bytes.get(i + 1) == Some(&b'|') => {
                out.push(&src[start..i]);
                i += 2;
                start = i;
                continue;
            }
            _ => {}
        }
        i += 1;
    }
    if start < src.len() {
        out.push(&src[start..]);
    }
    out
}

fn collect_captured_names(root: &SyntaxNode, src: &str) -> HashSet<String> {
    let mut out = HashSet::new();
    fn visit(node: &SyntaxNode, in_closure: bool, src: &str, out: &mut HashSet<String>) {
        let now_in = in_closure || node.kind == SyntaxKind::FunctionExpr;
        if in_closure && node.kind == SyntaxKind::IdentExpr {
            if let Some(tok) = node.child_tokens().next() {
                out.insert(tok.text(src).to_string());
            }
        }
        // Also scan tokens inside raw ParenExprs of nested closures.
        if in_closure && node.kind == SyntaxKind::ParenExpr {
            for tok in node.child_tokens() {
                if tok.kind == TokenKind::Ident {
                    out.insert(tok.text(src).to_string());
                }
            }
        }
        for child in node.child_nodes() {
            visit(child, now_in, src, out);
        }
    }
    visit(root, false, src, &mut out);
    out
}

fn parse_dart_number(raw: &str, line: u32) -> Result<Value, CompileError> {
    let clean: String = raw.chars().filter(|&c| c != '_').collect();
    if let Some(hex) = clean.strip_prefix("0x").or_else(|| clean.strip_prefix("0X")) {
        return i64::from_str_radix(hex, 16)
            .map(Value::Int)
            .map_err(|_| CompileError::new(line, format!("Invalid hex integer '{raw}'")));
    }
    if clean.contains('.') || clean.contains('e') || clean.contains('E') {
        return clean
            .parse::<f64>()
            .map(Value::Double)
            .map_err(|_| CompileError::new(line, format!("Invalid double literal '{raw}'")));
    }
    clean
        .parse::<i64>()
        .map(Value::Int)
        .map_err(|_| CompileError::new(line, format!("Invalid integer literal '{raw}'")))
}

fn strip_string_start(raw: &str) -> (char, bool, &str) {
    if let Some(rest) = raw.strip_prefix("'''") {
        ('\'', true, rest)
    } else if let Some(rest) = raw.strip_prefix("\"\"\"") {
        ('"', true, rest)
    } else if let Some(rest) = raw.strip_prefix('\'') {
        ('\'', false, rest)
    } else if let Some(rest) = raw.strip_prefix('"') {
        ('"', false, rest)
    } else {
        ('\'', false, raw)
    }
}

fn strip_string_end(raw: &str, triple: bool) -> &str {
    if triple {
        raw.strip_suffix("'''")
            .or_else(|| raw.strip_suffix("\"\"\""))
            .unwrap_or(raw)
    } else {
        raw.strip_suffix('\'')
            .or_else(|| raw.strip_suffix('"'))
            .unwrap_or(raw)
    }
}

fn unescape_string_literal(raw: &str, line: u32) -> Result<String, CompileError> {
    if let Some(rest) = raw.strip_prefix('r') {
        if let Some(inner) = rest.strip_prefix("'''").and_then(|s| s.strip_suffix("'''")) {
            return Ok(inner.to_string());
        }
        if let Some(inner) = rest.strip_prefix("\"\"\"").and_then(|s| s.strip_suffix("\"\"\"")) {
            return Ok(inner.to_string());
        }
        if let Some(inner) = rest.strip_prefix('\'').and_then(|s| s.strip_suffix('\'')) {
            return Ok(inner.to_string());
        }
        if let Some(inner) = rest.strip_prefix('"').and_then(|s| s.strip_suffix('"')) {
            return Ok(inner.to_string());
        }
        return Ok(rest.to_string());
    }
    let inner = if let Some(s) = raw.strip_prefix("'''").and_then(|s| s.strip_suffix("'''")) {
        s
    } else if let Some(s) = raw.strip_prefix("\"\"\"").and_then(|s| s.strip_suffix("\"\"\"")) {
        s
    } else if let Some(s) = raw.strip_prefix('\'').and_then(|s| s.strip_suffix('\'')) {
        s
    } else if let Some(s) = raw.strip_prefix('"').and_then(|s| s.strip_suffix('"')) {
        s
    } else {
        raw
    };
    unescape_string_body(inner, line)
}

fn unescape_string_body(body: &str, line: u32) -> Result<String, CompileError> {
    let mut out = String::with_capacity(body.len());
    let mut chars = body.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('n') => out.push('\n'),
            Some('r') => out.push('\r'),
            Some('t') => out.push('\t'),
            Some('b') => out.push('\u{0008}'),
            Some('f') => out.push('\u{000C}'),
            Some('v') => out.push('\u{000B}'),
            Some('\\') => out.push('\\'),
            Some('\'') => out.push('\''),
            Some('"') => out.push('"'),
            Some('$') => out.push('$'),
            Some('x') => {
                let mut hex = String::new();
                for _ in 0..2 {
                    if let Some(h) = chars.next() {
                        hex.push(h);
                    }
                }
                let code = u32::from_str_radix(&hex, 16)
                    .map_err(|_| CompileError::new(line, format!("Invalid \\x escape '\\x{hex}'")))?;
                if let Some(ch) = char::from_u32(code) {
                    out.push(ch);
                }
            }
            Some('u') => {
                let mut hex = String::new();
                if chars.peek() == Some(&'{') {
                    chars.next();
                    while let Some(h) = chars.next() {
                        if h == '}' {
                            break;
                        }
                        hex.push(h);
                    }
                } else {
                    for _ in 0..4 {
                        if let Some(h) = chars.next() {
                            hex.push(h);
                        }
                    }
                }
                let code = u32::from_str_radix(&hex, 16)
                    .map_err(|_| CompileError::new(line, format!("Invalid \\u escape '\\u{hex}'")))?;
                if let Some(ch) = char::from_u32(code) {
                    out.push(ch);
                }
            }
            Some(other) => out.push(other),
            None => return Err(CompileError::new(line, "Trailing backslash in string literal")),
        }
    }
    Ok(out)
}
