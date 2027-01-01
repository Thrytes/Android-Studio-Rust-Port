//! Native repository analysis tools: `jscpd` (duplicate detection) and `madge` (JS/TS circular deps).

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use crate::util::{self, Finding, Severity, ToolArgs, ToolReport};

fn is_source(p: &Path) -> bool {
    matches!(
        util::ext_lower(p).as_str(),
        "rs" | "js" | "jsx" | "ts" | "tsx" | "mjs" | "cjs" | "py" | "java" | "kt" | "go" | "c" | "cpp"
    )
}

fn is_js_ts(p: &Path) -> bool {
    matches!(
        util::ext_lower(p).as_str(),
        "js" | "jsx" | "ts" | "tsx" | "mjs" | "cjs"
    )
}

/// Native `jscpd`: detects duplicated blocks of 5+ normalized non-empty lines.
pub fn run_jscpd(args: &ToolArgs) -> Result<ToolReport, String> {
    let root = args.root();
    let window = 5usize;
    let mut report = ToolReport::new("jscpd", 1);
    let mut seen: HashMap<String, (String, usize)> = HashMap::new();
    let mut reported: HashSet<(String, String)> = HashSet::new();

    for path in util::collect_files(&args.paths, is_source) {
        let Some(content) = util::read_text_file(&path)? else { continue };
        report.files_scanned += 1;
        let rel = util::display_rel(&path, root);
        let norm: Vec<(usize, String)> = content
            .lines()
            .enumerate()
            .filter_map(|(idx, line)| {
                let t = line.trim();
                if t.is_empty() || t.starts_with("//") || t == "{" || t == "}" {
                    None
                } else {
                    Some((idx + 1, t.to_string()))
                }
            })
            .collect();
        if norm.len() < window {
            continue;
        }
        for i in 0..=norm.len() - window {
            let key: String = norm[i..i + window]
                .iter()
                .map(|(_, s)| s.as_str())
                .collect::<Vec<_>>()
                .join("\n");
            let line_no = norm[i].0;
            if let Some((orig_file, orig_line)) = seen.get(&key) {
                if orig_file != &rel || line_no >= *orig_line + window {
                    let pair_key = (format!("{orig_file}:{orig_line}"), format!("{rel}:{line_no}"));
                    if reported.insert(pair_key) {
                        report.findings.push(Finding::new(
                            "jscpd",
                            "duplicate-block",
                            Severity::Warning,
                            &rel,
                            line_no,
                            1,
                            format!(
                                "duplicated {window}+ line block matches {orig_file}:{orig_line}"
                            ),
                        ));
                    }
                }
            } else {
                seen.insert(key, (rel.clone(), line_no));
            }
        }
    }
    report.sort_findings();
    Ok(report)
}

fn extract_js_imports(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with("//") {
            continue;
        }
        for marker in ["from \"", "from '", "require(\"", "require('", "import \"", "import '"] {
            if let Some(rest) = trimmed.split(marker).nth(1) {
                let quote = if marker.ends_with('"') { '"' } else { '\'' };
                if let Some((spec, _)) = rest.split_once(quote) {
                    if spec.starts_with('.') {
                        out.push(spec.to_string());
                    }
                }
            }
        }
    }
    out
}

fn resolve_js_import(from: &Path, spec: &str, known: &HashSet<PathBuf>) -> Option<PathBuf> {
    let base = from.parent()?.join(spec);
    let candidates = [
        base.clone(),
        base.with_extension("ts"),
        base.with_extension("tsx"),
        base.with_extension("js"),
        base.with_extension("jsx"),
        base.with_extension("mjs"),
        base.join("index.ts"),
        base.join("index.js"),
    ];
    for c in candidates {
        if let Ok(canon) = c.canonicalize() {
            if known.contains(&canon) {
                return Some(canon);
            }
        }
    }
    None
}

/// Native `madge`: detects circular dependencies in JS/TS relative imports.
pub fn run_madge(args: &ToolArgs) -> Result<ToolReport, String> {
    let root = args.root();
    let mut report = ToolReport::new("madge", 1);
    let files: Vec<PathBuf> = util::collect_files(&args.paths, is_js_ts)
        .into_iter()
        .filter_map(|p| p.canonicalize().ok())
        .collect();
    let known: HashSet<PathBuf> = files.iter().cloned().collect();
    let mut graph: HashMap<PathBuf, Vec<PathBuf>> = HashMap::new();

    for path in &files {
        let Some(content) = util::read_text_file(path)? else { continue };
        report.files_scanned += 1;
        let deps: Vec<PathBuf> = extract_js_imports(&content)
            .into_iter()
            .filter_map(|spec| resolve_js_import(path, &spec, &known))
            .collect();
        graph.insert(path.clone(), deps);
    }

    let root_canon = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
    let mut visited: HashSet<PathBuf> = HashSet::new();
    let mut reported_cycles: HashSet<String> = HashSet::new();

    fn dfs(
        node: &PathBuf,
        graph: &HashMap<PathBuf, Vec<PathBuf>>,
        stack: &mut Vec<PathBuf>,
        visited: &mut HashSet<PathBuf>,
        root: &Path,
        reported: &mut HashSet<String>,
        out: &mut Vec<Finding>,
    ) {
        if let Some(pos) = stack.iter().position(|p| p == node) {
            let cycle: Vec<String> = stack[pos..]
                .iter()
                .map(|p| util::display_rel(p, root))
                .collect();
            let key = cycle.join(" -> ");
            if reported.insert(key.clone()) {
                out.push(Finding::new(
                    "madge",
                    "circular-dependency",
                    Severity::Error,
                    &cycle[0],
                    1,
                    1,
                    format!("circular dependency: {key} -> {}", cycle[0]),
                ));
            }
            return;
        }
        if visited.contains(node) {
            return;
        }
        stack.push(node.clone());
        if let Some(deps) = graph.get(node) {
            for dep in deps {
                dfs(dep, graph, stack, visited, root, reported, out);
            }
        }
        stack.pop();
        visited.insert(node.clone());
    }

    for node in &files {
        let mut stack = Vec::new();
        dfs(
            node,
            &graph,
            &mut stack,
            &mut visited,
            &root_canon,
            &mut reported_cycles,
            &mut report.findings,
        );
    }
    report.sort_findings();
    Ok(report)
}
