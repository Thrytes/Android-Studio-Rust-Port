//! Batch O: 20 pure-Rust Build & Project Tooling static checks.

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

pub fn run_cargo_toml_audit(args: &ToolArgs) -> Result<ToolReport, String> {
    scan("cargo-toml-audit", args, |p| name_lower(p) == "cargo.toml", |rel, text, report| {
        if text.contains("[package]") && !text.contains("license") {
            report.findings.push(Finding::new("cargo-toml-audit", "CG001", Severity::Info, rel, 1, 1, "Cargo.toml [package] missing license/license-file"));
        }
        if text.contains("= \"*\"") {
            report.findings.push(Finding::new("cargo-toml-audit", "CG002", Severity::Warning, rel, 1, 1, "wildcard dependency version '*' is forbidden on crates.io"));
        }
        if !text.contains("edition") && text.contains("[package]") {
            report.findings.push(Finding::new("cargo-toml-audit", "CG003", Severity::Warning, rel, 1, 1, "Cargo.toml missing explicit Rust edition"));
        }
    })
}

pub fn run_npm_scripts_lint(args: &ToolArgs) -> Result<ToolReport, String> {
    scan("npm-scripts-lint", args, |p| name_lower(p) == "package.json", |rel, text, report| {
        if text.contains("\"scripts\"") && !text.contains("\"test\"") {
            report.findings.push(Finding::new("npm-scripts-lint", "NS001", Severity::Info, rel, 1, 1, "package.json scripts block missing 'test' script"));
        }
        if text.contains("rm -rf /") {
            report.findings.push(Finding::new("npm-scripts-lint", "NS002", Severity::Error, rel, 1, 1, "dangerous 'rm -rf /' command in package.json"));
        }
    })
}

pub fn run_makefile_targets(args: &ToolArgs) -> Result<ToolReport, String> {
    scan("makefile-targets", args, |p| name_lower(p) == "makefile" || ext_lower(p) == "mk", |rel, text, report| {
        let mut seen = HashSet::new();
        for (i, line) in text.lines().enumerate() {
            if !line.starts_with('\t') && !line.trim().starts_with('#') && line.contains(':') && !line.contains(":=") {
                if let Some((target, _)) = line.split_once(':') {
                    let t = target.trim();
                    if !t.is_empty() && !t.starts_with('.') && !seen.insert(t.to_string()) {
                        report.findings.push(Finding::new("makefile-targets", "MK001", Severity::Warning, rel, i + 1, 1, format!("duplicate Makefile target '{t}'")));
                    }
                }
            }
        }
    })
}

pub fn run_cmake_lint(args: &ToolArgs) -> Result<ToolReport, String> {
    scan("cmake-lint", args, |p| name_lower(p) == "cmakelists.txt" || ext_lower(p) == "cmake", |rel, text, report| {
        if name_lower(std::path::Path::new(rel)) == "cmakelists.txt" && !text.contains("cmake_minimum_required") {
            report.findings.push(Finding::new("cmake-lint", "CM001", Severity::Warning, rel, 1, 1, "CMakeLists.txt missing cmake_minimum_required()"));
        }
        for (i, line) in text.lines().enumerate() {
            if line.contains("include_directories(") && !line.contains('#') {
                report.findings.push(Finding::new("cmake-lint", "CM002", Severity::Info, rel, i + 1, 1, "prefer target_include_directories() over global include_directories()"));
            }
        }
    })
}

pub fn run_bazel_build_lint(args: &ToolArgs) -> Result<ToolReport, String> {
    scan("bazel-build-lint", args, |p| {
        let n = name_lower(p);
        n == "build" || n == "build.bazel" || n == "workspace"
    }, |rel, text, report| {
        for (i, line) in text.lines().enumerate() {
            if line.contains("glob([\"**/*\"])") {
                report.findings.push(Finding::new("bazel-build-lint", "BZ001", Severity::Warning, rel, i + 1, 1, "avoid overly broad glob([\"**/*\"]) in Bazel BUILD"));
            }
        }
    })
}

pub fn run_meson_lint(args: &ToolArgs) -> Result<ToolReport, String> {
    scan("meson-lint", args, |p| name_lower(p) == "meson.build", |rel, text, report| {
        if !text.contains("project(") {
            report.findings.push(Finding::new("meson-lint", "MS001", Severity::Warning, rel, 1, 1, "root meson.build missing project() call"));
        }
    })
}

pub fn run_gha_workflow_lint(args: &ToolArgs) -> Result<ToolReport, String> {
    scan("gha-workflow-lint", args, |p| {
        let s = p.to_string_lossy().replace('\\', "/");
        s.contains(".github/workflows/") && matches!(ext_lower(p).as_str(), "yml" | "yaml")
    }, |rel, text, report| {
        let uncommented: Vec<(usize, &str)> = text
            .lines()
            .enumerate()
            .map(|(i, l)| (i + 1, l.split('#').next().unwrap_or("")))
            .filter(|(_, c)| !c.trim().is_empty())
            .collect();
        if !uncommented.iter().any(|(_, c)| c.trim_start().starts_with("on:")) {
            report.findings.push(Finding::new("gha-workflow-lint", "GH001", Severity::Error, rel, 1, 1, "GitHub Actions workflow missing 'on:' trigger"));
        }
        if !uncommented.iter().any(|(_, c)| c.trim_start().starts_with("jobs:")) {
            report.findings.push(Finding::new("gha-workflow-lint", "GH002", Severity::Error, rel, 1, 1, "GitHub Actions workflow missing 'jobs:' block"));
        }
        for (ln, code) in &uncommented {
            if code.contains("uses:") && (code.contains("@master") || code.contains("@main") || code.contains("@HEAD")) {
                report.findings.push(Finding::new("gha-workflow-lint", "GH003", Severity::Warning, rel, *ln, 1, "pin GitHub Action to a release tag or commit SHA instead of @main/@master/@HEAD"));
            }
        }
        if !uncommented.iter().any(|(_, c)| c.trim_start().starts_with("permissions:")) {
            report.findings.push(Finding::new("gha-workflow-lint", "GH004", Severity::Info, rel, 1, 1, "workflow omits explicit top-level 'permissions:' block"));
        }
    })
}

pub fn run_gitlab_ci_lint(args: &ToolArgs) -> Result<ToolReport, String> {
    scan("gitlab-ci-lint", args, |p| name_lower(p) == ".gitlab-ci.yml", |rel, text, report| {
        if !text.contains("stages:") && !text.contains("script:") {
            report.findings.push(Finding::new("gitlab-ci-lint", "GL001", Severity::Warning, rel, 1, 1, ".gitlab-ci.yml missing stages or script definitions"));
        }
    })
}

pub fn run_circleci_lint(args: &ToolArgs) -> Result<ToolReport, String> {
    scan("circleci-lint", args, |p| p.to_string_lossy().replace('\\', "/").contains(".circleci/config"), |rel, text, report| {
        if !text.contains("version:") {
            report.findings.push(Finding::new("circleci-lint", "CC001", Severity::Error, rel, 1, 1, "CircleCI config missing version field"));
        }
    })
}

pub fn run_jenkinsfile_lint(args: &ToolArgs) -> Result<ToolReport, String> {
    scan("jenkinsfile-lint", args, |p| name_lower(p) == "jenkinsfile", |rel, text, report| {
        if !text.contains("pipeline") && !text.contains("node") {
            report.findings.push(Finding::new("jenkinsfile-lint", "JF001", Severity::Warning, rel, 1, 1, "Jenkinsfile missing pipeline {} or node {} block"));
        }
    })
}

pub fn run_docker_compose_lint(args: &ToolArgs) -> Result<ToolReport, String> {
    scan("docker-compose-lint", args, |p| {
        let n = name_lower(p);
        (n.contains("docker-compose") || n == "compose.yml" || n == "compose.yaml") && matches!(ext_lower(p).as_str(), "yml" | "yaml")
    }, |rel, text, report| {
        if !text.contains("services:") {
            report.findings.push(Finding::new("docker-compose-lint", "DC001", Severity::Error, rel, 1, 1, "Compose file missing 'services:' block"));
        }
        for (i, line) in text.lines().enumerate() {
            let code = line.split('#').next().unwrap_or("");
            if code.trim().starts_with("image:") && code.contains(":latest") {
                report.findings.push(Finding::new("docker-compose-lint", "DC002", Severity::Warning, rel, i + 1, 1, "avoid ':latest' Docker image tag for reproducible deploys"));
            }
            if code.contains("privileged: true") {
                report.findings.push(Finding::new("docker-compose-lint", "DC003", Severity::Warning, rel, i + 1, 1, "container runs with privileged: true"));
            }
        }
    })
}

pub fn run_procfile_lint(args: &ToolArgs) -> Result<ToolReport, String> {
    scan("procfile-lint", args, |p| name_lower(p) == "procfile", |rel, text, report| {
        for (i, line) in text.lines().enumerate() {
            let t = line.trim();
            if !t.is_empty() && !t.starts_with('#') && !t.contains(':') {
                report.findings.push(Finding::new("procfile-lint", "PF001", Severity::Error, rel, i + 1, 1, "Procfile line missing 'process: command' colon"));
            }
        }
    })
}

pub fn run_skaffold_lint(args: &ToolArgs) -> Result<ToolReport, String> {
    scan("skaffold-lint", args, |p| name_lower(p).starts_with("skaffold") && matches!(ext_lower(p).as_str(), "yml" | "yaml"), |rel, text, report| {
        if !text.contains("apiVersion:") {
            report.findings.push(Finding::new("skaffold-lint", "SKF001", Severity::Error, rel, 1, 1, "skaffold.yaml missing apiVersion"));
        }
    })
}

pub fn run_nix_flake_lint(args: &ToolArgs) -> Result<ToolReport, String> {
    scan("nix-flake-lint", args, |p| name_lower(p) == "flake.nix", |rel, text, report| {
        if !text.contains("outputs") {
            report.findings.push(Finding::new("nix-flake-lint", "NX001", Severity::Error, rel, 1, 1, "flake.nix missing outputs function"));
        }
    })
}

pub fn run_runtime_version_lint(args: &ToolArgs) -> Result<ToolReport, String> {
    scan("runtime-version-lint", args, |p| matches!(name_lower(p).as_str(), ".nvmrc" | ".node-version" | ".python-version" | ".ruby-version"), |rel, text, report| {
        let trimmed = text.trim();
        if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("latest") {
            report.findings.push(Finding::new("runtime-version-lint", "RV001", Severity::Warning, rel, 1, 1, "pin an explicit runtime version instead of empty/latest"));
        }
    })
}

pub fn run_monorepo_audit(args: &ToolArgs) -> Result<ToolReport, String> {
    scan("monorepo-audit", args, |p| matches!(name_lower(p).as_str(), "pnpm-workspace.yaml" | "turbo.json" | "nx.json"), |rel, text, report| {
        if text.trim().is_empty() {
            report.findings.push(Finding::new("monorepo-audit", "MR001", Severity::Warning, rel, 1, 1, "empty monorepo workspace config"));
        }
    })
}

pub fn run_deprecation_scan(args: &ToolArgs) -> Result<ToolReport, String> {
    scan("deprecation-scan", args, |p| matches!(ext_lower(p).as_str(), "rs" | "kt" | "java" | "ts" | "js" | "py" | "dart"), |rel, text, report| {
        for (i, line) in text.lines().enumerate() {
            if line.contains("@Deprecated") || line.contains("@deprecated") || line.contains("#[deprecated") {
                report.findings.push(Finding::new("deprecation-scan", "DP001", Severity::Info, rel, i + 1, 1, "deprecated API declaration"));
            }
        }
    })
}

pub fn run_gitignore_audit(args: &ToolArgs) -> Result<ToolReport, String> {
    scan("gitignore-audit", args, |p| name_lower(p) == ".gitignore", |rel, text, report| {
        for pat in [".env", "node_modules", "target/"] {
            if !text.contains(pat) {
                report.findings.push(Finding::new("gitignore-audit", "GI001", Severity::Info, rel, 1, 1, format!(".gitignore does not explicitly list '{pat}'")));
            }
        }
    })
}

pub fn run_semver_advisor(args: &ToolArgs) -> Result<ToolReport, String> {
    scan("semver-advisor", args, |p| matches!(name_lower(p).as_str(), "cargo.toml" | "package.json" | "pubspec.yaml"), |rel, text, report| {
        if text.contains("0.0.0") {
            report.findings.push(Finding::new("semver-advisor", "SV001", Severity::Info, rel, 1, 1, "package version is 0.0.0 placeholder"));
        }
    })
}

pub fn run_env_example_check(args: &ToolArgs) -> Result<ToolReport, String> {
    scan("env-example-check", args, |p| name_lower(p) == ".env.example", |rel, text, report| {
        for (i, line) in text.lines().enumerate() {
            let t = line.trim();
            if t.is_empty() || t.starts_with('#') { continue; }
            if let Some((k, v)) = t.split_once('=') {
                if (k.contains("SECRET") || k.contains("TOKEN") || k.contains("KEY")) && v.len() > 24 && !v.contains("your_") && !v.contains("CHANGE_ME") {
                    report.findings.push(Finding::new("env-example-check", "EE001", Severity::Warning, rel, i + 1, 1, format!(".env.example key '{k}' looks like a real secret value")));
                }
            }
        }
    })
}
