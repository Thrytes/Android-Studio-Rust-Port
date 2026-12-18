//! RS-102: a resource reference resolves through the variant overlay to the
//! flavor declaration, not the main one.
//!
//! Its own integration binary so redirecting `APPDATA` for local history is
//! isolated from every other test process.

use std::path::PathBuf;

use rstudio::studio::Studio;
use rstudio::sync::{ProjectModel, Variant};

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "rust-studio-resolve-{}-{name}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn write(path: &PathBuf, text: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

#[test]
fn a_string_reference_resolves_to_the_flavor_overlay() {
    let root = scratch("overlay");
    let appdata = root.join("appdata");
    std::fs::create_dir_all(&appdata).unwrap();
    std::env::set_var("APPDATA", &appdata);

    let module = root.join("app");
    let main_res = module.join("src/main/res");
    let free_res = module.join("src/free/res");
    write(
        &main_res.join("values/strings.xml"),
        "<resources>\n    <string name=\"app_name\">Main App</string>\n</resources>\n",
    );
    write(
        &free_res.join("values/strings.xml"),
        "<resources>\n    <string name=\"app_name\">Free App</string>\n</resources>\n",
    );
    write(
        &main_res.join("layout/main.xml"),
        "<TextView android:text=\"@string/app_name\" />\n",
    );

    let mut studio = Studio::new(PathBuf::from("does-not-exist-rstudio.exe"));
    studio.restore_session = false;
    studio.load_project(&root);

    // AGP overlay order: the flavor source set wins over main.
    let variant = Variant {
        module_path: ":app".into(),
        module_name: "app".into(),
        module_dir: module.clone(),
        name: "freeDebug".into(),
        build_type: "debug".into(),
        flavors: vec!["free".into()],
        application_id: "com.example.app".into(),
        resource_dirs: vec![free_res.clone(), main_res.clone()],
        java_dirs: vec![module.join("src/main/java")],
        manifests: vec![module.join("src/main/AndroidManifest.xml")],
    };
    studio.apply_sync(ProjectModel {
        gradle: "9.5.0".into(),
        agp: None,
        variants: vec![variant],
        library_modules: vec![],
    });

    studio
        .open_resource_reference("app_name")
        .expect("the reference resolves");

    let active = studio.doc().expect("a declaration opened").path.clone();
    assert_eq!(
        active,
        free_res.join("values/strings.xml"),
        "the flavor overlay must win over main"
    );

    let _ = std::fs::remove_dir_all(&root);
}
