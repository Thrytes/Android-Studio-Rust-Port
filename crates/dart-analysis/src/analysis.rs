//! Incremental, version-tracked semantic analysis for Dart source files.
//!
//! Designed strictly for editor intelligence (diagnostics, hover, completion,
//! go-to-definition, find references, rename, symbols, code actions).
//! Kept free of `egui` and external crates so it runs inside both Rust Studio
//! and the standalone `dart-rust-lsp` binary with minimal memory overhead.

use dart_syntax::cst::{DiagSeverity, ParseDiagnostic, ParseResult, Span, SyntaxElement, SyntaxKind, SyntaxNode, Token};
use dart_syntax::formatter::{format_dart_with_options, FormatOptions};
use dart_syntax::lexer::{TokenKind, BUILTIN_AND_CONTEXTUAL_KEYWORDS, RESERVED_WORDS};
use dart_syntax::parser::parse;
use dart_syntax::position::{LineIndex, Position};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

/// Safety limits to keep memory and indexing latency bounded on large repos.
pub const MAX_INDEXED_FILES: usize = 512;
pub const MAX_FILE_BYTES: usize = 2 * 1024 * 1024;
pub const MAX_DOC_CACHE: usize = MAX_INDEXED_FILES;
const MAX_DIR_DEPTH: usize = 32;

/// LSP-aligned diagnostic severity.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum DiagnosticSeverity {
    Error = 1,
    Warning = 2,
    Information = 3,
    Hint = 4,
}

impl From<DiagSeverity> for DiagnosticSeverity {
    fn from(s: DiagSeverity) -> Self {
        match s {
            DiagSeverity::Error => Self::Error,
            DiagSeverity::Warning => Self::Warning,
            DiagSeverity::Info => Self::Information,
            DiagSeverity::Hint => Self::Hint,
        }
    }
}

/// A diagnostic with LSP UTF-16 range coordinates.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AnalysisDiagnostic {
    pub start: Position,
    pub end: Position,
    pub severity: DiagnosticSeverity,
    pub code: String,
    pub message: String,
}

/// LSP-compatible symbol kinds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u64)]
pub enum SymbolKind {
    File = 1,
    Class = 5,
    Method = 6,
    Property = 7,
    Field = 8,
    Constructor = 9,
    Enum = 10,
    Interface = 11,
    Function = 12,
    Variable = 13,
    EnumMember = 22,
}

/// Hierarchical outline node for `textDocument/documentSymbol`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DocumentSymbol {
    pub name: String,
    pub detail: Option<String>,
    pub kind: SymbolKind,
    pub start: Position,
    pub end: Position,
    pub selection_start: Position,
    pub selection_end: Position,
    pub children: Vec<DocumentSymbol>,
}

/// Workspace-wide symbol or definition/reference target.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Location {
    pub path: PathBuf,
    pub start: Position,
    pub end: Position,
}

/// Workspace symbol search entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkspaceSymbol {
    pub name: String,
    pub kind: SymbolKind,
    pub container: Option<String>,
    pub location: Location,
}

/// Hover popup result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HoverInfo {
    pub markdown: String,
    pub start: Position,
    pub end: Position,
}

/// LSP-compatible completion item kinds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u64)]
pub enum CompletionKind {
    Method = 2,
    Function = 3,
    Constructor = 4,
    Field = 5,
    Variable = 6,
    Class = 7,
    Interface = 8,
    Property = 10,
    Enum = 13,
    Keyword = 14,
    EnumMember = 20,
}

/// A single completion candidate.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompletionItem {
    pub label: String,
    pub kind: CompletionKind,
    pub detail: Option<String>,
    pub documentation: Option<String>,
    pub insert_text: String,
}

/// A single LSP text edit using UTF-16 positions.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextEdit {
    pub start: Position,
    pub end: Position,
    pub new_text: String,
}

/// Edits grouped by file path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkspaceEdit {
    pub changes: Vec<(PathBuf, Vec<TextEdit>)>,
}

/// A quick-fix code action.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CodeAction {
    pub title: String,
    pub kind: &'static str,
    pub edit: WorkspaceEdit,
}

/// Parameter metadata for `textDocument/signatureHelp`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SignatureInfo {
    pub label: String,
    pub documentation: Option<String>,
    pub parameters: Vec<String>,
    pub active_parameter: usize,
}

// ------------------------------------------------------------------ Internal index

#[derive(Debug, Clone)]
struct ImportEntry {
    uri: String,
    uri_span: Span,
    full_span: Span,
    prefix: Option<String>,
    deferred: bool,
    show: Vec<String>,
    hide: Vec<String>,
    resolved_path: Option<PathBuf>,
}

impl ImportEntry {
    fn allows(&self, name: &str) -> bool {
        if !self.show.is_empty() && !self.show.iter().any(|s| s == name) {
            return false;
        }
        if self.hide.iter().any(|h| h == name) {
            return false;
        }
        true
    }
}

#[derive(Debug, Clone)]
struct SymbolEntry {
    name: String,
    kind: SymbolKind,
    is_setter: bool,
    name_span: Span,
    full_span: Span,
    container: Option<String>,
    type_name: Option<String>,
    signature: String,
    doc: Option<String>,
    super_type: Option<String>,
    /// Combined `extends`, `on`, `with`, and `implements` type names for inherited lookup.
    supertypes: Vec<String>,
    params: Vec<String>,
    members: Vec<SymbolEntry>,
    locals: Vec<LocalEntry>,
}

#[derive(Debug, Clone)]
struct LocalEntry {
    name: String,
    name_span: Span,
    scope_span: Span,
    type_name: Option<String>,
    is_param: bool,
}

#[derive(Debug, Clone)]
struct ParsedDoc {
    version: i32,
    text: String,
    line_index: LineIndex,
    parse: ParseResult,
    imports: Vec<ImportEntry>,
    symbols: Vec<SymbolEntry>,
    diagnostics: Vec<AnalysisDiagnostic>,
    is_open: bool,
}

/// Incremental analysis state for a single workspace/project root.
pub struct Workspace {
    root: Option<PathBuf>,
    package_roots: HashMap<String, PathBuf>,
    docs: HashMap<PathBuf, ParsedDoc>,
    /// Tracks insertion/update order for bounded eviction of closed documents.
    closed_order: Vec<PathBuf>,
}

impl Default for Workspace {
    fn default() -> Self {
        Self::new(None)
    }
}

impl Workspace {
    pub fn new(root: Option<PathBuf>) -> Self {
        Self {
            root,
            package_roots: HashMap::new(),
            docs: HashMap::new(),
            closed_order: Vec::new(),
        }
    }

    pub fn root(&self) -> Option<&Path> {
        self.root.as_deref()
    }

    /// Supply `package:<name>` -> `lib/` root directory mappings (e.g. from
    /// `.dart_tool/package_config.json`).
    pub fn set_package_roots(&mut self, roots: HashMap<String, PathBuf>) {
        self.package_roots = roots;
        // Re-resolve imports in open/indexed documents.
        let paths: Vec<PathBuf> = self.docs.keys().cloned().collect();
        for path in paths {
            self.recompute_imports_and_diags(&path);
        }
    }

    /// Index `.dart` files under the workspace root (bounded and symlink-safe).
    pub fn index_root(&mut self) {
        let Some(root) = self.root.clone() else {
            return;
        };
        let mut files = Vec::new();
        let mut visited_dirs = HashSet::new();
        collect_dart_files(&root, &mut files, &mut visited_dirs, MAX_INDEXED_FILES, 0);
        for file in files {
            if self.docs.contains_key(&file) {
                continue;
            }
            if let Ok(meta) = std::fs::metadata(&file) {
                if meta.len() as usize > MAX_FILE_BYTES {
                    continue;
                }
            }
            if let Ok(text) = std::fs::read_to_string(&file) {
                self.insert_doc(file, 0, text, false);
            }
        }
    }

    /// True if `path` is currently open in the editor.
    pub fn is_open(&self, path: &Path) -> bool {
        self.docs
            .get(&normalize_path(path))
            .is_some_and(|d| d.is_open)
    }

    /// Remove a closed document (e.g. after file deletion) and refresh open importers.
    pub fn remove_doc(&mut self, path: &Path) {
        let key = normalize_path(path);
        if self.docs.get(&key).is_some_and(|d| d.is_open) {
            return;
        }
        self.docs.remove(&key);
        self.closed_order.retain(|p| p != &key);
        self.recompute_dependents(&key);
    }

    /// Reload a closed file from disk (or insert if newly created) and refresh open importers.
    pub fn refresh_closed(&mut self, path: &Path) {
        let key = normalize_path(path);
        if self.docs.get(&key).is_some_and(|d| d.is_open) {
            return;
        }
        if let Ok(meta) = std::fs::metadata(&key) {
            if meta.len() as usize > MAX_FILE_BYTES {
                return;
            }
        }
        if let Ok(text) = std::fs::read_to_string(&key) {
            self.insert_doc(key.clone(), 0, text, false);
            self.recompute_dependents(&key);
        }
    }

    fn recompute_dependents(&mut self, key: &Path) {
        let dependents: Vec<PathBuf> = self
            .docs
            .iter()
            .filter(|(p, d)| {
                *p != key
                    && d.is_open
                    && d.imports
                        .iter()
                        .any(|i| i.resolved_path.as_deref() == Some(key))
            })
            .map(|(p, _)| p.clone())
            .collect();
        for dep in dependents {
            self.recompute_imports_and_diags(&dep);
        }
    }

    /// Open a document in the workspace and return its current diagnostics.
    pub fn did_open(&mut self, path: &Path, version: i32, text: String) -> Vec<AnalysisDiagnostic> {
        let key = normalize_path(path);
        self.insert_doc(key.clone(), version, text, true);
        self.diagnostics(&key)
    }

    /// Replace document text (after applying full or incremental LSP change)
    /// and recompute diagnostics.
    pub fn did_change(
        &mut self,
        path: &Path,
        version: i32,
        text: String,
    ) -> Vec<AnalysisDiagnostic> {
        let key = normalize_path(path);
        self.insert_doc(key.clone(), version, text, true);
        // Recompute import-related diagnostics for open documents that import this file.
        let dependents: Vec<PathBuf> = self
            .docs
            .iter()
            .filter(|(p, d)| *p != &key && d.is_open && d.imports.iter().any(|i| i.resolved_path.as_ref() == Some(&key)))
            .map(|(p, _)| p.clone())
            .collect();
        for dep in dependents {
            self.recompute_imports_and_diags(&dep);
        }
        self.diagnostics(&key)
    }

    /// Apply a single LSP incremental range edit to an open document.
    pub fn apply_incremental_change(
        &mut self,
        path: &Path,
        version: i32,
        start: Position,
        end: Position,
        replacement: &str,
    ) -> Option<Vec<AnalysisDiagnostic>> {
        let key = normalize_path(path);
        let new_text = {
            let doc = self.docs.get(&key)?;
            let s = doc.line_index.position_to_offset(&doc.text, start);
            let e = doc.line_index.position_to_offset(&doc.text, end);
            if s > e || e > doc.text.len() {
                return None;
            }
            let mut buf = String::with_capacity(doc.text.len() - (e - s) + replacement.len());
            buf.push_str(&doc.text[..s]);
            buf.push_str(replacement);
            buf.push_str(&doc.text[e..]);
            buf
        };
        Some(self.did_change(&key, version, new_text))
    }

    /// Close a document (keeps it indexed if it exists on disk, subject to cache cap).
    pub fn did_close(&mut self, path: &Path) {
        let key = normalize_path(path);
        if let Some(doc) = self.docs.get_mut(&key) {
            doc.is_open = false;
            self.closed_order.retain(|p| p != &key);
            self.closed_order.push(key.clone());
        }
        self.evict_closed_if_needed();
    }

    /// Return current diagnostics for `path`.
    pub fn diagnostics(&self, path: &Path) -> Vec<AnalysisDiagnostic> {
        let key = normalize_path(path);
        self.docs
            .get(&key)
            .map(|d| d.diagnostics.clone())
            .unwrap_or_default()
    }

    /// Return the document version currently stored, if present.
    pub fn version(&self, path: &Path) -> Option<i32> {
        self.docs.get(&normalize_path(path)).map(|d| d.version)
    }

    /// Return current text for `path`, if loaded.
    pub fn text(&self, path: &Path) -> Option<&str> {
        self.docs.get(&normalize_path(path)).map(|d| d.text.as_str())
    }

    /// Number of documents currently cached.
    pub fn doc_count(&self) -> usize {
        self.docs.len()
    }

    fn evict_closed_if_needed(&mut self) {
        while self.docs.len() > MAX_DOC_CACHE && !self.closed_order.is_empty() {
            let victim = self.closed_order.remove(0);
            if self.docs.get(&victim).is_some_and(|d| !d.is_open) {
                self.docs.remove(&victim);
            }
        }
    }

    fn insert_doc(&mut self, key: PathBuf, version: i32, text: String, is_open: bool) {
        let line_index = LineIndex::new(&text);
        let parsed = parse(&text);
        let imports = extract_imports(&key, &text, &parsed, &self.package_roots);
        let symbols = extract_symbols(&text, &parsed);
        let diagnostics = compute_diagnostics(&key, &text, &line_index, &parsed, &imports, &symbols);
        let doc = ParsedDoc {
            version,
            text,
            line_index,
            parse: parsed,
            imports,
            symbols,
            diagnostics,
            is_open,
        };
        if is_open {
            self.closed_order.retain(|p| p != &key);
        } else {
            self.closed_order.retain(|p| p != &key);
            self.closed_order.push(key.clone());
        }
        self.docs.insert(key, doc);
        self.evict_closed_if_needed();
    }

    fn recompute_imports_and_diags(&mut self, key: &Path) {
        if let Some(doc) = self.docs.get_mut(key) {
            doc.imports = extract_imports(key, &doc.text, &doc.parse, &self.package_roots);
            doc.diagnostics = compute_diagnostics(
                key,
                &doc.text,
                &doc.line_index,
                &doc.parse,
                &doc.imports,
                &doc.symbols,
            );
        }
    }

    // ------------------------------------------------------------ Queries

    /// Hierarchical outline for `textDocument/documentSymbol`.
    pub fn document_symbols(&self, path: &Path) -> Vec<DocumentSymbol> {
        let key = normalize_path(path);
        let Some(doc) = self.docs.get(&key) else {
            return Vec::new();
        };
        doc.symbols
            .iter()
            .map(|s| to_doc_symbol(s, &doc.text, &doc.line_index))
            .collect()
    }

    /// Substring search across all indexed documents for `workspace/symbol`.
    pub fn workspace_symbols(&self, query: &str) -> Vec<WorkspaceSymbol> {
        let q = query.trim().to_ascii_lowercase();
        let mut out = Vec::new();
        for (path, doc) in &self.docs {
            for sym in &doc.symbols {
                collect_ws_symbols(path, doc, sym, &q, &mut out);
            }
        }
        out.sort_by(|a, b| a.name.cmp(&b.name));
        out.truncate(200);
        out
    }

    /// Hover information at `pos`.
    pub fn hover(&self, path: &Path, pos: Position) -> Option<HoverInfo> {
        let key = normalize_path(path);
        let doc = self.docs.get(&key)?;
        let offset = doc.line_index.position_to_offset(&doc.text, pos);
        let (word, span) = ident_at_offset(&doc.text, &doc.parse.tokens, offset)?;

        // Check local variables / parameters first (shadows class/top-level symbols).
        if let Some(local) = find_local_in_scope(&doc.symbols, offset, word) {
            let ty = local.type_name.as_deref().unwrap_or("dynamic");
            let role = if local.is_param { "parameter" } else { "local" };
            return Some(HoverInfo {
                markdown: format!("```dart\n{ty} {word}\n```\n\n({role})"),
                start: doc.line_index.offset_to_position(&doc.text, span.start),
                end: doc.line_index.offset_to_position(&doc.text, span.end),
            });
        }

        if let Some((sym, _target_path)) = self.resolve_symbol(&key, offset, word) {
            let mut md = format!("```dart\n{}\n```", sym.signature);
            if let Some(container) = &sym.container {
                md.push_str(&format!("\n\nIn `{container}`"));
            }
            if let Some(doc_text) = &sym.doc {
                md.push_str(&format!("\n\n{doc_text}"));
            }
            return Some(HoverInfo {
                markdown: md,
                start: doc.line_index.offset_to_position(&doc.text, span.start),
                end: doc.line_index.offset_to_position(&doc.text, span.end),
            });
        }

        // Core built-in type hint.
        if let Some(desc) = builtin_type_doc(word) {
            return Some(HoverInfo {
                markdown: format!("```dart\nclass {word}\n```\n\n{desc}"),
                start: doc.line_index.offset_to_position(&doc.text, span.start),
                end: doc.line_index.offset_to_position(&doc.text, span.end),
            });
        }

        None
    }

    /// Go to definition at `pos`.
    pub fn definition(&self, path: &Path, pos: Position) -> Vec<Location> {
        let key = normalize_path(path);
        let Some(doc) = self.docs.get(&key) else {
            return Vec::new();
        };
        let offset = doc.line_index.position_to_offset(&doc.text, pos);

        // Clicking inside an import URI jumps directly to that file.
        for imp in &doc.imports {
            if imp.uri_span.contains_inclusive(offset) {
                if let Some(target) = &imp.resolved_path {
                    return vec![Location {
                        path: target.clone(),
                        start: Position::new(0, 0),
                        end: Position::new(0, 0),
                    }];
                }
            }
        }

        let Some((word, _span)) = ident_at_offset(&doc.text, &doc.parse.tokens, offset) else {
            return Vec::new();
        };

        // 1. Local variable or parameter in enclosing scope.
        if let Some(local) = find_local_in_scope(&doc.symbols, offset, word) {
            return vec![Location {
                path: key,
                start: doc.line_index.offset_to_position(&doc.text, local.name_span.start),
                end: doc.line_index.offset_to_position(&doc.text, local.name_span.end),
            }];
        }

        // 2. Symbol in current file or imported files.
        if let Some((sym, target_path)) = self.resolve_symbol(&key, offset, word) {
            if let Some(target_doc) = self.docs.get(&target_path) {
                return vec![Location {
                    path: target_path,
                    start: target_doc
                        .line_index
                        .offset_to_position(&target_doc.text, sym.name_span.start),
                    end: target_doc
                        .line_index
                        .offset_to_position(&target_doc.text, sym.name_span.end),
                }];
            }
        }

        Vec::new()
    }

    /// Context-aware completion candidates at `pos`.
    pub fn complete(&self, path: &Path, pos: Position) -> Vec<CompletionItem> {
        let key = normalize_path(path);
        let Some(doc) = self.docs.get(&key) else {
            return Vec::new();
        };
        let offset = doc.line_index.position_to_offset(&doc.text, pos);
        let prefix = ident_prefix_at(&doc.text, offset);
        let prefix_lower = prefix.to_ascii_lowercase();

        // Member access completion: `receiver.<caret>` or `receiver?.<caret>`
        if let Some(receiver) = receiver_before_dot(&doc.text, offset) {
            return self.complete_members(&key, doc, offset, &receiver, &prefix_lower);
        }

        let mut items = Vec::new();
        let mut seen = HashSet::new();

        let push = |items: &mut Vec<CompletionItem>, seen: &mut HashSet<String>, item: CompletionItem| {
            if !prefix_lower.is_empty() && !item.label.to_ascii_lowercase().starts_with(&prefix_lower) {
                return;
            }
            if seen.insert(item.label.clone()) {
                items.push(item);
            }
        };

        // 1. Locals & parameters in enclosing scope.
        for sym in &doc.symbols {
            collect_visible_locals(sym, offset, &mut |local| {
                push(
                    &mut items,
                    &mut seen,
                    CompletionItem {
                        label: local.name.clone(),
                        kind: CompletionKind::Variable,
                        detail: local.type_name.clone(),
                        documentation: None,
                        insert_text: local.name.clone(),
                    },
                );
            });
        }

        // 2. Members of enclosing class (when inside a class body).
        if let Some(cls) = enclosing_class(&doc.symbols, offset) {
            for m in &cls.members {
                push(&mut items, &mut seen, sym_to_completion(m));
            }
        }

        // 3. Top-level symbols in current file.
        for sym in &doc.symbols {
            push(&mut items, &mut seen, sym_to_completion(sym));
        }

        // 4. Imported file top-level symbols.
        for imp in &doc.imports {
            if let Some(prefix_name) = &imp.prefix {
                push(
                    &mut items,
                    &mut seen,
                    CompletionItem {
                        label: prefix_name.clone(),
                        kind: CompletionKind::Class,
                        detail: Some(format!("import prefix ({})", imp.uri)),
                        documentation: None,
                        insert_text: prefix_name.clone(),
                    },
                );
                continue;
            }
            if let Some(target_path) = &imp.resolved_path {
                if let Some(target_doc) = self.docs.get(target_path) {
                    for sym in &target_doc.symbols {
                        if !sym.name.starts_with('_') && imp.allows(&sym.name) {
                            push(&mut items, &mut seen, sym_to_completion(sym));
                        }
                    }
                }
            }
        }

        // 5. Common Dart core types.
        for (ty, doc_text) in CORE_TYPES {
            push(
                &mut items,
                &mut seen,
                CompletionItem {
                    label: (*ty).to_string(),
                    kind: CompletionKind::Class,
                    detail: Some("dart:core (stub)".to_string()),
                    documentation: Some((*doc_text).to_string()),
                    insert_text: (*ty).to_string(),
                },
            );
        }

        // 6. Keywords.
        for kw in RESERVED_WORDS.iter().chain(BUILTIN_AND_CONTEXTUAL_KEYWORDS.iter()) {
            push(
                &mut items,
                &mut seen,
                CompletionItem {
                    label: (*kw).to_string(),
                    kind: CompletionKind::Keyword,
                    detail: Some("keyword".to_string()),
                    documentation: None,
                    insert_text: (*kw).to_string(),
                },
            );
        }

        items.truncate(120);
        items
    }

    fn complete_members(
        &self,
        key: &Path,
        doc: &ParsedDoc,
        offset: usize,
        receiver: &str,
        prefix_lower: &str,
    ) -> Vec<CompletionItem> {
        let mut items = Vec::new();
        let mut seen = HashSet::new();

        // Import prefix completion (`prefix.<caret>`).
        for imp in &doc.imports {
            if imp.prefix.as_deref() == Some(receiver) {
                if let Some(target_path) = &imp.resolved_path {
                    if let Some(target_doc) = self.docs.get(target_path) {
                        for sym in &target_doc.symbols {
                            if !sym.name.starts_with('_')
                                && imp.allows(&sym.name)
                                && (prefix_lower.is_empty()
                                    || sym.name.to_ascii_lowercase().starts_with(prefix_lower))
                                && seen.insert(sym.name.clone())
                            {
                                items.push(sym_to_completion(sym));
                            }
                        }
                    }
                }
                return items;
            }
        }

        // Determine receiver type name.
        let type_name = if receiver == "this" || receiver == "super" {
            enclosing_class(&doc.symbols, offset).and_then(|c| {
                if receiver == "super" {
                    c.super_type.clone()
                } else {
                    Some(c.name.clone())
                }
            })
        } else if let Some(local) = find_local_in_scope(&doc.symbols, offset, receiver) {
            local.type_name.clone()
        } else if self.find_class_in_scope(key, receiver).is_some() {
            Some(receiver.to_string())
        } else {
            doc.symbols
                .iter()
                .flat_map(|s| s.members.iter())
                .find(|m| m.name == receiver)
                .and_then(|m| m.type_name.clone())
        };

        if let Some(ty) = type_name {
            let base_ty = strip_type_args(&ty);
            let mut visited = HashSet::new();
            let mut queue = vec![base_ty.to_string()];
            while let Some(name) = queue.pop() {
                if !visited.insert(name.clone()) {
                    continue;
                }
                if let Some((cls, _)) = self.find_class_in_scope(key, &name) {
                    for m in &cls.members {
                        if (prefix_lower.is_empty()
                            || m.name.to_ascii_lowercase().starts_with(prefix_lower))
                            && seen.insert(m.name.clone())
                        {
                            items.push(sym_to_completion(m));
                        }
                    }
                    for sup in cls.supertypes.iter().rev() {
                        queue.push(strip_type_args(sup).to_string());
                    }
                }
                // Built-in core type member completions (editor stubs).
                if let Some(core_members) = core_type_members(&name) {
                    for (mname, detail, kind) in core_members {
                        if (prefix_lower.is_empty()
                            || mname.to_ascii_lowercase().starts_with(prefix_lower))
                            && seen.insert((*mname).to_string())
                        {
                            items.push(CompletionItem {
                                label: (*mname).to_string(),
                                kind: *kind,
                                detail: Some((*detail).to_string()),
                                documentation: Some(format!("Built-in `{name}` member (stub)")),
                                insert_text: (*mname).to_string(),
                            });
                        }
                    }
                }
            }
        }

        // Common Dart Object methods as fallback when no specific members matched.
        if items.is_empty() {
            for (name, detail) in [
                ("toString", "String toString()"),
                ("hashCode", "int get hashCode"),
                ("runtimeType", "Type get runtimeType"),
            ] {
                if prefix_lower.is_empty() || name.to_ascii_lowercase().starts_with(prefix_lower) {
                    items.push(CompletionItem {
                        label: name.to_string(),
                        kind: CompletionKind::Method,
                        detail: Some(detail.to_string()),
                        documentation: None,
                        insert_text: name.to_string(),
                    });
                }
            }
        }

        items
    }

    /// Find all identifier references to the symbol at `pos`, respecting local
    /// scoping, named-argument labels, import combinators, and class ownership.
    pub fn references(&self, path: &Path, pos: Position, include_decl: bool) -> Vec<Location> {
        let key = normalize_path(path);
        let Some(doc) = self.docs.get(&key) else {
            return Vec::new();
        };
        let offset = doc.line_index.position_to_offset(&doc.text, pos);
        let Some((word, tok_span)) = ident_at_offset(&doc.text, &doc.parse.tokens, offset) else {
            return Vec::new();
        };

        let local_named_args = collect_named_arg_label_spans(&doc.parse.root);
        if local_named_args.contains(&tok_span) {
            return Vec::new();
        }

        // 1. Local variable / parameter references stay inside its scope, skipping
        // member accesses (`obj.x`), named-arg labels (`x:`), and shadowed inner scopes.
        if let Some(local) = find_local_in_scope(&doc.symbols, offset, word) {
            let mut out = Vec::new();
            for (i, tok) in doc.parse.tokens.iter().enumerate() {
                if tok.kind != TokenKind::Ident || tok.text(&doc.text) != word {
                    continue;
                }
                if !local.scope_span.contains_inclusive(tok.span.start) {
                    continue;
                }
                if local_named_args.contains(&tok.span) || is_after_dot(&doc.parse.tokens, i) {
                    continue;
                }
                // Skip if shadowed by a tighter inner local of the same name.
                if let Some(inner) = find_local_in_scope(&doc.symbols, tok.span.start, word) {
                    if inner.name_span != local.name_span {
                        continue;
                    }
                }
                if !include_decl && tok.span == local.name_span {
                    continue;
                }
                out.push(Location {
                    path: key.clone(),
                    start: doc.line_index.offset_to_position(&doc.text, tok.span.start),
                    end: doc.line_index.offset_to_position(&doc.text, tok.span.end),
                });
            }
            return out;
        }

        // 2. Top-level or class-member symbol references.
        let decl = self.resolve_symbol(&key, offset, word);
        let decl_file = decl
            .as_ref()
            .map(|(_, p)| p.clone())
            .unwrap_or_else(|| key.clone());
        let decl_span = decl.as_ref().map(|(s, _)| s.name_span);
        let decl_container = decl.as_ref().and_then(|(s, _)| s.container.clone());
        let is_private = word.starts_with('_');

        let mut search_paths: Vec<PathBuf> = self
            .docs
            .iter()
            .filter(|(p, d)| {
                if *p == &decl_file {
                    return true;
                }
                if is_private {
                    return false;
                }
                d.imports.iter().any(|i| {
                    i.resolved_path.as_deref() == Some(decl_file.as_path()) && i.allows(word)
                })
            })
            .map(|(p, _)| p.clone())
            .collect();
        search_paths.sort();

        let mut out = Vec::new();
        for sp in search_paths {
            let Some(d) = self.docs.get(&sp) else {
                continue;
            };
            let named_args = collect_named_arg_label_spans(&d.parse.root);
            for (i, tok) in d.parse.tokens.iter().enumerate() {
                if tok.kind != TokenKind::Ident || tok.text(&d.text) != word {
                    continue;
                }
                if named_args.contains(&tok.span) {
                    continue;
                }
                // Skip if shadowed by a local/parameter at this site.
                if !is_after_dot(&d.parse.tokens, i)
                    && find_local_in_scope(&d.symbols, tok.span.start, word).is_some()
                {
                    continue;
                }
                // For class members, verify ownership / receiver type so `A.value` != `B.value`.
                if let Some(ref owner) = decl_container {
                    if is_after_dot(&d.parse.tokens, i) {
                        if let Some(recv) = receiver_before_dot(&d.text, tok.span.start) {
                            let recv_ty = if recv == "this" || recv == "super" {
                                enclosing_class(&d.symbols, tok.span.start).map(|c| c.name.clone())
                            } else if let Some(loc) = find_local_in_scope(&d.symbols, tok.span.start, &recv) {
                                loc.type_name.clone()
                            } else {
                                Some(recv)
                            };
                            if let Some(rt) = recv_ty {
                                let base = strip_type_args(&rt);
                                if base != owner && !self.type_inherits(&sp, base, owner) {
                                    continue;
                                }
                            } else {
                                continue;
                            }
                        }
                    } else {
                        let enc = enclosing_class(&d.symbols, tok.span.start).map(|c| c.name.as_str());
                        if enc != Some(owner.as_str()) {
                            continue;
                        }
                    }
                } else if is_after_dot(&d.parse.tokens, i) {
                    // For top-level symbols, only match after `.` if it's an import prefix for `decl_file`.
                    let Some(recv) = receiver_before_dot(&d.text, tok.span.start) else {
                        continue;
                    };
                    let is_prefix = d.imports.iter().any(|imp| {
                        imp.prefix.as_deref() == Some(recv.as_str())
                            && imp.resolved_path.as_deref() == Some(decl_file.as_path())
                            && imp.allows(word)
                    });
                    if !is_prefix {
                        continue;
                    }
                }
                if !include_decl {
                    if let Some(dspan) = decl_span {
                        if sp == decl_file && tok.span == dspan {
                            continue;
                        }
                    }
                }
                out.push(Location {
                    path: sp.clone(),
                    start: d.line_index.offset_to_position(&d.text, tok.span.start),
                    end: d.line_index.offset_to_position(&d.text, tok.span.end),
                });
            }
        }
        out
    }

    fn type_inherits(&self, key: &Path, sub: &str, target: &str) -> bool {
        let mut visited = HashSet::new();
        let mut queue = vec![sub.to_string()];
        while let Some(cur) = queue.pop() {
            if cur == target {
                return true;
            }
            if !visited.insert(cur.clone()) {
                continue;
            }
            if let Some((cls, _)) = self.find_class_in_scope(key, &cur) {
                for sup in cls.supertypes {
                    queue.push(strip_type_args(&sup).to_string());
                }
            }
        }
        false
    }

    /// Validate whether the token at `pos` can be renamed and return its range and placeholder.
    pub fn prepare_rename(&self, path: &Path, pos: Position) -> Option<(Position, Position, String)> {
        let key = normalize_path(path);
        let doc = self.docs.get(&key)?;
        let offset = doc.line_index.position_to_offset(&doc.text, pos);
        let (word, span) = ident_at_offset(&doc.text, &doc.parse.tokens, offset)?;
        if !is_valid_dart_ident(word) {
            return None;
        }
        if collect_named_arg_label_spans(&doc.parse.root).contains(&span) {
            return None;
        }
        Some((
            doc.line_index.offset_to_position(&doc.text, span.start),
            doc.line_index.offset_to_position(&doc.text, span.end),
            word.to_string(),
        ))
    }

    /// Signature help for the enclosing call expression at `pos`.
    pub fn signature_help(&self, path: &Path, pos: Position) -> Option<SignatureInfo> {
        let key = normalize_path(path);
        let doc = self.docs.get(&key)?;
        let offset = doc.line_index.position_to_offset(&doc.text, pos);
        let (receiver, callee, active_param) = call_context_at(&doc.text, &doc.parse.tokens, offset)?;

        let sym = if let Some(ref recv) = receiver {
            // Check named constructor `Class.named(...)` first.
            if let Some((cls, _)) = self.find_class_in_scope(&key, recv) {
                let full_ctor = format!("{recv}.{callee}");
                cls.members
                    .iter()
                    .find(|m| m.name == full_ctor || m.name == callee)
                    .cloned()
            } else {
                // Instance member call `obj.method(...)`.
                let ty = find_local_in_scope(&doc.symbols, offset, recv)
                    .and_then(|l| l.type_name.clone())
                    .or_else(|| {
                        if recv == "this" {
                            enclosing_class(&doc.symbols, offset).map(|c| c.name.clone())
                        } else if recv == "super" {
                            enclosing_class(&doc.symbols, offset).and_then(|c| c.super_type.clone())
                        } else {
                            None
                        }
                    });
                ty.and_then(|t| self.find_member_on_type(&key, strip_type_args(&t), &callee))
            }
        } else {
            self.resolve_symbol(&key, offset, &callee).map(|(s, _)| s)
        }?;

        let target = if matches!(sym.kind, SymbolKind::Class) {
            // Prefer unnamed constructor matching class name over named factories.
            sym.members
                .iter()
                .find(|m| matches!(m.kind, SymbolKind::Constructor) && m.name == sym.name)
                .or_else(|| sym.members.iter().find(|m| matches!(m.kind, SymbolKind::Constructor)))
                .cloned()
                .unwrap_or(sym)
        } else {
            sym
        };
        if target.params.is_empty()
            && !matches!(
                target.kind,
                SymbolKind::Function | SymbolKind::Method | SymbolKind::Constructor
            )
        {
            return None;
        }
        let active_parameter = if target.params.is_empty() {
            0
        } else {
            active_param.min(target.params.len().saturating_sub(1))
        };
        Some(SignatureInfo {
            label: target.signature,
            documentation: target.doc,
            parameters: target.params,
            active_parameter,
        })
    }

    fn find_member_on_type(&self, key: &Path, type_name: &str, member: &str) -> Option<SymbolEntry> {
        let mut visited = HashSet::new();
        let mut queue = vec![type_name.to_string()];
        while let Some(name) = queue.pop() {
            if !visited.insert(name.clone()) {
                continue;
            }
            if let Some((cls, _)) = self.find_class_in_scope(key, &name) {
                if let Some(m) = cls.members.iter().find(|m| m.name == member) {
                    return Some(m.clone());
                }
                for sup in cls.supertypes.iter().rev() {
                    queue.push(strip_type_args(sup).to_string());
                }
            }
        }
        None
    }

    /// Rename the symbol at `pos` to `new_name`. Returns `None` if invalid.
    pub fn rename(&self, path: &Path, pos: Position, new_name: &str) -> Option<WorkspaceEdit> {
        let trimmed = new_name.trim();
        if !is_valid_dart_ident(trimmed) {
            return None;
        }
        let refs = self.references(path, pos, true);
        if refs.is_empty() {
            return None;
        }
        let mut grouped: HashMap<PathBuf, Vec<TextEdit>> = HashMap::new();
        for loc in refs {
            grouped.entry(loc.path).or_default().push(TextEdit {
                start: loc.start,
                end: loc.end,
                new_text: trimmed.to_string(),
            });
        }
        let mut changes: Vec<(PathBuf, Vec<TextEdit>)> = grouped.into_iter().collect();
        changes.sort_by(|a, b| a.0.cmp(&b.0));
        Some(WorkspaceEdit { changes })
    }

    /// Return targeted quick-fix code actions at `pos`.
    pub fn code_actions(&self, path: &Path, pos: Position) -> Vec<CodeAction> {
        let key = normalize_path(path);
        let Some(doc) = self.docs.get(&key) else {
            return Vec::new();
        };
        let mut actions = Vec::new();
        for diag in &doc.diagnostics {
            let line_hit =
                diag.start.line == pos.line || (diag.start.line <= pos.line && pos.line <= diag.end.line);
            if !line_hit {
                continue;
            }
            if diag.code == "DART_MISSING_SEMI" {
                actions.push(CodeAction {
                    title: "Insert missing ';'".to_string(),
                    kind: "quickfix",
                    edit: WorkspaceEdit {
                        changes: vec![(
                            key.clone(),
                            vec![TextEdit {
                                start: diag.start,
                                end: diag.start,
                                new_text: ";".to_string(),
                            }],
                        )],
                    },
                });
            } else if diag.code == "DART_DUP_IMPORT" {
                // Only remove the entire line when this directive is the sole content on it.
                let line_start_byte = doc.line_index.line_start(diag.start.line as usize);
                let next_line_byte = doc.line_index.line_start(diag.end.line as usize + 1);
                let diag_start_byte = doc.line_index.position_to_offset(&doc.text, diag.start);
                let diag_end_byte = doc.line_index.position_to_offset(&doc.text, diag.end);
                let prefix_blank = doc.text[line_start_byte..diag_start_byte].trim().is_empty();
                let suffix_blank = doc.text[diag_end_byte..next_line_byte.min(doc.text.len())]
                    .trim()
                    .is_empty();
                let (start, end) = if prefix_blank && suffix_blank {
                    let s = Position::new(diag.start.line, 0);
                    let e = if (diag.end.line as usize) + 1 < doc.line_index.line_count() {
                        Position::new(diag.end.line + 1, 0)
                    } else {
                        diag.end
                    };
                    (s, e)
                } else {
                    (diag.start, diag.end)
                };
                actions.push(CodeAction {
                    title: "Remove duplicate import".to_string(),
                    kind: "quickfix",
                    edit: WorkspaceEdit {
                        changes: vec![(
                            key.clone(),
                            vec![TextEdit {
                                start,
                                end,
                                new_text: String::new(),
                            }],
                        )],
                    },
                });
            }
        }
        actions
    }

    /// Format the full document using 2-space indentation.
    pub fn format(&self, path: &Path) -> Vec<TextEdit> {
        self.format_with_options(path, FormatOptions::default())
    }

    /// Format the full document using explicit LSP formatting options.
    pub fn format_with_options(&self, path: &Path, options: FormatOptions) -> Vec<TextEdit> {
        let key = normalize_path(path);
        let Some(doc) = self.docs.get(&key) else {
            return Vec::new();
        };
        let formatted = format_dart_with_options(&doc.text, options);
        if formatted == doc.text {
            return Vec::new();
        }
        let end = doc.line_index.offset_to_position(&doc.text, doc.text.len());
        vec![TextEdit {
            start: Position::new(0, 0),
            end,
            new_text: formatted,
        }]
    }

    // ------------------------------------------------------------ Resolution helpers

    fn resolve_symbol(&self, key: &Path, offset: usize, name: &str) -> Option<(SymbolEntry, PathBuf)> {
        let doc = self.docs.get(key)?;

        // Check enclosing class members first.
        if let Some(cls) = enclosing_class(&doc.symbols, offset) {
            if let Some(m) = cls.members.iter().find(|m| m.name == name) {
                return Some((m.clone(), key.to_path_buf()));
            }
        }

        // Top-level symbols in current file.
        if let Some(sym) = doc.symbols.iter().find(|s| s.name == name) {
            return Some((sym.clone(), key.to_path_buf()));
        }

        // Members of any class in current file (for `foo.bar` references).
        for cls in &doc.symbols {
            if let Some(m) = cls.members.iter().find(|m| m.name == name) {
                return Some((m.clone(), key.to_path_buf()));
            }
        }

        // Imported files (unqualified imports only, honoring `show`/`hide` and hiding `_private`).
        for imp in &doc.imports {
            if imp.prefix.is_some() || name.starts_with('_') || !imp.allows(name) {
                continue;
            }
            if let Some(target_path) = &imp.resolved_path {
                if let Some(target_doc) = self.docs.get(target_path) {
                    if let Some(sym) = target_doc.symbols.iter().find(|s| s.name == name) {
                        return Some((sym.clone(), target_path.clone()));
                    }
                    for cls in &target_doc.symbols {
                        if let Some(m) = cls.members.iter().find(|m| m.name == name) {
                            return Some((m.clone(), target_path.clone()));
                        }
                    }
                }
            }
        }

        None
    }

    fn find_class_in_scope(&self, key: &Path, name: &str) -> Option<(SymbolEntry, PathBuf)> {
        let doc = self.docs.get(key)?;
        if let Some(cls) = doc
            .symbols
            .iter()
            .find(|s| s.name == name && matches!(s.kind, SymbolKind::Class | SymbolKind::Interface | SymbolKind::Enum))
        {
            return Some((cls.clone(), key.to_path_buf()));
        }
        for imp in &doc.imports {
            if imp.prefix.is_some() || name.starts_with('_') || !imp.allows(name) {
                continue;
            }
            if let Some(target_path) = &imp.resolved_path {
                if let Some(target_doc) = self.docs.get(target_path) {
                    if let Some(cls) = target_doc
                        .symbols
                        .iter()
                        .find(|s| s.name == name && matches!(s.kind, SymbolKind::Class | SymbolKind::Interface | SymbolKind::Enum))
                    {
                        return Some((cls.clone(), target_path.clone()));
                    }
                }
            }
        }
        None
    }
}

// ------------------------------------------------------------------ Extraction

fn extract_imports(
    file_path: &Path,
    src: &str,
    parsed: &ParseResult,
    package_roots: &HashMap<String, PathBuf>,
) -> Vec<ImportEntry> {
    let mut out = Vec::new();
    for node in parsed.root.child_nodes() {
        if node.kind != SyntaxKind::ImportDirective {
            continue;
        }
        let Some(uri_tok) = node
            .child_tokens()
            .find(|t| matches!(t.kind, TokenKind::StringLit | TokenKind::StringStart))
        else {
            continue;
        };
        let raw = uri_tok.text(src);
        let uri = unquote_string(raw).to_string();
        let mut prefix = None;
        let mut deferred = false;
        let toks: Vec<&Token> = node.child_tokens().collect();
        for tok in &toks {
            if tok.kind == TokenKind::Ident && tok.text(src) == "deferred" {
                deferred = true;
            }
        }
        for pair in toks.windows(2) {
            if pair[0].kind == TokenKind::Ident
                && pair[0].text(src) == "as"
                && pair[1].kind == TokenKind::Ident
            {
                prefix = Some(pair[1].text(src).to_string());
                break;
            }
        }
        let mut show = Vec::new();
        let mut hide = Vec::new();
        for comb in node.child_nodes().filter(|n| n.kind == SyntaxKind::Combinator) {
            let mut ctoks = comb.child_tokens().filter(|t| t.kind == TokenKind::Ident);
            let Some(kw) = ctoks.next() else { continue };
            match kw.text(src) {
                "show" => show.extend(ctoks.map(|t| t.text(src).to_string())),
                "hide" => hide.extend(ctoks.map(|t| t.text(src).to_string())),
                _ => {}
            }
        }
        show.sort();
        hide.sort();
        let resolved_path = resolve_import_uri(file_path, &uri, package_roots);
        out.push(ImportEntry {
            uri,
            uri_span: uri_tok.span,
            full_span: node.span,
            prefix,
            deferred,
            show,
            hide,
            resolved_path,
        });
    }
    out
}

fn resolve_import_uri(
    from_file: &Path,
    uri: &str,
    package_roots: &HashMap<String, PathBuf>,
) -> Option<PathBuf> {
    if uri.starts_with("dart:") {
        return None;
    }
    if let Some(rest) = uri.strip_prefix("package:") {
        let (pkg, rel) = rest.split_once('/')?;
        let root = package_roots.get(pkg)?;
        let candidate = root.join(rel);
        return candidate.is_file().then(|| normalize_path(&candidate));
    }
    let dir = from_file.parent()?;
    let candidate = dir.join(uri);
    Some(normalize_path(&candidate))
}

fn extract_symbols(src: &str, parsed: &ParseResult) -> Vec<SymbolEntry> {
    let mut out = Vec::new();
    for node in parsed.root.child_nodes() {
        match node.kind {
            SyntaxKind::ClassDecl
            | SyntaxKind::MixinDecl
            | SyntaxKind::EnumDecl
            | SyntaxKind::ExtensionDecl
            | SyntaxKind::ExtensionTypeDecl => {
                if let Some(sym) = extract_type_decl(src, &parsed.tokens, node) {
                    out.push(sym);
                }
            }
            SyntaxKind::TypedefDecl => {
                if let Some(name_tok) = node.child_tokens().find(|t| {
                    t.kind == TokenKind::Ident && t.text(src) != "typedef"
                }) {
                    let name = name_tok.text(src).to_string();
                    out.push(SymbolEntry {
                        name: name.clone(),
                        kind: SymbolKind::Interface,
                        is_setter: false,
                        name_span: name_tok.span,
                        full_span: node.span,
                        container: None,
                        type_name: None,
                        signature: format!("typedef {name}"),
                        doc: leading_doc_comment(src, &parsed.tokens, node.span.start),
                        super_type: None,
                        supertypes: Vec::new(),
                        params: Vec::new(),
                        members: Vec::new(),
                        locals: Vec::new(),
                    });
                }
            }
            SyntaxKind::FunctionDecl => {
                if let Some(sym) = extract_callable(src, &parsed.tokens, node, None, SymbolKind::Function) {
                    out.push(sym);
                }
            }
            SyntaxKind::VariableDecl => {
                if let Some(sym) = extract_var_decl(src, &parsed.tokens, node, None, SymbolKind::Variable) {
                    out.push(sym);
                }
            }
            _ => {}
        }
    }
    out
}

fn extract_type_decl(src: &str, tokens: &[Token], node: &SyntaxNode) -> Option<SymbolEntry> {
    let (kind_kw, sym_kind) = match node.kind {
        SyntaxKind::ClassDecl => ("class", SymbolKind::Class),
        SyntaxKind::MixinDecl => ("mixin", SymbolKind::Interface),
        SyntaxKind::EnumDecl => ("enum", SymbolKind::Enum),
        SyntaxKind::ExtensionDecl => ("extension", SymbolKind::Class),
        SyntaxKind::ExtensionTypeDecl => ("type", SymbolKind::Class),
        _ => return None,
    };

    let toks: Vec<&Token> = node.child_tokens().collect();
    let kw_idx = toks
        .iter()
        .position(|t| t.kind == TokenKind::Ident && t.text(src) == kind_kw)?;
    let mut name_idx = kw_idx + 1;
    // Skip `const` in `extension type const UserId(int v)`.
    if node.kind == SyntaxKind::ExtensionTypeDecl
        && toks
            .get(name_idx)
            .is_some_and(|t| t.kind == TokenKind::Ident && t.text(src) == "const")
    {
        name_idx += 1;
    }
    let name_tok = toks.get(name_idx).copied()?;
    if name_tok.kind != TokenKind::Ident {
        return None;
    }
    // Unnamed extension: `extension on String {}`
    if node.kind == SyntaxKind::ExtensionDecl && name_tok.text(src) == "on" {
        return None;
    }
    let name = name_tok.text(src).to_string();

    let super_type = node
        .first_child(SyntaxKind::SuperClause)
        .and_then(|s| s.first_child(SyntaxKind::TypeRef))
        .map(|t| t.text(src).trim().to_string());
    let on_types: Vec<String> = node
        .first_child(SyntaxKind::OnClause)
        .map(|c| {
            c.child_nodes()
                .filter(|n| n.kind == SyntaxKind::TypeRef)
                .map(|t| t.text(src).trim().to_string())
                .collect()
        })
        .unwrap_or_default();
    let mixins: Vec<String> = node
        .first_child(SyntaxKind::WithClause)
        .map(|c| {
            c.child_nodes()
                .filter(|n| n.kind == SyntaxKind::TypeRef)
                .map(|t| t.text(src).trim().to_string())
                .collect()
        })
        .unwrap_or_default();
    let interfaces: Vec<String> = node
        .first_child(SyntaxKind::ImplementsClause)
        .map(|c| {
            c.child_nodes()
                .filter(|n| n.kind == SyntaxKind::TypeRef)
                .map(|t| t.text(src).trim().to_string())
                .collect()
        })
        .unwrap_or_default();

    let mut members = Vec::new();
    let member_iter: Vec<&SyntaxNode> = if let Some(member_list) = node.first_child(SyntaxKind::MemberList) {
        member_list.child_nodes().collect()
    } else if node.kind == SyntaxKind::EnumDecl {
        // Enhanced enum members sit directly under EnumDecl after `;`.
        node.child_nodes().collect()
    } else {
        Vec::new()
    };
    for m in member_iter {
        match m.kind {
            SyntaxKind::MethodDecl => {
                if let Some(s) = extract_callable(src, tokens, m, Some(&name), SymbolKind::Method) {
                    members.push(s);
                }
            }
            SyntaxKind::GetterDecl | SyntaxKind::SetterDecl => {
                if let Some(s) = extract_callable(src, tokens, m, Some(&name), SymbolKind::Property) {
                    members.push(s);
                }
            }
            SyntaxKind::ConstructorDecl => {
                if let Some(s) = extract_constructor(src, tokens, m, &name) {
                    members.push(s);
                }
            }
            SyntaxKind::FieldDecl => {
                if let Some(s) = extract_var_decl(src, tokens, m, Some(&name), SymbolKind::Field) {
                    members.push(s);
                }
            }
            _ => {}
        }
    }
    if node.kind == SyntaxKind::EnumDecl {
        for ec in node.child_nodes().filter(|n| n.kind == SyntaxKind::EnumConstant) {
            if let Some(tok) = ec.child_tokens().find(|t| t.kind == TokenKind::Ident) {
                members.push(SymbolEntry {
                    name: tok.text(src).to_string(),
                    kind: SymbolKind::EnumMember,
                    is_setter: false,
                    name_span: tok.span,
                    full_span: ec.span,
                    container: Some(name.clone()),
                    type_name: Some(name.clone()),
                    signature: format!("{name}.{}", tok.text(src)),
                    doc: leading_doc_comment(src, tokens, ec.span.start),
                    super_type: None,
                    supertypes: Vec::new(),
                    params: Vec::new(),
                    members: Vec::new(),
                    locals: Vec::new(),
                });
            }
        }
    }

    let mut sig = format!("{kind_kw} {name}");
    if let Some(sup) = &super_type {
        sig.push_str(&format!(" extends {sup}"));
    }
    if !mixins.is_empty() {
        sig.push_str(&format!(" with {}", mixins.join(", ")));
    }
    if !interfaces.is_empty() {
        sig.push_str(&format!(" implements {}", interfaces.join(", ")));
    }

    let mut supertypes = Vec::new();
    if let Some(sup) = &super_type {
        supertypes.push(sup.clone());
    }
    supertypes.extend(on_types);
    supertypes.extend(mixins.iter().cloned());
    supertypes.extend(interfaces.iter().cloned());

    Some(SymbolEntry {
        name,
        kind: sym_kind,
        is_setter: false,
        name_span: name_tok.span,
        full_span: node.span,
        container: None,
        type_name: None,
        signature: sig,
        doc: leading_doc_comment(src, tokens, node.span.start),
        super_type,
        supertypes,
        params: Vec::new(),
        members,
        locals: Vec::new(),
    })
}

fn extract_constructor(
    src: &str,
    tokens: &[Token],
    node: &SyntaxNode,
    container: &str,
) -> Option<SymbolEntry> {
    let idents: Vec<&Token> = node
        .child_tokens()
        .filter(|t| t.kind == TokenKind::Ident && !matches!(t.text(src), "const" | "factory" | "external"))
        .collect();
    let first = idents.first().copied()?;
    let (name, name_span) = if idents.len() >= 2 {
        (
            format!("{}.{}", first.text(src), idents[1].text(src)),
            idents[1].span,
        )
    } else {
        (first.text(src).to_string(), first.span)
    };
    let params = node
        .first_child(SyntaxKind::ParamList)
        .map(|p| p.text(src).trim().to_string())
        .unwrap_or_else(|| "()".to_string());
    let mut locals = Vec::new();
    let mut param_labels = Vec::new();
    let param_scope = node
        .first_child(SyntaxKind::Block)
        .map(|b| b.span)
        .unwrap_or(node.span);
    if let Some(plist) = node.first_child(SyntaxKind::ParamList) {
        extract_params(src, plist, param_scope, &mut locals);
        for p in plist.child_nodes().filter(|n| n.kind == SyntaxKind::Param) {
            param_labels.push(p.text(src).trim().to_string());
        }
    }
    if let Some(block) = node.first_child(SyntaxKind::Block) {
        extract_locals_from_block(src, block, &mut locals);
    }
    Some(SymbolEntry {
        name: name.clone(),
        kind: SymbolKind::Constructor,
        is_setter: false,
        name_span,
        full_span: node.span,
        container: Some(container.to_string()),
        type_name: Some(container.to_string()),
        signature: format!("{name}{params}"),
        doc: leading_doc_comment(src, tokens, node.span.start),
        super_type: None,
        supertypes: Vec::new(),
        params: param_labels,
        members: Vec::new(),
        locals,
    })
}

fn extract_callable(
    src: &str,
    tokens: &[Token],
    node: &SyntaxNode,
    container: Option<&str>,
    kind: SymbolKind,
) -> Option<SymbolEntry> {
    let ret_type = node
        .first_child(SyntaxKind::TypeRef)
        .or_else(|| node.first_child(SyntaxKind::RecordType))
        .map(|t| t.text(src).trim().to_string());
    let name_tok = node.child_tokens().find(|t| {
        t.kind == TokenKind::Ident
            && !matches!(
                t.text(src),
                "static" | "external" | "covariant" | "late" | "abstract" | "get" | "set" | "operator" | "async" | "sync"
            )
    })?;
    let name = name_tok.text(src).to_string();
    let params = node
        .first_child(SyntaxKind::ParamList)
        .map(|p| p.text(src).trim().to_string())
        .unwrap_or_else(|| {
            if node.kind == SyntaxKind::GetterDecl {
                String::new()
            } else {
                "()".to_string()
            }
        });
    let mut locals = Vec::new();
    let mut param_labels = Vec::new();
    let param_scope = node
        .first_child(SyntaxKind::Block)
        .map(|b| b.span)
        .unwrap_or(node.span);
    if let Some(plist) = node.first_child(SyntaxKind::ParamList) {
        extract_params(src, plist, param_scope, &mut locals);
        for p in plist.child_nodes().filter(|n| n.kind == SyntaxKind::Param) {
            param_labels.push(p.text(src).trim().to_string());
        }
    }
    if let Some(block) = node.first_child(SyntaxKind::Block) {
        extract_locals_from_block(src, block, &mut locals);
    }
    let is_setter = node.kind == SyntaxKind::SetterDecl;
    let prefix_kw = match node.kind {
        SyntaxKind::GetterDecl => "get ",
        SyntaxKind::SetterDecl => "set ",
        _ => "",
    };
    let sig = if let Some(rt) = &ret_type {
        format!("{rt} {prefix_kw}{name}{params}")
    } else {
        format!("{prefix_kw}{name}{params}")
    };
    Some(SymbolEntry {
        name,
        kind,
        is_setter,
        name_span: name_tok.span,
        full_span: node.span,
        container: container.map(str::to_string),
        type_name: ret_type,
        signature: sig,
        doc: leading_doc_comment(src, tokens, node.span.start),
        super_type: None,
        supertypes: Vec::new(),
        params: param_labels,
        members: Vec::new(),
        locals,
    })
}

fn extract_var_decl(
    src: &str,
    tokens: &[Token],
    node: &SyntaxNode,
    container: Option<&str>,
    kind: SymbolKind,
) -> Option<SymbolEntry> {
    let type_name = node
        .first_child(SyntaxKind::TypeRef)
        .or_else(|| node.first_child(SyntaxKind::RecordType))
        .map(|t| t.text(src).trim().to_string());
    let name_tok = node.child_tokens().find(|t| {
        t.kind == TokenKind::Ident
            && !matches!(
                t.text(src),
                "static" | "external" | "covariant" | "late" | "final" | "const" | "var"
            )
    })?;
    let name = name_tok.text(src).to_string();
    let ty_display = type_name.as_deref().unwrap_or("var");
    let signature = format!("{ty_display} {name}");
    Some(SymbolEntry {
        name: name.clone(),
        kind,
        is_setter: false,
        name_span: name_tok.span,
        full_span: node.span,
        container: container.map(str::to_string),
        type_name,
        signature,
        doc: leading_doc_comment(src, tokens, node.span.start),
        super_type: None,
        supertypes: Vec::new(),
        params: Vec::new(),
        members: Vec::new(),
        locals: Vec::new(),
    })
}

fn extract_params(src: &str, plist: &SyntaxNode, scope_span: Span, out: &mut Vec<LocalEntry>) {
    for param in plist.child_nodes().filter(|n| n.kind == SyntaxKind::Param) {
        let type_name = param
            .first_child(SyntaxKind::TypeRef)
            .or_else(|| param.first_child(SyntaxKind::RecordType))
            .map(|t| t.text(src).trim().to_string());
        let name_tok = param
            .child_tokens()
            .filter(|t| {
                t.kind == TokenKind::Ident
                    && !matches!(
                        t.text(src),
                        "required" | "covariant" | "final" | "const" | "var" | "this" | "super"
                    )
            })
            .last();
        if let Some(tok) = name_tok {
            out.push(LocalEntry {
                name: tok.text(src).to_string(),
                name_span: tok.span,
                scope_span,
                type_name,
                is_param: true,
            });
        }
    }
}

fn extract_locals_from_block(src: &str, block: &SyntaxNode, out: &mut Vec<LocalEntry>) {
    for child in block.child_nodes() {
        match child.kind {
            SyntaxKind::VarDeclStmt => {
                let explicit_type = child
                    .first_child(SyntaxKind::TypeRef)
                    .or_else(|| child.first_child(SyntaxKind::RecordType))
                    .map(|t| t.text(src).trim().to_string());
                // Capture all comma-separated declarators (`int a = 1, b = 2;`).
                let mut seen_eq = false;
                let mut after_eq_type_fallback = explicit_type.clone();
                for el in &child.children {
                    match el {
                        SyntaxElement::Token(tok) => {
                            if tok.kind == TokenKind::Eq {
                                seen_eq = true;
                            } else if tok.kind == TokenKind::Comma {
                                seen_eq = false;
                                after_eq_type_fallback = explicit_type.clone();
                            } else if tok.kind == TokenKind::Ident
                                && !seen_eq
                                && !matches!(tok.text(src), "late" | "final" | "const" | "var")
                            {
                                let inferred = after_eq_type_fallback
                                    .clone()
                                    .or_else(|| infer_initializer_type(src, child));
                                out.push(LocalEntry {
                                    name: tok.text(src).to_string(),
                                    name_span: tok.span,
                                    scope_span: Span::new(tok.span.start, block.span.end),
                                    type_name: inferred,
                                    is_param: false,
                                });
                            }
                        }
                        SyntaxElement::Node(_) => {}
                    }
                }
            }
            SyntaxKind::ForStmt => {
                // Capture `for (final item in items)`, `for (int i = 0; ...)`, `for (String s in items)`.
                if let Some(header) = child.first_child(SyntaxKind::ParenExpr) {
                    let htoks: Vec<&Token> = header.child_tokens().collect();
                    let mut idx = 0;
                    while idx < htoks.len() {
                        let tok = htoks[idx];
                        if tok.kind == TokenKind::Ident
                            && matches!(tok.text(src), "final" | "var" | "const")
                        {
                            idx += 1;
                        }
                        if idx >= htoks.len() {
                            break;
                        }
                        let t0 = htoks[idx];
                        if t0.kind == TokenKind::Ident {
                            let t1 = htoks.get(idx + 1).copied();
                            let t2 = htoks.get(idx + 2).copied();
                            if t1.is_some_and(|t| t.kind == TokenKind::Ident && t.text(src) != "in")
                                && t2.is_some_and(|t| {
                                    matches!(t.kind, TokenKind::Eq) || (t.kind == TokenKind::Ident && t.text(src) == "in")
                                })
                            {
                                out.push(LocalEntry {
                                    name: t1.unwrap().text(src).to_string(),
                                    name_span: t1.unwrap().span,
                                    scope_span: child.span,
                                    type_name: Some(t0.text(src).to_string()),
                                    is_param: false,
                                });
                                break;
                            }
                            if t1.is_some_and(|t| {
                                matches!(t.kind, TokenKind::Eq) || (t.kind == TokenKind::Ident && t.text(src) == "in")
                            }) {
                                out.push(LocalEntry {
                                    name: t0.text(src).to_string(),
                                    name_span: t0.span,
                                    scope_span: child.span,
                                    type_name: None,
                                    is_param: false,
                                });
                                break;
                            }
                        }
                        idx += 1;
                    }
                }
                extract_locals_from_block(src, child, out);
            }
            SyntaxKind::FunctionExpr => {
                if let Some(plist) = child.first_child(SyntaxKind::ParamList) {
                    let scope = child
                        .first_child(SyntaxKind::Block)
                        .map(|b| b.span)
                        .unwrap_or(child.span);
                    extract_params(src, plist, scope, out);
                }
                if let Some(b) = child.first_child(SyntaxKind::Block) {
                    extract_locals_from_block(src, b, out);
                }
            }
            SyntaxKind::CatchClause => {
                if let Some(header) = child.first_child(SyntaxKind::ParenExpr) {
                    let idents: Vec<&Token> = header
                        .child_tokens()
                        .filter(|t| t.kind == TokenKind::Ident)
                        .collect();
                    if let Some(err_tok) = idents.first() {
                        let ty = child
                            .first_child(SyntaxKind::TypeRef)
                            .map(|t| t.text(src).trim().to_string())
                            .or_else(|| Some("Object".to_string()));
                        out.push(LocalEntry {
                            name: err_tok.text(src).to_string(),
                            name_span: err_tok.span,
                            scope_span: child.span,
                            type_name: ty,
                            is_param: true,
                        });
                    }
                    if let Some(st_tok) = idents.get(1) {
                        out.push(LocalEntry {
                            name: st_tok.text(src).to_string(),
                            name_span: st_tok.span,
                            scope_span: child.span,
                            type_name: Some("StackTrace".to_string()),
                            is_param: true,
                        });
                    }
                }
                extract_locals_from_block(src, child, out);
            }
            SyntaxKind::Block
            | SyntaxKind::IfStmt
            | SyntaxKind::WhileStmt
            | SyntaxKind::DoWhileStmt
            | SyntaxKind::TryStmt
            | SyntaxKind::SwitchStmt
            | SyntaxKind::SwitchCase
            | SyntaxKind::LabeledStmt => {
                extract_locals_from_block(src, child, out);
            }
            _ => {}
        }
    }
}

fn leading_doc_comment(src: &str, tokens: &[Token], decl_start: usize) -> Option<String> {
    let mut idx = tokens.iter().position(|t| t.span.start >= decl_start)?;
    let mut doc_lines = Vec::new();
    while idx > 0 {
        idx -= 1;
        let tok = tokens[idx];
        match tok.kind {
            TokenKind::Whitespace => {
                // Allow a single newline between doc comment and decl, stop on blank line.
                if tok.text(src).matches('\n').count() >= 2 {
                    break;
                }
            }
            TokenKind::DocComment => {
                let raw = tok.text(src);
                let cleaned = if let Some(s) = raw.strip_prefix("///") {
                    s.trim().to_string()
                } else {
                    raw.trim_start_matches("/**")
                        .trim_end_matches("*/")
                        .lines()
                        .map(|l| l.trim().trim_start_matches('*').trim())
                        .collect::<Vec<_>>()
                        .join("\n")
                };
                doc_lines.push(cleaned);
            }
            _ => break,
        }
    }
    if doc_lines.is_empty() {
        None
    } else {
        doc_lines.reverse();
        Some(doc_lines.join("\n").trim().to_string())
    }
}

// ------------------------------------------------------------------ Diagnostics

fn compute_diagnostics(
    _path: &Path,
    src: &str,
    line_index: &LineIndex,
    parsed: &ParseResult,
    imports: &[ImportEntry],
    symbols: &[SymbolEntry],
) -> Vec<AnalysisDiagnostic> {
    let mut out = Vec::new();

    // 1. Lexer & parser diagnostics.
    for d in &parsed.diagnostics {
        out.push(to_analysis_diag(src, line_index, d));
    }

    // 2. Duplicate top-level declarations and duplicate class members.
    let mut top_seen: HashSet<&str> = HashSet::new();
    for sym in symbols {
        if !top_seen.insert(sym.name.as_str()) {
            out.push(AnalysisDiagnostic {
                start: line_index.offset_to_position(src, sym.name_span.start),
                end: line_index.offset_to_position(src, sym.name_span.end),
                severity: DiagnosticSeverity::Error,
                code: "DART_DUP_DECL".to_string(),
                message: format!("Duplicate declaration '{}'", sym.name),
            });
        }
        let mut member_seen: HashSet<(&str, bool)> = HashSet::new();
        let mut ctor_seen: HashSet<&str> = HashSet::new();
        for m in &sym.members {
            if matches!(m.kind, SymbolKind::Constructor) {
                if !ctor_seen.insert(m.name.as_str()) {
                    out.push(AnalysisDiagnostic {
                        start: line_index.offset_to_position(src, m.name_span.start),
                        end: line_index.offset_to_position(src, m.name_span.end),
                        severity: DiagnosticSeverity::Error,
                        code: "DART_DUP_MEMBER".to_string(),
                        message: format!("Duplicate constructor '{}' in '{}'", m.name, sym.name),
                    });
                }
            } else if !member_seen.insert((m.name.as_str(), m.is_setter)) {
                out.push(AnalysisDiagnostic {
                    start: line_index.offset_to_position(src, m.name_span.start),
                    end: line_index.offset_to_position(src, m.name_span.end),
                    severity: DiagnosticSeverity::Error,
                    code: "DART_DUP_MEMBER".to_string(),
                    message: format!("Duplicate member '{}' in '{}'", m.name, sym.name),
                });
            }
        }
    }

    // 3. Duplicate and unresolved imports (include deferred + show/hide combinators).
    let mut seen_imports: HashSet<(&str, Option<&str>, bool, &[String], &[String])> = HashSet::new();
    for imp in imports {
        let key = (
            imp.uri.as_str(),
            imp.prefix.as_deref(),
            imp.deferred,
            imp.show.as_slice(),
            imp.hide.as_slice(),
        );
        if !seen_imports.insert(key) {
            out.push(AnalysisDiagnostic {
                start: line_index.offset_to_position(src, imp.full_span.start),
                end: line_index.offset_to_position(src, imp.full_span.end),
                severity: DiagnosticSeverity::Warning,
                code: "DART_DUP_IMPORT".to_string(),
                message: format!("Duplicate import: '{}'", imp.uri),
            });
            continue;
        }
        if !imp.uri.starts_with("dart:") && !imp.uri.starts_with("package:") {
            if let Some(resolved) = &imp.resolved_path {
                if !resolved.is_file() {
                    out.push(AnalysisDiagnostic {
                        start: line_index.offset_to_position(src, imp.uri_span.start),
                        end: line_index.offset_to_position(src, imp.uri_span.end),
                        severity: DiagnosticSeverity::Warning,
                        code: "DART_UNRESOLVED_IMPORT".to_string(),
                        message: format!("Imported file not found: '{}'", imp.uri),
                    });
                }
            }
        }
    }

    // 4. Conservative literal type / nullability checks on declarations.
    check_literal_types(src, line_index, &parsed.root, &mut out);

    out
}

fn check_literal_types(
    src: &str,
    line_index: &LineIndex,
    node: &SyntaxNode,
    out: &mut Vec<AnalysisDiagnostic>,
) {
    if matches!(
        node.kind,
        SyntaxKind::VarDeclStmt | SyntaxKind::FieldDecl | SyntaxKind::VariableDecl
    ) {
        if let Some(type_node) = node.first_child(SyntaxKind::TypeRef) {
            let declared = type_node.text(src).trim();
            // Only check after `=` token
            let eq_idx = node
                .children
                .iter()
                .position(|el| el.as_token().is_some_and(|t| t.kind == TokenKind::Eq));
            if let Some(idx) = eq_idx {
                if let Some(init) = node.children.get(idx + 1).and_then(SyntaxElement::as_node) {
                    if let Some(actual) = literal_type(src, init) {
                        if let Some(msg) = check_assignable(declared, actual) {
                            out.push(AnalysisDiagnostic {
                                start: line_index.offset_to_position(src, init.span.start),
                                end: line_index.offset_to_position(src, init.span.end),
                                severity: DiagnosticSeverity::Error,
                                code: "DART_TYPE_MISMATCH".to_string(),
                                message: msg,
                            });
                        }
                    }
                }
            }
        }
    }
    for child in node.child_nodes() {
        check_literal_types(src, line_index, child, out);
    }
}

fn literal_type<'a>(src: &'a str, node: &SyntaxNode) -> Option<&'static str> {
    match node.kind {
        SyntaxKind::StringInterp => Some("String"),
        SyntaxKind::UnaryExpr => {
            let op = node.child_tokens().next()?;
            if matches!(op.kind, TokenKind::Minus) {
                let inner = node.child_nodes().next()?;
                let ty = literal_type(src, inner)?;
                if matches!(ty, "int" | "double") {
                    return Some(ty);
                }
            }
            None
        }
        SyntaxKind::LiteralExpr => {
            let tok = node.child_tokens().next()?;
            match tok.kind {
                TokenKind::StringLit => Some("String"),
                TokenKind::Number => {
                    let t = tok.text(src);
                    let is_hex = t.starts_with("0x") || t.starts_with("0X");
                    if t.contains('.') || ((t.contains('e') || t.contains('E')) && !is_hex) {
                        Some("double")
                    } else {
                        Some("int")
                    }
                }
                TokenKind::Ident => match tok.text(src) {
                    "true" | "false" => Some("bool"),
                    "null" => Some("Null"),
                    _ => None,
                },
                _ => None,
            }
        }
        _ => None,
    }
}

fn check_assignable(declared: &str, actual: &str) -> Option<String> {
    if declared == "dynamic" || declared == "Object?" {
        return None;
    }
    let nullable = declared.ends_with('?');
    let base = declared.trim_end_matches('?');
    if actual == "Null" {
        if nullable || base == "Null" {
            return None;
        }
        return Some(format!(
            "A value of type 'Null' can't be assigned to a non-nullable variable of type '{declared}'"
        ));
    }
    let ok = match base {
        "Object" => true,
        "num" => matches!(actual, "int" | "double"),
        "double" => matches!(actual, "double" | "int"), // Dart int->double coercion in literal context
        "int" => actual == "int",
        "String" => actual == "String",
        "bool" => actual == "bool",
        _ => return None, // Unknown/user type — stay conservative.
    };
    if ok {
        None
    } else {
        Some(format!(
            "A value of type '{actual}' can't be assigned to a variable of type '{declared}'"
        ))
    }
}

// ------------------------------------------------------------------ Helpers

fn to_analysis_diag(
    src: &str,
    line_index: &LineIndex,
    d: &ParseDiagnostic,
) -> AnalysisDiagnostic {
    let start = line_index.offset_to_position(src, d.span.start);
    let end = if d.span.is_empty() {
        Position::new(start.line, start.character + 1)
    } else {
        line_index.offset_to_position(src, d.span.end)
    };
    AnalysisDiagnostic {
        start,
        end,
        severity: d.severity.into(),
        code: d.code.to_string(),
        message: d.message.clone(),
    }
}

fn to_doc_symbol(sym: &SymbolEntry, src: &str, line_index: &LineIndex) -> DocumentSymbol {
    DocumentSymbol {
        name: sym.name.clone(),
        detail: sym.type_name.clone(),
        kind: sym.kind,
        start: line_index.offset_to_position(src, sym.full_span.start),
        end: line_index.offset_to_position(src, sym.full_span.end),
        selection_start: line_index.offset_to_position(src, sym.name_span.start),
        selection_end: line_index.offset_to_position(src, sym.name_span.end),
        children: sym
            .members
            .iter()
            .map(|m| to_doc_symbol(m, src, line_index))
            .collect(),
    }
}

fn collect_ws_symbols(
    path: &Path,
    doc: &ParsedDoc,
    sym: &SymbolEntry,
    query_lower: &str,
    out: &mut Vec<WorkspaceSymbol>,
) {
    if query_lower.is_empty() || sym.name.to_ascii_lowercase().contains(query_lower) {
        out.push(WorkspaceSymbol {
            name: sym.name.clone(),
            kind: sym.kind,
            container: sym.container.clone(),
            location: Location {
                path: path.to_path_buf(),
                start: doc.line_index.offset_to_position(&doc.text, sym.name_span.start),
                end: doc.line_index.offset_to_position(&doc.text, sym.name_span.end),
            },
        });
    }
    for m in &sym.members {
        collect_ws_symbols(path, doc, m, query_lower, out);
    }
}

fn sym_to_completion(sym: &SymbolEntry) -> CompletionItem {
    let kind = match sym.kind {
        SymbolKind::Class | SymbolKind::File => CompletionKind::Class,
        SymbolKind::Interface => CompletionKind::Interface,
        SymbolKind::Enum => CompletionKind::Enum,
        SymbolKind::EnumMember => CompletionKind::EnumMember,
        SymbolKind::Method => CompletionKind::Method,
        SymbolKind::Function => CompletionKind::Function,
        SymbolKind::Constructor => CompletionKind::Constructor,
        SymbolKind::Field => CompletionKind::Field,
        SymbolKind::Property => CompletionKind::Property,
        SymbolKind::Variable => CompletionKind::Variable,
    };
    CompletionItem {
        label: sym.name.clone(),
        kind,
        detail: Some(sym.signature.clone()),
        documentation: sym.doc.clone(),
        insert_text: sym.name.clone(),
    }
}

fn enclosing_class(symbols: &[SymbolEntry], offset: usize) -> Option<&SymbolEntry> {
    symbols.iter().find(|s| {
        matches!(s.kind, SymbolKind::Class | SymbolKind::Interface | SymbolKind::Enum)
            && s.full_span.contains_inclusive(offset)
    })
}

fn collect_visible_locals(sym: &SymbolEntry, offset: usize, f: &mut impl FnMut(&LocalEntry)) {
    if sym.full_span.contains_inclusive(offset) {
        for local in &sym.locals {
            if local.scope_span.contains_inclusive(offset) {
                f(local);
            }
        }
        for m in &sym.members {
            collect_visible_locals(m, offset, f);
        }
    }
}

fn find_local_in_scope<'a>(
    symbols: &'a [SymbolEntry],
    offset: usize,
    name: &str,
) -> Option<&'a LocalEntry> {
    for sym in symbols {
        if sym.full_span.contains_inclusive(offset) {
            for m in &sym.members {
                if let Some(found) = find_local_in_scope(std::slice::from_ref(m), offset, name) {
                    return Some(found);
                }
            }
            // Prefer innermost scope containing offset.
            if let Some(local) = sym
                .locals
                .iter()
                .filter(|l| l.name == name && l.scope_span.contains_inclusive(offset))
                .min_by_key(|l| l.scope_span.len())
            {
                return Some(local);
            }
        }
    }
    None
}

fn ident_at_offset<'a>(src: &'a str, tokens: &[Token], offset: usize) -> Option<(&'a str, Span)> {
    // Binary search over sorted token spans.
    let idx = tokens.partition_point(|t| t.span.end < offset);
    for tok in tokens.iter().skip(idx).take(2) {
        if tok.span.start > offset {
            break;
        }
        if tok.kind == TokenKind::Ident && tok.span.contains_inclusive(offset) {
            return Some((tok.text(src), tok.span));
        }
    }
    None
}

fn is_ident_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_' || c == '$'
}

fn ident_prefix_at(src: &str, offset: usize) -> &str {
    let end = dart_syntax::position::clamp_char_boundary(src, offset);
    let prefix = &src[..end];
    let start = prefix
        .char_indices()
        .rev()
        .take_while(|&(_, c)| is_ident_char(c))
        .last()
        .map(|(i, _)| i)
        .unwrap_or(end);
    &src[start..end]
}

fn receiver_before_dot(src: &str, offset: usize) -> Option<String> {
    let end = dart_syntax::position::clamp_char_boundary(src, offset);
    let before_prefix = &src[..end];
    let stripped = before_prefix.trim_end_matches(is_ident_char);
    let trimmed = stripped.trim_end();
    let without_dot = trimmed
        .strip_suffix("?.")
        .or_else(|| trimmed.strip_suffix('.'))?
        .trim_end();
    let start = without_dot
        .char_indices()
        .rev()
        .take_while(|&(_, c)| is_ident_char(c))
        .last()
        .map(|(i, _)| i)?;
    Some(without_dot[start..].to_string())
}

fn strip_type_args(ty: &str) -> &str {
    let s = ty.trim().trim_end_matches('?');
    s.split('<').next().unwrap_or(s).trim()
}

fn unquote_string(raw: &str) -> &str {
    let s = raw.strip_prefix('r').unwrap_or(raw);
    for q in ["'''", "\"\"\"", "'", "\""] {
        if let Some(inner) = s.strip_prefix(q) {
            return inner.strip_suffix(q).unwrap_or(inner);
        }
    }
    s
}

fn is_valid_dart_ident(s: &str) -> bool {
    let mut chars = s.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    if !(first.is_alphabetic() || first == '_' || first == '$') {
        return false;
    }
    if !chars.all(|c| c.is_alphanumeric() || c == '_' || c == '$') {
        return false;
    }
    !RESERVED_WORDS.contains(&s)
}

fn normalize_path(path: &Path) -> PathBuf {
    let raw = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    #[cfg(windows)]
    {
        let s = raw.to_string_lossy();
        let stripped = if let Some(unc) = s.strip_prefix(r"\\?\UNC\") {
            format!(r"\\{unc}")
        } else if let Some(local) = s.strip_prefix(r"\\?\") {
            local.to_string()
        } else {
            s.into_owned()
        };
        return PathBuf::from(stripped.replace('/', "\\").to_ascii_lowercase());
    }
    #[cfg(not(windows))]
    {
        raw
    }
}

fn collect_dart_files(
    dir: &Path,
    out: &mut Vec<PathBuf>,
    visited_dirs: &mut HashSet<PathBuf>,
    limit: usize,
    depth: usize,
) {
    if out.len() >= limit || depth >= MAX_DIR_DEPTH {
        return;
    }
    let canon = normalize_path(dir);
    if !visited_dirs.insert(canon) {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        if out.len() >= limit {
            return;
        }
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        // Skip symlinked directories to prevent cycles.
        if ft.is_symlink() && ft.is_dir() {
            continue;
        }
        let path = entry.path();
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if ft.is_dir() {
            if matches!(
                name.as_ref(),
                ".git" | ".dart_tool" | "build" | "target" | "node_modules" | ".idea"
            ) {
                continue;
            }
            collect_dart_files(&path, out, visited_dirs, limit, depth + 1);
        } else if path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|ext| ext.eq_ignore_ascii_case("dart"))
        {
            out.push(normalize_path(&path));
        }
    }
}

const CORE_TYPES: &[(&str, &str)] = &[
    ("Object", "Base class of all non-null Dart objects."),
    ("String", "An immutable sequence of UTF-16 code units."),
    ("int", "An integer number."),
    ("double", "A double-precision floating-point number."),
    ("num", "Supertype of int and double."),
    ("bool", "Boolean values true and false."),
    ("List", "An indexable collection of objects with a length."),
    ("Map", "A collection of key/value pairs."),
    ("Set", "A collection of objects in which each object can occur only once."),
    ("Iterable", "A collection of values that can be accessed sequentially."),
    ("Future", "An object representing a delayed computation."),
    ("Stream", "A source of asynchronous data events."),
    ("Duration", "A span of time."),
    ("dynamic", "Disables static type checking for an expression."),
    ("void", "Indicates a value that should not be used."),
];

fn builtin_type_doc(name: &str) -> Option<&'static str> {
    CORE_TYPES
        .iter()
        .find(|(ty, _)| *ty == name)
        .map(|(_, doc)| *doc)
}

/// Infer a conservative type name from a `VarDeclStmt` initializer expression.
fn infer_initializer_type(src: &str, var_stmt: &SyntaxNode) -> Option<String> {
    let eq_idx = var_stmt
        .children
        .iter()
        .position(|el| el.as_token().is_some_and(|t| t.kind == TokenKind::Eq))?;
    let init = var_stmt
        .children
        .get(eq_idx + 1)
        .and_then(SyntaxElement::as_node)?;
    infer_expr_type(src, init)
}

fn infer_expr_type(src: &str, expr: &SyntaxNode) -> Option<String> {
    match expr.kind {
        SyntaxKind::StringInterp => Some("String".to_string()),
        SyntaxKind::LiteralExpr => {
            if let Some(tok) = expr.child_tokens().next() {
                return match tok.kind {
                    TokenKind::StringLit => Some("String".to_string()),
                    TokenKind::Number => {
                        let t = tok.text(src);
                        let is_hex = t.starts_with("0x") || t.starts_with("0X");
                        if t.contains('.') || ((t.contains('e') || t.contains('E')) && !is_hex) {
                            Some("double".to_string())
                        } else {
                            Some("int".to_string())
                        }
                    }
                    TokenKind::Ident => match tok.text(src) {
                        "true" | "false" => Some("bool".to_string()),
                        "null" => Some("Null".to_string()),
                        "new" | "const" => expr.child_nodes().next().and_then(|n| infer_expr_type(src, n)),
                        _ => None,
                    },
                    _ => None,
                };
            }
            expr.child_nodes().next().and_then(|n| infer_expr_type(src, n))
        }
        SyntaxKind::ListLiteral => Some("List".to_string()),
        SyntaxKind::SetOrMapLiteral => {
            let text = expr.text(src);
            if text.contains(':') {
                Some("Map".to_string())
            } else {
                Some("Set".to_string())
            }
        }
        SyntaxKind::CallExpr => {
            let callee = expr.child_nodes().next()?;
            match callee.kind {
                SyntaxKind::IdentExpr => {
                    let name = callee.text(src).trim();
                    if name.chars().next().is_some_and(|c| c.is_ascii_uppercase()) {
                        Some(name.to_string())
                    } else {
                        None
                    }
                }
                SyntaxKind::MemberExpr => {
                    // Named constructor like `Foo.named()` or `DateTime.now()`
                    let first = callee.child_nodes().next()?.text(src).trim();
                    if first.chars().next().is_some_and(|c| c.is_ascii_uppercase()) {
                        Some(first.to_string())
                    } else {
                        None
                    }
                }
                _ => None,
            }
        }
        SyntaxKind::ParenExpr => expr.child_nodes().next().and_then(|n| infer_expr_type(src, n)),
        _ => None,
    }
}

/// Find the enclosing call's optional receiver, callee identifier, and 0-based
/// active parameter index using lexer tokens (ignoring strings, comments, and
/// nested `<...>` generic type arguments).
fn call_context_at(src: &str, tokens: &[Token], offset: usize) -> Option<(Option<String>, String, usize)> {
    let sig: Vec<&Token> = tokens
        .iter()
        .filter(|t| !t.kind.is_trivia() && t.kind != TokenKind::Eof && t.span.start < offset)
        .collect();
    let mut i = sig.len();
    let mut paren_depth = 0usize;
    let mut bracket_depth = 0usize;
    let mut brace_depth = 0usize;
    let mut angle_depth = 0usize;
    let mut commas = 0usize;

    while i > 0 {
        i -= 1;
        match sig[i].kind {
            TokenKind::RParen => paren_depth += 1,
            TokenKind::LParen => {
                if paren_depth == 0 {
                    // Walk back past optional generic type args `<...>`.
                    let mut c = i;
                    if c > 0 && sig[c - 1].kind == TokenKind::Gt {
                        let mut ad = 1usize;
                        c -= 1;
                        while c > 0 && ad > 0 {
                            c -= 1;
                            match sig[c].kind {
                                TokenKind::Gt => ad += 1,
                                TokenKind::Lt => ad -= 1,
                                _ => {}
                            }
                        }
                    }
                    if c == 0 || sig[c - 1].kind != TokenKind::Ident {
                        return None;
                    }
                    let callee = sig[c - 1].text(src).to_string();
                    let receiver = if c >= 3
                        && matches!(sig[c - 2].kind, TokenKind::Dot | TokenKind::QuestionDot)
                        && sig[c - 3].kind == TokenKind::Ident
                    {
                        Some(sig[c - 3].text(src).to_string())
                    } else {
                        None
                    };
                    return Some((receiver, callee, commas));
                }
                paren_depth -= 1;
            }
            TokenKind::RBracket => bracket_depth += 1,
            TokenKind::LBracket => bracket_depth = bracket_depth.saturating_sub(1),
            TokenKind::RBrace => brace_depth += 1,
            TokenKind::LBrace => brace_depth = brace_depth.saturating_sub(1),
            TokenKind::Gt if paren_depth == 0 && bracket_depth == 0 && brace_depth == 0 => {
                angle_depth += 1;
            }
            TokenKind::Lt if paren_depth == 0 && bracket_depth == 0 && brace_depth == 0 => {
                angle_depth = angle_depth.saturating_sub(1);
            }
            TokenKind::Comma
                if paren_depth == 0
                    && bracket_depth == 0
                    && brace_depth == 0
                    && angle_depth == 0 =>
            {
                commas += 1;
            }
            _ => {}
        }
    }
    None
}

fn collect_named_arg_label_spans(root: &SyntaxNode) -> HashSet<Span> {
    let mut out = HashSet::new();
    let mut stack = vec![root];
    while let Some(node) = stack.pop() {
        if node.kind == SyntaxKind::NamedArg {
            if let Some(tok) = node.child_tokens().next() {
                if tok.kind == TokenKind::Ident {
                    out.insert(tok.span);
                }
            }
        }
        for child in node.child_nodes() {
            stack.push(child);
        }
    }
    out
}

fn is_after_dot(tokens: &[Token], idx: usize) -> bool {
    let mut j = idx;
    while j > 0 {
        j -= 1;
        if tokens[j].kind.is_trivia() {
            continue;
        }
        return matches!(tokens[j].kind, TokenKind::Dot | TokenKind::QuestionDot);
    }
    false
}

type CoreMember = (&'static str, &'static str, CompletionKind);

const STRING_MEMBERS: &[CoreMember] = &[
    ("length", "int get length", CompletionKind::Property),
    ("isEmpty", "bool get isEmpty", CompletionKind::Property),
    ("isNotEmpty", "bool get isNotEmpty", CompletionKind::Property),
    ("toUpperCase", "String toUpperCase()", CompletionKind::Method),
    ("toLowerCase", "String toLowerCase()", CompletionKind::Method),
    ("trim", "String trim()", CompletionKind::Method),
    ("split", "List<String> split(Pattern pattern)", CompletionKind::Method),
    ("substring", "String substring(int start, [int? end])", CompletionKind::Method),
    ("contains", "bool contains(Pattern other)", CompletionKind::Method),
    ("startsWith", "bool startsWith(Pattern pattern)", CompletionKind::Method),
    ("endsWith", "bool endsWith(String other)", CompletionKind::Method),
    ("replaceAll", "String replaceAll(Pattern from, String replace)", CompletionKind::Method),
];

const LIST_MEMBERS: &[CoreMember] = &[
    ("length", "int get length", CompletionKind::Property),
    ("isEmpty", "bool get isEmpty", CompletionKind::Property),
    ("isNotEmpty", "bool get isNotEmpty", CompletionKind::Property),
    ("first", "E get first", CompletionKind::Property),
    ("last", "E get last", CompletionKind::Property),
    ("add", "void add(E value)", CompletionKind::Method),
    ("addAll", "void addAll(Iterable<E> iterable)", CompletionKind::Method),
    ("remove", "bool remove(Object? value)", CompletionKind::Method),
    ("clear", "void clear()", CompletionKind::Method),
    ("contains", "bool contains(Object? element)", CompletionKind::Method),
    ("map", "Iterable<T> map<T>(T Function(E) toElement)", CompletionKind::Method),
    ("where", "Iterable<E> where(bool Function(E) test)", CompletionKind::Method),
    ("forEach", "void forEach(void Function(E) action)", CompletionKind::Method),
    ("fold", "T fold<T>(T initialValue, T Function(T, E) combine)", CompletionKind::Method),
    ("sort", "void sort([int Function(E, E)? compare])", CompletionKind::Method),
    ("toList", "List<E> toList({bool growable = true})", CompletionKind::Method),
    ("toSet", "Set<E> toSet()", CompletionKind::Method),
    ("join", "String join([String separator = ''])", CompletionKind::Method),
];

const MAP_MEMBERS: &[CoreMember] = &[
    ("length", "int get length", CompletionKind::Property),
    ("isEmpty", "bool get isEmpty", CompletionKind::Property),
    ("isNotEmpty", "bool get isNotEmpty", CompletionKind::Property),
    ("keys", "Iterable<K> get keys", CompletionKind::Property),
    ("values", "Iterable<V> get values", CompletionKind::Property),
    ("entries", "Iterable<MapEntry<K, V>> get entries", CompletionKind::Property),
    ("containsKey", "bool containsKey(Object? key)", CompletionKind::Method),
    ("containsValue", "bool containsValue(Object? value)", CompletionKind::Method),
    ("remove", "V? remove(Object? key)", CompletionKind::Method),
    ("putIfAbsent", "V putIfAbsent(K key, V Function() ifAbsent)", CompletionKind::Method),
    ("clear", "void clear()", CompletionKind::Method),
    ("forEach", "void forEach(void Function(K, V) action)", CompletionKind::Method),
];

const NUM_MEMBERS: &[CoreMember] = &[
    ("abs", "num abs()", CompletionKind::Method),
    ("round", "int round()", CompletionKind::Method),
    ("floor", "int floor()", CompletionKind::Method),
    ("ceil", "int ceil()", CompletionKind::Method),
    ("toDouble", "double toDouble()", CompletionKind::Method),
    ("toInt", "int toInt()", CompletionKind::Method),
    ("toStringAsFixed", "String toStringAsFixed(int fractionDigits)", CompletionKind::Method),
    ("clamp", "num clamp(num lowerLimit, num upperLimit)", CompletionKind::Method),
];

const FUTURE_MEMBERS: &[CoreMember] = &[
    ("then", "Future<R> then<R>(FutureOr<R> Function(T) onValue)", CompletionKind::Method),
    ("catchError", "Future<T> catchError(Function onError)", CompletionKind::Method),
    ("whenComplete", "Future<T> whenComplete(FutureOr<void> Function() action)", CompletionKind::Method),
];

const STREAM_MEMBERS: &[CoreMember] = &[
    ("listen", "StreamSubscription<T> listen(void Function(T)? onData)", CompletionKind::Method),
    ("map", "Stream<S> map<S>(S Function(T) convert)", CompletionKind::Method),
    ("where", "Stream<T> where(bool Function(T) test)", CompletionKind::Method),
    ("toList", "Future<List<T>> toList()", CompletionKind::Method),
];

fn core_type_members(type_name: &str) -> Option<&'static [CoreMember]> {
    match type_name {
        "String" => Some(STRING_MEMBERS),
        "List" | "Set" | "Iterable" => Some(LIST_MEMBERS),
        "Map" => Some(MAP_MEMBERS),
        "int" | "double" | "num" => Some(NUM_MEMBERS),
        "Future" => Some(FUTURE_MEMBERS),
        "Stream" => Some(STREAM_MEMBERS),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn diagnostics_report_syntax_duplicate_and_type_errors() {
        let mut ws = Workspace::default();
        let path = PathBuf::from("test.dart");
        let src = r#"
class A {}
class A {}
void main() {
  int x = 'not an int';
  String s = null;
  double ok = 3;
}
"#;
        let diags = ws.did_open(&path, 1, src.to_string());
        assert!(diags.iter().any(|d| d.code == "DART_DUP_DECL"), "{diags:?}");
        assert!(
            diags.iter().filter(|d| d.code == "DART_TYPE_MISMATCH").count() == 2,
            "{diags:?}"
        );
    }

    #[test]
    fn incremental_edit_clears_diagnostic() {
        let mut ws = Workspace::default();
        let path = PathBuf::from("main.dart");
        let diags = ws.did_open(&path, 1, "void main() {\n  print('hi')\n}\n".to_string());
        assert!(diags.iter().any(|d| d.code == "DART_MISSING_SEMI"), "{diags:?}");

        let diags2 = ws
            .apply_incremental_change(&path, 2, Position::new(1, 13), Position::new(1, 13), ";")
            .expect("incremental edit");
        assert!(diags2.is_empty(), "expected clean file after fix: {diags2:?}");
    }

    #[test]
    fn completion_hover_definition_rename_and_symbols() {
        let mut ws = Workspace::default();
        let path = PathBuf::from("greeter.dart");
        let src = r#"/// Greets people.
class Greeter {
  final String prefix = 'Hi';
  String greet(String name) => '$prefix, $name!';
}

void main() {
  final Greeter g = Greeter();
  g.
}
"#;
        ws.did_open(&path, 1, src.to_string());

        // Member completion after `g.`
        let items = ws.complete(&path, Position::new(8, 4));
        assert!(items.iter().any(|i| i.label == "greet"), "{items:?}");
        assert!(items.iter().any(|i| i.label == "prefix"), "{items:?}");

        // Hover on `Greeter` includes doc comment.
        let hover = ws.hover(&path, Position::new(1, 8)).expect("hover");
        assert!(hover.markdown.contains("Greets people."), "{}", hover.markdown);

        // Go to definition on `Greeter` in `main`.
        let defs = ws.definition(&path, Position::new(7, 10));
        assert_eq!(defs.len(), 1);
        assert_eq!(defs[0].start.line, 1);

        // Document symbols include class and members.
        let syms = ws.document_symbols(&path);
        assert_eq!(syms.len(), 2);
        assert_eq!(syms[0].name, "Greeter");
        assert_eq!(syms[0].children.len(), 2);

        // Rename `Greeter` updates every occurrence.
        let edit = ws.rename(&path, Position::new(1, 8), "Speaker").expect("rename");
        assert_eq!(edit.changes.len(), 1);
        assert_eq!(edit.changes[0].1.len(), 3);
    }

    #[test]
    fn quick_fix_inserts_missing_semicolon() {
        let mut ws = Workspace::default();
        let path = PathBuf::from("fix.dart");
        let diags = ws.did_open(&path, 1, "void main() {\n  final x = 1\n}\n".to_string());
        assert!(diags.iter().any(|d| d.code == "DART_MISSING_SEMI"));
        let actions = ws.code_actions(&path, Position::new(1, 10));
        assert_eq!(actions.len(), 1);
        assert_eq!(actions[0].edit.changes[0].1[0].new_text, ";");
    }

    #[test]
    fn cross_file_relative_import_definition() {
        let dir = std::env::temp_dir().join(format!("dart-ws-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let helper = dir.join("helper.dart");
        let main = dir.join("main.dart");
        std::fs::write(&helper, "int add(int a, int b) => a + b;\n").unwrap();
        std::fs::write(&main, "import 'helper.dart';\nvoid main() {\n  add(1, 2);\n}\n").unwrap();

        let mut ws = Workspace::new(Some(dir.clone()));
        ws.index_root();
        let diags = ws.did_open(&main, 1, std::fs::read_to_string(&main).unwrap());
        assert!(diags.is_empty(), "{diags:?}");

        let defs = ws.definition(&main, Position::new(2, 3));
        assert_eq!(defs.len(), 1);
        assert!(defs[0].path.ends_with("helper.dart"));
        assert_eq!(defs[0].start.line, 0);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn inferred_types_mixins_and_core_member_completion() {
        let mut ws = Workspace::default();
        let path = PathBuf::from("infer.dart");
        let src = r#"
mixin Logger {
  void log(String msg) => print(msg);
}

class Animal {
  void breathe() {}
}

class Dog extends Animal with Logger {
  void bark() {}
}

void main() {
  final d = Dog();
  d.
  final s = 'hello';
  s.
  final items = [1, 2, 3];
  items.
}
"#;
        ws.did_open(&path, 1, src.to_string());

        let d_items = ws.complete(&path, Position::new(15, 4));
        assert!(d_items.iter().any(|i| i.label == "bark"), "d_items: {d_items:?}");
        assert!(d_items.iter().any(|i| i.label == "log"), "d_items: {d_items:?}");
        assert!(d_items.iter().any(|i| i.label == "breathe"), "d_items: {d_items:?}");

        let s_items = ws.complete(&path, Position::new(17, 4));
        assert!(s_items.iter().any(|i| i.label == "toUpperCase"), "s_items: {s_items:?}");

        let l_items = ws.complete(&path, Position::new(19, 8));
        assert!(l_items.iter().any(|i| i.label == "where"), "l_items: {l_items:?}");
    }

    #[test]
    fn signature_help_prepare_rename_and_dup_import_quick_fix() {
        let mut ws = Workspace::default();
        let path = PathBuf::from("sig.dart");
        let src = "import 'dart:core';\nimport 'dart:core';\n/// Sums values.\nint sum(int a, int b) => a + b;\nvoid main() {\n  sum(1, );\n}\n";
        let diags = ws.did_open(&path, 1, src.to_string());
        assert!(diags.iter().any(|d| d.code == "DART_DUP_IMPORT"), "{diags:?}");

        let actions = ws.code_actions(&path, Position::new(1, 5));
        assert!(
            actions.iter().any(|a| a.title.contains("Remove duplicate import")),
            "{actions:?}"
        );

        let sig = ws.signature_help(&path, Position::new(5, 9)).expect("sig help");
        assert!(sig.label.contains("sum("), "{}", sig.label);
        assert_eq!(sig.parameters.len(), 2);
        assert_eq!(sig.active_parameter, 1);

        // prepare_rename rejects keywords and accepts valid identifiers.
        assert!(ws.prepare_rename(&path, Position::new(4, 1)).is_none());
        let prep = ws.prepare_rename(&path, Position::new(3, 5)).expect("prep");
        assert_eq!(prep.2, "sum");
    }

    #[test]
    fn import_show_and_hide_combinators_filter_resolution() {
        let dir = std::env::temp_dir().join(format!("dart-comb-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let lib = dir.join("lib.dart");
        let main = dir.join("main.dart");
        std::fs::write(&lib, "void visible() {}\nvoid hidden() {}\n").unwrap();
        std::fs::write(
            &main,
            "import 'lib.dart' show visible;\nvoid main() {\n  visible();\n  hidden();\n}\n",
        )
        .unwrap();

        let mut ws = Workspace::new(Some(dir.clone()));
        ws.index_root();
        ws.did_open(&main, 1, std::fs::read_to_string(&main).unwrap());

        assert_eq!(ws.definition(&main, Position::new(2, 3)).len(), 1);
        assert!(ws.definition(&main, Position::new(3, 3)).is_empty());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn regression_scoped_rename_getter_setter_hex_and_hover_shadow() {
        let mut ws = Workspace::default();
        let path = PathBuf::from("regress.dart");
        let src = r#"
class A {
  int _x = 0;
  int get x => _x;
  set x(int v) => _x = v;
  int value = 1;
}
class B {
  int value = 2;
}
void f({int value = 3}) {
  final a = A();
  final b = B();
  int okHex = 0XE;
  print(a.value + b.value + value + okHex);
}
"#;
        let diags = ws.did_open(&path, 1, src.to_string());
        // Valid getter+setter pair and uppercase hex `0XE` must not emit errors.
        assert!(diags.is_empty(), "unexpected diagnostics: {diags:?}");

        // Hover on parameter `value` inside `f` must show `int value (parameter)`, not `B.value`.
        let hover = ws.hover(&path, Position::new(14, 29)).expect("hover param");
        assert!(hover.markdown.contains("parameter"), "{}", hover.markdown);

        // Renaming `A.value` must NOT rename `B.value` or parameter `value`.
        let edit = ws.rename(&path, Position::new(5, 8), "amount").expect("rename");
        assert_eq!(edit.changes.len(), 1);
        // Only declaration `A.value` and `a.value`.
        assert_eq!(edit.changes[0].1.len(), 2, "{:?}", edit.changes[0].1);
    }

    #[test]
    fn regression_signature_help_ignores_commas_in_strings_and_generics() {
        let mut ws = Workspace::default();
        let path = PathBuf::from("sig_reg.dart");
        let src = r#"
int combine(String a, int b) => b;
void main() {
  combine('hello, world', );
}
"#;
        ws.did_open(&path, 1, src.to_string());
        let sig = ws.signature_help(&path, Position::new(3, 26)).expect("sig help");
        assert_eq!(sig.active_parameter, 1, "{sig:?}");
    }

    #[test]
    fn regression_dup_import_same_line_and_combinators() {
        let mut ws = Workspace::default();
        let path = PathBuf::from("imp.dart");
        // Different combinators are NOT duplicates.
        let src_ok = "import 'dart:core' show String;\nimport 'dart:core' show int;\n";
        let diags_ok = ws.did_open(&path, 1, src_ok.to_string());
        assert!(
            !diags_ok.iter().any(|d| d.code == "DART_DUP_IMPORT"),
            "{diags_ok:?}"
        );

        // Same-line duplicate quick-fix deletes only the second import, not both.
        let src_dup = "import 'dart:core'; import 'dart:core';\n";
        ws.did_change(&path, 2, src_dup.to_string());
        let actions = ws.code_actions(&path, Position::new(0, 25));
        assert_eq!(actions.len(), 1);
        let edit = &actions[0].edit.changes[0].1[0];
        assert!(edit.start.character > 0, "must not delete from col 0: {edit:?}");
    }
}
