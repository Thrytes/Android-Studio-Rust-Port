//! Network security configuration (res/xml/network_security_config.xml).
//!
//! Android resolves cleartext policy per host: an exact `<domain>` wins, then
//! the longest matching suffix, then the `<base-config>` default. This module
//! parses that document, resolves a host against it, and validates its shape.
//! It is pure text handling over the small XML subset the file uses, so no XML
//! crate is needed.

/// One `<domain>` entry with the policy inherited from its `<domain-config>`.
///
/// A config that lists several domains produces one entry per domain, all
/// sharing the same cleartext override and pin set. `pin_set` holds the
/// `expiration` attribute (empty when the attribute is absent) so a present
/// `<pin-set>` still counts as pinned.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DomainConfig {
    pub domain: String,
    pub cleartext: Option<bool>,
    pub pin_set: Option<String>,
}

/// Parse a network security config into the base cleartext default and the
/// per-domain entries, sorted by domain.
///
/// Only `<base-config>` and `<domain-config>` matter here; trust anchors and
/// certificates are ignored. An absent or non-boolean `cleartextTrafficPermitted`
/// stays `None` so callers can tell "not set" from "set to false".
pub fn parse(xml: &str) -> (Option<bool>, Vec<DomainConfig>) {
    let base = find_open(xml, "base-config")
        .map(|(start, end)| &xml[start..end])
        .and_then(|tag| attr(tag, "cleartextTrafficPermitted"))
        .and_then(|value| parse_bool(&value));

    let mut configs = Vec::new();
    for (open, body) in domain_configs(xml) {
        let cleartext =
            attr(&open, "cleartextTrafficPermitted").and_then(|value| parse_bool(&value));
        let pin_set = find_open(&body, "pin-set")
            .map(|(start, end)| &body[start..end])
            .map(|tag| attr(tag, "expiration").unwrap_or_default());
        for domain in domain_texts(&body) {
            configs.push(DomainConfig {
                domain,
                cleartext,
                pin_set: pin_set.clone(),
            });
        }
    }
    // Android matches the most specific entry, so a stable sorted list keeps
    // resolution deterministic even when the file lists domains out of order.
    configs.sort_by(|a, b| a.domain.cmp(&b.domain));
    (base, configs)
}

/// The policy that applies to `domain`: an exact entry first, otherwise the
/// longest suffix entry (`sub.example.com` matches `example.com`).
///
/// A suffix only counts when it ends at a label boundary, so `notexample.com`
/// does not match `example.com`.
pub fn domain_policy<'a>(configs: &'a [DomainConfig], domain: &str) -> Option<&'a DomainConfig> {
    if let Some(exact) = configs
        .iter()
        .find(|config| config.domain.eq_ignore_ascii_case(domain))
    {
        return Some(exact);
    }
    let host = domain.to_ascii_lowercase();
    configs
        .iter()
        .filter(|config| {
            let suffix = config.domain.to_ascii_lowercase();
            host.len() > suffix.len()
                && host.ends_with(&suffix)
                && host.as_bytes()[host.len() - suffix.len() - 1] == b'.'
        })
        .max_by_key(|config| config.domain.len())
}

/// Whether cleartext traffic is allowed for `domain`: the domain override
/// wins, then the base config, then the platform default (allowed).
pub fn cleartext_allowed(base: Option<bool>, configs: &[DomainConfig], domain: &str) -> bool {
    domain_policy(configs, domain)
        .and_then(|config| config.cleartext)
        .or(base)
        .unwrap_or(true)
}

/// Whether the document contains a `<debug-overrides>` block.
pub fn debug_overrides(xml: &str) -> bool {
    find_open(xml, "debug-overrides").is_some()
}

/// Check that the document's root is `<network-security-config>` and that every
/// tag is balanced and correctly nested.
///
/// This is a shape check, not a schema check: attributes and element names
/// below the root are not validated.
pub fn validate(xml: &str) -> Result<(), String> {
    let mut stack: Vec<String> = Vec::new();
    let mut root: Option<String> = None;
    let mut rest = xml;
    while let Some(lt) = rest.find('<') {
        rest = &rest[lt..];
        if rest.starts_with("<!--") {
            let end = rest.find("-->").ok_or("unterminated comment")?;
            rest = &rest[end + 3..];
            continue;
        }
        if rest.starts_with("<?") {
            let end = rest.find("?>").ok_or("unterminated XML declaration")?;
            rest = &rest[end + 2..];
            continue;
        }
        if rest.starts_with("<!") {
            let end = rest.find('>').ok_or("unterminated declaration")?;
            rest = &rest[end + 1..];
            continue;
        }
        let end = tag_end(rest).ok_or("unterminated tag")?;
        let inner = &rest[1..end];
        rest = &rest[end + 1..];
        if let Some(name) = inner.strip_prefix('/') {
            let name = name.trim();
            match stack.pop() {
                Some(open) if open == name => {}
                Some(open) => return Err(format!("</{name}> closes <{open}>")),
                None => return Err(format!("</{name}> has no opening tag")),
            }
        } else if inner.trim_end().ends_with('/') {
            // Self-closing tags carry no content, so they never enter the stack.
        } else {
            let name = inner.split_whitespace().next().unwrap_or("").to_string();
            if name.is_empty() {
                return Err("tag without a name".to_string());
            }
            if stack.is_empty() {
                if root.is_some() {
                    return Err("more than one root element".to_string());
                }
                root = Some(name.clone());
            }
            stack.push(name);
        }
    }
    if let Some(open) = stack.last() {
        return Err(format!("<{open}> is not closed"));
    }
    match root.as_deref() {
        Some("network-security-config") => Ok(()),
        Some(other) => Err(format!(
            "root is <{other}>, expected <network-security-config>"
        )),
        None => Err("no root element".to_string()),
    }
}

/// One-line count: how many domain entries and how many carry a pin set.
pub fn summary(xml: &str) -> String {
    let (_, configs) = parse(xml);
    let pinned = configs
        .iter()
        .filter(|config| config.pin_set.is_some())
        .count();
    format!("{} domain(s), {} pinned", configs.len(), pinned)
}

/// Read a boolean attribute value; anything else is treated as unset.
fn parse_bool(value: &str) -> Option<bool> {
    if value.eq_ignore_ascii_case("true") {
        Some(true)
    } else if value.eq_ignore_ascii_case("false") {
        Some(false)
    } else {
        None
    }
}

/// Value of `name="..."` inside an opening tag.
fn attr(tag: &str, name: &str) -> Option<String> {
    let bytes = tag.as_bytes();
    let mut from = 0;
    while let Some(rel) = tag[from..].find(name) {
        let at = from + rel;
        from = at + name.len();
        // Attribute names are whole words; do not match inside a longer name.
        if at > 0 && !bytes[at - 1].is_ascii_whitespace() {
            continue;
        }
        let mut rest = tag[from..].trim_start();
        if let Some(after) = rest.strip_prefix('=') {
            rest = after.trim_start();
            let quote = match rest.chars().next() {
                Some(quote @ ('"' | '\'')) => quote,
                _ => continue,
            };
            let value = &rest[1..];
            if let Some(end) = value.find(quote) {
                return Some(value[..end].to_string());
            }
        }
    }
    None
}

/// Byte range of the first opening `<name ...>` tag, `>` included.
///
/// The character after the name must be `>`, `/` or whitespace so `<domain`
/// does not match `<domain-config`.
fn find_open(xml: &str, name: &str) -> Option<(usize, usize)> {
    let needle = format!("<{name}");
    let mut from = 0;
    while let Some(rel) = xml[from..].find(&needle) {
        let start = from + rel;
        let after = start + needle.len();
        let next = xml[after..].chars().next();
        if matches!(next, Some(c) if c == '>' || c == '/' || c.is_whitespace()) {
            let end = after + tag_end(&xml[after..])?;
            return Some((start, end + 1));
        }
        from = after;
    }
    None
}

/// Index of the `>` that closes a tag, ignoring `>` inside quoted attributes.
fn tag_end(tag: &str) -> Option<usize> {
    let mut quote: Option<char> = None;
    for (index, c) in tag.char_indices() {
        match quote {
            Some(q) => {
                if c == q {
                    quote = None;
                }
            }
            None => match c {
                '"' | '\'' => quote = Some(c),
                '>' => return Some(index),
                _ => {}
            },
        }
    }
    None
}

/// Opening tag and body of every `<domain-config>` element.
fn domain_configs(xml: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut rest = xml;
    while let Some((start, end)) = find_open(rest, "domain-config") {
        let open = rest[start..end].to_string();
        let after = &rest[end..];
        if open.trim_end().ends_with("/>") {
            out.push((open, String::new()));
            rest = after;
            continue;
        }
        let close = "</domain-config>";
        let body_end = after.find(close).unwrap_or(after.len());
        out.push((open, after[..body_end].to_string()));
        rest = if body_end < after.len() {
            &after[body_end + close.len()..]
        } else {
            ""
        };
    }
    out
}

/// Text of every `<domain>` element inside a config body.
fn domain_texts(body: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = body;
    while let Some((_, end)) = find_open(rest, "domain") {
        let after = &rest[end..];
        let Some(close) = after.find("</domain>") else {
            break;
        };
        let text = after[..close].trim();
        if !text.is_empty() {
            out.push(text.to_string());
        }
        rest = &after[close + "</domain>".len()..];
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const XML: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<network-security-config>
    <base-config cleartextTrafficPermitted="false" />
    <domain-config cleartextTrafficPermitted="true">
        <domain includeSubdomains="true">example.com</domain>
        <pin-set expiration="2027-01-01">
            <pin digest="SHA-256">abc=</pin>
        </pin-set>
    </domain-config>
    <domain-config>
        <domain>secure.example.com</domain>
    </domain-config>
    <domain-config cleartextTrafficPermitted="false">
        <domain>api.example.org</domain>
    </domain-config>
    <debug-overrides>
        <trust-anchors>
            <certificates src="user" />
        </trust-anchors>
    </debug-overrides>
</network-security-config>"#;

    #[test]
    fn parses_base_and_domains() {
        let (base, configs) = parse(XML);
        assert_eq!(base, Some(false));
        assert_eq!(configs.len(), 3);
        // Sorted by domain, whatever the file order was.
        assert_eq!(configs[0].domain, "api.example.org");
        assert_eq!(configs[0].cleartext, Some(false));
        assert_eq!(configs[1].domain, "example.com");
        assert_eq!(configs[1].cleartext, Some(true));
        assert_eq!(configs[2].domain, "secure.example.com");
        assert_eq!(configs[2].cleartext, None);
    }

    #[test]
    fn parses_pin_set() {
        let (_, configs) = parse(XML);
        let example = configs
            .iter()
            .find(|config| config.domain == "example.com")
            .expect("example.com entry");
        assert_eq!(example.pin_set.as_deref(), Some("2027-01-01"));
        assert!(configs
            .iter()
            .filter(|config| config.domain != "example.com")
            .all(|config| config.pin_set.is_none()));
    }

    #[test]
    fn no_base_is_none() {
        let (base, configs) = parse(
            "<network-security-config><domain-config><domain>x.test</domain></domain-config></network-security-config>",
        );
        assert_eq!(base, None);
        assert_eq!(configs.len(), 1);
    }

    #[test]
    fn domain_exact_match() {
        let (_, configs) = parse(XML);
        let policy = domain_policy(&configs, "example.com").expect("exact entry");
        assert_eq!(policy.domain, "example.com");
        assert_eq!(policy.cleartext, Some(true));
    }

    #[test]
    fn domain_suffix_match() {
        let (_, configs) = parse(XML);
        let policy = domain_policy(&configs, "sub.example.com").expect("suffix entry");
        assert_eq!(policy.domain, "example.com");

        // The longest suffix wins over a shorter one.
        let configs = vec![
            DomainConfig {
                domain: "example.com".to_string(),
                cleartext: None,
                pin_set: None,
            },
            DomainConfig {
                domain: "sub.example.com".to_string(),
                cleartext: Some(false),
                pin_set: None,
            },
        ];
        let policy = domain_policy(&configs, "deep.sub.example.com").expect("longest suffix");
        assert_eq!(policy.domain, "sub.example.com");
    }

    #[test]
    fn no_policy_is_none() {
        let (_, configs) = parse(XML);
        assert!(domain_policy(&configs, "other.test").is_none());
        // A suffix must end at a label boundary.
        assert!(domain_policy(&configs, "notexample.com").is_none());
    }

    #[test]
    fn cleartext_override_wins() {
        let (base, configs) = parse(XML);
        assert_eq!(base, Some(false));
        assert!(cleartext_allowed(base, &configs, "example.com"));
    }

    #[test]
    fn cleartext_falls_back_to_base() {
        let (base, configs) = parse(XML);
        assert!(!cleartext_allowed(base, &configs, "unlisted.test"));
    }

    #[test]
    fn cleartext_defaults_to_allowed() {
        assert!(cleartext_allowed(None, &[], "unlisted.test"));
    }

    #[test]
    fn debug_overrides_present() {
        assert!(debug_overrides(XML));
    }

    #[test]
    fn debug_overrides_absent() {
        assert!(!debug_overrides(
            "<network-security-config><base-config /></network-security-config>"
        ));
    }

    #[test]
    fn validate_accepts_a_config() {
        assert!(validate(XML).is_ok());
    }

    #[test]
    fn validate_rejects_a_bad_root() {
        assert!(validate("<manifest></manifest>").is_err());
        assert!(
            validate("<network-security-config><base-config></network-security-config>").is_err()
        );
        assert!(validate("").is_err());
    }

    #[test]
    fn summary_counts_domains_and_pins() {
        assert_eq!(summary(XML), "3 domain(s), 1 pinned");
    }

    #[test]
    fn empty_xml() {
        let (base, configs) = parse("");
        assert_eq!(base, None);
        assert!(configs.is_empty());
        assert_eq!(summary(""), "0 domain(s), 0 pinned");
        assert!(!debug_overrides(""));
    }
}
