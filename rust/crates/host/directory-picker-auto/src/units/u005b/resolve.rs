//! Boot-time backend resolution for the adaptive directory-picker composition:
//! one pure decision from sampled host facts to a concrete backend kind. The
//! caller samples exactly once per boot, so the mounted capability stays
//! stable for the service lifetime as the seam requires.
//!
//! Behavior port of `packages/host/directory-picker-auto/src/resolve.ts`.

use std::net::{Ipv4Addr, Ipv6Addr};
use std::str::FromStr;

/// Concrete interaction backend the resolver chooses between.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DirectoryPickerBackendKind {
    Native,
    Browse,
}

impl DirectoryPickerBackendKind {
    /// The oracle's wire/config spelling of the kind.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Native => "native",
            Self::Browse => "browse",
        }
    }
}

impl std::fmt::Display for DirectoryPickerBackendKind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Host process platform, spelled as `NodeJS.Platform` values because the
/// decision branches on the oracle's vocabulary (`darwin`, `win32`, `linux`).
/// Platforms the native backend cannot serve ride in [`HostPlatform::Other`].
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum HostPlatform {
    Darwin,
    Win32,
    Linux,
    /// Any other `NodeJS.Platform` spelling (`freebsd`, `openbsd`, ...).
    Other(String),
}

impl HostPlatform {
    /// The platform of the current process, mapped from Rust's
    /// `std::env::consts::OS` onto the `NodeJS.Platform` spelling the oracle
    /// branches on (`macos` reads as `darwin`, `windows` as `win32`).
    pub fn current() -> Self {
        Self::from_node_spelling(match std::env::consts::OS {
            "macos" => "darwin",
            "windows" => "win32",
            other => other,
        })
    }

    /// Build from a `NodeJS.Platform` spelling.
    pub fn from_node_spelling(spelling: &str) -> Self {
        match spelling {
            "darwin" => Self::Darwin,
            "win32" => Self::Win32,
            "linux" => Self::Linux,
            other => Self::Other(other.to_string()),
        }
    }
}

/// Environment keys the resolution reads (a process-env subset), sampled once.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DirectoryPickerEnv {
    pub display: Option<String>,
    pub wayland_display: Option<String>,
}

/// Host facts the backend choice is a pure function of, sampled once at boot.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DirectoryPickerHostFacts {
    /// Effective webserver bind address (a concrete IP literal of one local interface).
    pub bind_host: String,
    /// Whether the Connection trust policy admits a non-loopback authority (a
    /// validated `trustedHosts` entry naming a remote hostname).
    pub allows_remote_authorities: bool,
    /// Host process platform.
    pub platform: HostPlatform,
    /// SSH launch fact from the inherited process layer, independent of `.env` values.
    pub ssh: bool,
    /// Environment sample; DISPLAY/WAYLAND_DISPLAY marks a Linux display.
    pub env: DirectoryPickerEnv,
    /// Whether a Linux chooser binary the native backend can drive (zenity/kdialog)
    /// is on PATH; consulted only when the platform is linux.
    pub linux_chooser: bool,
}

/// An env value counts only when set and non-blank (an empty export is "unset"
/// by shell convention).
fn present(value: &Option<String>) -> bool {
    matches!(value, Some(text) if !text.is_empty())
}

/// One parsed bind literal: IPv4 stays IPv4, and an IPv4-mapped IPv6 literal
/// reads as its embedded IPv4 address — the normalization the oracle's
/// `parseIpLiteral` performs before judging ranges.
enum BindLiteral {
    V4(Ipv4Addr),
    V6(Ipv6Addr),
}

/// Parse a concrete IP literal the way the oracle's `parseIpLiteral` does:
/// a trailing `%zone` (a local interface selector, never address text) comes
/// off before parsing, IPv4-mapped IPv6 normalizes to IPv4, and anything
/// `node:net`'s `isIP` would reject is no literal at all.
///
/// Rust's `std` parser accepts the mixed dotted-quad tail notation
/// (`::ffff:127.0.0.1`, `::0.0.0.1`) directly, so the oracle's `withHexTail`
/// expansion needs no port.
fn parse_ip_literal(host: &str) -> Option<BindLiteral> {
    let bare = match host.find('%') {
        Some(zone_at) => &host[..zone_at],
        None => host,
    };
    if let Ok(v4) = Ipv4Addr::from_str(bare) {
        return Some(BindLiteral::V4(v4));
    }
    let v6 = Ipv6Addr::from_str(bare).ok()?;
    if let Some(mapped) = v6.to_ipv4_mapped() {
        return Some(BindLiteral::V4(mapped));
    }
    Some(BindLiteral::V6(v6))
}

/// Whether a bind address names the local loopback authority: any address in
/// 127/8, `::1`, and their IPv4-mapped forms.
///
/// INTEGRATION POINT (`dsh-host-webserver`, unit `u007c`): this is the local
/// port of the oracle's `isLoopbackHost`, which this unit's resolver branches
/// on. The integration pass replaces this copy with the webserver crate's own
/// implementation once that unit lands; the loopback semantics above are the
/// exact contract.
pub fn is_loopback_host(host: &str) -> bool {
    match parse_ip_literal(host) {
        Some(BindLiteral::V4(v4)) => v4.is_loopback(),
        Some(BindLiteral::V6(v6)) => v6.is_loopback(),
        None => false,
    }
}

/// Resolve which backend serves this boot. `native` requires every signal that
/// the operator can see the host display and the native backend can serve it:
/// no remote-authority trust, a loopback bind (remote-authority trust or a
/// non-loopback bind admits remote browsers no OS chooser can reach), no SSH
/// launch (a forwarded connection cannot display the server's chooser), and a
/// servable display session — assumed on darwin/win32, requiring
/// `DISPLAY`/`WAYLAND_DISPLAY` plus a chooser binary on linux, and never true
/// elsewhere (the native backend drives exactly darwin/win32/linux). Anything
/// ambiguous resolves to `browse`, which works everywhere.
pub fn resolve_directory_picker_backend(
    facts: &DirectoryPickerHostFacts,
) -> DirectoryPickerBackendKind {
    if facts.allows_remote_authorities || !is_loopback_host(&facts.bind_host) {
        return DirectoryPickerBackendKind::Browse;
    }
    if facts.ssh {
        return DirectoryPickerBackendKind::Browse;
    }
    if matches!(facts.platform, HostPlatform::Darwin | HostPlatform::Win32) {
        return DirectoryPickerBackendKind::Native;
    }
    if !matches!(facts.platform, HostPlatform::Linux) || !facts.linux_chooser {
        return DirectoryPickerBackendKind::Browse;
    }
    if present(&facts.env.display) || present(&facts.env.wayland_display) {
        DirectoryPickerBackendKind::Native
    } else {
        DirectoryPickerBackendKind::Browse
    }
}

/// Detect SSH from non-empty SSH_CONNECTION or SSH_TTY inherited at launch.
/// Project and user `.env` values never establish an SSH session, which is why
/// the lookup reads only the inherited process layer.
///
/// Behavior port of `launchedThroughSsh` in
/// `packages/util/launch-environment/src/index.ts`.
///
/// INTEGRATION POINT (`dsh-launch-environment`, unit `u078a`): `process_layer`
/// is the launch-environment snapshot's process-layer-only lookup
/// (`snapshot.getFrom(name, ['process'])?.value`). When the host provides no
/// snapshot the oracle falls back to the inherited environment, so a flat
/// `std::env::var` lookup is the correct binding in that case.
pub fn launched_through_ssh(process_layer: impl Fn(&str) -> Option<String>) -> bool {
    ["SSH_CONNECTION", "SSH_TTY"]
        .iter()
        .any(|name| matches!(process_layer(name), Some(value) if !value.is_empty()))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Baseline facts that resolve to `native`; each case overrides one signal
    /// (darwin never consults `linux_chooser`).
    fn attended() -> DirectoryPickerHostFacts {
        DirectoryPickerHostFacts {
            bind_host: "127.0.0.1".to_string(),
            allows_remote_authorities: false,
            platform: HostPlatform::Darwin,
            ssh: false,
            env: DirectoryPickerEnv::default(),
            linux_chooser: false,
        }
    }

    #[test]
    fn resolves_native_for_a_loopback_bind_on_a_display_platform() {
        assert_eq!(
            resolve_directory_picker_backend(&attended()),
            DirectoryPickerBackendKind::Native
        );
        assert_eq!(
            resolve_directory_picker_backend(&DirectoryPickerHostFacts {
                platform: HostPlatform::Win32,
                ..attended()
            }),
            DirectoryPickerBackendKind::Native
        );
        assert_eq!(
            resolve_directory_picker_backend(&DirectoryPickerHostFacts {
                bind_host: "::1".to_string(),
                ..attended()
            }),
            DirectoryPickerBackendKind::Native
        );
    }

    #[test]
    fn resolves_browse_for_a_non_loopback_bind_regardless_of_other_signals() {
        assert_eq!(
            resolve_directory_picker_backend(&DirectoryPickerHostFacts {
                bind_host: "10.1.2.3".to_string(),
                ..attended()
            }),
            DirectoryPickerBackendKind::Browse
        );
        assert_eq!(
            resolve_directory_picker_backend(&DirectoryPickerHostFacts {
                bind_host: "fd00::1".to_string(),
                ..attended()
            }),
            DirectoryPickerBackendKind::Browse
        );
    }

    #[test]
    fn resolves_browse_when_the_trust_policy_admits_a_remote_authority() {
        assert_eq!(
            resolve_directory_picker_backend(&DirectoryPickerHostFacts {
                allows_remote_authorities: true,
                ..attended()
            }),
            DirectoryPickerBackendKind::Browse
        );
    }

    #[test]
    fn resolves_browse_under_an_ssh_launch() {
        assert_eq!(
            resolve_directory_picker_backend(&DirectoryPickerHostFacts {
                ssh: true,
                ..attended()
            }),
            DirectoryPickerBackendKind::Browse
        );
    }

    #[test]
    fn requires_a_display_session_and_a_chooser_binary_on_linux() {
        let linux = DirectoryPickerHostFacts {
            platform: HostPlatform::Linux,
            linux_chooser: true,
            ..attended()
        };
        assert_eq!(
            resolve_directory_picker_backend(&linux),
            DirectoryPickerBackendKind::Browse
        );
        assert_eq!(
            resolve_directory_picker_backend(&DirectoryPickerHostFacts {
                env: DirectoryPickerEnv {
                    display: Some(":0".to_string()),
                    wayland_display: None,
                },
                ..linux.clone()
            }),
            DirectoryPickerBackendKind::Native
        );
        assert_eq!(
            resolve_directory_picker_backend(&DirectoryPickerHostFacts {
                env: DirectoryPickerEnv {
                    display: None,
                    wayland_display: Some("wayland-1".to_string()),
                },
                ..linux.clone()
            }),
            DirectoryPickerBackendKind::Native
        );
        assert_eq!(
            resolve_directory_picker_backend(&DirectoryPickerHostFacts {
                env: DirectoryPickerEnv {
                    display: Some(":0".to_string()),
                    wayland_display: None,
                },
                linux_chooser: false,
                ..linux.clone()
            }),
            DirectoryPickerBackendKind::Browse
        );
    }

    #[test]
    fn resolves_browse_on_platforms_the_native_backend_cannot_serve() {
        assert_eq!(
            resolve_directory_picker_backend(&DirectoryPickerHostFacts {
                platform: HostPlatform::Other("freebsd".to_string()),
                env: DirectoryPickerEnv {
                    display: Some(":0".to_string()),
                    wayland_display: None,
                },
                linux_chooser: true,
                ..attended()
            }),
            DirectoryPickerBackendKind::Browse
        );
        assert_eq!(
            resolve_directory_picker_backend(&DirectoryPickerHostFacts {
                platform: HostPlatform::Other("openbsd".to_string()),
                env: DirectoryPickerEnv {
                    display: None,
                    wayland_display: Some("wayland-1".to_string()),
                },
                linux_chooser: true,
                ..attended()
            }),
            DirectoryPickerBackendKind::Browse
        );
    }

    #[test]
    fn treats_blank_env_exports_as_unset() {
        assert_eq!(
            resolve_directory_picker_backend(&DirectoryPickerHostFacts {
                platform: HostPlatform::Linux,
                linux_chooser: true,
                env: DirectoryPickerEnv {
                    display: Some(String::new()),
                    wayland_display: Some(String::new()),
                },
                ..attended()
            }),
            DirectoryPickerBackendKind::Browse
        );
    }

    #[test]
    fn loopback_covers_127_slash_8_and_ipv4_mapped_forms() {
        assert!(is_loopback_host("127.0.0.1"));
        assert!(is_loopback_host("127.42.9.3"));
        assert!(is_loopback_host("::1"));
        assert!(is_loopback_host("::ffff:127.0.0.1"));
        // `::0.0.0.1` is IPv4-compatible notation for `::1` — numerically identical.
        assert!(is_loopback_host("::0.0.0.1"));
        assert!(is_loopback_host("127.0.0.1%lo0"));
        assert!(!is_loopback_host("10.1.2.3"));
        assert!(!is_loopback_host("fd00::1"));
        assert!(!is_loopback_host("::ffff:10.0.0.1"));
        assert!(!is_loopback_host("not-an-address"));
    }

    #[test]
    fn ssh_detection_reads_non_empty_process_layer_markers() {
        assert!(launched_through_ssh(|name| {
            if name == "SSH_CONNECTION" {
                Some("10.0.0.1 22".to_string())
            } else {
                None
            }
        }));
        assert!(launched_through_ssh(|name| {
            if name == "SSH_TTY" {
                Some("/dev/pts/0".to_string())
            } else {
                None
            }
        }));
        // Empty exports are unset by shell convention.
        assert!(!launched_through_ssh(|_| Some(String::new())));
        assert!(!launched_through_ssh(|_| None));
    }
}
