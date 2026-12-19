use base64::{Engine as _, engine::general_purpose};
use golem_runner::{
    APP_ID, AgentOutput, DispatchV1, INSTALLATION_ID, OPS_REPOSITORY, OutputGuard, Result,
};
use hmac::{Hmac, KeyInit, Mac};
use jsonwebtoken::{Algorithm, EncodingKey, Header, encode};
use reqwest::{Client, Method, Response, StatusCode};
use serde::Serialize;
use serde_json::{Value, json};
use sha2::Sha256;
use std::{
    fmt::Write as _,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

const API: &str = "https://api.github.com";
const QUEUE: &str = "https://isp-golem-xiv.isp-insoft-gmbh.workers.dev/internal/queue";
const RESPONSE_BYTES_MAX: usize = 2_097_152;

pub struct Github {
    client: Client,
    base_url: String,
}

impl Github {
    #[cfg(test)]
    pub fn for_test(base_url: String) -> Result<Self> {
        Ok(Self {
            client: Client::builder()
                .no_proxy()
                .timeout(Duration::from_secs(3))
                .build()
                .map_err(|_| "cannot construct test client")?,
            base_url,
        })
    }

    pub fn new() -> Result<Self> {
        Ok(Self {
            base_url: API.to_owned(),
            client: Client::builder()
                .user_agent("isp-golem-xiv/v2")
                .redirect(reqwest::redirect::Policy::none())
                .timeout(Duration::from_secs(60))
                .https_only(true)
                .build()
                .map_err(|_| "cannot construct GitHub client")?,
        })
    }

    async fn call(
        &self,
        method: Method,
        path: &str,
        token: &str,
        body: Option<Value>,
    ) -> Result<Response> {
        let mut request = self
            .client
            .request(method, format!("{}{path}", self.base_url))
            .bearer_auth(token)
            .header("Accept", "application/vnd.github+json")
            .header("X-GitHub-Api-Version", "2022-11-28");
        if let Some(body) = body {
            request = request.json(&body);
        }
        request.send().await.map_err(|_| "GitHub request failed")
    }

    pub async fn json(
        &self,
        method: Method,
        path: &str,
        token: &str,
        body: Option<Value>,
    ) -> Result<Value> {
        let response = self.call(method.clone(), path, token, body).await?;
        if !response.status().is_success() {
            eprintln!("golem GitHub: {method} HTTP {}", response.status().as_u16());
            return Err("GitHub rejected request");
        }
        let bytes = bounded_body(response, RESPONSE_BYTES_MAX).await?;
        serde_json::from_slice(&bytes).map_err(|_| "invalid GitHub response")
    }

    pub async fn token(
        &self,
        private_key: &str,
        request: &DispatchV1,
        publish: bool,
        guard: &mut OutputGuard,
    ) -> Result<String> {
        let jwt = app_jwt(private_key, guard)?;
        self.installation_token(&jwt, &target_token_request(request, publish), guard)
            .await
    }

    async fn installation_token(
        &self,
        jwt: &str,
        body: &Value,
        guard: &mut OutputGuard,
    ) -> Result<String> {
        let response = self
            .json(
                Method::POST,
                &format!("/app/installations/{INSTALLATION_ID}/access_tokens"),
                jwt,
                Some(body.clone()),
            )
            .await?;
        let token = response
            .get("token")
            .and_then(Value::as_str)
            .ok_or("missing installation token")?
            .to_owned();
        if token.len() < 16 || token.len() > 4096 {
            return Err("invalid installation token");
        }
        guard.add(&token);
        Ok(token)
    }

    /// Overwrite one seat secret in the ops repository with a token that can do nothing else.
    pub async fn write_seat(
        &self,
        private_key: &str,
        name: &str,
        sign_in: &str,
        guard: &mut OutputGuard,
    ) -> Result<()> {
        let jwt = app_jwt(private_key, guard)?;
        let token = self
            .installation_token(&jwt, &seat_write_token_request(), guard)
            .await?;
        self.put_seat_secret(&token, name, sign_in).await
    }

    async fn put_seat_secret(&self, token: &str, name: &str, sign_in: &str) -> Result<()> {
        if !golem_runner::seat::writable_secret_name(name) {
            return Err("invalid seat secret name");
        }
        let key = self
            .json(
                Method::GET,
                &format!("/repos/{OPS_REPOSITORY}/actions/secrets/public-key"),
                token,
                None,
            )
            .await
            .map_err(|_| "ops public key unavailable")?;
        let key_id = key
            .get("key_id")
            .and_then(Value::as_str)
            .filter(|id| {
                !id.is_empty()
                    && id.len() <= 128
                    && id.bytes().all(|byte| byte.is_ascii_alphanumeric())
            })
            .ok_or("invalid ops public key")?;
        let encrypted = golem_runner::seat::seal(
            key.get("key")
                .and_then(Value::as_str)
                .ok_or("invalid ops public key")?,
            sign_in.as_bytes(),
        )?;
        let response = self
            .call(
                Method::PUT,
                &format!("/repos/{OPS_REPOSITORY}/actions/secrets/{name}"),
                token,
                Some(json!({"encrypted_value": encrypted, "key_id": key_id})),
            )
            .await?;
        if !matches!(
            response.status(),
            StatusCode::CREATED | StatusCode::NO_CONTENT
        ) {
            return Err("seat write-back rejected");
        }
        Ok(())
    }
}

fn app_jwt(private_key: &str, guard: &mut OutputGuard) -> Result<String> {
    #[derive(Serialize)]
    struct Claims {
        iat: u64,
        exp: u64,
        iss: String,
    }
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|_| "invalid clock")?
        .as_secs();
    let key =
        EncodingKey::from_rsa_pem(private_key.as_bytes()).map_err(|_| "invalid App private key")?;
    let jwt = encode(
        &Header::new(Algorithm::RS256),
        &Claims {
            iat: now.saturating_sub(60),
            exp: now + 540,
            iss: APP_ID.to_string(),
        },
        &key,
    )
    .map_err(|_| "App authentication failed")?;
    guard.add(&jwt);
    Ok(jwt)
}

/// Installation token request for the target repository only.
fn target_token_request(request: &DispatchV1, publish: bool) -> Value {
    let permissions = if publish && request.version == 2 {
        json!({"contents":"write", "pull_requests":"write", "issues":"write", "checks":"write"})
    } else if publish {
        json!({"contents":"read", "issues":"write", "checks":"write"})
    } else if request.version == 2 {
        json!({"contents":"read", "checks":"write", "issues":"read", "members":"read", "pull_requests":"read"})
    } else {
        json!({"contents":"read", "checks":"write", "issues":"read", "members":"read"})
    };
    json!({"repository_ids":[request.repository_id], "permissions":permissions})
}

/// Installation token request for seat write-back: the ops repository, `secrets: write` only.
fn seat_write_token_request() -> Value {
    let (_, name) = OPS_REPOSITORY
        .split_once('/')
        .unwrap_or((OPS_REPOSITORY, OPS_REPOSITORY));
    json!({"repositories":[name], "permissions":{"secrets":"write"}})
}

impl Github {
    async fn member(&self, login: &str, token: &str) -> Result<()> {
        let response = self
            .call(
                Method::GET,
                &format!("/orgs/isp-insoft-gmbh/members/{login}"),
                token,
                None,
            )
            .await?;
        if response.status() != StatusCode::NO_CONTENT {
            return Err("seat or actor is not an organization member");
        }
        Ok(())
    }

    pub async fn validate_target(&self, request: &DispatchV1, token: &str) -> Result<()> {
        let repository = self
            .json(
                Method::GET,
                &format!("/repos/{}", request.repository),
                token,
                None,
            )
            .await?;
        if repository.get("id").and_then(Value::as_u64) != Some(request.repository_id)
            || repository.get("full_name").and_then(Value::as_str)
                != Some(request.repository.as_str())
        {
            return Err("target identity mismatch");
        }
        self.member(&request.seat_login, token).await?;
        if request.human() {
            self.validate_human(request, token).await?;
        } else if request.trigger.as_deref() == Some("event") {
            if let Some(actor) = request.actor_login.as_deref()
                && router::valid_login(actor)
                && !actor.eq_ignore_ascii_case(&request.seat_login)
            {
                self.member(actor, token).await?;
            }
            // A known absent/different-author destination suppresses feedback,
            // not otherwise authorized event execution. Unknown API failures stop.
            self.feedback_eligible(request, token).await?;
        }
        let check = self
            .json(
                Method::GET,
                &format!(
                    "/repos/{}/check-runs/{}",
                    request.repository, request.check_run_id
                ),
                token,
                None,
            )
            .await?;
        if check.get("head_sha").and_then(Value::as_str) != Some(request.head_sha.as_str())
            || check.get("name").and_then(Value::as_str)
                != Some(format!("golem/{}", request.golem).as_str())
            || check.pointer("/app/id").and_then(Value::as_u64) != Some(APP_ID)
        {
            return Err("check identity mismatch");
        }
        if request.version >= 2 {
            let configuration = self
                .json(
                    Method::GET,
                    &format!(
                        "/repos/{}/contents/.golems/{}.md?ref={}",
                        request.repository, request.golem, request.head_sha
                    ),
                    token,
                    None,
                )
                .await?;
            if configuration.get("type").and_then(Value::as_str) != Some("file")
                || configuration.get("encoding").and_then(Value::as_str) != Some("base64")
            {
                return Err("invalid default branch definition");
            }
            let encoded = configuration
                .get("content")
                .and_then(Value::as_str)
                .ok_or("missing default branch definition")?;
            let bytes = general_purpose::STANDARD
                .decode(encoded.replace(['\r', '\n'], ""))
                .map_err(|_| "invalid definition encoding")?;
            let document = std::str::from_utf8(&bytes).map_err(|_| "invalid definition text")?;
            request.validate_definition(document)?;
        }
        Ok(())
    }

    async fn validate_human(&self, request: &DispatchV1, token: &str) -> Result<()> {
        let actor = request
            .actor_login
            .as_deref()
            .ok_or("missing actor login")?;
        if !actor.eq_ignore_ascii_case(&request.seat_login) {
            return Err("human seat mismatch");
        }
        // The seat membership check already covers the actor when both identities coincide.
        if request.dashboard() {
            // No comment to bind: the reply goes only to the App's own dashboard issue.
            let issue = request.issue_number.ok_or("missing issue identity")?;
            let issue = self
                .json(
                    Method::GET,
                    &format!("/repos/{}/issues/{issue}", request.repository),
                    token,
                    None,
                )
                .await?;
            if !router::is_dashboard_issue(&issue) {
                return Err("dashboard identity mismatch");
            }
            return Ok(());
        }
        self.trigger_comment(request, token).await?;
        Ok(())
    }

    async fn read_trigger_comment(
        &self,
        request: &DispatchV1,
        token: &str,
    ) -> Result<Option<Value>> {
        let comment_id = request.comment_id.ok_or("missing comment identity")?;
        let response = self
            .call(
                Method::GET,
                &format!("/repos/{}/issues/comments/{comment_id}", request.repository),
                token,
                None,
            )
            .await?;
        if response.status() == StatusCode::NOT_FOUND {
            return Ok(None);
        }
        if !response.status().is_success() {
            return Err("GitHub rejected request");
        }
        let bytes = bounded_body(response, RESPONSE_BYTES_MAX).await?;
        serde_json::from_slice(&bytes)
            .map(Some)
            .map_err(|_| "invalid GitHub response")
    }

    async fn trigger_comment(&self, request: &DispatchV1, token: &str) -> Result<Value> {
        let actor = request
            .actor_login
            .as_deref()
            .ok_or("missing actor login")?;
        let actor_id = request.actor_id.ok_or("missing actor identity")?;
        let issue = request.issue_number.ok_or("missing issue identity")?;
        let comment = self
            .read_trigger_comment(request, token)
            .await?
            .ok_or("missing trigger comment")?;
        if comment.pointer("/user/id").and_then(Value::as_u64) != Some(actor_id)
            || !comment
                .pointer("/user/login")
                .and_then(Value::as_str)
                .is_some_and(|login| login.eq_ignore_ascii_case(actor))
            || comment.get("issue_url").and_then(Value::as_str)
                != Some(format!("{API}/repos/{}/issues/{issue}", request.repository).as_str())
        {
            return Err("trigger identity mismatch");
        }
        Ok(comment)
    }

    // Feedback is separate from human()'s mention authorization and seat semantics.
    // Target validation establishes membership with the read token; publication
    // rechecks the original comment with its issues-scoped token before answering.
    pub async fn feedback_eligible(&self, request: &DispatchV1, token: &str) -> Result<bool> {
        if request.human() {
            return Ok(true);
        }
        if request.trigger.as_deref() != Some("event")
            || request.comment_id.is_none()
            || request.issue_number.is_none()
        {
            return Ok(false);
        }
        let actor = request
            .actor_login
            .as_deref()
            .ok_or("missing actor login")?;
        let Some(comment) = self.read_trigger_comment(request, token).await? else {
            return Ok(false);
        };
        let issue = request.issue_number.ok_or("missing issue identity")?;
        if comment.get("id").and_then(Value::as_u64) != request.comment_id
            || comment.get("issue_url").and_then(Value::as_str)
                != Some(format!("{API}/repos/{}/issues/{issue}", request.repository).as_str())
        {
            return Err("trigger identity mismatch");
        }
        let author = comment
            .pointer("/user/login")
            .and_then(Value::as_str)
            .ok_or("invalid comment author")?;
        let author_id = comment
            .pointer("/user/id")
            .and_then(Value::as_u64)
            .filter(|id| *id > 0)
            .ok_or("invalid comment author")?;
        match comment.pointer("/user/type").and_then(Value::as_str) {
            Some("User") if router::valid_login(author) => Ok(Some(author_id) == request.actor_id
                && author.eq_ignore_ascii_case(actor)
                && !actor.ends_with("[bot]")),
            Some("Bot") => Ok(false),
            _ => Err("unknown comment actor type"),
        }
    }

    fn ownership_marker(request: &DispatchV1) -> String {
        format!(
            "<!-- isp-golem-xiv repository={} golem={} -->",
            request.repository_id, request.golem
        )
    }

    async fn owned_pull(&self, request: &DispatchV1, token: &str) -> Result<Option<Value>> {
        let branch = request.branch_name();
        let query: String = reqwest::Url::parse_with_params(
            "https://github.com",
            [
                ("state", "open"),
                ("head", &format!("isp-insoft-gmbh:{branch}")),
                ("per_page", "100"),
            ],
        )
        .map_err(|_| "invalid branch query")?
        .query()
        .ok_or("missing branch query")?
        .to_owned();
        let pulls = self
            .json(
                Method::GET,
                &format!("/repos/{}/pulls?{query}", request.repository),
                token,
                None,
            )
            .await?;
        let pulls = pulls.as_array().ok_or("invalid pull request list")?;
        if pulls.len() > 1 {
            return Err("ambiguous owned pull request");
        }
        let Some(pull) = pulls.first() else {
            return Ok(None);
        };
        if pull.pointer("/user/login").and_then(Value::as_str) != Some("isp-golem-xiv[bot]")
            || pull.pointer("/head/ref").and_then(Value::as_str) != Some(branch.as_str())
            || pull.pointer("/head/repo/id").and_then(Value::as_u64) != Some(request.repository_id)
            || pull
                .get("body")
                .and_then(Value::as_str)
                .and_then(|body| body.lines().next())
                .is_none_or(|line| line != Self::ownership_marker(request))
        {
            return Err("branch ownership mismatch");
        }
        Ok(Some(pull.clone()))
    }

    pub async fn mark_blocked(&self, request: &DispatchV1, token: &str) -> Result<()> {
        let Some(pull) = self.owned_pull(request, token).await? else {
            return Ok(());
        };
        let number = pull
            .get("number")
            .and_then(Value::as_u64)
            .filter(|number| *number > 0)
            .ok_or("missing pull request number")?;
        let label_path = format!("/repos/{}/labels/blocked", request.repository);
        let lookup = self.call(Method::GET, &label_path, token, None).await?;
        if lookup.status() == StatusCode::NOT_FOUND {
            let created = self
                .call(
                    Method::POST,
                    &format!("/repos/{}/labels", request.repository),
                    token,
                    Some(json!({"name":"blocked", "color":"d73a4a"})),
                )
                .await?;
            if created.status() == StatusCode::UNPROCESSABLE_ENTITY {
                let recheck = self.call(Method::GET, &label_path, token, None).await?;
                if !recheck.status().is_success() {
                    return Err("GitHub rejected request");
                }
            } else if !created.status().is_success() {
                return Err("GitHub rejected request");
            }
        } else if !lookup.status().is_success() {
            return Err("GitHub rejected request");
        }
        self.json(
            Method::POST,
            &format!("/repos/{}/issues/{number}/labels", request.repository),
            token,
            Some(json!({"labels":["blocked"]})),
        )
        .await?;
        Ok(())
    }

    async fn branch_sha(&self, request: &DispatchV1, token: &str) -> Result<Option<String>> {
        let branch = request.branch_name();
        let response = self
            .call(
                Method::GET,
                &format!("/repos/{}/git/ref/heads/{branch}", request.repository),
                token,
                None,
            )
            .await?;
        if response.status() == StatusCode::NOT_FOUND {
            return Ok(None);
        }
        if !response.status().is_success() {
            return Err("branch lookup rejected");
        }
        let value: Value =
            serde_json::from_slice(&bounded_body(response, RESPONSE_BYTES_MAX).await?)
                .map_err(|_| "invalid branch response")?;
        if value.get("ref").and_then(Value::as_str) != Some(format!("refs/heads/{branch}").as_str())
            || value.pointer("/object/type").and_then(Value::as_str) != Some("commit")
        {
            return Err("invalid branch reference");
        }
        Ok(Some(response_sha(
            value.get("object").ok_or("missing branch object")?,
        )?))
    }

    pub async fn branch_snapshot(
        &self,
        request: &DispatchV1,
        token: &str,
    ) -> Result<(String, Option<String>)> {
        let Some(sha) = self.branch_sha(request, token).await? else {
            return Ok((request.head_sha.clone(), None));
        };
        let pull = self
            .owned_pull(request, token)
            .await?
            .ok_or("existing branch has no ownership proof")?;
        if pull.pointer("/head/sha").and_then(Value::as_str) != Some(sha.as_str()) {
            return Err("branch changed during ownership validation");
        }
        let title = pull
            .get("title")
            .and_then(Value::as_str)
            .ok_or("missing pull request title")?;
        let body = pull
            .get("body")
            .and_then(Value::as_str)
            .ok_or("missing pull request body")?;
        Ok((sha, Some(format!("{title}\n{body}"))))
    }

    pub async fn snapshot(&self, request: &DispatchV1, token: &str) -> Result<Vec<u8>> {
        self.snapshot_at(request, token, &request.head_sha).await
    }

    pub async fn snapshot_at(
        &self,
        request: &DispatchV1,
        token: &str,
        sha: &str,
    ) -> Result<Vec<u8>> {
        validate_sha(sha)?;
        let response = self
            .call(
                Method::GET,
                &format!("/repos/{}/tarball/{sha}", request.repository),
                token,
                None,
            )
            .await?;
        if response.status() != StatusCode::FOUND {
            return Err("snapshot redirect missing");
        }
        let location = response
            .headers()
            .get("location")
            .and_then(|value| value.to_str().ok())
            .ok_or("invalid snapshot URL")?;
        let url = reqwest::Url::parse(location).map_err(|_| "invalid snapshot URL")?;
        if url.scheme() != "https"
            || url.host_str() != Some("codeload.github.com")
            || url.port().is_some()
            || !url.username().is_empty()
            || url.password().is_some()
        {
            return Err("untrusted snapshot destination");
        }
        // No Authorization header follows the archive redirect.
        let response = self
            .client
            .get(url)
            .send()
            .await
            .map_err(|_| "snapshot download failed")?;
        if response.status() != StatusCode::OK {
            return Err("snapshot download rejected");
        }
        bounded_body(response, 16 * 1024 * 1024).await
    }

    pub async fn publish_changes(
        &self,
        request: &DispatchV1,
        token: &str,
        base_sha: &str,
        changes: &[golem_runner::changes::Change],
        publication: &ChangePublication,
        guard: &OutputGuard,
    ) -> Result<Option<router::RunLink>> {
        if request.version != 2 {
            return Err("invalid change publication");
        }
        validate_publication(base_sha, changes, guard)?;
        let repository = self
            .json(
                Method::GET,
                &format!("/repos/{}", request.repository),
                token,
                None,
            )
            .await?;
        let base = repository
            .get("default_branch")
            .and_then(Value::as_str)
            .ok_or("missing default branch")?;
        if base == request.branch_name() {
            return Err("cannot publish to default branch");
        }
        let current = self.branch_sha(request, token).await?;
        if current.as_deref().unwrap_or(&request.head_sha) != base_sha {
            return Err("publication base changed");
        }
        let pull = self.owned_pull(request, token).await?;
        if current.is_some()
            && pull
                .as_ref()
                .and_then(|pull| pull.pointer("/head/sha"))
                .and_then(Value::as_str)
                != Some(base_sha)
        {
            return Err("branch ownership mismatch");
        }
        let prefix = format!("/repos/{}/git", request.repository);
        let sha = self
            .create_commit(&prefix, token, base_sha, changes, &publication.message)
            .await?;
        // Revalidate immediately before ref publication. Non-force updates reject divergent races.
        if self.branch_sha(request, token).await? != current {
            return Err("publication branch changed");
        }
        let branch = request.branch_name();
        if current.is_some() {
            self.json(
                Method::PATCH,
                &format!("{prefix}/refs/heads/{branch}"),
                token,
                Some(json!({"sha":sha, "force":false})),
            )
            .await?;
        } else {
            self.json(
                Method::POST,
                &format!("{prefix}/refs"),
                token,
                Some(json!({"ref":format!("refs/heads/{branch}"), "sha":sha})),
            )
            .await?;
        }
        let (published, updated) = if let Some(pull) = pull {
            let number = pull
                .get("number")
                .and_then(Value::as_u64)
                .and_then(std::num::NonZeroU64::new)
                .ok_or("missing pull request number")?;
            // Keep the original scope and any maintainer edits intact.
            self.json(
                Method::POST,
                &format!("/repos/{}/issues/{number}/comments", request.repository),
                token,
                Some(json!({"body":publication.pull_body})),
            )
            .await?;
            (pull, Some(number))
        } else {
            let result = self
                .json(
                    Method::POST,
                    &format!("/repos/{}/pulls", request.repository),
                    token,
                    Some(json!({"head":branch, "base":base, "title":publication.pull_title, "body":publication.pull_body})),
                )
                .await?;
            (result, None)
        };
        Ok(published_pull(request, &published, updated))
    }

    async fn create_commit(
        &self,
        prefix: &str,
        token: &str,
        base_sha: &str,
        changes: &[golem_runner::changes::Change],
        message: &str,
    ) -> Result<String> {
        let commit = self
            .json(
                Method::GET,
                &format!("{prefix}/commits/{base_sha}"),
                token,
                None,
            )
            .await?;
        let tree_sha = response_sha(commit.get("tree").ok_or("missing base tree")?)?;
        let mut tree = Vec::with_capacity(changes.len());
        for change in changes {
            let (mode, sha) = if let Some(file) = &change.file {
                let blob = self.json(Method::POST, &format!("{prefix}/blobs"), token, Some(json!({"encoding":"base64", "content":general_purpose::STANDARD.encode(&file.bytes)}))).await?;
                (
                    if file.link {
                        "120000"
                    } else if file.executable {
                        "100755"
                    } else {
                        "100644"
                    },
                    Some(response_sha(&blob)?),
                )
            } else {
                ("100644", None)
            };
            tree.push(json!({"path":change.path, "mode":mode, "type":"blob", "sha":sha}));
        }
        let tree = self
            .json(
                Method::POST,
                &format!("{prefix}/trees"),
                token,
                Some(json!({"base_tree":tree_sha, "tree":tree})),
            )
            .await?;
        let commit = self
            .json(
                Method::POST,
                &format!("{prefix}/commits"),
                token,
                Some(json!({"message":message, "tree":response_sha(&tree)?, "parents":[base_sha]})),
            )
            .await?;
        response_sha(&commit)
    }

    pub async fn check(
        &self,
        request: &DispatchV1,
        token: &str,
        outcome: &str,
        model: &str,
        run_id: &str,
        guard: &OutputGuard,
    ) -> Result<()> {
        self.check_reason(request, token, outcome, model, run_id, None, guard)
            .await
    }

    #[allow(clippy::too_many_arguments)] // Preserve the established check API while adding an explicit outcome reason.
    pub async fn check_reason(
        &self,
        request: &DispatchV1,
        token: &str,
        outcome: &str,
        model: &str,
        run_id: &str,
        reason: Option<&str>,
        guard: &OutputGuard,
    ) -> Result<()> {
        let conclusion = match outcome {
            "running" => None,
            "changed" | "replied" | "no_change" => Some("success"),
            "incomplete" | "retrying" => Some("neutral"),
            "blocked" => Some("failure"),
            "stopped" => Some("cancelled"),
            _ => return Err("invalid check outcome"),
        };
        if outcome == "no_change" && reason.is_none_or(|reason| reason.trim().is_empty()) {
            return Err("no_change requires reason");
        }
        let mut summary = request.summary(outcome, model, run_id);
        if let Some(reason) = reason {
            write!(summary, "\nreason: {reason}").map_err(|_| "cannot format check reason")?;
        }
        let mut body = json!({"status":if conclusion.is_some() { "completed" } else { "in_progress" }, "details_url":request.log_url(run_id), "output":{"title":format!("golem/{}: {outcome}", request.golem), "summary":summary}});
        if let Some(conclusion) = conclusion {
            body.as_object_mut()
                .ok_or("invalid check body")?
                .insert("conclusion".to_owned(), json!(conclusion));
        }
        guard.check(&body.to_string())?;
        for attempt in 0..3 {
            let result = self
                .json(
                    Method::PATCH,
                    &format!(
                        "/repos/{}/check-runs/{}",
                        request.repository, request.check_run_id
                    ),
                    token,
                    Some(body.clone()),
                )
                .await;
            match result {
                Ok(response) => {
                    if conclusion.is_some() {
                        let link = (outcome == "blocked"
                            && response.get("id").and_then(Value::as_u64)
                                == Some(request.check_run_id))
                        .then(|| std::num::NonZeroU64::new(request.check_run_id))
                        .flatten()
                        .map(router::RunLink::Check);
                        request
                            .published
                            .replace(Some(golem_runner::CompletedCheck {
                                outcome: outcome.to_owned(),
                                model: model.to_owned(),
                                link,
                                at: None,
                            }));
                    }
                    return Ok(());
                }
                Err(error) if attempt == 2 => return Err(error),
                Err(_) => tokio::time::sleep(Duration::from_millis(250)).await,
            }
        }
        Err("check update retry budget exhausted")
    }

    /// The conclusion of this run's check, as another writer may have completed it.
    pub async fn check_conclusion(
        &self,
        request: &DispatchV1,
        token: &str,
    ) -> Result<Option<String>> {
        let check = self
            .json(
                Method::GET,
                &format!(
                    "/repos/{}/check-runs/{}",
                    request.repository, request.check_run_id
                ),
                token,
                None,
            )
            .await?;
        if check.get("id").and_then(Value::as_u64) != Some(request.check_run_id) {
            return Err("check identity mismatch");
        }
        Ok(check
            .get("conclusion")
            .and_then(Value::as_str)
            .map(str::to_owned))
    }

    /// Best effort after the final check: this golem's last result in the dashboard issue.
    /// Never fails the run. Concurrent runs of different golems rewrite the same body; it is
    /// re-read right before the write, so only writes overlapping that window lose (last wins).
    pub async fn update_dashboard(
        &self,
        request: &DispatchV1,
        token: &str,
        completed: &golem_runner::CompletedCheck,
        run_id: &str,
        guard: &OutputGuard,
    ) -> &'static str {
        match self
            .write_last_result(request, token, completed, run_id, guard)
            .await
        {
            Ok(true) => "updated",
            Ok(false) => "not found",
            Err(_) => "failed",
        }
    }

    async fn write_last_result(
        &self,
        request: &DispatchV1,
        token: &str,
        completed: &golem_runner::CompletedCheck,
        run_id: &str,
        guard: &OutputGuard,
    ) -> Result<bool> {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|_| "invalid clock")?
            .as_secs();
        let mut last = router::LastResult {
            outcome: completed.outcome.clone(),
            login: request.seat_login.clone(),
            provider: request.provider.clone(),
            harness: request.harness.clone(),
            model: completed.model.clone(),
            at: completed
                .at
                .clone()
                .unwrap_or_else(|| router::utc_minute(now)),
            run_id: run_id.parse().map_err(|_| "invalid run identity")?,
            destination: completed
                .link
                .map(|link| (request.repository.clone(), link)),
        };
        if !last.valid() {
            "unobserved".clone_into(&mut last.model);
        }
        if !last.valid() {
            return Err("invalid last result");
        }
        guard.check(&format!("{last:?}"))?;
        let issues = self
            .json(
                Method::GET,
                &format!(
                    "/repos/{}/issues?state=open&per_page=100",
                    request.repository
                ),
                token,
                None,
            )
            .await?;
        let Some(number) = issues
            .as_array()
            .ok_or("invalid issue listing")?
            .iter()
            .find(|issue| router::is_dashboard_issue(issue))
            .and_then(|issue| issue.get("number"))
            .and_then(Value::as_u64)
        else {
            return Ok(false);
        };
        let path = format!("/repos/{}/issues/{number}", request.repository);
        let issue = self.json(Method::GET, &path, token, None).await?;
        let Some(body) = Some(&issue)
            .filter(|issue| router::is_dashboard_issue(issue))
            .and_then(|issue| issue.get("body"))
            .and_then(Value::as_str)
            .and_then(|body| {
                router::dashboard_with_last(body, &request.repository, &request.golem, &last)
            })
        else {
            return Ok(false);
        };
        self.json(Method::PATCH, &path, token, Some(json!({"body": body})))
            .await?;
        Ok(true)
    }

    pub async fn reply(
        &self,
        request: &DispatchV1,
        token: &str,
        output: &str,
        guard: &OutputGuard,
    ) -> Result<()> {
        let issue = request.issue_number.ok_or("reply requires issue context")?;
        let body = json!({"body": request.reply(output)});
        guard.check(&body.to_string())?;
        self.json(
            Method::POST,
            &format!("/repos/{}/issues/{issue}/comments", request.repository),
            token,
            Some(body),
        )
        .await?;
        Ok(())
    }
}

pub struct ChangePublication {
    message: String,
    pull_title: String,
    pull_body: String,
}

impl ChangePublication {
    pub fn new(
        request: &DispatchV1,
        output: &AgentOutput,
        timed_out: bool,
        guard: &OutputGuard,
    ) -> Result<Self> {
        const MESSAGE_BYTES_MAX: usize = 48_000;
        const TITLE_BYTES_MAX: usize = 256;
        let fallback = format!("golem/{}", request.golem);
        let (message, title) = if let Some(proposed) = &output.commit_message {
            let length = proposed.subject.len().saturating_add(
                proposed
                    .body
                    .as_ref()
                    .map_or(0, |body| body.len().saturating_add(2)),
            );
            if length > MESSAGE_BYTES_MAX || proposed.subject.trim().is_empty() {
                return Err("empty or oversized commit message");
            }
            let mut message = String::with_capacity(length);
            message.push_str(&proposed.subject);
            if let Some(body) = &proposed.body {
                message.push_str("\n\n");
                message.push_str(body);
            }
            if message.chars().any(|c| {
                (c.is_control() && !matches!(c, '\n' | '\t'))
                    || matches!(c, '\u{61c}' | '\u{200e}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
            }) {
                return Err("unsafe commit message");
            }
            let title = proposed
                .subject
                .split(['\n', '\u{2028}', '\u{2029}'])
                .next()
                .unwrap_or_default()
                .trim();
            let title = if title.is_empty() || title.len() > TITLE_BYTES_MAX || title.contains('\t')
            {
                fallback
            } else {
                title.to_owned()
            };
            (message, title)
        } else if timed_out {
            // Preserve verified partial work without using untyped agent prose as a commit message.
            (format!("{fallback}: incomplete run"), fallback)
        } else {
            return Err("missing commit message for changes");
        };
        let pull_body = format!(
            "{}\n\n{}\n\nseat: {}/{}\nmodel: {}{}",
            Github::ownership_marker(request),
            output.text,
            request.seat_login,
            request.provider,
            output.model,
            request.fallback_line("\n")
        );
        guard.check(&message)?;
        guard.check(&title)?;
        guard.check(&pull_body)?;
        Ok(Self {
            message,
            pull_title: title,
            pull_body,
        })
    }
}

fn validate_publication(
    base_sha: &str,
    changes: &[golem_runner::changes::Change],
    guard: &OutputGuard,
) -> Result<()> {
    if changes.is_empty() || changes.len() > 4096 {
        return Err("invalid change publication");
    }
    validate_sha(base_sha)?;
    let mut before = golem_runner::changes::Files::new();
    let mut after = golem_runner::changes::Files::new();
    let mut total = 0_usize;
    let mut paths = std::collections::BTreeSet::new();
    // Scan the entire bounded batch before publishing even an unreachable blob.
    for change in changes {
        if !paths.insert(&change.path) {
            return Err("duplicate changed path");
        }
        if let Some(file) = &change.file {
            total = total.saturating_add(file.bytes.len());
            if total > 16 * 1024 * 1024 {
                return Err("change bytes exceed limit");
            }
            after.insert(change.path.clone(), file.clone());
        } else {
            before.insert(
                change.path.clone(),
                golem_runner::changes::FileState {
                    bytes: vec![0],
                    executable: false,
                    link: false,
                },
            );
        }
    }
    golem_runner::changes::diff(&before, &after, guard)?;
    Ok(())
}

fn validate_sha(sha: &str) -> Result<()> {
    if sha.len() != 40 || !sha.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err("invalid Git object SHA");
    }
    Ok(())
}

fn published_pull(
    request: &DispatchV1,
    published: &Value,
    updated: Option<std::num::NonZeroU64>,
) -> Option<router::RunLink> {
    let number = std::num::NonZeroU64::new(published.get("number")?.as_u64()?)?;
    if published.pointer("/base/repo/id")?.as_u64() != Some(request.repository_id)
        || !published
            .pointer("/base/repo/full_name")?
            .as_str()?
            .eq_ignore_ascii_case(&request.repository)
    {
        return None;
    }
    match updated {
        Some(expected) if expected == number => Some(router::RunLink::UpdatedPull(number)),
        Some(_) => None,
        None => Some(router::RunLink::OpenedPull(number)),
    }
}

fn response_sha(value: &Value) -> Result<String> {
    let sha = value
        .get("sha")
        .and_then(Value::as_str)
        .ok_or("missing Git object SHA")?;
    validate_sha(sha)?;
    Ok(sha.to_owned())
}

pub(crate) fn runner_identity(request: &DispatchV1, run_id: &str, attempt: &str) -> Result<Value> {
    if request.version != 2
        || [run_id, attempt].iter().any(|value| {
            value.is_empty()
                || value.len() > 20
                || !value.bytes().all(|byte| byte.is_ascii_digit())
                || value.bytes().all(|byte| byte == b'0')
        })
    {
        return Err("invalid queue identity or action");
    }
    let run_id = run_id.parse::<u64>().map_err(|_| "invalid queue run id")?;
    let attempt = attempt
        .parse::<u64>()
        .map_err(|_| "invalid queue attempt")?;
    if run_id > 9_007_199_254_740_991 || attempt != 1 {
        return Err("invalid queue run identity");
    }
    let generation = request
        .queue_generation
        .as_deref()
        .ok_or("missing queue generation")?;
    if generation.is_empty() {
        return Err("missing queue generation");
    }
    Ok(
        json!({"request_id":request.delivery_id, "generation":generation, "run_id":run_id, "attempt":attempt}),
    )
}

fn queue_body(
    request: &DispatchV1,
    run_id: &str,
    attempt: &str,
    action: &str,
    retry: Option<&Value>,
    timestamp_ms: u128,
) -> Result<Vec<u8>> {
    if !matches!(action, "bind" | "complete") || (retry.is_some() && action != "complete") {
        return Err("invalid queue identity or action");
    }
    let mut body = runner_identity(request, run_id, attempt)?;
    let object = body.as_object_mut().ok_or("invalid queue body")?;
    object.insert("action".into(), json!(action));
    object.insert("timestamp_ms".into(), json!(timestamp_ms));
    if action == "complete" {
        // Calling complete is the native supervisor's attestation, never container input.
        object.insert("containers_destroyed".to_owned(), json!(true));
        object.insert("publication_complete".to_owned(), json!(true));
        // Attests that nothing was published and asks for a fresh run or a quota resumption.
        if let Some(retry) = retry {
            object.insert("retry".to_owned(), retry.clone());
        }
    }
    serde_json::to_vec(&body).map_err(|_| "cannot encode queue request")
}

/// The coordinator's `retry_at` as the dashboard's UTC minute, rounded up so the stated time is
/// never early. The coordinator writes it with `Date.toISOString()`, `YYYY-MM-DDTHH:MM:SS.sssZ`
/// for years 1970 to 9999; any other shape is refused as an invalid queue response, never guessed.
pub(crate) fn retry_minute(at: &str) -> Option<String> {
    let seconds = router::admin::timestamp(at)?;
    let fraction = at
        .get(20..23)
        .is_some_and(|milliseconds| milliseconds != "000");
    Some(router::utc_minute(
        (seconds + u64::from(fraction)).div_ceil(60) * 60,
    ))
}

pub(crate) fn queue_signature(key: &str, body: &[u8]) -> Result<String> {
    let normalized = key.replace("\r\n", "\n");
    let key = normalized.trim();
    if key.is_empty() {
        return Err("missing queue signing key");
    }
    let mut mac =
        Hmac::<Sha256>::new_from_slice(key.as_bytes()).map_err(|_| "invalid queue signing key")?;
    mac.update(body);
    let mut signature = String::from("sha256=");
    for byte in mac.finalize().into_bytes() {
        write!(signature, "{byte:02x}").map_err(|_| "cannot encode queue signature")?;
    }
    Ok(signature)
}

/// Bind before agent access; call `complete` only after confirmed destruction of
/// every agent/verifier container and completion of all publication attempts.
/// Never retry execution after a denied or uncertain bind. Answers the validated response:
/// a grant's retry budgets, or a completion's `retry_at` when a fresh run is scheduled.
pub async fn queue(
    request: &DispatchV1,
    key: &str,
    run_id: &str,
    attempt: &str,
    action: &str,
    retry: Option<&Value>,
) -> Result<Value> {
    let client = Client::builder()
        .https_only(true)
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(60))
        .build()
        .map_err(|_| "cannot construct queue client")?;
    queue_with_client(&client, QUEUE, request, key, run_id, attempt, action, retry).await
}

#[allow(clippy::too_many_arguments)] // The signed identity plus the transport under test.
async fn queue_with_client(
    client: &Client,
    url: &str,
    request: &DispatchV1,
    key: &str,
    run_id: &str,
    attempt: &str,
    action: &str,
    retry: Option<&Value>,
) -> Result<Value> {
    const REQUESTS_MAX: u8 = 3;
    // A replayed completion is answered like the first, including a pending `retry_at`.
    for request_index in 0..REQUESTS_MAX {
        let timestamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|_| "invalid clock")?
            .as_millis();
        let body = queue_body(request, run_id, attempt, action, retry, timestamp)?;
        let signature = queue_signature(key, &body)?;
        let response = client
            .post(url)
            .header("Content-Type", "application/json")
            .header("X-Golem-Signature-256", signature)
            .body(body)
            .send()
            .await;
        let error = match response {
            Err(_) => "queue transport failed; execution denied",
            Ok(response) if response.status().is_success() => {
                let value: Value = serde_json::from_slice(&bounded_body(response, 4096).await?)
                    .map_err(|_| "invalid queue response")?;
                validate_queue_response(action, &value)?;
                return Ok(value);
            }
            Ok(response) => {
                let status = response.status();
                if status == StatusCode::TOO_MANY_REQUESTS {
                    "queue rate limited"
                } else if status.is_server_error() {
                    "queue server error"
                } else if status == StatusCode::UNAUTHORIZED {
                    return Err("queue unauthorized");
                } else if status == StatusCode::CONFLICT {
                    return Err("queue conflict");
                } else {
                    return Err("queue HTTP request denied");
                }
            }
        };
        if request_index + 1 == REQUESTS_MAX {
            return Err(error);
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    Err("queue retry budget exhausted")
}

fn validate_queue_response(action: &str, value: &Value) -> Result<()> {
    let expected = match action {
        "bind" => "granted",
        "complete" => "terminal",
        _ => return Err("invalid queue action"),
    };
    if value.get("state").and_then(Value::as_str) != Some(expected) {
        return Err("queue ownership not confirmed");
    }
    if value
        .get("retry_at")
        .is_some_and(|at| at.as_str().and_then(retry_minute).is_none())
    {
        return Err("invalid queue response");
    }
    Ok(())
}

pub(crate) async fn bounded_body(mut response: Response, maximum: usize) -> Result<Vec<u8>> {
    if response
        .content_length()
        .is_some_and(|length| length > maximum as u64)
    {
        return Err("GitHub response exceeds limit");
    }
    let mut body = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|_| "GitHub response interrupted")?
    {
        if body.len().saturating_add(chunk.len()) > maximum {
            return Err("GitHub response exceeds limit");
        }
        body.extend_from_slice(&chunk);
    }
    Ok(body)
}

#[cfg(test)]
#[path = "github_tests.rs"]
mod tests;

#[cfg(test)]
mod queue_retry_tests {
    #![allow(clippy::unwrap_used, clippy::indexing_slicing)] // Test fixture failures must be loud.
    use super::*;
    use std::{
        io::{Read, Write},
        net::TcpListener,
        thread,
    };

    type Observed = Vec<(String, Vec<u8>)>;

    fn serve(
        responses: Vec<Option<(u16, &'static str)>>,
    ) -> (String, thread::JoinHandle<Observed>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let handle = thread::spawn(move || {
            let mut seen = Vec::new();
            for response in responses {
                let (mut stream, _) = listener.accept().unwrap();
                stream
                    .set_read_timeout(Some(Duration::from_secs(3)))
                    .unwrap();
                let mut bytes = Vec::new();
                let (end, length) = loop {
                    let mut chunk = [0; 2048];
                    let count = stream.read(&mut chunk).unwrap();
                    assert!(count > 0 && bytes.len() + count < 65536);
                    bytes.extend_from_slice(&chunk[..count]);
                    if let Some(index) = bytes.windows(4).position(|v| v == b"\r\n\r\n") {
                        let end = index + 4;
                        let headers = String::from_utf8_lossy(&bytes[..end]);
                        let length = headers
                            .lines()
                            .find_map(|line| {
                                line.to_ascii_lowercase()
                                    .strip_prefix("content-length:")
                                    .map(|value| value.trim().parse::<usize>().unwrap())
                            })
                            .unwrap();
                        if bytes.len() >= end + length {
                            break (end, length);
                        }
                    }
                };
                let headers = String::from_utf8(bytes[..end].to_vec()).unwrap();
                seen.push((headers, bytes[end..end + length].to_vec()));
                if let Some((status, body)) = response {
                    write!(stream, "HTTP/1.1 {status} Test\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
                }
            }
            seen
        });
        (url, handle)
    }

    fn request() -> DispatchV1 {
        let mut request = crate::tests::request();
        request.version = 2;
        request.queue_generation = Some("23456789-1234-1234-1234-123456789abc".into());
        request
    }

    #[tokio::test]
    async fn retries_transient_failures_with_fresh_signed_numeric_wire_and_same_identity() {
        let (url, seen) = serve(vec![
            None,
            Some((429, "secret")),
            Some((200, r#"{"state":"granted"}"#)),
        ]);
        let client = Client::builder()
            .no_proxy()
            .timeout(Duration::from_secs(3))
            .build()
            .unwrap();
        let request = request();
        queue_with_client(&client, &url, &request, "key", "123", "1", "bind", None)
            .await
            .unwrap();
        let seen = seen.join().unwrap();
        assert_eq!(seen.len(), 3);
        let mut timestamps = Vec::new();
        for (headers, body) in seen {
            let value: Value = serde_json::from_slice(&body).unwrap();
            assert_eq!(value["request_id"], request.delivery_id);
            assert_eq!(
                value["generation"],
                request.queue_generation.as_deref().unwrap()
            );
            assert_eq!(value["run_id"], json!(123));
            assert_eq!(value["attempt"], json!(1));
            assert_eq!(value["action"], "bind");
            timestamps.push(value["timestamp_ms"].as_u64().unwrap());
            let signature = queue_signature("key", &body).unwrap();
            assert!(headers.lines().any(|line| {
                line.eq_ignore_ascii_case(&format!("x-golem-signature-256: {signature}"))
            }));
        }
        assert!(timestamps.windows(2).all(|pair| pair[0] < pair[1]));
    }

    #[tokio::test]
    async fn retries_are_bounded_and_denials_never_retry_or_disclose_body() {
        let client = Client::builder()
            .no_proxy()
            .timeout(Duration::from_secs(3))
            .build()
            .unwrap();
        for (responses, expected) in [
            (vec![None; 3], "queue transport failed; execution denied"),
            (vec![Some((503, "private body")); 3], "queue server error"),
            (vec![Some((429, "private body")); 3], "queue rate limited"),
            (vec![Some((401, "private body"))], "queue unauthorized"),
            (vec![Some((409, "private body"))], "queue conflict"),
            (
                vec![Some((403, "private body"))],
                "queue HTTP request denied",
            ),
            (
                vec![Some((200, r#"{"state":"denied"}"#))],
                "queue ownership not confirmed",
            ),
        ] {
            let count = responses.len();
            let (url, seen) = serve(responses);
            assert_eq!(
                queue_with_client(
                    &client,
                    &url,
                    &request(),
                    "key",
                    "123",
                    "1",
                    "complete",
                    None
                )
                .await,
                Err(expected)
            );
            let seen = seen.join().unwrap();
            assert_eq!(seen.len(), count);
            let body: Value = serde_json::from_slice(&seen[0].1).unwrap();
            assert_eq!(body["containers_destroyed"], true);
            assert_eq!(body["publication_complete"], true);
            assert_eq!(body["run_id"], json!(123));
            assert_eq!(body["attempt"], json!(1));
            assert!(body.get("retry").is_none());
        }
    }

    #[tokio::test]
    async fn completion_carries_a_retry_and_returns_only_a_well_formed_retry_time() {
        let client = Client::builder()
            .no_proxy()
            .timeout(Duration::from_secs(3))
            .build()
            .unwrap();
        let retry = json!({"class":"quota","resume_at":1_900_000_000});
        for (answer, expected) in [
            (
                r#"{"state":"terminal","retry_at":"2026-11-20T10:05:00.000Z"}"#,
                Ok(Some("2026-11-20T10:05Z")),
            ),
            (r#"{"state":"terminal"}"#, Ok(None)),
            (
                r#"{"state":"terminal","retry_at":1900000000}"#,
                Err("invalid queue response"),
            ),
            (
                r#"{"state":"terminal","retry_at":"2026-02-30T10:05:00.000Z"}"#,
                Err("invalid queue response"),
            ),
        ] {
            let (url, seen) = serve(vec![Some((200, answer))]);
            let result = queue_with_client(
                &client,
                &url,
                &request(),
                "key",
                "123",
                "1",
                "complete",
                Some(&retry),
            )
            .await;
            assert_eq!(
                result.map(|value| value
                    .get("retry_at")
                    .and_then(Value::as_str)
                    .and_then(retry_minute)),
                expected.map(|minute| minute.map(str::to_owned))
            );
            let seen = seen.join().unwrap();
            let body: Value = serde_json::from_slice(&seen[0].1).unwrap();
            assert_eq!(body["retry"], retry);
            assert_eq!(body["action"], "complete");
        }
        assert_eq!(
            queue_body(&request(), "123", "1", "bind", Some(&retry), 1),
            Err("invalid queue identity or action"),
            "only a completion asks for a retry"
        );
    }

    #[test]
    fn retry_minutes_round_up_so_the_dashboard_is_never_early() {
        for (at, minute) in [
            ("2026-11-20T10:05:00.000Z", Some("2026-11-20T10:05Z")),
            ("2026-11-20T10:05:00.001Z", Some("2026-11-20T10:06Z")),
            ("2026-12-31T23:59:30.000Z", Some("2027-01-01T00:00Z")),
            ("2026-11-20T10:05:00Z", Some("2026-11-20T10:05Z")),
            ("2026-11-20 10:05", None),
            ("", None),
        ] {
            assert_eq!(retry_minute(at).as_deref(), minute, "{at}");
        }
    }
}
