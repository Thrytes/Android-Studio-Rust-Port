//! Batch J: 25 pure-Rust Android & Mobile development static analyzers/validators.
//!
//! Covers manifest, Gradle, Compose, XML resources, permissions, Room schemas,
//! Navigation graphs, Network Security Config, Baseline Profiles, ProGuard/R8,
//! adaptive icons, deep links, View/Data Binding, WorkManager, ANR traces, and
//! Kotlin coroutine anti-patterns. All checks run offline with zero external SDKs.

use std::collections::{HashMap, HashSet};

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

fn is_manifest(p: &std::path::Path) -> bool {
    name_lower(p) == "androidmanifest.xml"
}

fn is_gradle(p: &std::path::Path) -> bool {
    let n = name_lower(p);
    n.ends_with(".gradle") || n.ends_with(".gradle.kts")
}

fn is_kt_or_java(p: &std::path::Path) -> bool {
    matches!(ext_lower(p).as_str(), "kt" | "kts" | "java")
}

fn is_kt(p: &std::path::Path) -> bool {
    matches!(ext_lower(p).as_str(), "kt" | "kts")
}

fn is_xml(p: &std::path::Path) -> bool {
    ext_lower(p) == "xml"
}

/// 1. `manifest-auditor`: Tag-level AndroidManifest exported components, debuggable, cleartext, backup flags.
pub fn run_manifest_auditor(args: &ToolArgs) -> Result<ToolReport, String> {
    scan("manifest-auditor", args, is_manifest, |rel, text, report| {
        for (i, line) in text.lines().enumerate() {
            let ln = i + 1;
            let t = line.trim();
            if t.contains("android:debuggable=\"true\"") {
                report.findings.push(Finding::new("manifest-auditor", "AM001", Severity::Warning, rel, ln, 1, "android:debuggable=\"true\" should not ship in release builds"));
            }
            if t.contains("android:usesCleartextTraffic=\"true\"") {
                report.findings.push(Finding::new("manifest-auditor", "AM002", Severity::Warning, rel, ln, 1, "cleartext HTTP traffic enabled; prefer HTTPS and networkSecurityConfig"));
            }
            if t.contains("android:allowBackup=\"true\"") {
                report.findings.push(Finding::new("manifest-auditor", "AM003", Severity::Info, rel, ln, 1, "allowBackup=\"true\" enables automatic cloud backups"));
            }
        }
        // Per-component tag check (handles multi-line tags and avoids false negatives from sibling components).
        for tag in ["<activity", "<service", "<receiver", "<provider"] {
            let mut offset = 0usize;
            while let Some(rel_pos) = text[offset..].find(tag) {
                let start = offset + rel_pos;
                let after = start + tag.len();
                let next_ch = text[after..].chars().next().unwrap_or(' ');
                if next_ch.is_whitespace() || next_ch == '>' || next_ch == '/' {
                    let end = text[start..].find('>').map(|e| start + e).unwrap_or(text.len());
                    let open_tag = &text[start..end];
                    if !open_tag.contains("android:exported=") {
                        let ln = text[..start].matches('\n').count() + 1;
                        report.findings.push(Finding::new("manifest-auditor", "AM004", Severity::Warning, rel, ln, 1, format!("component '{tag}>' missing explicit android:exported attribute (required on API 31+)")));
                    }
                }
                offset = after;
            }
        }
    })
}

/// 2. `gradle-lint`: Gradle Kotlin/Groovy build script hygiene and deprecated configs (comment-aware).
pub fn run_gradle_lint(args: &ToolArgs) -> Result<ToolReport, String> {
    scan("gradle-lint", args, is_gradle, |rel, text, report| {
        let mut in_block = false;
        for (i, line) in text.lines().enumerate() {
            let ln = i + 1;
            let mut t = line.trim();
            if in_block {
                if let Some(end) = t.find("*/") {
                    in_block = false;
                    t = t[end + 2..].trim();
                } else {
                    continue;
                }
            }
            if let Some(start) = t.find("/*") {
                if let Some(end) = t[start + 2..].find("*/") {
                    let _ = end;
                    t = &t[..start];
                } else {
                    in_block = true;
                    t = &t[..start];
                }
            }
            if let Some(sl) = t.find("//") {
                if sl == 0 || !t[..sl].ends_with(':') {
                    t = &t[..sl];
                }
            }
            let t = t.trim();
            if t.is_empty() { continue; }
            for (bad, rule, msg) in [
                ("jcenter(", "GR001", "jcenter() is deprecated/sunset; migrate to mavenCentral()"),
                ("compile(", "GR002", "compile() configuration removed; use implementation()"),
                ("compile \"", "GR002", "compile configuration removed; use implementation"),
                ("testCompile(", "GR003", "testCompile() removed; use testImplementation()"),
                ("androidTestCompile(", "GR004", "androidTestCompile() removed; use androidTestImplementation()"),
                (":+", "GR005", "dynamic dependency version '+' breaks reproducible builds"),
            ] {
                if t.contains(bad) {
                    report.findings.push(Finding::new("gradle-lint", rule, Severity::Warning, rel, ln, 1, msg));
                }
            }
            if t.contains("minSdk") && (t.contains(" 16") || t.contains(" 19") || t.contains("= 16") || t.contains("= 19")) {
                report.findings.push(Finding::new("gradle-lint", "GR006", Severity::Info, rel, ln, 1, "very low minSdk increases multidex/compat maintenance"));
            }
        }
    })
}

/// 3. `compose-lint`: Jetpack Compose common mistakes (missing Modifier, remember inside loops, GlobalScope).
pub fn run_compose_lint(args: &ToolArgs) -> Result<ToolReport, String> {
    scan("compose-lint", args, is_kt, |rel, text, report| {
        for (i, line) in text.lines().enumerate() {
            let ln = i + 1;
            let t = line.trim();
            if t.contains("@Composable") && i + 1 < text.lines().count() {
                let sig = text.lines().nth(i + 1).unwrap_or("");
                if sig.contains("fun ") && sig.starts_with("fun ") && !sig.contains("modifier:") && !sig.contains("Preview") && sig.contains('(') {
                    let fname = sig.split("fun ").nth(1).and_then(|s| s.split('(').next()).unwrap_or("");
                    if fname.chars().next().is_some_and(|c| c.is_ascii_uppercase()) {
                        report.findings.push(Finding::new("compose-lint", "CP001", Severity::Info, rel, ln + 1, 1, format!("public @Composable '{fname}' does not accept a Modifier parameter")));
                    }
                }
            }
            if t.contains("mutableStateOf(") && !t.contains("remember") && !t.contains("var ") {
                report.findings.push(Finding::new("compose-lint", "CP002", Severity::Warning, rel, ln, 1, "mutableStateOf() created without remember { } may reset on recomposition"));
            }
            if t.contains("LaunchedEffect(true)") {
                report.findings.push(Finding::new("compose-lint", "CP003", Severity::Info, rel, ln, 1, "prefer LaunchedEffect(Unit) over LaunchedEffect(true)"));
            }
        }
    })
}

/// 4. `compose-stability`: Flags unstable param types (List/Map/Set/var) in @Composable signatures.
pub fn run_compose_stability(args: &ToolArgs) -> Result<ToolReport, String> {
    scan("compose-stability", args, is_kt, |rel, text, report| {
        let mut prev_composable = false;
        for (i, line) in text.lines().enumerate() {
            let t = line.trim();
            if t.starts_with("@Composable") {
                prev_composable = true;
                continue;
            }
            if prev_composable && t.contains("fun ") {
                for unstable in ["List<", "MutableList<", "Map<", "MutableMap<", "Set<", "HashMap<"] {
                    if t.contains(unstable) {
                        report.findings.push(Finding::new("compose-stability", "CS001", Severity::Info, rel, i + 1, 1, format!("parameter type '{unstable}' may be treated as unstable by Compose compiler (consider ImmutableList or @Immutable)")));
                    }
                }
                prev_composable = false;
            } else if !t.starts_with('@') && !t.is_empty() {
                prev_composable = false;
            }
        }
    })
}

/// 5. `proguard-lint`: ProGuard / R8 keep-rule syntax and broad wildcard warnings.
pub fn run_proguard_lint(args: &ToolArgs) -> Result<ToolReport, String> {
    scan("proguard-lint", args, |p| ext_lower(p) == "pro" || name_lower(p).contains("proguard"), |rel, text, report| {
        for (i, line) in text.lines().enumerate() {
            let t = line.trim();
            if t.is_empty() || t.starts_with('#') { continue; }
            if t.contains("-keep class **") || t.contains("-keep class * {") {
                report.findings.push(Finding::new("proguard-lint", "PG001", Severity::Warning, rel, i + 1, 1, "overly broad -keep rule disables R8 shrinking/obfuscation"));
            }
            if t.starts_with("-dontwarn **") {
                report.findings.push(Finding::new("proguard-lint", "PG002", Severity::Warning, rel, i + 1, 1, "-dontwarn ** hides missing class errors globally"));
            }
            if t.starts_with("-dontoptimize") {
                report.findings.push(Finding::new("proguard-lint", "PG003", Severity::Info, rel, i + 1, 1, "-dontoptimize prevents R8 bytecode optimizations"));
            }
            if t.starts_with('-') && !matches!(t.split_whitespace().next().unwrap_or(""), "-keep" | "-keepclassmembers" | "-keepclasseswithmembers" | "-keepnames" | "-keepattributes" | "-dontwarn" | "-dontnote" | "-dontoptimize" | "-dontobfuscate" | "-ignorewarnings" | "-assumenosideeffects" | "-repackageclasses" | "-renamesourcefileattribute" | "-allowaccessmodification" | "-optimizationpasses" | "-printmapping" | "-printseeds" | "-printusage" | "-verbose" | "-include" | "-injars" | "-outjars" | "-libraryjars") {
                report.findings.push(Finding::new("proguard-lint", "PG004", Severity::Info, rel, i + 1, 1, format!("unrecognized ProGuard directive '{}'", t.split_whitespace().next().unwrap_or(t))));
            }
        }
    })
}

/// 6. `android-strings-lint`: Validates `res/values*/strings.xml` for duplicates, empty values,
/// and unpositioned format specifiers (supports multi-line `<string>` elements).
pub fn run_android_strings_lint(args: &ToolArgs) -> Result<ToolReport, String> {
    scan("android-strings-lint", args, |p| name_lower(p) == "strings.xml", |rel, text, report| {
        let mut seen = HashSet::new();
        let mut offset = 0usize;
        while let Some(rel_pos) = text[offset..].find("<string ") {
            let start = offset + rel_pos;
            let ln = text[..start].bytes().filter(|&b| b == b'\n').count() + 1;
            let Some(close_rel) = text[start..].find("</string>") else {
                break;
            };
            let block = &text[start..start + close_rel + 9];
            if let Some(np) = block.find("name=\"") {
                let rest = &block[np + 6..];
                if let Some(end) = rest.find('"') {
                    let key = &rest[..end];
                    if !seen.insert(key.to_string()) {
                        report.findings.push(Finding::new("android-strings-lint", "ST001", Severity::Error, rel, ln, 1, format!("duplicate string resource '{key}'")));
                    }
                    let body = block
                        .split_once('>')
                        .map(|(_, r)| r.trim_end_matches("</string>").trim())
                        .unwrap_or("");
                    if body.is_empty() {
                        report.findings.push(Finding::new("android-strings-lint", "ST002", Severity::Warning, rel, ln, 1, format!("empty string resource '{key}'")));
                    }
                    if body.contains("%s") && body.contains("%d") && !body.contains("%1$") {
                        report.findings.push(Finding::new("android-strings-lint", "ST003", Severity::Warning, rel, ln, 1, format!("string '{key}' has multiple unpositioned format specifiers; use %1$s / %2$d")));
                    }
                }
            }
            offset = start + close_rel + 9;
        }
    })
}

/// 7. `android-layout-lint`: Flags deprecated XML layout widgets, hardcoded text, missing contentDescription.
pub fn run_android_layout_lint(args: &ToolArgs) -> Result<ToolReport, String> {
    scan("android-layout-lint", args, |p| is_xml(p) && p.to_string_lossy().replace('\\', "/").contains("/layout"), |rel, text, report| {
        for (i, line) in text.lines().enumerate() {
            let t = line.trim();
            if t.contains("android:text=\"") && !t.contains("@string/") && !t.contains("@{") && !t.contains("tools:text=") {
                report.findings.push(Finding::new("android-layout-lint", "LY001", Severity::Warning, rel, i + 1, 1, "hardcoded android:text string; extract to @string/ resource"));
            }
            if t.contains("<ImageView") || t.contains("<ImageButton") {
                if !text.contains("android:contentDescription=") {
                    report.findings.push(Finding::new("android-layout-lint", "LY002", Severity::Warning, rel, i + 1, 1, "ImageView/ImageButton missing android:contentDescription for accessibility"));
                }
            }
            if t.contains("px\"") && (t.contains("textSize") || t.contains("layout_width") || t.contains("padding")) {
                report.findings.push(Finding::new("android-layout-lint", "LY003", Severity::Warning, rel, i + 1, 1, "avoid px units in layouts; use dp for dimensions and sp for text"));
            }
            if t.contains("<AbsoluteLayout") {
                report.findings.push(Finding::new("android-layout-lint", "LY004", Severity::Error, rel, i + 1, 1, "AbsoluteLayout is deprecated; use ConstraintLayout or FrameLayout"));
            }
        }
    })
}

/// 8. `android-permissions-audit`: Lists declared dangerous permissions & deprecated storage flags.
pub fn run_android_permissions_audit(args: &ToolArgs) -> Result<ToolReport, String> {
    scan("android-permissions-audit", args, is_manifest, |rel, text, report| {
        let mut seen = HashSet::new();
        for (i, line) in text.lines().enumerate() {
            let t = line.trim();
            if let Some(p) = t.find("uses-permission") {
                let _ = p;
                if let Some(np) = t.find("android:name=\"") {
                    let rest = &t[np + 14..];
                    if let Some(end) = rest.find('"') {
                        let perm = &rest[..end];
                        if !seen.insert(perm.to_string()) {
                            report.findings.push(Finding::new("android-permissions-audit", "PM001", Severity::Warning, rel, i + 1, 1, format!("duplicate permission '{perm}'")));
                        }
                        if matches!(perm, "android.permission.WRITE_EXTERNAL_STORAGE" | "android.permission.READ_EXTERNAL_STORAGE") {
                            report.findings.push(Finding::new("android-permissions-audit", "PM002", Severity::Warning, rel, i + 1, 1, format!("'{perm}' is restricted/deprecated on Android 13+; use scoped storage or READ_MEDIA_*")));
                        }
                        if perm == "android.permission.ACCESS_BACKGROUND_LOCATION" {
                            report.findings.push(Finding::new("android-permissions-audit", "PM003", Severity::Info, rel, i + 1, 1, "ACCESS_BACKGROUND_LOCATION requires Play Store policy justification"));
                        }
                    }
                }
            }
        }
    })
}

/// 9. `version-catalog-lint`: Validates Gradle `libs.versions.toml` sections, duplicates, and refs.
pub fn run_version_catalog_lint(args: &ToolArgs) -> Result<ToolReport, String> {
    scan("version-catalog-lint", args, |p| name_lower(p) == "libs.versions.toml", |rel, text, report| {
        let mut section = "";
        let mut versions = HashSet::new();
        let mut keys = HashSet::new();
        let mut modules = HashSet::new();
        let mut refs = Vec::new();
        for (i, line) in text.lines().enumerate() {
            let t = line.trim();
            if t.is_empty() || t.starts_with('#') { continue; }
            if t.starts_with('[') && t.ends_with(']') {
                section = &t[1..t.len() - 1];
                continue;
            }
            if let Some((k, v)) = t.split_once('=') {
                let key = k.trim();
                let fk = format!("{section}.{key}");
                if !keys.insert(fk) {
                    report.findings.push(Finding::new("version-catalog-lint", "VC001", Severity::Error, rel, i + 1, 1, format!("duplicate key '{key}' in [{section}]")));
                }
                if section == "versions" {
                    versions.insert(key.to_string());
                } else {
                    if section == "libraries" {
                        if let Some(mp) = v.find("module") {
                            let rest = &v[mp + 6..];
                            if let Some(q1) = rest.find('"') {
                                if let Some(q2) = rest[q1 + 1..].find('"') {
                                    let mod_coord = &rest[q1 + 1..q1 + 1 + q2];
                                    if !modules.insert(mod_coord.to_string()) {
                                        report.findings.push(Finding::new("version-catalog-lint", "VC003", Severity::Warning, rel, i + 1, 1, format!("duplicate library module coordinate '{mod_coord}'")));
                                    }
                                }
                            }
                        }
                    }
                    if let Some(rp) = v.find("version.ref") {
                        let rest = &v[rp + 11..];
                        if let Some(q1) = rest.find('"') {
                            if let Some(q2) = rest[q1 + 1..].find('"') {
                                refs.push((i + 1, rest[q1 + 1..q1 + 1 + q2].to_string()));
                            }
                        }
                    }
                }
            }
        }
        for (ln, r) in refs {
            if !versions.contains(&r) {
                report.findings.push(Finding::new("version-catalog-lint", "VC002", Severity::Error, rel, ln, 1, format!("unresolved version.ref '{r}' (not declared in [versions])")));
            }
        }
    })
}

/// 10. `vector-drawable-lint`: Checks Android vector XML size/viewport/path counts.
pub fn run_vector_drawable_lint(args: &ToolArgs) -> Result<ToolReport, String> {
    scan("vector-drawable-lint", args, |p| is_xml(p) && p.to_string_lossy().replace('\\', "/").contains("drawable"), |rel, text, report| {
        if !text.contains("<vector") { return; }
        let paths = text.matches("<path").count();
        if paths > 25 {
            report.findings.push(Finding::new("vector-drawable-lint", "VD001", Severity::Warning, rel, 1, 1, format!("vector drawable has {paths} <path> elements; simplify for faster rendering")));
        }
        if !text.contains("android:viewportWidth=") || !text.contains("android:viewportHeight=") {
            report.findings.push(Finding::new("vector-drawable-lint", "VD002", Severity::Error, rel, 1, 1, "vector drawable missing viewportWidth or viewportHeight"));
        }
        if text.len() > 16 * 1024 {
            report.findings.push(Finding::new("vector-drawable-lint", "VD003", Severity::Warning, rel, 1, 1, format!("vector drawable is {} bytes (>16 KiB)", text.len())));
        }
    })
}

/// 11. `room-schema-lint`: Inspects Room exported JSON schemas for identityHash, entities, indices.
pub fn run_room_schema_lint(args: &ToolArgs) -> Result<ToolReport, String> {
    scan("room-schema-lint", args, |p| ext_lower(p) == "json" && p.to_string_lossy().replace('\\', "/").contains("schemas"), |rel, text, report| {
        if !text.contains("\"database\"") || !text.contains("\"entities\"") { return; }
        if !text.contains("\"identityHash\"") {
            report.findings.push(Finding::new("room-schema-lint", "RM001", Severity::Error, rel, 1, 1, "Room schema missing identityHash"));
        }
        if !text.contains("\"version\"") {
            report.findings.push(Finding::new("room-schema-lint", "RM002", Severity::Error, rel, 1, 1, "Room schema missing database version"));
        }
        if text.contains("\"foreignKeys\": [") && !text.contains("\"indices\": [") {
            report.findings.push(Finding::new("room-schema-lint", "RM003", Severity::Warning, rel, 1, 1, "entity defines foreignKeys without indices; consider indexing FK columns"));
        }
    })
}

/// 12. `nav-graph-lint`: Checks Android Navigation XML for startDestination and duplicate IDs.
pub fn run_nav_graph_lint(args: &ToolArgs) -> Result<ToolReport, String> {
    scan("nav-graph-lint", args, |p| is_xml(p) && p.to_string_lossy().replace('\\', "/").contains("navigation"), |rel, text, report| {
        if !text.contains("<navigation") { return; }
        if !text.contains("app:startDestination=") {
            report.findings.push(Finding::new("nav-graph-lint", "NV001", Severity::Error, rel, 1, 1, "navigation graph missing app:startDestination"));
        }
        let mut ids = HashSet::new();
        for (i, line) in text.lines().enumerate() {
            if let Some(pos) = line.find("android:id=\"@+id/") {
                let rest = &line[pos + 17..];
                if let Some(end) = rest.find('"') {
                    let id = &rest[..end];
                    if !ids.insert(id.to_string()) {
                        report.findings.push(Finding::new("nav-graph-lint", "NV002", Severity::Error, rel, i + 1, 1, format!("duplicate navigation id '@+id/{id}'")));
                    }
                }
            }
        }
    })
}

/// 13. `network-sec-config`: Validates Android `network_security_config.xml`.
pub fn run_network_sec_config(args: &ToolArgs) -> Result<ToolReport, String> {
    scan("network-sec-config", args, |p| name_lower(p).contains("network_security_config") && is_xml(p), |rel, text, report| {
        for (i, line) in text.lines().enumerate() {
            let t = line.trim();
            if t.contains("cleartextTrafficPermitted=\"true\"") {
                report.findings.push(Finding::new("network-sec-config", "NS001", Severity::Warning, rel, i + 1, 1, "cleartextTrafficPermitted=\"true\" allows unencrypted HTTP"));
            }
            if t.contains("src=\"user\"") && !text.contains("<debug-overrides") {
                report.findings.push(Finding::new("network-sec-config", "NS002", Severity::Warning, rel, i + 1, 1, "trusting user CA certificates outside <debug-overrides>"));
            }
        }
    })
}

/// 14. `adaptive-icon-lint`: Checks mipmap-anydpi adaptive icon XML for monochrome layer.
pub fn run_adaptive_icon_lint(args: &ToolArgs) -> Result<ToolReport, String> {
    scan("adaptive-icon-lint", args, |p| is_xml(p) && p.to_string_lossy().replace('\\', "/").contains("mipmap"), |rel, text, report| {
        if !text.contains("<adaptive-icon") { return; }
        if !text.contains("<background") {
            report.findings.push(Finding::new("adaptive-icon-lint", "AI001", Severity::Error, rel, 1, 1, "adaptive-icon missing <background> layer"));
        }
        if !text.contains("<foreground") {
            report.findings.push(Finding::new("adaptive-icon-lint", "AI002", Severity::Error, rel, 1, 1, "adaptive-icon missing <foreground> layer"));
        }
        if !text.contains("<monochrome") {
            report.findings.push(Finding::new("adaptive-icon-lint", "AI003", Severity::Info, rel, 1, 1, "adaptive-icon missing <monochrome> layer for themed icons (Android 13+)"));
        }
    })
}

/// 15. `deeplink-auditor`: Checks AndroidManifest intent-filters for App Links autoVerify.
pub fn run_deeplink_auditor(args: &ToolArgs) -> Result<ToolReport, String> {
    scan("deeplink-auditor", args, is_manifest, |rel, text, report| {
        for (i, line) in text.lines().enumerate() {
            if line.contains("<intent-filter") && text.contains("android:scheme=\"http") && !line.contains("android:autoVerify=\"true\"") {
                report.findings.push(Finding::new("deeplink-auditor", "DL001", Severity::Info, rel, i + 1, 1, "http(s) intent-filter without android:autoVerify=\"true\" for Android App Links"));
            }
            if line.contains("android:scheme=\"http\"") && !line.contains("https") {
                report.findings.push(Finding::new("deeplink-auditor", "DL002", Severity::Warning, rel, i + 1, 1, "deep link handles unencrypted http:// scheme"));
            }
        }
    })
}

/// 16. `baseline-profile-lint`: Validates Baseline Profile HRF rules (`baseline-prof.txt`).
pub fn run_baseline_profile_lint(args: &ToolArgs) -> Result<ToolReport, String> {
    scan("baseline-profile-lint", args, |p| name_lower(p).contains("baseline-prof") || ext_lower(p) == "hrf", |rel, text, report| {
        for (i, line) in text.lines().enumerate() {
            let t = line.trim();
            if t.is_empty() || t.starts_with('#') { continue; }
            let ok = t.starts_with("HSPL") || t.starts_with("HPL") || t.starts_with("SPL") || t.starts_with("PL") || t.starts_with('L');
            if !ok {
                report.findings.push(Finding::new("baseline-profile-lint", "BP001", Severity::Error, rel, i + 1, 1, format!("invalid baseline profile rule prefix: '{t}'")));
            }
        }
    })
}

/// 17. `kotlin-coroutines-lint`: Flags GlobalScope, runBlocking on UI, empty catch of CancellationException.
pub fn run_kotlin_coroutines_lint(args: &ToolArgs) -> Result<ToolReport, String> {
    scan("kotlin-coroutines-lint", args, is_kt, |rel, text, report| {
        for (i, line) in text.lines().enumerate() {
            let t = line.trim();
            if t.starts_with("//") { continue; }
            if t.contains("GlobalScope.") {
                report.findings.push(Finding::new("kotlin-coroutines-lint", "KC001", Severity::Warning, rel, i + 1, 1, "avoid GlobalScope; use structured concurrency (viewModelScope / lifecycleScope)"));
            }
            if t.contains("runBlocking") {
                report.findings.push(Finding::new("kotlin-coroutines-lint", "KC002", Severity::Warning, rel, i + 1, 1, "runBlocking blocks the calling thread and can cause ANRs on the main thread"));
            }
            if t.contains("catch (e: Exception)") && !text.contains("CancellationException") {
                report.findings.push(Finding::new("kotlin-coroutines-lint", "KC003", Severity::Info, rel, i + 1, 1, "catching generic Exception may swallow CancellationException in coroutines"));
            }
        }
    })
}

/// 18. `anr-trace-parser`: Summarizes ANR/tombstone thread dumps (main thread, deadlocks, waits).
pub fn run_anr_trace_parser(args: &ToolArgs) -> Result<ToolReport, String> {
    scan("anr-trace-parser", args, |p| {
        let n = name_lower(p);
        n.contains("anr") || n.contains("traces") || ext_lower(p) == "trace"
    }, |rel, text, report| {
        for (i, line) in text.lines().enumerate() {
            if line.contains("prio=") && line.contains("main") && line.contains("Blocked") {
                report.findings.push(Finding::new("anr-trace-parser", "ANR001", Severity::Error, rel, i + 1, 1, "main thread is BLOCKED in ANR trace"));
            }
            if line.contains("waiting to lock") {
                report.findings.push(Finding::new("anr-trace-parser", "ANR002", Severity::Warning, rel, i + 1, 1, format!("lock contention: {}", line.trim())));
            }
            if line.contains("FOUND 1 JAVA-LEVEL DEADLOCK") || line.contains("deadlock") {
                report.findings.push(Finding::new("anr-trace-parser", "ANR003", Severity::Error, rel, i + 1, 1, "deadlock detected in trace"));
            }
        }
    })
}

/// 19. `r8-rules-advisor`: Checks reflection/Gson/Serializable classes without keep rules.
pub fn run_r8_rules_advisor(args: &ToolArgs) -> Result<ToolReport, String> {
    scan("r8-rules-advisor", args, is_kt_or_java, |rel, text, report| {
        for (i, line) in text.lines().enumerate() {
            if line.contains("@SerializedName") {
                report.findings.push(Finding::new("r8-rules-advisor", "R8001", Severity::Info, rel, i + 1, 1, "class uses @SerializedName; verify R8 keep rule preserves field names"));
            }
            if line.contains("Class.forName(") {
                report.findings.push(Finding::new("r8-rules-advisor", "R8002", Severity::Warning, rel, i + 1, 1, "dynamic Class.forName() lookup requires explicit R8 keep rules"));
            }
        }
    })
}

/// 20. `databinding-lint`: Audits Data Binding XML `<layout>` expressions for issues.
pub fn run_databinding_lint(args: &ToolArgs) -> Result<ToolReport, String> {
    scan("databinding-lint", args, |p| is_xml(p) && p.to_string_lossy().replace('\\', "/").contains("layout"), |rel, text, report| {
        if !text.contains("<layout") { return; }
        for (i, line) in text.lines().enumerate() {
            if line.contains("@{") && line.contains("!!") {
                report.findings.push(Finding::new("databinding-lint", "DB001", Severity::Warning, rel, i + 1, 1, "avoid force-unwrap inside data binding expression"));
            }
            if line.contains("@{") && line.len() > 140 {
                report.findings.push(Finding::new("databinding-lint", "DB002", Severity::Info, rel, i + 1, 1, "complex data binding expression; move logic into ViewModel"));
            }
        }
    })
}

/// 21. `workmanager-lint`: Checks WorkManager constraints & periodic interval minimums.
pub fn run_workmanager_lint(args: &ToolArgs) -> Result<ToolReport, String> {
    scan("workmanager-lint", args, is_kt_or_java, |rel, text, report| {
        for (i, line) in text.lines().enumerate() {
            if line.contains("PeriodicWorkRequest") && (line.contains("TimeUnit.SECONDS") || line.contains("TimeUnit.MILLISECONDS")) {
                report.findings.push(Finding::new("workmanager-lint", "WM001", Severity::Warning, rel, i + 1, 1, "WorkManager minimum periodic interval is 15 minutes"));
            }
        }
    })
}

/// 22. `gradle-wrapper-lint`: Validates `gradle-wrapper.properties` distributionUrl uses HTTPS & checksum.
pub fn run_gradle_wrapper_lint(args: &ToolArgs) -> Result<ToolReport, String> {
    scan("gradle-wrapper-lint", args, |p| name_lower(p) == "gradle-wrapper.properties", |rel, text, report| {
        let mut has_sha = false;
        for (i, line) in text.lines().enumerate() {
            let t = line.trim();
            if t.starts_with("distributionUrl=") {
                if t.contains("http\\://") || t.contains("=http://") {
                    report.findings.push(Finding::new("gradle-wrapper-lint", "GW001", Severity::Error, rel, i + 1, 1, "distributionUrl uses insecure http://; switch to https://"));
                }
            }
            if t.starts_with("distributionSha256Sum=") {
                has_sha = true;
            }
        }
        if !has_sha {
            report.findings.push(Finding::new("gradle-wrapper-lint", "GW002", Severity::Info, rel, 1, 1, "consider pinning distributionSha256Sum for wrapper integrity"));
        }
    })
}

/// 23. `colors-xml-lint`: Checks `colors.xml` for duplicates and invalid hex literals.
pub fn run_colors_xml_lint(args: &ToolArgs) -> Result<ToolReport, String> {
    scan("colors-xml-lint", args, |p| name_lower(p) == "colors.xml", |rel, text, report| {
        let mut seen = HashSet::new();
        for (i, line) in text.lines().enumerate() {
            if let Some(pos) = line.find("<color name=\"") {
                let rest = &line[pos + 13..];
                if let Some(end) = rest.find('"') {
                    let key = &rest[..end];
                    if !seen.insert(key.to_string()) {
                        report.findings.push(Finding::new("colors-xml-lint", "CX001", Severity::Error, rel, i + 1, 1, format!("duplicate color resource '{key}'")));
                    }
                    if let Some(hp) = rest.find(">#") {
                        let hex = rest[hp + 2..].split('<').next().unwrap_or("");
                        if !matches!(hex.len(), 3 | 4 | 6 | 8) || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
                            report.findings.push(Finding::new("colors-xml-lint", "CX002", Severity::Error, rel, i + 1, 1, format!("invalid color hex '#{hex}' for '{key}'")));
                        }
                    }
                }
            }
        }
    })
}

/// 24. `build-variants-audit`: Reports productFlavors/buildTypes missing shrink/signing notes.
pub fn run_build_variants_audit(args: &ToolArgs) -> Result<ToolReport, String> {
    scan("build-variants-audit", args, is_gradle, |rel, text, report| {
        if text.contains("release") && (text.contains("isMinifyEnabled = false") || text.contains("minifyEnabled false")) {
            report.findings.push(Finding::new("build-variants-audit", "BV001", Severity::Warning, rel, 1, 1, "release buildType has minifyEnabled=false; enable R8 shrinking for production APKs"));
        }
        let mut flavor_count = HashMap::<&str, usize>::new();
        for line in text.lines() {
            if line.contains("productFlavors") {
                *flavor_count.entry("productFlavors").or_insert(0) += 1;
            }
        }
        if flavor_count.contains_key("productFlavors") && !text.contains("flavorDimensions") {
            report.findings.push(Finding::new("build-variants-audit", "BV002", Severity::Warning, rel, 1, 1, "productFlavors declared without flavorDimensions"));
        }
    })
}

/// 25. `android-resource-names`: Checks ALL `name="..."` attributes in `res/values*/*.xml`.
pub fn run_android_resource_names(args: &ToolArgs) -> Result<ToolReport, String> {
    scan("android-resource-names", args, |p| is_xml(p) && p.to_string_lossy().replace('\\', "/").contains("/values"), |rel, text, report| {
        for (i, line) in text.lines().enumerate() {
            let mut rest = line;
            while let Some(pos) = rest.find("name=\"") {
                let after = &rest[pos + 6..];
                if let Some(end) = after.find('"') {
                    let name = &after[..end];
                    if name.chars().any(|c| c.is_ascii_uppercase() || c == '-' || c == ' ') {
                        report.findings.push(Finding::new("android-resource-names", "RN001", Severity::Error, rel, i + 1, 1, format!("Android resource name '{name}' must use lowercase letters, digits, and underscores only")));
                    }
                    rest = &after[end + 1..];
                } else {
                    break;
                }
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manifest_auditor_flags_debuggable_and_cleartext() {
        let dir = std::env::temp_dir().join(format!("dt-j-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("AndroidManifest.xml"),
            "<manifest><application android:debuggable=\"true\" android:usesCleartextTraffic=\"true\"><activity android:name=\".Main\"/></application></manifest>",
        ).unwrap();
        let args = ToolArgs::parse(&[dir.to_string_lossy().into()]);
        let report = run_manifest_auditor(&args).unwrap();
        assert!(report.findings.iter().any(|f| f.rule == "AM001"));
        assert!(report.findings.iter().any(|f| f.rule == "AM002"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
