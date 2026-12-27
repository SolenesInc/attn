//! `attnd pr wait-ready`: looks at one pull request until there is something to do about it.

use std::time::{Duration, SystemTime};

use attn::go::flag::{Flag, FlagDefault, FlagSet};
use attn_asks::automation::parse_pull_request_url;
use attn_foundation::{config, launchenv};
use attn_git::github::{
    QueryTransport, Variables, fetch_pull_request_feedback, fetch_pull_request_readiness,
};
use attn_git::prreadiness::{
    self, Action, Evaluation, Mode, Observation, OwnComments, preserve_feedback_cursor,
};
use attn_machine::run::combined_output_of;
use attn_rt::golang::text::equal_fold;
use attn_rt::golang::{filepath, quote, rfc3339_nano, timeparse, zero_time};
use attn_rt::{CancelCtx, golang};
use serde::Serialize;
use serde_json::Value;

use super::analytics::{
    INVALID_VALUE, OnFlagError, command_path, exit, parse_flags, record_usage_error,
    set_command_path,
};
use super::pr_cursor::{self, Cursor};
use super::{block_on, disk, errprintln, outprint, outprintln, short_sha, try_print_json};

const EXIT_USAGE: i32 = 2;
const EXIT_ERROR: i32 = 5;
const DEFAULT_TIMEOUT: Duration = Duration::from_mins(30);
const DEFAULT_INTERVAL: Duration = Duration::from_secs(20);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Outcome {
    Merged,
    Closed,
    ChecksFailed,
    ChangesRequested,
    Comment,
    Reply,
    ThreadReopened,
    Ready,
    MonitoringOutage,
    Timeout,
}

/// The outcomes that a look can have, the most urgent first.
const RANKED: [Outcome; 9] = [
    Outcome::Merged,
    Outcome::Closed,
    Outcome::ChecksFailed,
    Outcome::ChangesRequested,
    Outcome::Comment,
    Outcome::Reply,
    Outcome::ThreadReopened,
    Outcome::Ready,
    Outcome::MonitoringOutage,
];

impl Outcome {
    fn of_action(kind: &str) -> Option<Outcome> {
        match kind {
            "inline_comment" | "review" => Some(Outcome::Comment),
            _ => RANKED.into_iter().find(|outcome| outcome.as_str() == kind),
        }
    }

    fn as_str(self) -> &'static str {
        match self {
            Outcome::Merged => "merged",
            Outcome::Closed => "closed",
            Outcome::ChecksFailed => "checks_failed",
            Outcome::ChangesRequested => "changes_requested",
            Outcome::Comment => "comment",
            Outcome::Reply => "reply",
            Outcome::ThreadReopened => "thread_reopened",
            Outcome::Ready => "ready",
            Outcome::MonitoringOutage => "monitoring_outage",
            Outcome::Timeout => "timeout",
        }
    }

    fn exit_code(self) -> i32 {
        match self {
            Outcome::Ready => 0,
            Outcome::ChecksFailed => 1,
            Outcome::ChangesRequested => 3,
            Outcome::Comment | Outcome::Reply | Outcome::ThreadReopened => 4,
            Outcome::Timeout => 124,
            Outcome::Merged | Outcome::Closed | Outcome::MonitoringOutage => EXIT_ERROR,
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
struct PullRequest {
    host: String,
    owner: String,
    name: String,
    number: i64,
}

impl PullRequest {
    fn repo(&self) -> String {
        format!("{}/{}", self.owner, self.name)
    }

    fn cursor_path(&self, dir: &str) -> String {
        let host = match &self.host[..] {
            "" => "github.com",
            host => host,
        };
        let file = format!("{}.json", self.number);
        filepath::join(&[dir, host, &self.owner, &self.name, &file])
    }
}

struct Options {
    target: PullRequest,
    mode: Mode,
    reviewer: String,
    ignored_authors: Vec<String>,
    timeout: Duration,
    interval: Duration,
    json: bool,
    /// Feedback after this moment is reported, whatever earlier waits have reported.
    since: Option<SystemTime>,
    reset: bool,
}

/// One look at the pull request. Without outcomes there is nothing to do about it yet.
struct Look {
    outcomes: Vec<Outcome>,
    actions: Vec<Action>,
    observation: Option<Observation>,
    evaluation: Evaluation,
    /// Why this look could not see everything.
    delayed: Option<String>,
    cursor: Cursor,
    /// The cursor to keep until the outcome has been printed, so that a wait that ends before that reports it again.
    unreported: Cursor,
}

struct Gh<'a> {
    program: &'a str,
    target: &'a PullRequest,
}

impl QueryTransport for Gh<'_> {
    async fn graphql(
        &self,
        ctx: &CancelCtx,
        document: &str,
        variables: Variables,
    ) -> attn_git::Result<Vec<u8>> {
        let mut args: Vec<String> = ["api", "graphql", "-f"].map(String::from).to_vec();
        args.push(format!("query={document}"));
        for name in ["owner", "name", "number", "cursor", "id"] {
            let (flag, value) = match variables.get(name) {
                None => continue,
                Some(Value::String(text)) => ("-f", text.clone()),
                Some(number) => ("-F", number.to_string()),
            };
            args.extend([flag.into(), format!("{name}={value}")]);
        }
        let PullRequest { host, .. } = self.target;
        if !host.is_empty() && host != "github.com" {
            args.extend(["--hostname".into(), host.clone()]);
        }
        let repo = format!("{host}/{}", self.target.repo());
        let mut command = attn_rt::process::command(self.program);
        command.args(args).env("GH_REPO", repo);
        let ran = combined_output_of(ctx, self.program, command).await;
        if ran.ended.is_ok() {
            return Ok(ran.output.into_bytes());
        }
        Err(match ctx.err() {
            Some(ended) => attn_git::Error::ended(ended),
            None => attn_git::Error::new(format!("gh api graphql: {}", ran.output.trim())),
        })
    }
}

pub fn run(args: &[String]) {
    let code = execute(args);
    if code != 0 {
        exit(code);
    }
}

fn execute(args: &[String]) -> i32 {
    let Some((_, args)) = args.split_first().filter(|(name, _)| *name == "wait-ready") else {
        errprintln!("attnd pr: only wait-ready runs here; use attn pr for every other command");
        return EXIT_USAGE;
    };
    set_command_path("pr wait-ready");
    let opts = match parse(args) {
        Ok(opts) => opts,
        Err(err) => {
            errprintln!("pr wait-ready: {err}");
            return EXIT_USAGE;
        }
    };
    let Some(gh) = disk(|fs| launchenv::look_path(fs, "gh")) else {
        errprintln!("pr wait-ready: gh is required");
        return EXIT_USAGE;
    };
    let dir = filepath::join(&[&config::data_dir(), "pr-wait"]);
    let path = opts.target.cursor_path(&dir);
    let mut cursor = Cursor::default();
    if !opts.reset && opts.since.is_none() {
        cursor = disk(|fs| pr_cursor::load(fs, &path)).unwrap_or_else(|err| {
            errprintln!("pr wait-ready: {err}; starting from the current state");
            Cursor::default()
        });
    }
    let look = block_on(wait(&opts, &gh, cursor));
    let save = |cursor: &Cursor, what: &str| {
        #[expect(
            clippy::disallowed_methods,
            reason = "a command is a process of its own, without the daemon's clock"
        )]
        let saved = disk(|fs| pr_cursor::save(fs, &dir, &path, cursor, SystemTime::now()));
        if let Err(err) = saved {
            errprintln!("pr wait-ready: could not {what} cursor: {err}");
        }
    };
    save(&look.unreported, "save");
    let code = report(&look, &opts);
    save(&look.cursor, "acknowledge");
    code
}

/// Looks until there is an outcome, which a passed time limit is too.
#[expect(
    clippy::disallowed_methods,
    reason = "a command is a process of its own, without the daemon's clock"
)]
async fn wait(opts: &Options, gh: &str, mut cursor: Cursor) -> Look {
    let (ctx, _limit) = CancelCtx::background().with_timeout(opts.timeout);
    loop {
        let mut look = observe(&ctx, opts, gh, cursor, SystemTime::now()).await;
        if !look.outcomes.is_empty() {
            return look;
        }
        if let Some(line) = progress_line(&look) {
            match opts.json {
                true => errprintln!("{line}"),
                false => outprintln!("{line}"),
            }
        }
        let settles = look.evaluation.settling_until;
        let settles = settles.and_then(|at| at.duration_since(SystemTime::now()).ok());
        let pause = settles
            .filter(|left| !left.is_zero())
            .map_or(opts.interval, |left| left.min(opts.interval));
        if ctx.wait(tokio::time::sleep(pause)).await.is_err() {
            look.outcomes = vec![Outcome::Timeout];
            look.unreported = look.cursor.clone();
            return look;
        }
        cursor = look.cursor;
    }
}

async fn observe(
    ctx: &CancelCtx,
    opts: &Options,
    gh: &str,
    mut cursor: Cursor,
    now: SystemTime,
) -> Look {
    let original = cursor.clone();
    if cursor.mode != opts.mode.as_str() || !equal_fold(&cursor.reviewer, &opts.reviewer) {
        cursor.readiness = preserve_feedback_cursor(&cursor.readiness);
        cursor.mode = opts.mode.as_str().into();
        cursor.reviewer = opts.reviewer.clone();
    }
    let (gh, repo) = (
        Gh {
            program: gh,
            target: &opts.target,
        },
        opts.target.repo(),
    );
    let number = opts.target.number;
    let mut observation = match fetch_pull_request_readiness(ctx, &gh, &repo, number).await {
        Ok(observation) => observation,
        Err(err) => {
            let is_new = !cursor.outage_active;
            cursor.outage_active = true;
            return Look {
                outcomes: Vec::from_iter(is_new.then_some(Outcome::MonitoringOutage)),
                actions: Vec::new(),
                observation: None,
                evaluation: Evaluation::default(),
                delayed: Some(err.to_string()),
                cursor,
                unreported: original,
            };
        }
    };
    cursor.outage_active = false;
    let mut delayed = None;
    match fetch_pull_request_feedback(ctx, &gh, &repo, number).await {
        Ok((mut feedback, threads)) => {
            feedback.retain(|item| !opts.ignores(&item.author));
            observation.feedback = feedback;
            observation.threads = threads;
            observation.feedback_complete = true;
        }
        Err(err) => delayed = Some(err.to_string()),
    }
    if let Some(since) = opts.since {
        take_as_reported(&mut cursor.readiness, &observation, since);
    }
    let advanced = prreadiness::advance(
        &cursor.readiness,
        &observation,
        &opts.mode,
        &opts.reviewer,
        OwnComments::Ring,
        now,
    );
    let mut unreported = cursor.clone();
    unreported.readiness.head_sha = advanced.cursor.head_sha.clone();
    unreported.readiness.head_observed_at = advanced.cursor.head_observed_at;
    cursor.readiness = advanced.cursor;
    Look {
        outcomes: ranked_outcomes(&advanced.actions),
        actions: advanced.actions,
        observation: Some(observation),
        evaluation: advanced.evaluation,
        delayed,
        cursor,
        unreported,
    }
}

/// Starts a cursor that has seen no feedback yet from `since` instead of from now.
fn take_as_reported(
    cursor: &mut prreadiness::Cursor,
    observation: &Observation,
    since: SystemTime,
) {
    let is_new = !cursor.initialized || cursor.feedback_baseline_pending;
    if !is_new || !observation.feedback_complete {
        return;
    }
    cursor.initialized = true;
    cursor.feedback_baseline_pending = false;
    let older = observation
        .feedback
        .iter()
        .filter(|item| item.created_at.is_none_or(|created_at| created_at <= since));
    cursor
        .seen_feedback_ids
        .extend(older.map(|item| item.id.clone()));
    let threads = observation.threads.iter();
    cursor.thread_states = threads
        .map(|thread| (thread.id.clone(), thread.resolved))
        .collect();
}

fn ranked_outcomes(actions: &[Action]) -> Vec<Outcome> {
    let is_there = |outcome: &Outcome| {
        let mut kinds = actions.iter().map(|action| &action.kind);
        kinds.any(|kind| Outcome::of_action(kind) == Some(*outcome))
    };
    RANKED.into_iter().filter(is_there).collect()
}

fn progress_line(look: &Look) -> Option<String> {
    let head = short_sha(&look.observation.as_ref()?.head_sha);
    let Evaluation {
        state, description, ..
    } = &look.evaluation;
    let delayed = look.delayed.as_ref();
    let delayed = delayed.map(|err| format!(" (feedback delayed: {err})"));
    Some(format!(
        "{head} {state}: {description}{}",
        delayed.unwrap_or_default()
    ))
}

/// Its fields are in the order of their names, as Go writes a map.
#[derive(Serialize)]
struct Report<'a> {
    actions: Option<&'a [Action]>,
    cursor: &'a Cursor,
    description: &'a str,
    events: Vec<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    head: Option<&'a str>,
    health: &'static str,
    health_error: &'a str,
    mode: &'a str,
    outcome: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pr: Option<i64>,
    reason: &'a str,
    settling_until: Option<String>,
    state: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    url: Option<&'a str>,
}

/// Prints the outcome and answers with the code to exit with.
fn report(look: &Look, opts: &Options) -> i32 {
    let outcome = look.outcomes[0];
    if opts.json {
        let seen = look.observation.as_ref();
        let printed = try_print_json(&Report {
            actions: Some(&look.actions[..]).filter(|actions| !actions.is_empty()),
            cursor: &look.cursor,
            description: &look.evaluation.description,
            events: look.outcomes.iter().map(|event| event.as_str()).collect(),
            head: seen.map(|seen| &seen.head_sha[..]),
            health: if look.delayed.is_some() {
                "delayed"
            } else {
                "ok"
            },
            health_error: look.delayed.as_deref().unwrap_or_default(),
            mode: opts.mode.as_str(),
            outcome: outcome.as_str(),
            pr: seen.map(|seen| seen.number),
            reason: &look.evaluation.reason,
            settling_until: look.evaluation.settling_until.map(rfc3339_nano),
            state: &look.evaluation.state,
            url: seen.map(|seen| &seen.url[..]),
        });
        return printed.map_or(EXIT_ERROR, |()| outcome.exit_code());
    }
    let detail = match outcome {
        Outcome::Timeout => {
            let timeout = golang::duration_string(opts.timeout);
            format!("no actionable update after {timeout}")
        }
        Outcome::MonitoringOutage => look.delayed.clone().unwrap_or_default(),
        _ => look.evaluation.description.clone(),
    };
    let detail = match &detail[..] {
        "" => outcome.as_str(),
        detail => detail,
    };
    let mut text = format!("{}: {detail}\n", outcome.as_str());
    for action in &look.actions {
        let Some(feedback) = &action.feedback else {
            let details = action.details.iter();
            text.extend(details.map(|detail| format!("  {detail}\n")));
            continue;
        };
        let place = match &feedback.location[..] {
            "" => String::new(),
            location => format!(" on {location}"),
        };
        text += &format!("  {}{place}: {}\n", feedback.author, feedback.body.trim());
    }
    let url = look.observation.as_ref().map(|seen| &seen.url[..]);
    if let Some(url) = url.filter(|url| !url.is_empty()) {
        text += &format!("{url}\n");
    }
    outprint!("{text}");
    outcome.exit_code()
}

impl Options {
    fn ignores(&self, author: &str) -> bool {
        let mut ignored = self.ignored_authors.iter();
        ignored.any(|ignored| equal_fold(ignored, author.trim()))
    }
}

fn parse(args: &[String]) -> Result<Options, String> {
    let flag = |name, default, usage| Flag {
        name,
        default,
        usage,
    };
    let text = FlagDefault::String;
    let duration = |default: Duration| FlagDefault::Duration(default.as_nanos() as i64);
    let mut flags = FlagSet::new(
        "pr wait-ready",
        &[
            flag("repo", text(""), "[host/]owner/repository"),
            flag("mode", text("green"), "green, codex, or formal-review"),
            flag(
                "reviewer",
                text(""),
                "optional reviewer login for formal-review",
            ),
            flag("timeout", duration(DEFAULT_TIMEOUT), "maximum wait"),
            flag("interval", duration(DEFAULT_INTERVAL), "poll interval"),
            flag("json", FlagDefault::Bool(false), "emit the result as JSON"),
            flag(
                "reset",
                FlagDefault::Bool(false),
                "forget what earlier waits reported and baseline from the current state",
            ),
            flag(
                "since",
                text(""),
                "report feedback after this RFC3339 instant instead of resuming",
            ),
            flag(
                "ignore-author",
                FlagDefault::Repeated,
                "feedback author to ignore (repeatable)",
            ),
        ],
    );
    let named_first = args.split_first().filter(|(arg, _)| !arg.starts_with('-'));
    let (mut target, args) = named_first.map_or(("", args), |(target, args)| (target, args));
    let parsed = parse_flags(&mut flags, args, OnFlagError::Return);
    let mut authors = flags.repeated("ignore-author").iter();
    if let Some(blank) = authors.find(|author| author.trim().is_empty()) {
        record_usage_error(&command_path(), INVALID_VALUE);
        return Err(format!(
            "invalid value {} for flag -ignore-author: author must not be empty",
            quote(blank)
        ));
    }
    parsed.map_err(|err| err.to_string())?;
    match flags.args() {
        [] => {}
        [last] if target.is_empty() => target = last,
        _ => {
            return Err(
                "usage: attn pr wait-ready <number-or-url> [--repo [host/]owner/repository]".into(),
            );
        }
    }
    if target.is_empty() {
        return Err("pull request target is required".into());
    }
    let mode = prreadiness::parse_mode(flags.string("mode")).map_err(|err| err.to_string())?;
    let reviewer = flags.string("reviewer");
    prreadiness::validate_config(&mode, reviewer).map_err(|err| err.to_string())?;
    let positive = |name| {
        let nanos = u64::try_from(flags.duration(name)).ok();
        nanos.filter(|nanos| *nanos > 0).map(Duration::from_nanos)
    };
    let (Some(timeout), Some(interval)) = (positive("timeout"), positive("interval")) else {
        return Err("--timeout and --interval must be positive".into());
    };
    let since = match flags.string("since").trim() {
        "" => None,
        since => {
            let at = timeparse::rfc3339(since.as_bytes());
            let at = at.map_err(|err| format!("--since must be an RFC3339 timestamp: {err}"))?;
            Some(at).filter(|at| *at != zero_time())
        }
    };
    let ignored_authors = flags.repeated("ignore-author").iter();
    Ok(Options {
        target: parse_target(target, flags.string("repo"))?,
        mode,
        reviewer: reviewer.trim().into(),
        ignored_authors: ignored_authors.map(|author| author.trim().into()).collect(),
        timeout,
        interval,
        json: flags.bool("json"),
        since,
        reset: flags.bool("reset"),
    })
}

fn parse_target(target: &str, repo: &str) -> Result<PullRequest, String> {
    if target.starts_with("https://") {
        let (repository, number) = parse_pull_request_url(target)?;
        return Ok(PullRequest {
            host: repository.host,
            owner: repository.owner,
            name: repository.name,
            number,
        });
    }
    let number = target.parse().ok().filter(|number: &i64| *number > 0);
    let number = number.ok_or("pull request number must be positive")?;
    if repo.trim().is_empty() {
        return Err("--repo is required when the target is a number".into());
    }
    let parts: Vec<&str> = repo.trim().trim_matches('/').split('/').collect();
    let (host, owner, name) = match parts[..] {
        [owner, name] => ("github.com", owner, name),
        [host, owner, name] => (host, owner, name),
        _ => return Err("--repo must be [host/]owner/repository".into()),
    };
    Ok(PullRequest {
        host: host.into(),
        owner: owner.into(),
        name: name.into(),
        number,
    })
}
