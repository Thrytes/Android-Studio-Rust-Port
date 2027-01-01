//! Native language linters & formatters:
//! `luacheck`, `stylua`, `solhint`, `chktex`, `statix`, and `protolint`.

use std::collections::HashSet;
use std::fs;
use std::path::Path;

use crate::util::{self, Finding, Severity, ToolArgs, ToolReport};

fn is_lua(p: &Path) -> bool {
    matches!(util::ext_lower(p).as_str(), "lua" | "luau")
}
fn is_sol(p: &Path) -> bool {
    util::ext_lower(p) == "sol"
}
fn is_tex(p: &Path) -> bool {
    matches!(util::ext_lower(p).as_str(), "tex" | "ltx" | "sty")
}
fn is_nix(p: &Path) -> bool {
    util::ext_lower(p) == "nix"
}
fn is_proto(p: &Path) -> bool {
    util::ext_lower(p) == "proto"
}

fn is_pascal_case(s: &str) -> bool {
    let mut chars = s.chars();
    let Some(first) = chars.next() else { return false };
    first.is_ascii_uppercase() && !s.contains('_')
}

fn is_snake_case(s: &str) -> bool {
    !s.is_empty()
        && s.chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
}

fn is_upper_snake(s: &str) -> bool {
    !s.is_empty()
        && s.chars()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
}

/// Native `luacheck`.
pub fn run_luacheck(args: &ToolArgs) -> Result<ToolReport, String> {
    let root = args.root();
    let max_len = args.max_line_length.unwrap_or(120);
    let mut report = ToolReport::new("luacheck", 1);

    for path in util::collect_files(&args.paths, is_lua) {
        let Some(content) = util::read_text_file(&path)? else { continue };
        report.files_scanned += 1;
        let rel = util::display_rel(&path, root);
        let mut locals: Vec<(String, usize)> = Vec::new();
        let mut block_depth = 0i32;

        for (idx, raw) in content.split('\n').enumerate() {
            let line_no = idx + 1;
            let line = raw.strip_suffix('\r').unwrap_or(raw);
            let code = line.split("--").next().unwrap_or(line);
            let trimmed = code.trim();

            if line.ends_with(' ') || line.ends_with('\t') {
                report.findings.push(Finding::new(
                    "luacheck",
                    "W611",
                    Severity::Warning,
                    &rel,
                    line_no,
                    line.trim_end().chars().count() + 1,
                    "line contains trailing whitespace",
                ));
            }
            if max_len > 0 && line.chars().count() > max_len {
                report.findings.push(Finding::new(
                    "luacheck",
                    "W631",
                    Severity::Warning,
                    &rel,
                    line_no,
                    max_len + 1,
                    format!("line is too long ({} > {max_len})", line.chars().count()),
                ));
            }
            if let Some(rest) = trimmed.strip_prefix("local ") {
                if !rest.starts_with("function ") {
                    if let Some((lhs, _)) = rest.split_once('=') {
                        let name = lhs.trim();
                        if !name.is_empty()
                            && !name.starts_with('_')
                            && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
                        {
                            locals.push((name.to_string(), line_no));
                        }
                    }
                }
            }
            for word in trimmed.split(|c: char| !c.is_ascii_alphanumeric() && c != '_') {
                match word {
                    "function" | "if" | "for" | "while" | "repeat" => block_depth += 1,
                    "end" | "until" => block_depth -= 1,
                    _ => {}
                }
            }
        }
        if block_depth != 0 {
            report.findings.push(Finding::new(
                "luacheck",
                "E011",
                Severity::Error,
                &rel,
                content.lines().count().max(1),
                1,
                format!("unbalanced Lua block keywords (depth {block_depth})"),
            ));
        }
        for (name, line_no) in locals {
            let count = content.matches(&name).count();
            if count <= 1 {
                report.findings.push(Finding::new(
                    "luacheck",
                    "W211",
                    Severity::Warning,
                    &rel,
                    line_no,
                    1,
                    format!("unused variable '{name}'"),
                ));
            }
        }
    }
    report.sort_findings();
    Ok(report)
}

/// Native `stylua` (block-indentation & whitespace formatter).
pub fn run_stylua(args: &ToolArgs) -> Result<ToolReport, String> {
    let root = args.root();
    let check = args.check_only || !args.fix;
    let mut report = ToolReport::new("stylua", 1);

    for path in util::collect_files(&args.paths, is_lua) {
        let Some(content) = util::read_text_file(&path)? else { continue };
        report.files_scanned += 1;
        let mut out = String::with_capacity(content.len());
        let mut depth = 0i32;

        for raw in content.lines() {
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                out.push('\n');
                continue;
            }
            let first = trimmed.split_whitespace().next().unwrap_or("");
            if matches!(first, "end" | "until" | "else" | "elseif") {
                depth = (depth - 1).max(0);
            }
            out.push_str(&"  ".repeat(depth as usize));
            out.push_str(trimmed);
            out.push('\n');

            let code = trimmed.split("--").next().unwrap_or(trimmed).trim();
            let opens = (code.starts_with("function ")
                || code.starts_with("local function ")
                || code.ends_with(" then")
                || code.ends_with(" do")
                || code == "else"
                || code == "repeat")
                && !code.ends_with(" end");
            if opens {
                depth += 1;
            }
        }
        if out != content {
            let rel = util::display_rel(&path, root);
            if check {
                report.findings.push(Finding::new(
                    "stylua",
                    "formatting",
                    Severity::Error,
                    &rel,
                    1,
                    1,
                    "Diff in file (would be reformatted by stylua)",
                ));
            } else {
                fs::write(&path, out).map_err(|e| format!("{}: {e}", path.display()))?;
                report.files_modified += 1;
            }
        }
    }
    report.sort_findings();
    Ok(report)
}

/// Native `solhint`.
pub fn run_solhint(args: &ToolArgs) -> Result<ToolReport, String> {
    let root = args.root();
    let max_len = args.max_line_length.unwrap_or(120);
    let mut report = ToolReport::new("solhint", 1);

    for path in util::collect_files(&args.paths, is_sol) {
        let Some(content) = util::read_text_file(&path)? else { continue };
        report.files_scanned += 1;
        let rel = util::display_rel(&path, root);

        if !content.contains("pragma solidity") {
            report.findings.push(Finding::new(
                "solhint",
                "compiler-version",
                Severity::Warning,
                &rel,
                1,
                1,
                "Missing 'pragma solidity' declaration",
            ));
        }
        for (idx, line) in content.lines().enumerate() {
            let line_no = idx + 1;
            let trimmed = line.split("//").next().unwrap_or(line).trim();
            if line.chars().count() > max_len {
                report.findings.push(Finding::new(
                    "solhint",
                    "max-line-length",
                    Severity::Warning,
                    &rel,
                    line_no,
                    max_len + 1,
                    format!("Line length must be no more than {max_len}"),
                ));
            }
            if trimmed.contains("tx.origin") {
                report.findings.push(Finding::new(
                    "solhint",
                    "avoid-tx-origin",
                    Severity::Warning,
                    &rel,
                    line_no,
                    1,
                    "Avoid using tx.origin for authorization",
                ));
            }
            if trimmed.contains("selfdestruct(") || trimmed.contains("suicide(") {
                report.findings.push(Finding::new(
                    "solhint",
                    "avoid-suicide",
                    Severity::Error,
                    &rel,
                    line_no,
                    1,
                    "Avoid deprecated selfdestruct/suicide",
                ));
            }
            if trimmed.contains(".call(") || trimmed.contains(".delegatecall(") {
                report.findings.push(Finding::new(
                    "solhint",
                    "avoid-low-level-calls",
                    Severity::Warning,
                    &rel,
                    line_no,
                    1,
                    "Avoid low-level calls",
                ));
            }
            if trimmed.starts_with("pragma solidity ^") || trimmed.starts_with("pragma solidity >=") {
                report.findings.push(Finding::new(
                    "solhint",
                    "compiler-version",
                    Severity::Warning,
                    &rel,
                    line_no,
                    1,
                    "Floating pragma detected; consider pinning compiler version",
                ));
            }
            if trimmed.starts_with("function ")
                && !trimmed.contains("public")
                && !trimmed.contains("private")
                && !trimmed.contains("internal")
                && !trimmed.contains("external")
            {
                report.findings.push(Finding::new(
                    "solhint",
                    "func-visibility",
                    Severity::Warning,
                    &rel,
                    line_no,
                    1,
                    "Explicitly mark visibility in function",
                ));
            }
        }
    }
    report.sort_findings();
    Ok(report)
}

/// Native `chktex`.
pub fn run_chktex(args: &ToolArgs) -> Result<ToolReport, String> {
    let root = args.root();
    let mut report = ToolReport::new("chktex", 1);

    for path in util::collect_files(&args.paths, is_tex) {
        let Some(content) = util::read_text_file(&path)? else { continue };
        report.files_scanned += 1;
        let rel = util::display_rel(&path, root);
        let mut envs: Vec<(String, usize)> = Vec::new();
        let mut brace_depth = 0i32;

        for (idx, line) in content.lines().enumerate() {
            let line_no = idx + 1;
            let code = line.split('%').next().unwrap_or(line);
            if code.contains("...") {
                report.findings.push(Finding::new(
                    "chktex",
                    "W11",
                    Severity::Info,
                    &rel,
                    line_no,
                    code.find("...").unwrap_or(0) + 1,
                    "Use \\ldots or \\cdots instead of '...'",
                ));
            }
            if code.contains(" \\ref{") || code.contains(" \\cite{") {
                report.findings.push(Finding::new(
                    "chktex",
                    "W2",
                    Severity::Warning,
                    &rel,
                    line_no,
                    1,
                    "Non-breaking space (~) should probably be used before \\ref/\\cite",
                ));
            }
            if code.contains('"') {
                report.findings.push(Finding::new(
                    "chktex",
                    "W18",
                    Severity::Info,
                    &rel,
                    line_no,
                    code.find('"').unwrap_or(0) + 1,
                    "Use ``...'' instead of straight double quotes",
                ));
            }
            if let Some(rest) = code.split("\\begin{").nth(1) {
                if let Some((env, _)) = rest.split_once('}') {
                    envs.push((env.to_string(), line_no));
                }
            }
            if let Some(rest) = code.split("\\end{").nth(1) {
                if let Some((env, _)) = rest.split_once('}') {
                    match envs.pop() {
                        Some((open, _)) if open == env => {}
                        Some((open, open_line)) => {
                            report.findings.push(Finding::new(
                                "chktex",
                                "E15",
                                Severity::Error,
                                &rel,
                                line_no,
                                1,
                                format!("\\end{{{env}}} does not match \\begin{{{open}}} on line {open_line}"),
                            ));
                        }
                        None => {
                            report.findings.push(Finding::new(
                                "chktex",
                                "E15",
                                Severity::Error,
                                &rel,
                                line_no,
                                1,
                                format!("unexpected \\end{{{env}}}"),
                            ));
                        }
                    }
                }
            }
            let dollars = code.matches('$').count() - code.matches("\\$").count();
            if dollars % 2 != 0 {
                report.findings.push(Finding::new(
                    "chktex",
                    "E9",
                    Severity::Warning,
                    &rel,
                    line_no,
                    1,
                    "unmatched '$' math delimiter on line",
                ));
            }
            for ch in code.bytes() {
                if ch == b'{' {
                    brace_depth += 1;
                } else if ch == b'}' {
                    brace_depth -= 1;
                }
            }
        }
        for (env, line_no) in envs {
            report.findings.push(Finding::new(
                "chktex",
                "E15",
                Severity::Error,
                &rel,
                line_no,
                1,
                format!("unclosed \\begin{{{env}}}"),
            ));
        }
        if brace_depth != 0 {
            report.findings.push(Finding::new(
                "chktex",
                "E17",
                Severity::Error,
                &rel,
                content.lines().count().max(1),
                1,
                format!("unbalanced braces (delta {brace_depth})"),
            ));
        }
    }
    report.sort_findings();
    Ok(report)
}

/// Native `statix` Nix anti-pattern linter.
pub fn run_statix(args: &ToolArgs) -> Result<ToolReport, String> {
    let root = args.root();
    let mut report = ToolReport::new("statix", 1);

    for path in util::collect_files(&args.paths, is_nix) {
        let Some(content) = util::read_text_file(&path)? else { continue };
        report.files_scanned += 1;
        let rel = util::display_rel(&path, root);
        let mut depth = 0i32;

        for (idx, line) in content.lines().enumerate() {
            let line_no = idx + 1;
            let code = line.split('#').next().unwrap_or(line).trim();
            if code.starts_with("with ") && code.contains(';') {
                report.findings.push(Finding::new(
                    "statix",
                    "W02",
                    Severity::Warning,
                    &rel,
                    line_no,
                    1,
                    "Avoid 'with' expression; prefer explicit attribute access or inherit",
                ));
            }
            if code.contains("then true else false") || code.contains("then false else true") {
                report.findings.push(Finding::new(
                    "statix",
                    "W01",
                    Severity::Warning,
                    &rel,
                    line_no,
                    1,
                    "Unnecessary bool literal in if-then-else expression",
                ));
            }
            if code == "inherit;" {
                report.findings.push(Finding::new(
                    "statix",
                    "W05",
                    Severity::Warning,
                    &rel,
                    line_no,
                    1,
                    "Empty inherit statement",
                ));
            }
            if code.contains("rec {") {
                report.findings.push(Finding::new(
                    "statix",
                    "W19",
                    Severity::Info,
                    &rel,
                    line_no,
                    1,
                    "Consider replacing 'rec { ... }' with 'let ... in' to avoid shadowing",
                ));
            }
            for ch in code.bytes() {
                if ch == b'{' {
                    depth += 1;
                } else if ch == b'}' {
                    depth -= 1;
                }
            }
        }
        if depth != 0 {
            report.findings.push(Finding::new(
                "statix",
                "E01",
                Severity::Error,
                &rel,
                content.lines().count().max(1),
                1,
                format!("unbalanced braces in Nix file (delta {depth})"),
            ));
        }
    }
    report.sort_findings();
    Ok(report)
}

/// Native `protolint`.
pub fn run_protolint(args: &ToolArgs) -> Result<ToolReport, String> {
    let root = args.root();
    let max_len = args.max_line_length.unwrap_or(100);
    let mut report = ToolReport::new("protolint", 1);

    for path in util::collect_files(&args.paths, is_proto) {
        let Some(content) = util::read_text_file(&path)? else { continue };
        report.files_scanned += 1;
        let rel = util::display_rel(&path, root);
        let mut has_syntax = false;
        let mut in_enum = false;
        let mut seen_messages = HashSet::new();

        for (idx, line) in content.lines().enumerate() {
            let line_no = idx + 1;
            let code = line.split("//").next().unwrap_or(line).trim();
            if line.chars().count() > max_len {
                report.findings.push(Finding::new(
                    "protolint",
                    "MAX_LINE_LENGTH",
                    Severity::Warning,
                    &rel,
                    line_no,
                    max_len + 1,
                    format!("line length {} exceeds {max_len}", line.chars().count()),
                ));
            }
            if line.contains('\t') {
                report.findings.push(Finding::new(
                    "protolint",
                    "INDENT",
                    Severity::Warning,
                    &rel,
                    line_no,
                    1,
                    "Found tab character; use spaces for indentation",
                ));
            }
            if code.starts_with("syntax =") {
                has_syntax = true;
            } else if let Some(rest) = code.strip_prefix("package ") {
                let pkg = rest.trim_end_matches(';').trim();
                if pkg != pkg.to_ascii_lowercase() {
                    report.findings.push(Finding::new(
                        "protolint",
                        "PACKAGE_NAME_LOWER_CASE",
                        Severity::Warning,
                        &rel,
                        line_no,
                        1,
                        format!("package name '{pkg}' should be lowercase"),
                    ));
                }
            } else if let Some(rest) = code.strip_prefix("message ") {
                let name = rest.split(['{', ' ']).next().unwrap_or("");
                if !is_pascal_case(name) {
                    report.findings.push(Finding::new(
                        "protolint",
                        "MESSAGE_NAMES_UPPER_CAMEL_CASE",
                        Severity::Warning,
                        &rel,
                        line_no,
                        1,
                        format!("message name '{name}' must be PascalCase"),
                    ));
                }
                if !seen_messages.insert(name.to_string()) {
                    report.findings.push(Finding::new(
                        "protolint",
                        "DUPLICATE_MESSAGE",
                        Severity::Error,
                        &rel,
                        line_no,
                        1,
                        format!("duplicate message '{name}'"),
                    ));
                }
            } else if let Some(rest) = code.strip_prefix("enum ") {
                let name = rest.split(['{', ' ']).next().unwrap_or("");
                if !is_pascal_case(name) {
                    report.findings.push(Finding::new(
                        "protolint",
                        "ENUM_NAMES_UPPER_CAMEL_CASE",
                        Severity::Warning,
                        &rel,
                        line_no,
                        1,
                        format!("enum name '{name}' must be PascalCase"),
                    ));
                }
                in_enum = true;
            } else if code == "}" {
                in_enum = false;
            } else if in_enum && code.contains('=') {
                let val_name = code.split('=').next().unwrap_or("").trim();
                if !is_upper_snake(val_name) {
                    report.findings.push(Finding::new(
                        "protolint",
                        "ENUM_FIELD_NAMES_UPPER_SNAKE_CASE",
                        Severity::Warning,
                        &rel,
                        line_no,
                        1,
                        format!("enum field '{val_name}' must be UPPER_SNAKE_CASE"),
                    ));
                }
            } else if !in_enum && code.contains('=') && code.ends_with(';') {
                if let Some((lhs, _)) = code.split_once('=') {
                    let field = lhs.split_whitespace().last().unwrap_or("");
                    if !field.is_empty() && !is_snake_case(field) {
                        report.findings.push(Finding::new(
                            "protolint",
                            "FIELD_NAMES_LOWER_SNAKE_CASE",
                            Severity::Warning,
                            &rel,
                            line_no,
                            1,
                            format!("field name '{field}' must be snake_case"),
                        ));
                    }
                }
            }
        }
        if !has_syntax {
            report.findings.push(Finding::new(
                "protolint",
                "SYNTAX_DECLARATION",
                Severity::Warning,
                &rel,
                1,
                1,
                "Missing 'syntax = \"proto3\";' declaration",
            ));
        }
    }
    report.sort_findings();
    Ok(report)
}
