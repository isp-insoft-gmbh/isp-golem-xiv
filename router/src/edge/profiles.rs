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
            &json!({"repository_id":repo_id, "public_key":key, "head":head, "declarations":declarations, "execution_available":false, "revision":revision, "profiles":profiles}),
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

fn eligible(golem: &crate::Golem) -> bool {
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
