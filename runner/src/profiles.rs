//! Trusted workflow only. Release opaque sealed envelopes after preparing the pinned snapshot.
use std::{collections::BTreeMap, path::Path, time::Duration};

use base64::{Engine as _, engine::general_purpose::STANDARD};
use dryoc::{classic::crypto_box::crypto_box_seal_open, constants::CRYPTO_BOX_SEALBYTES};
use golem_runner::{DispatchV1, OutputGuard, Result, seat::Seat};
use serde::Deserialize;
use serde_json::json;

use crate::{
    environment, github, initial_target, numeric_environment, sandbox, selected_seat, snapshot,
    target_mise,
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Release {
    key: String,
    profiles: Vec<Envelope>,
}

#[derive(Deserialize)]
struct Identity {
    value: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Envelope {
    name: String,
    sealed: String,
    sealed_at: Option<String>,
}

fn key(text: &str) -> Result<[u8; 32]> {
    if text.len() != 44 {
        return Err("invalid profile key");
    }
    STANDARD
        .decode(text)
        .ok()
        .and_then(|bytes| bytes.try_into().ok())
        .filter(|key: &[u8; 32]| key.iter().any(|b| *b != 0))
        .ok_or("invalid profile key")
}

fn open(
    response: Release,
    secret: &[u8; 32],
    repo_id: u64,
    expected: &[String],
) -> Result<BTreeMap<String, String>> {
    let public = key(&response.key)?;
    if expected.is_empty() || expected.len() > 16 || response.profiles.len() != expected.len() {
        return Err("wrong credential profile set");
    }
    let mut vars = BTreeMap::new();
    for (profile, expected) in response.profiles.into_iter().zip(expected) {
        if &profile.name != expected
            || !router::valid_credential_profile(&profile.name)
            || profile.sealed.len() > 8192
            || profile
                .sealed_at
                .as_deref()
                .is_some_and(|id| !router::valid_delivery(id))
        {
            return Err("invalid credential profile envelope");
        }
        let cipher = STANDARD
            .decode(profile.sealed)
            .map_err(|_| "invalid credential envelope encoding")?;
        let size = cipher
            .len()
            .checked_sub(CRYPTO_BOX_SEALBYTES)
            .filter(|size| *size > 0)
            .ok_or("invalid credential envelope length")?;
        let mut clear = vec![0; size];
        let decoded = crypto_box_seal_open(&mut clear, &cipher, &public, secret)
            .map_err(|_| "credential envelope authentication failed")
            .and_then(|()| {
                serde_json::from_slice::<(u64, String, Option<String>, String)>(&clear)
                    .map_err(|_| "invalid credential envelope payload")
            });
        clear.fill(0);
        let (actual_repo, name, revision, value) = decoded?;
        if actual_repo != repo_id
            || name != profile.name
            || revision != profile.sealed_at
            || value.is_empty()
            || value.len() > 4096
            || value.contains('\0')
        {
            return Err("credential envelope context mismatch");
        }
        let variable = format!(
            "GOLEM_PROFILE_{}",
            name.replace('-', "_").to_ascii_uppercase()
        );
        if vars.insert(variable, value).is_some() {
            return Err("duplicate credential environment key");
        }
    }
    Ok(vars)
}

fn oidc_endpoint(raw: &str, audience: &str) -> Result<reqwest::Url> {
    let mut url = reqwest::Url::parse(raw).map_err(|_| "invalid Actions identity URL")?;
    if url.scheme() != "https"
        || url.port().is_some()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.fragment().is_some()
        || !url
            .host_str()
            .is_some_and(|host| host.ends_with(".actions.githubusercontent.com"))
        || url.query_pairs().any(|(name, _)| name == "audience")
    {
        return Err("untrusted Actions identity endpoint");
    }
    url.query_pairs_mut().append_pair("audience", audience);
    Ok(url)
}

fn credential_client() -> Result<reqwest::Client> {
    reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(30))
        .no_proxy()
        .build()
        .map_err(|_| "cannot configure credential client")
}

async fn release(request: &DispatchV1, run: u64) -> Result<Release> {
    let generation = request
        .queue_generation
        .as_deref()
        .ok_or("missing credential request generation")?;
    let audience = format!("isp-golem-credential:{}:{generation}", request.delivery_id);
    let endpoint = oidc_endpoint(
        &environment("ACTIONS_ID_TOKEN_REQUEST_URL", 4096)?,
        &audience,
    )?;
    let token = environment("ACTIONS_ID_TOKEN_REQUEST_TOKEN", 10000)?;
    release_from(
        &credential_client()?,
        endpoint,
        "https://isp-golem-xiv.isp-insoft-gmbh.workers.dev/internal/credential-release",
        &token,
        &json!({"request_id":request.delivery_id,"generation":generation,"run_id":run,"attempt":1}),
    )
    .await
}

async fn release_from(
    client: &reqwest::Client,
    endpoint: reqwest::Url,
    release_url: &str,
    request_token: &str,
    binding: &serde_json::Value,
) -> Result<Release> {
    let response = client
        .get(endpoint)
        .bearer_auth(request_token)
        .send()
        .await
        .map_err(|_| "Actions identity request failed")?;
    if response.status() != reqwest::StatusCode::OK {
        return Err("Actions identity refused");
    }
    let identity: Identity = serde_json::from_slice(&github::bounded_body(response, 12000).await?)
        .map_err(|_| "invalid Actions identity")?;
    if identity.value.len() > 10000 {
        return Err("Actions identity exceeds limit");
    }
    let response = client
        .post(release_url)
        .bearer_auth(identity.value)
        .json(binding)
        .send()
        .await
        .map_err(|_| "credential release request failed")?;
    if response.status() != reqwest::StatusCode::OK {
        return Err("credential release refused");
    }
    serde_json::from_slice(&github::bounded_body(response, 131_072).await?)
        .map_err(|_| "invalid credential release")
}

async fn prepare(
    request: &DispatchV1,
    workspace: &Path,
    guard: &mut OutputGuard,
) -> Result<(Vec<String>, String, u64)> {
    let private = environment("GOLEM_APP_PRIVATE_KEY", 32_000)?;
    guard.add(&private);
    let github = github::Github::new()?;
    let token = initial_target(&github, request, &private, guard).await?;
    let archive = github.snapshot(request, &token).await?;
    snapshot::extract(&archive, workspace)?;
    let names = snapshot::credential_names(workspace, request)?;
    let prompt = snapshot::prompt(workspace, request)?;
    guard.check(&prompt)?;
    let seconds = target_mise::prepare(workspace, request.timeout_seconds).await?;
    Ok((names, prompt, seconds))
}

pub(crate) async fn run(request: &DispatchV1) -> Result<()> {
    if std::env::var("GOLEM_PREPARATION").as_deref() != Ok("success") {
        return Err("trusted harness preparation failed");
    }
    golem_runner::initial_workflow_attempt(&numeric_environment("GITHUB_RUN_ATTEMPT")?)?;
    let run = numeric_environment("GITHUB_RUN_ID")?
        .parse()
        .map_err(|_| "invalid workflow run ID")?;
    let Seat::Token(seat) = selected_seat(request)? else {
        return Err("credential runs require a nonrefreshing seat");
    };
    let mut guard = OutputGuard::default();
    guard.add(&seat);
    let temp = tempfile::tempdir().map_err(|_| "cannot create credential workspace")?;
    let workspace = temp.path().join("workspace");
    std::fs::create_dir(&workspace).map_err(|_| "cannot create snapshot workspace")?;
    let name = format!("golem-{run}-1");
    let (names, prompt, seconds) = prepare(request, &workspace, &mut guard).await?;
    let prepare_container =
        sandbox::prepare_target_mount(&workspace, &name, &guard, false, seconds);
    let (workspace, name, names, prompt, seat) = (&workspace, &name, &names, &prompt, &seat);
    Box::pin(supervise_workspace(
        temp,
        prepare_container,
        |seconds| async move {
            let mut input = match sealed_input(request, run, names, prompt).await {
                Ok(input) => input,
                Err(error) => return Ok(Err(error)),
            };
            let result =
                sandbox::run_credential(workspace, name, request, seat, &input, seconds).await;
            input.fill(0);
            result
        },
    ))
    .await
}

async fn sealed_input(
    request: &DispatchV1,
    run: u64,
    names: &[String],
    prompt: &str,
) -> Result<Vec<u8>> {
    let mut private = key(&environment("GOLEM_CREDENTIAL_PRIVATE_KEY", 44)?)?;
    let released = release(request, run).await;
    let values =
        released.and_then(|response| open(response, &private, request.repository_id, names));
    private.fill(0);
    serde_json::to_vec(&json!({"prompt":prompt, "env":values?}))
        .map_err(|_| "cannot frame credential input")
}

async fn supervise_workspace<F: Future<Output = Result<Result<()>>>>(
    temporary: tempfile::TempDir,
    prepare: impl Future<Output = Result<Result<u64>>>,
    agent: impl FnOnce(u64) -> F,
) -> Result<()> {
    let result = match prepare.await {
        Ok(Ok(seconds)) => agent(seconds).await,
        Ok(Err(error)) => Ok(Err(error)),
        Err(error) => Err(error),
    };
    match result {
        Err(error) => {
            let _retained = temporary.keep();
            Err(error)
        }
        Ok(result) => {
            temporary
                .close()
                .map_err(|_| "cannot remove credential workspace")?;
            result
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn credential_envelope_binds_repository_name_revision_and_derived_environment() {
        let (public, private) = dryoc::classic::crypto_box::crypto_box_keypair();
        let mut bytes = [0; 24];
        dryoc::rng::copy_randombytes(&mut bytes);
        let fixture = STANDARD.encode(bytes);
        let revision = "12345678-1234-4234-8234-123456789abc";
        let make = |declared_revision: Option<&str>| {
            let plaintext =
                serde_json::to_vec(&(123, "staging-read", Some(revision), &fixture)).unwrap();
            let mut sealed = vec![0; plaintext.len() + CRYPTO_BOX_SEALBYTES];
            dryoc::classic::crypto_box::crypto_box_seal(&mut sealed, &plaintext, &public).unwrap();
            Release {
                key: STANDARD.encode(public),
                profiles: vec![Envelope {
                    name: "staging-read".into(),
                    sealed: STANDARD.encode(sealed),
                    sealed_at: declared_revision.map(str::to_owned),
                }],
            }
        };
        let expected = ["staging-read".into()];
        let vars = open(make(Some(revision)), &private, 123, &expected).unwrap();
        assert_eq!(vars.len(), 1);
        assert!(
            vars.get("GOLEM_PROFILE_STAGING_READ")
                .is_some_and(|value| value == &fixture)
        );
        assert!(open(make(None), &private, 123, &expected).is_err());
        assert!(open(make(Some(revision)), &private, 124, &expected).is_err());
        assert!(
            open(
                make(Some(revision)),
                &private,
                123,
                &["other-profile".into()]
            )
            .is_err()
        );
        assert!(open(make(Some(revision)), &[42; 32], 123, &expected).is_err());
    }

    #[test]
    fn actions_identity_endpoint_refuses_untrusted_destinations_and_caller_selected_audience() {
        for url in [
            "http://pipelines.actions.githubusercontent.com/token",
            "https://actions.githubusercontent.com.evil.invalid/token",
            "https://fake.invalid/token",
            "https://user@pipelines.actions.githubusercontent.com/token",
            "https://pipelines.actions.githubusercontent.com/token?audience=other",
        ] {
            assert!(oidc_endpoint(url, "scoped").is_err());
        }
        let url = oidc_endpoint(
            "https://pipelines.actions.githubusercontent.com/token?api-version=7.1",
            "credential:a:b",
        )
        .unwrap();
        assert!(
            url.query_pairs()
                .any(|(key, value)| key == "audience" && value == "credential:a:b")
        );
    }

    #[tokio::test]
    async fn credential_http_exchanges_identity_for_one_bound_release_without_forwarding_provider_token()
     {
        use std::{
            io::{BufRead, BufReader, Read, Write},
            net::TcpListener,
        };
        let binding = json!({"request_id":"fixture-request", "generation":"fixture-generation", "run_id":23, "attempt":1});
        for (identity_status, release_status, expected) in [
            (200, 200, Ok(())),
            (200, 403, Err("credential release refused")),
            (302, 200, Err("Actions identity refused")),
        ] {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let url = format!("http://{}", listener.local_addr().unwrap());
            let expected_binding = binding.clone();
            let server = std::thread::spawn(move || {
                for identity in
                    [true, false]
                        .into_iter()
                        .take(if identity_status == 200 { 2 } else { 1 })
                {
                    let (mut stream, _) = listener.accept().unwrap();
                    stream
                        .set_read_timeout(Some(Duration::from_secs(3)))
                        .unwrap();
                    let mut reader = BufReader::new(&stream);
                    let mut lines = Vec::new();
                    loop {
                        let mut line = String::new();
                        assert!(reader.read_line(&mut line).unwrap() > 0);
                        if line == "\r\n" {
                            break;
                        }
                        lines.push(line.to_ascii_lowercase());
                    }
                    let length = lines
                        .iter()
                        .find_map(|line| line.strip_prefix("content-length:"))
                        .map_or(0, |length| length.trim().parse().unwrap());
                    let mut payload = vec![0; length];
                    reader.read_exact(&mut payload).unwrap();
                    let (status, response) = if identity {
                        assert!(lines.first().is_some_and(|line| {
                            line.starts_with("get /identity?audience=fixture ")
                        }));
                        assert!(
                            lines
                                .iter()
                                .any(|line| line == "authorization: bearer request-fixture\r\n")
                        );
                        (identity_status, json!({"value":"signed-fixture"}))
                    } else {
                        assert!(
                            lines
                                .first()
                                .is_some_and(|line| line.starts_with("post /release "))
                        );
                        assert!(
                            lines
                                .iter()
                                .any(|line| line == "authorization: bearer signed-fixture\r\n")
                        );
                        assert!(lines.iter().all(|line| !line.contains("request-fixture")));
                        assert_eq!(
                            serde_json::from_slice::<serde_json::Value>(&payload).unwrap(),
                            expected_binding
                        );
                        (
                            release_status,
                            json!({"key":"public-fixture","profiles":[]}),
                        )
                    };
                    let text = response.to_string();
                    write!(stream,"HTTP/1.1 {status} Fixture\r\nConnection: close\r\nLocation: /must-not-follow\r\nContent-Length: {}\r\n\r\n{text}",text.len()).unwrap();
                }
            });
            let response = release_from(
                &credential_client().unwrap(),
                format!("{url}/identity?audience=fixture").parse().unwrap(),
                &format!("{url}/release"),
                "request-fixture",
                &binding,
            )
            .await;
            assert_eq!(
                response.map(|release| assert!(
                    release.key == "public-fixture" && release.profiles.is_empty()
                )),
                expected
            );
            server.join().unwrap();
        }
    }

    #[tokio::test]
    async fn private_parent_survives_unconfirmed_destruction_at_either_stage_only() {
        let unconfirmed = "cannot confirm destruction";
        let failed_but_destroyed = "execution failed";
        for (prep, agent, expected_agent, retained) in [
            (Err(unconfirmed), Ok(Ok(())), false, true),
            (Ok(Ok(60)), Err(unconfirmed), true, true),
            (Ok(Err(failed_but_destroyed)), Ok(Ok(())), false, false),
            (Ok(Ok(60)), Ok(Err(failed_but_destroyed)), true, false),
        ] {
            let temporary = tempfile::tempdir().unwrap();
            let path = temporary.path().to_owned();
            let attempted = std::cell::Cell::new(false);
            let result = supervise_workspace(temporary, std::future::ready(prep), |seconds| {
                assert_eq!(seconds, 60, "agent receives the time preparation left");
                attempted.set(true);
                std::future::ready(agent)
            })
            .await;
            assert_eq!(attempted.get(), expected_agent);
            assert_eq!(
                result,
                Err(if retained {
                    unconfirmed
                } else {
                    failed_but_destroyed
                })
            );
            assert_eq!(path.is_dir(), retained);
            if retained {
                std::fs::remove_dir(path).unwrap();
            }
        }
    }
}
