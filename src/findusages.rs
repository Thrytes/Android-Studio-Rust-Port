//! Semantic Find Usages for Kotlin and Java sources (parity catalog RS-044).
//!
//! Android Studio answers "find usages" with its language model rather than a
//! text search: a local named `count` shadows a field named `count`,
//! `Helper.run()` and `Other.run()` are different functions, and a name inside
//! a comment or a string is not a usage at all. This module is a
//! dependency-free approximation of that behaviour for the Kotlin and Java
//! shapes an Android project uses.
//!
//! # Input format
//!
//! The index consumes source text, not a binary format. Files are added as
//! `(path, text)` pairs:
//!
//! ```text
//! package com.example.app            // the file's package, optional
//! import com.example.util.Helper     // explicit, aliased or star import
//! class MainActivity { ... }         // type declaration
//! fun onCreate(state: Bundle) { }    // function with parameters and body
//! val title: String = "..."          // property (type body) or local
//! ```
//!
//! A lexer drops comments and string/char literals, a brace-driven scanner
//! records scopes, declarations and identifier occurrences, and a resolver
//! ties every occurrence to the declaration it names.
//!
//! # Resolution rules
//!
//! For `receiver.name` the receiver is tried first; otherwise an occurrence
//! resolves to the first match in this order:
//!
//! 1. The declaration at the occurrence itself.
//! 2. The innermost enclosing scope that declares the name: parameters and
//!    locals shadow outer locals, which shadow members of the enclosing type.
//!    A local is only visible after its declaration.
//! 3. A member of the receiver's type, when the receiver is a type name or a
//!    variable with an explicit type annotation.
//! 4. A declaration brought in by an explicit, aliased or star import.
//! 5. A unique top-level declaration in the same package.
//!
//! Ambiguity resolves to nothing: two same-named top-level functions in one
//! package are not guessed between, because a plausible-looking wrong answer
//! is worse than no answer.
//!
//! # Deliberate limits
//!
//! This is a scope model, not a compiler. Generics, overload resolution,
//! inheritance, extension functions, smart casts, lambda return types and
//! expression-bodied function parameters are approximated. Overloads that
//! share a name resolve as one symbol, and the body of an expression-bodied
//! function is scanned in the enclosing scope.

/// A 1-based line and a 1-based character column.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Position {
    pub line: usize,
    pub column: usize,
}

impl Position {
    /// A position at `line`/`column`, both counted from one.
    pub const fn new(line: usize, column: usize) -> Self {
        Self { line, column }
    }
}

/// What a declaration declares.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeclKind {
    Class,
    Interface,
    Object,
    Enum,
    Record,
    Function,
    Property,
    Parameter,
    Local,
}

impl DeclKind {
    /// A short human-readable tag, used in reports.
    pub const fn label(self) -> &'static str {
        match self {
            DeclKind::Class => "class",
            DeclKind::Interface => "interface",
            DeclKind::Object => "object",
            DeclKind::Enum => "enum",
            DeclKind::Record => "record",
            DeclKind::Function => "function",
            DeclKind::Property => "property",
            DeclKind::Parameter => "parameter",
            DeclKind::Local => "local",
        }
    }

    /// Whether this declaration names a type.
    pub const fn is_type(self) -> bool {
        matches!(
            self,
            DeclKind::Class
                | DeclKind::Interface
                | DeclKind::Object
                | DeclKind::Enum
                | DeclKind::Record
        )
    }

    /// Whether this declaration names a value rather than a type.
    pub const fn is_variable(self) -> bool {
        matches!(self, DeclKind::Property | DeclKind::Parameter | DeclKind::Local)
    }
}

/// A symbol declaration found in the indexed sources.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Declaration {
    /// Declared name, without backticks.
    pub name: String,
    pub kind: DeclKind,
    /// File the declaration lives in, exactly as passed to [`ProjectIndex::add_file`].
    pub path: String,
    /// Position of the first character of the name.
    pub position: Position,
    /// Enclosing type and function names, outermost first. The package is not
    /// included here; it is part of [`Declaration::qualified_name`].
    pub container: Vec<String>,
    /// Package-qualified name, for example `com.example.MainActivity.onCreate`.
    pub qualified_name: String,
}

impl Declaration {
    /// The name as `container.name`, without the package.
    pub fn short_name(&self) -> String {
        let mut out = self.container.join(".");
        if !out.is_empty() {
            out.push('.');
        }
        out.push_str(&self.name);
        out
    }
}

/// How an occurrence uses its declaration.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UsageKind {
    /// Followed by `(`, so it names something called.
    Call,
    /// Used where a type is expected.
    Type,
    /// Plain read of a value.
    Read,
    /// Assignment target (`=`, `+=`, `++`, ...).
    Write,
    /// Member access through an explicit receiver.
    Qualified,
}

impl UsageKind {
    /// A short tag, used in reports.
    pub const fn label(self) -> &'static str {
        match self {
            UsageKind::Call => "call",
            UsageKind::Type => "type",
            UsageKind::Read => "read",
            UsageKind::Write => "write",
            UsageKind::Qualified => "qualified",
        }
    }
}

/// One reference to a declaration.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Usage {
    pub path: String,
    pub position: Position,
    pub kind: UsageKind,
    /// The source line, trimmed, for a results list.
    pub context: String,
}

/// The target of a search and every reference to it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SearchResult {
    pub target: Declaration,
    pub usages: Vec<Usage>,
}

impl SearchResult {
    /// Whether the target is never referenced.
    pub fn is_empty(&self) -> bool {
        self.usages.is_empty()
    }

    /// Number of references (the declaration itself is not counted).
    pub fn usage_count(&self) -> usize {
        self.usages.len()
    }
}

/// Render a search result as text, one usage per line.
///
/// The first line is `N usages of <name>` (or `No usages of <name>.`), and
/// every following line is `path:line:column [kind] source line`.
pub fn report(result: &SearchResult) -> String {
    if result.usages.is_empty() {
        return format!("No usages of {}.", result.target.name);
    }
    let noun = if result.usages.len() == 1 { "usage" } else { "usages" };
    let mut out = format!("{} {} of {}\n", result.usages.len(), noun, result.target.name);
    for usage in &result.usages {
        out.push_str(&format!(
            "{}:{}:{} [{}] {}\n",
            usage.path,
            usage.position.line,
            usage.position.column,
            usage.kind.label(),
            usage.context
        ));
    }
    out
}

/// Scope-aware symbol index over a set of Kotlin/Java files.
///
/// Paths must be strings the caller can map back to its documents. Adding the
/// same path again replaces the earlier revision: the old declarations stay in
/// memory but are never resolved to or listed.
#[derive(Default)]
pub struct ProjectIndex {
    files: Vec<File>,
    declarations: Vec<Declaration>,
    meta: Vec<SymbolMeta>,
}

impl ProjectIndex {
    /// An empty index.
    pub fn new() -> Self {
        Self::default()
    }

    /// Build an index from `(path, text)` pairs.
    pub fn from_files(files: &[(String, &str)]) -> Self {
        let mut index = Self::new();
        for (path, text) in files {
            index.add_file(path, text);
        }
        index
    }

    /// Add one file, replacing any earlier revision of the same path.
    pub fn add_file(&mut self, path: &str, text: &str) {
        self.scan(path, text);
    }

    /// Every live declaration, in indexing order.
    pub fn declarations(&self) -> impl Iterator<Item = &Declaration> + '_ {
        self.declarations
            .iter()
            .enumerate()
            .filter(move |(id, _)| {
                self.files
                    .get(self.meta[*id].file)
                    .map(|file| file.live)
                    .unwrap_or(false)
            })
            .map(|(_, declaration)| declaration)
    }

    /// The declaration whose name contains `line`/`column`, if any.
    pub fn declaration_at(
        &self,
        path: &str,
        line: usize,
        column: usize,
    ) -> Option<&Declaration> {
        let (file_index, occurrence_index) =
            self.occurrence_at(path, Position::new(line, column))?;
        let occurrence = self.files.get(file_index)?.occurrences.get(occurrence_index)?;
        self.declarations.get(occurrence.declaration?)
    }

    /// The symbol named at `line`/`column`: a declaration or the declaration a
    /// usage resolves to.
    pub fn symbol_at(&self, path: &str, line: usize, column: usize) -> Option<&Declaration> {
        let (file_index, occurrence_index) =
            self.occurrence_at(path, Position::new(line, column))?;
        let occurrence = self.files.get(file_index)?.occurrences.get(occurrence_index)?;
        let target = self.resolve(file_index, occurrence)?;
        self.declarations.get(target)
    }

    /// Find every usage of the symbol at `line`/`column`.
    ///
    /// Returns `None` when nothing is named there or the name does not resolve.
    pub fn find_usages_at(
        &self,
        path: &str,
        line: usize,
        column: usize,
    ) -> Option<SearchResult> {
        let (file_index, occurrence_index) =
            self.occurrence_at(path, Position::new(line, column))?;
        let occurrence = self.files.get(file_index)?.occurrences.get(occurrence_index)?;
        let target = self.resolve(file_index, occurrence)?;
        let declaration = self.declarations.get(target)?.clone();
        let usages = self.collect_usages(target);
        Some(SearchResult {
            target: declaration,
            usages,
        })
    }

    /// Find every usage of `target`, matched by path, position and name.
    ///
    /// A declaration that is no longer part of a live file revision has no
    /// usages.
    pub fn find_usages(&self, target: &Declaration) -> Vec<Usage> {
        let target_id = self
            .declarations
            .iter()
            .enumerate()
            .find(|(id, declaration)| {
                *declaration == target
                    && self
                        .files
                        .get(self.meta[*id].file)
                        .map(|file| file.live)
                        .unwrap_or(false)
            })
            .map(|(id, _)| id);
        match target_id {
            Some(id) => self.collect_usages(id),
            None => Vec::new(),
        }
    }

    // ------------------------------------------------------------ resolution

    /// Resolve one occurrence to a declaration id.
    fn resolve(&self, file_index: usize, occurrence: &Occurrence) -> Option<usize> {
        if let Some(declaration) = occurrence.declaration {
            return Some(declaration);
        }

        // An explicit receiver beats lexical lookup: `Helper.run()` is
        // Helper's run even when the enclosing class also has a `run`.
        if occurrence.qualified {
            if let Some(qualifier) = occurrence.qualifier.as_deref() {
                if let Some(found) = self.resolve_receiver(file_index, qualifier, occurrence) {
                    return Some(found);
                }
            }
        }

        if let Some(found) = self.lookup(
            file_index,
            occurrence.scope,
            &occurrence.name,
            occurrence.position,
        ) {
            return Some(found);
        }

        if let Some(found) = self.imported_declaration(file_index, &occurrence.name) {
            return Some(found);
        }

        self.package_declaration(file_index, &occurrence.name)
    }

    /// Resolve `receiver.name` through the receiver's type.
    fn resolve_receiver(
        &self,
        file_index: usize,
        qualifier: &str,
        occurrence: &Occurrence,
    ) -> Option<usize> {
        if qualifier == "this" {
            if let Some(type_id) = self.nearest_type(file_index, occurrence.scope) {
                if let Some(member) = self.member_of(type_id, &occurrence.name) {
                    return Some(member);
                }
            }
        }
        if let Some(type_id) = self.type_named(qualifier, file_index, occurrence.scope) {
            if let Some(member) = self.member_of(type_id, &occurrence.name) {
                return Some(member);
            }
        }
        // A variable with an explicit type annotation, e.g. `val h: Helper`.
        if let Some(variable) =
            self.lookup(file_index, occurrence.scope, qualifier, occurrence.position)
        {
            if let Some(type_name) = self
                .meta
                .get(variable)
                .and_then(|meta| meta.var_type.as_deref())
            {
                if let Some(type_id) = self.type_named(type_name, file_index, occurrence.scope) {
                    if let Some(member) = self.member_of(type_id, &occurrence.name) {
                        return Some(member);
                    }
                }
            }
        }
        None
    }

    /// Walk the scope chain from `scope` outward.
    fn lookup(
        &self,
        file_index: usize,
        scope: usize,
        name: &str,
        position: Position,
    ) -> Option<usize> {
        let file = self.files.get(file_index)?;
        let mut current = Some(scope);
        while let Some(scope) = current {
            if let Some(found) = self.declaration_in_scope(file_index, scope, name, position) {
                return Some(found);
            }
            current = file.scopes.get(scope).and_then(|scope| scope.parent);
        }
        None
    }

    /// The first declaration of `name` directly in `scope` that is visible at
    /// `position`.
    fn declaration_in_scope(
        &self,
        file_index: usize,
        scope: usize,
        name: &str,
        position: Position,
    ) -> Option<usize> {
        for (id, declaration) in self.declarations.iter().enumerate() {
            let meta = &self.meta[id];
            if meta.file != file_index || meta.scope != scope || declaration.name != name {
                continue;
            }
            if !self.files.get(meta.file).map(|file| file.live).unwrap_or(false) {
                continue;
            }
            if declaration.kind == DeclKind::Local && declaration.position > position {
                continue;
            }
            return Some(id);
        }
        None
    }

    /// A type named `name` visible from `file_index`/`scope`.
    fn type_named(&self, name: &str, file_index: usize, scope: usize) -> Option<usize> {
        let file = self.files.get(file_index)?;

        let mut visible = Vec::new();
        let mut in_file = Vec::new();
        for (id, declaration) in self.declarations.iter().enumerate() {
            let meta = &self.meta[id];
            if meta.file != file_index
                || declaration.name != name
                || !declaration.kind.is_type()
                || !self.files.get(meta.file).map(|file| file.live).unwrap_or(false)
            {
                continue;
            }
            in_file.push(id);
            if self.scope_visible(file, scope, meta.scope) {
                visible.push(id);
            }
        }
        if visible.len() == 1 {
            return Some(visible[0]);
        }
        if visible.is_empty() && in_file.len() == 1 {
            return Some(in_file[0]);
        }

        for import in &file.imports {
            if import.star {
                let qualified = join_name(&import.segments.join("."), name);
                if let Some(id) = self.declaration_by_qualified_name(&qualified) {
                    if self.declarations.get(id).map(|d| d.kind.is_type()).unwrap_or(false) {
                        return Some(id);
                    }
                }
            } else {
                let bound = import
                    .alias
                    .clone()
                    .or_else(|| import.segments.last().cloned())
                    .unwrap_or_default();
                if bound == name {
                    let qualified = import.segments.join(".");
                    if let Some(id) = self.declaration_by_qualified_name(&qualified) {
                        if self.declarations.get(id).map(|d| d.kind.is_type()).unwrap_or(false) {
                            return Some(id);
                        }
                    }
                }
            }
        }

        let mut same_package = Vec::new();
        for (id, declaration) in self.declarations.iter().enumerate() {
            let meta = &self.meta[id];
            if declaration.name != name
                || !declaration.kind.is_type()
                || meta.owner.is_some()
                || !self.files.get(meta.file).map(|file| file.live).unwrap_or(false)
            {
                continue;
            }
            if self.files.get(meta.file).map(|other| other.package == file.package).unwrap_or(false)
            {
                same_package.push(id);
            }
        }
        if same_package.len() == 1 {
            return Some(same_package[0]);
        }
        None
    }

    /// A direct member of the type declared by `type_id`.
    fn member_of(&self, type_id: usize, name: &str) -> Option<usize> {
        for (id, declaration) in self.declarations.iter().enumerate() {
            if self.meta[id].owner != Some(type_id) || declaration.name != name {
                continue;
            }
            if self.files.get(self.meta[id].file).map(|file| file.live).unwrap_or(false) {
                return Some(id);
            }
        }
        None
    }

    /// The innermost enclosing type declaration of `scope`.
    fn nearest_type(&self, file_index: usize, scope: usize) -> Option<usize> {
        let file = self.files.get(file_index)?;
        let mut current = Some(scope);
        while let Some(id) = current {
            let scope = file.scopes.get(id)?;
            if scope.kind == ScopeKind::Type {
                if let Some(declaration) = scope.decl {
                    return Some(declaration);
                }
            }
            current = scope.parent;
        }
        None
    }

    /// A declaration named by an import statement.
    fn imported_declaration(&self, file_index: usize, name: &str) -> Option<usize> {
        let file = self.files.get(file_index)?;
        for import in &file.imports {
            if import.star {
                let qualified = join_name(&import.segments.join("."), name);
                if let Some(id) = self.declaration_by_qualified_name(&qualified) {
                    return Some(id);
                }
            } else {
                let bound = import
                    .alias
                    .clone()
                    .or_else(|| import.segments.last().cloned())
                    .unwrap_or_default();
                if bound == name {
                    let qualified = import.segments.join(".");
                    if let Some(id) = self.declaration_by_qualified_name(&qualified) {
                        return Some(id);
                    }
                }
            }
        }
        None
    }

    /// A unique top-level declaration of `name` in the same package but
    /// another file.
    fn package_declaration(&self, file_index: usize, name: &str) -> Option<usize> {
        let file = self.files.get(file_index)?;
        let mut found = Vec::new();
        for (id, declaration) in self.declarations.iter().enumerate() {
            let meta = &self.meta[id];
            if declaration.name != name || meta.owner.is_some() || meta.file == file_index {
                continue;
            }
            if !matches!(
                declaration.kind,
                DeclKind::Class
                    | DeclKind::Interface
                    | DeclKind::Object
                    | DeclKind::Enum
                    | DeclKind::Record
                    | DeclKind::Function
                    | DeclKind::Property
            ) {
                continue;
            }
            let other = match self.files.get(meta.file) {
                Some(other) if other.live => other,
                _ => continue,
            };
            if other.package == file.package {
                found.push(id);
            }
        }
        if found.len() == 1 {
            Some(found[0])
        } else {
            None
        }
    }

    /// A live declaration whose package-qualified name is exactly `qualified`.
    fn declaration_by_qualified_name(&self, qualified: &str) -> Option<usize> {
        for (id, declaration) in self.declarations.iter().enumerate() {
            if declaration.qualified_name != qualified {
                continue;
            }
            if self.files.get(self.meta[id].file).map(|file| file.live).unwrap_or(false) {
                return Some(id);
            }
        }
        None
    }

    /// Whether `target` is on the parent chain of `scope`.
    fn scope_visible(&self, file: &File, scope: usize, target: usize) -> bool {
        let mut current = Some(scope);
        while let Some(id) = current {
            if id == target {
                return true;
            }
            current = file.scopes.get(id).and_then(|scope| scope.parent);
        }
        false
    }

    /// Every reference that resolves to `target_id`.
    fn collect_usages(&self, target_id: usize) -> Vec<Usage> {
        let target_kind = self
            .declarations
            .get(target_id)
            .map(|declaration| declaration.kind);
        let mut usages = Vec::new();
        for (file_index, file) in self.files.iter().enumerate() {
            if !file.live {
                continue;
            }
            for occurrence in &file.occurrences {
                if occurrence.declaration.is_some() {
                    continue;
                }
                if self.resolve(file_index, occurrence) != Some(target_id) {
                    continue;
                }
                // A name token can be recorded twice when the declaration is
                // created later than the token (lambda parameters are declared
                // at the arrow). The token at the declaration position is the
                // declaration, not a usage.
                if let Some(target) = self.declarations.get(target_id) {
                    if target.path == file.path && target.position == occurrence.position {
                        continue;
                    }
                }
                let kind = if occurrence.call {
                    UsageKind::Call
                } else if occurrence.write {
                    UsageKind::Write
                } else if target_kind.map(|kind| kind.is_type()).unwrap_or(false) {
                    UsageKind::Type
                } else if occurrence.qualified {
                    UsageKind::Qualified
                } else {
                    UsageKind::Read
                };
                let context = file
                    .lines
                    .get(occurrence.position.line.saturating_sub(1))
                    .map(|line| line.trim().to_string())
                    .unwrap_or_default();
                usages.push(Usage {
                    path: file.path.clone(),
                    position: occurrence.position,
                    kind,
                    context,
                });
            }
        }
        usages.sort_by(|a, b| (&a.path, a.position).cmp(&(&b.path, b.position)));
        usages.dedup_by(|a, b| a.path == b.path && a.position == b.position);
        usages
    }

    /// The live occurrence whose name covers `position`.
    fn occurrence_at(&self, path: &str, position: Position) -> Option<(usize, usize)> {
        for (file_index, file) in self.files.iter().enumerate() {
            if !file.live || file.path != path {
                continue;
            }
            for (occurrence_index, occurrence) in file.occurrences.iter().enumerate() {
                if occurrence.position.line != position.line {
                    continue;
                }
                let width = occurrence.name.chars().count();
                if position.column >= occurrence.position.column
                    && position.column < occurrence.position.column.saturating_add(width)
                {
                    return Some((file_index, occurrence_index));
                }
            }
        }
        None
    }

    // --------------------------------------------------------------- scanning

    fn scan(&mut self, path: &str, text: &str) {
        for file in &mut self.files {
            if file.path == path {
                file.live = false;
            }
        }

        let tokens = lex(text);
        let lines: Vec<String> = text.lines().map(|line| line.to_string()).collect();
        let mut file = File {
            path: path.to_string(),
            live: true,
            package: String::new(),
            imports: Vec::new(),
            scopes: vec![Scope {
                parent: None,
                kind: ScopeKind::File,
                decl: None,
            }],
            occurrences: Vec::new(),
            lines,
        };

        let mut stack: Vec<usize> = vec![0];
        let mut pending: Option<Pending> = None;
        let mut want_type: Option<DeclKind> = None;
        let mut want_fun = false;
        let mut fun_generics = 0usize;
        let mut want_var = false;
        let mut params: Option<ParamList> = None;
        let mut param_type: Option<usize> = None;
        let mut paren_depth = 0usize;
        let mut type_expect = TypeExpect::None;
        let mut when_pending = false;
        let mut index = 0usize;

        while index < tokens.len() {
            let token = tokens[index];
            let word = normalize(token.text);
            let previous = if index > 0 { tokens.get(index - 1) } else { None };
            let next = tokens.get(index + 1);
            let current_scope = *stack.last().unwrap_or(&0);
            let scope_kind = file
                .scopes
                .get(current_scope)
                .map(|scope| scope.kind)
                .unwrap_or(ScopeKind::File);

            // A `val name: Type` annotation: the first identifier after the
            // colon is the variable's declared type.
            match type_expect {
                TypeExpect::AfterName(id) => {
                    if token.text == ":" {
                        type_expect = TypeExpect::AfterColon(id);
                    } else {
                        type_expect = TypeExpect::None;
                    }
                }
                TypeExpect::AfterColon(id) => {
                    if token.kind == TokenKind::Ident && !is_keyword(&word) {
                        if let Some(meta) = self.meta.get_mut(id) {
                            meta.var_type = Some(word.clone());
                        }
                        type_expect = TypeExpect::None;
                    } else if !matches!(token.text, "<" | ">" | "?" | "." | "," | "[" | "]") {
                        type_expect = TypeExpect::None;
                    }
                }
                TypeExpect::None => {}
            }

            if token.kind == TokenKind::Ident && word == "package" {
                let mut segments = Vec::new();
                let mut cursor = index + 1;
                while let Some(part) = tokens.get(cursor) {
                    // A package header is one line unless it is dotted; do not
                    // swallow the declaration that follows it.
                    if part.line != token.line {
                        break;
                    }
                    if part.text == ";" {
                        cursor += 1;
                        break;
                    }
                    if part.kind == TokenKind::Ident {
                        segments.push(normalize(part.text));
                    } else if part.text != "." {
                        break;
                    }
                    cursor += 1;
                }
                file.package = segments.join(".");
                index = cursor;
                continue;
            }

            if token.kind == TokenKind::Ident && word == "import" {
                let start_line = token.line;
                let mut segments: Vec<String> = Vec::new();
                let mut alias = None;
                let mut star = false;
                let mut cursor = index + 1;
                while let Some(part) = tokens.get(cursor) {
                    if part.line != start_line {
                        break;
                    }
                    if part.text == ";" {
                        cursor += 1;
                        break;
                    }
                    if part.kind == TokenKind::Ident {
                        if part.text == "as" {
                            if let Some(alias_token) = tokens.get(cursor + 1) {
                                alias = Some(normalize(alias_token.text));
                                cursor += 2;
                                continue;
                            }
                        }
                        segments.push(normalize(part.text));
                    } else if part.text == "*" {
                        star = true;
                    } else if part.text != "." {
                        break;
                    }
                    cursor += 1;
                }
                if segments.first().map(String::as_str) == Some("static") {
                    segments.remove(0);
                }
                file.imports.push(Import {
                    segments,
                    alias,
                    star,
                });
                index = cursor;
                continue;
            }

            if token.text == "{" {
                if pending.is_none() {
                    if want_type.take().is_some() {
                        pending = Some(Pending {
                            kind: ScopeKind::Type,
                            decl: None,
                            params: params.take().map(|list| list.params).unwrap_or_default(),
                            header_ended: true,
                        });
                    } else if when_pending {
                        pending = Some(Pending {
                            kind: ScopeKind::When,
                            decl: None,
                            params: Vec::new(),
                            header_ended: true,
                        });
                    }
                }
                when_pending = false;
                let parent = *stack.last().unwrap_or(&0);
                if let Some(entry) = pending.take() {
                    let scope = file.scopes.len();
                    let decl = entry.decl;
                    file.scopes.push(Scope {
                        parent: Some(parent),
                        kind: entry.kind,
                        decl,
                    });
                    stack.push(scope);
                    if decl.is_some() {
                        for draft in entry.params {
                            let ParamDraft {
                                name,
                                position,
                                type_name,
                            } = draft;
                            let id = self.push_decl(
                                &file,
                                &stack,
                                name.clone(),
                                DeclKind::Parameter,
                                position,
                                None,
                            );
                            if let Some(meta) = self.meta.get_mut(id) {
                                meta.var_type = type_name;
                            }
                            file.occurrences.push(Occurrence {
                                name,
                                position,
                                scope,
                                declaration: Some(id),
                                qualified: false,
                                qualifier: None,
                                call: false,
                                write: false,
                            });
                        }
                    }
                } else {
                    let scope = file.scopes.len();
                    file.scopes.push(Scope {
                        parent: Some(parent),
                        kind: ScopeKind::Block,
                        decl: None,
                    });
                    stack.push(scope);
                }
                index += 1;
                continue;
            }

            if token.text == "}" {
                if stack.len() > 1 {
                    stack.pop();
                }
                pending = None;
                params = None;
                want_type = None;
                want_fun = false;
                want_var = false;
                when_pending = false;
                index += 1;
                continue;
            }

            if token.text == "(" {
                // A Java-style method declaration: `void name(...) {`.
                if params.is_none() && pending.is_none() && paren_depth == 0 && scope_kind == ScopeKind::Type
                {
                    if let Some(previous) = previous {
                        let previous_word = normalize(previous.text);
                        let before = if index >= 2 { tokens.get(index - 2) } else { None };
                        let blocked = matches!(
                            before.map(|token| token.text),
                            Some(".") | Some("?.") | Some("::") | Some("@") | Some("=") | Some("(")
                                | Some(",") | Some(":") | Some("return") | Some("->")
                        );
                        let constructor = self
                            .nearest_type_of(&file, &stack)
                            .and_then(|id| self.declarations.get(id))
                            .map(|declaration| declaration.name == previous_word)
                            .unwrap_or(false);
                        if previous.kind == TokenKind::Ident
                            && !is_keyword(&previous_word)
                            && !blocked
                            && !constructor
                        {
                            let owner = direct_owner(&file, &stack);
                            let id = self.push_decl(
                                &file,
                                &stack,
                                previous_word,
                                DeclKind::Function,
                                previous.position(),
                                owner,
                            );
                            file.occurrences.push(decl_occurrence(
                                normalize(previous.text),
                                previous.position(),
                                current_scope,
                                id,
                            ));
                            pending = Some(Pending {
                                kind: ScopeKind::Function,
                                decl: Some(id),
                                params: Vec::new(),
                                header_ended: false,
                            });
                            params = Some(ParamList {
                                depth: 1,
                                params: Vec::new(),
                            });
                            paren_depth += 1;
                            index += 1;
                            continue;
                        }
                    }
                }
                paren_depth += 1;
                if let Some(list) = params.as_mut() {
                    list.depth += 1;
                } else if let Some(entry) = pending.as_mut() {
                    if !entry.header_ended && paren_depth == 1 {
                        params = Some(ParamList {
                            depth: 1,
                            params: Vec::new(),
                        });
                    }
                }
                want_var = false;
                index += 1;
                continue;
            }

            if token.text == ")" {
                if let Some(mut list) = params.take() {
                    if list.depth == 1 {
                        if let Some(entry) = pending.as_mut() {
                            entry.params = list.params;
                        }
                        param_type = None;
                    } else {
                        list.depth -= 1;
                        params = Some(list);
                    }
                }
                paren_depth = paren_depth.saturating_sub(1);
                index += 1;
                continue;
            }

            if token.text == ":" {
                if let Some(entry) = pending.as_mut() {
                    if params.is_none() {
                        entry.header_ended = true;
                    }
                }
                if want_type.is_some() {
                    want_type = None;
                    pending = Some(Pending {
                        kind: ScopeKind::Type,
                        decl: None,
                        params: Vec::new(),
                        header_ended: true,
                    });
                }
                index += 1;
                continue;
            }

            if token.text == ";" {
                pending = None;
                want_type = None;
                want_fun = false;
                want_var = false;
                when_pending = false;
                index += 1;
                continue;
            }

            if token.text == "=" {
                if paren_depth == 0 {
                    if let Some(entry) = pending.as_ref() {
                        if entry.kind == ScopeKind::Function {
                            pending = None;
                        }
                    }
                }
                index += 1;
                continue;
            }

            if token.text == "->" {
                if scope_kind != ScopeKind::When {
                    self.declare_lambda_parameters(&mut file, &tokens, index, &stack);
                }
                index += 1;
                continue;
            }

            // Generic function names: `fun <T> transform(...)`.
            if token.text == "<" && want_fun {
                fun_generics += 1;
                index += 1;
                continue;
            }
            if token.text == ">" && fun_generics > 0 {
                fun_generics -= 1;
                index += 1;
                continue;
            }

            if token.kind == TokenKind::Ident {
                if word == "when" {
                    when_pending = true;
                    index += 1;
                    continue;
                }
                if matches!(
                    word.as_str(),
                    "class" | "interface" | "object" | "enum" | "record"
                ) && !matches!(
                    previous.map(|token| token.text),
                    Some(".") | Some("?.") | Some("::")
                ) {
                    let kind = match word.as_str() {
                        "interface" => DeclKind::Interface,
                        "object" => DeclKind::Object,
                        "enum" => DeclKind::Enum,
                        "record" => DeclKind::Record,
                        _ => match want_type {
                            Some(DeclKind::Enum) => DeclKind::Enum,
                            _ => DeclKind::Class,
                        },
                    };
                    want_type = Some(kind);
                    want_fun = false;
                    want_var = false;
                    index += 1;
                    continue;
                }
                if word == "fun" {
                    want_fun = true;
                    fun_generics = 0;
                    want_type = None;
                    want_var = false;
                    index += 1;
                    continue;
                }
                if word == "val" || word == "var" {
                    // `class Foo(val x: Int)`: the primary-constructor
                    // parameter is collected by the parameter list, not as a
                    // standalone property in the enclosing scope.
                    if params.is_none() {
                        want_var = true;
                        want_type = None;
                        want_fun = false;
                    }
                    index += 1;
                    continue;
                }
                if word == "init" {
                    pending = None;
                }

                // After `class`/`fun`/`val` a soft keyword such as `inner` or
                // `get` is a legal name; only the reserved words are refused.
                let naming = want_type.is_some() || want_fun || want_var;
                if !is_keyword(&word) || (naming && !is_hard_keyword(&word)) {
                    if let Some(kind) = want_type.take() {
                        let owner = direct_owner(&file, &stack);
                        let id = self.push_decl(
                            &file,
                            &stack,
                            word.clone(),
                            kind,
                            token.position(),
                            owner,
                        );
                        file.occurrences.push(decl_occurrence(
                            word.clone(),
                            token.position(),
                            current_scope,
                            id,
                        ));
                        pending = Some(Pending {
                            kind: ScopeKind::Type,
                            decl: Some(id),
                            params: Vec::new(),
                            header_ended: false,
                        });
                        index += 1;
                        continue;
                    }

                    if want_fun && fun_generics == 0 {
                        want_fun = false;
                        let owner = direct_owner(&file, &stack);
                        let id = self.push_decl(
                            &file,
                            &stack,
                            word.clone(),
                            DeclKind::Function,
                            token.position(),
                            owner,
                        );
                        file.occurrences.push(decl_occurrence(
                            word.clone(),
                            token.position(),
                            current_scope,
                            id,
                        ));
                        pending = Some(Pending {
                            kind: ScopeKind::Function,
                            decl: Some(id),
                            params: Vec::new(),
                            header_ended: false,
                        });
                        index += 1;
                        continue;
                    }

                    if want_var {
                        want_var = false;
                        let kind = if scope_kind == ScopeKind::Type {
                            DeclKind::Property
                        } else {
                            DeclKind::Local
                        };
                        let owner = direct_owner(&file, &stack);
                        let id = self.push_decl(
                            &file,
                            &stack,
                            word.clone(),
                            kind,
                            token.position(),
                            owner,
                        );
                        file.occurrences.push(decl_occurrence(
                            word.clone(),
                            token.position(),
                            current_scope,
                            id,
                        ));
                        type_expect = TypeExpect::AfterName(id);
                        index += 1;
                        continue;
                    }

                    // Parameter names: Kotlin `name: Type`, Java `Type name`.
                    if let Some(list) = params.as_mut() {
                        if list.depth == 1 {
                            let next_text = next.map(|token| token.text);
                            let previous_like = previous.map(type_like).unwrap_or(false);
                            let kotlin_parameter =
                                next_text == Some(":") && !matches!(previous.map(|t| t.text), Some(".") | Some("::"));
                            let java_parameter = matches!(next_text, Some(",") | Some(")"))
                                && previous_like;
                            if kotlin_parameter || java_parameter {
                                let type_name = if java_parameter {
                                    previous
                                        .filter(|token| token.kind == TokenKind::Ident)
                                        .map(|token| normalize(token.text))
                                } else {
                                    None
                                };
                                list.params.push(ParamDraft {
                                    name: word.clone(),
                                    position: token.position(),
                                    type_name,
                                });
                                if kotlin_parameter {
                                    param_type = Some(list.params.len() - 1);
                                }
                                index += 1;
                                continue;
                            }
                            if let Some(slot) = param_type {
                                if let Some(draft) = list.params.get_mut(slot) {
                                    if draft.type_name.is_none() {
                                        draft.type_name = Some(word.clone());
                                    }
                                }
                                param_type = None;
                            }
                        }
                    }

                    // `for (item in items)` declares item.
                    if next.map(|token| token.text) == Some("in")
                        && inside_for_header(&tokens, index)
                    {
                        let owner = direct_owner(&file, &stack);
                        let id = self.push_decl(
                            &file,
                            &stack,
                            word.clone(),
                            DeclKind::Local,
                            token.position(),
                            owner,
                        );
                        file.occurrences.push(decl_occurrence(
                            word.clone(),
                            token.position(),
                            current_scope,
                            id,
                        ));
                        index += 1;
                        continue;
                    }

                    // `catch (error: Exception)` declares error.
                    if previous.map(|token| token.text) == Some("(")
                        && index >= 2
                        && tokens.get(index - 2).map(|token| token.text) == Some("catch")
                    {
                        let owner = direct_owner(&file, &stack);
                        let id = self.push_decl(
                            &file,
                            &stack,
                            word.clone(),
                            DeclKind::Local,
                            token.position(),
                            owner,
                        );
                        file.occurrences.push(decl_occurrence(
                            word.clone(),
                            token.position(),
                            current_scope,
                            id,
                        ));
                        index += 1;
                        continue;
                    }

                    // Java-style field or local: `Type name` at the start of a
                    // declaration. Parameters were consumed above.
                    if params.is_none() {
                        let previous_type = previous.map(type_like).unwrap_or(false);
                        let next_declares = matches!(
                            next.map(|token| token.text),
                            Some("=") | Some(";") | Some(",") | Some(")") | Some(":")
                        );
                        if previous_type && next_declares && !word.is_empty() {
                            let kind = if scope_kind == ScopeKind::Type {
                                DeclKind::Property
                            } else {
                                DeclKind::Local
                            };
                            let owner = direct_owner(&file, &stack);
                            let id = self.push_decl(
                                &file,
                                &stack,
                                word.clone(),
                                kind,
                                token.position(),
                                owner,
                            );
                            if let Some(meta) = self.meta.get_mut(id) {
                                meta.var_type = previous
                                    .filter(|token| token.kind == TokenKind::Ident)
                                    .map(|token| normalize(token.text));
                            }
                            file.occurrences.push(decl_occurrence(
                                word.clone(),
                                token.position(),
                                current_scope,
                                id,
                            ));
                            index += 1;
                            continue;
                        }
                    }
                }

                // An ordinary identifier occurrence.
                if !is_keyword(&word) {
                    let (qualified, qualifier) = qualifier_of(&tokens, index);
                    let call = next.map(|token| token.text == "(").unwrap_or(false);
                    let write = next
                        .map(|token| matches!(token.text, "=" | "+=" | "-=" | "*=" | "/=" | "++" | "--"))
                        .unwrap_or(false)
                        || previous
                            .map(|token| matches!(token.text, "++" | "--"))
                            .unwrap_or(false);
                    file.occurrences.push(Occurrence {
                        name: word,
                        position: token.position(),
                        scope: current_scope,
                        declaration: None,
                        qualified,
                        qualifier,
                        call,
                        write,
                    });
                }
            }
            index += 1;
        }

        file.occurrences.sort_by_key(|occurrence| occurrence.position);
        self.files.push(file);
    }

    /// Declare the identifiers before a lambda arrow (`{ a, b ->`) in the
    /// current block scope. `when` branches are excluded by the caller.
    fn declare_lambda_parameters(
        &mut self,
        file: &mut File,
        tokens: &[Token<'_>],
        arrow: usize,
        stack: &[usize],
    ) {
        let scope = *stack.last().unwrap_or(&0);
        let mut cursor = arrow;
        loop {
            let Some(token) = cursor.checked_sub(1).and_then(|position| tokens.get(position)) else {
                break;
            };
            let word = normalize(token.text);
            if token.kind != TokenKind::Ident || is_keyword(&word) {
                break;
            }
            let owner = direct_owner(file, stack);
            let id = self.push_decl(
                file,
                stack,
                word.clone(),
                DeclKind::Local,
                token.position(),
                owner,
            );
            file.occurrences.push(decl_occurrence(
                word,
                token.position(),
                scope,
                id,
            ));
            cursor -= 1;
            match cursor.checked_sub(1).and_then(|position| tokens.get(position)) {
                Some(token) if token.text == "," => cursor -= 1,
                _ => break,
            }
        }
    }

    /// The type declaration directly owning the current scope, if any.
    fn nearest_type_of(&self, file: &File, stack: &[usize]) -> Option<usize> {
        let top = *stack.last()?;
        let scope = file.scopes.get(top)?;
        if scope.kind == ScopeKind::Type {
            scope.decl
        } else {
            None
        }
    }

    /// Record a declaration and its symbol metadata.
    fn push_decl(
        &mut self,
        file: &File,
        stack: &[usize],
        name: String,
        kind: DeclKind,
        position: Position,
        owner: Option<usize>,
    ) -> usize {
        let mut container: Vec<String> = Vec::new();
        let mut scope = stack.last().copied();
        while let Some(current) = scope {
            let Some(entry) = file.scopes.get(current) else {
                break;
            };
            if matches!(entry.kind, ScopeKind::Type | ScopeKind::Function) {
                if let Some(declaration) = entry.decl {
                    if let Some(found) = self.declarations.get(declaration) {
                        container.push(found.name.clone());
                    }
                }
            }
            scope = entry.parent;
        }
        container.reverse();

        let mut qualified_name = file.package.clone();
        for part in &container {
            if !qualified_name.is_empty() {
                qualified_name.push('.');
            }
            qualified_name.push_str(part);
        }
        if !qualified_name.is_empty() {
            qualified_name.push('.');
        }
        qualified_name.push_str(&name);

        let id = self.declarations.len();
        self.declarations.push(Declaration {
            name,
            kind,
            path: file.path.clone(),
            position,
            container,
            qualified_name,
        });
        self.meta.push(SymbolMeta {
            file: self.files.len(),
            scope: *stack.last().unwrap_or(&0),
            owner,
            var_type: None,
        });
        id
    }
}

// ------------------------------------------------------------------ internals

/// A scope opened by a brace.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ScopeKind {
    File,
    Type,
    Function,
    Block,
    When,
}

#[derive(Debug)]
struct Scope {
    parent: Option<usize>,
    kind: ScopeKind,
    /// Declaration that created the scope (a type or function), if any.
    decl: Option<usize>,
}

/// One import statement.
#[derive(Clone, Debug)]
struct Import {
    /// Dotted name without `import`, `static` or `as`.
    segments: Vec<String>,
    alias: Option<String>,
    star: bool,
}

#[derive(Debug)]
struct File {
    path: String,
    live: bool,
    package: String,
    imports: Vec<Import>,
    scopes: Vec<Scope>,
    occurrences: Vec<Occurrence>,
    lines: Vec<String>,
}

/// One identifier in the source.
#[derive(Debug)]
struct Occurrence {
    name: String,
    position: Position,
    /// Scope that contained the identifier.
    scope: usize,
    /// Set when this occurrence is the name in a declaration.
    declaration: Option<usize>,
    /// Preceded by `.`, `?.` or `::`.
    qualified: bool,
    /// Identifier immediately before the dot, when there was one.
    qualifier: Option<String>,
    /// Followed by `(`.
    call: bool,
    /// Assignment target.
    write: bool,
}

/// Extra facts kept next to a [`Declaration`].
#[derive(Debug)]
struct SymbolMeta {
    /// Index into [`ProjectIndex::files`].
    file: usize,
    /// Scope the declaration lives in.
    scope: usize,
    /// Type this declaration is a direct member of.
    owner: Option<usize>,
    /// Explicit type annotation of a variable, when one was written.
    var_type: Option<String>,
}

/// Declaration whose body brace has not been seen yet.
struct Pending {
    kind: ScopeKind,
    decl: Option<usize>,
    params: Vec<ParamDraft>,
    /// A `:` was seen, so a later `(` is a supertype call, not parameters.
    header_ended: bool,
}

/// Parameter list being collected.
struct ParamList {
    depth: usize,
    params: Vec<ParamDraft>,
}

/// Parameter before it is declared in the function scope.
struct ParamDraft {
    name: String,
    position: Position,
    type_name: Option<String>,
}

/// What a `val`/`var` name is waiting for.
#[derive(Clone, Copy)]
enum TypeExpect {
    None,
    /// Just saw the name; a `:` would start a type annotation.
    AfterName(usize),
    /// Just saw the `:`; the next identifier is the type.
    AfterColon(usize),
}

fn decl_occurrence(
    name: String,
    position: Position,
    scope: usize,
    declaration: usize,
) -> Occurrence {
    Occurrence {
        name,
        position,
        scope,
        declaration: Some(declaration),
        qualified: false,
        qualifier: None,
        call: false,
        write: false,
    }
}

/// Whether `scope` is directly inside a type, and which type.
fn direct_owner(file: &File, stack: &[usize]) -> Option<usize> {
    let top = *stack.last()?;
    let scope = file.scopes.get(top)?;
    if scope.kind == ScopeKind::Type {
        scope.decl
    } else {
        None
    }
}

/// `(qualified, qualifier)` for the identifier at `index`.
fn qualifier_of(tokens: &[Token<'_>], index: usize) -> (bool, Option<String>) {
    let previous = index.checked_sub(1).and_then(|position| tokens.get(position));
    let qualified = matches!(previous.map(|token| token.text), Some(".") | Some("?.") | Some("::"));
    if !qualified {
        return (false, None);
    }
    let qualifier = index
        .checked_sub(2)
        .and_then(|position| tokens.get(position))
        .filter(|token| token.kind == TokenKind::Ident)
        .map(|token| normalize(token.text));
    (true, qualifier)
}

/// Whether the identifier at `index` is inside the parentheses of a `for`.
fn inside_for_header(tokens: &[Token<'_>], index: usize) -> bool {
    let mut depth = 0usize;
    let mut cursor = index;
    while cursor > 0 {
        cursor -= 1;
        match tokens.get(cursor).map(|token| token.text) {
            Some(")") => depth += 1,
            Some("(") => {
                if depth == 0 {
                    return cursor
                        .checked_sub(1)
                        .and_then(|position| tokens.get(position))
                        .map(|token| token.text == "for")
                        .unwrap_or(false);
                }
                depth -= 1;
            }
            Some("{") | Some("}") | Some(";") if depth == 0 => return false,
            _ => {}
        }
    }
    false
}

fn join_name(prefix: &str, name: &str) -> String {
    if prefix.is_empty() {
        name.to_string()
    } else {
        format!("{prefix}.{name}")
    }
}

// --------------------------------------------------------------------- lexer

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TokenKind {
    Ident,
    Number,
    String,
    Char,
    Punct,
}

#[derive(Clone, Copy, Debug)]
struct Token<'a> {
    text: &'a str,
    kind: TokenKind,
    line: usize,
    column: usize,
}

impl Token<'_> {
    fn position(&self) -> Position {
        Position::new(self.line, self.column)
    }
}

/// Multi-character operators, longest first. Single characters are tokens
/// too, so `.`, `{` and `:` still appear on their own.
const OPERATORS: &[&str] = &[
    "===", "!==", "?.", "::", "->", "==", "!=", "<=", ">=", "&&", "||", "+=", "-=", "*=", "/=",
    "++", "--", "=>", "??", "?:", "..",
];

/// Character cursor that keeps line and character-column counts in step.
struct Cursor<'a> {
    text: &'a str,
    index: usize,
    line: usize,
    column: usize,
}

impl<'a> Cursor<'a> {
    fn new(text: &'a str) -> Self {
        Self {
            text,
            index: 0,
            line: 1,
            column: 1,
        }
    }

    fn rest(&self) -> &'a str {
        &self.text[self.index..]
    }

    fn peek(&self) -> Option<char> {
        self.rest().chars().next()
    }

    fn bump(&mut self) -> Option<char> {
        let character = self.peek()?;
        self.index += character.len_utf8();
        if character == '\n' {
            self.line += 1;
            self.column = 1;
        } else {
            self.column += 1;
        }
        Some(character)
    }

    fn eat(&mut self, text: &str) -> bool {
        if !self.rest().starts_with(text) {
            return false;
        }
        for _ in text.chars() {
            self.bump();
        }
        true
    }
}

fn lex(text: &str) -> Vec<Token<'_>> {
    let mut tokens = Vec::new();
    let mut cursor = Cursor::new(text);
    while let Some(character) = cursor.peek() {
        let line = cursor.line;
        let column = cursor.column;
        let start = cursor.index;
        match character {
            ' ' | '\t' | '\r' | '\u{000C}' | '\n' => {
                cursor.bump();
            }
            '/' if cursor.rest().starts_with("//") => {
                while let Some(character) = cursor.bump() {
                    if character == '\n' {
                        break;
                    }
                }
            }
            '/' if cursor.rest().starts_with("/*") => {
                cursor.bump();
                cursor.bump();
                let mut depth = 1usize;
                while depth > 0 {
                    if cursor.rest().starts_with("/*") {
                        cursor.bump();
                        cursor.bump();
                        depth += 1;
                    } else if cursor.rest().starts_with("*/") {
                        cursor.bump();
                        cursor.bump();
                        depth -= 1;
                    } else if cursor.bump().is_none() {
                        break;
                    }
                }
            }
            '"' => {
                if cursor.rest().starts_with("\"\"\"") {
                    cursor.bump();
                    cursor.bump();
                    cursor.bump();
                    while cursor.peek().is_some() {
                        if cursor.rest().starts_with("\"\"\"") {
                            cursor.bump();
                            cursor.bump();
                            cursor.bump();
                            break;
                        }
                        cursor.bump();
                    }
                } else {
                    cursor.bump();
                    let mut escaped = false;
                    while let Some(character) = cursor.peek() {
                        if escaped {
                            escaped = false;
                            cursor.bump();
                        } else if character == '\\' {
                            escaped = true;
                            cursor.bump();
                        } else if character == '"' {
                            cursor.bump();
                            break;
                        } else if character == '\n' {
                            break;
                        } else {
                            cursor.bump();
                        }
                    }
                }
                tokens.push(Token {
                    text: &text[start..cursor.index],
                    kind: TokenKind::String,
                    line,
                    column,
                });
            }
            '\'' => {
                cursor.bump();
                let mut escaped = false;
                while let Some(character) = cursor.peek() {
                    if escaped {
                        escaped = false;
                        cursor.bump();
                    } else if character == '\\' {
                        escaped = true;
                        cursor.bump();
                    } else if character == '\'' {
                        cursor.bump();
                        break;
                    } else if character == '\n' {
                        break;
                    } else {
                        cursor.bump();
                    }
                }
                tokens.push(Token {
                    text: &text[start..cursor.index],
                    kind: TokenKind::Char,
                    line,
                    column,
                });
            }
            '`' => {
                cursor.bump();
                while let Some(character) = cursor.peek() {
                    cursor.bump();
                    if character == '`' || character == '\n' {
                        break;
                    }
                }
                tokens.push(Token {
                    text: &text[start..cursor.index],
                    kind: TokenKind::Ident,
                    line,
                    column,
                });
            }
            _ if is_ident_start(character) => {
                while let Some(character) = cursor.peek() {
                    if is_ident_continue(character) {
                        cursor.bump();
                    } else {
                        break;
                    }
                }
                tokens.push(Token {
                    text: &text[start..cursor.index],
                    kind: TokenKind::Ident,
                    line,
                    column,
                });
            }
            _ if character.is_ascii_digit() => {
                while let Some(character) = cursor.peek() {
                    if character.is_ascii_alphanumeric() || character == '_' || character == '.' {
                        cursor.bump();
                    } else {
                        break;
                    }
                }
                tokens.push(Token {
                    text: &text[start..cursor.index],
                    kind: TokenKind::Number,
                    line,
                    column,
                });
            }
            _ => {
                let mut matched = false;
                for operator in OPERATORS {
                    if cursor.rest().starts_with(operator) {
                        cursor.eat(operator);
                        matched = true;
                        break;
                    }
                }
                if !matched {
                    cursor.bump();
                }
                tokens.push(Token {
                    text: &text[start..cursor.index],
                    kind: TokenKind::Punct,
                    line,
                    column,
                });
            }
        }
    }
    tokens
}

fn is_ident_start(character: char) -> bool {
    character.is_alphabetic() || character == '_' || character == '$'
}

fn is_ident_continue(character: char) -> bool {
    character.is_alphanumeric() || character == '_' || character == '$'
}

fn normalize(text: &str) -> String {
    text.trim_matches('`').to_string()
}

/// Reserved words that can never be a declaration name. Soft keywords and
/// modifiers (`inner`, `data`, `get`, `set`, ...) are legal names and are not
/// listed here.
fn is_hard_keyword(word: &str) -> bool {
    matches!(
        word,
        "as" | "break" | "class" | "continue" | "do" | "else" | "false" | "for" | "fun"
            | "if" | "in" | "interface" | "is" | "null" | "object" | "package" | "return"
            | "super" | "this" | "throw" | "true" | "try" | "typealias" | "typeof" | "val"
            | "var" | "when" | "while"
            | "abstract" | "assert" | "boolean" | "byte" | "case" | "catch" | "char" | "const"
            | "default" | "double" | "enum" | "extends" | "final" | "finally" | "float" | "goto"
            | "implements" | "import" | "instanceof" | "int" | "long" | "native" | "new"
            | "private" | "protected" | "public" | "short" | "static" | "strictfp" | "switch"
            | "synchronized" | "throws" | "transient" | "void" | "volatile"
    )
}

fn starts_uppercase(word: &str) -> bool {
    word.chars()
        .next()
        .map(|character| character.is_uppercase())
        .unwrap_or(false)
}

fn is_primitive(word: &str) -> bool {
    matches!(
        word,
        "boolean"
            | "byte"
            | "char"
            | "short"
            | "int"
            | "long"
            | "float"
            | "double"
            | "void"
            | "var"
            | "String"
    )
}

/// Whether a token can be part of a type in a declaration.
fn type_like(token: &Token<'_>) -> bool {
    match token.kind {
        TokenKind::Ident => {
            is_primitive(token.text)
                || (!is_keyword(token.text) && starts_uppercase(token.text))
        }
        _ => token.text == ">" || token.text == "]",
    }
}

/// Kotlin and Java words that never name a user symbol.
fn is_keyword(word: &str) -> bool {
    matches!(
        word,
        // Kotlin hard keywords
        "as" | "break" | "class" | "continue" | "do" | "else" | "false" | "for" | "fun"
            | "if" | "in" | "interface" | "is" | "null" | "object" | "package" | "return"
            | "super" | "this" | "throw" | "true" | "try" | "typealias" | "typeof" | "val"
            | "var" | "when" | "while"
        // Kotlin modifiers and soft keywords
            | "actual" | "abstract" | "annotation" | "companion" | "const" | "crossinline"
            | "data" | "enum" | "expect" | "external" | "final" | "infix" | "inline" | "inner"
            | "internal" | "lateinit" | "noinline" | "open" | "operator" | "out" | "override"
            | "private" | "protected" | "public" | "reified" | "sealed" | "suspend"
            | "tailrec" | "vararg" | "init" | "constructor" | "by" | "where" | "get" | "set"
        // Java
            | "assert" | "boolean" | "byte" | "catch" | "char" | "double"
            | "extends" | "finally" | "float" | "implements" | "import" | "instanceof"
            | "int" | "long" | "native" | "new" | "short" | "static" | "strictfp" | "switch"
            | "synchronized" | "throws" | "transient" | "void" | "volatile" | "goto"
            | "record" | "permits" | "yield" | "non"
    )
}
#[cfg(test)]
mod tests {
    use super::*;

    fn project(files: &[(&str, &str)]) -> ProjectIndex {
        let owned: Vec<(String, &str)> = files
            .iter()
            .map(|(path, text)| ((*path).to_string(), *text))
            .collect();
        ProjectIndex::from_files(&owned)
    }

    /// 1-based position of `needle` on `line`, counted in characters.
    fn position_of(source: &str, line: usize, needle: &str) -> (usize, usize) {
        let text = source.lines().nth(line - 1).expect("line exists");
        let byte = text.find(needle).expect("needle exists");
        (line, text[..byte].chars().count() + 1)
    }

    fn usages_at(source: &str, line: usize, needle: &str) -> SearchResult {
        let index = project(&[("A.kt", source)]);
        let (line, column) = position_of(source, line, needle);
        index
            .find_usages_at("A.kt", line, column)
            .expect("symbol resolves")
    }

    #[test]
    fn indexes_types_functions_and_properties() {
        let index = project(&[(
            "Main.kt",
            "package demo\nclass Main {\n    val title = \"hi\"\n    fun greet(name: String) {\n        println(name)\n    }\n}\n",
        )]);
        let names: Vec<&str> = index.declarations().map(|d| d.name.as_str()).collect();
        assert!(names.contains(&"Main"));
        assert!(names.contains(&"title"));
        assert!(names.contains(&"greet"));
        assert!(names.contains(&"name"));
    }

    #[test]
    fn declaration_at_matches_a_position_inside_the_name() {
        let index = project(&[("A.kt", "class Alpha {\n    fun beta() {}\n}\n")]);
        assert_eq!(
            index.declaration_at("A.kt", 1, 7).map(|d| d.name.as_str()),
            Some("Alpha")
        );
        // Inside the name, not just on its first character.
        assert_eq!(
            index.declaration_at("A.kt", 1, 11).map(|d| d.name.as_str()),
            Some("Alpha")
        );
        assert_eq!(
            index.declaration_at("A.kt", 2, 9).map(|d| d.name.as_str()),
            Some("beta")
        );
        assert!(index.declaration_at("A.kt", 1, 1).is_none());
        assert!(index.declaration_at("Missing.kt", 1, 1).is_none());
    }

    #[test]
    fn same_named_function_in_another_class_is_excluded() {
        let source = "\
class First {
    fun run() {
        helper()
    }
    fun helper() {}
}
class Second {
    fun run() {
        helper()
    }
    fun helper() {}
}
";
        let result = usages_at(source, 5, "helper");
        assert_eq!(result.target.container, vec!["First".to_string()]);
        assert_eq!(result.usages.len(), 1);
        assert_eq!(result.usages[0].position.line, 3);
    }

    #[test]
    fn local_shadows_class_member() {
        let source = "\
class Counter {
    var count = 0
    fun bump() {
        val count = 1
        println(count)
    }
    fun read() {
        println(count)
    }
}
";
        let property = usages_at(source, 2, "count");
        assert_eq!(property.target.kind, DeclKind::Property);
        assert_eq!(property.usages.len(), 1);
        assert_eq!(property.usages[0].position.line, 8);

        let local = usages_at(source, 4, "count");
        assert_eq!(local.target.kind, DeclKind::Local);
        assert_eq!(local.usages.len(), 1);
        assert_eq!(local.usages[0].position.line, 5);
    }

    #[test]
    fn parameter_shadows_property() {
        let source = "\
class Greeter {
    val name = \"hi\"
    fun greet(name: String) {
        println(name)
    }
}
";
        let property = usages_at(source, 2, "name");
        assert!(property.usages.is_empty());
        let parameter = usages_at(source, 3, "name");
        assert_eq!(parameter.target.kind, DeclKind::Parameter);
        assert_eq!(parameter.usages.len(), 1);
        assert_eq!(parameter.usages[0].position.line, 4);
    }

    #[test]
    fn imported_type_reference_is_found_across_files() {
        let index = project(&[
            ("Helper.kt", "package com.example\n\nclass Helper\n"),
            (
                "Main.kt",
                "package com.app\n\nimport com.example.Helper\n\nclass Main {\n    fun use() {\n        val helper: Helper = Helper()\n        println(helper)\n    }\n}\n",
            ),
        ]);
        let result = index.find_usages_at("Helper.kt", 3, 7).expect("Helper");
        assert_eq!(result.usages.len(), 2);
        assert!(result.usages.iter().all(|usage| usage.path == "Main.kt"));
        assert_eq!(result.usages[0].position.line, 7);
    }

    #[test]
    fn import_alias_resolves() {
        let index = project(&[
            ("Helper.kt", "package com.example\n\nclass Helper\n"),
            (
                "Main.kt",
                "package com.app\nimport com.example.Helper as H\nclass Main {\n    fun use() {\n        val h = H()\n    }\n}\n",
            ),
        ]);
        let result = index.find_usages_at("Helper.kt", 3, 7).expect("Helper");
        assert_eq!(result.usages.len(), 1);
        assert_eq!(result.usages[0].kind, UsageKind::Call);
    }

    #[test]
    fn star_import_resolves_unique_top_level() {
        let index = project(&[
            (
                "Util.kt",
                "package com.example\n\nfun format(): String {\n    return \"x\"\n}\n",
            ),
            (
                "Main.kt",
                "package com.app\n\nimport com.example.*\n\nclass Main {\n    fun use() {\n        format()\n    }\n}\n",
            ),
        ]);
        let result = index.find_usages_at("Util.kt", 3, 5).expect("format");
        assert_eq!(result.usages.len(), 1);
        assert_eq!(result.usages[0].kind, UsageKind::Call);
    }

    #[test]
    fn qualified_receiver_selects_the_right_member() {
        let source = "\
class Helper {
    fun run() {}
}
class Other {
    fun run() {}
}
class Main {
    fun use() {
        Helper.run()
        Other.run()
    }
}
";
        let result = usages_at(source, 2, "run");
        assert_eq!(result.target.container, vec!["Helper".to_string()]);
        assert_eq!(result.usages.len(), 1);
        assert_eq!(result.usages[0].position.line, 9);
    }

    #[test]
    fn receiver_variable_type_resolves_member() {
        let source = "\
class Helper {
    fun greet() {}
}
class Main {
    fun use() {
        val helper: Helper = Helper()
        helper.greet()
    }
}
";
        let result = usages_at(source, 2, "greet");
        assert_eq!(result.usages.len(), 1);
        assert_eq!(result.usages[0].position.line, 7);
    }

    #[test]
    fn package_level_function_resolves() {
        let index = project(&[
            ("Util.kt", "package p\n\nfun util() {}\n"),
            (
                "Main.kt",
                "package p\n\nclass Main {\n    fun use() {\n        util()\n    }\n}\n",
            ),
        ]);
        let result = index.find_usages_at("Util.kt", 3, 5).expect("util");
        assert_eq!(result.usages.len(), 1);
    }

    #[test]
    fn comments_and_strings_are_not_occurrences() {
        let source = "\
class Target
// Target in a comment
/* Target in a block comment */
val text = \"Target\"
";
        let result = usages_at(source, 1, "Target");
        assert!(result.usages.is_empty());
    }

    #[test]
    fn writes_and_calls_are_classified() {
        let source = "\
class Box {
    var value = 0
}
fun update(box: Box) {
    box.value = 1
}
";
        let result = usages_at(source, 2, "value");
        assert_eq!(result.usages.len(), 1);
        assert_eq!(result.usages[0].kind, UsageKind::Write);

        let call = usages_at(
            "class A {\n    fun target() {}\n    fun use() {\n        target()\n    }\n}\n",
            2,
            "target",
        );
        assert_eq!(call.usages.len(), 1);
        assert_eq!(call.usages[0].kind, UsageKind::Call);
    }

    #[test]
    fn ambiguous_same_package_name_is_not_resolved() {
        let index = project(&[
            ("A.kt", "package p\n\nfun util() {}\n"),
            ("B.kt", "package p\n\nfun util() {}\n"),
            ("C.kt", "package p\n\nfun caller() {\n    util()\n}\n"),
        ]);
        let result = index.find_usages_at("A.kt", 3, 5).expect("util");
        assert!(result.usages.is_empty());
    }

    #[test]
    fn find_usages_at_a_usage_returns_the_declaration_target() {
        let source = "class A {\n    fun target() {}\n    fun use() {\n        target()\n    }\n}\n";
        let result = usages_at(source, 4, "target");
        assert_eq!(result.target.name, "target");
        assert_eq!(result.target.kind, DeclKind::Function);
        assert_eq!(result.usages.len(), 1);
        assert_eq!(result.usages[0].position.line, 4);
    }

    #[test]
    fn duplicate_path_replaces_the_previous_revision() {
        let mut index = ProjectIndex::new();
        index.add_file("A.kt", "class Old");
        index.add_file("A.kt", "class New");
        let names: Vec<&str> = index.declarations().map(|d| d.name.as_str()).collect();
        assert!(names.contains(&"New"));
        assert!(!names.contains(&"Old"));
    }

    #[test]
    fn malformed_sources_never_panic() {
        let samples = [
            "",
            "   \n\t\n",
            "class {",
            "fun (",
            "/* unterminated",
            "\"unterminated",
            "}}}{{{",
            "class \u{dc}n\u{ef}code {\n    fun \u{df}() {}\n}\n",
            "val = = =",
            "`backtick",
            ":::....",
            "class A {\n    fun b( } } }",
            "object : {",
            "import",
            "package",
            "for (",
            "->",
            "when { ->",
        ];
        for sample in samples {
            let index = project(&[("X.kt", sample)]);
            for line in 1..4 {
                for column in 1..4 {
                    let _ = index.find_usages_at("X.kt", line, column);
                    let _ = index.declaration_at("X.kt", line, column);
                    let _ = index.symbol_at("X.kt", line, column);
                }
            }
            let _ = index.declarations().count();
        }
    }

    #[test]
    fn empty_and_whitespace_files_have_no_declarations() {
        let index = project(&[("Empty.kt", "")]);
        assert_eq!(index.declarations().count(), 0);
        assert!(index.find_usages_at("Empty.kt", 1, 1).is_none());

        let index = project(&[("Blank.kt", "   \n\n\t\n")]);
        assert_eq!(index.declarations().count(), 0);
    }

    #[test]
    fn java_fields_locals_and_parameters_are_declared() {
        let source = "\
public class Store {
    private int count;
    void add(int amount) {
        int total = count + amount;
        count = total;
    }
}
";
        let index = project(&[("Store.java", source)]);
        let names: Vec<&str> = index.declarations().map(|d| d.name.as_str()).collect();
        for expected in ["Store", "count", "add", "amount", "total"] {
            assert!(names.contains(&expected), "missing {expected}");
        }
        let count = index
            .find_usages_at("Store.java", 2, 17)
            .expect("count field");
        assert_eq!(count.target.kind, DeclKind::Property);
        assert_eq!(count.usages.len(), 2);
        assert!(count.usages.iter().any(|usage| usage.kind == UsageKind::Write));
    }

    #[test]
    fn parameters_are_declared_for_block_bodies() {
        let source = "fun join(prefix: String, items: List<String>): String {\n    return prefix + items.size\n}\n";
        let index = project(&[("A.kt", source)]);
        let names: Vec<&str> = index.declarations().map(|d| d.name.as_str()).collect();
        assert!(names.contains(&"prefix"));
        assert!(names.contains(&"items"));
        let prefix = index.find_usages_at("A.kt", 1, 10).expect("prefix");
        assert_eq!(prefix.usages.len(), 1);
    }

    #[test]
    fn nested_type_qualified_names() {
        let source = "package demo\n\nclass Outer {\n    class Inner {\n        fun go() {}\n    }\n}\n";
        let index = project(&[("A.kt", source)]);
        let names: Vec<&str> = index
            .declarations()
            .map(|d| d.qualified_name.as_str())
            .collect();
        assert!(names.contains(&"demo.Outer.Inner"));
        assert!(names.contains(&"demo.Outer.Inner.go"));
    }

    #[test]
    fn unicode_columns_are_character_based() {
        let source = "class Caf\u{e9} {\n    fun na\u{ef}ve() {}\n}\n";
        let index = project(&[("A.kt", source)]);
        let (line, column) = position_of(source, 2, "na\u{ef}ve");
        assert_eq!(
            index.declaration_at("A.kt", line, column).map(|d| d.name.as_str()),
            Some("na\u{ef}ve")
        );
    }

    #[test]
    fn crlf_lines_index_normally() {
        let source = "class A {\r\n    fun b() {}\r\n}\r\n";
        let index = project(&[("A.kt", source)]);
        let (line, column) = position_of(source, 2, "b");
        assert_eq!(
            index.declaration_at("A.kt", line, column).map(|d| d.name.as_str()),
            Some("b")
        );
    }

    #[test]
    fn annotation_type_reference_is_a_usage() {
        let source = "@Marker\nclass Marker\n";
        let index = project(&[("A.kt", source)]);
        let result = index.find_usages_at("A.kt", 2, 7).expect("Marker");
        assert_eq!(result.usages.len(), 1);
        assert_eq!(result.usages[0].position.line, 1);
    }

    #[test]
    fn find_usages_of_an_unknown_target_is_empty() {
        let index = project(&[("A.kt", "class A\n")]);
        let ghost = Declaration {
            name: "ghost".to_string(),
            kind: DeclKind::Function,
            path: "Z.kt".to_string(),
            position: Position::new(1, 1),
            container: Vec::new(),
            qualified_name: "ghost".to_string(),
        };
        assert!(index.find_usages(&ghost).is_empty());
    }

    #[test]
    fn object_members_resolve_through_the_object_name() {
        let source = "\
object Singleton {
    fun hi() {}
}
class User {
    fun use() {
        Singleton.hi()
    }
}
";
        let result = usages_at(source, 2, "hi");
        assert_eq!(result.usages.len(), 1);
        assert_eq!(result.usages[0].position.line, 6);
    }

    #[test]
    fn lambda_parameters_are_scoped_to_the_lambda() {
        let source = "\
class Main {
    fun run() {
        list.forEach { item ->
            println(item)
        }
        val after = 1
        println(after)
    }
}
";
        let after = usages_at(source, 6, "after");
        assert_eq!(after.usages.len(), 1);
        assert_eq!(after.usages[0].position.line, 7);

        let item = usages_at(source, 3, "item");
        assert_eq!(item.target.kind, DeclKind::Local);
        assert_eq!(item.usages.len(), 1);
        assert_eq!(item.usages[0].position.line, 4);
    }

    #[test]
    fn when_branches_do_not_declare_lambda_parameters() {
        let source = "\
class Main {
    fun run(flag: Boolean) {
        when {
            flag -> println(flag)
            else -> println(false)
        }
    }
}
";
        let flag = usages_at(source, 2, "flag");
        assert_eq!(flag.target.kind, DeclKind::Parameter);
        assert_eq!(flag.usages.len(), 2);
    }

    #[test]
    fn for_loop_variable_resolves_in_the_body() {
        let source = "\
class Loop {
    fun run(items: List<String>) {
        for (item in items) {
            println(item)
        }
    }
}
";
        let item = usages_at(source, 3, "item");
        assert_eq!(item.target.kind, DeclKind::Local);
        assert_eq!(item.usages.len(), 1);
        assert_eq!(item.usages[0].position.line, 4);
    }

    #[test]
    fn catch_parameter_resolves_in_the_handler() {
        let source = "\
class Guard {
    fun run() {
        try {
            work()
        } catch (error: Exception) {
            println(error)
        }
    }
}
";
        let error = usages_at(source, 5, "error");
        assert_eq!(error.target.kind, DeclKind::Local);
        assert_eq!(error.usages.len(), 1);
        assert_eq!(error.usages[0].position.line, 6);
    }

    #[test]
    fn generic_function_name_is_not_confused_with_its_type_parameter() {
        let source = "fun <T> identity(value: T): T {\n    return value\n}\n";
        let index = project(&[("A.kt", source)]);
        let names: Vec<&str> = index.declarations().map(|d| d.name.as_str()).collect();
        assert!(names.contains(&"identity"));
        assert!(names.contains(&"value"));
        assert!(!names.contains(&"T"));
    }

    #[test]
    fn primary_constructor_parameters_are_visible_in_the_class_body() {
        let source = "\
class User(val name: String) {
    fun greet() {
        println(name)
    }
}
";
        let name = usages_at(source, 1, "name");
        assert_eq!(name.target.kind, DeclKind::Parameter);
        assert_eq!(name.usages.len(), 1);
        assert_eq!(name.usages[0].position.line, 3);
    }

    #[test]
    fn report_lists_usages() {
        let source = "class A {\n    fun target() {}\n    fun use() {\n        target()\n    }\n}\n";
        let result = usages_at(source, 2, "target");
        assert_eq!(report(&result), "1 usage of target\nA.kt:4:9 [call] target()\n");
    }

    #[test]
    fn report_without_usages() {
        let index = project(&[("A.kt", "class Lonely\n")]);
        let result = index.find_usages_at("A.kt", 1, 7).expect("Lonely");
        assert_eq!(report(&result), "No usages of Lonely.");
    }

    #[test]
    fn short_name_includes_the_container() {
        let source = "class Outer {\n    fun inner() {}\n}\n";
        let index = project(&[("A.kt", source)]);
        let inner = index
            .declarations()
            .find(|declaration| declaration.name == "inner")
            .expect("inner");
        assert_eq!(inner.short_name(), "Outer.inner");
    }
}
