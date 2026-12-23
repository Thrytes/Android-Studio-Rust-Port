//! RS-101: the Android resource browser groups resources by kind and
//! qualifier and opens the active variant's source file.
//!
//! Its own integration binary so redirecting `APPDATA` for local history is
//! isolated from every other test process.

use std::path::PathBuf;

use rstudio::studio::Studio;

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "rust-studio-resources-{}-{name}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn browser_groups_resources_and_opens_the_active_source_file() {
    let root = scratch("browser");
    // Opening a file records local history; keep it out of the real %APPDATA%.
    let appdata = root.join("appdata");
    std::fs::create_dir_all(&appdata).unwrap();
    std::env::set_var("APPDATA", &appdata);

    let res = root.join("app/src/main/res");
    std::fs::create_dir_all(res.join("values")).unwrap();
    std::fs::create_dir_all(res.join("values-night")).unwrap();
    std::fs::create_dir_all(res.join("layout")).unwrap();
    std::fs::write(
        res.join("values/strings.xml"),
        "<resources>\n    <string name=\"title\">Day</string>\n</resources>\n",
    )
    .unwrap();
    std::fs::write(
        res.join("values-night/strings.xml"),
        "<resources>\n    <string name=\"title\">Night</string>\n</resources>\n",
    )
    .unwrap();
    std::fs::write(res.join("layout/main.xml"), "<LinearLayout />\n").unwrap();

    let mut studio = Studio::new(PathBuf::from("does-not-exist-rstudio.exe"));
    studio.restore_session = false;
    studio.load_project(&root);
    studio.open_resource_browser();
    assert!(
        studio.resource_browser_open,
        "browser opens with the project's resources"
    );

    let groups = rstudio::resourcebrowser::group(&studio.browser_resources);
    let kinds: Vec<&str> = groups.iter().map(|(kind, _)| kind.as_str()).collect();
    assert!(kinds.contains(&"string"), "{kinds:?}");
    assert!(kinds.contains(&"layout"), "{kinds:?}");

    // Both configurations are offered for one name, default first.
    let variants = rstudio::resourcebrowser::variants(&studio.browser_resources, "string", "title");
    assert_eq!(variants, vec!["".to_string(), "night".to_string()]);

    // The selected qualifier opens its own file; a missing one falls back to
    // the default resource.
    let night = rstudio::resourcebrowser::open_target(
        &studio.browser_resources,
        "string",
        "title",
        "night",
    )
    .unwrap();
    assert!(
        night
            .path
            .replace('\\', "/")
            .ends_with("values-night/strings.xml"),
        "{night:?}"
    );
    let fallback =
        rstudio::resourcebrowser::open_target(&studio.browser_resources, "string", "title", "land")
            .unwrap();
    assert!(
        fallback
            .path
            .replace('\\', "/")
            .ends_with("values/strings.xml"),
        "{fallback:?}"
    );

    let _ = std::fs::remove_dir_all(&root);
}
