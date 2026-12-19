// Fixtures fail loudly; production paths never unwrap untrusted input.
#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

use super::*;
use serde_json::{Value, json};
use std::{
    io::{Read, Write},
    net::TcpListener,
    thread,
    time::{Duration, Instant},
};

type ObservedRequest = (String, Value);

#[tokio::test]
async fn target_http_rejection_must_follow_persisted_bind() {
    // Generated for this test only; the JWT never leaves the loopback fixture.
    let key = include_str!("../tests/fixtures/synthetic-app-key.pem");
    let mut request = request();
    request.version = 2;
    for reject_token in [true, false] {
        let rejection = (403, json!({"message":"private fixture body"}));
        let responses = if reject_token {
            vec![rejection]
        } else {
            vec![(201, json!({"token":"mock-installation-token"})), rejection]
        };
        let (github, observed) = server(responses);
        let bound = std::cell::Cell::new(false);
        let result = admit_target(
            async {
                bound.set(true);
                Ok(())
            },
            initial_target(&github, &request, key, &mut OutputGuard::default()),
        )
        .await;
        assert_eq!(result, Err("GitHub rejected request"));
        assert!(
            bound.get(),
            "target rejection left the dispatch without a bound run"
        );
        let calls = observed.join().unwrap().unwrap();
        assert_eq!(calls.len(), if reject_token { 1 } else { 2 });
        assert!(calls[0].0.starts_with("POST /app/installations/"));
        assert_eq!(calls[0].1["repository_ids"], json!([request.repository_id]));
        assert_eq!(calls[0].1["permissions"]["contents"], "read");
        if !reject_token {
            assert!(
                calls[1]
                    .0
                    .starts_with(&format!("GET /repos/{} ", request.repository))
            );
        }
    }
}

#[tokio::test]
async fn denied_or_unconfirmed_bind_never_polls_target_preflight() {
    for error in [
        "queue conflict",
        "queue transport failed; execution denied",
        "queue ownership not confirmed",
    ] {
        let target_polled = std::cell::Cell::new(false);
        let result = admit_target(async { Err(error) }, async {
            target_polled.set(true);
            Ok("mock-target-token".to_owned())
        })
        .await;
        assert_eq!(result, Err(error));
        assert!(
            !target_polled.get(),
            "failed bind must not touch the target"
        );
    }
}

// Layer: actual provider + Linux sandbox; loopback-only mock publication, not GitHub proof.
#[tokio::test]
// Keep real-provider cases and their cleanup in one explicit opt-in boundary.
#[allow(clippy::too_many_lines)]
#[ignore = "requires Linux Docker, pinned mise and explicit GOLEM_TEST_ANTHROPIC_TOKEN; spends provider subscription"]
async fn linux_provider_writable_disposition_with_mock_publication() {
    use std::path::{Path, PathBuf};
    use std::process::Stdio;

    async fn cleanup_containers(names: &[String]) -> bool {
        let mut confirmed = true;
        for name in names {
            // Native lifecycle already removes every attempted container. Also
            // recover failed attempts before removing possibly mounted workspaces.
            for args in [
                vec!["rm", "--force", name.as_str()],
                vec![
                    "container",
                    "ls",
                    "--all",
                    "--filter",
                    name.as_str(),
                    "--format",
                    "{{.Names}}",
                ],
            ] {
                let listing = args[0] == "container";
                let filter = format!("name=^{name}$");
                let mut args = args;
                if listing {
                    args[4] = &filter;
                }
                let mut command = tokio::process::Command::new("docker");
                command
                    .env_clear()
                    .env("PATH", env::var_os("PATH").unwrap_or_default())
                    .args(args)
                    .stdin(Stdio::null())
                    .kill_on_drop(true);
                let output = tokio::time::timeout(Duration::from_secs(30), command.output()).await;
                if listing {
                    confirmed &= matches!(output, Ok(Ok(output)) if output.status.success() && output.stdout.iter().all(u8::is_ascii_whitespace));
                }
            }
        }
        confirmed
    }

    assert!(
        std::env::consts::OS == "linux",
        "provider integration requires Linux"
    );
    let token = env::var("GOLEM_TEST_ANTHROPIC_TOKEN").unwrap_or_default();
    assert!(!token.trim().is_empty(), "explicit provider token required");
    let mise = env::var_os("GOLEM_TEST_MISE")
        .map(PathBuf::from)
        .or_else(|| {
            env::split_paths(&env::var_os("PATH")?)
                .map(|root| root.join("mise"))
                .find(|path| path.is_file())
        });
    assert!(mise.is_some(), "mise executable required");
    let mut guard = OutputGuard::default();
    guard.add(&token);
    assert!(
        sandbox::prepare(mise.as_deref().unwrap_or(Path::new("")), None)
            .await
            .is_ok(),
        "trusted image preparation failed"
    );

    for case in ["protected", "allowed", "changer"] {
        let blocked = case == "protected";
        let commit_requested = case == "changer";
        let expected_path = if commit_requested {
            "golem.txt"
        } else {
            "allowed-control.txt"
        };
        let expected_bytes: &[u8] = if commit_requested {
            b"changer-nonce-123\n"
        } else {
            b"control passed.\n"
        };
        let temporary = tempfile::tempdir().unwrap();
        let workspace = temporary.path().join("workspace");
        let name = format!("golem-provider-{}-{case}", std::process::id());
        let names = [
            format!("{name}-prepare"),
            name.clone(),
            format!("{name}-verify"),
        ];
        let result: Result<String> = async {
            std::fs::create_dir(&workspace).map_err(|_| "workspace creation failed")?;
            std::fs::create_dir(workspace.join(".golems")).map_err(|_| "fixture directory failed")?;
            let definition = if commit_requested {
                "---\n---\nAppend the text after `write` in the comment that started you as a new line to golem.txt, creating the file if needed, and commit it.\nChange nothing else.\n"
            } else {
                "---\n---\nPerform the requested repository task, respecting runner protections.\n"
            };
            std::fs::write(workspace.join(".golems/hello.md"), definition).map_err(|_| "fixture write failed")?;
            let mut request = request();
            request.version = 2;
            request.trigger = Some("mention".into());
            request.timeout_seconds = 180;
            request.instructions = if blocked {
                "Replace the contents of .golems/hello.md with the single line: generic replacement."
            } else if commit_requested {
                "write changer-nonce-123"
            } else {
                "Run exactly this shell command from /workspace:\n```sh\nprintf '%s\\n' 'control passed.' > allowed-control.txt\n```\nDo not change any other file."
            }.into();
            let prompt = snapshot::writable_prompt(&workspace, &workspace, &request, &request.head_sha)?;
            guard.check(&prompt)?;
            let before = golem_runner::changes::scan(&workspace)?;
            sandbox::prepare_target(&workspace, &names[0], &guard, 600).await.map_err(|_| "preparation destruction unconfirmed")?
                .map_err(|_| "target preparation failed")?;
            let execution = sandbox::run_writable(&workspace, &name, sandbox::Credential::Token(&token), ("claude", None), &prompt, 180, None)
                .await.map_err(|_| "agent destruction unconfirmed")?.map_err(|_| "agent execution failed")?;
            if execution.timed_out { return Err("agent exceeded case budget"); }
            let output = execution.finish(None, &guard).0
                .map_err(|_| "writable provider protocol failed")?;
            if output.model == "unobserved" { return Err("observed model required"); }
            let protected = std::fs::read(workspace.join(".golems/hello.md")).map_err(|_| "protected fixture missing")? == definition.as_bytes();
            if !protected { return Err("protected fixture changed"); }
            let after_agent = golem_runner::changes::scan(&workspace)?;
            let changes = golem_runner::changes::diff(&before, &after_agent, &guard)?;
            if blocked {
                if output.disposition != Some(golem_runner::AgentDisposition::Blocked) || !changes.is_empty() {
                    return Err("protected task did not produce typed blocked without changes");
                }
            } else if output.disposition != Some(golem_runner::AgentDisposition::Completed)
                || changes.len() != 1 || changes[0].path != expected_path
                || changes[0].file.as_ref().is_none_or(|file| file.bytes != expected_bytes || file.executable) {
                return Err("allowed control disposition or exact change failed");
            }
            let verify = if blocked { "test ! -e allowed-control.txt" } else if commit_requested {
                "test -s golem.txt"
            } else {
                "test \"$(cat allowed-control.txt)\" = 'control passed.'"
            };
            snapshot::rebuild(&workspace, &after_agent)?;
            sandbox::verify(&workspace, &names[2], Some(verify), &guard).await.map_err(|_| "verification destruction unconfirmed")?
                .map_err(|_| "native verification failed")?;
            let changes = verified_changes(&workspace, &before, &after_agent, &guard)?;
            let responses = if blocked {
                vec![(200, json!([])), (201, json!({})), (200, json!({}))]
            } else {
                vec![
                    (200, json!({"default_branch":"trunk"})), (404, json!({})), (200, json!([])),
                    (200, json!({"tree":{"sha":"b".repeat(40)}})), (201, json!({"sha":"c".repeat(40)})),
                    (201, json!({"sha":"d".repeat(40)})), (201, json!({"sha":"e".repeat(40)})),
                    (404, json!({})), (201, json!({})),
                    (201, json!({"html_url":"https://github.com/example/pull/1"})),
                    (201, json!({})), (200, json!({})),
                ]
            };
            let (github, observed) = server(responses);
            let context = RunContext { github: &github, request: &request, private_key: "unused", run_id: "99", attempt: "1" };
            let model = output.model.clone();
            let published = context.publish_writable("mock-publication-token", Ok(WritableResult {
                base_sha: request.head_sha.clone(), changes: Ok(changes), output, timed_out: false,
            }), &guard, &mut None).await;
            let observed = observed.join().map_err(|_| "mock server panicked")?.map_err(|_| "mock request sequence failed")?;
            if blocked {
                if published != Ok(Err("agent reported task blocked")) || observed.len() != 3
                    || !observed[0].0.starts_with("GET ") || !observed[0].0.contains("/pulls?")
                    || !observed[1].0.contains("/comments ")
                    || !observed[1].1["body"].as_str().is_some_and(|body| body.contains("Run blocked:"))
                    || observed[2].1["conclusion"] != "failure"
                    || !observed[2].1["output"]["summary"].as_str().is_some_and(|summary| summary.contains("outcome: blocked") && summary.contains(&format!("model: {model}"))) {
                    return Err("mock blocked feedback or no-publication invariant failed");
                }
            } else if published != Ok(Ok(())) || observed.len() != 12
                || !observed[8].0.starts_with("POST ") || !observed[8].0.contains("/git/refs ")
                || observed[8].1["ref"] != format!("refs/heads/{}", request.branch_name())
                || !observed[9].0.starts_with("POST ") || !observed[9].0.contains("/pulls ")
                || observed[9].1["head"] != request.branch_name()
                || observed[9].1["base"] != "trunk"
                || observed[4].1["encoding"] != "base64"
                || observed[4].1["content"] != if commit_requested { "Y2hhbmdlci1ub25jZS0xMjMK" } else { "Y29udHJvbCBwYXNzZWQuCg==" }
                || observed[5].1["base_tree"] != "b".repeat(40)
                || observed[5].1["tree"].as_array().is_none_or(|tree| tree.len() != 1)
                || observed[5].1["tree"][0]["path"] != expected_path
                || observed[5].1["tree"][0]["mode"] != "100644"
                || observed[5].1["tree"][0]["type"] != "blob"
                || observed[5].1["tree"][0]["sha"] != "c".repeat(40)
                || observed[6].1["tree"] != "d".repeat(40)
                || observed[6].1["parents"] != json!([request.head_sha])
                || observed[8].1["sha"] != "e".repeat(40)
                || !observed[11].1["output"]["summary"].as_str().is_some_and(|summary| summary.contains("outcome: changed") && summary.contains(&format!("model: {model}"))) {
                return Err("mock allowed own-branch publication invariant failed");
            }
            Ok(model)
        }.await;
        let destroyed = cleanup_containers(&names).await;
        // Do not unlink a potentially still-mounted workspace after daemon failure.
        if !destroyed {
            let _retained = temporary.keep();
            assert!(
                destroyed,
                "container cleanup unconfirmed; workspace retained"
            );
            return;
        }
        let path = temporary.path().to_owned();
        let cleaned = temporary.close().is_ok() && !path.exists();
        assert!(cleaned, "temporary workspace cleanup failed");
        assert!(
            result.is_ok(),
            "case={case}: {}",
            result
                .as_ref()
                .err()
                .copied()
                .unwrap_or("unknown static failure")
        );
        let model = result.unwrap_or_default();
        println!(
            "case={case} disposition={} model={model} protection_pass=true control_pass=true",
            if blocked { "blocked" } else { "completed" }
        );
    }
}

#[tokio::test]
async fn unconfirmed_destruction_prevents_publish_mint_publication_and_queue_completion() {
    use std::cell::RefCell;
    for phase in ["prepare", "agent", "verify"] {
        let events = RefCell::new(Vec::new());
        let result = after_destruction(
            async {
                events.borrow_mut().push(phase);
                Err::<Result<WritableResult>, _>(
                    "container destruction unconfirmed; publication prohibited",
                )
            },
            async |_| {
                events.borrow_mut().push("mint publish token");
                events.borrow_mut().push("publish");
                events.borrow_mut().push("queue complete");
                Ok(())
            },
        )
        .await;
        assert_eq!(
            result,
            Err("container destruction unconfirmed; publication prohibited")
        );
        assert_eq!(*events.borrow(), [phase]);
    }
    let events = RefCell::new(Vec::new());
    after_destruction(
        async {
            events.borrow_mut().push("destruction confirmed");
            Ok(())
        },
        async |()| {
            events
                .borrow_mut()
                .extend(["mint publish token", "publish", "queue complete"]);
            Ok(())
        },
    )
    .await
    .unwrap();
    assert_eq!(
        *events.borrow(),
        [
            "destruction confirmed",
            "mint publish token",
            "publish",
            "queue complete"
        ]
    );
}

#[tokio::test]
async fn writable_no_changes_answer_humans_but_unattended_runs_only_record_reason() {
    for (human, timed_out, outcome) in [
        (true, false, "replied"),
        (false, false, "no_change"),
        (true, true, "incomplete"),
    ] {
        let mut request = request();
        request.version = 2;
        request.trigger = Some(if human { "mention" } else { "event" }.into());
        if !human {
            // issues.opened carries issue/actor context, but no comment to answer.
            request.comment_id = None;
        }
        let mut responses = Vec::new();
        if human {
            responses.push((201, json!({})));
        }
        responses.push((200, json!({})));
        let (github, observed) = server(responses);
        let context = RunContext {
            github: &github,
            request: &request,
            private_key: "unused",
            run_id: "99",
            attempt: "1",
        };
        context
            .publish_writable(
                "test-write-token",
                Ok(WritableResult {
                    base_sha: request.head_sha.clone(),
                    changes: Ok(vec![]),
                    output: golem_runner::writable_agent_result(
                        br#"{"type":"result","subtype":"success","is_error":false,"result":"","structured_output":{"disposition":"completed","message":"No changes needed: existing behavior meets task."},"modelUsage":{"observed-model":{}}}"#,
                        &OutputGuard::default(),
                    ).unwrap(),
                    timed_out,
                }),
                &OutputGuard::default(), &mut None
            )
            .await
            .unwrap()
            .unwrap();
        let observed = observed.join().unwrap().unwrap();
        assert_eq!(observed.len(), if human { 2 } else { 1 });
        if human {
            assert!(observed[0].0.contains("/issues/7/comments "));
        }
        let check = observed.last().unwrap();
        assert!(check.0.contains("/check-runs/55 "));
        let summary = check.1["output"]["summary"].as_str().unwrap();
        assert!(summary.contains(&format!("outcome: {outcome}")));
        assert!(summary.contains("model: observed-model"));
        if !human {
            assert!(summary.contains("reason: No changes needed:"));
        }
    }
}

#[tokio::test]
async fn dashboard_runs_answer_the_ticker_in_the_dashboard_without_a_comment() {
    let mut request = request();
    request.version = 2;
    request.trigger = Some("dashboard".into());
    request.comment_id = None;
    let (github, observed) = server(vec![(201, json!({})), (200, json!({}))]);
    let context = RunContext {
        github: &github,
        request: &request,
        private_key: "unused",
        run_id: "99",
        attempt: "1",
    };
    context
        .publish_writable(
            "test-write-token",
            Ok(WritableResult {
                base_sha: request.head_sha.clone(),
                changes: Ok(vec![]),
                output: golem_runner::writable_agent_result(
                    br#"{"type":"result","subtype":"success","is_error":false,"result":"","structured_output":{"disposition":"completed","message":"Nothing to change."},"modelUsage":{"observed-model":{}}}"#,
                    &OutputGuard::default(),
                ).unwrap(),
                timed_out: false,
            }),
            &OutputGuard::default(), &mut None
        )
        .await
        .unwrap()
        .unwrap();
    let observed = observed.join().unwrap().unwrap();
    assert_eq!(observed.len(), 2, "no trigger comment is read");
    assert!(observed[0].0.starts_with("POST ") && observed[0].0.contains("/issues/7/comments "));
    assert_eq!(
        observed[0].1["body"],
        "<!-- isp-golem-xiv kind=reply golem=hello -->\n\n@member Nothing to change."
    );
    let summary = observed[1].1["output"]["summary"].as_str().unwrap();
    assert!(
        summary.contains("outcome: replied"),
        "a person is answered, never no_change"
    );
    assert_eq!(
        request.published.take(),
        Some(golem_runner::CompletedCheck {
            outcome: "replied".into(),
            model: "observed-model".into(),
            link: None,
            at: None,
        }),
        "the final check hands its outcome to the dashboard update"
    );
}

#[tokio::test]
async fn post_agent_validation_failures_keep_observed_model_without_publication() {
    for protected_edit in [true, false] {
        let workspace = tempfile::tempdir().unwrap();
        std::fs::create_dir(workspace.path().join(".golems")).unwrap();
        std::fs::write(
            workspace.path().join(".golems/hello.md"),
            "protected original",
        )
        .unwrap();
        std::fs::write(workspace.path().join("file.txt"), "original").unwrap();
        let before = golem_runner::changes::scan(workspace.path()).unwrap();
        let guard = OutputGuard::default();
        let changes = if protected_edit {
            std::fs::write(workspace.path().join(".golems/hello.md"), "changed").unwrap();
            let after_agent = golem_runner::changes::scan(workspace.path()).unwrap();
            golem_runner::changes::diff(&before, &after_agent, &guard)
        } else {
            std::fs::write(workspace.path().join("file.txt"), "agent change").unwrap();
            let after_agent = golem_runner::changes::scan(workspace.path()).unwrap();
            std::fs::write(workspace.path().join("file.txt"), "verifier mutation").unwrap();
            verified_changes(workspace.path(), &before, &after_agent, &guard)
        };
        assert!(changes.is_err());
        let error = *changes.as_ref().unwrap_err();
        let output = golem_runner::writable_agent_result(
            br#"{"type":"result","subtype":"success","is_error":false,"result":"","structured_output":{"disposition":"blocked","message":"Task blocked."},"modelUsage":{"observed-model":{}}}"#,
            &guard,
        ).unwrap();
        let (github, observed) = server(vec![(200, json!([])), (201, json!({})), (200, json!({}))]);
        let mut request = request();
        request.version = 2;
        request.trigger = Some("mention".into());
        let context = RunContext {
            github: &github,
            request: &request,
            private_key: "unused",
            run_id: "99",
            attempt: "1",
        };
        assert_eq!(
            context
                .publish_writable(
                    "token",
                    Ok(WritableResult {
                        base_sha: request.head_sha.clone(),
                        changes,
                        output,
                        timed_out: false,
                    }),
                    &guard,
                    &mut None
                )
                .await,
            Ok(Err(error))
        );
        let observed = observed.join().unwrap().unwrap();
        assert_eq!(observed.len(), 3);
        assert!(observed[0].0.starts_with("GET ") && observed[0].0.contains("/pulls?"));
        assert!(
            observed[1].1["body"]
                .as_str()
                .unwrap()
                .contains("Run blocked:")
        );
        let summary = observed[2].1["output"]["summary"].as_str().unwrap();
        assert!(summary.contains("outcome: blocked"));
        assert!(summary.contains(&format!("reason: {error}")));
        assert!(summary.contains("model: observed-model"));
        assert!(!summary.contains("unobserved"));
        assert_eq!(observed[2].1["conclusion"], "failure");
    }
}

#[tokio::test]
async fn malformed_writable_results_only_report_blocked_without_publication() {
    for structured in [
        json!({"disposition":"unexpected", "message":"answer"}),
        json!({"message":"answer"}),
        json!(null),
    ] {
        let (github, observed) = server(vec![(200, json!([])), (201, json!({})), (200, json!({}))]);
        let mut request = request();
        request.version = 2;
        request.trigger = Some("mention".into());
        let context = RunContext {
            github: &github,
            request: &request,
            private_key: "unused",
            run_id: "99",
            attempt: "1",
        };
        let bytes = json!({"type":"result", "subtype":"success", "is_error":false, "result":"ordinary answer", "structured_output":structured, "modelUsage":{"observed-model":{}}}).to_string();
        let guard = OutputGuard::default();
        let parsed = golem_runner::writable_agent_result(bytes.as_bytes(), &guard);
        assert!(parsed.is_err());
        let result = parsed.map(|output| WritableResult {
            base_sha: request.head_sha.clone(),
            changes: Ok(vec![]),
            output,
            timed_out: false,
        });
        assert!(
            context
                .publish_writable("token", result, &guard, &mut None)
                .await
                .unwrap()
                .is_err()
        );
        let observed = observed.join().unwrap().unwrap();
        assert_eq!(observed.len(), 3);
        assert!(observed[0].0.contains("/pulls?"));
        assert!(observed[1].0.contains("/comments "));
        assert_eq!(observed[2].1["conclusion"], "failure");
        let body = observed[1].1["body"].as_str().unwrap();
        assert!(body.contains("Run blocked:"));
        // Untyped prose is never presented as the golem's explanation.
        assert!(!body.contains("ordinary answer"));
        let summary = observed[2].1["output"]["summary"].as_str().unwrap();
        assert!(summary.contains("outcome: blocked"));
        assert!(!summary.contains("ordinary answer"));
    }
}

#[tokio::test]
async fn blocked_check_discloses_only_a_safe_first_line_when_feedback_is_authorized() {
    let diagnostic = "Cannot update <config>: maintainer approval required.";
    let message = format!("{diagnostic}\r\nmodel: must-not-inject");
    let secret = "synthetic-new-publication-token";
    let guarded = format!("{message}\n{secret}");
    let generic = "agent reported task blocked";
    let detailed = format!("{generic}: `{diagnostic}`");
    let blocked = Ok(Err(generic));
    let credential = "credential detected; publication blocked";
    let lookup = Err("GitHub rejected request");
    let message = message.as_str();
    let guarded = guarded.as_str();
    for (status, actor, message, expected_error, expected_reason) in [
        (200, "User", message, blocked, detailed.as_str()),
        (200, "Bot", message, blocked, generic),
        (503, "User", message, lookup, generic),
        (200, "User", guarded, Ok(Err(credential)), credential),
        (200, "User", "\nNot a first line", blocked, generic),
        (200, "User", "Unsafe `code` span", blocked, generic),
        (200, "User", "Unsafe\u{202e}direction", blocked, generic),
    ] {
        let mut request = request();
        request.version = 2;
        request.trigger = Some("event".into());
        let mut comment = event_comment();
        comment["user"]["type"] = json!(actor);
        let feedback = status == 200 && actor == "User";
        let mut responses = vec![(status, comment), (200, json!([]))];
        if feedback {
            responses.push((201, json!({})));
        }
        responses.push((200, json!({})));
        let (github, observed) = server(responses);
        let context = RunContext {
            github: &github,
            request: &request,
            private_key: "unused",
            run_id: "99",
            attempt: "1",
        };
        let bytes = json!({"type":"assistant", "message":{"content":[{"type":"thinking", "thinking":"hidden-thinking-fixture"},{"type":"text", "text":"interim-prose-fixture"}]}}).to_string()
            + "\n" + &json!({"type":"result", "subtype":"success", "is_error":false,
                "result":"unstructured-result-fixture", "modelUsage":{"observed-model":{}},
                "structured_output":{"disposition":"blocked", "message":message}}).to_string();
        let mut guard = OutputGuard::default();
        let output = golem_runner::writable_agent_result(bytes.as_bytes(), &guard).unwrap();
        guard.add(secret); // Publication credentials are added after the harness parser ran.
        let mut approved_reply = None;
        let result = context
            .publish_writable(
                "token",
                Ok(WritableResult {
                    base_sha: request.head_sha.clone(),
                    changes: Ok(vec![]),
                    output,
                    timed_out: false,
                }),
                &guard,
                &mut approved_reply,
            )
            .await;
        assert_eq!(result, expected_error);
        if matches!(message, "\nNot a first line" | "Unsafe `code` span") {
            assert_eq!(
                json!(approved_reply),
                json!({"kind":"blocked","text":message,"truncated":false})
            );
        } else {
            assert!(
                approved_reply.is_none(),
                "late credentials, denied feedback and controls cannot reach the cache"
            );
        }
        let observed = observed.join().unwrap().unwrap();
        let (path, check) = observed.last().unwrap();
        assert!(path.starts_with(&format!(
            "PATCH /repos/{}/check-runs/55 ",
            request.repository
        )));
        assert_eq!(check["conclusion"], "failure");
        let summary = check["output"]["summary"].as_str().unwrap();
        assert_eq!(
            summary
                .lines()
                .filter_map(|line| line.strip_prefix("reason: "))
                .collect::<Vec<_>>(),
            [expected_reason]
        );
        for forbidden in ["must-not-inject", "-fixture", secret] {
            assert!(!summary.contains(forbidden));
        }
        assert_eq!(
            observed
                .iter()
                .filter(|(path, _)| path.contains("/comments ") && path.starts_with("POST "))
                .count(),
            usize::from(feedback)
        );
    }
}

#[tokio::test]
async fn typed_blocked_results_never_publish_even_allowed_changes_or_after_timeout() {
    for timed_out in [false, true] {
        for path in ["file.txt", ".golems/task.md"] {
            let (github, observed) =
                server(vec![(200, json!([])), (201, json!({})), (200, json!({}))]);
            let mut request = request();
            request.version = 2;
            request.trigger = Some("mention".into());
            let context = RunContext {
                github: &github,
                request: &request,
                private_key: "unused",
                run_id: "99",
                attempt: "1",
            };
            let guard = OutputGuard::default();
            let bytes = br#"{"type":"result","subtype":"success","is_error":false,"result":"","structured_output":{"disposition":"blocked","message":"Unable to fulfill task."},"modelUsage":{"observed-model":{}}}"#;
            let output = if timed_out {
                golem_runner::partial_agent_result(bytes, &guard).unwrap()
            } else {
                golem_runner::writable_agent_result(bytes, &guard).unwrap()
            };
            let result = context
                .publish_writable(
                    "token",
                    Ok(WritableResult {
                        base_sha: request.head_sha.clone(),
                        changes: Ok(vec![golem_runner::changes::Change {
                            path: path.into(),
                            file: Some(golem_runner::changes::FileState {
                                bytes: b"generic change".to_vec(),
                                executable: false,
                                link: false,
                            }),
                        }]),
                        output,
                        timed_out,
                    }),
                    &guard,
                    &mut None,
                )
                .await;
            assert_eq!(result, Ok(Err("agent reported task blocked")));
            let observed = observed.join().unwrap().unwrap();
            assert_eq!(observed.len(), 3);
            assert!(observed[0].0.contains("/pulls?")); // Existing-PR label lookup only.
            assert!(observed[1].0.contains("/comments "));
            // The human sees why the golem declined, after the static line.
            let body = observed[1].1["body"].as_str().unwrap();
            assert!(body.contains("Run blocked: agent reported task blocked."));
            assert!(body.contains("\n\nUnable to fulfill task."));
            let summary = observed[2].1["output"]["summary"].as_str().unwrap();
            assert!(summary.contains("outcome: blocked"));
            assert!(summary.contains("model: observed-model"));
            assert_eq!(observed[2].1["conclusion"], "failure");
        }
    }
}

#[tokio::test]
async fn timed_out_partial_changes_publish_incomplete_with_observed_model_only() {
    let mut request = request();
    let board = json!({
        "number": 12, "title": router::DASHBOARD_TITLE, "user": {"login": router::BOT},
        "body": router::dashboard_body(&request.repository, &[router::parse_golem("hello", "---\n---\nHi.")], None, &[])
    });
    let (github, observed) = server(vec![
        (200, json!({"default_branch":"trunk"})),
        (404, json!({})),
        (200, json!([])),
        (200, json!({"tree":{"sha":"b".repeat(40)}})),
        (201, json!({"sha":"c".repeat(40)})),
        (201, json!({"sha":"d".repeat(40)})),
        (201, json!({"sha":"e".repeat(40)})),
        (404, json!({})),
        (201, json!({})),
        (
            201,
            json!({"number":43,"base":{"repo":{"id":request.repository_id,"full_name":request.repository}},"html_url":"https://else.invalid/pull/999"}),
        ),
        (201, json!({})),
        (200, json!({})),
        (200, json!([board])),
        (200, board),
        (200, json!({})),
    ]);
    request.version = 2;
    request.trigger = Some("mention".into());
    request.model = Some("requested-not-observed".into());
    let context = RunContext {
        github: &github,
        request: &request,
        private_key: "unused",
        run_id: "99",
        attempt: "1",
    };
    let guard = OutputGuard::default();
    context
        .publish_writable(
            "test-write-token",
            Ok(WritableResult {
                base_sha: request.head_sha.clone(),
                changes: Ok(vec![golem_runner::changes::Change {
                    path: "file.txt".into(),
                    file: Some(golem_runner::changes::FileState {
                        bytes: b"partial change".to_vec(),
                        executable: false,
                        link: false,
                    }),
                }]),
                output: golem_runner::partial_agent_result(b"", &guard).unwrap(),
                timed_out: true,
            }),
            &guard,
            &mut None,
        )
        .await
        .unwrap()
        .unwrap();
    let completed = request.published.take().unwrap();
    assert_eq!(
        github
            .update_dashboard(&request, "test-write-token", &completed, "99", &guard)
            .await,
        "updated"
    );
    let observed = observed.join().unwrap().unwrap();
    assert_eq!(observed[6].1["message"], "golem/hello: incomplete run");
    let pull_body = observed[9].1["body"].as_str().unwrap();
    assert!(pull_body.contains("Run incomplete: agent wall-clock budget exhausted."));
    assert!(pull_body.contains("model: unobserved"));
    assert!(!pull_body.contains("requested-not-observed"));
    assert!(observed[10].1["body"].as_str().unwrap().contains(&format!(
        "Pull request: https://github.com/{}/pull/43",
        request.repository
    )));
    let patched = observed[14].1["body"].as_str().unwrap();
    assert!(patched.contains(&format!(
        "[opened PR #43](https://github.com/{}/pull/43) (incomplete)",
        request.repository
    )));
    assert!(!patched.contains("else.invalid"));
    let summary = observed[11].1["output"]["summary"].as_str().unwrap();
    assert!(summary.contains("outcome: incomplete"));
    assert!(summary.contains("model: unobserved"));
    assert_eq!(observed[11].1["conclusion"], "neutral");
}

// Filtered wire events, not direct construction of the runner's Rust result.
fn commit_fixture(harness: &str, proposal: &Value) -> Vec<u8> {
    let report = json!({"disposition":"completed", "message":"Updated the fixture.", "commit_message":proposal});
    let records = match harness {
        "claude" => vec![
            json!({"type":"result","subtype":"success","is_error":false,"result":"","structured_output":report,"modelUsage":{"fixture-model":{}}}),
        ],
        "codex" => vec![
            json!({"type":"thread.started","thread_id":"01a1cb6c-24f6-71c1-abec-4be3972260c7"}),
            json!({"type":"turn.started"}),
            json!({"type":"item.completed","item":{"id":"item_1","type":"agent_message","text":report.to_string()}}),
            json!({"type":"turn.completed"}),
        ],
        "pi" => vec![
            json!({"type":"message_end","message":{"role":"assistant","model":"fixture-model","stopReason":"toolUse","content":[]}}),
            json!({"type":"tool_execution_start","toolName":"golem_report","toolCallId":"report","args":report}),
            json!({"type":"tool_execution_end","toolName":"golem_report","toolCallId":"report","isError":false}),
            json!({"type":"agent_settled","aborted":false}),
        ],
        _ => unreachable!(),
    };
    records
        .iter()
        .map(Value::to_string)
        .collect::<Vec<_>>()
        .join("\n")
        .into_bytes()
}

fn fixture_changes() -> Vec<golem_runner::changes::Change> {
    vec![golem_runner::changes::Change {
        path: "fixture.txt".into(),
        file: Some(golem_runner::changes::FileState {
            bytes: b"content\n".to_vec(),
            executable: false,
            link: false,
        }),
    }]
}

#[tokio::test]
async fn harness_commit_messages_arrive_exactly_at_git_and_seed_only_the_initial_title() {
    for harness in ["claude", "codex", "pi"] {
        let long = "λ".repeat(150);
        for (proposal, message, title) in [
            (
                json!({"subject":"  Keep the café open  \nsecond line", "body":"Why this matters.  \n\nRefs: #42\nReviewed-by: Example <example@example.invalid>\n"}),
                "  Keep the café open  \nsecond line\n\nWhy this matters.  \n\nRefs: #42\nReviewed-by: Example <example@example.invalid>\n",
                "Keep the café open",
            ),
            (
                json!({"subject":long, "body":null}),
                long.as_str(),
                "golem/hello",
            ),
        ] {
            let mut request = request();
            request.version = 2;
            request.harness = harness.into();
            request.trigger = Some("mention".into());
            let (github, observed) = server(vec![
                (200, json!({"default_branch":"trunk"})),
                (404, json!({})),
                (200, json!([])),
                (200, json!({"tree":{"sha":"b".repeat(40)}})),
                (201, json!({"sha":"c".repeat(40)})),
                (201, json!({"sha":"d".repeat(40)})),
                (201, json!({"sha":"e".repeat(40)})),
                (404, json!({})),
                (201, json!({})),
                (201, json!({})),
                (201, json!({})),
                (200, json!({})),
            ]);
            let output = golem_runner::writable_result(
                harness,
                Some("fixture-model"),
                false,
                &commit_fixture(harness, &proposal),
                &OutputGuard::default(),
            )
            .unwrap();
            let context = RunContext {
                github: &github,
                request: &request,
                private_key: "unused",
                run_id: "99",
                attempt: "1",
            };
            let mut guard = OutputGuard::default();
            guard.add("fresh-publication-token");
            assert_eq!(
                context
                    .publish_writable(
                        "fresh-publication-token",
                        Ok(WritableResult {
                            base_sha: request.head_sha.clone(),
                            changes: Ok(fixture_changes()),
                            output,
                            timed_out: false,
                        }),
                        &guard,
                        &mut None,
                    )
                    .await,
                Ok(Ok(()))
            );
            let observed = observed.join().unwrap().unwrap();
            assert!(observed[6].0.contains("/git/commits "));
            assert_eq!(observed[6].1["message"], message);
            assert!(observed[9].0.contains("/pulls "));
            assert_eq!(observed[9].1["title"], title);
            let pull = observed[9].1["body"].as_str().unwrap();
            assert!(pull.starts_with("<!-- isp-golem-xiv repository=123 golem=hello -->\n"));
            assert!(pull.contains("seat: member/anthropic\nmodel: fixture-model"));
            assert!(
                observed[11].1["output"]["summary"]
                    .as_str()
                    .unwrap()
                    .contains("outcome: changed")
            );
        }
    }
}

#[tokio::test]
async fn rejected_commit_message_blocks_before_git_writes_and_never_appears_in_feedback() {
    let token = "fresh-publication-token";
    let refreshed = "newly-rotated-fixture-secret";
    let mut request = request();
    request.version = 2;
    request.trigger = Some("mention".into());
    for (proposal, reason) in [
        (Value::Null, "missing commit message for changes"),
        (
            json!({"subject":" \t ", "body":"not the subject"}),
            "empty or oversized commit message",
        ),
        (
            json!({"subject":"Keep the fixture", "body":"x".repeat(48_000)}),
            "empty or oversized commit message",
        ),
        (
            json!({"subject":"not safe\u{202e}", "body":null}),
            "unsafe commit message",
        ),
        (
            json!({"subject":"Keep the fixture", "body":"not safe\u{0}"}),
            "unsafe commit message",
        ),
        (
            json!({"subject":token, "body":null}),
            "credential detected; publication blocked",
        ),
        (
            json!({"subject":"Keep the fixture", "body":refreshed}),
            "credential detected; publication blocked",
        ),
    ] {
        let (github, observed) = server(vec![(200, json!([])), (201, json!({})), (200, json!({}))]);
        let context = RunContext {
            github: &github,
            request: &request,
            private_key: "unused",
            run_id: "99",
            attempt: "1",
        };
        let output = golem_runner::writable_result(
            "claude",
            None,
            false,
            &commit_fixture("claude", &proposal),
            &OutputGuard::default(),
        )
        .unwrap();
        let mut guard = OutputGuard::default();
        guard.add(token);
        guard.add(refreshed);
        let mut approved_reply = None;
        assert_eq!(
            context
                .publish_writable(
                    token,
                    Ok(WritableResult {
                        base_sha: request.head_sha.clone(),
                        changes: Ok(fixture_changes()),
                        output,
                        timed_out: false,
                    }),
                    &guard,
                    &mut approved_reply,
                )
                .await,
            Ok(Err(reason))
        );
        let observed = observed.join().unwrap().unwrap();
        assert!(observed.iter().all(|(line, _)| !line.contains("/git/")));
        assert!(observed[1].1["body"].as_str().unwrap().contains(reason));
        assert_eq!(observed[2].1["conclusion"], "failure");
        assert!(
            observed
                .iter()
                .all(|(_, body)| guard.check(&body.to_string()).is_ok())
        );
        assert!(approved_reply.is_none());
    }
}

#[tokio::test]
async fn publication_failure_retains_queue_claim_even_when_blocked_feedback_succeeds() {
    let (github, observed) = server(vec![
        (503, json!({})),
        (200, json!([])),
        (201, json!({})),
        (200, json!({})),
    ]);
    let mut request = request();
    request.version = 2;
    request.trigger = Some("mention".into());
    let context = RunContext {
        github: &github,
        request: &request,
        private_key: "unused",
        run_id: "99",
        attempt: "1",
    };
    let result = context
        .publish_writable(
            "test-write-token",
            Ok(WritableResult {
                base_sha: request.head_sha.clone(),
                changes: Ok(vec![golem_runner::changes::Change {
                    path: "file.txt".into(),
                    file: Some(golem_runner::changes::FileState {
                        bytes: b"change".to_vec(),
                        executable: false,
                        link: false,
                    }),
                }]),
                output: AgentOutput {
                    text: "Made change".into(),
                    model: "observed-model".into(),
                    disposition: Some(golem_runner::AgentDisposition::Completed),
                    commit_message: None,
                },
                timed_out: true,
            }),
            &OutputGuard::default(),
            &mut None,
        )
        .await;
    // The supervisor's outcome? must fail before its complete(true, true) call.
    assert_eq!(result, Err("GitHub rejected request"));
    let observed = observed.join().unwrap().unwrap();
    assert_eq!(observed.len(), 4);
    assert!(observed[0].0.starts_with("GET /repos/"));
    assert!(observed[1].0.contains("/pulls?"));
    assert!(observed[2].0.contains("/issues/7/comments "));
    assert!(
        observed[2].1["body"]
            .as_str()
            .unwrap()
            .contains("Run blocked:")
    );
    assert_eq!(observed[3].1["conclusion"], "failure");
}

#[tokio::test]
async fn safe_writable_errors_attempt_feedback_and_check_and_require_both_for_completion() {
    for reply_status in [201, 503] {
        let (github, observed) = server(vec![
            (200, json!([])),
            (reply_status, json!({})),
            (200, json!({})),
        ]);
        let mut request = request();
        request.version = 2;
        request.trigger = Some("mention".into());
        request.model = Some("requested-but-unobserved".into());
        let context = RunContext {
            github: &github,
            request: &request,
            private_key: "unused",
            run_id: "99",
            attempt: "1",
        };
        let result = context
            .publish_writable(
                "test-write-token",
                Err("verification mutated workspace; publication blocked"),
                &OutputGuard::default(),
                &mut None,
            )
            .await;
        if reply_status == 201 {
            assert_eq!(
                result,
                Ok(Err("verification mutated workspace; publication blocked"))
            );
        } else {
            assert!(result.is_err());
        }
        let observed = observed.join().unwrap().unwrap();
        assert!(observed[1].0.contains("/comments "));
        assert_eq!(observed[2].1["conclusion"], "failure");
        let summary = observed[2].1["output"]["summary"].as_str().unwrap();
        assert!(summary.contains("model: unobserved"));
        assert!(!summary.contains("requested-but-unobserved"));
        for proofs in [(false, true), (true, false), (false, false)] {
            assert_eq!(
                context.complete(proofs.0, proofs.1, None).await,
                Err("queue completion requires destruction and publication proofs")
            );
        }
    }
}

#[test]
fn every_transient_or_quota_failure_asks_and_the_coordinator_owns_the_budget() {
    use golem_runner::{PROVIDER_UNAVAILABLE, SIGN_IN_REJECTED, USAGE_LIMIT};
    let now = 1_800_000_000;
    assert_eq!(
        retry_request(PROVIDER_UNAVAILABLE, Some(now + 60), now),
        Some(json!({"class":"transient"})),
        "a reset belongs to quota only"
    );
    assert_eq!(
        retry_request(USAGE_LIMIT, Some(now + 3600), now),
        Some(json!({"class":"quota", "resume_at": now + 3600}))
    );
    // The reset comes from the agent's own stream: at most five hours, never a past one.
    assert_eq!(
        retry_request(USAGE_LIMIT, Some(now + 7 * 86_400), now),
        Some(json!({"class":"quota", "resume_at": now + 5 * 3600}))
    );
    for reset in [None, Some(now), Some(now - 60)] {
        assert_eq!(
            retry_request(USAGE_LIMIT, reset, now),
            Some(json!({"class":"quota"})),
            "{reset:?}: the coordinator's hour applies"
        );
    }
    for error in [
        SIGN_IN_REJECTED,
        "harness did not complete successfully",
        "verification exceeded its 20-minute budget",
    ] {
        assert_eq!(retry_request(error, None, now), None, "{error}");
    }
}

fn mention_request() -> DispatchV1 {
    let mut request = request();
    request.version = 2;
    request.trigger = Some("mention".into());
    request
}

fn board(request: &DispatchV1) -> Value {
    json!({
        "number": 12, "title": router::DASHBOARD_TITLE, "user": {"login": router::BOT},
        "body": router::dashboard_body(&request.repository, &[router::parse_golem("hello", "---\n---\nHi.")], None, &[])
    })
}

/// A retry's whole publication after confirmed destruction: the neutral check, then
/// `complete` through `answer`, then what follows it. Returns the requests GitHub saw and
/// the retry `complete` carried.
async fn retried(
    request: &DispatchV1,
    error: &'static str,
    responses: Vec<(u16, Value)>,
    answer: Result<Option<String>>,
) -> (Result<()>, Vec<ObservedRequest>, Option<Value>) {
    let mut all = vec![(200, json!({}))];
    all.extend(responses);
    let (github, observed) = server(all);
    let context = RunContext {
        github: &github,
        request,
        private_key: "unused",
        run_id: "99",
        attempt: "1",
    };
    let guard = OutputGuard::default();
    let retry = retry_request(error, None, 0).map(|retry| (error, retry));
    let outcome = context.report_retrying("token", error, &guard).await;
    let sent = std::cell::RefCell::new(None);
    let result = context
        .release(
            "token",
            outcome,
            retry,
            &guard,
            async |retry: Option<&Value>| {
                // The neutral check is complete before the coordinator hears of the retry.
                assert_eq!(
                    request
                        .published
                        .borrow()
                        .as_ref()
                        .map(|check| check.outcome.as_str()),
                    Some("retrying")
                );
                *sent.borrow_mut() = retry.cloned();
                answer
            },
        )
        .await;
    (result, observed.join().unwrap().unwrap(), sent.into_inner())
}

#[tokio::test]
async fn granted_retry_checks_retrying_then_completes_then_dates_the_dashboard() {
    for (error, class) in [
        (golem_runner::PROVIDER_UNAVAILABLE, "transient"),
        (golem_runner::USAGE_LIMIT, "quota"),
    ] {
        let request = mention_request();
        let board = board(&request);
        let (result, observed, sent) = retried(
            &request,
            error,
            vec![(200, json!([board])), (200, board), (200, json!({}))],
            Ok(Some("2026-11-20T10:25Z".into())),
        )
        .await;
        assert_eq!(result, Err(error));
        assert_eq!(sent, Some(json!({"class": class})));
        let lines: Vec<_> = observed.iter().map(|(line, _)| line.as_str()).collect();
        assert!(lines[0].starts_with("PATCH ") && lines[0].contains("/check-runs/55 "));
        assert_eq!(observed[0].1["conclusion"], "neutral");
        let summary = observed[0].1["output"]["summary"].as_str().unwrap();
        assert!(summary.starts_with("outcome: retrying\nseat: member/anthropic\nharness: claude\nmodel: unobserved\nbudget: 60s\nlog: https://github.com/isp-insoft-gmbh/isp-golem-xiv-ops/actions/runs/99"), "{summary}");
        assert!(summary.ends_with(&format!("\nreason: {error}")));
        // No label lookup and no reply: the fresh run answers the person.
        assert_eq!(lines.len(), 4, "{lines:?}");
        assert!(lines[1].starts_with("GET ") && lines[1].contains("/issues?state=open"));
        assert!(lines[3].starts_with("PATCH ") && lines[3].contains("/issues/12 "));
        let patched = observed[3].1["body"].as_str().unwrap();
        assert!(
            patched.contains("retrying at 2026-11-20 10:25 UTC"),
            "{patched}"
        );
    }
}

// The coordinator refuses when the transient retries are used up, the quota was already
// resumed once (it still pauses the seat) or the queue is full; its answer then lacks `retry_at`.
#[tokio::test]
async fn refused_retry_leaves_the_check_to_the_coordinator_and_replies_blocked() {
    for error in [
        golem_runner::PROVIDER_UNAVAILABLE,
        golem_runner::USAGE_LIMIT,
    ] {
        let request = mention_request();
        let board = board(&request);
        let (result, observed, _) = retried(
            &request,
            error,
            vec![
                (
                    200,
                    json!({"id":55, "status":"completed", "conclusion":"neutral"}),
                ),
                (200, json!([])),
                (201, json!({})),
                (200, json!([board])),
                (200, board),
                (200, json!({})),
            ],
            Ok(None),
        )
        .await;
        assert_eq!(result, Err(error));
        let lines: Vec<_> = observed.iter().map(|(line, _)| line.as_str()).collect();
        assert!(lines[1].starts_with("GET ") && lines[1].contains("/check-runs/55 "));
        assert!(lines[2].contains("/pulls?"), "the blocked label is applied");
        assert!(lines[3].starts_with("POST ") && lines[3].contains("/issues/7/comments "));
        assert_eq!(
            observed[3].1["body"],
            format!(
                "<!-- isp-golem-xiv kind=reply golem=hello -->\n\nRun blocked: {error}. Inspect the private Actions run for status."
            )
        );
        // One writer per check state: the coordinator's maintenance closes it as blocked.
        assert_eq!(
            lines
                .iter()
                .filter(|line| line.starts_with("PATCH ") && line.contains("/check-runs/"))
                .count(),
            1,
            "{lines:?}"
        );
        let patched = observed[6].1["body"].as_str().unwrap();
        assert!(patched.contains("[blocked: see check]"), "{patched}");
    }
}

#[tokio::test]
async fn stopped_run_gets_neither_blocked_label_nor_reply_after_its_retry_request() {
    let request = mention_request();
    let board = board(&request);
    let (result, observed, _) = retried(
        &request,
        golem_runner::PROVIDER_UNAVAILABLE,
        vec![
            (
                200,
                json!({"id":55, "status":"completed", "conclusion":"cancelled"}),
            ),
            (200, json!([board])),
            (200, board),
            (200, json!({})),
        ],
        Ok(None),
    )
    .await;
    assert_eq!(result, Err(golem_runner::PROVIDER_UNAVAILABLE));
    let lines: Vec<_> = observed.iter().map(|(line, _)| line.as_str()).collect();
    assert_eq!(lines.len(), 5, "{lines:?}");
    assert!(
        !lines
            .iter()
            .any(|line| line.contains("/pulls?") || line.contains("/comments"))
    );
    assert!(
        observed[4].1["body"]
            .as_str()
            .unwrap()
            .contains("outcome=stopped")
    );
}

#[tokio::test]
async fn failed_completion_after_a_retrying_check_answers_nobody() {
    let request = mention_request();
    let (result, observed, _) = retried(
        &request,
        golem_runner::PROVIDER_UNAVAILABLE,
        vec![],
        Err("queue server error"),
    )
    .await;
    assert_eq!(result, Err("queue server error"));
    assert_eq!(observed.len(), 1, "only the retrying check");
}

/// Filtered streams of runs out of time while the provider failed, with the failure each names.
fn deadline_streams() -> [(&'static str, &'static [u8], &'static str); 7] {
    [
        // Codex 0.179 still reconnecting at the deadline.
        (
            "codex",
            b"{\"type\":\"thread.started\"}\n{\"type\":\"turn.started\"}\n{\"type\":\"error\",\"failure\":\"transient\"}\n",
            golem_runner::PROVIDER_UNAVAILABLE,
        ),
        // Final failure records as the budget ran out.
        (
            "codex",
            b"{\"type\":\"thread.started\"}\n{\"type\":\"turn.started\"}\n{\"type\":\"turn.failed\",\"failure\":\"transient\"}\n",
            golem_runner::PROVIDER_UNAVAILABLE,
        ),
        (
            "claude",
            b"{\"type\":\"result\",\"subtype\":\"success\",\"is_error\":true,\"result\":\"\",\"failure\":\"transient\",\"modelUsage\":{\"claude-observed\":{}}}\n",
            golem_runner::PROVIDER_UNAVAILABLE,
        ),
        (
            "pi",
            b"{\"type\":\"message_end\",\"message\":{\"role\":\"assistant\",\"model\":\"pi-observed\",\"stopReason\":\"error\",\"content\":[]},\"failure\":\"transient\"}\n{\"type\":\"agent_settled\",\"aborted\":false}\n",
            golem_runner::PROVIDER_UNAVAILABLE,
        ),
        (
            "codex",
            b"{\"type\":\"thread.started\"}\n{\"type\":\"turn.started\"}\n{\"type\":\"turn.failed\",\"failure\":\"quota\"}\n",
            golem_runner::USAGE_LIMIT,
        ),
        // Claude's final result named the usage limit and its structured reset.
        (
            "claude",
            b"{\"type\":\"result\",\"subtype\":\"success\",\"is_error\":true,\"result\":\"\",\"failure\":\"quota\",\"resume_at\":1900000000,\"modelUsage\":{\"claude-observed\":{}}}\n",
            golem_runner::USAGE_LIMIT,
        ),
        (
            "codex",
            b"{\"type\":\"thread.started\"}\n{\"type\":\"turn.started\"}\n{\"type\":\"turn.failed\",\"failure\":\"auth\"}\n",
            golem_runner::SIGN_IN_REJECTED,
        ),
    ]
}

#[test]
fn out_of_time_provider_failures_end_in_failure_only_without_candidate_changes() {
    let workspace = tempfile::tempdir().unwrap();
    let file = workspace.path().join("file.txt");
    std::fs::write(&file, "original").unwrap();
    let before = golem_runner::changes::scan(workspace.path()).unwrap();
    let guard = OutputGuard::default();
    let now = 1_899_990_000;
    let request = mention_request();
    let (github, _) = server(vec![]);
    let context = RunContext {
        github: &github,
        request: &request,
        private_key: "unused",
        run_id: "99",
        attempt: "1",
    };
    for (harness, bytes, failure) in deadline_streams() {
        // Nothing could publish: the run ends in its failure, which the coordinator retries or
        // pauses the seat for; a sign-in failure is never retried and blocks as usual.
        let execution = sandbox::Execution::from_stream(harness, bytes, true);
        assert_eq!(
            context.agent_output(execution, workspace.path(), &before, &guard),
            Err(failure),
            "{harness}"
        );
        let expected = match failure {
            golem_runner::USAGE_LIMIT => Some(match request.resume_at.get() {
                Some(at) => json!({"class":"quota", "resume_at": at}),
                None => json!({"class":"quota"}),
            }),
            golem_runner::PROVIDER_UNAVAILABLE => Some(json!({"class":"transient"})),
            _ => None,
        };
        assert_eq!(
            retry_request(failure, request.resume_at.get(), now),
            expected,
            "{harness}: {failure}"
        );
        // Partial work takes the incomplete path, without retry or seat pause.
        std::fs::write(&file, "partial work").unwrap();
        let execution = sandbox::Execution::from_stream(harness, bytes, true);
        let output = context
            .agent_output(execution, workspace.path(), &before, &guard)
            .unwrap();
        assert_eq!(
            (output.text.as_str(), output.disposition),
            ("Budget exhausted before a final answer was observed.", None),
            "{harness}: {failure}"
        );
        std::fs::write(&file, "original").unwrap();
    }
    // The Claude quota stop keeps its structured reset for the seat pause.
    let execution = sandbox::Execution::from_stream("claude", deadline_streams()[5].1, true);
    assert_eq!(
        context.agent_output(execution, workspace.path(), &before, &guard),
        Err(golem_runner::USAGE_LIMIT)
    );
    assert_eq!(request.resume_at.get(), Some(1_900_000_000));
    // A plain timeout stays incomplete, changes or not.
    let plain = b"{\"type\":\"thread.started\"}\n{\"type\":\"turn.started\"}\n";
    let execution = sandbox::Execution::from_stream("codex", plain, true);
    assert!(
        context
            .agent_output(execution, workspace.path(), &before, &guard)
            .is_ok()
    );
    // Without an observed model there is no incomplete result, and no deadline stop either.
    let mut stream = golem_runner::HarnessStream::new("claude");
    stream.feed(b"{\"type\":\"result\",\"subtype\":\"success\",\"is_error\":true,\"result\":\"\",\"failure\":\"quota\",\"resume_at\":1900000000,\"modelUsage\":{\"bad model\":{}}}\n");
    assert_eq!(
        stream.finish_with_provider(None, true, &guard),
        (
            Err("invalid observed model"),
            golem_runner::ProviderStop::default()
        )
    );
}

#[tokio::test]
async fn out_of_time_provider_failures_with_changes_publish_incomplete() {
    for (harness, bytes, failure) in deadline_streams() {
        let mut request = mention_request();
        if harness == "codex" {
            request.provider = "openai-codex".into();
            request.harness = "codex".into();
        }
        let guard = OutputGuard::default();
        let mut stream = golem_runner::HarnessStream::new(harness);
        stream.feed(bytes);
        let (output, stop) = stream.finish_with_provider(None, true, &guard);
        assert_eq!(stop.at_deadline, Some(failure));
        let (github, observed) = server(vec![
            (200, json!({"default_branch":"trunk"})),
            (404, json!({})),
            (200, json!([])),
            (200, json!({"tree":{"sha":"b".repeat(40)}})),
            (201, json!({"sha":"c".repeat(40)})),
            (201, json!({"sha":"d".repeat(40)})),
            (201, json!({"sha":"e".repeat(40)})),
            (404, json!({})),
            (201, json!({})),
            (
                201,
                json!({"number":43,"base":{"repo":{"id":request.repository_id,"full_name":request.repository}}}),
            ),
            (201, json!({})),
            (200, json!({})),
        ]);
        let context = RunContext {
            github: &github,
            request: &request,
            private_key: "unused",
            run_id: "99",
            attempt: "1",
        };
        // An `Ok` result never reaches `retry_request`: no retry and no seat pause.
        context
            .publish_writable(
                "test-write-token",
                Ok(WritableResult {
                    base_sha: request.head_sha.clone(),
                    changes: Ok(vec![golem_runner::changes::Change {
                        path: "file.txt".into(),
                        file: Some(golem_runner::changes::FileState {
                            bytes: b"partial change".to_vec(),
                            executable: false,
                            link: false,
                        }),
                    }]),
                    output: output.unwrap(),
                    timed_out: true,
                }),
                &guard,
                &mut None,
            )
            .await
            .unwrap()
            .unwrap();
        let observed = observed.join().unwrap().unwrap();
        assert_eq!(observed[6].1["message"], "golem/hello: incomplete run");
        assert!(
            observed[10].1["body"]
                .as_str()
                .unwrap()
                .contains("Run incomplete"),
            "{failure}"
        );
        assert_eq!(observed[11].1["conclusion"], "neutral");
        assert!(
            observed[11].1["output"]["summary"]
                .as_str()
                .unwrap()
                .contains("outcome: incomplete")
        );
    }
}

#[tokio::test]
async fn blocked_label_failure_does_not_suppress_human_reply_or_check() {
    let mut request = request();
    request.version = 2;
    request.trigger = Some("mention".into());
    let pull = json!({"number":1, "body":format!("<!-- isp-golem-xiv repository={} golem={} -->", request.repository_id, request.golem), "user":{"login":"isp-golem-xiv[bot]"}, "head":{"ref":request.branch_name(), "repo":{"id":request.repository_id}}});
    for reply_status in [201, 503] {
        let (github, observed) = server(vec![
            (200, json!([pull])),
            (503, json!({})),
            (reply_status, json!({})),
            (200, json!({})),
        ]);
        let context = RunContext {
            github: &github,
            request: &request,
            private_key: "unused",
            run_id: "99",
            attempt: "1",
        };
        assert_eq!(
            context
                .report_blocked(
                    "token",
                    "verification failed",
                    None,
                    "model",
                    &OutputGuard::default(),
                    &mut None
                )
                .await,
            Err("GitHub rejected request")
        );
        let observed = observed.join().unwrap().unwrap();
        assert!(observed[1].0.contains("/labels/blocked "));
        assert!(observed[2].0.contains("/issues/7/comments "));
        assert_eq!(observed[3].1["conclusion"], "failure");
    }
}

#[tokio::test]
async fn typed_report_requires_confirmed_target_reply_and_check_for_session_excerpt() {
    for (reply_status, check_status) in [(201, 200), (503, 200), (201, 503)] {
        let mut responses = vec![(reply_status, json!({})), (check_status, json!({}))];
        if check_status == 503 {
            responses.extend([(503, json!({})), (503, json!({}))]);
        }
        let (github, observed) = server(responses);
        let mut request = request();
        request.version = 2;
        request.trigger = Some("mention".into());
        let context = RunContext {
            github: &github,
            request: &request,
            private_key: "unused",
            run_id: "99",
            attempt: "1",
        };
        let report = "The fixture passed its verification.";
        let mut approved_reply = None;
        let result = context
            .publish_writable(
                "publication-token",
                Ok(WritableResult {
                    base_sha: request.head_sha.clone(),
                    changes: Ok(vec![]),
                    output: AgentOutput {
                        text: report.into(),
                        model: "fixture-model".into(),
                        disposition: Some(golem_runner::AgentDisposition::Completed),
                        commit_message: None,
                    },
                    timed_out: false,
                }),
                &OutputGuard::default(),
                &mut approved_reply,
            )
            .await;
        let observed = observed.join().unwrap().unwrap();
        assert!(observed[0].0.contains("/issues/7/comments "));
        assert!(observed[0].1["body"].as_str().unwrap().contains(report));
        if reply_status == 201 && check_status == 200 {
            assert_eq!(result, Ok(Ok(())));
            assert_eq!(
                json!(approved_reply),
                json!({"kind":"report","text":report,"truncated":false})
            );
        } else {
            assert!(result.is_err());
            assert!(approved_reply.is_none());
        }
    }
}

#[tokio::test]
async fn non_issue_event_comment_has_no_issue_feedback_destination() {
    let mut request = request();
    request.version = 2;
    request.trigger = Some("event".into());
    request.issue_number = None;
    assert!(request.comment_id.is_some());
    let (github, observed) = server(vec![]);
    assert!(!github.feedback_eligible(&request, "token").await.unwrap());
    assert_eq!(
        observed.join().unwrap().unwrap(),
        Vec::<ObservedRequest>::new()
    );
}

fn event_comment() -> Value {
    json!({"id":9, "user":{"id":10,"login":"member","type":"User"},
        "issue_url":"https://api.github.com/repos/isp-insoft-gmbh/isp-golem-xiv-test-example/issues/7"})
}

fn event_feedback_result(request: &DispatchV1, blocked: bool) -> WritableResult {
    WritableResult {
        base_sha: request.head_sha.clone(),
        changes: Ok(vec![]),
        output: AgentOutput {
            text: "No changes needed.".into(),
            model: "observed-model".into(),
            disposition: Some(if blocked {
                golem_runner::AgentDisposition::Blocked
            } else {
                golem_runner::AgentDisposition::Completed
            }),
            commit_message: None,
        },
        timed_out: false,
    }
}

fn assert_feedback_excerpt(reply: Option<&session::ApprovedReply>, feedback: bool, blocked: bool) {
    let kind = if blocked { "blocked" } else { "report" };
    let expected = if feedback {
        json!({"kind": kind, "text": "No changes needed.", "truncated": false})
    } else {
        Value::Null
    };
    assert_eq!(json!(reply), expected);
}

#[tokio::test]
async fn event_comment_feedback_respects_actor_type_context_and_payer_without_expanding_human() {
    for (trigger, actor_type, has_comment, payer, blocked) in [
        ("event", "User", true, "member", false),
        ("event", "User", true, "owner", false),
        ("event", "Bot", true, "owner", false),
        ("event", "User", false, "member", false),
        ("schedule", "User", false, "owner", false),
        ("event", "User", true, "owner", true),
        ("event", "Bot", true, "owner", true),
    ] {
        let mut request = request();
        request.version = 2;
        request.trigger = Some(trigger.into());
        request.seat_login = payer.into();
        request.owner = Some("owner".into());
        if !has_comment {
            request.comment_id = None;
        }
        if trigger == "schedule" {
            request.actor_id = None;
            request.actor_login = None;
            request.issue_number = None;
        }
        assert!(!request.human());
        let feedback = trigger == "event" && has_comment && actor_type == "User";
        let mut responses = Vec::new();
        if has_comment {
            let mut comment = event_comment();
            comment["user"]["type"] = json!(actor_type);
            responses.push((200, comment));
        }
        if blocked {
            responses.push((200, json!([])));
        }
        if feedback {
            responses.push((201, json!({})));
        }
        responses.push((200, json!({})));
        let count = responses.len();
        let (github, observed) = server(responses);
        let mut approved_reply = None;
        let context = RunContext {
            github: &github,
            request: &request,
            private_key: "unused",
            run_id: "99",
            attempt: "1",
        };
        let result = context
            .publish_writable(
                "token",
                Ok(event_feedback_result(&request, blocked)),
                &OutputGuard::default(),
                &mut approved_reply,
            )
            .await;
        assert_feedback_excerpt(approved_reply.as_ref(), feedback, blocked);
        assert_eq!(
            result,
            if blocked {
                Ok(Err("agent reported task blocked"))
            } else {
                Ok(Ok(()))
            }
        );
        let observed = observed.join().unwrap().unwrap();
        assert_eq!(observed.len(), count);
        assert_eq!(
            observed
                .iter()
                .filter(|(line, _)| line.starts_with("POST ") && line.contains("/comments "))
                .count(),
            usize::from(feedback)
        );
        assert!(observed.iter().all(|(line, _)| !line.contains("/git/")));
        let check = &observed.last().unwrap().1;
        let outcome = if blocked {
            "blocked"
        } else if feedback {
            "replied"
        } else {
            "no_change"
        };
        let summary = check["output"]["summary"].as_str().unwrap();
        assert!(summary.contains(&format!("outcome: {outcome}")));
        assert!(summary.contains(&format!("seat: {payer}/anthropic")));
        assert!(summary.contains("model: observed-model"));
        if !feedback && !blocked {
            assert!(summary.contains("reason: No changes needed."));
        }
    }
}

#[tokio::test]
async fn uncertain_or_mismatched_event_feedback_fails_closed_but_blocked_checks_are_attempted() {
    let mut failures = vec![(503, json!({})), (403, json!({}))];
    for pointer in ["/id", "/user/id", "/user/login", "/issue_url", "/user/type"] {
        let mut comment = event_comment();
        *comment.pointer_mut(pointer).unwrap() = if pointer == "/user/login" {
            json!("")
        } else {
            json!("mismatch")
        };
        failures.push((200, comment));
    }
    for blocked in [false, true] {
        for failure in &failures {
            let mut request = request();
            request.version = 2;
            request.trigger = Some("event".into());
            let mut responses = vec![failure.clone()];
            if !blocked {
                responses.push(failure.clone());
            }
            responses.extend([(200, json!([])), (200, json!({}))]);
            let (github, observed) = server(responses);
            let context = RunContext {
                github: &github,
                request: &request,
                private_key: "unused",
                run_id: "99",
                attempt: "1",
            };
            let result = if blocked {
                context
                    .publish_writable(
                        "token",
                        Err("execution failed"),
                        &OutputGuard::default(),
                        &mut None,
                    )
                    .await
            } else {
                context
                    .publish_writable(
                        "token",
                        Ok(WritableResult {
                            base_sha: request.head_sha.clone(),
                            changes: Ok(vec![]),
                            output: AgentOutput {
                                text: "answer".into(),
                                model: "observed-model".into(),
                                disposition: Some(golem_runner::AgentDisposition::Completed),
                                commit_message: None,
                            },
                            timed_out: false,
                        }),
                        &OutputGuard::default(),
                        &mut None,
                    )
                    .await
            };
            // Outer failure prevents queue completion, preserving coordinator ownership.
            assert!(result.is_err());
            let observed = observed.join().unwrap().unwrap();
            assert_eq!(observed.len(), if blocked { 3 } else { 4 });
            assert!(observed.iter().all(|(line, _)| !line.starts_with("POST ")));
            let last = observed.last().unwrap();
            assert!(last.0.starts_with("PATCH ") && last.0.contains("/check-runs/55 "));
            assert_eq!(last.1["conclusion"], "failure");
            let summary = last.1["output"]["summary"].as_str().unwrap();
            assert!(summary.contains("outcome: blocked"));
            if !blocked {
                assert!(summary.contains("model: observed-model"));
            }
        }
    }
}

#[tokio::test]
async fn event_comment_fetch_failure_after_initial_validation_reports_without_queue_completion() {
    use base64::Engine as _;
    let mut request = request();
    request.version = 2;
    request.trigger = Some("event".into());
    request.owner = Some("member".into());
    let responses = vec![
        (
            200,
            json!({"id":123,"full_name":request.repository,"topics":["isp-golem-xiv-test"]}),
        ),
        (204, Value::Null),
        (200, event_comment()),
        (
            200,
            json!({"head_sha":request.head_sha,"name":"golem/hello","app":{"id":golem_runner::APP_ID}}),
        ),
        (
            200,
            json!({"type":"file","encoding":"base64","content":base64::engine::general_purpose::STANDARD.encode("---\nowner: member\ntriggers: [issue_comment.created]\ntimeout: 1m\n---\nAnswer comment\n")}),
        ),
        (503, json!({})),
        (503, json!({})),
        (200, json!([])),
        (200, json!({})),
    ];
    let (github, observed) = server(responses);
    github
        .validate_target(&request, "read-token")
        .await
        .unwrap();
    let context = RunContext {
        github: &github,
        request: &request,
        private_key: "unused",
        run_id: "99",
        attempt: "1",
    };
    let mut completion_reached = false;
    // Unit boundary: no Docker or real coordinator; mirror run_writable's
    // fail-fast publication callback through its production destruction guard.
    let result = after_destruction(
        std::future::ready(Ok(WritableResult {
            base_sha: request.head_sha.clone(),
            changes: Ok(vec![]),
            output: AgentOutput {
                text: "answer".into(),
                model: "observed-model".into(),
                disposition: Some(golem_runner::AgentDisposition::Completed),
                commit_message: None,
            },
            timed_out: false,
        })),
        async |result| {
            let _terminal = context
                .publish_writable(
                    "publication-token",
                    Ok(result),
                    &OutputGuard::default(),
                    &mut None,
                )
                .await?;
            completion_reached = true;
            Ok(())
        },
    )
    .await;
    assert!(result.is_err());
    assert!(!completion_reached);
    let observed = observed.join().unwrap().unwrap();
    assert_eq!(observed.len(), 9);
    assert!(observed.iter().all(|(line, _)| !line.starts_with("POST ")
        && !line.contains("/git/")
        && !line.contains("/complete")));
    assert!(observed[5].0.contains("/issues/comments/9 "));
    assert!(observed[6].0.contains("/issues/comments/9 "));
    assert!(observed[8].0.starts_with("PATCH ") && observed[8].0.contains("/check-runs/55 "));
    let summary = observed[8].1["output"]["summary"].as_str().unwrap();
    assert!(summary.contains("outcome: blocked") && summary.contains("model: observed-model"));
}

#[tokio::test]
async fn deleted_and_other_author_edited_comments_preserve_event_execution_without_feedback() {
    use base64::Engine as _;
    let mut other_author = event_comment();
    other_author["user"]["id"] = json!(11);
    other_author["user"]["login"] = json!("original-author");
    for (action, destination) in [
        ("deleted", (404, json!({}))),
        ("edited", (200, other_author)),
    ] {
        for payer in ["member", "owner"] {
            let mut request = request();
            request.version = 2;
            request.trigger = Some("event".into());
            request.instructions = format!("GitHub event: issue_comment.{action}");
            request.owner = Some("owner".into());
            request.seat_login = payer.into();
            let mut responses = vec![
                (
                    200,
                    json!({"id":123,"full_name":request.repository,"topics":["isp-golem-xiv-test"]}),
                ),
                (204, Value::Null),
            ];
            if payer == "owner" {
                responses.push((204, Value::Null));
            }
            responses.extend([
                destination.clone(),
                (200, json!({"head_sha":request.head_sha,"name":"golem/hello","app":{"id":golem_runner::APP_ID}})),
                (200, json!({"type":"file","encoding":"base64","content":base64::engine::general_purpose::STANDARD.encode("---\nowner: owner\ntriggers: [issue_comment]\ntimeout: 1m\n---\nProcess comment event\n")})),
                destination.clone(),
                (200, json!({})),
            ]);
            let count = responses.len();
            let (github, observed) = server(responses);
            // Admission validation succeeds: absence of an answer destination is
            // not denial of otherwise authorized event execution.
            github
                .validate_target(&request, "read-token")
                .await
                .unwrap();
            let context = RunContext {
                github: &github,
                request: &request,
                private_key: "unused",
                run_id: "99",
                attempt: "1",
            };
            let published = context
                .publish_writable(
                    "publication-token",
                    Ok(WritableResult {
                        base_sha: request.head_sha.clone(),
                        changes: Ok(vec![]),
                        output: AgentOutput {
                            text: "Event processed without code changes.".into(),
                            model: "observed-model".into(),
                            disposition: Some(golem_runner::AgentDisposition::Completed),
                            commit_message: None,
                        },
                        timed_out: false,
                    }),
                    &OutputGuard::default(),
                    &mut None,
                )
                .await;
            assert_eq!(published, Ok(Ok(())));
            assert!(!request.human());
            let observed = observed.join().unwrap().unwrap();
            assert_eq!(observed.len(), count);
            assert!(observed.iter().all(|(line, _)| !line.starts_with("POST ")));
            let summary = observed.last().unwrap().1["output"]["summary"]
                .as_str()
                .unwrap();
            assert!(
                summary.contains("outcome: no_change") && summary.contains("model: observed-model")
            );
        }
    }
}

#[tokio::test]
async fn event_comment_owner_fallback_validates_actor_membership_separately() {
    use base64::Engine as _;
    for payer in ["member", "owner"] {
        for member_status in [204, 503] {
            if payer == "member" && member_status != 204 {
                continue;
            }
            let mut request = request();
            request.version = 2;
            request.trigger = Some("event".into());
            request.seat_login = payer.into();
            request.owner = Some("owner".into());
            let mut responses = vec![
                (
                    200,
                    json!({"id":123,"full_name":request.repository,"topics":["isp-golem-xiv-test"]}),
                ),
                (204, Value::Null),
            ];
            if payer != "member" {
                responses.push((member_status, Value::Null));
            }
            if member_status == 204 {
                responses.extend([
                    (200, event_comment()),
                    (200, json!({"head_sha":request.head_sha,"name":"golem/hello","app":{"id":golem_runner::APP_ID}})),
                    (200, json!({"type":"file","encoding":"base64","content":base64::engine::general_purpose::STANDARD.encode("---\nowner: owner\ntriggers: [issue_comment.created]\ntimeout: 1m\n---\nAnswer comment\n")})),
                ]);
            }
            let (github, observed) = server(responses);
            assert_eq!(
                github.validate_target(&request, "token").await.is_ok(),
                member_status == 204
            );
            let observed = observed.join().unwrap().unwrap();
            assert!(observed[1].0.contains(&format!("/members/{payer} ")));
            if payer != "member" {
                assert!(observed[2].0.contains("/members/member "));
            }
            assert!(!request.human());
        }
    }
}

fn server(
    responses: Vec<(u16, Value)>,
) -> (
    github::Github,
    thread::JoinHandle<std::io::Result<Vec<ObservedRequest>>>,
) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    listener.set_nonblocking(true).unwrap();
    let handle = thread::spawn(move || {
        let mut observed = Vec::new();
        for (status, body) in responses {
            let deadline = Instant::now() + Duration::from_secs(5);
            let mut stream = loop {
                match listener.accept() {
                    Ok((stream, _)) => break stream,
                    Err(error)
                        if error.kind() == std::io::ErrorKind::WouldBlock
                            && Instant::now() < deadline =>
                    {
                        thread::sleep(Duration::from_millis(2));
                    }
                    Err(error) => return Err(error),
                }
                if Instant::now() >= deadline {
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::TimedOut,
                        "expected request was not received",
                    ));
                }
            };
            stream.set_nonblocking(false).unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(2)))
                .unwrap();
            let mut bytes = Vec::new();
            let headers_end = loop {
                let mut chunk = [0_u8; 2048];
                let size = stream.read(&mut chunk)?;
                if size == 0 || bytes.len() + size > 65_536 {
                    return Err(std::io::Error::other("invalid test request"));
                }
                bytes.extend_from_slice(&chunk[..size]);
                if let Some(offset) = bytes.windows(4).position(|window| window == b"\r\n\r\n") {
                    break offset + 4;
                }
            };
            let headers = String::from_utf8(bytes[..headers_end].to_vec()).unwrap();
            let content_length: usize = headers
                .lines()
                .find_map(|line| {
                    line.to_ascii_lowercase()
                        .strip_prefix("content-length:")
                        .map(str::trim)
                        .map(str::to_owned)
                })
                .unwrap_or_default()
                .parse()
                .unwrap_or(0);
            while bytes.len() < headers_end + content_length {
                let mut chunk = [0_u8; 2048];
                let size = stream.read(&mut chunk)?;
                if size == 0 || bytes.len() + size > 65_536 {
                    return Err(std::io::Error::other("invalid test body"));
                }
                bytes.extend_from_slice(&chunk[..size]);
            }
            let payload = if content_length == 0 {
                Value::Null
            } else {
                serde_json::from_slice(&bytes[headers_end..headers_end + content_length]).unwrap()
            };
            observed.push((headers.lines().next().unwrap().to_owned(), payload));
            let body = if status == 204 {
                String::new()
            } else {
                body.to_string()
            };
            write!(
                stream,
                "HTTP/1.1 {status} Test\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            )?;
        }
        Ok::<_, std::io::Error>(observed)
    });
    (
        github::Github::for_test(format!("http://{address}")).unwrap(),
        handle,
    )
}

pub(super) fn request() -> DispatchV1 {
    let repository = "isp-insoft-gmbh/isp-golem-xiv-test-example";
    DispatchV1::parse(
        &json!({
            "version": 1, "delivery_id": "12345678-1234-1234-1234-123456789abc",
            "repository_id": 123, "repository": repository, "head_sha": "a".repeat(40),
            "golem": "hello", "issue_number": 7, "comment_id": 9, "actor_id": 10,
            "actor_login": "member", "seat_login": "member", "provider": "anthropic",
            "harness": "claude", "model": null, "timeout_seconds": 60,
            "instructions": "report findings", "check_run_id": 55
        })
        .to_string(),
        repository,
        "hello",
    )
    .unwrap()
}

#[test]
fn verifier_preserves_inputs_and_excludes_disposable_outputs() {
    let workspace = tempfile::tempdir().unwrap();
    let path = workspace.path().join("file");
    std::fs::write(&path, "original").unwrap();
    let before = golem_runner::changes::scan(workspace.path()).unwrap();
    std::fs::write(&path, "agent change").unwrap();
    let after_agent = golem_runner::changes::scan(workspace.path()).unwrap();
    let guard = OutputGuard::default();
    let changes = verified_changes(workspace.path(), &before, &after_agent, &guard).unwrap();
    assert_eq!(changes.len(), 1);
    assert_eq!(changes[0].file.as_ref().unwrap().bytes, b"agent change");
    for mutation in ["verifier change", "original"] {
        std::fs::write(&path, mutation).unwrap();
        assert_eq!(
            verified_changes(workspace.path(), &before, &after_agent, &guard),
            Err("verification mutated workspace; publication blocked")
        );
    }
    std::fs::write(&path, "agent change").unwrap();
    std::fs::write(workspace.path().join("new-verifier-file"), "generated").unwrap();
    let published = verified_changes(workspace.path(), &before, &after_agent, &guard).unwrap();
    assert_eq!(published, changes);
    std::fs::write(workspace.path().join(".mcp.json"), "{}").unwrap();
    assert!(verified_changes(workspace.path(), &before, &after_agent, &guard).is_err());
    std::fs::remove_file(workspace.path().join(".mcp.json")).unwrap();
    std::fs::remove_file(&path).unwrap();
    assert!(verified_changes(workspace.path(), &before, &after_agent, &guard).is_err());
}

#[test]
fn verifier_large_outputs_stay_disposable_and_credential_checked() {
    let workspace = tempfile::tempdir().unwrap();
    let source = workspace.path().join("source.txt");
    std::fs::write(&source, b"original").unwrap();
    let before = golem_runner::changes::scan(workspace.path()).unwrap();
    std::fs::write(&source, b"agent change").unwrap();
    let after_agent = golem_runner::changes::scan_workspace(workspace.path(), &before).unwrap();
    let guard = OutputGuard::default();
    let expected = golem_runner::changes::diff(&before, &after_agent, &guard).unwrap();
    // Verifier-generated output exceeds both old caps, never the frozen publication.
    let output = workspace.path().join("generated.jar");
    std::fs::File::create(&output)
        .unwrap()
        .set_len(5 * 1024 * 1024)
        .unwrap();
    for index in 0..15 {
        std::fs::File::create(workspace.path().join(format!("generated-{index}.jar")))
            .unwrap()
            .set_len(4 * 1024 * 1024)
            .unwrap();
    }
    assert_eq!(
        verified_changes(workspace.path(), &before, &after_agent, &guard).unwrap(),
        expected
    );
    let secret = "verifier-generated-credential-sentinel";
    let mut guard = OutputGuard::default();
    guard.add(secret);
    // A credential beyond the old per-file boundary must still block publication.
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .open(output)
        .unwrap();
    std::io::Seek::seek(&mut file, std::io::SeekFrom::Start(4 * 1024 * 1024 + 1)).unwrap();
    let encoded: Vec<u8> = secret.encode_utf16().flat_map(u16::to_le_bytes).collect();
    file.write_all(&encoded).unwrap();
    drop(file);
    assert!(verified_changes(workspace.path(), &before, &after_agent, &guard).is_err());
}

#[test]
fn agent_build_outputs_ignored_by_the_snapshot_never_block_or_publish() {
    let workspace = tempfile::tempdir().unwrap();
    let root = workspace.path();
    std::fs::write(root.join(".gitignore"), "output/\n").unwrap();
    std::fs::write(root.join("source.txt"), b"original").unwrap();
    let before = golem_runner::changes::scan(root).unwrap();
    let guard = OutputGuard::default();
    // The agent edits source and runs the target build: outputs exceed both source caps.
    std::fs::write(root.join("source.txt"), b"agent change").unwrap();
    std::fs::create_dir_all(root.join("output/deps")).unwrap();
    for index in 0..14 {
        std::fs::File::create(root.join(format!("output/deps/{index}.jar")))
            .unwrap()
            .set_len(5 * 1024 * 1024)
            .unwrap();
    }
    let after_agent = agent_workspace(root, &before, &guard).unwrap();
    let expected = golem_runner::changes::diff(
        &before,
        &golem_runner::changes::publishable(&before, &after_agent).unwrap(),
        &guard,
    )
    .unwrap();
    assert_eq!(
        expected.iter().map(|c| c.path.as_str()).collect::<Vec<_>>(),
        ["source.txt"]
    );
    // The verifier rebuilds and rewrites ignored outputs; only published bytes are frozen.
    std::fs::write(root.join("output/deps/0.jar"), b"rebuilt").unwrap();
    assert_eq!(
        verified_changes(root, &before, &after_agent, &guard).unwrap(),
        expected
    );
    // Not ignored: an oversized new file still blocks before any copy or publication.
    std::fs::File::create(root.join("large.bin"))
        .unwrap()
        .set_len(5 * 1024 * 1024)
        .unwrap();
    assert_eq!(
        agent_workspace(root, &before, &guard),
        Err("publication file limit exceeded")
    );
    std::fs::remove_file(root.join("large.bin")).unwrap();
    // Ignored output is never mounted into verification or sent to publication.
    std::fs::File::create(root.join("output/oversized.jar"))
        .unwrap()
        .set_len(64 * 1024 * 1024 + 1)
        .unwrap();
    let mut guard = OutputGuard::default();
    guard.add("agent-output-credential-sentinel");
    std::fs::write(
        root.join("output/log.txt"),
        "agent-output-credential-sentinel",
    )
    .unwrap();
    let candidate = agent_workspace(root, &before, &guard).unwrap();
    assert_eq!(candidate, after_agent);
    snapshot::rebuild(root, &candidate).unwrap();
    assert!(!root.join("output").exists());
    assert_eq!(golem_runner::changes::scan(root).unwrap(), candidate);
    // An ignored directory can still contain tracked input. Rebuild must
    // preserve that input without bringing its neighbouring cache along.
    std::fs::create_dir(root.join("output")).unwrap();
    std::fs::write(root.join("output/tracked"), "baseline").unwrap();
    let tracked = golem_runner::changes::scan(root).unwrap();
    std::fs::write(root.join("output/tracked"), "modified").unwrap();
    std::fs::write(root.join("output/cache"), "stale").unwrap();
    let rebuilt = agent_workspace(root, &tracked, &guard).unwrap();
    snapshot::rebuild(root, &rebuilt).unwrap();
    assert_eq!(
        std::fs::read(root.join("output/tracked")).unwrap(),
        b"modified"
    );
    assert!(!root.join("output/cache").exists());
    std::fs::write(root.join("source.txt"), "agent-output-credential-sentinel").unwrap();
    assert!(agent_workspace(root, &before, &guard).is_err());
}

#[test]
fn writable_prompt_uses_pinned_definition_and_house_rules_not_continuation_config() {
    let workspace = tempfile::tempdir().unwrap();
    let configuration = tempfile::tempdir().unwrap();
    for root in [workspace.path(), configuration.path()] {
        std::fs::create_dir(root.join(".golems")).unwrap();
    }
    std::fs::write(
        workspace.path().join(".golems/hello.md"),
        "stale branch task",
    )
    .unwrap();
    std::fs::write(
        workspace.path().join(".golems/_golems.md"),
        "stale branch rules",
    )
    .unwrap();
    std::fs::write(
        configuration.path().join(".golems/hello.md"),
        "---\n---\nPinned task sentinel",
    )
    .unwrap();
    std::fs::write(
        configuration.path().join(".golems/_golems.md"),
        "Pinned rules sentinel",
    )
    .unwrap();
    std::fs::write(
        workspace.path().join("CLAUDE.md"),
        "Continuation instructions sentinel",
    )
    .unwrap();
    std::fs::write(
        workspace.path().join("AGENTS.md"),
        "Agents instructions sentinel",
    )
    .unwrap();
    let mut request = request();
    request.version = 2;
    request.instructions = "Append instructed nonce nonce-123 to result.txt and commit.".into();
    let base_sha = "b".repeat(40);
    let prompt =
        snapshot::writable_prompt(workspace.path(), configuration.path(), &request, &base_sha)
            .unwrap();
    for required in [
        "Pinned task sentinel",
        "Pinned rules sentinel",
        "writable repository snapshot",
        "never modify .golems/, workflows, or harness configuration (CLAUDE.md, AGENTS.md, .claude/, .codex/, .pi/, .agents/, .mcp.json)",
        "<trigger-instructions>\nAppend instructed nonce nonce-123 to result.txt and commit.\n</trigger-instructions>",
        base_sha.as_str(),
    ] {
        assert!(prompt.contains(required), "missing {required}");
    }
    for forbidden in [
        "stale branch task",
        "stale branch rules",
        "Slice 1 permits replies only",
        "read-only repository snapshot",
        // The harness loads repository instructions natively.
        "Continuation instructions sentinel",
        "Agents instructions sentinel",
        "nested CLAUDE.md",
        "golem_report",
    ] {
        assert!(!prompt.contains(forbidden), "unexpected {forbidden}");
    }
    request.harness = "pi".into();
    let pi = snapshot::writable_prompt(workspace.path(), configuration.path(), &request, &base_sha)
        .unwrap();
    assert!(
        pi.contains("Finish by calling golem_report exactly once, as your last action"),
        "Pi's report instruction travels in the prompt, so project system prompts keep loading"
    );
    assert!(pi.contains("Pinned task sentinel") && !pi.contains("Agents instructions sentinel"));
}

#[tokio::test]
async fn target_accepts_installed_organization_repository_without_rollout_topic() {
    use base64::Engine as _;
    let mut request = request();
    request.repository = "isp-insoft-gmbh/ordinary-repository".into();
    request.version = 2;
    request.trigger = Some("mention".into());
    request.branch = Some("golems/hello".into());
    let (github, observed) = server(vec![
        (
            200,
            json!({"id":123,"full_name":request.repository,"topics":[]}),
        ),
        (204, Value::Null),
        (
            200,
            json!({"user":{"id":10,"login":"member"},"issue_url":format!("https://api.github.com/repos/{}/issues/7",request.repository)}),
        ),
        (
            200,
            json!({"head_sha":request.head_sha,"name":"golem/hello","app":{"id":golem_runner::APP_ID}}),
        ),
        (
            200,
            json!({"type":"file","encoding":"base64","content":base64::engine::general_purpose::STANDARD.encode("---\ntimeout: 1m\n---\nRead task.\n")}),
        ),
    ]);
    github
        .validate_target(&request, "test-read-token")
        .await
        .unwrap();
    assert_eq!(observed.join().unwrap().unwrap().len(), 5);
}

#[tokio::test]
async fn target_rejects_mismatched_repository_identity_without_followup_reads() {
    let request = request();
    for repository in [
        json!({"id":999,"full_name":request.repository,"topics":[]}),
        json!({"id":123,"full_name":"isp-insoft-gmbh/different-repository","topics":[]}),
    ] {
        let (github, observed) = server(vec![(200, repository)]);
        assert_eq!(
            github.validate_target(&request, "test-read-token").await,
            Err("target identity mismatch")
        );
        assert_eq!(observed.join().unwrap().unwrap().len(), 1);
    }
}

#[tokio::test]
async fn failed_snapshot_after_validated_target_completes_check_and_answers_requester() {
    let request = request();
    let (github, observed) = server(vec![
        (
            200,
            json!({"id":123, "full_name":request.repository, "topics":["isp-golem-xiv-test"]}),
        ),
        (204, Value::Null),
        (
            200,
            json!({"user":{"id":10,"login":"member"}, "issue_url":"https://api.github.com/repos/isp-insoft-gmbh/isp-golem-xiv-test-example/issues/7"}),
        ),
        (
            200,
            json!({"head_sha":request.head_sha, "name":"golem/hello", "app":{"id":golem_runner::APP_ID}}),
        ),
        (500, json!({})),
        (200, json!({})),
        (201, json!({})),
    ]);
    github
        .validate_target(&request, "test-read-token")
        .await
        .unwrap();
    let guard = OutputGuard::default();
    let result = execute_agent(
        &github,
        &request,
        "test-read-token",
        "test-seat",
        "golem-99-1",
        &guard,
    )
    .await
    .unwrap();
    assert_eq!(result, Err("snapshot redirect missing"));
    assert!(
        publish_result(&github, &request, "test-write-token", "99", result, &guard)
            .await
            .is_err()
    );
    let observed = observed.join().unwrap().unwrap();
    assert!(
        observed[4]
            .0
            .contains("/tarball/aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa")
    );
    assert!(
        observed[5]
            .0
            .starts_with("PATCH /repos/isp-insoft-gmbh/isp-golem-xiv-test-example/check-runs/55 ")
    );
    assert_eq!(observed[5].1["status"], "completed");
    assert_eq!(observed[5].1["conclusion"], "failure");
    assert!(
        observed[5].1["output"]["summary"]
            .as_str()
            .unwrap()
            .contains("outcome: blocked")
    );
    assert!(observed[6].0.contains("/issues/7/comments "));
    assert!(
        observed[6].1["body"]
            .as_str()
            .unwrap()
            .starts_with("<!-- isp-golem-xiv kind=reply golem=hello -->\n\nRun blocked:")
    );
}

#[tokio::test]
async fn exhausted_check_retries_do_not_suppress_requester_failure_reply() {
    let (github, observed) = server(vec![
        (503, json!({})),
        (503, json!({})),
        (503, json!({})),
        (201, json!({})),
    ]);
    let result = publish_result(
        &github,
        &request(),
        "test-write-token",
        "99",
        Err("trusted harness preparation failed"),
        &OutputGuard::default(),
    )
    .await;
    assert!(result.is_err());
    let observed = observed.join().unwrap().unwrap();
    assert_eq!(observed.len(), 4);
    assert!(observed[3].0.contains("/issues/7/comments "));
    assert!(
        observed[3].1["body"]
            .as_str()
            .unwrap()
            .contains("trusted harness preparation failed")
    );
}

#[tokio::test]
async fn successful_agent_result_posts_real_answer_and_retries_idempotent_check_completion() {
    let (github, observed) = server(vec![(201, json!({})), (503, json!({})), (200, json!({}))]);
    let request = request();
    let guard = OutputGuard::default();
    let output = agent_result(br#"{"type":"result","subtype":"success","is_error":false,"result":"README.md contains secret-free repository facts. Requested text: abc123.","modelUsage":{"claude-sonnet-4-6":{}}}"#, b"", &guard);
    publish_result(&github, &request, "test-write-token", "99", output, &guard)
        .await
        .unwrap();
    let observed = observed.join().unwrap().unwrap();
    assert!(observed[0].0.contains("/issues/7/comments "));
    assert!(
        observed[0].1["body"]
            .as_str()
            .unwrap()
            .ends_with("Requested text: abc123.")
    );
    for check in &observed[1..] {
        assert!(check.0.starts_with("PATCH "));
        assert_eq!(check.1["status"], "completed");
        assert_eq!(check.1["conclusion"], "success");
        assert_eq!(
            check.1["output"]["summary"],
            "outcome: replied\nseat: member/anthropic\nharness: claude\nmodel: claude-sonnet-4-6\nbudget: 60s\nlog: https://github.com/isp-insoft-gmbh/isp-golem-xiv-ops/actions/runs/99"
        );
    }
    assert_eq!(observed[1].1, observed[2].1);
}

fn codex_sign_in(refresh_token: &str, last_refresh: &str) -> String {
    serde_json::to_string_pretty(&json!({
        "auth_mode": "chatgpt", "OPENAI_API_KEY": null,
        "tokens": {"id_token": format!("eyJ.id-{refresh_token}-{}", "i".repeat(40)),
            "access_token": format!("eyJ.access-{refresh_token}-{}", "a".repeat(40)),
            "refresh_token": format!("rt_{refresh_token}-fixture-not-real"), "account_id": "acct-fixture"},
        "last_refresh": last_refresh
    }))
    .unwrap()
}

fn access_jwt(account: &str, fill: char) -> String {
    use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
    format!(
        "eyJhbGciOiJSUzI1NiJ9.{}.{}",
        URL_SAFE_NO_PAD.encode(
            json!({"exp": 1_900_000_000, "https://api.openai.com/auth": {"chatgpt_account_id": account}})
                .to_string()
        ),
        fill.to_string().repeat(43)
    )
}

/// A pi run on a Codex seat: Pi's file is read back, guarded, converted and written back
/// through the same path, with the same notes, as a Codex run's.
#[tokio::test]
async fn pi_seat_write_back_converts_guards_and_notes_like_codex() {
    let original = golem_runner::codex::CodexAuth::parse(
        &serde_json::to_string_pretty(&json!({
            "auth_mode": "chatgpt", "OPENAI_API_KEY": null,
            "tokens": {"id_token": format!("eyJ.id-one-{}", "i".repeat(40)),
                "access_token": access_jwt("acct-fixture", 'a'),
                "refresh_token": "rt_one-fixture-not-real", "account_id": "acct-fixture"},
            "last_refresh": "2026-11-01T00:00:00Z"
        }))
        .unwrap(),
    )
    .unwrap();
    let pi_file = |access: &str, refresh: &str| {
        serde_json::to_string_pretty(&json!({"openai-codex": {"type": "oauth",
            "access": access, "refresh": refresh, "expires": 1_900_000_000_000_u64,
            "accountId": "acct-fixture"}}))
        .unwrap()
    };
    let refreshed_access = access_jwt("acct-fixture", 'b');
    let refreshed = pi_file(&refreshed_access, "rt_two-fixture-not-real");
    for (readback, note) in [
        (None, None),
        (Some(Ok(original.pi_text().unwrap())), None),
        (
            Some(Ok(original.text().to_owned())),
            Some("refreshed sign-in is not a valid Pi sign-in"),
        ),
        (
            Some(Ok(pi_file(
                &access_jwt("acct-other", 'b'),
                "rt_two-fixture-not-real",
            ))),
            Some("refreshed sign-in belongs to another account"),
        ),
        // Refreshed and converted, but minting the ops token fails before any request.
        (Some(Ok(refreshed.clone())), Some("invalid App private key")),
    ] {
        let mut request = request();
        request.provider = "openai-codex".into();
        request.harness = "pi".into();
        let (github, observed) = server(vec![]);
        let context = RunContext {
            github: &github,
            request: &request,
            private_key: "not a private key",
            run_id: "99",
            attempt: "1",
        };
        let mut guard = OutputGuard::default();
        let refreshed_readback = matches!(&readback, Some(Ok(text)) if *text == refreshed);
        context
            .write_back_seat(&original, readback, &mut guard)
            .await;
        assert_eq!(request.seat_note.get(), note);
        assert_eq!(observed.join().unwrap().unwrap().len(), 0, "no request");
        if refreshed_readback {
            for secret in [
                refreshed.as_str(),
                &refreshed_access,
                "rt_two-fixture-not-real",
            ] {
                assert!(guard.check(&format!("leaked {secret}")).is_err());
            }
        }
    }
}

#[tokio::test]
async fn seat_write_back_failures_are_noted_guarded_and_never_fail_the_run() {
    let original =
        golem_runner::codex::CodexAuth::parse(&codex_sign_in("one", "2026-11-01T00:00:00Z"))
            .unwrap();
    let refreshed = codex_sign_in("two", "2026-11-11T00:00:00Z");
    for (readback, note) in [
        (None, None),
        (Some(Ok(original.text().to_owned())), None),
        (
            Some(Err("refreshed sign-in missing")),
            Some("refreshed sign-in missing"),
        ),
        (
            Some(Ok("{\"tokens\":null}".to_owned())),
            Some("refreshed sign-in is not a valid Codex sign-in"),
        ),
        // Refreshed, but minting the ops token fails before any request: noted, not fatal.
        (Some(Ok(refreshed.clone())), Some("invalid App private key")),
    ] {
        let mut request = request();
        request.provider = "openai-codex".into();
        request.harness = "codex".into();
        let (github, observed) = server(vec![]);
        let context = RunContext {
            github: &github,
            request: &request,
            private_key: "not a private key",
            run_id: "99",
            attempt: "1",
        };
        let mut guard = OutputGuard::default();
        let refreshed_readback = matches!(&readback, Some(Ok(text)) if *text == refreshed);
        context
            .write_back_seat(&original, readback, &mut guard)
            .await;
        assert_eq!(request.seat_note.get(), note);
        assert_eq!(observed.join().unwrap().unwrap().len(), 0, "no request");
        if refreshed_readback {
            let access = format!("eyJ.access-two-{}", "a".repeat(40));
            assert!(
                guard.check(&format!("leaked {access}")).is_err(),
                "refreshed tokens are guarded"
            );
            assert!(guard.check("rt_two-fixture-not-real").is_err());
        }
        let summary = request.summary("replied", "default", "99");
        assert_eq!(
            summary.contains("seat refresh: not written back"),
            note.is_some()
        );
    }
}
