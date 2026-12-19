//! Build Variants panel: switching the active variant per module (RS-082).
//!
//! Android Studio's Build Variants panel lists every Gradle module with its
//! available variants (`demoDebug`, `demoRelease`, `freeDebug`, ...) and keeps
//! one variant selected per module. The selection is what the rest of the IDE
//! follows: the Run action builds and installs that variant, the resource and
//! manifest views show its overlays, and the generated sources (`R`,
//! `BuildConfig`) belong to it.
//!
//! This module is the headless half of that panel. It owns:
//!
//! - the per-module variant list and selected variant,
//! - switching with validation, plus a history that can be undone,
//! - what a switch invalidates ([`Impact`]),
//! - what happens when a Gradle sync changes the variant list ([`Resync`]),
//! - a "switch every module to this build type" action ([`SyncReport`]),
//! - persistence of the selection as `module=variant` lines.
//!
//! It deliberately does **not** discover variants (Gradle sync does that),
//! synthesize variant names from flavor dimensions, resolve source-set
//! precedence, or decide whether an APK fits a device. Those live in the
//! sibling modules; this one only decides which variant is active and what
//! that choice costs.
//!
//! ## Persisted selection format
//!
//! ```text
//! # comments and blank lines are ignored
//! :app=demoDebug
//! :lib=release
//! ```
//!
//! - One `module=variant` pair per line; the module is the Gradle path.
//! - The first `=` separates the fields; spaces around either field are
//!   trimmed, so CRLF files work unchanged.
//! - Unknown modules, unknown variants and malformed lines are collected in
//!   an [`ApplyReport`] instead of failing the whole restore: a stale entry
//!   must never lose the rest of the selection.
//! - When the same module appears twice, the last line wins.
//!
//! Nothing in this module panics on malformed input: unknown names are
//! reported as [`SwitchError`] values and unparseable text is skipped.

use std::fmt;

/// One product-flavor component of a variant: the dimension it belongs to and
/// the flavor value chosen for it.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Flavor {
    /// Dimension name, for example `tier` or `market`.
    pub dimension: String,
    /// Chosen value inside that dimension, for example `demo` or `free`.
    pub value: String,
}

impl Flavor {
    /// A flavor component.
    pub fn new(dimension: impl Into<String>, value: impl Into<String>) -> Self {
        Flavor {
            dimension: dimension.into(),
            value: value.into(),
        }
    }
}

/// One selectable build variant of a module.
///
/// The name is the full Gradle variant name (`demoFreeDebug`); the build type
/// and flavor components are kept alongside it so a switch can tell what
/// actually changed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Variant {
    /// Full variant name as Gradle reports it.
    pub name: String,
    /// Build type component, for example `debug` or `release`.
    pub build_type: String,
    /// Product flavors in dimension order.
    pub flavors: Vec<Flavor>,
}

impl Variant {
    /// A variant with no product flavors.
    pub fn new(name: impl Into<String>, build_type: impl Into<String>) -> Self {
        Variant {
            name: name.into(),
            build_type: build_type.into(),
            flavors: Vec::new(),
        }
    }

    /// Add one product-flavor component.
    pub fn with_flavor(mut self, dimension: impl Into<String>, value: impl Into<String>) -> Self {
        self.flavors.push(Flavor::new(dimension, value));
        self
    }

    /// Value chosen for `dimension`, if the variant has that dimension.
    pub fn flavor(&self, dimension: &str) -> Option<&str> {
        self.flavors
            .iter()
            .find(|flavor| flavor.dimension == dimension)
            .map(|flavor| flavor.value.as_str())
    }

    /// Is this a debug variant?
    pub fn is_debug(&self) -> bool {
        self.build_type.eq_ignore_ascii_case("debug")
    }

    /// Is this a release variant?
    pub fn is_release(&self) -> bool {
        self.build_type.eq_ignore_ascii_case("release")
    }

    /// Flavor components as a sorted `(dimension, value)` list.
    ///
    /// Sorting makes the signature independent of declaration order, so two
    /// variants can be compared by which flavors they carry rather than by
    /// how they were built.
    pub fn flavor_signature(&self) -> Vec<(String, String)> {
        let mut signature: Vec<(String, String)> = self
            .flavors
            .iter()
            .map(|flavor| (flavor.dimension.clone(), flavor.value.clone()))
            .collect();
        signature.sort();
        signature
    }

    /// Do both variants choose the same value for every flavor dimension?
    pub fn same_flavors(&self, other: &Variant) -> bool {
        self.flavor_signature() == other.flavor_signature()
    }

    /// Display label for a dropdown or tooltip: `demoDebug (debug) · tier=demo`.
    pub fn label(&self) -> String {
        let mut label = format!("{} ({})", self.name, self.build_type);
        for flavor in &self.flavors {
            label.push_str(" · ");
            label.push_str(&flavor.dimension);
            label.push('=');
            label.push_str(&flavor.value);
        }
        label
    }
}

/// A selection change that was applied to the panel.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Switch {
    /// Module whose selection changed.
    pub module: String,
    /// Variant that was selected before, or `None` for a first selection.
    pub from: Option<String>,
    /// Variant that is selected now.
    pub to: String,
    /// Views that must be refreshed because of the change.
    pub impacts: Vec<Impact>,
}

impl Switch {
    /// Was this the first selection of the module?
    pub fn is_initial(&self) -> bool {
        self.from.is_none()
    }
}

/// What a variant switch invalidates.
///
/// The set is derived from what changed: a build-type change also affects the
/// build artifact and test configurations, a flavor change also affects the
/// resource overlays, and both affect everything that reads the active
/// variant.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Impact {
    /// Run configurations pinned to the old variant.
    RunConfigurations,
    /// The merged manifest.
    Manifest,
    /// The Android resource/package view.
    AndroidView,
    /// The variant-specific resource directories.
    Resources,
    /// Generated sources such as `R` and `BuildConfig`.
    GeneratedSources,
    /// Build outputs and APK paths.
    BuildOutput,
    /// Test configurations and test variants.
    TestConfigurations,
}

impl Impact {
    /// Every impact, in the order a summary would list them.
    pub const ALL: [Impact; 7] = [
        Impact::RunConfigurations,
        Impact::Manifest,
        Impact::AndroidView,
        Impact::Resources,
        Impact::GeneratedSources,
        Impact::BuildOutput,
        Impact::TestConfigurations,
    ];

    /// Short explanation for a tooltip.
    pub fn description(self) -> &'static str {
        match self {
            Impact::RunConfigurations => "run configurations pinned to the old variant",
            Impact::Manifest => "merged manifest",
            Impact::AndroidView => "Android resource and package view",
            Impact::Resources => "variant resource directories",
            Impact::GeneratedSources => "generated sources (BuildConfig, R)",
            Impact::BuildOutput => "build outputs and APK paths",
            Impact::TestConfigurations => "test configurations",
        }
    }
}

/// Compute what switching from `from` to `to` invalidates.
///
/// A first selection (`from` is `None`) invalidates everything. Afterwards a
/// build-type change additionally touches the artifact and tests, while a
/// flavor change additionally touches the resource overlays; both always
/// touch the views that read the active variant.
pub fn impacts(from: Option<&Variant>, to: &Variant) -> Vec<Impact> {
    let Some(from) = from else {
        return Impact::ALL.to_vec();
    };
    let build_type_changed = from.build_type != to.build_type;
    let flavors_changed = !from.same_flavors(to);

    Impact::ALL
        .iter()
        .copied()
        .filter(|impact| match impact {
            Impact::BuildOutput => build_type_changed || flavors_changed,
            Impact::TestConfigurations => build_type_changed,
            Impact::Manifest
            | Impact::AndroidView
            | Impact::Resources
            | Impact::GeneratedSources
            | Impact::RunConfigurations => build_type_changed || flavors_changed,
        })
        .collect()
}

/// Why a selection or panel operation was rejected.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SwitchError {
    /// No module with this Gradle path is in the panel.
    UnknownModule(String),
    /// The module exists but has no variant with this name.
    UnknownVariant {
        /// Module Gradle path.
        module: String,
        /// Variant name that was requested.
        variant: String,
    },
    /// A module with this path was added twice.
    DuplicateModule(String),
    /// The panel is empty, so there is no active module to select.
    NoActiveModule,
}

impl fmt::Display for SwitchError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SwitchError::UnknownModule(module) => write!(formatter, "unknown module `{module}`"),
            SwitchError::UnknownVariant { module, variant } => {
                write!(formatter, "module `{module}` has no variant `{variant}`")
            }
            SwitchError::DuplicateModule(module) => {
                write!(formatter, "module `{module}` is already in the panel")
            }
            SwitchError::NoActiveModule => write!(formatter, "the panel has no active module"),
        }
    }
}

impl std::error::Error for SwitchError {}

/// Result of feeding a module's new variant list (after a Gradle sync) into
/// the panel.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Resync {
    /// Module that was updated.
    pub module: String,
    /// Variant selected before the sync.
    pub previous: Option<String>,
    /// Variant selected after the sync.
    pub selected: Option<String>,
    /// The previously selected variant no longer exists.
    pub lost: bool,
}

impl Resync {
    /// Did the sync drop the variant the user had selected?
    pub fn lost_selection(&self) -> bool {
        self.lost
    }
}

/// Result of switching every module to one build type.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SyncReport {
    /// Build type that was requested.
    pub requested: String,
    /// Modules whose selection changed.
    pub switched: Vec<Switch>,
    /// Modules that already were on the requested build type.
    pub unchanged: Vec<String>,
    /// Modules that offer no matching variant.
    pub skipped: Vec<String>,
}

impl SyncReport {
    /// Number of modules whose selection changed.
    pub fn switched_count(&self) -> usize {
        self.switched.len()
    }
}

/// Result of restoring a persisted selection.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ApplyReport {
    /// Switches that were applied, in file order.
    pub applied: Vec<Switch>,
    /// Lines naming a module that is not in the panel.
    pub unknown_modules: Vec<String>,
    /// `(module, variant)` pairs the module does not offer.
    pub unknown_variants: Vec<(String, String)>,
    /// 1-based line numbers that were not `module=variant`.
    pub malformed_lines: Vec<usize>,
}

impl ApplyReport {
    /// Did every line apply without a problem?
    pub fn is_clean(&self) -> bool {
        self.unknown_modules.is_empty()
            && self.unknown_variants.is_empty()
            && self.malformed_lines.is_empty()
    }
}

/// Counts over the panel's current selection.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PanelSummary {
    /// Modules in the panel.
    pub modules: usize,
    /// Modules with a selected variant.
    pub selected: usize,
    /// Modules without a selected variant (empty variant list).
    pub unselected: usize,
    /// Selected variants whose build type is `debug`.
    pub debug: usize,
    /// Selected variants whose build type is `release`.
    pub release: usize,
    /// Selected variants with any other build type.
    pub other: usize,
}

/// One module's variants and selection.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModuleEntry {
    module: String,
    variants: Vec<Variant>,
    selected_index: Option<usize>,
}

impl ModuleEntry {
    /// A module entry that selects its default variant.
    pub fn new(module: impl Into<String>, variants: Vec<Variant>) -> Self {
        let mut entry = ModuleEntry {
            module: module.into(),
            variants,
            selected_index: None,
        };
        entry.selected_index = entry.default_index();
        entry
    }

    /// Gradle path of the module.
    pub fn module(&self) -> &str {
        &self.module
    }

    /// Available variants in the order Gradle reported them.
    pub fn variants(&self) -> &[Variant] {
        &self.variants
    }

    /// Variant with this name, if present.
    pub fn variant(&self, name: &str) -> Option<&Variant> {
        self.variants.iter().find(|variant| variant.name == name)
    }

    /// Currently selected variant.
    pub fn selected(&self) -> Option<&Variant> {
        self.selected_index
            .and_then(|index| self.variants.get(index))
    }

    /// Name of the currently selected variant.
    pub fn selected_name(&self) -> Option<&str> {
        self.selected().map(|variant| variant.name.as_str())
    }

    /// Index the panel would select by default: the first debug variant, or
    /// the first variant when there is no debug one.
    pub fn default_index(&self) -> Option<usize> {
        if self.variants.is_empty() {
            return None;
        }
        self.variants
            .iter()
            .position(Variant::is_debug)
            .or(Some(0))
    }

    /// Select a variant by name.
    ///
    /// Returns `Ok(None)` when the variant was already selected, and a
    /// [`Switch`] describing the change otherwise.
    pub fn select(&mut self, name: &str) -> Result<Option<Switch>, SwitchError> {
        let Some(index) = self
            .variants
            .iter()
            .position(|variant| variant.name == name)
        else {
            return Err(SwitchError::UnknownVariant {
                module: self.module.clone(),
                variant: name.to_string(),
            });
        };
        if self.selected_index == Some(index) {
            return Ok(None);
        }
        let from = self.selected().cloned();
        self.selected_index = Some(index);
        let to = self.variants[index].clone();
        let impacts = impacts(from.as_ref(), &to);
        Ok(Some(Switch {
            module: self.module.clone(),
            from: from.map(|variant| variant.name),
            to: to.name,
            impacts,
        }))
    }

    /// Replace the variant list, keeping the selection when it still exists.
    ///
    /// This is what a Gradle sync does to the panel. A selection that
    /// disappeared falls back to the default and is reported in
    /// [`Resync::lost`].
    pub fn set_variants(&mut self, variants: Vec<Variant>) -> Resync {
        let previous = self.selected_name().map(str::to_string);
        self.variants = variants;
        self.selected_index = None;
        let mut lost = false;
        match &previous {
            Some(name) => match self.variants.iter().position(|variant| &variant.name == name) {
                Some(index) => self.selected_index = Some(index),
                None => {
                    lost = true;
                    self.selected_index = self.default_index();
                }
            },
            None => self.selected_index = self.default_index(),
        }
        Resync {
            module: self.module.clone(),
            previous,
            selected: self.selected_name().map(str::to_string),
            lost,
        }
    }
}

/// The Build Variants panel: every module's variants and selection.
#[derive(Clone, Debug)]
pub struct VariantPanel {
    entries: Vec<ModuleEntry>,
    active: usize,
    history: Vec<Switch>,
    history_limit: usize,
}

impl Default for VariantPanel {
    fn default() -> Self {
        Self::new()
    }
}

impl VariantPanel {
    /// Default number of switches remembered for undo.
    pub const DEFAULT_HISTORY_LIMIT: usize = 50;

    /// An empty panel.
    pub fn new() -> Self {
        VariantPanel {
            entries: Vec::new(),
            active: 0,
            history: Vec::new(),
            history_limit: Self::DEFAULT_HISTORY_LIMIT,
        }
    }

    /// Number of modules in the panel.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Is the panel empty?
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Add a module and select its default variant.
    ///
    /// Adding the same Gradle path twice is an error: the panel keys
    /// everything by module path.
    pub fn add_module(
        &mut self,
        module: impl Into<String>,
        variants: Vec<Variant>,
    ) -> Result<(), SwitchError> {
        let module = module.into();
        if self.index_of(&module).is_some() {
            return Err(SwitchError::DuplicateModule(module));
        }
        self.entries.push(ModuleEntry::new(module, variants));
        Ok(())
    }

    /// Remove a module and return it.
    pub fn remove_module(&mut self, module: &str) -> Option<ModuleEntry> {
        let index = self.index_of(module)?;
        let entry = self.entries.remove(index);
        if index < self.active {
            self.active -= 1;
        }
        if self.active >= self.entries.len() {
            self.active = self.entries.len().saturating_sub(1);
        }
        Some(entry)
    }

    /// One module entry.
    pub fn entry(&self, module: &str) -> Option<&ModuleEntry> {
        self.index_of(module).map(|index| &self.entries[index])
    }

    /// Module paths in panel order.
    pub fn module_names(&self) -> Vec<&str> {
        self.entries
            .iter()
            .map(|entry| entry.module.as_str())
            .collect()
    }

    /// Variants of one module.
    pub fn variants(&self, module: &str) -> Option<&[Variant]> {
        self.entry(module).map(ModuleEntry::variants)
    }

    /// Selected variant of one module.
    pub fn selected(&self, module: &str) -> Option<&Variant> {
        self.entry(module).and_then(ModuleEntry::selected)
    }

    /// `(module, variant)` for every module that has a selection.
    pub fn selected_variants(&self) -> Vec<(&str, &str)> {
        self.entries
            .iter()
            .filter_map(|entry| Some((entry.module.as_str(), entry.selected_name()?)))
            .collect()
    }

    /// Module the panel's detail view is showing.
    pub fn active_module(&self) -> Option<&str> {
        self.entries
            .get(self.active)
            .map(|entry| entry.module.as_str())
    }

    /// Focus a module in the panel.
    pub fn set_active_module(&mut self, module: &str) -> Result<(), SwitchError> {
        let index = self
            .index_of(module)
            .ok_or_else(|| SwitchError::UnknownModule(module.to_string()))?;
        self.active = index;
        Ok(())
    }

    /// Select a variant of a module and remember the switch.
    pub fn select(
        &mut self,
        module: &str,
        variant: &str,
    ) -> Result<Option<Switch>, SwitchError> {
        let index = self
            .index_of(module)
            .ok_or_else(|| SwitchError::UnknownModule(module.to_string()))?;
        let outcome = self.entries[index].select(variant);
        if let Ok(Some(switch)) = &outcome {
            self.record(switch.clone());
        }
        outcome
    }

    /// Select a variant of the active module.
    pub fn select_active(&mut self, variant: &str) -> Result<Option<Switch>, SwitchError> {
        let module = self
            .active_module()
            .ok_or(SwitchError::NoActiveModule)?
            .to_string();
        self.select(&module, variant)
    }

    /// Switch every module to `build_type`, keeping each module's flavors.
    ///
    /// A module with no flavor-preserving counterpart is skipped, never
    /// silently switched to an unrelated variant. Modules already on the
    /// requested build type are reported as unchanged.
    pub fn sync_build_type(&mut self, build_type: &str) -> SyncReport {
        let mut report = SyncReport {
            requested: build_type.to_string(),
            switched: Vec::new(),
            unchanged: Vec::new(),
            skipped: Vec::new(),
        };
        for index in 0..self.entries.len() {
            let module = self.entries[index].module.clone();
            let entry = &self.entries[index];
            if entry
                .selected()
                .map(|variant| variant.build_type.eq_ignore_ascii_case(build_type))
                .unwrap_or(false)
            {
                report.unchanged.push(module);
                continue;
            }
            let target = match entry.selected() {
                Some(current) => entry
                    .variants
                    .iter()
                    .find(|variant| {
                        variant.build_type.eq_ignore_ascii_case(build_type)
                            && variant.same_flavors(current)
                    })
                    .map(|variant| variant.name.clone()),
                None => entry
                    .variants
                    .iter()
                    .find(|variant| variant.build_type.eq_ignore_ascii_case(build_type))
                    .map(|variant| variant.name.clone()),
            };
            match target {
                Some(name) => {
                    let outcome = self.entries[index].select(&name);
                    if let Ok(Some(switch)) = outcome {
                        report.switched.push(switch.clone());
                        self.record(switch);
                    }
                }
                None => report.skipped.push(module),
            }
        }
        report
    }

    /// Apply a module's new variant list after a Gradle sync.
    pub fn resync(
        &mut self,
        module: &str,
        variants: Vec<Variant>,
    ) -> Result<Resync, SwitchError> {
        let index = self
            .index_of(module)
            .ok_or_else(|| SwitchError::UnknownModule(module.to_string()))?;
        Ok(self.entries[index].set_variants(variants))
    }

    /// Switches remembered for undo, oldest first.
    pub fn history(&self) -> &[Switch] {
        &self.history
    }

    /// How many switches are remembered.
    pub fn history_limit(&self) -> usize {
        self.history_limit
    }

    /// Bound the undo history; a limit of `0` disables undo.
    pub fn set_history_limit(&mut self, limit: usize) {
        self.history_limit = limit;
        if self.history.len() > limit {
            let excess = self.history.len() - limit;
            self.history.drain(..excess);
        }
    }

    /// Undo the most recent switch.
    ///
    /// Returns the restored record, or `None` when there is nothing to undo
    /// or the previous variant no longer exists (a sync removed it). A record
    /// that cannot be restored is discarded.
    pub fn undo(&mut self) -> Option<Switch> {
        let switch = self.history.pop()?;
        let index = self.index_of(&switch.module)?;
        match &switch.from {
            Some(from) => {
                let entry = &mut self.entries[index];
                let position = entry
                    .variants
                    .iter()
                    .position(|variant| &variant.name == from)?;
                entry.selected_index = Some(position);
            }
            None => self.entries[index].selected_index = None,
        }
        Some(switch)
    }

    /// Render the selection in the persisted `module=variant` format, sorted
    /// by module for a stable file.
    pub fn render_selection(&self) -> String {
        let mut rows = self.selected_variants();
        rows.sort_by(|left, right| left.0.cmp(right.0));
        let mut text = String::new();
        for (module, variant) in rows {
            text.push_str(module);
            text.push('=');
            text.push_str(variant);
            text.push('\n');
        }
        text
    }

    /// Restore a persisted selection.
    ///
    /// Bad lines are collected in the report instead of aborting the restore;
    /// the panel is left unchanged for the lines that failed.
    pub fn apply_selection(&mut self, text: &str) -> ApplyReport {
        let mut report = ApplyReport::default();
        for (line_index, raw) in text.lines().enumerate() {
            let line = raw.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let Some((module, variant)) = line.split_once('=') else {
                report.malformed_lines.push(line_index + 1);
                continue;
            };
            let module = module.trim();
            let variant = variant.trim();
            if module.is_empty() || variant.is_empty() {
                report.malformed_lines.push(line_index + 1);
                continue;
            }
            let Some(index) = self.index_of(module) else {
                report.unknown_modules.push(module.to_string());
                continue;
            };
            let outcome = self.entries[index].select(variant);
            match outcome {
                Ok(Some(switch)) => {
                    self.record(switch.clone());
                    report.applied.push(switch);
                }
                Ok(None) => {}
                Err(_) => report
                    .unknown_variants
                    .push((module.to_string(), variant.to_string())),
            }
        }
        report
    }

    /// Counts over the current selection.
    pub fn summary(&self) -> PanelSummary {
        let mut summary = PanelSummary {
            modules: self.entries.len(),
            ..PanelSummary::default()
        };
        for entry in &self.entries {
            match entry.selected() {
                Some(variant) => {
                    summary.selected += 1;
                    if variant.is_debug() {
                        summary.debug += 1;
                    } else if variant.is_release() {
                        summary.release += 1;
                    } else {
                        summary.other += 1;
                    }
                }
                None => summary.unselected += 1,
            }
        }
        summary
    }

    fn index_of(&self, module: &str) -> Option<usize> {
        self.entries.iter().position(|entry| entry.module == module)
    }

    fn record(&mut self, switch: Switch) {
        if self.history_limit == 0 {
            return;
        }
        self.history.push(switch);
        while self.history.len() > self.history_limit {
            self.history.remove(0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plain(name: &str, build_type: &str) -> Variant {
        Variant::new(name, build_type)
    }

    fn flavored(name: &str, build_type: &str, dimension: &str, value: &str) -> Variant {
        Variant::new(name, build_type).with_flavor(dimension, value)
    }

    fn app_variants() -> Vec<Variant> {
        vec![
            flavored("demoDebug", "debug", "tier", "demo"),
            flavored("demoRelease", "release", "tier", "demo"),
            flavored("freeDebug", "debug", "tier", "free"),
            flavored("freeRelease", "release", "tier", "free"),
        ]
    }

    fn panel() -> VariantPanel {
        let mut panel = VariantPanel::new();
        panel.add_module(":app", app_variants()).unwrap();
        panel
            .add_module(":lib", vec![plain("debug", "debug"), plain("release", "release")])
            .unwrap();
        panel
    }

    #[test]
    fn default_selection_prefers_debug() {
        let mut panel = VariantPanel::new();
        panel
            .add_module(
                ":app",
                vec![plain("demoRelease", "release"), plain("demoDebug", "debug")],
            )
            .unwrap();
        assert_eq!(panel.selected(":app").unwrap().name, "demoDebug");
    }

    #[test]
    fn default_selection_falls_back_to_first() {
        let mut panel = VariantPanel::new();
        panel
            .add_module(":app", vec![plain("benchmark", "benchmark"), plain("release", "release")])
            .unwrap();
        assert_eq!(panel.selected(":app").unwrap().name, "benchmark");
    }

    #[test]
    fn empty_variant_list_has_no_selection() {
        let mut panel = VariantPanel::new();
        panel.add_module(":empty", Vec::new()).unwrap();
        assert!(panel.selected(":empty").is_none());
        assert_eq!(panel.summary().unselected, 1);
    }

    #[test]
    fn adding_duplicate_module_is_an_error() {
        let mut panel = panel();
        let error = panel.add_module(":app", app_variants()).unwrap_err();
        assert_eq!(error, SwitchError::DuplicateModule(":app".to_string()));
    }

    #[test]
    fn select_returns_switch_with_impacts() {
        let mut panel = panel();
        let switch = panel.select(":app", "demoRelease").unwrap().unwrap();
        assert_eq!(switch.module, ":app");
        assert_eq!(switch.from.as_deref(), Some("demoDebug"));
        assert_eq!(switch.to, "demoRelease");
        assert!(!switch.is_initial());
        assert!(switch.impacts.contains(&Impact::BuildOutput));
        assert!(switch.impacts.contains(&Impact::Resources));
        assert_eq!(panel.selected(":app").unwrap().name, "demoRelease");
    }

    #[test]
    fn selecting_current_variant_is_a_no_op() {
        let mut panel = panel();
        assert!(panel.select(":app", "demoDebug").unwrap().is_none());
        assert!(panel.history().is_empty());
    }

    #[test]
    fn select_unknown_variant_errors() {
        let mut panel = panel();
        let error = panel.select(":app", "nope").unwrap_err();
        assert_eq!(
            error,
            SwitchError::UnknownVariant {
                module: ":app".to_string(),
                variant: "nope".to_string()
            }
        );
    }

    #[test]
    fn select_unknown_module_errors() {
        let mut panel = panel();
        let error = panel.select(":missing", "debug").unwrap_err();
        assert_eq!(error, SwitchError::UnknownModule(":missing".to_string()));
    }

    #[test]
    fn switch_records_history() {
        let mut panel = panel();
        panel.select(":app", "demoRelease").unwrap();
        assert_eq!(panel.history().len(), 1);
        assert_eq!(panel.history()[0].to, "demoRelease");
    }

    #[test]
    fn active_module_can_be_changed() {
        let mut panel = panel();
        assert_eq!(panel.active_module(), Some(":app"));
        panel.set_active_module(":lib").unwrap();
        assert_eq!(panel.active_module(), Some(":lib"));
    }

    #[test]
    fn active_module_unknown_errors() {
        let mut panel = panel();
        assert_eq!(
            panel.set_active_module(":missing").unwrap_err(),
            SwitchError::UnknownModule(":missing".to_string())
        );
    }

    #[test]
    fn select_active_needs_a_module() {
        let mut panel = VariantPanel::new();
        assert_eq!(
            panel.select_active("debug").unwrap_err(),
            SwitchError::NoActiveModule
        );
    }

    #[test]
    fn remove_module_keeps_active_valid() {
        let mut panel = panel();
        panel.set_active_module(":lib").unwrap();
        assert!(panel.remove_module(":app").is_some());
        assert_eq!(panel.active_module(), Some(":lib"));
        assert!(panel.remove_module(":app").is_none());
        panel.remove_module(":lib");
        assert_eq!(panel.active_module(), None);
        assert!(panel.is_empty());
    }

    #[test]
    fn initial_selection_impacts_everything() {
        let variant = plain("debug", "debug");
        assert_eq!(impacts(None, &variant), Impact::ALL.to_vec());
    }

    #[test]
    fn build_type_change_targets_artifacts_and_tests() {
        let debug = flavored("demoDebug", "debug", "tier", "demo");
        let release = flavored("demoRelease", "release", "tier", "demo");
        let impacts = impacts(Some(&debug), &release);
        assert!(impacts.contains(&Impact::TestConfigurations));
        assert!(impacts.contains(&Impact::BuildOutput));
        assert!(impacts.contains(&Impact::Resources));
    }

    #[test]
    fn flavor_change_targets_resources() {
        let demo = flavored("demoDebug", "debug", "tier", "demo");
        let free = flavored("freeDebug", "debug", "tier", "free");
        let impacts = impacts(Some(&demo), &free);
        assert!(impacts.contains(&Impact::Resources));
        assert!(!impacts.contains(&Impact::TestConfigurations));
    }

    #[test]
    fn resync_keeps_selection() {
        let mut panel = panel();
        panel.select(":app", "freeRelease").unwrap();
        let report = panel
            .resync(":app", vec![flavored("freeRelease", "release", "tier", "free")])
            .unwrap();
        assert!(!report.lost);
        assert_eq!(report.previous.as_deref(), Some("freeRelease"));
        assert_eq!(report.selected.as_deref(), Some("freeRelease"));
    }

    #[test]
    fn resync_falls_back_when_variant_disappears() {
        let mut panel = panel();
        panel.select(":app", "freeRelease").unwrap();
        let report = panel
            .resync(":app", vec![plain("demoDebug", "debug")])
            .unwrap();
        assert!(report.lost_selection());
        assert_eq!(report.previous.as_deref(), Some("freeRelease"));
        assert_eq!(report.selected.as_deref(), Some("demoDebug"));
    }

    #[test]
    fn resync_to_empty_clears_selection() {
        let mut panel = panel();
        let report = panel.resync(":app", Vec::new()).unwrap();
        assert!(report.lost);
        assert!(report.selected.is_none());
        assert!(panel.selected(":app").is_none());
    }

    #[test]
    fn resync_unknown_module_errors() {
        let mut panel = panel();
        assert_eq!(
            panel.resync(":missing", Vec::new()).unwrap_err(),
            SwitchError::UnknownModule(":missing".to_string())
        );
    }

    #[test]
    fn sync_build_type_switches_counterparts() {
        let mut panel = panel();
        let report = panel.sync_build_type("release");
        assert_eq!(report.switched_count(), 2);
        assert_eq!(panel.selected(":app").unwrap().name, "demoRelease");
        assert_eq!(panel.selected(":lib").unwrap().name, "release");
    }

    #[test]
    fn sync_build_type_keeps_flavors() {
        let mut panel = VariantPanel::new();
        panel
            .add_module(
                ":app",
                vec![
                    flavored("freeDebug", "debug", "tier", "free"),
                    flavored("demoRelease", "release", "tier", "demo"),
                    flavored("freeRelease", "release", "tier", "free"),
                ],
            )
            .unwrap();
        panel.select(":app", "freeDebug").unwrap();
        panel.sync_build_type("release");
        assert_eq!(panel.selected(":app").unwrap().name, "freeRelease");
    }

    #[test]
    fn sync_build_type_skips_modules_without_counterpart() {
        let mut panel = VariantPanel::new();
        panel
            .add_module(":lib", vec![plain("debug", "debug")])
            .unwrap();
        let report = panel.sync_build_type("release");
        assert!(report.switched.is_empty());
        assert_eq!(report.skipped, vec![":lib".to_string()]);
    }

    #[test]
    fn sync_build_type_reports_unchanged() {
        let mut panel = panel();
        let report = panel.sync_build_type("debug");
        assert!(report.switched.is_empty());
        assert_eq!(report.unchanged, vec![":app".to_string(), ":lib".to_string()]);
    }

    #[test]
    fn undo_restores_previous_variant() {
        let mut panel = panel();
        panel.select(":app", "demoRelease").unwrap();
        let undone = panel.undo().unwrap();
        assert_eq!(undone.from.as_deref(), Some("demoDebug"));
        assert_eq!(panel.selected(":app").unwrap().name, "demoDebug");
        assert!(panel.history().is_empty());
    }

    #[test]
    fn undo_with_empty_history() {
        let mut panel = panel();
        assert!(panel.undo().is_none());
    }

    #[test]
    fn undo_discards_when_variant_is_gone() {
        let mut panel = panel();
        panel.select(":app", "demoRelease").unwrap();
        panel
            .resync(":app", vec![plain("benchmark", "benchmark")])
            .unwrap();
        assert!(panel.undo().is_none());
        assert_eq!(panel.selected(":app").unwrap().name, "benchmark");
    }

    #[test]
    fn history_is_bounded() {
        let mut panel = panel();
        panel.set_history_limit(2);
        panel.select(":app", "demoRelease").unwrap();
        panel.select(":app", "freeDebug").unwrap();
        panel.select(":app", "freeRelease").unwrap();
        assert_eq!(panel.history().len(), 2);
        assert_eq!(panel.history()[0].to, "freeDebug");
        assert_eq!(panel.history()[1].to, "freeRelease");
    }

    #[test]
    fn zero_history_limit_disables_undo() {
        let mut panel = panel();
        panel.set_history_limit(0);
        panel.select(":app", "demoRelease").unwrap();
        assert!(panel.history().is_empty());
        assert!(panel.undo().is_none());
    }

    #[test]
    fn summary_counts_modules_and_build_types() {
        let mut panel = panel();
        panel.select(":lib", "release").unwrap();
        let summary = panel.summary();
        assert_eq!(summary.modules, 2);
        assert_eq!(summary.selected, 2);
        assert_eq!(summary.unselected, 0);
        assert_eq!(summary.debug, 1);
        assert_eq!(summary.release, 1);
        assert_eq!(summary.other, 0);
    }

    #[test]
    fn render_selection_is_sorted() {
        let mut panel = VariantPanel::new();
        panel
            .add_module(":zeta", vec![plain("debug", "debug")])
            .unwrap();
        panel
            .add_module(":alpha", vec![plain("release", "release")])
            .unwrap();
        assert_eq!(
            panel.render_selection(),
            ":alpha=release\n:zeta=debug\n"
        );
    }

    #[test]
    fn apply_selection_parses_lines() {
        let mut panel = panel();
        let report = panel.apply_selection(":app=demoRelease\n:lib=release");
        assert!(report.is_clean());
        assert_eq!(report.applied.len(), 2);
        assert_eq!(panel.selected(":app").unwrap().name, "demoRelease");
        assert_eq!(panel.selected(":lib").unwrap().name, "release");
    }

    #[test]
    fn apply_selection_reports_unknowns() {
        let mut panel = panel();
        let report = panel.apply_selection(":missing=debug\n:app=nope");
        assert_eq!(report.unknown_modules, vec![":missing".to_string()]);
        assert_eq!(
            report.unknown_variants,
            vec![(":app".to_string(), "nope".to_string())]
        );
        assert_eq!(panel.selected(":app").unwrap().name, "demoDebug");
    }

    #[test]
    fn apply_selection_reports_malformed_lines() {
        let mut panel = panel();
        let report = panel.apply_selection("not a pair\n=\n:app=\n");
        assert_eq!(report.malformed_lines, vec![1, 2, 3]);
        assert!(report.applied.is_empty());
    }

    #[test]
    fn apply_selection_ignores_comments_and_crlf() {
        let mut panel = panel();
        let report = panel.apply_selection("# saved\r\n\r\n  :app=demoRelease  \r\n");
        assert!(report.is_clean());
        assert_eq!(panel.selected(":app").unwrap().name, "demoRelease");
    }

    #[test]
    fn apply_selection_last_duplicate_wins() {
        let mut panel = panel();
        let report = panel.apply_selection(":app=demoRelease\n:app=freeDebug\n");
        assert_eq!(report.applied.len(), 2);
        assert_eq!(panel.selected(":app").unwrap().name, "freeDebug");
    }

    #[test]
    fn render_apply_round_trip() {
        let panel = panel();
        let text = panel.render_selection();
        let mut restored = VariantPanel::new();
        restored.add_module(":app", app_variants()).unwrap();
        restored
            .add_module(":lib", vec![plain("debug", "debug"), plain("release", "release")])
            .unwrap();
        let report = restored.apply_selection(&text);
        assert!(report.is_clean());
        assert_eq!(restored.selected_variants(), panel.selected_variants());
    }

    #[test]
    fn flavor_lookup() {
        let variant = flavored("demoDebug", "debug", "tier", "demo");
        assert_eq!(variant.flavor("tier"), Some("demo"));
        assert_eq!(variant.flavor("market"), None);
    }

    #[test]
    fn debug_and_release_flags_are_case_insensitive() {
        assert!(plain("x", "Debug").is_debug());
        assert!(plain("x", "RELEASE").is_release());
        assert!(!plain("x", "benchmark").is_debug());
        assert!(!plain("x", "benchmark").is_release());
    }

    #[test]
    fn label_lists_flavors() {
        let variant = flavored("demoDebug", "debug", "tier", "demo");
        assert_eq!(variant.label(), "demoDebug (debug) · tier=demo");
    }

    #[test]
    fn variant_signature_compares_flavors() {
        let left = Variant::new("a", "debug")
            .with_flavor("tier", "demo")
            .with_flavor("market", "eu");
        let right = Variant::new("b", "release")
            .with_flavor("market", "eu")
            .with_flavor("tier", "demo");
        assert!(left.same_flavors(&right));
        assert_eq!(
            left.flavor_signature(),
            vec![
                ("market".to_string(), "eu".to_string()),
                ("tier".to_string(), "demo".to_string())
            ]
        );
    }

    #[test]
    fn switch_error_display() {
        assert_eq!(
            SwitchError::UnknownModule(":app".to_string()).to_string(),
            "unknown module `:app`"
        );
        assert_eq!(
            SwitchError::UnknownVariant {
                module: ":app".to_string(),
                variant: "nope".to_string()
            }
            .to_string(),
            "module `:app` has no variant `nope`"
        );
        assert_eq!(
            SwitchError::DuplicateModule(":app".to_string()).to_string(),
            "module `:app` is already in the panel"
        );
        assert_eq!(
            SwitchError::NoActiveModule.to_string(),
            "the panel has no active module"
        );
    }

    #[test]
    fn weird_input_never_panics() {
        let mut panel = VariantPanel::new();
        panel
            .add_module("模块 🦀", vec![plain("调试", "debug")])
            .unwrap();
        let report = panel.apply_selection(
            "模块 🦀=调试\n=\n===\n:app=\n#\n\n:app==x\n🦀=🦀\n",
        );
        assert_eq!(report.malformed_lines, vec![2, 3, 4]);
        assert_eq!(
            report.unknown_modules,
            vec![":app".to_string(), "🦀".to_string()]
        );
        assert_eq!(
            report.unknown_variants,
            Vec::<(String, String)>::new()
        );
        assert_eq!(panel.selected("模块 🦀").unwrap().name, "调试");
        // Empty names are just ordinary strings in the model.
        let variant = plain("", "");
        assert!(!variant.is_debug());
        assert_eq!(variant.label(), " ()");
        assert_eq!(variant.flavor(""), None);
    }

    #[test]
    fn module_entry_set_variants_reports_resync() {
        let mut entry = ModuleEntry::new(":app", app_variants());
        let report = entry.set_variants(vec![plain("benchmark", "benchmark")]);
        assert!(report.lost);
        assert_eq!(report.selected.as_deref(), Some("benchmark"));
        assert_eq!(entry.selected_name(), Some("benchmark"));
    }

    #[test]
    fn panel_default_is_empty() {
        let panel = VariantPanel::default();
        assert!(panel.is_empty());
        assert_eq!(panel.len(), 0);
        assert_eq!(panel.active_module(), None);
        assert_eq!(panel.history_limit(), VariantPanel::DEFAULT_HISTORY_LIMIT);
    }
}
