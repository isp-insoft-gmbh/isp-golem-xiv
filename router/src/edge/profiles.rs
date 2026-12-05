//! Repository-admin profile management. The edge relays sealed envelopes, never values.
use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde::Deserialize;
use serde_json::{Value, json};
use worker::{Env, Method, Request, RequestInit, Response};

use super::{Github, Result, bounded, failure, read_stream, registration, response_bytes};
use crate::{ORGANIZATION, valid_credential_profile, valid_golem_name, valid_repository};

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
enum Change {
    Replace {
        name: String,
        key: String,
        sealed: String,
        revision: Option<String>,
    },
    Delete {
        name: String,
        revision: Option<String>,
    },
    Grant {
        name: String,
        golem: String,
        head: String,
        revision: Option<String>,
    },
    Revoke {
        name: String,
        golem: String,
        revision: Option<String>,
    },
}

fn reject(status: u16) -> Result<Response> {
    Ok(registration::json_answer(&json!({"error": match status {
        400 => "Invalid profile request",
        403 => "Current target-repository admin sign-in required",
        409 => "Profile, grant, key or default branch changed; refresh and review again",
        _ => "Credential profiles are unavailable",
    }}))?
    .with_status(status))
}

async fn authorized(
    request: &Request,
    env: &Env,
    repo: &str,
) -> Result<Option<(Github, Value, u64)>> {
    if request.headers().get("Authorization")?.is_some() {
        return Ok(None);
    }
    let Some((login, actor_id)) = registration::queue_identity(request, env)? else {
        return Ok(None);
    };
    if request.method() == Method::Post
        && registration::write_login(request, env)?.as_deref() != Some(&login)
    {
        return Ok(None);
    }
    let github = Github::installation(env).await?;
    let (status, membership) = github
        .call(
            Method::Get,
            &format!("/orgs/{ORGANIZATION}/memberships/{login}"),
            None,
        )
        .await?;
    if status != 200
        || membership.get("state").and_then(Value::as_str) != Some("active")
        || !same_actor(&membership, &login, actor_id)
    {
        return Ok(None);
    }
    let Some(info) = github.repository(repo).await? else {
        return Ok(None);
    };
    let Some(repo_id) = info
        .get("id")
        .and_then(Value::as_u64)
        .filter(|id| (1..=9_007_199_254_740_991).contains(id))
    else {
        return Ok(None);
    };
    if info.get("full_name").and_then(Value::as_str) != Some(repo) || repo == crate::OPS {
        return Ok(None);
    }
    let (status, permission) = github
        .call(
            Method::Get,
            &format!("/repos/{repo}/collaborators/{login}/permission"),
            None,
        )
        .await?;
    Ok((status == 200
        && permission.get("permission").and_then(Value::as_str) == Some("admin")
        && same_actor(&permission, &login, actor_id))
    .then_some((github, info, repo_id)))
}

fn same_actor(info: &Value, login: &str, id: u64) -> bool {
    info.pointer("/user/id").and_then(Value::as_u64) == Some(id)
        && info
            .pointer("/user/login")
            .and_then(Value::as_str)
            .is_some_and(|current| current.eq_ignore_ascii_case(login))
}

fn public_key(env: &Env) -> Option<String> {
    let key = env.var("CREDENTIAL_PROFILE_PUBLIC_KEY").ok()?.to_string();
    if key.len() != 44 {
        return None;
    }
    let bytes = STANDARD.decode(&key).ok()?;
    (bytes.len() == 32 && bytes.iter().any(|b| *b != 0)).then_some(key)
}

async fn store(env: &Env, repo_id: u64, body: Value) -> Result<(u16, Value)> {
    let namespace = env.durable_object("CREDENTIAL_PROFILES")?;
    let stub = namespace.id_from_name(&repo_id.to_string())?.get_stub()?;
    let mut init = RequestInit::new();
    init.with_method(Method::Post)
        .with_body(Some(wasm_bindgen::JsValue::from_str(&body.to_string())));
    let mut response = stub
        .fetch_with_request(Request::new_with_init("https://profiles.internal/", &init)?)
        .await?;
    let bytes = response_bytes(&mut response, 65_536).await?;
    let data =
        serde_json::from_slice(&bytes).map_err(|_| failure("invalid profile store response"))?;
    Ok((response.status_code(), data))
}

pub(super) async fn admin(request: &mut Request, env: &Env) -> Result<Response> {
    let url = request.url()?;
    if url.query().is_some_and(|q| q.len() > 512) {
        return reject(400);
    }
    let mut fields = url.query_pairs();
    let Some((param, repo)) = fields.next() else {
        return reject(400);
    };
    if param != "repository" || fields.next().is_some() || !valid_repository(&repo) {
        return reject(400);
    }
    let Some((github, info, repo_id)) = authorized(request, env, &repo).await? else {
        return reject(403);
    };
    let Some(key) = public_key(env) else {
        return reject(503);
    };
    if env.durable_object("CREDENTIAL_PROFILES").is_err() {
        return reject(503);
    }
    if request.method() == Method::Get {
        let (status, data) = store(
            env,
            repo_id,
            json!({"action":"list", "repoId":repo_id, "key":key}),
        )
        .await?;
        if status != 200 {
            return reject(status);
        }
        let head = github.head(&repo, &info).await?;
        let golems = github.index(&repo, &head).await?;
        let declarations: Vec<_> = golems
            .iter()
            .filter(|golem| eligible(golem))
            .map(|golem| json!({"golem": golem.name, "profiles": golem.credential_profiles()}))
            .collect();
        let revision = data
            .get("revision")
            .ok_or_else(|| failure("missing profile revision"))?;
        let profiles = data
            .get("profiles")
            .and_then(Value::as_array)
            .ok_or_else(|| failure("missing profile metadata"))?;
        return registration::json_answer(
            &json!({"repository_id":repo_id, "public_key":key, "head":head, "declarations":declarations, "execution_configured":execution_pin(env).is_some(), "revision":revision, "profiles":profiles}),
        );
    }
    if request.headers().get("Content-Type")?.as_deref() != Some("application/json") {
        return reject(400);
    }
    let Ok(bytes) = bounded(read_stream(request.stream()?, 10_240), 5000).await else {
        return reject(400);
    };
    let Ok(change) = serde_json::from_slice::<Change>(&bytes) else {
        return reject(400);
    };
    // Bind writes to the repository identity from the reviewed page, not just its URL.
    if request.headers().get("X-Golem-Repository")?.as_deref() != Some(&repo_id.to_string()) {
        return reject(409);
    }
    let Some(mut payload) = change_payload(change, &github, &info, &repo, &key).await? else {
        return reject(409);
    };
    if github
        .repository(&repo)
        .await?
        .and_then(|current| current.get("id")?.as_u64())
        != Some(repo_id)
    {
        return reject(409);
    }
    let fields = payload
        .as_object_mut()
        .ok_or_else(|| failure("invalid profile mutation"))?;
    fields.insert("repoId".into(), json!(repo_id));
    fields.insert("key".into(), json!(key));
    let (status, result) = store(env, repo_id, payload).await?;
    if status != 200 {
        return reject(status);
    }
    registration::json_answer(&result)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ManualRun {
    repository: String,
    repository_id: u64,
    golem: String,
    head: String,
    revision: String,
}

pub(super) async fn manual(request: &mut Request, env: &Env) -> Result<Response> {
    if request.headers().get("Content-Type")?.as_deref() != Some("application/json") {
        return reject(400);
    }
    let Ok(bytes) = bounded(read_stream(request.stream()?, 1024), 5000).await else {
        return reject(400);
    };
    let Ok(input) = serde_json::from_slice::<ManualRun>(&bytes) else {
        return reject(400);
    };
    if !valid_repository(&input.repository)
        || !valid_golem_name(&input.golem)
        || !super::valid_sha(&input.head)
        || !crate::valid_delivery(&input.revision)
    {
        return reject(400);
    }
    let Some((github, info, repo_id)) = authorized(request, env, &input.repository).await? else {
        return reject(403);
    };
    if repo_id != input.repository_id || github.head(&input.repository, &info).await? != input.head
    {
        return reject(409);
    }
    let Some(golem) = github
        .golem(&input.repository, &input.head, &input.golem)
        .await?
    else {
        return reject(409);
    };
    let Some((login, actor_id)) = registration::queue_identity(request, env)? else {
        return reject(403);
    };
    let initial = json!({"delivery_id":super::random_state(), "repository_id":repo_id, "repository":input.repository,
        "head_sha":input.head,"trigger":"manual","issue_number":null,"comment_id":null,"actor_id":actor_id,
        "actor_login":login,"seat_login":login,"instructions":"","expected_revision":input.revision});
    let Some(prepared) = prepare(env, &github, &golem, initial).await? else {
        return reject(409);
    };
    super::admit_request(env, &github, &prepared).await?;
    Ok(registration::json_answer(
        &json!({"request_id": prepared.get("delivery_id"), "status":"accepted"}),
    )?
    .with_status(202))
}

pub(super) async fn prepare(
    env: &Env,
    github: &Github,
    golem: &crate::Golem,
    mut request: Value,
) -> Result<Option<Value>> {
    let (Some(pin), Some(key)) = (execution_pin(env), public_key(env)) else {
        return Ok(None);
    };
    let seat = super::string(&request, "seat_login")?;
    if !mapped_seat(env).is_some_and(|mapped| mapped.eq_ignore_ascii_case(seat)) {
        return Ok(None);
    }
    if !eligible(golem) || golem.frontmatter.verify.is_some() || !super::protocol_v2(github).await?
    {
        return Ok(None);
    }
    // Refuse a stale configured pin before looking up or selecting a seat.
    let ops_ref = github
        .get(&format!("/repos/{}/git/ref/heads/trunk", crate::OPS))
        .await?;
    if ops_ref.pointer("/object/type").and_then(Value::as_str) != Some("commit")
        || ops_ref.pointer("/object/sha").and_then(Value::as_str) != Some(&pin)
    {
        return Ok(None);
    }
    let repo_id = request
        .get("repository_id")
        .and_then(Value::as_u64)
        .ok_or_else(|| failure("missing credential repository identity"))?;
    let (status, data) = store(
        env,
        repo_id,
        json!({"action":"authorize","repoId":repo_id,"key":key,"golem":golem.name,
        "head":request.get("head_sha"),"names":golem.credential_profiles()}),
    )
    .await?;
    let Some(revision) = data
        .get("revision")
        .and_then(Value::as_str)
        .filter(|revision| crate::valid_delivery(revision))
    else {
        return Ok(None);
    };
    if status != 200
        || request
            .get("expected_revision")
            .and_then(Value::as_str)
            .is_some_and(|expected| expected != revision)
    {
        return Ok(None);
    }
    let Some(choice) = super::seat_choice(github, golem, seat)
        .await?
        .filter(|choice| {
            choice.runnable()
                && choice.provider == "anthropic"
                && matches!(choice.harness.as_str(), "claude" | "pi")
        })
    else {
        return Ok(None);
    };
    let fields = request
        .as_object_mut()
        .ok_or_else(|| failure("invalid credential request"))?;
    fields.remove("expected_revision");
    fields.insert("workflow_sha".into(), json!(pin));
    fields.insert("credential_revision".into(), json!(revision));
    fields.insert("profiles".into(), json!(golem.credential_profiles()));
    fields.insert("created_ms".into(), json!(worker::Date::now().as_millis()));
    let mut prepared = super::prepare_request(github, golem, &choice, request).await?;
    prepared
        .as_object_mut()
        .ok_or_else(|| failure("invalid credential request"))?
        .insert("version".into(), json!(3));
    Ok(Some(prepared))
}

pub(super) async fn release(request: &mut Request, env: &Env) -> Result<Response> {
    if execution_pin(env).is_none() {
        return reject(503);
    }
    let authorization = request.headers().get("Authorization")?.unwrap_or_default();
    let Some(jwt) = authorization
        .strip_prefix("Bearer ")
        .filter(|value| !value.is_empty() && value.len() <= 10000)
    else {
        return reject(403);
    };
    let bytes = bounded(read_stream(request.stream()?, 512), 5000).await?;
    let Ok(mut body) = serde_json::from_slice::<Value>(&bytes) else {
        return reject(400);
    };
    let Some(fields) = body.as_object_mut() else {
        return reject(400);
    };
    if fields.len() != 4
        || !["request_id", "generation", "run_id", "attempt"]
            .iter()
            .all(|key| fields.contains_key(*key))
    {
        return reject(400);
    }
    fields.insert("jwt".into(), json!(jwt));
    let mut response = super::coordinator(env, "credential_release", body).await?;
    let status = response.status_code();
    if status != 200 {
        return reject(status);
    }
    let bytes = response_bytes(&mut response, 131_072).await?;
    registration::secured(Response::from_bytes(bytes)?, "application/json")
}

fn mapped_seat(env: &Env) -> Option<String> {
    let login = env.var("CREDENTIAL_SEAT_LOGIN").ok()?.to_string();
    crate::valid_login(&login).then_some(login)
}

pub(super) fn execution_pin(env: &Env) -> Option<String> {
    mapped_seat(env)?;
    let pin = env.var("CREDENTIAL_WORKFLOW_SHA").ok()?.to_string();
    super::valid_sha(&pin).then_some(pin)
}

pub(super) fn eligible(golem: &crate::Golem) -> bool {
    golem.requests_credentials()
        && golem
            .errors
            .iter()
            .all(|error| error == crate::CREDENTIAL_PROFILES_UNAVAILABLE)
}

async fn change_payload(
    change: Change,
    github: &Github,
    info: &Value,
    repo: &str,
    public: &str,
) -> Result<Option<Value>> {
    let (name, revision, action) = match change {
        Change::Replace {
            name,
            key,
            sealed,
            revision,
        } => {
            if key != public {
                return Ok(None);
            }
            (name, revision, json!({"action":"replace", "sealed":sealed}))
        }
        Change::Delete { name, revision } => (name, revision, json!({"action":"delete"})),
        Change::Revoke {
            name,
            golem,
            revision,
        } => {
            if !valid_golem_name(&golem) {
                return Ok(None);
            }
            (name, revision, json!({"action":"revoke", "golem":golem}))
        }
        Change::Grant {
            name,
            golem,
            head,
            revision,
        } => {
            if !valid_golem_name(&golem) || github.head(repo, info).await? != head {
                return Ok(None);
            }
            if !github
                .golem(repo, &head, &golem)
                .await?
                .is_some_and(|g| eligible(&g) && g.credential_profiles().contains(&name))
            {
                return Ok(None);
            }
            (
                name,
                revision,
                json!({"action":"grant", "golem":golem, "head":head}),
            )
        }
    };
    if !valid_credential_profile(&name)
        || revision
            .as_deref()
            .is_some_and(|id| !crate::valid_delivery(id))
    {
        return Ok(None);
    }
    let mut payload = action;
    let fields = payload
        .as_object_mut()
        .ok_or_else(|| failure("invalid profile mutation"))?;
    fields.insert("name".into(), json!(name));
    fields.insert("revision".into(), json!(revision));
    Ok(Some(payload))
}
