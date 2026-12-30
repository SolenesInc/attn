use std::sync::Arc;

use attn_foundation::command::{
    CODE_DESKTOP_NAME_NEEDS_DESKTOP, CODE_NOTHING_TO_SET, Caller, CrewApplyArgs, CrewCloseArgs,
    CrewCreateArgs, CrewListArgs, CrewMoveHomeArgs, CrewPrimeArgs, CrewRenameArgs, CrewRestoreArgs,
    CrewSetArgs, CrewStartArgs, HandlerError, Refusal, Then, refuse,
};
use attn_foundation::protocol::{SESSION_KIND_CHAT, SESSION_KIND_TERMINAL};
use attn_foundation::who::Party;
use attn_protocol::{
    CrewListResult, CrewMember, CrewPrimeResult, CrewRestoreResult, CrewSetMessage,
};
use attn_rt::CancelCtx;
use attn_rt::bus::Event;

use crate::crew_set::{CHANGED_SINCE_READ, changes_launch};
use crate::prelude::*;
use attnd_base::crew::crew_start::CrewStartRequest;
use attnd_base::crew::filled;
use attnd_base::crew::members::CrewAsker;
use attnd_base::daemon::facts::CREW_UPDATED;
use attnd_base::desktops_files::caller_paths::caller_file;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;

pub fn register(f: &mut Features) {
    f.catalog_legacy("crew list", Daemon::run_crew_list);
    f.catalog_legacy("crew restore", Daemon::run_crew_restore);
    f.catalog_legacy("crew start", Daemon::run_crew_start);
    f.catalog_legacy("crew close", Daemon::run_crew_close);
    f.catalog_legacy("crew prime", Daemon::run_crew_prime);
    f.catalog_legacy("crew apply", Daemon::run_crew_apply);
    f.catalog_legacy("crew create", Daemon::run_crew_create);
    f.catalog_legacy("crew set", Daemon::run_crew_set);
    f.catalog_legacy("crew rename", Daemon::run_crew_rename);
    f.catalog_legacy("crew move-home", Daemon::run_crew_move_home);
}

pub(super) fn failed(verb: &'static str) -> impl FnOnce(HandlerError) -> HandlerError {
    move |cause| match cause.is::<Refusal>() {
        true => cause,
        false => attnd_base::crew::failed(&format!("crew {verb}"), cause),
    }
}

/// The kind of session that a command asks for: none when it names neither a chat nor a harness.
fn asked_kind(chat: bool, names_harness: bool) -> Option<&'static str> {
    match (chat, names_harness) {
        (true, _) => Some(SESSION_KIND_CHAT),
        (false, true) => Some(SESSION_KIND_TERMINAL),
        (false, false) => None,
    }
}

pub(super) fn asker_of(caller: Caller) -> CrewAsker {
    CrewAsker {
        session: caller.session,
        profile: caller.profile,
    }
}

#[methods]
impl Daemon {
    async fn run_crew_list(
        self: Arc<Self>,
        _: CancelCtx,
        caller: Caller,
        args: CrewListArgs,
    ) -> Result<Then, HandlerError> {
        let listed = self.crew_list(&asker_of(caller), args.all).await;
        Then::answer(&listed.map_err(failed("list"))?)
    }

    async fn crew_list(
        &self,
        asker: &CrewAsker,
        retired_too: bool,
    ) -> Result<CrewListResult, HandlerError> {
        let profile = self.crew_asker_profile(asker).await?;
        let roster = self.read_crew_members().await?;
        let shown = roster.members.iter();
        let shown =
            shown.filter(|member| member.profile_id == profile && (retired_too || !member.retired));
        let mut members = Vec::new();
        for member in shown {
            let revision = roster.revision(member);
            members.push(self.crew_member_wire(member, revision).await);
        }
        Ok(CrewListResult { members })
    }

    async fn run_crew_restore(
        self: Arc<Self>,
        _: CancelCtx,
        caller: Caller,
        args: CrewRestoreArgs,
    ) -> Result<Then, HandlerError> {
        let restored = self.crew_restore(&asker_of(caller), &args.member).await;
        Then::answer(&restored.map_err(failed("restore"))?)
    }

    async fn crew_restore(
        &self,
        asker: &CrewAsker,
        named: &str,
    ) -> Result<CrewRestoreResult, HandlerError> {
        let member = self.crew_asked_member(asker, named).await?;
        let updated = vec![Event::new(CREW_UPDATED, &member.id)];
        let restored = {
            let _starting = self.crew.starts.lock().await;
            self.store.restore_crew_member(&member.id, updated).await?
        };
        if restored {
            self.announce_committed().await;
        }
        if let Some(key) = &member.key {
            self.kick_inbox(&Party::member(key.clone()).address());
        }
        let (member, revision) = self.crew_member_record(&member.id).await?;
        Ok(CrewRestoreResult {
            member: self.crew_member_wire(&member, revision).await,
            already_active: !restored,
        })
    }

    async fn run_crew_start(
        self: Arc<Self>,
        _: CancelCtx,
        caller: Caller,
        args: CrewStartArgs,
    ) -> Result<Then, HandlerError> {
        let agent = args.agent.trim();
        let kind = asked_kind(args.chat, !agent.is_empty());
        let client = caller.client.as_ref().map(|client| client.name.clone());
        let requested_by = match client.filter(|name| !name.is_empty()) {
            Some(client) => client,
            None => {
                self.launch_requester(&caller.session, "attn crew start")
                    .await
            }
        };
        let request = CrewStartRequest {
            requested_by,
            kind: kind.unwrap_or_default().into(),
            ..CrewStartRequest::default()
        };
        let asker = asker_of(caller);
        let started = self.crew_start_asked(&asker, &args.member, agent, request);
        Then::answer(&started.await.map_err(failed("start"))?)
    }

    async fn run_crew_close(
        self: Arc<Self>,
        _: CancelCtx,
        caller: Caller,
        args: CrewCloseArgs,
    ) -> Result<Then, HandlerError> {
        let closed = self.crew_close(&asker_of(caller), &args.member).await;
        Then::answer(&closed.map_err(failed("close"))?)
    }

    async fn run_crew_prime(
        self: Arc<Self>,
        _: CancelCtx,
        caller: Caller,
        _: CrewPrimeArgs,
    ) -> Result<Then, HandlerError> {
        let agent_tools = self.session_carries_agent_tools(&caller.session).await;
        let primed = self
            .crew_prime_for_session(&caller.session, agent_tools)
            .await;
        let Some(primed) = primed.map_err(failed("prime"))? else {
            return Then::answer(&CrewPrimeResult::default());
        };
        Then::answer(&CrewPrimeResult {
            priming_bytes: primed.block.len() as i64,
            guidance: Some(primed.block),
            awareness_dirs: primed.member.awareness_dirs,
            member: Some(primed.member.id),
            v2_enabled: Some(true),
        })
    }

    async fn run_crew_apply(
        self: Arc<Self>,
        _: CancelCtx,
        caller: Caller,
        args: CrewApplyArgs,
    ) -> Result<Then, HandlerError> {
        let applied = self.crew_apply(&asker_of(caller), &args.member).await;
        Then::answer(&applied.map_err(failed("apply"))?)
    }

    async fn run_crew_create(
        self: Arc<Self>,
        _: CancelCtx,
        caller: Caller,
        args: CrewCreateArgs,
    ) -> Result<Then, HandlerError> {
        let created = self.crew_create(&asker_of(caller), args).await;
        Then::answer(&created.map_err(failed("create"))?)
    }

    async fn crew_create(
        self: &Arc<Self>,
        asker: &CrewAsker,
        args: CrewCreateArgs,
    ) -> Result<CrewMember, HandlerError> {
        let profile = self.crew_asker_profile(asker).await?;
        let kind = asked_kind(args.chat, true).unwrap_or_default();
        let created = self
            .create_crew_member(&profile, &args.name, &args.agent, kind)
            .await?;
        let (member, revision) = self.crew_member_record(&created.id).await?;
        Ok(self.crew_member_wire(&member, revision).await)
    }

    async fn run_crew_set(
        self: Arc<Self>,
        ctx: CancelCtx,
        caller: Caller,
        args: CrewSetArgs,
    ) -> Result<Then, HandlerError> {
        let asked_home = caller_file("home", &args.home);
        let (home, _) = self.caller_path(&ctx, &caller, asked_home).await?;
        let mut asked = CrewSetMessage {
            member: args.member,
            cwd: args.cwd,
            kind: asked_kind(args.chat, args.agent.is_some()).map(Into::into),
            agent: args.agent,
            model: args.model,
            effort: args.effort,
            launch_desktop: filled(&args.launch_desktop),
            launch_desktop_name: filled(&args.desktop_name),
            home: filled(&home),
            icon: args.icon,
            icon_svg: filled(&args.icon_svg),
            ..CrewSetMessage::new()
        };
        if asked.launch_desktop_name.is_some() && asked.launch_desktop.is_none() {
            let why = "{desktop_name} needs {launch_desktop} own or an empty slot";
            return Err(refuse(CODE_DESKTOP_NAME_NEEDS_DESKTOP, why).into());
        }
        if let Some(mut dirs) = args.awareness_dirs {
            dirs.retain(|dir| !dir.trim().is_empty());
            match dirs.is_empty() {
                true => asked.clear_awareness_dirs = Some(true),
                false => asked.awareness_dirs = Some(dirs),
            }
        }
        if asked.home.is_none() && !changes_launch(&asked) {
            let why = "nothing to set — pass {cwd}, {agent}, {chat}, {model}, {effort}, {launch_desktop}, {awareness_dirs}, {home}, {icon}, {icon_svg}, or any of them together";
            return Err(refuse(CODE_NOTHING_TO_SET, why).into());
        }
        let set = self.crew_set(&asker_of(caller), &asked).await;
        let set = set.map_err(failed("set"))?;
        if set.conflict {
            return Err(failed("set")(CHANGED_SINCE_READ.into()));
        }
        Then::answer(&set.member)
    }

    async fn run_crew_rename(
        self: Arc<Self>,
        _: CancelCtx,
        caller: Caller,
        args: CrewRenameArgs,
    ) -> Result<Then, HandlerError> {
        let asker = asker_of(caller);
        let renamed = self.crew_rename(&asker, &args.member, &args.name).await;
        Then::answer(&renamed.map_err(failed("rename"))?)
    }

    async fn run_crew_move_home(
        self: Arc<Self>,
        _: CancelCtx,
        caller: Caller,
        args: CrewMoveHomeArgs,
    ) -> Result<Then, HandlerError> {
        let moved = self.crew_move_home(&asker_of(caller), &args.member).await;
        Then::answer(&moved.map_err(failed("move-home"))?)
    }
}
