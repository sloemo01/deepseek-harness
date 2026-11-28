//! Session-to-change-request binding rules and the durable `forgeChangeRequests` fold.
//!
//! The native implementation keeps the security-relevant distinction of the
//! TypeScript package: replaying a Session log never starts CLI lookups. Rules
//! only classify already logged commands/results; reference lookups belong to a
//! live service outside this pure projection.

use std::collections::HashSet;

use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::serde_json::{self, Value};

pub const FORGE_CHANGE_REQUESTS_VERSION: u64 = 5;
pub const BINDING_RECORD: &str = "plugin:forge-session/binding";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum BindingOrigin {
    Created,
    Referenced,
    Discovered,
    Tracked,
}

impl BindingOrigin {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Created => "created",
            Self::Referenced => "referenced",
            Self::Discovered => "discovered",
            Self::Tracked => "tracked",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ForgeCommandGroup {
    pub subcommands: Vec<Vec<String>>,
    pub value_options: HashSet<String>,
    pub flag_options: HashSet<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ForgeCommandKind {
    Reference,
    ApiRequest,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ForgeCommandArguments {
    pub kind: ForgeCommandKind,
    pub subcommand: Vec<String>,
    pub operands: Vec<String>,
    pub values: Vec<(String, String)>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ForgeCommandSelection {
    Url(String),
    Lookup(Vec<String>),
}

/// A provider-owned command rule. `select` is represented as a function pointer
/// or closure captured by the provider; projection folding itself is pure.
pub struct ForgeCommandRule {
    pub id: String,
    pub version: u64,
    pub executable: String,
    pub creates: Vec<Vec<String>>,
    pub references: ForgeCommandGroup,
    pub api_requests: ForgeCommandGroup,
    /// Path suffix after the repository path, such as `/pull/123`.
    pub change_request_path: String,
    pub url_members: Vec<String>,
    pub select: Box<dyn Fn(&ForgeCommandArguments) -> Option<ForgeCommandSelection> + Send + Sync>,
}

impl std::fmt::Debug for ForgeCommandRule {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ForgeCommandRule")
            .field("id", &self.id)
            .field("version", &self.version)
            .field("executable", &self.executable)
            .finish_non_exhaustive()
    }
}

fn valid_executable(value: &str) -> bool {
    !value.is_empty()
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'.' | b'-'))
}
fn valid_subcommand(value: &str) -> bool {
    !value.is_empty()
        && value.bytes().enumerate().all(|(index, byte)| {
            byte.is_ascii_lowercase() || byte.is_ascii_digit() || (index > 0 && byte == b'-')
        })
}
fn valid_option(value: &str) -> bool {
    (value.starts_with("--") && value.len() > 2) || (value.starts_with('-') && value.len() == 2)
}

pub fn validate_rule(rule: &ForgeCommandRule) -> Result<(), String> {
    let name = format!("{:?}", rule.id);
    if rule.id.trim().is_empty() {
        return Err("forge-session: a command rule needs an id".into());
    }
    if rule.version == 0 {
        return Err(format!(
            "forge-session: command rule {name} needs a positive integer version"
        ));
    }
    if !valid_executable(&rule.executable) {
        return Err(format!(
            "forge-session: command rule {name} names an invalid executable {:?}",
            rule.executable
        ));
    }
    let mut count = rule.creates.len();
    for sequence in rule
        .creates
        .iter()
        .chain(rule.references.subcommands.iter())
        .chain(rule.api_requests.subcommands.iter())
    {
        if sequence.is_empty() || !sequence.iter().all(|word| valid_subcommand(word)) {
            return Err(format!(
                "forge-session: command rule {name} names an invalid subcommand {sequence:?}"
            ));
        }
    }
    count += rule.references.subcommands.len() + rule.api_requests.subcommands.len();
    if count == 0 {
        return Err(format!(
            "forge-session: command rule {name} names no subcommand"
        ));
    }
    for group in [&rule.references, &rule.api_requests] {
        for option in group.value_options.iter().chain(group.flag_options.iter()) {
            if !valid_option(option) {
                return Err(format!(
                    "forge-session: command rule {name} names an invalid option {option:?}"
                ));
            }
        }
        if group
            .value_options
            .iter()
            .any(|option| group.flag_options.contains(option))
        {
            return Err(format!(
                "forge-session: command rule {name} names an option as both value and flag"
            ));
        }
    }
    if rule.change_request_path.is_empty()
        || rule.url_members.iter().any(|member| member.is_empty())
    {
        return Err(format!(
            "forge-session: command rule {name} names an empty URL matcher"
        ));
    }
    Ok(())
}

/// Binding evidence a shell command and its result can carry.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommandEvidence {
    pub urls: Option<BindingOrigin>,
    pub pushes: bool,
    pub named: Vec<String>,
    pub rules: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PushedRef {
    pub remote: String,
    pub branch: String,
}

/// One branch and the latest event sequence that reported it pushed.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PushedBranch {
    pub remote: String,
    pub branch: String,
    pub seq: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BindingState {
    pub url: String,
    pub origin: BindingOrigin,
    pub dismissed: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PendingCommand {
    pub call_id: String,
    pub urls: Option<BindingOrigin>,
    pub pushes: bool,
    pub named: Vec<String>,
    pub rules: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ForgeChangeRequestsState {
    pub pending: Vec<PendingCommand>,
    pub bindings: Vec<BindingState>,
    pub pushes: Vec<PushedBranch>,
}

/// Read the command string of raw `bash`/`pwsh` tool arguments.
pub fn command_of(arguments_json: &str) -> Option<String> {
    let parsed: Value = serde_json::from_str(arguments_json).ok()?;
    command_in(&parsed)
}

pub fn command_in(args: &Value) -> Option<String> {
    args.get("command")
        .and_then(Value::as_str)
        .map(str::to_owned)
}

fn words(command: &str) -> Vec<String> {
    // Shell syntax recognition is deliberately lexical, not evaluative. Quotes
    // group words; backslash escapes one byte; operators terminate a simple command.
    let mut result = Vec::new();
    let mut current = String::new();
    let mut chars = command.chars().peekable();
    let mut quote = None;
    let mut escaped = false;
    while let Some(ch) = chars.next() {
        if escaped {
            current.push(ch);
            escaped = false;
            continue;
        }
        if ch == '\\' && quote != Some('\'') {
            escaped = true;
            continue;
        }
        if let Some(active) = quote {
            if ch == active {
                quote = None;
            } else {
                current.push(ch);
            }
            continue;
        }
        match ch {
            '\'' | '"' => quote = Some(ch),
            c if c.is_whitespace() => {
                if !current.is_empty() {
                    result.push(std::mem::take(&mut current));
                }
            }
            ';' | '|' | '&' => {
                if !current.is_empty() {
                    result.push(std::mem::take(&mut current));
                }
                break;
            }
            _ => current.push(ch),
        }
    }
    if !current.is_empty() {
        result.push(current);
    }
    result
}

fn strip_assignments_and_git_options(
    mut words: Vec<String>,
) -> (Vec<(String, String)>, Vec<String>) {
    let mut environment = Vec::new();
    while let Some(first) = words.first() {
        if let Some((name, value)) = first.split_once('=') {
            if !name.is_empty()
                && name
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
                && !name.as_bytes()[0].is_ascii_digit()
            {
                environment.push((name.into(), value.into()));
                words.remove(0);
                continue;
            }
        }
        break;
    }
    (environment, words)
}

fn parse_group(
    words: &[String],
    kind: ForgeCommandKind,
    group: &ForgeCommandGroup,
) -> Option<ForgeCommandArguments> {
    let mut positional = Vec::new();
    let mut values = Vec::new();
    let mut index = 0;
    while index < words.len() {
        let word = &words[index];
        if word == "--" {
            positional.extend(words[index + 1..].iter().cloned());
            break;
        }
        if let Some(option) = word.strip_prefix("--").filter(|_| word.contains('=')) {
            let (option, value) = option.split_once('=')?;
            let option = format!("--{option}");
            if !group.value_options.contains(&option) {
                return None;
            }
            values.push((option, value.into()));
        } else if word.starts_with('-') && word.len() > 1 {
            let (option, inline) = if word.starts_with("--") {
                (word.clone(), None)
            } else {
                (word[..2].into(), (word.len() > 2).then(|| word[2..].into()))
            };
            if group.value_options.contains(&option) {
                if let Some(inline) = inline {
                    values.push((option, inline));
                } else {
                    index += 1;
                    values.push((option, words.get(index)?.clone()));
                }
            } else if !group.flag_options.contains(&option) {
                return None;
            }
        } else {
            positional.push(word.clone());
        }
        index += 1;
    }
    let subcommand = group
        .subcommands
        .iter()
        .find(|sequence| {
            sequence
                .iter()
                .enumerate()
                .all(|(index, word)| positional.get(index) == Some(word))
        })?
        .clone();
    Some(ForgeCommandArguments {
        kind,
        subcommand: subcommand.clone(),
        operands: positional[subcommand.len()..].to_vec(),
        values,
    })
}

fn starts_with_sequence(words: &[String], sequence: &[String]) -> bool {
    words.len() >= sequence.len() && words[..sequence.len()] == sequence[..]
}

/// Compiled immutable view of one registered rule set.
pub struct CommandRules {
    pub version: u64,
    rules: Vec<ForgeCommandRule>,
}

impl CommandRules {
    pub fn compile(rules: Vec<ForgeCommandRule>) -> Result<Self, String> {
        for rule in &rules {
            validate_rule(rule)?;
        }
        let mut identities = rules
            .iter()
            .map(|rule| format!("{}@{}", rule.id, rule.version))
            .collect::<Vec<_>>();
        identities.sort();
        let hash = fnv1a(&identities.join("\n")) as u64;
        Ok(Self {
            version: FORGE_CHANGE_REQUESTS_VERSION
                .saturating_mul(1_u64 << 32)
                .wrapping_add(hash),
            rules,
        })
    }

    /// A cheap raw-arguments gate equivalent to the TypeScript regexp hint.
    pub fn hint_matches(&self, arguments: &str) -> bool {
        arguments.contains("push")
            || self
                .rules
                .iter()
                .any(|rule| arguments.contains(&rule.executable))
    }

    /// Classify a shell command without evaluating it.
    pub fn evidence(&self, command: &str) -> Option<CommandEvidence> {
        let (_, words) = strip_assignments_and_git_options(words(command));
        if words.is_empty() {
            return None;
        }
        let mut evidence = CommandEvidence::default();
        if is_git_push(&words) {
            evidence.pushes = true;
        }
        let executable_index = words
            .iter()
            .position(|word| !word.contains('=') || word.starts_with('-'))
            .unwrap_or(0);
        let executable = words.get(executable_index)?.rsplit('/').next()?.to_owned();
        let after = &words[executable_index + 1..];
        for rule in &self.rules {
            if rule.executable != executable {
                continue;
            }
            let mut matched = false;
            if rule
                .creates
                .iter()
                .any(|sequence| starts_with_sequence(after, sequence))
            {
                evidence.urls = Some(BindingOrigin::Created);
                matched = true;
            }
            for (kind, group) in [
                (ForgeCommandKind::Reference, &rule.references),
                (ForgeCommandKind::ApiRequest, &rule.api_requests),
            ] {
                if let Some(arguments) = parse_group(after, kind, group) {
                    if kind == ForgeCommandKind::Reference && evidence.urls.is_none() {
                        evidence.urls = Some(BindingOrigin::Referenced);
                    }
                    if let Some(selection) = (rule.select)(&arguments) {
                        match selection {
                            ForgeCommandSelection::Url(url) => evidence.named.push(url),
                            ForgeCommandSelection::Lookup(words) => {
                                evidence.named.push(format!("lookup:{}", words.join(" ")))
                            }
                        }
                    }
                    matched = true;
                }
            }
            if matched && !evidence.rules.contains(&rule.id) {
                evidence.rules.push(rule.id.clone());
            }
        }
        (evidence.urls.is_some() || evidence.pushes || !evidence.named.is_empty())
            .then_some(evidence)
    }

    /// URLs printed by a result for the command's own evidence. Creation output
    /// accepts any provider page URL. Reference output accepts `url:`/bare lines
    /// and configured JSON URL members, stopping bare-line scanning at `--`.
    pub fn printed(&self, text: &str, evidence: &CommandEvidence) -> Vec<String> {
        let mut urls = Vec::new();
        let mut push = |url: &str| {
            if !urls.iter().any(|existing| existing == url) {
                urls.push(url.to_owned())
            }
        };
        for rule in &self.rules {
            if !evidence.rules.contains(&rule.id) {
                continue;
            }
            if evidence.urls == Some(BindingOrigin::Created) {
                for url in find_urls_with_suffix(text, &rule.change_request_path) {
                    push(&url);
                }
            } else {
                for line in text.lines() {
                    if line == "--" {
                        break;
                    }
                    let trimmed = line.trim();
                    if let Some(rest) = trimmed
                        .strip_prefix("url:")
                        .map(str::trim)
                        .or_else(|| trimmed.strip_prefix("url=").map(str::trim))
                    {
                        if rest.starts_with("http") && rest.contains(&rule.change_request_path) {
                            push(rest);
                        }
                    } else if trimmed.starts_with("http")
                        && trimmed.contains(&rule.change_request_path)
                        && !trimmed.contains(char::is_whitespace)
                    {
                        push(trimmed);
                    }
                }
                for member in &rule.url_members {
                    for url in find_member_urls(text, member, &rule.change_request_path) {
                        push(&url);
                    }
                }
            }
        }
        urls
    }

    pub fn lookup_url(&self, text: &str, rule_id: &str) -> Option<String> {
        let rule = self.rules.iter().find(|rule| rule.id == rule_id)?;
        let trimmed = text.trim();
        (trimmed.starts_with("http")
            && trimmed.contains(&rule.change_request_path)
            && !trimmed.contains(char::is_whitespace))
        .then(|| trimmed.to_owned())
    }
}

fn find_urls_with_suffix(text: &str, suffix: &str) -> Vec<String> {
    text.split_whitespace()
        .filter_map(|word| {
            let word =
                word.trim_matches(|ch| matches!(ch, '"' | '\'' | '<' | '>' | '(' | ')' | ','));
            (word.starts_with("http") && word.contains(suffix)).then(|| word.to_owned())
        })
        .collect()
}

fn find_member_urls(text: &str, member: &str, suffix: &str) -> Vec<String> {
    let needle = format!("\"{member}\"");
    let mut found = Vec::new();
    let mut offset = 0;
    while let Some(index) = text[offset..].find(&needle) {
        let start = offset + index + needle.len();
        let rest = &text[start..];
        let rest = rest.trim_start_matches(|ch: char| ch == ':' || ch == '"' || ch.is_whitespace());
        let end = rest.find('"').unwrap_or(0);
        let value = &rest[..end];
        if value.starts_with("http") && value.contains(suffix) {
            found.push(value.to_owned());
        }
        offset = start + 1;
    }
    found
}

fn is_git_push(words: &[String]) -> bool {
    if words
        .first()
        .is_some_and(|word| word.rsplit('/').next() == Some("git"))
    {
        let mut index = 1;
        while index < words.len() {
            let word = &words[index];
            if word == "push" {
                return true;
            }
            if word == "-C" || word == "-c" {
                index += 2;
                continue;
            }
            if word.starts_with("--") {
                index += 1;
                continue;
            }
            return false;
        }
    }
    false
}

/// Find branches that `git push` output reports as created, updated, forced,
/// or already up to date. Each ref line belongs to the nearest preceding `To`.
pub fn pushed_branches(text: &str) -> Vec<PushedRef> {
    let mut pushed = Vec::new();
    let mut remote: Option<&str> = None;
    for line in text.lines() {
        if let Some(target) = line.strip_prefix("To ") {
            remote = target.split_whitespace().next();
            continue;
        }
        let Some(remote) = remote else { continue };
        let Some(rest) = line.strip_prefix(' ') else {
            continue;
        };
        if !rest.starts_with([' ', '+', '*', '=']) {
            continue;
        }
        let rest = rest[1..].trim_start();
        let Some((summary, refs)) = rest.split_once(' ') else {
            continue;
        };
        if summary == "[new tag]" {
            continue;
        }
        let Some((_, destination)) = refs.rsplit_once(" -> ") else {
            continue;
        };
        let destination = destination.split(' ').next().unwrap_or(destination);
        let branch = destination
            .strip_prefix("refs/heads/")
            .unwrap_or(destination);
        if branch.starts_with("refs/") {
            continue;
        }
        let entry = PushedRef {
            remote: remote.into(),
            branch: branch.into(),
        };
        if !pushed.contains(&entry) {
            pushed.push(entry);
        }
    }
    pushed
}

pub fn same_change_request_url(left: &str, right: &str) -> bool {
    fn identity(url: &str) -> String {
        url.trim_start_matches("http://")
            .trim_start_matches("https://")
            .split(['?', '#'])
            .next()
            .unwrap_or(url)
            .trim_end_matches('/')
            .to_ascii_lowercase()
    }
    identity(left) == identity(right)
}

fn bind(bindings: &[BindingState], urls: &[String], origin: BindingOrigin) -> Vec<BindingState> {
    let mut next = bindings.to_vec();
    for url in urls {
        if !next
            .iter()
            .any(|binding| same_change_request_url(&binding.url, url))
        {
            next.push(BindingState {
                url: url.clone(),
                origin,
                dismissed: false,
            });
        }
    }
    next
}

fn record_pushes(pushes: &[PushedBranch], pushed: Vec<PushedRef>, seq: u64) -> Vec<PushedBranch> {
    if pushed.is_empty() {
        return pushes.to_vec();
    }
    let mut next = pushes
        .iter()
        .filter(|entry| {
            !pushed.iter().any(|reference| {
                reference.remote == entry.remote && reference.branch == entry.branch
            })
        })
        .cloned()
        .collect::<Vec<_>>();
    next.extend(pushed.into_iter().map(|reference| PushedBranch {
        remote: reference.remote,
        branch: reference.branch,
        seq,
    }));
    next
}

fn extract_text_content(content: &Value) -> String {
    content
        .as_array()
        .map(|blocks| {
            blocks
                .iter()
                .filter_map(|block| {
                    (block.get("type").and_then(Value::as_str) == Some("text"))
                        .then(|| block.get("text").and_then(Value::as_str).unwrap_or(""))
                })
                .collect::<Vec<_>>()
                .join("\n")
        })
        .unwrap_or_default()
}

fn settle(
    state: &ForgeChangeRequestsState,
    evidence: &CommandEvidence,
    text: &str,
    seq: u64,
    rules: &CommandRules,
) -> ForgeChangeRequestsState {
    let urls = evidence.urls.map(|origin| {
        let mut all = evidence.named.clone();
        all.extend(rules.printed(text, evidence));
        (all, origin)
    });
    let bindings = urls.map_or_else(
        || state.bindings.clone(),
        |(urls, origin)| bind(&state.bindings, &urls, origin),
    );
    let pushes = if evidence.pushes {
        record_pushes(&state.pushes, pushed_branches(text), seq)
    } else {
        state.pushes.clone()
    };
    ForgeChangeRequestsState {
        pending: state.pending.clone(),
        bindings,
        pushes,
    }
}

fn apply_record(mut state: ForgeChangeRequestsState, event: &Value) -> ForgeChangeRequestsState {
    if event.get("type").and_then(Value::as_str) != Some(BINDING_RECORD) {
        return state;
    }
    let data = event.get("data").cloned().unwrap_or(Value::Null);
    let action = data.get("action").and_then(Value::as_str).unwrap_or("");
    let url = data.get("url").and_then(Value::as_str).unwrap_or("");
    if !url.starts_with("http") {
        return state;
    }
    let index = state
        .bindings
        .iter()
        .position(|binding| same_change_request_url(&binding.url, url));
    match action {
        "reference" if index.is_none() => {
            state.bindings = bind(&state.bindings, &[url.into()], BindingOrigin::Referenced)
        }
        "discover" if index.is_none() => {
            state.bindings = bind(&state.bindings, &[url.into()], BindingOrigin::Discovered)
        }
        "track" => {
            if let Some(index) = index {
                state.bindings[index].dismissed = false;
            } else {
                state.bindings = bind(&state.bindings, &[url.into()], BindingOrigin::Tracked);
            }
        }
        "dismiss" => {
            if let Some(index) = index.filter(|index| !state.bindings[*index].dismissed) {
                state.bindings[index].dismissed = true;
            }
        }
        _ => {}
    }
    state
}

/// Apply one Session event to the projection state. Unknown events fold only
/// through plugin-record recognition, exactly like the TypeScript projection.
pub fn apply_forge_change_request_event(
    mut state: ForgeChangeRequestsState,
    event: &Value,
    rules: &CommandRules,
) -> ForgeChangeRequestsState {
    match event.get("type").and_then(Value::as_str).unwrap_or("") {
        "tool/call" => {
            let data = event.get("data").cloned().unwrap_or(Value::Null);
            let name = data.get("name").and_then(Value::as_str).unwrap_or("");
            if !matches!(name, "bash" | "pwsh") {
                return state;
            }
            let arguments = data.get("arguments").and_then(Value::as_str).unwrap_or("");
            if !rules.hint_matches(arguments) {
                return state;
            }
            let Some(command) = command_of(arguments) else {
                return state;
            };
            let Some(evidence) = rules.evidence(&command) else {
                return state;
            };
            state.pending.push(PendingCommand {
                call_id: data
                    .get("callId")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .into(),
                urls: evidence.urls,
                pushes: evidence.pushes,
                named: evidence.named,
                rules: evidence.rules,
            });
            state
        }
        "tool/result" => {
            let data = event.get("data").cloned().unwrap_or(Value::Null);
            let call_id = data
                .get("message")
                .and_then(|x| x.get("toolCallId"))
                .and_then(Value::as_str)
                .unwrap_or_default();
            let Some(position) = state
                .pending
                .iter()
                .position(|entry| entry.call_id == call_id)
            else {
                return state;
            };
            let pending = state.pending.remove(position);
            if data
                .get("message")
                .and_then(|x| x.get("isError"))
                .and_then(Value::as_bool)
                == Some(true)
            {
                return state;
            }
            let evidence = CommandEvidence {
                urls: pending.urls,
                pushes: pending.pushes,
                named: pending.named,
                rules: pending.rules,
            };
            let text = extract_text_content(
                data.get("message")
                    .and_then(|x| x.get("content"))
                    .unwrap_or(&Value::Null),
            );
            let mut settled = settle(
                &state,
                &evidence,
                &text,
                event.get("seq").and_then(Value::as_u64).unwrap_or(0),
                rules,
            );
            settled.pending = state.pending;
            settled
        }
        "tool/ptc-dispatch" => {
            let data = event.get("data").cloned().unwrap_or(Value::Null);
            let name = data.get("name").and_then(Value::as_str).unwrap_or("");
            if !matches!(name, "bash" | "pwsh")
                || data.get("isError").and_then(Value::as_bool) == Some(true)
            {
                return state;
            }
            let Some(command) = data.get("arguments").and_then(command_in) else {
                return state;
            };
            if !rules.hint_matches(&command) {
                return state;
            }
            let Some(evidence) = rules.evidence(&command) else {
                return state;
            };
            let text = extract_text_content(data.get("content").unwrap_or(&Value::Null));
            settle(
                &state,
                &evidence,
                &text,
                event.get("seq").and_then(Value::as_u64).unwrap_or(0),
                rules,
            )
        }
        "turn/end" => {
            state.pending.clear();
            state
        }
        _ => apply_record(state, event),
    }
}

/// FNV-1a over UTF-16 code units, matching the JavaScript folding version hash.
pub fn fnv1a(text: &str) -> u32 {
    let mut value = 0x811c9dc5_u32;
    for unit in text.encode_utf16() {
        value = (value ^ u32::from(unit)).wrapping_mul(0x01000193);
    }
    value
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_pushed_branches() {
        let text = "To github.com:o/r.git\n * refs/heads/a:refs/heads/b abc..def  b -> c\n   [new tag] x -> tag\n";
        assert_eq!(
            pushed_branches(text),
            vec![PushedRef {
                remote: "github.com:o/r.git".into(),
                branch: "c".into()
            }]
        );
    }

    #[test]
    fn url_identity_ignores_scheme_case_query_and_slash() {
        assert!(same_change_request_url(
            "https://GitHub.com/O/R/pull/1#x",
            "http://github.com/o/r/pull/1/"
        ));
    }

    #[test]
    fn binding_records_restore_and_dismiss() {
        let mut state = ForgeChangeRequestsState::default();
        let track = serde_json::json!({"type":BINDING_RECORD,"data":{"action":"track","url":"https://github.com/o/r/pull/1"}});
        state = apply_record(state, &track);
        assert_eq!(state.bindings[0].origin, BindingOrigin::Tracked);
        let dismiss = serde_json::json!({"type":BINDING_RECORD,"data":{"action":"dismiss","url":"https://github.com/o/r/pull/1#x"}});
        state = apply_record(state, &dismiss);
        assert!(state.bindings[0].dismissed);
        state = apply_record(state, &track);
        assert!(!state.bindings[0].dismissed);
    }
}
