//! Native `hadolint`: Dockerfile best-practice linter.

use std::collections::HashSet;
use std::path::Path;

use crate::util::{self, Finding, Severity, ToolArgs, ToolReport};

fn is_dockerfile(path: &Path) -> bool {
    let name = util::name_lower(path);
    name == "dockerfile"
        || name.starts_with("dockerfile.")
        || name.ends_with(".dockerfile")
        || name == "containerfile"
}

fn lint_dockerfile(text: &str, file: &str, out: &mut Vec<Finding>) {
    let lines: Vec<&str> = text.lines().collect();
    let mut i = 0usize;
    let mut last_user: Option<(String, usize)> = None;
    let mut has_pipefail = false;

    while i < lines.len() {
        let raw = lines[i];
        let trimmed = raw.trim();
        let line_no = i + 1;

        let mut ignored: HashSet<String> = HashSet::new();
        if let Some(prev) = i.checked_sub(1).map(|idx| lines[idx].trim()) {
            if let Some(rest) = prev.strip_prefix("# hadolint ignore=") {
                for rule in rest.split(',') {
                    ignored.insert(rule.trim().to_ascii_uppercase());
                }
            }
        }
        let emit = |out: &mut Vec<Finding>,
                    rule: &str,
                    sev: Severity,
                    msg: String| {
            if !ignored.contains(rule) {
                out.push(Finding::new("hadolint", rule, sev, file, line_no, 1, msg));
            }
        };

        if trimmed.is_empty() || trimmed.starts_with('#') {
            i += 1;
            continue;
        }

        // Join backslash line continuations.
        let mut stmt = trimmed.to_string();
        while stmt.ends_with('\\') && i + 1 < lines.len() {
            stmt.pop();
            stmt.push(' ');
            i += 1;
            let next = lines[i].trim();
            if !next.starts_with('#') {
                stmt.push_str(next);
            }
        }
        i += 1;

        let split = stmt
            .find(|c: char| c.is_whitespace())
            .unwrap_or(stmt.len());
        let instr = stmt[..split].to_ascii_uppercase();
        let rest = stmt[split..].trim();

        match instr.as_str() {
            "FROM" => {
                // Skip optional --platform=... flag.
                let mut tokens = rest.split_whitespace().peekable();
                while tokens.peek().is_some_and(|t| t.starts_with("--")) {
                    tokens.next();
                }
                if let Some(image) = tokens.next() {
                    if image != "scratch" && !image.contains('@') && !image.starts_with('$') {
                        if !image.contains(':') {
                            emit(
                                out,
                                "DL3006",
                                Severity::Warning,
                                format!("Always tag the version of an image explicitly ({image})"),
                            );
                        } else if image.ends_with(":latest") {
                            emit(
                                out,
                                "DL3007",
                                Severity::Warning,
                                format!("Using latest is prone to errors ({image}); pin a version"),
                            );
                        }
                    }
                }
            }
            "MAINTAINER" => {
                emit(
                    out,
                    "DL4000",
                    Severity::Error,
                    "MAINTAINER is deprecated; use LABEL maintainer=\"...\"".to_string(),
                );
            }
            "ADD" => {
                let first = rest.split_whitespace().next().unwrap_or("");
                if !first.starts_with("http://")
                    && !first.starts_with("https://")
                    && !first.ends_with(".tar")
                    && !first.ends_with(".tar.gz")
                    && !first.ends_with(".tgz")
                    && !first.ends_with(".tar.xz")
                {
                    emit(
                        out,
                        "DL3020",
                        Severity::Error,
                        "Use COPY instead of ADD for files and folders".to_string(),
                    );
                }
            }
            "SHELL" => {
                if rest.contains("pipefail") {
                    has_pipefail = true;
                }
            }
            "USER" => {
                let user = rest.split(':').next().unwrap_or(rest).trim().to_string();
                last_user = Some((user, line_no));
            }
            "CMD" | "ENTRYPOINT" => {
                if !rest.starts_with('[') {
                    emit(
                        out,
                        "DL3025",
                        Severity::Warning,
                        format!("Use arguments JSON notation for {instr} arguments"),
                    );
                }
            }
            "RUN" => {
                if rest.contains("cd ") && !rest.contains("cd /") {
                    emit(
                        out,
                        "DL3003",
                        Severity::Warning,
                        "Use WORKDIR to switch to a directory".to_string(),
                    );
                } else if rest.contains("&& cd ") || rest.starts_with("cd ") {
                    emit(
                        out,
                        "DL3003",
                        Severity::Warning,
                        "Use WORKDIR to switch to a directory".to_string(),
                    );
                }
                if rest.contains("apt-get install") {
                    if !rest.contains("--no-install-recommends") {
                        emit(
                            out,
                            "DL3015",
                            Severity::Info,
                            "Avoid additional packages by specifying --no-install-recommends"
                                .to_string(),
                        );
                    }
                    if !rest.contains("/var/lib/apt/lists") {
                        emit(
                            out,
                            "DL3009",
                            Severity::Info,
                            "Delete the apt-get lists after installing something".to_string(),
                        );
                    }
                }
                if rest.contains("apk add") && !rest.contains("--no-cache") {
                    emit(
                        out,
                        "DL3018",
                        Severity::Warning,
                        "Use --no-cache with apk add to avoid caching index locally".to_string(),
                    );
                }
                if (rest.contains("pip install") || rest.contains("pip3 install"))
                    && !rest.contains("--no-cache-dir")
                {
                    emit(
                        out,
                        "DL3042",
                        Severity::Warning,
                        "Avoid use of cache directory with pip; use --no-cache-dir".to_string(),
                    );
                }
                if rest.contains('|') && !has_pipefail {
                    emit(
                        out,
                        "DL4006",
                        Severity::Warning,
                        "Set the SHELL option -o pipefail before RUN with a pipe in it"
                            .to_string(),
                    );
                }
            }
            _ => {}
        }
    }

    if let Some((user, line)) = last_user {
        if user == "root" || user == "0" {
            out.push(Finding::new(
                "hadolint",
                "DL3002",
                Severity::Warning,
                file,
                line,
                1,
                "Last USER should not be root",
            ));
        }
    }
}

pub fn run(args: &ToolArgs) -> Result<ToolReport, String> {
    let root = args.root();
    let mut report = ToolReport::new("hadolint", 1);

    for path in util::collect_files(&args.paths, is_dockerfile) {
        let Some(content) = util::read_text_file(&path)? else {
            continue;
        };
        report.files_scanned += 1;
        let rel = util::display_rel(&path, root);
        lint_dockerfile(&content, &rel, &mut report.findings);
    }
    report.sort_findings();
    Ok(report)
}
