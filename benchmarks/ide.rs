//! Reproducible micro-benchmarks and GUI/process measurements for Rust Studio.
//!
//! Runs as `cargo bench --bench ide -- [--runs N] [--json] [--gui]`. The
//! default suite measures library hot paths and synthetic plugin-discovery
//! tiers (200/500/1000 entries). `--gui` adds headless `StudioApp` frame cases
//! (Welcome Plugins / Marketplace first open, search, filter, editor input)
//! and real-process cases (cold/warm startup, idle CPU after settling, private
//! memory, working set, peak memory; IDE-only and process-tree reported
//! separately). `--export-json`/`--export-markdown` write a report that records
//! hardware, OS, Rust, profile, project size and sample counts.

mod largefixtures;
mod procmetrics;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant};

use rstudio::gui::{apply_theme, StudioApp};
use rstudio::plugin_discovery::{DiscoveryProvider, DiscoverySnapshot, InstalledFilter};
use rstudio::plugincatalog::{CatalogEntry, SetupState};
use rstudio::studio::{CatalogPluginRow, WelcomePage};
use rstudio::{
    bracketmatch, diff, findinfiles, fuzzy, highlight, jsonformat, lineindex, livetemplates,
    plugin_discovery, pluginlsp, pluginmanifest, pluginregistry::Registry, pluginrun,
    project_index, studio, workspacesession,
};

/// Headless Studio positioned on a welcome page or dialog for GUI benches.
fn gui_studio(
    cli: &Path,
    welcome: WelcomePage,
    marketplace: bool,
    project: Option<&Path>,
) -> studio::Studio {
    let mut studio = studio::Studio::new(cli.to_path_buf());
    studio.restore_session = false;
    studio.welcome_page = welcome;
    studio.marketplace_open = marketplace;
    if let Some(project) = project {
        studio.load_project(project);
    }
    studio
}

fn gui_harness(studio: studio::Studio) -> egui_kittest::Harness<'static, StudioApp> {
    egui_kittest::Harness::builder()
        .with_size(egui::Vec2::new(1366.0, 816.0))
        .build_eframe(move |cc| {
            apply_theme(&cc.egui_ctx);
            StudioApp::new(studio)
        })
}

/// Name filters from the command line (`cargo bench --bench ide -- plugins`).
/// Empty means every case runs. Kept in a global so [`measure`] can skip a
/// case's work without every call site threading the filter through.
static FILTERS: std::sync::OnceLock<Vec<String>> = std::sync::OnceLock::new();

/// Whether `name` matches the command-line filters, criterion-style.
fn selected(name: &str) -> bool {
    FILTERS.get().is_none_or(|filters| {
        filters.is_empty() || filters.iter().any(|filter| name.contains(filter.as_str()))
    })
}

/// One measured case: sample count, unit and the raw numeric samples.
#[derive(Clone)]
struct Row {
    name: String,
    suite: &'static str,
    unit: &'static str,
    note: String,
    samples: Vec<f64>,
}

impl Row {
    fn new(
        name: impl Into<String>,
        suite: &'static str,
        unit: &'static str,
        note: impl Into<String>,
        samples: Vec<f64>,
    ) -> Self {
        Self {
            name: name.into(),
            suite,
            unit,
            note: note.into(),
            samples,
        }
    }

    fn sorted(&self) -> Vec<f64> {
        let mut sorted = self.samples.clone();
        sorted.sort_by(|a, b| a.total_cmp(b));
        sorted
    }

    fn min(&self) -> f64 {
        self.sorted().first().copied().unwrap_or(0.0)
    }

    fn median(&self) -> f64 {
        let sorted = self.sorted();
        match sorted.len() {
            0 => 0.0,
            n if n % 2 == 1 => sorted[n / 2],
            n => (sorted[n / 2 - 1] + sorted[n / 2]) / 2.0,
        }
    }

    fn p95(&self) -> f64 {
        let sorted = self.sorted();
        if sorted.is_empty() {
            return 0.0;
        }
        let index = ((sorted.len() as f64 * 0.95).ceil() as usize).saturating_sub(1);
        sorted[index.min(sorted.len() - 1)]
    }

    fn max(&self) -> f64 {
        self.sorted().last().copied().unwrap_or(0.0)
    }
}

fn measure_in(
    suite: &'static str,
    name: impl Into<String>,
    runs: usize,
    mut f: impl FnMut(),
) -> Row {
    let name = name.into();
    if !selected(&name) {
        // Filtered out: skip the work. The empty row is never printed.
        return Row::new(name, suite, "ms", "", Vec::new());
    }
    f(); // warm up caches and allocator
    let mut samples = Vec::with_capacity(runs);
    for _ in 0..runs {
        let start = Instant::now();
        f();
        samples.push(start.elapsed().as_secs_f64() * 1000.0);
    }
    Row::new(name, suite, "ms", "", samples)
}

/// One-shot measurement for heavy large-project cases: no warm-up when
/// `runs == 1`, so a 100k-file scan is not paid twice.
fn measure_case(suite: &'static str, name: String, runs: usize, mut f: impl FnMut()) -> Row {
    if !selected(&name) {
        return Row::new(name, suite, "ms", "", Vec::new());
    }
    let mut samples = Vec::with_capacity(runs);
    if runs > 1 {
        f();
    }
    for _ in 0..runs {
        let start = Instant::now();
        f();
        samples.push(start.elapsed().as_secs_f64() * 1000.0);
    }
    Row::new(name, suite, "ms", "", samples)
}

fn measure(name: &'static str, runs: usize, f: impl FnMut()) -> Row {
    measure_in("micro", name, runs, f)
}

/// Like [`measure_in`], but a fresh value is prepared outside the timed region
/// for every sample, so setup cost never lands in the sample.
fn measure_with_setup<T>(
    name: &'static str,
    runs: usize,
    mut setup: impl FnMut() -> T,
    mut f: impl FnMut(&mut T),
) -> Row {
    measure_setup_named("micro", name.to_string(), runs, &mut setup, &mut f)
}

fn measure_setup_named<T>(
    suite: &'static str,
    name: String,
    runs: usize,
    mut setup: impl FnMut() -> T,
    mut f: impl FnMut(&mut T),
) -> Row {
    if !selected(&name) {
        // Filtered out: neither setup nor the timed work runs.
        return Row::new(name, suite, "ms", "", Vec::new());
    }
    let mut state = setup();
    f(&mut state); // warm up caches and allocator
    let mut samples = Vec::with_capacity(runs);
    for _ in 0..runs {
        let mut state = setup();
        let start = Instant::now();
        f(&mut state);
        samples.push(start.elapsed().as_secs_f64() * 1000.0);
    }
    Row::new(name, suite, "ms", "", samples)
}

/// Empty PATH-like resolver used by the synthetic discovery tiers, so the
/// measured pass does no real disk probing.
fn empty_resolver() -> rstudio::pluginlsp::ResolveEnv {
    rstudio::pluginlsp::ResolveEnv::from_dirs(Vec::new(), vec![".exe".to_string()])
}

/// Deterministic in-memory discovery provider for GUI benchmarks: returns a
/// full catalog snapshot without probing PATH.
struct FixtureSnapshotProvider;

impl DiscoveryProvider for FixtureSnapshotProvider {
    fn discover(&self, generation: u64) -> Result<DiscoverySnapshot, String> {
        let rows: Vec<CatalogPluginRow> = rstudio::plugincatalog::entries()
            .iter()
            .enumerate()
            .map(|(index, entry)| CatalogPluginRow {
                id: entry.id.to_string(),
                installed: index < 8,
                disabled: index == 3,
                needs_update: false,
                server_available: index % 4 == 0,
                setup: if index == 0 {
                    SetupState::Ready
                } else if index == 3 {
                    SetupState::Disabled
                } else if index < 8 {
                    SetupState::ServerPresent
                } else {
                    SetupState::NotInstalled
                },
            })
            .collect();
        let mut snapshot = DiscoverySnapshot::from_rows(generation, rows);
        for entry in rstudio::plugincatalog::entries() {
            snapshot.marketplace_tools.insert(
                entry.server.to_string(),
                snapshot
                    .rows
                    .iter()
                    .any(|row| row.id == entry.id && row.server_available),
            );
        }
        snapshot.stats.entries = snapshot.rows.len();
        Ok(snapshot)
    }
}

/// Hardware/OS/toolchain metadata recorded with every exported report.
fn metadata(fixture: &Path) -> Vec<(String, String)> {
    let os = std::env::var("OS").unwrap_or_else(|_| std::env::consts::OS.to_string());
    let host = std::env::var("COMPUTERNAME").unwrap_or_else(|_| "unknown".to_string());
    let cpus = std::env::var("NUMBER_OF_PROCESSORS").unwrap_or_else(|_| "?".to_string());
    let processor = std::env::var("PROCESSOR_IDENTIFIER").unwrap_or_default();
    let rustc = Command::new("rustc")
        .arg("--version")
        .output()
        .ok()
        .map(|out| String::from_utf8_lossy(&out.stdout).trim().to_string())
        .unwrap_or_else(|| "unknown".to_string());
    let files = source_files(fixture);
    let bytes: usize = files.iter().map(|(_, text)| text.len()).sum();
    vec![
        ("os".to_string(), os),
        ("host".to_string(), host),
        ("logical_cpus".to_string(), cpus),
        ("processor".to_string(), processor),
        ("rustc".to_string(), rustc),
        ("build_profile".to_string(), "bench (release)".to_string()),
        ("project_fixture".to_string(), fixture.display().to_string()),
        ("project_files".to_string(), files.len().to_string()),
        ("project_bytes".to_string(), bytes.to_string()),
        (
            "catalog_entries".to_string(),
            rstudio::plugincatalog::entries().len().to_string(),
        ),
        (
            "path_length_chars".to_string(),
            std::env::var("PATH")
                .map(|p| p.len())
                .unwrap_or(0)
                .to_string(),
        ),
    ]
}

/// Like [`measure_setup_named`], but builds a fresh state for every sample, so
/// one-time costs (first frame, first open) are measured each time.
fn measure_fresh<T>(
    suite: &'static str,
    name: &str,
    runs: usize,
    note: impl Into<String>,
    mut setup: impl FnMut() -> T,
    mut f: impl FnMut(&mut T) -> f64,
) -> Row {
    if !selected(name) {
        return Row::new(name.to_string(), suite, "ms", "", Vec::new());
    }
    let mut samples = Vec::with_capacity(runs);
    for _ in 0..runs {
        let mut state = setup();
        samples.push(f(&mut state));
    }
    Row::new(name.to_string(), suite, "ms", note, samples)
}

/// A Kotlin-shaped source file of `lines` lines.
fn big_source(lines: usize) -> String {
    let mut text = String::new();
    for i in 0..lines {
        text.push_str(&format!(
            "val value_{i}: Int = {i} // note {i}\nfun f{i}(a: Int): Int {{ return a + {i} }}\n"
        ));
    }
    text
}

/// Source files under `root`, skipping generated directories, sorted by path.
fn source_files(root: &std::path::Path) -> Vec<(String, String)> {
    fn walk(dir: &std::path::Path, out: &mut Vec<(String, String)>) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        let mut entries: Vec<_> = entries.filter_map(Result::ok).collect();
        entries.sort_by_key(|entry| entry.path());
        for entry in entries {
            let path = entry.path();
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if path.is_dir() {
                if matches!(name.as_ref(), "build" | ".gradle" | ".idea" | "target") {
                    continue;
                }
                walk(&path, out);
            } else if matches!(
                path.extension().and_then(|ext| ext.to_str()),
                Some("kt" | "java" | "kts" | "gradle" | "xml")
            ) {
                if let Ok(text) = std::fs::read_to_string(&path) {
                    out.push((path.to_string_lossy().into_owned(), text));
                }
            }
        }
    }
    let mut files = Vec::new();
    walk(root, &mut files);
    files
}

/// Write a generated stress project to a temp directory: 500 Kotlin files of
/// about 40 lines, plus the Gradle files a project root needs.
///
/// The directory is recreated from scratch and returned; the caller removes it
/// once the cases are done (never between samples).
fn write_stress_project() -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("rstudio-bench-stress-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let sources = dir
        .join("app")
        .join("src")
        .join("main")
        .join("java")
        .join("com")
        .join("example")
        .join("stress");
    std::fs::create_dir_all(&sources).expect("stress source directory");
    for i in 0..500 {
        let mut text = format!("package com.example.stress\n\nclass Screen{i} {{\n");
        for line in 0..30 {
            text.push_str(&format!(
                "    fun item{line}(value: Int): Int {{ return value + {line} }}\n"
            ));
        }
        text.push_str("}\n");
        std::fs::write(sources.join(format!("Screen{i}.kt")), text).expect("stress source file");
    }
    std::fs::write(dir.join("settings.gradle.kts"), "include(\":app\")\n").expect("settings file");
    std::fs::write(
        dir.join("app").join("build.gradle.kts"),
        "plugins { id(\"com.android.application\") }\n",
    )
    .expect("module build file");
    dir
}

/// Write a ~10 MB Kotlin source file to a temp path and return it.
///
/// Lines are appended until the file passes 10 MB, so the metric name and the
/// real file agree. Written once, outside every timed section.
fn write_large_kotlin_file() -> std::path::PathBuf {
    let path = std::env::temp_dir().join(format!("rstudio-bench-large-{}.kt", std::process::id()));
    let mut text = String::with_capacity(10_500_000);
    text.push_str("package com.example.large\n\n");
    let mut i = 0usize;
    while text.len() < 10_000_000 {
        text.push_str(&format!(
            "fun f{i}(a: Int): Int {{ return a + {i} }} // note\n"
        ));
        i += 1;
    }
    std::fs::write(&path, text).expect("large source file");
    path
}

/// Copy the checked-in plugin fixtures into a temp plugins directory, as if
/// the user had installed them.
///
/// The directory is recreated from scratch and returned; the caller removes it
/// once the cases are done (never between samples).
fn write_plugin_fixtures() -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("rstudio-bench-plugins-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    for name in ["dart-flutter", "python-lsp"] {
        let plugin = dir.join(name);
        std::fs::create_dir_all(&plugin).expect("plugin fixture directory");
        std::fs::copy(
            std::path::Path::new("fixtures/plugins")
                .join(name)
                .join("plugin.toml"),
            plugin.join("plugin.toml"),
        )
        .expect("plugin manifest copy");
    }
    dir
}

fn main() {
    let mut runs = 5usize;
    let mut json = false;
    let mut gui = false;
    let mut idle_seconds = 60u64;
    let mut export_json: Option<PathBuf> = None;
    let mut export_markdown: Option<PathBuf> = None;
    let mut filters: Vec<String> = Vec::new();
    let mut large = false;
    let mut generate_only = false;
    let mut large_sizes: Vec<usize> = Vec::new();
    let mut fixture_root = PathBuf::from("target/bench-fixtures");
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--runs" => runs = args.next().and_then(|n| n.parse().ok()).unwrap_or(5).max(1),
            "--json" => json = true,
            "--gui" => gui = true,
            "--idle-seconds" => {
                idle_seconds = args.next().and_then(|n| n.parse().ok()).unwrap_or(60)
            }
            "--export-json" => export_json = args.next().map(PathBuf::from),
            "--export-markdown" => export_markdown = args.next().map(PathBuf::from),
            "--large" => large = true,
            "--generate-fixtures" => generate_only = true,
            "--fixture-root" => {
                fixture_root = args.next().map(PathBuf::from).unwrap_or(fixture_root)
            }
            "--large-sizes" => {
                large_sizes = args
                    .next()
                    .map(|value| {
                        value
                            .split(',')
                            .filter_map(|part| part.trim().parse::<usize>().ok())
                            .collect()
                    })
                    .unwrap_or_default();
            }
            // Cargo passes the harness mode through; this executable is the
            // harness, so the flag carries no extra meaning.
            "--bench" | "--test" => {}
            // A bare word is a name filter, like criterion's: only cases whose
            // name contains it run.
            other if !other.starts_with('-') => filters.push(other.to_string()),
            other => {
                eprintln!("unknown argument `{other}`");
                std::process::exit(2);
            }
        }
    }
    let _ = FILTERS.set(filters);

    if generate_only {
        let sizes: Vec<usize> = if large_sizes.is_empty() {
            vec![1000, 10_000, 50_000, 100_000]
        } else {
            large_sizes.clone()
        };
        for size in sizes {
            match largefixtures::ensure_fixture(&fixture_root, size) {
                Ok(root) => println!("fixture {size}: {}", root.display()),
                Err(error) => {
                    eprintln!("fixture {size} failed: {error}");
                    std::process::exit(1);
                }
            }
        }
        return;
    }

    let source = big_source(1000); // 2000 lines, ~110 KB
    let line_count = source.split('\n').count();

    let full_text = source.clone();
    let mut rows = Vec::new();
    rows.push(measure("highlight_full", runs, || {
        let tokens = highlight::tokens_for_lines(&full_text, 1, line_count);
        std::hint::black_box(tokens);
    }));

    let mut cached = highlight::tokens_for_lines(&source, 1, line_count);
    let mut text = source.clone();
    let mut previous = source.clone();
    let mut edit = 0usize;
    rows.push(measure("highlight_incremental_one_line", runs, || {
        let needle = format!("val value_{edit}: Int = {edit}");
        let replacement = format!("val value_{edit}: Int = {}", edit + 1);
        text = text.replacen(&needle, &replacement, 1);
        cached = highlight::incremental(&cached, &text, &previous);
        previous = text.clone();
        edit += 1;
        std::hint::black_box(&cached);
    }));

    let index = lineindex::LineIndex::new(&source);
    rows.push(measure("line_index_lookup_x1000", runs, || {
        let mut checksum = 0usize;
        for i in 0..1000 {
            let offset = i * 7 % source.chars().count().max(1);
            let (line, column) = index.line_of(offset);
            checksum += line + column;
        }
        std::hint::black_box(checksum);
    }));

    let nested: String = "(".repeat(200) + "1" + &")".repeat(200);
    rows.push(measure("bracket_match_nested_200", runs, || {
        std::hint::black_box(bracketmatch::matching_bracket(&nested, 0));
    }));

    let template = "$NAME$ = $VALUE$; // $NAME$";
    rows.push(measure("livetemplate_fill_mirror", runs, || {
        let slots = livetemplates::placeholders(template);
        let slot = &slots[0];
        std::hint::black_box(livetemplates::apply_value(template, slot, "answer"));
    }));

    let candidates: Vec<String> = (0..10_000)
        .map(|i| format!("com/example/feature{i}/Screen{i}.kt"))
        .collect();
    rows.push(measure("fuzzy_rank_10k", runs, || {
        std::hint::black_box(fuzzy::matches(&candidates, "screen9"));
    }));

    let json_text = serde_json::to_string_pretty(&serde_json::json!({
        "app": "rstudio",
        "variants": (0..200).map(|i| serde_json::json!({
            "name": format!("variant{i}"),
            "applicationId": format!("dev.rstudio.v{i}"),
            "enabled": i % 3 == 0,
        })).collect::<Vec<_>>(),
    }))
    .unwrap();
    rows.push(measure("json_format_medium", runs, || {
        std::hint::black_box(jsonformat::format(&json_text).unwrap_or_default());
    }));

    // A 10k-line document indexed from scratch, then 1000 binary-search
    // lookups against that fresh index.
    let large_source = big_source(5000); // 10_000 lines
    rows.push(measure("line_index_build_10k", runs, || {
        let index = lineindex::LineIndex::new(&large_source);
        let chars = large_source.chars().count().max(1);
        let mut checksum = 0usize;
        for i in 0..1000 {
            let (line, column) = index.line_of(i * 13 % chars);
            checksum += line + column;
        }
        std::hint::black_box((index.line_count(), checksum));
    }));

    // Two 5k-line texts with ten changed lines: the diff has real work to do
    // but most of both inputs is shared.
    let left = big_source(2500); // 5000 lines
    let mut right = left.clone();
    for i in 0..10 {
        let needle = format!("val value_{i}: Int = {i}");
        let replacement = format!("val value_{i}: Int = {}", i + 100);
        right = right.replacen(&needle, &replacement, 1);
    }
    rows.push(measure("diff_large", runs, || {
        std::hint::black_box(diff::diff_lines(&left, &right));
    }));

    // Project-wide search over an in-memory generated project (50 files,
    // 100 lines each). `occurrences` is the pure search behind the worker.
    let files: Vec<(String, String)> = (0..50)
        .map(|i| {
            (
                format!("app/src/main/java/com/example/Feature{i}.kt"),
                big_source(50),
            )
        })
        .collect();
    rows.push(measure("find_in_files_generated", runs, || {
        std::hint::black_box(findinfiles::occurrences(&files, "return a +"));
    }));

    // ~500 KB of generated JSON: 5000 records formatted in one pass.
    let large_json = serde_json::to_string(&serde_json::json!({
        "users": (0..5000).map(|i| serde_json::json!({
            "id": i,
            "name": format!("user number {i}"),
            "email": format!("user{i}@example.com"),
            "active": i % 2 == 0,
            "score": i as f64 * 1.5,
        })).collect::<Vec<_>>(),
    }))
    .unwrap();
    rows.push(measure("json_format_large", runs, || {
        std::hint::black_box(jsonformat::format(&large_json).unwrap_or_default());
    }));

    // --- plugin operations --------------------------------------------------

    // The two checked-in plugin manifests, read once at setup; only parsing
    // runs inside the samples.
    let plugin_fixtures = std::path::Path::new("fixtures/plugins");
    let plugin_manifest_texts: Vec<String> = ["dart-flutter", "python-lsp"]
        .iter()
        .map(|name| {
            std::fs::read_to_string(plugin_fixtures.join(name).join("plugin.toml"))
                .expect("plugin manifest fixture")
        })
        .collect();
    rows.push(measure("plugins_manifest_parse", runs, || {
        for text in &plugin_manifest_texts {
            std::hint::black_box(pluginmanifest::parse(text).expect("fixture manifest parses"));
        }
    }));

    // The same fixtures copied into a scratch plugins dir, as if installed, so
    // the sample is the real directory scan, parse and contribution resolve.
    let plugins_dir = write_plugin_fixtures();
    rows.push(measure("plugins_registry_load_dir", runs, || {
        let mut registry = Registry::new();
        let loaded = registry.load_dir(&plugins_dir);
        std::hint::black_box((loaded, registry.plugins().len(), registry.servers().len()));
    }));

    // Expand every run configuration the fixtures contribute. `device` and
    // `project` are the values the IDE discovers at run time, and together
    // they cover every placeholder the fixture run commands use.
    let run_values = [("device", "emulator-5554"), ("project", "C:/work/app")];
    let fixture_runs: Vec<pluginrun::RunConfig> = plugin_manifest_texts
        .iter()
        .flat_map(|text| {
            let manifest = pluginmanifest::parse(text).expect("fixture manifest parses");
            pluginrun::from_manifest(&manifest).0
        })
        .collect();
    rows.push(measure("plugins_run_config_expand_x100", runs, || {
        let mut expanded = 0usize;
        // Repeated like `line_index_lookup_x1000` so one sample stays above
        // the harness's timer resolution.
        for _ in 0..100 {
            for run in &fixture_runs {
                let command =
                    pluginrun::expand(&run.command, &run_values).expect("fixture run expands");
                expanded += command.len();
            }
        }
        std::hint::black_box(expanded);
    }));

    // The routing hot path behind `Studio::plugin_lsp_for`: a registry built
    // from the fixture plugins, then 1000 file-to-server lookups cycling a
    // Dart file (claimed by a fixture), a TypeScript file (no fixture server)
    // and an unknown extension (no language at all).
    let mut routing_registry = Registry::new();
    routing_registry.load_dir(&plugins_dir);
    let routing_paths = ["lib/main.dart", "src/app.ts", "data/blob.xyz"];
    rows.push(measure("plugins_route_file_x1000", runs, || {
        let mut routed = 0usize;
        for i in 0..1000 {
            let path = std::path::Path::new(routing_paths[i % routing_paths.len()]);
            if routing_registry
                .servers()
                .iter()
                .find(|server| {
                    pluginlsp::language_matches_with_filetypes(
                        server,
                        path,
                        &routing_registry.filetypes,
                    )
                })
                .is_some()
            {
                routed += 1;
            }
        }
        std::hint::black_box(routed);
    }));
    let _ = std::fs::remove_dir_all(&plugins_dir);

    // --- startup-oriented cases (headless, no window) -----------------------

    // Studio::new reads settings, recent projects and Local History from
    // APPDATA. Tests disable the private `local_history_root` directly; a
    // separate crate cannot, so the whole bench process points APPDATA at a
    // temp directory instead. `restore_session` is public and stays off.
    let appdata = std::env::temp_dir().join("rstudio-bench-appdata");
    let _ = std::fs::create_dir_all(&appdata);
    std::env::set_var("APPDATA", &appdata);

    let cli = std::path::PathBuf::from("does-not-exist-rstudio.exe");
    let fixture = std::path::Path::new("fixtures/variants-app");
    rows.push(measure("studio_open_fixture", runs, || {
        let mut studio = studio::Studio::new(cli.clone());
        studio.restore_session = false;
        studio.load_project(fixture);
        std::hint::black_box((studio.tabs.len(), studio.active_tab));
    }));

    // Read the fixture once; only the index build is timed.
    let fixture_files = source_files(fixture);
    let index_inputs: Vec<(String, &str)> = fixture_files
        .iter()
        .map(|(path, text)| (path.clone(), text.as_str()))
        .collect();
    rows.push(measure("project_index_fixture", runs, || {
        std::hint::black_box(project_index::ProjectIndex::build(&index_inputs));
    }));

    // Seed a saved session from the fixture, then time reading it back and
    // restoring it against a disk list where every third tab is gone.
    let mut session_tabs: Vec<String> = fixture_files
        .iter()
        .take(8)
        .map(|(path, _)| path.clone())
        .collect();
    if session_tabs.is_empty() {
        session_tabs.push(fixture.to_string_lossy().into_owned());
    }
    let existing: Vec<String> = session_tabs
        .iter()
        .enumerate()
        .filter(|(index, _)| index % 3 != 0)
        .map(|(_, path)| path.clone())
        .collect();
    let saved_session = workspacesession::serialize(&workspacesession::Session {
        root: fixture.to_string_lossy().into_owned(),
        tabs: session_tabs,
        active: 3,
        panes: vec![("Project".to_string(), true), ("Build".to_string(), false)],
    });
    rows.push(measure("workspace_restore_fixture", runs, || {
        let session = workspacesession::parse(&saved_session).expect("seeded session parses");
        std::hint::black_box(workspacesession::restore(&session, &existing));
    }));

    // Generated stress tier: a throwaway project with 500 Kotlin files,
    // opened and indexed like the fixture above. Removed after the samples.
    let stress_dir = write_stress_project();
    rows.push(measure("studio_open_stress", runs, || {
        let mut studio = studio::Studio::new(cli.clone());
        studio.restore_session = false;
        studio.load_project(&stress_dir);
        std::hint::black_box((studio.tabs.len(), studio.active_tab));
    }));

    let stress_files = source_files(&stress_dir);
    let stress_inputs: Vec<(String, &str)> = stress_files
        .iter()
        .map(|(path, text)| (path.clone(), text.as_str()))
        .collect();
    rows.push(measure("project_index_stress", runs, || {
        std::hint::black_box(project_index::ProjectIndex::build(&stress_inputs));
    }));

    // Large-file tier: one ~10 MB Kotlin file, opened and tokenised. The open
    // case includes the first visible viewport (200 lines); the full pass is
    // a separate row so the two costs stay distinguishable.
    let large_path = write_large_kotlin_file();
    rows.push(measure("large_file_open_10mb", runs, || {
        let document = studio::Document::open(&large_path).expect("large document opens");
        std::hint::black_box(highlight::tokens_for_lines(&document.text, 1, 200));
    }));
    let large_text = std::fs::read_to_string(&large_path).expect("large source reread");
    let large_lines = large_text.split('\n').count();
    rows.push(measure("large_file_full_highlight_10mb", runs, || {
        std::hint::black_box(highlight::tokens_for_lines(&large_text, 1, large_lines));
    }));

    let _ = std::fs::remove_dir_all(&stress_dir);
    let _ = std::fs::remove_file(&large_path);

    // Tab switch: ~20 fixture files are open in one Studio; each sample moves
    // between two neighbouring tabs and refreshes the active buffer through
    // the real `Studio::refresh_highlight` path.
    let mut tab_studio = studio::Studio::new(cli.clone());
    tab_studio.restore_session = false;
    tab_studio.load_project(fixture);
    for (path, _) in fixture_files.iter().take(20) {
        tab_studio.request_file(std::path::Path::new(path));
    }
    if tab_studio.tabs.len() >= 2 {
        tab_studio.active_tab = 0;
        rows.push(measure("tab_switch_fixture", runs, || {
            tab_studio.active_tab = if tab_studio.active_tab == 0 { 1 } else { 0 };
            tab_studio.refresh_highlight();
            std::hint::black_box(tab_studio.active_tab);
        }));
    }

    // Undo: a fresh document is prepared with 100 recorded command edits
    // outside the timed region; the sample is the whole undo run, so the
    // per-undo cost is this median divided by 100.
    if let Some((undo_path, _)) = fixture_files.first() {
        rows.push(measure_with_setup(
            "undo_100_edits",
            runs,
            || {
                let mut document = studio::Document::open(std::path::Path::new(undo_path))
                    .expect("undo document opens");
                for i in 0..100 {
                    let old = document.text.clone();
                    let before = document.caret_state();
                    document.text.push_str(&format!("// edit {i}\n"));
                    let end = document.text.chars().count();
                    document.set_caret(end, end);
                    document.record_command(&old, before, document.caret_state());
                }
                document
            },
            |document| {
                let mut undos = 0;
                while document.undo().is_some() {
                    undos += 1;
                }
                std::hint::black_box(undos);
            },
        ));
    }

    // --- large Android-like project tiers ----------------------------------

    if large {
        let sizes: Vec<usize> = if large_sizes.is_empty() {
            vec![1000, 10_000, 50_000, 100_000]
        } else {
            large_sizes.clone()
        };
        for size in sizes {
            let root = match largefixtures::ensure_fixture(&fixture_root, size) {
                Ok(root) => root,
                Err(error) => {
                    eprintln!("fixture {size} skipped: {error}");
                    continue;
                }
            };
            let tier_runs = if size >= 50_000 { 1 } else { runs };
            let excluded = largefixtures::GENERATED_DIRS;
            eprintln!("large tier {size}: {}", root.display());

            rows.push(measure_case(
                "large",
                format!("large_file_snapshot_{size}"),
                tier_runs,
                || {
                    std::hint::black_box(rstudio::filewatch::snapshot(&root, excluded));
                },
            ));
            rows.push(measure_case(
                "large",
                format!("large_tree_scan_{size}"),
                tier_runs,
                || {
                    std::hint::black_box(studio::scan_tree(&root));
                },
            ));
            rows.push(measure_case(
                "large",
                format!("large_studio_open_{size}"),
                tier_runs,
                || {
                    let mut studio = studio::Studio::new(cli.clone());
                    studio.restore_session = false;
                    studio.load_project(&root);
                    std::hint::black_box((studio.tree.len(), studio.tabs.len()));
                },
            ));
            rows.push(measure_case(
                "large",
                format!("large_studio_open_to_indexed_{size}"),
                tier_runs,
                || {
                    let mut studio = studio::Studio::new(cli.clone());
                    studio.restore_session = false;
                    studio.load_project(&root);
                    let ready = studio.wait_for_search_index(Duration::from_secs(600));
                    std::hint::black_box((ready, studio.search_symbol_count()));
                },
            ));

            let files = largefixtures::read_source_files(&root);
            let inputs: Vec<(String, &str)> = files
                .iter()
                .map(|(path, text)| (path.clone(), text.as_str()))
                .collect();
            rows.push(measure_case(
                "large",
                format!("large_index_build_{size}"),
                tier_runs,
                || {
                    std::hint::black_box(project_index::ProjectIndex::build(&inputs));
                },
            ));
            let index = project_index::ProjectIndex::build(&inputs);
            rows.push(measure_case(
                "large",
                format!("large_symbol_search_{size}"),
                tier_runs,
                || {
                    std::hint::black_box(index.query("Screen1").len());
                },
            ));
            if let Some((target_path, original_text)) = files.first() {
                let alternate = format!(
                    "{original_text}\n// bench edit\nclass BenchEdited{size} {{ fun edited() = 1 }}\n"
                );
                let mut updated_index = index.clone();
                let mut use_alternate = false;
                rows.push(measure_case(
                    "large",
                    format!("large_incremental_update_{size}"),
                    tier_runs,
                    || {
                        use_alternate = !use_alternate;
                        updated_index.update(
                            target_path,
                            if use_alternate {
                                &alternate
                            } else {
                                original_text
                            },
                        );
                        std::hint::black_box(updated_index.len());
                    },
                ));
            }

            let mut cached = match project_index::IncrementalIndex::from_disk(
                &root,
                excluded,
                4 * 1024 * 1024,
            ) {
                Ok(cached) => cached,
                Err(error) => {
                    eprintln!("incremental index {size} failed: {error}");
                    continue;
                }
            };
            rows.push(measure_case(
                "large",
                format!("large_incremental_resync_unchanged_{size}"),
                tier_runs,
                || {
                    let report = cached
                        .sync_from_disk(&root, excluded, 4 * 1024 * 1024, || false)
                        .expect("incremental resync");
                    std::hint::black_box((report.unchanged, report.changed(), report.removed));
                },
            ));
            rows.push(measure_case(
                "large",
                format!("large_global_search_{size}"),
                tier_runs,
                || {
                    let (hits, truncated) = findinfiles::search_project(
                        &root,
                        &[],
                        "NoSuchSymbolAnywhere_987654",
                        false,
                    );
                    std::hint::black_box((hits.len(), truncated));
                },
            ));

            let snapshot = procmetrics::snapshot(std::process::id());
            let mb = 1024.0 * 1024.0;
            rows.push(Row::new(
                format!("large_private_mb_{size}"),
                "large",
                "MB",
                "process private bytes after loading fixture sources and building the index",
                vec![snapshot.root.private_bytes as f64 / mb],
            ));
            rows.push(Row::new(
                format!("large_working_set_mb_{size}"),
                "large",
                "MB",
                "process working set after loading fixture sources and building the index",
                vec![snapshot.root.working_set_bytes as f64 / mb],
            ));

            let mut reopen_studio = studio::Studio::new(cli.clone());
            reopen_studio.restore_session = false;
            reopen_studio.load_project(&root);
            rows.push(measure_case(
                "large",
                format!("large_close_reopen_{size}"),
                tier_runs,
                || {
                    reopen_studio.close_project();
                    reopen_studio.load_project(&root);
                    std::hint::black_box(reopen_studio.tree.len());
                },
            ));
            drop(reopen_studio);
            drop(cached);
            drop(index);
            drop(inputs);
            drop(files);

            // IDE-only memory: harness copies above are dropped first, so
            // these rows reflect Studio's own index and cleanup only.
            let mut mem_studio = studio::Studio::new(cli.clone());
            mem_studio.restore_session = false;
            mem_studio.load_project(&root);
            let ready = mem_studio.wait_for_search_index(Duration::from_secs(600));
            let loaded = procmetrics::snapshot(std::process::id());
            rows.push(Row::new(
                format!("large_studio_index_private_mb_{size}"),
                "large",
                "MB",
                "IDE-only private bytes with project open and search index ready",
                vec![loaded.root.private_bytes as f64 / mb],
            ));
            rows.push(Row::new(
                format!("large_studio_index_working_mb_{size}"),
                "large",
                "MB",
                "IDE-only working set with project open and search index ready",
                vec![loaded.root.working_set_bytes as f64 / mb],
            ));
            let _ = ready;
            mem_studio.close_project();
            let closed = procmetrics::snapshot(std::process::id());
            rows.push(Row::new(
                format!("large_studio_after_close_private_mb_{size}"),
                "large",
                "MB",
                "IDE-only private bytes after closing the project",
                vec![closed.root.private_bytes as f64 / mb],
            ));
            rows.push(Row::new(
                format!("large_studio_after_close_working_mb_{size}"),
                "large",
                "MB",
                "IDE-only working set after closing the project",
                vec![closed.root.working_set_bytes as f64 / mb],
            ));
            drop(mem_studio);
        }
    }

    // --- synchronous legacy path (pre-background comparison) ----------------

    // The old Welcome -> Plugins path called this on the GUI thread every
    // time: PATH resolve for every catalog server plus a verification
    // fingerprint. Kept as its own row to quantify the removed work.
    let legacy_studio = gui_studio(&cli, WelcomePage::Projects, false, None);
    rows.push(measure("legacy_sync_catalog_plugin_rows_200", runs, || {
        std::hint::black_box(legacy_studio.catalog_plugin_rows().len());
    }));

    // --- synthetic plugin discovery / filter tiers (200, 500, 1000) --------

    let base_entries = rstudio::plugincatalog::entries();
    for size in [200usize, 500, 1000] {
        let mut entries: Vec<CatalogEntry> = base_entries.iter().cloned().collect();
        let mut index = 0usize;
        while entries.len() < size {
            let mut clone = base_entries[index % base_entries.len()].clone();
            clone.id = Box::leak(format!("{}-{index}", clone.id).into_boxed_str());
            entries.push(clone);
            index += 1;
        }
        let entries = entries;
        rows.push(measure_setup_named(
            "synthetic",
            format!("discovery_scan_{size}_entries"),
            runs,
            || (entries.clone(), empty_resolver()),
            |(entries, resolver)| {
                let result = plugin_discovery::scan_catalog(
                    entries,
                    None,
                    resolver,
                    &HashMap::new(),
                    &HashMap::new(),
                )
                .expect("scan succeeds");
                std::hint::black_box(result.0.len());
            },
        ));
        let mut resolver = empty_resolver();
        let (scan_rows, _, _, _) = plugin_discovery::scan_catalog(
            &entries,
            None,
            &mut resolver,
            &HashMap::new(),
            &HashMap::new(),
        )
        .expect("scan succeeds");
        let snapshot = DiscoverySnapshot::from_rows(1, scan_rows);
        rows.push(measure_setup_named(
            "synthetic",
            format!("filter_catalog_{size}_entries"),
            runs,
            || snapshot.clone(),
            |snapshot| {
                let hits = plugin_discovery::filter_catalog_indices(
                    snapshot,
                    "typescript",
                    InstalledFilter::All,
                    true,
                );
                std::hint::black_box(hits.len());
            },
        ));
    }

    // --- GUI frame cases (headless egui_kittest) ----------------------------

    if gui {
        let fixture_gui = fixture.to_path_buf();
        let welcome_setup = {
            let cli = cli.clone();
            let fixture_gui = fixture_gui.clone();
            move || {
                gui_harness(gui_studio(
                    &cli,
                    WelcomePage::Plugins,
                    false,
                    Some(&fixture_gui),
                ))
            }
        };
        rows.push(measure_fresh(
            "gui",
            "welcome_plugins_first_frame",
            runs,
            "first frame after switching to Welcome -> Plugins; discovery runs in background",
            welcome_setup,
            |h| {
                let start = Instant::now();
                h.step();
                start.elapsed().as_secs_f64() * 1000.0
            },
        ));
        rows.push(measure_fresh(
            "gui",
            "welcome_plugins_warm_frame",
            runs,
            "second frame of the same page (cached snapshot/filter)",
            {
                let cli = cli.clone();
                let fixture_gui = fixture_gui.clone();
                move || {
                    let mut h = gui_harness(gui_studio(
                        &cli,
                        WelcomePage::Plugins,
                        false,
                        Some(&fixture_gui),
                    ));
                    h.step();
                    h
                }
            },
            |h| {
                let start = Instant::now();
                h.step();
                start.elapsed().as_secs_f64() * 1000.0
            },
        ));
        let marketplace_setup = {
            let cli = cli.clone();
            let fixture_gui = fixture_gui.clone();
            move || {
                gui_harness(gui_studio(
                    &cli,
                    WelcomePage::Projects,
                    true,
                    Some(&fixture_gui),
                ))
            }
        };
        rows.push(measure_fresh(
            "gui",
            "marketplace_first_frame",
            runs,
            "first Marketplace frame; listing parsed once, discovery in background",
            marketplace_setup,
            |h| {
                let start = Instant::now();
                h.step();
                start.elapsed().as_secs_f64() * 1000.0
            },
        ));
        // Search latency through the cached filter path (200-entry catalog).
        let cli_search = cli.clone();
        rows.push(measure_setup_named(
            "gui",
            "plugin_search_200_entries".to_string(),
            runs,
            || {
                let mut studio = studio::Studio::new(cli_search.clone());
                studio.restore_session = false;
                studio.set_discovery_provider(Some(Arc::new(FixtureSnapshotProvider)));
                let _ = studio.catalog_ui_snapshot();
                let deadline = Instant::now() + Duration::from_secs(5);
                while studio.discovery_pending() && Instant::now() < deadline {
                    studio.poll_plugin_discovery();
                    std::thread::sleep(Duration::from_millis(1));
                }
                studio
            },
            |studio| {
                let start = Instant::now();
                for query in ["type", "python", "java", "rust", "git", "docker", "lint"] {
                    std::hint::black_box(studio.plugin_filtered_indices(
                        true,
                        query,
                        InstalledFilter::All,
                    ));
                }
                std::hint::black_box(start.elapsed().as_secs_f64() * 1000.0 / 7.0);
            },
        ));
        let mut market_studio = gui_studio(&cli, WelcomePage::Projects, true, Some(&fixture_gui));
        let _ = market_studio.marketplace_ui();
        let mut query_index = 0usize;
        rows.push(measure("marketplace_search_filter", runs, || {
            let queries = ["lang", "flutter", "kotlin", "server", "format"];
            market_studio.marketplace_query = queries[query_index % queries.len()].to_string();
            query_index += 1;
            std::hint::black_box(market_studio.marketplace_filtered_view(false, false, false));
        }));
        // Editor input: one typed character + highlight refresh.
        let mut editor_studio = gui_studio(&cli, WelcomePage::Projects, false, Some(&fixture_gui));
        if let Some(path) = fixture_files.first().map(|(path, _)| PathBuf::from(path)) {
            editor_studio.request_file(&path);
            rows.push(measure("editor_input_char", runs, || {
                if let Some(doc) = editor_studio.doc_mut() {
                    doc.text.push('x');
                    let end = doc.text.chars().count();
                    doc.set_caret(end, end);
                }
                editor_studio.refresh_highlight();
                std::hint::black_box(editor_studio.doc().map(|doc| doc.text.len()));
            }));
        }
    }

    // --- real process measurements (release executable) ---------------------

    let mut process_rows: Vec<Row> = Vec::new();
    if gui {
        let exe = PathBuf::from("target/release/rust-studio.exe");
        if exe.is_file() {
            let mut cold_ms = Vec::new();
            let mut warm_ms = Vec::new();
            let mut private_mb = Vec::new();
            let mut working_mb = Vec::new();
            let mut peak_mb = Vec::new();
            let mut idle_cpu = Vec::new();
            for sample in 0..runs {
                let start = Instant::now();
                let child = Command::new(&exe)
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .spawn()
                    .expect("release rust-studio spawns");
                let pid = child.id();
                let visible = procmetrics::wait_for_visible_window(pid, 30_000);
                let startup_ms = start.elapsed().as_secs_f64() * 1000.0;
                if visible {
                    procmetrics::wait_for_input_idle(pid, 5_000);
                    if sample == 0 {
                        cold_ms.push(startup_ms);
                    } else {
                        warm_ms.push(startup_ms);
                    }
                    // Let startup work settle, then measure idle CPU without input.
                    let settle = Duration::from_secs(3);
                    let idle_start = Instant::now();
                    while idle_start.elapsed() < settle {
                        std::thread::sleep(Duration::from_millis(50));
                    }
                    let first = procmetrics::snapshot(pid);
                    let t0 = Instant::now();
                    std::thread::sleep(Duration::from_secs(idle_seconds));
                    let second = procmetrics::snapshot(pid);
                    let elapsed_ms = t0.elapsed().as_secs_f64() * 1000.0;
                    let cpu_pct = if elapsed_ms > 0.0 {
                        (second.tree.cpu_ms - first.tree.cpu_ms) / elapsed_ms * 100.0
                            / procmetrics::logical_cpus() as f64
                    } else {
                        0.0
                    };
                    idle_cpu.push(cpu_pct);
                    let mb = 1024.0 * 1024.0;
                    private_mb.push(second.root.private_bytes as f64 / mb);
                    working_mb.push(second.root.working_set_bytes as f64 / mb);
                    peak_mb.push(second.root.peak_working_set_bytes as f64 / mb);
                }
                let mut child = child;
                let _ = child.kill();
                let _ = child.wait();
            }
            if !cold_ms.is_empty() {
                process_rows.push(Row::new(
                    "startup_cold_to_window",
                    "process",
                    "ms",
                    "first launch: spawn to visible window tidied with WaitForInputIdle",
                    cold_ms,
                ));
            }
            if !warm_ms.is_empty() {
                process_rows.push(Row::new(
                    "startup_warm_to_window",
                    "process",
                    "ms",
                    "later launches under the same session",
                    warm_ms,
                ));
            }
            if !idle_cpu.is_empty() {
                process_rows.push(Row::new(
                    "idle_cpu_percent_total_capacity",
                    "process",
                    "%",
                    format!("IDE-only tree CPU over {idle_seconds}s idle after settle, % of all logical CPUs"),
                    idle_cpu,
                ));
                process_rows.push(Row::new(
                    "idle_private_mb",
                    "process",
                    "MB",
                    "IDE-only private bytes after settle",
                    private_mb,
                ));
                process_rows.push(Row::new(
                    "idle_working_set_mb",
                    "process",
                    "MB",
                    "IDE-only working set after settle",
                    working_mb,
                ));
                process_rows.push(Row::new(
                    "peak_working_set_mb",
                    "process",
                    "MB",
                    "IDE-only peak working set",
                    peak_mb,
                ));
            }
        } else {
            eprintln!("process measurements skipped: target/release/rust-studio.exe not built");
        }
    }
    rows.extend(process_rows);

    // Filtered cases leave empty rows behind; print only what was measured.
    let measured: Vec<&Row> = rows.iter().filter(|row| !row.samples.is_empty()).collect();

    if let Some(path) = &export_json {
        let json_rows: Vec<serde_json::Value> = measured
            .iter()
            .map(|row| {
                serde_json::json!({
                    "name": row.name,
                    "suite": row.suite,
                    "unit": row.unit,
                    "note": row.note,
                    "runs": row.samples.len(),
                    "samples": row.samples,
                    "min": row.min(),
                    "median": row.median(),
                    "p95": row.p95(),
                    "max": row.max(),
                })
            })
            .collect();
        let report = serde_json::json!({
            "metadata": metadata(&fixture),
            "rows": json_rows,
        });
        std::fs::write(path, serde_json::to_string_pretty(&report).unwrap())
            .expect("write json report");
    }
    if let Some(path) = &export_markdown {
        let mut text = String::from("# Rust Studio benchmark report\n\n");
        let meta = metadata(&fixture);
        for (key, value) in &meta {
            text.push_str(&format!("- {key}: {value}\n"));
        }
        text.push_str("\n| Bench | Suite | Unit | Runs | Median | p95 | Max | Note |\n|---|---|---|---|---|---|---|---|\n");
        for row in &measured {
            text.push_str(&format!(
                "| {} | {} | {} | {} | {:.3} | {:.3} | {:.3} | {} |\n",
                row.name,
                row.suite,
                row.unit,
                row.samples.len(),
                row.median(),
                row.p95(),
                row.max(),
                row.note
            ));
        }
        std::fs::write(path, text).expect("write markdown report");
    }

    if json {
        for row in &measured {
            println!(
                "{}",
                serde_json::json!({
                    "bench": row.name,
                    "runs": row.samples.len(),
                    "minMs": row.min(),
                    "medianMs": row.median(),
                    "p95Ms": row.p95(),
                    "maxMs": row.max(),
                })
            );
        }
        return;
    }

    println!(
        "{:<34} {:>9} {:>9} {:>9} {:>9}",
        "bench", "runs", "median", "p95", "max"
    );
    for row in &measured {
        println!(
            "{:<34} {:>9} {:>9.3} {:>9.3} {:>9.3}",
            row.name,
            row.samples.len(),
            row.median(),
            row.p95(),
            row.max()
        );
    }
    println!("\nTimes are milliseconds on this machine; compare revisions, not machines.");
}
