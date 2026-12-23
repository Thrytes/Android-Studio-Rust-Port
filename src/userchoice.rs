//! Choose Android device user: list profiles on a test device and scope a
//! package query to the chosen user.
//!
//! `dumpsys user` and `pm list users` mix two shapes: `UserInfo{0:Owner:c13}
//! running` and `user 10: Work profile`. The running/current marker matters
//! because the owner is not necessarily the active user, and `pm list
//! packages` only shows the selected user's packages unless `--user` names one
//! explicitly.

/// One device user profile.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct User {
    pub id: u32,
    pub name: String,
    pub current: bool,
}

/// Parse profile lines into users sorted by id.
///
/// The first profile is current unless a line is marked `running` or
/// `current`, in which case that profile wins: the device can be switched away
/// from the owner, so the marker is stronger evidence than position.
pub fn parse(text: &str) -> Vec<User> {
    let mut users: Vec<User> = Vec::new();
    for line in text.lines() {
        // adb output is CRLF-delimited and dumpsys indents its entries; trim
        // both so the shape checks below see a bare line.
        if let Some((id, name, marked)) = parse_line(line.trim()) {
            users.push(User {
                id,
                name,
                current: marked,
            });
        }
    }
    // Stable sort keeps file order for duplicate ids while ordering by id.
    users.sort_by_key(|user| user.id);
    // Exactly one current profile: a marked one, otherwise the first.
    let current = users.iter().position(|user| user.current).unwrap_or(0);
    for (index, user) in users.iter_mut().enumerate() {
        user.current = index == current;
    }
    users
}

/// Parse one profile line into `(id, display name, marked current)`.
fn parse_line(line: &str) -> Option<(u32, String, bool)> {
    let head = line.get(..9);
    if head.is_some_and(|head| head.eq_ignore_ascii_case("UserInfo{")) {
        // `UserInfo{0:Owner:c13} running`: id, name and flags sit inside the
        // braces; only the trailing words say whether the user is active.
        let rest = &line[9..];
        let (body, tail) = rest.split_once('}')?;
        let mut parts = body.split(':');
        let id = parts.next()?.trim().parse().ok()?;
        let name = parts.next().unwrap_or("").trim().to_string();
        return Some((id, name, is_marked(tail)));
    }
    // `user 10: Work profile`: id before the colon, display name after it.
    let rest = strip_user_prefix(line)?;
    let (id, name) = rest.split_once(':')?;
    Some((id.trim().parse().ok()?, name.trim().to_string(), false))
}

/// Strip a case-insensitive `user ` prefix, returning the remainder.
fn strip_user_prefix(line: &str) -> Option<&str> {
    let head = line.get(..5)?;
    head.eq_ignore_ascii_case("user ").then(|| &line[5..])
}

/// Whether the words after a `UserInfo{..}` block flag the active user.
fn is_marked(tail: &str) -> bool {
    tail.split_whitespace()
        .any(|word| word.eq_ignore_ascii_case("running") || word.eq_ignore_ascii_case("current"))
}

/// The profile marked current, if any.
pub fn current(users: &[User]) -> Option<&User> {
    users.iter().find(|user| user.current)
}

/// Make `id` the current user and clear every other profile.
///
/// An unknown id falls back to the existing current profile (or the first), so
/// a typo cannot silently leave the list without exactly one selection.
pub fn select(users: &[User], id: u32) -> Vec<User> {
    let chosen = if users.iter().any(|user| user.id == id) {
        id
    } else {
        users
            .iter()
            .find(|user| user.current)
            .or_else(|| users.first())
            .map(|user| user.id)
            .unwrap_or(id)
    };
    users
        .iter()
        .map(|user| User {
            id: user.id,
            name: user.name.clone(),
            current: user.id == chosen,
        })
        .collect()
}

/// Package listing command scoped to `user`'s installs.
pub fn package_query(user: &User) -> String {
    format!("adb shell pm list packages --user {}", user.id)
}

/// adb command listing user profiles on `serial`.
pub fn users_command(serial: &str) -> String {
    format!("adb -s {serial} shell pm list users")
}

/// Serial-scoped package listing command for `user`.
pub fn device_package_query(serial: &str, user: &User) -> String {
    format!("adb -s {serial} shell pm list packages --user {}", user.id)
}

/// Profile with `id`, if listed.
pub fn find(users: &[User], id: u32) -> Option<&User> {
    users.iter().find(|user| user.id == id)
}

/// Select `id` and return the scoped package query for it.
///
/// An unknown id keeps the existing current profile, so the query never
/// targets a user that is not on the device; with no profiles at all the
/// query stays unscoped.
pub fn scope_query(serial: &str, users: &[User], id: u32) -> (Vec<User>, String) {
    let selected = select(users, id);
    let query = match current(&selected) {
        Some(user) => device_package_query(serial, user),
        None => format!("adb -s {serial} shell pm list packages"),
    };
    (selected, query)
}

/// One-line overview, e.g. `2 user(s): 0 Owner (current), 10 Work profile`.
pub fn summary(users: &[User]) -> String {
    let mut text = format!("{} user(s):", users.len());
    for (index, user) in users.iter().enumerate() {
        // Entries are comma-separated; the heading already ends in a colon.
        if index > 0 {
            text.push(',');
        }
        text.push_str(&format!(" {} {}", user.id, user.name));
        if user.current {
            text.push_str(" (current)");
        }
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    const TWO_PROFILES: &str = "UserInfo{0:Owner:c13} running\nuser 10: Work profile\n";

    #[test]
    fn parses_owner_form() {
        let users = parse("UserInfo{0:Owner:c13} running\n");
        assert_eq!(
            users,
            vec![User {
                id: 0,
                name: "Owner".to_string(),
                current: true,
            }]
        );
    }

    #[test]
    fn parses_two_profiles_sorted_by_id() {
        let users = parse("user 10: Work profile\nUserInfo{0:Owner:c13} running\n");
        assert_eq!(users.len(), 2);
        assert_eq!(users[0].id, 0);
        assert_eq!(users[1].id, 10);
        assert_eq!(users[1].name, "Work profile");
    }

    #[test]
    fn first_profile_is_current_when_none_marked() {
        let users = parse("user 10: Work profile\nuser 0: Owner\n");
        assert!(users[0].current);
        assert!(!users[1].current);
        assert_eq!(current(&users).map(|user| user.id), Some(0));
    }

    #[test]
    fn running_marker_beats_position() {
        let users = parse("UserInfo{0:Owner:c13}\nUserInfo{10:Work profile:30} running\n");
        assert!(!users[0].current);
        assert!(users[1].current);
        assert_eq!(current(&users).map(|user| user.id), Some(10));
    }

    #[test]
    fn select_changes_current() {
        let users = parse(TWO_PROFILES);
        let switched = select(&users, 10);
        assert_eq!(switched.iter().filter(|user| user.current).count(), 1);
        assert!(!switched[0].current);
        assert!(switched[1].current);
    }

    #[test]
    fn select_unknown_id_keeps_one_current() {
        let users = parse(TWO_PROFILES);
        let kept = select(&users, 99);
        assert_eq!(kept.iter().filter(|user| user.current).count(), 1);
        assert!(kept[0].current);
    }

    #[test]
    fn builds_package_query_for_user() {
        let users = parse(TWO_PROFILES);
        assert_eq!(
            package_query(&users[1]),
            "adb shell pm list packages --user 10"
        );
    }

    #[test]
    fn summarizes_users() {
        let users = parse(TWO_PROFILES);
        assert_eq!(
            summary(&users),
            "2 user(s): 0 Owner (current), 10 Work profile"
        );
    }

    #[test]
    fn handles_empty_input() {
        assert!(parse("").is_empty());
        assert_eq!(current(&[]), None);
        assert!(select(&[], 0).is_empty());
        assert_eq!(summary(&[]), "0 user(s):");
        assert_eq!(find(&[], 0), None);
    }

    #[test]
    fn commands_name_the_device() {
        assert_eq!(
            users_command("emulator-5554"),
            "adb -s emulator-5554 shell pm list users"
        );
        let users = parse(TWO_PROFILES);
        assert_eq!(
            device_package_query("emulator-5554", &users[1]),
            "adb -s emulator-5554 shell pm list packages --user 10"
        );
    }

    #[test]
    fn find_matches_a_profile() {
        let users = parse(TWO_PROFILES);
        assert_eq!(
            find(&users, 10).map(|user| user.name.as_str()),
            Some("Work profile")
        );
        assert_eq!(find(&users, 99), None);
    }

    #[test]
    fn scope_query_selects_and_scopes() {
        let users = parse(TWO_PROFILES);
        let (selected, query) = scope_query("phone", &users, 10);
        assert_eq!(current(&selected).map(|user| user.id), Some(10));
        assert_eq!(query, "adb -s phone shell pm list packages --user 10");
        // An unknown id keeps the current profile instead of querying 99.
        let (kept, query) = scope_query("phone", &users, 99);
        assert_eq!(current(&kept).map(|user| user.id), Some(0));
        assert_eq!(query, "adb -s phone shell pm list packages --user 0");
        // No profiles: no --user flag is invented.
        let (_, query) = scope_query("phone", &[], 10);
        assert_eq!(query, "adb -s phone shell pm list packages");
    }
}
