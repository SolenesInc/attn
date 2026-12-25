use std::sync::Arc;

use attn_asks::automation::{
    ContinuationContract, DefinitionSpec, DeliveryResult, EffectiveLaunch, Snapshot, WorkRequest,
    parse_pull_request_input,
};
use attn_foundation::command::HandlerError;
use attn_foundation::crashpoint;
use attn_foundation::sessionref::short;
use attn_foundation::who::Party;
use attn_harness::harness::{Kind, LaunchRequest, Lifetime, Reason};
use attn_protocol::SpawnSessionMessage;
use attn_protocol::go_values::{LAUNCH_DESKTOP_KIND_AUTOMATION, MAX_NOTE_BYTES, STATUS_GROWING};
use attn_rt::CancelCtx;
use attn_rt::golang::{filepath, parse_rfc3339, quote};
use attn_store::{
    AUTOMATION_CANCEL_REASON_REVIEW_WITHDRAWN, AUTOMATION_RUN_STATE_CANCELLED,
    AUTOMATION_RUN_STATE_PENDING, AutomationRun, SessionExitScreen,
};
use attn_transcript::prompts::render_text;

use super::automations_deliver::{TriedAgain, context_of};
use super::automations_seed::review_names;
use crate::daemon::Daemon;
use crate::garden::ReopenPlan;
use crate::sessions::{LaunchOutcome, LaunchPlacement, LaunchWatch, SpawnPolicy};

const LAUNCH_CONFIRMED: &str = "automation-launch-confirmed";

/// How much of an agent's last screen an error or a note repeats.
const SCREEN_MAX_BYTES: usize = MAX_NOTE_BYTES as usize / 2;

/// The end of a screen, which says why the agent ended.
fn screen_tail(text: &str) -> String {
    let text = text.trim_end_matches('\n');
    let Some(over) = text
        .len()
        .checked_sub(SCREEN_MAX_BYTES)
        .filter(|&over| over > 0)
    else {
        return text.into();
    };
    let kept = String::from_utf8_lossy(&text.as_bytes()[over..]);
    format!("[first {over} bytes omitted]\n{kept}")
}

fn launch_exit_error(agent: &str, session: &str, exit: &SessionExitScreen) -> HandlerError {
    let code = match &exit.exit_signal[..] {
        "" => format!("code {}", exit.exit_code),
        signal => format!("code {} ({signal})", exit.exit_code),
    };
    let session = short(session);
    let mut why = format!("{agent} exited with {code} before its first turn (session {session})");
    if exit.exit_code != 0 || !exit.exit_signal.is_empty() {
        why += &format!("; `attn agent peek {session}` shows what it left");
    }
    let text = exit.text.trim_end_matches('\n');
    if !text.is_empty() {
        why += "\nscreen at exit:";
        for line in text.split('\n') {
            why += &format!("\n  {line}");
        }
    }
    why.trim_end_matches('\n').into()
}

fn placement(request: &WorkRequest) -> LaunchPlacement {
    LaunchPlacement {
        kind: LAUNCH_DESKTOP_KIND_AUTOMATION.into(),
        item_id: request.definition_id.to_string(),
        ..LaunchPlacement::default()
    }
}

impl Daemon {
    /// Refuses a run whose thread is not the one it was claimed for.
    pub(super) async fn require_continuation_holds(
        &self,
        request: &WorkRequest,
    ) -> Result<(), HandlerError> {
        if request.continuity_key.is_empty() {
            return Ok(());
        }
        let (definition, key) = (request.definition_id, &request.continuity_key);
        let binding = self
            .store
            .active_automation_continuity_binding(definition, key);
        let binding = binding
            .await?
            .ok_or("automation continuity binding missing")?;
        let session = &request.ids.session_id;
        if binding.seed_id != request.ids.seed_id || binding.session_id[..] != session[..] {
            return Err("automation run does not match its continuity binding".into());
        }
        let Some(origin) = self.automation_continuation_origin(request).await? else {
            return Ok(());
        };
        let snapshot: Snapshot = serde_json::from_str(&origin.snapshot_json)
            .map_err(|err| format!("continuity origin snapshot: {err}"))?;
        let contract =
            ContinuationContract::new(&request.prompt, &request.launch, &request.location);
        if snapshot.continuation_contract() != contract {
            return Err("automation reviewer contract changed; refusing to reuse a session with stale instructions".into());
        }
        if request.provider == "github" {
            let was = self.continuity_origin_pull_request(&origin).await?;
            let is = parse_pull_request_input(context_of(request))?;
            if was.subject_key() != is.subject_key() || is.subject_key() != *key {
                return Err("automation reviewer pull-request identity changed; refusing to reuse its session".into());
            }
        }
        if self.automation_session_opens(Some(&origin), session).await
            || self.session_live(session).await
        {
            return Ok(());
        }
        self.require_automation_session_resumes(request).await
    }

    async fn require_automation_session_resumes(
        &self,
        request: &WorkRequest,
    ) -> Result<(), HandlerError> {
        let resume = self.store.resume_session_id(&request.ids.session_id).await;
        let resume = resume.trim();
        if resume.is_empty() {
            return Err("reviewer continuity cannot resume the stopped session without a recorded transcript".into());
        }
        match self.conversation_ready(&request.launch.agent, resume).await {
            true => Ok(()),
            false => Err("reviewer continuity transcript is unavailable; refusing an unattended fresh session".into()),
        }
    }

    /// Whether the run is the first of its session, which starts then and is not reopened.
    async fn automation_session_opens(
        &self,
        origin: Option<&AutomationRun>,
        session: &str,
    ) -> bool {
        let Some(origin) = origin else {
            return true;
        };
        let withdrawn = origin.state == AUTOMATION_RUN_STATE_CANCELLED
            && origin.cancel_reason == AUTOMATION_CANCEL_REASON_REVIEW_WITHDRAWN;
        withdrawn || self.store.session_ledger_entry(session).await.is_none()
    }

    /// Has the agent of a run going, and gives the watch of its first turn when that turn proves the launch.
    pub(super) async fn ensure_automation_session(
        self: &Arc<Self>,
        run: &AutomationRun,
        request: &WorkRequest,
        directory: &str,
    ) -> Result<Option<LaunchWatch>, HandlerError> {
        let valid = request.launch.validate();
        valid.map_err(|err| format!("invalid unattended launch contract: {err}"))?;
        let origin = self.automation_continuation_origin(request).await?;
        let session = &request.ids.session_id;
        if let Some(existing) = self.store.session_ledger_entry(session).await
            && (filepath::clean(&existing.directory) != filepath::clean(directory)
                || existing.agent != request.launch.agent)
        {
            return Err("persisted session does not match automation snapshot".into());
        }
        let input = self.automation_occurrence_input(request).await?;
        let opens = self
            .automation_session_opens(origin.as_ref(), session)
            .await;
        if opens && self.confirms_first_turn(&request.launch) {
            let confirmed =
                self.ensure_confirmed_automation_session(run, request, directory, &input);
            return confirmed.await.map(Some);
        }
        if run.launched_at.is_some() || self.session_live(session).await {
            return Ok(None);
        }
        match opens {
            true => {
                self.start_automation_session(request, directory, &input)
                    .await?
            }
            false => self.reopen_automation_session(request, directory).await?,
        }
        Ok(None)
    }

    async fn ensure_confirmed_automation_session(
        self: &Arc<Self>,
        run: &AutomationRun,
        request: &WorkRequest,
        directory: &str,
        input: &str,
    ) -> Result<LaunchWatch, HandlerError> {
        let session = &request.ids.session_id;
        let watches = self.sessions.launch_watches();
        let launch = watches.watch(session);
        let exit = self
            .store
            .session_exit_screen(session)
            .await
            .filter(|exit| {
                parse_rfc3339(&exit.exited_at).is_some_and(|exited| exited >= run.created_at)
            });
        if self.session_live(session).await {
            if self.launch_reported(session).await {
                self.note_launch_started(session);
            }
        } else if let Some(exit) = exit {
            match self.launch_reported(session).await {
                true => self.note_launch_started(session),
                false => watches.resolve(session, LaunchOutcome::Exited(exit)),
            }
        } else if run.launched_at.is_some() && self.launch_reported(session).await {
            self.note_launch_started(session);
        } else if let Err(err) = self
            .start_automation_session(request, directory, input)
            .await
        {
            watches.forget(session, &launch);
            return Err(err);
        }
        Ok(launch)
    }

    fn confirms_first_turn(&self, launch: &EffectiveLaunch) -> bool {
        let facts = self.facts_or_none(&launch.agent, Kind::Terminal);
        if facts.signals.confirms_first_turn {
            return true;
        }
        let mut asked = LaunchRequest::new(Reason::Start, "");
        asked.lifetime = Some(Lifetime::InServer);
        asked.unattended = launch.clone();
        let planned = self.adapter_of(&launch.agent, Kind::Terminal).plan(&asked);
        planned.is_ok_and(|planned| planned.lifetime == Lifetime::InServer)
    }

    async fn launch_reported(&self, session: &str) -> bool {
        let view = self.session_runtime_view(session).await;
        if view.is_some_and(|view| view.first_report_at.is_some()) {
            return true;
        }
        let conversation = self.store.resume_session_id(session).await;
        let conversation = conversation.trim();
        !conversation.is_empty()
            && !self
                .terminals
                .of(session)
                .iter()
                .any(|terminal| terminal == conversation)
    }

    async fn reopen_automation_session(
        self: &Arc<Self>,
        request: &WorkRequest,
        directory: &str,
    ) -> Result<(), HandlerError> {
        self.refuse_disabled_automation(request.definition_id)
            .await?;
        self.require_automation_session_resumes(request).await?;
        let session = &request.ids.session_id;
        let intent = self.store.launch_intent(session).await.ok_or(
            "reviewer continuity cannot restore the stopped session without its ledger launch intent",
        )?;
        let valid = intent.unattended_launch.with_legacy_defaults().validate();
        valid.map_err(|err| {
            format!("reviewer continuity ledger launch contract is invalid: {err}")
        })?;
        let ctx = CancelCtx::background();
        let maintenance = &self.repositories.maintenance;
        let protection = maintenance.protect_from_automatic_cleanup(&ctx).await;
        let start = self
            .admit_session_directory(&ctx, session, directory)
            .await?;
        let plan = ReopenPlan {
            session: session[..].into(),
            start,
            label: session_label(request),
            profile: request.ids.profile_id.clone(),
            starts_launching: false,
        };
        self.reopen_session_runtime(&protection, plan).await?;
        self.announce_automation_launch(request).await;
        Ok(())
    }

    async fn announce_automation_launch(&self, request: &WorkRequest) {
        let (id, session) = (
            request.definition_id.to_string(),
            request.ids.session_id[..].into(),
        );
        let kind = LAUNCH_DESKTOP_KIND_AUTOMATION;
        self.announce_background_launch(kind, &id, &session, "automation")
            .await;
    }

    async fn start_automation_session(
        self: &Arc<Self>,
        request: &WorkRequest,
        directory: &str,
        input: &str,
    ) -> Result<(), HandlerError> {
        self.refuse_disabled_automation(request.definition_id)
            .await?;
        let prompt = self.automation_session_prompt(request, input).await?;
        let launch = &request.launch;
        let message = SpawnSessionMessage {
            id: request.ids.session_id.clone(),
            cwd: directory.into(),
            profile_id: request.ids.profile_id.clone(),
            agent: launch.agent.clone(),
            cols: 80,
            rows: 24,
            label: Some(session_label(request)),
            initial_prompt: Some(prompt),
            model: Some(launch.model.clone()),
            effort: Some(launch.effort.clone()),
            executable: Some(launch.executable.clone()),
            ..SpawnSessionMessage::default()
        };
        let policy = SpawnPolicy {
            unattended_launch: launch.clone(),
            launch_placement: Some(placement(request)),
            ..SpawnPolicy::default()
        };
        Box::pin(self.run_spawn_pipeline(message, policy, None)).await?;
        self.announce_automation_launch(request).await;
        Ok(())
    }

    /// The automation's name, and whether its sessions show in the automations queue.
    pub(super) async fn automation_definition_now(&self, id: i64) -> (String, bool) {
        match self.store.automation_definition(id).await {
            Ok(Some(definition)) => {
                let spec = serde_json::from_str::<DefinitionSpec>(&definition.spec_json);
                let queue = spec.is_ok_and(|spec| spec.runs_in_automations_queue());
                (definition.name, queue)
            }
            _ => (format!("Automation {id}"), false),
        }
    }

    async fn automation_session_prompt(
        &self,
        request: &WorkRequest,
        input: &str,
    ) -> Result<String, HandlerError> {
        let ids = &request.ids;
        let (seed, _) = self.read_seed(&ids.seed_id).await?;
        let pull_request = parse_pull_request_input(context_of(request)).ok();
        let (name, queue) = self.automation_definition_now(request.definition_id).await;
        let checks = self.seed_check_ids(&ids.profile_id, &ids.seed_id).await?;
        let tools = self
            .carries_agent_tools(&request.launch.agent, Kind::Terminal)
            .await;
        let (review, queue, tools) = (
            pull_request.is_some().to_string(),
            queue.to_string(),
            tools.to_string(),
        );
        let mut values: Vec<(&str, &str)> = vec![
            ("brief", &request.prompt),
            ("input_path", input),
            ("seed_id", &ids.seed_id),
            ("seed_title", &seed.title),
            ("check_ids", &checks),
            ("local_review", &review),
            ("has_target", &review),
            ("automations_queue", &queue),
            ("agent_tools", &tools),
        ];
        let target = pull_request.map(|target| {
            let named = [
                quote(&name),
                target.repository_identity(),
                target.number.to_string(),
            ];
            (named, target)
        });
        if let Some(([definition, repository, number], target)) = &target {
            values.extend([
                ("definition", &definition[..]),
                ("repository", repository),
                ("number", number),
                ("url", &target.url),
                ("head_sha", &target.head_sha),
            ]);
        }
        Ok(render_text("automation", "opening", &values))
    }

    pub(super) async fn verify_automation_delivery(
        &self,
        request: &WorkRequest,
        directory: &str,
    ) -> Result<(), HandlerError> {
        let ids = &request.ids;
        let (seed, _) = self.read_seed(&ids.seed_id).await?;
        if seed.tender != Some(Party::session(&ids.session_id[..])) || seed.status != STATUS_GROWING
        {
            return Err("seed links disagree".into());
        }
        if self.dispatch_crown(&ids.session_id).await.as_ref() != Some(&ids.seed_id) {
            return Err("seed dispatch link missing".into());
        }
        let session = self.store.session(&ids.session_id).await;
        let agrees = session.is_some_and(|session| {
            session.profile_id == ids.profile_id
                && filepath::clean(&session.directory) == filepath::clean(directory)
        });
        match agrees {
            true => Ok(()),
            false => Err("session links disagree".into()),
        }
    }

    /// Delivers the run once its agent took its first turn, and waits for that beside the caller, who holds the automations.
    pub(super) async fn confirm_automation_launch(
        self: &Arc<Self>,
        run: &AutomationRun,
        agent: &str,
        result: DeliveryResult,
        launch: LaunchWatch,
    ) -> Result<(), HandlerError> {
        let session = result.session_id.clone();
        let launch = Arc::new(launch);
        let watched = launch.clone();
        if let Some(outcome) = launch.outcome() {
            self.sessions.launch_watches().forget(&session, &launch);
            return self
                .settle_automation_launch(run, agent, result, outcome)
                .await;
        }
        let confirming = &self.crew.confirming;
        confirming.lock().insert(run.id.clone());
        let (d, id, agent) = (self.clone(), run.id.clone(), agent.to_string());
        let waits = self.life.go("automation launch confirmation", async move {
            let settled = d.life.ctx().wait(launch.settled()).await;
            d.sessions.launch_watches().forget(&session, &launch);
            let _automations = d.crew.automations.lock().await;
            d.crew.confirming.lock().remove(&id);
            let Ok(outcome) = settled else {
                return;
            };
            let Ok(Some(run)) = d.store.automation_run(&id).await else {
                return;
            };
            if run.state != AUTOMATION_RUN_STATE_PENDING {
                return;
            }
            if let Err(err) = d
                .settle_automation_launch(&run, &agent, result, outcome)
                .await
            {
                let err = d.automation_delivery_failed(&run, err).await;
                d.logf(&format!("automation launch confirmation run {id}: {err}"));
            }
        });
        if waits {
            return Ok(());
        }
        confirming.lock().remove(&run.id);
        let watches = self.sessions.launch_watches();
        watches.forget(&run.session_id, &watched);
        let why = "the daemon stopped before the agent's first turn";
        Err(TriedAgain(why.into()).into())
    }

    async fn settle_automation_launch(
        self: &Arc<Self>,
        run: &AutomationRun,
        agent: &str,
        result: DeliveryResult,
        outcome: LaunchOutcome,
    ) -> Result<(), HandlerError> {
        match outcome {
            LaunchOutcome::RelaunchFailed { why, .. } => return Err(why.into()),
            LaunchOutcome::Unconfirmed(why) => return Err(why.into()),
            LaunchOutcome::Exited(mut exit) => {
                exit.text = screen_tail(&exit.text);
                return Err(launch_exit_error(agent, &result.session_id, &exit));
            }
            LaunchOutcome::Started(_) => {}
        }
        crashpoint::at(LAUNCH_CONFIRMED).await;
        self.finish_launched_run(run, &result).await
    }
}

fn session_label(request: &WorkRequest) -> String {
    review_names(request)
        .map(|names| names.session)
        .unwrap_or_default()
}
