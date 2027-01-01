//! Plugin manifest model for the plugin system.
//!
//! A plugin is a folder with a `plugin.toml` that declares what it adds to the
//! IDE: language servers, debug adapters, run configurations, project
//! templates, file types and named commands. This module owns that shape plus a small TOML
//! reader and writer for the subset a manifest uses, kept to `std` so a
//! manifest can be read anywhere without pulling in a TOML crate.
//!
//! Supported syntax: `#` comments, blank lines, `key = "value"`, `key = 1`,
//! `key = ["a", "b"]` and `[contributes.lsp.dart]` style tables. Unknown keys
//! and tables are ignored so a newer manifest still loads on an older host.

/// Everything one plugin declares, flattened into the lists the host registers.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Manifest {
    /// Unique plugin id, e.g. `dart-flutter`.
    pub id: String,
    /// Display name; falls back to `id` when the manifest omits it.
    pub name: String,
    /// Plugin version, e.g. `0.1.0`.
    pub version: String,
    /// Host plugin API the manifest was written against.
    pub api: u32,
    /// Permissions the host must enforce, e.g. `spawn` or `project-read`.
    pub capabilities: Vec<String>,
    /// Language server contributions, one per language.
    pub lsp: Vec<LspContribution>,
    /// Debug adapter contributions, one per language.
    pub dap: Vec<DapContribution>,
    /// Run configurations offered in the run menu.
    pub runs: Vec<RunContribution>,
    /// Project templates offered by the new-project wizard.
    pub templates: Vec<TemplateContribution>,
    /// Named commands offered in the command palette.
    pub commands: Vec<CommandContribution>,
    /// Tool windows offered by the plugin, e.g. a DevTools launcher.
    pub toolwindows: Vec<ToolWindowContribution>,
    /// File extension to language id pairs.
    pub filetypes: Vec<(String, String)>,
    /// User-editable settings shown in the Plugins dialog.
    pub settings: Vec<SettingContribution>,
    /// Hand-written grammar tables for the built-in highlighter.
    pub grammars: Vec<GrammarContribution>,
    /// Optional human-readable description shown in the Marketplace / SDK.
    pub description: String,
    /// Optional author or publisher name.
    pub author: String,
    /// Optional SPDX license identifier or text.
    pub license: String,
    /// Optional homepage or repository URL.
    pub homepage: String,
    /// Optional Marketplace category label.
    pub category: String,
    /// Supported platforms (e.g. `windows`, `linux`, `macos`). Empty means all.
    pub platforms: Vec<String>,
    /// Optional discovery tags.
    pub tags: Vec<String>,
    /// Theme contributions: `[contributes.themes.<id>]`.
    pub themes: Vec<ThemeContribution>,
    /// Icon pack contributions: `[contributes.icons.<id>]`.
    pub icons: Vec<IconPackContribution>,
    /// Formatter contributions: `[contributes.formatters.<language>]`.
    pub formatters: Vec<FormatterContribution>,
}

/// A theme contribution: `[contributes.themes.<id>]`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ThemeContribution {
    pub key: String,
    pub label: String,
    /// `"dark"` or `"light"`.
    pub mode: String,
    /// Optional relative path to a theme JSON/TOML file inside the plugin dir.
    pub file: String,
    /// Optional hex accent color (e.g. `"#3B82F6"`).
    pub accent: String,
    /// Optional hex background color.
    pub background: String,
    /// Optional hex panel color.
    pub panel: String,
    /// Optional hex text color.
    pub text: String,
}

/// An icon pack contribution: `[contributes.icons.<id>]`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct IconPackContribution {
    pub key: String,
    pub label: String,
    /// Visual style hint (e.g. `"outline"`, `"filled"`, `"minimal"`).
    pub style: String,
    /// Optional relative directory or asset manifest inside the plugin dir.
    pub path: String,
}

/// A formatter contribution: `[contributes.formatters.<language>]`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FormatterContribution {
    pub language: String,
    pub label: String,
    pub command: String,
    pub args: Vec<String>,
    pub extensions: Vec<String>,
}

/// A tool window backed by a command: `[contributes.toolwindows.devtools]`.
///
/// Starting the tool window runs `command` as a hidden child process and
/// shows its output in the tool window. `requires` names inputs that must be
/// present first (`device`, `vm_service`, `project`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ToolWindowContribution {
    /// Key from the table header; also the default label.
    pub key: String,
    /// Label shown in the tool window menu.
    pub label: String,
    /// Command template, may contain `{placeholders}`.
    pub command: String,
    /// Inputs that must exist before the window can start.
    pub requires: Vec<String>,
}

/// A language server for one language: `[contributes.lsp.dart]`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LspContribution {
    /// Language key from the table header.
    pub language: String,
    /// Executable to start.
    pub command: String,
    /// Arguments passed to the executable.
    pub args: Vec<String>,
}

/// A debug adapter for one language: `[contributes.dap.dart]`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DapContribution {
    /// Language key from the table header.
    pub language: String,
    /// Executable to start.
    pub command: String,
    /// Arguments passed to the executable.
    pub args: Vec<String>,
}

/// A run configuration: `[contributes.run.flutter]`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RunContribution {
    /// Key from the table header; also the default label.
    pub key: String,
    /// Label shown in the run menu.
    pub label: String,
    /// Command template, may contain `{placeholders}`.
    pub command: String,
    /// Inputs that must exist before the run, e.g. `device`.
    pub requires: Vec<String>,
}

/// A project template: `[contributes.templates.flutter_app]`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TemplateContribution {
    /// Key from the table header; also the default label.
    pub key: String,
    /// Label shown in the new-project wizard.
    pub label: String,
    /// Command template, may contain `{placeholders}`.
    pub command: String,
}

/// A named command: `[contributes.commands.<id>]`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CommandContribution {
    /// Key from the table header; also the default label.
    pub key: String,
    /// Label shown in the command palette.
    pub label: String,
    /// Command template, may contain `{placeholders}`.
    pub command: String,
}

/// The value a plugin setting accepts.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum SettingKind {
    /// Free-form text.
    #[default]
    String,
    /// `true` / `false` toggle.
    Bool,
    /// A number (edited as text).
    Number,
    /// One of [`SettingContribution::options`].
    Choice,
}

impl SettingKind {
    /// Parse a manifest `type` value; unknown names are `None`.
    pub fn parse(name: &str) -> Option<SettingKind> {
        match name {
            "string" => Some(SettingKind::String),
            "bool" => Some(SettingKind::Bool),
            "number" => Some(SettingKind::Number),
            "choice" => Some(SettingKind::Choice),
            _ => None,
        }
    }

    /// The manifest `type` name for this kind.
    pub fn name(self) -> &'static str {
        match self {
            SettingKind::String => "string",
            SettingKind::Bool => "bool",
            SettingKind::Number => "number",
            SettingKind::Choice => "choice",
        }
    }
}

/// Comment style a declared grammar understands.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum GrammarCommentStyle {
    /// `//` line comments and `/* ... */` block comments.
    #[default]
    Slash,
    /// `#` line comments.
    Hash,
    /// `--` line comments.
    Dash,
}

impl GrammarCommentStyle {
    /// Parse a manifest `comment` value; unknown names are `None`.
    pub fn parse(name: &str) -> Option<GrammarCommentStyle> {
        match name {
            "slash" => Some(GrammarCommentStyle::Slash),
            "hash" => Some(GrammarCommentStyle::Hash),
            "dash" => Some(GrammarCommentStyle::Dash),
            _ => None,
        }
    }

    /// The manifest `comment` name for this style.
    pub fn name(self) -> &'static str {
        match self {
            GrammarCommentStyle::Slash => "slash",
            GrammarCommentStyle::Hash => "hash",
            GrammarCommentStyle::Dash => "dash",
        }
    }

    /// Numeric code shared with `highlight::CommentStyle` (0 slash, 1 hash,
    /// 2 dash).
    pub fn code(self) -> u8 {
        match self {
            GrammarCommentStyle::Slash => 0,
            GrammarCommentStyle::Hash => 1,
            GrammarCommentStyle::Dash => 2,
        }
    }
}

/// A hand-written grammar for the highlighter: `[contributes.grammars.<lang>]`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GrammarContribution {
    /// Language key from the table header; also the filetype/extension.
    pub language: String,
    /// Words coloured as keywords.
    pub keywords: Vec<String>,
    /// Which comment markers the language uses.
    pub comment: GrammarCommentStyle,
}

/// A user-editable setting: `[contributes.settings.<key>]`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SettingContribution {
    /// Key from the table header; also the fallback label.
    pub key: String,
    /// Label shown in the Plugins dialog.
    pub label: String,
    /// Value kind; decides the editor widget.
    pub kind: SettingKind,
    /// Default value shown before the user overrides it.
    pub default: String,
    /// Allowed values for [`SettingKind::Choice`].
    pub options: Vec<String>,
}

/// The API number packs `<major> * 100 + <minor>`, matching
/// `pluginlifecycle`, so compatibility is decided per major line.
const API_MAJOR: u32 = 100;

/// Parse a `plugin.toml` into a [`Manifest`].
///
/// Errors carry the line number where the problem was found. A manifest
/// without `id` or `api`, or a contribution without `command`, is rejected
/// because the host could not register it.
pub fn parse(text: &str) -> Result<Manifest, String> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut manifest = Manifest::default();
    let mut name: Option<String> = None;
    let mut version: Option<String> = None;
    let mut api: Option<u32> = None;
    let mut section = Section::Root;

    for (index, raw_line) in text.lines().enumerate() {
        let line = index + 1;
        let content = strip_comment(raw_line).trim();
        if content.is_empty() {
            continue;
        }

        if let Some(rest) = content.strip_prefix('[') {
            let Some(header) = rest.strip_suffix(']') else {
                return Err(line_error(line, "table header is missing the closing `]`"));
            };
            if header.trim().is_empty() {
                return Err(line_error(line, "table header is empty"));
            }
            section = Section::from_header(header);
            continue;
        }

        let Some(equals) = content.find('=') else {
            return Err(line_error(line, "expected `key = value`"));
        };
        let key = content[..equals].trim();
        let raw_value = content[equals + 1..].trim();
        if key.is_empty() {
            return Err(line_error(line, "key before `=` is empty"));
        }
        if !is_known(&section, key) {
            // Forward compatibility: a field or table this host does not
            // know yet must not stop the rest of the manifest from loading.
            continue;
        }
        if raw_value.is_empty() {
            return Err(line_error(line, &format!("`{key}` has no value")));
        }
        let Some(value) = parse_value(raw_value) else {
            return Err(line_error(
                line,
                &format!("could not read the value of `{key}`"),
            ));
        };

        match &section {
            Section::Root => match key {
                "id" => manifest.id = string_value(value, key, line)?,
                "name" => name = Some(string_value(value, key, line)?),
                "version" => version = Some(string_value(value, key, line)?),
                "api" => api = Some(number_value(value, key, line)?),
                "capabilities" => manifest.capabilities = array_value(value, key, line)?,
                "description" => manifest.description = string_value(value, key, line)?,
                "author" => manifest.author = string_value(value, key, line)?,
                "license" => manifest.license = string_value(value, key, line)?,
                "homepage" => manifest.homepage = string_value(value, key, line)?,
                "category" => manifest.category = string_value(value, key, line)?,
                "platforms" => manifest.platforms = array_value(value, key, line)?,
                "tags" => manifest.tags = array_value(value, key, line)?,
                _ => {}
            },
            Section::Lsp(language) => {
                let contribution = lsp_entry(&mut manifest, language);
                match key {
                    "command" => contribution.command = string_value(value, key, line)?,
                    "args" => contribution.args = array_value(value, key, line)?,
                    _ => {}
                }
            }
            Section::Dap(language) => {
                let contribution = dap_entry(&mut manifest, language);
                match key {
                    "command" => contribution.command = string_value(value, key, line)?,
                    "args" => contribution.args = array_value(value, key, line)?,
                    _ => {}
                }
            }
            Section::Run(table_key) => {
                let contribution = run_entry(&mut manifest, table_key);
                match key {
                    "label" => contribution.label = string_value(value, key, line)?,
                    "command" => contribution.command = string_value(value, key, line)?,
                    "requires" => contribution.requires = array_value(value, key, line)?,
                    _ => {}
                }
            }
            Section::Template(table_key) => {
                let contribution = template_entry(&mut manifest, table_key);
                match key {
                    "label" => contribution.label = string_value(value, key, line)?,
                    "command" => contribution.command = string_value(value, key, line)?,
                    _ => {}
                }
            }
            Section::Commands(table_key) => {
                let contribution = command_entry(&mut manifest, table_key);
                match key {
                    "label" => contribution.label = string_value(value, key, line)?,
                    "command" => contribution.command = string_value(value, key, line)?,
                    _ => {}
                }
            }
            Section::ToolWindow(table_key) => {
                let contribution = tool_window_entry(&mut manifest, table_key);
                match key {
                    "label" => contribution.label = string_value(value, key, line)?,
                    "command" => contribution.command = string_value(value, key, line)?,
                    "requires" => contribution.requires = array_value(value, key, line)?,
                    _ => {}
                }
            }
            Section::Filetypes => {
                let language = string_value(value, key, line)?;
                manifest.filetypes.push((key.to_string(), language));
            }
            Section::Settings(table_key) => {
                let contribution = settings_entry(&mut manifest, table_key);
                match key {
                    "label" => contribution.label = string_value(value, key, line)?,
                    "type" => {
                        let kind = string_value(value, key, line)?;
                        contribution.kind = SettingKind::parse(&kind).ok_or_else(|| {
                            line_error(
                                line,
                                &format!(
                                    "unknown setting type `{kind}` (expected string, bool, number or choice)"
                                ),
                            )
                        })?;
                    }
                    "default" => contribution.default = string_value(value, key, line)?,
                    "options" => contribution.options = array_value(value, key, line)?,
                    _ => {}
                }
            }
            Section::Grammar(table_key) => {
                let contribution = grammar_entry(&mut manifest, table_key);
                match key {
                    "keywords" => contribution.keywords = array_value(value, key, line)?,
                    "comment" => {
                        let name = string_value(value, key, line)?;
                        contribution.comment =
                            GrammarCommentStyle::parse(&name).ok_or_else(|| {
                                line_error(
                                    line,
                                    &format!(
                                        "unknown grammar comment style `{name}` (expected slash, hash or dash)"
                                    ),
                                )
                            })?;
                    }
                    _ => {}
                }
            }
            Section::Theme(table_key) => {
                let contribution = theme_entry(&mut manifest, table_key);
                match key {
                    "label" => contribution.label = string_value(value, key, line)?,
                    "mode" => contribution.mode = string_value(value, key, line)?,
                    "file" => contribution.file = string_value(value, key, line)?,
                    "accent" => contribution.accent = string_value(value, key, line)?,
                    "background" => contribution.background = string_value(value, key, line)?,
                    "panel" => contribution.panel = string_value(value, key, line)?,
                    "text" => contribution.text = string_value(value, key, line)?,
                    _ => {}
                }
            }
            Section::IconPack(table_key) => {
                let contribution = icon_pack_entry(&mut manifest, table_key);
                match key {
                    "label" => contribution.label = string_value(value, key, line)?,
                    "style" => contribution.style = string_value(value, key, line)?,
                    "path" => contribution.path = string_value(value, key, line)?,
                    _ => {}
                }
            }
            Section::Formatter(table_key) => {
                let contribution = formatter_entry(&mut manifest, table_key);
                match key {
                    "label" => contribution.label = string_value(value, key, line)?,
                    "command" => contribution.command = string_value(value, key, line)?,
                    "args" => contribution.args = array_value(value, key, line)?,
                    "extensions" => contribution.extensions = array_value(value, key, line)?,
                    _ => {}
                }
            }
            Section::Other => {}
        }
    }

    if manifest.id.trim().is_empty() {
        return Err(
            "plugin manifest is missing the required `id` field, e.g. id = \"dart-flutter\""
                .to_string(),
        );
    }
    manifest.name = name.unwrap_or_else(|| manifest.id.clone());
    manifest.version = version.unwrap_or_default();
    manifest.api = api.ok_or_else(|| {
        "plugin manifest is missing the required `api` field, e.g. api = 1".to_string()
    })?;

    for contribution in &manifest.lsp {
        if contribution.command.trim().is_empty() {
            return Err(format!(
                "lsp contribution `contributes.lsp.{}` is missing the required `command` field",
                contribution.language
            ));
        }
    }
    for contribution in &manifest.dap {
        if contribution.command.trim().is_empty() {
            return Err(format!(
                "dap contribution `contributes.dap.{}` is missing the required `command` field",
                contribution.language
            ));
        }
    }
    for contribution in &manifest.runs {
        if contribution.command.trim().is_empty() {
            return Err(format!(
                "run contribution `contributes.run.{}` is missing the required `command` field",
                contribution.key
            ));
        }
    }
    for contribution in &manifest.templates {
        if contribution.command.trim().is_empty() {
            return Err(format!(
                "template contribution `contributes.templates.{}` is missing the required `command` field",
                contribution.key
            ));
        }
    }
    for contribution in &manifest.commands {
        if contribution.command.trim().is_empty() {
            return Err(format!(
                "command contribution `contributes.commands.{}` is missing the required `command` field",
                contribution.key
            ));
        }
    }
    for contribution in &manifest.toolwindows {
        if contribution.command.trim().is_empty() {
            return Err(format!(
                "tool window contribution `contributes.toolwindows.{}` is missing the required `command` field",
                contribution.key
            ));
        }
    }
    for contribution in &manifest.settings {
        if contribution.kind == SettingKind::Choice && contribution.options.is_empty() {
            return Err(format!(
                "setting `{}` has type `choice` but no `options` array",
                contribution.key
            ));
        }
    }
    for contribution in &manifest.grammars {
        if contribution.language.trim().is_empty() {
            return Err("grammar contribution has an empty language key".to_string());
        }
    }
    for contribution in &manifest.themes {
        if !contribution.mode.is_empty()
            && !matches!(contribution.mode.as_str(), "dark" | "light")
        {
            return Err(format!(
                "theme contribution `contributes.themes.{}` has invalid mode `{}` (expected dark or light)",
                contribution.key, contribution.mode
            ));
        }
    }
    for contribution in &manifest.formatters {
        if contribution.command.trim().is_empty() {
            return Err(format!(
                "formatter contribution `contributes.formatters.{}` is missing the required `command` field",
                contribution.language
            ));
        }
    }

    Ok(manifest)
}

/// Write a manifest back as canonical TOML.
///
/// The output is the subset [`parse`] reads, so `parse(&to_text(&manifest))`
/// returns an equal manifest. Empty contribution lists are omitted; empty
/// argument lists are omitted because they are the default.
pub fn to_text(manifest: &Manifest) -> String {
    let mut out = String::new();
    out.push_str(&format!("id = {}\n", quote(&manifest.id)));
    out.push_str(&format!("name = {}\n", quote(&manifest.name)));
    out.push_str(&format!("version = {}\n", quote(&manifest.version)));
    out.push_str(&format!("api = {}\n", manifest.api));
    out.push_str(&format!(
        "capabilities = {}\n",
        quote_array(&manifest.capabilities)
    ));
    if !manifest.description.is_empty() {
        out.push_str(&format!("description = {}\n", quote(&manifest.description)));
    }
    if !manifest.author.is_empty() {
        out.push_str(&format!("author = {}\n", quote(&manifest.author)));
    }
    if !manifest.license.is_empty() {
        out.push_str(&format!("license = {}\n", quote(&manifest.license)));
    }
    if !manifest.homepage.is_empty() {
        out.push_str(&format!("homepage = {}\n", quote(&manifest.homepage)));
    }
    if !manifest.category.is_empty() {
        out.push_str(&format!("category = {}\n", quote(&manifest.category)));
    }
    if !manifest.platforms.is_empty() {
        out.push_str(&format!(
            "platforms = {}\n",
            quote_array(&manifest.platforms)
        ));
    }
    if !manifest.tags.is_empty() {
        out.push_str(&format!("tags = {}\n", quote_array(&manifest.tags)));
    }

    for contribution in &manifest.lsp {
        out.push_str(&format!("\n[contributes.lsp.{}]\n", contribution.language));
        out.push_str(&format!("command = {}\n", quote(&contribution.command)));
        if !contribution.args.is_empty() {
            out.push_str(&format!("args = {}\n", quote_array(&contribution.args)));
        }
    }
    for contribution in &manifest.dap {
        out.push_str(&format!("\n[contributes.dap.{}]\n", contribution.language));
        out.push_str(&format!("command = {}\n", quote(&contribution.command)));
        if !contribution.args.is_empty() {
            out.push_str(&format!("args = {}\n", quote_array(&contribution.args)));
        }
    }
    for contribution in &manifest.runs {
        out.push_str(&format!("\n[contributes.run.{}]\n", contribution.key));
        out.push_str(&format!("label = {}\n", quote(&contribution.label)));
        out.push_str(&format!("command = {}\n", quote(&contribution.command)));
        if !contribution.requires.is_empty() {
            out.push_str(&format!(
                "requires = {}\n",
                quote_array(&contribution.requires)
            ));
        }
    }
    for contribution in &manifest.templates {
        out.push_str(&format!("\n[contributes.templates.{}]\n", contribution.key));
        out.push_str(&format!("label = {}\n", quote(&contribution.label)));
        out.push_str(&format!("command = {}\n", quote(&contribution.command)));
    }
    for contribution in &manifest.commands {
        out.push_str(&format!("\n[contributes.commands.{}]\n", contribution.key));
        out.push_str(&format!("label = {}\n", quote(&contribution.label)));
        out.push_str(&format!("command = {}\n", quote(&contribution.command)));
    }
    for contribution in &manifest.toolwindows {
        out.push_str(&format!(
            "\n[contributes.toolwindows.{}]\n",
            contribution.key
        ));
        out.push_str(&format!("label = {}\n", quote(&contribution.label)));
        out.push_str(&format!("command = {}\n", quote(&contribution.command)));
        if !contribution.requires.is_empty() {
            out.push_str(&format!(
                "requires = {}\n",
                quote_array(&contribution.requires)
            ));
        }
    }
    if !manifest.filetypes.is_empty() {
        out.push_str("\n[contributes.filetypes]\n");
        for (key, language) in &manifest.filetypes {
            out.push_str(&format!("{key} = {}\n", quote(language)));
        }
    }
    for contribution in &manifest.settings {
        out.push_str(&format!("\n[contributes.settings.{}]\n", contribution.key));
        out.push_str(&format!("label = {}\n", quote(&contribution.label)));
        out.push_str(&format!("type = {}\n", quote(contribution.kind.name())));
        if !contribution.default.is_empty() {
            out.push_str(&format!("default = {}\n", quote(&contribution.default)));
        }
        if !contribution.options.is_empty() {
            out.push_str(&format!(
                "options = {}\n",
                quote_array(&contribution.options)
            ));
        }
    }
    for contribution in &manifest.grammars {
        out.push_str(&format!(
            "\n[contributes.grammars.{}]\n",
            contribution.language
        ));
        out.push_str(&format!(
            "keywords = {}\n",
            quote_array(&contribution.keywords)
        ));
        out.push_str(&format!(
            "comment = {}\n",
            quote(contribution.comment.name())
        ));
    }
    for contribution in &manifest.themes {
        out.push_str(&format!("\n[contributes.themes.{}]\n", contribution.key));
        out.push_str(&format!("label = {}\n", quote(&contribution.label)));
        if !contribution.mode.is_empty() {
            out.push_str(&format!("mode = {}\n", quote(&contribution.mode)));
        }
        if !contribution.file.is_empty() {
            out.push_str(&format!("file = {}\n", quote(&contribution.file)));
        }
        if !contribution.accent.is_empty() {
            out.push_str(&format!("accent = {}\n", quote(&contribution.accent)));
        }
        if !contribution.background.is_empty() {
            out.push_str(&format!(
                "background = {}\n",
                quote(&contribution.background)
            ));
        }
        if !contribution.panel.is_empty() {
            out.push_str(&format!("panel = {}\n", quote(&contribution.panel)));
        }
        if !contribution.text.is_empty() {
            out.push_str(&format!("text = {}\n", quote(&contribution.text)));
        }
    }
    for contribution in &manifest.icons {
        out.push_str(&format!("\n[contributes.icons.{}]\n", contribution.key));
        out.push_str(&format!("label = {}\n", quote(&contribution.label)));
        if !contribution.style.is_empty() {
            out.push_str(&format!("style = {}\n", quote(&contribution.style)));
        }
        if !contribution.path.is_empty() {
            out.push_str(&format!("path = {}\n", quote(&contribution.path)));
        }
    }
    for contribution in &manifest.formatters {
        out.push_str(&format!(
            "\n[contributes.formatters.{}]\n",
            contribution.language
        ));
        out.push_str(&format!("label = {}\n", quote(&contribution.label)));
        out.push_str(&format!("command = {}\n", quote(&contribution.command)));
        if !contribution.args.is_empty() {
            out.push_str(&format!("args = {}\n", quote_array(&contribution.args)));
        }
        if !contribution.extensions.is_empty() {
            out.push_str(&format!(
                "extensions = {}\n",
                quote_array(&contribution.extensions)
            ));
        }
    }

    out
}

/// One line describing a manifest, e.g.
/// `dart-flutter 0.1.0 (api 1): 1 lsp, 1 dap, 1 run, 1 template, 1 filetype`.
pub fn summary(manifest: &Manifest) -> String {
    let mut text = format!(
        "{} {} (api {}): {} lsp, {} dap, {} run, {} template, {} filetype",
        manifest.id,
        manifest.version,
        manifest.api,
        manifest.lsp.len(),
        manifest.dap.len(),
        manifest.runs.len(),
        manifest.templates.len(),
        manifest.filetypes.len()
    );
    if !manifest.settings.is_empty() {
        text.push_str(&format!(", {} setting", manifest.settings.len()));
    }
    if !manifest.themes.is_empty() {
        text.push_str(&format!(", {} theme", manifest.themes.len()));
    }
    if !manifest.icons.is_empty() {
        text.push_str(&format!(", {} icon", manifest.icons.len()));
    }
    if !manifest.formatters.is_empty() {
        text.push_str(&format!(", {} formatter", manifest.formatters.len()));
    }
    text
}

/// Whether a plugin written for `manifest.api` can run on a host at `host_api`.
///
/// The host must speak at least the plugin's API, and both must be on the same
/// major line (`<major> * 100 + <minor>`), so a 3.5 host runs a 3.0 plugin but
/// not a 4.0 one.
pub fn compatible(manifest: &Manifest, host_api: u32) -> bool {
    manifest.api <= host_api && manifest.api / API_MAJOR == host_api / API_MAJOR
}

/// The table a manifest line belongs to.
enum Section {
    /// Before the first table header.
    Root,
    Lsp(String),
    Dap(String),
    Run(String),
    Template(String),
    Commands(String),
    ToolWindow(String),
    Filetypes,
    Settings(String),
    Grammar(String),
    Theme(String),
    IconPack(String),
    Formatter(String),
    /// A table this host does not know; its lines are skipped.
    Other,
}

impl Section {
    /// Classify a table header such as `contributes.lsp.dart`.
    ///
    /// Unknown headers become [`Section::Other`] so newer manifests keep
    /// loading. A language key may itself contain dots; everything after
    /// `contributes.lsp` is joined back into the language name.
    fn from_header(header: &str) -> Section {
        let parts: Vec<&str> = header.split('.').map(str::trim).collect();
        match parts.as_slice() {
            ["contributes", "lsp", rest @ ..] if !rest.is_empty() => Section::Lsp(rest.join(".")),
            ["contributes", "dap", rest @ ..] if !rest.is_empty() => Section::Dap(rest.join(".")),
            ["contributes", "run", rest @ ..] if !rest.is_empty() => Section::Run(rest.join(".")),
            ["contributes", "templates", rest @ ..] if !rest.is_empty() => {
                Section::Template(rest.join("."))
            }
            ["contributes", "commands", rest @ ..] if !rest.is_empty() => {
                Section::Commands(rest.join("."))
            }
            ["contributes", "toolwindows", rest @ ..] if !rest.is_empty() => {
                Section::ToolWindow(rest.join("."))
            }
            ["contributes", "filetypes"] => Section::Filetypes,
            ["contributes", "settings", rest @ ..] if !rest.is_empty() => {
                Section::Settings(rest.join("."))
            }
            ["contributes", "grammars", rest @ ..] if !rest.is_empty() => {
                Section::Grammar(rest.join("."))
            }
            ["contributes", "themes", rest @ ..] if !rest.is_empty() => {
                Section::Theme(rest.join("."))
            }
            ["contributes", "icons", rest @ ..] if !rest.is_empty() => {
                Section::IconPack(rest.join("."))
            }
            ["contributes", "formatters", rest @ ..] if !rest.is_empty() => {
                Section::Formatter(rest.join("."))
            }
            _ => Section::Other,
        }
    }
}

/// One right-hand side value from the supported subset.
enum Value {
    Str(String),
    Int(u32),
    Array(Vec<String>),
}

/// Whether `key` is meaningful in `section`.
///
/// Unknown keys are skipped before their value is read, so a future field
/// with a type this reader does not understand (a boolean, an inline table)
/// cannot break an older host.
fn is_known(section: &Section, key: &str) -> bool {
    match section {
        Section::Root => matches!(
            key,
            "id" | "name"
                | "version"
                | "api"
                | "capabilities"
                | "description"
                | "author"
                | "license"
                | "homepage"
                | "category"
                | "platforms"
                | "tags"
        ),
        Section::Lsp(_) | Section::Dap(_) => matches!(key, "command" | "args"),
        Section::Run(_) => matches!(key, "label" | "command" | "requires"),
        Section::Template(_) | Section::Commands(_) => matches!(key, "label" | "command"),
        Section::ToolWindow(_) => matches!(key, "label" | "command" | "requires"),
        Section::Filetypes => true,
        Section::Settings(_) => matches!(key, "label" | "type" | "default" | "options"),
        Section::Grammar(_) => matches!(key, "keywords" | "comment"),
        Section::Theme(_) => matches!(
            key,
            "label" | "mode" | "file" | "accent" | "background" | "panel" | "text"
        ),
        Section::IconPack(_) => matches!(key, "label" | "style" | "path"),
        Section::Formatter(_) => matches!(key, "label" | "command" | "args" | "extensions"),
        Section::Other => false,
    }
}

/// Format an error with its 1-based line number.
fn line_error(line: usize, message: &str) -> String {
    format!("line {line}: {message}")
}

/// Remove a `#` comment, respecting `#` inside double-quoted strings.
fn strip_comment(line: &str) -> &str {
    let mut in_string = false;
    let mut escaped = false;
    for (index, character) in line.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        match character {
            '\\' if in_string => escaped = true,
            '"' => in_string = !in_string,
            '#' if !in_string => return &line[..index],
            _ => {}
        }
    }
    line
}

/// Parse a value: quoted string, unsigned integer or array of strings.
fn parse_value(raw: &str) -> Option<Value> {
    let raw = raw.trim();
    if raw.starts_with('"') {
        return parse_string(raw).map(Value::Str);
    }
    if raw.starts_with('[') {
        return parse_array(raw).map(Value::Array);
    }
    raw.parse::<u32>().ok().map(Value::Int)
}

/// Decode a double-quoted string, unescaping `\"`, `\\`, `\n`, `\t` and `\r`.
///
/// Unknown escapes stay literal (`\q` reads as `\q`) so a manifest is never
/// lost to an escape this minimal reader does not know.
fn parse_string(raw: &str) -> Option<String> {
    let raw = raw.trim();
    if !raw.starts_with('"') {
        return None;
    }
    let mut out = String::new();
    let mut escaped = false;
    for (offset, character) in raw.char_indices().skip(1) {
        if escaped {
            match character {
                '"' => out.push('"'),
                '\\' => out.push('\\'),
                'n' => out.push('\n'),
                't' => out.push('\t'),
                'r' => out.push('\r'),
                other => {
                    out.push('\\');
                    out.push(other);
                }
            }
            escaped = false;
            continue;
        }
        match character {
            '\\' => escaped = true,
            '"' => {
                // Anything but whitespace after the closing quote means this
                // was not a plain string (e.g. `"a" "b"`).
                return raw[offset + 1..].trim().is_empty().then_some(out);
            }
            other => out.push(other),
        }
    }
    None
}

/// Decode `["a", "b"]`, allowing an empty array and a trailing comma.
fn parse_array(raw: &str) -> Option<Vec<String>> {
    let inner = raw.strip_prefix('[')?.strip_suffix(']')?;
    let mut items = Vec::new();
    let mut start = 0;
    let mut in_string = false;
    let mut escaped = false;

    for (index, character) in inner.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        match character {
            '\\' if in_string => escaped = true,
            '"' => in_string = !in_string,
            ',' if !in_string => {
                let item = inner[start..index].trim();
                if !item.is_empty() {
                    items.push(parse_string(item)?);
                }
                start = index + 1;
            }
            _ => {}
        }
    }
    if in_string {
        return None;
    }
    let last = inner[start..].trim();
    if !last.is_empty() {
        items.push(parse_string(last)?);
    }
    Some(items)
}

/// Require a quoted string value.
fn string_value(value: Value, key: &str, line: usize) -> Result<String, String> {
    match value {
        Value::Str(text) => Ok(text),
        _ => Err(line_error(
            line,
            &format!("`{key}` must be a quoted string"),
        )),
    }
}

/// Require an unsigned integer value.
fn number_value(value: Value, key: &str, line: usize) -> Result<u32, String> {
    match value {
        Value::Int(number) => Ok(number),
        _ => Err(line_error(
            line,
            &format!("`{key}` must be a number, e.g. {key} = 1"),
        )),
    }
}

/// Require an array of quoted strings.
fn array_value(value: Value, key: &str, line: usize) -> Result<Vec<String>, String> {
    match value {
        Value::Array(items) => Ok(items),
        _ => Err(line_error(
            line,
            &format!("`{key}` must be an array of quoted strings, e.g. [\"a\", \"b\"]"),
        )),
    }
}

/// Find or create the language server entry for `language`.
fn lsp_entry<'a>(manifest: &'a mut Manifest, language: &str) -> &'a mut LspContribution {
    if let Some(index) = manifest
        .lsp
        .iter()
        .position(|entry| entry.language == language)
    {
        return &mut manifest.lsp[index];
    }
    manifest.lsp.push(LspContribution {
        language: language.to_string(),
        ..LspContribution::default()
    });
    manifest.lsp.last_mut().expect("entry was just pushed")
}

/// Find or create the debug adapter entry for `language`.
fn dap_entry<'a>(manifest: &'a mut Manifest, language: &str) -> &'a mut DapContribution {
    if let Some(index) = manifest
        .dap
        .iter()
        .position(|entry| entry.language == language)
    {
        return &mut manifest.dap[index];
    }
    manifest.dap.push(DapContribution {
        language: language.to_string(),
        ..DapContribution::default()
    });
    manifest.dap.last_mut().expect("entry was just pushed")
}

/// Find or create the run configuration entry for `key`.
fn run_entry<'a>(manifest: &'a mut Manifest, key: &str) -> &'a mut RunContribution {
    if let Some(index) = manifest.runs.iter().position(|entry| entry.key == key) {
        return &mut manifest.runs[index];
    }
    manifest.runs.push(RunContribution {
        key: key.to_string(),
        label: key.to_string(),
        ..RunContribution::default()
    });
    manifest.runs.last_mut().expect("entry was just pushed")
}

/// Find or create the template entry for `key`.
fn template_entry<'a>(manifest: &'a mut Manifest, key: &str) -> &'a mut TemplateContribution {
    if let Some(index) = manifest.templates.iter().position(|entry| entry.key == key) {
        return &mut manifest.templates[index];
    }
    manifest.templates.push(TemplateContribution {
        key: key.to_string(),
        label: key.to_string(),
        ..TemplateContribution::default()
    });
    manifest
        .templates
        .last_mut()
        .expect("entry was just pushed")
}

/// Find or create the grammar entry for `language`.
fn grammar_entry<'a>(manifest: &'a mut Manifest, language: &str) -> &'a mut GrammarContribution {
    if let Some(index) = manifest
        .grammars
        .iter()
        .position(|entry| entry.language == language)
    {
        return &mut manifest.grammars[index];
    }
    manifest.grammars.push(GrammarContribution {
        language: language.to_string(),
        ..GrammarContribution::default()
    });
    manifest.grammars.last_mut().expect("entry was just pushed")
}

/// Find or create the setting entry for `key`.
fn settings_entry<'a>(manifest: &'a mut Manifest, key: &str) -> &'a mut SettingContribution {
    if let Some(index) = manifest.settings.iter().position(|entry| entry.key == key) {
        return &mut manifest.settings[index];
    }
    manifest.settings.push(SettingContribution {
        key: key.to_string(),
        label: key.to_string(),
        ..SettingContribution::default()
    });
    manifest.settings.last_mut().expect("entry was just pushed")
}

/// Find or create the command entry for `key`.
fn command_entry<'a>(manifest: &'a mut Manifest, key: &str) -> &'a mut CommandContribution {
    if let Some(index) = manifest.commands.iter().position(|entry| entry.key == key) {
        return &mut manifest.commands[index];
    }
    manifest.commands.push(CommandContribution {
        key: key.to_string(),
        label: key.to_string(),
        ..CommandContribution::default()
    });
    manifest.commands.last_mut().expect("entry was just pushed")
}

/// Find or create the tool window entry for `key`.
fn tool_window_entry<'a>(manifest: &'a mut Manifest, key: &str) -> &'a mut ToolWindowContribution {
    if let Some(index) = manifest
        .toolwindows
        .iter()
        .position(|entry| entry.key == key)
    {
        return &mut manifest.toolwindows[index];
    }
    manifest.toolwindows.push(ToolWindowContribution {
        key: key.to_string(),
        label: key.to_string(),
        ..ToolWindowContribution::default()
    });
    manifest
        .toolwindows
        .last_mut()
        .expect("entry was just pushed")
}

/// Find or create the theme entry for `key`.
fn theme_entry<'a>(manifest: &'a mut Manifest, key: &str) -> &'a mut ThemeContribution {
    if let Some(index) = manifest.themes.iter().position(|entry| entry.key == key) {
        return &mut manifest.themes[index];
    }
    manifest.themes.push(ThemeContribution {
        key: key.to_string(),
        label: key.to_string(),
        ..ThemeContribution::default()
    });
    manifest.themes.last_mut().expect("entry was just pushed")
}

/// Find or create the icon pack entry for `key`.
fn icon_pack_entry<'a>(manifest: &'a mut Manifest, key: &str) -> &'a mut IconPackContribution {
    if let Some(index) = manifest.icons.iter().position(|entry| entry.key == key) {
        return &mut manifest.icons[index];
    }
    manifest.icons.push(IconPackContribution {
        key: key.to_string(),
        label: key.to_string(),
        ..IconPackContribution::default()
    });
    manifest.icons.last_mut().expect("entry was just pushed")
}

/// Find or create the formatter entry for `language`.
fn formatter_entry<'a>(manifest: &'a mut Manifest, language: &str) -> &'a mut FormatterContribution {
    if let Some(index) = manifest
        .formatters
        .iter()
        .position(|entry| entry.language == language)
    {
        return &mut manifest.formatters[index];
    }
    manifest.formatters.push(FormatterContribution {
        language: language.to_string(),
        label: language.to_string(),
        ..FormatterContribution::default()
    });
    manifest
        .formatters
        .last_mut()
        .expect("entry was just pushed")
}

/// Quote a string so [`parse_string`] reads it back unchanged.
fn quote(value: &str) -> String {
    let mut out = String::from("\"");
    for character in value.chars() {
        match character {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            '\r' => out.push_str("\\r"),
            other => out.push(other),
        }
    }
    out.push('"');
    out
}

/// Render an array of quoted strings on one line.
fn quote_array(items: &[String]) -> String {
    let quoted: Vec<String> = items.iter().map(|item| quote(item)).collect();
    format!("[{}]", quoted.join(", "))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The acceptance manifest from the plugin system plan.
    const DART: &str = r#"id = "dart-flutter"
name = "Dart & Flutter"
version = "0.1.0"
api = 1
capabilities = ["spawn", "project-read"]
[contributes.lsp.dart]
command = "dart"
args = ["language-server", "--protocol=lsp"]
[contributes.dap.dart]
command = "flutter"
args = ["debug-adapter"]
[contributes.run.flutter]
label = "Flutter Run"
command = "flutter run -d {device}"
requires = ["device"]
[contributes.templates.flutter_app]
label = "Flutter App"
command = "flutter create --org {org} {name}"
[contributes.filetypes]
dart = "dart"
"#;

    #[test]
    fn parses_the_full_dart_manifest() {
        let manifest = parse(DART).expect("dart manifest parses");
        assert_eq!(manifest.id, "dart-flutter");
        assert_eq!(manifest.name, "Dart & Flutter");
        assert_eq!(manifest.version, "0.1.0");
        assert_eq!(manifest.api, 1);
        assert_eq!(manifest.capabilities, vec!["spawn", "project-read"]);

        assert_eq!(manifest.lsp.len(), 1);
        assert_eq!(manifest.lsp[0].language, "dart");
        assert_eq!(manifest.lsp[0].command, "dart");
        assert_eq!(
            manifest.lsp[0].args,
            vec!["language-server", "--protocol=lsp"]
        );

        assert_eq!(manifest.dap.len(), 1);
        assert_eq!(manifest.dap[0].language, "dart");
        assert_eq!(manifest.dap[0].command, "flutter");
        assert_eq!(manifest.dap[0].args, vec!["debug-adapter"]);

        assert_eq!(manifest.runs.len(), 1);
        assert_eq!(manifest.runs[0].key, "flutter");
        assert_eq!(manifest.runs[0].label, "Flutter Run");
        assert_eq!(manifest.runs[0].command, "flutter run -d {device}");
        assert_eq!(manifest.runs[0].requires, vec!["device"]);

        assert_eq!(manifest.templates.len(), 1);
        assert_eq!(manifest.templates[0].key, "flutter_app");
        assert_eq!(manifest.templates[0].label, "Flutter App");
        assert_eq!(
            manifest.templates[0].command,
            "flutter create --org {org} {name}"
        );

        assert_eq!(
            manifest.filetypes,
            vec![("dart".to_string(), "dart".to_string())]
        );
    }

    #[test]
    fn minimal_manifest_uses_defaults() {
        let manifest = parse("id = \"plain\"\napi = 2\n").expect("minimal manifest parses");
        assert_eq!(manifest.name, "plain", "name falls back to the id");
        assert_eq!(manifest.version, "");
        assert_eq!(manifest.api, 2);
        assert!(manifest.capabilities.is_empty());
        assert!(manifest.lsp.is_empty());
        assert!(manifest.dap.is_empty());
        assert!(manifest.runs.is_empty());
        assert!(manifest.templates.is_empty());
        assert!(manifest.filetypes.is_empty());
    }

    #[test]
    fn parses_lsp_contribution() {
        let manifest = parse(
            "id = \"p\"\napi = 1\n[contributes.lsp.python]\ncommand = \"pylsp\"\nargs = [\"--check-parent-process\"]\n",
        )
        .expect("lsp manifest parses");
        assert_eq!(manifest.lsp.len(), 1);
        assert_eq!(manifest.lsp[0].language, "python");
        assert_eq!(manifest.lsp[0].command, "pylsp");
        assert_eq!(manifest.lsp[0].args, vec!["--check-parent-process"]);
    }

    #[test]
    fn parses_dap_contribution() {
        let manifest = parse(
            "id = \"p\"\napi = 1\n[contributes.dap.dart]\ncommand = \"flutter\"\nargs = [\"debug-adapter\"]\n",
        )
        .expect("dap manifest parses");
        assert_eq!(manifest.dap.len(), 1);
        assert_eq!(manifest.dap[0].language, "dart");
        assert_eq!(manifest.dap[0].command, "flutter");
        assert_eq!(manifest.dap[0].args, vec!["debug-adapter"]);
    }

    #[test]
    fn parses_run_contribution_and_defaults_its_label() {
        let manifest = parse(
            "id = \"p\"\napi = 1\n[contributes.run.flutter]\ncommand = \"flutter run\"\nrequires = [\"device\"]\n",
        )
        .expect("run manifest parses");
        assert_eq!(manifest.runs.len(), 1);
        assert_eq!(manifest.runs[0].key, "flutter");
        assert_eq!(
            manifest.runs[0].label, "flutter",
            "label falls back to the key"
        );
        assert_eq!(manifest.runs[0].command, "flutter run");
        assert_eq!(manifest.runs[0].requires, vec!["device"]);
    }

    #[test]
    fn parses_template_contribution() {
        let manifest = parse(
            "id = \"p\"\napi = 1\n[contributes.templates.flutter_app]\nlabel = \"Flutter App\"\ncommand = \"flutter create {name}\"\n",
        )
        .expect("template manifest parses");
        assert_eq!(manifest.templates.len(), 1);
        assert_eq!(manifest.templates[0].key, "flutter_app");
        assert_eq!(manifest.templates[0].label, "Flutter App");
        assert_eq!(manifest.templates[0].command, "flutter create {name}");
    }

    #[test]
    fn parses_command_contribution_and_defaults_its_label() {
        let manifest = parse(
            "id = \"p\"\napi = 1\n[contributes.commands.flutter_hot_reload]\ncommand = \"flutter hot-reload\"\n",
        )
        .expect("commands manifest parses");
        assert_eq!(manifest.commands.len(), 1);
        assert_eq!(manifest.commands[0].key, "flutter_hot_reload");
        assert_eq!(
            manifest.commands[0].label, "flutter_hot_reload",
            "label falls back to the key"
        );
        assert_eq!(manifest.commands[0].command, "flutter hot-reload");
        assert_eq!(
            parse(&to_text(&manifest)).expect("written manifest parses"),
            manifest
        );
    }

    #[test]
    fn parses_command_label_and_merges_repeated_tables() {
        let text = "id = \"p\"\napi = 1\n[contributes.commands.restart]\nlabel = \"Restart Server\"\n[contributes.commands.restart]\ncommand = \"dart restart\"\n";
        let manifest = parse(text).expect("repeated commands table parses");
        assert_eq!(manifest.commands.len(), 1);
        assert_eq!(manifest.commands[0].label, "Restart Server");
        assert_eq!(manifest.commands[0].command, "dart restart");
    }

    #[test]
    fn missing_command_contribution_command_is_an_error() {
        let error =
            parse("id = \"p\"\napi = 1\n[contributes.commands.restart]\nlabel = \"Restart\"\n")
                .expect_err("command is required");
        assert!(error.contains("contributes.commands.restart"), "{error}");
        assert!(error.contains("`command`"), "{error}");
    }

    #[test]
    fn parses_filetypes() {
        let manifest = parse(
            "id = \"p\"\napi = 1\n[contributes.filetypes]\ndart = \"dart\"\nkt = \"kotlin\"\n",
        )
        .expect("filetypes manifest parses");
        assert_eq!(
            manifest.filetypes,
            vec![
                ("dart".to_string(), "dart".to_string()),
                ("kt".to_string(), "kotlin".to_string()),
            ]
        );
    }

    #[test]
    fn missing_id_is_an_error() {
        let error = parse("api = 1\n").expect_err("id is required");
        assert!(error.contains("`id`"), "{error}");
    }

    #[test]
    fn missing_api_is_an_error() {
        let error = parse("id = \"p\"\n").expect_err("api is required");
        assert!(error.contains("`api`"), "{error}");
    }

    #[test]
    fn missing_lsp_command_is_an_error() {
        let error = parse("id = \"p\"\napi = 1\n[contributes.lsp.dart]\nargs = []\n")
            .expect_err("lsp command is required");
        assert!(error.contains("contributes.lsp.dart"), "{error}");
        assert!(error.contains("`command`"), "{error}");
    }

    #[test]
    fn missing_dap_command_is_an_error() {
        let error = parse("id = \"p\"\napi = 1\n[contributes.dap.dart]\nargs = [\"x\"]\n")
            .expect_err("dap command is required");
        assert!(error.contains("contributes.dap.dart"), "{error}");
    }

    #[test]
    fn round_trips_through_to_text() {
        let manifest = parse(DART).expect("dart manifest parses");
        let text = to_text(&manifest);
        assert_eq!(parse(&text).expect("written manifest parses"), manifest);
    }

    #[test]
    fn round_trips_escaped_strings() {
        let manifest =
            parse("id = \"quote\\\" and slash\\\\\"\napi = 1\n").expect("escaped manifest parses");
        assert_eq!(manifest.id, "quote\" and slash\\");
        assert_eq!(parse(&to_text(&manifest)).expect("round trip"), manifest);
    }

    #[test]
    fn compatible_checks_the_api_line() {
        let manifest = parse("id = \"p\"\napi = 305\n").expect("parses");
        assert!(compatible(&manifest, 305));
        assert!(compatible(&manifest, 399), "same major line, newer host");
        assert!(!compatible(&manifest, 304), "host too old");
        assert!(!compatible(&manifest, 405), "different major line");

        let dart = parse(DART).expect("dart manifest parses");
        assert!(compatible(&dart, 1));
        assert!(compatible(&dart, 2));
        assert!(!compatible(&dart, 0));
    }

    #[test]
    fn crlf_input_parses() {
        let text =
            "\u{feff}id = \"p\"\r\napi = 1\r\n[contributes.lsp.dart]\r\ncommand = \"dart\"\r\n";
        let manifest = parse(text).expect("CRLF manifest parses");
        assert_eq!(manifest.id, "p");
        assert_eq!(manifest.lsp[0].command, "dart");
    }

    #[test]
    fn comments_and_blank_lines_are_ignored() {
        let text = "# header\n\nid = \"p\" # trailing\napi = 1\n# between\n[contributes.lsp.dart] # table\ncommand = \"dart # not a comment\"\n";
        let manifest = parse(text).expect("commented manifest parses");
        assert_eq!(manifest.id, "p");
        assert_eq!(manifest.lsp[0].command, "dart # not a comment");
    }

    #[test]
    fn unknown_keys_and_tables_are_ignored() {
        let text = "id = \"p\"\napi = 1\nfuture = true\n[contributes.toolwindows.flutter]\ncommand = \"x\"\n[contributes.lsp.dart]\ncommand = \"dart\"\nlanguages = [\"dart\"]\n";
        let manifest = parse(text).expect("forward compatible manifest parses");
        assert_eq!(manifest.lsp.len(), 1);
        assert_eq!(manifest.lsp[0].command, "dart");
    }

    #[test]
    fn tool_window_contributions_parse_round_trip_and_need_a_command() {
        let text = "id = \"p\"\napi = 305\n\
                    [contributes.toolwindows.devtools]\nlabel = \"DevTools\"\n\
                    command = \"dart devtools {vm_service}\"\nrequires = [\"vm_service\"]\n";
        let manifest = parse(text).expect("tool window manifest parses");
        assert_eq!(manifest.toolwindows.len(), 1);
        assert_eq!(manifest.toolwindows[0].key, "devtools");
        assert_eq!(manifest.toolwindows[0].label, "DevTools");
        assert_eq!(
            manifest.toolwindows[0].command,
            "dart devtools {vm_service}"
        );
        assert_eq!(manifest.toolwindows[0].requires, vec!["vm_service"]);
        assert_eq!(parse(&to_text(&manifest)).unwrap(), manifest);

        let missing = parse(
            "id = \"p\"\napi = 305\n[contributes.toolwindows.devtools]\nlabel = \"DevTools\"\n",
        );
        let error = missing.expect_err("a tool window without a command is rejected");
        assert!(
            error.contains("contributes.toolwindows.devtools") && error.contains("command"),
            "unexpected error: {error}"
        );
    }

    #[test]
    fn summary_counts_contributions() {
        let manifest = parse(DART).expect("dart manifest parses");
        assert_eq!(
            summary(&manifest),
            "dart-flutter 0.1.0 (api 1): 1 lsp, 1 dap, 1 run, 1 template, 1 filetype"
        );
    }

    /// Read a checked-in fixture manifest by plugin directory name.
    fn fixture(name: &str) -> String {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("fixtures")
            .join("plugins")
            .join(name)
            .join("plugin.toml");
        std::fs::read_to_string(&path)
            .unwrap_or_else(|error| panic!("cannot read {}: {error}", path.display()))
    }

    #[test]
    fn real_fixtures_round_trip_through_to_text() {
        for (name, expected_summary) in [
            (
                "dart-flutter",
                "dart-flutter 0.1.0 (api 305): 1 lsp, 1 dap, 1 run, 1 template, 1 filetype",
            ),
            (
                "python-lsp",
                "python-lsp 0.1.0 (api 305): 1 lsp, 0 dap, 1 run, 0 template, 2 filetype",
            ),
        ] {
            let manifest = parse(&fixture(name)).unwrap_or_else(|error| panic!("{name}: {error}"));
            let text = to_text(&manifest);
            assert_eq!(
                parse(&text).unwrap_or_else(|error| panic!("{name} round trip: {error}")),
                manifest,
                "{name} must re-parse to the same manifest"
            );
            assert_eq!(summary(&manifest), expected_summary, "{name}");
        }
    }

    #[test]
    fn compatibility_follows_the_host_api_major_line() {
        let host = crate::pluginlifecycle::HOST_PLUGIN_API;
        let current = parse("id = \"p\"\napi = 305\n").expect("parses");
        assert!(
            compatible(&current, host),
            "api 305 is on the host's major line"
        );
        let legacy = parse("id = \"p\"\napi = 1\n").expect("parses");
        assert!(
            !compatible(&legacy, host),
            "api 1 is a different major line"
        );
    }

    #[test]
    fn malformed_values_are_errors() {
        let error = parse("id = \"p\"\napi = \"one\"\n").expect_err("api must be a number");
        assert!(error.contains("line 2"), "{error}");
        assert!(error.contains("`api`"), "{error}");

        let error = parse("id = \"p\"\napi = 1\nbroken\n").expect_err("line needs a key");
        assert!(error.contains("line 3"), "{error}");
    }

    #[test]
    fn repeated_tables_merge_into_one_contribution() {
        let text = "id = \"p\"\napi = 1\n[contributes.lsp.dart]\ncommand = \"dart\"\n[contributes.lsp.dart]\nargs = [\"--lsp\"]\n";
        let manifest = parse(text).expect("repeated table parses");
        assert_eq!(manifest.lsp.len(), 1);
        assert_eq!(manifest.lsp[0].command, "dart");
        assert_eq!(manifest.lsp[0].args, vec!["--lsp"]);
    }

    #[test]
    fn empty_input_is_an_error() {
        for text in ["", "   ", "\r\n\r\n", "# only a comment\n", "\u{feff}"] {
            let error = parse(text).expect_err("a manifest without an id is rejected");
            assert!(error.contains("`id`"), "{text:?}: {error}");
        }
    }

    #[test]
    fn blank_id_is_rejected() {
        for id in ["", "   "] {
            let error = parse(&format!("id = \"{id}\"\napi = 1\n"))
                .expect_err("a blank id is as bad as a missing one");
            assert!(error.contains("`id`"), "{id:?}: {error}");
        }
    }

    #[test]
    fn missing_name_and_version_use_defaults_but_empty_name_is_kept() {
        let manifest = parse("id = \"plain\"\napi = 1\n").expect("name and version are optional");
        assert_eq!(manifest.name, "plain", "name falls back to the id");
        assert_eq!(manifest.version, "", "version falls back to empty");

        let explicit = parse("id = \"plain\"\nname = \"\"\nversion = \"\"\napi = 1\n")
            .expect("explicit empty name parses");
        assert_eq!(explicit.name, "", "an explicit empty name is kept");
    }

    #[test]
    fn api_accepts_an_integer_and_rejects_a_string() {
        let manifest = parse("id = \"p\"\napi = 305\n").expect("integer api parses");
        assert_eq!(manifest.api, 305);

        let error = parse("id = \"p\"\napi = \"305\"\n").expect_err("api must be a number");
        assert!(error.contains("line 2"), "{error}");
        assert!(error.contains("`api` must be a number"), "{error}");
    }

    #[test]
    fn api_rejects_values_that_are_not_unsigned_integers() {
        for value in ["1.5", "-1", "99999999999999", "0x10", "true"] {
            let error = parse(&format!("id = \"p\"\napi = {value}\n"))
                .expect_err("api must be an unsigned integer");
            assert!(
                error.contains("could not read the value of `api`"),
                "{value}: {error}"
            );
        }
    }

    #[test]
    fn unknown_root_keys_with_unreadable_values_are_ignored() {
        let text = "id = \"p\"\napi = 1\nfuture = { nested = true }\nreadme = \"x\"\n[contributes.future]\nanything = true\n";
        let manifest = parse(text).expect("forward compatible manifest parses");
        assert_eq!(manifest.id, "p");
        assert_eq!(manifest.api, 1);
        assert!(manifest.capabilities.is_empty());
        assert!(manifest.lsp.is_empty());
    }

    #[test]
    fn duplicate_root_keys_keep_the_last_value() {
        let text = "id = \"first\"\nid = \"second\"\nname = \"A\"\nname = \"B\"\nversion = \"1\"\nversion = \"2\"\napi = 1\napi = 2\ncapabilities = [\"a\"]\ncapabilities = [\"b\"]\n";
        let manifest = parse(text).expect("duplicate keys parse");
        assert_eq!(manifest.id, "second");
        assert_eq!(manifest.name, "B");
        assert_eq!(manifest.version, "2");
        assert_eq!(manifest.api, 2);
        assert_eq!(manifest.capabilities, vec!["b"]);
    }

    #[test]
    fn duplicate_contribution_tables_merge_per_key() {
        let text = "id = \"p\"\napi = 1\n[contributes.lsp.dart]\ncommand = \"dart\"\n[contributes.dap.dart]\ncommand = \"flutter\"\n[contributes.run.flutter]\ncommand = \"flutter run\"\n[contributes.templates.app]\ncommand = \"make app\"\n[contributes.lsp.dart]\nargs = [\"--lsp\"]\n[contributes.dap.dart]\nargs = [\"--dap\"]\n[contributes.run.flutter]\nrequires = [\"device\"]\n[contributes.templates.app]\nlabel = \"App\"\n";
        let manifest = parse(text).expect("duplicate tables parse");
        assert_eq!(manifest.lsp.len(), 1);
        assert_eq!(manifest.lsp[0].command, "dart");
        assert_eq!(manifest.lsp[0].args, vec!["--lsp"]);
        assert_eq!(manifest.dap.len(), 1);
        assert_eq!(manifest.dap[0].command, "flutter");
        assert_eq!(manifest.dap[0].args, vec!["--dap"]);
        assert_eq!(manifest.runs.len(), 1);
        assert_eq!(manifest.runs[0].command, "flutter run");
        assert_eq!(manifest.runs[0].requires, vec!["device"]);
        assert_eq!(manifest.templates.len(), 1);
        assert_eq!(manifest.templates[0].command, "make app");
        assert_eq!(manifest.templates[0].label, "App");
    }

    #[test]
    fn duplicate_filetype_keys_are_all_kept() {
        let manifest = parse(
            "id = \"p\"\napi = 1\n[contributes.filetypes]\ndart = \"dart\"\ndart = \"flutter\"\n",
        )
        .expect("duplicate filetypes parse");
        assert_eq!(
            manifest.filetypes,
            vec![
                ("dart".to_string(), "dart".to_string()),
                ("dart".to_string(), "flutter".to_string()),
            ]
        );
    }

    #[test]
    fn malformed_contribution_values_are_errors() {
        let error = parse("id = \"p\"\napi = 1\n[contributes.lsp.dart]\ncommand = 1\n")
            .expect_err("command must be a string");
        assert!(error.contains("line 4"), "{error}");
        assert!(
            error.contains("`command` must be a quoted string"),
            "{error}"
        );

        let error = parse(
            "id = \"p\"\napi = 1\n[contributes.lsp.dart]\ncommand = \"dart\"\nargs = \"--lsp\"\n",
        )
        .expect_err("args must be an array");
        assert!(error.contains("`args` must be an array"), "{error}");

        let error =
            parse("id = \"p\"\napi = 1\n[contributes.lsp.dart]\ncommand = \"dart\"\nargs = [\"a\", \"b\"\n")
                .expect_err("unterminated array is rejected");
        assert!(
            error.contains("could not read the value of `args`"),
            "{error}"
        );

        let error =
            parse("id = \"p\"\napi = 1\n[contributes.lsp.dart]\ncommand = \"dart\" extra\n")
                .expect_err("trailing garbage after a string is rejected");
        assert!(
            error.contains("could not read the value of `command`"),
            "{error}"
        );
    }

    #[test]
    fn contribution_table_without_language_is_ignored() {
        let manifest = parse("id = \"p\"\napi = 1\n[contributes.lsp]\ncommand = \"dart\"\n")
            .expect("a header without a language is an unknown table");
        assert!(manifest.lsp.is_empty());
    }

    #[test]
    fn missing_run_and_template_command_is_an_error() {
        for (table, kind) in [("run.flutter", "run"), ("templates.app", "template")] {
            let error = parse(&format!(
                "id = \"p\"\napi = 1\n[contributes.{table}]\nlabel = \"x\"\n"
            ))
            .expect_err("command is required");
            assert!(error.contains(kind), "{table}: {error}");
            assert!(error.contains("`command`"), "{table}: {error}");
        }
    }

    #[test]
    fn malformed_table_headers_are_errors() {
        let error = parse("id = \"p\"\napi = 1\n[contributes.lsp.dart\ncommand = \"dart\"\n")
            .expect_err("header needs a closing bracket");
        assert!(error.contains("line 3"), "{error}");
        assert!(error.contains("closing `]`"), "{error}");

        let error = parse("id = \"p\"\napi = 1\n[]\n").expect_err("header needs a name");
        assert!(error.contains("table header is empty"), "{error}");
    }

    #[test]
    fn malformed_key_value_lines_are_errors() {
        let error = parse("id = \"p\"\napi = 1\n= 1\n").expect_err("key is empty");
        assert!(error.contains("key before `=` is empty"), "{error}");

        let error = parse("id = \"p\"\napi =\n").expect_err("value is missing");
        assert!(error.contains("`api` has no value"), "{error}");
    }

    #[test]
    fn windows_style_paths_in_contribution_fields() {
        let text = r#"id = "p"
api = 1
[contributes.lsp.dart]
command = "C:\\Tools\\dart.exe"
args = ["--sdk=C:\\sdk"]
[contributes.run.flutter]
command = "C:\\flutter\\bin\\flutter.bat run"
[contributes.filetypes]
exe = "C:\\bin\\tool.exe"
"#;
        let manifest = parse(text).expect("windows path manifest parses");
        assert_eq!(manifest.lsp[0].command, "C:\\Tools\\dart.exe");
        assert_eq!(manifest.lsp[0].args, vec!["--sdk=C:\\sdk"]);
        assert_eq!(
            manifest.runs[0].command,
            "C:\\flutter\\bin\\flutter.bat run"
        );
        assert_eq!(
            manifest.filetypes,
            vec![("exe".to_string(), "C:\\bin\\tool.exe".to_string())]
        );
        assert_eq!(
            parse(&to_text(&manifest)).expect("written manifest parses"),
            manifest,
            "paths survive the round trip"
        );
    }

    #[test]
    fn whitespace_around_tokens_is_ignored() {
        let text = "  id   =   \"p\"  \n\tapi\t=\t1\t\n[ contributes.lsp.dart ]\n  command = \"dart\"  \n  args = [ \"--lsp\" , \"--verbose\" ]  \n";
        let manifest = parse(text).expect("padded manifest parses");
        assert_eq!(manifest.id, "p");
        assert_eq!(manifest.api, 1);
        assert_eq!(manifest.lsp[0].language, "dart");
        assert_eq!(manifest.lsp[0].command, "dart");
        assert_eq!(manifest.lsp[0].args, vec!["--lsp", "--verbose"]);
    }

    #[test]
    fn crlf_with_comments_and_contributions_parses() {
        let text = "id = \"p\" # trailing\r\napi = 1\r\n\r\n[contributes.lsp.dart]\r\ncommand = \"dart\"\r\nargs = [\"--lsp\", \"--verbose\"]\r\n";
        let manifest = parse(text).expect("CRLF manifest parses");
        assert_eq!(manifest.id, "p");
        assert_eq!(manifest.api, 1);
        assert_eq!(manifest.lsp.len(), 1);
        assert_eq!(manifest.lsp[0].command, "dart");
        assert_eq!(manifest.lsp[0].args, vec!["--lsp", "--verbose"]);
    }

    /// One manifest per language family. The schema is language-agnostic:
    /// every language is just a table key, so none of these may need a
    /// Dart/Flutter-shaped special case to parse and round-trip.
    #[test]
    fn parses_one_manifest_per_language_family() {
        struct Family {
            language: &'static str,
            lsp: &'static str,
            dap: Option<&'static str>,
            run: &'static str,
            template: &'static str,
            filetypes: &'static [(&'static str, &'static str)],
        }

        let families = [
            Family {
                language: "java",
                lsp: "jdtls",
                dap: Some("java-debug"),
                run: "gradle run {task}",
                template: "gradle init --type java-application",
                filetypes: &[("java", "java")],
            },
            Family {
                language: "kotlin",
                lsp: "kotlin-language-server",
                dap: None,
                run: "gradle run {task}",
                template: "gradle init --type kotlin-application",
                filetypes: &[("kt", "kotlin"), ("kts", "kotlin")],
            },
            Family {
                language: "go",
                lsp: "gopls",
                dap: Some("dlv"),
                run: "go run {file}",
                template: "go mod init {module}",
                filetypes: &[("go", "go")],
            },
            Family {
                language: "rust",
                lsp: "rust-analyzer",
                dap: Some("lldb-dap"),
                run: "cargo run",
                template: "cargo new {name}",
                filetypes: &[("rs", "rust")],
            },
            Family {
                language: "cpp",
                lsp: "clangd",
                dap: Some("lldb-dap"),
                run: "cmake --build build",
                template: "cmake -S . -B build",
                filetypes: &[("cpp", "cpp"), ("h", "cpp"), ("hpp", "cpp")],
            },
            Family {
                language: "python",
                lsp: "pylsp",
                dap: Some("debugpy"),
                run: "python {file}",
                template: "python -m venv {name}",
                filetypes: &[("py", "python"), ("pyi", "python")],
            },
            Family {
                language: "typescript",
                lsp: "typescript-language-server",
                dap: Some("js-debug"),
                run: "npm run {script}",
                template: "npm create vite@latest {name} -- --template ts",
                filetypes: &[("ts", "typescript"), ("tsx", "typescript")],
            },
            Family {
                language: "javascript",
                lsp: "typescript-language-server",
                dap: Some("js-debug"),
                run: "node {file}",
                template: "npm create vite@latest {name}",
                filetypes: &[
                    ("js", "javascript"),
                    ("mjs", "javascript"),
                    ("cjs", "javascript"),
                ],
            },
            Family {
                language: "json",
                lsp: "vscode-json-language-server",
                dap: None,
                run: "jq . {file}",
                template: "npm init -y",
                filetypes: &[("json", "json"), ("jsonc", "json")],
            },
            Family {
                language: "yaml",
                lsp: "yaml-language-server",
                dap: None,
                run: "yamllint {file}",
                template: "mkdir -p .github/workflows",
                filetypes: &[("yaml", "yaml"), ("yml", "yaml")],
            },
            Family {
                language: "html",
                lsp: "vscode-html-language-server",
                dap: None,
                run: "python -m http.server",
                template: "mkdir {name} && cd {name}",
                filetypes: &[("html", "html"), ("htm", "html")],
            },
            Family {
                language: "css",
                lsp: "vscode-css-language-server",
                dap: None,
                run: "sass {file}",
                template: "npm create vite@latest {name} -- --template vanilla",
                filetypes: &[("css", "css"), ("scss", "css")],
            },
            Family {
                language: "shellscript",
                lsp: "bash-language-server",
                dap: Some("bash-debug"),
                run: "bash {file}",
                template: "mkdir -p {name}/bin",
                filetypes: &[("sh", "shellscript"), ("bash", "shellscript")],
            },
            Family {
                language: "ruby",
                lsp: "solargraph",
                dap: Some("rdbg"),
                run: "ruby {file}",
                template: "bundle gem {name}",
                filetypes: &[("rb", "ruby"), ("rake", "ruby")],
            },
            Family {
                language: "php",
                lsp: "intelephense",
                dap: Some("php-debug"),
                run: "php {file}",
                template: "composer create-project {name}",
                filetypes: &[("php", "php")],
            },
            Family {
                language: "swift",
                lsp: "sourcekit-lsp",
                dap: Some("lldb-dap"),
                run: "swift run",
                template: "swift package init --name {name}",
                filetypes: &[("swift", "swift")],
            },
            Family {
                language: "csharp",
                lsp: "omnisharp",
                dap: Some("netcoredbg"),
                run: "dotnet run",
                template: "dotnet new console -n {name}",
                filetypes: &[("cs", "csharp")],
            },
        ];

        for family in families {
            let language = family.language;
            let mut text = format!(
                "id = \"{language}-toolchain\"\nname = \"{language} toolchain\"\nversion = \"0.1.0\"\napi = 1\ncapabilities = [\"spawn\", \"project-read\", \"project-write\"]\n\n[contributes.lsp.{language}]\ncommand = \"{}\"\nargs = [\"--stdio\"]\n",
                family.lsp
            );
            if let Some(dap) = family.dap {
                text.push_str(&format!(
                    "\n[contributes.dap.{language}]\ncommand = \"{dap}\"\nargs = [\"--dap\"]\n"
                ));
            }
            text.push_str(&format!(
                "\n[contributes.run.{language}]\nlabel = \"{language} run\"\ncommand = \"{}\"\nrequires = [\"toolchain\"]\n",
                family.run
            ));
            text.push_str(&format!(
                "\n[contributes.templates.{language}_app]\nlabel = \"{language} app\"\ncommand = \"{}\"\n",
                family.template
            ));
            text.push_str("\n[contributes.filetypes]\n");
            for (extension, language_id) in family.filetypes {
                text.push_str(&format!("{extension} = \"{language_id}\"\n"));
            }

            let manifest =
                parse(&text).unwrap_or_else(|error| panic!("{language} manifest: {error}"));

            assert_eq!(manifest.id, format!("{language}-toolchain"));
            assert_eq!(manifest.name, format!("{language} toolchain"));
            assert_eq!(manifest.version, "0.1.0");
            assert_eq!(manifest.api, 1);
            assert_eq!(
                manifest.capabilities,
                vec!["spawn", "project-read", "project-write"]
            );

            assert_eq!(manifest.lsp.len(), 1, "{language}");
            assert_eq!(manifest.lsp[0].language, language);
            assert_eq!(manifest.lsp[0].command, family.lsp);
            assert_eq!(manifest.lsp[0].args, vec!["--stdio"]);

            if let Some(dap) = family.dap {
                assert_eq!(manifest.dap.len(), 1, "{language}");
                assert_eq!(manifest.dap[0].language, language);
                assert_eq!(manifest.dap[0].command, dap);
                assert_eq!(manifest.dap[0].args, vec!["--dap"]);
            } else {
                assert!(manifest.dap.is_empty(), "{language} has no dap section");
            }

            assert_eq!(manifest.runs.len(), 1, "{language}");
            assert_eq!(manifest.runs[0].key, language);
            assert_eq!(manifest.runs[0].label, format!("{language} run"));
            assert_eq!(manifest.runs[0].command, family.run);
            assert_eq!(manifest.runs[0].requires, vec!["toolchain"]);

            assert_eq!(manifest.templates.len(), 1, "{language}");
            assert_eq!(manifest.templates[0].key, format!("{language}_app"));
            assert_eq!(manifest.templates[0].label, format!("{language} app"));
            assert_eq!(manifest.templates[0].command, family.template);

            let expected: Vec<(String, String)> = family
                .filetypes
                .iter()
                .map(|(extension, language_id)| (extension.to_string(), language_id.to_string()))
                .collect();
            assert_eq!(manifest.filetypes, expected, "{language}");

            let written = to_text(&manifest);
            assert_eq!(
                parse(&written).unwrap_or_else(|error| panic!("{language} round trip: {error}")),
                manifest,
                "{language} must round-trip through to_text/parse"
            );
        }
    }

    #[test]
    fn dotted_language_keys_are_kept_whole() {
        let text = "id = \"p\"\napi = 1\n[contributes.lsp.kotlin.script]\ncommand = \"kotlin-language-server\"\n[contributes.lsp.typescript.react]\ncommand = \"typescript-language-server\"\nargs = [\"--stdio\"]\n[contributes.dap.kotlin.script]\ncommand = \"kotlin-debug\"\n[contributes.run.kotlin.script]\ncommand = \"kotlinc -script {file}\"\n[contributes.templates.kotlin.script_app]\ncommand = \"kotlinc {name}.kts\"\n";
        let manifest = parse(text).expect("dotted language keys parse");
        assert_eq!(manifest.lsp.len(), 2);
        assert_eq!(manifest.lsp[0].language, "kotlin.script");
        assert_eq!(manifest.lsp[1].language, "typescript.react");
        assert_eq!(manifest.dap[0].language, "kotlin.script");
        assert_eq!(manifest.runs[0].key, "kotlin.script");
        assert_eq!(manifest.templates[0].key, "kotlin.script_app");
        assert_eq!(
            parse(&to_text(&manifest)).expect("written manifest parses"),
            manifest
        );
    }

    #[test]
    fn dap_for_a_non_dart_language_parses_like_dart() {
        let dart = parse(
            "id = \"p\"\napi = 1\n[contributes.dap.dart]\ncommand = \"flutter\"\nargs = [\"debug-adapter\"]\n",
        )
        .expect("dart dap parses");
        let go = parse(
            "id = \"p\"\napi = 1\n[contributes.dap.go]\ncommand = \"dlv\"\nargs = [\"dap\"]\n",
        )
        .expect("go dap parses");

        for manifest in [&dart, &go] {
            assert_eq!(manifest.dap.len(), 1);
            assert!(!manifest.dap[0].command.is_empty());
            assert_eq!(manifest.dap[0].args.len(), 1);
            assert_eq!(
                parse(&to_text(manifest)).expect("written manifest parses"),
                *manifest
            );
        }
        assert_eq!(go.dap[0].language, "go");
        assert_eq!(go.dap[0].command, "dlv");
        assert_eq!(go.dap[0].args, vec!["dap"]);
    }

    #[test]
    fn unknown_contribution_sections_are_ignored_for_any_language() {
        let text = "id = \"p\"\napi = 1\n[contributes.snippets.go]\ncommand = \"snippet\"\n[contributes.formatters.python]\ncommand = \"black\"\n[contributes.lsp.go]\ncommand = \"gopls\"\n[contributes.filetypes]\ngo = \"go\"\n";
        let manifest = parse(text).expect("unknown contribution sections are skipped");
        assert_eq!(manifest.lsp.len(), 1);
        assert_eq!(manifest.lsp[0].language, "go");
        assert_eq!(manifest.lsp[0].command, "gopls");
        assert!(manifest.dap.is_empty());
        assert!(manifest.runs.is_empty());
        assert!(manifest.templates.is_empty());
        assert_eq!(
            manifest.filetypes,
            vec![("go".to_string(), "go".to_string())]
        );
        assert_eq!(
            parse(&to_text(&manifest)).expect("written manifest parses"),
            manifest
        );
    }

    #[test]
    fn settings_contributions_parse_and_round_trip() {
        let text = "id = \"p\"\napi = 1\n\
             [contributes.settings.theme]\nlabel = \"Theme\"\ntype = \"choice\"\n\
             default = \"dark\"\noptions = [\"light\", \"dark\"]\n\
             [contributes.settings.verbose]\ntype = \"bool\"\ndefault = \"false\"\n\
             [contributes.settings.port]\ntype = \"number\"\ndefault = \"9100\"\n\
             [contributes.settings.extra]\ntype = \"string\"\n";
        let manifest = parse(text).expect("settings parse");
        assert_eq!(manifest.settings.len(), 4);
        assert_eq!(manifest.settings[0].key, "theme");
        assert_eq!(manifest.settings[0].label, "Theme");
        assert_eq!(manifest.settings[0].kind, SettingKind::Choice);
        assert_eq!(manifest.settings[0].default, "dark");
        assert_eq!(manifest.settings[0].options, vec!["light", "dark"]);
        assert_eq!(manifest.settings[1].kind, SettingKind::Bool);
        assert_eq!(manifest.settings[1].default, "false");
        assert_eq!(manifest.settings[2].kind, SettingKind::Number);
        assert_eq!(manifest.settings[3].kind, SettingKind::String);
        assert!(manifest.settings[3].default.is_empty());
        assert_eq!(
            parse(&to_text(&manifest)).expect("written manifest parses"),
            manifest
        );
        assert!(
            summary(&manifest).ends_with(", 4 setting"),
            "{}",
            summary(&manifest)
        );
    }

    #[test]
    fn settings_reject_unknown_types_and_choice_without_options() {
        let error = parse("id = \"p\"\napi = 1\n[contributes.settings.x]\ntype = \"banana\"\n")
            .expect_err("an unknown setting type is an error");
        assert!(error.contains("unknown setting type `banana`"), "{error}");

        let error = parse("id = \"p\"\napi = 1\n[contributes.settings.x]\ntype = \"choice\"\n")
            .expect_err("a choice without options is an error");
        assert!(error.contains("no `options`"), "{error}");
    }

    #[test]
    fn grammar_contributions_parse_and_round_trip() {
        let text = "id = \"p\"\napi = 1\n\
             [contributes.grammars.glorn]\n\
             keywords = [\"wibble\", \"zap\"]\ncomment = \"slash\"\n\
             [contributes.grammars.hlog]\n\
             keywords = [\"wibble\"]\ncomment = \"hash\"\n\
             [contributes.grammars.dlog]\n\
             keywords = []\ncomment = \"dash\"\n";
        let manifest = parse(text).expect("grammars parse");
        assert_eq!(manifest.grammars.len(), 3);
        assert_eq!(manifest.grammars[0].language, "glorn");
        assert_eq!(manifest.grammars[0].keywords, vec!["wibble", "zap"]);
        assert_eq!(manifest.grammars[0].comment, GrammarCommentStyle::Slash);
        assert_eq!(manifest.grammars[1].comment, GrammarCommentStyle::Hash);
        assert_eq!(manifest.grammars[2].comment, GrammarCommentStyle::Dash);
        assert_eq!(manifest.grammars[0].comment.code(), 0);
        assert_eq!(manifest.grammars[1].comment.code(), 1);
        assert_eq!(manifest.grammars[2].comment.code(), 2);
        assert_eq!(
            parse(&to_text(&manifest)).expect("written manifest parses"),
            manifest
        );
    }

    #[test]
    fn grammar_contributions_reject_unknown_comment_styles() {
        let error = parse(
            "id = \"p\"\napi = 1\n[contributes.grammars.x]\nkeywords = [\"a\"]\ncomment = \"semi\"\n",
        )
        .expect_err("an unknown comment style is an error");
        assert!(
            error.contains("unknown grammar comment style `semi`"),
            "{error}"
        );
    }

    #[test]
    fn unknown_setting_fields_are_ignored() {
        let text = "id = \"p\"\napi = 1\n\
             [contributes.settings.verbose]\ntype = \"bool\"\nmin = 0\nmax = 10\n";
        let manifest = parse(text).expect("unknown setting fields are skipped");
        assert_eq!(manifest.settings.len(), 1);
        assert_eq!(manifest.settings[0].kind, SettingKind::Bool);
        assert_eq!(
            parse(&to_text(&manifest)).expect("written manifest parses"),
            manifest
        );
    }
}
