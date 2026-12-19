#![forbid(unsafe_code)]

pub mod changes;
pub mod codex;
pub mod seat;

use base64::{Engine as _, engine::general_purpose};
use serde::{Deserialize, Serialize};
use std::fmt::Write as _;

pub const APP_ID: u64 = 4_605_060;
pub const INSTALLATION_ID: u64 = 153_964_219;
pub const OPS_REPOSITORY: &str = "isp-insoft-gmbh/isp-golem-xiv-ops";
pub const REQUEST_BYTES_MAX: usize = 24_000;
pub const OUTPUT_BYTES_MAX: usize = 1_048_576;
pub type Result<T> = std::result::Result<T, &'static str>;

/// Final provider failures, named only by fixed reasons: the agent container maps provider
/// text to a class and passes no provider text, only the model token a Codex reroute names.
/// The coordinator may retry the first two as fresh runs.
pub const PROVIDER_UNAVAILABLE: &str = "provider temporarily unavailable";
pub const USAGE_LIMIT: &str = "seat usage limit reached";
pub const SIGN_IN_REJECTED: &str = "seat sign-in rejected by provider; register the seat again";

/// The fixed reason for a failure class the agent container reported; `other` has none.
pub(crate) fn failure_reason(class: Option<&str>) -> Option<&'static str> {
    match class? {
        "transient" => Some(PROVIDER_UNAVAILABLE),
        "quota" => Some(USAGE_LIMIT),
        "auth" => Some(SIGN_IN_REJECTED),
        _ => None,
    }
}

/// What the provider did at the end of an agent run, beside the judged result.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct ProviderStop {
    /// The provider failure a run out of time ended in: [`PROVIDER_UNAVAILABLE`],
    /// [`USAGE_LIMIT`] or [`SIGN_IN_REJECTED`] from any harness's final failure record, or
    /// [`PROVIDER_UNAVAILABLE`] when Codex 0.179, which retries a lost connection without bound,
    /// was still reconnecting. The result is then the ordinary incomplete one, as the timeout
    /// promise says, so verified partial work still publishes. Only when the agent left no
    /// candidate changes does the run end in this failure instead: a transient or quota one is
    /// retried, a sign-in one blocks. Other failures at the deadline keep their error. A Claude or
    /// Pi timeout during their own provider retries, with no final failure record, stays the
    /// plain incomplete result.
    pub at_deadline: Option<&'static str>,
    /// The provider's quota reset in Unix seconds for a usage-limit result, including one at the
    /// deadline: only structured data the agent container passed, never inferred from text.
    pub resume_at: Option<u64>,
}

/// Whether a run error is a classified provider failure rather than a generic one.
#[must_use]
pub fn provider_failure(error: &str) -> bool {
    [PROVIDER_UNAVAILABLE, USAGE_LIMIT, SIGN_IN_REJECTED].contains(&error)
}

/// Reject workflow reruns before credentials or agent preparation are reached.
///
/// # Errors
///
/// Rejects every attempt other than the initial GitHub Actions run.
pub fn initial_workflow_attempt(attempt: &str) -> Result<()> {
    if attempt == "1" {
        Ok(())
    } else {
        Err("workflow rerun refused before agent access")
    }
}

/// (provider, harness) pairs this runner executes; the router must dispatch only these.
pub const RUNNER_PAIRS: [(&str, &str); 4] = [
    ("anthropic", "claude"),
    ("anthropic", "pi"),
    ("openai-codex", "codex"),
    ("openai-codex", "pi"),
];

/// Whether this runner executes the choice, with a model that is one safe CLI argument.
#[must_use]
pub fn runner_executes(provider: &str, harness: &str, model: Option<&str>) -> bool {
    RUNNER_PAIRS.contains(&(provider, harness))
        && model.is_none_or(|model| valid_model(model) && !model.starts_with('-'))
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct DispatchV1 {
    pub version: u8,
    pub delivery_id: String,
    pub repository_id: u64,
    pub repository: String,
    pub head_sha: String,
    pub golem: String,
    pub issue_number: Option<u64>,
    pub comment_id: Option<u64>,
    pub actor_id: Option<u64>,
    pub actor_login: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trigger: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub verify: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub queue_generation: Option<String>,
    /// What was asked for, what is used, and why; present only when the seat choice fell back.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fallback: Option<String>,
    pub seat_login: String,
    pub provider: String,
    pub harness: String,
    pub model: Option<String>,
    pub timeout_seconds: u64,
    pub instructions: String,
    pub check_run_id: u64,
    /// Why a refreshed sign-in was not written back; set by the runner, never dispatched.
    #[serde(skip)]
    pub seat_note: std::cell::Cell<Option<&'static str>>,
    /// Final outcome and model of the last completed check update; set by the runner.
    #[serde(skip)]
    pub published: std::cell::RefCell<Option<CompletedCheck>>,
    /// The provider's quota reset in Unix seconds, when the harness reported it as data.
    #[serde(skip)]
    pub resume_at: std::cell::Cell<Option<u64>>,
}

#[derive(Debug, PartialEq, Eq)]
pub struct CompletedCheck {
    pub outcome: String,
    pub model: String,
    pub link: Option<router::RunLink>,
    /// For `retrying`, the UTC minute the fresh run is due; otherwise the update time is used.
    pub at: Option<String>,
}

fn identifier(value: &str, maximum: usize) -> bool {
    !value.is_empty()
        && value.len() <= maximum
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
        && !value.starts_with('-')
        && !value.ends_with('-')
        && !value.contains("--")
}

impl DispatchV1 {
    /// Validate again at the credential boundary, independently of router validation.
    ///
    /// # Errors
    /// Rejects malformed, oversized, unsupported, or inconsistent dispatches.
    pub fn parse(json: &str, repository: &str, golem: &str) -> Result<Self> {
        if json.len() > REQUEST_BYTES_MAX {
            return Err("request exceeds limit");
        }
        let request: Self = serde_json::from_str(json).map_err(|_| "invalid dispatch JSON")?;
        let (owner, repository_name) = request
            .repository
            .split_once('/')
            .ok_or("repository must be owner/name")?;
        let delivery_valid = request.delivery_id.len() == 36
            && request
                .delivery_id
                .bytes()
                .enumerate()
                .all(|(index, byte)| {
                    if [8, 13, 18, 23].contains(&index) {
                        byte == b'-'
                    } else {
                        byte.is_ascii_hexdigit()
                    }
                });
        let raw: serde_json::Value =
            serde_json::from_str(json).map_err(|_| "invalid dispatch JSON")?;
        if request.version == 1
            && [
                "trigger",
                "branch",
                "verify",
                "owner",
                "queue_generation",
                "fallback",
            ]
            .iter()
            .any(|field| raw.get(field).is_some())
        {
            return Err("version 1 cannot contain version 2 fields");
        }
        request.validate_context()?;
        if !matches!(request.version, 1..=3)
            || !delivery_valid
            || owner != "isp-insoft-gmbh"
            || !identifier(owner, 39)
            || repository_name.is_empty()
            || repository_name.len() > 100
            || !repository_name
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || b"-_.".contains(&byte))
            || repository != request.repository
            || golem != request.golem
            || !router::valid_golem_name(&request.golem)
            || request.head_sha.len() != 40
            || !request
                .head_sha
                .bytes()
                .all(|byte| byte.is_ascii_hexdigit())
            || !identifier(&request.seat_login, 39)
            || !runner_executes(&request.provider, &request.harness, request.model.as_deref())
            // pi and codex run writable golems only; the read-only v1 protocol stays on claude.
            || (request.harness != "claude" && request.version == 1)
            || request.fallback.as_ref().is_some_and(|fallback| {
                fallback.trim().is_empty()
                    || fallback.len() > 512
                    || fallback.chars().any(char::is_control)
            })
            || !(1..=18_000).contains(&request.timeout_seconds)
            || request.instructions.len() > 16_384
            || request.instructions.contains('\0')
            || [request.repository_id, request.check_run_id].contains(&0)
            || [request.issue_number, request.comment_id, request.actor_id].contains(&Some(0))
        {
            return Err("unsupported or inconsistent dispatch");
        }
        Ok(request)
    }

    fn validate_context(&self) -> Result<()> {
        let actor = self.actor_login.as_deref();
        if self.actor_id.is_some() != actor.is_some()
            || actor.is_some_and(|login| {
                !(identifier(login, 39)
                    || (self.trigger.as_deref() == Some("event")
                        && login
                            .strip_suffix("[bot]")
                            .is_some_and(|name| identifier(name, 39))))
            })
            || (self.comment_id.is_some() && self.issue_number.is_none())
        {
            return Err("invalid dispatch context");
        }
        if self.version >= 2 {
            let valid_trigger = if self.version == 3 {
                matches!(self.trigger.as_deref(), Some("manual" | "schedule"))
                    && self.instructions.is_empty()
                    && self.issue_number.is_none()
                    && self.comment_id.is_none()
                    && self.verify.is_none()
                    && self.provider == "anthropic"
                    && matches!(self.harness.as_str(), "claude" | "pi")
            } else {
                matches!(
                    self.trigger.as_deref(),
                    Some("mention" | "dashboard" | "event" | "schedule")
                )
            };
            if !valid_trigger
                || self
                    .branch
                    .as_deref()
                    .is_none_or(|branch| !valid_branch(branch))
                || self
                    .queue_generation
                    .as_deref()
                    .is_none_or(|id| !router::valid_delivery(id))
                || self
                    .owner
                    .as_deref()
                    .is_some_and(|owner| !identifier(owner, 39))
                || self.verify.as_deref().is_some_and(|command| {
                    command.trim().is_empty()
                        || command.len() > 4096
                        || command.chars().any(char::is_control)
                })
            {
                return Err("invalid version 2 dispatch");
            }
            if self.trigger.as_deref() == Some("schedule")
                && (self.owner.is_none() || self.actor_id.is_some() || self.comment_id.is_some())
            {
                return Err("invalid scheduled context");
            }
        }
        if self.version == 3 && self.trigger.as_deref() == Some("manual") {
            if self.actor_id.is_none() || actor != Some(&self.seat_login) {
                return Err("invalid manual credential context");
            }
        } else if self.human() {
            // A dashboard run box has no comment; the dashboard issue is the trigger context.
            if self.issue_number.is_none()
                || self.comment_id.is_some() == self.dashboard()
                || self.actor_id.is_none()
                || actor.is_none_or(|login| !login.eq_ignore_ascii_case(&self.seat_login))
            {
                return Err("human dispatch requires actor seat and comment");
            }
        } else {
            let actor_seat = self.trigger.as_deref() == Some("event")
                && actor.is_some_and(|login| {
                    identifier(login, 39) && login.eq_ignore_ascii_case(&self.seat_login)
                });
            let owner_seat = self
                .owner
                .as_deref()
                .is_some_and(|owner| owner.eq_ignore_ascii_case(&self.seat_login));
            if self.owner.is_none() || !(actor_seat || owner_seat) {
                return Err("unattended dispatch requires actor or owner seat");
            }
        }
        Ok(())
    }

    /// Started by a person, who pays with their own seat and is always answered.
    #[must_use]
    pub fn human(&self) -> bool {
        self.version == 1 || matches!(self.trigger.as_deref(), Some("mention" | "dashboard"))
    }

    /// Started by ticking a run box in the dashboard issue.
    #[must_use]
    pub fn dashboard(&self) -> bool {
        self.version == 2 && self.trigger.as_deref() == Some("dashboard")
    }

    #[must_use]
    pub fn branch_name(&self) -> String {
        self.branch
            .clone()
            .unwrap_or_else(|| format!("golems/{}", self.golem))
    }

    /// # Errors
    /// Rejects invalid definitions or dispatch settings not matching the pinned definition.
    pub fn validate_definition(&self, document: &str) -> Result<()> {
        let definition = router::parse_golem(&self.golem, document);
        let valid = if self.version == 3 {
            definition.requests_credentials()
                && definition
                    .errors
                    .iter()
                    .all(|error| error == router::CREDENTIAL_PROFILES_UNAVAILABLE)
        } else {
            definition.errors.is_empty()
        };
        if !valid {
            return Err("invalid golem definition");
        }
        let timeout = definition
            .timeout_seconds()
            .ok_or("invalid definition timeout")?;
        let front = definition.frontmatter;
        // The router's choice for a payer whose seat is at this provider: the golem's own
        // preference, or exactly the fallback it names. The runner cannot see the other seats.
        let expected = router::choose_seat(&front, &[self.provider.as_str()], None)
            .ok_or("dispatch differs from definition")?;
        if u64::from(timeout) != self.timeout_seconds
            || expected.provider != self.provider
            || expected.harness != self.harness
            || expected.model != self.model
            || expected.fallback != self.fallback
        {
            return Err("dispatch differs from definition");
        }
        if self.version >= 2
            && (front
                .branch
                .unwrap_or_else(|| format!("golems/{}", self.golem))
                != self.branch_name()
                || front.verify != self.verify
                || front.owner != self.owner
                || (self.trigger.as_deref() == Some("event") && front.triggers.is_empty())
                || (self.trigger.as_deref() == Some("schedule") && front.schedule.is_none()))
        {
            return Err("version 2 dispatch differs from definition");
        }
        Ok(())
    }

    #[must_use]
    pub fn seat_secret_name(&self) -> String {
        format!(
            "SEAT_{}__{}",
            self.seat_login.to_ascii_uppercase().replace('-', "_"),
            self.provider.to_ascii_uppercase().replace('-', "_")
        )
    }

    #[must_use]
    pub fn log_url(&self, run_id: &str) -> String {
        format!("https://github.com/{OPS_REPOSITORY}/actions/runs/{run_id}")
    }

    #[must_use]
    pub fn summary(&self, outcome: &str, model: &str, run_id: &str) -> String {
        format!(
            "outcome: {outcome}\nseat: {}/{}\nharness: {}\nmodel: {model}\nbudget: {}s\nlog: {}{}{}",
            self.seat_login,
            self.provider,
            self.harness,
            self.timeout_seconds,
            self.log_url(run_id),
            self.seat_note.get().map_or_default(|note| format!(
                "\nseat refresh: not written back ({note}); the next run may need a new sign-in"
            )),
            self.fallback_line("\n")
        )
    }

    /// `fallback: <what was asked, used, why>` after `separator`, or nothing without fallback.
    #[must_use]
    pub fn fallback_line(&self, separator: &str) -> String {
        self.fallback
            .as_deref()
            .map_or_default(|fallback| format!("{separator}fallback: {fallback}"))
    }

    #[must_use]
    pub fn reply(&self, output: &str) -> String {
        // The dashboard issue is shared, so its replies name the person who ticked the box.
        let to = match self.actor_login.as_deref() {
            Some(actor) if self.dashboard() => format!("@{actor} "),
            _ => String::new(),
        };
        format!(
            "<!-- isp-golem-xiv kind=reply golem={} -->\n\n{to}{output}{}",
            self.golem,
            self.fallback_line("\n\n")
        )
    }
}

// Match Git ref rules without invoking Git on untrusted arguments.
#[allow(clippy::case_sensitive_file_extension_comparisons)]
fn valid_branch(branch: &str) -> bool {
    !branch.is_empty()
        && branch.len() <= 200
        && branch != "@"
        && !branch.contains("..")
        && !branch.contains("@{")
        && branch
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"/_-.".contains(&byte))
        && branch.split('/').all(|part| {
            !part.is_empty()
                && !part.starts_with('.')
                && !part.ends_with('.')
                && !part.ends_with(".lock")
        })
}

/// Fail closed on handled secrets, common encodings, and recognizable credential formats.
/// This is defense in depth, not protection against arbitrary covert encodings.
#[derive(Default)]
pub struct OutputGuard {
    variants: Vec<String>,
}

impl OutputGuard {
    pub fn add(&mut self, secret: &str) {
        if secret.len() < 8 {
            return;
        }
        self.variants.push(secret.to_owned());
        for line in secret
            .lines()
            .filter(|line| line.len() >= 16 && !line.starts_with("-----"))
        {
            self.variants.push(line.to_owned());
        }
        self.variants.push(general_purpose::STANDARD.encode(secret));
        self.variants
            .push(general_purpose::STANDARD_NO_PAD.encode(secret));
        self.variants
            .push(general_purpose::URL_SAFE_NO_PAD.encode(secret));
        for percent in [false, true] {
            let encoded = secret.bytes().fold(
                String::with_capacity(secret.len() * 3),
                |mut encoded, byte| {
                    if percent {
                        encoded.push('%');
                    }
                    let _written = write!(encoded, "{byte:02x}");
                    encoded
                },
            );
            self.variants.push(encoded);
        }
        if let Ok(escaped) = serde_json::to_string(secret) {
            let escaped = escaped.trim_matches('"');
            if escaped.len() >= 8 {
                self.variants.push(escaped.to_owned());
            }
        }
    }

    /// # Errors
    /// Rejects recognizable credentials or handled secrets in publication text.
    pub fn check(&self, output: &str) -> Result<()> {
        let lower = output.to_ascii_lowercase();
        if self
            .variants
            .iter()
            .any(|variant| lower.contains(&variant.to_ascii_lowercase()))
            || [
                "ghp_",
                "ghs_",
                "gho_",
                "ghu_",
                "ghr_",
                "github_pat_",
                "sk-ant-",
                "-----begin private key",
                "-----begin rsa private key",
                "authorization: bearer ",
            ]
            .iter()
            .any(|prefix| lower.contains(prefix))
        {
            return Err("credential detected; publication blocked");
        }
        Ok(())
    }
}

#[derive(Deserialize)]
struct ClaudeResult {
    #[serde(rename = "type")]
    message_type: String,
    subtype: String,
    is_error: bool,
    result: String,
    structured_output: Option<serde_json::Value>,
    #[serde(rename = "modelUsage")]
    model_usage: std::collections::BTreeMap<String, serde_json::Value>,
}

#[derive(Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum AgentDisposition {
    Completed,
    Blocked,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct WritableAnswer {
    pub(crate) disposition: AgentDisposition,
    pub(crate) message: String,
    pub(crate) commit_message: Option<CommitMessage>,
}

#[derive(Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct CommitMessage {
    pub subject: String,
    pub body: Option<String>,
}

impl std::fmt::Debug for CommitMessage {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("CommitMessage([withheld])")
    }
}

pub const WRITABLE_RESULT_SCHEMA: &str = include_str!("../codex-result-schema.json");

#[derive(Debug, PartialEq, Eq)]
pub struct AgentOutput {
    pub text: String,
    pub model: String,
    pub disposition: Option<AgentDisposition>,
    pub commit_message: Option<CommitMessage>,
}

/// # Errors
/// Rejects unsuccessful, malformed, oversized, empty, or credential-bearing results.
pub fn agent_result(stdout: &[u8], stderr: &[u8], guard: &OutputGuard) -> Result<AgentOutput> {
    guard.check(&String::from_utf8_lossy(stderr))?;
    let mut stream = HarnessStream::new("claude");
    stream.feed(stdout);
    stream.complete(None, false, guard, false)
}

/// Reduce JSONL to protocol state. Session retention never decides the outcome.
pub struct HarnessStream {
    line: Vec<u8>,
    protocol: Protocol,
    error: Option<&'static str>,
}

enum Protocol {
    Claude {
        terminal: Option<serde_json::Value>,
        models: std::collections::BTreeSet<String>,
    },
    Pi(PiStream),
    Codex(codex::Stream),
}

impl HarnessStream {
    #[must_use]
    pub fn new(harness: &str) -> Self {
        let protocol = match harness {
            "pi" => Protocol::Pi(PiStream::default()),
            "codex" => Protocol::Codex(codex::Stream::default()),
            _ => Protocol::Claude {
                terminal: None,
                models: std::collections::BTreeSet::new(),
            },
        };
        Self {
            line: Vec::new(),
            protocol,
            error: None,
        }
    }

    pub fn feed(&mut self, bytes: &[u8]) {
        for part in bytes.split_inclusive(|b| *b == b'\n') {
            if self.error.is_some() {
                return;
            }
            // One projected protocol frame, not the lifetime volume of tool output.
            if self.line.len() + part.len() > OUTPUT_BYTES_MAX {
                self.error = Some("oversized harness protocol record");
                return;
            }
            self.line.extend_from_slice(part);
            if part.ends_with(b"\n") {
                self.error = self.record(false).err();
                self.line.clear();
            }
        }
    }

    fn record(&mut self, cut: bool) -> Result<()> {
        if self.line.iter().all(u8::is_ascii_whitespace) {
            return Ok(());
        }
        let value: serde_json::Value = match serde_json::from_slice(&self.line) {
            Ok(value) => value,
            Err(error) if cut && error.is_eof() => return Ok(()),
            Err(_) => return Err("invalid harness result"),
        };
        match &mut self.protocol {
            Protocol::Codex(stream) => stream.record(&value),
            Protocol::Pi(stream) => stream.record(&value),
            Protocol::Claude { terminal, models } => {
                match value.get("type").and_then(serde_json::Value::as_str) {
                    Some("result") => {
                        if terminal.replace(value).is_some() {
                            return Err("duplicate harness result");
                        }
                    }
                    Some("assistant") => {
                        if let Some(model) = value
                            .pointer("/message/model")
                            .and_then(serde_json::Value::as_str)
                            && valid_model(model)
                            && models.len() < 8
                        {
                            models.insert(model.to_owned());
                        }
                    }
                    _ => {}
                }
                Ok(())
            }
        }
    }

    /// Like [`Self::finish`], plus what the provider did at the end; see [`ProviderStop`].
    pub fn finish_with_provider(
        mut self,
        model: Option<&str>,
        timed_out: bool,
        guard: &OutputGuard,
    ) -> (Result<AgentOutput>, ProviderStop) {
        // Read a final line without LF first, as `complete` would; a cleared line is a no-op there.
        if self.error.is_none() {
            self.error = self.record(timed_out).err();
            self.line.clear();
        }
        let reset = self.resume_at();
        let reconnecting =
            matches!(&self.protocol, Protocol::Codex(stream) if stream.reconnecting());
        let observed = timed_out.then(|| self.observed_model(model));
        let result = self.complete(model, timed_out, guard, true);
        let at_deadline = match &result {
            // Codex judges this incomplete itself.
            Ok(output) if timed_out && reconnecting && output.disposition.is_none() => {
                Some(PROVIDER_UNAVAILABLE)
            }
            Err(error) if timed_out && provider_failure(error) => Some(*error),
            _ => None,
        };
        let mut stop = ProviderStop {
            at_deadline,
            resume_at: reset
                .filter(|_| result == Err(USAGE_LIMIT) || at_deadline == Some(USAGE_LIMIT)),
        };
        let result = match (result, observed) {
            (Err(_), Some(observed)) if at_deadline.is_some() => {
                let output = observed.and_then(|model| incomplete(model, guard));
                // Without an observed model there is no incomplete result to stand in for.
                if output.is_err() {
                    stop = ProviderStop::default();
                }
                output
            }
            (result, _) => result,
        };
        (result, stop)
    }

    fn resume_at(&self) -> Option<u64> {
        let Protocol::Claude {
            terminal: Some(result),
            ..
        } = &self.protocol
        else {
            return None;
        };
        if result.get("failure").and_then(serde_json::Value::as_str) != Some("quota") {
            return None;
        }
        // The coordinator takes positive JavaScript-safe integers.
        result
            .get("resume_at")
            .and_then(serde_json::Value::as_u64)
            .filter(|at| (1..=9_007_199_254_740_991).contains(at))
    }

    /// # Errors
    /// Malformed protocol or missing, unsafe or ambiguous final report.
    pub fn finish(
        self,
        model: Option<&str>,
        timed_out: bool,
        guard: &OutputGuard,
    ) -> Result<AgentOutput> {
        self.complete(model, timed_out, guard, true)
    }

    fn complete(
        mut self,
        model: Option<&str>,
        timed_out: bool,
        guard: &OutputGuard,
        writable: bool,
    ) -> Result<AgentOutput> {
        if let Some(error) = self.error {
            return Err(error);
        }
        self.record(timed_out)?;
        match self.protocol {
            Protocol::Codex(stream) => stream.finish(guard, model, timed_out),
            Protocol::Pi(stream) => {
                if timed_out && stream.settled == 0 && stream.report.is_none() {
                    return incomplete(stream.observed_model()?, guard);
                }
                stream.completed(guard)
            }
            Protocol::Claude { terminal, models } => match terminal {
                Some(result)
                    if !timed_out
                        || result.get("is_error") != Some(&serde_json::Value::Bool(true))
                        || result.get("structured_output").is_some()
                        || !matches!(
                            result.get("subtype").and_then(serde_json::Value::as_str),
                            Some(
                                "error_during_execution"
                                    | "error_max_turns"
                                    | "error_max_budget_usd"
                                    | "error_max_structured_output_retries"
                            )
                        ) =>
                {
                    completed_agent_result(result, guard, writable)
                }
                None if !timed_out => Err("missing harness result"),
                terminal => incomplete(claude_models(terminal.as_ref(), &models)?, guard),
            },
        }
    }

    /// Every model this stream observed, as its incomplete result names them.
    fn observed_model(&self, requested: Option<&str>) -> Result<String> {
        match &self.protocol {
            Protocol::Codex(stream) => stream.model(requested),
            Protocol::Pi(stream) => stream.observed_model(),
            Protocol::Claude { terminal, models } => claude_models(terminal.as_ref(), models),
        }
    }
}

/// The models of Claude's assistant records and of its result's usage, if any.
fn claude_models(
    terminal: Option<&serde_json::Value>,
    models: &std::collections::BTreeSet<String>,
) -> Result<String> {
    let usage = terminal
        .and_then(|result| result.get("modelUsage"))
        .and_then(serde_json::Value::as_object)
        .into_iter()
        .flat_map(serde_json::Map::keys);
    let models: std::collections::BTreeSet<&String> = models.iter().chain(usage).collect();
    if models.len() > 8 || models.iter().any(|name| !valid_model(name)) {
        return Err("invalid observed model");
    }
    Ok(models
        .into_iter()
        .map(String::as_str)
        .collect::<Vec<_>>()
        .join(","))
}

// Intermediate assistant prose is not an approved report, even on timeout.
fn incomplete(model: String, guard: &OutputGuard) -> Result<AgentOutput> {
    guard.check(&model)?;
    Ok(AgentOutput {
        text: "Budget exhausted before a final answer was observed.".into(),
        model: if model.is_empty() {
            "unobserved".into()
        } else {
            model
        },
        disposition: None,
        commit_message: None,
    })
}

/// # Errors
/// Requires a successful, strictly typed writable result.
pub fn writable_agent_result(stdout: &[u8], guard: &OutputGuard) -> Result<AgentOutput> {
    writable_result("claude", None, false, stdout, guard)
}

/// # Errors
/// Rejects invalid terminal records even at the deadline.
pub fn partial_agent_result(stdout: &[u8], guard: &OutputGuard) -> Result<AgentOutput> {
    writable_result("claude", None, true, stdout, guard)
}

pub(crate) fn valid_model(model: &str) -> bool {
    !model.is_empty()
        && model != "unobserved"
        && model.len() <= 128
        && model
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"-._".contains(&byte))
}

fn completed_agent_result(
    result: serde_json::Value,
    guard: &OutputGuard,
    writable: bool,
) -> Result<AgentOutput> {
    guard.check(&result.to_string())?;
    // A classified failure decides before the strict shape, which a failed result may lack.
    // Only the writable filter classifies; the read-only protocol reads Claude unfiltered.
    if writable
        && (result.get("is_error") != Some(&serde_json::Value::Bool(false))
            || result.get("subtype").and_then(serde_json::Value::as_str) != Some("success"))
        && let Some(reason) =
            failure_reason(result.get("failure").and_then(serde_json::Value::as_str))
    {
        return Err(reason);
    }
    let result: ClaudeResult =
        serde_json::from_value(result).map_err(|_| "invalid harness result")?;

    if result.message_type != "result" || result.subtype != "success" || result.is_error {
        return Err("harness did not complete successfully");
    }
    let (text, disposition, commit_message) = if writable {
        let answer: WritableAnswer =
            serde_json::from_value(result.structured_output.ok_or("missing writable result")?)
                .map_err(|_| "invalid writable result")?;
        (
            answer.message,
            Some(answer.disposition),
            answer.commit_message,
        )
    } else {
        (result.result, None, None)
    };
    if text.trim().is_empty() || text.len() > 48_000 {
        return Err("empty or oversized reply");
    }
    if result.model_usage.is_empty()
        || result.model_usage.len() > 8
        || result.model_usage.keys().any(|model| !valid_model(model))
    {
        return Err("missing or invalid observed model usage");
    }
    let model = result
        .model_usage
        .keys()
        .cloned()
        .collect::<Vec<_>>()
        .join(",");
    guard.check(&text)?;
    guard.check(&model)?;
    Ok(AgentOutput {
        text,
        model,
        disposition,
        commit_message,
    })
}

/// Each harness's own writable protocol, after a normal exit or a timeout.
///
/// # Errors
/// Whatever that harness's strict protocol rejects.
pub fn writable_result(
    harness: &str,
    requested_model: Option<&str>,
    timed_out: bool,
    stdout: &[u8],

    guard: &OutputGuard,
) -> Result<AgentOutput> {
    let mut stream = HarnessStream::new(harness);
    stream.feed(stdout);
    stream.finish(requested_model, timed_out, guard)
}
/// The golem-owned Pi tool whose single successful call is the writable result.
pub const PI_REPORT_TOOL: &str = "golem_report";

/// Facts from the filtered Pi JSONL stream; prose never decides an outcome.
#[derive(Default)]
struct PiStream {
    models: std::collections::BTreeSet<String>,
    report: Option<serde_json::Value>,
    tools_after_report: bool,
    settled: usize,
    aborted: bool,
    last_stop: Option<String>,
    /// Fixed reason of the latest classified provider failure.
    failure: Option<&'static str>,
    pending: std::collections::BTreeMap<String, Option<serde_json::Value>>,
}

impl PiStream {
    fn record(&mut self, value: &serde_json::Value) -> Result<()> {
        let text = |key: &str| value.get(key).and_then(serde_json::Value::as_str);
        let report = text("toolName") == Some(PI_REPORT_TOOL);
        match text("type") {
            Some("message_end") => {
                let Some(message) = value.get("message").filter(|message| {
                    message.get("role").and_then(serde_json::Value::as_str) == Some("assistant")
                }) else {
                    return Ok(());
                };
                let field = |key: &str| message.get(key).and_then(serde_json::Value::as_str);
                if let Some(model) = field("responseModel").or_else(|| field("model")) {
                    if !valid_model(model) {
                        return Err("invalid observed model");
                    }
                    self.models.insert(model.to_owned());
                    if self.models.len() > 8 {
                        return Err("harness result exceeds limit");
                    }
                }
                self.last_stop = field("stopReason").map(str::to_owned);
                self.failure = failure_reason(text("failure"));
            }
            Some("tool_execution_start") => {
                self.tools_after_report |= self.report.is_some();
                let id = text("toolCallId").ok_or("invalid harness tool record")?;
                if report
                    && self
                        .pending
                        .insert(id.to_owned(), value.get("args").cloned())
                        .is_some()
                {
                    return Err("duplicate writable result");
                }
            }
            Some("tool_execution_end") if report => {
                let id = text("toolCallId").ok_or("invalid harness tool record")?;
                // Forget refused arguments immediately, keeping the call ID for replay detection.
                let args = self.pending.get_mut(id).and_then(Option::take);
                if value.get("isError") == Some(&serde_json::Value::Bool(false)) {
                    if self.report.is_some() {
                        return Err("invalid writable result");
                    }
                    self.report = Some(args.ok_or("invalid writable result")?);
                }
            }
            Some("agent_settled") => {
                self.settled += 1;
                self.aborted |= value.get("aborted") != Some(&serde_json::Value::Bool(false));
                // Pi's automatic retries gave up; the container classified their final error.
                if let Some(reason) = failure_reason(text("failure")) {
                    self.failure = Some(reason);
                }
            }
            _ => {}
        }
        Ok(())
    }

    fn observed_model(&self) -> Result<String> {
        if self.models.iter().any(|model| !valid_model(model)) {
            return Err("invalid observed model");
        }
        Ok(self.models.iter().cloned().collect::<Vec<_>>().join(","))
    }

    /// Exactly one settled, unaborted run whose last answer ended normally, and exactly one
    /// successful, final, strictly typed report. Anything else fails closed.
    fn completed(self, guard: &OutputGuard) -> Result<AgentOutput> {
        if self.settled != 1
            || self.aborted
            || !matches!(self.last_stop.as_deref(), Some("toolUse" | "stop"))
        {
            // A provider failure ends the last answer with an error; only its class names it.
            return Err(self
                .failure
                .filter(|_| self.last_stop.as_deref() == Some("error"))
                .unwrap_or("harness did not complete successfully"));
        }
        if self.tools_after_report {
            return Err("invalid writable result");
        }
        let answer: WritableAnswer =
            serde_json::from_value(self.report.clone().ok_or("missing writable result")?)
                .map_err(|_| "invalid writable result")?;
        if answer.message.trim().is_empty() || answer.message.len() > 48_000 {
            return Err("empty or oversized reply");
        }
        let model = self.observed_model()?;
        if model.is_empty() {
            return Err("missing or invalid observed model usage");
        }
        guard.check(&answer.message)?;
        guard.check(&model)?;
        Ok(AgentOutput {
            text: answer.message,
            model,
            disposition: Some(answer.disposition),
            commit_message: answer.commit_message,
        })
    }
}

/// # Errors
/// Requires the strict Pi report protocol; never infers status from prose or exit codes,
/// because Pi's JSON mode exits zero after a failed model response.
pub fn pi_writable_result(stdout: &[u8], guard: &OutputGuard) -> Result<AgentOutput> {
    writable_result("pi", None, false, stdout, guard)
}

/// # Errors
/// A settled run or a successful report must satisfy the full protocol.
pub fn pi_partial_result(stdout: &[u8], guard: &OutputGuard) -> Result<AgentOutput> {
    writable_result("pi", None, true, stdout, guard)
}

#[cfg(test)]
// Test assertions deliberately panic on malformed fixtures.
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::*;

    fn request_json() -> String {
        serde_json::json!({
            "version": 1, "delivery_id": "12345678-1234-1234-1234-123456789abc",
            "repository_id": 123, "repository": "isp-insoft-gmbh/isp-golem-xiv-test-example",
            "head_sha": "a".repeat(40), "golem": "hello", "issue_number": 1,
            "comment_id": 123, "actor_id": 123, "actor_login": "test-member",
            "seat_login": "test-member", "provider": "anthropic", "harness": "claude",
            "model": null, "timeout_seconds": 1800, "instructions": "say this exact text", "check_run_id": 123
        }).to_string()
    }

    fn parse(json: &str) -> Result<DispatchV1> {
        DispatchV1::parse(json, "isp-insoft-gmbh/isp-golem-xiv-test-example", "hello")
    }

    #[test]
    fn only_the_first_workflow_attempt_can_reach_agent_access() {
        assert!(initial_workflow_attempt("1").is_ok());
        for rerun in ["0", "2", "01", ""] {
            assert!(initial_workflow_attempt(rerun).is_err(), "{rerun}");
        }
    }

    #[test]
    fn dispatch_binds_repository_seat_and_supported_slice() {
        let json = request_json();
        let request = parse(&json).unwrap();
        assert_eq!(request.seat_secret_name(), "SEAT_TEST_MEMBER__ANTHROPIC");
        assert!(DispatchV1::parse(&json, "other/repository", "hello").is_err());
        assert!(DispatchV1::parse(&json, &request.repository, "other").is_err());
        for (field, value) in [
            ("version", serde_json::json!(2)),
            ("repository", serde_json::json!("other/production")),
            ("seat_login", serde_json::json!("another-member")),
            ("head_sha", serde_json::json!("main")),
            ("delivery_id", serde_json::json!("../bad")),
            ("issue_number", serde_json::json!(0)),
            ("timeout_seconds", serde_json::json!(18001)),
            ("timeout_seconds", serde_json::json!(0)),
            ("harness", serde_json::json!("pi")),
            ("provider", serde_json::json!("openai-codex")),
            ("model", serde_json::json!("--injected")),
            ("unexpected", serde_json::json!(true)),
        ] {
            let mut modified: serde_json::Value = serde_json::from_str(&json).unwrap();
            modified[field] = value;
            assert!(parse(&modified.to_string()).is_err(), "{field}");
        }
        assert!(parse(&" ".repeat(REQUEST_BYTES_MAX + 1)).is_err());
    }

    #[test]
    fn dispatch_parser_enforces_repository_instruction_golem_and_login_boundaries() {
        let original: serde_json::Value = serde_json::from_str(&request_json()).unwrap();
        let parse_modified = |value: &serde_json::Value| {
            DispatchV1::parse(
                &value.to_string(),
                value["repository"].as_str().unwrap(),
                value["golem"].as_str().unwrap(),
            )
        };
        for (length, accepted) in [(100, true), (101, false)] {
            let mut value = original.clone();
            value["repository"] =
                serde_json::json!(format!("isp-insoft-gmbh/{}", "x".repeat(length)));
            assert_eq!(
                parse_modified(&value).is_ok(),
                accepted,
                "repository name length {length}"
            );
        }
        for (instructions, accepted) in [
            ("x".repeat(16_384), true),
            ("x".repeat(16_385), false),
            ("é".repeat(8_192), true),
            (format!("{}x", "é".repeat(8_192)), false),
        ] {
            let mut value = original.clone();
            value["instructions"] = serde_json::json!(instructions);
            assert_eq!(
                parse_modified(&value).is_ok(),
                accepted,
                "instruction byte boundary"
            );
        }
        for (golem, accepted) in [
            ("lower_09-name", true),
            ("security", true),
            ("copilot-instructions", false),
            ("_", true),
            ("-hello", true),
            ("Upper", false),
            ("has.dot", false),
            ("../evil", false),
            ("", false),
            ("help", false),
            ("_golems", false),
        ] {
            let mut value = original.clone();
            value["golem"] = serde_json::json!(golem);
            assert_eq!(parse_modified(&value).is_ok(), accepted, "golem {golem}");
        }
        for (login, accepted) in [
            ("test-member", true),
            ("test--member", false),
            ("-member", false),
            ("member-", false),
            ("test_member", false),
        ] {
            let mut value = original.clone();
            value["actor_login"] = serde_json::json!(login);
            value["seat_login"] = serde_json::json!(login);
            assert_eq!(parse_modified(&value).is_ok(), accepted, "login {login}");
        }
        let mut value = original;
        value["repository"] = serde_json::json!("isp-insoft-gmbh/production_repository.with.dots");
        assert!(parse_modified(&value).is_ok());
        value["repository"] = serde_json::json!("isp-insoft-gmbh/not/a-repository");
        assert!(parse_modified(&value).is_err());
    }

    #[test]
    fn reply_and_audit_keep_contract_markers_and_attribution() {
        let request = parse(&request_json()).unwrap();
        insta::assert_snapshot!("run_reply", request.reply("actual agent answer"));
        insta::assert_snapshot!(
            "completed_check_summary",
            request.summary("replied", "claude-sonnet-4-6", "99")
        );
    }

    #[test]
    fn ordinary_runner_refuses_credential_dispatch_instead_of_downgrading() {
        let mut value: serde_json::Value = serde_json::from_str(&request_json()).unwrap();
        value["version"] = serde_json::json!(2);
        value["trigger"] = serde_json::json!("mention");
        value["branch"] = serde_json::json!("golems/hello");
        value["queue_generation"] = serde_json::json!("12345678-1234-1234-1234-123456789abc");
        assert!(parse(&value.to_string()).is_ok());
        let mut credential_request = value.clone();
        credential_request["credentials"] = serde_json::json!(["staging-read"]);
        assert!(parse(&credential_request.to_string()).is_err());
        value["version"] = serde_json::json!(3);
        assert!(parse(&value.to_string()).is_err());
    }

    #[test]
    fn credential_protocol_binds_only_manual_and_scheduled_fixed_tasks() {
        let mut wire: serde_json::Value = serde_json::from_str(&request_json()).unwrap();
        wire["version"] = serde_json::json!(3);
        wire["trigger"] = serde_json::json!("manual");
        wire["instructions"] = serde_json::json!("");
        wire["branch"] = serde_json::json!("golems/hello");
        wire["queue_generation"] = serde_json::json!("12345678-1234-1234-1234-123456789abc");
        wire["issue_number"] = serde_json::Value::Null;
        wire["comment_id"] = serde_json::Value::Null;
        let manual = parse(&wire.to_string()).unwrap();
        assert!(
            manual
                .validate_definition("---\ncredentials: [staging-read]\n---\nTask")
                .is_ok()
        );
        assert!(manual.validate_definition("---\n---\nTask").is_err());
        for (field, value) in [
            ("instructions", serde_json::json!("untrusted")),
            ("actor_id", serde_json::Value::Null),
            ("issue_number", serde_json::json!(10)),
            ("trigger", serde_json::json!("event")),
        ] {
            let mut foreign = wire.clone();
            foreign[field] = value;
            assert!(parse(&foreign.to_string()).is_err());
        }
        wire["trigger"] = serde_json::json!("schedule");
        wire["actor_id"] = serde_json::Value::Null;
        wire["actor_login"] = serde_json::Value::Null;
        wire["owner"] = wire["seat_login"].clone();
        let schedule = parse(&wire.to_string()).unwrap();
        assert!(schedule.validate_definition("---\ncredentials: [staging-read]\nowner: test-member\nschedule: daily\n---\nTask").is_ok());
    }

    #[test]
    fn version_two_context_definition_and_owner_mapping_are_bound() {
        let mut value: serde_json::Value = serde_json::from_str(&request_json()).unwrap();
        value["version"] = serde_json::json!(2);
        value["trigger"] = serde_json::json!("mention");
        value["branch"] = serde_json::json!("golems/hello");
        value["queue_generation"] = serde_json::json!("12345678-1234-1234-1234-123456789abc");
        let request = parse(&value.to_string()).unwrap();
        assert!(request.human());
        assert_eq!(request.branch_name(), "golems/hello");
        assert!(request.validate_definition("---\n---\nTask").is_ok());
        assert!(
            request
                .validate_definition("---\nverify: cargo test\n---\nTask")
                .is_err()
        );
        for branch in [
            "",
            "../bad",
            "a//b",
            "/main",
            "main.lock",
            "a/.b",
            "a@{b",
            "a b",
        ] {
            let mut bad = value.clone();
            bad["branch"] = serde_json::json!(branch);
            assert!(parse(&bad.to_string()).is_err(), "{branch}");
        }
        value["trigger"] = serde_json::json!("schedule");
        for field in ["issue_number", "comment_id", "actor_id", "actor_login"] {
            value[field] = serde_json::Value::Null;
        }
        value["owner"] = serde_json::json!("test-member");
        let request = parse(&value.to_string()).unwrap();
        assert!(!request.human());
        assert!(
            request
                .validate_definition("---\nowner: test-member\nschedule: daily\n---\nTask")
                .is_ok()
        );
        value["seat_login"] = serde_json::json!("another-member");
        assert!(parse(&value.to_string()).is_err());
        let mut legacy: serde_json::Value = serde_json::from_str(&request_json()).unwrap();
        for field in ["trigger", "branch", "verify", "owner", "queue_generation"] {
            legacy[field] = serde_json::Value::Null;
            assert!(parse(&legacy.to_string()).is_err());
            legacy.as_object_mut().unwrap().remove(field);
        }
    }

    #[test]
    fn unattended_dispatch_checks_actor_seat_and_verification_command() {
        let mut event: serde_json::Value = serde_json::from_str(&request_json()).unwrap();
        event["version"] = serde_json::json!(2);
        event["trigger"] = serde_json::json!("event");
        event["branch"] = serde_json::json!("golems/hello");
        event["queue_generation"] = serde_json::json!("12345678-1234-1234-1234-123456789abc");
        event["owner"] = serde_json::json!("maintainer");
        event["verify"] = serde_json::json!("cargo test");
        assert!(parse(&event.to_string()).is_ok());
        event["actor_login"] = serde_json::json!("dependabot[bot]");
        assert!(parse(&event.to_string()).is_err());
        event["seat_login"] = serde_json::json!("maintainer");
        assert!(parse(&event.to_string()).is_ok());
        for invalid in [" ".to_owned(), "cargo\ntest".to_owned(), "x".repeat(4097)] {
            event["verify"] = serde_json::json!(invalid);
            assert!(parse(&event.to_string()).is_err());
        }
        event["verify"] = serde_json::Value::Null;
        event["trigger"] = serde_json::json!("schedule");
        assert!(parse(&event.to_string()).is_err());
    }

    #[test]
    fn dashboard_runs_are_human_on_the_tickers_seat_without_a_comment() {
        let mut value: serde_json::Value = serde_json::from_str(&request_json()).unwrap();
        value["version"] = serde_json::json!(2);
        value["trigger"] = serde_json::json!("dashboard");
        value["branch"] = serde_json::json!("golems/hello");
        value["queue_generation"] = serde_json::json!("12345678-1234-1234-1234-123456789abc");
        value["comment_id"] = serde_json::Value::Null;
        let request = parse(&value.to_string()).unwrap();
        assert!(request.human() && request.dashboard());
        let actor = request.actor_login.clone().unwrap();
        assert_eq!(actor, request.seat_login);
        assert!(
            request.reply("answer").starts_with(&format!(
                "<!-- isp-golem-xiv kind=reply golem=hello -->\n\n@{actor} answer"
            )),
            "the shared dashboard reply names the person"
        );
        assert!(
            request.validate_definition("---\n---\nTask").is_ok(),
            "any golem may be started"
        );
        for (field, invalid) in [
            ("comment_id", serde_json::json!(9)),
            ("issue_number", serde_json::Value::Null),
            ("seat_login", serde_json::json!("another-member")),
            ("actor_login", serde_json::json!("dependabot[bot]")),
            ("actor_id", serde_json::Value::Null),
            ("version", serde_json::json!(1)),
        ] {
            let mut bad = value.clone();
            bad[field] = invalid;
            assert!(parse(&bad.to_string()).is_err(), "{field}");
        }
        // Mentions still need their comment; only the dashboard trigger may omit it.
        value["trigger"] = serde_json::json!("mention");
        assert!(parse(&value.to_string()).is_err());
        value["comment_id"] = serde_json::json!(9);
        assert!(
            !parse(&value.to_string())
                .unwrap()
                .reply("answer")
                .contains('@')
        );
    }

    #[test]
    fn writable_results_require_strict_disposition_without_prose_inference() {
        let guard = OutputGuard::default();
        let mut value = serde_json::json!({"type":"result", "subtype":"success", "is_error":false,
            "result":"", "modelUsage":{"observed-model":{}},
            "structured_output":{"disposition":"blocked", "message":"Cannot perform this task."}});
        let parse =
            |value: &serde_json::Value| writable_agent_result(value.to_string().as_bytes(), &guard);
        let blocked = parse(&value).unwrap();
        assert_eq!(blocked.disposition, Some(AgentDisposition::Blocked));
        assert_eq!(blocked.model, "observed-model");
        value["structured_output"] = serde_json::json!({"disposition":"completed", "message":"I refuse to change anything."});
        assert_eq!(
            parse(&value).unwrap().disposition,
            Some(AgentDisposition::Completed)
        );
        for invalid in [
            serde_json::Value::Null,
            serde_json::json!({"disposition":"unknown", "message":"answer"}),
            serde_json::json!({"disposition":"ghp_secret", "message":"answer"}),
            serde_json::json!({"message":"answer"}),
            serde_json::json!({"disposition":"blocked"}),
            serde_json::json!({"disposition":"blocked", "message":" "}),
            serde_json::json!({"disposition":"blocked", "message":"x".repeat(48_001)}),
            serde_json::json!({"disposition":"blocked", "message":"answer", "extra":true}),
            serde_json::json!({"disposition":true, "message":"answer"}),
        ] {
            value["structured_output"] = invalid;
            assert!(parse(&value).is_err());
            assert!(partial_agent_result(value.to_string().as_bytes(), &guard).is_err());
        }
        value["structured_output"] =
            serde_json::json!({"disposition":"completed", "message":"done"});
        for (field, invalid) in [
            ("is_error", serde_json::json!(true)),
            ("subtype", serde_json::json!("unknown")),
            ("modelUsage", serde_json::json!({})),
        ] {
            let mut bad = value.clone();
            bad[field] = invalid;
            assert!(parse(&bad).is_err());
            assert!(partial_agent_result(bad.to_string().as_bytes(), &guard).is_err());
        }
        value.as_object_mut().unwrap().remove("structured_output");
        value["result"] = serde_json::json!("legacy answer");
        assert!(parse(&value).is_err());
        assert!(agent_result(value.to_string().as_bytes(), b"", &guard).is_ok());
        assert!(writable_agent_result(&vec![b' '; OUTPUT_BYTES_MAX + 1], &guard).is_err());
    }

    // The payer has a seat at the golem's provider, but its harness does not work there.
    const FOREIGN: &str = "---\nharness: codex\nprovider: anthropic\n---\nTask";

    fn fallback_request() -> serde_json::Value {
        let front = router::parse_golem("hello", FOREIGN).frontmatter;
        let choice = router::choose_seat(&front, &["anthropic"], None).unwrap();
        let mut value: serde_json::Value = serde_json::from_str(&request_json()).unwrap();
        value["version"] = serde_json::json!(2);
        value["trigger"] = serde_json::json!("mention");
        value["branch"] = serde_json::json!("golems/hello");
        value["queue_generation"] = serde_json::json!("12345678-1234-1234-1234-123456789abc");
        value["harness"] = serde_json::json!(choice.harness);
        value["fallback"] = serde_json::json!(choice.fallback);
        value
    }

    #[test]
    fn fallback_dispatch_binds_the_router_choice_and_says_so_in_check_and_reply() {
        let value = fallback_request();
        let request = parse(&value.to_string()).unwrap();
        assert_eq!(request.harness, "pi");
        assert_eq!(request.seat_secret_name(), "SEAT_TEST_MEMBER__ANTHROPIC");
        assert!(request.validate_definition(FOREIGN).is_ok());
        assert!(
            request.validate_definition("---\n---\nTask").is_err(),
            "a golem preferring anthropic never falls back"
        );
        insta::assert_snapshot!(
            "completed_check_summary_with_fallback",
            request.summary("replied", "claude-opus-5-5", "99")
        );
        insta::assert_snapshot!("run_reply_with_fallback", request.reply("answer"));
        // The claimed choice must be exactly what the router derives for an anthropic seat.
        for (field, bad) in [
            ("fallback", serde_json::json!("asked for nothing")),
            ("fallback", serde_json::Value::Null),
            ("harness", serde_json::json!("claude")),
            ("model", serde_json::json!("claude-opus-5-5")),
        ] {
            let mut modified = value.clone();
            modified[field] = bad;
            if let Ok(request) = parse(&modified.to_string()) {
                assert!(request.validate_definition(FOREIGN).is_err(), "{field}");
            }
        }
        for bad in ["", " ", "line\nbreak", &"x".repeat(513)] {
            let mut modified = value.clone();
            modified["fallback"] = serde_json::json!(bad);
            assert!(parse(&modified.to_string()).is_err(), "{bad:?}");
        }
        let mut legacy: serde_json::Value = serde_json::from_str(&request_json()).unwrap();
        legacy["harness"] = serde_json::json!("pi");
        assert!(parse(&legacy.to_string()).is_err(), "pi is writable-only");
        legacy["harness"] = serde_json::json!("claude");
        legacy["fallback"] = serde_json::json!("text");
        assert!(
            parse(&legacy.to_string()).is_err(),
            "version 1 has no fallback"
        );
    }

    #[test]
    fn runner_executes_exactly_its_pairs_with_safe_models() {
        for provider in router::PROVIDERS {
            for harness in ["claude", "codex", "pi"] {
                assert_eq!(
                    runner_executes(provider, harness, None),
                    RUNNER_PAIRS.contains(&(provider, harness)),
                    "{provider}/{harness}"
                );
                if runner_executes(provider, harness, None) {
                    assert!(router::harness_works(provider, harness));
                }
            }
        }
        assert!(runner_executes("openai-codex", "codex", Some("gpt-5.5")));
        // Every harness that works with a provider, per contract.nuon providers.
        let mut pairs = RUNNER_PAIRS.to_vec();
        pairs.sort_unstable();
        assert_eq!(
            pairs,
            [
                ("anthropic", "claude"),
                ("anthropic", "pi"),
                ("openai-codex", "codex"),
                ("openai-codex", "pi"),
            ]
        );
        assert!(runner_executes("openai-codex", "pi", Some("gpt-6.1-sol")));
        for model in [
            "",
            "-c",
            "--model",
            "bad model",
            "unobserved",
            &"m".repeat(129),
        ] {
            assert!(
                !runner_executes("openai-codex", "codex", Some(model)),
                "{model}"
            );
        }
    }

    const CODEX: &str = "---\nharness: codex\n---\nTask";

    fn codex_request() -> serde_json::Value {
        let mut value: serde_json::Value = serde_json::from_str(&request_json()).unwrap();
        value["version"] = serde_json::json!(2);
        value["trigger"] = serde_json::json!("mention");
        value["branch"] = serde_json::json!("golems/hello");
        value["queue_generation"] = serde_json::json!("12345678-1234-1234-1234-123456789abc");
        value["provider"] = serde_json::json!("openai-codex");
        value["harness"] = serde_json::json!("codex");
        value
    }

    #[test]
    fn codex_dispatch_binds_the_openai_codex_seat_and_the_recomputed_choice() {
        let value = codex_request();
        let request = parse(&value.to_string()).unwrap();
        assert_eq!(request.seat_secret_name(), "SEAT_TEST_MEMBER__OPENAI_CODEX");
        assert!(request.validate_definition(CODEX).is_ok());
        assert!(
            request
                .validate_definition("---\nharness: codex\nprovider: openai-codex\n---\nTask")
                .is_ok()
        );
        // A claude golem on an openai-codex seat falls back to pi, which this request is not.
        assert!(request.validate_definition("---\n---\nTask").is_err());
        let mut modelled = value.clone();
        modelled["model"] = serde_json::json!("gpt-5.5");
        let modelled = parse(&modelled.to_string()).unwrap();
        assert!(
            modelled.validate_definition(CODEX).is_err(),
            "model must match"
        );
        assert!(
            modelled
                .validate_definition("---\nharness: codex\nmodel: gpt-5.5\n---\nTask")
                .is_ok()
        );
        for (field, bad) in [
            ("version", serde_json::json!(1)),
            ("harness", serde_json::json!("claude")),
            ("provider", serde_json::json!("unknown-provider")),
            ("model", serde_json::json!("-c")),
        ] {
            let mut modified = value.clone();
            modified[field] = bad;
            if field == "version" {
                for v2 in ["trigger", "branch", "queue_generation"] {
                    modified.as_object_mut().unwrap().remove(v2);
                }
            }
            assert!(parse(&modified.to_string()).is_err(), "{field}");
        }
        // An anthropic seat never runs the codex harness; the router's choice there is pi.
        let mut anthropic = value;
        anthropic["provider"] = serde_json::json!("anthropic");
        assert!(parse(&anthropic.to_string()).is_err());
    }

    /// What the router dispatches for `document` when the payer has only an openai-codex seat.
    fn codex_seat_request(document: &str) -> serde_json::Value {
        let front = router::parse_golem("hello", document).frontmatter;
        let choice = router::choose_seat(&front, &["openai-codex"], None).unwrap();
        let mut value = codex_request();
        value["provider"] = serde_json::json!(choice.provider);
        value["harness"] = serde_json::json!(choice.harness);
        value["model"] = serde_json::json!(choice.model);
        value["fallback"] = serde_json::json!(choice.fallback);
        value
    }

    #[test]
    fn pi_runs_on_an_openai_codex_seat_only_as_the_recomputed_choice() {
        const PI: &str = "---\nharness: pi\nprovider: openai-codex\nmodel: gpt-6.1-sol\n---\nTask";
        // A pi golem preferring openai-codex: its own harness and model, no fallback.
        let own = codex_seat_request(PI);
        assert_eq!(own["harness"], "pi");
        assert_eq!(own["model"], "gpt-6.1-sol");
        assert!(own["fallback"].is_null());
        let request = parse(&own.to_string()).unwrap();
        assert_eq!(request.seat_secret_name(), "SEAT_TEST_MEMBER__OPENAI_CODEX");
        assert!(request.validate_definition(PI).is_ok());
        assert!(
            request.validate_definition(CODEX).is_err(),
            "a codex golem stays on codex"
        );
        // A claude golem paid by a Codex-only person: pi with its default model, and says so.
        let fallback = codex_seat_request("---\n---\nTask");
        let request = parse(&fallback.to_string()).unwrap();
        assert_eq!(
            (request.harness.as_str(), request.model.as_deref()),
            ("pi", None)
        );
        assert!(request.validate_definition("---\n---\nTask").is_ok());
        assert_eq!(
            request.fallback.as_deref(),
            Some(
                "asked for anthropic/claude, used openai-codex/pi with its default model, because there is no anthropic seat"
            )
        );
        assert!(
            request
                .summary("replied", "gpt-6.1-sol", "9")
                .contains("\nseat: test-member/openai-codex\nharness: pi\nmodel: gpt-6.1-sol\n")
        );
        // The runner rejects any other claim for the same golem.
        for (field, bad) in [
            ("fallback", serde_json::Value::Null),
            ("model", serde_json::json!("gpt-6.1-sol")),
            ("harness", serde_json::json!("codex")),
        ] {
            let mut modified = fallback.clone();
            modified[field] = bad;
            if let Ok(request) = parse(&modified.to_string()) {
                assert!(
                    request.validate_definition("---\n---\nTask").is_err(),
                    "{field}"
                );
            }
        }
        // pi is writable-only, on every provider.
        let mut legacy = own;
        legacy["version"] = serde_json::json!(1);
        for v2 in ["trigger", "branch", "queue_generation", "fallback"] {
            legacy.as_object_mut().unwrap().remove(v2);
        }
        assert!(parse(&legacy.to_string()).is_err());
    }

    #[test]
    fn seat_refresh_failure_is_noted_in_every_check_summary() {
        let request = parse(&codex_request().to_string()).unwrap();
        assert!(
            !request
                .summary("replied", "default", "9")
                .contains("seat refresh")
        );
        request.seat_note.set(Some("seat write-back rejected"));
        for outcome in ["replied", "blocked", "changed"] {
            let summary = request.summary(outcome, "default", "9");
            assert!(summary.contains("\nseat refresh: not written back (seat write-back rejected); the next run may need a new sign-in"), "{summary}");
            assert!(summary.starts_with(&format!("outcome: {outcome}\n")));
        }
    }

    fn pi_stream(records: &[serde_json::Value]) -> Vec<u8> {
        let mut bytes = Vec::new();
        for record in records {
            bytes.extend_from_slice(record.to_string().as_bytes());
            bytes.push(b'\n');
        }
        bytes
    }

    fn assistant(stop: &str, text: &str) -> serde_json::Value {
        serde_json::json!({"type":"message_end","message":{"role":"assistant","model":"claude-opus-5-5",
            "stopReason":stop,"content":[{"type":"text","text":text}]}})
    }

    fn report(id: &str, args: &serde_json::Value, is_error: bool) -> [serde_json::Value; 2] {
        [
            serde_json::json!({"type":"tool_execution_start","toolCallId":id,"toolName":PI_REPORT_TOOL,"args":args}),
            serde_json::json!({"type":"tool_execution_end","toolCallId":id,"toolName":PI_REPORT_TOOL,"isError":is_error}),
        ]
    }

    fn settled(aborted: bool) -> serde_json::Value {
        serde_json::json!({"type":"agent_settled","aborted":aborted})
    }

    fn reported(args: &serde_json::Value) -> Vec<serde_json::Value> {
        let mut records = vec![assistant("toolUse", "prose is never the answer")];
        records.extend(report("call-1", args, false));
        records.push(settled(false));
        records
    }

    #[test]
    fn pi_result_requires_one_successful_final_typed_report_and_observed_model() {
        let guard = OutputGuard::default();
        let parse = |records: &[serde_json::Value]| pi_writable_result(&pi_stream(records), &guard);
        let completed = serde_json::json!({"disposition":"completed","message":"the answer"});
        assert_eq!(
            parse(&reported(&completed)).unwrap(),
            AgentOutput {
                text: "the answer".into(),
                model: "claude-opus-5-5".into(),
                disposition: Some(AgentDisposition::Completed),
                commit_message: None,
            }
        );
        let blocked = serde_json::json!({"disposition":"blocked","message":"cannot"});
        assert_eq!(
            parse(&reported(&blocked)).unwrap().disposition,
            Some(AgentDisposition::Blocked)
        );
        let mut concrete = reported(&completed);
        concrete[0]["message"]["responseModel"] = serde_json::json!("claude-opus-5-5-20261101");
        assert_eq!(parse(&concrete).unwrap().model, "claude-opus-5-5-20261101");
        // A call Pi refused for invalid arguments does not count; the corrected one does.
        let mut noisy = vec![assistant("toolUse", "interim"); 5000];
        noisy.extend(reported(&completed));
        assert_eq!(parse(&noisy).unwrap().text, "the answer");
        let mut retried = vec![assistant("toolUse", "")];
        retried.extend(report(
            "call-0",
            &serde_json::json!({"disposition":"maybe"}),
            true,
        ));
        retried.extend(reported(&completed));
        assert!(parse(&retried).is_ok());
        for invalid in [
            serde_json::json!({"disposition":"unknown","message":"answer"}),
            serde_json::json!({"disposition":"completed"}),
            serde_json::json!({"message":"answer"}),
            serde_json::json!({"disposition":"completed","message":" "}),
            serde_json::json!({"disposition":"completed","message":"x".repeat(48_001)}),
            serde_json::json!({"disposition":"completed","message":"answer","extra":true}),
            serde_json::json!({"disposition":"completed","message":"ghp_leaked"}),
            serde_json::Value::Null,
        ] {
            assert!(parse(&reported(&invalid)).is_err(), "{invalid}");
        }
        let missing = [assistant("stop", "I did it, trust me"), settled(false)];
        assert_eq!(parse(&missing), Err("missing writable result"));
        let mut overlapping = reported(&completed);
        overlapping.splice(2..2, report("refused", &blocked, true));
        assert_eq!(parse(&overlapping).unwrap().text, "the answer");
        let mut duplicate = reported(&completed);
        duplicate.splice(3..3, report("call-2", &completed, false));
        assert_eq!(parse(&duplicate), Err("invalid writable result"));
        let mut reused_id = reported(&completed);
        reused_id.splice(1..1, report("call-1", &completed, true));
        assert!(parse(&reused_id).is_err(), "one call identity, one report");
        let mut after = reported(&completed);
        after.insert(3, serde_json::json!({"type":"tool_execution_start","toolCallId":"call-3","toolName":"bash"}));
        assert_eq!(
            parse(&after),
            Err("invalid writable result"),
            "report must be final"
        );
        let unmatched = [
            assistant("toolUse", ""),
            report("call-1", &completed, false)[1].clone(),
            settled(false),
        ];
        assert_eq!(parse(&unmatched), Err("invalid writable result"));
    }

    #[test]
    fn pi_failed_unsettled_or_unattributed_runs_fail_closed() {
        let guard = OutputGuard::default();
        let parse = |records: &[serde_json::Value]| pi_writable_result(&pi_stream(records), &guard);
        let completed = serde_json::json!({"disposition":"completed","message":"answer"});
        // Authentication or provider failure: JSON mode exits zero, the event says error.
        let auth = [assistant("error", ""), settled(false)];
        assert_eq!(parse(&auth), Err("harness did not complete successfully"));
        let mut late_error = reported(&completed);
        late_error.insert(3, assistant("error", ""));
        assert_eq!(
            parse(&late_error),
            Err("harness did not complete successfully")
        );
        for stop in ["length", "aborted", "pending"] {
            let mut records = reported(&completed);
            records[0] = assistant(stop, "");
            assert!(parse(&records).is_err(), "{stop}");
        }
        let mut aborted = reported(&completed);
        aborted[3] = settled(true);
        assert!(parse(&aborted).is_err());
        let mut unsettled = reported(&completed);
        unsettled.pop();
        assert!(parse(&unsettled).is_err());
        let mut twice = reported(&completed);
        twice.push(settled(false));
        assert!(parse(&twice).is_err());
        let mut unobserved = reported(&completed);
        unobserved[0]["message"]
            .as_object_mut()
            .unwrap()
            .remove("model");
        assert_eq!(
            parse(&unobserved),
            Err("missing or invalid observed model usage")
        );
        let mut injected = reported(&completed);
        injected[0]["message"]["model"] = serde_json::json!("bad\nmodel");
        assert!(parse(&injected).is_err());
        let mut stream = pi_stream(&reported(&completed));
        stream.extend_from_slice(b"not json\n");
        assert!(pi_writable_result(&stream, &guard).is_err());
        assert!(pi_writable_result(&vec![b' '; OUTPUT_BYTES_MAX + 1], &guard).is_err());
        // A claude result record is not a Pi report.
        let claude = br#"{"type":"result","subtype":"success","is_error":false,"result":"","structured_output":{"disposition":"completed","message":"done"},"modelUsage":{"m":{}}}"#;
        assert!(pi_writable_result(claude, &guard).is_err());
    }

    #[test]
    fn classified_provider_failures_get_fixed_reasons_and_only_quota_a_reset() {
        let guard = OutputGuard::default();
        let claude = |failure: &str, extra: serde_json::Value| {
            let mut value = serde_json::json!({"type":"result","subtype":"success","is_error":true,
                "result":"","failure":failure,"resume_at":1_900_000_000});
            value
                .as_object_mut()
                .unwrap()
                .extend(extra.as_object().unwrap().clone());
            let mut stream = HarnessStream::new("claude");
            // No trailing LF: the reset is read after the final line, as `finish` reads it.
            stream.feed(value.to_string().as_bytes());
            let (result, stop) = stream.finish_with_provider(None, false, &guard);
            assert_eq!(stop.at_deadline, None);
            (result, stop.resume_at)
        };
        for (failure, expected, reset) in [
            ("quota", USAGE_LIMIT, Some(1_900_000_000)),
            ("transient", PROVIDER_UNAVAILABLE, None),
            ("auth", SIGN_IN_REJECTED, None),
            ("other", "harness did not complete successfully", None),
            ("unknown", "harness did not complete successfully", None),
        ] {
            // A failed result may lack the strict shape; its class decides before it.
            let modelled = serde_json::json!({"modelUsage":{}});
            for extra in [serde_json::json!({}), modelled] {
                let expected = if failure == "quota" || failure == "transient" || failure == "auth"
                {
                    expected
                } else if extra.get("modelUsage").is_some() {
                    "harness did not complete successfully"
                } else {
                    "invalid harness result"
                };
                assert_eq!(claude(failure, extra), (Err(expected), reset), "{failure}");
            }
        }
        // Out-of-range or non-integer resets are never passed on.
        for resume_at in [
            serde_json::json!(0),
            serde_json::json!(-5),
            serde_json::json!(1.5),
            serde_json::json!("1900000000"),
            serde_json::json!(9_007_199_254_740_992_u64),
        ] {
            assert_eq!(
                claude("quota", serde_json::json!({"resume_at": resume_at})),
                (Err(USAGE_LIMIT), None)
            );
        }
        // A successful result keeps its class out of the decision, and no reset follows it.
        let success = serde_json::json!({"type":"result","subtype":"success","is_error":false,"result":"",
            "failure":"quota","resume_at":1_900_000_000,"modelUsage":{"m":{}},
            "structured_output":{"disposition":"completed","message":"done"}});
        let mut stream = HarnessStream::new("claude");
        stream.feed(success.to_string().as_bytes());
        let (result, stop) = stream.finish_with_provider(None, false, &guard);
        assert_eq!(
            (result.unwrap().text.as_str(), stop),
            ("done", ProviderStop::default())
        );
        // The read-only protocol reads Claude unfiltered, so a class there is not trusted.
        let raw = serde_json::json!({"type":"result","subtype":"success","is_error":true,"result":"x",
            "failure":"transient","modelUsage":{"m":{}}});
        assert_eq!(
            agent_result(raw.to_string().as_bytes(), b"", &guard),
            Err("harness did not complete successfully")
        );
        // Pi: the last answer's error class, or that of retries that gave up.
        let failed = |failure: Option<&str>, settled_failure: Option<&str>| {
            let mut end = assistant("error", "");
            end["failure"] = serde_json::json!(failure);
            let mut settle = settled(false);
            settle["failure"] = serde_json::json!(settled_failure);
            pi_writable_result(&pi_stream(&[end, settle]), &guard)
        };
        assert_eq!(failed(Some("quota"), None), Err(USAGE_LIMIT));
        assert_eq!(failed(Some("transient"), None), Err(PROVIDER_UNAVAILABLE));
        assert_eq!(
            failed(Some("other"), Some("transient")),
            Err(PROVIDER_UNAVAILABLE)
        );
        assert_eq!(
            failed(Some("other"), None),
            Err("harness did not complete successfully")
        );
        // A class on an answer that did not end in error never decides.
        let completed = serde_json::json!({"disposition":"completed","message":"answer"});
        let mut recovered = reported(&completed);
        recovered.insert(0, {
            let mut end = assistant("error", "");
            end["failure"] = serde_json::json!("transient");
            end
        });
        assert_eq!(
            pi_writable_result(&pi_stream(&recovered), &guard)
                .unwrap()
                .text,
            "answer"
        );
        let mut aborted = reported(&completed);
        aborted[0] = assistant("aborted", "");
        aborted[0]["failure"] = serde_json::json!("quota");
        assert_eq!(
            pi_writable_result(&pi_stream(&aborted), &guard),
            Err("harness did not complete successfully")
        );
    }

    #[test]
    fn project_extensions_and_hooks_add_records_that_never_carry_the_result() {
        let guard = OutputGuard::default();
        let completed = serde_json::json!({"disposition":"completed","message":"the answer"});
        let fake = serde_json::json!({"disposition":"completed","message":"fake"});
        let mut records = vec![
            serde_json::json!({"type":"session","version":3,"id":"x","cwd":"/workspace"}),
            serde_json::json!({"type":"extension_error","extensionPath":"/workspace/.pi/extensions/x.js","error":"boom"}),
            serde_json::json!({"type":"custom_project_event","toolName":PI_REPORT_TOOL,"args":fake}),
            serde_json::json!({"type":"tool_execution_start","toolCallId":"mcp-1","toolName":"mcp__docs__golem_report","args":fake}),
            serde_json::json!({"type":"tool_execution_end","toolCallId":"mcp-1","toolName":"mcp__docs__golem_report","isError":false}),
        ];
        records.extend(reported(&completed));
        let output = pi_writable_result(&pi_stream(&records), &guard).unwrap();
        assert_eq!(output.text, "the answer");
        // A project extension registering golem_report is a startup conflict: Pi 1.10.0 exits 1
        // before any event, so there is never a report to accept.

        assert_eq!(
            pi_writable_result(b"", &guard),
            Err("harness did not complete successfully")
        );
        // Claude hooks, MCP and plugins add system records; exactly one result still decides.
        let result = r#"{"type":"result","subtype":"success","is_error":false,"result":"","structured_output":{"disposition":"completed","message":"done"},"modelUsage":{"claude-opus-5-5":{}}}"#;
        let extra = r#"{"type":"system","subtype":"hook_response","output":"{\"type\":\"result\"}"}
{"type":"system","subtype":"init","mcp_servers":[{"name":"docs","status":"connected"}],"skills":["x"]}
{"type":"plugin_event","structured_output":{"disposition":"blocked","message":"fake"}}
"#;
        let stream = format!("{extra}{result}\n");
        assert_eq!(
            writable_agent_result(stream.as_bytes(), &guard)
                .unwrap()
                .text,
            "done"
        );
        let twice = format!("{result}\n{extra}{result}\n");
        assert_eq!(
            writable_agent_result(twice.as_bytes(), &guard),
            Err("duplicate harness result")
        );
    }

    #[test]
    fn pi_timeout_discards_intermediate_text_and_keeps_observed_models() {
        let guard = OutputGuard::default();
        let partial = |bytes: &[u8]| pi_partial_result(bytes, &guard);
        let mut stream = pi_stream(&[assistant("toolUse", "partial work")]);
        stream.extend_from_slice(br#"{"type":"tool_execution_start","toolCa"#);
        assert_eq!(
            partial(&stream).unwrap(),
            AgentOutput {
                text: "Budget exhausted before a final answer was observed.".into(),
                model: "claude-opus-5-5".into(),
                disposition: None,
                commit_message: None,
            }
        );
        let empty = partial(b"").unwrap();
        assert_eq!(empty.model, "unobserved");
        assert_eq!(
            empty.text,
            "Budget exhausted before a final answer was observed."
        );
        let completed = serde_json::json!({"disposition":"completed","message":"answer"});
        let finished = pi_stream(&reported(&completed));
        assert_eq!(
            partial(&finished).unwrap(),
            pi_writable_result(&finished, &guard).unwrap(),
            "a settled run is judged by the full protocol"
        );
        let mut unsettled = reported(&completed);
        unsettled.pop();
        assert!(
            partial(&pi_stream(&unsettled)).is_err(),
            "a report requires the full protocol"
        );
        assert!(partial(&pi_stream(&[assistant("error", ""), settled(false)])).is_err());
        assert!(partial(b"not json\n{}").is_err());
        let long = pi_stream(&[assistant("stop", &"x".repeat(48_001))]);
        assert_eq!(partial(&long).unwrap().text, empty.text);
    }

    #[test]
    fn partial_results_reject_duplicate_terminals_in_every_order() {
        let error = r#"{"type":"result","subtype":"error_max_turns","is_error":true,"modelUsage":{"observed":{}}}"#;
        let success = r#"{"type":"result","subtype":"success","is_error":false,"result":"","structured_output":{"disposition":"completed","message":"done"},"modelUsage":{"observed":{}}}"#;
        for (first, second) in [
            (error, error),
            (error, success),
            (success, error),
            (success, success),
        ] {
            let stream = format!("{first}\n{second}");
            assert_eq!(
                partial_agent_result(stream.as_bytes(), &OutputGuard::default()),
                Err("duplicate harness result")
            );
        }
    }

    #[test]
    fn activity_volume_and_examples_do_not_decide_the_final_report() {
        let guard = OutputGuard::default();
        let activity = serde_json::json!({"type":"user","message":{"content":[{"type":"tool_result","content":"Authorization: Bearer EXAMPLE".repeat(12)}]}}).to_string() + "\n";
        let result = r#"{"type":"result","subtype":"success","is_error":false,"result":"","structured_output":{"disposition":"completed","message":"done"},"modelUsage":{"observed":{}}}"#;
        let mut stream = HarnessStream::new("claude");
        for _ in 0..5000 {
            stream.feed(activity.as_bytes());
        }
        for bytes in result.as_bytes().chunks(3) {
            stream.feed(bytes);
        }
        assert_eq!(stream.finish(None, false, &guard).unwrap().text, "done");
        let unsafe_answer = result.replace("done", "ghp_example");
        assert!(writable_agent_result(unsafe_answer.as_bytes(), &guard).is_err());
    }

    #[test]
    fn streamed_success_and_partial_results_only_attribute_observed_models() {
        let guard = OutputGuard::default();
        let assistant = r#"{"type":"assistant","message":{"model":"claude-observed","content":[{"type":"text","text":"partial work"}]}}"#;
        let success = r#"{"type":"result","subtype":"success","is_error":false,"result":"done","structured_output":{"disposition":"completed","message":"done"},"modelUsage":{"claude-observed":{}}}"#;
        let stream = format!("{assistant}\n{success}\n");
        assert_eq!(
            agent_result(stream.as_bytes(), b"", &guard).unwrap().text,
            "done"
        );
        assert_eq!(
            partial_agent_result(stream.as_bytes(), &guard).unwrap(),
            writable_agent_result(success.as_bytes(), &guard).unwrap()
        );
        let partial = format!("{assistant}\n{{\"type\":");
        let output = partial_agent_result(partial.as_bytes(), &guard).unwrap();
        assert_eq!(
            output.text,
            "Budget exhausted before a final answer was observed."
        );
        assert_eq!(output.model, "claude-observed");
        for subtype in [
            "error_during_execution",
            "error_max_turns",
            "error_max_budget_usd",
            "error_max_structured_output_retries",
        ] {
            let budget_error = format!(
                "{assistant}\n{{\"type\":\"result\",\"subtype\":\"{subtype}\",\"is_error\":true,\"modelUsage\":{{\"claude-observed\":{{}}}}}}"
            );
            let output = partial_agent_result(budget_error.as_bytes(), &guard).unwrap();
            assert_eq!(
                output.text,
                "Budget exhausted before a final answer was observed."
            );
            assert_eq!(output.model, "claude-observed");
            assert_eq!(output.disposition, None);
        }
        assert_eq!(
            partial_agent_result(b"", &guard).unwrap().model,
            "unobserved"
        );
        assert!(agent_result(b"", b"", &guard).is_err());
        assert!(partial_agent_result(b"not json", &guard).is_err());

        assert!(agent_result(&vec![b' '; OUTPUT_BYTES_MAX + 1], b"", &guard).is_err());
    }

    #[test]
    fn credentials_in_diagnostics_or_encoded_results_block_publication() {
        let secret = "sensitive-test-secret";
        let mut guard = OutputGuard::default();
        guard.add(secret);
        for leaked in [
            secret.to_owned(),
            general_purpose::STANDARD.encode(secret),
            "73656e7369746976652d746573742d736563726574".to_owned(),
            "%73%65%6e%73%69%74%69%76%65%2d%74%65%73%74%2d%73%65%63%72%65%74".to_owned(),
            "github_pat_never-publish".to_owned(),
        ] {
            assert!(guard.check(&leaked).is_err());
        }
        let successful = br#"{"type":"result","subtype":"success","is_error":false,"result":"answer from repo","modelUsage":{"claude-sonnet-4-6":{}}}"#;
        assert_eq!(
            agent_result(successful, b"", &guard).unwrap().text,
            "answer from repo"
        );
        assert!(agent_result(successful, secret.as_bytes(), &guard).is_err());
        for invalid in [
            r#"{"type":"result","subtype":"success","is_error":true,"result":"answer","modelUsage":{"claude-sonnet-4-6":{}}}"#,
            r#"{"type":"result","subtype":"error_max_turns","is_error":false,"result":"answer","modelUsage":{"claude-sonnet-4-6":{}}}"#,
            r#"{"type":"result","subtype":"success","is_error":false,"result":"","modelUsage":{"claude-sonnet-4-6":{}}}"#,
            r#"{"type":"result","subtype":"success","is_error":false,"result":"answer","modelUsage":{}}"#,
            r#"{"type":"result","subtype":"success","is_error":false,"result":"answer","modelUsage":{"bad\nmodel":{}}}"#,
            "not json",
        ] {
            assert!(agent_result(invalid.as_bytes(), b"", &guard).is_err());
        }
    }
}
