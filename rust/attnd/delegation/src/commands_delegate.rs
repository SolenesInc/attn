use std::sync::Arc;
use std::time::Duration;

use attn_foundation::command::{
    Caller, DelegateArgs, DelegateStatusArgs, HandlerError, Then, usage,
};
use attn_foundation::protocol::Delegate;
use attn_protocol::{
    DelegateAssignment, DelegateAssignmentKind, DelegateCheckout, DelegateCheckoutKind,
    DelegateHandover, DelegateMessage, DelegateResultMessage, DelegateStatusMessage,
    DelegationOperation, DelegationOperationMessage, DelegationOperationState, ProfileRef,
    Response, SessionID,
};
use attn_rt::receive::{Beside, From, Recovery, Refusal, Rules, SocketCaller, within_profile};
use attn_rt::socket::Conn;
use attn_rt::{CancelCtx, CtxError};

use crate::commands_delegate_roles::{asked_kind, harness_default};
use crate::delegate_request::said;
use crate::prelude::*;
use attnd_base::agents::agent_script::call_limit;
use attnd_base::daemon::command_scope::profile_asked;
use attnd_base::delegation::delegation_operation::{WaitEnded, accepted_profile, settled, started};
use attnd_macros::methods;
use attnd_state::daemon::features::Features;
use attnd_state::daemon::websocket::WsClient;
use attnd_state::daemon::{Daemon, STOPPING};

/// How long a tool call waits for the delegate's first turn. On ai-sandbox, 4 starts of claude took 0.9 to 1.4 s and 3 of
/// codex 1.0 to 1.8 s (2026-11-25), so a wait that reaches it is a stopped start or a slow machine. It sits 10 s under the
/// shortest tool-call limit of the harnesses, pi-mcp 1.5.2's 30 s.
const TOOL_BOUND: Duration = Duration::from_secs(20);

const TOOL_BOUND_TIMER: &str = "agent-delegate-bound";

pub fn register(f: &mut Features) {
    f.catalog_legacy("delegate", Daemon::run_delegate);
    f.catalog_legacy("delegate status", Daemon::run_delegate_status);
    let c = &mut f.commands;
    c.app(
        Daemon::answer_delegate,
        Beside,
        of_delegate(),
        Recovery::Served,
        Rules {
            refuses: Some(refuse_delegate),
            ..Rules::default()
        },
    );
    c.app(
        Daemon::answer_delegate_status,
        Beside,
        of_status(),
        Recovery::Served,
        Rules {
            refuses: Some(refuse_status),
            ..Rules::default()
        },
    );
    c.socket(
        Daemon::delegate_from_socket,
        of_delegate().caller_in(|Delegate(m)| m.source_session_id.as_ref().map(SessionID::as_str)),
        Recovery::Served,
    );
    c.socket_conn(
        Daemon::delegate_status_from_socket,
        of_status().caller_in(|m| m.source_session_id.as_ref().map(SessionID::as_str)),
        Recovery::Served,
    );
}

fn of_delegate() -> attn_rt::receive::Scope<Daemon, Delegate> {
    within_profile(|d: &Daemon, profile, Delegate(m): &Delegate| {
        Box::pin(async move {
            let source = m.source_session_id.as_ref().map_or("", SessionID::as_str);
            d.require_client_profile(profile, profile_asked(&m.profile_id))
                .await?;
            d.require_session_in_profile(profile, source).await
        })
    })
}

fn refuse_delegate(d: &Daemon, client: &Arc<WsClient>, Delegate(m): &Delegate, refusal: &Refusal) {
    let refused = DelegateResultMessage {
        request_id: Some(m.request_id.clone()),
        error: Some(refusal.reason().into()),
        ..DelegateResultMessage::new()
    };
    d.send_to_client(client, &refused);
}

fn refuse_status(d: &Daemon, client: &Arc<WsClient>, _: &DelegateStatusMessage, refusal: &Refusal) {
    let refused = DelegationOperationMessage {
        error: Some(refusal.reason().into()),
        ..DelegationOperationMessage::new()
    };
    d.send_to_client(client, &refused);
}

fn of_status() -> attn_rt::receive::Scope<Daemon, DelegateStatusMessage> {
    within_profile(|d: &Daemon, profile, m: &DelegateStatusMessage| {
        Box::pin(async move {
            let source = m.source_session_id.as_ref().map_or("", SessionID::as_str);
            d.require_client_profile(profile, profile_asked(&m.profile_id))
                .await?;
            d.require_session_in_profile(profile, source).await?;
            d.require_delegation_operation_in_profile(profile, &m.id)
                .await
        })
    })
}

fn given(text: &str) -> Option<String> {
    Some(text.trim().to_string()).filter(|text| !text.is_empty())
}

fn delegate_request(a: &DelegateArgs) -> Result<DelegateMessage, HandlerError> {
    let refused = |why: &str| Err(usage(why).into());
    let (role, choice) = (given(&a.role), given(&a.choice));
    if said(&a.model).is_empty() && role.is_none() && !a.fallback {
        return refused(
            "{model} is required (for example, {model} gpt-5.6-sol or {model} claude-opus-5-6); {effort} defaults to medium when supported",
        );
    }
    if a.fallback && role.is_some() {
        return refused("{role} and {fallback} cannot be combined");
    }
    if choice.is_some() && role.is_none() {
        return refused("{choice} requires {role}");
    }
    let (brief, seed) = (given(&a.brief), given(&a.seed));
    if brief.is_none() == seed.is_none() {
        return refused("pass exactly one of {brief} or {seed}");
    }
    if a.handover && seed.is_none() {
        return refused("{handover} requires {seed}");
    }
    let note = given(&a.note);
    if note.is_some() && !a.handover {
        return refused("{note} requires {handover}");
    }
    let (cwd, repo) = (given(&a.cwd), given(&a.repo));
    if cwd.is_none() == repo.is_none() {
        return refused("pass exactly one of {cwd} or {repo}");
    }
    let checkout = delegate_checkout(a)?;
    let assignment = match seed {
        None => DelegateAssignment {
            kind: DelegateAssignmentKind::New,
            brief,
            ..DelegateAssignment::default()
        },
        Some(seed) => DelegateAssignment {
            kind: DelegateAssignmentKind::Seed,
            seed_id: Some(seed),
            handover: a.handover.then_some(DelegateHandover { note }),
            ..DelegateAssignment::default()
        },
    };
    let desktop = a.desktop.as_deref().map(str::trim);
    if desktop == Some("") {
        return refused("{desktop} needs a shortcut digit (1-9), a desktop name or a desktop id");
    }
    let trimmed = |text: &Option<String>| {
        let text = text.as_deref().map(|text| text.trim().to_string());
        text.map(harness_default)
    };
    let agent = given(&a.agent);
    Ok(DelegateMessage {
        request_id: a.request_id.trim().into(),
        assignment,
        cwd: cwd.unwrap_or_default(),
        cwd_base: given(&a.cwd_base),
        repo,
        checkout,
        model: trimmed(&a.model),
        effort: trimmed(&a.effort),
        desktop: desktop.map(str::to_string),
        host: given(&a.host),
        authorization: given(&a.authorization),
        kind: asked_kind(a.chat, agent.is_some()),
        agent,
        role,
        choice,
        label: given(&a.name),
        priority: a.priority.then_some(true),
        fallback: a.fallback.then_some(true),
        yolo_mode: a.yolo.then_some(true),
        allow_worktree_reuse: a.allow_worktree_reuse.then_some(true),
        ..DelegateMessage::new()
    })
}

fn delegate_checkout(a: &DelegateArgs) -> Result<Option<DelegateCheckout>, HandlerError> {
    let refused = |why: &str| Err(usage(why).into());
    let (branch, existing) = (given(&a.branch), given(&a.existing_branch));
    let (from, path) = (given(&a.from), given(&a.worktree_path));
    if a.reuse_checkout && a.new_worktree {
        return refused("choose only one of {reuse_checkout} or {new_worktree}");
    }
    if a.reuse_checkout {
        let Some(branch) = branch else {
            return refused("{reuse_checkout} requires {branch}");
        };
        if existing.is_some() || from.is_some() || path.is_some() {
            return refused("{reuse_checkout} accepts {branch} only");
        }
        return Ok(Some(DelegateCheckout {
            kind: DelegateCheckoutKind::Reuse,
            branch,
            ..DelegateCheckout::default()
        }));
    }
    if a.new_worktree {
        let (kind, branch) = match (branch, existing) {
            (Some(_), None) if from.is_none() => {
                return refused("{new_worktree} {branch} requires {from}");
            }
            (None, Some(_)) if from.is_some() => {
                return refused("{new_worktree} {existing_branch} does not accept {from}");
            }
            (Some(branch), None) => (DelegateCheckoutKind::NewWorktree, branch),
            (None, Some(existing)) => (DelegateCheckoutKind::ExistingBranchWorktree, existing),
            _ => {
                return refused(
                    "{new_worktree} requires either {branch} <name> {from} <ref> or {existing_branch} <name>",
                );
            }
        };
        return Ok(Some(DelegateCheckout {
            kind,
            branch,
            from,
            path,
        }));
    }
    let alone = [
        ("branch", !a.branch.is_empty()),
        ("existing_branch", !a.existing_branch.is_empty()),
        ("from", !a.from.is_empty()),
        ("worktree_path", !a.worktree_path.is_empty()),
        ("allow_worktree_reuse", a.allow_worktree_reuse),
    ];
    match alone.iter().find(|(_, given)| *given) {
        Some((name, _)) => refused(&format!(
            "{{{name}}} requires {{reuse_checkout}} or {{new_worktree}}"
        )),
        None => Ok(None),
    }
}

#[methods]
impl Daemon {
    async fn run_delegate(
        self: Arc<Self>,
        ctx: CancelCtx,
        c: Caller,
        a: DelegateArgs,
    ) -> Result<Then, HandlerError> {
        let mut request = delegate_request(&a)?;
        if !c.session.is_empty() {
            request.source_session_id = Some(SessionID::new(&c.session));
        }
        let mut profile = c.profile.clone();
        request.profile_id = given(&profile).map(ProfileRef::new);
        if request.cwd_base.is_none() && !c.session.is_empty() {
            if profile.is_empty() {
                let owner = self.store.session_profile_id(&c.session).await;
                profile = owner.unwrap_or_default().into_inner();
            }
            let caller = self.store.for_profile(&profile).session(&c.session).await;
            let base = caller.map(|caller| caller.directory.into_unverified_string());
            request.cwd_base = base.filter(|base| !base.is_empty());
        }
        let by = self.caller_actor(&c).await;
        let operation = self.start_delegation(&ctx, request, by).await?;
        if a.follow {
            return Then::answer(&operation);
        }
        let ended = self
            .delegation_within_tool_bound(&ctx, &operation.operation_id)
            .await?;
        Then::answer(&ended)
    }

    /// The operation once it is settled, or as it stands when the tool call has waited long enough.
    async fn delegation_within_tool_bound(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        id: &str,
    ) -> Result<DelegationOperation, HandlerError> {
        let record = self
            .store
            .across_profiles("delegation tool wait reads operation to resolve its profile")
            .delegation_operation(id)
            .await?;
        let request: DelegateMessage = attn_rt::gojson::parse(record.request_json.as_bytes())?;
        let profile = accepted_profile(&request).to_string();
        let (bounded, _end) = self.clock.with_timeout(ctx, TOOL_BOUND_TIMER, TOOL_BOUND);
        let gone = async {
            bounded.done().await;
        };
        let source = request
            .source_session_id
            .as_ref()
            .map_or("", SessionID::as_str);
        let answers = match self.starts_workers(source.trim()).await {
            true => started,
            false => settled,
        };
        let read = || self.delegation_operation(&profile, id);
        match self.watch_delegation(gone, read, answers).await {
            Ok(operation) => return Ok(operation),
            Err(WaitEnded::Stopping) => return Err(STOPPING.into()),
            Err(WaitEnded::Refused(err)) => return Err(err),
            Err(WaitEnded::CallerGone) => {}
        }
        if let Some(ended) = ctx
            .err()
            .filter(|ended| *ended != CtxError::Cause(call_limit()))
        {
            return Err(ended.into());
        }
        let mut operation = self.delegation_operation(&profile, id).await?;
        if settled(&operation) {
            return Ok(operation);
        }
        let ps = self.store.for_profile(&profile);
        if let Some(session) = ps.session(operation.session_id.as_str()).await {
            let (question, _) = self
                .delegate_stopped_at(&session.agent, session.id.as_str())
                .await;
            if !question.is_empty() {
                operation.progress = format!("{question}; {}", operation.progress);
            }
        }
        Ok(operation)
    }

    async fn run_delegate_status(
        self: Arc<Self>,
        ctx: CancelCtx,
        c: Caller,
        a: DelegateStatusArgs,
    ) -> Result<Then, HandlerError> {
        let msg = DelegateStatusMessage {
            id: a.id.trim().into(),
            wait_past: Some(a.wait_past).filter(|seen| !seen.is_empty()),
            source_session_id: given(&c.session).map(SessionID::new),
            profile_id: given(&c.profile).map(ProfileRef::new),
            ..DelegateStatusMessage::new()
        };
        let gone = async {
            ctx.done().await;
        };
        match self.delegation_status(&msg, &c.profile, gone).await {
            Ok(operation) => Then::answer(&operation),
            Err(WaitEnded::Stopping) => Err(STOPPING.into()),
            Err(WaitEnded::Refused(err)) => Err(err),
            Err(WaitEnded::CallerGone) => Err(ctx.err().unwrap_or(CtxError::Canceled).into()),
        }
    }

    async fn delegate_from_socket(
        self: Arc<Self>,
        caller: SocketCaller,
        Delegate(mut m): Delegate,
    ) -> Response {
        if !caller.profile.is_empty() && profile_asked(&m.profile_id).is_empty() {
            m.profile_id = Some(ProfileRef::new(caller.profile));
        }
        let asks = match said(&m.source_session_id) {
            "" => caller.session,
            source => source.to_string(),
        };
        let by = self.session_or_owner(&asks).await;
        match self.start_delegation(&caller.ctx, m, by).await {
            Ok(operation) => told(operation),
            Err(err) => refused(&format!("delegate: {err}")),
        }
    }

    async fn delegate_status_from_socket(
        self: Arc<Self>,
        caller: SocketCaller,
        m: DelegateStatusMessage,
        mut conn: Conn,
    ) {
        let status = self
            .delegation_status(&m, &caller.profile, conn.hung_up())
            .await;
        let answer = match status {
            Ok(operation) => told(operation),
            Err(WaitEnded::Stopping) => refused(&format!("delegate status: {STOPPING}")),
            Err(WaitEnded::Refused(err)) => refused(&format!("delegate status: {err}")),
            Err(WaitEnded::CallerGone) => return,
        };
        let _ = conn.send(&answer).await;
    }

    async fn answer_delegate(self: Arc<Self>, from: From<Self>, Delegate(m): Delegate) {
        let mut reply = DelegateResultMessage {
            request_id: Some(m.request_id.clone()),
            ..DelegateResultMessage::new()
        };
        match self.delegate_for_app(&from, m).await {
            Ok(operation) => {
                reply.error = operation
                    .error
                    .filter(|_| operation.state == DelegationOperationState::Failed);
                reply.success = reply.error.is_none();
                reply.result = operation.result;
            }
            Err(WaitEnded::CallerGone) => return,
            Err(WaitEnded::Stopping) => {
                return self.send_command_error(&from.client, "delegate", STOPPING);
            }
            Err(WaitEnded::Refused(err)) => reply.error = Some(err.to_string()),
        }
        self.send_to_client(&from.client, &reply);
    }

    async fn delegate_for_app(
        self: &Arc<Self>,
        from: &From<Self>,
        mut m: DelegateMessage,
    ) -> Result<DelegationOperation, WaitEnded> {
        let source = m.source_session_id.as_ref().map_or("", SessionID::as_str);
        let requested = profile_asked(&m.profile_id);
        let profile = self
            .resolve_garden_profile(source, requested, &from.profile)
            .await?;
        if profile.id.as_str() != from.profile {
            let refused = self.source_of_another_profile(&profile.name, &from.profile);
            return Err(WaitEnded::Refused(refused.await));
        }
        m.profile_id = Some(ProfileRef::new(profile.id.as_str()));
        let by = Some(attn_foundation::who::Actor::USER);
        let ctx = CancelCtx::background();
        let operation = self
            .start_delegation_for_wait(&ctx, m, by, from.client.gone.cancelled())
            .await?;
        let gone = from.client.gone.cancelled();
        self.await_delegation_settled(profile.id.as_str(), &operation.operation_id, gone)
            .await
    }
}

fn told(operation: DelegationOperation) -> Response {
    Response {
        ok: true,
        delegation_operation: Some(operation),
        ..Response::default()
    }
}

fn refused(why: &str) -> Response {
    Response {
        error: Some(why.into()),
        ..Response::default()
    }
}
