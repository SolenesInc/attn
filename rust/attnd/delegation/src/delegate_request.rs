use std::sync::Arc;

use attn_foundation::command::HandlerError;
use attn_foundation::who::{Actor, Party};
use attn_garden::garden::{closed, new_id, new_note_id, title_from_brief};
use attn_protocol::{
    CheckoutInspection, DelegateAssignmentKind, DelegateCheckout, DelegateCheckoutKind,
    DelegateMessage, DelegateWorktreeRequest, SeedHandoverRequest, SessionID,
};
use attn_rt::golang::quote;

use crate::prelude::*;
use attnd_base::repositories::checkout_machine::checkout_commit;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;

pub const LEGACY_REQUEST: &str =
    "this pending delegation used the retired implicit launch contract";

/// What a request comes to once its seed and its checkout are known.
#[derive(Clone, Default)]
pub struct DelegationLaunch {
    pub request: DelegateMessage,
    pub inspection: CheckoutInspection,
    pub brief: String,
    pub seed_id: String,
    pub seed_title: String,
    pub parent_seed_id: String,
    pub handover: Option<SeedHandoverRequest>,
    pub worktree: Option<DelegateWorktreeRequest>,
    /// The live session that holds the seed that is handed over.
    pub previous_tender: SessionID,
    pub by: Option<Actor>,
}

/// What the operation already settled for a request, so that a start after a crash settles it the same way.
#[derive(Clone, Copy, Default)]
pub struct Reserved<'a> {
    pub operation_id: &'a str,
    pub session_id: &'a str,
    pub seed_id: &'a str,
    pub parent_seed_id: &'a str,
    pub base_commit: &'a str,
    pub note_id: &'a str,
    pub worktree_path: &'a str,
    /// The revision of the seed that is handed over, or 0.
    pub handover_seed_rev: i64,
    pub handover_tender: Option<&'a Party>,
}

/// The text of an optional field, without the space around it.
pub fn said(text: &Option<String>) -> &str {
    text.as_deref().unwrap_or_default().trim()
}

impl DelegationLaunch {
    pub fn is_new(&self) -> bool {
        self.request.assignment.kind == DelegateAssignmentKind::New
    }

    pub fn host(&self) -> &str {
        self.request.host.as_deref().unwrap_or_default()
    }

    pub fn source(&self) -> &str {
        self.request
            .source_session_id
            .as_deref()
            .unwrap_or_default()
            .trim()
    }

    pub fn authorization(&self) -> &str {
        said(&self.request.authorization)
    }
}

pub fn validate_shape(msg: &DelegateMessage) -> Result<(), String> {
    let assignment = &msg.assignment;
    let (brief, seed_id) = (said(&assignment.brief), said(&assignment.seed_id));
    match &assignment.kind {
        DelegateAssignmentKind::Unrecognized(kind) if kind.is_empty() => {
            return Err(LEGACY_REQUEST.into());
        }
        DelegateAssignmentKind::New
            if brief.is_empty() || !seed_id.is_empty() || assignment.handover.is_some() =>
        {
            return Err("new assignment requires a non-empty brief and no seed or handover".into());
        }
        DelegateAssignmentKind::Seed if seed_id.is_empty() || !brief.is_empty() => {
            return Err("seed assignment requires seed_id and no brief".into());
        }
        DelegateAssignmentKind::New | DelegateAssignmentKind::Seed => {}
        DelegateAssignmentKind::Unrecognized(kind) => {
            return Err(format!("unsupported assignment kind {}", quote(kind)));
        }
    }
    if msg.cwd.trim().is_empty() == said(&msg.repo).is_empty() {
        return Err("pass exactly one of cwd or repo".into());
    }
    if msg.choice.is_some() && said(&msg.role).is_empty() {
        return Err("choice requires role".into());
    }
    if msg.fallback.unwrap_or_default() && msg.role.is_some() {
        return Err("role and fallback cannot be combined".into());
    }
    msg.checkout.as_ref().map_or(Ok(()), validate_checkout)
}

fn validate_checkout(checkout: &DelegateCheckout) -> Result<(), String> {
    let (from, path) = (said(&checkout.from), said(&checkout.path));
    if checkout.branch.trim().is_empty() {
        return Err("checkout branch is required".into());
    }
    match &checkout.kind {
        DelegateCheckoutKind::Reuse if !from.is_empty() || !path.is_empty() => {
            Err("reuse checkout accepts branch only".into())
        }
        DelegateCheckoutKind::NewWorktree if from.is_empty() => {
            Err("new worktree requires an explicit from ref".into())
        }
        DelegateCheckoutKind::ExistingBranchWorktree if !from.is_empty() => {
            Err("existing branch worktree does not accept from".into())
        }
        DelegateCheckoutKind::Reuse
        | DelegateCheckoutKind::NewWorktree
        | DelegateCheckoutKind::ExistingBranchWorktree => Ok(()),
        DelegateCheckoutKind::Unrecognized(kind) => {
            Err(format!("unsupported checkout kind {}", quote(kind)))
        }
    }
}

fn or_minted(reserved: &str, mint: fn() -> String) -> String {
    match reserved.trim() {
        "" => mint(),
        reserved => reserved.into(),
    }
}

#[methods]
impl Daemon {
    pub async fn resolve_delegation_launch(
        self: &Arc<Self>,
        request: DelegateMessage,
        reserved: Reserved<'_>,
        by: Option<Actor>,
    ) -> Result<DelegationLaunch, HandlerError> {
        validate_shape(&request)?;
        let mut launch = DelegationLaunch {
            parent_seed_id: reserved.parent_seed_id.trim().into(),
            by,
            request,
            ..DelegationLaunch::default()
        };
        if launch.is_new() {
            launch.seed_id = or_minted(reserved.seed_id, new_id);
            launch.brief = said(&launch.request.assignment.brief).into();
            launch.seed_title = match said(&launch.request.label) {
                "" => title_from_brief(&launch.brief),
                label => label.into(),
            };
        } else {
            self.resolve_delegated_seed(&mut launch, reserved).await?;
        }
        let (host, checkout) = (launch.host(), launch.request.checkout.as_ref());
        let inspected = self.require_checkout(host, &launch.request.cwd, checkout);
        launch.inspection = inspected.await?;
        launch.worktree = worktree_of(&launch.inspection, checkout, reserved)?;
        Ok(launch)
    }

    async fn resolve_delegated_seed(
        &self,
        launch: &mut DelegationLaunch,
        reserved: Reserved<'_>,
    ) -> Result<(), HandlerError> {
        let id = said(&launch.request.assignment.seed_id).to_string();
        let (seed, stamp) = self.read_seed(&id).await?;
        if closed(&seed.status) {
            let status = &seed.status;
            return Err(format!("seed {id} is {status}; replant it before delegating").into());
        }
        launch.brief = self.read_seed_body(&seed.id).await?;
        launch.seed_title = seed.title;
        launch.seed_id = id.clone();
        let Some(handover) = &launch.request.assignment.handover else {
            return Ok(());
        };
        let accepted = reserved.handover_seed_rev > 0;
        let previous = match accepted {
            true => reserved.handover_tender,
            false => seed.tender.as_ref(),
        };
        if let Some(previous) = previous {
            launch.previous_tender = self.live_session_of(previous).await.unwrap_or_default();
        }
        let (operation, session) = (reserved.operation_id, reserved.session_id);
        let bound = !operation.trim().is_empty()
            && self.handover_already_bound(operation, session, &id).await;
        let moved = stamp.rev < reserved.handover_seed_rev
            || seed.tender.as_ref() != reserved.handover_tender;
        if accepted && !bound && moved {
            return Err(format!(
                "seed {id} ownership changed after the delegation request was accepted"
            )
            .into());
        }
        let note = said(&handover.note);
        launch.handover = Some(SeedHandoverRequest {
            seed_id: id,
            expected_rev: stamp.rev,
            handoff: Some(note.to_string()).filter(|note| !note.is_empty()),
            note_id: (!note.is_empty()).then(|| or_minted(reserved.note_id, new_note_id)),
        });
        Ok(())
    }
}

/// The worktree that a request asks for, or None when it works in the checkout that is there.
fn worktree_of(
    inspection: &CheckoutInspection,
    checkout: Option<&DelegateCheckout>,
    reserved: Reserved<'_>,
) -> Result<Option<DelegateWorktreeRequest>, String> {
    let (cwd, root) = (&inspection.cwd, &inspection.repo_root);
    let checkout = match (inspection.main_repo.is_empty(), checkout) {
        (true, None) => return Ok(None),
        (true, Some(_)) => return Err(format!("checkout flags are invalid outside Git: {cwd}")),
        (false, None) => {
            let why = "git checkout requires reuse or new_worktree with branch arguments; no worker started";
            return Err(why.into());
        }
        (false, Some(checkout)) => checkout,
    };
    let (branch, on) = (checkout.branch.trim(), &inspection.branch);
    if checkout.kind == DelegateCheckoutKind::Reuse {
        if on.is_empty() {
            return Err(format!(
                "cannot reuse detached or unreadable checkout {root}"
            ));
        }
        if on != branch {
            return Err(format!(
                "branch mismatch: expected {branch}; {root} is on {on}. No worker started; seed ownership unchanged"
            ));
        }
        return Ok(None);
    }
    let wanted_path = checkout.path.as_ref();
    let worktree = DelegateWorktreeRequest {
        repo: Some(inspection.main_repo.clone()),
        branch: branch.into(),
        path: wanted_path.map(|_| inspection.worktree_path.clone()),
        ..DelegateWorktreeRequest::default()
    };
    let exists = !checkout_commit(inspection, &format!("refs/heads/{branch}")).is_empty();
    let branch = quote(branch);
    if checkout.kind == DelegateCheckoutKind::ExistingBranchWorktree {
        if !exists {
            return Err(format!(
                "local branch {branch} does not exist; create it with --branch and --from when starting from a remote ref"
            ));
        }
        return Ok(Some(DelegateWorktreeRequest {
            existing_branch: Some(true),
            ..worktree
        }));
    }
    let owned = reserved.worktree_path;
    if exists && (owned.is_empty() || owned != inspection.worktree_path) {
        return Err(format!(
            "branch {branch} already exists; use --existing-branch or choose another name"
        ));
    }
    let from = checkout.from.as_deref().unwrap_or_default();
    let commit = match reserved.base_commit {
        "" => checkout_commit(inspection, from),
        commit => commit,
    };
    if commit.is_empty() {
        return Err(unavailable_base(from));
    }
    Ok(Some(DelegateWorktreeRequest {
        starting_from: Some(commit.into()),
        ..worktree
    }))
}

pub fn unavailable_base(name: &str) -> String {
    format!(
        "base ref {} is unavailable; fetch it explicitly or choose another ref",
        quote(name)
    )
}
