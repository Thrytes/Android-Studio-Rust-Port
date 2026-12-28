#[path = "../../../../src/pluginlifecycle.rs"]
pub mod pluginlifecycle;
#[path = "../../../../src/pluginmanifest.rs"]
pub mod pluginmanifest;
#[path = "../../../../src/pluginregistry.rs"]
pub mod pluginregistry;
#[path = "../../../../src/pluginrun.rs"]
pub mod pluginrun;

fn main() {
    let text = include_str!("../../plugin.toml");
    let parsed = pluginmanifest::parse(text).unwrap();
    assert!(pluginmanifest::compatible(
        &parsed,
        pluginlifecycle::HOST_PLUGIN_API
    ));
    let root = std::env::temp_dir().join(format!("rstudio-files-test-{}", std::process::id()));
    std::fs::create_dir(&root).unwrap();
    let dir = root.join("rstudio-files");
    std::fs::create_dir(&dir).unwrap();
    std::fs::write(dir.join("plugin.toml"), text).unwrap();
    let mut registry = pluginregistry::Registry::new();
    assert_eq!(registry.load_dir(&root), 1);
    assert_eq!(registry.servers().len(), 26);
    assert_eq!(
        registry.capabilities_of("rstudio-files"),
        ["spawn", "project-read"]
    );
    for (ext, id) in &registry.filetypes {
        let server = registry.lsp_for(id).unwrap();
        assert_eq!(server.command, "rstudio-files");
        assert!(server.args.is_empty());
        assert!(registry.grammars().iter().any(|g| g.language == *ext));
    }
    assert_eq!(
        registry.filetypes.len(),
        text.lines()
            .take_while(|l| !l.starts_with("[contributes.lsp"))
            .filter(|l| l.contains(" = "))
            .count()
            - 5
    );
    assert_eq!(registry.grammars().len(), registry.filetypes.len());
    let duplicate = root.join("z-copy");
    std::fs::create_dir(&duplicate).unwrap();
    std::fs::write(duplicate.join("plugin.toml"), text).unwrap();
    assert_eq!(pluginregistry::Registry::new().load_dir(&root), 1);
    std::fs::write(duplicate.join("disabled"), "").unwrap();
    let competitor = root.join("a-other");
    std::fs::create_dir(&competitor).unwrap();
    std::fs::write(
        competitor.join("plugin.toml"),
        text.replace("rstudio-files", "other"),
    )
    .unwrap();
    let mut combined = pluginregistry::Registry::new();
    assert_eq!(combined.load_dir(&root), 2);
    assert_eq!(combined.lsp_for("json").unwrap().command, "other");
    std::fs::write(competitor.join("disabled"), "").unwrap();
    std::fs::write(dir.join("disabled"), "").unwrap();
    assert_eq!(pluginregistry::Registry::new().load_dir(&root), 0);
    std::fs::remove_dir_all(root).unwrap();
}
