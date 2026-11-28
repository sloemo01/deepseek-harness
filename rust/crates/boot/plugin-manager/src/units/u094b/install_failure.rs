//! Classification of failed pnpm runs from stable codes in captured output.

use super::types::PluginInstallFailureKind;
use regex::Regex;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstallFailureFacts {
    pub log: String,
    pub spawn_enoent: bool,
    pub timed_out: bool,
}

pub fn classify_install_failure(facts: &InstallFailureFacts) -> PluginInstallFailureKind {
    if facts.timed_out {
        return PluginInstallFailureKind::Timeout;
    }
    if facts.spawn_enoent {
        return PluginInstallFailureKind::PnpmMissing;
    }
    let patterns: &[(PluginInstallFailureKind, &str)] = &[
        (
            PluginInstallFailureKind::BuildBlocked,
            r"ERR_PNPM_IGNORED_BUILDS|Ignored build scripts|ERR_PNPM_GIT_DEP_PREPARE_NOT_ALLOWED",
        ),
        (
            PluginInstallFailureKind::NotFound,
            r"ERR_PNPM_FETCH_404|\bE404\b|404 Not Found|Not Found - GET",
        ),
        (
            PluginInstallFailureKind::NoMatchingVersion,
            r"ERR_PNPM_NO_MATCHING_VERSION|\bETARGET\b|No matching version",
        ),
        (
            PluginInstallFailureKind::DiskFull,
            r"(?i)\bENOSPC\b|no space left on device",
        ),
        (
            PluginInstallFailureKind::Permission,
            r"(?i)\bEACCES\b|\bEPERM\b|permission denied",
        ),
        (
            PluginInstallFailureKind::Integrity,
            r"ERR_PNPM_TARBALL_INTEGRITY|ERR_PNPM_BAD_TARBALL_SIZE|\bEINTEGRITY\b",
        ),
        (
            PluginInstallFailureKind::Unknown,
            r"The requested URL returned error: 40[134]\b",
        ),
        (
            PluginInstallFailureKind::Network,
            r"\bENOTFOUND\b|\bECONNRESET\b|\bETIMEDOUT\b|\bECONNREFUSED\b|\bEAI_AGAIN\b|ERR_PNPM_META_FETCH_FAIL|ERR_PNPM_FETCH_5\d\d|ERR_PNPM_FETCH_TIMEOUT|\bFETCH_ERROR\b|socket hang up|Could not resolve host|unable to access",
        ),
    ];
    for (kind, pattern) in patterns {
        if Regex::new(pattern).unwrap().is_match(&facts.log) {
            return *kind;
        }
    }
    PluginInstallFailureKind::Unknown
}

#[cfg(test)]
mod tests {
    use super::*;
    fn facts(log: &str) -> InstallFailureFacts {
        InstallFailureFacts {
            log: log.into(),
            spawn_enoent: false,
            timed_out: false,
        }
    }
    #[test]
    fn precedence_and_timeout_match_typescript() {
        assert_eq!(
            classify_install_failure(&InstallFailureFacts {
                log: String::new(),
                spawn_enoent: false,
                timed_out: true
            }),
            PluginInstallFailureKind::Timeout
        );
        assert_eq!(
            classify_install_failure(&facts("ERR_PNPM_FETCH_404 nope")),
            PluginInstallFailureKind::NotFound
        );
        assert_eq!(
            classify_install_failure(&facts("Ignored build scripts: x")),
            PluginInstallFailureKind::BuildBlocked
        );
        assert_eq!(
            classify_install_failure(&facts("plain")),
            PluginInstallFailureKind::Unknown
        );
    }
}
