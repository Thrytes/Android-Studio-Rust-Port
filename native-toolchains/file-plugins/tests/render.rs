#[test]
fn manifest_matches() {
    assert_eq!(
        include_str!("../plugin.toml").replace("\r\n", "\n"),
        rstudio_files::manifest()
    );
    for lang in rstudio_files::all() {
        for ext in lang.extensions {
            assert_eq!(
                rstudio_files::detect(&format!("D:\\dir\\test.{}", ext.to_uppercase()))
                    .unwrap()
                    .id,
                lang.id
            );
        }
    }
}
