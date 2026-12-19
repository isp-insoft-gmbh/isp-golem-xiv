#![allow(clippy::unwrap_used, clippy::indexing_slicing)] // Malformed fixtures should fail loudly.
use super::*;
use serde_json::json;

/// JWT-shaped like real `ChatGPT` tokens: RS256 header, ~1 KB of claims, 256-byte signature.
fn jwt(subject: &str, fill: u8) -> String {
    jwt_for(subject, fill, "acct-fixture")
}

fn jwt_for(subject: &str, fill: u8, account: &str) -> String {
    let claims = json!({"sub":subject, "email":"member@example.invalid", "exp":1_900_000_000,
        "https://api.openai.com/auth":{"chatgpt_plan_type":"plus", "chatgpt_account_id":account,
        "chatgpt_user_id":"user-fixture", "organizations":[{"id":"org-fixture","title":"x".repeat(1100)}]}});
    format!(
        "{}.{}.{}",
        URL_SAFE_NO_PAD.encode(br#"{"alg":"RS256","typ":"JWT","kid":"fixture"}"#),
        URL_SAFE_NO_PAD.encode(claims.to_string()),
        URL_SAFE_NO_PAD.encode([fill; 256])
    )
}

/// A pretty-printed, realistically sized `auth.json`; the refresh token identifies the generation.
pub(crate) fn auth_json(refresh_token: &str, last_refresh: &str) -> String {
    let fill = refresh_token.bytes().fold(0_u8, u8::wrapping_add);
    serde_json::to_string_pretty(&json!({
        "auth_mode": "chatgpt",
        "OPENAI_API_KEY": null,
        "tokens": {
            "id_token": jwt("id", fill),
            "access_token": jwt("access", fill),
            "refresh_token": format!("rt_{refresh_token}-fixture-not-real"),
            "account_id": "acct-fixture"
        },
        "last_refresh": last_refresh,
        "agent_identity": null
    }))
    .unwrap()
}

fn auth(refresh_token: &str, last_refresh: &str) -> CodexAuth {
    CodexAuth::parse(&auth_json(refresh_token, last_refresh)).unwrap()
}

fn edited(text: &str, edit: impl FnOnce(&mut serde_json::Value)) -> String {
    let mut value: serde_json::Value = serde_json::from_str(text).unwrap();
    edit(&mut value);
    serde_json::to_string_pretty(&value).unwrap()
}

#[test]
fn realistic_sign_ins_parse_and_api_key_or_malformed_sign_ins_do_not() {
    let text = auth_json("one", "2026-11-01T00:00:00Z");
    assert!(
        (4096..AUTH_BYTES_MAX).contains(&text.len()),
        "{}",
        text.len()
    );
    assert_eq!(CodexAuth::parse(&text).unwrap().text(), text);
    let api_key_only =
        json!({"auth_mode":"apikey","OPENAI_API_KEY":"sk-proj-fixture-key-000000","tokens":null})
            .to_string();
    for invalid in [
        api_key_only,
        edited(&text, |value| value["auth_mode"] = json!("apikey")),
        edited(&text, |value| {
            value["tokens"]["refresh_token"] = json!("short");
        }),
        edited(&text, |value| {
            value["tokens"]["access_token"] = json!(format!("{} x", "a".repeat(40)));
        }),
        edited(&text, |value| {
            value["tokens"]
                .as_object_mut()
                .unwrap()
                .remove("id_token")
                .map(drop)
                .unwrap();
        }),
        edited(&text, |value| value["tokens"]["account_id"] = json!("")),
        edited(&text, |value| value["last_refresh"] = json!("bad\ntime")),
        format!("{text} trailing"),
        "not json".into(),
        format!("{{\"padding\":\"{}\"}}", "x".repeat(AUTH_BYTES_MAX)),
    ] {
        assert!(
            CodexAuth::parse(&invalid).is_err(),
            "{}",
            &invalid[..invalid.len().min(80)]
        );
    }
    // Codex owns its format: unknown fields are kept, not rejected.
    let extended = edited(&text, |value| {
        value["tokens"]["oauth_provenance"] = json!({"issuer":"x"});
    });
    assert!(CodexAuth::parse(&extended).is_ok());
}

#[test]
fn every_sign_in_value_is_guarded_on_its_own() {
    let auth = auth("one", "2026-11-01T00:00:00Z");
    let mut guard = OutputGuard::default();
    auth.guard(&mut guard);
    let value: serde_json::Value = serde_json::from_str(auth.text()).unwrap();
    for key in ["id_token", "access_token", "refresh_token"] {
        let token = value["tokens"][key].as_str().unwrap();
        assert!(
            guard.check(&format!("leaked: {token} end")).is_err(),
            "{key}"
        );
        assert!(
            guard
                .check(&base64::engine::general_purpose::STANDARD.encode(token))
                .is_err(),
            "{key} encoded"
        );
    }
    assert!(guard.check(auth.text()).is_err());
    assert!(guard.check("an ordinary answer").is_ok());
    let mut keyed = OutputGuard::default();
    let with_key = edited(auth.text(), |value| {
        value["OPENAI_API_KEY"] = json!("sk-proj-fixture-api-key-0000");
    });
    CodexAuth::parse(&with_key).unwrap().guard(&mut keyed);
    assert!(keyed.check("sk-proj-fixture-api-key-0000").is_err());
    // A run's leftover file is guarded even when it is not a valid sign-in.
    let mut leftover = OutputGuard::default();
    guard_text("tampered-sign-in-content", &mut leftover);
    assert!(leftover.check("tampered-sign-in-content").is_err());
}

#[test]
fn write_back_only_refreshed_valid_sign_ins_of_the_same_account() {
    let original = auth("one", "2026-11-01T00:00:00Z");
    let decide = |after: Result<String>| refresh(&original, after);
    assert!(matches!(
        decide(Ok(original.text().to_owned())),
        Refresh::Unchanged
    ));
    let compact =
        serde_json::to_string(&serde_json::from_str::<serde_json::Value>(original.text()).unwrap())
            .unwrap();
    assert!(
        matches!(decide(Ok(compact)), Refresh::Unchanged),
        "formatting is not a refresh"
    );
    let refreshed = auth_json("two", "2026-11-11T12:00:00.123456Z");
    assert!(
        matches!(decide(Ok(refreshed.clone())), Refresh::Refreshed(auth) if auth.text() == refreshed),
        "refreshed sign-in must be written back"
    );
    for (after, expected) in [
        (
            Err("refreshed sign-in missing"),
            "refreshed sign-in missing",
        ),
        (
            Ok("{}".to_owned()),
            "refreshed sign-in is not a valid Codex sign-in",
        ),
        (
            Ok(edited(&refreshed, |value| {
                value["tokens"]["refresh_token"] = json!("x");
            })),
            "refreshed sign-in is not a valid Codex sign-in",
        ),
        (
            Ok(edited(&refreshed, |value| {
                value["tokens"]["account_id"] = json!("acct-other");
            })),
            "refreshed sign-in belongs to another account",
        ),
        (
            Ok(auth_json("two", "2026-11-01T00:00:00Z")),
            "refreshed sign-in has no new refresh time",
        ),
        (
            Ok(edited(&refreshed, |value| {
                value
                    .as_object_mut()
                    .unwrap()
                    .remove("last_refresh")
                    .map(drop)
                    .unwrap();
            })),
            "refreshed sign-in has no new refresh time",
        ),
    ] {
        assert!(
            matches!(decide(after), Refresh::Invalid(error) if error == expected),
            "{expected}"
        );
    }
}

#[test]
fn refresh_times_are_rfc3339_utc_seconds() {
    let at = |seconds| rfc3339(std::time::UNIX_EPOCH + std::time::Duration::from_secs(seconds));
    for (seconds, expected) in [
        (0, "1970-01-01T00:00:00Z"),
        (1_700_000_000, "2023-11-14T22:13:20Z"),
        (1_709_164_800, "2024-02-29T00:00:00Z"),
        (1_709_251_199, "2024-02-29T23:59:59Z"),
        (951_782_400, "2000-02-29T00:00:00Z"),
        (4_102_444_800, "2100-01-01T00:00:00Z"),
    ] {
        assert_eq!(at(seconds).as_deref(), Some(expected), "{seconds}");
    }
}

fn pi_entry(text: &str) -> serde_json::Value {
    let value: serde_json::Value = serde_json::from_str(text).unwrap();
    assert_eq!(value.as_object().unwrap().len(), 1, "only the Codex entry");
    value[PI_PROVIDER].clone()
}

/// What Pi writes after refreshing: `JSON.stringify(merged, null, 2)` of its credential.
fn pi_refreshed(access: &str, refresh_token: &str) -> String {
    serde_json::to_string_pretty(&json!({PI_PROVIDER: {"type":"oauth", "access":access,
        "refresh":refresh_token, "expires":1_900_000_000_000_u64, "accountId":"acct-fixture"}}))
    .unwrap()
}

#[test]
fn pi_reads_the_seat_with_the_access_token_expiry_and_account() {
    let original = auth("one", "2026-11-01T00:00:00Z");
    let text = original.pi_text().unwrap();
    let entry = pi_entry(&text);
    let codex: serde_json::Value = serde_json::from_str(original.text()).unwrap();
    assert_eq!(
        entry,
        json!({"type":"oauth", "access":codex["tokens"]["access_token"],
            "refresh":codex["tokens"]["refresh_token"], "expires":1_900_000_000_000_u64,
            "accountId":"acct-fixture"})
    );
    assert!(pi_credential(&text).is_some());
    // Unchanged by Pi: nothing to write back.
    assert!(matches!(
        pi_refresh(&original, Ok(text), std::time::SystemTime::now()),
        Refresh::Unchanged
    ));
    let claims = |claims: serde_json::Value| {
        format!(
            "{}.{}.{}",
            URL_SAFE_NO_PAD.encode(br#"{"alg":"RS256"}"#),
            URL_SAFE_NO_PAD.encode(claims.to_string()),
            URL_SAFE_NO_PAD.encode([1_u8; 64])
        )
    };
    for (access, error) in [
        (
            claims(json!({"https://api.openai.com/auth":{"chatgpt_account_id":"acct-fixture"}})),
            "Codex sign-in access token has no expiry; Pi cannot use it",
        ),
        (
            claims(json!({"exp":1_900_000_000, "https://api.openai.com/auth":{}})),
            "Codex sign-in access token names no account; Pi cannot use it",
        ),
        (
            claims(json!({"exp":-1, "https://api.openai.com/auth":{"chatgpt_account_id":"a"}})),
            "Codex sign-in access token is not a JWT; Pi cannot use it",
        ),
        (
            claims(
                json!({"exp":u64::MAX / 100, "https://api.openai.com/auth":{"chatgpt_account_id":"a"}}),
            ),
            "Codex sign-in access token has no expiry; Pi cannot use it",
        ),
        (
            format!("opaque-access-token-{}", "a".repeat(40)),
            "Codex sign-in access token is not a JWT; Pi cannot use it",
        ),
    ] {
        let seat = CodexAuth::parse(&edited(original.text(), |value| {
            value["tokens"]["access_token"] = json!(access);
        }))
        .unwrap();
        assert_eq!(seat.pi_text(), Err(error), "{error}");
    }
}

#[test]
fn pi_refreshed_tokens_are_written_back_in_codex_format_keeping_every_other_field() {
    let original = CodexAuth::parse(&edited(
        &auth_json("one", "2026-11-01T00:00:00.123456Z"),
        |value| {
            value["tokens"]["login_owner_id"] = json!("owner-fixture");
            value["unknown_top_level"] = json!({"kept": true});
        },
    ))
    .unwrap();
    let before: serde_json::Value = serde_json::from_str(original.text()).unwrap();
    // 2026-11-13T12:00:00Z
    let now = std::time::UNIX_EPOCH + std::time::Duration::from_hours(498_492);
    let access = jwt("access-two", 2);
    let decision = pi_refresh(
        &original,
        Ok(pi_refreshed(&access, "rt_two-fixture-not-real")),
        now,
    );
    let Refresh::Refreshed(refreshed) = decision else {
        unreachable!("Pi's refresh must be written back");
    };
    let after: serde_json::Value = serde_json::from_str(refreshed.text()).unwrap();
    assert!(
        CodexAuth::parse(refreshed.text()).is_ok(),
        "Codex can read it"
    );
    assert_eq!(after["tokens"]["access_token"], json!(access));
    assert_eq!(
        after["tokens"]["refresh_token"],
        json!("rt_two-fixture-not-real")
    );
    assert_eq!(after["last_refresh"], json!("2026-11-13T12:00:00Z"));
    let mut expected = before.clone();
    expected["tokens"]["access_token"] = after["tokens"]["access_token"].clone();
    expected["tokens"]["refresh_token"] = after["tokens"]["refresh_token"].clone();
    expected["last_refresh"] = after["last_refresh"].clone();
    assert_eq!(
        after, expected,
        "id_token, account_id, auth_mode, OPENAI_API_KEY, agent_identity and unknown fields kept"
    );
    // Converting the written-back seat for the next Pi run yields what Pi wrote.
    assert_eq!(
        pi_entry(&refreshed.pi_text().unwrap())["refresh"],
        json!("rt_two-fixture-not-real")
    );
    // Only the refresh token rotated, or only the access token: still a refresh.
    let access_one = before["tokens"]["access_token"].as_str().unwrap();
    for (access, refresh_token) in [
        (access_one, "rt_two-fixture-not-real"),
        (
            access.as_str(),
            before["tokens"]["refresh_token"].as_str().unwrap(),
        ),
    ] {
        assert!(matches!(
            pi_refresh(&original, Ok(pi_refreshed(access, refresh_token)), now),
            Refresh::Refreshed(_)
        ));
    }
}

#[test]
fn pi_write_back_rejects_other_accounts_and_invalid_shapes() {
    let original = auth("one", "2026-11-01T00:00:00Z");
    let now = std::time::SystemTime::now();
    let access = jwt("access-two", 2);
    let refreshed = pi_refreshed(&access, "rt_two-fixture-not-real");
    let entry_edit = |edit: &dyn Fn(&mut serde_json::Value)| {
        edited(&refreshed, |value| edit(&mut value[PI_PROVIDER]))
    };
    for (after, expected) in [
        (
            Err("refreshed sign-in missing"),
            "refreshed sign-in missing",
        ),
        (
            Ok("{}".to_owned()),
            "refreshed sign-in is not a valid Pi sign-in",
        ),
        (
            Ok("not json".to_owned()),
            "refreshed sign-in is not a valid Pi sign-in",
        ),
        (
            Ok(original.text().to_owned()),
            "refreshed sign-in is not a valid Pi sign-in",
        ),
        (
            Ok(entry_edit(&|entry| entry["type"] = json!("api_key"))),
            "refreshed sign-in is not a valid Pi sign-in",
        ),
        (
            Ok(entry_edit(&|entry| entry["expires"] = json!("soon"))),
            "refreshed sign-in is not a valid Pi sign-in",
        ),
        (
            Ok(entry_edit(&|entry| {
                entry.as_object_mut().unwrap().remove("refresh");
            })),
            "refreshed sign-in is not a valid Pi sign-in",
        ),
        (
            Ok(entry_edit(&|entry| entry["accountId"] = json!(7))),
            "refreshed sign-in is not a valid Pi sign-in",
        ),
        (
            Ok(pi_refreshed(
                &jwt_for("access-two", 2, "acct-other"),
                "rt_two-fixture-not-real",
            )),
            "refreshed sign-in belongs to another account",
        ),
        (
            Ok(entry_edit(&|entry| {
                entry["accountId"] = json!("acct-other");
            })),
            "refreshed sign-in belongs to another account",
        ),
        (
            Ok(pi_refreshed(
                &format!("opaque-{}", "a".repeat(40)),
                "rt_two-fixture-not-real",
            )),
            "refreshed sign-in names no account",
        ),
        (
            Ok(pi_refreshed(&access, "short")),
            "refreshed sign-in is not a valid Codex sign-in",
        ),
    ] {
        assert!(
            matches!(pi_refresh(&original, after, now), Refresh::Invalid(error) if error == expected),
            "{expected}"
        );
    }
    // A Pi credential without `accountId`, as other Pi versions might write, is still checked
    // on the token's own claim.
    let unnamed = entry_edit(&|entry| {
        entry.as_object_mut().unwrap().remove("accountId");
    });
    assert!(matches!(
        pi_refresh(&original, Ok(unnamed), now),
        Refresh::Refreshed(_)
    ));
    // The runner stamps the refresh time; a clock before the epoch cannot.
    assert!(matches!(
        pi_refresh(
            &original,
            Ok(refreshed),
            std::time::UNIX_EPOCH - std::time::Duration::from_secs(1)
        ),
        Refresh::Invalid("refreshed sign-in is not a valid Codex sign-in")
    ));
}

#[test]
fn pi_shaped_sign_ins_are_guarded_as_text_and_value_by_value() {
    let original = auth("one", "2026-11-01T00:00:00Z");
    let mut seat = OutputGuard::default();
    original.guard(&mut seat);
    let pi = original.pi_text().unwrap();
    assert!(seat.check(&pi).is_err());
    for line in pi.lines().filter(|line| line.len() >= 16) {
        assert!(seat.check(&format!("x {line} y")).is_err(), "{line}");
    }
    let access = jwt("access-two", 2);
    let refreshed = pi_refreshed(&access, "rt_two-fixture-not-real");
    let mut after = OutputGuard::default();
    guard_pi_text(&refreshed, &mut after);
    for secret in [
        refreshed.as_str(),
        access.as_str(),
        "rt_two-fixture-not-real",
    ] {
        assert!(after.check(&format!("leaked {secret} end")).is_err());
        assert!(after.check(&URL_SAFE_NO_PAD.encode(secret)).is_err());
    }
    assert!(after.check("an ordinary answer").is_ok());
    let mut leftover = OutputGuard::default();
    guard_pi_text("tampered-pi-sign-in-content", &mut leftover);
    assert!(leftover.check("tampered-pi-sign-in-content").is_err());
}

#[test]
fn private_home_holds_only_the_sign_in_and_is_removed_with_its_contents() {
    let original = auth("one", "2026-11-01T00:00:00Z");
    let home = private_home(original.text()).unwrap();
    let path = home.path().to_owned();
    let entries: Vec<_> = std::fs::read_dir(&path)
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    assert_eq!(entries, [AUTH_FILE]);
    assert_eq!(read_auth(&path).unwrap(), original.text());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o700
        );
        assert_eq!(
            std::fs::metadata(path.join(AUTH_FILE))
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o600
        );
    }
    std::fs::write(path.join("state_5.sqlite"), b"codex state").unwrap();
    std::fs::write(path.join(AUTH_FILE), "x".repeat(AUTH_BYTES_MAX + 1)).unwrap();
    assert!(read_auth(&path).is_err(), "oversized");
    std::fs::remove_file(path.join(AUTH_FILE)).unwrap();
    assert_eq!(read_auth(&path), Err("refreshed sign-in missing"));
    std::fs::create_dir(path.join(AUTH_FILE)).unwrap();
    assert!(read_auth(&path).is_err(), "directory");
    drop(home);
    assert!(!path.exists());
}

#[cfg(unix)]
#[test]
fn read_back_never_follows_a_link_planted_by_the_agent() {
    let home = tempfile::tempdir().unwrap();
    let outside = home.path().join("outside");
    std::fs::write(&outside, auth_json("two", "2026-11-11T00:00:00Z")).unwrap();
    std::os::unix::fs::symlink(&outside, home.path().join(AUTH_FILE)).unwrap();
    assert!(read_auth(home.path()).is_err());
}

fn stream(records: &[serde_json::Value]) -> Vec<u8> {
    let mut bytes = Vec::new();
    for record in records {
        bytes.extend_from_slice(record.to_string().as_bytes());
        bytes.push(b'\n');
    }
    bytes
}

fn message(text: &str) -> serde_json::Value {
    json!({"type":"item.completed","item":{"id":"item_1","type":"agent_message","text":text}})
}

fn answer(disposition: &str, text: &str) -> serde_json::Value {
    message(&json!({"disposition":disposition,"message":text}).to_string())
}

fn turn(items: &[serde_json::Value]) -> Vec<serde_json::Value> {
    let mut records = vec![
        json!({"type":"thread.started","thread_id":"01a1cb6c-24f6-71c1-abec-4be3972260c7"}),
        json!({"type":"turn.started"}),
        json!({"type":"item.started","item":{"id":"item_0","type":"command_execution","command":"ls","aggregated_output":"","exit_code":null,"status":"in_progress"}}),
    ];
    records.extend_from_slice(items);
    records.push(json!({"type":"turn.completed","usage":{"input_tokens":1,"cached_input_tokens":0,"output_tokens":1,"reasoning_output_tokens":0}}));
    records
}

#[test]
fn codex_result_is_the_last_typed_agent_message_of_one_completed_turn() {
    let guard = OutputGuard::default();
    let parse = |records: &[serde_json::Value], model: Option<&str>| {
        writable_result(&stream(records), &guard, model)
    };
    assert_eq!(
        parse(&turn(&[answer("completed", "the answer")]), None).unwrap(),
        AgentOutput {
            text: "the answer".into(),
            model: "default".into(),
            disposition: Some(crate::AgentDisposition::Completed),
            commit_message: None,
        }
    );
    let mut hints = turn(&[answer("completed", "final")]);
    hints.extend(std::iter::repeat_n(json!({"type":"golem_session_tool","category":"file_change","finished":true,"failed":false}), 5000));
    assert_eq!(
        parse(&hints, None).unwrap().text,
        "final",
        "session hints cannot change result settlement"
    );
    let blocked = parse(&turn(&[answer("blocked", "cannot")]), Some("gpt-5.5")).unwrap();
    assert_eq!(blocked.disposition, Some(crate::AgentDisposition::Blocked));
    assert_eq!(blocked.model, "gpt-5.5");
    // Interim prose between tool calls is normal; only the final message is the result.
    let interim = turn(&[
        message("Looking around first."),
        answer("completed", "final"),
    ]);
    assert_eq!(parse(&interim, None).unwrap().text, "final");
    let notices = turn(&[
        json!({"type":"item.completed","item":{"id":"item_2","type":"error"}}),
        json!({"type":"item.completed","item":{"id":"item_3","type":"error","rerouted":"gpt-5.5-mini"}}),
        answer("completed", "done"),
    ]);
    assert_eq!(
        parse(&notices, Some("gpt-5.5")).unwrap().model,
        "gpt-5.5-mini",
        "non-fatal notices never fail, a reroute is attributed"
    );
    for (records, expected) in [
        (turn(&[]), "missing writable result"),
        (
            turn(&[message("I did it, trust me")]),
            "invalid writable result",
        ),
        (
            turn(&[answer("completed", "final"), message("afterthought")]),
            "invalid writable result",
        ),
        (
            turn(&[message(r#"{"disposition":"maybe","message":"x"}"#)]),
            "invalid writable result",
        ),
        (
            turn(&[message(
                r#"{"disposition":"completed","message":"x","extra":1}"#,
            )]),
            "invalid writable result",
        ),
        (
            turn(&[message(r#"{"disposition":"completed"}"#)]),
            "invalid writable result",
        ),
        (
            turn(&[answer("completed", " ")]),
            "empty or oversized reply",
        ),
        (
            turn(&[answer("completed", &"x".repeat(48_001))]),
            "empty or oversized reply",
        ),
        (
            turn(&[answer("completed", "ghp_leaked")]),
            "credential detected; publication blocked",
        ),
        (
            turn(&[json!({"type":"item.completed","item":{"id":"item_4","type":"agent_message"}})]),
            "invalid harness item",
        ),
        (
            turn(&[json!({"type":"item.completed"})]),
            "invalid harness item",
        ),
        (
            turn(&[
                json!({"type":"hook.completed","message":answer("completed","fake")["item"]["text"]}),
            ]),
            "missing writable result",
        ),
        (turn(&[json!({"kind":"untyped"})]), "invalid harness result"),
    ] {
        assert_eq!(parse(&records, None), Err(expected), "{expected}");
    }
    // Project hooks, MCP and newer versions may add record types anywhere, even after the
    // turn completed; they are ignored and never carry the result.
    let mut extra = turn(&[
        json!({"type":"session.unknown"}),
        answer("completed", "real"),
        json!({"type":"hook.completed","item":{"type":"agent_message","text":"fake"}}),
    ]);
    extra.push(json!({"type":"hook.started","item":{"type":"agent_message","text":"fake"}}));
    assert_eq!(parse(&extra, None).unwrap().text, "real");
}

#[test]
fn codex_streams_without_exactly_one_clean_turn_fail_closed() {
    let guard = OutputGuard::default();
    let parse = |records: &[serde_json::Value], model: Option<&str>| {
        writable_result(&stream(records), &guard, model)
    };
    let mut twice = turn(&[answer("completed", "x")]);
    twice.push(json!({"type":"turn.completed","usage":{}}));
    assert_eq!(
        parse(&twice, None),
        Err("harness did not complete successfully")
    );
    let mut trailing = turn(&[answer("completed", "x")]);
    trailing.push(answer("completed", "y"));
    assert_eq!(
        parse(&trailing, None),
        Err("harness did not complete successfully")
    );
    let mut threads = turn(&[answer("completed", "x")]);
    threads.insert(0, json!({"type":"thread.started","thread_id":"other"}));
    assert_eq!(
        parse(&threads, None),
        Err("harness did not complete successfully")
    );
    let unfinished = &turn(&[answer("completed", "x")])[..4];
    assert_eq!(
        parse(unfinished, None),
        Err("harness did not complete successfully")
    );
    assert!(parse(&turn(&[answer("completed", "x")]), Some("bad\nmodel")).is_err());
    // A configuration error aborts before any event; exit status alone cannot tell it apart.
    assert_eq!(
        writable_result(b"", &guard, None),
        Err("harness did not complete successfully")
    );
    let mut malformed = stream(&turn(&[answer("completed", "x")]));
    malformed.extend_from_slice(b"not json\n");
    assert_eq!(
        writable_result(&malformed, &guard, None),
        Err("invalid harness result")
    );

    assert!(writable_result(&vec![b' '; crate::OUTPUT_BYTES_MAX + 1], &guard, None).is_err());
}

#[test]
fn failed_turns_are_named_only_by_the_class_the_container_passed() {
    let guard = OutputGuard::default();
    let failed = |failure: serde_json::Value| {
        stream(&[
            json!({"type":"thread.started","thread_id":"t"}),
            json!({"type":"turn.started"}),
            json!({"type":"error","failure":failure}),
            json!({"type":"turn.failed","failure":failure}),
        ])
    };
    for (failure, expected) in [
        (json!("auth"), crate::SIGN_IN_REJECTED),
        (json!("quota"), crate::USAGE_LIMIT),
        (json!("transient"), crate::PROVIDER_UNAVAILABLE),
        (json!("other"), "harness did not complete successfully"),
        (json!(null), "harness did not complete successfully"),
    ] {
        assert_eq!(
            writable_result(&failed(failure.clone()), &guard, None),
            Err(expected),
            "{failure}"
        );
        assert_eq!(
            partial_result(&failed(failure.clone()), &guard, None),
            Err(expected),
            "{failure}"
        );
    }
    // Text is never judged on the host, even if an unfiltered record arrived.
    let raw = stream(&[
        json!({"type":"thread.started","thread_id":"t"}),
        json!({"type":"turn.started"}),
        json!({"type":"turn.failed","error":{"message":"unexpected status 401 Unauthorized"}}),
    ]);
    assert_eq!(
        writable_result(&raw, &guard, None),
        Err("harness did not complete successfully")
    );
    // Only the final turn.failed decides, not an earlier notice of any class.
    let mut noticed = turn(&[answer("completed", "x")]);
    noticed.insert(3, json!({"type":"error","failure":"auth"}));
    assert_eq!(
        writable_result(&stream(&noticed), &guard, None)
            .unwrap()
            .text,
        "x"
    );
}

#[test]
fn codex_is_judged_by_its_final_outcome_not_by_reconnect_notices() {
    let guard = OutputGuard::default();
    let reconnect = json!({"type":"error","failure":"transient"});
    // Codex reconnected and finished: the turn's typed answer counts.
    let mut recovered = turn(&[answer("completed", "done")]);
    recovered.splice(3..3, [reconnect.clone(), reconnect.clone()]);
    assert_eq!(
        writable_result(&stream(&recovered), &guard, None)
            .unwrap()
            .text,
        "done"
    );
    // A notice after completion still poisons the turn.
    let mut late = turn(&[answer("completed", "x")]);
    late.push(reconnect.clone());
    assert_eq!(
        writable_result(&stream(&late), &guard, None),
        Err("harness did not complete successfully")
    );
    let deadline = |records: &[serde_json::Value]| {
        let mut harness = crate::HarnessStream::new("codex");
        harness.feed(&stream(records));
        let (result, stop) = harness.finish_with_provider(Some("gpt-5.5"), true, &guard);
        (
            result.unwrap().text,
            stop.at_deadline == Some(crate::PROVIDER_UNAVAILABLE),
        )
    };
    let incomplete = "Budget exhausted before a final answer was observed.".to_owned();
    // Out of time while still reconnecting is incomplete like any timeout, so verified partial
    // work still publishes; the stop tells the runner the provider was failing.
    let mut cut = turn(&[message("partial")]);
    cut.truncate(4);
    cut.extend([reconnect.clone(), reconnect.clone()]);
    assert_eq!(deadline(&cut), (incomplete.clone(), true));
    // Reconnecting earlier but working again at the deadline is an ordinary timeout.
    cut.push(message("working again"));
    assert_eq!(deadline(&cut), (incomplete.clone(), false));
    // A last notice of another class at the deadline is an ordinary timeout too.
    cut.push(json!({"type":"error","failure":"other"}));
    assert_eq!(deadline(&cut), (incomplete, false));
    // Without a timeout a dangling notice is no result either.
    let mut dangling = stream(&turn(&[])[..2]);
    dangling.extend(stream(&[reconnect]));
    assert_eq!(
        writable_result(&dangling, &guard, None),
        Err("harness did not complete successfully")
    );
}

#[test]
fn codex_timeout_discards_intermediate_text_and_judges_finished_turns_fully() {
    let guard = OutputGuard::default();
    let partial = |bytes: &[u8]| partial_result(bytes, &guard, Some("gpt-5.5"));
    let mut cut = stream(&turn(&[message("partial work")])[..4]);
    cut.extend_from_slice(br#"{"type":"item.comp"#);
    assert_eq!(
        partial(&cut).unwrap(),
        AgentOutput {
            text: "Budget exhausted before a final answer was observed.".into(),
            model: "gpt-5.5".into(),
            disposition: None,
            commit_message: None,
        }
    );
    let typed = stream(&turn(&[answer("completed", "typed so far")])[..4]);
    assert_eq!(partial(&typed).unwrap().text, partial(b"").unwrap().text);
    let empty = partial(b"").unwrap();
    assert_eq!(
        empty.text,
        "Budget exhausted before a final answer was observed."
    );
    assert_eq!(empty.disposition, None);
    let finished = stream(&turn(&[answer("completed", "done")]));
    assert_eq!(
        partial(&finished).unwrap(),
        writable_result(&finished, &guard, Some("gpt-5.5")).unwrap()
    );
    assert!(
        partial(&stream(&turn(&[message("prose")]))).is_err(),
        "a finished turn needs the full protocol"
    );
    assert!(partial(b"not json\n{}").is_err());
    assert_eq!(
        partial(&stream(&turn(&[message(&"x".repeat(48_001))])[..4])).unwrap(),
        empty
    );
    assert_eq!(
        partial(&stream(&turn(&[message("ghp_leaked")])[..4])).unwrap(),
        empty
    );
}
