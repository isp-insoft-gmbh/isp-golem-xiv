use base64::Engine as _;
use golem_runner::{OUTPUT_BYTES_MAX, OutputGuard, Result};
use std::{
    path::{Path, PathBuf},
    process::{ExitStatus, Stdio},
    time::Duration,
};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWriteExt},
    process::Command,
};

const IMAGE: &str = "isp-golem-xiv-agent:v0";
const FORBIDDEN_READ_ROOTS: [&str; 6] = ["proc", "sys", "dev", "home", "tmp", "run"];
/// Verification runs after the agent with its own budget, so a timed-out agent can still
/// publish verified partial work. The ops job timeout reserves this headroom.
pub const VERIFY_TIMEOUT_SECONDS: u64 = 1200;
const VERIFY_TIMED_OUT: &str = "verification exceeded its 20-minute budget";
const PREPARATION_TIMED_OUT: &str = "target preparation used the whole run budget";
/// The in-image watchdog starts after the host deadline and kills with exit 137, so the host
/// always times out first: an exit 137 before then is another kill, never the time budget.
const KILLED: &str = "container killed before its time budget";
/// A process was killed at the memory limit, by the kernel's count or Docker's record. Both are
/// container-wide, so it is an observation beside the failure, not necessarily its cause.
const MEMORY_LIMIT: &str = "container failed after a process in it was killed at its memory limit";
/// Per stream, what target preparation and verification leave in the private run log.
const TAIL_LINES: usize = 200;
const TAIL_BYTES: usize = 16 * 1024;
/// Private per-run `CODEX_HOME`, outside /workspace; holds only the seat sign-in at start.
const CODEX_HOME: &str = "/golem-codex";
/// Private per-run Pi agent directory for a Codex seat, outside /workspace; holds only Pi's
/// converted `auth.json` at start. `container.cjs` points `PI_CODING_AGENT_DIR` here.
const PI_HOME: &str = "/golem-pi";
/// Strict output schema baked into the image; `OpenAI` strict mode supports no length bounds,
/// so the runner enforces those itself.
const CODEX_SCHEMA: &str = "/opt/golem/codex-result-schema.json";

pub struct Execution {
    stdout: Vec<u8>,
    stderr: Vec<u8>,
    counts: [u64; 2],
    protocol: Option<golem_runner::HarnessStream>,
    pub timed_out: bool,
    /// A writable harness exited unsuccessfully; its stream may still name a provider failure.
    exit_failure: Option<&'static str>,
}

impl Execution {
    /// A finished agent container whose filtered stdout was `stream`.
    #[cfg(test)]
    pub fn from_stream(harness: &str, stream: &[u8], timed_out: bool) -> Self {
        let mut protocol = golem_runner::HarnessStream::new(harness);
        protocol.feed(stream);
        Self {
            stdout: Vec::new(),
            stderr: Vec::new(),
            counts: [0; 2],
            protocol: Some(protocol),
            timed_out,
            exit_failure: None,
        }
    }

    /// The judged result, plus what the provider did at the end.
    pub fn finish(
        self,
        model: Option<&str>,
        guard: &OutputGuard,
    ) -> (
        Result<golem_runner::AgentOutput>,
        golem_runner::ProviderStop,
    ) {
        let Some(protocol) = self.protocol else {
            return (
                Err("missing harness stream"),
                golem_runner::ProviderStop::default(),
            );
        };
        let (result, stop) = protocol.finish_with_provider(model, self.timed_out, guard);
        match self.exit_failure {
            // A failed exit never publishes; a classified provider failure names it best.
            // `exit_failure` excludes a timeout, so there is no deadline stop to keep.
            Some(failure) => match result {
                Err(error) if golem_runner::provider_failure(error) => (Err(error), stop),
                _ => (Err(failure), golem_runner::ProviderStop::default()),
            },
            None => (result, stop),
        }
    }
}

fn claude_settings() -> String {
    let mut deny = vec![
        "Bash".to_owned(),
        "WebFetch".to_owned(),
        "WebSearch".to_owned(),
    ];
    for root in FORBIDDEN_READ_ROOTS {
        for tool in ["Read", "Glob", "Grep"] {
            deny.push(format!("{tool}(//{root}/**)"));
        }
    }
    serde_json::json!({
        "permissions": {
            "allow": ["Read(//workspace/**)", "Glob(//workspace/**)", "Grep(//workspace/**)"],
            "deny": deny
        }
    })
    .to_string()
}

/// Golem policy on top of the repository's own settings: deny rules from every source
/// combine, so project denies still apply; project hooks, skills and MCP stay untouched.
fn writable_settings() -> String {
    serde_json::json!({
        "permissions": {
            "deny": ["WebFetch", "WebSearch"]
        }
    })
    .to_string()
}

fn docker() -> Command {
    let mut command = Command::new("docker");
    command.env_clear();
    if let Some(path) = std::env::var_os("PATH") {
        command.env("PATH", path);
    }
    if let Some(system_root) = std::env::var_os("SystemRoot") {
        command.env("SystemRoot", system_root);
    }
    command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    command
}

enum Retain {
    Control,
    Tail,
    Nothing,
}

// Drain both pipes even when nothing needs retaining.
async fn collect<R: AsyncRead + Unpin>(
    mut reader: R,
    bytes: &mut Vec<u8>,
    total: &mut u64,
    retain: Retain,
    mut observe: impl FnMut(&[u8]),
) -> Result<()> {
    let mut chunk = [0; 4096];
    loop {
        let count = reader
            .read(&mut chunk)
            .await
            .map_err(|_| "cannot read process output")?;
        if count == 0 {
            return Ok(());
        }
        let data = chunk.get(..count).ok_or("invalid process read length")?;
        *total += count as u64;
        observe(data);
        match retain {
            Retain::Nothing => continue,
            Retain::Control if bytes.len() + count > OUTPUT_BYTES_MAX => {
                return Err("oversized control response");
            }
            // Leave overlap for incomplete lines around the cut.
            Retain::Tail if bytes.len() + count > TAIL_BYTES * 3 => {
                bytes.drain(..bytes.len() - TAIL_BYTES * 2);
            }
            _ => {}
        }
        bytes.extend_from_slice(data);
    }
}

async fn capture(
    mut command: Command,
    input: Option<&[u8]>,
    timeout: Duration,
    report: Option<&mut Report<'_, '_>>,
) -> Result<(Execution, Option<ExitStatus>)> {
    if input.is_some() {
        command.stdin(Stdio::piped());
    }
    let mut child = command.spawn().map_err(|_| "cannot start Docker")?;
    let stdout = child.stdout.take().ok_or("process output unavailable")?;
    let stderr = child
        .stderr
        .take()
        .ok_or("process diagnostics unavailable")?;
    let stdin = child.stdin.take();
    let retain = match &report {
        Some(r) if r.harness.is_some() => Retain::Nothing,
        Some(r) if r.output_log.is_some() => Retain::Tail,
        _ => Retain::Control,
    };
    let protocol = report
        .as_ref()
        .and_then(|r| r.harness)
        .map(golem_runner::HarnessStream::new);
    let mut recorder = report.and_then(|r| r.recorder.as_mut());
    let mut execution = Execution {
        stdout: Vec::new(),
        stderr: Vec::new(),
        counts: [0; 2],
        protocol,
        timed_out: false,
        exit_failure: None,
    };
    let [out_count, err_count] = &mut execution.counts;
    let operation = async {
        let send = async {
            if let Some(mut stdin) = stdin {
                if let Some(input) = input {
                    stdin
                        .write_all(input)
                        .await
                        .map_err(|_| "cannot send container input")?;
                }
                stdin
                    .shutdown()
                    .await
                    .map_err(|_| "cannot finish container input")?;
            }
            Ok::<(), &'static str>(())
        };
        let ((), (), (), status) = tokio::try_join!(
            collect(stdout, &mut execution.stdout, out_count, retain, |data| {
                if let Some(stream) = &mut execution.protocol {
                    stream.feed(data);
                }
                if let Some((recorder, guard)) = &mut recorder {
                    recorder.observe(data, guard);
                }
            }),
            collect(
                stderr,
                &mut execution.stderr,
                err_count,
                Retain::Tail,
                |_| {}
            ),
            send,
            async { child.wait().await.map_err(|_| "cannot wait for Docker") }
        )?;
        Ok::<_, &'static str>(status)
    };
    if let Ok(status) = tokio::time::timeout(timeout, operation).await {
        Ok((execution, Some(status?)))
    } else {
        execution.timed_out = true;
        Ok((execution, None))
    }
}

async fn execute(
    command: Command,
    input: Option<&[u8]>,
    timeout: Duration,
) -> Result<(Vec<u8>, Vec<u8>)> {
    let (execution, status) = capture(command, input, timeout, None).await?;
    if execution.timed_out {
        return Err("container wall-clock budget exhausted");
    }
    if !status.is_some_and(|status| status.success()) {
        return Err("Docker command failed");
    }
    Ok((execution.stdout, execution.stderr))
}

/// Everything the agent image is built from, besides the pinned Mise executable.
const IMAGE_SOURCES: [(&str, &str); 5] = [
    ("Dockerfile", include_str!("../agent.Dockerfile")),
    ("agent.mise.toml", include_str!("../agent.mise.toml")),
    ("container.cjs", include_str!("../container.cjs")),
    ("pi-report.js", include_str!("../pi-report.js")),
    (
        "codex-result-schema.json",
        include_str!("../codex-result-schema.json"),
    ),
];
/// Image label naming the sources an image was built from.
const SOURCE_LABEL: &str = "org.isp-golem-xiv.source";

/// Hex SHA-256 over every image source and the Mise executable, each length-prefixed.
///
/// # Errors
/// The Mise executable cannot be read.
pub fn image_source_digest(mise: &Path) -> Result<String> {
    use sha2::Digest as _;
    use std::fmt::Write as _;
    let mise = std::fs::read(mise).map_err(|_| "cannot read pinned mise executable")?;
    let mut hash = sha2::Sha256::new();
    for (name, contents) in IMAGE_SOURCES
        .iter()
        .map(|(name, contents)| (*name, contents.as_bytes()))
        .chain([("mise", mise.as_slice())])
    {
        for part in [name.as_bytes(), contents] {
            hash.update((part.len() as u64).to_be_bytes());
            hash.update(part);
        }
    }
    let mut digest = String::with_capacity(64);
    for byte in hash.finalize() {
        write!(digest, "{byte:02x}").map_err(|_| "cannot format image source digest")?;
    }
    Ok(digest)
}

/// Whether the local agent image was built from exactly these sources.
async fn image_built_from(digest: &str) -> bool {
    let mut inspect = docker();
    inspect.args([
        "image",
        "inspect",
        "--format",
        &format!("{{{{index .Config.Labels \"{SOURCE_LABEL}\"}}}}"),
        IMAGE,
    ]);
    execute(inspect, None, Duration::from_secs(30))
        .await
        .is_ok_and(|(stdout, _)| stdout.trim_ascii() == digest.as_bytes())
}

/// Loads a cached agent image if it was built from exactly these sources.
async fn load_cached(cache: &Path, digest: &str) -> bool {
    if !cache.is_file() {
        return false;
    }
    let mut load = docker();
    load.arg("load").arg("--input").arg(cache);
    execute(load, None, Duration::from_secs(300)).await.is_ok() && image_built_from(digest).await
}

/// Builds the agent image, which runs its own self-tests, or loads it from `cache` when that
/// holds an image built from exactly the same sources. A fresh build is saved to `cache` so a
/// later run can load it; it is saved before any agent runs on this host.
///
/// # Errors
/// Image staging, build failure, or the ten-minute build deadline.
pub async fn prepare(mise: &Path, cache: Option<&Path>) -> Result<()> {
    let digest = image_source_digest(mise)?;
    if let Some(cache) = cache {
        if load_cached(cache, &digest).await {
            println!("golem image: loaded from cache");
            return Ok(());
        }
        println!("golem image: no usable cache, building");
    }
    let context = tempfile::tempdir().map_err(|_| "cannot create image build context")?;
    std::fs::copy(mise, context.path().join("mise"))
        .map_err(|_| "cannot stage pinned mise executable")?;
    for (name, contents) in IMAGE_SOURCES {
        std::fs::write(context.path().join(name), contents)
            .map_err(|_| "cannot stage trusted image source")?;
    }
    let mut command = docker();
    command
        .args(["build", "--pull", "--label"])
        .arg(format!("{SOURCE_LABEL}={digest}"))
        .args(["--tag", IMAGE])
        .arg(context.path());
    command.stdout(Stdio::inherit()).stderr(Stdio::inherit());
    let mut child = command.spawn().map_err(|_| "cannot start image build")?;
    let status = tokio::time::timeout(Duration::from_secs(600), child.wait())
        .await
        .map_err(|_| "image build exceeded time limit")?
        .map_err(|_| "cannot wait for image build")?;
    if !status.success() {
        return Err("trusted image build failed");
    }
    if let Some(cache) = cache {
        // A cache that cannot be written only costs the next run a build.
        let mut save = docker();
        save.args(["save", "--output"]).arg(cache).arg(IMAGE);
        let saved = execute(save, None, Duration::from_secs(300)).await.is_ok();
        println!(
            "golem image: built, {}",
            if saved { "cached" } else { "not cached" }
        );
    }
    Ok(())
}

fn toolchain_path(workspace: &Path) -> Result<PathBuf> {
    let mut name = workspace
        .file_name()
        .ok_or("workspace has no directory name")?
        .to_os_string();
    name.push(".golem-tools");
    Ok(workspace.with_file_name(name))
}

#[cfg(unix)]
fn workspace_identity(workspace: &Path) -> Result<(u32, u32)> {
    use std::os::unix::fs::MetadataExt;
    let metadata =
        std::fs::symlink_metadata(workspace).map_err(|_| "cannot inspect workspace owner")?;
    if !metadata.is_dir() {
        return Err("workspace must be a real directory");
    }
    Ok((metadata.uid(), metadata.gid()))
}

#[cfg(not(unix))]
fn workspace_identity(_workspace: &Path) -> Result<(u32, u32)> {
    Err("writable sandbox requires Unix workspace ownership")
}

fn mount(command: &mut Command, source: &Path, target: &str, readonly: bool) -> Result<()> {
    let source = source.to_str().ok_or("mount path is not UTF-8")?;
    if !Path::new(source).is_absolute() || source.contains([',', '\n', '\r', '\0']) {
        return Err("invalid workspace mount path");
    }
    let readonly = if readonly { ",readonly" } else { "" };
    command.arg("--mount").arg(format!(
        "type=bind,source={source},target={target}{readonly},bind-propagation=rprivate"
    ));
    Ok(())
}

fn create_container(
    workspace: &Path,
    name: &str,
    writable: bool,
    target: bool,
    preparing: bool,
    seconds: u64,
) -> Result<Command> {
    if name.is_empty()
        || name.len() > 128
        || !name.starts_with("golem-")
        || !name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
    {
        return Err("invalid sandbox container name");
    }
    if !(1..=18_000).contains(&seconds) {
        return Err("invalid sandbox timeout");
    }
    let (uid, gid) = if target || writable {
        workspace_identity(workspace)?
    } else {
        #[cfg(unix)]
        {
            workspace_identity(workspace)?
        }
        #[cfg(not(unix))]
        {
            (1000, 1000)
        }
    };
    let mut create = docker();
    create
        .args([
            "create",
            "--name",
            name,
            "--interactive",
            "--init",
            "--read-only",
            "--cap-drop=ALL",
            "--security-opt=no-new-privileges",
            // Thread-heavy target test suites (JUnit) need more than 128; still bounds fork bombs.
            "--pids-limit=1024",
            // The disposable VM supplies the CPU and memory budget for one job.
            "--shm-size=512m",
            "--ulimit",
            "nofile=1024:1024",
            "--log-driver=none",
            "--user",
        ])
        .arg(format!("{uid}:{gid}"))
        .arg("--tmpfs")
        .arg(if target {
            "/tmp:rw,nosuid,nodev,exec,size=1g,mode=1777"
        } else {
            "/tmp:rw,nosuid,nodev,noexec,size=256m,mode=1777"
        })
        .arg("--tmpfs")
        .arg(format!(
            "/home/agent:rw,nosuid,nodev,noexec,size=512m,uid={uid},gid={gid},mode=700"
        ));
    mount(&mut create, workspace, "/workspace", !writable)?;
    let mise = crate::target_mise::mount_source(workspace);
    match std::fs::symlink_metadata(&mise) {
        Ok(metadata) if metadata.is_file() => {
            mount(&mut create, &mise, "/usr/local/bin/mise", true)?;
            create.args(["--env", "GOLEM_TARGET_MISE=1"]);
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        _ => return Err("invalid private Mise executable"),
    }
    if target {
        let tools = toolchain_path(workspace)?;
        if !std::fs::symlink_metadata(&tools).is_ok_and(|metadata| metadata.is_dir()) {
            return Err("target toolchain not prepared");
        }
        mount(&mut create, &tools, "/target-tools", !preparing)?;
    }
    create
        .args(["--env", "GOLEM_TIMEOUT_SECONDS"])
        .env("GOLEM_TIMEOUT_SECONDS", seconds.to_string());
    Ok(create)
}

/// The last lines of one output stream, at most [`TAIL_LINES`] and [`TAIL_BYTES`], with
/// control characters replaced so target output cannot rewrite the log display.
fn tail(bytes: &[u8]) -> (&[u8], String) {
    let start = bytes.len().saturating_sub(TAIL_BYTES);
    let raw = bytes.get(start..).unwrap_or_default();
    let text = String::from_utf8_lossy(raw);
    // A cut through the middle of a line keeps only whole lines, unless no other line exists.
    let mut lines: Vec<&str> = text.lines().collect();
    if start > 0 && lines.len() > 1 {
        lines.remove(0);
    }
    let kept = lines
        .get(lines.len().saturating_sub(TAIL_LINES)..)
        .unwrap_or_default();
    let text = kept
        .iter()
        .map(|line| {
            line.chars()
                .map(|c| {
                    if c.is_control() && c != '\t' {
                        '\u{fffd}'
                    } else {
                        c
                    }
                })
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join("\n");
    (raw, text)
}

/// A stream's tail for the private run log, or why it is withheld. `token` stops Actions
/// workflow commands for the tail, so target output cannot annotate or alter the run.
fn output_report(
    stage: &str,
    stream: &str,
    bytes: &[u8],
    guard: &OutputGuard,
    token: &str,
) -> String {
    let (raw, text) = tail(bytes);
    if text.is_empty() {
        return format!("golem {stage} {stream}: empty");
    }
    if golem_runner::changes::check_bytes(raw, guard).is_err() || guard.check(&text).is_err() {
        return format!("golem {stage} {stream} tail withheld: matches a guarded credential");
    }
    format!(
        "golem {stage} {stream} tail ({} lines):\n::stop-commands::{token}\n{text}\n::{token}::",
        text.lines().count()
    )
}

/// The image's `container.cjs` reports its cgroup's kernel `oom_kill` count as the last stderr
/// line, `golem-oom-kills=<n>`, when it is above zero. Code in the container could print it too,
/// but that only names a memory kill as the observation beside its own failure.
fn memory_kills_reported(stderr: &[u8]) -> bool {
    let text = stderr.strip_suffix(b"\n").unwrap_or(stderr);
    let last = text
        .rsplit(|byte| *byte == b'\n')
        .next()
        .unwrap_or_default();
    last.strip_prefix(b"golem-oom-kills=")
        .and_then(|count| std::str::from_utf8(count).ok())
        .and_then(|count| count.parse::<u64>().ok())
        .is_some_and(|count| count > 0)
}

/// Whether Docker recorded an out-of-memory kill anywhere in the container. It misses about one
/// in five child kills on Blacksmith (cgroup v2, Docker 28.0.4, run 45610209551), so it only
/// backs up the kernel count. Unknown means no.
async fn memory_limited(name: &str) -> bool {
    let mut inspect = docker();
    inspect.args(["inspect", "--format", "{{.State.OOMKilled}}", name]);
    execute(inspect, None, Duration::from_secs(30))
        .await
        .is_ok_and(|(stdout, _)| stdout.trim_ascii() == b"true")
}

fn exit_label(status: Option<ExitStatus>) -> String {
    match status {
        None => "none (host deadline)".to_owned(),
        Some(status) => status
            .code()
            .map_or_else(|| "signal".to_owned(), |code| code.to_string()),
    }
}

/// What a container leaves in the private run log: its stage, exit, duration and output
/// sizes always; its output only with `output_log`, never for agents.
struct Report<'a, 'guard> {
    stage: &'static str,
    harness: Option<&'a str>,
    execution_failure: &'static str,
    output_log: Option<&'a OutputGuard>,
    recorder: Option<crate::session::Observer<'a, 'guard>>,
}

/// Outer errors prohibit ALL publication: destruction was not confirmed.
/// Validation failures before any Docker operation are confirmed-safe inner errors.
async fn lifecycle(
    mut create: Command,
    name: &str,
    input: Option<&[u8]>,
    seconds: u64,
    mut report: Report<'_, '_>,
) -> Result<Result<Execution>> {
    // Include create/start/attach in one host wall-clock budget; the image has
    // its own watchdog, independent of Docker client/host cancellation.
    let started = tokio::time::Instant::now();
    let deadline = started + Duration::from_secs(seconds);
    let operation = async {
        create.stdout(Stdio::piped());
        execute(create, None, Duration::from_secs(seconds.min(60))).await?;
        let mut start = docker();
        start.args(["start", "--attach", "--interactive", name]);
        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
        let (mut execution, status) = capture(start, input, remaining, Some(&mut report)).await?;
        let memory_limit = status.is_some_and(|status| !status.success())
            && (memory_kills_reported(&execution.stderr) || memory_limited(name).await);
        println!(
            "golem container: {} exit {}{} after {}s, stdout {} bytes, stderr {} bytes",
            report.stage,
            exit_label(status),
            if memory_limit {
                ", memory limit hit"
            } else {
                ""
            },
            started.elapsed().as_secs(),
            execution.counts[0],
            execution.counts[1]
        );
        if let Some(guard) = report.output_log {
            let mut token = [0; 18];
            dryoc::rng::copy_randombytes(&mut token);
            let token = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(token);
            for (stream, bytes) in [("stdout", &execution.stdout), ("stderr", &execution.stderr)] {
                println!(
                    "{}",
                    output_report(report.stage, stream, bytes, guard, &token)
                );
            }
        }
        // Exit 124 keeps its timeout handling even after a memory kill.
        if status.is_some_and(|status| status.code() == Some(124)) {
            execution.timed_out = true;
        } else if memory_limit {
            return Err(MEMORY_LIMIT);
        } else if status.is_some_and(|status| status.code() == Some(137)) {
            return Err(KILLED);
        }
        if !execution.timed_out && !status.is_some_and(|status| status.success()) {
            let failure = report
                .recorder
                .as_ref()
                .and_then(|(r, _)| r.failure_hint())
                .unwrap_or(report.execution_failure);
            // Writable harnesses exit non-zero on provider failures too; keep the stream so
            // its classified failure wins over this generic reason in `Execution::finish`.
            if report.harness.is_none() {
                return Err(failure);
            }
            execution.exit_failure = Some(failure);
        }
        Ok(execution)
    };
    let result = operation.await;
    let mut remove = docker();
    remove.args(["rm", "--force", name]);
    let (acknowledgment, _) = execute(remove, None, Duration::from_secs(30))
        .await
        .map_err(|_| "container destruction unconfirmed; publication prohibited")?;
    if std::str::from_utf8(&acknowledgment).map(str::trim) != Ok(name) {
        return Err("container destruction acknowledgment mismatch; publication prohibited");
    }
    // Keep only the reason here. The supervisor still owes destruction proof for any verifier.
    if let Some((recorder, _)) = report.recorder {
        let reason = match &result {
            Ok(execution) if execution.exit_failure.is_some() => "agent_failed",
            Ok(execution) if execution.timed_out => "agent_timeout",
            Ok(_) => "agent_exited",
            Err(error) if *error == MEMORY_LIMIT => "agent_memory_limit",
            Err(error) if *error == KILLED => "agent_killed",
            Err(_) => "agent_failed",
        };
        recorder.confirmed_exit(reason);
    }
    Ok(result)
}

/// The seat as the harness receives it.
#[derive(Clone, Copy)]
pub enum Credential<'a> {
    /// A setup token, passed only as the harness's own environment variable.
    Token(&'a str),
    /// A private directory with the Codex sign-in, mounted writable so Codex can refresh it.
    CodexHome(&'a Path),
    /// A private Pi agent directory with the Codex sign-in in Pi's format, mounted writable so
    /// Pi can refresh it and keep its lock directory beside it.
    PiHome(&'a Path),
}

struct Agent<'a> {
    credential: Credential<'a>,
    harness: &'a str,
    model: Option<&'a str>,
    writable: bool,
}

async fn agent(
    workspace: &Path,
    name: &str,
    settings: &Agent<'_>,
    prompt: &str,
    timeout_seconds: u64,
    recorder: Option<crate::session::Observer<'_, '_>>,
) -> Result<Result<Execution>> {
    let writable = settings.writable;
    // Pi and Codex run writable golems only; the read-only v1 protocol stays on claude.
    if !matches!(
        (settings.harness, writable, settings.credential),
        ("claude", _, Credential::Token(_))
            | ("pi", true, Credential::Token(_) | Credential::PiHome(_))
            | ("codex", true, Credential::CodexHome(_))
    ) {
        return Ok(Err("unsupported harness"));
    }
    let mut create =
        match create_container(workspace, name, writable, writable, false, timeout_seconds) {
            Ok(create) => create,
            Err(error) => return Ok(Err(error)),
        };
    let configured = match (settings.harness, settings.credential) {
        ("pi", credential) => configure_pi(&mut create, credential, settings.model),
        (_, Credential::CodexHome(home)) => configure_codex(&mut create, home, settings.model),
        (_, Credential::Token(seat)) => {
            configure_agent(&mut create, seat, settings.model, writable);
            Ok(())
        }
        (_, Credential::PiHome(_)) => Err("unsupported harness"),
    };
    if let Err(error) = configured {
        return Ok(Err(error));
    }
    lifecycle(
        create,
        name,
        Some(prompt.as_bytes()),
        timeout_seconds,
        Report {
            stage: "agent",
            harness: writable.then_some(settings.harness),
            execution_failure: "harness container execution failed",
            output_log: None,
            recorder,
        },
    )
    .await
}

/// JSON events on stdout, the prompt on stdin, no session. The repository's own Pi setup
/// loads natively: `--approve` trusts the project for this process (`.pi/` settings,
/// extensions, skills, prompts, MCP, packages); context files load anyway. The golem-owned
/// report extension is loaded first, so a project tool with its name is a startup conflict
/// and Pi exits 1 before any event. Themes are interface-only and stay off.
/// An Anthropic seat is only `ANTHROPIC_OAUTH_TOKEN`; a Codex seat is only Pi's `auth.json`
/// in the private agent directory, never an environment value. `--provider` without
/// `--model` is a Pi startup error, so without a requested model Pi picks its default for
/// the only provider it has a sign-in for.
fn configure_pi(
    create: &mut Command,
    credential: Credential<'_>,
    model: Option<&str>,
) -> Result<()> {
    let provider = match credential {
        Credential::Token(seat) => {
            create
                .args(["--env", "ANTHROPIC_OAUTH_TOKEN"])
                .env("ANTHROPIC_OAUTH_TOKEN", seat);
            "anthropic"
        }
        Credential::PiHome(home) => {
            mount(create, home, PI_HOME, false)?;
            golem_runner::codex::PI_PROVIDER
        }
        Credential::CodexHome(_) => return Err("unsupported harness"),
    };
    create
        .args([
            "--env",
            "GOLEM_WRITABLE",
            "--env",
            "GOLEM_HARNESS",
            "--env",
            "GOLEM_PROVIDER",
        ])
        .env("GOLEM_WRITABLE", "1")
        .env("GOLEM_HARNESS", "pi")
        .env("GOLEM_PROVIDER", provider)
        .args([
            IMAGE,
            "--mode",
            "json",
            "--no-session",
            "--session-dir",
            "/tmp/golem-pi-sessions",
            "--approve",
            "--extension",
            "/opt/golem/pi-report.js",
            "--no-themes",
        ]);
    if let Some(model) = model {
        create.args(["--provider", provider, "--model", model]);
    }
    Ok(())
}

/// JSONL events on stdout, the prompt on stdin, the container as the only sandbox, no user
/// configuration (`CODEX_HOME` holds only the sign-in), sessions, history, web search or
/// telemetry. The repository's own `.codex/` layer, rules, hooks and AGENTS.md load
/// natively: `/workspace` is trusted for this run and hook review is bypassed, since
/// nobody can review hooks unattended. No seat value in argv or environment.
fn configure_codex(create: &mut Command, home: &Path, model: Option<&str>) -> Result<()> {
    mount(create, home, CODEX_HOME, false)?;
    create
        .args(["--env", "GOLEM_WRITABLE", "--env", "GOLEM_HARNESS"])
        .env("GOLEM_WRITABLE", "1")
        .env("GOLEM_HARNESS", "codex")
        .args([
            IMAGE,
            "exec",
            "--json",
            "--output-schema",
            CODEX_SCHEMA,
            "--skip-git-repo-check",
            "--dangerously-bypass-approvals-and-sandbox",
            "--ephemeral",
            "--ignore-user-config",
            "--dangerously-bypass-hook-trust",
            "--color",
            "never",
        ]);
    for setting in CODEX_SETTINGS {
        create.args(["--config", setting]);
    }
    if let Some(model) = model {
        create.args(["--model", model]);
    }
    create.arg("-");
    Ok(())
}

/// Checked against codex-rs 0.179.0 `config_toml.rs` and the frozen `--config` vocabulary in
/// `utils/cli/src/legacy_fields.rs`: a key outside that vocabulary makes Codex exit 1 before any
/// event ("unknown configuration field"); its header says new config fields should not join it.
/// `--config` layers sit above project layers, so these few keys win over `.codex/config.toml`.
/// Trust is an inline table on purpose: `overrides.rs` splits dotted keys on every `.` without
/// honoring quotes, so `projects."/workspace".trust_level` would name a key with literal quotes
/// and never match. The loader merges `--config` before resolving trust (`loader/mod.rs`).
const CODEX_SETTINGS: [&str; 6] = [
    "projects={\"/workspace\"={trust_level=\"trusted\"}}",
    "web_search=\"disabled\"",
    "check_for_update_on_startup=false",
    "analytics.enabled=false",
    "feedback.enabled=false",
    "history.persistence=\"none\"",
];

fn configure_agent(create: &mut Command, seat: &str, model: Option<&str>, writable: bool) {
    let settings = if writable {
        writable_settings()
    } else {
        claude_settings()
    };
    create
        .args([
            "--env",
            "CLAUDE_CODE_OAUTH_TOKEN",
            "--env",
            "GOLEM_WRITABLE",
            "--env",
            "GOLEM_HARNESS",
        ])
        .env("CLAUDE_CODE_OAUTH_TOKEN", seat)
        .env("GOLEM_WRITABLE", if writable { "1" } else { "0" })
        .env("GOLEM_HARNESS", "claude")
        .args([
            IMAGE,
            "--print",
            "--output-format",
            if writable { "stream-json" } else { "json" },
        ]);
    if writable {
        create.args([
            "--verbose",
            "--json-schema",
            golem_runner::WRITABLE_RESULT_SCHEMA,
        ]);
    }
    // Project and local settings, hooks, skills, commands, agents and `.mcp.json` load
    // natively; the user source is a fresh, empty directory anyway.
    create.args([
        "--no-session-persistence",
        "--setting-sources",
        "project,local",
    ]);
    if writable {
        // Nobody can answer a prompt: every tool, including project skills and MCP, runs
        // inside the container, limited only by deny rules.
        create.args(["--permission-mode", "bypassPermissions"]);
    } else {
        // The read-only reply protocol's own tools inspect files only; project hooks and
        // MCP servers still run natively, against a read-only workspace mount.
        create.args([
            "--tools",
            "Read,Glob,Grep",
            "--allowedTools",
            "Read(//workspace/**)",
            "Glob(//workspace/**)",
            "Grep(//workspace/**)",
        ]);
    }
    create.args(["--settings", &settings]);
    if let Some(model) = model {
        create.args(["--model", model]);
    }
}

/// # Errors
/// Outer error means destruction is unconfirmed; prohibit publication.
/// Inner error means validation/execution failed safely, including timeout.
pub async fn run(
    workspace: &Path,
    name: &str,
    seat: &str,
    model: Option<&str>,
    prompt: &str,
    timeout_seconds: u64,
) -> Result<Result<(Vec<u8>, Vec<u8>)>> {
    let settings = Agent {
        credential: Credential::Token(seat),
        harness: "claude",
        model,
        writable: false,
    };
    Ok(
        agent(workspace, name, &settings, prompt, timeout_seconds, None)
            .await?
            .and_then(|execution| {
                if execution.timed_out {
                    Err("agent wall-clock budget exhausted")
                } else {
                    Ok((execution.stdout, execution.stderr))
                }
            }),
    )
}

/// # Errors
/// Outer error means destruction is unconfirmed; prohibit publication.
/// Inner error means validation/execution failed safely. Timeout instead returns
/// bounded partial streams with `timed_out`, after confirmed destruction.
pub async fn run_writable(
    workspace: &Path,
    name: &str,
    credential: Credential<'_>,
    harness_model: (&str, Option<&str>),
    prompt: &str,
    timeout_seconds: u64,
    recorder: Option<crate::session::Observer<'_, '_>>,
) -> Result<Result<Execution>> {
    let (harness, model) = harness_model;
    let settings = Agent {
        credential,
        harness,
        model,
        writable: true,
    };
    agent(
        workspace,
        name,
        &settings,
        prompt,
        timeout_seconds,
        recorder,
    )
    .await
}

fn credential_container(
    workspace: &Path,
    name: &str,
    request: &golem_runner::DispatchV1,
    seat: &str,
    seconds: u64,
) -> Result<Command> {
    let mut create = create_container(workspace, name, false, true, false, seconds)?;
    create.args(["--env", "GOLEM_CREDENTIAL_FRAME=1"]);
    match request.harness.as_str() {
        "claude" => configure_agent(&mut create, seat, request.model.as_deref(), true),
        "pi" => configure_pi(
            &mut create,
            Credential::Token(seat),
            request.model.as_deref(),
        )?,
        _ => return Err("unsupported credential harness"),
    }
    Ok(create)
}

/// Credential mode deliberately has no session, mutable host mount, or output consumer.
pub async fn run_credential(
    workspace: &Path,
    name: &str,
    request: &golem_runner::DispatchV1,
    seat: &str,
    input: &[u8],
    seconds: u64,
) -> Result<Result<()>> {
    let create = match credential_container(workspace, name, request, seat, seconds) {
        Ok(create) => create,
        Err(error) => return Ok(Err(error)),
    };
    Ok(lifecycle(
        create,
        name,
        Some(input),
        seconds,
        Report {
            stage: "credential agent",
            harness: None,
            execution_failure: "credential agent failed",
            output_log: None,
            recorder: None,
        },
    )
    .await?
    .and_then(|result| {
        if result.timed_out {
            Err("credential agent timed out")
        } else {
            Ok(())
        }
    }))
}

/// The sibling `<workspace>.golem-tools` must live in the supervisor's private
/// temporary parent. Caller removes that parent only after destruction is confirmed.
/// Activates installed tool paths and Rust's selected toolchain only, never
/// arbitrary repository environment/hooks. Cargo caches use fresh container HOME.
///
/// # Errors
/// Outer error means destruction is unconfirmed; prohibit publication.
/// Inner error means validation, installation, or the run budget failed.
/// Preparation is charged to the run budget; success returns the seconds left for the agent.
pub async fn prepare_target(
    workspace: &Path,
    name: &str,
    guard: &OutputGuard,
    seconds: u64,
) -> Result<Result<u64>> {
    prepare_target_mount(workspace, name, guard, true, seconds).await
}

pub async fn prepare_target_mount(
    workspace: &Path,
    name: &str,
    guard: &OutputGuard,
    writable: bool,
    seconds: u64,
) -> Result<Result<u64>> {
    let start = std::time::Instant::now();
    let tools = match toolchain_path(workspace) {
        Ok(tools) => tools,
        Err(error) => return Ok(Err(error)),
    };
    #[cfg(unix)]
    let (uid, gid) = match workspace_identity(workspace) {
        Ok(identity) => identity,
        Err(error) => return Ok(Err(error)),
    };
    #[cfg(not(unix))]
    if let Err(error) = workspace_identity(workspace) {
        return Ok(Err(error));
    }
    if std::fs::create_dir(&tools).is_err() {
        return Ok(Err("cannot create isolated target toolchain"));
    }
    #[cfg(unix)]
    if std::os::unix::fs::chown(&tools, Some(uid), Some(gid)).is_err() {
        return Ok(Err("cannot set target toolchain owner"));
    }
    let mut create = match create_container(workspace, name, writable, true, true, seconds) {
        Ok(create) => create,
        Err(error) => return Ok(Err(error)),
    };
    create.args([IMAGE, "--prepare-target"]);
    Ok(lifecycle(
        create,
        name,
        None,
        seconds,
        Report {
            stage: "target preparation",
            harness: None,
            execution_failure: "target preparation container execution failed",
            output_log: Some(guard),
            recorder: None,
        },
    )
    .await?
    .and_then(|execution| {
        let remaining = seconds.saturating_sub(start.elapsed().as_secs());
        if execution.timed_out || remaining == 0 {
            Err(PREPARATION_TIMED_OUT)
        } else {
            Ok(remaining)
        }
    }))
}

/// Runs even an absent command in a fresh credential-free container.
///
/// # Errors
/// Outer error means destruction is unconfirmed; prohibit publication.
/// Inner error means validation, command execution, or the verification budget failed.
pub async fn verify(
    workspace: &Path,
    name: &str,
    command: Option<&str>,
    guard: &OutputGuard,
) -> Result<Result<()>> {
    let command = command.unwrap_or(":");
    if command.len() > OUTPUT_BYTES_MAX || command.contains('\0') {
        return Ok(Err("invalid verification command"));
    }
    let mut create =
        match create_container(workspace, name, true, true, false, VERIFY_TIMEOUT_SECONDS) {
            Ok(create) => create,
            Err(error) => return Ok(Err(error)),
        };
    create.args([IMAGE, "--verify-target"]);
    Ok(lifecycle(
        create,
        name,
        Some(command.as_bytes()),
        VERIFY_TIMEOUT_SECONDS,
        Report {
            stage: "verification",
            harness: None,
            execution_failure: "verification container execution failed",
            output_log: Some(guard),
            recorder: None,
        },
    )
    .await?
    .and_then(|execution| {
        if execution.timed_out {
            Err(VERIFY_TIMED_OUT)
        } else {
            Ok(())
        }
    }))
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[tokio::test]
    async fn verified_target_mise_is_available_to_every_run_container() {
        let parent = std::env::var_os("GOLEM_TEST_MISE_CONTAINER_DIR");
        let temporary = match &parent {
            Some(parent) => tempfile::tempdir_in(parent).unwrap(),
            None => tempfile::tempdir().unwrap(),
        };
        let workspace = temporary.path().join("workspace");
        std::fs::create_dir(&workspace).unwrap();
        let lookalike = workspace.join("workspace.golem-mise");
        std::fs::write(&lookalike, b"not a verified executable").unwrap();
        let baseline =
            create_container(&workspace, "golem-test-mise", false, false, false, 30).unwrap();
        assert!(
            !baseline
                .as_std()
                .get_args()
                .any(|arg| arg == "GOLEM_TARGET_MISE=1")
        );
        let sibling = crate::target_mise::mount_source(&workspace);
        std::os::unix::fs::symlink(&lookalike, &sibling).unwrap();
        assert!(create_container(&workspace, "golem-test-mise", false, false, false, 30).is_err());
        std::fs::remove_file(sibling).unwrap();

        let seconds = crate::target_mise::tests::prepare_fixture(&workspace).await;
        let tools = toolchain_path(&workspace).unwrap();
        std::fs::create_dir(&tools).unwrap();
        for (writable, target, preparing) in [
            (false, false, false),
            (true, true, true),
            (true, true, false),
        ] {
            let command = create_container(
                &workspace,
                "golem-test-mise",
                writable,
                target,
                preparing,
                seconds,
            )
            .unwrap();
            let source = crate::target_mise::mount_source(&workspace);
            let mount = format!(
                "type=bind,source={},target=/usr/local/bin/mise,readonly,bind-propagation=rprivate",
                source.display()
            );
            let args: Vec<_> = command.as_std().get_args().collect();
            assert!(
                args.windows(2)
                    .any(|pair| pair[0] == "--mount" && pair[1] == mount.as_str())
            );
            assert!(
                args.windows(2)
                    .any(|pair| pair[0] == "--env" && pair[1] == "GOLEM_TARGET_MISE=1")
            );
        }

        // The existing agent-container task supplies an image and opts into real execution.
        if parent.is_some() {
            std::fs::remove_dir(tools).unwrap();
            let guard = OutputGuard::default();
            let id = std::process::id();
            prepare_target(&workspace, &format!("golem-mise-prepare-{id}"), &guard, 600)
                .await
                .unwrap()
                .unwrap();
            verify(
                &workspace,
                &format!("golem-mise-verify-{id}"),
                Some(r#"test -x /target-tools/shadow/mise && version=$(mise --version) && printf '%s\n' "$version" && test "$version" = fixture-mise"#),
                &guard,
            )
            .await.unwrap().unwrap();
        }
    }

    #[cfg(unix)]
    #[test]
    fn credential_container_mounts_workspace_and_tools_read_only_and_takes_profile_data_only_on_stdin()
     {
        let temporary = tempfile::tempdir().unwrap();
        let workspace = temporary.path().join("workspace");
        std::fs::create_dir(&workspace).unwrap();
        std::fs::create_dir(toolchain_path(&workspace).unwrap()).unwrap();
        let mut request = crate::tests::request();
        for harness in ["claude", "pi"] {
            request.harness = harness.into();
            let command = credential_container(
                &workspace,
                "golem-test-credential",
                &request,
                "synthetic-seat",
                30,
            )
            .unwrap();
            let args: Vec<_> = command
                .as_std()
                .get_args()
                .filter_map(std::ffi::OsStr::to_str)
                .collect();
            for target in ["/workspace", "/target-tools"] {
                assert!(
                    args.iter()
                        .any(|arg| arg.contains(&format!("target={target},readonly,")))
                );
                assert_eq!(
                    args.iter()
                        .filter(|arg| arg.contains(&format!("target={target},")))
                        .count(),
                    1
                );
            }
            assert!(args.contains(&"GOLEM_CREDENTIAL_FRAME=1"));
            assert!(args.contains(&"--interactive"));
            assert!(args.contains(&"--log-driver=none"));
            assert!(
                !args
                    .iter()
                    .any(|arg| arg.contains("GOLEM_PROFILE_") || arg.contains("ACTIONS_ID_TOKEN"))
            );
            assert!(
                command
                    .as_std()
                    .get_envs()
                    .all(|(name, _)| !name.to_string_lossy().contains("PROFILE")
                        && !name.to_string_lossy().contains("ACTIONS_ID_TOKEN"))
            );
        }
        request.harness = "codex".into();
        assert!(
            credential_container(
                &workspace,
                "golem-test-credential",
                &request,
                "synthetic-seat",
                30
            )
            .is_err()
        );
    }

    #[test]
    fn settings_deny_every_read_tool_outside_workspace() {
        let settings: serde_json::Value = serde_json::from_str(&claude_settings()).unwrap();
        let deny = settings["permissions"]["deny"].as_array().unwrap();
        for root in FORBIDDEN_READ_ROOTS {
            for tool in ["Read", "Glob", "Grep"] {
                assert!(
                    deny.iter()
                        .any(|rule| rule == &format!("{tool}(//{root}/**)")),
                    "{tool} must deny /{root}"
                );
            }
        }
    }

    #[test]
    fn agent_output_format_matches_execution_mode() {
        for (writable, format) in [(false, "json"), (true, "stream-json")] {
            let mut command = docker();
            configure_agent(&mut command, "sentinel", None, writable);
            let args: Vec<_> = command.as_std().get_args().collect();
            assert!(
                args.windows(2)
                    .any(|pair| pair[0] == "--output-format" && pair[1] == format)
            );
            assert_eq!(args.iter().any(|arg| *arg == "--verbose"), writable);
            assert_eq!(args.iter().any(|arg| *arg == "--json-schema"), writable);
            if writable {
                assert!(args.windows(2).any(|pair| pair[0] == "--json-schema"
                    && pair[1] == golem_runner::WRITABLE_RESULT_SCHEMA));
            }
        }
    }

    fn harness_args(command: &Command) -> Vec<String> {
        let args: Vec<_> = command
            .as_std()
            .get_args()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect();
        let image = args.iter().position(|arg| arg == IMAGE).unwrap();
        args[image + 1..].to_vec()
    }

    // Flags that kept repository harness configuration from loading; none may return.
    const DISABLING_FLAGS: [&str; 16] = [
        "--safe-mode",
        "--strict-mcp-config",
        "--mcp-config",
        "--disable-slash-commands",
        "--bare",
        "--offline",
        "--no-approve",
        "--no-extensions",
        "--no-skills",
        "--no-prompt-templates",
        "--no-context-files",
        "--no-mcp",
        "--append-system-prompt",
        "--ignore-rules",
        "project_doc_max_bytes=0",
        "--disable-hooks",
    ];

    #[test]
    fn claude_loads_project_configuration_and_keeps_the_result_channel() {
        for writable in [true, false] {
            let mut command = docker();
            configure_agent(
                &mut command,
                "sentinel",
                Some("claude-sonnet-5-5"),
                writable,
            );
            let harness = harness_args(&command);
            let pair = |flag: &str, value: &str| {
                harness
                    .windows(2)
                    .any(|pair| pair[0] == flag && pair[1] == value)
            };
            for flag in DISABLING_FLAGS {
                assert!(!harness.iter().any(|arg| arg == flag), "{flag}");
            }
            assert!(pair("--setting-sources", "project,local"));
            assert!(!harness.iter().any(|arg| arg == "--max-turns"));
            assert!(pair("--model", "claude-sonnet-5-5"));
            for flag in ["--print", "--no-session-persistence", "--settings"] {
                assert!(harness.iter().any(|arg| arg == flag), "{flag}");
            }
            let settings =
                harness[harness.iter().position(|arg| arg == "--settings").unwrap() + 1].clone();
            assert!(!settings.contains("Hooks"), "project hooks stay enabled");
            assert_eq!(
                pair("--permission-mode", "bypassPermissions"),
                writable,
                "unattended writable runs never wait for a prompt"
            );
            assert_eq!(
                harness.iter().any(|arg| arg == "--tools"),
                !writable,
                "writable runs keep every tool, including project skills and MCP"
            );
            assert!(
                !harness.iter().any(|arg| arg == "sentinel"),
                "seat never in argv"
            );
        }
    }

    #[test]
    fn pi_runs_json_events_with_project_trust_the_report_extension_and_only_its_seat() {
        let home = std::env::temp_dir().join("golem-pi-fixture");
        for (credential, provider, model) in [
            (Credential::Token("sentinel"), "anthropic", None),
            (
                Credential::Token("sentinel"),
                "anthropic",
                Some("claude-sonnet-5-5"),
            ),
            (Credential::PiHome(&home), "openai-codex", None),
            (
                Credential::PiHome(&home),
                "openai-codex",
                Some("gpt-6.1-sol"),
            ),
        ] {
            let mut command = docker();
            configure_pi(&mut command, credential, model).unwrap();
            let command = command.as_std();
            let args: Vec<_> = command
                .get_args()
                .map(|arg| arg.to_string_lossy().into_owned())
                .collect();
            let image = args.iter().position(|arg| arg == IMAGE).unwrap();
            let mounts: Vec<_> = args[..image]
                .windows(2)
                .filter(|pair| pair[0] == "--mount")
                .map(|pair| pair[1].clone())
                .collect();
            let seated = matches!(credential, Credential::PiHome(_));
            if seated {
                assert_eq!(
                    mounts,
                    [format!(
                        "type=bind,source={},target={PI_HOME},bind-propagation=rprivate",
                        home.display()
                    )],
                    "writable, outside /workspace"
                );
            } else {
                assert_eq!(mounts, [] as [String; 0]);
            }
            let harness = &args[image + 1..];
            let pair = |flag: &str, value: &str| {
                harness
                    .windows(2)
                    .any(|pair| pair[0] == flag && pair[1] == value)
            };
            assert!(pair("--mode", "json"));
            assert!(pair("--extension", "/opt/golem/pi-report.js"));
            assert!(pair("--session-dir", "/tmp/golem-pi-sessions"));
            for flag in ["--no-session", "--approve", "--no-themes"] {
                assert!(harness.iter().any(|arg| arg == flag), "{flag}");
            }
            for flag in DISABLING_FLAGS.iter().chain(&["--tools"]) {
                assert!(!harness.iter().any(|arg| arg == flag), "{flag}");
            }
            assert_eq!(
                harness.iter().filter(|arg| *arg == "--extension").count(),
                1
            );
            assert_eq!(
                model.is_some(),
                pair("--provider", provider) && pair("--model", model.unwrap_or_default())
            );
            assert_eq!(
                harness.iter().any(|arg| arg == "--provider"),
                model.is_some(),
                "Pi rejects --provider without --model"
            );
            assert!(
                !args.iter().any(|arg| arg == "sentinel"),
                "seat never in argv"
            );
            let env: Vec<_> = command
                .get_envs()
                .filter_map(|(key, value)| Some((key.to_str()?, value?.to_str()?)))
                .collect();
            assert_eq!(
                env.contains(&("ANTHROPIC_OAUTH_TOKEN", "sentinel")),
                !seated
            );
            assert_eq!(
                args.iter().any(|arg| arg == "ANTHROPIC_OAUTH_TOKEN"),
                !seated,
                "a Codex seat never forwards an Anthropic token"
            );
            assert!(env.contains(&("GOLEM_PROVIDER", provider)));
            assert!(env.contains(&("GOLEM_HARNESS", "pi")));
            assert!(env.contains(&("GOLEM_WRITABLE", "1")));
            assert!(!env.iter().any(|(key, _)| *key == "CLAUDE_CODE_OAUTH_TOKEN"));
            if seated {
                assert!(env.iter().all(|(key, _)| !key.contains("TOKEN")));
            }
        }
        let mut command = docker();
        assert!(
            configure_pi(&mut command, Credential::CodexHome(&home), None).is_err(),
            "Pi never reads Codex's own format"
        );
    }

    #[tokio::test]
    async fn pi_is_writable_only_and_unknown_harnesses_never_start_a_container() {
        let home = Path::new("/unused-home");
        for (harness, writable, credential) in [
            ("pi", false, Credential::Token("sentinel")),
            ("codex", true, Credential::Token("sentinel")),
            ("codex", false, Credential::CodexHome(home)),
            ("claude", true, Credential::CodexHome(home)),
            ("pi", true, Credential::CodexHome(home)),
            ("pi", false, Credential::PiHome(home)),
            ("codex", true, Credential::PiHome(home)),
            ("claude", true, Credential::PiHome(home)),
            ("claude", false, Credential::PiHome(home)),
            ("", true, Credential::Token("sentinel")),
        ] {
            let settings = Agent {
                credential,
                harness,
                model: None,
                writable,
            };
            let result = agent(
                Path::new("/unused"),
                "golem-test",
                &settings,
                "prompt",
                60,
                None,
            )
            .await;
            assert!(
                matches!(result, Ok(Err("unsupported harness"))),
                "{harness}"
            );
        }
    }

    #[test]
    fn harness_entrypoint_is_absolute_even_with_target_tool_paths() {
        let entrypoint = include_str!("../container.cjs");
        assert!(entrypoint.contains("harnessEntry('/opt/golem/claude-entry'"));
        assert!(entrypoint.contains("harnessEntry('/opt/golem/pi-entry'"));
        assert!(entrypoint.contains("javascript ? '/usr/local/bin/node' : entry"));
        let dockerfile = include_str!("../agent.Dockerfile");
        assert!(dockerfile.contains("COPY pi-report.js /opt/golem/pi-report.js"));
        assert!(dockerfile.contains("/opt/golem/pi-entry"));
        assert!(entrypoint.contains("harnessEntry('/opt/golem/codex-entry'"));
        assert!(entrypoint.contains(&format!("CODEX_HOME: '{CODEX_HOME}'")));
        assert!(entrypoint.contains(&format!("'{PI_HOME}'")));
        assert!(dockerfile.contains(&format!("{CODEX_HOME} {PI_HOME} ")));
        assert!(dockerfile.contains(&format!("{PI_HOME}/auth.json")));
        assert!(dockerfile.contains(&format!("COPY codex-result-schema.json {CODEX_SCHEMA}")));
        assert!(dockerfile.contains("/opt/golem/codex-entry"));
    }

    /// A tool bump is one line in agent.mise.toml: the image build reads each exact pin from
    /// there and asserts the installed tool reports it, so the Dockerfile repeats no version.
    #[test]
    fn image_asserts_every_tool_pin_it_reads_from_agent_mise_toml() {
        let config: toml::Table = toml::from_str(include_str!("../agent.mise.toml")).unwrap();
        let tools = config["tools"].as_table().unwrap();
        let dockerfile = include_str!("../agent.Dockerfile");
        let checks = [
            (
                "npm:@anthropic-ai/claude-code",
                "claude=\"$(pin '\"npm:@anthropic-ai/claude-code\"')\"",
                "claude --version | grep -Fx -- \"$claude (Claude Code)\"",
            ),
            (
                "npm:@earendil-works/pi-coding-agent",
                "pi=\"$(pin '\"npm:@earendil-works/pi-coding-agent\"')\"",
                "pi --version | grep -Fx -- \"$pi\"",
            ),
            (
                "npm:@openai/codex",
                "codex=\"$(pin '\"npm:@openai/codex\"')\"",
                "codex --version | grep -Fx -- \"codex-cli $codex\"",
            ),
            (
                "uv",
                "uv=\"$(pin uv)\"",
                "uv --version | awk -v version=\"$uv\" '$1 == \"uv\" && $2 == version",
            ),
        ];
        assert_eq!(tools.len(), checks.len(), "every pinned tool is asserted");
        for (name, read, assertion) in checks {
            let pin = &tools[name];
            let version = pin.get("version").unwrap_or(pin).as_str().unwrap();
            let parts: Vec<_> = version.split('.').collect();
            assert!(
                parts.len() == 3
                    && parts
                        .iter()
                        .all(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit())),
                "{name} is pinned exactly: {version}"
            );
            assert!(
                dockerfile.contains(read),
                "{name} read from agent.mise.toml"
            );
            assert!(dockerfile.contains(assertion), "{name} version asserted");
            assert!(
                !dockerfile.contains(version),
                "{name} {version} repeated in the Dockerfile"
            );
        }
    }

    #[test]
    fn codex_runs_json_exec_with_its_private_home_and_no_seat_in_argv_or_environment() {
        for model in [None, Some("gpt-5.5")] {
            let mut command = docker();
            let home = std::env::temp_dir().join("golem-seat-fixture");
            configure_codex(&mut command, &home, model).unwrap();
            let command = command.as_std();
            let args: Vec<_> = command
                .get_args()
                .map(|arg| arg.to_string_lossy().into_owned())
                .collect();
            let image = args.iter().position(|arg| arg == IMAGE).unwrap();
            let mounts: Vec<_> = args[..image]
                .windows(2)
                .filter(|pair| pair[0] == "--mount")
                .map(|pair| pair[1].clone())
                .collect();
            assert_eq!(
                mounts,
                [format!(
                    "type=bind,source={},target={CODEX_HOME},bind-propagation=rprivate",
                    home.display()
                )],
                "writable, outside /workspace"
            );
            let harness = &args[image + 1..];
            assert_eq!(harness[0], "exec");
            assert_eq!(harness.last().unwrap(), "-", "prompt on stdin");
            let pair = |flag: &str, value: &str| {
                harness
                    .windows(2)
                    .any(|pair| pair[0] == flag && pair[1] == value)
            };
            assert!(pair("--output-schema", CODEX_SCHEMA));
            assert!(pair("--color", "never"));
            for flag in [
                "--json",
                "--skip-git-repo-check",
                "--dangerously-bypass-approvals-and-sandbox",
                "--ephemeral",
                "--ignore-user-config",
                "--dangerously-bypass-hook-trust",
            ] {
                assert!(harness.iter().any(|arg| arg == flag), "{flag}");
            }
            for flag in DISABLING_FLAGS {
                assert!(!harness.iter().any(|arg| arg == flag), "{flag}");
            }
            for setting in CODEX_SETTINGS {
                assert!(pair("--config", setting), "{setting}");
            }
            // An inline table: a quoted dotted key would keep its quotes and never match.
            assert!(pair(
                "--config",
                r#"projects={"/workspace"={trust_level="trusted"}}"#
            ));
            assert!(
                !harness
                    .iter()
                    .any(|arg| arg.starts_with("projects.") || arg.contains("project_doc")),
                "project documentation and trust are not overridden away"
            );
            assert_eq!(model.is_some(), pair("--model", model.unwrap_or_default()));
            assert!(!harness.iter().any(|arg| arg == "--model") || model.is_some());
            let env: Vec<_> = command
                .get_envs()
                .filter_map(|(key, value)| Some((key.to_str()?, value?.to_str()?)))
                .collect();
            assert!(env.contains(&("GOLEM_HARNESS", "codex")));
            assert!(env.contains(&("GOLEM_WRITABLE", "1")));
            assert!(
                env.iter()
                    .all(|(key, _)| !key.contains("TOKEN") && !key.contains("CODEX"))
            );
        }
        let schema: serde_json::Value =
            serde_json::from_str(include_str!("../codex-result-schema.json")).unwrap();
        assert_eq!(
            schema["required"],
            serde_json::json!(["disposition", "message", "commit_message"])
        );
        assert_eq!(schema["additionalProperties"], false);
        assert_eq!(
            schema["properties"]["disposition"]["enum"],
            serde_json::json!(["completed", "blocked"])
        );
        let commit = &schema["properties"]["commit_message"]["anyOf"];
        assert_eq!(commit[1]["type"], "null");
        assert_eq!(
            commit[0]["required"],
            serde_json::json!(["subject", "body"])
        );
        assert_eq!(commit[0]["additionalProperties"], false);
        assert_eq!(
            commit[0]["properties"]["body"]["type"],
            serde_json::json!(["string", "null"])
        );
        assert!(
            !include_str!("../codex-result-schema.json").contains("Length"),
            "strict mode"
        );
    }

    /// Records through the image's own filter, as `container.cjs` applies it to harness stdout.
    fn filtered(filter: &str, records: &[serde_json::Value]) -> String {
        use std::io::Write as _;
        let mut child = std::process::Command::new("node")
            .args([
                "-e",
                "const filter = require(process.argv[1])[process.argv[2]];
                 for (const line of require('node:fs').readFileSync(0, 'utf8').split('\\n').filter(Boolean)) {
                   const kept = filter(line);
                   if (kept !== undefined) process.stdout.write(kept + '\\n');
                 }",
                concat!(env!("CARGO_MANIFEST_DIR"), "/container.cjs"),
                filter,
            ])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut input = String::new();
        for record in records {
            input.push_str(&record.to_string());
            input.push('\n');
        }
        child
            .stdin
            .take()
            .unwrap()
            .write_all(input.as_bytes())
            .unwrap();
        let output = child.wait_with_output().unwrap();
        assert!(output.status.success());
        String::from_utf8(output.stdout).unwrap()
    }

    const PRIVATE: &str = "PRIVATE-PROVIDER-TEXT";

    /// The runner's judgment of a harness stream after the image's filter; provider text
    /// marked `PRIVATE` must never reach it.
    fn judge(
        harness: &str,
        records: &[serde_json::Value],
        timed_out: bool,
    ) -> (Option<&'static str>, golem_runner::ProviderStop) {
        let projected = filtered(&format!("{harness}Record"), records);
        assert!(!projected.contains(PRIVATE), "{projected}");
        let mut stream = golem_runner::HarnessStream::new(harness);
        stream.feed(projected.as_bytes());
        let (result, stop) = stream.finish_with_provider(None, timed_out, &OutputGuard::default());
        (result.err(), stop)
    }

    /// One Codex turn that failed with `message`, as codex-rs 0.179.0 writes it.
    fn assert_codex_turn_failed(message: &str, expected: &'static str) {
        let records = [
            serde_json::json!({"type":"thread.started","thread_id":"t"}),
            serde_json::json!({"type":"turn.started"}),
            serde_json::json!({"type":"turn.failed","error":{"message":message}}),
        ];
        assert_eq!(
            judge("codex", &records, false),
            (Some(expected), golem_runner::ProviderStop::default()),
            "{message}"
        );
    }

    #[test]
    fn codex_sign_in_and_transient_failures_leave_the_container_only_as_fixed_classes() {
        use golem_runner::{PROVIDER_UNAVAILABLE, ProviderStop, SIGN_IN_REJECTED};
        use serde_json::json;
        const OTHER: &str = "harness did not complete successfully";
        let start = [
            json!({"type":"thread.started","thread_id":"01a1cb6c-24f6-71c1-abec-4be3972260c7"}),
            json!({"type":"turn.started"}),
        ];
        // Captured from codex-cli 0.166.0 with an invented sign-in the provider refused.
        let refused = "Your access token could not be refreshed. Please log out and sign in again.";
        let mut captured = start.to_vec();
        captured.push(json!({"type":"error","message":refused}));
        captured.push(json!({"type":"turn.failed","error":{"message":refused}}));
        assert_eq!(
            judge("codex", &captured, false),
            (Some(SIGN_IN_REJECTED), ProviderStop::default())
        );
        // At the deadline the run is incomplete; the runner blocks it only without changes.
        assert_eq!(
            judge("codex", &captured, true),
            (
                None,
                ProviderStop {
                    at_deadline: Some(SIGN_IN_REJECTED),
                    resume_at: None
                }
            )
        );
        // Messages as codex-rs rust-v0.179.0 `protocol/src/error.rs` and `login/src/auth/manager.rs`
        // write them; `PRIVATE` stands for provider text inside them.
        for (message, expected) in [
            (
                format!("unexpected status 401 Unauthorized: {PRIVATE}"),
                SIGN_IN_REJECTED,
            ),
            (
                "Your access token could not be refreshed because your refresh token has expired. Please log out and sign in again.".to_owned(),
                SIGN_IN_REJECTED,
            ),
            // The status decides; sign-in or billing words in the provider body never do.
            (
                format!("unexpected status 503 Service Unavailable: please sign in again, check billing {PRIVATE}"),
                PROVIDER_UNAVAILABLE,
            ),
            (
                format!("unexpected status 403 Forbidden: usage limit {PRIVATE}"),
                OTHER,
            ),
            (
                "exceeded retry limit, last status: 429 Too Many Requests, request id: req_1".to_owned(),
                PROVIDER_UNAVAILABLE,
            ),
            (
                format!("stream disconnected before completion: {PRIVATE}"),
                PROVIDER_UNAVAILABLE,
            ),
            // A fresh run meets the same content filter.
            (
                "stream disconnected before completion: Incomplete response returned, reason: content_filter".to_owned(),
                OTHER,
            ),
            (format!("rate limit exceeded: {PRIVATE}"), PROVIDER_UNAVAILABLE),
            ("request timed out".to_owned(), PROVIDER_UNAVAILABLE),
            (
                "Selected model is at capacity. Please try a different model.".to_owned(),
                PROVIDER_UNAVAILABLE,
            ),
            (
                "Policy-restricted capacity is unavailable. Please try again later.".to_owned(),
                PROVIDER_UNAVAILABLE,
            ),
            ("Flex capacity unavailable.".to_owned(), PROVIDER_UNAVAILABLE),
            (
                "We’re currently experiencing high demand, which may cause temporary errors.".to_owned(),
                PROVIDER_UNAVAILABLE,
            ),
            (
                format!("Error while reading the server response: {PRIVATE}, request id: req_1"),
                PROVIDER_UNAVAILABLE,
            ),
            (format!("Connection failed: {PRIVATE}"), PROVIDER_UNAVAILABLE),
        ] {
            assert_codex_turn_failed(&message, expected);
        }
    }

    #[test]
    fn codex_quota_and_lasting_failures_leave_the_container_only_as_fixed_classes() {
        use golem_runner::USAGE_LIMIT;
        const OTHER: &str = "harness did not complete successfully";
        for (message, expected) in [
            (
                "Quota exceeded. Check your plan and billing details.".to_owned(),
                USAGE_LIMIT,
            ),
            (
                "Your API key has reached its spend limit.".to_owned(),
                USAGE_LIMIT,
            ),
            (
                "Your workspace is out of credits. Add credits to continue.".to_owned(),
                USAGE_LIMIT,
            ),
            (
                "You hit your spend cap set in your workspace. Increase your spend cap to continue.".to_owned(),
                USAGE_LIMIT,
            ),
            (
                "You’ve hit your usage limit. Upgrade to Pro (https://chatgpt.com/explore/pro), visit https://chatgpt.com/settings/usage to purchase more credits or try again at 3:05 PM.".to_owned(),
                USAGE_LIMIT,
            ),
            (
                "Codex ran out of room in the model's context window. Start a new thread or clear earlier history before retrying.".to_owned(),
                OTHER,
            ),
            (
                "To use Codex with your ChatGPT plan, upgrade to Plus: https://chatgpt.com/explore/plus.".to_owned(),
                OTHER,
            ),
            ("timeout waiting for child process to exit".to_owned(), OTHER),
            ("turn failed".to_owned(), OTHER),
        ] {
            assert_codex_turn_failed(&message, expected);
        }
    }

    #[test]
    fn codex_reconnects_and_reroutes_leave_the_container_only_as_classes_and_models() {
        use golem_runner::ProviderStop;
        use serde_json::json;
        let start = [
            json!({"type":"thread.started","thread_id":"01a1cb6c-24f6-71c1-abec-4be3972260c7"}),
            json!({"type":"turn.started"}),
        ];
        // Reconnect notices are transient whatever error they name in parentheses.
        let reconnect = |text: &str| json!({"type":"error","message":text});
        let notices = [
            format!("Reconnecting... waiting for network (Connection failed: {PRIVATE})"),
            format!("Reconnecting... 2/5 (unexpected status 401 Unauthorized: {PRIVATE})"),
            format!("Reconnecting... 3/5 (You’ve hit your usage limit. {PRIVATE})"),
        ];
        for notice in &notices {
            let mut cut = start.to_vec();
            cut.push(reconnect(notice));
            assert_eq!(
                judge("codex", &cut, true),
                (
                    None,
                    ProviderStop {
                        at_deadline: Some(golem_runner::PROVIDER_UNAVAILABLE),
                        resume_at: None
                    }
                ),
                "{notice}"
            );
        }
        let answer = json!({"type":"item.completed","item":{"id":"item_1","type":"agent_message",
            "text":json!({"disposition":"completed","message":"done","commit_message":null}).to_string()}});
        // Reconnected, rerouted and finished; the reroute's reason never leaves the container.
        let mut recovered = start.to_vec();
        recovered.extend([
            reconnect(&notices[0]),
            json!({"type":"item.completed","item":{"id":"item_2","type":"error",
                "message":format!("model rerouted: gpt-5.5 -> gpt-5.5-mini ({PRIVATE})")}}),
            json!({"type":"item.completed","item":{"id":"item_3","type":"error",
                "message":format!("config warning: {PRIVATE}")}}),
            answer,
            json!({"type":"turn.completed","usage":{}}),
        ]);
        assert_eq!(
            judge("codex", &recovered, false),
            (None, ProviderStop::default())
        );
        let projected = filtered("codexRecord", &recovered);
        assert!(
            projected.contains(r#""rerouted":"gpt-5.5-mini""#),
            "{projected}"
        );
        // A target that is not one model token passes nothing.
        let prose = json!({"type":"item.completed","item":{"id":"item_4","type":"error",
            "message":format!("model rerouted: gpt-5.5 -> leaked {PRIVATE} words")}});
        let projected = filtered("codexRecord", &[prose]);
        assert!(
            !projected.contains(PRIVATE) && !projected.contains("rerouted"),
            "{projected}"
        );
    }

    #[test]
    fn claude_failures_leave_the_container_only_as_fixed_classes() {
        use golem_runner::{PROVIDER_UNAVAILABLE, ProviderStop, SIGN_IN_REJECTED, USAGE_LIMIT};
        use serde_json::json;
        let assistant = |fields: serde_json::Value, text: &str| {
            let mut record = json!({"type":"assistant","message":{"model":"claude-observed",
                "content":[{"type":"text","text":format!("{text} {PRIVATE}")}]}});
            record
                .as_object_mut()
                .unwrap()
                .extend(fields.as_object().unwrap().clone());
            record
        };
        let failed = |subtype: &str, text: &str| {
            json!({"type":"result","subtype":subtype,"is_error":true,
                "result":format!("{text} {PRIVATE}"),"modelUsage":{}})
        };
        let rejected = json!({"type":"rate_limit_event",
            "rate_limit_info":{"status":"rejected","resetsAt":1_900_000_000}});
        let reset = ProviderStop {
            at_deadline: None,
            resume_at: Some(1_900_000_000),
        };
        let none = ProviderStop::default();
        let limit = "You’ve hit your session limit · resets 3pm (Europe/Berlin)";
        for (records, expected) in [
            // The subscription window was rejected; only its structured reset passes on.
            (
                vec![
                    rejected.clone(),
                    assistant(json!({"error":"rate_limit","api_error_status":429}), limit),
                    failed("success", limit),
                ],
                (Some(USAGE_LIMIT), reset),
            ),
            // The same limit text without a structured reset invents none.
            (
                vec![failed("success", "Claude AI usage limit reached")],
                (Some(USAGE_LIMIT), none),
            ),
            (
                vec![
                    assistant(
                        json!({"api_error_status":529,"api_error_type":"overloaded_error"}),
                        "API Error: 529",
                    ),
                    failed("success", "API Error: 529"),
                ],
                (Some(PROVIDER_UNAVAILABLE), none),
            ),
            // A rate limit while the subscription window is rejected is that window's limit.
            (
                vec![
                    rejected.clone(),
                    assistant(
                        json!({"error":{"type":"rate_limit_error"}}),
                        "API Error: 429",
                    ),
                    failed("success", "API Error: 429"),
                ],
                (Some(USAGE_LIMIT), reset),
            ),
            // Without a rejected window it is a passing rate limit.
            (
                vec![
                    assistant(
                        json!({"error":{"type":"rate_limit_error"}}),
                        "API Error: 429",
                    ),
                    failed("success", "API Error: 429"),
                ],
                (Some(PROVIDER_UNAVAILABLE), none),
            ),
            (
                vec![
                    assistant(json!({"error":"authentication_failed"}), "Not logged in"),
                    failed("success", "Not logged in · Please run /login"),
                ],
                (Some(SIGN_IN_REJECTED), none),
            ),
            // A later ordinary answer clears an earlier API error.
            (
                vec![
                    assistant(json!({"api_error_status":500}), "API Error: 500"),
                    assistant(json!({}), "working"),
                    failed("error_max_turns", "stopped"),
                ],
                (Some("harness did not complete successfully"), none),
            ),
        ] {
            assert_eq!(judge("claude", &records, false), expected, "{records:?}");
        }
        let success = json!({"type":"result","subtype":"success","is_error":false,
            "result":PRIVATE,"modelUsage":{"claude-observed":{}},
            "structured_output":{"disposition":"completed","message":"done"}});
        let projected = filtered("claudeRecord", &[rejected, success]);
        assert!(!projected.contains("failure") && !projected.contains(PRIVATE));
    }

    #[test]
    fn claude_limit_texts_are_quota_but_a_full_context_is_not() {
        use golem_runner::{ProviderStop, USAGE_LIMIT};
        use serde_json::json;
        let failed = |subtype: &str, text: &str| {
            json!({"type":"result","subtype":subtype,"is_error":true,
                "result":format!("{text} {PRIVATE}"),"modelUsage":{}})
        };
        let none = ProviderStop::default();
        for (records, expected) in [
            (
                vec![failed("success", "You've reached your weekly limit")],
                (Some(USAGE_LIMIT), none),
            ),
            (
                vec![failed("success", "5-hour limit reached ∙ resets 7pm")],
                (Some(USAGE_LIMIT), none),
            ),
            // A full context window is no subscription limit.
            (
                vec![failed(
                    "success",
                    "Context limit reached · /compact or /clear to continue",
                )],
                (Some("harness did not complete successfully"), none),
            ),
        ] {
            assert_eq!(judge("claude", &records, false), expected, "{records:?}");
        }
    }

    #[test]
    fn pi_failures_leave_the_container_only_as_fixed_classes() {
        use golem_runner::{PROVIDER_UNAVAILABLE, ProviderStop, USAGE_LIMIT};
        use serde_json::json;
        let end = |error: &str| {
            json!({"type":"message_end","message":{"role":"assistant","model":"m",
                "stopReason":"error","errorMessage":format!("{error} {PRIVATE}"),"content":[]}})
        };
        let retried = |error: Option<&str>| {
            json!({"type":"auto_retry_end","success":error.is_none(),"attempt":3,
                "finalError":error.map(|error| format!("{error} {PRIVATE}"))})
        };
        let settled = json!({"type":"agent_settled","aborted":false});
        for (records, expected) in [
            (
                vec![end("429 insufficient_quota"), settled.clone()],
                USAGE_LIMIT,
            ),
            (
                vec![end("503 upstream connect error"), settled.clone()],
                PROVIDER_UNAVAILABLE,
            ),
            (
                vec![end("Request failed with status code 502"), settled.clone()],
                PROVIDER_UNAVAILABLE,
            ),
            // Numbers in the text are no status: this needs a shorter prompt, not a retry.
            (
                vec![
                    end("exceed context limit: 188000 + 512 > 200000"),
                    settled.clone(),
                ],
                "harness did not complete successfully",
            ),
            (
                vec![
                    end("terminated"),
                    retried(Some("529 overloaded")),
                    settled.clone(),
                ],
                PROVIDER_UNAVAILABLE,
            ),
            // A recovered retry leaves no class behind.
            (
                vec![
                    retried(Some("529 overloaded")),
                    retried(None),
                    end("invalid tool schema"),
                    settled.clone(),
                ],
                "harness did not complete successfully",
            ),
        ] {
            assert_eq!(
                judge("pi", &records, false),
                (Some(expected), ProviderStop::default()),
                "{records:?}"
            );
        }
    }

    #[test]
    fn image_entrypoint_uses_a_trusted_timeout_before_claude() {
        let dockerfile = include_str!("../agent.Dockerfile");
        assert!(dockerfile.contains("ENTRYPOINT [\"/usr/local/bin/golem-timeout\"]"));
        assert!(dockerfile.contains("exec /usr/bin/timeout --signal=KILL"));
    }

    #[test]
    fn golem_settings_only_deny_and_never_disable_project_hooks() {
        for settings in [writable_settings(), claude_settings()] {
            let settings: serde_json::Value = serde_json::from_str(&settings).unwrap();
            assert_eq!(settings.as_object().unwrap().len(), 1, "{settings}");
            let deny = settings["permissions"]["deny"].as_array().unwrap();
            for tool in ["WebFetch", "WebSearch"] {
                assert!(deny.iter().any(|rule| rule == tool));
            }
        }
    }

    #[cfg(unix)]
    #[test]
    fn container_uses_workspace_owner_and_only_explicit_mounts_without_credentials() {
        use std::os::unix::fs::MetadataExt;
        let parent = tempfile::tempdir().unwrap();
        let workspace = parent.path().join("workspace");
        std::fs::create_dir(&workspace).unwrap();
        let tools = toolchain_path(&workspace).unwrap();
        std::fs::create_dir(&tools).unwrap();
        let command = create_container(&workspace, "golem-test", true, true, false, 60).unwrap();
        let command = command.as_std();
        let args: Vec<_> = command
            .get_args()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect();
        let metadata = std::fs::metadata(&workspace).unwrap();
        assert!(args.contains(&format!("{}:{}", metadata.uid(), metadata.gid())));
        assert!(
            !args
                .iter()
                .any(|a| a.starts_with("--memory") || a.starts_with("--cpus"))
        );
        assert!(
            args.iter()
                .any(|arg| arg == "/tmp:rw,nosuid,nodev,exec,size=1g,mode=1777")
        );
        let mounts: Vec<_> = args
            .windows(2)
            .filter(|pair| pair[0] == "--mount")
            .map(|pair| pair[1].as_str())
            .collect();
        assert_eq!(mounts.len(), 2);
        assert!(
            mounts
                .iter()
                .any(|mount| mount.contains("target=/workspace,") && !mount.contains("readonly"))
        );
        assert!(
            mounts
                .iter()
                .any(|mount| mount.contains("target=/target-tools,readonly,"))
        );
        let env: Vec<_> = command
            .get_envs()
            .filter_map(|(key, value)| value.map(|_| key.to_string_lossy().into_owned()))
            .collect();
        assert!(env.iter().all(|key| matches!(
            key.as_str(),
            "PATH" | "SystemRoot" | "GOLEM_TIMEOUT_SECONDS"
        )));
    }

    #[tokio::test]
    async fn writable_capture_drains_both_streams_and_only_judges_the_report() {
        let mut command = Command::new("node");
        command
            .args([
                "-e",
                r"
          const noise = JSON.stringify({type:'user', message:{content:'x'.repeat(300)}}) + '\n';
          process.stdout.write(noise.repeat(5000));
          process.stderr.write('x'.repeat(2000000) + 'Authorization: Bearer EXAMPLE');
          console.log(JSON.stringify({type:'result', subtype:'success', is_error:false, result:'',
            structured_output:{disposition:'completed',message:'done'}, modelUsage:{observed:{}}}));
        ",
            ])
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        let mut report = Report {
            stage: "agent",
            harness: Some("claude"),
            execution_failure: "harness failed",
            output_log: None,
            recorder: None,
        };
        let (execution, status) =
            capture(command, None, Duration::from_secs(30), Some(&mut report))
                .await
                .unwrap();
        assert!(status.unwrap().success());
        assert!(execution.counts.iter().all(|count| *count > 1_048_576));
        assert_eq!(execution.stdout, [] as [u8; 0]);
        assert_eq!(
            execution
                .finish(None, &OutputGuard::default())
                .0
                .unwrap()
                .text,
            "done"
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn host_timeout_retains_both_partial_streams_and_success_captures_exit() {
        let mut command = Command::new("/bin/sh");
        command
            .args(["-c", "printf partial; printf diagnostic >&2; sleep 3"])
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        let (execution, status) = capture(command, None, Duration::from_millis(500), None)
            .await
            .unwrap();
        assert!(execution.timed_out);
        assert!(status.is_none());
        assert_eq!(execution.stdout, b"partial");
        assert_eq!(execution.stderr, b"diagnostic");
        let mut command = Command::new("/bin/sh");
        command
            .args(["-c", "printf result"])
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        let (execution, status) = capture(command, None, Duration::from_secs(2), None)
            .await
            .unwrap();
        assert!(!execution.timed_out);
        assert!(status.unwrap().success());
        assert_eq!(execution.stdout, b"result");
    }

    // A subprocess gives each fake Docker an isolated PATH without mutating
    // process-global environment (which would require unsafe in edition 2024).
    #[cfg(unix)]
    #[test]
    fn lifecycle_requires_removal_acknowledgment_after_every_attempt() {
        for (scenario, create, start, remove) in [
            (
                "success",
                "echo id",
                "printf reply; printf diagnostic >&2",
                "echo \"$3\"",
            ),
            ("create-failure", "exit 1", "exit 99", "echo \"$3\""),
            (
                "start-failure",
                "echo id",
                "printf secret-output; printf secret-diagnostic >&2; exit 1",
                "echo \"$3\"",
            ),
            ("start-remove-failure", "echo id", "exit 1", "exit 1"),
            (
                "start-remove-mismatch",
                "echo id",
                "exit 1",
                "echo wrong-name",
            ),
            (
                "killed",
                "echo id",
                "printf partial; printf diagnostic >&2; exit 137",
                "echo \"$3\"",
            ),
            ("memory-limit", "echo id", "exit 1", "echo \"$3\""),
            // Writable harnesses exit 1 on provider failures; the filtered stream names it.
            (
                "classified-failure",
                "echo id",
                r#"printf '%s\n' '{"type":"result","subtype":"success","is_error":true,"result":"","failure":"quota","resume_at":1900000000}'; exit 1"#,
                "echo \"$3\"",
            ),
            // Docker missed the kill; the image's last stderr line carries the kernel count.
            (
                "kernel-memory-limit",
                "echo id",
                "printf 'diagnostic\\ngolem-oom-kills=1\\n' >&2; exit 1",
                "echo \"$3\"",
            ),
            // Only the last line counts: a count followed by other output is not the report.
            (
                "stale-kernel-count",
                "echo id",
                "printf 'golem-oom-kills=1\\nlater\\n' >&2; exit 1",
                "echo \"$3\"",
            ),
            (
                "timeout-after-memory-limit",
                "echo id",
                "printf partial; exit 124",
                "echo \"$3\"",
            ),
            ("remove-failure", "echo id", "printf reply", "exit 1"),
            (
                "remove-mismatch",
                "echo id",
                "printf reply",
                "echo wrong-name",
            ),
            (
                "timeout",
                "echo id",
                "printf partial; exec sleep 3",
                "echo \"$3\"",
            ),
            ("create-timeout", "exec sleep 3", "exit 99", "echo \"$3\""),
        ] {
            check_lifecycle_scenario(scenario, create, start, remove);
        }
    }

    #[cfg(unix)]
    #[test]
    fn killed_session_requires_removal_acknowledgment_before_any_upload() {
        let start = r#"printf '%s\n' '{"type":"assistant","message":{"content":[{"type":"tool_use","name":"Read","input":{"path":"private-tool-argument"}},{"type":"thinking","thinking":"private-reasoning"},{"type":"text","text":"private-text"}]}}'; exit 137"#;
        check_lifecycle_scenario("session-killed", "echo id", start, "echo \"$3\"");
        check_lifecycle_scenario("session-unconfirmed", "echo id", start, "exit 1");
        check_lifecycle_scenario(
            "session-verify-unconfirmed",
            "echo id",
            start,
            "[ \"$3\" = golem-test ] && echo \"$3\"",
        );
    }

    #[cfg(unix)]
    fn check_lifecycle_scenario(scenario: &str, create: &str, start: &str, remove: &str) {
        use std::os::unix::fs::PermissionsExt;
        let directory = tempfile::tempdir().unwrap();
        let log = directory.path().join("calls");
        let executable = directory.path().join("docker");
        // Only these scenarios have Docker record an out-of-memory kill.
        let inspect = if matches!(scenario, "memory-limit" | "timeout-after-memory-limit") {
            "echo true"
        } else {
            "echo false"
        };
        std::fs::write(&executable, format!("#!/bin/sh\nprintf '%s\\n' \"$1\" >> '{}'\ncase \"$1\" in\ncreate) {create};;\nstart) {start};;\ninspect) {inspect};;\nrm) {remove};;\n*) exit 98;;\nesac\n", log.display())).unwrap();
        std::fs::set_permissions(&executable, std::fs::Permissions::from_mode(0o700)).unwrap();
        let phases: &[&str] = if scenario.starts_with("session-") {
            &["session"]
        } else {
            &["lifecycle", "prepare", "v1", "writable", "verify"]
        };
        for &phase in phases {
            // Only the direct lifecycle probe uses a one-second host deadline.
            if phase != "lifecycle" && matches!(scenario, "timeout" | "create-timeout") {
                continue;
            }
            std::fs::write(&log, "").unwrap();
            let output = std::process::Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "sandbox::tests::lifecycle_probe",
                    "--ignored",
                    "--nocapture",
                ])
                .env(
                    "PATH",
                    format!("{}:/usr/bin:/bin", directory.path().display()),
                )
                .env("GOLEM_TEST_SCENARIO", scenario)
                .env("GOLEM_TEST_PHASE", phase)
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "{phase}/{scenario}: {}\n{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            );
            let calls = std::fs::read_to_string(&log).unwrap();
            assert_eq!(calls, expected_calls(scenario), "{phase}/{scenario}");
        }
    }

    /// The Docker commands a fake-Docker scenario must see, in order.
    #[cfg(unix)]
    fn expected_calls(scenario: &str) -> &'static str {
        // Only a container that exited unsuccessfully is asked about memory kills.
        // A kernel count on stderr answers that without asking Docker.
        let failed = matches!(
            scenario,
            "start-failure"
                | "classified-failure"
                | "start-remove-failure"
                | "start-remove-mismatch"
                | "killed"
                | "session-killed"
                | "session-unconfirmed"
                | "memory-limit"
                | "timeout-after-memory-limit"
                | "stale-kernel-count"
        );
        if scenario.starts_with("create-") {
            "create\nrm\n"
        } else if scenario == "session-verify-unconfirmed" {
            "create\nstart\ninspect\nrm\ncreate\nstart\ninspect\nrm\n"
        } else if failed {
            "create\nstart\ninspect\nrm\n"
        } else {
            "create\nstart\nrm\n"
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    #[ignore = "invoked by lifecycle_requires_removal_acknowledgment_after_every_attempt"]
    async fn lifecycle_probe() {
        let scenario = std::env::var("GOLEM_TEST_SCENARIO").unwrap();
        let phase = std::env::var("GOLEM_TEST_PHASE").unwrap();
        if phase == "session" {
            session_lifecycle_probe(&scenario).await;
            return;
        }
        if phase != "lifecycle" {
            production_lifecycle_probe(&phase, &scenario).await;
            return;
        }
        let mut create = docker();
        create.arg("create");
        let result = lifecycle(
            create,
            "golem-test",
            None,
            1,
            Report {
                stage: "agent",
                harness: None,
                execution_failure: "harness container execution failed",
                output_log: None,
                recorder: None,
            },
        )
        .await;
        match scenario.as_str() {
            "remove-failure" | "start-remove-failure" => assert!(matches!(
                result,
                Err("container destruction unconfirmed; publication prohibited")
            )),
            "remove-mismatch" | "start-remove-mismatch" => assert!(matches!(
                result,
                Err("container destruction acknowledgment mismatch; publication prohibited")
            )),
            "create-failure" => assert!(matches!(result, Ok(Err("Docker command failed")))),
            "start-failure" | "classified-failure" => {
                assert!(matches!(
                    result,
                    Ok(Err("harness container execution failed"))
                ));
            }
            "killed" => assert!(matches!(result, Ok(Err(KILLED)))),
            "memory-limit" | "kernel-memory-limit" => {
                assert!(matches!(result, Ok(Err(MEMORY_LIMIT))));
            }
            "stale-kernel-count" => assert!(matches!(
                result,
                Ok(Err("harness container execution failed"))
            )),
            "create-timeout" => assert!(matches!(
                result,
                Ok(Err("container wall-clock budget exhausted"))
            )),
            "timeout" | "timeout-after-memory-limit" => {
                let execution = result.unwrap().unwrap();
                assert!(execution.timed_out);
                assert_eq!(execution.stdout, b"partial");
            }
            "success" => {
                let execution = result.unwrap().unwrap();
                assert!(!execution.timed_out);
                assert_eq!(execution.stdout, b"reply");
                assert_eq!(execution.stderr, b"diagnostic");
            }
            _ => unreachable!(),
        }
    }

    #[cfg(unix)]
    async fn session_lifecycle_probe(scenario: &str) {
        use std::net::TcpListener;

        let directory = tempfile::tempdir().unwrap();
        let workspace = directory.path().join("workspace");
        std::fs::create_dir(&workspace).unwrap();
        std::fs::create_dir(toolchain_path(&workspace).unwrap()).unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let url = format!("http://{}/internal/session", listener.local_addr().unwrap());
        let guard = OutputGuard::default();
        let mut recorder = crate::session::Recorder::fixture(&url);
        let confirmed = scenario == "session-killed";
        let server = confirmed.then(|| {
            let listener = listener.try_clone().unwrap();
            std::thread::spawn(move || receive_session_chunks(&listener))
        });
        let result = run_writable(
            &workspace,
            "golem-test",
            Credential::Token("fixture-seat"),
            ("claude", None),
            "",
            60,
            Some((&mut recorder, &guard)),
        )
        .await;
        let whole_run = if scenario == "session-verify-unconfirmed" {
            assert!(matches!(result, Ok(Err(KILLED))));
            verify(&workspace, "golem-test-verify", Some(""), &guard)
                .await
                .and(Err("verifier fixture unexpectedly returned"))
        } else {
            result
        };
        let result = recorder.publish_after(whole_run, None).await;
        if let Some(server) = server {
            assert!(matches!(result, Ok(Err(KILLED))));
            let chunks = server.join().unwrap();
            assert_eq!(chunks[0]["sequence"], 0);
            assert_eq!(chunks[0]["events"], serde_json::json!(["started"]));
            assert_eq!(chunks[1]["sequence"], 1);
            assert_eq!(chunks[1]["state"], "partial");
            assert_eq!(
                chunks[1]["events"],
                serde_json::json!(["tool:read", "assistant", "agent_killed"])
            );
        } else {
            assert!(matches!(
                result,
                Err("container destruction unconfirmed; publication prohibited")
            ));
        }
        assert_eq!(
            listener.accept().unwrap_err().kind(),
            std::io::ErrorKind::WouldBlock
        );
    }

    #[cfg(unix)]
    fn receive_session_chunks(listener: &std::net::TcpListener) -> Vec<serde_json::Value> {
        use std::io::{BufRead, BufReader, Read, Write};
        let deadline = std::time::Instant::now() + Duration::from_secs(8);
        let mut chunks = Vec::new();
        for _ in 0..2 {
            let mut stream = loop {
                if let Ok((stream, _)) = listener.accept() {
                    break stream;
                }
                assert!(
                    std::time::Instant::now() < deadline,
                    "Expected signed upload"
                );
                std::thread::sleep(Duration::from_millis(5));
            };
            stream.set_nonblocking(false).unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(3)))
                .unwrap();
            let mut reader = BufReader::new(&stream);
            let mut head = String::new();
            for _ in 0..32 {
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                if line == "\r\n" {
                    break;
                }
                head.push_str(&line);
            }
            assert!(head.starts_with("POST /internal/session HTTP/1.1"));
            let lower = head.to_ascii_lowercase();
            let header = |prefix| {
                lower
                    .lines()
                    .find_map(|line| line.strip_prefix(prefix))
                    .unwrap()
                    .trim()
            };
            let size = header("content-length:").parse::<usize>().unwrap();
            assert!(size <= 4096);
            let mut bytes = vec![0; size];
            reader.read_exact(&mut bytes).unwrap();
            let body: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
            assert_eq!(
                header("x-golem-signature-256:"),
                crate::github::queue_signature("synthetic-signing-key", &bytes).unwrap()
            );
            assert!(!String::from_utf8_lossy(&bytes).contains("private-"));
            assert_eq!(body["run_id"], 41);
            assert_eq!(body["attempt"], 1);
            assert_eq!(body["containers_destroyed"], true);
            chunks.push(body);
            stream
                .write_all(b"HTTP/1.1 204 No Content\r\nConnection: close\r\n\r\n")
                .unwrap();
        }
        chunks
    }

    #[cfg(unix)]
    async fn production_lifecycle_probe(phase: &str, scenario: &str) {
        let directory = tempfile::tempdir().unwrap();
        let workspace = directory.path().join("workspace");
        std::fs::create_dir(&workspace).unwrap();
        if matches!(phase, "writable" | "verify") {
            std::fs::create_dir(toolchain_path(&workspace).unwrap()).unwrap();
        }
        let result = match phase {
            "prepare" => prepare_target(&workspace, "golem-test", &OutputGuard::default(), 600)
                .await
                .map(|result| result.map(|_| ())),
            "v1" => run(&workspace, "golem-test", "secret-seat", None, "", 60)
                .await
                .map(|result| result.map(|_| ())),
            "writable" => run_writable(
                &workspace,
                "golem-test",
                Credential::Token("secret-seat"),
                ("claude", None),
                "",
                60,
                None,
            )
            .await
            .map(|result| {
                result.and_then(|execution| {
                    assert_eq!(
                        execution.timed_out,
                        scenario == "timeout-after-memory-limit"
                    );
                    if execution.exit_failure.is_none() {
                        return Ok(());
                    }
                    let (result, stop) = execution.finish(None, &OutputGuard::default());
                    // A reset passes only with the usage limit it belongs to.
                    assert_eq!(
                        stop.resume_at,
                        (scenario == "classified-failure").then_some(1_900_000_000)
                    );
                    result.map(|_| ())
                })
            }),
            "verify" => verify(&workspace, "golem-test", Some(""), &OutputGuard::default()).await,
            _ => unreachable!(),
        };
        let expected = match scenario {
            "remove-failure" | "start-remove-failure" => {
                Err("container destruction unconfirmed; publication prohibited")
            }
            "remove-mismatch" | "start-remove-mismatch" => {
                Err("container destruction acknowledgment mismatch; publication prohibited")
            }
            "create-failure" => Ok(Err("Docker command failed")),
            "start-failure" => Ok(Err(match phase {
                "prepare" => "target preparation container execution failed",
                "v1" | "writable" => "harness container execution failed",
                "verify" => "verification container execution failed",
                _ => unreachable!(),
            })),
            // Only the writable harness stream is judged after a failed exit.
            "classified-failure" => Ok(Err(match phase {
                "prepare" => "target preparation container execution failed",
                "v1" => "harness container execution failed",
                "writable" => golem_runner::USAGE_LIMIT,
                "verify" => "verification container execution failed",
                _ => unreachable!(),
            })),
            // Never partial agent work or a budget timeout.
            "killed" => Ok(Err(KILLED)),
            "memory-limit" | "kernel-memory-limit" => Ok(Err(MEMORY_LIMIT)),
            "stale-kernel-count" => Ok(Err(match phase {
                "prepare" => "target preparation container execution failed",
                "v1" | "writable" => "harness container execution failed",
                "verify" => "verification container execution failed",
                _ => unreachable!(),
            })),
            "timeout-after-memory-limit" => match phase {
                "prepare" => Ok(Err(PREPARATION_TIMED_OUT)),
                "v1" => Ok(Err("agent wall-clock budget exhausted")),
                "writable" => Ok(Ok(())),
                "verify" => Ok(Err(VERIFY_TIMED_OUT)),
                _ => unreachable!(),
            },
            "success" => Ok(Ok(())),
            _ => unreachable!(),
        };
        assert_eq!(result, expected, "{phase}/{scenario}");
    }

    #[test]
    fn memory_kills_are_reported_only_by_a_positive_count_on_the_last_stderr_line() {
        for reported in [
            &b"golem-oom-kills=1"[..],
            b"golem-oom-kills=2\n",
            b"build output\n\ngolem-oom-kills=1\n",
        ] {
            assert!(memory_kills_reported(reported), "{reported:?}");
        }
        for absent in [
            &b""[..],
            b"golem-oom-kills=0\n",
            b"golem-oom-kills=1\nlater\n",
            b"golem-oom-kills=one\n",
            b"golem-oom-kills=-1\n",
            b"x golem-oom-kills=1\n",
            b"golem-oom-kills=99999999999999999999999\n",
        ] {
            assert!(!memory_kills_reported(absent), "{absent:?}");
        }
    }

    #[tokio::test]
    async fn invalid_timeout_is_safe_inner_error_without_container_creation() {
        let result = run_writable(
            Path::new("/unused"),
            "golem-test",
            Credential::Token("sentinel"),
            ("claude", None),
            "prompt",
            0,
            None,
        )
        .await;
        assert!(matches!(result, Ok(Err("invalid sandbox timeout"))));
    }

    #[test]
    fn output_report_bounds_sanitizes_and_fences_target_output() {
        let guard = OutputGuard::default();
        let bytes: Vec<u8> = (0..300)
            .flat_map(|line| format!("line {line}\n").into_bytes())
            .chain(b"::error::spoof\x1b[2Jend\r\n".iter().copied())
            .collect();
        let report = output_report("verification", "stdout", &bytes, &guard, "tok");
        let lines: Vec<_> = report.lines().collect();
        assert_eq!(lines[0], "golem verification stdout tail (200 lines):");
        assert_eq!(lines[1], "::stop-commands::tok");
        assert_eq!(lines[2], "line 101");
        assert_eq!(lines[201], "::error::spoof\u{fffd}[2Jend");
        assert_eq!(lines[202], "::tok::");
        assert_eq!(lines.len(), 203);
        assert_eq!(
            output_report("verification", "stderr", b"", &guard, "tok"),
            "golem verification stderr: empty"
        );
    }

    #[test]
    fn output_report_keeps_only_whole_lines_within_byte_bound() {
        let mut bytes = vec![b'x'; TAIL_BYTES];
        bytes.extend_from_slice(b"\nlast\n");
        let report = output_report(
            "verification",
            "stdout",
            &bytes,
            &OutputGuard::default(),
            "t",
        );
        assert_eq!(
            report,
            "golem verification stdout tail (1 lines):\n::stop-commands::t\nlast\n::t::"
        );
    }

    #[test]
    fn output_report_keeps_a_cut_line_when_no_whole_line_exists() {
        let bytes = vec![b'x'; TAIL_BYTES + 100];
        let report = output_report(
            "verification",
            "stdout",
            &bytes,
            &OutputGuard::default(),
            "t",
        );
        assert_eq!(
            report,
            format!(
                "golem verification stdout tail (1 lines):\n::stop-commands::t\n{}\n::t::",
                "x".repeat(TAIL_BYTES)
            )
        );
    }

    #[test]
    fn output_report_withholds_guarded_values_in_any_encoding() {
        let mut guard = OutputGuard::default();
        guard.add("sentinel-credential-value");
        let utf16: Vec<u8> = "sentinel-credential-value"
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect();
        for bytes in [b"ok\nsentinel-credential-value\n".to_vec(), utf16] {
            let report = output_report("target preparation", "stderr", &bytes, &guard, "t");
            assert_eq!(
                report,
                "golem target preparation stderr tail withheld: matches a guarded credential"
            );
        }
    }

    #[tokio::test]
    async fn diagnostic_volume_never_stops_the_process_or_loses_the_tail() {
        let mut flood = vec![b'x'; OUTPUT_BYTES_MAX * 3];
        flood.extend_from_slice(b"\nlast diagnostic\n");
        let mut bytes = Vec::new();
        let mut total = 0;
        collect(
            flood.as_slice(),
            &mut bytes,
            &mut total,
            Retain::Tail,
            |_| {},
        )
        .await
        .unwrap();
        assert_eq!(total, flood.len() as u64);
        assert!(bytes.len() <= TAIL_BYTES * 3);
        assert!(bytes.ends_with(b"last diagnostic\n"));
        assert!(
            collect(
                flood.as_slice(),
                &mut Vec::new(),
                &mut 0,
                Retain::Control,
                |_| {}
            )
            .await
            .is_err()
        );
    }
}
