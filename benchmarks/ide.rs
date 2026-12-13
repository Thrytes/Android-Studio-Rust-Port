//! Reproducible micro-benchmarks for Rust Studio's hot paths.
//!
//! Runs as `cargo bench --bench ide -- [--runs N] [--json]`. Every case is a
//! pure library call, so numbers are comparable across revisions on the same
//! machine. Startup, memory and input latency of the GUI are not measured here
//! and stay `unmeasured` in BENCHMARKS.md until a harness for them exists.

use std::time::Instant;

use rstudio::{bracketmatch, fuzzy, highlight, jsonformat, lineindex, livetemplates};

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
    f(); // warm up caches and allocator
    let mut samples = Vec::with_capacity(runs);
    for _ in 0..runs {
        let start = Instant::now();
        f();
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

fn main() {
    let mut runs = 5usize;
    let mut json = false;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--runs" => {
                runs = args
                    .next()
                    .and_then(|n| n.parse().ok())
                    .unwrap_or(5)
                    .max(1)
            }
            "--json" => json = true,
            // Cargo passes the harness mode through; this executable is the
            // harness, so the flag carries no extra meaning.
            "--bench" | "--test" => {}
            other => {
                eprintln!("unknown argument `{other}`");
                std::process::exit(2);
            }
        }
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

    if json {
        for row in &rows {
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

    println!("{:<34} {:>9} {:>9} {:>9} {:>9}", "bench", "runs", "median", "p95", "max");
    for row in &rows {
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
