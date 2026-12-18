//! RS-077: the auto-import chooser lists same-named types and inserts the
//! chosen import.
//!
//! Its own integration binary so redirecting `APPDATA` for local history is
//! isolated from every other test process.

use std::path::PathBuf;

use rstudio::studio::Studio;

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "rust-studio-autoimport-{}-{name}",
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
fn auto_import_prompts_between_same_named_types_and_inserts_the_choice() {
    let root = scratch("chooser");
    let appdata = root.join("appdata");
    std::fs::create_dir_all(&appdata).unwrap();
    std::env::set_var("APPDATA", &appdata);

    let source = root.join("app/src/main/java");
    write(
        &source.join("com/alpha/Shared.kt"),
        "package com.alpha\n\nclass Shared\n",
    );
    write(
        &source.join("com/beta/Shared.kt"),
        "package com.beta\n\nclass Shared\n",
    );
    let use_file = source.join("com/use/Use.kt");
    write(&use_file, "package com.use\n\nfun use() = Shared()\n");

    let mut studio = Studio::new(PathBuf::from("does-not-exist-rstudio.exe"));
    studio.restore_session = false;
    studio.load_project(&root);
    studio.request_file(&use_file);

    let text = studio.doc().unwrap().text.clone();
    let offset = text.find("Shared").unwrap();
    studio.doc_mut().unwrap().set_caret(offset, offset);
    studio.cursor = (3, 13);

    studio.auto_import_at_caret();
    assert!(
        studio.auto_import_open,
        "two same-named types must open the chooser: banner={:?} candidates={}",
        studio.banner,
        studio.auto_import_candidates.len()
    );
    let packages: Vec<&str> = studio
        .auto_import_candidates
        .iter()
        .map(|candidate| candidate.package.as_str())
        .collect();
    assert_eq!(packages, vec!["com.alpha", "com.beta"]);

    let beta = studio
        .auto_import_candidates
        .iter()
        .position(|candidate| candidate.package == "com.beta")
        .unwrap();
    studio.apply_auto_import(beta);
    let text = studio.doc().unwrap().text.clone();
    assert!(text.contains("import com.beta.Shared"), "{text}");
    assert!(!text.contains("import com.alpha.Shared"), "{text}");
    assert!(!studio.auto_import_open, "choosing closes the prompt");

    let _ = std::fs::remove_dir_all(&root);
}
