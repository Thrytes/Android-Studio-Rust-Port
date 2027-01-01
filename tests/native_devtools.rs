//! Host integration matrix for the 18 Batch C native developer tools.
//!
//! Verifies catalog wiring, SHA-256 verification, marketplace installation with
//! a single shared `rstudio-devtools.exe`, external provider backup/restore,
//! `pluginverify::verify_entry`, and real command execution over sample files.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Mutex;

use rstudio::pluginmanifest;
use rstudio::pluginregistry::Registry;
use rstudio::{plugincatalog, plugininstall, pluginlsp, pluginrun, pluginverify, sha256, studio::Studio};

static SERIAL: Mutex<()> = Mutex::new(());

fn devtools_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("native-toolchains/dev-tools")
}

fn manifest_files() -> Vec<(String, String)> {
    let dir = devtools_root().join("manifests");
    let mut files: Vec<(String, String)> = fs::read_dir(&dir)
        .unwrap_or_else(|error| panic!("cannot read {}: {error}", dir.display()))
        .map(|entry| {
            let path = entry.unwrap().path();
            let id = path.file_stem().unwrap().to_string_lossy().to_string();
            let text = fs::read_to_string(&path).unwrap();
            (id, text)
        })
        .collect();
    files.sort_by(|a, b| a.0.cmp(&b.0));
    files
}

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "rstudio-native-devtools-{}-{name}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn catalog_maps_every_batch_cg_manifest_to_the_shared_devtools_binary() {
    let files = manifest_files();
    assert_eq!(files.len(), 308, "expected 308 Batch C-U manifests");

    let mut hashes = BTreeSet::new();
    for (id, text) in &files {
        let manifest = pluginmanifest::parse(text)
            .unwrap_or_else(|error| panic!("{id}: manifest parse failed: {error}"));
        assert_eq!(&manifest.id, id);

        let entry = plugincatalog::entry(id)
            .unwrap_or_else(|| panic!("{id}: missing from catalog"));
        assert_eq!(entry.server, "rstudio-devtools", "{id}");
        assert_eq!(pluginmanifest::parse(entry.manifest).unwrap(), manifest, "{id}");
        assert!(
            plugincatalog::external_manifest(id).is_some(),
            "{id}: external manifest backup source missing"
        );

        let binary = plugincatalog::native_binary(id)
            .unwrap_or_else(|| panic!("{id}: missing native_binary"));
        assert_eq!(binary.file_name, "rstudio-devtools.exe", "{id}");
        assert_eq!(sha256::hex(binary.executable).to_ascii_lowercase(), binary.sha256, "{id}");
        hashes.insert(binary.sha256);

        let mut registry = Registry::new();
        registry.add_manifest(&manifest);
        let tw = manifest.toolwindows.first().expect("tool window required");
        assert!(registry.tool_window(&tw.key).is_some(), "{id}");
        assert!(!manifest.runs.is_empty(), "{id}: run contribution for MCP required");

        let meta = plugincatalog::metadata(id).expect("metadata");
        assert!(meta.verification.is_server_verified(), "{id}");
    }
    assert_eq!(hashes.len(), 1, "all 18 tools must share one executable");
}

#[test]
fn batch_c_tools_install_verify_run_and_restore_external_provider() {
    let _guard = SERIAL.lock().unwrap_or_else(|poison| poison.into_inner());
    let root = scratch("lifecycle");
    let appdata = root.join("appdata");
    let project = root.join("project");
    fs::create_dir_all(&appdata).unwrap();
    fs::create_dir_all(&project).unwrap();
    std::env::set_var("APPDATA", &appdata);

    // Seed project with realistic files triggering findings across tools.
    fs::write(project.join(".editorconfig"), "root = true\n[*]\nend_of_line = lf\ninsert_final_newline = true\n").unwrap();
    fs::write(project.join("README.md"), "#Title\n\n\n###   Skipped   \n\nWe recieve teh data from whitelist. This is obviously the the TODO!\n[broken](missing.md)\n").unwrap();
    fs::write(project.join("guide.rst"), "Heading   \n===\n").unwrap();
    fs::write(project.join("cfg.yaml"), "k:   1   \nk: 2\n").unwrap();
    fs::write(project.join("bad.xml"), "<root><unclosed></root>").unwrap();
    fs::write(project.join("index.html"), "<html><body><button>hi</button></body></html>").unwrap();
    fs::write(project.join("Dockerfile"), "FROM alpine:latest\nUSER root\n").unwrap();
    fs::write(project.join("leak.env"), "KEY=AKIAIOSFODNN7EXAMPLE\nDB=postgres://admin:s3cr3t@db.local/app\n").unwrap();
    fs::write(project.join("Makefile"), "build:\n  echo hi\n").unwrap();
    fs::write(project.join("q.sql"), "SELECT * from users\n").unwrap();
    fs::write(
        project.join("app.py"),
        "import requests\nimport os\n\ndef risky(items=[], x: int = None):\n    try:\n        return eval('1+1')\n    except:\n        if True and False or True:\n            pass\n        if True and False or True:\n            pass\n        if True and False or True:\n            pass\n        if True and False or True:\n            pass\n",
    )
    .unwrap();
    fs::write(project.join("main.cpp"), "int main(){\nreturn 0;\n}\n").unwrap();
    fs::write(project.join("Main.java"), "import java.util.*;\nclass Main {\nvoid f(){ try {} catch (Exception e) {} }\n}\n").unwrap();
    fs::write(project.join("App.kt"), "import kotlin.io.*\nfun hi() {\nprintln(\"x\");\n}\n").unwrap();
    fs::write(project.join("run.sh"), "cd /app\necho $FOO\nif true; then\necho `date`\nfi\n").unwrap();
    fs::write(project.join("style.css"), ".empty {}\n.a {\n  color: #12;\n  color: red !important;\n}").unwrap();
    // Batch E fixtures.
    fs::write(project.join("hdr.h"), "using namespace std;\nvoid f() { gets(buf); }\n#if 1\n").unwrap();
    fs::write(project.join("PmdSample.java"), "class P { void f() { System.out.println(\"x\"); if (a == \"b\") {} } }\n").unwrap();
    fs::write(project.join("mod.lua"), "function hi()\nlocal unused = 1\nprint('hi')\n").unwrap();
    fs::write(project.join("Token.sol"), "pragma solidity ^0.8.0;\ncontract T { function f() { require(tx.origin == msg.sender); } }\n").unwrap();
    fs::write(project.join("doc.tex"), "See \\ref{a} and \"hi\" ... $x\n\\begin{document}\n").unwrap();
    fs::write(project.join("default.nix"), "with pkgs; rec { a = if x then true else false; }\n").unwrap();
    fs::write(project.join("api.proto"), "message bad_name {\n  string BadField = 1;\n}\n").unwrap();
    let dup = "let a = 1;\nlet b = 2;\nlet c = 3;\nlet d = 4;\nlet e = 5;\nlet f = 6;\n";
    fs::write(project.join("dup1.rs"), dup).unwrap();
    fs::write(project.join("dup2.rs"), dup).unwrap();
    fs::write(project.join("a.js"), "import './b';\n").unwrap();
    fs::write(project.join("b.js"), "import './a';\n").unwrap();
    fs::write(project.join("deploy.yaml"), "apiVersion: apps/v1\nkind: Deployment\nspec:\n  image: app:latest\n  privileged: true\n").unwrap();
    fs::write(project.join("site.yaml"), "- hosts: all\n  become: yes\n  tasks:\n    - shell: echo hi\n").unwrap();
    fs::write(project.join("openapi.yaml"), "openapi: 3.0.3\ninfo:\n  title: Demo\n  version: 1.0.0\n").unwrap();
    fs::write(project.join("main.tf"), "variable \"env\" {\nname = \"${var.x}\"\n}\nmodule \"vpc\" {\nsource = \"hashicorp/vpc\"\n}\n").unwrap();
    fs::write(project.join("page.jinja"), "{% if ok %}\n<img src=\"x.png\" style=\"color:red\">\n{{ broken\n").unwrap();
    // Batch F & G fixtures.
    fs::write(project.join("index.ts"), "var x: any = 1;\nif (x == 2) { eval('x'); }\ndebugger;\n").unwrap();
    fs::write(project.join("bad.js"), "function f(){\nreturn 1;\n}\n").unwrap();
    fs::write(project.join("package.json"), "{\"dependencies\":{\"lodash\":\"^4.0.0\"}}\n").unwrap();
    fs::write(project.join("schema.yaml"), "name: str()\n").unwrap();
    fs::write(project.join("data.yaml"), "other: 1\n").unwrap();
    fs::write(project.join("Chart.yaml"), "apiVersion: v2\nname: demo\n").unwrap();
    fs::write(project.join("pod.yaml"), "apiVersion: v1\nkind: Pod\n").unwrap();
    fs::write(project.join("app.pl"), "eval '1';\n").unwrap();
    fs::write(project.join("App.scala"), "object A{\nval x = 1\n}\n").unwrap();
    fs::write(project.join("main.zig"), "fn main(){\nreturn;\n}\n").unwrap();
    fs::write(project.join("pkg.go"), "package foo\nfunc f(){\nif x == true {}\n}\n").unwrap();
    fs::write(project.join("Main.hs"), "f xs = length xs == 0   ").unwrap();
    fs::write(project.join("a.clj"), "(defn f [x] (do x)\n").unwrap();
    fs::write(project.join("a.rb"), "eval('1')  \n").unwrap();
    fs::write(project.join("a.php"), "<?php\nfunction f(){\nvar_dump($x);\n}").unwrap();
    fs::write(project.join("Bug.java"), "class Bug { void f() { byte[] b = \"x\".getBytes(); } }\n").unwrap();
    fs::write(project.join("dup.proto"), "message M {\n  string a = 1;\n  string b = 1;\n}\n").unwrap();
    fs::write(project.join("t.cpp"), "using namespace std;\nint* p = NULL;\n").unwrap();
    fs::write(project.join("Comp.svelte"), "<script>let x: any;\n{#if x}\n<img src=\"a.png\">\n").unwrap();
    fs::write(project.join("Comp.vue"), "<template><li v-for=\"x in xs\" v-html=\"x\"></li></template>\n").unwrap();
    // Batch H & I fixtures.
    fs::write(project.join("COMMIT_EDITMSG"), "bad header\nbody without blank line\n").unwrap();
    fs::write(project.join(".pre-commit-config.yaml"), "default_stages: [commit]\n").unwrap();
    fs::write(project.join("oxfmt_sample.js"), "const x = 1;  ").unwrap();
    fs::write(project.join("justfile"), "build:\n    cargo build\n").unwrap();
    fs::write(project.join("Taskfile.yml"), "tasks:\n  build:\n    cmds:\n      - echo ok\n").unwrap();
    fs::write(project.join("lefthook.yml"), "fake-hook:\n  commands: {}\n").unwrap();
    fs::write(project.join(".envrc"), "API_KEY=supersecret123\nBAD_LINE\n").unwrap();
    fs::write(project.join("sample.diff"), "--- a/f.rs\n+++ b/f.rs\n@@ -1,1 +1,2 @@\n+let x = 1;  \n").unwrap();
    fs::write(project.join("mise.toml"), "[tools]\nnode = \"latest\"\n").unwrap();
    fs::write(project.join("deck.md"), "---\nmarp: true\n---\n# Slide 1\n---\n# Slide 2\n").unwrap();
    fs::write(project.join("sample.hurl"), "GET https://example.com\nAuthorization: Bearer secret123\n").unwrap();
    fs::write(project.join("suite.venom.yml"), "name: demo\ntestcases: []\n").unwrap();
    fs::write(project.join("doc1.md"), "---\nid: intro\n---\n# A\n").unwrap();
    fs::write(project.join("doc2.md"), "---\nid: intro\n---\n# B\n").unwrap();
    fs::write(project.join("pyproject.toml"), "[tool.poetry]\nname = \"demo\"\n").unwrap();
    fs::write(project.join("queries.sql"), "-- name: GetUser :bogus\nSELECT 1;\n").unwrap();
    fs::write(project.join("V1__init.sql"), "DROP TABLE users;\n").unwrap();
    fs::write(project.join("db.xml"), "<databaseChangeLog><changeSet id=\"1\" author=\"a\"/><changeSet id=\"1\" author=\"a\"/></databaseChangeLog>").unwrap();
    fs::write(project.join("paper.typ"), "#import \"missing.typ\": *\n{ unclosed\n").unwrap();
    fs::write(project.join("export.md"), "![logo](nope.png)\n```rust\nfn f() {}\n").unwrap();
    // Batch J-S dirty fixtures so every one of the 164 new native tools produces real findings.
    for sub in ["res/layout", "res/values", "res/drawable", "res/navigation", "res/mipmap-anydpi", "schemas", "locales", "fixtures", "tests", ".github/workflows", ".circleci", "ISSUE_TEMPLATE", "migrations", "adr"] {
        fs::create_dir_all(project.join(sub)).unwrap();
    }
    fs::write(project.join("AndroidManifest.xml"), "<manifest><uses-permission android:name=\"android.permission.WRITE_EXTERNAL_STORAGE\"/><uses-permission android:name=\"android.permission.WRITE_EXTERNAL_STORAGE\"/><application android:debuggable=\"true\" android:usesCleartextTraffic=\"true\" android:allowBackup=\"true\"><activity android:name=\".Main\"><intent-filter><action android:name=\"android.intent.action.VIEW\"/><data android:scheme=\"http\"/></intent-filter></activity></application></manifest>\n").unwrap();
    fs::write(project.join("build.gradle.kts"), "repositories { jcenter() }\ndependencies { compile(\"a:b:+\") }\nandroid { defaultConfig { minSdk = 16 } buildTypes { release { isMinifyEnabled = false } } productFlavors { create(\"free\") } }\n").unwrap();
    fs::write(project.join("Ui.kt"), "@Composable\nfun Screen(items: List<String>) {\n  val x = mutableStateOf(0)\n  LaunchedEffect(true) {}\n  GlobalScope.launch {}\n  runBlocking {}\n  try {} catch (e: Exception) {}\n  @SerializedName(\"a\") val y = 1\n  Class.forName(\"Foo\")\n  PeriodicWorkRequest.Builder(W::class.java, 1, TimeUnit.SECONDS)\n}\n@Deprecated(\"old\") fun old() {}\n// TODO: 2020 cleanup\nval url = \"http://insecure.example.org\"\nval abs = \"/home/dev/a\"\n").unwrap();
    fs::write(project.join("proguard-rules.pro"), "-keep class ** { *; }\n-dontwarn **\n-dontoptimize\n-bogusflag\n").unwrap();
    fs::write(project.join("res/values/strings.xml"), "<resources>\n<string name=\"app_name\">A</string>\n<string name=\"app_name\">B</string>\n<string name=\"empty\"></string>\n<string name=\"Bad-Name\">%s %d</string>\n</resources>\n").unwrap();
    fs::write(project.join("res/values/colors.xml"), "<resources><color name=\"c1\">#12</color><color name=\"c1\">#fff</color></resources>\n").unwrap();
    fs::write(project.join("res/layout/main.xml"), "<layout><AbsoluteLayout android:text=\"@{foo!!}\" android:layout_width=\"12px\"><ImageView/></AbsoluteLayout></layout>\n").unwrap();
    fs::write(project.join("libs.versions.toml"), "[versions]\na = \"1\"\na = \"2\"\n[libraries]\nlib = { version.ref = \"missing\" }\n").unwrap();
    fs::write(project.join("res/drawable/ic.xml"), "<vector><path/></vector>\n").unwrap();
    fs::write(project.join("schemas/1.json"), "{\"database\":{},\"entities\":[],\"foreignKeys\": [{}]}\n").unwrap();
    fs::write(project.join("res/navigation/nav.xml"), "<navigation><fragment android:id=\"@+id/a\"/><fragment android:id=\"@+id/a\"/></navigation>\n").unwrap();
    fs::write(project.join("network_security_config.xml"), "<network-security-config><base-config cleartextTrafficPermitted=\"true\"><trust-anchors><certificates src=\"user\"/></trust-anchors></base-config></network-security-config>\n").unwrap();
    fs::write(project.join("res/mipmap-anydpi/ic_launcher.xml"), "<adaptive-icon/>\n").unwrap();
    fs::write(project.join("baseline-prof.txt"), "INVALID_RULE\n").unwrap();
    fs::write(project.join("anr_traces.txt"), "main prio=5 Blocked\nwaiting to lock <0x1>\nFOUND 1 JAVA-LEVEL DEADLOCK\n").unwrap();
    fs::write(project.join("gradle-wrapper.properties"), "distributionUrl=http\\://services.gradle.org/x.zip\n").unwrap();
    fs::write(project.join("tsconfig.json"), "{ \"skipLibCheck\": false }\n").unwrap();
    fs::write(project.join("package.json"), "{ \"dependencies\": { \"x\": \"latest\" }, \"scripts\": { \"clean\": \"rm -rf /\" } }\n").unwrap();
    fs::write(project.join("icon.svg"), "<svg><!-- comment --><script>alert(1)</script></svg>\n").unwrap();
    fs::write(project.join("page.html"), "<html><head></head><body><img src=\"a.png\"><a target=\"_blank\">x</a><script src=\"app.js\"></script><div tabIndex={2}></div></body></html>\n").unwrap();
    fs::write(project.join("manifest.webmanifest"), "{ \"icons\": [] }\n").unwrap();
    fs::write(project.join("robots.txt"), "BadDir: /\n").unwrap();
    fs::write(project.join("sitemap.xml"), "<bad/>\n").unwrap();
    fs::write(project.join("vars.css"), ":root {\n--unused-var: #fff;\n}\na { color: var(--missing) !important; }\n").unwrap();
    fs::write(project.join("tailwind.config.js"), "module.exports = { purge: [] }\n").unwrap();
    fs::write(project.join("vite.config.ts"), "export default { server: { host: true } }\n").unwrap();
    fs::write(project.join("next.config.js"), "module.exports = { typescript: { ignoreBuildErrors: true }, eslint: { ignoreDuringBuilds: true } }\n").unwrap();
    fs::write(project.join("nuxt.config.ts"), "export default {}\n").unwrap();
    fs::write(project.join("Comp.astro"), "---\nconst a = 1;\n<div>hi</div>\n").unwrap();
    fs::write(project.join("A11yComp.svelte"), "<div on:click={fn}>hi</div>\n").unwrap();
    fs::write(project.join("Comp.vue"), "<template><div v-for=\"x in xs\" v-html=\"h\"></div></template>\n").unwrap();
    fs::write(project.join("locales/en.json"), "{\n  \"a\": \"\",\n  \"a\": \"x\"\n}\n").unwrap();
    fs::write(project.join("big.js"), format!("{}\nconsole.log(1);\ndebugger;\neval('x');\n", "x".repeat(260_000))).unwrap();
    fs::write(project.join("Button.stories.ts"), "export const Primary = {}\n").unwrap();
    fs::write(project.join("postcss.config.js"), "module.exports = {}\n").unwrap();
    fs::write(project.join(".browserslistrc"), "ie 11\n").unwrap();
    fs::write(project.join("dirty.txt"), "\u{FEFF}line1   \r\nline2\n\u{202E}bidi\n12345678-1234-1234-1234-1234567890zz").unwrap();
    fs::write(project.join("bad.json"), "{ invalid }\n").unwrap();
    fs::write(project.join("unsorted.json"), "{\n  \"z\": 1,\n  \"a\": 2\n}\n").unwrap();
    fs::write(project.join("bad.toml"), "[sec\na = 1\na = 2\n").unwrap();
    fs::write(project.join("bad.ini"), "[sec\nnoequals\n").unwrap();
    fs::write(project.join("bad.csv"), "a,b\n1,2,3\n").unwrap();
    fs::write(project.join("bad.tsv"), "a\tb\n1\t2\t3\n").unwrap();
    fs::write(project.join("long.md"), "# 1\n# 2\n# 3\n# 4\n# 5\n# 6\n### Jump\n| a | b |\n| 1 |\n[bad](#)\n![b](http://img.shields.io/a)\n").unwrap();
    fs::write(project.join("bad name.rs"), "import z;\nimport a;\n\t tab\n  space\nconst T = 86400;\nfn main() {\n  let t = 86400;\n  let e = \"🚀\";\n  let dup = \"identical line here\";\n  let dup = \"identical line here\";\n  let r = \"(.+)+\";\n}\n// TODO: 2021 old\n").unwrap();
    fs::write(project.join("longline.rs"), format!("let x = \"{}\";\n{}\n", "a".repeat(160), "// comment\n".repeat(20) + &"let z = 1;\n".repeat(2005))).unwrap();
    fs::write(project.join("no_comment.rs"), "fn f() {}\n".repeat(210)).unwrap();
    fs::write(project.join("tests/test_a.xml"), "<testsuite><failure/><skipped/></testsuite>\n").unwrap();
    fs::write(project.join("lcov.info"), "LF:10\nLH:2\n").unwrap();
    fs::write(project.join("cobertura.xml"), "<coverage line-rate=\"0.5\"></coverage>\n").unwrap();
    fs::write(project.join("jacoco.xml"), "<bad type=\"LINE\" missed=\"1\" covered=\"0\"/>\n").unwrap();
    fs::write(project.join("out.tap"), "TAP version 13\nnot ok 1 fail\n").unwrap();
    fs::write(project.join("go-test.json"), "{\"Action\":\"fail\"}\n").unwrap();
    fs::write(project.join("tests/sample_test.rs"), "#[ignore]\nfn test_empty() {}\n// flaky\nthread::sleep(d);\n").unwrap();
    fs::write(project.join("coverage-summary.json"), "{\"total\":{\"pct\":0}}\n").unwrap();
    fs::write(project.join("ui.snap"), "x".repeat(140_000)).unwrap();
    fs::write(project.join("tests/spec space.ts"), "it.only('x', () => { jest.spyOn(a, 'b'); });\nit.skip('y', () => {});\n").unwrap();
    fs::write(project.join("fixtures/huge.bin"), "x".repeat(270_000)).unwrap();
    fs::write(project.join("bench-baseline.json"), "{ bad json }\n").unwrap();
    fs::write(project.join("demo-pact.json"), "{}\n").unwrap();
    fs::write(project.join("openapi.yaml"), "openapi: 3.0.0\n").unwrap();
    fs::write(project.join("sample.golden"), "").unwrap();
    fs::write(project.join("Cargo.toml"), "[package]\nname = \"a\"\nversion = \"0.0.0\"\nfoo = \"*\"\n").unwrap();
    fs::write(project.join("Makefile"), "all:\n\techo 1\nall:\n\techo 2\n").unwrap();
    fs::write(project.join("CMakeLists.txt"), "include_directories(src)\n").unwrap();
    fs::write(project.join("BUILD.bazel"), "glob([\"**/*\"])\n").unwrap();
    fs::write(project.join("meson.build"), "# empty\n").unwrap();
    fs::write(project.join(".github/workflows/ci.yml"), "steps:\n  - uses: actions/checkout@main\n").unwrap();
    fs::write(project.join(".gitlab-ci.yml"), "variables: {}\n").unwrap();
    fs::write(project.join(".circleci/config.yml"), "jobs: {}\n").unwrap();
    fs::write(project.join("Jenkinsfile"), "echo hi\n").unwrap();
    fs::write(project.join("docker-compose.yml"), "x:\n  image: app:latest\n  privileged: true\n").unwrap();
    fs::write(project.join("Procfile"), "badline\n").unwrap();
    fs::write(project.join("skaffold.yaml"), "metadata: {}\n").unwrap();
    fs::write(project.join("flake.nix"), "{ }\n").unwrap();
    fs::write(project.join(".nvmrc"), "latest\n").unwrap();
    fs::write(project.join("turbo.json"), "").unwrap();
    fs::write(project.join(".gitignore"), "dist/\n").unwrap();
    fs::write(project.join("token.env"), "TOKEN=eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxIn0.sig\n").unwrap();
    fs::write(project.join("migrations/001_init.sql"), "BEGIN;\nselect * from users;\nCREATE TABLE t (id INT REFERENCES o(id));\nDROP TABLE t;\n").unwrap();
    fs::write(project.join("migrations/001_dup.sql"), "SELECT 1;\n").unwrap();
    fs::write(project.join("seed.sql"), "INSERT INTO t VALUES (1);\n".repeat(5005)).unwrap();
    fs::write(project.join("schema.prisma"), "model User { name String }\n").unwrap();
    fs::write(project.join("api.graphql"), "type User { id: ID }\n").unwrap();
    fs::write(project.join("cmds.redis"), "KEYS *\nFLUSHALL\n").unwrap();
    fs::write(project.join("mongo_q.json"), "{ \"$where\": \"1==1\" }\n").unwrap();
    fs::write(project.join("sqli.js"), "const q = \"SELECT * FROM u WHERE id = \" + id;\n").unwrap();
    fs::write(project.join(".gitattributes"), "# empty\n").unwrap();
    fs::write(project.join("CODEOWNERS"), "* badowner\n/src\n").unwrap();
    fs::write(project.join("HEAD"), "ref: refs/heads/bad branch..name\n").unwrap();
    fs::write(project.join("CHANGELOG.md"), "No sections\n").unwrap();
    fs::write(project.join(".releaserc.json"), "{}\n").unwrap();
    fs::write(project.join("renovate.json"), "{ invalid }\n").unwrap();
    fs::write(project.join("dependabot.yml"), "{}\n").unwrap();
    fs::write(project.join("ISSUE_TEMPLATE/bug.md"), "Describe bug\n").unwrap();
    fs::write(project.join("PULL_REQUEST_TEMPLATE.md"), "").unwrap();
    fs::write(project.join("huge.bin"), vec![0u8; 10 * 1024 * 1024 + 1024]).unwrap();
    fs::write(project.join("conflict.rs"), "<<<<<<< HEAD\na\n=======\nb\n>>>>>>> main\n").unwrap();
    fs::write(project.join(".mailmap"), "Just A Name\n").unwrap();
    fs::write(project.join(".gitmodules"), "url = http://example.com/repo.git\n").unwrap();
    fs::write(project.join("CONTRIBUTING.md"), "Welcome!\n").unwrap();
    fs::write(project.join("CODE_OF_CONDUCT.md"), "Be nice.\n").unwrap();
    fs::write(project.join("diagram.mmd"), "invalid header\n").unwrap();
    fs::write(project.join("diagram.puml"), "Alice -> Bob\n").unwrap();
    fs::write(project.join("graph.dot"), "digraph G { a -> b\n").unwrap();
    fs::write(project.join("adr/001.md"), "# Use Rust\n").unwrap();
    fs::write(project.join("env_check.env.example"), "API_SECRET=123456789012345678901234567890\nDATABASE_URL=postgres://user:pass@localhost:5432/db\n").unwrap();
    fs::write(project.join(".env.example"), "API_SECRET=123456789012345678901234567890\nDATABASE_URL=postgres://user:pass@localhost:5432/db\n").unwrap();
    fs::write(project.join("readme_bad.md"), "No top heading\n").unwrap();
    fs::write(project.join("glossary.md"), "Just plain text\n").unwrap();
    fs::write(project.join("rust.code-snippets"), "{ bad }\n").unwrap();
    fs::write(project.join("keybindings.json"), "[\n  {\"key\": \"ctrl+s\"},\n  {\"key\": \"ctrl+s\"}\n]\n").unwrap();
    fs::write(project.join("data.b64"), "!!!bad!!!\n").unwrap();
    fs::write(project.join("job.crontab"), "* * echo bad\n").unwrap();
    fs::write(project.join("dates.json"), "  \"date\": \"2025-01-01T12:00:00\"\n").unwrap();
    // Batch U fixtures (16 converted external-only entries).
    fs::write(project.join("valid_diag.mmd"), "flowchart TD\nA --> B: ok\n").unwrap();
    fs::write(project.join("valid_puml.puml"), "@startuml\nAlice -> Bob : hi\n@enduml\n").unwrap();
    fs::write(project.join("valid.dot"), "digraph G { a -> b; }\n").unwrap();
    fs::write(project.join("diagram.d2"), "a -> b: calls\n").unwrap();
    fs::write(project.join("guide.adoc"), "= Title\n\n== Section\n\n* Item\n").unwrap();
    fs::write(project.join("book.toml"), "title = \"Demo\"\n").unwrap();
    fs::write(project.join("SUMMARY.md"), "- [Missing](missing_ch.md)\n").unwrap();
    fs::write(project.join("mkdocs.yml"), "nav:\n  - Home: nope.md\n").unwrap();
    fs::write(project.join("hugo.toml"), "theme = \"x\"\n").unwrap();
    fs::create_dir_all(project.join("content")).unwrap();
    fs::write(project.join("content/post.md"), "No frontmatter\n").unwrap();
    fs::write(project.join("conf.py"), "# empty sphinx conf\n").unwrap();
    fs::write(project.join("req.bru"), "get {\n  headers {}\n").unwrap();
    fs::write(project.join("req.http"), "BADVERB https://example.com\n").unwrap();
    fs::write(project.join("theme.scss"), "$c: #fff;\n.btn { color: $c; }\n").unwrap();
    fs::write(project.join("app.mjs"), "// comment\nexport const x = 1;\n").unwrap();
    // Seed minimal git history so git-cliff returns real changelog sections.
    for git_args in [
        &["init"][..],
        &["config", "user.email", "test@example.com"][..],
        &["config", "user.name", "Test"][..],
        &["add", "README.md"][..],
        &["commit", "-m", "feat: seed fixture"][..],
    ] {
        let mut g = Command::new("git");
        g.args(git_args).current_dir(&project);
        rstudio::processext::hide_window(&mut g);
        let status = g.status().expect("git must be installed for git-cliff fixture");
        assert!(status.success(), "git {git_args:?} failed: {status}");
    }

    let mut studio = Studio::new("does-not-exist-rstudio.exe".into());
    studio.restore_session = false;
    studio.recovery_root = root.join("recovery");
    studio.load_project(&project);

    let files = manifest_files();
    for (id, _) in &files {
        let msg = studio
            .install_catalog_plugin(id)
            .unwrap_or_else(|e| panic!("{id}: install failed: {e}"));
        assert!(msg.contains("Installed"), "{id}: {msg}");
    }

    let plugins = appdata.join("RustStudio").join("plugins");
    let tools_bin = appdata.join("RustStudio").join("tools").join("bin");
    let exes: Vec<String> = fs::read_dir(&tools_bin)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().to_string())
        .filter(|n| n.to_ascii_lowercase().ends_with(".exe"))
        .collect();
    assert_eq!(exes, vec!["rstudio-devtools.exe".to_string()]);
    assert!(pluginlsp::resolve("rstudio-devtools").is_some());

    // Verify readiness probe works via pluginverify.
    let hadolint_entry = plugincatalog::entry("hadolint").unwrap();
    let verification = pluginverify::verify_entry(hadolint_entry).unwrap();
    assert!(verification.evidence.contains("rstudio-devtools"), "{}", verification.evidence);

    // Run every installed tool window command against the seeded project.
    let mut registry = Registry::new();
    registry.load_dir(&plugins);
    let project_str = project.to_string_lossy().to_string();
    let mut tool_failures = Vec::new();
    for (id, _) in &files {
        let tw = registry
            .tool_window(id)
            .unwrap_or_else(|| panic!("{id}: missing tool window in registry"));
        let (program, args) = pluginrun::parts(&tw.command, &[("project", &project_str)])
            .unwrap_or_else(|e| panic!("{id}: expand failed: {e}"));
        let mut cmd: Command = pluginlsp::command_for(&program, &args);
        cmd.arg("--json");
        let output = cmd.output().unwrap_or_else(|e| panic!("{id}: spawn failed: {e}"));
        let stdout = String::from_utf8_lossy(&output.stdout);
        let parsed: serde_json::Value = serde_json::from_str(&stdout)
            .unwrap_or_else(|e| panic!("{id}: invalid JSON ({e}): {stdout}"));
        if parsed["files_scanned"].as_u64().unwrap_or(0) < 1 {
            tool_failures.push(format!("{id}: scanned 0 files: {parsed}"));
        } else if parsed["findings"].as_array().is_none_or(|a| a.is_empty()) {
            tool_failures.push(format!("{id}: expected findings: {parsed}"));
        }
    }
    assert!(tool_failures.is_empty(), "tool failures ({}):\n{}", tool_failures.len(), tool_failures.join("\n"));

    // Disable, re-enable, and uninstall (restoring external provider when one existed).
    for (id, _) in &files {
        let is_new_500 = rstudio::plugincatalog_500::native_tool_manifest_500(id).is_some();
        plugininstall::set_enabled(&plugins, id, false).unwrap();
        let mut reg = Registry::new();
        reg.load_dir(&plugins);
        assert!(reg.tool_window(id).is_none(), "{id}: still loaded while disabled");

        plugininstall::set_enabled(&plugins, id, true).unwrap();
        let mut reg = Registry::new();
        reg.load_dir(&plugins);
        assert!(reg.tool_window(id).is_some(), "{id}: not loaded after re-enable");

        let msg = plugininstall::uninstall(&plugins, id).unwrap();
        if is_new_500 {
            assert!(!plugins.join(id).exists(), "{id}: new native plugin folder should be removed on uninstall");
        } else {
            assert!(msg.contains("restored the external provider"), "{id}: {msg}");
            let restored = pluginmanifest::parse(
                &fs::read_to_string(plugins.join(id).join("plugin.toml")).unwrap(),
            )
            .unwrap();
            assert!(
                restored.toolwindows.iter().all(|w| !w.command.starts_with("rstudio-devtools")),
                "{id}: uninstall did not restore external command"
            );
        }
    }

    let _ = fs::remove_dir_all(&root);
}
