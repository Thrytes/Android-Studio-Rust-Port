//! Unified action registry.
//!
//! Menus, shortcuts and the command palette all need the same answer for an
//! action: is it registered, what does it do, is the shortcut free, and can it
//! run right now. Keeping that in one table avoids the three views drifting
//! apart. The module is deliberately standalone (std only, no crate modules)
//! so it can be compiled and tested on its own with `rustc --test`.

use std::collections::BTreeMap;
use std::sync::{Mutex, OnceLock};

/// One command that can appear in a menu, a keymap or the command palette.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Action {
    /// Stable kebab-case identifier, also searched by the palette.
    pub id: String,
    /// Human-readable name shown in menus and the palette.
    pub label: String,
    /// Group used for menu placement and the registry's display order.
    pub category: String,
    /// Optional keymap chord; compared after [`normalize_chord`].
    pub shortcut: Option<String>,
    /// Whether the action may run in the current context.
    pub enabled: bool,
    /// Explanation shown when `enabled` is false.
    pub disabled_reason: Option<String>,
}

/// All known actions, keyed by id through a linear scan.
///
/// The registry is small (hundreds of actions at most) and is rebuilt rarely,
/// so a `Vec` keeps registration order and avoids a second index that could
/// disagree with the actions themselves.
#[derive(Debug, Default)]
pub struct Registry {
    actions: Vec<Action>,
}

impl Registry {
    /// Create an empty registry.
    pub fn new() -> Registry {
        Registry {
            actions: Vec::new(),
        }
    }

    /// Add an action, rejecting an id that is already registered.
    ///
    /// Ids are the stable identity used by keymaps and the palette, so a
    /// duplicate is a programming error rather than a replacement.
    pub fn register(&mut self, action: Action) -> Result<(), String> {
        if self.actions.iter().any(|existing| existing.id == action.id) {
            return Err(format!("duplicate action id: {}", action.id));
        }
        self.actions.push(action);
        Ok(())
    }

    /// Look up one action by its stable id.
    pub fn get(&self, id: &str) -> Option<&Action> {
        self.actions.iter().find(|action| action.id == id)
    }

    /// Every action in display order: category first, then label.
    ///
    /// A fresh vector is returned because the registry keeps registration
    /// order internally; callers may sort or filter the result freely.
    pub fn all(&self) -> Vec<&Action> {
        let mut actions: Vec<&Action> = self.actions.iter().collect();
        actions.sort_by(|left, right| {
            left.category
                .cmp(&right.category)
                .then_with(|| left.label.cmp(&right.label))
        });
        actions
    }

    /// Every action bound to `chord`, in registration order.
    ///
    /// Both sides are normalized, so `ctrl+s`, `Ctrl+S` and `control+s` find
    /// the same bindings. Disabled actions are included: a chord can still be
    /// occupied even when its action cannot run right now.
    pub fn by_shortcut(&self, chord: &str) -> Vec<&Action> {
        let wanted = normalize_chord(chord);
        if wanted.is_empty() {
            return Vec::new();
        }
        self.actions
            .iter()
            .filter(|action| {
                action
                    .shortcut
                    .as_deref()
                    .is_some_and(|shortcut| normalize_chord(shortcut) == wanted)
            })
            .collect()
    }

    /// Chords bound to more than one action, sorted by chord.
    ///
    /// Each tuple holds the normalized chord and its action ids sorted
    /// alphabetically. Disabled actions still count: their shortcut remains
    /// ambiguous until the binding is changed or removed.
    pub fn shortcut_conflicts(&self) -> Vec<(String, Vec<String>)> {
        let mut by_chord: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for action in &self.actions {
            let Some(shortcut) = action.shortcut.as_deref() else {
                continue;
            };
            let chord = normalize_chord(shortcut);
            if chord.is_empty() {
                continue;
            }
            let ids = by_chord.entry(chord).or_default();
            if !ids.contains(&action.id) {
                ids.push(action.id.clone());
            }
        }

        by_chord
            .into_iter()
            .filter(|(_, ids)| ids.len() > 1)
            .map(|(chord, mut ids)| {
                ids.sort();
                (chord, ids)
            })
            .collect()
    }

    /// Actions whose label or id contains `query` as a subsequence.
    ///
    /// Matching is case-insensitive and returns registration order. Disabled
    /// actions are deliberately included; callers inspect `enabled` and
    /// `disabled_reason` to render them as unavailable instead of hiding them.
    /// An empty query matches every action.
    pub fn palette_matches(&self, query: &str) -> Vec<&Action> {
        let query = query.trim().to_lowercase();
        self.actions
            .iter()
            .filter(|action| {
                is_subsequence(&action.label.to_lowercase(), &query)
                    || is_subsequence(&action.id.to_lowercase(), &query)
            })
            .collect()
    }
}

/// Where one command invocation came from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Invocation {
    /// A key press, carrying the chord as normalized by [`normalize_chord`].
    Shortcut(String),
    /// A non-UI caller: the CLI, an MCP client or another headless caller.
    Headless,
}

/// Typed arguments one handler receives.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Command {
    /// Stable action id that was invoked.
    pub id: String,
    /// Free-form arguments after the command id.
    pub arguments: Vec<String>,
    /// Which entry point ran the command.
    pub invocation: Invocation,
}

/// Callback that runs one action.
pub type Handler = Box<dyn FnMut(&Command) -> Result<(), String>>;

/// The registry plus the handler that runs each action.
///
/// A shortcut and a headless caller both go through [`Self::dispatch`], so a
/// command behaves the same from the keymap, the command palette and the CLI.
#[derive(Default)]
pub struct Commands {
    registry: Registry,
    handlers: BTreeMap<String, Handler>,
}

impl Commands {
    /// Create an empty command registry.
    pub fn new() -> Commands {
        Commands {
            registry: Registry::new(),
            handlers: BTreeMap::new(),
        }
    }

    /// The action metadata registered so far.
    pub fn registry(&self) -> &Registry {
        &self.registry
    }

    /// Register an action. A duplicate id is rejected by [`Registry`].
    pub fn register(&mut self, action: Action) -> Result<(), String> {
        self.registry.register(action)
    }

    /// Attach the handler that runs `id`.
    ///
    /// The action must be registered first, and one action has exactly one
    /// handler: binding either an unknown id or an already bound one fails.
    pub fn bind(
        &mut self,
        id: &str,
        handler: impl FnMut(&Command) -> Result<(), String> + 'static,
    ) -> Result<(), String> {
        if self.registry.get(id).is_none() {
            return Err(format!("unknown action: {id}"));
        }
        if self.handlers.contains_key(id) {
            return Err(format!("duplicate handler: {id}"));
        }
        self.handlers.insert(id.to_string(), Box::new(handler));
        Ok(())
    }

    /// Registered actions that have no handler, sorted by id.
    ///
    /// These can be shown in a menu but cannot run yet; an empty result means
    /// every registered action is dispatchable.
    pub fn missing_handlers(&self) -> Vec<String> {
        let mut missing: Vec<String> = self
            .registry
            .all()
            .into_iter()
            .filter(|action| !self.handlers.contains_key(&action.id))
            .map(|action| action.id.clone())
            .collect();
        missing.sort();
        missing
    }

    /// Run one action by id.
    ///
    /// This is the single entry point behind both a shortcut and a headless
    /// caller. An unknown id, a disabled action and an action without a
    /// handler all fail instead of silently doing nothing.
    pub fn dispatch(
        &mut self,
        id: &str,
        arguments: &[&str],
        invocation: Invocation,
    ) -> Result<(), String> {
        let Some(action) = self.registry.get(id) else {
            return Err(format!("unknown action: {id}"));
        };
        if !action.enabled {
            return Err(action
                .disabled_reason
                .clone()
                .filter(|reason| !reason.is_empty())
                .unwrap_or_else(|| format!("{id} is disabled")));
        }
        let Some(handler) = self.handlers.get_mut(id) else {
            return Err(format!("no handler for {id}"));
        };
        handler(&Command {
            id: id.to_string(),
            arguments: arguments
                .iter()
                .map(|argument| argument.to_string())
                .collect(),
            invocation,
        })
    }

    /// Run every action bound to `chord` through [`Self::dispatch`].
    ///
    /// Returns one `(action id, result)` row per binding in registration
    /// order. An unbound chord returns an empty vector; a chord bound twice
    /// runs both actions and the results show which failed.
    pub fn dispatch_shortcut(
        &mut self,
        chord: &str,
        arguments: &[&str],
    ) -> Vec<(String, Result<(), String>)> {
        let normalized = normalize_chord(chord);
        let ids: Vec<String> = self
            .registry
            .by_shortcut(chord)
            .into_iter()
            .map(|action| action.id.clone())
            .collect();
        ids.into_iter()
            .map(|id| {
                let result =
                    self.dispatch(&id, arguments, Invocation::Shortcut(normalized.clone()));
                (id, result)
            })
            .collect()
    }
}

/// Canonicalize a chord to `Ctrl+Alt+Shift+Meta+Key` order.
///
/// Modifier aliases are folded together (`control`, `cmd`, `win`, `super`),
/// duplicates are dropped, and the final token is the key. A single ASCII
/// letter or a letter followed only by digits is uppercased (`f11` becomes
/// `F11`); longer key names keep their spelling. Unknown modifiers are ignored
/// so equivalent chords always compare byte-for-byte.
pub fn normalize_chord(chord: &str) -> String {
    let tokens: Vec<&str> = chord
        .split('+')
        .map(str::trim)
        .filter(|token| !token.is_empty())
        .collect();
    let Some((key, modifiers)) = tokens.split_last() else {
        return String::new();
    };

    let (mut ctrl, mut alt, mut shift, mut meta) = (false, false, false, false);
    for modifier in modifiers {
        match modifier.to_ascii_lowercase().as_str() {
            "ctrl" | "control" => ctrl = true,
            "alt" | "option" => alt = true,
            "shift" => shift = true,
            "meta" | "win" | "cmd" | "super" | "command" => meta = true,
            _ => {}
        }
    }

    let mut normalized = String::new();
    // Fixed order makes equivalent chords byte-identical.
    for (held, name) in [
        (ctrl, "Ctrl"),
        (alt, "Alt"),
        (shift, "Shift"),
        (meta, "Meta"),
    ] {
        if held {
            normalized.push_str(name);
            normalized.push('+');
        }
    }
    normalized.push_str(&normalize_key(key));
    normalized
}

/// Uppercase the key part of a chord when it is one letter or a function key.
fn normalize_key(key: &str) -> String {
    let mut chars = key.chars();
    let Some(first) = chars.next() else {
        return String::new();
    };
    let rest = chars.as_str();
    if first.is_ascii_alphabetic() && rest.chars().all(|ch| ch.is_ascii_digit()) {
        return format!("{}{}", first.to_ascii_uppercase(), rest);
    }
    key.to_string()
}

/// Report whether `query` appears in `haystack` in order, not necessarily
/// adjacently. Both sides are expected to be lowercase already.
fn is_subsequence(haystack: &str, query: &str) -> bool {
    let mut haystack = haystack.chars();
    query
        .chars()
        .all(|wanted| haystack.any(|candidate| candidate == wanted))
}

/// How an action should be presented: `"available"` or its disabled reason.
///
/// The API returns a `&'static str` while [`Action`] owns its reason, so
/// distinct reasons are interned once and reused for the life of the process.
/// That keeps the signature honest without making every call leak a new copy.
pub fn availability(action: &Action) -> &'static str {
    if action.enabled {
        return "available";
    }
    match action.disabled_reason.as_deref() {
        Some(reason) if !reason.is_empty() => intern_reason(reason),
        _ => "disabled",
    }
}

/// Intern a disabled reason so it can be returned as `&'static str`.
fn intern_reason(reason: &str) -> &'static str {
    static REASONS: OnceLock<Mutex<Vec<&'static str>>> = OnceLock::new();
    let reasons = REASONS.get_or_init(|| Mutex::new(Vec::new()));
    let mut reasons = reasons
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());

    for existing in reasons.iter().copied() {
        if existing == reason {
            return existing;
        }
    }

    let leaked: &'static str = Box::leak(reason.to_owned().into_boxed_str());
    reasons.push(leaked);
    leaked
}

#[cfg(test)]
mod tests {
    use super::*;

    fn action(id: &str, label: &str, category: &str, shortcut: Option<&str>) -> Action {
        Action {
            id: id.to_string(),
            label: label.to_string(),
            category: category.to_string(),
            shortcut: shortcut.map(str::to_string),
            enabled: true,
            disabled_reason: None,
        }
    }

    fn disabled(mut action: Action, reason: Option<&str>) -> Action {
        action.enabled = false;
        action.disabled_reason = reason.map(str::to_string);
        action
    }

    #[test]
    fn register_then_get() {
        let mut registry = Registry::new();
        assert!(registry.get("save").is_none());
        assert_eq!(
            registry.register(action("save", "Save", "File", Some("Ctrl+S"))),
            Ok(())
        );

        let saved = registry.get("save").expect("registered action is found");
        assert_eq!(saved.label, "Save");
        assert_eq!(saved.shortcut.as_deref(), Some("Ctrl+S"));
        assert!(registry.get("missing").is_none());
    }

    #[test]
    fn duplicate_id_is_rejected_and_first_action_wins() {
        let mut registry = Registry::new();
        registry
            .register(action("save", "Save", "File", Some("Ctrl+S")))
            .unwrap();

        let error = registry
            .register(action("save", "Save All", "File", Some("Ctrl+Shift+S")))
            .expect_err("duplicate id must fail");
        assert!(error.contains("save"));
        assert_eq!(registry.get("save").unwrap().label, "Save");
        assert_eq!(registry.all().len(), 1);
    }

    #[test]
    fn all_sorts_by_category_then_label() {
        let mut registry = Registry::new();
        registry
            .register(action("zeta", "Zeta", "Edit", None))
            .unwrap();
        registry
            .register(action("alpha", "Alpha", "File", None))
            .unwrap();
        registry
            .register(action("beta", "Beta", "Edit", None))
            .unwrap();

        let ids: Vec<&str> = registry
            .all()
            .iter()
            .map(|action| action.id.as_str())
            .collect();
        assert_eq!(ids, vec!["beta", "zeta", "alpha"]);
    }

    #[test]
    fn by_shortcut_normalizes_and_returns_every_match() {
        let mut registry = Registry::new();
        registry
            .register(action("save", "Save", "File", Some("Ctrl+S")))
            .unwrap();
        registry
            .register(action("save-all", "Save All", "File", Some("control+s")))
            .unwrap();
        registry
            .register(action("search", "Search", "Edit", Some("Ctrl+Shift+S")))
            .unwrap();

        let ids: Vec<&str> = registry
            .by_shortcut("ctrl+s")
            .iter()
            .map(|action| action.id.as_str())
            .collect();
        assert_eq!(ids, vec!["save", "save-all"]);
        assert_eq!(registry.by_shortcut("shift+control+s")[0].id, "search");
        assert!(registry.by_shortcut("Ctrl+Q").is_empty());
        assert!(registry.by_shortcut("").is_empty());
    }

    #[test]
    fn normalize_chord_uses_canonical_modifier_order() {
        assert_eq!(
            normalize_chord("meta+shift+alt+ctrl+k"),
            "Ctrl+Alt+Shift+Meta+K"
        );
        assert_eq!(normalize_chord("shift+control+f"), "Ctrl+Shift+F");
        assert_eq!(normalize_chord("Ctrl+W"), "Ctrl+W");
        assert_eq!(normalize_chord("ctrl+ctrl+s"), "Ctrl+S");
        assert_eq!(normalize_chord("f11"), "F11");
        assert_eq!(normalize_chord("cmd+option+p"), "Alt+Meta+P");
        assert_eq!(normalize_chord(""), "");
    }

    #[test]
    fn shortcut_conflicts_are_grouped_and_sorted() {
        let mut registry = Registry::new();
        registry
            .register(action("save", "Save", "File", Some("Ctrl+S")))
            .unwrap();
        registry
            .register(action("close", "Close", "File", Some("Ctrl+W")))
            .unwrap();
        registry
            .register(action("search", "Search", "Edit", Some("control+s")))
            .unwrap();

        assert_eq!(
            registry.shortcut_conflicts(),
            vec![(
                "Ctrl+S".to_string(),
                vec!["save".to_string(), "search".to_string()]
            )]
        );

        let mut free = Registry::new();
        free.register(action("save", "Save", "File", Some("Ctrl+S")))
            .unwrap();
        assert!(free.shortcut_conflicts().is_empty());
    }

    #[test]
    fn palette_matches_label_and_id_subsequences() {
        let mut registry = Registry::new();
        registry
            .register(action("save-file", "Save File", "File", None))
            .unwrap();
        registry
            .register(disabled(
                action("close-tab", "Close Tab", "File", None),
                Some("No editor"),
            ))
            .unwrap();
        registry
            .register(action("select-all", "Select All", "Edit", None))
            .unwrap();

        let by_label: Vec<&str> = registry
            .palette_matches("svf")
            .iter()
            .map(|action| action.id.as_str())
            .collect();
        assert_eq!(by_label, vec!["save-file"]);

        let by_id = registry.palette_matches("ctb");
        assert_eq!(by_id.len(), 1);
        assert_eq!(by_id[0].id, "close-tab");
        assert!(!by_id[0].enabled);
        assert_eq!(by_id[0].disabled_reason.as_deref(), Some("No editor"));

        assert_eq!(registry.palette_matches("SAVE")[0].id, "save-file");
        assert_eq!(registry.palette_matches("").len(), 3);
        assert!(registry.palette_matches("zz").is_empty());
    }

    #[test]
    fn availability_reports_available_or_reason() {
        let ready = action("save", "Save", "File", None);
        assert_eq!(availability(&ready), "available");

        let blocked = disabled(action("save", "Save", "File", None), Some("No editor"));
        assert_eq!(availability(&blocked), "No editor");

        let unexplained = disabled(action("save", "Save", "File", None), None);
        assert_eq!(availability(&unexplained), "disabled");
    }

    #[test]
    fn shortcut_and_headless_run_the_same_handler() {
        let seen = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let mut commands = Commands::new();
        commands
            .register(action("save", "Save", "File", Some("Ctrl+S")))
            .unwrap();
        let log = seen.clone();
        commands
            .bind("save", move |command| {
                log.borrow_mut().push(command.clone());
                Ok(())
            })
            .unwrap();

        commands
            .dispatch("save", &["a.kt"], Invocation::Headless)
            .unwrap();
        let rows = commands.dispatch_shortcut("ctrl+s", &[]);
        assert_eq!(rows, vec![("save".to_string(), Ok(()))]);
        assert!(commands.dispatch_shortcut("Ctrl+Q", &[]).is_empty());

        let log = seen.borrow();
        assert_eq!(log.len(), 2);
        assert_eq!(log[0].invocation, Invocation::Headless);
        assert_eq!(log[0].arguments, vec!["a.kt".to_string()]);
        assert_eq!(
            log[1].invocation,
            Invocation::Shortcut("Ctrl+S".to_string())
        );
        assert!(log[1].arguments.is_empty());
    }

    #[test]
    fn duplicate_and_unknown_handlers_are_rejected() {
        let mut commands = Commands::new();
        commands
            .register(action("save", "Save", "File", None))
            .unwrap();
        commands.bind("save", |_| Ok(())).unwrap();
        let error = commands.bind("save", |_| Ok(())).unwrap_err();
        assert!(error.contains("duplicate handler"), "{error}");
        let error = commands.bind("missing", |_| Ok(())).unwrap_err();
        assert!(error.contains("unknown action"), "{error}");
    }

    #[test]
    fn missing_handlers_are_reported_and_dispatch_fails() {
        let mut commands = Commands::new();
        commands
            .register(action("save", "Save", "File", None))
            .unwrap();
        commands
            .register(action("open", "Open", "File", None))
            .unwrap();
        commands.bind("open", |_| Ok(())).unwrap();
        assert_eq!(commands.missing_handlers(), vec!["save".to_string()]);
        let error = commands
            .dispatch("save", &[], Invocation::Headless)
            .unwrap_err();
        assert!(error.contains("no handler"), "{error}");
    }

    #[test]
    fn dispatch_refuses_unknown_and_disabled_actions() {
        let mut commands = Commands::new();
        commands
            .register(disabled(
                action("paste", "Paste", "Edit", None),
                Some("Clipboard is empty"),
            ))
            .unwrap();
        let ran = std::rc::Rc::new(std::cell::Cell::new(false));
        let flag = ran.clone();
        commands
            .bind("paste", move |_| {
                flag.set(true);
                Ok(())
            })
            .unwrap();

        let error = commands
            .dispatch("paste", &[], Invocation::Headless)
            .unwrap_err();
        assert_eq!(error, "Clipboard is empty");
        assert!(!ran.get(), "a disabled action must not run");
        let error = commands
            .dispatch("nope", &[], Invocation::Headless)
            .unwrap_err();
        assert!(error.contains("unknown action"), "{error}");
    }

    #[test]
    fn empty_registry_returns_empty_views() {
        let registry = Registry::new();
        assert!(registry.all().is_empty());
        assert!(registry.get("anything").is_none());
        assert!(registry.by_shortcut("Ctrl+S").is_empty());
        assert!(registry.shortcut_conflicts().is_empty());
        assert!(registry.palette_matches("").is_empty());
    }
}
