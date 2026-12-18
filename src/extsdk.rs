//! Extension SDK: manifests, permissions, lifecycle and the host registry.
//!
//! An extension declares what it is and what it needs in a [`Manifest`], and
//! the [`Host`] enforces the rest:
//!
//! - the declared [`ApiVersion`] must be compatible with [`HOST_API`],
//! - every [`Permission`] it uses must be granted to it explicitly,
//! - a plugin moves through [`Lifecycle`] states and a crash is contained in
//!   `Failed`, never taking the host or another plugin down.
//!
//! This is the SDK model, not a runtime. Everything is std only and free of
//! crate references, so the file can be compiled and tested on its own as a
//! crate root: `rustc --edition 2021 --test src\extsdk.rs`.

use std::collections::BTreeMap;

/// API version of the extension protocol, `major.minor`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct ApiVersion {
    pub major: u32,
    pub minor: u32,
}

/// The API version this host implements.
pub const HOST_API: ApiVersion = ApiVersion { major: 1, minor: 0 };

impl ApiVersion {
    pub const fn new(major: u32, minor: u32) -> Self {
        Self { major, minor }
    }

    /// Whether an extension built for `self` can run on `host`.
    ///
    /// The major version must match exactly and the extension must not need a
    /// newer minor than the host provides. A newer host stays compatible.
    pub fn compatible_with(&self, host: ApiVersion) -> bool {
        self.major == host.major && self.minor <= host.minor
    }

    /// Parse `major.minor`; anything else (including `1.2.3`) is rejected.
    pub fn parse(text: &str) -> Option<Self> {
        let text = text.trim();
        let (major, minor) = text.split_once('.')?;
        if minor.contains('.') {
            return None;
        }
        let digits = |part: &str| {
            !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit())
        };
        if !digits(major) || !digits(minor) {
            return None;
        }
        Some(Self {
            major: major.parse().ok()?,
            minor: minor.parse().ok()?,
        })
    }
}

impl std::fmt::Display for ApiVersion {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}.{}", self.major, self.minor)
    }
}

/// A capability an extension can request.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Permission {
    WorkspaceRead,
    WorkspaceWrite,
    ProcessRun,
    DeviceAccess,
    Network,
}

impl Permission {
    pub const ALL: [Permission; 5] = [
        Permission::WorkspaceRead,
        Permission::WorkspaceWrite,
        Permission::ProcessRun,
        Permission::DeviceAccess,
        Permission::Network,
    ];

    /// Short label for the permission list in the UI.
    pub fn label(self) -> &'static str {
        match self {
            Permission::WorkspaceRead => "Workspace read",
            Permission::WorkspaceWrite => "Workspace write",
            Permission::ProcessRun => "Process run",
            Permission::DeviceAccess => "Device access",
            Permission::Network => "Network",
        }
    }

    /// Whether this permission is covered by `grants`.
    ///
    /// Grants are explicit: writing the workspace implies reading it, but
    /// running a process, touching a device or opening the network is never
    /// implied by read access (or by anything else).
    pub fn granted_by(&self, grants: &[Permission]) -> bool {
        if grants.contains(self) {
            return true;
        }
        matches!(self, Permission::WorkspaceRead)
            && grants.contains(&Permission::WorkspaceWrite)
    }
}

/// Why a manifest cannot be installed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ManifestError {
    EmptyId,
    EmptyName,
    EmptyVersion,
    EmptyEntry,
    /// The extension needs an API the host does not implement.
    IncompatibleApi { wanted: ApiVersion, host: ApiVersion },
    /// The same permission is listed twice.
    DuplicatePermission(Permission),
    /// A plugin with this id is already installed (from [`Host::install`]).
    DuplicateId(String),
}

impl std::fmt::Display for ManifestError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ManifestError::EmptyId => write!(f, "the extension id is empty"),
            ManifestError::EmptyName => write!(f, "the extension name is empty"),
            ManifestError::EmptyVersion => write!(f, "the extension version is empty"),
            ManifestError::EmptyEntry => write!(f, "the extension entry point is empty"),
            ManifestError::IncompatibleApi { wanted, host } => write!(
                f,
                "the extension needs API {wanted}, this host implements {host}"
            ),
            ManifestError::DuplicatePermission(permission) => {
                write!(f, "permission {} is listed twice", permission.label())
            }
            ManifestError::DuplicateId(id) => write!(f, "extension {id} is already installed"),
        }
    }
}

impl std::error::Error for ManifestError {}

/// What an extension declares about itself.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Manifest {
    pub id: String,
    pub name: String,
    pub version: String,
    pub api: ApiVersion,
    pub permissions: Vec<Permission>,
    /// Entry point, e.g. a class or module name.
    pub entry: String,
}

impl Manifest {
    /// Check the identity fields, the host compatibility and the permission
    /// list. Duplicate ids are a host concern and are reported by
    /// [`Host::install`].
    pub fn validate(&self) -> Result<(), ManifestError> {
        if self.id.trim().is_empty() {
            return Err(ManifestError::EmptyId);
        }
        if self.name.trim().is_empty() {
            return Err(ManifestError::EmptyName);
        }
        if self.version.trim().is_empty() {
            return Err(ManifestError::EmptyVersion);
        }
        if self.entry.trim().is_empty() {
            return Err(ManifestError::EmptyEntry);
        }
        if !self.api.compatible_with(HOST_API) {
            return Err(ManifestError::IncompatibleApi {
                wanted: self.api,
                host: HOST_API,
            });
        }
        for (index, permission) in self.permissions.iter().enumerate() {
            if self.permissions[..index].contains(permission) {
                return Err(ManifestError::DuplicatePermission(*permission));
            }
        }
        Ok(())
    }
}

/// State of one installed extension.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Lifecycle {
    Installed,
    Enabled,
    Running,
    /// A crash was recorded; the message is kept for the user.
    Failed(String),
    Disabled,
}

impl Lifecycle {
    /// Short label for the plugin list.
    pub fn label(&self) -> &str {
        match self {
            Lifecycle::Installed => "Installed",
            Lifecycle::Enabled => "Enabled",
            Lifecycle::Running => "Running",
            Lifecycle::Failed(_) => "Failed",
            Lifecycle::Disabled => "Disabled",
        }
    }
}

/// Why a lifecycle transition was refused.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PluginError {
    UnknownPlugin(String),
    /// The plugin is running; stop it first.
    Running,
    /// Starting needs the plugin to be enabled.
    NotEnabled,
    /// Stopping needs the plugin to be running.
    NotRunning,
    /// Restarting needs the plugin to be failed.
    NotFailed,
    /// The manifest asks for a permission the host did not grant.
    MissingPermission(Permission),
}

impl std::fmt::Display for PluginError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            PluginError::UnknownPlugin(id) => write!(f, "unknown extension {id}"),
            PluginError::Running => write!(f, "the extension is running; stop it first"),
            PluginError::NotEnabled => write!(f, "the extension is not enabled"),
            PluginError::NotRunning => write!(f, "the extension is not running"),
            PluginError::NotFailed => write!(f, "the extension has not failed"),
            PluginError::MissingPermission(permission) => {
                write!(f, "permission {} is not granted", permission.label())
            }
        }
    }
}

impl std::error::Error for PluginError {}

/// One installed extension and its state.
#[derive(Clone, Debug)]
pub struct Plugin {
    pub manifest: Manifest,
    pub state: Lifecycle,
}

impl Plugin {
    pub fn new(manifest: Manifest) -> Self {
        Self {
            manifest,
            state: Lifecycle::Installed,
        }
    }

    /// Move to `Enabled`. Idempotent when already enabled; a running plugin
    /// must be stopped first.
    pub fn enable(&mut self) -> Result<(), PluginError> {
        match self.state {
            Lifecycle::Running => Err(PluginError::Running),
            Lifecycle::Enabled => Ok(()),
            _ => {
                self.state = Lifecycle::Enabled;
                Ok(())
            }
        }
    }

    /// Move to `Disabled`. A running plugin must be stopped first.
    pub fn disable(&mut self) -> Result<(), PluginError> {
        match self.state {
            Lifecycle::Running => Err(PluginError::Running),
            _ => {
                self.state = Lifecycle::Disabled;
                Ok(())
            }
        }
    }

    /// Start an enabled plugin, provided every requested permission is
    /// granted.
    pub fn start(&mut self, grants: &[Permission]) -> Result<(), PluginError> {
        if self.state != Lifecycle::Enabled {
            return Err(PluginError::NotEnabled);
        }
        if let Some(missing) = self
            .manifest
            .permissions
            .iter()
            .find(|permission| !permission.granted_by(grants))
        {
            return Err(PluginError::MissingPermission(*missing));
        }
        self.state = Lifecycle::Running;
        Ok(())
    }

    /// Stop a running plugin and return it to `Enabled`.
    pub fn stop(&mut self) -> Result<(), PluginError> {
        if self.state != Lifecycle::Running {
            return Err(PluginError::NotRunning);
        }
        self.state = Lifecycle::Enabled;
        Ok(())
    }

    /// Record a crash. The plugin is contained in `Failed`; the host and the
    /// other plugins are untouched.
    pub fn crash(&mut self, message: &str) {
        self.state = Lifecycle::Failed(message.to_string());
    }

    /// Bring a failed plugin back: enable it and start it again.
    pub fn restart(&mut self, grants: &[Permission]) -> Result<(), PluginError> {
        if !matches!(self.state, Lifecycle::Failed(_)) {
            return Err(PluginError::NotFailed);
        }
        self.state = Lifecycle::Enabled;
        self.start(grants)
    }
}

/// Installed extensions, per-plugin permission grants and the host API.
pub struct Host {
    pub api: ApiVersion,
    pub plugins: BTreeMap<String, Plugin>,
    pub grants: BTreeMap<String, Vec<Permission>>,
}

impl Default for Host {
    fn default() -> Self {
        Self::new()
    }
}

impl Host {
    pub fn new() -> Self {
        Self {
            api: HOST_API,
            plugins: BTreeMap::new(),
            grants: BTreeMap::new(),
        }
    }

    /// Validate and install a manifest. The plugin starts `Installed` with no
    /// permissions granted.
    pub fn install(&mut self, manifest: Manifest) -> Result<(), ManifestError> {
        manifest.validate()?;
        if self.plugins.contains_key(&manifest.id) {
            return Err(ManifestError::DuplicateId(manifest.id.clone()));
        }
        let id = manifest.id.clone();
        self.plugins.insert(id.clone(), Plugin::new(manifest));
        self.grants.entry(id).or_default();
        Ok(())
    }

    /// Grant one permission to an installed plugin (no duplicates).
    pub fn grant(&mut self, id: &str, permission: Permission) {
        let grants = self.grants.entry(id.to_string()).or_default();
        if !grants.contains(&permission) {
            grants.push(permission);
        }
    }

    pub fn enable(&mut self, id: &str) -> Result<(), PluginError> {
        self.plugin(id)?.enable()
    }

    pub fn disable(&mut self, id: &str) -> Result<(), PluginError> {
        self.plugin(id)?.disable()
    }

    /// Start a plugin with the permissions granted to it.
    pub fn start(&mut self, id: &str) -> Result<(), PluginError> {
        let grants = self.grants.get(id).cloned().unwrap_or_default();
        self.plugin(id)?.start(&grants)
    }

    pub fn stop(&mut self, id: &str) -> Result<(), PluginError> {
        self.plugin(id)?.stop()
    }

    /// Ids currently in `Failed`, sorted.
    pub fn crashed(&self) -> Vec<&str> {
        self.plugins
            .iter()
            .filter(|(_, plugin)| matches!(plugin.state, Lifecycle::Failed(_)))
            .map(|(id, _)| id.as_str())
            .collect()
    }

    /// Ids currently running, sorted.
    pub fn running(&self) -> Vec<&str> {
        self.plugins
            .iter()
            .filter(|(_, plugin)| plugin.state == Lifecycle::Running)
            .map(|(id, _)| id.as_str())
            .collect()
    }

    fn plugin(&mut self, id: &str) -> Result<&mut Plugin, PluginError> {
        self.plugins
            .get_mut(id)
            .ok_or_else(|| PluginError::UnknownPlugin(id.to_string()))
    }
}

/// How extensions are isolated today.
///
/// Plugins run in-process and every host operation checks their permissions.
/// A process- or wasm-sandboxed runtime is an open question, not implemented.
pub fn sandbox_policy() -> &'static str {
    "in-process with permission checks; a sandboxed runtime is an open question"
}

#[cfg(test)]
mod tests {
    use super::*;

    fn manifest(id: &str) -> Manifest {
        Manifest {
            id: id.to_string(),
            name: format!("{id} plugin"),
            version: "1.0.0".to_string(),
            api: HOST_API,
            permissions: Vec::new(),
            entry: "com.example.Extension".to_string(),
        }
    }

    fn installed(id: &str) -> Host {
        let mut host = Host::new();
        host.install(manifest(id)).unwrap();
        host
    }

    #[test]
    fn api_version_parses_and_displays() {
        let version = ApiVersion::parse("1.2").expect("valid version");
        assert_eq!(version, ApiVersion::new(1, 2));
        assert_eq!(version.to_string(), "1.2");
        assert_eq!(ApiVersion::parse(" 0.9 "), Some(ApiVersion::new(0, 9)));
        for bad in ["", "1", "1.", ".2", "1.2.3", "a.b", "1.-2", "+1.2"] {
            assert_eq!(ApiVersion::parse(bad), None, "should reject {bad:?}");
        }
    }

    #[test]
    fn api_compatibility_needs_same_major_and_no_newer_minor() {
        let host = ApiVersion::new(2, 3);
        assert!(ApiVersion::new(2, 3).compatible_with(host));
        assert!(ApiVersion::new(2, 1).compatible_with(host));
        assert!(!ApiVersion::new(2, 4).compatible_with(host));
        assert!(!ApiVersion::new(3, 0).compatible_with(host));
        assert!(!ApiVersion::new(1, 3).compatible_with(host));
    }

    #[test]
    fn permissions_are_explicit() {
        let read_only = [Permission::WorkspaceRead];
        assert!(Permission::WorkspaceRead.granted_by(&read_only));
        for permission in [
            Permission::WorkspaceWrite,
            Permission::ProcessRun,
            Permission::DeviceAccess,
            Permission::Network,
        ] {
            assert!(!permission.granted_by(&read_only), "{permission:?}");
        }
        // Writing implies reading, nothing else.
        let write = [Permission::WorkspaceWrite];
        assert!(Permission::WorkspaceRead.granted_by(&write));
        assert!(!Permission::ProcessRun.granted_by(&write));
        assert!(!Permission::DeviceAccess.granted_by(&write));
        assert!(!Permission::Network.granted_by(&write));
        assert!(Permission::Network.granted_by(&[Permission::Network]));
        assert!(!Permission::Network.granted_by(&[]));
    }

    #[test]
    fn manifest_validation_names_the_problem() {
        let mut good = manifest("demo");
        good.permissions = vec![Permission::WorkspaceRead];
        assert_eq!(good.validate(), Ok(()));

        let mut empty = manifest("demo");
        empty.id = "  ".to_string();
        assert_eq!(empty.validate(), Err(ManifestError::EmptyId));

        let mut name = manifest("demo");
        name.name = String::new();
        assert_eq!(name.validate(), Err(ManifestError::EmptyName));

        let mut version = manifest("demo");
        version.version = String::new();
        assert_eq!(version.validate(), Err(ManifestError::EmptyVersion));

        let mut entry = manifest("demo");
        entry.entry = String::new();
        assert_eq!(entry.validate(), Err(ManifestError::EmptyEntry));

        let mut api = manifest("demo");
        api.api = ApiVersion::new(2, 0);
        assert_eq!(
            api.validate(),
            Err(ManifestError::IncompatibleApi {
                wanted: ApiVersion::new(2, 0),
                host: HOST_API
            })
        );

        let mut duplicate = manifest("demo");
        duplicate.permissions = vec![Permission::DeviceAccess, Permission::DeviceAccess];
        assert_eq!(
            duplicate.validate(),
            Err(ManifestError::DuplicatePermission(Permission::DeviceAccess))
        );
    }

    #[test]
    fn install_rejects_a_duplicate_id() {
        let mut host = Host::new();
        host.install(manifest("demo")).unwrap();
        assert_eq!(
            host.install(manifest("demo")),
            Err(ManifestError::DuplicateId("demo".to_string()))
        );
        // A bad manifest is refused before it is registered.
        let mut broken = manifest("other");
        broken.entry = String::new();
        assert_eq!(host.install(broken), Err(ManifestError::EmptyEntry));
        assert!(!host.plugins.contains_key("other"));
    }

    #[test]
    fn plugin_runs_only_when_enabled_and_granted() {
        let mut host = Host::new();
        let mut with_permission = manifest("needs-process");
        with_permission.permissions = vec![Permission::ProcessRun];
        host.install(with_permission).unwrap();

        assert_eq!(
            host.start("needs-process"),
            Err(PluginError::NotEnabled)
        );
        host.enable("needs-process").unwrap();
        assert_eq!(
            host.start("needs-process"),
            Err(PluginError::MissingPermission(Permission::ProcessRun))
        );
        // Read access does not imply running a process.
        host.grant("needs-process", Permission::WorkspaceRead);
        assert_eq!(
            host.start("needs-process"),
            Err(PluginError::MissingPermission(Permission::ProcessRun))
        );

        host.grant("needs-process", Permission::ProcessRun);
        host.start("needs-process").unwrap();
        assert_eq!(host.running(), vec!["needs-process"]);
        assert_eq!(host.enable("needs-process"), Err(PluginError::Running));
        assert_eq!(host.disable("needs-process"), Err(PluginError::Running));

        host.stop("needs-process").unwrap();
        assert!(host.running().is_empty());
        assert_eq!(host.stop("needs-process"), Err(PluginError::NotRunning));
        host.disable("needs-process").unwrap();
        assert_eq!(
            host.plugins["needs-process"].state,
            Lifecycle::Disabled
        );
        assert_eq!(host.start("needs-process"), Err(PluginError::NotEnabled));
    }

    #[test]
    fn a_crash_is_contained_in_its_plugin() {
        let mut host = Host::new();
        host.install(manifest("bad")).unwrap();
        host.install(manifest("good")).unwrap();
        for id in ["bad", "good"] {
            host.enable(id).unwrap();
            host.start(id).unwrap();
        }
        host.plugins.get_mut("bad").unwrap().crash("boom");

        assert_eq!(host.crashed(), vec!["bad"]);
        assert_eq!(host.running(), vec!["good"]);
        assert_eq!(
            host.plugins["bad"].state,
            Lifecycle::Failed("boom".to_string())
        );
        assert_eq!(host.plugins["good"].state, Lifecycle::Running);

        // A failed plugin can be restarted once its permissions still hold.
        host.plugins.get_mut("bad").unwrap().restart(&[]).unwrap();
        assert_eq!(host.running(), vec!["bad", "good"]);
        assert!(host.crashed().is_empty());

        // Restarting something that did not fail is refused.
        assert_eq!(
            host.plugins.get_mut("good").unwrap().restart(&[]),
            Err(PluginError::NotFailed)
        );
    }

    #[test]
    fn unknown_plugins_are_reported() {
        let mut host = Host::new();
        assert_eq!(
            host.enable("missing"),
            Err(PluginError::UnknownPlugin("missing".to_string()))
        );
        assert_eq!(
            host.start("missing"),
            Err(PluginError::UnknownPlugin("missing".to_string()))
        );
        assert!(host.running().is_empty());
        assert!(host.crashed().is_empty());
    }

    #[test]
    fn grants_are_unique_per_plugin() {
        let mut host = installed("demo");
        host.grant("demo", Permission::Network);
        host.grant("demo", Permission::Network);
        assert_eq!(host.grants["demo"], vec![Permission::Network]);
    }

    #[test]
    fn sandbox_policy_states_the_current_question() {
        let policy = sandbox_policy();
        assert!(policy.contains("in-process"), "{policy}");
        assert!(policy.contains("open question"), "{policy}");
    }
}
