use std::fs;
use std::path::Path;

fn walk(dir: &Path, files: &mut usize, lines: &mut usize) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if matches!(name.as_ref(), ".git" | "target" | "build" | "node_modules") {
            continue;
        }
        if path.is_dir() {
            walk(&path, files, lines);
        } else if path.is_file() {
            *files += 1;
            if let Ok(text) = fs::read_to_string(&path) {
                *lines += text.lines().count();
            }
        }
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let root = args
        .windows(2)
        .find(|w| w[0] == "--project")
        .map(|w| w[1].as_str())
        .unwrap_or(".");
    let mut files = 0usize;
    let mut lines = 0usize;
    walk(Path::new(root), &mut files, &mut lines);
    println!("project={root} files={files} lines={lines}");
}
