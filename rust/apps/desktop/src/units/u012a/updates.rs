use dsh_prelude::{
    anyhow::{Result, anyhow, bail, ensure},
    serde_json::Value,
};
use std::time::{Duration, Instant};
use url::Url;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Channel {
    Nightly,
    Stable,
}

impl Channel {
    pub fn parse(value: &Value) -> Result<Self> {
        match value.as_str() {
            Some("nightly") => Ok(Self::Nightly),
            Some("stable") => Ok(Self::Stable),
            _ => bail!("desktop update: invalid update channel"),
        }
    }

    pub fn packaged(manifest: &Value) -> Result<Self> {
        ensure!(
            manifest.is_object(),
            "desktop update: invalid application manifest"
        );
        manifest
            .get("dshDesktopUpdateChannel")
            .map_or(Ok(Self::Nightly), Self::parse)
    }
}

#[derive(Clone, Copy)]
pub struct PollConfig {
    interval_ms: u64,
    max_backoff_ms: u64,
    jitter: f64,
}

impl PollConfig {
    pub fn new(interval_ms: u64, max_backoff_ms: u64, jitter: f64) -> Result<Self> {
        let bounds = 1_000..=2_147_483_647;
        ensure!(
            bounds.contains(&interval_ms)
                && bounds.contains(&max_backoff_ms)
                && max_backoff_ms >= interval_ms
                && (0. ..=1.).contains(&jitter),
            "desktop update: invalid interval, maximum backoff or jitter"
        );
        Ok(Self {
            interval_ms,
            max_backoff_ms,
            jitter,
        })
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PollAttempt(u64);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Check {
    Start(PollAttempt),
    Join(PollAttempt),
    Cached,
    Disposed,
}

/// One completion-based deadline for foreground, resume, timer and manual
/// checks. A joined manual request promotes error reporting for that attempt.
pub struct UpdateSchedule {
    config: PollConfig,
    delay: u64,
    deadline: Option<Instant>,
    pending: Option<(PollAttempt, bool)>,
    sequence: u64,
    disposed: bool,
}

impl UpdateSchedule {
    pub fn new(config: PollConfig) -> Self {
        Self {
            config,
            delay: config.interval_ms,
            deadline: None,
            pending: None,
            sequence: 0,
            disposed: false,
        }
    }

    pub fn check(&mut self, now: Instant, manual: bool, force: bool) -> Check {
        if self.disposed {
            return Check::Disposed;
        }
        if let Some((attempt, report_error)) = &mut self.pending {
            *report_error |= manual;
            return Check::Join(*attempt);
        }
        if !force && !manual && self.deadline.is_some_and(|deadline| now < deadline) {
            return Check::Cached;
        }
        self.sequence = self
            .sequence
            .checked_add(1)
            .expect("update attempt exhausted");
        let attempt = PollAttempt(self.sequence);
        self.pending = Some((attempt, manual));
        self.deadline = None;
        Check::Start(attempt)
    }

    pub fn complete(
        &mut self,
        attempt: PollAttempt,
        now: Instant,
        failed: bool,
        random: f64,
    ) -> Option<(Instant, bool)> {
        let (current, report_error) = self.pending?;
        if current != attempt {
            return None;
        }
        self.pending = None;
        self.delay = if failed {
            (self.delay * 2).min(self.config.max_backoff_ms)
        } else {
            self.config.interval_ms
        };
        let lower = (self.delay as f64 * (1. - self.config.jitter)).max(1_000.);
        let upper =
            (self.delay as f64 * (1. + self.config.jitter)).min(self.config.max_backoff_ms as f64);
        let milliseconds = (lower + (upper - lower) * random.clamp(0., 1.)).round() as u64;
        let deadline = now + Duration::from_millis(milliseconds);
        self.deadline = Some(deadline);
        Some((deadline, failed && report_error))
    }

    pub fn dispose(&mut self) {
        self.disposed = true;
        self.pending = None;
        self.deadline = None;
    }
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum PolicyAuthentication {
    Anonymous,
    FeishuTest,
}

pub struct PolicyConfig {
    pub origin: String,
    pub allowed_page_origins: Vec<String>,
    pub allowed_auth_origins: Vec<String>,
    pub timeout: Duration,
    pub poll: PollConfig,
    pub authentication: PolicyAuthentication,
}

fn credential_free(url: &Url) -> bool {
    url.username().is_empty() && url.password().is_none() && url.host().is_some()
}

fn origin(value: &Value, allow_loopback: bool) -> Result<String> {
    let input = value
        .as_str()
        .ok_or_else(|| anyhow!("desktop policy: origin must be a URL"))?;
    let url = Url::parse(input)?;
    let secure = url.scheme() == "https"
        || (allow_loopback && url.scheme() == "http" && url.host_str() == Some("127.0.0.1"));
    ensure!(
        secure
            && credential_free(&url)
            && url.path() == "/"
            && url.query().is_none()
            && url.fragment().is_none(),
        "desktop policy: expected an HTTPS origin without credentials, path, query, or fragment"
    );
    Ok(url.origin().ascii_serialization())
}

fn origins(value: &Value, field: &str) -> Result<Vec<String>> {
    let entries = value
        .as_array()
        .filter(|array| !array.is_empty())
        .ok_or_else(|| anyhow!("desktop policy: configure a nonempty {field} list"))?;
    entries.iter().map(|entry| origin(entry, false)).collect()
}

impl PolicyConfig {
    pub fn parse(input: Option<&Value>, allow_loopback: bool) -> Result<Option<Self>> {
        let Some(input) = input else {
            return Ok(None);
        };
        ensure!(
            input.is_object(),
            "desktop policy: configure origin and a nonempty allowedPageOrigins list"
        );
        let authentication = match input.get("authentication").filter(|value| !value.is_null()) {
            None => PolicyAuthentication::Anonymous,
            Some(value) if value == "anonymous" => PolicyAuthentication::Anonymous,
            Some(value) if value == "feishu-test" => PolicyAuthentication::FeishuTest,
            _ => bail!("desktop policy: authentication must be anonymous or feishu-test"),
        };
        let allowed_auth_origins = match authentication {
            PolicyAuthentication::Anonymous => {
                ensure!(
                    input.get("allowedAuthOrigins").is_none(),
                    "desktop policy: anonymous policy must not configure allowedAuthOrigins"
                );
                Vec::new()
            }
            PolicyAuthentication::FeishuTest => {
                origins(&input["allowedAuthOrigins"], "allowedAuthOrigins")?
            }
        };
        let duration = |field: &str, default| -> Result<u64> {
            let value = input
                .get(field)
                .filter(|value| !value.is_null())
                .cloned()
                .unwrap_or_else(|| Value::from(default));
            value
                .as_u64()
                .filter(|value| (1_000..=2_147_483_647).contains(value))
                .ok_or_else(|| {
                    anyhow!(
                        "desktop policy: {field} must be an integer from 1000 through 2147483647"
                    )
                })
        };
        let jitter = match input.get("jitter").filter(|value| !value.is_null()) {
            None => 0.2,
            Some(value) => value
                .as_f64()
                .ok_or_else(|| anyhow!("desktop policy: jitter must be numeric"))?,
        };
        Ok(Some(Self {
            origin: origin(
                &input["origin"],
                allow_loopback && authentication == PolicyAuthentication::Anonymous,
            )?,
            allowed_page_origins: origins(&input["allowedPageOrigins"], "allowedPageOrigins")?,
            allowed_auth_origins,
            timeout: Duration::from_millis(duration("timeoutMs", 15_000_u64)?),
            poll: PollConfig::new(
                duration("intervalMs", 600_000)?,
                duration("maxBackoffMs", 3_600_000)?,
                jitter,
            )?,
            authentication,
        }))
    }

    pub fn fallback_page(&self, page: &Value) -> Option<Url> {
        let page = page.as_str()?;
        if page.encode_utf16().count() > 2048 {
            return None;
        }
        let url = Url::parse(page).ok()?;
        (url.scheme() == "https"
            && credential_free(&url)
            && self
                .allowed_page_origins
                .contains(&url.origin().ascii_serialization()))
        .then_some(url)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PolicyError {
    Unavailable,
    AuthenticationRequired,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct MandatoryPolicy {
    pub blocking: bool,
    pub checking: bool,
    pub title: Option<String>,
    pub detail: Option<String>,
    pub page: Option<Url>,
    pub error: Option<PolicyError>,
}

fn message(value: &Value, limit: usize) -> Option<String> {
    value
        .as_str()
        .filter(|value| !value.trim().is_empty() && value.encode_utf16().count() <= limit)
        .map(str::to_owned)
}

impl MandatoryPolicy {
    pub fn begin(&mut self) {
        self.checking = true;
    }

    pub fn fail(&mut self, error: PolicyError) {
        self.checking = false;
        self.error = Some(error);
    }

    pub fn complete(&mut self, body: &Value, http_ok: bool, config: &PolicyConfig) {
        let data = &body["data"];
        if body["code"].as_i64() == Some(40005) {
            let content = &data["show_content"];
            *self = Self {
                blocking: true,
                title: message(&content["title"], 256),
                detail: message(&content["detail"], 16_384),
                page: config.fallback_page(&data["desktop_app_link"]),
                ..Self::default()
            };
        } else if http_ok
            && body["code"].as_i64() == Some(0)
            && data["biz_code"].as_i64() == Some(0)
            && data.get("biz_data") == Some(&Value::Null)
        {
            *self = Self::default();
        } else {
            self.fail(PolicyError::Unavailable);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_prelude::serde_json::json;

    #[test]
    fn transient_policy_failure_keeps_block_and_success_clears_it() {
        let config = PolicyConfig::parse(
            Some(&json!({
                "origin":"https://policy.example", "allowedPageOrigins":["https://updates.example"]
            })),
            false,
        )
        .unwrap()
        .unwrap();
        let mut state = MandatoryPolicy::default();
        state.complete(
            &json!({"code":40005, "data":{"desktop_app_link":"https://updates.example/download"}}),
            false,
            &config,
        );
        assert!(state.blocking);
        assert!(state.page.is_some());
        state.complete(&json!({"code":0, "data":{"biz_code":0}}), true, &config);
        assert!(state.blocking);
        assert_eq!(state.error, Some(PolicyError::Unavailable));
        state.complete(
            &json!({"code":0, "data":{"biz_code":0, "biz_data":null}}),
            true,
            &config,
        );
        assert_eq!(state, MandatoryPolicy::default());
    }

    #[test]
    fn manual_poll_joins_and_backoff_rearms_once() {
        let config = PollConfig::new(10_000, 40_000, 0.).unwrap();
        let mut schedule = UpdateSchedule::new(config);
        let now = Instant::now();
        let Check::Start(attempt) = schedule.check(now, false, false) else {
            panic!("expected check")
        };
        assert_eq!(schedule.check(now, true, true), Check::Join(attempt));
        assert_eq!(
            schedule.complete(attempt, now, true, 0.1),
            Some((now + Duration::from_secs(20), true))
        );
        assert_eq!(schedule.complete(attempt, now, true, 0.1), None);
        assert_eq!(schedule.check(now, false, false), Check::Cached);
    }
}
