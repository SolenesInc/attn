use std::sync::Arc;

use attn_foundation::command::{
    Caller, CommandError, PrForgetArgs, PrLsArgs, PrRecordArgs, PrStatusArgs, PrUnwatchArgs,
    PrWatchArgs, RefusalCode, Then,
};
use attn_git::prreadiness::{Mode, parse_mode};
use attn_protocol::*;
use attn_rt::CancelCtx;
use attn_rt::golang::quote;
use attn_store::SessionPullRequestRecord;

use crate::prelude::*;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;

pub fn register(f: &mut Features) {
    f.catalog("pr record", Daemon::run_pr_record);
    f.catalog("pr forget", Daemon::run_pr_forget);
    f.catalog("pr watch", Daemon::run_pr_watch);
    f.catalog("pr unwatch", Daemon::run_pr_unwatch);
    f.catalog("pr ls", Daemon::run_pr_ls);
    f.catalog("pr status", Daemon::run_pr_status);
}

fn session_of(caller: &Caller) -> Result<SessionID, CommandError> {
    if caller.session.is_empty() {
        let refusal = "no session — pass {session} <id>, or run inside an attn session";
        return Err(CommandError::usage(refusal));
    }
    Ok(SessionID::new(caller.session.clone()))
}

fn some_text(text: &str) -> Option<String> {
    (!text.is_empty()).then(|| text.to_string())
}

fn result_of(rec: &SessionPullRequestRecord, seed: &str) -> Result<Then, CommandError> {
    Then::answer(&PullRequestResult {
        session_id: rec.session_id.clone(),
        url: rec.url.clone(),
        seed: some_text(seed),
    })
}

#[methods]
impl Daemon {
    async fn pr_record_of(
        &self,
        caller: &Caller,
        url: &str,
    ) -> Result<SessionPullRequestRecord, CommandError> {
        let session = session_of(caller)?;
        self.session_pull_request_identity(&session, &session, url)
            .await
    }

    async fn run_pr_record(
        self: Arc<Self>,
        _: CancelCtx,
        caller: Caller,
        args: PrRecordArgs,
    ) -> Result<Then, CommandError> {
        let rec = self.pr_record_of(&caller, &args.url).await?;
        self.record_session_pull_request(&rec).await?;
        result_of(&rec, "")
    }

    async fn run_pr_forget(
        self: Arc<Self>,
        _: CancelCtx,
        caller: Caller,
        args: PrForgetArgs,
    ) -> Result<Then, CommandError> {
        let rec = self.pr_record_of(&caller, &args.url).await?;
        self.forget_session_pull_request(&rec).await?;
        result_of(&rec, "")
    }

    async fn run_pr_watch(
        self: Arc<Self>,
        _: CancelCtx,
        caller: Caller,
        args: PrWatchArgs,
    ) -> Result<Then, CommandError> {
        let mode = parse_mode(&args.mode).map_err(|_| {
            let asked = quote(&args.mode);
            let message = format!("mode {asked} is invalid; use green, codex, or formal-review");
            CommandError::refuse(RefusalCode::BadMode, message)
        })?;
        let reviewer = args.reviewer.trim();
        if !reviewer.is_empty() && mode != Mode::FormalReview {
            let message = "{reviewer} is only valid with {mode} formal-review";
            return Err(CommandError::refuse(
                RefusalCode::ReviewerWithoutFormalReview,
                message,
            ));
        }
        let rec = self.pr_record_of(&caller, &args.url).await?;
        let seed = args.seed.trim();
        self.watch_session_pull_request(&rec, seed, &mode, reviewer)
            .await?;
        Then::answer(&PullRequestWatchResult {
            mode: PullRequestWatchMode::from_wire(mode.as_str()),
            reviewer: some_text(reviewer),
            seed: some_text(seed),
            session_id: rec.session_id,
            url: rec.url,
        })
    }

    async fn run_pr_unwatch(
        self: Arc<Self>,
        _: CancelCtx,
        caller: Caller,
        args: PrUnwatchArgs,
    ) -> Result<Then, CommandError> {
        let rec = self.pr_record_of(&caller, &args.url).await?;
        let seed = args.seed.trim();
        if seed.is_empty() {
            self.unwatch_session_pull_request(&rec).await?;
        } else {
            self.unwatch_seed_pull_request(&rec, seed).await?;
        }
        result_of(&rec, seed)
    }

    async fn run_pr_ls(
        self: Arc<Self>,
        _: CancelCtx,
        caller: Caller,
        args: PrLsArgs,
    ) -> Result<Then, CommandError> {
        self.pr_list(&caller, &args.seed, |_| true).await
    }

    async fn run_pr_status(
        self: Arc<Self>,
        _: CancelCtx,
        caller: Caller,
        args: PrStatusArgs,
    ) -> Result<Then, CommandError> {
        let asked = |pr: &SessionPullRequest| {
            pr.watching == Some(true) && (args.url.is_empty() || pr.url == args.url)
        };
        self.pr_list(&caller, &args.seed, asked).await
    }

    async fn pr_list(
        &self,
        caller: &Caller,
        seed: &str,
        keep: impl Fn(&SessionPullRequest) -> bool,
    ) -> Result<Then, CommandError> {
        let session = session_of(caller)?;
        let seed = seed.trim();
        let mut listed = self.list_pull_requests(&session, &session, seed).await?;
        listed.retain(keep);
        Then::answer(&PullRequestListResult {
            pull_requests: listed,
            seed: some_text(seed),
            session_id: session,
        })
    }
}
