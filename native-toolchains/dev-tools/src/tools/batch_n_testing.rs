//! Batch N: 20 pure-Rust Testing & QA static integrations.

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

fn is_test_file(p: &std::path::Path) -> bool {
    let n = name_lower(p);
    n.contains("test") || n.contains("spec") || p.to_string_lossy().replace('\\', "/").contains("/tests/")
}

pub fn run_junit_report(args: &ToolArgs) -> Result<ToolReport, String> {
    scan("junit-report", args, |p| ext_lower(p) == "xml" && name_lower(p).contains("test"), |rel, text, report| {
        if !text.contains("<testsuite") { return; }
        let mut fails = 0usize;
        let mut skipped = 0usize;
        let mut cur_case: Option<String> = None;
        for (i, line) in text.lines().enumerate() {
            let t = line.trim();
            if t.contains("<testcase ") {
                let name = t.find(" name=\"").map(|p| t[p + 7..].split('"').next().unwrap_or("")).unwrap_or("");
                let cls = t.find(" classname=\"").map(|p| t[p + 12..].split('"').next().unwrap_or("")).unwrap_or("");
                cur_case = Some(if cls.is_empty() { name.to_string() } else { format!("{cls}::{name}") });
            }
            if t.contains("<failure") || t.contains("<error") {
                fails += 1;
                let msg = t.find("message=\"").map(|p| t[p + 9..].split('"').next().unwrap_or("")).unwrap_or("test failed");
                let who = cur_case.as_deref().unwrap_or("unknown testcase");
                report.findings.push(Finding::new("junit-report", "JU001", Severity::Error, rel, i + 1, 1, format!("failing testcase '{who}': {msg}")));
            }
            if t.contains("<skipped") {
                skipped += 1;
            }
            if t.contains("</testcase>") || (t.contains("<testcase ") && t.ends_with("/>")) {
                cur_case = None;
            }
        }
        if skipped > 0 {
            report.findings.push(Finding::new("junit-report", "JU002", Severity::Info, rel, 1, 1, format!("JUnit report summary: {fails} failure(s)/error(s), {skipped} skipped")));
        }
    })
}

pub fn run_lcov_check(args: &ToolArgs) -> Result<ToolReport, String> {
    scan("lcov-check", args, |p| name_lower(p).ends_with("lcov.info") || ext_lower(p) == "lcov", |rel, text, report| {
        let mut found = 0u64;
        let mut hit = 0u64;
        let mut brf = 0u64;
        let mut brh = 0u64;
        let mut cur_sf: Option<String> = None;
        let mut cur_lf = 0u64;
        let mut cur_lh = 0u64;
        for line in text.lines() {
            if let Some(sf) = line.strip_prefix("SF:") { cur_sf = Some(sf.trim().to_string()); cur_lf = 0; cur_lh = 0; }
            else if let Some(v) = line.strip_prefix("LF:") { let n = v.trim().parse::<u64>().unwrap_or(0); found += n; cur_lf += n; }
            else if let Some(v) = line.strip_prefix("LH:") { let n = v.trim().parse::<u64>().unwrap_or(0); hit += n; cur_lh += n; }
            else if let Some(v) = line.strip_prefix("BRF:") { brf += v.trim().parse::<u64>().unwrap_or(0); }
            else if let Some(v) = line.strip_prefix("BRH:") { brh += v.trim().parse::<u64>().unwrap_or(0); }
            else if line == "end_of_record" {
                if let Some(sf) = cur_sf.take() {
                    if cur_lf > 0 && (cur_lh as f64 / cur_lf as f64) * 100.0 < 80.0 {
                        report.findings.push(Finding::new("lcov-check", "LC002", Severity::Warning, sf, 1, 1, format!("file line coverage {:.1}% ({cur_lh}/{cur_lf})", (cur_lh as f64 / cur_lf as f64) * 100.0)));
                    }
                }
            }
        }
        if found > 0 {
            let pct = (hit as f64 / found as f64) * 100.0;
            let br_note = if brf > 0 { format!(", branch {:.1}% ({brh}/{brf})", (brh as f64 / brf as f64) * 100.0) } else { String::new() };
            if pct < 80.0 {
                report.findings.push(Finding::new("lcov-check", "LC001", Severity::Warning, rel, 1, 1, format!("line coverage {pct:.1}% ({hit}/{found}){br_note} is below 80% threshold")));
            }
        }
    })
}

pub fn run_cobertura_check(args: &ToolArgs) -> Result<ToolReport, String> {
    scan("cobertura-check", args, |p| ext_lower(p) == "xml" && name_lower(p).contains("cobertura"), |rel, text, report| {
        if let Some(pos) = text.find("line-rate=\"") {
            let val = text[pos + 11..].split('"').next().unwrap_or("0");
            if let Ok(rate) = val.parse::<f64>() {
                let br_note = text
                    .find("branch-rate=\"")
                    .and_then(|bp| text[bp + 13..].split('"').next())
                    .and_then(|bv| bv.parse::<f64>().ok())
                    .map(|br| format!(", branch-rate {:.1}%", br * 100.0))
                    .unwrap_or_default();
                if rate < 0.8 {
                    report.findings.push(Finding::new("cobertura-check", "CB001", Severity::Warning, rel, 1, 1, format!("Cobertura line-rate {:.1}%{br_note} is below 80%", rate * 100.0)));
                }
            }
        }
    })
}

pub fn run_jacoco_check(args: &ToolArgs) -> Result<ToolReport, String> {
    scan("jacoco-check", args, |p| ext_lower(p) == "xml" && name_lower(p).contains("jacoco"), |rel, text, report| {
        if !text.contains("<report") {
            report.findings.push(Finding::new("jacoco-check", "JC001", Severity::Error, rel, 1, 1, "JaCoCo XML missing <report> root element"));
        }
        if text.contains("type=\"LINE\" missed=") && text.contains("covered=\"0\"") {
            report.findings.push(Finding::new("jacoco-check", "JC002", Severity::Warning, rel, 1, 1, "JaCoCo report contains uncovered classes/lines (covered=0)"));
        }
    })
}

pub fn run_tap_parser(args: &ToolArgs) -> Result<ToolReport, String> {
    scan("tap-parser", args, |p| ext_lower(p) == "tap", |rel, text, report| {
        let mut planned: Option<usize> = None;
        let mut actual = 0usize;
        for (i, line) in text.lines().enumerate() {
            let t = line.trim_start();
            if let Some(rest) = t.strip_prefix("1..") {
                planned = rest.split_whitespace().next().and_then(|n| n.parse().ok());
            } else if t.starts_with("ok ") {
                actual += 1;
            } else if t.starts_with("not ok ") {
                actual += 1;
                let sev = if t.contains("# TODO") || t.contains("# SKIP") { Severity::Info } else { Severity::Error };
                report.findings.push(Finding::new("tap-parser", "TAP001", sev, rel, i + 1, 1, t));
            }
        }
        if let Some(exp) = planned {
            if exp != actual {
                report.findings.push(Finding::new("tap-parser", "TAP002", Severity::Warning, rel, 1, 1, format!("TAP plan expected {exp} test(s) but saw {actual}")));
            }
        }
    })
}

pub fn run_go_test_json(args: &ToolArgs) -> Result<ToolReport, String> {
    scan("go-test-json", args, |p| name_lower(p).contains("go-test") && ext_lower(p) == "json", |rel, text, report| {
        for (i, line) in text.lines().enumerate() {
            let t = line.trim();
            if t.is_empty() { continue; }
            if let Ok(v) = serde_json::from_str::<serde_json::Value>(t) {
                if v["Action"].as_str() == Some("fail") {
                    let pkg = v["Package"].as_str().unwrap_or("");
                    let test = v["Test"].as_str().unwrap_or("<package>");
                    report.findings.push(Finding::new("go-test-json", "GT001", Severity::Error, rel, i + 1, 1, format!("Go test failed: {pkg}::{test}")));
                }
            } else if t.contains("\"Action\":\"fail\"") {
                report.findings.push(Finding::new("go-test-json", "GT001", Severity::Error, rel, i + 1, 1, "Go test failure event"));
            }
        }
    })
}

pub fn run_cargo_test_audit(args: &ToolArgs) -> Result<ToolReport, String> {
    scan("cargo-test-audit", args, |p| ext_lower(p) == "rs" && is_test_file(p), |rel, text, report| {
        for (i, line) in text.lines().enumerate() {
            if line.trim().starts_with("#[ignore") {
                report.findings.push(Finding::new("cargo-test-audit", "CT001", Severity::Info, rel, i + 1, 1, "ignored Rust test; document reason or re-enable"));
            }
        }
    })
}

pub fn run_jest_summary(args: &ToolArgs) -> Result<ToolReport, String> {
    scan("jest-summary", args, |p| name_lower(p).contains("coverage-summary") && ext_lower(p) == "json", |rel, text, report| {
        if text.contains("\"pct\":0") || text.contains("\"pct\": 0") {
            report.findings.push(Finding::new("jest-summary", "JS001", Severity::Warning, rel, 1, 1, "Jest coverage summary reports 0% entries"));
        }
    })
}

pub fn run_snapshot_drift(args: &ToolArgs) -> Result<ToolReport, String> {
    scan("snapshot-drift", args, |p| matches!(ext_lower(p).as_str(), "snap" | "snapshot"), |rel, text, report| {
        if text.len() > 128 * 1024 {
            report.findings.push(Finding::new("snapshot-drift", "SN001", Severity::Warning, rel, 1, 1, format!("large snapshot file ({} bytes); consider targeted assertions", text.len())));
        }
    })
}

pub fn run_flaky_marker_scan(args: &ToolArgs) -> Result<ToolReport, String> {
    scan("flaky-marker-scan", args, is_test_file, |rel, text, report| {
        for (i, line) in text.lines().enumerate() {
            let l = line.to_ascii_lowercase();
            if l.contains("flaky") || l.contains("@retry") || l.contains("thread::sleep(") {
                report.findings.push(Finding::new("flaky-marker-scan", "FL001", Severity::Info, rel, i + 1, 1, "potential flakiness indicator (flaky/retry/sleep)"));
            }
        }
    })
}

pub fn run_skipped_test_audit(args: &ToolArgs) -> Result<ToolReport, String> {
    scan("skipped-test-audit", args, is_test_file, |rel, text, report| {
        for (i, line) in text.lines().enumerate() {
            for pat in [".skip(", "xit(", "xdescribe(", "@Ignore", "@Disabled", "pytest.mark.skip"] {
                if line.contains(pat) {
                    report.findings.push(Finding::new("skipped-test-audit", "SK001", Severity::Info, rel, i + 1, 1, format!("skipped test marker '{pat}'")));
                }
            }
        }
    })
}

pub fn run_focused_test_guard(args: &ToolArgs) -> Result<ToolReport, String> {
    scan("focused-test-guard", args, is_test_file, |rel, text, report| {
        for (i, line) in text.lines().enumerate() {
            for pat in [".only(", "fit(", "fdescribe("] {
                if line.contains(pat) {
                    report.findings.push(Finding::new("focused-test-guard", "FT001", Severity::Error, rel, i + 1, 1, format!("focused test '{pat}' disables the rest of the suite")));
                }
            }
        }
    })
}

pub fn run_empty_test_finder(args: &ToolArgs) -> Result<ToolReport, String> {
    scan("empty-test-finder", args, is_test_file, |rel, text, report| {
        for (i, line) in text.lines().enumerate() {
            if (line.contains("fn test_") || line.contains("it(") || line.contains("test(")) && line.contains("{}") {
                report.findings.push(Finding::new("empty-test-finder", "ET001", Severity::Warning, rel, i + 1, 1, "empty test body detected"));
            }
        }
    })
}

pub fn run_test_naming_lint(args: &ToolArgs) -> Result<ToolReport, String> {
    scan("test-naming-lint", args, is_test_file, |rel, _text, report| {
        let name = std::path::Path::new(rel).file_name().and_then(|s| s.to_str()).unwrap_or("");
        if name.contains(' ') {
            report.findings.push(Finding::new("test-naming-lint", "TN001", Severity::Warning, rel, 1, 1, "test file name contains spaces"));
        }
    })
}

pub fn run_mock_cleanup_lint(args: &ToolArgs) -> Result<ToolReport, String> {
    scan("mock-cleanup-lint", args, is_test_file, |rel, text, report| {
        if (text.contains("jest.spyOn(") || text.contains("vi.spyOn(")) && !text.contains("restoreAllMocks") && !text.contains("mockRestore") {
            report.findings.push(Finding::new("mock-cleanup-lint", "MC001", Severity::Warning, rel, 1, 1, "spyOn used without restoreAllMocks/mockRestore cleanup"));
        }
    })
}

pub fn run_fixture_size_audit(args: &ToolArgs) -> Result<ToolReport, String> {
    scan("fixture-size-audit", args, |p| p.to_string_lossy().replace('\\', "/").contains("/fixtures/"), |rel, text, report| {
        if text.len() > 256 * 1024 {
            report.findings.push(Finding::new("fixture-size-audit", "FX001", Severity::Info, rel, 1, 1, format!("large test fixture ({} bytes)", text.len())));
        }
    })
}

pub fn run_bench_baseline_check(args: &ToolArgs) -> Result<ToolReport, String> {
    scan("bench-baseline-check", args, |p| name_lower(p).contains("bench") && ext_lower(p) == "json", |rel, text, report| {
        if !serde_json::from_str::<serde_json::Value>(text).is_ok() {
            report.findings.push(Finding::new("bench-baseline-check", "BB001", Severity::Error, rel, 1, 1, "benchmark baseline JSON is invalid"));
        }
    })
}

pub fn run_pact_contract_lint(args: &ToolArgs) -> Result<ToolReport, String> {
    scan("pact-contract-lint", args, |p| name_lower(p).contains("pact") && ext_lower(p) == "json", |rel, text, report| {
        for req in ["\"consumer\"", "\"provider\"", "\"interactions\""] {
            if !text.contains(req) {
                report.findings.push(Finding::new("pact-contract-lint", "PC001", Severity::Error, rel, 1, 1, format!("Pact contract missing {req}")));
            }
        }
    })
}

pub fn run_openapi_example_lint(args: &ToolArgs) -> Result<ToolReport, String> {
    scan("openapi-example-lint", args, |p| (name_lower(p).contains("openapi") || name_lower(p).contains("swagger")) && matches!(ext_lower(p).as_str(), "yaml" | "yml" | "json"), |rel, text, report| {
        if !text.contains("example") && !text.contains("examples") {
            report.findings.push(Finding::new("openapi-example-lint", "OE001", Severity::Info, rel, 1, 1, "OpenAPI specification has no example payloads"));
        }
    })
}

pub fn run_golden_file_audit(args: &ToolArgs) -> Result<ToolReport, String> {
    scan("golden-file-audit", args, |p| matches!(ext_lower(p).as_str(), "golden" | "expected"), |rel, text, report| {
        if text.is_empty() {
            report.findings.push(Finding::new("golden-file-audit", "GF001", Severity::Warning, rel, 1, 1, "empty golden/expected test file"));
        }
    })
}
