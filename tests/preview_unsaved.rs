//! RS-151: Compose preview discovery reads the unsaved editor buffer, never
//! the stale disk copy.
//!
//! This lives in its own integration binary so redirecting `APPDATA` for the
//! local-history store is isolated from every other test process.

use std::path::PathBuf;

use rstudio::studio::Studio;

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "rust-studio-preview-{}-{name}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

const DISK: &str = "\
import androidx.compose.runtime.Composable
import androidx.compose.ui.tooling.preview.Preview

@Preview
@Composable
fun OldPreview() {
}
";

#[test]
fn discovery_prefers_the_unsaved_buffer_over_the_disk_copy() {
    let root = scratch("unsaved");
    // Opening a file records local history; keep it out of the real %APPDATA%.
    let appdata = root.join("appdata");
    std::fs::create_dir_all(&appdata).unwrap();
    std::env::set_var("APPDATA", &appdata);

    let file = root.join("Screen.kt");
    std::fs::write(&file, DISK).unwrap();

    let mut studio = Studio::new(PathBuf::from("does-not-exist-rstudio.exe"));
    studio.restore_session = false;
    studio.load_project(&root);
    studio.request_file(&file);

    // Unsaved edit: the function is renamed in the buffer only.
    let edited = studio
        .doc()
        .unwrap()
        .text
        .replace("OldPreview", "NewPreview");
    studio.doc_mut().unwrap().text = edited;

    studio.open_compose_preview();
    let functions: Vec<&str> = studio
        .compose_targets
        .iter()
        .map(|target| target.function.as_str())
        .collect();
    assert!(functions.contains(&"NewPreview"), "{functions:?}");
    assert!(
        !functions.contains(&"OldPreview"),
        "discovery used the disk copy: {functions:?}"
    );

    let _ = std::fs::remove_dir_all(&root);
}
