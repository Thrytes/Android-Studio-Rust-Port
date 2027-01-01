//! Link against the actual host library. Run from the plugin root.
use rstudio::{lsp, pluginlsp, pluginmanifest, pluginregistry, processext};
use std::path::Path;

fn main() {
    let parsed = pluginmanifest::parse(include_str!("../../plugin.toml")).unwrap();
    let mut registry = pluginregistry::Registry::new();
    registry.add_manifest(&parsed);
    let route = |name: &str| {
        registry
            .servers()
            .iter()
            .find(|spec| {
                pluginlsp::language_matches_with_filetypes(
                    spec,
                    Path::new(name),
                    &registry.filetypes,
                )
            })
            .map(|spec| spec.language.as_str())
    };
    for (extension, id) in &registry.filetypes {
        assert_eq!(
            route(&format!("file.{}", extension.to_uppercase())),
            Some(id.as_str())
        );
    }
    for name in ["BUILD.bazel", "WORKSPACE.bazel", "MODULE.bazel"] {
        assert_eq!(route(name), Some("starlark"));
    }
    assert_eq!(route("Dockerfile"), Some("dockerfile"));
    for (name, language) in [
        ("Dockerfile.dev", "dockerfile"),
        ("dockerfile.prod", "dockerfile"),
        ("Dockerfile.json", "dockerfile"),
        ("Makefile", "makefile"),
        ("GNUmakefile", "makefile"),
        ("MAKEFILE", "makefile"),
        ("CMakeLists.txt", "cmake"),
        (".editorconfig", "editorconfig"),
        (".bashrc", "bash"),
        (".bash_profile", "bash"),
        ("BUILD", "starlark"),
        ("WORKSPACE", "starlark"),
        ("C:\\work\\Dockerfile.dev", "dockerfile"),
        ("C:/work/Makefile", "makefile"),
    ] {
        assert_eq!(route(name), Some(language), "host route for {name}");
    }
    for name in ["notes.txt", "README.txt", ".gitignore", ".env"] {
        assert_eq!(route(name), None, "unrelated file {name}");
    }

    let root = std::env::current_dir().unwrap();
    let bin = root.join("target/release");
    let original_path = std::env::var_os("PATH").unwrap();
    let path = std::env::join_paths(
        std::iter::once(bin.clone()).chain(std::env::split_paths(&original_path)),
    )
    .unwrap();
    std::env::set_var("PATH", path);
    assert_eq!(
        pluginlsp::resolve("rstudio-files").unwrap(),
        bin.join("rstudio-files.exe")
    );
    let mut command = pluginlsp::command(registry.lsp_for("json").unwrap());
    processext::hide_window(&mut command);
    let client = lsp::LspClient::start(command, &root).unwrap();
    let file = root.join("test % 雪.json");
    client.did_open(&file, "json", "{").unwrap();
    client.document_symbols(&file).unwrap();
    assert!(!client.diagnostics_for(&file).is_empty());
    let text = "{\"雪\":true}\r\n";
    client.did_change(&file, text).unwrap();
    assert_eq!(client.document_symbols(&file).unwrap()[0].name, "雪");
    assert!(client.diagnostics_for(&file).is_empty());
    assert!(client.hover(&file, 0, 2).unwrap().unwrap().contains('雪'));
    assert!(client
        .completion(&file, 0, 7)
        .unwrap()
        .iter()
        .any(|item| item.label == "true"));
    assert_eq!(client.definition(&file, 0, 2).unwrap()[0].character, 2);
    assert_eq!(client.references(&file, 0, 2, true).unwrap().len(), 1);
    let edits = client.formatting(&file).unwrap();
    assert_eq!(
        lsp::apply_text_edits(text, &edits).unwrap(),
        "{\r\n    \"雪\": true\r\n}\r\n"
    );
    client.did_close(&file).unwrap();
    client.shutdown().unwrap();
    let scratch = std::env::temp_dir().join(format!("rstudio-files-studio-{}", std::process::id()));
    std::fs::create_dir(&scratch).unwrap();
    std::env::set_var("APPDATA", &scratch);
    let plugins = scratch.join("RustStudio/plugins");
    let dir = plugins.join("rstudio-files");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("plugin.toml"), include_str!("../../plugin.toml")).unwrap();
    studio_hover(&scratch, &plugins);
    studio_format(&scratch, &plugins);
    std::fs::remove_dir_all(scratch).unwrap();
    std::env::set_var("PATH", &original_path);

    // Marketplace installation writes the manifest and the verified native
    // executable into the managed tools folder; the installed server starts
    // without the build-tree PATH entry.
    let catalog = std::env::temp_dir().join(format!(
        "rstudio-files-catalog-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&catalog);
    std::fs::create_dir(&catalog).unwrap();
    std::env::set_var("APPDATA", &catalog);
    std::env::set_var("PATH", "");
    studio_marketplace_install(&catalog);
    std::env::set_var("PATH", &original_path);
    std::fs::remove_dir_all(catalog).unwrap();
}

fn studio_hover(root: &Path, plugins: &Path) {
    let mut studio = rstudio::studio::Studio::new("unused.exe".into());
    studio.project = Some(root.to_owned());
    studio.load_plugins(plugins);
    for (fixture, filename, name) in [
        ("app.json", "app.json", "app"),
        ("app.yaml", "app.yaml", "defaults"),
        ("app.toml", "app.toml", "package"),
        ("app.ini", "app.ini", "server"),
        ("app.xml", "app.xml", "resources"),
        ("app.properties", "app.properties", r"app\:name"),
        (".editorconfig", "rules.editorconfig", "root"),
        ("app.csv", "app.csv", "name"),
        ("app.tsv", "app.tsv", "name"),
        ("guide.md", "guide.md", "Guide"),
        ("index.html", "index.html", "main"),
        ("theme.css", "theme.css", ".card"),
        ("flow.mmd", "flow.mmd", "Group"),
        ("net.dot", "net.dot", "Network"),
        ("Dockerfile.dev", "Dockerfile", "builder"),
        ("Dockerfile.dev", "Dockerfile.dev", "builder"),
        ("Dockerfile.dev", "Dockerfile.json", "builder"),
        ("GNUmakefile", "build.mk", "DEST"),
        ("GNUmakefile", "Makefile", "DEST"),
        ("GNUmakefile", "GNUmakefile", "DEST"),
        (".bashrc", "config.sh", "PROJECT"),
        (".bashrc", ".bashrc", "PROJECT"),
        (".bashrc", ".bash_profile", "PROJECT"),
        ("CMakeLists.txt", "config.cmake", "Studio"),
        ("CMakeLists.txt", "CMakeLists.txt", "Studio"),
        (".editorconfig", ".editorconfig", "root"),
        ("BUILD.bazel", "BUILD.bazel", "bundle"),
        ("BUILD.bazel", "BUILD", "bundle"),
        ("BUILD.bazel", "WORKSPACE", "bundle"),
        ("schema.sql", "schema.sql", "users"),
        ("app.graphql", "app.graphql", "User"),
        ("app.lua", "app.lua", "count"),
        ("main.tf", "main.tf", "region"),
        ("api.proto", "api.proto", "Input"),
        ("scene.vert", "scene.vert", "Light"),
        ("scene.wgsl", "scene.wgsl", "Camera"),
    ] {
        let file = root.join(filename);
        std::fs::copy(Path::new("fixtures").join(fixture), &file).unwrap();
        studio.open_tab(&file);
        let doc = studio.doc_mut().unwrap();
        assert_eq!(doc.path, file);
        let caret = doc.text[..doc.text.find(name).unwrap()].chars().count();
        doc.set_caret(caret, caret);
        studio.hover_text = None;
        studio.lsp_hover_at_caret().unwrap();
        assert!(
            studio
                .hover_text
                .as_deref()
                .is_some_and(|hover| hover.contains(name)),
            "{filename} {:?} {:?}",
            studio.lsp_status(),
            studio.hover_text
        );
    }
}

fn studio_format(root: &Path, plugins: &Path) {
    for (file, before, after) in [
        ("table.csv", "\"a\",b", "a,b"),
        ("table.tsv", "\"a\"\tb", "a\tb"),
        ("page.md", "#   Hello", "# Hello"),
        ("config.yaml", "key:   true", "key: true"),
        ("data.jsonc", "{\"a\":1}", "{\n    \"a\": 1\n}"),
        ("data.json", "{\"a\":1,\"a\":2}", "{\n    \"a\": 1,\n    \"a\": 2\n}"),
        ("markup.svg", "<svg><g/></svg>", "<svg>\n    <g/>\n</svg>"),
        (
            "markup.xml",
            "<resources><string name=\"msg\">Hello   world</string></resources>",
            "<resources>\n    <string name=\"msg\">Hello   world</string>\n</resources>",
        ),
    ] {
        let mut studio = rstudio::studio::Studio::new("unused.exe".into());
        studio.project = Some(root.to_owned());
        studio.load_plugins(plugins);
        let path = root.join(file);
        std::fs::write(&path, before).unwrap();
        studio.open_tab(&path);
        studio.lsp_format_active().unwrap();
        assert_eq!(
            studio.doc().unwrap().text,
            after,
            "{file} {:?}",
            studio.lsp_status()
        );
        assert_eq!(std::fs::read_to_string(path).unwrap(), before);
    }

    // Unsaved edits, duplicate JSON keys and one-step undo: formatting uses
    // the buffer, never the disk copy, and undo restores the unsaved text.
    let mut studio = rstudio::studio::Studio::new("unused.exe".into());
    studio.project = Some(root.to_owned());
    studio.load_plugins(plugins);
    let unsaved = root.join("unsaved.json");
    std::fs::write(&unsaved, "{\"disk\": true}").unwrap();
    studio.open_tab(&unsaved);
    studio.doc_mut().unwrap().text = "{\"a\":1,\"a\":2}".to_string();
    studio.lsp_did_change(&unsaved);
    studio.lsp_format_active().unwrap();
    assert_eq!(
        studio.doc().unwrap().text,
        "{\n    \"a\": 1,\n    \"a\": 2\n}"
    );
    assert_eq!(std::fs::read_to_string(&unsaved).unwrap(), "{\"disk\": true}");
    studio.doc_mut().unwrap().undo().unwrap();
    assert_eq!(studio.doc().unwrap().text, "{\"a\":1,\"a\":2}");
    assert_eq!(std::fs::read_to_string(&unsaved).unwrap(), "{\"disk\": true}");

    // Whole-document formatting still applies when the editor has a
    // selection, because the server advertises no range formatter.
    for name in ["selected.json", "selected.xml"] {
        let path = root.join(name);
        let (before, after) = if name.ends_with(".json") {
            ("{\"a\":1}", "{\n    \"a\": 1\n}")
        } else {
            ("<a><b/></a>", "<a>\n    <b/>\n</a>")
        };
        std::fs::write(&path, before).unwrap();
        studio.open_tab(&path);
        studio.doc_mut().unwrap().set_caret(0, 3);
        studio.lsp_format_active().unwrap();
        assert_eq!(studio.doc().unwrap().text, after, "{name}");
    }

    // Tab switches within one running server; returning to the unsaved JSON
    // buffer resends the buffer text, not the disk copy. A fresh studio starts
    // the server while the document is still clean (a dirty tab blocks new
    // background servers through the performance mode).
    let mut studio = rstudio::studio::Studio::new("unused.exe".into());
    studio.project = Some(root.to_owned());
    studio.load_plugins(plugins);
    std::fs::write(&unsaved, "{\"disk\": true}").unwrap();
    studio.open_tab(&unsaved);
    {
        let doc = studio.doc_mut().unwrap();
        let caret = doc.text.find("disk").unwrap();
        doc.set_caret(caret, caret);
    }
    studio.hover_text = None;
    studio.lsp_hover_at_caret().unwrap();
    studio.doc_mut().unwrap().text = "{\"unsaved\": true}".to_string();
    studio.lsp_did_change(&unsaved);
    let switched = root.join("switch.json");
    std::fs::write(&switched, "{\"key\": true}").unwrap();
    studio.open_tab(&switched);
    {
        let doc = studio.doc_mut().unwrap();
        let caret = doc.text.find("key").unwrap();
        doc.set_caret(caret, caret);
    }
    studio.lsp_hover_at_caret().unwrap();
    let json_index = studio
        .tabs
        .iter()
        .position(|doc| doc.path == unsaved)
        .unwrap();
    studio.select_tab(json_index);
    let doc = studio.doc_mut().unwrap();
    let caret = doc.text.find("unsaved").unwrap();
    doc.set_caret(caret, caret);
    studio.hover_text = None;
    studio.lsp_hover_at_caret().unwrap();
    assert!(
        studio
            .hover_text
            .as_deref()
            .is_some_and(|hover| hover.contains("unsaved")),
        "returning to the unsaved buffer did not resend it: {:?} {:?}",
        studio.lsp_status(),
        studio.hover_text
    );
    assert_eq!(std::fs::read_to_string(&unsaved).unwrap(), "{\"disk\": true}");
}

fn studio_marketplace_install(root: &Path) {
    let plugins = root.join("RustStudio/plugins");
    let mut studio = rstudio::studio::Studio::new("unused.exe".into());
    studio.project = Some(root.to_owned());
    let message = studio
        .install_catalog_plugin("rstudio-files")
        .expect("catalog installs the native file plugin");
    assert_eq!(message, "Installed Native file languages and formatters.");
    assert!(plugins.join("rstudio-files/plugin.toml").is_file());
    let binary = root.join("RustStudio/tools/bin/rstudio-files.exe");
    assert!(binary.is_file(), "managed binary missing at {}", binary.display());
    assert_eq!(pluginlsp::resolve("rstudio-files"), Some(binary));
    let file = root.join("catalog-app.json");
    std::fs::copy(Path::new("fixtures").join("app.json"), &file).unwrap();
    studio.open_tab(&file);
    let doc = studio.doc_mut().unwrap();
    let caret = doc.text.find("app").unwrap();
    doc.set_caret(caret, caret);
    studio.hover_text = None;
    studio.lsp_hover_at_caret().unwrap();
    assert!(
        studio
            .hover_text
            .as_deref()
            .is_some_and(|hover| hover.contains("app")),
        "managed binary hover failed: {:?} {:?}",
        studio.lsp_status(),
        studio.hover_text
    );
}
