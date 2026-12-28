use rstudio_files::{detect, Position};
use std::fs;

#[test]
fn fixture_languages() {
    let cases: serde_json::Value = serde_json::from_str(include_str!("cases.json")).unwrap();
    for (file, case) in cases.as_object().unwrap() {
        let language = detect(file).unwrap();
        let ops = &language.ops;
        let text = fs::read_to_string(format!("fixtures/{file}")).unwrap();
        let tokens = ops.tokenize(&text);
        assert!(!tokens.is_empty(), "{file}");
        assert!(tokens.iter().all(|t| t.range.start != t.range.end));
        assert!(ops.diagnostics(&text).is_empty(), "{file}");
        assert!(
            !ops.diagnostics(case[0].as_str().unwrap()).is_empty(),
            "{file}"
        );
        let symbols = ops.symbols(&text);
        for name in case[1].as_array().unwrap() {
            let name = name.as_str().unwrap();
            let symbol = symbols
                .iter()
                .find(|s| s.name == name)
                .unwrap_or_else(|| panic!("{file} missing {name}"));
            let offset = text[..text.find(name).unwrap()].chars().count();
            assert!(ops.hover(&text, offset).unwrap().contains(name), "{file}");
            assert_eq!(ops.definition(&text, offset), Some(symbol.range), "{file}");
            assert!(
                ops.references(&text, offset).contains(&symbol.range),
                "{file}"
            );
        }
        let label = case[2].as_str().unwrap();
        let prefix = &label[..1];
        assert!(
            ops.completions(&format!("{text}\n{prefix}"), text.chars().count() + 2)
                .iter()
                .any(|c| c.label == label),
            "{file}"
        );
    }
}

#[test]
fn special_paths() {
    for (name, id) in [
        ("Dockerfile", "dockerfile"),
        ("Dockerfile.dev", "dockerfile"),
        ("Makefile", "makefile"),
        ("GNUmakefile", "makefile"),
        ("CMakeLists.txt", "cmake"),
        (".editorconfig", "editorconfig"),
        (".bashrc", "bash"),
        ("BUILD", "starlark"),
        ("BUILD.bazel", "starlark"),
        ("WORKSPACE", "starlark"),
        ("WORKSPACE.bazel", "starlark"),
        ("MODULE.bazel", "starlark"),
    ] {
        assert_eq!(
            detect(&format!("D:\\test dir\\{}", name.to_uppercase()))
                .unwrap()
                .id,
            id
        );
    }
}

#[test]
fn sensitive_content() {
    for (file, text) in [
        (
            "a.xml",
            r#"<resources><string name="title">  Hello  </string></resources>"#,
        ),
        ("a.xml", "<p>before <b>bold</b> after</p>"),
        ("a.xml", "<a><![CDATA[  <abc> ]]></a>"),
        ("a.xml", r#"<a xml:space="preserve"><b/></a>"#),
        (
            "a.xml",
            "<resources><string><b>x</b> <i>y</i></string></resources>",
        ),
        ("a.md", "---\n#    meta\n---\n"),
        ("a.md", "<pre>\n#   code\n</pre>\n"),
        ("a.yaml", "body: |+\n  key:    value\n\n"),
        ("a.csv", "a,b\n\n1,2\n"),
        ("a.tsv", "a\tb\r\n\r\n1\t2\r\n"),
    ] {
        assert_eq!(detect(file).unwrap().ops.formatting(text).unwrap(), text);
    }
    for (file, value) in [
        ("a.yaml", "[".repeat(300)),
        ("a.json", "[".repeat(500)),
        ("a.csv", "a,b\nc".into()),
        ("a.tsv", "a\tb\nc".into()),
    ] {
        assert!(detect(file).unwrap().ops.formatting(&value).is_err());
    }
}

#[test]
fn yaml_alias_and_duplicate_keys() {
    let text = "defaults: &settings\n  x: true\ncopy: *settings\n";
    let ops = &detect("a.yml").unwrap().ops;
    let definition = ops
        .definition(text, text.rfind("settings").unwrap())
        .unwrap();
    assert_eq!(
        definition.start,
        Position {
            line: 0,
            character: 11
        }
    );
    assert_eq!(ops.references(text, 11).len(), 2);
    let ops = &detect("a.json").unwrap().ops;
    assert_eq!(ops.references(r#"{"a":"a","a":1}"#, 2).len(), 2);
}

#[test]
fn embedded_declarations() {
    for (file, text) in [
        ("sample.yaml", "note: |\n  fake: yes\n"),
        ("sample.html", r#"<script>let x="<fake>";</script>"#),
        ("sample.xml", "<r><![CDATA[<fake/>]]></r>"),
        ("sample.lua", "--[[\nfunction fake()\n]]"),
        ("sample.sql", "SELECT 'CREATE VIEW fake';"),
        ("sample.wgsl", "/* fn fake() {} */"),
        ("Makefile", "run:\n\tfake: echo test"),
        ("app.md", "~~~\n## fake\n~~~"),
    ] {
        assert!(
            detect(file)
                .unwrap()
                .ops
                .symbols(text)
                .iter()
                .all(|s| s.name != "fake"),
            "{file}"
        );
    }
}
