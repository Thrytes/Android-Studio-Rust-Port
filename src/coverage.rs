//! Code coverage results for the Coverage tool window, fed by JaCoCo XML.
//!
//! JaCoCo writes one report with `<class>` elements and `<counter>` children
//! for each metric. The view only needs LINE coverage, so the scan keeps the
//! direct LINE counter of every class and the report's own last top-level LINE
//! counter. A report can be read while a build is still writing it, so
//! malformed input is consumed as far as possible instead of being rejected
//! wholesale.

/// Covered and missed units for one coverage metric.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Counter {
    pub covered: u64,
    pub missed: u64,
}

/// LINE coverage for one class in the report.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClassCoverage {
    pub name: String,
    pub line: Counter,
}

/// The parts of a JaCoCo report the coverage view shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Report {
    pub classes: Vec<ClassCoverage>,
    pub line: Counter,
}

/// Parse JaCoCo XML into class coverage and the report-level LINE total.
///
/// Attribute order and quote style do not matter, and absent counters count as
/// zero. Only counters that are direct children of a class or of the report are
/// used: JaCoCo also nests method counters inside classes, and those must not
/// be mistaken for the class total.
pub fn parse_jacoco(xml: &str) -> Report {
    let mut report = Report {
        classes: Vec::new(),
        line: Counter::default(),
    };
    let mut stack: Vec<Frame<'_>> = Vec::new();
    let mut pos = 0;

    while pos < xml.len() {
        let Some(offset) = xml[pos..].find('<') else {
            break;
        };
        pos += offset;
        let rest = &xml[pos..];

        if rest.starts_with("<!--") {
            let Some(end) = rest.find("-->") else { break };
            pos += end + 3;
            continue;
        }
        if rest.starts_with("<![CDATA[") {
            let Some(end) = rest.find("]]>") else { break };
            pos += end + 3;
            continue;
        }
        if rest.starts_with("<?") {
            let Some(end) = rest.find("?>") else { break };
            pos += end + 2;
            continue;
        }
        if rest.starts_with("<!") {
            let Some(end) = find_doctype_end(rest) else { break };
            pos += end;
            continue;
        }

        let Some(end) = find_tag_end(rest) else { break };
        let raw = &rest[..end];
        pos += end;

        if let Some(body) = raw
            .strip_prefix("</")
            .and_then(|body| body.strip_suffix('>'))
        {
            close_tag(&mut stack, tag_name(body));
            continue;
        }

        let Some(body) = raw
            .strip_prefix('<')
            .and_then(|body| body.strip_suffix('>'))
        else {
            continue;
        };
        let self_closing = body.trim_end().ends_with('/');
        let content = if self_closing {
            body.trim_end().strip_suffix('/').unwrap_or(body)
        } else {
            body
        };
        let name = tag_name(content);
        if name.is_empty() {
            continue;
        }

        let kind = match name {
            "report" => Kind::Report,
            "class" => {
                let class = ClassCoverage {
                    name: attr_value(content, "name").unwrap_or("").to_string(),
                    line: Counter::default(),
                };
                let index = report.classes.len();
                report.classes.push(class);
                Kind::Class(index)
            }
            "counter" => {
                if attr_value(content, "type") == Some("LINE") {
                    let counter = counter_from(content);
                    match stack.last().map(|frame| frame.kind) {
                        Some(Kind::Class(index)) => {
                            if let Some(class) = report.classes.get_mut(index) {
                                class.line = counter;
                            }
                        }
                        Some(Kind::Report) => report.line = counter,
                        _ => {}
                    }
                }
                Kind::Other
            }
            _ => Kind::Other,
        };

        if !self_closing {
            stack.push(Frame { name, kind });
        }
    }

    report
}

/// Covered percentage, or exactly `0.0` when the counter saw nothing.
pub fn percent(counter: &Counter) -> f32 {
    // Widen before adding: two legal u64 counters can overflow u64.
    let total = u128::from(counter.covered) + u128::from(counter.missed);
    if total == 0 {
        return 0.0;
    }
    (u128::from(counter.covered) as f32 / total as f32) * 100.0
}

#[derive(Clone, Copy)]
enum Kind {
    Report,
    Class(usize),
    Other,
}

struct Frame<'a> {
    name: &'a str,
    kind: Kind,
}

/// Pop the matching element and anything left open inside it.
///
/// A mismatched closing tag is ignored, while a truncated document drops stale
/// inner frames so a later counter cannot attach to a class that already ended.
fn close_tag(stack: &mut Vec<Frame<'_>>, name: &str) {
    if let Some(index) = stack.iter().rposition(|frame| frame.name == name) {
        stack.truncate(index);
    }
}

/// Element name at the start of a tag body.
fn tag_name(body: &str) -> &str {
    let body = body.trim_start();
    let end = body
        .find(|c: char| c.is_whitespace() || c == '/')
        .unwrap_or(body.len());
    &body[..end]
}

/// Value of `wanted`, ignoring attribute order and quote style.
fn attr_value<'a>(tag: &'a str, wanted: &str) -> Option<&'a str> {
    let mut rest = tag.trim_start();
    // Skip the element name; it is not an attribute.
    let name_end = rest
        .find(|c: char| c.is_whitespace())
        .unwrap_or(rest.len());
    rest = &rest[name_end..];

    loop {
        rest = rest.trim_start();
        if rest.is_empty() {
            return None;
        }

        let eq = rest.find('=')?;
        let name = rest[..eq].trim();
        rest = rest[eq + 1..].trim_start();

        let value;
        match rest.chars().next() {
            Some(quote @ ('"' | '\'')) => {
                let after = &rest[quote.len_utf8()..];
                let end = after.find(quote)?;
                value = &after[..end];
                rest = &after[end + quote.len_utf8()..];
            }
            Some(_) => {
                let end = rest.find(char::is_whitespace).unwrap_or(rest.len());
                value = &rest[..end];
                rest = &rest[end..];
            }
            None => return None,
        }

        if name == wanted {
            return Some(value);
        }
    }
}

/// LINE counter attributes, with missing or invalid values defaulting to zero.
fn counter_from(tag: &str) -> Counter {
    Counter {
        covered: attr_value(tag, "covered")
            .map(parse_count)
            .unwrap_or(0),
        missed: attr_value(tag, "missed").map(parse_count).unwrap_or(0),
    }
}

fn parse_count(value: &str) -> u64 {
    value.trim().parse().unwrap_or(0)
}

/// Find the closing `>` of a tag, ignoring `>` inside quoted attributes.
fn find_tag_end(text: &str) -> Option<usize> {
    let bytes = text.as_bytes();
    let mut quote = None;

    for (index, &byte) in bytes.iter().enumerate().skip(1) {
        match quote {
            Some(q) if byte == q => quote = None,
            Some(_) => {}
            None => match byte {
                b'\'' | b'"' => quote = Some(byte),
                b'>' => return Some(index + 1),
                _ => {}
            },
        }
    }
    None
}

/// Find the end of `<!...>`, allowing a DOCTYPE internal subset to contain `>`.
fn find_doctype_end(text: &str) -> Option<usize> {
    let bytes = text.as_bytes();
    let mut quote = None;
    let mut brackets = 0usize;

    for (index, &byte) in bytes.iter().enumerate().skip(2) {
        match quote {
            Some(q) if byte == q => quote = None,
            Some(_) => {}
            None => match byte {
                b'\'' | b'"' => quote = Some(byte),
                b'[' => brackets += 1,
                b']' => brackets = brackets.saturating_sub(1),
                b'>' if brackets == 0 => return Some(index + 1),
                _ => {}
            },
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<!DOCTYPE report PUBLIC "-//JACOCO//DTD Report 1.1//EN" "report.dtd">
<report name="demo">
  <package name="com/example">
    <class name="com/example/Main" sourcefilename="Main.kt">
      <method name="run" desc="()V">
        <counter type="LINE" missed="1" covered="2"/>
      </method>
      <counter type="LINE" missed="3" covered="17"/>
      <counter type="BRANCH" missed="2" covered="4"/>
    </class>
    <class name="com/example/Util">
      <counter type="INSTRUCTION" missed="1" covered="1"/>
      <counter type="LINE" covered="5" missed="1"/>
    </class>
    <counter type="LINE" missed="4" covered="22"/>
  </package>
  <counter type="LINE" missed="6" covered="30"/>
  <counter type="BRANCH" missed="2" covered="4"/>
  <counter type="LINE" missed="7" covered="31"/>
</report>"#;

    #[test]
    fn reads_class_and_report_line_counters() {
        let report = parse_jacoco(SAMPLE);

        assert_eq!(report.classes.len(), 2);
        assert_eq!(report.classes[0].name, "com/example/Main");
        assert_eq!(
            report.classes[0].line,
            Counter {
                covered: 17,
                missed: 3
            }
        );
        assert_eq!(report.classes[1].name, "com/example/Util");
        assert_eq!(
            report.classes[1].line,
            Counter {
                covered: 5,
                missed: 1
            }
        );

        // The last top-level LINE counter wins, not the package or branch one.
        assert_eq!(
            report.line,
            Counter {
                covered: 31,
                missed: 7
            }
        );
    }

    #[test]
    fn attribute_order_and_quote_style_do_not_matter() {
        let xml = r#"<report>
            <class name='com/example/Single'>
                <counter missed='2' covered='8' type='LINE'/>
            </class>
            <class name="com/example/Reordered">
                <counter covered="1" type="LINE" missed="0"/>
            </class>
            <class name="com/example/Arrow>Name">
                <counter type="LINE" covered="3" missed="3"/>
            </class>
            <counter covered='30' type='LINE' missed='10'/>
        </report>"#;

        let report = parse_jacoco(xml);

        assert_eq!(report.classes.len(), 3);
        assert_eq!(
            report.classes[0].line,
            Counter {
                covered: 8,
                missed: 2
            }
        );
        assert_eq!(
            report.classes[1].line,
            Counter {
                covered: 1,
                missed: 0
            }
        );
        // A `>` inside a quoted attribute does not end the tag early.
        assert_eq!(report.classes[2].name, "com/example/Arrow>Name");
        assert_eq!(
            report.classes[2].line,
            Counter {
                covered: 3,
                missed: 3
            }
        );
        assert_eq!(
            report.line,
            Counter {
                covered: 30,
                missed: 10
            }
        );
    }

    #[test]
    fn missing_line_counters_are_zero() {
        let xml = r#"<report name="empty">
            <class name="OnlyBranch">
                <counter type="BRANCH" covered="2" missed="1"/>
            </class>
            <class name="EmptyClass"/>
        </report>"#;

        let report = parse_jacoco(xml);

        assert_eq!(report.classes.len(), 2);
        assert_eq!(report.classes[0].line, Counter::default());
        assert_eq!(report.classes[1].line, Counter::default());
        assert_eq!(report.line, Counter::default());
    }

    #[test]
    fn percent_is_covered_over_total() {
        assert_eq!(
            percent(&Counter {
                covered: 3,
                missed: 1
            }),
            75.0
        );
        assert_eq!(
            percent(&Counter {
                covered: 2,
                missed: 3
            }),
            40.0
        );
        assert_eq!(
            percent(&Counter {
                covered: 0,
                missed: 5
            }),
            0.0
        );
        assert_eq!(percent(&Counter::default()), 0.0);

        // Adding these as u64 would overflow in a checked build.
        let huge = Counter {
            covered: u64::MAX,
            missed: u64::MAX,
        };
        assert!((percent(&huge) - 50.0).abs() < 0.001);
    }

    #[test]
    fn malformed_input_does_not_panic() {
        let inputs = [
            "",
            "<report><class name=\"Broken\"><counter type=\"LINE\" covered=\"2\" missed=\"1\"",
            "not xml at all < > </ >",
            "<!-- <class name=\"Hidden\">",
            "<class name='X><counter type='LINE' covered='1' missed='1'/></class>",
            "<report><counter type=\"LINE\" covered=\"999999999999999999999\" missed=\"-1\"/></report>",
            "<class name=\"A><counter type=\"LINE\" covered=\"1\" missed=\"1\"/></class>",
            "<!DOCTYPE report [ <!ELEMENT report ANY> ]><report><class name='Ok'>",
        ];

        for input in inputs {
            // The contract is only that a partial report is returned, never a
            // panic; individual fields of malformed input are unspecified.
            let _ = parse_jacoco(input);
        }
    }
}
