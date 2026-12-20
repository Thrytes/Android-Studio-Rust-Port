//! Emulator proxy configuration helpers.
//!
//! Android's global `http_proxy` setting applies to every app on the device,
//! so a test that forgets to restore direct networking breaks the next run.
//! [`plan`] therefore always ends with the restore step, and the command
//! builders stay pure string handling so they can be tested without a device.

/// A proxy endpoint the emulator should route test traffic through.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Proxy {
    pub host: String,
    pub port: u16,
}

/// Parse `http://host:port` or `host:port`.
///
/// The `http://` scheme is tolerated because documentation shows the proxy
/// that way, but anything after the port (paths, credentials) is rejected:
/// the device setting stores only a host and a port.
pub fn parse(text: &str) -> Option<Proxy> {
    let text = text.trim();
    let text = text.strip_prefix("http://").unwrap_or(text);
    let (host, port) = text.rsplit_once(':')?;

    // `settings put global http_proxy` takes a bare host, not an IPv6
    // literal, so a second colon can only be a malformed address here.
    // Whitespace is always a copy/paste mistake, never part of a host.
    if host.is_empty() || host.contains(':') || host.chars().any(char::is_whitespace) {
        return None;
    }

    let proxy = Proxy {
        host: host.to_string(),
        port: port.parse::<u16>().ok()?,
    };

    // Port zero means "choose a port" to a binder and "no proxy" to Android,
    // so it is not a usable proxy target.
    is_valid(&proxy).then_some(proxy)
}

/// Whether the proxy can be installed: a host to reach and a dialable port.
pub fn is_valid(proxy: &Proxy) -> bool {
    !proxy.host.is_empty() && proxy.port > 0
}

/// Install the proxy as the emulator's global HTTP proxy.
pub fn set_command(serial: &str, proxy: &Proxy) -> String {
    format!(
        "adb -s {serial} shell settings put global http_proxy {}:{}",
        proxy.host, proxy.port
    )
}

/// Put the emulator back on direct networking.
///
/// Android treats `:0` as "no proxy". Deleting the key would fall back to the
/// emulator's launch flag instead, so the explicit value is used.
pub fn restore_command(serial: &str) -> String {
    format!("adb -s {serial} shell settings put global http_proxy :0")
}

/// Ordered steps for routing one fixture request through the proxy.
///
/// The restore step is last on purpose: even when the request fails, callers
/// should keep running the remaining steps, so this is a plan rather than an
/// early-exit sequence.
pub fn plan(proxy: &Proxy, serial: &str) -> Vec<String> {
    vec![
        set_command(serial, proxy),
        "run the fixture request".to_string(),
        restore_command(serial),
    ]
}

/// A proxy install that must be restored afterwards.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Session {
    pub serial: String,
    pub proxy: Proxy,
    /// False once the restore command has been handed out.
    pub installed: bool,
}

impl Session {
    /// Start a session for a valid proxy.
    pub fn start(serial: &str, proxy: &Proxy) -> Result<Self, String> {
        if !is_valid(proxy) {
            return Err(format!("invalid proxy {}:{}", proxy.host, proxy.port));
        }
        Ok(Self {
            serial: serial.to_string(),
            proxy: proxy.clone(),
            installed: true,
        })
    }

    /// Command that installs the proxy.
    pub fn set_command(&self) -> String {
        set_command(&self.serial, &self.proxy)
    }

    /// Command that restores direct networking, exactly once.
    ///
    /// The second call returns `None`: restoring twice would only repeat a
    /// harmless setting, and a caller cleaning up in several places should
    /// not.
    pub fn restore(&mut self) -> Option<String> {
        if !self.installed {
            return None;
        }
        self.installed = false;
        Some(restore_command(&self.serial))
    }

    /// `summary` of the installed proxy.
    pub fn summary(&self) -> String {
        summary(Some(&self.proxy))
    }
}

/// One-line state for logs and status bars.
pub fn summary(proxy: Option<&Proxy>) -> String {
    match proxy {
        Some(proxy) => format!("proxy {}:{}", proxy.host, proxy.port),
        None => "direct networking".to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn proxy(host: &str, port: u16) -> Proxy {
        Proxy {
            host: host.to_string(),
            port,
        }
    }

    #[test]
    fn parses_http_url() {
        assert_eq!(
            parse("http://127.0.0.1:8080"),
            Some(proxy("127.0.0.1", 8080))
        );
    }

    #[test]
    fn parses_host_and_port() {
        assert_eq!(parse("127.0.0.1:8080"), Some(proxy("127.0.0.1", 8080)));
        assert_eq!(parse("localhost:3128"), Some(proxy("localhost", 3128)));
    }

    #[test]
    fn parse_rejects_invalid_input() {
        for text in [
            "127.0.0.1",
            ":8080",
            "127.0.0.1:",
            "127.0.0.1:0",
            "127.0.0.1:70000",
            "127.0.0.1:abc",
            "host name:8080",
            "http://",
        ] {
            assert_eq!(parse(text), None, "{text}");
        }
    }

    #[test]
    fn empty_input_is_none() {
        assert_eq!(parse(""), None);
        assert_eq!(parse("   "), None);
    }

    #[test]
    fn is_valid_requires_host_and_port() {
        assert!(is_valid(&proxy("127.0.0.1", 8080)));
        assert!(!is_valid(&proxy("", 8080)));
        assert!(!is_valid(&proxy("127.0.0.1", 0)));
    }

    #[test]
    fn set_command_targets_the_serial() {
        assert_eq!(
            set_command("emulator-5554", &proxy("127.0.0.1", 8080)),
            "adb -s emulator-5554 shell settings put global http_proxy 127.0.0.1:8080"
        );
    }

    #[test]
    fn restore_command_clears_the_proxy() {
        assert_eq!(
            restore_command("emulator-5554"),
            "adb -s emulator-5554 shell settings put global http_proxy :0"
        );
    }

    #[test]
    fn plan_sets_runs_then_restores() {
        let steps = plan(&proxy("localhost", 3128), "emulator-5554");
        assert_eq!(
            steps,
            vec![
                "adb -s emulator-5554 shell settings put global http_proxy localhost:3128"
                    .to_string(),
                "run the fixture request".to_string(),
                "adb -s emulator-5554 shell settings put global http_proxy :0".to_string(),
            ]
        );
        assert_eq!(
            steps.first(),
            Some(&set_command("emulator-5554", &proxy("localhost", 3128)))
        );
        assert_eq!(steps.last(), Some(&restore_command("emulator-5554")));
    }

    #[test]
    fn summary_names_proxy_or_direct() {
        assert_eq!(
            summary(Some(&proxy("127.0.0.1", 8080))),
            "proxy 127.0.0.1:8080"
        );
        assert_eq!(summary(None), "direct networking");
    }

    #[test]
    fn session_installs_and_restores_once() {
        let mut session = Session::start("emulator-5554", &proxy("127.0.0.1", 8080)).unwrap();
        assert_eq!(
            session.set_command(),
            "adb -s emulator-5554 shell settings put global http_proxy 127.0.0.1:8080"
        );
        assert_eq!(session.summary(), "proxy 127.0.0.1:8080");
        assert_eq!(
            session.restore(),
            Some("adb -s emulator-5554 shell settings put global http_proxy :0".to_string())
        );
        assert!(!session.installed);
        assert_eq!(session.restore(), None);
    }

    #[test]
    fn session_refuses_an_invalid_proxy() {
        assert!(Session::start("serial", &proxy("", 8080)).is_err());
        assert!(Session::start("serial", &proxy("host", 0)).is_err());
    }
}
