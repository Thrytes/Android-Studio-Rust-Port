//! Turns Android render failures into jump targets.
//!
//! A failed layout inflation is reported as a stack trace where the useful
//! facts are spread over several lines: the XML file and line number, the
//! class that failed to inflate, or the resource id that could not be
//! resolved. [`parse`] pulls those facts out of one line, [`link`] picks the
//! best target for a click, and [`class_path`] maps a binary class name to
//! the source path used by the editor.

/// One render failure with every target that could be recovered.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenderFailure {
    pub message: String,
    pub class: Option<String>,
    pub resource: Option<String>,
    pub line: Option<usize>,
}

const INFLATE_MARKER: &str = "Error inflating class";
const LINE_MARKER: &str = "Binary XML file line #";
const RESOURCE_ID_MARKER: &str = "Resource ID #";
const RESOURCE_REF_MARKER: &str = "Couldn't resolve resource ";

/// Parse one log line, returning `None` when it carries no render marker.
///
/// The whole trimmed line is kept as [`RenderFailure::message`] because the
/// surrounding stack frames are what the user sees in the log; only the
/// jump target fields are extracted.
pub fn parse(line: &str) -> Option<RenderFailure> {
    let message = line.trim();
    if message.is_empty() {
        return None;
    }

    let line_number = find_line(message);
    let class_marker = message.contains(INFLATE_MARKER);
    let class = find_class(message);
    let resource = find_resource(message);

    // A marker must be present. Stack-trace lines without one are noise and
    // would otherwise all become empty failures.
    if line_number.is_none() && !class_marker && resource.is_none() {
        return None;
    }

    Some(RenderFailure {
        message: message.to_string(),
        class,
        resource,
        line: line_number,
    })
}

/// Parse every render failure in a log, in output order.
///
/// Multi-line stack traces are folded: a `Caused by:`/`Suppressed:` line adds
/// its resource, class or line to the failure above instead of becoming a
/// second, unlinked entry.
pub fn parse_log(text: &str) -> Vec<RenderFailure> {
    parse_stream(text)
}

/// Parse a stream of log lines, merging stack-trace causes into their parent.
pub fn parse_stream(text: &str) -> Vec<RenderFailure> {
    let mut failures: Vec<RenderFailure> = Vec::new();
    for line in text.lines() {
        let Some(failure) = parse(line) else {
            continue;
        };
        match failures.last_mut() {
            Some(last) if is_cause(line) => merge(last, failure),
            _ => failures.push(failure),
        }
    }
    failures
}

/// Whether a line is a `Caused by:`/`Suppressed:` continuation, with or
/// without a logcat prefix such as `E/AndroidRuntime:`.
fn is_cause(line: &str) -> bool {
    let line = line.trim_start();
    line.starts_with("Caused by:")
        || line.starts_with("Suppressed:")
        || line.contains(": Caused by:")
        || line.contains(": Suppressed:")
}

/// Add the fields a cause line contributes without overwriting the original.
fn merge(into: &mut RenderFailure, cause: RenderFailure) {
    if into.class.is_none() {
        into.class = cause.class;
    }
    if into.resource.is_none() {
        into.resource = cause.resource;
    }
    if into.line.is_none() {
        into.line = cause.line;
    }
}

/// Best jump target for a failure: a class beats a resource, which beats a line.
///
/// A class name lands in source, a resource id lands in the resource file,
/// and a bare line number is the weakest fallback because it needs the XML
/// file from the surrounding message.
pub fn link(failure: &RenderFailure) -> String {
    if let Some(class) = &failure.class {
        format!("class: {class}")
    } else if let Some(resource) = &failure.resource {
        format!("resource: {resource}")
    } else if let Some(line) = failure.line {
        format!("line: {line}")
    } else {
        "no target".to_string()
    }
}

/// Map a binary class name to a source path: `android.widget.Foo` becomes
/// `android/widget/Foo`. Inner classes keep their `$` separator because that
/// is how they are named on disk.
pub fn class_path(class: &str) -> String {
    class.replace('.', "/")
}

/// Remove duplicate failures while preserving the first occurrence order.
pub fn dedupe(failures: &[RenderFailure]) -> Vec<RenderFailure> {
    let mut seen = std::collections::HashSet::new();
    let mut unique = Vec::new();

    for failure in failures {
        let key = (
            failure.message.as_str(),
            failure.class.as_deref(),
            failure.resource.as_deref(),
            failure.line,
        );
        if seen.insert(key) {
            unique.push(failure.clone());
        }
    }

    unique
}

/// Resolve a failure against project class and resource tables.
///
/// Each table maps a name to the file that should open when the name is
/// clicked. A class match wins over a resource match, matching [`link`].
/// Returns `("class", path)` or `("resource", path)`.
pub fn link_in_project(
    failure: &RenderFailure,
    classes: &[(String, String)],
    resources: &[(String, String)],
) -> Option<(String, String)> {
    if let Some(class) = &failure.class {
        if let Some((_, path)) = classes.iter().find(|(name, _)| name == class) {
            return Some(("class".to_string(), path.clone()));
        }
    }

    if let Some(resource) = &failure.resource {
        if let Some((_, path)) = resources.iter().find(|(name, _)| name == resource) {
            return Some(("resource".to_string(), path.clone()));
        }
    }

    None
}

/// Simulate layout inflation over XML source, reporting unknown view tags.
///
/// A tag is known when it matches a fully qualified class exactly or when it
/// is the simple name of one (Android resolves `TextView` to
/// `android.widget.TextView`). Every unknown opening tag becomes an
/// `Error inflating class <tag>` failure carrying its 1-based line number.
pub fn inflate_simulate(xml: &str, known_classes: &[String]) -> Vec<RenderFailure> {
    inflate_lines(xml, known_classes, None)
}

/// Simulate layout inflation and also report unresolved resource references.
///
/// `known_resources` holds resolvable references such as `@drawable/icon` or
/// `@string/title`. `@+id/...`, `@id/...` and `@android:...` are skipped: ids
/// are definitions and framework resources ship with the platform. Each
/// unknown reference becomes a `Couldn't resolve resource <ref>` failure with
/// its 1-based line number, so [`link_in_project`] can jump to the resource.
pub fn inflate_with_resources(
    xml: &str,
    known_classes: &[String],
    known_resources: &[String],
) -> Vec<RenderFailure> {
    inflate_lines(xml, known_classes, Some(known_resources))
}

/// Shared inflation pass; resources are checked only when supplied.
fn inflate_lines(
    xml: &str,
    known_classes: &[String],
    known_resources: Option<&[String]>,
) -> Vec<RenderFailure> {
    let mut failures = Vec::new();

    for (index, line) in xml.lines().enumerate() {
        let line_number = index + 1;
        for tag in element_tags(line) {
            if is_known_class(&tag, known_classes) {
                continue;
            }
            let message =
                format!("Binary XML file line #{line_number}: Error inflating class {tag}");
            if let Some(failure) = parse(&message) {
                failures.push(failure);
            }
        }
        let Some(known_resources) = known_resources else {
            continue;
        };
        for reference in resource_references(line) {
            if known_resources.iter().any(|known| known == &reference) {
                continue;
            }
            let message =
                format!("Binary XML file line #{line_number}: Couldn't resolve resource {reference}");
            if let Some(failure) = parse(&message) {
                failures.push(failure);
            }
        }
    }

    failures
}

/// One-line summary of a failure list after project linking.
///
/// The resource segment only appears when at least one failure resolved to a
/// resource, so a class-only list reads `2 failure(s): 1 linked to a class, 1 unlinked`.
pub fn summary_with_links(
    failures: &[RenderFailure],
    classes: &[(String, String)],
    resources: &[(String, String)],
) -> String {
    let mut class_linked = 0;
    let mut resource_linked = 0;
    let mut unlinked = 0;

    for failure in failures {
        match link_in_project(failure, classes, resources) {
            Some((kind, _)) if kind == "class" => class_linked += 1,
            Some(_) => resource_linked += 1,
            None => unlinked += 1,
        }
    }

    let mut summary = format!("{} failure(s): {class_linked} linked to a class", failures.len());
    if resource_linked > 0 {
        summary.push_str(&format!(", {resource_linked} linked to a resource"));
    }
    summary.push_str(&format!(", {unlinked} unlinked"));
    summary
}

/// True when `tag` names a known class, fully qualified or by simple name.
fn is_known_class(tag: &str, known_classes: &[String]) -> bool {
    let tag = tag.rsplit(':').next().unwrap_or(tag);

    known_classes.iter().any(|known| {
        known == tag || known.rsplit('.').next() == Some(tag)
    })
}

/// Opening element tag names on one XML line, in order.
///
/// Closing tags, comments, CDATA and processing instructions are skipped.
fn element_tags(line: &str) -> Vec<String> {    let mut tags = Vec::new();
    let mut rest = line;

    while let Some(position) = rest.find('<') {
        rest = &rest[position + 1..];

        // Comments and CDATA may contain `<`, so skip them whole instead of
        // scanning their contents for element tags.
        if let Some(after) = rest.strip_prefix("!--") {
            rest = after.find("-->").map_or("", |end| &after[end + 3..]);
            continue;
        }
        if let Some(after) = rest.strip_prefix("![CDATA[") {
            rest = after.find("]]>").map_or("", |end| &after[end + 3..]);
            continue;
        }

        let Some(first) = rest.chars().next() else {
            break;
        };
        if !(first.is_ascii_alphabetic() || first == '_') {
            continue;
        }

        let end = rest
            .find(|c: char| c.is_whitespace() || c == '>' || c == '/')
            .unwrap_or(rest.len());
        tags.push(rest[..end].to_string());
        rest = &rest[end..];
    }

    tags
}

/// `@type/name` references on one XML line, deduplicated.
///
/// Ids (`@+id/`, `@id/`) are definitions and `@android:` references are
/// framework resources, so neither is returned.
fn resource_references(line: &str) -> Vec<String> {
    let mut references = Vec::new();
    let mut rest = line;
    while let Some(position) = rest.find('@') {
        rest = &rest[position + 1..];
        let candidate: String = rest
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || matches!(c, ':' | '/' | '_' | '.' | '-'))
            .collect();
        if candidate.is_empty() {
            continue;
        }
        let is_id = candidate.starts_with("id/") || candidate.starts_with("+id/");
        if !is_id && !candidate.starts_with("android:") {
            let reference = format!("@{candidate}");
            if !references.contains(&reference) {
                references.push(reference);
            }
        }
        rest = &rest[candidate.len()..];
    }
    references
}

/// Extract the 1-based line number from `Binary XML file line #12`.
fn find_line(text: &str) -> Option<usize> {
    let rest = text.split_once(LINE_MARKER)?.1;
    let digits: String = rest
        .trim_start()
        .chars()
        .take_while(|c| c.is_ascii_digit())
        .collect();

    // An empty or overflowing number is not a usable target.
    digits.parse().ok()
}

/// Extract the class name after `Error inflating class`.
fn find_class(text: &str) -> Option<String> {
    let rest = text.split_once(INFLATE_MARKER)?.1;
    let token = rest.trim_start().split_whitespace().next()?;
    let token = token.trim_end_matches(|c: char| matches!(c, ':' | ',' | ';' | ')'));

    // `<unknown>` is Android's placeholder when inflation failed before a
    // class could be named; there is nothing to jump to in that case.
    if token.is_empty() || token == "<unknown>" {
        None
    } else {
        Some(token.to_string())
    }
}

/// Extract a resource id (`0x7f0b0012`) or a resource reference
/// (`@string/foo`) from one of the resource markers.
fn find_resource(text: &str) -> Option<String> {
    if let Some(rest) = text.split_once(RESOURCE_ID_MARKER).map(|(_, rest)| rest) {
        let id: String = rest
            .trim_start()
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric())
            .collect();
        if !id.is_empty() {
            return Some(id);
        }
    }

    let rest = text.split_once(RESOURCE_REF_MARKER)?.1;
    let token = rest.trim_start().split_whitespace().next()?;
    let token = token.trim_end_matches(|c: char| matches!(c, ',' | ';' | ')' | ':'));

    if token.is_empty() {
        None
    } else {
        Some(token.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_inflating_class_with_line() {
        let failure =
            parse("Binary XML file line #12: Error inflating class android.widget.Foo").unwrap();

        assert_eq!(
            failure.message,
            "Binary XML file line #12: Error inflating class android.widget.Foo"
        );
        assert_eq!(failure.class.as_deref(), Some("android.widget.Foo"));
        assert_eq!(failure.resource, None);
        assert_eq!(failure.line, Some(12));
    }

    #[test]
    fn parses_unknown_class_without_target() {
        let failure = parse("Error inflating class <unknown>").unwrap();

        assert_eq!(failure.class, None);
        assert_eq!(failure.resource, None);
        assert_eq!(failure.line, None);
    }

    #[test]
    fn parses_inflate_exception_line_only() {
        let failure = parse("android.view.InflateException: Binary XML file line #7").unwrap();

        assert_eq!(failure.class, None);
        assert_eq!(failure.resource, None);
        assert_eq!(failure.line, Some(7));
    }

    #[test]
    fn parses_resource_id() {
        let failure = parse("Resource ID #0x7f0b0012").unwrap();

        assert_eq!(failure.resource.as_deref(), Some("0x7f0b0012"));
    }

    #[test]
    fn parses_string_reference() {
        let failure = parse("Couldn't resolve resource @string/foo").unwrap();

        assert_eq!(failure.resource.as_deref(), Some("@string/foo"));
    }

    #[test]
    fn parses_not_found_exception() {
        let failure = parse("Resources$NotFoundException: Resource ID #0x7f0b0012").unwrap();

        assert_eq!(failure.resource.as_deref(), Some("0x7f0b0012"));
    }

    #[test]
    fn ignores_unrelated_line() {
        assert_eq!(parse("BUILD SUCCESSFUL in 3s"), None);
    }

    #[test]
    fn parse_log_keeps_two_failures_in_order() {
        let log = "\
Binary XML file line #12: Error inflating class android.widget.Foo
some unrelated frame
Couldn't resolve resource @string/foo
";
        let failures = parse_log(log);

        assert_eq!(failures.len(), 2);
        assert_eq!(failures[0].class.as_deref(), Some("android.widget.Foo"));
        assert_eq!(failures[1].resource.as_deref(), Some("@string/foo"));
    }

    #[test]
    fn link_prefers_class_over_resource() {
        let failure = RenderFailure {
            message: "m".to_string(),
            class: Some("android.widget.Foo".to_string()),
            resource: Some("0x7f0b0012".to_string()),
            line: Some(3),
        };

        assert_eq!(link(&failure), "class: android.widget.Foo");
    }

    #[test]
    fn class_path_uses_slashes_and_keeps_inner_classes() {
        assert_eq!(class_path("android.widget.Foo"), "android/widget/Foo");
        assert_eq!(
            class_path("android.widget.Foo$Bar"),
            "android/widget/Foo$Bar"
        );
    }

    #[test]
    fn dedupe_removes_exact_repeats_and_keeps_order() {
        let first = RenderFailure {
            message: "Binary XML file line #12".to_string(),
            class: None,
            resource: None,
            line: Some(12),
        };
        let repeat = first.clone();
        let other = RenderFailure {
            message: "Binary XML file line #13".to_string(),
            class: None,
            resource: None,
            line: Some(13),
        };

        assert_eq!(
            dedupe(&[first.clone(), repeat, other.clone()]),
            vec![first, other]
        );
    }

    fn class_table() -> Vec<(String, String)> {
        vec![(
            "android.widget.Foo".to_string(),
            "src/main/java/android/widget/Foo.kt".to_string(),
        )]
    }

    fn resource_table() -> Vec<(String, String)> {
        vec![(
            "@string/foo".to_string(),
            "src/main/res/values/strings.xml".to_string(),
        )]
    }

    fn failure_with(
        class: Option<&str>,
        resource: Option<&str>,
        line: Option<usize>,
    ) -> RenderFailure {
        RenderFailure {
            message: "m".to_string(),
            class: class.map(str::to_string),
            resource: resource.map(str::to_string),
            line,
        }
    }

    #[test]
    fn link_in_project_resolves_class() {
        let failure = failure_with(Some("android.widget.Foo"), None, Some(4));

        assert_eq!(
            link_in_project(&failure, &class_table(), &resource_table()),
            Some((
                "class".to_string(),
                "src/main/java/android/widget/Foo.kt".to_string()
            ))
        );
    }

    #[test]
    fn link_in_project_resolves_resource() {
        let failure = failure_with(None, Some("@string/foo"), Some(4));

        assert_eq!(
            link_in_project(&failure, &class_table(), &resource_table()),
            Some((
                "resource".to_string(),
                "src/main/res/values/strings.xml".to_string()
            ))
        );
    }

    #[test]
    fn link_in_project_prefers_class_over_resource() {
        let failure = failure_with(Some("android.widget.Foo"), Some("@string/foo"), None);

        assert_eq!(
            link_in_project(&failure, &class_table(), &resource_table())
                .map(|(kind, _)| kind),
            Some("class".to_string())
        );
    }

    #[test]
    fn link_in_project_returns_none_when_unlinked() {
        let failure = failure_with(Some("com.example.Missing"), Some("0x7f0b0012"), Some(9));

        assert_eq!(
            link_in_project(&failure, &class_table(), &resource_table()),
            None
        );
    }

    #[test]
    fn inflate_simulate_accepts_known_tags() {
        let xml = "\
<LinearLayout xmlns:android=\"http://schemas.android.com/apk/res/android\">
    <TextView android:id=\"@+id/title\" />
    <android.widget.Foo />
</LinearLayout>
";
        let known = vec![
            "android.widget.LinearLayout".to_string(),
            "android.widget.TextView".to_string(),
            "android.widget.Foo".to_string(),
        ];

        assert_eq!(inflate_simulate(xml, &known), Vec::new());
    }

    #[test]
    fn inflate_simulate_reports_unknown_tag_with_line() {
        let xml = "\
<LinearLayout>
    <com.example.CustomView />
</LinearLayout>
";
        let known = vec!["android.widget.LinearLayout".to_string()];
        let failures = inflate_simulate(xml, &known);

        assert_eq!(failures.len(), 1);
        assert_eq!(failures[0].class.as_deref(), Some("com.example.CustomView"));
        assert_eq!(failures[0].line, Some(2));
        assert_eq!(
            failures[0].message,
            "Binary XML file line #2: Error inflating class com.example.CustomView"
        );
    }

    #[test]
    fn inflate_simulate_reports_each_unknown_tag() {
        let xml = "\
<LinearLayout>
    <MissingOne />
    <TextView />
    <MissingTwo>
        <MissingThree />
    </MissingTwo>
</LinearLayout>
";
        let known = vec![
            "android.widget.LinearLayout".to_string(),
            "android.widget.TextView".to_string(),
        ];
        let failures = inflate_simulate(xml, &known);
        let names: Vec<_> = failures
            .iter()
            .map(|failure| (failure.class.as_deref(), failure.line))
            .collect();

        assert_eq!(
            names,
            vec![
                (Some("MissingOne"), Some(2)),
                (Some("MissingTwo"), Some(4)),
                (Some("MissingThree"), Some(5)),
            ]
        );
    }

    #[test]
    fn inflate_simulate_skips_closing_tags_and_comments() {
        let xml = "\
<!-- <NotAView> -->
<LinearLayout>
    <!-- <AlsoNotAView /> -->
</LinearLayout>
";
        let known = vec!["android.widget.LinearLayout".to_string()];

        assert_eq!(inflate_simulate(xml, &known), Vec::new());
    }

    #[test]
    fn summary_with_links_matches_expected_shape() {
        let linked = failure_with(Some("android.widget.Foo"), None, Some(2));
        let unlinked = failure_with(Some("com.example.Missing"), None, Some(5));

        assert_eq!(
            summary_with_links(&[linked, unlinked], &class_table(), &resource_table()),
            "2 failure(s): 1 linked to a class, 1 unlinked"
        );
    }

    #[test]
    fn summary_with_links_counts_resource_links() {
        let linked = failure_with(None, Some("@string/foo"), Some(2));
        let unlinked = failure_with(Some("com.example.Missing"), None, Some(5));

        assert_eq!(
            summary_with_links(&[linked, unlinked], &class_table(), &resource_table()),
            "2 failure(s): 0 linked to a class, 1 linked to a resource, 1 unlinked"
        );
    }

    #[test]
    fn summary_with_links_handles_empty_list() {
        assert_eq!(
            summary_with_links(&[], &class_table(), &resource_table()),
            "0 failure(s): 0 linked to a class, 0 unlinked"
        );
    }

    #[test]
    fn parse_log_merges_a_caused_by_line() {
        let log = "\
E/AndroidRuntime: android.view.InflateException: Binary XML file line #12: Error inflating class android.widget.Foo
E/AndroidRuntime: Caused by: android.content.res.Resources$NotFoundException: Resource ID #0x7f0b0012
";
        let failures = parse_stream(log);
        assert_eq!(failures.len(), 1);
        assert_eq!(failures[0].class.as_deref(), Some("android.widget.Foo"));
        assert_eq!(failures[0].resource.as_deref(), Some("0x7f0b0012"));
        assert_eq!(failures[0].line, Some(12));
        // parse_log uses the same stream grouping.
        assert_eq!(parse_log(log), failures);
    }

    #[test]
    fn parse_stream_keeps_independent_failures_apart() {
        let log = "\
Binary XML file line #2: Error inflating class A
Binary XML file line #5: Error inflating class B
";
        assert_eq!(parse_stream(log).len(), 2);
    }

    #[test]
    fn merge_keeps_the_original_target() {
        let log = "\
Binary XML file line #2: Error inflating class A
Caused by: Binary XML file line #9: Error inflating class B
";
        let failures = parse_stream(log);
        assert_eq!(failures.len(), 1);
        assert_eq!(failures[0].class.as_deref(), Some("A"));
        assert_eq!(failures[0].line, Some(2));
    }

    #[test]
    fn inflate_with_resources_reports_unresolved_references() {
        let xml = "\
<LinearLayout xmlns:android=\"http://schemas.android.com/apk/res/android\">
    <TextView android:id=\"@+id/title\"
        android:text=\"@string/missing\"
        android:background=\"@android:color/white\"
        android:src=\"@drawable/present\" />
</LinearLayout>
";
        let classes = vec![
            "android.widget.LinearLayout".to_string(),
            "android.widget.TextView".to_string(),
        ];
        let resources = vec!["@drawable/present".to_string()];
        let failures = inflate_with_resources(xml, &classes, &resources);

        assert_eq!(failures.len(), 1);
        assert_eq!(failures[0].resource.as_deref(), Some("@string/missing"));
        assert_eq!(failures[0].line, Some(3));
        let table = vec![(
            "@string/missing".to_string(),
            "res/values/strings.xml".to_string(),
        )];
        assert_eq!(
            link_in_project(&failures[0], &[], &table),
            Some(("resource".to_string(), "res/values/strings.xml".to_string()))
        );
    }

    #[test]
    fn inflate_with_resources_reports_class_and_resource_in_order() {
        let xml = "<com.example.CustomView android:background=\"@color/missing\"/>";
        let failures = inflate_with_resources(xml, &[], &[]);

        assert_eq!(failures.len(), 2);
        assert_eq!(failures[0].class.as_deref(), Some("com.example.CustomView"));
        assert_eq!(failures[1].resource.as_deref(), Some("@color/missing"));
        assert_eq!(failures[0].line, Some(1));
        assert_eq!(failures[1].line, Some(1));
    }

    #[test]
    fn ids_and_framework_resources_are_not_resolved() {
        let xml = "<View android:id=\"@+id/ok\" android:tag=\"@android:string/ok\" android:src=\"@drawable/known\"/>";
        let classes = vec!["android.widget.View".to_string()];
        let resources = vec!["@drawable/known".to_string()];
        assert_eq!(
            inflate_with_resources(xml, &classes, &resources),
            Vec::new()
        );
    }

    #[test]
    fn repeated_references_on_one_line_report_once() {
        let xml = "<View android:tag=\"@string/x\" android:text=\"@string/x\"/>";
        let failures = inflate_with_resources(xml, &["android.widget.View".to_string()], &[]);
        assert_eq!(failures.len(), 1);
    }
}
