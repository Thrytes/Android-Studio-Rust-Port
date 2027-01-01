//! Batch P: 15 pure-Rust Database Development static tools.

use std::collections::HashSet;

use crate::util::{
    collect_files, display_rel, ext_lower, name_lower, read_text_file, Finding, Severity,
    ToolArgs, ToolReport,
};

fn scan(
    tool: &str,
    args: &ToolArgs,
    pred: impl Fn(&std::path::Path) -> bool,
    mut check: impl FnMut(&str, &str, &mut ToolReport),
) -> Result<ToolReport, String> {
    let mut report = ToolReport::new(tool, 0);
    let root = args.root();
    let files = collect_files(&args.paths, pred);
    if files.is_empty() {
        report.skipped.push(format!("no matching files found for {tool}"));
        return Ok(report);
    }
    for path in files {
        let Some(text) = read_text_file(&path)? else { continue };
        report.files_scanned += 1;
        let rel = display_rel(&path, root);
        check(&rel, &text, &mut report);
    }
    Ok(report)
}

fn is_sql(p: &std::path::Path) -> bool {
    ext_lower(p) == "sql"
}

pub fn run_sql_select_star(args: &ToolArgs) -> Result<ToolReport, String> {
    scan("sql-select-star", args, is_sql, |rel, text, report| {
        let mut in_block = false;
        for (i, line) in text.lines().enumerate() {
            let mut code = String::with_capacity(line.len());
            let chars: Vec<char> = line.chars().collect();
            let mut j = 0usize;
            let mut in_sq = false;
            while j < chars.len() {
                let c = chars[j];
                if in_block {
                    if c == '*' && chars.get(j + 1) == Some(&'/') { in_block = false; j += 2; } else { j += 1; }
                } else if in_sq {
                    if c == '\'' { in_sq = false; }
                    j += 1;
                } else if c == '/' && chars.get(j + 1) == Some(&'*') {
                    in_block = true; j += 2;
                } else if c == '-' && chars.get(j + 1) == Some(&'-') {
                    break;
                } else if c == '\'' {
                    in_sq = true; j += 1;
                } else {
                    code.push(c); j += 1;
                }
            }
            if code.to_ascii_uppercase().contains("SELECT *") {
                report.findings.push(Finding::new("sql-select-star", "SQ001", Severity::Warning, rel, i + 1, 1, "avoid SELECT *; list explicit columns"));
            }
        }
    })
}

pub fn run_sql_keyword_case(args: &ToolArgs) -> Result<ToolReport, String> {
    const SQL_KWS: &[&str] = &[
        "select", "from", "where", "insert", "into", "values", "update", "set",
        "delete", "create", "table", "drop", "alter", "join", "inner", "left",
        "right", "outer", "full", "cross", "order", "group", "by", "having",
        "limit", "offset", "and", "or", "not", "null", "begin", "commit", "rollback",
        "distinct", "as", "on", "using", "is", "in", "between", "like", "ilike",
        "exists", "union", "except", "intersect", "case", "when", "then", "else",
        "end", "asc", "desc", "primary", "foreign", "key", "references", "default",
        "unique", "check", "constraint", "cascade", "index", "view", "trigger",
        "returning", "with", "explain", "analyze", "coalesce", "cast", "if",
    ];
    let mut report = ToolReport::new("sql-keyword-case", 0);
    let root = args.root();
    let files = collect_files(&args.paths, is_sql);
    for path in files {
        let Some(text) = read_text_file(&path)? else { continue };
        report.files_scanned += 1;
        let rel = display_rel(&path, root);
        let mut changed = false;
        let mut in_block = false;
        let mut out_lines = Vec::new();
        for (i, line) in text.lines().enumerate() {
            let mut fixed = String::with_capacity(line.len());
            let mut in_sq = false;
            let mut in_dq = false;
            let mut word = String::new();
            let flush = |w: &mut String, dst: &mut String, did: &mut bool, ln: usize, rep: &mut ToolReport| {
                if w.is_empty() { return; }
                let lower = w.to_ascii_lowercase();
                if SQL_KWS.contains(&lower.as_str()) && *w != w.to_ascii_uppercase() {
                    if !*did {
                        rep.findings.push(Finding::new("sql-keyword-case", "SQ002", Severity::Info, &rel, ln, 1, format!("lowercase SQL keyword '{w}'; prefer '{}'", w.to_ascii_uppercase())));
                    }
                    dst.push_str(&w.to_ascii_uppercase());
                    *did = true;
                } else {
                    dst.push_str(w);
                }
                w.clear();
            };
            let chars: Vec<char> = line.chars().collect();
            let mut j = 0usize;
            let mut line_changed = false;
            while j < chars.len() {
                let ch = chars[j];
                if in_block {
                    fixed.push(ch);
                    if ch == '*' && chars.get(j + 1) == Some(&'/') {
                        fixed.push('/');
                        in_block = false;
                        j += 2;
                    } else {
                        j += 1;
                    }
                    continue;
                }
                if in_sq {
                    fixed.push(ch);
                    if ch == '\'' { in_sq = false; }
                    j += 1;
                    continue;
                }
                if in_dq {
                    fixed.push(ch);
                    if ch == '"' { in_dq = false; }
                    j += 1;
                    continue;
                }
                if ch == '-' && chars.get(j + 1) == Some(&'-') {
                    flush(&mut word, &mut fixed, &mut line_changed, i + 1, &mut report);
                    fixed.extend(&chars[j..]);
                    break;
                }
                if ch == '/' && chars.get(j + 1) == Some(&'*') {
                    flush(&mut word, &mut fixed, &mut line_changed, i + 1, &mut report);
                    fixed.push_str("/*");
                    in_block = true;
                    j += 2;
                    continue;
                }
                if ch == '\'' {
                    flush(&mut word, &mut fixed, &mut line_changed, i + 1, &mut report);
                    in_sq = true;
                    fixed.push(ch);
                } else if ch == '"' {
                    flush(&mut word, &mut fixed, &mut line_changed, i + 1, &mut report);
                    in_dq = true;
                    fixed.push(ch);
                } else if ch.is_ascii_alphanumeric() || ch == '_' {
                    word.push(ch);
                } else {
                    flush(&mut word, &mut fixed, &mut line_changed, i + 1, &mut report);
                    fixed.push(ch);
                }
                j += 1;
            }
            flush(&mut word, &mut fixed, &mut line_changed, i + 1, &mut report);
            if line_changed { changed = true; }
            out_lines.push(fixed);
        }
        if args.fix && changed {
            let mut joined = out_lines.join("\n");
            if text.ends_with('\n') { joined.push('\n'); }
            std::fs::write(&path, joined).map_err(|e| format!("{rel}: {e}"))?;
            report.files_modified += 1;
        }
    }
    Ok(report)
}

pub fn run_sql_injection_lint(args: &ToolArgs) -> Result<ToolReport, String> {
    scan("sql-injection-lint", args, |p| matches!(ext_lower(p).as_str(), "py" | "js" | "ts" | "java" | "kt" | "php" | "go" | "rb"), |rel, text, report| {
        for (i, line) in text.lines().enumerate() {
            let u = line.to_ascii_uppercase();
            if (u.contains("SELECT ") || u.contains("DELETE FROM ") || u.contains("UPDATE "))
                && (line.contains(" + ") || line.contains("${") || line.contains("f\""))
            {
                report.findings.push(Finding::new("sql-injection-lint", "SQI001", Severity::Warning, rel, i + 1, 1, "possible string-interpolated SQL query; use parameterized statements"));
            }
        }
    })
}

pub fn run_sql_index_advisor(args: &ToolArgs) -> Result<ToolReport, String> {
    scan("sql-index-advisor", args, is_sql, |rel, text, report| {
        let u = text.to_ascii_uppercase();
        if u.contains("REFERENCES ") && !u.contains("CREATE INDEX") {
            report.findings.push(Finding::new("sql-index-advisor", "IDX001", Severity::Info, rel, 1, 1, "table defines FOREIGN KEY without CREATE INDEX in migration"));
        }
    })
}

pub fn run_sql_destructive_guard(args: &ToolArgs) -> Result<ToolReport, String> {
    scan("sql-destructive-guard", args, is_sql, |rel, text, report| {
        for (i, line) in text.lines().enumerate() {
            let code = line.split("--").next().unwrap_or("");
            let u = code.to_ascii_uppercase();
            if u.contains("DROP TABLE") || u.contains("TRUNCATE ") || (u.contains("DELETE FROM ") && !u.contains("WHERE")) {
                report.findings.push(Finding::new("sql-destructive-guard", "DG001", Severity::Warning, rel, i + 1, 1, "destructive SQL statement detected (review carefully before running)"));
            }
        }
    })
}

pub fn run_migration_order_lint(args: &ToolArgs) -> Result<ToolReport, String> {
    let mut report = ToolReport::new("migration-order-lint", 0);
    let root = args.root();
    let files = collect_files(&args.paths, |p| is_sql(p) && p.to_string_lossy().to_ascii_lowercase().contains("migrat"));
    let mut prefixes = HashSet::new();
    for path in files {
        report.files_scanned += 1;
        let rel = display_rel(&path, root);
        let fname = name_lower(&path);
        let ver: String = fname.chars().take_while(|c| c.is_ascii_alphanumeric()).collect();
        if !ver.is_empty() && !prefixes.insert(ver.clone()) {
            report.findings.push(Finding::new("migration-order-lint", "MO001", Severity::Error, rel, 1, 1, format!("duplicate migration prefix '{ver}'")));
        }
    }
    Ok(report)
}

pub fn run_prisma_schema_lint(args: &ToolArgs) -> Result<ToolReport, String> {
    scan("prisma-schema-lint", args, |p| ext_lower(p) == "prisma", |rel, text, report| {
        if !text.contains("datasource ") {
            report.findings.push(Finding::new("prisma-schema-lint", "PR001", Severity::Error, rel, 1, 1, "Prisma schema missing datasource block"));
        }
        if !text.contains("@id") {
            report.findings.push(Finding::new("prisma-schema-lint", "PR002", Severity::Warning, rel, 1, 1, "Prisma schema has no @id primary key field"));
        }
    })
}

pub fn run_graphql_schema_lint(args: &ToolArgs) -> Result<ToolReport, String> {
    scan("graphql-schema-lint", args, |p| matches!(ext_lower(p).as_str(), "graphql" | "gql"), |rel, text, report| {
        if !text.contains("type Query") && !text.contains("schema {") && text.contains("type ") {
            report.findings.push(Finding::new("graphql-schema-lint", "GQ001", Severity::Info, rel, 1, 1, "GraphQL schema defines types without a root Query type"));
        }
    })
}

pub fn run_redis_script_lint(args: &ToolArgs) -> Result<ToolReport, String> {
    scan("redis-script-lint", args, |p| ext_lower(p) == "redis", |rel, text, report| {
        for (i, line) in text.lines().enumerate() {
            let u = line.trim().to_ascii_uppercase();
            if u.starts_with("KEYS ") || u == "FLUSHALL" || u == "FLUSHDB" {
                report.findings.push(Finding::new("redis-script-lint", "RD001", Severity::Warning, rel, i + 1, 1, "avoid blocking/destructive Redis command in production"));
            }
        }
    })
}

pub fn run_mongo_query_lint(args: &ToolArgs) -> Result<ToolReport, String> {
    scan("mongo-query-lint", args, |p| name_lower(p).contains("mongo") && matches!(ext_lower(p).as_str(), "js" | "json"), |rel, text, report| {
        for (i, line) in text.lines().enumerate() {
            if line.contains("$where") {
                report.findings.push(Finding::new("mongo-query-lint", "MG001", Severity::Warning, rel, i + 1, 1, "avoid $where JavaScript execution in MongoDB queries"));
            }
        }
    })
}

pub fn run_sql_ddl_audit(args: &ToolArgs) -> Result<ToolReport, String> {
    scan("sql-ddl-audit", args, is_sql, |rel, text, report| {
        // Per-statement CREATE TABLE check so one PK does not mask another table missing PK.
        for stmt in text.split(';') {
            let u = stmt.to_ascii_uppercase();
            if u.contains("CREATE TABLE") && !u.contains("PRIMARY KEY") {
                let first = stmt.lines().find(|l| !l.trim().is_empty()).unwrap_or("").trim();
                report.findings.push(Finding::new("sql-ddl-audit", "DDL001", Severity::Warning, rel, 1, 1, format!("CREATE TABLE without explicit PRIMARY KEY: '{first}'")));
            }
        }
    })
}

pub fn run_sql_tx_lint(args: &ToolArgs) -> Result<ToolReport, String> {
    scan("sql-tx-lint", args, is_sql, |rel, text, report| {
        let mut begins = 0usize;
        let mut ends = 0usize;
        for line in text.lines() {
            let code = line.split("--").next().unwrap_or("").trim().to_ascii_uppercase();
            if code.starts_with("BEGIN") || code == "START TRANSACTION;" || code == "START TRANSACTION" {
                begins += 1;
            }
            if code.starts_with("COMMIT") || code.starts_with("ROLLBACK") {
                ends += 1;
            }
        }
        if begins > ends {
            report.findings.push(Finding::new("sql-tx-lint", "TX001", Severity::Warning, rel, 1, 1, format!("unbalanced SQL transaction: {begins} BEGIN vs {ends} COMMIT/ROLLBACK")));
        }
    })
}

pub fn run_db_conn_redactor(args: &ToolArgs) -> Result<ToolReport, String> {
    scan("db-conn-redactor", args, |p| matches!(ext_lower(p).as_str(), "env" | "yaml" | "yml" | "toml" | "json" | "properties"), |rel, text, report| {
        for (i, line) in text.lines().enumerate() {
            for scheme in ["postgres://", "postgresql://", "mysql://", "mongodb://", "redis://"] {
                if line.contains(scheme) && line.contains('@') && line.contains(':') {
                    report.findings.push(Finding::new("db-conn-redactor", "DB001", Severity::Warning, rel, i + 1, 1, format!("database URL with embedded credentials ({scheme})")));
                }
            }
        }
    })
}

pub fn run_seed_data_audit(args: &ToolArgs) -> Result<ToolReport, String> {
    scan("seed-data-audit", args, |p| is_sql(p) && name_lower(p).contains("seed"), |rel, text, report| {
        if text.lines().count() > 5000 {
            report.findings.push(Finding::new("seed-data-audit", "SD001", Severity::Info, rel, 1, 1, format!("large SQL seed file ({} lines)", text.lines().count())));
        }
    })
}

pub fn run_sql_erd_hint(args: &ToolArgs) -> Result<ToolReport, String> {
    scan("sql-erd-hint", args, is_sql, |rel, text, report| {
        let tables = text.to_ascii_uppercase().matches("CREATE TABLE").count();
        if tables > 0 {
            report.findings.push(Finding::new("sql-erd-hint", "ERD001", Severity::Info, rel, 1, 1, format!("detected {tables} SQL table definition(s)")));
        }
    })
}
