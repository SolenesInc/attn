//! The `attn seed` commands, but for those of beds and of a seed's body.

use std::collections::HashMap;
use std::sync::Arc;

use attn_documents::attndoc::json::Value;
use attn_documents::attndoc::{ProjectOpts, project_markdown};
use attn_foundation::command::{
    CODE_BAD_BOOKMARK, CODE_BAD_WINDOW, CODE_BED_WITH_PLOT, CODE_CLEAR_WITH_PR,
    CODE_CLEAR_WITH_REASON, CODE_CLEAR_WITHOUT_WHEN_MERGED, CODE_EMPTY_WORDS, CODE_NEEDS_STATEMENT,
    CODE_NOT_A_CHECK_ID, CODE_NOT_A_PLOT, CODE_NOT_A_PR_URL, CODE_PLOT_AND_STALE,
    CODE_PR_WITHOUT_WHEN_MERGED, CODE_SINCE_AND_BLOCKS, CODE_SINCE_AND_SECTION,
    CODE_WAITING_WITH_SCOPE, CODE_WINDOW_WITHOUT_STALE, CODE_WORDS_AND_CLEAR, Caller, HandlerError,
    PresenceArgs, SeedAuthorizationArgs, SeedCheckAddArgs, SeedCheckConfirmArgs, SeedCheckEditArgs,
    SeedCheckRejectArgs, SeedCheckRemoveArgs, SeedCheckReopenArgs, SeedCheckReportArgs,
    SeedCheckRestoreArgs, SeedCheckUncheckArgs, SeedGuideArgs, SeedHarvestArgs, SeedLinkArgs,
    SeedLsArgs, SeedNoteArgs, SeedNotesArgs, SeedParkArgs, SeedPlantArgs, SeedPlotArgs,
    SeedPrimeArgs, SeedReadyArgs, SeedReplantArgs, SeedSearchArgs, SeedShowArgs, SeedTendArgs,
    SeedUnlinkArgs, SeedUnwatchArgs, SeedWatchArgs, SeedWitherArgs, Then, refuse,
};
use attn_foundation::protocol::parse_duration;
use attn_foundation::who::Actor;
use attn_garden::garden::{PlotChildSpec, PlotSpec, parse_report_text, section, validate_check_id};
use attn_protocol::go_values::{NOTE_KIND_HANDOFF, STATUS_GROWING};
use attn_protocol::{
    PresenceResult, ProfileID, ProfileRef, SeedAuthorizationMessage, SeedCheckDefinition,
    SeedCheckMessage, SeedHarvestWhenMerged, SeedNoteMessage, SeedNoteResult, SeedShowResult,
    SeedTransitionMessage, SeedTransitionResult, SessionID, TendedSeed,
};
use attn_rt::CancelCtx;
use attn_rt::docstore::DocError;
use attn_rt::golang::{filepath, quote};
use attn_transcript::prompts::builtin;

use crate::check_moves::check_definitions;
use crate::error::{after, failure};
use crate::links::EdgeAsked;
use crate::notes::NotesAsked;
use crate::prelude::*;
use crate::strict::{fields, flag, list};
use attnd_base::desktops_files::caller_paths::{CallerAsk, refuse_caller_problems};
use attnd_base::garden::beds::PlantedFrom;
use attnd_base::garden::commands::some_text;
use attnd_base::garden::error::{Error, Result};
use attnd_base::garden::listing::ListAsked;
use attnd_base::garden::planting::NewSeed;
use attnd_base::garden::scope::Scope;
use attnd_base::garden::strict::{Read, text};
use attnd_macros::methods;
use attnd_state::daemon::Daemon;

pub type Answer = std::result::Result<Then, HandlerError>;

const NANOS_PER_SECOND: i64 = 1_000_000_000;

fn some_true(value: bool) -> Option<bool> {
    value.then_some(true)
}

/// The place that a read printed on its bookmark line.
fn bookmark(since: Option<i64>) -> Result<Option<i64>> {
    match since {
        Some(since) if since < 0 => {
            let text = format!(
                "{{since}} {since} is not a bookmark; pass the number a read printed on its bookmark line"
            );
            Err(refuse(CODE_BAD_BOOKMARK, text).into())
        }
        since => Ok(since),
    }
}

/// A check as `seed plant` takes it, which may lead with its id.
fn planted_check(entry: &str) -> SeedCheckDefinition {
    let mut definition = SeedCheckDefinition {
        id: None,
        shared: None,
        text: entry.trim().into(),
    };
    if let Some((id, text)) = entry.split_once('=') {
        let id = id.trim().to_uppercase();
        if validate_check_id(&id).is_ok() {
            definition.id = Some(id);
            definition.text = text.trim().into();
        }
    }
    definition
}

#[derive(Default)]
struct PlotChild {
    title: String,
    body: String,
    checks: Vec<SeedCheckDefinition>,
    after: Vec<String>,
}

#[derive(Default)]
struct PlotPayload {
    title: String,
    body: String,
    bed: String,
    part_of: String,
    discovered_from: String,
    checks: Vec<SeedCheckDefinition>,
    children: Vec<PlotChild>,
}

fn plot_check(value: &Value) -> Read<SeedCheckDefinition> {
    let mut check = SeedCheckDefinition::default();
    fields("a check", value, |key, value| {
        match key {
            "id" => check.id = some_text(&text(key, value)?),
            "shared" => check.shared = some_true(flag(key, value)?),
            "text" => check.text = text(key, value)?,
            _ => return Ok(false),
        }
        Ok(true)
    })?;
    Ok(check)
}

fn plot_child(value: &Value) -> Read<PlotChild> {
    let mut child = PlotChild::default();
    fields("a child", value, |key, value| {
        match key {
            "title" => child.title = text(key, value)?,
            "body" => child.body = text(key, value)?,
            "checks" => child.checks = list(key, value, plot_check)?,
            "after" => child.after = list(key, value, |after| text(key, after))?,
            _ => return Ok(false),
        }
        Ok(true)
    })?;
    Ok(child)
}

fn plot_payload(raw: &str) -> Read<PlotPayload> {
    let (value, _) = Value::parse_first(raw)?;
    let mut plot = PlotPayload::default();
    fields("a plot", &value, |key, value| {
        match key {
            "title" => plot.title = text(key, value)?,
            "body" => plot.body = text(key, value)?,
            "bed" => plot.bed = text(key, value)?,
            "part_of" => plot.part_of = text(key, value)?,
            "discovered_from" => plot.discovered_from = text(key, value)?,
            "checks" => plot.checks = list(key, value, plot_check)?,
            "children" => plot.children = list(key, value, plot_child)?,
            _ => return Ok(false),
        }
        Ok(true)
    })?;
    Ok(plot)
}

/// Why a text is not the address of a pull request, or None.
fn pull_request_url_problem(url: &str) -> Option<&'static str> {
    const SHAPE: Option<&str> = Some("pull request url must be an https repository pull URL");
    let trimmed = url.trim();
    let Some(rest) = trimmed.strip_prefix("https://") else {
        return SHAPE;
    };
    let Some((host, path)) = rest.split_once('/') else {
        return SHAPE;
    };
    let spaced = trimmed.contains([' ', '\t', '\n', '\r']);
    if spaced || rest.contains(['?', '#']) || host.is_empty() || host.contains(['@', ':']) {
        return SHAPE;
    }
    let parts: Vec<&str> = path.trim_matches('/').split('/').collect();
    if parts.len() != 4 || parts[2] != "pull" {
        return Some("pull request url path must be /owner/repository/pull/number");
    }
    if parts
        .iter()
        .any(|part| part.is_empty() || part.contains('%'))
    {
        return Some("pull request url contains an invalid path component");
    }
    let positive = parts[3].parse::<i64>().is_ok_and(|number| number > 0);
    (!positive).then_some("pull request url number must be positive")
}

/// What the commands that move a check have in common.
#[derive(Default)]
struct CheckAsked {
    seed: String,
    id: String,
    text: String,
    detail: String,
    evidence: Vec<String>,
    commit: String,
    shared: bool,
    ring: bool,
}

#[methods]
impl Daemon {
    pub async fn session_or_owner(&self, session: &str) -> Option<Actor> {
        Some(match session {
            "" => Actor::USER,
            session => self.party_of_session(session).await.actor(),
        })
    }

    pub async fn caller_actor(&self, caller: &Caller) -> Option<Actor> {
        match &caller.client {
            Some(client) => Some(Actor::client(&client.id[..])),
            None => self.session_or_owner(&caller.session).await,
        }
    }

    /// Resolves what a command names, within the profile of its caller.
    pub async fn command_scope(&self, caller: &Caller, asked: Scope) -> Result<Scope<ProfileID>> {
        self.asked_scope(caller, asked, false).await
    }

    /// A client sees no other profile, so a seed of one is to it a seed that is not there.
    async fn asked_scope(
        &self,
        caller: &Caller,
        asked: Scope,
        archive: bool,
    ) -> Result<Scope<ProfileID>> {
        let asked = Scope {
            session: caller.session.clone(),
            profile: ProfileRef::new(&caller.profile),
            ..asked
        };
        if caller.client.is_none() {
            return self.scope(asked, "", archive).await;
        }
        let scope = self.scope(asked, &caller.profile, false).await;
        scope.map_err(Error::hiding_other_profiles)
    }

    async fn command_seed(&self, caller: &Caller, seed: &str) -> Result<Scope<ProfileID>> {
        let asked = Scope {
            seed: seed.into(),
            ..Scope::default()
        };
        self.command_scope(caller, asked).await
    }

    /// As `command_seed`, for a command that also reads the seeds of a deleted profile.
    async fn command_archived_seed(&self, caller: &Caller, seed: &str) -> Result<Scope<ProfileID>> {
        let asked = Scope {
            seed: seed.into(),
            ..Scope::default()
        };
        self.asked_scope(caller, asked, true).await
    }

    pub async fn seed_search_command(
        self: Arc<Self>,
        _: CancelCtx,
        caller: Caller,
        args: SeedSearchArgs,
    ) -> Answer {
        let scope = self.command_scope(&caller, Scope::default()).await?;
        let limit = args.limit.unwrap_or_default();
        Then::answer(
            &self
                .seed_search(&args.query, limit, scope.profile.as_str())
                .await?,
        )
    }

    pub async fn seed_plant_command(
        self: Arc<Self>,
        ctx: CancelCtx,
        caller: Caller,
        args: SeedPlantArgs,
    ) -> Answer {
        let checks: Vec<_> = args
            .checks
            .iter()
            .map(|entry| planted_check(entry))
            .collect();
        let asked = Scope {
            part_of: args.part_of.trim().into(),
            discovered_from: args.discovered_from.trim().into(),
            ..Scope::default()
        };
        let scope = self.command_scope(&caller, asked).await?;
        let new = NewSeed {
            title: args.title,
            body: args.body,
            checks: check_definitions(&checks),
            discovered_from: scope.discovered_from,
            from: PlantedFrom {
                profile_id: scope.profile.into_inner(),
                bed: args.bed.trim().into(),
                part_of: scope.part_of,
                session: scope.session,
                directory: caller.directory.trim().into(),
            },
        };
        let by = self.caller_actor(&caller).await;
        Then::answer(&self.seed_plant(&ctx, new, by).await?)
    }

    pub async fn seed_plot_command(
        self: Arc<Self>,
        ctx: CancelCtx,
        caller: Caller,
        args: SeedPlotArgs,
    ) -> Answer {
        let raw = args.plot.as_ref().map_or("", |plot| plot.get());
        let plot = plot_payload(raw).map_err(|err| {
            refuse(
                CODE_NOT_A_PLOT,
                format!("this is not a plot payload: {err}"),
            )
        })?;
        let asked = Scope {
            part_of: plot.part_of,
            discovered_from: plot.discovered_from,
            ..Scope::default()
        };
        let scope = self.command_scope(&caller, asked).await?;
        let bed = plot.bed.trim().to_string();
        let children = plot.children.into_iter().map(|child| PlotChildSpec {
            title: child.title.trim().into(),
            body: child.body,
            checks: check_definitions(&child.checks),
            after: child.after,
        });
        let spec = PlotSpec {
            title: plot.title.trim().into(),
            body: plot.body,
            checks: check_definitions(&plot.checks),
            part_of: scope.part_of.clone(),
            discovered_from: scope.discovered_from,
            bed: bed.clone(),
            children: children.collect(),
        };
        let from = PlantedFrom {
            profile_id: scope.profile.into_inner(),
            bed,
            part_of: scope.part_of,
            session: scope.session,
            directory: caller.directory.trim().into(),
        };
        let by = self.caller_actor(&caller).await;
        Then::answer(&self.seed_plot(&ctx, spec, from, by).await?)
    }

    async fn run_seed_link(
        self: &Arc<Self>,
        caller: Caller,
        ends: (String, String),
        kind: String,
        unlink: bool,
    ) -> Answer {
        let asked = Scope {
            seed: ends.0,
            to_seed: ends.1,
            ..Scope::default()
        };
        let scope = self.command_scope(&caller, asked).await?;
        let edge = EdgeAsked {
            from: scope.seed,
            kind,
            to: scope.to_seed,
            unlink,
            profile: scope.profile.into_inner(),
            session: scope.session,
        };
        let by = self.caller_actor(&caller).await;
        Then::answer(&self.seed_link(&edge, by.as_ref()).await?)
    }

    pub async fn seed_link_command(
        self: Arc<Self>,
        _: CancelCtx,
        caller: Caller,
        args: SeedLinkArgs,
    ) -> Answer {
        self.run_seed_link(caller, (args.a, args.b), args.relation, false)
            .await
    }

    pub async fn seed_unlink_command(
        self: Arc<Self>,
        _: CancelCtx,
        caller: Caller,
        args: SeedUnlinkArgs,
    ) -> Answer {
        self.run_seed_link(caller, (args.a, args.b), args.relation, true)
            .await
    }

    pub async fn seed_ls_command(
        self: Arc<Self>,
        _: CancelCtx,
        caller: Caller,
        args: SeedLsArgs,
    ) -> Answer {
        let (plot, bed) = (args.plot.trim(), args.bed.trim());
        let refused = if !args.stale && !args.window.is_empty() {
            Some((
                CODE_WINDOW_WITHOUT_STALE,
                "{window} is the stale window; it only means something with {stale}",
            ))
        } else if !plot.is_empty() && args.stale {
            Some((
                CODE_PLOT_AND_STALE,
                "{plot} lists every child of the plot and {stale} narrows the whole garden; pass one of them",
            ))
        } else if args.waiting && (!plot.is_empty() || args.stale) {
            Some((
                CODE_WAITING_WITH_SCOPE,
                "{waiting} narrows the whole garden to seeds with an open wait; pass it without {plot} or {stale}",
            ))
        } else if !bed.is_empty() && !plot.is_empty() {
            Some((
                CODE_BED_WITH_PLOT,
                "{plot} lists every child of one plot and {bed} filters across beds; pass one of them",
            ))
        } else {
            None
        };
        if let Some((code, text)) = refused {
            return Err(refuse(code, text).into());
        }
        let mut list = ListAsked {
            bed: bed.into(),
            waiting: args.waiting,
            ..ListAsked::default()
        };
        let window = args.window.trim();
        if plot.is_empty() && !args.waiting {
            list.stale = args.stale;
            if !window.is_empty() {
                let nanos = parse_duration(window).ok().filter(|nanos| *nanos > 0);
                let nanos = nanos.ok_or_else(|| {
                    let window = quote(window);
                    let text = format!("{window} is not a window; say it like 72h or 14d");
                    refuse(CODE_BAD_WINDOW, text)
                })?;
                list.stale_window_seconds = nanos / NANOS_PER_SECOND;
            }
        }
        let asked = Scope {
            plot: plot.into(),
            ..Scope::default()
        };
        let scope = self.command_scope(&caller, asked).await?;
        (list.plot, list.profile) = (scope.plot, scope.profile.into_inner());
        Then::answer(&self.seed_list(&list).await?)
    }

    pub async fn show_for(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        caller: &Caller,
        seed: &str,
        since: Option<i64>,
    ) -> Result<SeedShowResult> {
        let scope = self.command_archived_seed(caller, seed).await?;
        self.seed_show(ctx, &scope.seed, since, &scope.session)
            .await
    }

    pub async fn seed_show_command(
        self: Arc<Self>,
        ctx: CancelCtx,
        caller: Caller,
        args: SeedShowArgs,
    ) -> Answer {
        if args.since.is_some() && !args.section.is_empty() {
            let text = "{since} reads log entries and {section} reads the body; pass one";
            return Err(refuse(CODE_SINCE_AND_SECTION, text).into());
        }
        if args.since.is_some() && args.blocks {
            let text = "{since} reads log entries and {blocks} annotates the body; pass one";
            return Err(refuse(CODE_SINCE_AND_BLOCKS, text).into());
        }
        let since = bookmark(args.since)?;
        let mut shown = self.show_for(&ctx, &caller, &args.seed, since).await?;
        let id = shown.seed.id.clone();
        let of_seed = |part: &str| format!("{id}  {}\n\n{part}\n", shown.seed.title);
        if args.blocks {
            let body = self
                .read_seed_body_doc(&id)
                .await
                .map_err(failure("show"))?;
            let options = ProjectOpts {
                blocks: true,
                section: args.section.clone(),
            };
            let projected = project_markdown(&body.resolve_doc(), &options);
            if !args.section.is_empty() {
                if let Ok(projected) = projected {
                    return Then::answer(&of_seed(projected.markdown.trim_end_matches('\n')));
                }
                let part = section(&shown.seed.body, &args.section);
                let part = part.map_err(|err| failure("show")(err.into()))?;
                return Then::answer(&of_seed(&part));
            }
            let projected = projected.map_err(|err| failure("show")(err.to_string().into()))?;
            shown.seed.body = projected.markdown;
        } else if !args.section.is_empty() {
            let part = section(&shown.seed.body, &args.section);
            let part = part.map_err(|err| after(id.clone())(err.into()))?;
            return Then::answer(&of_seed(&part));
        }
        self.consume_seed_bell(&caller.session, &id).await;
        Then::answer(&shown)
    }

    pub async fn seed_notes_command(
        self: Arc<Self>,
        _: CancelCtx,
        caller: Caller,
        args: SeedNotesArgs,
    ) -> Answer {
        let since = bookmark(args.since)?;
        let scope = self.command_archived_seed(&caller, &args.seed).await?;
        let asked = NotesAsked {
            seed_id: scope.seed,
            reader: SessionID::new(scope.session),
            kind: some_text(args.kind.trim()),
            since,
            limit: args.limit.filter(|limit| *limit > 0),
        };
        Then::answer(&self.seed_notes_read(&asked).await?)
    }

    pub async fn note_for(
        &self,
        caller: &Caller,
        mut msg: SeedNoteMessage,
    ) -> Result<SeedNoteResult> {
        let scope = self.command_seed(caller, &msg.seed_id).await?;
        msg.seed_id = scope.seed;
        msg.profile_id = Some(ProfileRef::new(scope.profile.as_str()));
        msg.source_session_id = some_text(&scope.session).map(SessionID::new);
        let by = self.caller_actor(caller).await;
        self.seed_note(&msg, by).await
    }

    pub async fn seed_note_command(
        self: Arc<Self>,
        _: CancelCtx,
        caller: Caller,
        args: SeedNoteArgs,
    ) -> Answer {
        let msg = SeedNoteMessage {
            seed_id: args.seed,
            body: args.text,
            ring: some_true(args.ring),
            kind: args.handoff.then(|| NOTE_KIND_HANDOFF.into()),
            ..SeedNoteMessage::default()
        };
        Then::answer(&self.note_for(&caller, msg).await?)
    }

    pub async fn seed_ready_command(
        self: Arc<Self>,
        _: CancelCtx,
        caller: Caller,
        args: SeedReadyArgs,
    ) -> Answer {
        let asked = Scope {
            plot: args.plot.trim().into(),
            ..Scope::default()
        };
        let scope = self.command_scope(&caller, asked).await?;
        let reading = self.seed_ready(
            &scope.plot,
            args.all,
            scope.profile.as_str(),
            &scope.session,
        );
        Then::answer(&reading.await?)
    }

    pub async fn seed_prime_command(
        self: Arc<Self>,
        ctx: CancelCtx,
        caller: Caller,
        _: SeedPrimeArgs,
    ) -> Answer {
        self.seed_ready_command(ctx, caller, SeedReadyArgs::default())
            .await
    }

    pub async fn seed_guide_command(
        self: Arc<Self>,
        _: CancelCtx,
        _: Caller,
        _: SeedGuideArgs,
    ) -> Answer {
        let guide = builtin().render("authoring-agent", "seed-guide", &[]);
        Then::teach(guide.map_err(|err| err.to_string())?.text)
    }

    async fn move_for(
        self: &Arc<Self>,
        caller: &Caller,
        mut msg: SeedTransitionMessage,
    ) -> Result<SeedTransitionResult> {
        let scope = self.command_seed(caller, &msg.seed_id).await?;
        msg.seed_id = scope.seed;
        msg.profile_id = Some(ProfileRef::new(scope.profile.as_str()));
        msg.source_session_id = some_text(&scope.session).map(SessionID::new);
        let by = self.caller_actor(caller).await;
        self.seed_transition(&msg, by).await
    }

    async fn run_seed_move(
        self: &Arc<Self>,
        caller: Caller,
        verb: &str,
        (seed, reason, force): (String, String, bool),
        assignee: &str,
    ) -> Answer {
        let msg = SeedTransitionMessage {
            seed_id: seed,
            verb: verb.into(),
            assignee: some_text(assignee.trim()),
            force: some_true(force),
            reason: some_text(&reason),
            ..SeedTransitionMessage::default()
        };
        Then::answer(&self.move_for(&caller, msg).await?)
    }

    pub async fn seed_tend_command(
        self: Arc<Self>,
        _: CancelCtx,
        caller: Caller,
        args: SeedTendArgs,
    ) -> Answer {
        let moved = (args.seed, args.reason, args.force);
        self.run_seed_move(caller, "tend", moved, &args.for_).await
    }

    pub async fn seed_park_command(
        self: Arc<Self>,
        _: CancelCtx,
        caller: Caller,
        args: SeedParkArgs,
    ) -> Answer {
        let moved = (args.seed, args.reason, args.force);
        self.run_seed_move(caller, "park", moved, "").await
    }

    pub async fn seed_replant_command(
        self: Arc<Self>,
        _: CancelCtx,
        caller: Caller,
        args: SeedReplantArgs,
    ) -> Answer {
        let moved = (args.seed, args.reason, args.force);
        self.run_seed_move(caller, "replant", moved, "").await
    }

    pub async fn seed_wither_command(
        self: Arc<Self>,
        _: CancelCtx,
        caller: Caller,
        args: SeedWitherArgs,
    ) -> Answer {
        let moved = (args.seed, args.reason, args.force);
        self.run_seed_move(caller, "wither", moved, "").await
    }

    pub async fn seed_harvest_command(
        self: Arc<Self>,
        _: CancelCtx,
        caller: Caller,
        args: SeedHarvestArgs,
    ) -> Answer {
        let mut msg = SeedTransitionMessage {
            seed_id: args.seed,
            verb: "harvest".into(),
            force: some_true(args.force),
            reason: some_text(&args.reason),
            ..SeedTransitionMessage::default()
        };
        let refused = match (args.when_merged, args.clear) {
            (false, false) if !args.pr.is_empty() => Some((
                CODE_PR_WITHOUT_WHEN_MERGED,
                "{pr} names the pull request whose merge harvests the seed, so it comes only with {when_merged}",
            )),
            (false, true) => Some((
                CODE_CLEAR_WITHOUT_WHEN_MERGED,
                "{clear} disarms harvest-on-merge; say the whole thing: `{attn seed harvest <id> --when-merged --clear}`",
            )),
            (true, true) if !args.reason.is_empty() => Some((
                CODE_CLEAR_WITH_REASON,
                "{clear} takes no reason; put it on the log with `{attn seed note <id> -m \"…\"}`",
            )),
            (true, true) if !args.pr.is_empty() => Some((
                CODE_CLEAR_WITH_PR,
                "{clear} disarms harvest-on-merge, so it takes no {pr}",
            )),
            _ => None,
        };
        if let Some((code, text)) = refused {
            return Err(refuse(code, text).into());
        }
        if args.when_merged && args.clear {
            msg.clear_harvest_when = Some(true);
        } else if args.when_merged {
            if !args.pr.is_empty()
                && let Some(problem) = pull_request_url_problem(&args.pr)
            {
                let text = format!("{} is not a pull request url: {problem}", quote(&args.pr));
                return Err(refuse(CODE_NOT_A_PR_URL, text).into());
            }
            msg.when_merged = Some(SeedHarvestWhenMerged {
                pull_request_url: some_text(&args.pr),
            });
        }
        Then::answer(&self.move_for(&caller, msg).await?)
    }

    async fn run_seed_check(
        self: &Arc<Self>,
        ctx: CancelCtx,
        caller: Caller,
        verb: &str,
        args: CheckAsked,
    ) -> Answer {
        let defines = verb == "add" || verb == "edit";
        let id = args.id.to_uppercase();
        if defines && !id.is_empty() && validate_check_id(&id).is_err() {
            let text = format!(
                "{} is not a check id; the statement goes in {{statement}}",
                quote(&args.id)
            );
            return Err(refuse(CODE_NOT_A_CHECK_ID, text).into());
        }
        let text = match args.detail.is_empty() {
            true => args.text,
            false => format!("{}\n{}", args.text, args.detail),
        };
        let text = text.trim();
        if defines && text.is_empty() {
            let text = "needs the statement in {statement}: what this seed must prove";
            return Err(refuse(CODE_NEEDS_STATEMENT, text).into());
        }
        let (files, cited): (Vec<String>, Vec<String>) = args
            .evidence
            .into_iter()
            .partition(|evidence| filepath::is_abs(evidence));
        let scope = self.command_seed(&caller, &args.seed).await?;
        let msg = SeedCheckMessage {
            seed_id: scope.seed,
            verb: verb.into(),
            shared: some_true(args.shared),
            ring: some_true(args.ring),
            check_id: some_text(&id),
            text: some_text(text).filter(|_| defines),
            summary: some_text(text).filter(|_| !defines),
            commit: some_text(&args.commit),
            evidence: Some(cited).filter(|cited| !cited.is_empty()),
            evidence_files: Some(files).filter(|files| !files.is_empty()),
            source_session_id: some_text(&scope.session).map(SessionID::new),
            profile_id: Some(ProfileRef::new(scope.profile.as_str())),
            ..SeedCheckMessage::default()
        };
        let by = self.caller_actor(&caller).await;
        let moving = self.move_check(&ctx, &msg, scope.profile.as_str(), by);
        Then::answer(&moving.await.map_err(failure("check"))?)
    }

    pub async fn seed_check_add_command(
        self: Arc<Self>,
        ctx: CancelCtx,
        caller: Caller,
        args: SeedCheckAddArgs,
    ) -> Answer {
        let asked = CheckAsked {
            seed: args.seed,
            id: args.id,
            text: args.statement,
            shared: args.shared,
            ring: args.ring,
            ..CheckAsked::default()
        };
        self.run_seed_check(ctx, caller, "add", asked).await
    }

    pub async fn seed_check_edit_command(
        self: Arc<Self>,
        ctx: CancelCtx,
        caller: Caller,
        args: SeedCheckEditArgs,
    ) -> Answer {
        let asked = CheckAsked {
            seed: args.seed,
            id: args.id,
            text: args.statement,
            ring: args.ring,
            ..CheckAsked::default()
        };
        self.run_seed_check(ctx, caller, "edit", asked).await
    }

    pub async fn seed_check_report_command(
        self: Arc<Self>,
        ctx: CancelCtx,
        caller: Caller,
        args: SeedCheckReportArgs,
    ) -> Answer {
        let said = format!("{}\n{}", args.summary, args.detail);
        let mut problems: Vec<String> = Vec::new();
        if let Err(err) = parse_report_text(said.trim()) {
            problems.push(err.mentioned().into());
        }
        let ask = CallerAsk {
            evidence: args.evidence,
            commit: args.commit.trim().into(),
            ..CallerAsk::default()
        };
        let found = self.ask_callers_machine(&ctx, &caller, ask).await?;
        problems.extend(found.problems);
        refuse_caller_problems(&problems)?;
        let asked = CheckAsked {
            seed: args.seed,
            id: args.id,
            text: args.summary,
            detail: args.detail,
            evidence: found.evidence,
            commit: found.commit.unwrap_or_default(),
            ring: args.ring,
            ..CheckAsked::default()
        };
        self.run_seed_check(ctx, caller, "report", asked).await
    }

    pub async fn seed_check_confirm_command(
        self: Arc<Self>,
        ctx: CancelCtx,
        caller: Caller,
        args: SeedCheckConfirmArgs,
    ) -> Answer {
        let moved = (args.seed, args.id, args.how, args.ring);
        self.run_seed_check_word(ctx, caller, "confirm", moved)
            .await
    }

    pub async fn seed_check_reject_command(
        self: Arc<Self>,
        ctx: CancelCtx,
        caller: Caller,
        args: SeedCheckRejectArgs,
    ) -> Answer {
        let moved = (args.seed, args.id, args.proof, args.ring);
        self.run_seed_check_word(ctx, caller, "reject", moved).await
    }

    pub async fn seed_check_remove_command(
        self: Arc<Self>,
        ctx: CancelCtx,
        caller: Caller,
        args: SeedCheckRemoveArgs,
    ) -> Answer {
        let moved = (args.seed, args.id, args.reason, args.ring);
        self.run_seed_check_word(ctx, caller, "remove", moved).await
    }

    pub async fn seed_check_restore_command(
        self: Arc<Self>,
        ctx: CancelCtx,
        caller: Caller,
        args: SeedCheckRestoreArgs,
    ) -> Answer {
        let moved = (args.seed, args.id, args.reason, args.ring);
        self.run_seed_check_word(ctx, caller, "restore", moved)
            .await
    }

    pub async fn seed_check_uncheck_command(
        self: Arc<Self>,
        ctx: CancelCtx,
        caller: Caller,
        args: SeedCheckUncheckArgs,
    ) -> Answer {
        let moved = (args.seed, args.id, args.reason, args.ring);
        self.run_seed_check_word(ctx, caller, "uncheck", moved)
            .await
    }

    pub async fn seed_check_reopen_command(
        self: Arc<Self>,
        ctx: CancelCtx,
        caller: Caller,
        args: SeedCheckReopenArgs,
    ) -> Answer {
        let moved = (args.seed, args.id, args.reason, args.ring);
        self.run_seed_check_word(ctx, caller, "reopen", moved).await
    }

    async fn run_seed_check_word(
        self: &Arc<Self>,
        ctx: CancelCtx,
        caller: Caller,
        verb: &str,
        (seed, id, text, ring): (String, String, String, bool),
    ) -> Answer {
        let asked = CheckAsked {
            seed,
            id,
            text,
            ring,
            ..CheckAsked::default()
        };
        self.run_seed_check(ctx, caller, verb, asked).await
    }

    async fn run_seed_watch(&self, caller: Caller, seed: &str, watching: bool) -> Answer {
        let asked = Scope {
            session: caller.session.clone(),
            profile: ProfileRef::new(&caller.profile),
            seed: seed.into(),
            ..Scope::default()
        };
        let scope = self.scope(asked, "", false).await?;
        let watched = self.seed_watch(&scope.seed, &scope.session, watching);
        Then::answer(&watched.await?)
    }

    pub async fn seed_watch_command(
        self: Arc<Self>,
        _: CancelCtx,
        caller: Caller,
        args: SeedWatchArgs,
    ) -> Answer {
        self.run_seed_watch(caller, &args.seed, true).await
    }

    pub async fn seed_unwatch_command(
        self: Arc<Self>,
        _: CancelCtx,
        caller: Caller,
        args: SeedUnwatchArgs,
    ) -> Answer {
        self.run_seed_watch(caller, &args.seed, false).await
    }

    pub async fn seed_authorization_command(
        self: Arc<Self>,
        _: CancelCtx,
        caller: Caller,
        args: SeedAuthorizationArgs,
    ) -> Answer {
        let words = args.words.trim();
        if !args.words.is_empty() && words.is_empty() {
            let text = "the words are empty; {clear} removes the authorization";
            return Err(refuse(CODE_EMPTY_WORDS, text).into());
        }
        if !words.is_empty() && args.clear {
            let text = "pass the new words or {clear}, not both";
            return Err(refuse(CODE_WORDS_AND_CLEAR, text).into());
        }
        let scope = self.command_seed(&caller, &args.seed).await?;
        let msg = SeedAuthorizationMessage {
            seed_id: scope.seed,
            text: some_text(words),
            clear: some_true(args.clear),
            source_session_id: some_text(&scope.session).map(SessionID::new),
            profile_id: Some(ProfileRef::new(scope.profile.as_str())),
            ..SeedAuthorizationMessage::default()
        };
        let by = self.caller_actor(&caller).await;
        let result = self.seed_authorization(&msg, by.as_ref()).await;
        Then::answer(&result.map_err(failure("authorization"))?)
    }

    pub async fn presence_command(
        self: Arc<Self>,
        ctx: CancelCtx,
        caller: Caller,
        args: PresenceArgs,
    ) -> Answer {
        let mut result = PresenceResult {
            session_id: SessionID::new(&caller.session),
            seed_ids: Vec::new(),
        };
        if caller.session.is_empty() || args.session_only {
            return Then::answer(&result);
        }
        if !self.enrollment_status().is_home() {
            return Ok(self.forward_command(&ctx, &caller, "presence", "").await?);
        }
        result.seed_ids = self.presence_seeds(&caller).await?;
        Then::answer(&result)
    }

    /// The seed that the caller's session was sent to, and those that it tends.
    pub async fn presence_seeds(self: &Arc<Self>, caller: &Caller) -> Result<Vec<String>> {
        let stake = self.stake_in_own_profile(&caller.session).await;
        let mut seeds = Vec::from_iter(stake);
        for id in self.seeds_tended_by(caller).await? {
            if !seeds.contains(&id) {
                seeds.push(id);
            }
        }
        Ok(seeds)
    }

    async fn stake_in_own_profile(&self, session: &str) -> Option<String> {
        let session = self
            .store
            .across_profiles("presence stake lookup loads session to verify its profile")
            .session(session)
            .await?;
        let dispatch = self.garden_dispatch(session.id.as_str()).await?;
        let stake = attnd_base::garden::dispatches::active_crown(&dispatch);
        if stake.is_empty() {
            return None;
        }
        let (seed, _) = self.read_seed(stake).await.ok()?;
        (seed.profile_id == session.profile_id.as_str()).then(|| stake.into())
    }

    pub async fn seeds_tended_by(self: &Arc<Self>, caller: &Caller) -> Result<Vec<String>> {
        let scope = self.command_scope(caller, Scope::default()).await?;
        let mut tended = self.tended_seeds(scope.profile.as_str()).await?;
        let own = tended.remove(&caller.session[..]).unwrap_or_default();
        Ok(own.into_iter().map(|seed| seed.id).collect())
    }

    /// The seeds that each session holds now, by the session. No profile asks for the sessions of all of them.
    pub async fn tended_seeds(&self, profile: &str) -> Result<HashMap<SessionID, Vec<TendedSeed>>> {
        let garden = match self.remembered_garden_seeds().await {
            Err(DocError::Undeclared { .. }) => return Ok(HashMap::new()),
            garden => garden?,
        };
        let parties = self.read_parties().await?;
        let mut tended: HashMap<SessionID, Vec<TendedSeed>> = HashMap::new();
        for seed in &garden.seeds {
            let asked = profile.is_empty() || seed.profile_id == profile;
            let Some(tender) = seed.tender.as_ref().filter(|_| asked) else {
                continue;
            };
            if seed.status != STATUS_GROWING {
                continue;
            }
            if let Some(session) = parties.view(tender).session_id {
                tended.entry(session).or_default().push(TendedSeed {
                    id: seed.id.clone(),
                    title: seed.title.clone(),
                });
            }
        }
        Ok(tended)
    }
}
