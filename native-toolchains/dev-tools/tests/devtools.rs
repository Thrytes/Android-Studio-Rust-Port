//! Realistic integration tests for all 18 Batch C tools in `rstudio-devtools`.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use rstudio_devtools::{manifest, self_check, tools, util::ToolArgs};

static NEXT: AtomicUsize = AtomicUsize::new(0);

struct Scratch(PathBuf);

impl Scratch {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!(
            "rstudio-devtools-test-{}-{}-{name}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }
    fn path(&self) -> &Path {
        &self.0
    }
    fn write(&self, rel: &str, content: &str) -> PathBuf {
        let p = self.0.join(rel);
        if let Some(parent) = p.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(&p, content).unwrap();
        p
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn args(paths: &[String]) -> ToolArgs {
    ToolArgs::parse(paths)
}

#[test]
fn self_test_and_manifests_cover_98_tools() {
    assert_eq!(manifest::TOOLS.len(), 308);
    let report = self_check();
    assert!(report.ok, "{:?}", report.errors);
    for spec in manifest::TOOLS {
        let text = manifest::tool_manifest(spec);
        assert!(text.contains(&format!("id = \"{}\"", spec.catalog_id)));
        assert!(text.contains("[contributes.toolwindows."));
        assert!(text.contains("[contributes.run."));
        assert!(text.contains(&format!("rstudio-devtools {}", spec.subcommand)));
    }
}

#[test]
fn editorconfig_checker_validates_and_fixes() {
    let s = Scratch::new("ec");
    s.write(
        ".editorconfig",
        "root = true\n[*]\nend_of_line = lf\ninsert_final_newline = true\ntrim_trailing_whitespace = true\nindent_style = space\nindent_size = 2\n",
    );
    let bad = s.write("app.txt", "ok   \r\n\tindented");
    let r = tools::editorconfig::run(&args(&[s.path().to_string_lossy().into()])).unwrap();
    let rules: Vec<_> = r.findings.iter().map(|f| f.rule.as_str()).collect();
    assert!(rules.contains(&"end_of_line"), "{rules:?}");
    assert!(rules.contains(&"insert_final_newline"), "{rules:?}");
    assert!(rules.contains(&"trim_trailing_whitespace"), "{rules:?}");
    assert!(rules.contains(&"indent_style"), "{rules:?}");

    let fix_args = ToolArgs::parse(&["--fix".into(), bad.to_string_lossy().into()]);
    tools::editorconfig::run(&fix_args).unwrap();
    let fixed = fs::read_to_string(&bad).unwrap();
    assert_eq!(fixed, "ok\n\tindented\n");
}

#[test]
fn markdownlint_linkcheck_and_mdformat_work() {
    let s = Scratch::new("md");
    s.write("other.md", "# Other\n\n## Details\n");
    let doc = s.write(
        "README.md",
        "# Title  \n\n\n### Skipped\n\n#Title\n\n- a\n* b\n\n![](img.png)\n\nSee [good](other.md#details) and [bad](missing.md) and [bad-anchor](#nope) and [ext](https://example.com).\n\n```\n# ignored inside fence\n",
    );
    let lint = tools::markdown::run_lint(&args(&[doc.to_string_lossy().into()])).unwrap();
    let rules: Vec<_> = lint.findings.iter().map(|f| f.rule.as_str()).collect();
    assert!(rules.contains(&"MD001"), "{rules:?}");
    assert!(rules.contains(&"MD004"), "{rules:?}");
    assert!(rules.contains(&"MD012"), "{rules:?}");
    assert!(rules.contains(&"MD018"), "{rules:?}");
    assert!(rules.contains(&"MD040"), "{rules:?}");
    assert!(rules.contains(&"MD045"), "{rules:?}");

    let links = tools::markdown::run_link_check(&args(&[s.path().to_string_lossy().into()])).unwrap();
    assert_eq!(links.findings.len(), 3, "{:?}", links.findings);
    assert!(links.findings.iter().any(|f| f.message.contains("img.png")));
    assert!(links.findings.iter().any(|f| f.message.contains("missing.md")));
    assert!(links.findings.iter().any(|f| f.message.contains("#nope")));
    assert!(links.skipped.iter().any(|n| n.contains("external URL")));

    let messy = s.write("fmt.md", "#   Heading   \r\n\r\n\r\nBody   \r\n```\nkeep   spaces\n```");
    let check = tools::markdown::run_format(&ToolArgs::parse(&[
        "--check".into(),
        messy.to_string_lossy().into(),
    ]))
    .unwrap();
    assert_eq!(check.status_code(), 1);
    tools::markdown::run_format(&ToolArgs::parse(&[
        "--fix".into(),
        messy.to_string_lossy().into(),
    ]))
    .unwrap();
    let formatted = fs::read_to_string(&messy).unwrap();
    assert_eq!(formatted, "# Heading\n\nBody\n```\nkeep   spaces\n```\n");
    // Idempotent.
    let recheck = tools::markdown::run_format(&ToolArgs::parse(&[
        "--check".into(),
        messy.to_string_lossy().into(),
    ]))
    .unwrap();
    assert_eq!(recheck.status_code(), 0);
}

#[test]
fn codespell_typos_and_alex_detect_findings() {
    let s = Scratch::new("spell");
    s.write("note.md", "We recieve the whitelist item and teh value.\n<!-- alex ignore -->\nblacklist\n");
    s.write("code.rs", "fn recievePacket() {}\n");

    let cs = tools::spell::run_codespell(&args(&[s.path().to_string_lossy().into()])).unwrap();
    assert_eq!(cs.status_code(), 65);
    assert!(cs.findings.iter().any(|f| f.message.contains("recieve")));
    assert!(cs.findings.iter().any(|f| f.message.contains("teh")));

    let ty = tools::spell::run_typos(&args(&[s.path().to_string_lossy().into()])).unwrap();
    assert_eq!(ty.status_code(), 2);
    assert!(ty.findings.iter().any(|f| f.file == "code.rs" && f.message.contains("recieve")));

    let ax = tools::spell::run_alex(&args(&[s.path().to_string_lossy().into()])).unwrap();
    assert_eq!(ax.findings.len(), 1, "{:?}", ax.findings);
    assert!(ax.findings[0].message.contains("allowlist"));
}

#[test]
fn doc8_and_rstcheck_validate_rst() {
    let s = Scratch::new("rst");
    let p = s.write(
        "guide.rst",
        "A Very Long Heading\n=====\n\nLine with ``unclosed literal and trailing space   \n\tindented\n.. bad directive name!:: foo\n",
    );
    let d8 = tools::rst::run_doc8(&args(&[p.to_string_lossy().into()])).unwrap();
    let d8_rules: Vec<_> = d8.findings.iter().map(|f| f.rule.as_str()).collect();
    assert!(d8_rules.contains(&"D002"), "{d8_rules:?}");
    assert!(d8_rules.contains(&"D003"), "{d8_rules:?}");

    let rc = tools::rst::run_rstcheck(&args(&[p.to_string_lossy().into()])).unwrap();
    let rc_rules: Vec<_> = rc.findings.iter().map(|f| f.rule.as_str()).collect();
    assert!(rc_rules.contains(&"title-underline-short"), "{rc_rules:?}");
    assert!(rc_rules.contains(&"inline-literal-mismatch"), "{rc_rules:?}");
    assert!(rc_rules.contains(&"malformed-directive"), "{rc_rules:?}");
}

#[test]
fn yamllint_and_yamlfmt_handle_real_yaml() {
    let s = Scratch::new("yaml");
    let bad = s.write("app.yaml", "name: api\nname: dup\nenabled: yes\nitems: [a, b  \n");
    let r = tools::yaml::run_lint(&args(&[bad.to_string_lossy().into()])).unwrap();
    let rules: Vec<_> = r.findings.iter().map(|f| f.rule.as_str()).collect();
    assert!(rules.contains(&"key-duplicates"), "{rules:?}");
    assert!(rules.contains(&"truthy"), "{rules:?}");
    assert!(rules.contains(&"syntax"), "{rules:?}");
    assert!(rules.contains(&"trailing-spaces"), "{rules:?}");

    let messy = s.write("cfg.yaml", "host:   localhost   \r\n\r\n\r\nnote: |\r\n  keep:   spacing\r\n");
    tools::yaml::run_format(&ToolArgs::parse(&["--fix".into(), messy.to_string_lossy().into()])).unwrap();
    let out = fs::read_to_string(&messy).unwrap();
    assert_eq!(out, "host: localhost\n\nnote: |\n  keep:   spacing\n");
}

#[test]
fn xmllint_and_html_linters_validate_markup() {
    let s = Scratch::new("markup");
    let xml = s.write("bad.xml", "<root><item a=\"1\" a=\"2\">x & y</wrong></root>");
    let xr = tools::xml::run(&args(&[xml.to_string_lossy().into()])).unwrap();
    let xrules: Vec<_> = xr.findings.iter().map(|f| f.rule.as_str()).collect();
    assert!(xrules.contains(&"duplicate-attribute"), "{xrules:?}");
    assert!(xrules.contains(&"unescaped-entity"), "{xrules:?}");
    assert!(xrules.contains(&"tag-mismatch"), "{xrules:?}");

    let html = s.write(
        "index.html",
        "<html><body><DIV id=\"a\" id=\"a\"><img src=\"x.png\"><p><div>bad</div></p><button>go</button></DIV></body></html>",
    );
    let hh = tools::html::run_htmlhint(&args(&[html.to_string_lossy().into()])).unwrap();
    assert!(hh.findings.iter().any(|f| f.rule == "alt-require"));
    assert!(hh.findings.iter().any(|f| f.rule == "title-require"));
    let hv = tools::html::run_html_validate(&args(&[html.to_string_lossy().into()])).unwrap();
    assert!(hv.findings.iter().any(|f| f.rule == "html-has-lang"));
    assert!(hv.findings.iter().any(|f| f.rule == "require-button-type"));
    assert!(hv.findings.iter().any(|f| f.rule == "element-permitted-content"));
}

#[test]
fn hadolint_gitleaks_checkmake_and_sqlfluff_work() {
    let s = Scratch::new("ops");
    let df = s.write(
        "Dockerfile",
        "FROM ubuntu:latest\nMAINTAINER me\nADD app.txt /app/\nRUN apt-get install -y curl | cat\nUSER root\nCMD echo hi\n",
    );
    let dr = tools::dockerfile::run(&args(&[df.to_string_lossy().into()])).unwrap();
    let drules: Vec<_> = dr.findings.iter().map(|f| f.rule.as_str()).collect();
    for expected in ["DL3007", "DL4000", "DL3020", "DL3015", "DL3009", "DL4006", "DL3002", "DL3025"] {
        assert!(drules.contains(&expected), "missing {expected} in {drules:?}");
    }

    let sec = s.write(
        "leak.env",
        "AWS=AKIAIOSFODNN7EXAMPLE\nOK=AKIAIOSFODNN7EXAMPLE # gitleaks:allow\n",
    );
    let sr = tools::secrets::run(&args(&[sec.to_string_lossy().into()])).unwrap();
    assert_eq!(sr.findings.len(), 1);
    assert!(!sr.findings[0].message.contains("AKIAIOSFODNN7EXAMPLE"), "must mask secret");

    let mk = s.write("Makefile", "build:\n  echo hi\n");
    let mr = tools::makefile::run(&args(&[mk.to_string_lossy().into()])).unwrap();
    assert!(mr.findings.iter().any(|f| f.rule == "recipe-indent"));
    assert!(mr.findings.iter().any(|f| f.rule == "minphony"));

    let sql = s.write("q.sql", "SELECT * from users WHERE (id = 1\n");
    let qr = tools::sql::run(&args(&[sql.to_string_lossy().into()])).unwrap();
    let qrules: Vec<_> = qr.findings.iter().map(|f| f.rule.as_str()).collect();
    assert!(qrules.contains(&"AM04"), "{qrules:?}");
    assert!(qrules.contains(&"CP01"), "{qrules:?}");
    assert!(qrules.contains(&"PRS"), "{qrules:?}");
}

#[test]
fn batch_d_python_jvm_cpp_shell_css_and_trufflehog_work() {
    let s = Scratch::new("batch_d");
    let py = s.write(
        "app.py",
        "import requests\nimport os\n\ndef risky(items=[]):\n    try:\n        return eval('1+1')\n    except:\n        if True and False or True:\n            pass\n        if True and False or True:\n            pass\n        if True and False or True:\n            pass\n        if True and False or True:\n            pass\n",
    );
    let p_args = args(&[py.to_string_lossy().into()]);
    let pcs = tools::python::run_pycodestyle(&p_args).unwrap();
    assert!(pcs.findings.iter().any(|f| f.rule == "E302" || f.rule == "W292"));
    let pfl = tools::python::run_pyflakes(&p_args).unwrap();
    assert!(pfl.findings.iter().any(|f| f.rule == "F401"));
    assert!(pfl.findings.iter().any(|f| f.rule == "E722"));
    assert!(pfl.findings.iter().any(|f| f.rule == "B006"));
    let f8 = tools::python::run_flake8(&p_args).unwrap();
    assert!(f8.findings.len() > pfl.findings.len());
    let pds = tools::python::run_pydocstyle(&p_args).unwrap();
    assert!(pds.findings.iter().any(|f| f.rule == "D100"));
    assert!(pds.findings.iter().any(|f| f.rule == "D103"));
    let inter = tools::python::run_interrogate(&p_args).unwrap();
    assert_eq!(inter.status_code(), 1);
    let rad = tools::python::run_radon(&p_args).unwrap();
    assert!(!rad.findings.is_empty());
    let xen = tools::python::run_xenon(&p_args).unwrap();
    assert_eq!(xen.status_code(), 1);
    let ban = tools::python::run_bandit(&p_args).unwrap();
    assert!(ban.findings.iter().any(|f| f.rule == "B307"));
    let iso = tools::python::run_isort(&ToolArgs::parse(&["--check".into(), py.to_string_lossy().into()])).unwrap();
    assert_eq!(iso.status_code(), 1);
    tools::python::run_isort(&ToolArgs::parse(&["--fix".into(), py.to_string_lossy().into()])).unwrap();
    let sorted = fs::read_to_string(&py).unwrap();
    assert!(sorted.starts_with("import os\n\nimport requests\n"), "{sorted}");

    let af = s.write("unused.py", "import json\nx = 1\n");
    tools::python::run_autoflake(&ToolArgs::parse(&["--fix".into(), af.to_string_lossy().into()])).unwrap();
    assert_eq!(fs::read_to_string(&af).unwrap(), "x = 1\n");

    let cpp = s.write("main.cpp", "int main(){\nreturn 0;\n}\n");
    tools::brace::run_clang_format(&ToolArgs::parse(&["--fix".into(), cpp.to_string_lossy().into()])).unwrap();
    assert_eq!(fs::read_to_string(&cpp).unwrap(), "int main(){\n  return 0;\n}\n");

    let java = s.write("Main.java", "import java.util.*;\nclass Main {\n  void f() { try {} catch (Exception e) {} }\n}\n");
    let cs = tools::brace::run_checkstyle(&args(&[java.to_string_lossy().into()])).unwrap();
    assert!(cs.findings.iter().any(|f| f.rule == "AvoidStarImport"));
    assert!(cs.findings.iter().any(|f| f.rule == "EmptyCatchBlock"));
    tools::brace::run_google_java_format(&ToolArgs::parse(&["--fix".into(), java.to_string_lossy().into()])).unwrap();

    let kt = s.write("App.kt", "import kotlin.io.*\nfun hi() {\nprintln(\"x\");\n}\n");
    let kl = tools::brace::run_ktlint(&args(&[kt.to_string_lossy().into()])).unwrap();
    assert!(kl.findings.iter().any(|f| f.rule == "no-wildcard-imports"));
    assert!(kl.findings.iter().any(|f| f.rule == "no-semi"));
    let dk = tools::brace::run_detekt(&args(&[kt.to_string_lossy().into()])).unwrap();
    assert!(dk.findings.iter().any(|f| f.rule == "ForbiddenMethodCall"));
    tools::brace::run_ktfmt(&ToolArgs::parse(&["--fix".into(), kt.to_string_lossy().into()])).unwrap();
    assert!(fs::read_to_string(&kt).unwrap().contains("  println(\"x\");\n"));

    let sh = s.write("run.sh", "cd /app\necho $FOO\nif true; then\necho `date`\nfi\n");
    let sc = tools::shell::run_shellcheck(&args(&[sh.to_string_lossy().into()])).unwrap();
    let srules: Vec<_> = sc.findings.iter().map(|f| f.rule.as_str()).collect();
    for expected in ["SC2148", "SC2164", "SC2086", "SC2006"] {
        assert!(srules.contains(&expected), "missing {expected} in {srules:?}");
    }
    tools::shell::run_shfmt(&ToolArgs::parse(&["--fix".into(), sh.to_string_lossy().into()])).unwrap();
    assert!(fs::read_to_string(&sh).unwrap().contains("  echo `date`\n"));

    let css = s.write("style.css", ".empty {}\n.a {\n  color: #12;\n  color: red !important;\n}");
    let cr = tools::css::run(&args(&[css.to_string_lossy().into()])).unwrap();
    let crules: Vec<_> = cr.findings.iter().map(|f| f.rule.as_str()).collect();
    assert!(crules.contains(&"block-no-empty"), "{crules:?}");
    assert!(crules.contains(&"color-no-invalid-hex"), "{crules:?}");
    assert!(crules.contains(&"declaration-block-no-duplicate-properties"), "{crules:?}");
    assert!(crules.contains(&"declaration-no-important"), "{crules:?}");

    let th = s.write("cfg.txt", "DB=postgres://admin:s3cr3t@db.local/app\n");
    let tr = tools::secrets::run_trufflehog(&args(&[th.to_string_lossy().into()])).unwrap();
    assert!(tr.findings.iter().any(|f| f.rule == "uri-credentials"));
}

#[test]
fn batch_e_all_20_tools_detect_real_issues() {
    let s = Scratch::new("batch_e");
    let h = s.write("foo.h", "using namespace std;\nvoid f() { gets(buf); }\n#if 1\n");
    assert!(tools::cpp_java::run_cppcheck(&args(&[h.to_string_lossy().into()])).unwrap().findings.len() >= 2);
    assert!(tools::cpp_java::run_cpplint(&args(&[h.to_string_lossy().into()])).unwrap().findings.iter().any(|f| f.rule == "build/header_guard"));

    let j = s.write("Foo.java", "class Foo { void f() { System.out.println(\"x\"); if (a == \"b\") {} } }\n");
    assert!(tools::cpp_java::run_pmd(&args(&[j.to_string_lossy().into()])).unwrap().findings.len() >= 2);

    let lua = s.write("mod.lua", "function hi()\nlocal unused = 1\nprint('hi')\n");
    assert!(tools::langs::run_luacheck(&args(&[lua.to_string_lossy().into()])).unwrap().findings.iter().any(|f| f.rule == "E011"));
    assert_eq!(tools::langs::run_stylua(&ToolArgs::parse(&["--check".into(), lua.to_string_lossy().into()])).unwrap().status_code(), 1);

    let sol = s.write("Token.sol", "pragma solidity ^0.8.0;\ncontract T { function f() { require(tx.origin == msg.sender); } }\n");
    assert!(tools::langs::run_solhint(&args(&[sol.to_string_lossy().into()])).unwrap().findings.len() >= 2);

    let tex = s.write("doc.tex", "See \\ref{a} and \"hi\" ... $x\n\\begin{document}\n");
    assert!(tools::langs::run_chktex(&args(&[tex.to_string_lossy().into()])).unwrap().findings.len() >= 3);

    let nix = s.write("default.nix", "with pkgs; rec { a = if x then true else false; }\n");
    assert!(tools::langs::run_statix(&args(&[nix.to_string_lossy().into()])).unwrap().findings.len() >= 2);

    let proto = s.write("api.proto", "message bad_name {\n  string BadField = 1;\n}\n");
    assert!(tools::langs::run_protolint(&args(&[proto.to_string_lossy().into()])).unwrap().findings.len() >= 3);

    let md = s.write("prose.md", "This is obviously the the recieve TODO!\n");
    assert!(!tools::prose::run_cspell(&args(&[md.to_string_lossy().into()])).unwrap().findings.is_empty());
    assert!(tools::prose::run_vale(&args(&[md.to_string_lossy().into()])).unwrap().findings.len() >= 2);
    assert!(tools::prose::run_textlint(&args(&[md.to_string_lossy().into()])).unwrap().findings.len() >= 2);

    // Duplicate detection (jscpd).
    let dup_body = "let a = 1;\nlet b = 2;\nlet c = 3;\nlet d = 4;\nlet e = 5;\nlet f = 6;\n";
    s.write("dup1.rs", dup_body);
    s.write("dup2.rs", dup_body);
    assert!(!tools::analysis::run_jscpd(&args(&[s.path().to_string_lossy().into()])).unwrap().findings.is_empty());

    // Circular import detection (madge).
    s.write("a.js", "import './b';\n");
    s.write("b.js", "import './a';\n");
    assert!(!tools::analysis::run_madge(&args(&[s.path().to_string_lossy().into()])).unwrap().findings.is_empty());

    let k8s = s.write("deploy.yaml", "apiVersion: apps/v1\nkind: Deployment\nspec:\n  image: app:latest\n  privileged: true\n");
    assert!(tools::infra::run_kube_linter(&args(&[k8s.to_string_lossy().into()])).unwrap().findings.len() >= 3);

    let ans = s.write("site.yaml", "- hosts: all\n  become: yes\n  tasks:\n    - shell: echo hi\n");
    assert!(tools::infra::run_ansible_lint(&args(&[ans.to_string_lossy().into()])).unwrap().findings.len() >= 2);

    let oas = s.write("openapi.yaml", "openapi: 3.0.3\ninfo:\n  title: Demo\n  version: 1.0.0\n");
    assert!(tools::infra::run_spectral(&args(&[oas.to_string_lossy().into()])).unwrap().findings.len() >= 3);

    let tf = s.write("main.tf", "variable \"env\" {\nname = \"${var.x}\"\n}\nmodule \"vpc\" {\nsource = \"hashicorp/vpc\"\n}\n");
    assert_eq!(tools::infra::run_terraform_fmt(&ToolArgs::parse(&["--check".into(), tf.to_string_lossy().into()])).unwrap().status_code(), 3);
    assert!(tools::infra::run_tflint(&args(&[tf.to_string_lossy().into()])).unwrap().findings.len() >= 3);

    let tpl = s.write("page.jinja", "{% if ok %}\n<img src=\"x.png\" style=\"color:red\">\n{{ broken\n");
    assert!(tools::infra::run_djlint(&args(&[tpl.to_string_lossy().into()])).unwrap().findings.len() >= 3);
}

#[test]
fn batch_fg_all_40_tools_detect_real_issues() {
    let s = Scratch::new("batch_fg");
    let js = s.write("index.ts", "var x: any = 1;\nif (x == 2) { eval('x'); }\ndebugger;\n");
    let j_args = args(&[js.to_string_lossy().into()]);
    assert!(!tools::web_js::run_eslint(&j_args).unwrap().findings.is_empty());
    assert!(!tools::web_js::run_biome(&j_args).unwrap().findings.is_empty());
    assert!(!tools::web_js::run_oxlint(&j_args).unwrap().findings.is_empty());
    assert!(!tools::web_js::run_standard(&j_args).unwrap().findings.is_empty());
    assert!(!tools::web_js::run_xo(&j_args).unwrap().findings.is_empty());
    assert!(!tools::web_js::run_deno_lint(&j_args).unwrap().findings.is_empty());
    assert!(!tools::web_js::run_tsc(&j_args).unwrap().findings.is_empty());
    let fmt_js = s.write("bad.js", "function f(){\nreturn 1;\n}\n");
    assert_eq!(tools::web_js::run_prettier(&ToolArgs::parse(&["--check".into(), fmt_js.to_string_lossy().into()])).unwrap().status_code(), 1);
    assert_eq!(tools::web_js::run_deno_fmt(&ToolArgs::parse(&["--check".into(), fmt_js.to_string_lossy().into()])).unwrap().status_code(), 1);
    assert_eq!(tools::web_js::run_dprint(&ToolArgs::parse(&["--check".into(), fmt_js.to_string_lossy().into()])).unwrap().status_code(), 1);

    s.write("package.json", "{\"dependencies\":{\"lodash\":\"^4.0.0\"}}\n");
    assert!(!tools::web_js::run_depcheck(&args(&[s.path().to_string_lossy().into()])).unwrap().findings.is_empty());

    let py = s.write("mod.py", "def dead(x: int = None):   \n return eval('1')\n\n\n");
    let p_args = args(&[py.to_string_lossy().into()]);
    assert!(!tools::python_ext::run_vulture(&p_args).unwrap().findings.is_empty());
    assert!(!tools::python_ext::run_pylint(&p_args).unwrap().findings.is_empty());
    assert!(!tools::python_ext::run_ruff(&p_args).unwrap().findings.is_empty());
    assert!(!tools::python_ext::run_mypy(&p_args).unwrap().findings.is_empty());
    assert!(!tools::python_ext::run_pyright(&p_args).unwrap().findings.is_empty());
    assert_eq!(tools::python_ext::run_black(&ToolArgs::parse(&["--check".into(), py.to_string_lossy().into()])).unwrap().status_code(), 1);
    assert_eq!(tools::python_ext::run_ruff_format(&ToolArgs::parse(&["--check".into(), py.to_string_lossy().into()])).unwrap().status_code(), 1);

    s.write("schema.yaml", "name: str()\n");
    s.write("data.yaml", "other: 1\n");
    assert!(!tools::yaml_ext::run_yamale(&args(&[s.path().to_string_lossy().into()])).unwrap().findings.is_empty());
    assert!(!tools::yaml_ext::run_helm_lint(&args(&[s.path().to_string_lossy().into()])).unwrap().findings.is_empty());
    let k8s = s.write("pod.yaml", "apiVersion: v1\nkind: Pod\n");
    assert!(!tools::yaml_ext::run_kubeconform(&args(&[k8s.to_string_lossy().into()])).unwrap().findings.is_empty());

    let pl = s.write("app.pl", "eval '1';\n");
    assert!(!tools::more_langs::run_perlcritic(&args(&[pl.to_string_lossy().into()])).unwrap().findings.is_empty());
    let sc = s.write("App.scala", "object A{\nval x = 1\n}\n");
    assert_eq!(tools::more_langs::run_scalafmt(&ToolArgs::parse(&["--check".into(), sc.to_string_lossy().into()])).unwrap().status_code(), 1);
    let zig = s.write("main.zig", "fn main(){\nreturn;\n}\n");
    assert_eq!(tools::more_langs::run_zig_fmt(&ToolArgs::parse(&["--check".into(), zig.to_string_lossy().into()])).unwrap().status_code(), 1);
    let go = s.write("pkg.go", "package foo\nfunc f(){\nif x == true {}\n}\n");
    let g_args = args(&[go.to_string_lossy().into()]);
    assert_eq!(tools::jvm_go_cpp::run_gofmt(&ToolArgs::parse(&["--check".into(), go.to_string_lossy().into()])).unwrap().status_code(), 1);
    assert!(!tools::jvm_go_cpp::run_golangci_lint(&g_args).unwrap().findings.is_empty());
    assert!(!tools::jvm_go_cpp::run_staticcheck(&g_args).unwrap().findings.is_empty());
    assert!(!tools::jvm_go_cpp::run_go_vet(&g_args).unwrap().findings.is_empty());
    let hs = s.write("Main.hs", "f xs = length xs == 0   ");
    assert_eq!(tools::more_langs::run_ormolu(&ToolArgs::parse(&["--check".into(), hs.to_string_lossy().into()])).unwrap().status_code(), 1);
    assert!(!tools::more_langs::run_hlint(&args(&[hs.to_string_lossy().into()])).unwrap().findings.is_empty());
    let clj = s.write("a.clj", "(defn f [x] (do x)\n");
    assert!(!tools::more_langs::run_clj_kondo(&args(&[clj.to_string_lossy().into()])).unwrap().findings.is_empty());
    let rb = s.write("a.rb", "eval('1')  \n");
    assert!(!tools::more_langs::run_rubocop(&args(&[rb.to_string_lossy().into()])).unwrap().findings.is_empty());
    let php = s.write("a.php", "<?php\nfunction f(){\nvar_dump($x);\n}");
    let ph_args = args(&[php.to_string_lossy().into()]);
    assert!(!tools::more_langs::run_phpcs(&ph_args).unwrap().findings.is_empty());
    assert_eq!(tools::more_langs::run_php_cs_fixer(&ToolArgs::parse(&["--check".into(), php.to_string_lossy().into()])).unwrap().status_code(), 1);
    assert!(!tools::more_langs::run_phpstan(&ph_args).unwrap().findings.is_empty());
    let java = s.write("Bug.java", "class Bug { void f() { byte[] b = \"x\".getBytes(); } }\n");
    assert!(!tools::jvm_go_cpp::run_spotbugs(&args(&[java.to_string_lossy().into()])).unwrap().findings.is_empty());
    let proto = s.write("dup.proto", "message M {\n  string a = 1;\n  string b = 1;\n}\n");
    assert!(!tools::jvm_go_cpp::run_buf(&args(&[proto.to_string_lossy().into()])).unwrap().findings.is_empty());
    let cpp = s.write("t.cpp", "using namespace std;\nint* p = NULL;\n");
    assert!(!tools::jvm_go_cpp::run_clang_tidy(&args(&[cpp.to_string_lossy().into()])).unwrap().findings.is_empty());
    let sv = s.write("Comp.svelte", "<script>let x: any;\n{#if x}\n<img src=\"a.png\">\n");
    assert!(!tools::frameworks::run_svelte_check(&args(&[sv.to_string_lossy().into()])).unwrap().findings.is_empty());
    let vue = s.write("Comp.vue", "<template><li v-for=\"x in xs\" v-html=\"x\"></li></template>\n");
    assert!(!tools::frameworks::run_vue_tsc(&args(&[vue.to_string_lossy().into()])).unwrap().findings.is_empty());
}
