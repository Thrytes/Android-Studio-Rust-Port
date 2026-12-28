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
    for name in [
        "Dockerfile.dev",
        "Makefile",
        "GNUmakefile",
        "CMakeLists.txt",
        ".editorconfig",
        ".bashrc",
        "BUILD",
        "WORKSPACE",
    ] {
        assert_eq!(
            route(name),
            None,
            "update known host routing gaps for {name}"
        );
    }

    let root = std::env::current_dir().unwrap();
    let bin = root.join("target/release");
    let path = std::env::join_paths(
        std::iter::once(bin.clone())
            .chain(std::env::split_paths(&std::env::var_os("PATH").unwrap())),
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
        ("GNUmakefile", "build.mk", "DEST"),
        (".bashrc", "config.sh", "PROJECT"),
        ("CMakeLists.txt", "config.cmake", "Studio"),
        ("BUILD.bazel", "BUILD.bazel", "bundle"),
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
        ("markup.svg", "<svg><g/></svg>", "<svg>\n    <g/>\n</svg>"),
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
}
