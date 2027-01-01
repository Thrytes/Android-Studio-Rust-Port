//! Host integration matrix for the 74 additional native language plugins.
//!
//! The standalone crate `native-toolchains/additional-languages` generates one
//! manifest per catalog id and one shared `rstudio-lang-lsp.exe`. These tests
//! prove the Rust Studio host can install, route and use every manifest:
//! catalog id/language/extensions, shared binary checksum, marketplace install
//! without `install.py`, executable resolution, LSP initialization, document
//! symbols, hover, completion, definition, references, diagnostics, incremental
//! edits, formatting, disable/enable/uninstall and provider switching.
//!
//! Scope honesty: `rstudio-lang-lsp` is a lexical/structural server. These
//! tests verify its documented features, not compiler-level semantic parity.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use rstudio::pluginmanifest;
use rstudio::pluginregistry::Registry;
use rstudio::{lsp, plugincatalog, plugininstall, pluginlsp, sha256, studio::Studio};

static SERIAL: Mutex<()> = Mutex::new(());

fn native_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("native-toolchains/additional-languages")
}

/// Every generated manifest as `(catalog_id, text)`, sorted by id.
fn manifest_files() -> Vec<(String, String)> {
    let dir = native_root().join("manifests");
    let mut files: Vec<(String, String)> = fs::read_dir(&dir)
        .unwrap_or_else(|error| panic!("cannot read {}: {error}", dir.display()))
        .map(|entry| {
            let path = entry.unwrap().path();
            let id = path.file_stem().unwrap().to_string_lossy().to_string();
            let text = fs::read_to_string(&path).unwrap();
            (id, text)
        })
        .collect();
    files.sort_by(|left, right| left.0.cmp(&right.0));
    files
}

/// The representative fixture whose file stem is the profile language id.
fn fixture_for(language: &str) -> PathBuf {
    let dir = native_root().join("fixtures");
    for entry in fs::read_dir(&dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_file() && path.file_stem().and_then(|stem| stem.to_str()) == Some(language) {
            return path;
        }
    }
    panic!("no fixture for language {language} in {}", dir.display());
}

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "rstudio-native-languages-{}-{name}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

/// A chained error for the first failing `Result`.
fn check<T>(id: &str, step: &str, result: Result<T, String>) -> T {
    match result {
        Ok(value) => value,
        Err(error) => panic!("{id}: {step} failed: {error}"),
    }
}

#[test]
fn catalog_maps_every_generated_manifest_to_the_shared_native_binary() {
    let files = manifest_files();
    assert_eq!(files.len(), 100, "expected 100 generated manifests");

    let mut binary_hashes = BTreeSet::new();
    for (id, text) in &files {
        let manifest = pluginmanifest::parse(text)
            .unwrap_or_else(|error| panic!("{id}: generated manifest does not parse: {error}"));
        assert_eq!(&manifest.id, id);

        // Catalog row exists with matching generated manifest and shared server.
        let entry = plugincatalog::entry(id)
            .unwrap_or_else(|| panic!("{id}: missing from the Rust Studio catalog"));
        assert_eq!(entry.server, "rstudio-lang-lsp", "{id}");
        let catalog_manifest = pluginmanifest::parse(entry.manifest).unwrap();
        assert_eq!(catalog_manifest, manifest, "{id}: catalog manifest mismatch");
        assert!(
            plugincatalog::external_manifest(id).is_some(),
            "{id}: original external manifest must stay available"
        );

        // Native executable mapping: one shared image, checksum verified.
        let binary = plugincatalog::native_binary(id)
            .unwrap_or_else(|| panic!("{id}: no native binary mapping"));
        assert_eq!(binary.file_name, "rstudio-lang-lsp.exe", "{id}");
        let actual = sha256::hex(binary.executable).to_ascii_lowercase();
        assert_eq!(actual, binary.sha256, "{id}: shared checksum mismatch");
        binary_hashes.insert(binary.sha256);

        // Language ids and extensions come from the manifest filetypes.
        let languages: BTreeSet<String> =
            manifest.lsp.iter().map(|lsp| lsp.language.clone()).collect();
        assert!(
            languages.contains(entry.language),
            "{id}: catalog language {} not declared in manifest lsp {:?}",
            entry.language,
            languages
        );
        assert!(!manifest.filetypes.is_empty(), "{id}: no filetypes");
        for (extension, language) in &manifest.filetypes {
            assert!(
                languages.contains(language),
                "{id}: filetype {extension} points at unknown language {language}"
            );
        }
        for language in &languages {
            assert!(
                manifest
                    .filetypes
                    .iter()
                    .any(|(_, value)| value == language),
                "{id}: language {language} has no filetype"
            );
        }

        // Registry accepts the manifest and every extension routes to its server.
        let mut registry = Registry::new();
        registry.add_manifest(&manifest);
        for language in &languages {
            let spec = registry
                .lsp_for(language)
                .unwrap_or_else(|| panic!("{id}: registry has no server for {language}"));
            assert_eq!(spec.command, "rstudio-lang-lsp", "{id}");
            assert_eq!(spec.plugin, *id, "{id}");
        }
        for (extension, language) in &manifest.filetypes {
            let spec = registry.lsp_for(language).unwrap();
            let path = format!("sample.{}", extension.to_uppercase());
            assert!(
                pluginlsp::language_matches_with_filetypes(
                    spec,
                    Path::new(&path),
                    &manifest.filetypes
                ),
                "{id}: extension {extension} does not route to {language}"
            );
        }

        // Metadata reports the native verification record for this shared server.
        let meta = plugincatalog::metadata(id)
            .unwrap_or_else(|| panic!("{id}: no catalog metadata"));
        assert!(
            meta.verification.is_server_verified(),
            "{id}: native entry is not marked verified"
        );
        assert!(
            meta.verification.label().contains("2026-12-30"),
            "{id}: unexpected verification label {}",
            meta.verification.label()
        );
    }

    // All 74 ids point at the same 2 MiB shared executable image.
    assert_eq!(binary_hashes.len(), 1, "expected one shared executable hash");
}

#[test]
fn every_native_manifest_installs_and_serves_language_features_through_studio() {
    let _guard = SERIAL.lock().unwrap_or_else(|poison| poison.into_inner());
    let root = scratch("matrix");
    let appdata = root.join("appdata");
    fs::create_dir_all(&appdata).unwrap();
    std::env::set_var("APPDATA", &appdata);
    let project = root.join("project");
    fs::create_dir_all(&project).unwrap();

    let mut studio = Studio::new("does-not-exist-rstudio.exe".into());
    studio.restore_session = false;
    studio.recovery_root = root.join("recovery");
    studio.load_project(&project);

    let files = manifest_files();
    assert_eq!(files.len(), 100);

    // One-click marketplace installation for every native id.
    for (id, _) in &files {
        let message = check(id, "catalog install", studio.install_catalog_plugin(id));
        assert!(message.contains("Installed"), "{id}: {message}");
    }

    let plugins = appdata.join("RustStudio").join("plugins");
    let tools_bin = appdata.join("RustStudio").join("tools").join("bin");
    for (id, _) in &files {
        let dir = plugins.join(id);
        let installed = fs::read_to_string(dir.join("plugin.toml")).unwrap();
        let manifest = pluginmanifest::parse(&installed).unwrap();
        assert_eq!(manifest.id, *id);
        assert!(
            manifest.lsp.iter().any(|spec| spec.command == "rstudio-lang-lsp"),
            "{id}: installed manifest does not use the native server"
        );
        // Every pre-existing external provider is kept as a backup.
        if id != "asciidoc-lsp" && rstudio::plugincatalog_500::native_lsp_manifest_500(id).is_none() {
            let backup = dir.join("plugin.external.toml");
            assert!(backup.is_file(), "{id}: external manifest backup missing");
            let external = pluginmanifest::parse(&fs::read_to_string(&backup).unwrap()).unwrap();
            assert_eq!(external.id, *id);
            assert!(
                external.lsp.iter().any(|spec| spec.command != "rstudio-lang-lsp"),
                "{id}: backup does not hold the external provider"
            );
        }
    }

    // Shared executable is written once, not copied per language plugin.
    let executables: Vec<String> = fs::read_dir(&tools_bin)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().to_string())
        .filter(|name| name.to_ascii_lowercase().ends_with(".exe"))
        .collect();
    assert_eq!(
        executables,
        vec!["rstudio-lang-lsp.exe".to_string()],
        "the shared executable must not be duplicated per language"
    );
    assert!(pluginlsp::resolve("rstudio-lang-lsp").is_some());

    // Open and exercise every language through the real Studio document path.
    for (id, text) in &files {
        let manifest = pluginmanifest::parse(text).unwrap();
        let language = manifest.lsp[0].language.clone();
        let fixture = fixture_for(&language);
        let extension = fixture.extension().unwrap().to_string_lossy().to_string();
        let target = project.join(format!("sample_{id}.{extension}"));
        fs::copy(&fixture, &target).unwrap();
        let original = fs::read_to_string(&target).unwrap();

        studio.open_tab(&target);
        assert_eq!(
            studio.doc().map(|doc| doc.path.clone()),
            Some(target.clone()),
            "{id}: target file did not become the active document"
        );
        assert!(
            studio.lsp.is_some(),
            "{id}: Studio did not start the native language service: {:?}",
            studio.lsp_error
        );

        // Document symbols.
        let symbols = {
            let client = studio.lsp.as_ref().unwrap();
            let step = format!("document symbols [{}]", studio.lsp_status().unwrap_or_default());
            check(id, &step, client.document_symbols(&target))
        };
        assert!(!symbols.is_empty(), "{id}: no document symbols");

        // Pick a declaration symbol that has no whitespace in its name.
        let symbol = symbols
            .iter()
            .find(|symbol| !symbol.name.trim().is_empty() && !symbol.name.contains(char::is_whitespace))
            .unwrap_or(&symbols[0]);
        let byte = original
            .find(&symbol.name)
            .unwrap_or_else(|| panic!("{id}: symbol {} not found in fixture", symbol.name));
        let start_char = original[..byte].chars().count();
        let end_char = start_char + symbol.name.chars().count();
        let (line, character) = lsp::position_at(&original, start_char);

        // Hover through the Studio editor command.
        studio.hover_text = None;
        {
            let doc = studio.doc_mut().unwrap();
            doc.set_caret(start_char, start_char);
        }
        check(id, "hover", studio.lsp_hover_at_caret());
        let hover = studio
            .hover_text
            .as_deref()
            .unwrap_or_else(|| panic!("{id}: no hover at {}", symbol.name));
        assert!(!hover.trim().is_empty(), "{id}: empty hover");

        // Completion through the Studio editor command.
        {
            let doc = studio.doc_mut().unwrap();
            doc.set_caret(end_char, end_char);
        }
        check(id, "completion", studio.lsp_complete_at_caret());
        assert!(
            !studio.completions.is_empty(),
            "{id}: no completions at {}",
            symbol.name
        );

        // Definition and references through the running native client.
        let (definition, references) = {
            let client = studio.lsp.as_ref().unwrap();
            (
                check(id, "definition", client.definition(&target, line, character)),
                check(id, "references", client.references(&target, line, character, true)),
            )
        };
        assert!(
            !definition.is_empty(),
            "{id}: no definition for {}",
            symbol.name
        );
        assert!(
            !references.is_empty(),
            "{id}: no references for {}",
            symbol.name
        );

        // Formatting through the Studio editor command: add trailing spaces to
        // the first line, format, and expect the conservative formatter to
        // remove them.
        // The conservative formatter normalises CRLF to LF as well.
        let lf_original = original.replace("\r\n", "\n");
        let padded = if let Some(index) = lf_original.find('\n') {
            format!("{}   {}", &lf_original[..index], &lf_original[index..])
        } else {
            format!("{lf_original}   ")
        };
        {
            let doc = studio.doc_mut().unwrap();
            doc.text = padded;
        }
        studio.lsp_did_change(&target);
        check(id, "format", studio.lsp_format_active());
        let formatted = studio.doc().unwrap().text.clone();
        assert!(
            !formatted.lines().any(|line| line.ends_with(' ') || line.ends_with('\t')),
            "{id}: formatting left trailing whitespace"
        );
        assert!(
            formatted.ends_with('\n'),
            "{id}: formatting omitted the final newline"
        );
        assert_eq!(
            formatted.trim_end_matches('\n'),
            lf_original.trim_end_matches('\n'),
            "{id}: formatting changed more than trailing whitespace"
        );

        // Incremental edits + diagnostics: send malformed text through the
        // Studio document change path until the server reports a diagnostic,
        // then restore the valid fixture.
        let mut reported = false;
        for malformed in ["\"unterminated", "'unterminated", "(\n", "Title\n===\n"] {
            {
                let doc = studio.doc_mut().unwrap();
                doc.text = malformed.to_string();
            }
            studio.lsp_did_change(&target);
            let deadline = Instant::now() + Duration::from_millis(800);
            loop {
                if !studio.lsp_diagnostics(&target).is_empty() {
                    reported = true;
                    break;
                }
                if Instant::now() >= deadline {
                    break;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            if reported {
                break;
            }
        }
        assert!(reported, "{id}: malformed input produced no diagnostics");

        {
            let doc = studio.doc_mut().unwrap();
            doc.text = original.clone();
        }
        studio.lsp_did_change(&target);
    }

    drop(studio);

    // Disable/enable/uninstall for every manifest.
    for (id, text) in &files {
        let manifest = pluginmanifest::parse(text).unwrap();
        let first_language = manifest.lsp[0].language.clone();

        plugininstall::set_enabled(&plugins, id, false).unwrap();
        let disabled = Registry::new();
        let mut disabled = disabled;
        disabled.load_dir(&plugins);
        assert!(
            disabled.lsp_for(&first_language).is_none(),
            "{id}: disabled plugin still routes {first_language}"
        );

        plugininstall::set_enabled(&plugins, id, true).unwrap();
        let mut enabled = Registry::new();
        enabled.load_dir(&plugins);
        let server = enabled
            .lsp_for(&first_language)
            .unwrap_or_else(|| panic!("{id}: enabled plugin does not route {first_language}"));
        assert_eq!(server.command, "rstudio-lang-lsp", "{id}");

        let message = plugininstall::uninstall(&plugins, id).unwrap();
        let dir = plugins.join(id);
        if id == "asciidoc-lsp" || rstudio::plugincatalog_500::native_lsp_manifest_500(id).is_some() {
            assert!(!dir.exists(), "{id}: uninstall did not remove the plugin");
        } else {
            assert!(
                message.contains("restored the external provider"),
                "{id}: {message}"
            );
            assert!(dir.join("plugin.toml").is_file(), "{id}: plugin.toml missing");
            assert!(
                !dir.join("plugin.external.toml").exists(),
                "{id}: backup was not consumed"
            );
            let restored = pluginmanifest::parse(
                &fs::read_to_string(dir.join("plugin.toml")).unwrap(),
            )
            .unwrap();
            assert!(
                restored.lsp.iter().all(|spec| spec.command != "rstudio-lang-lsp"),
                "{id}: uninstall did not restore the external provider"
            );
        }
        let mut after = Registry::new();
        after.load_dir(&plugins);
        let restored_route = after.lsp_for(&first_language).map(|spec| spec.command.clone());
        if id == "asciidoc-lsp" || rstudio::plugincatalog_500::native_lsp_manifest_500(id).is_some() {
            assert!(restored_route.is_none(), "{id}: removed plugin still routes");
        } else {
            assert_eq!(
                restored_route.is_some(),
                true,
                "{id}: restored external provider is not registered"
            );
            assert_ne!(restored_route.unwrap(), "rstudio-lang-lsp", "{id}");
        }
    }

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn native_provider_switches_and_disable_enable_through_studio() {
    let _guard = SERIAL.lock().unwrap_or_else(|poison| poison.into_inner());
    let root = scratch("switching");
    let appdata = root.join("appdata");
    fs::create_dir_all(&appdata).unwrap();
    std::env::set_var("APPDATA", &appdata);
    let project = root.join("project");
    fs::create_dir_all(&project).unwrap();

    let mut studio = Studio::new("does-not-exist-rstudio.exe".into());
    studio.restore_session = false;
    studio.recovery_root = root.join("recovery");
    studio.load_project(&project);

    studio.install_catalog_plugin("python-lsp").unwrap();
    studio.install_catalog_plugin("nim-lsp").unwrap();

    let py_fixture = fixture_for("python");
    let nim_fixture = fixture_for("nim");
    let py = project.join(format!(
        "app.{}",
        py_fixture.extension().unwrap().to_string_lossy()
    ));
    let nim = project.join(format!(
        "main.{}",
        nim_fixture.extension().unwrap().to_string_lossy()
    ));
    fs::copy(&py_fixture, &py).unwrap();
    fs::copy(&nim_fixture, &nim).unwrap();

    // Opening a Python file starts the Python profile, then Nim replaces it.
    studio.open_tab(&py);
    assert!(studio.lsp.is_some(), "{:?}", studio.lsp_error);
    let py_status = studio.lsp_status().unwrap_or_default();
    assert!(py_status.starts_with("Python LSP"), "{py_status}");
    studio.open_tab(&nim);
    assert!(studio.lsp.is_some());
    let nim_status = studio.lsp_status().unwrap_or_default();
    assert!(nim_status.starts_with("Nim LSP"), "{nim_status}");

    let plugins = appdata.join("RustStudio").join("plugins");
    // Disabling Python and reloading stops the Python route; Nim still loads.
    plugininstall::set_enabled(&plugins, "python-lsp", false).unwrap();
    studio.reload_plugins().unwrap();
    let mut registry = Registry::new();
    registry.load_dir(&plugins);
    assert!(registry.lsp_for("python").is_none());
    assert!(registry.lsp_for("nim").is_some());

    // Re-enabling restores native routing.
    plugininstall::set_enabled(&plugins, "python-lsp", true).unwrap();
    studio.reload_plugins().unwrap();
    let mut registry = Registry::new();
    registry.load_dir(&plugins);
    assert_eq!(
        registry.lsp_for("python").unwrap().command,
        "rstudio-lang-lsp"
    );

    // Uninstalling Nim restores its external provider instead of deleting it.
    let message = studio.uninstall_catalog_plugin("nim-lsp").unwrap();
    assert!(message.contains("restored"), "{message}");
    let mut registry = Registry::new();
    registry.load_dir(&plugins);
    let nim_server = registry.lsp_for("nim").expect("external Nim provider restored");
    assert_ne!(nim_server.command, "rstudio-lang-lsp");
    assert_eq!(
        registry.lsp_for("python").unwrap().command,
        "rstudio-lang-lsp",
        "uninstalling one native plugin must not affect another"
    );

    drop(studio);
    let _ = fs::remove_dir_all(&root);
}
