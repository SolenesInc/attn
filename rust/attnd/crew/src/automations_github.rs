use std::collections::HashMap;
use std::sync::Arc;
use std::time::SystemTime;

use attn_asks::automation::{
    DefinitionSpec, PullRequestInput, effective, parse_pull_request_input, parse_pull_request_url,
};
use attn_foundation::command::HandlerError;
use attn_git::git::parse_identity;
use attn_git::github::{Client, PullRequestSnapshot};
use attn_protocol::{PR, PRRole};
use attn_rt::golang::quote;
use attn_rt::golang::text::equal_fold;
use attn_rt::{CancelCtx, golang, pausepoint};
use attn_store::{
    AUTOMATION_CANCEL_REASON_REVIEW_WITHDRAWN, AUTOMATION_RUN_STATE_CANCELLED,
    AUTOMATION_RUN_STATE_PENDING, AutomationDefinition, AutomationReviewRequestCandidate,
    AutomationReviewRequestObservation, AutomationRun,
};

use crate::automations::{RunAsked, no_such_automation};
use crate::automations_broadcast::automation_changed;
use crate::automations_deliver::failure_comment;
use crate::joined;
use crate::prelude::*;
use attnd_base::crew::failed;
use attnd_base::pausepoints::AUTOMATION_REVIEW_BATCH_SETTLED;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;

const WITHDRAWN: &str = "GitHub review request withdrawn before delivery";

fn run_input(
    host: &str,
    owner: &str,
    repository: &str,
    found: PullRequestSnapshot,
) -> PullRequestInput {
    PullRequestInput {
        provider: "github".into(),
        host: host.into(),
        owner: owner.into(),
        repository: repository.into(),
        number: found.number,
        url: found.url.strip_suffix('/').unwrap_or(&found.url).into(),
        title: found.title,
        body: found.body,
        author: found.author,
        draft: found.draft,
        state: found.state,
        head_sha: found.head_sha,
        head_ref: found.head_ref,
        head_repository: found.head_repository,
        base_sha: found.base_sha,
        base_ref: found.base_ref,
    }
}

/// The review requests that GitHub showed for one automation.
struct ReviewBatch {
    host: String,
    client: Arc<Client>,
    definition: AutomationDefinition,
    spec: DefinitionSpec,
    candidates: Vec<AutomationReviewRequestCandidate>,
    pull_requests: HashMap<String, PR>,
    observed_at: SystemTime,
}

fn asks_for_review(pr: &PR) -> bool {
    !pr.approved_by_me
        && pr.role == PRRole::Reviewer
        && pr.reason == "review_needed"
        && pr.state == "waiting"
}

#[methods]
impl Daemon {
    pub(super) async fn run_automation_on_pull_request(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        asked: RunAsked<'_>,
        url: &str,
    ) -> Result<AutomationRun, HandlerError> {
        let RunAsked { id, request, .. } = asked;
        if request.trim().is_empty() {
            return Err("request_id is required".into());
        }
        let definition = self
            .store
            .for_profile(asked.scope)
            .automation_definition(id)
            .await?;
        let definition = definition.ok_or_else(|| no_such_automation(id))?;
        if let Some(existing) = self.store.manual_automation_run(id, request).await? {
            const MISSING: &str = "existing automation occurrence missing";
            let occurrence = self
                .store
                .automation_occurrence(&existing.occurrence_id)
                .await;
            let occurrence = occurrence.map_err(|err| format!("{MISSING}\n{err}"))?;
            let input = occurrence.ok_or(MISSING)?.payload_json;
            return self.run_automation(ctx, asked, &input).await;
        }
        let spec: DefinitionSpec = serde_json::from_str(&definition.spec_json)?;
        if spec.location.kind != "repository_worktree" {
            return Err(
                "a pull request runs only an automation whose location is repository_worktree"
                    .into(),
            );
        }
        let (at, number) = parse_pull_request_url(url)?;
        let client = self.repositories.github.clients.get(&at.host);
        let client =
            client.ok_or_else(|| format!("GitHub host {} is not authenticated", at.host))?;
        let repository = format!("{}/{}", at.owner, at.name);
        let found = client
            .fetch_pull_request_snapshot(&repository, number)
            .await?;
        if found.number != number || !equal_fold(&found.base_repository, &repository) {
            return Err("GitHub response does not match requested pull request".into());
        }
        if found.state != "open" {
            let why = format!(
                "pull request is {}; only open pull requests can be reviewed",
                found.state
            );
            return Err(why.into());
        }
        let input = golang::json(&run_input(&at.host, &at.owner, &at.name, found))?;
        parse_pull_request_input(&input)?;
        self.run_automation(ctx, asked, &input).await
    }

    /// Starts the automations that wait for the review requests that GitHub shows now.
    pub async fn observe_github_review_requests(
        self: &Arc<Self>,
        host: &str,
        prs: &[PR],
        observed_at: SystemTime,
    ) {
        if self.move_holds_agents().is_some() {
            return;
        }
        let Some(_held) = self.life.hold("observeGitHubReviewRequests") else {
            return;
        };
        let definitions = match self
            .store
            .across_profiles("daemon-wide GitHub review trigger scans all automations")
            .automation_definitions()
            .await
        {
            Ok(definitions) => definitions,
            Err(err) => {
                return self.logf(&format!(
                    "automation GitHub observation list definitions: {err}"
                ));
            }
        };
        let Some(client) = self.repositories.github.clients.get(host) else {
            return;
        };
        for definition in definitions {
            if !definition.enabled {
                continue;
            }
            let id = definition.id;
            let spec: DefinitionSpec = match serde_json::from_str(&definition.spec_json) {
                Ok(spec) => spec,
                Err(err) => {
                    self.logf(&format!("automation GitHub observation parse {id}: {err}"));
                    continue;
                }
            };
            if spec.trigger.kind != "github_review_requested" {
                continue;
            }
            let mut pull_requests = HashMap::new();
            let mut observations = Vec::new();
            for pr in prs.iter().filter(|pr| asks_for_review(pr)) {
                let Ok(identity) = parse_identity(&format!("{host}/{}", pr.repo)) else {
                    continue;
                };
                let identity = identity.to_string();
                let subject_key = format!("{identity}#{}", pr.number);
                if !spec.trigger.repositories.matches(&identity)
                    || pull_requests.contains_key(&subject_key)
                {
                    continue;
                }
                pull_requests.insert(subject_key.clone(), pr.clone());
                observations.push(AutomationReviewRequestObservation {
                    subject_key,
                    head_sha: pr.head_sha.clone().unwrap_or_default(),
                });
            }
            let candidates = self.reconcile_review_requests(id, host, observations, observed_at);
            let candidates = match candidates.await {
                Ok(candidates) => candidates,
                Err(err) => {
                    self.logf(&format!(
                        "automation GitHub observation reconcile {id}: {err}"
                    ));
                    continue;
                }
            };
            if candidates.is_empty() {
                continue;
            }
            let batch = ReviewBatch {
                host: host.into(),
                client: client.clone(),
                definition,
                spec,
                candidates,
                pull_requests,
                observed_at,
            };
            let d = self.clone();
            self.spawn_at_home("deliverGitHubReviewRequests", |home| async move {
                d.deliver_review_requests(&home, batch).await;
                pausepoint::done(AUTOMATION_REVIEW_BATCH_SETTLED, None).await;
            });
        }
    }

    async fn deliver_review_requests(self: &Arc<Self>, home: &CancelCtx, mut batch: ReviewBatch) {
        let id = batch.definition.id;
        for candidate in std::mem::take(&mut batch.candidates) {
            if home.err().is_some() {
                return;
            }
            let Some(pr) = batch.pull_requests.get(&candidate.subject_key) else {
                continue;
            };
            match self
                .store
                .for_profile(&batch.definition.profile_id)
                .automation_definition(id)
                .await
            {
                Ok(Some(latest))
                    if latest.enabled && latest.spec_json == batch.definition.spec_json =>
                {
                    batch.definition = latest;
                }
                Ok(_) => return,
                Err(err) => {
                    return self.logf(&format!("automation GitHub observation reload {id}: {err}"));
                }
            }
            let subject = &candidate.subject_key;
            let run = match self.claim_review_request(&batch, &candidate, pr).await {
                Ok(Some(run)) => run,
                Ok(None) => continue,
                Err(err) => {
                    self.logf(&format!("automation GitHub observation {subject}: {err}"));
                    continue;
                }
            };
            self.announce_committed().await;
            if let Err(err) = self.deliver_unattended_run(&run.id).await {
                self.logf(&format!(
                    "automation GitHub observation deliver {subject}: {err}"
                ));
            }
        }
    }

    async fn claim_review_request(
        &self,
        batch: &ReviewBatch,
        candidate: &AutomationReviewRequestCandidate,
        pr: &PR,
    ) -> Result<Option<AutomationRun>, HandlerError> {
        let (id, subject) = (batch.definition.id, &candidate.subject_key);
        let (cycle, head) = (candidate.cycle, &candidate.head_sha);
        let needs = self
            .store
            .automation_review_request_head_needs_claim(id, subject, cycle, head);
        if !needs
            .await
            .map_err(|err| failed("recheck claim", err.into()))?
        {
            return Ok(None);
        }
        let released = self
            .release_continuity_from_another_machine(id, subject)
            .await;
        released.map_err(|err| failed("release continuity from another machine", err))?;
        let Some((owner, repository)) = pr
            .repo
            .split_once('/')
            .filter(|(_, name)| !name.contains('/'))
        else {
            return Err(format!("invalid repository {}", quote(&pr.repo)).into());
        };
        let found = batch
            .client
            .fetch_pull_request_snapshot(&pr.repo, pr.number)
            .await;
        let found = found.map_err(|err| failed("fetch pull request", err.into()))?;
        if found.number != pr.number
            || !equal_fold(&found.base_repository, &pr.repo)
            || found.state != "open"
            || found.draft
        {
            return Err("ignored mismatched pull request snapshot".into());
        }
        let payload = golang::json(&run_input(&batch.host, owner, repository, found))?;
        parse_pull_request_input(&payload)
            .map_err(|err| format!("invalid pull request snapshot: {err}"))?;
        let revision = batch.definition.revision;
        let snapshot = effective(&batch.spec, revision)
            .map_err(|err| format!("build effective definition: {err}"))?;
        let reservation = self.new_automation_reservation(&snapshot).await;
        let reservation = reservation.map_err(|err| failed("reserve run", err))?;
        let snapshot = golang::json(&snapshot)?;
        let claimed = self.store.claim_github_review_automation_run(
            id,
            subject,
            cycle,
            revision,
            &payload,
            &snapshot,
            batch.observed_at,
            reservation,
            automation_changed(id),
        );
        let (run, _) = claimed
            .await
            .map_err(|err| failed("claim run", err.into()))?;
        Ok(run)
    }

    /// Delivers a run that nobody waits for, unless it got to its end meanwhile.
    pub(super) async fn deliver_unattended_run(
        self: &Arc<Self>,
        run: &str,
    ) -> Result<(), HandlerError> {
        let _automations = self.crew.automations.lock().await;
        match self
            .store
            .across_profiles("deliver unattended automation run by id")
            .automation_run(run)
            .await?
        {
            Some(run) if run.state == AUTOMATION_RUN_STATE_PENDING => {
                self.deliver_or_fail(&CancelCtx::background(), &run).await
            }
            _ => Ok(()),
        }
    }

    async fn reconcile_review_requests(
        self: &Arc<Self>,
        id: i64,
        host: &str,
        observations: Vec<AutomationReviewRequestObservation>,
        observed_at: SystemTime,
    ) -> Result<Vec<AutomationReviewRequestCandidate>, HandlerError> {
        let _automations = self.crew.automations.lock().await;
        self.save_launched_runs().await?;
        self.settle_withdrawn_runs(id, host).await?;
        let candidates = self
            .store
            .reconcile_automation_review_request_heads(id, host, observations, observed_at)
            .await?;
        self.settle_withdrawn_runs(id, host).await?;
        Ok(candidates)
    }

    async fn settle_withdrawn_runs(
        self: &Arc<Self>,
        id: i64,
        host: &str,
    ) -> Result<(), HandlerError> {
        let withdrawn = self
            .store
            .withdrawn_github_review_undelivered_runs(id, host);
        let mut failures = Vec::new();
        for run in withdrawn.await? {
            failures.extend(self.settle_withdrawn_run(&run).await.err());
        }
        joined(failures)
    }

    async fn settle_withdrawn_run(
        self: &Arc<Self>,
        run: &AutomationRun,
    ) -> Result<(), HandlerError> {
        if run.state == AUTOMATION_RUN_STATE_PENDING && run.launched_at.is_some() {
            if let Err(err) = self.deliver_or_fail(&CancelCtx::background(), run).await {
                self.logf(&format!(
                    "automation deliver started reviewer {}: {err}",
                    run.id
                ));
            }
            return Ok(());
        }
        let why = AUTOMATION_CANCEL_REASON_REVIEW_WITHDRAWN;
        if run.state == AUTOMATION_RUN_STATE_CANCELLED && run.cancel_reason == why {
            let comment = failure_comment(run, WITHDRAWN);
            return self.record_automation_outcome(run, &comment).await;
        }
        self.cancel_automation_run(run, why, WITHDRAWN).await
    }
}
