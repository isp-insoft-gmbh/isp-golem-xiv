//! Best-effort host recorder. Only fixed labels and an already-published typed reply excerpt.
use std::collections::VecDeque;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use golem_runner::{DispatchV1, OutputGuard, Result};
use serde_json::{Value, json};

use crate::github::{queue_signature, runner_identity};

// The router accepts sequences 0..=15 with at most 32 events each; sequence 0 only says "started".
const CHUNKS_MAX: usize = 16;
const EVENTS_MAX: usize = 32;
// Latest events kept for the remaining chunks, minus one slot for the terminal reason.
const WINDOW_MAX: usize = (CHUNKS_MAX - 1) * EVENTS_MAX - 1;
// Longer records are skipped without buffering, so memory stays bounded whatever the harness prints.
const RECORD_BYTES_MAX: usize = 128 * 1024;
const REPLY_BYTES_MAX: usize = 1024;

#[derive(serde::Serialize)]
pub(crate) struct ApprovedReply {
    kind: &'static str,
    text: String,
    truncated: bool,
}

impl ApprovedReply {
    // Call only after the existing authorized reply was successfully published.
    pub(crate) fn from_published(text: &str, blocked: bool, guard: &OutputGuard) -> Option<Self> {
        if text.trim().is_empty() || guard.check(text).is_err() || text.chars().any(|c| {
            (c.is_control() && !matches!(c, '\n' | '\t'))
                || matches!(c, '\u{61c}' | '\u{200e}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        }) { return None; }
        let prefix = text.get(..text.floor_char_boundary(REPLY_BYTES_MAX.min(text.len())))?;
        if prefix.trim().is_empty() {
            return None;
        }
        Some(Self {
            kind: if blocked { "blocked" } else { "report" },
            text: prefix.to_owned(),
            truncated: prefix.len() < text.len(),
        })
    }
}

pub(crate) type Observer<'capture, 'run> = (&'capture mut Recorder<'run>, &'capture OutputGuard);

struct Chunk {
    sequence: u8,
    state: &'static str,
    events: Vec<&'static str>,
}

pub(crate) struct Recorder<'a> {
    harness: &'a str,
    identity: Value,
    key: &'a str,
    #[cfg(test)]
    test_url: Option<&'a str>,
    events: VecDeque<&'static str>,
    /// Bytes of the current unfinished line; never longer than `RECORD_BYTES_MAX`.
    line: Vec<u8>,
    /// The current line overflowed and is discarded up to its LF.
    skipping: bool,
    /// Older events left the window.
    dropped: bool,
    failure: Option<&'static str>,
    exit_reason: Option<&'static str>,
}

fn signed_chunk(
    identity: &Value,
    chunk: &Chunk,
    key: &str,
    timestamp: u128,
    reply: Option<&ApprovedReply>,
) -> Result<(Vec<u8>, String)> {
    let mut body = identity.clone();
    body.as_object_mut()
        .ok_or("invalid session identity")?
        .extend(
            [
                ("action", json!("session_chunk")),
                ("containers_destroyed", json!(true)),
                ("timestamp_ms", json!(timestamp)),
                ("sequence", json!(chunk.sequence)),
                ("state", json!(chunk.state)),
                ("events", json!(chunk.events)),
            ]
            .map(|(key, value)| (key.to_owned(), value)),
        );
    if let Some(reply) = reply {
        body.as_object_mut()
            .ok_or("invalid session identity")?
            .insert("reply".into(), json!(reply));
    }
    let body = serde_json::to_vec(&body).map_err(|_| "cannot encode session chunk")?;
    if body.len() > 4096 {
        return Err("session request limit");
    }
    let signature = queue_signature(key, &body)?;
    Ok((body, signature))
}

impl<'a> Recorder<'a> {
    pub(crate) fn new(
        request: &'a DispatchV1,
        key: &'a str,
        run_id: &str,
        attempt: &str,
    ) -> Result<Self> {
        let mut identity = runner_identity(request, run_id, attempt)?;
        identity
            .as_object_mut()
            .ok_or("invalid session identity")?
            .insert("harness".into(), json!(request.harness));
        Ok(Self::with_identity(&request.harness, key, identity))
    }

    fn with_identity(harness: &'a str, key: &'a str, identity: Value) -> Self {
        Self {
            harness,
            identity,
            key,
            #[cfg(test)]
            test_url: None,
            events: VecDeque::new(),
            line: Vec::new(),
            skipping: false,
            dropped: false,
            failure: None,
            exit_reason: None,
        }
    }

    #[cfg(test)]
    pub(crate) fn fixture(url: &'a str) -> Self {
        let mut recorder = Self::with_identity(
            "claude",
            "synthetic-signing-key",
            json!({
                "harness": "claude",
                "request_id": "00000000-0000-4000-8000-000000000001",
                "generation": "00000000-0000-4000-8000-000000000002",
                "run_id": 41,
                "attempt": 1,
            }),
        );
        recorder.test_url = Some(url);
        recorder
    }

    fn event(&mut self, event: &'static str) {
        if self.events.len() == WINDOW_MAX {
            self.events.pop_front();
            self.dropped = true;
        }
        self.events.push_back(event);
    }

    /// Consumes the next stdout bytes; chunks may split lines and characters anywhere.
    pub(crate) fn observe(&mut self, bytes: &[u8], guard: &OutputGuard) {
        for piece in bytes.split_inclusive(|byte| *byte == b'\n') {
            let (segment, ended) = match piece.split_last() {
                Some((b'\n', segment)) => (segment, true),
                _ => (piece, false),
            };
            if !self.skipping {
                if self.line.len() + segment.len() > RECORD_BYTES_MAX {
                    self.line.clear();
                    self.skipping = true;
                    self.event("input_omitted");
                } else {
                    self.line.extend_from_slice(segment);
                }
            }
            // An overflowed line ends here; the next one starts fresh.
            if ended && !std::mem::take(&mut self.skipping) {
                let mut line = std::mem::take(&mut self.line);
                self.record(&line, guard);
                line.clear();
                self.line = line;
            }
        }
    }

    fn record(&mut self, line: &[u8], guard: &OutputGuard) {
        if line.is_empty() {
            return;
        }
        let Ok(value) = serde_json::from_slice::<Value>(line) else {
            self.event("input_omitted");
            return;
        };
        if self.harness == "claude" && field(&value, "type") == "result" {
            self.failure = claude_failure(field(&value, "subtype"));
        }
        project(self.harness, &value, guard, |event| self.event(event));
    }

    /// A fixed explanation when Claude reported a recognized terminal failure.
    pub(crate) fn failure_hint(&self) -> Option<&'static str> {
        self.failure
    }

    pub(crate) fn confirmed_exit(&mut self, reason: &'static str) {
        self.exit_reason = Some(reason);
    }

    /// Sequence 0 announces the start; the window and the terminal reason fill the rest.
    fn chunks(&mut self, reason: &'static str) -> Vec<Chunk> {
        let state = if self.dropped || self.skipping || !self.line.is_empty() {
            "truncated"
        } else if reason == "agent_exited" {
            "finished"
        } else {
            "partial"
        };
        let mut events = Vec::from(std::mem::take(&mut self.events));
        events.push(reason);
        let mut chunks = vec![Chunk {
            sequence: 0,
            state: "open",
            events: vec!["started"],
        }];
        // WINDOW_MAX guarantees the reason lands within the last sequence.
        for (sequence, events) in (1..).zip(events.chunks(EVENTS_MAX)) {
            chunks.push(Chunk {
                sequence,
                state: "open",
                events: events.to_vec(),
            });
        }
        if let Some(last) = chunks.last_mut() {
            last.state = state;
        }
        chunks
    }

    /// The caller passes the whole execution result, including verifier destruction.
    pub(crate) async fn publish_after<T>(
        &mut self,
        execution: Result<T>,
        reply: Option<&ApprovedReply>,
    ) -> Result<T> {
        let execution = execution?;
        if let Some(reason) = self.exit_reason.take()
            && self.publish(reason, reply).await.is_err()
        {
            println!("golem session: upload unconfirmed");
        }
        Ok(execution)
    }

    async fn publish(&mut self, reason: &'static str, reply: Option<&ApprovedReply>) -> Result<()> {
        let chunks = self.chunks(reason);
        let production_url = format!("{}/internal/session", router::ROUTER_URL);
        #[cfg(not(test))]
        let url = production_url.as_str();
        #[cfg(test)]
        let url = self.test_url.unwrap_or(&production_url);
        let client = reqwest::Client::builder()
            .https_only(!cfg!(test) || url.starts_with("https://"))
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(3))
            .build()
            .map_err(|_| "cannot construct session client")?;
        tokio::time::timeout(Duration::from_secs(5), async {
            for chunk in chunks {
                let timestamp = SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .map_err(|_| "invalid clock")?
                    .as_millis();
                let reply = if chunk.state == "open" { None } else { reply };
                let (body, signature) =
                    signed_chunk(&self.identity, &chunk, self.key, timestamp, reply)?;
                let response = client
                    .post(url)
                    .header("Content-Type", "application/json")
                    .header("X-Golem-Signature-256", signature)
                    .body(body)
                    .send()
                    .await
                    .map_err(|_| "session upload failed")?;
                if response.status() != reqwest::StatusCode::NO_CONTENT {
                    return Err("session upload denied");
                }
            }
            Ok(())
        })
        .await
        .map_err(|_| "session upload deadline exceeded")?
    }
}

fn field<'a>(value: &'a Value, key: &str) -> &'a str {
    value.get(key).and_then(Value::as_str).unwrap_or_default()
}

fn tool(name: &str, guard: &OutputGuard) -> &'static str {
    if name.len() > 64 || guard.check(name).is_err() {
        return "input_omitted";
    }
    match name {
        "Read" | "read" => "tool:read",
        "Grep" | "grep" | "Glob" | "glob" | "find" | "ls" => "tool:search",
        "Bash" | "bash" => "tool:shell",
        "Edit" | "edit" | "MultiEdit" | "NotebookEdit" => "tool:edit",
        "Write" | "write" => "tool:write",
        "Agent" | "Task" => "tool:task",
        "golem_report" => "tool:report",
        _ if name.starts_with("mcp__") => "tool:mcp",
        _ => "tool:other",
    }
}

fn project(harness: &str, record: &Value, guard: &OutputGuard, mut emit: impl FnMut(&'static str)) {
    let kind = field(record, "type");
    match (harness, kind) {
        ("claude", "assistant") | ("pi", "message_end")
            if harness == "claude"
                || record.pointer("/message/role").and_then(Value::as_str) == Some("assistant") =>
        {
            if let Some(content) = record.pointer("/message/content").and_then(Value::as_array) {
                for block in content.iter().take(32) {
                    match field(block, "type") {
                        "text" => emit("assistant"),
                        "tool_use" if harness == "claude" => {
                            emit(tool(field(block, "name"), guard));
                        }
                        _ => (),
                    }
                }
                if content.len() > 32 {
                    emit("input_omitted");
                }
            }
        }
        ("claude", "user") => {
            if let Some(content) = record.pointer("/message/content").and_then(Value::as_array) {
                for block in content
                    .iter()
                    .take(32)
                    .filter(|block| field(block, "type") == "tool_result")
                {
                    emit(tool_end(block, "is_error"));
                }
            }
        }
        ("claude", "result") => emit(match field(record, "subtype") {
            "success" if record.get("is_error").and_then(Value::as_bool) == Some(false) => {
                if record
                    .pointer("/structured_output/disposition")
                    .and_then(Value::as_str)
                    == Some("blocked")
                {
                    "reported_blocked"
                } else {
                    "result_reported"
                }
            }
            "error_max_turns" => "turn_limit",
            "error_max_budget_usd" => "budget_limit",
            _ => "harness_error",
        }),
        ("pi", "tool_execution_start") => emit(tool(field(record, "toolName"), guard)),
        ("pi", "tool_execution_end") => emit(tool_end(record, "isError")),
        ("pi", "agent_settled") => emit(
            if record.get("aborted").and_then(Value::as_bool) == Some(true) {
                "harness_error"
            } else {
                "harness_settled"
            },
        ),
        ("codex", "turn.started") => emit("turn_started"),
        ("codex", "turn.completed") => emit("turn_finished"),
        ("codex", "turn.failed" | "error") => emit("harness_error"),
        ("codex", "item.completed") => match record.pointer("/item/type").and_then(Value::as_str) {
            Some("agent_message") => emit("assistant"),
            Some("error") => emit("harness_error"),
            _ => (),
        },
        ("codex", "golem_session_tool") => {
            let category = match field(record, "category") {
                "command_execution" => "tool:shell",
                "file_change" => "tool:edit",
                "mcp_tool_call" => "tool:mcp",
                "web_search" => "tool:search",
                _ => return,
            };
            emit(category);
            if record.get("finished").and_then(Value::as_bool) == Some(true) {
                emit(tool_end(record, "failed"));
            }
        }
        _ => (),
    }
}

fn claude_failure(subtype: &str) -> Option<&'static str> {
    Some(match subtype {
        "error_max_turns" => "Claude stopped at its turn limit",
        "error_max_budget_usd" => "Claude stopped at its budget limit",
        "error_during_execution" => "Claude failed during execution",
        "error_max_structured_output_retries" => "Claude could not produce a valid report",
        _ => return None,
    })
}

fn tool_end(record: &Value, key: &str) -> &'static str {
    if record.get(key).and_then(Value::as_bool) == Some(true) {
        "tool_failed"
    } else {
        "tool_finished"
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)] // Fixture failures must be loud.
mod tests {
    use super::*;

    #[test]
    fn harness_projection_keeps_activity_and_omits_all_dynamic_fields() {
        let mut guard = OutputGuard::default();
        guard.add("known-fixture-credential");
        for (harness, records, expected) in [
            (
                "claude",
                vec![
                    json!({"type":"system","instructions":"synthetic private"}),
                    json!({"type":"assistant","message":{"content":[
                        {"type":"thinking","thinking":"synthetic private"},
                        {"type":"text","text":"synthetic private"},
                        {"type":"tool_use","name":"mcp__fixture","input":{"secret":"synthetic private"}}
                    ]}}),
                    json!({"type":"user","message":{"content":[{"type":"text","text":"synthetic private"},{"type":"tool_result","is_error":true,"content":"synthetic private"}]}}),
                    json!({"type":"result","subtype":"error_max_turns","result":"synthetic private"}),
                ],
                vec!["assistant", "tool:mcp", "tool_failed", "turn_limit"],
            ),
            (
                "pi",
                vec![
                    json!({"type":"message_end","message":{"role":"user","content":[{"type":"text","text":"synthetic private"}]}}),
                    json!({"type":"message_end","message":{"role":"assistant","content":[{"type":"text","text":"synthetic private"}]}}),
                    json!({"type":"tool_execution_start","toolName":"known-fixture-credential","args":{"command":"synthetic private"}}),
                    json!({"type":"tool_execution_start","toolName":"golem_report","args":{"message":"synthetic private"}}),
                    json!({"type":"tool_execution_end","isError":false,"result":"synthetic private"}),
                    json!({"type":"agent_settled","aborted":true}),
                ],
                vec![
                    "assistant",
                    "input_omitted",
                    "tool:report",
                    "tool_finished",
                    "harness_error",
                ],
            ),
            (
                "codex",
                vec![
                    json!({"type":"turn.started"}),
                    json!({"type":"item.completed","item":{"type":"reasoning","text":"synthetic private"}}),
                    json!({"type":"item.completed","item":{"type":"agent_message","text":"synthetic private"}}),
                    json!({"type":"golem_session_tool","category":"command_execution","finished":true,"failed":true,"output":"synthetic private"}),
                    json!({"type":"golem_session_tool","category":"synthetic private"}),
                    json!({"type":"turn.failed","error":{"message":"synthetic private"}}),
                ],
                vec![
                    "turn_started",
                    "assistant",
                    "tool:shell",
                    "tool_failed",
                    "harness_error",
                ],
            ),
        ] {
            let mut observed = Vec::new();
            for record in records {
                project(harness, &record, &guard, |event| observed.push(event));
            }
            assert_eq!(observed, expected, "{harness}");
        }
    }

    #[test]
    fn published_excerpt_preserves_utf8_and_rejects_late_credentials_and_controls() {
        let mut guard = OutputGuard::default();
        let text = format!("{}xyz", "🧪".repeat(256));
        let reply = ApprovedReply::from_published(&text, false, &guard);
        assert_eq!(reply.as_ref().map(|reply| reply.text.len()), Some(1024));
        assert!(reply.is_some_and(|reply| reply.truncated && !reply.text.ends_with("xyz")));
        guard.add("late-fixture-credential");
        let text = format!("{}\nlate-fixture-credential", "x".repeat(1200));
        assert!(ApprovedReply::from_published(&text, false, &guard).is_none());
        for text in ["unsafe\u{202e}direction", "has\rcontrol", "  "] {
            assert!(ApprovedReply::from_published(text, true, &guard).is_none());
        }
    }

    const ASSISTANT: &[u8] =
        b"{\"type\":\"assistant\",\"message\":{\"content\":[{\"type\":\"text\"}]}}\n";

    fn recorder() -> Recorder<'static> {
        Recorder::fixture("http://127.0.0.1:0/internal/session")
    }

    fn wire(chunks: &[Chunk]) -> Vec<(u8, &'static str, usize)> {
        chunks
            .iter()
            .map(|chunk| (chunk.sequence, chunk.state, chunk.events.len()))
            .collect()
    }

    #[test]
    fn recorder_reads_increments_split_anywhere() {
        let guard = OutputGuard::default();
        let stream = [
            "{\"type\":\"assistant\",\"message\":{\"content\":[{\"type\":\"text\",\"text\":\"🧪\"}]}}\n",
            "\n",
            "{\"type\":\"result\",\"subtype\":\"error_max_turns\"}\n",
        ]
        .concat();
        for split in 1..=7 {
            let mut recorder = recorder();
            for piece in stream.as_bytes().chunks(split) {
                recorder.observe(piece, &guard);
            }
            assert_eq!(
                recorder.events,
                ["assistant", "turn_limit"],
                "split {split}"
            );
            assert_eq!(
                recorder.failure_hint(),
                Some("Claude stopped at its turn limit")
            );
        }
        let mut recorder = recorder();
        recorder.observe(b"{\"type\":\"result\"", &guard);
        assert!(recorder.events.is_empty(), "Never parse an unfinished line");
        let chunks = recorder.chunks("agent_killed");
        assert_eq!(chunks[1].events, ["agent_killed"]);
        assert_eq!(chunks[1].state, "truncated");
    }

    #[test]
    fn recorder_skips_oversized_lines_without_buffering_them() {
        let guard = OutputGuard::default();
        let mut recorder = recorder();
        let filler = vec![b'x'; 64 * 1024];
        recorder.observe(b"{\"type\":\"result\",\"padding\":\"", &guard);
        for _ in 0..64 {
            recorder.observe(&filler, &guard);
            assert!(recorder.line.len() <= RECORD_BYTES_MAX);
        }
        recorder.observe(b"\"}\n", &guard);
        recorder.observe(ASSISTANT, &guard);
        recorder.observe(b"not json\n", &guard);
        assert_eq!(
            recorder.events,
            ["input_omitted", "assistant", "input_omitted"]
        );
        assert_eq!(recorder.failure_hint(), None);
        let chunks = recorder.chunks("agent_exited");
        assert_eq!(wire(&chunks), [(0, "open", 1), (1, "finished", 4)]);
    }

    #[test]
    fn recorder_keeps_latest_window_and_terminal_reason_within_wire_limits() {
        let guard = OutputGuard::default();
        let mut recorder = recorder();
        recorder.observe(
            b"{\"type\":\"result\",\"subtype\":\"error_max_budget_usd\"}\n",
            &guard,
        );
        for _ in 0..(EVENTS_MAX * CHUNKS_MAX) {
            recorder.observe(ASSISTANT, &guard);
        }
        recorder.observe(
            b"{\"type\":\"result\",\"subtype\":\"success\",\"is_error\":false}\n",
            &guard,
        );
        assert_eq!(
            recorder.failure_hint(),
            None,
            "a later success clears the hint"
        );
        let chunks = recorder.chunks("agent_exited");
        assert_eq!(chunks.len(), CHUNKS_MAX);
        assert!(chunks.iter().all(|chunk| chunk.events.len() <= EVENTS_MAX));
        assert!(
            chunks[1..CHUNKS_MAX - 1]
                .iter()
                .all(|chunk| chunk.state == "open")
        );
        let last = chunks.last().unwrap();
        assert_eq!((last.sequence, last.state), (15, "truncated"));
        assert_eq!(last.events.last(), Some(&"agent_exited"));
        assert_eq!(last.events[last.events.len() - 2], "result_reported");
        let mut events = chunks.iter().flat_map(|chunk| &chunk.events);
        assert!(!events.any(|event| *event == "budget_limit"));
        for chunk in &chunks {
            assert!(signed_chunk(&recorder.identity, chunk, recorder.key, 0, None).is_ok());
        }
    }

    #[test]
    fn failure_hint_covers_only_known_claude_subtypes() {
        let guard = OutputGuard::default();
        for (subtype, hint) in [
            ("error_max_turns", Some("Claude stopped at its turn limit")),
            (
                "error_max_budget_usd",
                Some("Claude stopped at its budget limit"),
            ),
            (
                "error_during_execution",
                Some("Claude failed during execution"),
            ),
            (
                "error_max_structured_output_retries",
                Some("Claude could not produce a valid report"),
            ),
            ("synthetic private", None),
        ] {
            let mut recorder = recorder();
            recorder.observe(
                format!("{{\"type\":\"result\",\"subtype\":\"{subtype}\"}}\n").as_bytes(),
                &guard,
            );
            assert_eq!(recorder.failure_hint(), hint, "{subtype}");
        }
        let mut recorder = Recorder::with_identity("pi", "synthetic-signing-key", json!({}));
        recorder.observe(
            b"{\"type\":\"result\",\"subtype\":\"error_max_turns\"}\n",
            &guard,
        );
        assert_eq!(recorder.failure_hint(), None);
    }
}
