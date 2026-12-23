//! Reproducible micro-benchmarks for Rust Studio's hot paths.
//!
//! Runs as `cargo bench --bench ide -- [--runs N] [--json]`. Every case is a
//! pure library call (plus headless `Studio` startup cases), so numbers are
//! comparable across revisions on the same machine. GUI startup, memory and
//! input latency are not measured here and stay `unmeasured` in BENCHMARKS.md
//! until a harness for them exists.

use std::time::Instant;

use rstudio::{
    bracketmatch, diff, findinfiles, fuzzy, highlight, jsonformat, lineindex, livetemplates,
    pluginlsp, pluginmanifest, pluginregistry::Registry, pluginrun, project_index, studio,
    workspacesession,
};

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

/// One measured case: sample count and the raw millisecond samples.
struct Row {
    name: &'static str,
    samples: Vec<f64>,
}

impl Row {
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

fn measure(name: &'static str, runs: usize, mut f: impl FnMut()) -> Row {
    if !selected(name) {
        // Filtered out: skip the work. The empty row is never printed.
        return Row {
            name,
            samples: Vec::new(),
        };
    }
    f(); // warm up caches and allocator
    let mut samples = Vec::with_capacity(runs);
    for _ in 0..runs {
        let start = Instant::now();
        f();
        samples.push(start.elapsed().as_secs_f64() * 1000.0);
    }
    Row { name, samples }
}

/// Like [`measure`], but a fresh value is prepared outside the timed region
/// for every sample, so setup cost never lands in the sample.
fn measure_with_setup<T>(
    name: &'static str,
    runs: usize,
    mut setup: impl FnMut() -> T,
    mut f: impl FnMut(&mut T),
) -> Row {
    if !selected(name) {
        // Filtered out: neither setup nor the timed work runs.
        return Row {
            name,
            samples: Vec::new(),
        };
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
    Row { name, samples }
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
    let mut filters: Vec<String> = Vec::new();
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--runs" => runs = args.next().and_then(|n| n.parse().ok()).unwrap_or(5).max(1),
            "--json" => json = true,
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

    // Filtered cases leave empty rows behind; print only what was measured.
    let measured: Vec<&Row> = rows.iter().filter(|row| !row.samples.is_empty()).collect();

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
