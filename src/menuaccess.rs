//! Windows menu access keys (parity item RS-777).
//!
//! Windows menus underline a letter in each label, written here as `&File` or
//! `Save &As`: Alt plus that letter invokes the item. This module parses menu
//! labels, matches a pressed key against their mnemonics, invokes the first
//! match in menu order, and reports that focus returns to the editor.

/// The mnemonic of a menu label: the character after `&`, lowercased.
///
/// A doubled `&&` is a literal ampersand, not an access key, so it is skipped.
/// `None` when the label has no access key, or when the `&` is the last
/// character so nothing follows it.
pub fn mnemonic(item: &str) -> Option<char> {
    let mut chars = item.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch != '&' {
            continue;
        }
        match chars.next() {
            // `&&` displays one ampersand; keep looking for a real mnemonic.
            Some('&') => continue,
            Some(next) => return Some(next.to_ascii_lowercase()),
            None => return None,
        }
    }
    None
}

/// The label as Windows displays it: `&&` becomes one `&`, an access-key `&`
/// disappears, and its letter stays as written (`&File` -> `File`).
pub fn display(item: &str) -> String {
    let mut shown = String::new();
    let mut chars = item.chars();
    while let Some(ch) = chars.next() {
        if ch != '&' {
            shown.push(ch);
            continue;
        }
        match chars.next() {
            Some('&') => shown.push('&'),
            Some(key) => shown.push(key),
            None => shown.push('&'),
        }
    }
    shown
}

/// Split menu text into items: one per line, trimmed, empty lines skipped.
pub fn parse_menu(text: &str) -> Vec<String> {
    text.lines()
        .map(str::trim)
        // Blank lines are layout, not menu entries.
        .filter(|line| !line.is_empty())
        .map(str::to_string)
        .collect()
}

/// Items whose mnemonic equals `key`, case-insensitively, sorted by label.
///
/// Sorting makes the result stable regardless of menu order, which matters
/// when two items share a mnemonic and the caller wants to show all of them.
pub fn match_key(items: &[String], key: char) -> Vec<String> {
    let key = key.to_ascii_lowercase();
    let mut matches: Vec<String> = items
        .iter()
        .filter(|item| mnemonic(item) == Some(key))
        .cloned()
        .collect();
    matches.sort();
    matches
}

/// Invoke the first item in menu order whose mnemonic equals `key`.
pub fn invoke(items: &[String], key: char) -> Option<String> {
    let key = key.to_ascii_lowercase();
    // Menu order decides between duplicates, matching how Windows activates
    // the first item carrying the access key.
    items
        .iter()
        .find(|item| mnemonic(item) == Some(key))
        .cloned()
}

/// What one Alt+key press did: the item, its displayed label and the focus
/// target afterwards.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Invocation {
    /// Menu item exactly as stored, including its `&` markers.
    pub item: String,
    /// Label as the UI shows it, without access-key markers.
    pub label: String,
    /// Where focus goes after the action.
    pub focus: &'static str,
}

/// Invoke the first matching item and report its label and the resulting
/// focus.
///
/// This is the one call a menu bar needs for an Alt+key press: no match leaves
/// the menu open (`None`) and a match always returns focus to the editor.
pub fn activate(items: &[String], key: char) -> Option<Invocation> {
    let item = invoke(items, key)?;
    Some(Invocation {
        label: display(&item),
        focus: focus_after(&item),
        item,
    })
}

/// Unique mnemonics in menu order, for rendering underlines.
///
/// Items without an access key and repeated letters are skipped, so a menu
/// bar can underline each key once.
pub fn menu_keys(items: &[String]) -> Vec<char> {
    let mut keys = Vec::new();
    for item in items {
        if let Some(key) = mnemonic(item) {
            if !keys.contains(&key) {
                keys.push(key);
            }
        }
    }
    keys
}

/// Where focus goes after a menu action: always back to the editor.
///
/// The action name is accepted so callers can pass whatever they invoked, but
/// it does not change the outcome; every menu command returns focus to the
/// editor.
pub fn focus_after(_action: &str) -> &'static str {
    "editor"
}

/// One-line overview such as `4 item(s): 3 with mnemonics`.
pub fn summary(items: &[String]) -> String {
    let with_mnemonics = items
        .iter()
        .filter(|item| mnemonic(item).is_some())
        .count();
    format!("{} item(s): {} with mnemonics", items.len(), with_mnemonics)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn items(labels: &[&str]) -> Vec<String> {
        labels.iter().map(|label| label.to_string()).collect()
    }

    #[test]
    fn mnemonic_reads_the_letter_after_ampersand() {
        assert_eq!(mnemonic("&File"), Some('f'));
        assert_eq!(mnemonic("Save &As"), Some('a'));
        // Case is folded so a label and a pressed key compare equal.
        assert_eq!(mnemonic("&EDIT"), Some('e'));
    }

    #[test]
    fn mnemonic_is_none_without_ampersand() {
        assert_eq!(mnemonic("File"), None);
        // A trailing `&` marks nothing, so there is no mnemonic.
        assert_eq!(mnemonic("File&"), None);
    }

    #[test]
    fn parse_menu_keeps_order_and_skips_blank_lines() {
        let text = " &File \n\n  &Edit\nSave &As  \n";
        assert_eq!(parse_menu(text), items(&["&File", "&Edit", "Save &As"]));
    }

    #[test]
    fn match_key_finds_one_item() {
        let menu = items(&["&File", "&Edit", "&View"]);
        assert_eq!(match_key(&menu, 'e'), items(&["&Edit"]));
    }

    #[test]
    fn match_key_finds_two_items_sorted() {
        let menu = items(&["&Save", "&Edit", "&Search"]);
        // Both `Save` and `Search` use `s`; the result is sorted by label.
        assert_eq!(match_key(&menu, 's'), items(&["&Save", "&Search"]));
    }

    #[test]
    fn match_key_returns_empty_on_no_match() {
        let menu = items(&["&File", "&Edit"]);
        assert!(match_key(&menu, 'z').is_empty());
    }

    #[test]
    fn invoke_returns_the_first_match_in_menu_order() {
        let menu = items(&["&Save", "&Search"]);
        assert_eq!(invoke(&menu, 's'), Some("&Save".to_string()));
        assert_eq!(invoke(&menu, 'z'), None);
    }

    #[test]
    fn focus_returns_to_the_editor() {
        assert_eq!(focus_after("save"), "editor");
        assert_eq!(focus_after("build"), "editor");
    }

    #[test]
    fn summary_counts_items_with_mnemonics() {
        let menu = items(&["&File", "&Edit", "&View", "Separator"]);
        assert_eq!(summary(&menu), "4 item(s): 3 with mnemonics");
    }

    #[test]
    fn empty_text_parses_to_an_empty_menu() {
        assert!(parse_menu("").is_empty());
        assert_eq!(summary(&[]), "0 item(s): 0 with mnemonics");
    }

    #[test]
    fn doubled_ampersand_is_a_literal_not_an_access_key() {
        // Windows shows `Save & Close`; only a single `&` marks a mnemonic.
        assert_eq!(mnemonic("Save && Close"), None);
        assert_eq!(mnemonic("Save && &Close"), Some('c'));
        assert_eq!(display("Save && Close"), "Save & Close");
        assert_eq!(display("&File"), "File");
        assert_eq!(display("Trailing&"), "Trailing&");
    }

    #[test]
    fn activate_reports_the_label_and_focus() {
        let menu = items(&["&File", "&Edit", "Save &As"]);
        let invocation = activate(&menu, 'a').unwrap();
        assert_eq!(invocation.item, "Save &As");
        assert_eq!(invocation.label, "Save As");
        assert_eq!(invocation.focus, "editor");
        assert_eq!(activate(&menu, 'z'), None);
    }

    #[test]
    fn menu_keys_are_unique_and_in_menu_order() {
        let menu = items(&["&Save", "&Search", "&Edit", "Separator", "&&Literal"]);
        assert_eq!(menu_keys(&menu), vec!['s', 'e']);
    }
}
