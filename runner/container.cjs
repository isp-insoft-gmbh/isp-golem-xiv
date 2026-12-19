'use strict';
// Repository toolchain environment (mise env, NODE_OPTIONS, LD_PRELOAD) is never imported
// here. The repository's harness configuration loads natively inside each harness, so its
// hooks, extensions and MCP servers run as children of the harness and inherit its seat.
const fs = require('node:fs');
const cp = require('node:child_process');
// The kernel counts every memory kill in this container's cgroup; Docker's OOMKilled record and
// its oom events miss about one in five. Report the count on stderr whenever this process exits;
// a background process still writing to stderr afterwards hides it, and Docker's record applies.
process.on('exit', () => {
  try {
    const kills = Number(/^oom_kill (\d+)$/m.exec(fs.readFileSync('/sys/fs/cgroup/memory.events', 'utf8'))?.[1] ?? 0);
    if (kills > 0) fs.writeSync(2, `\ngolem-oom-kills=${kills}\n`);
  } catch { /* No cgroup v2 counter: Docker's record still applies. */ }
});
const fixedPath = '/usr/local/bin:/usr/bin:/bin';
// The isolated prefix contains only Mise, so installed target tools keep their normal precedence.
const misePrefix = process.env.GOLEM_TARGET_MISE === '1' ? ['/opt/golem/mise-bin'] : [];
const toolRoot = '/target-tools';
const targetEnv = {
  PATH: [...misePrefix, fixedPath].join(':'), HOME: '/home/agent', CI: '1', MISE_YES: '1',
  MISE_DATA_DIR: toolRoot + '/data', MISE_CACHE_DIR: toolRoot + '/cache',
  MISE_CONFIG_DIR: toolRoot + '/config', MISE_STATE_DIR: toolRoot + '/state',
  MISE_TRUSTED_CONFIG_PATHS: '/workspace',
  CARGO_HOME: toolRoot + '/cargo', RUSTUP_HOME: toolRoot + '/rustup',
  CARGO_TARGET_DIR: '/tmp/golem-target',
  TMPDIR: '/tmp', XDG_CACHE_HOME: '/tmp/golem-cache',
  PLAYWRIGHT_BROWSERS_PATH: '/opt/golem/browsers',
  AGENT_BROWSER_EXECUTABLE_PATH: '/usr/local/bin/chromium',
  AGENT_BROWSER_ARGS: '--no-sandbox',
  npm_config_cache: '/tmp/golem-npm-cache', PIP_CACHE_DIR: '/tmp/golem-pip-cache',
  GOCACHE: '/tmp/golem-go-cache',
  // /home/agent is noexec: uv-managed interpreters and tools must live under /tmp.
  UV_PYTHON_INSTALL_DIR: '/tmp/golem-uv-python', UV_TOOL_DIR: '/tmp/golem-uv-tools',
};
function toolEnvironment() {
  // Preparation is untrusted: never follow a link or read a device/FIFO here.
  const fd = fs.openSync(toolRoot + '/paths', fs.constants.O_RDONLY | fs.constants.O_NOFOLLOW | fs.constants.O_NONBLOCK);
  try {
    const stat = fs.fstatSync(fd);
    if (!stat.isFile() || stat.size > 8192) throw Error('invalid tool paths');
    const bytes = Buffer.alloc(8193);
    const count = fs.readSync(fd, bytes, 0, bytes.length, 0);
    if (count > 8192) throw Error('tool paths exceed limit');
    const manifest = JSON.parse(bytes.subarray(0, count).toString('utf8'));
    if (typeof manifest.paths !== 'string') throw Error('invalid tool paths');
    const value = manifest.paths.trim();
    const entries = value ? value.split('\n') : [];
    if (entries.some(p => !p.startsWith(toolRoot + '/') || /[:\x00-\x20\x7f]/.test(p))) {
      throw Error('tool path outside isolated toolchain');
    }
    const env = { ...targetEnv, PATH: [...misePrefix, ...entries, fixedPath].join(':'), CARGO_HOME: '/home/agent/.cargo' };
    if (manifest.rustToolchain !== undefined) {
      if (typeof manifest.rustToolchain !== 'string' || !/^[a-zA-Z0-9_.-]{1,128}$/.test(manifest.rustToolchain)) throw Error('invalid Rust toolchain');
      env.RUSTUP_TOOLCHAIN = manifest.rustToolchain;
    }
    return env;
  } finally { fs.closeSync(fd); }
}
let credentialInput;
function execute(executable, args, env, filter) {
  // Credential jobs return exit status only. No raw or transformed agent output crosses this pipe.
  const privateRun = credentialInput !== undefined;
  if (privateRun) filter = undefined;
  const child = cp.spawn(executable, args, { env: privateRun ? {...env, ...credentialInput.env} : env,
    stdio: privateRun ? ['pipe', 'ignore', 'ignore'] : filter ? ['inherit', 'pipe', 'inherit'] : 'inherit', cwd: '/workspace' });
  if (privateRun) {
    child.stdin.on('error', () => { child.kill(); });
    child.stdin.end(credentialInput.prompt);
  }
  // Forward termination and preserve the watchdog's process group.
  child.on('error', () => { process.exitCode = 1; });
  child.on(filter ? 'close' : 'exit', (code, signal) => { process.exitCode = signal ? 1 : code; });
  for (const signal of ['SIGTERM', 'SIGINT']) process.on(signal, () => child.kill(signal));
  if (!filter) return;
  // JSONL records end only at LF (never Unicode separators); a final partial line passes as is.
  let parts = [];
  const emit = bytes => {
    const kept = filter(bytes.toString('utf8').replace(/\r$/, ''));
    if (kept !== undefined) process.stdout.write(kept + '\n');
  };
  child.stdout.on('data', chunk => {
    let start = 0;
    for (let end = chunk.indexOf(10); end !== -1; end = chunk.indexOf(10, start)) {
      parts.push(chunk.subarray(start, end));
      emit(Buffer.concat(parts));
      parts = [];
      start = end + 1;
    }
    if (start < chunk.length) parts.push(chunk.subarray(start));
  });
  child.stdout.on('end', () => { if (parts.length) emit(Buffer.concat(parts)); });
}
// Provider failures leave the container only as a fixed class: transient | quota | auth | other.
// Quota first: a 429 that names a used-up quota or limit is no passing rate limit.
const quotaText = /insufficient_quota|quota exceeded|billing|usage limit|hit your (?:\w+ )?limit|out of credits|spend cap|spend limit/i;
// A transient class costs retry runs, so a status code counts only where a message leads with
// one or names it as a status, never as any number in the text.
const transientText = /^\s*(?:429|5\d\d)\b|status(?: code)?:? (?:429|5\d\d)\b|rate.?limit|overloaded|timeout|timed out|econnreset|connection reset|stream disconnected|reconnecting|upstream|temporarily unavailable|server error/i;
function textFailure(text) {
  if (typeof text !== 'string') return 'other';
  if (quotaText.test(text)) return 'quota';
  return transientText.test(text) ? 'transient' : 'other';
}
// Codex reports refused or unrefreshable sign-ins only as text.
const codexAuthText = /unauthorized|sign in again|refresh token|access token/i;
// Messages of codex-rs 0.179.0 `protocol/src/error.rs` that a later attempt can outlive.
const codexTransientText = /rate limit exceeded|at capacity|capacity (?:is )?unavailable|high demand|reading the server response|connection failed|stream disconnected|request timed out|overloaded|upstream|temporarily unavailable|server error|econnreset|connection reset/i;
// HTTP failures lead with their status ("unexpected status 503 …: <provider body>", "exceeded retry
// limit, last status: 429 …"); then that status decides, never words in the provider body. Other
// messages are matched whole, so a provider sentence embedded in one can still pick a class; so can
// a provider's `user_message`, which Codex shows instead of the status line (as for
// STRONG_SESSION_REQUIRED rejections).
function codexFailure(text) {
  if (typeof text !== 'string') return 'other';
  // "Reconnecting... n/m (<error>)" and "Reconnecting... waiting for network (<error>)" notices.
  if (/^Reconnecting\.\.\./.test(text)) return 'transient';
  // A filtered response reads "stream disconnected" too, but a fresh run meets the same filter.
  if (/reason: content_filter/.test(text)) return 'other';
  const status = /\b(?:unexpected status|last status:) (\d{3})\b/.exec(text)?.[1];
  if (status) return status === '401' ? 'auth' : status === '429' || status.startsWith('5') ? 'transient' : 'other';
  if (codexAuthText.test(text)) return 'auth';
  if (quotaText.test(text)) return 'quota';
  return codexTransientText.test(text) ? 'transient' : 'other';
}
// Claude Code's subscription limit notices, beside the shared quota words. Not "context limit
// reached", which a fresh run meets again.
const claudeLimitText = /5-hour limit|weekly limit|(?<!context )limit reached/i;
// Claude Code's own API error fields first, then its usage-limit notices; undefined if neither.
function claudeFailure(record, text) {
  if (quotaText.test(text) || claudeLimitText.test(text)) return 'quota';
  const kind = typeof record.api_error_type === 'string' ? record.api_error_type : record.error?.type;
  const status = record.api_error_status;
  if (kind === 'authentication_error' || record.error === 'authentication_failed' || status === 401) return 'auth';
  const rateLimited = kind === 'rate_limit_error' || record.error === 'rate_limit' || status === 429;
  // A rate limit while Claude reports its subscription window rejected is that window's limit.
  if (rateLimited && claudeResetAt !== undefined) return 'quota';
  if (rateLimited || ['overloaded_error', 'api_error'].includes(kind) || record.error === 'server_error'
    || (Number.isInteger(status) && status >= 500 && status <= 599)) return 'transient';
  return undefined;
}
// Class of the latest assistant API error; a later ordinary answer clears it.
let claudeError;
// Reset of a rejected subscription window, Unix seconds, only from Claude's structured event.
let claudeResetAt;
// Only explicit reports carry public prose. Never forward tool output, prompts or
// intermediate text to the host just to count tools or attribute a model.
function claudeRecord(line) {
  let record;
  try { record = JSON.parse(line); } catch { return line; }
  if (!record || typeof record.type !== 'string') return line;
  const { type, message, subtype, is_error, structured_output, modelUsage } = record;
  if (type === 'rate_limit_event') {
    const info = record.rate_limit_info;
    claudeResetAt = info?.status === 'rejected' && Number.isSafeInteger(info.resetsAt) && info.resetsAt > 0 ? info.resetsAt : undefined;
    return undefined;
  }
  if (type === 'result') {
    const failure = is_error !== false || subtype !== 'success'
      ? claudeFailure(record, typeof record.result === 'string' ? record.result : '') ?? claudeError ?? 'other' : undefined;
    return JSON.stringify({ type, subtype, is_error, structured_output, modelUsage, result: '', failure,
      resume_at: failure === 'quota' ? claudeResetAt : undefined });
  }
  if (type === 'assistant') {
    const text = Array.isArray(message?.content) ? message.content.map(block => typeof block?.text === 'string' ? block.text : '').join('\n') : '';
    const apiError = record.error !== undefined || record.api_error_status !== undefined || record.api_error_type !== undefined;
    claudeError = apiError ? claudeFailure(record, text) ?? 'other' : undefined;
  }
  if (type === 'assistant' || type === 'user') {
    const content = Array.isArray(message?.content) ? message.content.map(block => ({
      type: block?.type, name: block?.name, is_error: block?.is_error,
    })) : [];
    return JSON.stringify({ type, message: { model: message?.model, content } });
  }
}

// Class of Pi's final error after its automatic retries gave up; cleared when a retry recovers.
let piRetryFailure;
function piRecord(line) {
  let record;
  try { record = JSON.parse(line); } catch { return line; }
  if (record === null || typeof record !== 'object' || Array.isArray(record)) return line;
  const { type, message, toolCallId, toolName } = record;
  if (type === 'message_end' && message?.role === 'assistant') {
    const content = Array.isArray(message.content) ? message.content.filter(block => block?.type === 'text').map(() => ({ type: 'text' })) : [];
    const failure = message.stopReason === 'error' ? textFailure(message.errorMessage) : undefined;
    return JSON.stringify({ type, message: { role: 'assistant', model: message.model, responseModel: message.responseModel, stopReason: message.stopReason, content }, failure });
  }
  if (type === 'auto_retry_end') {
    piRetryFailure = record.success === false ? textFailure(record.finalError) : undefined;
    return undefined;
  }
  if (type === 'tool_execution_start') return JSON.stringify({ type, toolCallId, toolName, args: toolName === 'golem_report' ? record.args : undefined });
  if (type === 'tool_execution_end') return JSON.stringify({ type, toolCallId, toolName, isError: record.isError });
  if (type === 'agent_settled') return JSON.stringify({ type, aborted: record.aborted, failure: piRetryFailure });
  return undefined;
}
// Codex's JSONL repeats command output and file changes. Keep only what the runner judges:
// thread and turn lifecycle, failure classes, agent messages and the model of a reroute notice.
// Session hints record tool categories without command IO or arguments.
// Malformed lines pass unchanged so the runner fails closed.
function codexRecord(line) {
  let record;
  try { record = JSON.parse(line); } catch { return line; }
  if (record === null || typeof record !== 'object' || Array.isArray(record)) return line;
  const { type, item } = record;
  if (type === 'thread.started' || type === 'turn.started' || type === 'turn.completed') return JSON.stringify({ type });
  if (type === 'turn.failed') return JSON.stringify({ type, failure: codexFailure(record.error?.message) });
  // "Reconnecting... n/5 (...)" notices; the class tells the runner a reconnect was under way.
  if (type === 'error') return JSON.stringify({ type, failure: codexFailure(record.message) });
  if (type === 'item.completed' && item?.type === 'agent_message') return JSON.stringify({ type, item: { id: item.id, type: item.type, text: item.text } });
  if (type === 'item.completed' && item?.type === 'error') {
    // "model rerouted: <from> -> <to> (<reason>)" changes attribution; only a model-shaped <to>
    // leaves, nothing else of a notice.
    const rerouted = typeof item.message === 'string' ? /^model rerouted: [^\n]*? -> ([A-Za-z0-9._-]{1,128})(?: \(|$)/.exec(item.message)?.[1] : undefined;
    return JSON.stringify({ type, item: { id: item.id, type: item.type, rerouted } });
  }
  if ((type === 'item.started' || type === 'item.completed') &&
      ['command_execution', 'file_change', 'mcp_tool_call', 'web_search'].includes(item?.type)) {
    const finished = type === 'item.completed';
    const failed = item.status === 'failed' || (Number.isInteger(item.exit_code) && item.exit_code !== 0);
    return JSON.stringify({type: 'golem_session_tool', category: item.type, finished, failed});
  }
  if (typeof type !== 'string') return line;
  return undefined;
}
function harnessEntry(entry, args, env, filter) {
  // npm may provide either a JS launcher or a native executable. Resolve once
  // at image build, never through the target's PATH or mise configuration.
  const fd = fs.openSync(entry, 'r');
  const magic = Buffer.alloc(256);
  const count = fs.readSync(fd, magic, 0, magic.length, 0);
  fs.closeSync(fd);
  const javascript = magic.subarray(0, count).toString().startsWith('#!') && magic.subarray(0, count).toString().split('\n')[0].includes('node');
  execute(javascript ? '/usr/local/bin/node' : entry, javascript ? [entry, ...args] : args, env, filter);
}
// Tests load the record filters without starting a harness.
if (require.main !== module) {
  module.exports = { claudeRecord, piRecord, codexRecord };
  return;
}
const args = process.argv.slice(2);
if (args[0] === '--prepare-target') {
  // The whole process tree is credential-free, including plugins/install hooks.
  const install = cp.spawnSync('/usr/local/bin/mise', ['install'], { env: targetEnv, stdio: 'inherit', cwd: '/workspace' });
  if (install.error || install.status !== 0) process.exit(1);
  const bins = cp.spawnSync('/usr/local/bin/mise', ['bin-paths'], { env: targetEnv, cwd: '/workspace', encoding: 'utf8', maxBuffer: 8192 });
  if (bins.error || bins.status !== 0) process.exit(1);
  const activation = cp.spawnSync('/usr/local/bin/mise', ['env', '--json'], { env: targetEnv, cwd: '/workspace', encoding: 'utf8', maxBuffer: 65536 });
  if (activation.error || activation.status !== 0) process.exit(1);
  // Rust proxies require a persistent rustup home plus the selected toolchain.
  // Never import arbitrary repository environment (NODE_OPTIONS, LD_PRELOAD, etc.).
  const selected = JSON.parse(activation.stdout);
  fs.writeFileSync(toolRoot + '/paths', JSON.stringify({ paths: bins.stdout, rustToolchain: selected.RUSTUP_TOOLCHAIN }), { flag: 'wx', mode: 0o600 });
  toolEnvironment();
} else if (args[0] === '--verify-target') {
  const command = fs.readFileSync(0, 'utf8');
  execute('/bin/bash', ['--noprofile', '--norc', '-c', command || ':'], toolEnvironment());
} else {
  if (process.env.GOLEM_CREDENTIAL_FRAME === '1') {
    const buffer = Buffer.alloc(524289);
    try {
      let offset = 0;
      for (; offset < buffer.length;) {
        const count = fs.readSync(0, buffer, offset, buffer.length - offset);
        if (count === 0) break;
        offset += count;
      }
      if (offset >= buffer.length) process.exit(64);
      const input = JSON.parse(new TextDecoder('utf-8', {fatal:true}).decode(buffer.subarray(0, offset)));
      if (typeof input.prompt !== 'string' || typeof input.env !== 'object' || !input.env || Array.isArray(input.env)) process.exit(64);
      const vars = Object.entries(input.env);
      if (vars.length < 1 || vars.length > 16 || vars.some(([name, value]) => !/^GOLEM_PROFILE_[A-Z][A-Z0-9]*(?:_[A-Z0-9]+)*$/.test(name)
        || name.length > 78 || typeof value !== 'string' || !value || value.includes('\0') || Buffer.byteLength(value) > 4096)) process.exit(64);
      credentialInput = input;
    } catch { process.exitCode = 64; }
    finally { buffer.fill(0); }
    if (!credentialInput) process.exit(64);
  }
  const harness = process.env.GOLEM_HARNESS ?? 'claude';
  const base = process.env.GOLEM_WRITABLE === '1' ? toolEnvironment() : targetEnv;
  // Each harness receives only its own seat variable, never the other's.
  if (harness === 'pi') {
    // A Codex seat is only Pi's auth.json in the private, writable agent directory mount;
    // an Anthropic seat is only its token variable.
    const codexSeat = process.env.GOLEM_PROVIDER === 'openai-codex';
    harnessEntry('/opt/golem/pi-entry', args, {
      ...base, PI_CODING_AGENT_DIR: codexSeat ? '/golem-pi' : '/home/agent/.pi/agent',
      PI_SKIP_VERSION_CHECK: '1', PI_TELEMETRY: '0', JITI_FS_CACHE: 'false',
      ANTHROPIC_OAUTH_TOKEN: codexSeat ? undefined : process.env.ANTHROPIC_OAUTH_TOKEN,
    }, piRecord);
  } else if (harness === 'codex') {
    // The seat is only the sign-in file in the private, writable CODEX_HOME mount.
    harnessEntry('/opt/golem/codex-entry', args, {
      ...base, CODEX_HOME: '/golem-codex', NO_COLOR: '1',
    }, codexRecord);
  } else if (harness === 'claude') {
    // `claude -p` never shows the workspace trust dialog; record its acceptance in the fresh
    // config home so trust-gated project settings (allow rules, subagent hooks and MCP,
    // headersHelper) apply like in an interactive session that trusted the folder.
    fs.mkdirSync('/home/agent/.claude', { recursive: true, mode: 0o700 });
    fs.writeFileSync('/home/agent/.claude/.claude.json',
      JSON.stringify({ projects: { '/workspace': { hasTrustDialogAccepted: true } } }), { mode: 0o600 });
    harnessEntry('/opt/golem/claude-entry', args, {
      ...base, CLAUDE_CONFIG_DIR: '/home/agent/.claude', DISABLE_AUTOUPDATER: '1',
      CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC: '1',
      CLAUDE_CODE_OAUTH_TOKEN: process.env.CLAUDE_CODE_OAUTH_TOKEN,
    }, process.env.GOLEM_WRITABLE === '1' ? claudeRecord : undefined);
  } else {
    process.exit(64);
  }
}
