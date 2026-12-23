//! Emoji picker data and search.
//!
//! Android Studio ships an emoji picker in its editor. This module holds a
//! small curated table of common emoji and the name filter behind the
//! picker's search box.
//!
//! Names are stored lowercase so a query only has to be lowercased once, and
//! searching stays a plain substring check on ASCII names.

/// One emoji entry: the glyph to insert and a short searchable name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Emoji {
    /// The character(s) inserted into the editor.
    pub glyph: &'static str,
    /// Short lowercase name; the search matches against this.
    pub name: &'static str,
}

/// The curated picker table, in display order.
pub fn emojis() -> &'static [Emoji] {
    TABLE
}

/// Every emoji whose name contains `query`, case-insensitively.
///
/// An empty query returns the whole table: the picker shows everything until
/// the user types something.
pub fn matching(query: &str) -> Vec<&'static Emoji> {
    let needle = query.to_lowercase();
    TABLE
        .iter()
        .filter(|emoji| emoji.name.contains(&needle))
        .collect()
}

/// The table itself. A slice, not a fixed-size array, so adding an emoji is a
/// one-line change with no length to keep in sync.
static TABLE: &[Emoji] = &[
    Emoji {
        glyph: "😀",
        name: "grinning face",
    },
    Emoji {
        glyph: "😂",
        name: "face with tears of joy",
    },
    Emoji {
        glyph: "😍",
        name: "smiling face with heart eyes",
    },
    Emoji {
        glyph: "😎",
        name: "smiling face with sunglasses",
    },
    Emoji {
        glyph: "🤔",
        name: "thinking face",
    },
    Emoji {
        glyph: "😢",
        name: "crying face",
    },
    Emoji {
        glyph: "😡",
        name: "angry face",
    },
    Emoji {
        glyph: "😴",
        name: "sleeping face",
    },
    Emoji {
        glyph: "🤯",
        name: "exploding head",
    },
    Emoji {
        glyph: "🥳",
        name: "partying face",
    },
    Emoji {
        glyph: "👍",
        name: "thumbs up",
    },
    Emoji {
        glyph: "👎",
        name: "thumbs down",
    },
    Emoji {
        glyph: "👏",
        name: "clapping hands",
    },
    Emoji {
        glyph: "🙏",
        name: "folded hands",
    },
    Emoji {
        glyph: "💪",
        name: "flexed biceps",
    },
    Emoji {
        glyph: "👀",
        name: "eyes",
    },
    Emoji {
        glyph: "🧠",
        name: "brain",
    },
    Emoji {
        glyph: "❤️",
        name: "red heart",
    },
    Emoji {
        glyph: "💔",
        name: "broken heart",
    },
    Emoji {
        glyph: "🔥",
        name: "fire",
    },
    Emoji {
        glyph: "✨",
        name: "sparkles",
    },
    Emoji {
        glyph: "🎉",
        name: "party popper",
    },
    Emoji {
        glyph: "🚀",
        name: "rocket",
    },
    Emoji {
        glyph: "⭐",
        name: "star",
    },
    Emoji {
        glyph: "🌟",
        name: "glowing star",
    },
    Emoji {
        glyph: "☀️",
        name: "sun",
    },
    Emoji {
        glyph: "🌙",
        name: "crescent moon",
    },
    Emoji {
        glyph: "⚡",
        name: "lightning",
    },
    Emoji {
        glyph: "🌈",
        name: "rainbow",
    },
    Emoji {
        glyph: "☁️",
        name: "cloud",
    },
    Emoji {
        glyph: "❄️",
        name: "snowflake",
    },
    Emoji {
        glyph: "🐛",
        name: "bug",
    },
    Emoji {
        glyph: "🐝",
        name: "honeybee",
    },
    Emoji {
        glyph: "🐱",
        name: "cat face",
    },
    Emoji {
        glyph: "🐶",
        name: "dog face",
    },
    Emoji {
        glyph: "🦊",
        name: "fox",
    },
    Emoji {
        glyph: "🐸",
        name: "frog",
    },
    Emoji {
        glyph: "🐼",
        name: "panda",
    },
    Emoji {
        glyph: "🦄",
        name: "unicorn",
    },
    Emoji {
        glyph: "🍎",
        name: "red apple",
    },
    Emoji {
        glyph: "🍕",
        name: "pizza",
    },
    Emoji {
        glyph: "🍔",
        name: "hamburger",
    },
    Emoji {
        glyph: "🍩",
        name: "doughnut",
    },
    Emoji {
        glyph: "☕",
        name: "coffee",
    },
    Emoji {
        glyph: "🍺",
        name: "beer",
    },
    Emoji {
        glyph: "🍫",
        name: "chocolate bar",
    },
    Emoji {
        glyph: "🎂",
        name: "birthday cake",
    },
    Emoji {
        glyph: "📦",
        name: "package",
    },
    Emoji {
        glyph: "📌",
        name: "pushpin",
    },
    Emoji {
        glyph: "📎",
        name: "paperclip",
    },
    Emoji {
        glyph: "✏️",
        name: "pencil",
    },
    Emoji {
        glyph: "📝",
        name: "memo",
    },
    Emoji {
        glyph: "📚",
        name: "books",
    },
    Emoji {
        glyph: "💡",
        name: "light bulb",
    },
    Emoji {
        glyph: "🔧",
        name: "wrench",
    },
    Emoji {
        glyph: "🔨",
        name: "hammer",
    },
    Emoji {
        glyph: "⚙️",
        name: "gear",
    },
    Emoji {
        glyph: "🔒",
        name: "locked",
    },
    Emoji {
        glyph: "🔑",
        name: "key",
    },
    Emoji {
        glyph: "🛡️",
        name: "shield",
    },
    Emoji {
        glyph: "⚠️",
        name: "warning",
    },
    Emoji {
        glyph: "✅",
        name: "check mark",
    },
    Emoji {
        glyph: "❌",
        name: "cross mark",
    },
    Emoji {
        glyph: "❓",
        name: "question mark",
    },
    Emoji {
        glyph: "❗",
        name: "exclamation mark",
    },
    Emoji {
        glyph: "💯",
        name: "hundred points",
    },
    Emoji {
        glyph: "🆕",
        name: "new",
    },
    Emoji {
        glyph: "🔴",
        name: "red circle",
    },
    Emoji {
        glyph: "🟢",
        name: "green circle",
    },
    Emoji {
        glyph: "🔵",
        name: "blue circle",
    },
    Emoji {
        glyph: "💻",
        name: "laptop",
    },
    Emoji {
        glyph: "📱",
        name: "mobile phone",
    },
    Emoji {
        glyph: "🖥️",
        name: "desktop computer",
    },
    Emoji {
        glyph: "⌨️",
        name: "keyboard",
    },
    Emoji {
        glyph: "🧪",
        name: "test tube",
    },
    Emoji {
        glyph: "🏗️",
        name: "building construction",
    },
    Emoji {
        glyph: "🏁",
        name: "chequered flag",
    },
    Emoji {
        glyph: "🎯",
        name: "direct hit",
    },
    Emoji {
        glyph: "🎨",
        name: "artist palette",
    },
    Emoji {
        glyph: "🎵",
        name: "musical note",
    },
    Emoji {
        glyph: "📷",
        name: "camera",
    },
    Emoji {
        glyph: "🎮",
        name: "video game",
    },
    Emoji {
        glyph: "🏆",
        name: "trophy",
    },
    Emoji {
        glyph: "🥇",
        name: "first place medal",
    },
    Emoji {
        glyph: "👻",
        name: "ghost",
    },
    Emoji {
        glyph: "💀",
        name: "skull",
    },
    Emoji {
        glyph: "🤖",
        name: "robot",
    },
    Emoji {
        glyph: "👽",
        name: "alien",
    },
    Emoji {
        glyph: "🌍",
        name: "globe",
    },
    Emoji {
        glyph: "🗑️",
        name: "wastebasket",
    },
    Emoji {
        glyph: "💾",
        name: "floppy disk",
    },
    Emoji {
        glyph: "🖨️",
        name: "printer",
    },
];

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn table_is_not_empty_and_glyphs_are_unique() {
        let all = emojis();
        assert!(!all.is_empty());
        assert!(
            all.len() >= 60,
            "picker should offer a useful set, got {}",
            all.len()
        );
        let glyphs: HashSet<&str> = all.iter().map(|emoji| emoji.glyph).collect();
        assert_eq!(glyphs.len(), all.len(), "duplicate glyph in the table");
    }

    #[test]
    fn matching_rocket_finds_exactly_it() {
        let hits = matching("rocket");
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].name, "rocket");
        assert_eq!(hits[0].glyph, "🚀");
    }

    #[test]
    fn empty_query_returns_all() {
        let all: Vec<&Emoji> = emojis().iter().collect();
        assert_eq!(matching(""), all);
    }

    #[test]
    fn no_match_is_empty() {
        assert!(matching("no such emoji name").is_empty());
    }

    #[test]
    fn matching_is_case_insensitive() {
        assert_eq!(matching("ROCKET"), matching("rocket"));
        assert_eq!(matching("ThUmBs"), matching("thumbs"));
    }
}
