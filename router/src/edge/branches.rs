//! A signed close event is a lease on one commit, not permission to delete a branch name.
use super::{
    Env, EventDelivery, EventWork, Github, Golem, JsFuture, Method, OPS, ORGANIZATION, Result,
    Value, delete_leased_branch, failure, json, string, valid_sha,
};

pub(super) struct Closure {
    number: u64,
    golem: String,
    branch: String,
    head: String,
    closed_at: String,
}

impl Closure {
    fn from_pull(pull: &Value, repository_id: u64) -> Option<Self> {
        let number = pull.get("number")?.as_u64().filter(|n| *n > 0)?;
        let branch = pull.pointer("/head/ref")?.as_str()?;
        let head = pull.pointer("/head/sha")?.as_str()?;
        let closed_at = pull.get("closed_at")?.as_str()?;
        let marker = pull.get("body")?.as_str()?.lines().next()?;
        let golem = marker
            .strip_prefix(&format!(
                "<!-- isp-golem-xiv repository={repository_id} golem="
            ))?
            .strip_suffix(" -->")?;
        (pull.get("state")? == "closed"
            && !closed_at.is_empty()
            && closed_at.len() <= 40
            && pull.pointer("/user/login")?.as_str()? == crate::BOT
            && pull.pointer("/head/repo/id")?.as_u64()? == repository_id
            && pull.pointer("/base/repo/id")?.as_u64()? == repository_id
            && pull.pointer("/base/ref")?.as_str()? != branch
            && crate::valid_branch(branch)
            && valid_sha(head)
            && crate::valid_golem_name(golem))
        .then(|| Self {
            number,
            golem: golem.into(),
            branch: branch.into(),
            head: head.into(),
            closed_at: closed_at.into(),
        })
    }

    pub(super) fn from_event(bytes: &[u8], delivery: &EventDelivery) -> Option<Self> {
        let event: Value = serde_json::from_slice(bytes).ok()?;
        let candidate = Self::from_pull(event.get("pull_request")?, delivery.repository.id)?;
        (event.get("number")?.as_u64()? == candidate.number).then_some(candidate)
    }

    pub(super) fn assigned(&self, golems: &[Golem]) -> bool {
        let mut owners = golems.iter().filter(|g| g.branch() == self.branch);
        owners
            .next()
            .is_some_and(|g| g.name == self.golem && g.errors.is_empty())
            && owners.next().is_none()
    }

    pub(super) async fn finish(
        &self,
        env: &Env,
        github: &Github,
        work: &EventWork,
        info: &Value,
        assigned: bool,
    ) {
        let repository = &work.delivery.repository.full_name;
        let status = if assigned {
            self.retire(env, github, repository, info)
                .await
                .unwrap_or("cleanup unconfirmed; inspect the branch and its open PRs")
        } else {
            "branch not uniquely assigned to this golem"
        };
        worker::console_log!(
            "golem branch close: delivery={}; {}",
            work.delivery_id,
            status
        );
        if !matches!(
            status,
            "retired" | "branch already absent" | "close no longer current"
        ) && self.report(github, repository, status).await.is_err()
        {
            worker::console_error!(
                "golem branch close comment unavailable; delivery={}",
                work.delivery_id
            );
        }
    }

    async fn report(&self, github: &Github, repository: &str, status: &str) -> Result<()> {
        let body = format!(
            "Branch cleanup for `{}`: {status}. Expected closing commit: `{}`. Inspect the branch before reusing its name.",
            self.branch, self.head
        );
        github
            .post(
                &format!("/repos/{repository}/issues/{}/comments", self.number),
                json!({"body":body}),
            )
            .await?;
        Ok(())
    }

    pub(super) async fn retire(
        &self,
        env: &Env,
        github: &Github,
        repository: &str,
        info: &Value,
    ) -> Result<&'static str> {
        let id = info
            .get("id")
            .and_then(Value::as_u64)
            .ok_or_else(|| failure("missing repository identity"))?;
        if repository == OPS
            || self.branch == crate::ONBOARDING_BRANCH
            || string(info, "default_branch")? == self.branch
        {
            return Ok("protected repository or default branch");
        }
        let (status, branch) = github
            .call(
                Method::Get,
                &format!(
                    "/repos/{repository}/branches/{}",
                    self.branch.replace('/', "%2F")
                ),
                None,
            )
            .await?;
        if status == 404 {
            return Ok("branch already absent");
        }
        if status != 200
            || branch.get("name").and_then(Value::as_str) != Some(&self.branch)
            || branch.get("protected").and_then(Value::as_bool) != Some(false)
            || branch.pointer("/commit/sha").and_then(Value::as_str) != Some(&self.head)
        {
            return Ok("branch protected, moved or unreadable");
        }
        if branch
            .pointer("/commit/author/login")
            .and_then(Value::as_str)
            != Some(crate::BOT)
            || branch
                .pointer("/commit/commit/verification/verified")
                .and_then(Value::as_bool)
                != Some(true)
        {
            return Ok("closing tip is not a verified golem commit");
        }
        // A PR from a later cycle or a reopened PR is not evidence for this close event.
        let pulls = github.get(&format!("/repos/{repository}/pulls?state=all&head={ORGANIZATION}:{}&sort=created&direction=desc&per_page=1",self.branch)).await?;
        let current = pulls
            .as_array()
            .filter(|p| p.len() == 1)
            .and_then(|p| Self::from_pull(p.first()?, id));
        if !current.is_some_and(|p| {
            p.number == self.number
                && p.branch == self.branch
                && p.head == self.head
                && p.golem == self.golem
                && p.closed_at == self.closed_at
        }) {
            return Ok("close no longer current");
        }
        for filter in [
            format!("head={ORGANIZATION}:{}", self.branch),
            format!("base={}", self.branch),
        ] {
            let open = github
                .get(&format!(
                    "/repos/{repository}/pulls?state=open&{filter}&per_page=1"
                ))
                .await?;
            if !open.as_array().is_some_and(Vec::is_empty) {
                return Ok("open pull request uses branch");
            }
        }
        let scoped = Github::installation_with(
            env,
            json!({"repository_ids":[id],"permissions":{"contents":"write"}}),
        )
        .await?;
        let result = JsFuture::from(delete_leased_branch(
            repository,
            &self.branch,
            &self.head,
            &scoped.token,
        ))
        .await
        .map_err(|_| failure("leased branch deletion unconfirmed"))?;
        if result.as_bool() == Some(true) {
            Ok("retired")
        } else {
            Ok("branch absent or moved before delete")
        }
    }
}
