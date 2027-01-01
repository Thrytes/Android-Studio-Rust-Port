//! Native Python tools: `pycodestyle`, `pyflakes`, `flake8`, `pydocstyle`,
//! `interrogate`, `radon`, `xenon`, `bandit`, `isort`, and `autoflake`.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::Path;

use crate::util::{self, Finding, Severity, ToolArgs, ToolReport};

const PY_STDLIB: &[&str] = &[
    "abc", "argparse", "ast", "asyncio", "base64", "collections", "contextlib", "copy", "csv",
    "dataclasses", "datetime", "decimal", "enum", "functools", "glob", "hashlib", "heapq", "http",
    "io", "itertools", "json", "logging", "math", "os", "pathlib", "pickle", "platform", "queue",
    "random", "re", "shutil", "signal", "socket", "sqlite3", "ssl", "stat", "string", "subprocess",
    "sys", "tempfile", "textwrap", "threading", "time", "traceback", "types", "typing", "unittest",
    "urllib", "uuid", "warnings", "xml", "zipfile",
];

fn is_python(path: &Path) -> bool {
    matches!(util::ext_lower(path).as_str(), "py" | "pyi")
}

fn indent_of(line: &str) -> usize {
    line.bytes().take_while(|&b| b == b' ').count()
}

fn is_ident_char(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

fn extract_def_or_class(trimmed: &str) -> Option<(&'static str, String)> {
    let (kind, rest) = if let Some(r) = trimmed.strip_prefix("async def ") {
        ("function", r)
    } else if let Some(r) = trimmed.strip_prefix("def ") {
        ("function", r)
    } else if let Some(r) = trimmed.strip_prefix("class ") {
        ("class", r)
    } else {
        return None;
    };
    let name: String = rest
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
        .collect();
    if name.is_empty() {
        None
    } else {
        Some((kind, name))
    }
}

fn has_docstring_after(lines: &[&str], def_idx: usize) -> bool {
    let mut i = def_idx + 1;
    // Skip multi-line signature ending with ':'.
    if !lines[def_idx].trim_end().ends_with(':') {
        while i < lines.len() {
            let t = lines[i].trim();
            if t.ends_with(':') {
                i += 1;
                break;
            }
            i += 1;
        }
    }
    while i < lines.len() {
        let t = lines[i].trim();
        if t.is_empty() || t.starts_with('#') {
            i += 1;
            continue;
        }
        return t.starts_with("\"\"\"")
            || t.starts_with("'''")
            || t.starts_with("r\"\"\"")
            || t.starts_with("r'''");
    }
    false
}

/// Strip comments outside string literals on a single Python line.
fn strip_py_comment(line: &str) -> &str {
    let bytes = line.as_bytes();
    let mut quote: Option<u8> = None;
    let mut i = 0usize;
    while i < bytes.len() {
        match quote {
            Some(q) => {
                if bytes[i] == b'\\' {
                    i += 2;
                    continue;
                }
                if bytes[i] == q {
                    quote = None;
                }
            }
            None => match bytes[i] {
                b'"' | b'\'' => quote = Some(bytes[i]),
                b'#' => return &line[..i],
                _ => {}
            },
        }
        i += 1;
    }
    line
}

fn check_pycodestyle_text(
    tool: &str,
    text: &str,
    file: &str,
    max_len: usize,
    out: &mut Vec<Finding>,
) {
    let lines: Vec<&str> = text.split('\n').collect();
    let mut blank_run = 0usize;

    for (idx, raw) in lines.iter().enumerate() {
        let line_no = idx + 1;
        let line = raw.strip_suffix('\r').unwrap_or(raw);
        let trimmed = line.trim();

        if trimmed.is_empty() {
            blank_run += 1;
            if !line.is_empty() {
                out.push(Finding::new(
                    tool,
                    "W293",
                    Severity::Warning,
                    file,
                    line_no,
                    1,
                    "blank line contains whitespace",
                ));
            }
            if blank_run > 2 {
                out.push(Finding::new(
                    tool,
                    "E303",
                    Severity::Warning,
                    file,
                    line_no,
                    1,
                    format!("too many blank lines ({blank_run})"),
                ));
            }
            continue;
        }

        if line.ends_with(' ') || line.ends_with('\t') {
            out.push(Finding::new(
                tool,
                "W291",
                Severity::Warning,
                file,
                line_no,
                line.trim_end().chars().count() + 1,
                "trailing whitespace",
            ));
        }
        if line.starts_with('\t') || line[..line.bytes().take_while(|&b| b == b' ' || b == b'\t').count()].contains('\t') {
            out.push(Finding::new(
                tool,
                "W191",
                Severity::Warning,
                file,
                line_no,
                1,
                "indentation contains tabs",
            ));
        }
        if max_len > 0 && line.chars().count() > max_len {
            out.push(Finding::new(
                tool,
                "E501",
                Severity::Warning,
                file,
                line_no,
                max_len + 1,
                format!("line too long ({} > {max_len} characters)", line.chars().count()),
            ));
        }

        // Top-level def/class blank lines (E302).
        if indent_of(line) == 0 && extract_def_or_class(trimmed).is_some() && idx > 0 && blank_run < 2 {
            // Skip if preceded directly by decorator or import header at line 1.
            let prev = lines[idx - 1].trim();
            if !prev.starts_with('@') {
                out.push(Finding::new(
                    tool,
                    "E302",
                    Severity::Warning,
                    file,
                    line_no,
                    1,
                    format!("expected 2 blank lines, found {blank_run}"),
                ));
            }
        }
        blank_run = 0;

        let code = strip_py_comment(line);
        if code.contains(", ") || !code.contains(',') {
            // Check missing space after comma.
        }
        let bytes = code.as_bytes();
        let mut quote: Option<u8> = None;
        for i in 0..bytes.len() {
            match quote {
                Some(q) => {
                    if bytes[i] == q && (i == 0 || bytes[i - 1] != b'\\') {
                        quote = None;
                    }
                }
                None => match bytes[i] {
                    b'"' | b'\'' => quote = Some(bytes[i]),
                    b',' if i + 1 < bytes.len()
                        && !bytes[i + 1].is_ascii_whitespace()
                        && !matches!(bytes[i + 1], b')' | b']' | b'}') =>
                    {
                        out.push(Finding::new(
                            tool,
                            "E231",
                            Severity::Warning,
                            file,
                            line_no,
                            i + 2,
                            "missing whitespace after ','",
                        ));
                        break;
                    }
                    _ => {}
                },
            }
        }
    }

    if !text.is_empty() && !text.ends_with('\n') {
        out.push(Finding::new(
            tool,
            "W292",
            Severity::Warning,
            file,
            lines.len().max(1),
            1,
            "no newline at end of file",
        ));
    } else if text.ends_with("\n\n") || text.ends_with("\r\n\r\n") {
        out.push(Finding::new(
            tool,
            "W391",
            Severity::Warning,
            file,
            lines.len().max(1),
            1,
            "blank line at end of file",
        ));
    }
}

/// Parse single-line `import a [as b]` and `from m import a [as b], c`.
/// Returns `(line_idx, imported_names)`.
fn parse_import_line(trimmed: &str) -> Option<Vec<String>> {
    if let Some(rest) = trimmed.strip_prefix("import ") {
        let mut names = Vec::new();
        for part in rest.split(',') {
            let item = part.trim();
            if item.is_empty() {
                continue;
            }
            if let Some((_, alias)) = item.split_once(" as ") {
                names.push(alias.trim().to_string());
            } else {
                let first = item.split('.').next().unwrap_or(item).trim();
                names.push(first.to_string());
            }
        }
        return Some(names);
    }
    if let Some(rest) = trimmed.strip_prefix("from ") {
        let (_, what) = rest.split_once(" import ")?;
        if what.trim() == "*" || what.trim().starts_with('(') {
            return None;
        }
        let mut names = Vec::new();
        for part in what.split(',') {
            let item = part.trim();
            if item.is_empty() {
                continue;
            }
            if let Some((_, alias)) = item.split_once(" as ") {
                names.push(alias.trim().to_string());
            } else {
                names.push(item.to_string());
            }
        }
        return Some(names);
    }
    None
}

fn count_word_occurrences(text: &str, name: &str) -> usize {
    let mut count = 0usize;
    let bytes = text.as_bytes();
    let nbytes = name.as_bytes();
    let mut from = 0usize;
    while let Some(rel) = text[from..].find(name) {
        let start = from + rel;
        let end = start + nbytes.len();
        let left_ok = start == 0 || !is_ident_char(bytes[start - 1]);
        let right_ok = end == bytes.len() || !is_ident_char(bytes[end]);
        if left_ok && right_ok {
            count += 1;
        }
        from = end;
    }
    count
}

fn check_pyflakes_text(tool: &str, text: &str, file: &str, out: &mut Vec<Finding>) -> Vec<usize> {
    let mut unused_import_lines = Vec::new();
    let lines: Vec<&str> = text.lines().collect();
    let code_body: String = lines
        .iter()
        .map(|l| strip_py_comment(l))
        .collect::<Vec<_>>()
        .join("\n");

    let mut import_counts: HashMap<String, usize> = HashMap::new();
    let mut imports: Vec<(usize, String)> = Vec::new();

    for (idx, line) in lines.iter().enumerate() {
        let line_no = idx + 1;
        let trimmed = strip_py_comment(line).trim();
        if let Some(names) = parse_import_line(trimmed) {
            for name in names {
                if name.starts_with('_') {
                    continue;
                }
                *import_counts.entry(name.clone()).or_insert(0) += 1;
                imports.push((idx, name));
            }
        }
        if trimmed == "except:" {
            out.push(Finding::new(
                tool,
                "E722",
                Severity::Warning,
                file,
                line_no,
                1,
                "do not use bare 'except:'",
            ));
        }
        if (trimmed.contains("f\"") || trimmed.contains("f'"))
            && !trimmed.contains('{')
            && (trimmed.contains("f\"") || trimmed.contains("f'"))
        {
            out.push(Finding::new(
                tool,
                "F541",
                Severity::Warning,
                file,
                line_no,
                1,
                "f-string is missing placeholders",
            ));
        }
        if trimmed.starts_with("def ") && (trimmed.contains("=[]") || trimmed.contains("= []") || trimmed.contains("={}") || trimmed.contains("= {}")) {
            out.push(Finding::new(
                tool,
                "B006",
                Severity::Warning,
                file,
                line_no,
                1,
                "mutable default argument in function definition",
            ));
        }
        if trimmed.starts_with("assert (") && trimmed.contains(',') {
            out.push(Finding::new(
                tool,
                "F631",
                Severity::Warning,
                file,
                line_no,
                1,
                "assertion test is a tuple, which is always true",
            ));
        }
    }

    for (idx, name) in imports {
        let line_occ = count_word_occurrences(&code_body, &name);
        let imp_occ = import_counts.get(&name).copied().unwrap_or(1);
        if line_occ <= imp_occ {
            unused_import_lines.push(idx);
            out.push(Finding::new(
                tool,
                "F401",
                Severity::Warning,
                file,
                idx + 1,
                1,
                format!("'{name}' imported but unused"),
            ));
        }
    }
    unused_import_lines
}

pub fn run_pycodestyle(args: &ToolArgs) -> Result<ToolReport, String> {
    let root = args.root();
    let max_len = args.max_line_length.unwrap_or(79);
    let mut report = ToolReport::new("pycodestyle", 1);
    for path in util::collect_files(&args.paths, is_python) {
        let Some(content) = util::read_text_file(&path)? else { continue };
        report.files_scanned += 1;
        let rel = util::display_rel(&path, root);
        check_pycodestyle_text("pycodestyle", &content, &rel, max_len, &mut report.findings);
    }
    report.sort_findings();
    Ok(report)
}

pub fn run_pyflakes(args: &ToolArgs) -> Result<ToolReport, String> {
    let root = args.root();
    let mut report = ToolReport::new("pyflakes", 1);
    for path in util::collect_files(&args.paths, is_python) {
        let Some(content) = util::read_text_file(&path)? else { continue };
        report.files_scanned += 1;
        let rel = util::display_rel(&path, root);
        check_pyflakes_text("pyflakes", &content, &rel, &mut report.findings);
    }
    report.sort_findings();
    Ok(report)
}

pub fn run_flake8(args: &ToolArgs) -> Result<ToolReport, String> {
    let root = args.root();
    let max_len = args.max_line_length.unwrap_or(79);
    let mut report = ToolReport::new("flake8", 1);
    for path in util::collect_files(&args.paths, is_python) {
        let Some(content) = util::read_text_file(&path)? else { continue };
        report.files_scanned += 1;
        let rel = util::display_rel(&path, root);
        check_pycodestyle_text("flake8", &content, &rel, max_len, &mut report.findings);
        check_pyflakes_text("flake8", &content, &rel, &mut report.findings);
    }
    report.sort_findings();
    Ok(report)
}

pub fn run_autoflake(args: &ToolArgs) -> Result<ToolReport, String> {
    let root = args.root();
    let check = args.check_only || !args.fix;
    let mut report = ToolReport::new("autoflake", 1);
    for path in util::collect_files(&args.paths, is_python) {
        let Some(content) = util::read_text_file(&path)? else { continue };
        report.files_scanned += 1;
        let rel = util::display_rel(&path, root);
        let mut temp_findings = Vec::new();
        let unused: HashSet<usize> =
            check_pyflakes_text("autoflake", &content, &rel, &mut temp_findings)
                .into_iter()
                .collect();
        if unused.is_empty() {
            continue;
        }
        if check {
            for f in temp_findings.into_iter().filter(|f| f.rule == "F401") {
                report.findings.push(f);
            }
        } else {
            let kept: Vec<&str> = content
                .split_inclusive('\n')
                .enumerate()
                .filter(|(idx, _)| !unused.contains(idx))
                .map(|(_, line)| line)
                .collect();
            let updated = kept.concat();
            if updated != content {
                fs::write(&path, updated).map_err(|e| format!("{}: {e}", path.display()))?;
                report.files_modified += 1;
            }
        }
    }
    report.sort_findings();
    Ok(report)
}

pub fn run_pydocstyle(args: &ToolArgs) -> Result<ToolReport, String> {
    let root = args.root();
    let mut report = ToolReport::new("pydocstyle", 1);
    for path in util::collect_files(&args.paths, is_python) {
        let Some(content) = util::read_text_file(&path)? else { continue };
        report.files_scanned += 1;
        let rel = util::display_rel(&path, root);
        let lines: Vec<&str> = content.lines().collect();

        // D100: module docstring.
        let first_code = lines
            .iter()
            .find(|l| !l.trim().is_empty() && !l.trim().starts_with('#'));
        if let Some(first) = first_code {
            let t = first.trim();
            if !t.starts_with("\"\"\"") && !t.starts_with("'''") {
                report.findings.push(Finding::new(
                    "pydocstyle",
                    "D100",
                    Severity::Warning,
                    &rel,
                    1,
                    1,
                    "Missing docstring in public module",
                ));
            }
        }

        for (idx, line) in lines.iter().enumerate() {
            let trimmed = line.trim();
            let Some((kind, name)) = extract_def_or_class(trimmed) else { continue };
            if name.starts_with('_') {
                continue;
            }
            if !has_docstring_after(&lines, idx) {
                let code = if kind == "class" {
                    "D101"
                } else if indent_of(line) > 0 {
                    "D102"
                } else {
                    "D103"
                };
                report.findings.push(Finding::new(
                    "pydocstyle",
                    code,
                    Severity::Warning,
                    &rel,
                    idx + 1,
                    1,
                    format!("Missing docstring in public {kind} '{name}'"),
                ));
            }
        }
    }
    report.sort_findings();
    Ok(report)
}

pub fn run_interrogate(args: &ToolArgs) -> Result<ToolReport, String> {
    let root = args.root();
    let threshold = 80.0f64;
    let mut report = ToolReport::new("interrogate", 1);
    let mut total = 0usize;
    let mut covered = 0usize;

    for path in util::collect_files(&args.paths, is_python) {
        let Some(content) = util::read_text_file(&path)? else { continue };
        report.files_scanned += 1;
        let rel = util::display_rel(&path, root);
        let lines: Vec<&str> = content.lines().collect();
        for (idx, line) in lines.iter().enumerate() {
            let Some((kind, name)) = extract_def_or_class(line.trim()) else { continue };
            if name.starts_with('_') {
                continue;
            }
            total += 1;
            if has_docstring_after(&lines, idx) {
                covered += 1;
            } else {
                report.findings.push(Finding::new(
                    "interrogate",
                    "missing-docstring",
                    Severity::Info,
                    &rel,
                    idx + 1,
                    1,
                    format!("undocumented {kind} '{name}'"),
                ));
            }
        }
    }
    let pct = if total == 0 {
        100.0
    } else {
        (covered as f64 / total as f64) * 100.0
    };
    if pct >= threshold {
        report.findings.clear();
    }
    report.skipped.push(format!(
        "docstring coverage: {covered}/{total} ({pct:.1}%, threshold {threshold:.0}%)"
    ));
    report.sort_findings();
    Ok(report)
}

fn complexity_grade(cc: usize) -> char {
    match cc {
        0..=5 => 'A',
        6..=10 => 'B',
        11..=20 => 'C',
        21..=30 => 'D',
        31..=40 => 'E',
        _ => 'F',
    }
}

fn analyze_complexity(text: &str) -> Vec<(String, usize, usize, char)> {
    let lines: Vec<&str> = text.lines().collect();
    let mut out = Vec::new();
    for (idx, line) in lines.iter().enumerate() {
        let trimmed = line.trim();
        let Some(("function", name)) = extract_def_or_class(trimmed) else {
            continue;
        };
        let base_indent = indent_of(line);
        let mut cc = 1usize;
        for body_line in &lines[idx + 1..] {
            let bt = strip_py_comment(body_line).trim();
            if bt.is_empty() {
                continue;
            }
            if indent_of(body_line) <= base_indent {
                break;
            }
            for kw in ["if ", "elif ", "for ", "while ", "except", " and ", " or "] {
                if bt.starts_with(kw.trim_start()) || bt.contains(kw) {
                    cc += 1;
                }
            }
        }
        out.push((name, idx + 1, cc, complexity_grade(cc)));
    }
    out
}

pub fn run_radon(args: &ToolArgs) -> Result<ToolReport, String> {
    let root = args.root();
    let mut report = ToolReport::new("radon", 0);
    for path in util::collect_files(&args.paths, is_python) {
        let Some(content) = util::read_text_file(&path)? else { continue };
        report.files_scanned += 1;
        let rel = util::display_rel(&path, root);
        for (name, line, cc, grade) in analyze_complexity(&content) {
            report.findings.push(Finding::new(
                "radon",
                &format!("CC-{grade}"),
                if cc > 10 { Severity::Warning } else { Severity::Info },
                &rel,
                line,
                1,
                format!("function '{name}' cyclomatic complexity {cc} (grade {grade})"),
            ));
        }
    }
    report.sort_findings();
    Ok(report)
}

pub fn run_xenon(args: &ToolArgs) -> Result<ToolReport, String> {
    let root = args.root();
    let max_cc = 10usize; // Grade B threshold.
    let mut report = ToolReport::new("xenon", 1);
    for path in util::collect_files(&args.paths, is_python) {
        let Some(content) = util::read_text_file(&path)? else { continue };
        report.files_scanned += 1;
        let rel = util::display_rel(&path, root);
        for (name, line, cc, grade) in analyze_complexity(&content) {
            if cc > max_cc {
                report.findings.push(Finding::new(
                    "xenon",
                    "complexity-threshold",
                    Severity::Error,
                    &rel,
                    line,
                    1,
                    format!("function '{name}' complexity {cc} (grade {grade}) exceeds grade B"),
                ));
            }
        }
    }
    report.sort_findings();
    Ok(report)
}

pub fn run_bandit(args: &ToolArgs) -> Result<ToolReport, String> {
    let root = args.root();
    let mut report = ToolReport::new("bandit", 1);
    let patterns: &[(&str, &str, Severity, &str)] = &[
        ("B102", "exec(", Severity::Error, "use of exec() is insecure"),
        ("B307", "eval(", Severity::Error, "use of eval() allows arbitrary code execution"),
        ("B301", "pickle.load", Severity::Warning, "deserializing untrusted pickle data is unsafe"),
        ("B303", "hashlib.md5(", Severity::Warning, "use of weak MD5 hash function"),
        ("B303", "hashlib.sha1(", Severity::Warning, "use of weak SHA-1 hash function"),
        ("B506", "yaml.load(", Severity::Warning, "use yaml.safe_load() instead of yaml.load()"),
        ("B602", "shell=True", Severity::Error, "subprocess invocation with shell=True"),
        ("B108", "\"/tmp/", Severity::Info, "probable insecure usage of temporary file/directory"),
        ("B105", "password = \"", Severity::Warning, "possible hardcoded password"),
    ];

    for path in util::collect_files(&args.paths, is_python) {
        let Some(content) = util::read_text_file(&path)? else { continue };
        report.files_scanned += 1;
        let rel = util::display_rel(&path, root);
        for (idx, line) in content.lines().enumerate() {
            let trimmed = strip_py_comment(line).trim();
            if trimmed.is_empty() || line.contains("nosec") {
                continue;
            }
            for &(code, needle, sev, msg) in patterns {
                if trimmed.contains(needle) {
                    if code == "B506" && trimmed.contains("Loader=") && trimmed.contains("Safe") {
                        continue;
                    }
                    report.findings.push(Finding::new(
                        "bandit",
                        code,
                        sev,
                        &rel,
                        idx + 1,
                        1,
                        msg,
                    ));
                }
            }
        }
    }
    report.sort_findings();
    Ok(report)
}

fn format_isort(text: &str) -> String {
    let lines: Vec<&str> = text.split('\n').collect();
    let mut stdlib = Vec::new();
    let mut third = Vec::new();
    let mut local = Vec::new();
    let mut start = None;
    let mut end = 0usize;

    for (idx, raw) in lines.iter().enumerate() {
        let t = raw.trim();
        if t.is_empty() || t.starts_with('#') {
            if start.is_some() {
                continue;
            }
            continue;
        }
        if t.starts_with("import ") || (t.starts_with("from ") && t.contains(" import ")) {
            if t.contains('(') {
                return text.to_string();
            }
            if start.is_none() {
                start = Some(idx);
            }
            end = idx + 1;
            let module = if let Some(r) = t.strip_prefix("import ") {
                r.split([' ', '.', ',']).next().unwrap_or("")
            } else {
                t.strip_prefix("from ")
                    .and_then(|r| r.split_whitespace().next())
                    .unwrap_or("")
            };
            let clean = raw.strip_suffix('\r').unwrap_or(raw).to_string();
            if module.starts_with('.') {
                local.push(clean);
            } else if PY_STDLIB.contains(&module.split('.').next().unwrap_or(module)) {
                stdlib.push(clean);
            } else {
                third.push(clean);
            }
        } else if start.is_some() {
            break;
        }
    }
    let Some(s) = start else {
        return text.to_string();
    };
    for group in [&mut stdlib, &mut third, &mut local] {
        group.sort_by_key(|l| l.to_ascii_lowercase());
        group.dedup();
    }
    let mut groups = Vec::new();
    for group in [stdlib, third, local] {
        if !group.is_empty() {
            groups.push(group.join("\n"));
        }
    }
    let mut out = Vec::new();
    for l in &lines[..s] {
        out.push(l.strip_suffix('\r').unwrap_or(l).to_string());
    }
    out.push(groups.join("\n\n"));
    for l in &lines[end..] {
        out.push(l.strip_suffix('\r').unwrap_or(l).to_string());
    }
    out.join("\n")
}

pub fn run_isort(args: &ToolArgs) -> Result<ToolReport, String> {
    let root = args.root();
    let check = args.check_only || !args.fix;
    let mut report = ToolReport::new("isort", 1);
    for path in util::collect_files(&args.paths, is_python) {
        let Some(content) = util::read_text_file(&path)? else { continue };
        report.files_scanned += 1;
        let formatted = format_isort(&content);
        if formatted != content {
            let rel = util::display_rel(&path, root);
            if check {
                report.findings.push(Finding::new(
                    "isort",
                    "unsorted-imports",
                    Severity::Error,
                    &rel,
                    1,
                    1,
                    "imports are incorrectly sorted and/or formatted",
                ));
            } else {
                fs::write(&path, formatted).map_err(|e| format!("{}: {e}", path.display()))?;
                report.files_modified += 1;
            }
        }
    }
    report.sort_findings();
    Ok(report)
}
