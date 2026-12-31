use super::support::{client, format_bytes, has_help_flag, parse_at_most, parse_or_exit};
use super::{Run, Stop, USAGE_UNKNOWN_COMMAND, absolute, print_reply_field, print_stdout};
use crate::client::SendError;
use crate::paths::base;
use attn::go::flag::{Flag, FlagDefault, FlagSet};
use attn::go::time::Time;
use attn_protocol::{
    DeleteWorktreeMessage, DeleteWorktreeResultMessage, ProfileRef, SavedWorktree, Worktree,
    WorktreeDiscardMessage, WorktreeDiscardResult, WorktreeKeepMessage, WorktreeKeepResult,
    WorktreeListMessage, WorktreeListResult, WorktreeRefreshMessage, WorktreeRefreshResult,
    WorktreeRemovalPreview, WorktreeRemovalPreviewMessage, WorktreeRemovalPreviewProgress,
    WorktreeRestoreMessage, WorktreeRestoreResult, WorktreeSavedLoss, WorktreeSweepLogMessage,
    WorktreeSweepLogResult, WorktreeUnsavedPreview,
};
use std::collections::{BTreeMap, HashMap};
use std::fmt::Write as _;
use std::io::IsTerminal as _;

const USAGE: &str = r"usage: attn worktree list [--repo <path>] [--limit <n>] [--profile <name|id>] [--json]
       attn worktree keep <path>
       attn worktree unkeep <path>
       attn worktree delete [--save-changes <token>] [--close-sessions] [--profile <name|id>] <path>
       attn worktree restore [--generation <id>] [--profile <name|id>] <path>
       attn worktree discard [--confirm <token>] [--generation <id>] [--profile <name|id>] <path>
       attn worktree log [--repo <path>] [--limit <n>] [--json]
       attn worktree refresh
       attn worktree preview [--json]

  list      every worktree of every tracked repository, with why the sweep kept it and when it looks
            again, then the worktrees attn saved and can put back
  keep      pin a worktree so the sweep never reclaims it
  unkeep    drop the pin; the next sweep decides again
  delete    save a worktree in its repository's local Git and remove it, keeping its branch;
            reopening its session or restore puts it back. A worktree with unfinished changes is
            refused with the files saving them would write; --save-changes with the token that
            refusal printed saves exactly those changes. A worktree a session works in is refused
            as in use; --close-sessions closes your profile's sessions first, and a session of
            another profile keeps the worktree
  restore   put a saved worktree back at its path, without a session; when several saves share
            the path, --generation names the one `attn worktree list` shows
  discard   drop what attn saved of a worktree, keeping its branch and whatever is at its path.
            Without --confirm it lists what only the save holds, the commits no branch, remote or
            tag reaches and the saved files, and changes nothing; --confirm with the token it
            printed discards while it would lose exactly that; --generation picks one of several
            saves at the path
  log       what the sweep removed, newest first
  refresh   ask the daemon to refresh worktree state now instead of on its tick
  preview   what an idle or low-space cleanup would remove now, and what keeps the rest; changes nothing
";

const DEFAULT_LIMIT: i64 = 20;

fn failed(run: &mut Run<'_>, error: &SendError) -> Stop {
    run.fail_send("error", error)
}

pub fn run(run: &mut Run<'_>, args: &[String]) -> Result<(), Stop> {
    let Some(verb) = args.first().map(String::as_str) else {
        eprint!("{USAGE}");
        return Err(Stop(1));
    };
    if verb == "help" || has_help_flag(args) {
        print_stdout(USAGE);
        return Ok(());
    }
    let rest = &args[1..];
    if matches!(
        verb,
        "list"
            | "keep"
            | "unkeep"
            | "delete"
            | "restore"
            | "discard"
            | "log"
            | "refresh"
            | "preview"
    ) {
        run.path = format!("worktree {verb}");
    }
    match verb {
        "list" => list(run, rest),
        "keep" => keep(run, rest, true),
        "unkeep" => keep(run, rest, false),
        "delete" => delete(run, rest),
        "restore" => restore(run, rest),
        "discard" => discard(run, rest),
        "log" => log(run, rest),
        "refresh" => refresh(run, rest),
        "preview" => preview(run, rest),
        _ => {
            run.usage_error = Some(USAGE_UNKNOWN_COMMAND);
            eprint!("unknown worktree command: {verb}\n\n{USAGE}");
            Err(Stop(1))
        }
    }
}

struct Query {
    repo: Option<String>,
    limit: Option<i64>,
    profile: Option<String>,
    json: bool,
}

const PROFILE_FLAG: Flag<'static> = Flag {
    name: "profile",
    default: FlagDefault::String(""),
    usage: "the profile asking, when your session does not say",
};

const GENERATION_FLAG: Flag<'static> = Flag {
    name: "generation",
    default: FlagDefault::String(""),
    usage: "the save to act on, when several share the path",
};

fn profile_of(flags: &FlagSet) -> Option<String> {
    Some(flags.string("profile").trim().to_string()).filter(|profile| !profile.is_empty())
}

fn generation_of(flags: &FlagSet) -> Option<String> {
    Some(flags.string("generation").trim().to_string()).filter(|generation| !generation.is_empty())
}

fn query_flags(run: &mut Run<'_>, name: &str, args: &[String]) -> Result<Query, Stop> {
    let set_name = format!("worktree {name}");
    let mut known = vec![
        Flag {
            name: "repo",
            default: FlagDefault::String(""),
            usage: "only this repository",
        },
        Flag {
            name: "limit",
            default: FlagDefault::Int(DEFAULT_LIMIT),
            usage: "how many rows to show",
        },
        Flag {
            name: "json",
            default: FlagDefault::Bool(false),
            usage: "print the raw result",
        },
    ];
    let asks_profile = name == "list";
    if asks_profile {
        known.push(PROFILE_FLAG);
    }
    let mut flags = FlagSet::new(&set_name, &known);
    parse_or_exit(run, &mut flags, args)?;
    let repo = flags.string("repo");
    Ok(Query {
        repo: (!repo.trim().is_empty()).then(|| path_argument(repo)),
        limit: Some(flags.int("limit")).filter(|limit| *limit > 0),
        profile: asks_profile.then(|| profile_of(&flags)).flatten(),
        json: flags.bool("json"),
    })
}

fn path_argument(value: &str) -> String {
    let trimmed = value.trim();
    absolute(trimmed).unwrap_or_else(|_| trimmed.to_string())
}

fn worktree_path(
    run: &mut Run<'_>,
    flags: &mut FlagSet<'_>,
    args: &[String],
    usage: &str,
) -> Result<String, Stop> {
    let positionals = parse_at_most(run, flags, args, 1)?;
    match positionals.first() {
        Some(path) if !path.trim().is_empty() => Ok(path_argument(path)),
        _ => {
            eprintln!("usage: attn worktree {usage}");
            Err(Stop(1))
        }
    }
}

fn omitted_line(shown: usize, omitted: i64) -> String {
    let total = i64::try_from(shown).unwrap_or(i64::MAX) + omitted;
    format!("\nshowing {shown}, {omitted} omitted, raise the page with --limit {total}\n")
}

fn list(run: &mut Run<'_>, args: &[String]) -> Result<(), Stop> {
    let query = query_flags(run, "list", args)?;
    let mut message = WorktreeListMessage::new();
    message.main_repo = query.repo;
    message.limit = query.limit;
    message.profile = query.profile.map(ProfileRef::new);
    super::warn_if_stale(run.paths);
    let reply = client(run)
        .call_field(
            &message,
            "worktree_list_result",
            "daemon returned no worktree list",
        )
        .map_err(|error| failed(run, &error))?;
    if query.json {
        return print_reply_field(&reply, &["worktree_list_result"])
            .map_err(|error| failed(run, &error));
    }
    let result: WorktreeListResult = reply
        .value("worktree_list_result")
        .map_err(|error| failed(run, &error))?;
    print_stdout(&render_list(&result));
    Ok(())
}

fn render_list(result: &WorktreeListResult) -> String {
    let saved = result.saved.as_deref().unwrap_or_default();
    if result.worktrees.is_empty() && saved.is_empty() {
        return "no worktrees tracked yet; run `attn worktree refresh` if a repository is missing\n"
            .to_string();
    }
    let integration: HashMap<&str, String> = result
        .repositories
        .iter()
        .filter_map(|repository| {
            let branch = repository
                .integration_branch
                .as_deref()
                .filter(|branch| !branch.is_empty())?;
            let source = repository.integration_source.as_deref().unwrap_or("");
            Some((
                repository.main_repo.as_str(),
                format!("{branch} ({source})"),
            ))
        })
        .collect();
    let mut by_repo: BTreeMap<&str, (Vec<&Worktree>, Vec<&SavedWorktree>)> = BTreeMap::new();
    for worktree in &result.worktrees {
        by_repo
            .entry(worktree.main_repo.as_str())
            .or_default()
            .0
            .push(worktree);
    }
    for saved in saved {
        by_repo
            .entry(saved.main_repo.as_str())
            .or_default()
            .1
            .push(saved);
    }
    let mut out = String::new();
    for (index, (repo, (worktrees, saved))) in by_repo.iter().enumerate() {
        if index > 0 {
            out.push('\n');
        }
        out.push_str(repo);
        if let Some(branch) = integration.get(repo) {
            let _ = write!(out, "   merges into {branch}");
        }
        out.push('\n');
        if !worktrees.is_empty() {
            let mut rows = vec![
                ["WORKTREE", "BRANCH", "STATE", "SWEEP", "NEXT CHECK", "WHY"]
                    .map(String::from)
                    .to_vec(),
            ];
            for worktree in worktrees {
                rows.push(vec![
                    base(&worktree.path).to_string(),
                    branch_label(worktree),
                    state_label(worktree),
                    sweep_label(worktree),
                    next_check_label(worktree),
                    worktree.sweep_reason.clone().unwrap_or_default(),
                ]);
            }
            out.push_str(&format_table(&rows));
        }
        if !saved.is_empty() {
            out.push_str(&render_saved(saved));
        }
    }
    if result.omitted > 0 {
        out.push_str(&omitted_line(result.worktrees.len(), result.omitted));
    }
    out
}

fn render_saved(saved: &[&SavedWorktree]) -> String {
    let mut saves_at: HashMap<&str, usize> = HashMap::new();
    for worktree in saved {
        *saves_at.entry(worktree.path.as_str()).or_default() += 1;
    }
    let mut rows = vec![
        ["SAVED", "BRANCH", "SINCE", "STATE", "DO"]
            .map(String::from)
            .to_vec(),
    ];
    for worktree in saved {
        let since = Time::parse_rfc3339(&worktree.saved_at).map_or_else(
            |_| worktree.saved_at.clone(),
            |at| at.format_local("2006-01-02 15:04"),
        );
        let which = if saves_at.get(worktree.path.as_str()).copied().unwrap_or(0) > 1 {
            format!("--generation {} ", worktree.generation)
        } else {
            String::new()
        };
        let (state, actions) = match &worktree.recovery {
            None => (worktree.phase.as_str().to_owned(), String::new()),
            Some(recovery) => {
                let mut state = recovery
                    .problem
                    .clone()
                    .unwrap_or_else(|| worktree.phase.as_str().to_owned());
                if let Some(failure) = &recovery.failure {
                    let _ = write!(state, "; last try failed: {failure}");
                }
                let actions = recovery
                    .actions
                    .iter()
                    .map(|action| match action {
                        attn_protocol::WorktreeRecoveryAction::Restore => {
                            format!("attn worktree restore {which}{}", worktree.path)
                        }
                        attn_protocol::WorktreeRecoveryAction::FinishRemoval => {
                            format!("attn worktree delete {}", worktree.path)
                        }
                        attn_protocol::WorktreeRecoveryAction::Discard => {
                            format!("attn worktree discard {which}{}", worktree.path)
                        }
                        attn_protocol::WorktreeRecoveryAction::Unrecognized(other) => other.clone(),
                    })
                    .collect::<Vec<_>>()
                    .join("; ");
                (state, actions)
            }
        };
        rows.push(vec![
            worktree.path.clone(),
            worktree.branch.clone(),
            since,
            state,
            actions,
        ]);
    }
    format_table(&rows)
}

fn next_check_label(worktree: &Worktree) -> String {
    match Time::parse_rfc3339(worktree.next_check_at.as_deref().unwrap_or("")) {
        Ok(at) => at.format_local("2006-01-02 15:04"),
        Err(_) => "-".to_string(),
    }
}

fn branch_label(worktree: &Worktree) -> String {
    if worktree.detached == Some(true) {
        let sha = worktree.head_sha.as_deref().unwrap_or("");
        return format!("detached {}", sha.get(..8).unwrap_or(sha));
    }
    if worktree.branch.is_empty() {
        return "-".to_string();
    }
    worktree.branch.clone()
}

fn state_label(worktree: &Worktree) -> String {
    let mut parts = Vec::new();
    if worktree.prunable == Some(true) {
        parts.push("stale".to_string());
    }
    if worktree.dirty == Some(true) {
        parts.push(format!("dirty {}", worktree.dirty_files.unwrap_or(0)));
    }
    if let Some(count) = worktree.stashes.filter(|count| *count > 0) {
        parts.push(format!("{count} stashed"));
    }
    if let Some(count) = worktree.unpushed.filter(|count| *count > 0) {
        parts.push(format!("{count} ahead"));
    }
    if let Some(signal) = worktree
        .merged_signal
        .as_deref()
        .filter(|signal| !signal.is_empty())
    {
        parts.push(format!("merged/{signal}"));
    }
    if worktree.observed_at.as_deref().unwrap_or("").is_empty() {
        parts.push("not refreshed".to_string());
    }
    if parts.is_empty() {
        return "clean".to_string();
    }
    parts.join(", ")
}

fn sweep_label(worktree: &Worktree) -> String {
    let status = worktree.sweep_status.as_deref().unwrap_or("");
    if status.is_empty() {
        return "-".to_string();
    }
    if status == "leaving" {
        return "about to be deleted".to_string();
    }
    if status != "scheduled" {
        return status.to_string();
    }
    match Time::parse_rfc3339(worktree.sweep_at.as_deref().unwrap_or("")) {
        Ok(at) => format!("scheduled {}", at.format("2006-01-02")),
        Err(_) => status.to_string(),
    }
}

fn keep(run: &mut Run<'_>, args: &[String], keep: bool) -> Result<(), Stop> {
    let verb = if keep { "keep" } else { "unkeep" };
    let name = format!("worktree {verb}");
    let mut flags = FlagSet::new(&name, &[]);
    let mut message = WorktreeKeepMessage::new();
    message.path = worktree_path(run, &mut flags, args, &format!("{verb} <path>"))?;
    message.keep = keep;
    super::warn_if_stale(run.paths);
    let reply = client(run)
        .call_field(
            &message,
            "worktree_keep_result",
            "daemon returned no worktree",
        )
        .map_err(|error| failed(run, &error))?;
    let result: WorktreeKeepResult = reply
        .value("worktree_keep_result")
        .map_err(|error| failed(run, &error))?;
    let path = &result.worktree.path;
    print_stdout(&if keep {
        format!("pinned {path}; the sweep will never reclaim it\n")
    } else {
        format!("unpinned {path}; the next sweep decides again\n")
    });
    Ok(())
}

fn delete(run: &mut Run<'_>, args: &[String]) -> Result<(), Stop> {
    let mut flags = FlagSet::new(
        "worktree delete",
        &[
            Flag {
                name: "save-changes",
                default: FlagDefault::String(""),
                usage: "save the unfinished changes the refused delete listed, by its token",
            },
            Flag {
                name: "close-sessions",
                default: FlagDefault::Bool(false),
                usage: "close your profile's sessions working in it first",
            },
            PROFILE_FLAG,
        ],
    );
    let usage = "delete [--save-changes <token>] [--close-sessions] <path>";
    let path = worktree_path(run, &mut flags, args, usage)?;
    let mut message = DeleteWorktreeMessage::new();
    message.path.clone_from(&path);
    message.profile = profile_of(&flags).map(ProfileRef::new);
    let token = flags.string("save-changes").trim().to_string();
    if !token.is_empty() {
        message.save_changes = Some(token);
    }
    let closing = flags.bool("close-sessions");
    if closing {
        message.close_sessions = Some(true);
    }
    super::warn_if_stale(run.paths);
    let reply = client(run)
        .call_command(&message, None)
        .map_err(|error| failed(run, &error))?;
    let result: Option<DeleteWorktreeResultMessage> = reply.value("delete_worktree_result").ok();
    match result {
        Some(result) if result.success => {
            print_stdout(&format!(
                "deleted {path}; its branch stays, and `attn worktree restore {path}` puts it back\n"
            ));
            Ok(())
        }
        Some(result) => {
            eprintln!("error: {}", result.error.unwrap_or_default());
            if let Some(unsaved) = &result.unsaved {
                eprint!("{}", render_unsaved(&path, unsaved, closing));
            }
            if result.reason_kind.as_deref() == Some("in_use") {
                let profile = message
                    .profile
                    .as_ref()
                    .map_or_default(|named| format!(" --profile {:?}", named.as_str()));
                eprintln!(
                    "\nto close them and delete it: attn worktree delete --close-sessions{profile} {path}"
                );
            }
            Err(Stop(1))
        }
        None => {
            eprintln!("error: {}", reply.optional_string("error"));
            Err(Stop(1))
        }
    }
}

fn render_unsaved(path: &str, unsaved: &WorktreeUnsavedPreview, closing: bool) -> String {
    let mut out = format!(
        "\nsaving them writes these {} files, {}, into the repository's local Git (a ref under refs/attn/worktrees/, never pushed), where anyone who can read the repository can read them:\n",
        unsaved.files.len() + usize::try_from(unsaved.omitted).unwrap_or(0),
        format_bytes(unsaved.bytes)
    );
    let mut rows = Vec::new();
    for file in &unsaved.files {
        rows.push(vec![
            format!("  {}", file.status),
            file.path.clone(),
            format_bytes(file.bytes),
        ]);
    }
    rows.insert(0, vec![String::new(); 3]);
    out.push_str(format_table(&rows).trim_start_matches('\n'));
    if unsaved.omitted > 0 {
        let _ = writeln!(out, "  and {} more", unsaved.omitted);
    }
    let _ = writeln!(
        out,
        "\nto save exactly these and delete it: attn worktree delete --save-changes {}{} {path}",
        unsaved.token,
        if closing { " --close-sessions" } else { "" }
    );
    out
}

fn restore(run: &mut Run<'_>, args: &[String]) -> Result<(), Stop> {
    let mut flags = FlagSet::new("worktree restore", &[GENERATION_FLAG, PROFILE_FLAG]);
    let usage = "restore [--generation <id>] <path>";
    let mut message = WorktreeRestoreMessage::new();
    message.path = worktree_path(run, &mut flags, args, usage)?;
    message.generation = generation_of(&flags);
    message.profile = profile_of(&flags).map(ProfileRef::new);
    super::warn_if_stale(run.paths);
    let reply = client(run)
        .call_command(&message, None)
        .map_err(|error| failed(run, &error))?;
    match reply.value::<WorktreeRestoreResult>("worktree_restore_result") {
        Ok(result) if result.success => {
            print_stdout(&format!("restored {}\n", result.path));
            Ok(())
        }
        Ok(result) => {
            eprintln!("error: {}", result.error.unwrap_or_default());
            Err(Stop(1))
        }
        Err(_) => {
            eprintln!("error: {}", reply.optional_string("error"));
            Err(Stop(1))
        }
    }
}

fn discard(run: &mut Run<'_>, args: &[String]) -> Result<(), Stop> {
    let mut flags = FlagSet::new(
        "worktree discard",
        &[
            Flag {
                name: "confirm",
                default: FlagDefault::String(""),
                usage: "discard what the earlier answer listed, by its token",
            },
            GENERATION_FLAG,
            PROFILE_FLAG,
        ],
    );
    let usage = "discard [--confirm <token>] [--generation <id>] <path>";
    let path = worktree_path(run, &mut flags, args, usage)?;
    let mut message = WorktreeDiscardMessage::new();
    message.path.clone_from(&path);
    message.generation = generation_of(&flags);
    message.profile = profile_of(&flags).map(ProfileRef::new);
    let token = flags.string("confirm").trim().to_string();
    if !token.is_empty() {
        message.confirm = Some(token);
    }
    super::warn_if_stale(run.paths);
    let reply = client(run)
        .call_command(&message, None)
        .map_err(|error| failed(run, &error))?;
    match reply.value::<WorktreeDiscardResult>("worktree_discard_result") {
        Ok(result) if result.success => {
            print_stdout(&format!(
                "discarded what attn saved of {path}; its branch stays\n"
            ));
            Ok(())
        }
        Ok(result) => {
            eprintln!("error: {}", result.error.unwrap_or_default());
            if let Some(loss) = &result.loss {
                eprint!(
                    "{}",
                    render_loss(&path, message.generation.as_deref(), loss)
                );
            }
            Err(Stop(1))
        }
        Err(_) => {
            eprintln!("error: {}", reply.optional_string("error"));
            Err(Stop(1))
        }
    }
}

fn render_loss(path: &str, generation: Option<&str>, loss: &WorktreeSavedLoss) -> String {
    let commits = loss.commits.len() + usize::try_from(loss.commits_omitted).unwrap_or(0);
    let files = loss.files.len() + usize::try_from(loss.files_omitted).unwrap_or(0);
    let mut out = String::new();
    if commits == 0 && files == 0 {
        out.push_str("\ndiscarding it loses nothing: no commit is only in the save, and it holds no changes\n");
    }
    if commits > 0 {
        let noun = if commits == 1 { "commit" } else { "commits" };
        let _ = writeln!(out, "\n{commits} {noun} no branch, remote or tag reaches:");
        for commit in &loss.commits {
            let short = commit.commit.get(..12).unwrap_or(&commit.commit);
            let _ = writeln!(out, "  {short}  {}", commit.subject);
        }
        if loss.commits_omitted > 0 {
            let _ = writeln!(out, "  and {} more", loss.commits_omitted);
        }
    }
    if files > 0 {
        let _ = writeln!(
            out,
            "\n{files} saved {} that {} from the commit it was saved at, {}:",
            if files == 1 { "file" } else { "files" },
            if files == 1 { "differs" } else { "differ" },
            format_bytes(loss.bytes)
        );
        let mut rows = vec![vec![String::new(); 3]];
        for file in &loss.files {
            rows.push(vec![
                format!("  {}", file.status),
                file.path.clone(),
                format_bytes(file.bytes),
            ]);
        }
        out.push_str(format_table(&rows).trim_start_matches('\n'));
        if loss.files_omitted > 0 {
            let _ = writeln!(out, "  and {} more", loss.files_omitted);
        }
    }
    let _ = writeln!(
        out,
        "\nto lose exactly this and discard it: attn worktree discard --confirm {}{} {path}",
        loss.token,
        generation.map_or_else(String::new, |generation| format!(
            " --generation {generation}"
        ))
    );
    out
}

fn log(run: &mut Run<'_>, args: &[String]) -> Result<(), Stop> {
    let query = query_flags(run, "log", args)?;
    let mut message = WorktreeSweepLogMessage::new();
    message.main_repo = query.repo;
    message.limit = query.limit;
    super::warn_if_stale(run.paths);
    let reply = client(run)
        .call_field(
            &message,
            "worktree_sweep_log_result",
            "daemon returned no sweep log",
        )
        .map_err(|error| failed(run, &error))?;
    if query.json {
        return print_reply_field(&reply, &["worktree_sweep_log_result"])
            .map_err(|error| failed(run, &error));
    }
    let result: WorktreeSweepLogResult = reply
        .value("worktree_sweep_log_result")
        .map_err(|error| failed(run, &error))?;
    if result.entries.is_empty() {
        print_stdout("the sweep has not removed anything yet\n");
        return Ok(());
    }
    let mut rows = vec![
        ["WHEN", "WORKTREE", "BRANCH", "ACTION", "WHY"]
            .map(String::from)
            .to_vec(),
    ];
    for entry in &result.entries {
        let when = Time::parse_rfc3339_nano(&entry.at)
            .map_or_else(|_| entry.at.clone(), |at| at.format("2006-01-02 15:04"));
        rows.push(vec![
            when,
            entry.path.clone(),
            entry.branch.clone().unwrap_or_default(),
            entry.action.clone(),
            entry.reason.clone().unwrap_or_default(),
        ]);
    }
    let mut out = format_table(&rows);
    if result.omitted > 0 {
        out.push_str(&omitted_line(result.entries.len(), result.omitted));
    }
    print_stdout(&out);
    Ok(())
}

fn refresh(run: &mut Run<'_>, args: &[String]) -> Result<(), Stop> {
    parse_at_most(run, &mut FlagSet::new("worktree refresh", &[]), args, 0)?;
    super::warn_if_stale(run.paths);
    let reply = client(run)
        .call_field(
            &WorktreeRefreshMessage::new(),
            "worktree_refresh_result",
            "daemon returned no refresh result",
        )
        .map_err(|error| failed(run, &error))?;
    let result: WorktreeRefreshResult = reply
        .value("worktree_refresh_result")
        .map_err(|error| failed(run, &error))?;
    if !result.queued {
        eprintln!("the daemon has no job queue running, so no refresh was queued");
        return Err(Stop(1));
    }
    print_stdout(
        "refreshing worktree state in the background; `attn worktree list` shows the result\n",
    );
    Ok(())
}

fn preview(run: &mut Run<'_>, args: &[String]) -> Result<(), Stop> {
    let mut flags = FlagSet::new(
        "worktree preview",
        &[Flag {
            name: "json",
            default: FlagDefault::Bool(false),
            usage: "print the raw result",
        }],
    );
    parse_or_exit(run, &mut flags, args)?;
    super::warn_if_stale(run.paths);
    let on_terminal = std::io::stderr().is_terminal();
    let reply = client(run)
        .open_stream(&WorktreeRemovalPreviewMessage::new())
        .and_then(|mut stream| {
            loop {
                let reply = stream.next_reply()?;
                if !reply.present("worktree_removal_preview_progress") {
                    break Ok(reply);
                }
                let progress: WorktreeRemovalPreviewProgress =
                    reply.value("worktree_removal_preview_progress")?;
                let line = format!(
                    "reading {} of {} worktrees old enough to go: {}",
                    progress.done + 1,
                    progress.total,
                    progress.path
                );
                if on_terminal {
                    eprint!("\r\x1b[2K{line}");
                } else {
                    eprintln!("{line}");
                }
            }
        });
    if on_terminal {
        eprint!("\r\x1b[2K");
    }
    let reply = reply.map_err(|error| failed(run, &error))?;
    if !reply.present("worktree_removal_preview") {
        eprintln!("error: {}", reply.optional_string("error"));
        return Err(Stop(1));
    }
    if flags.bool("json") {
        return print_reply_field(&reply, &["worktree_removal_preview"])
            .map_err(|error| failed(run, &error));
    }
    let preview: WorktreeRemovalPreview = reply
        .value("worktree_removal_preview")
        .map_err(|error| failed(run, &error))?;
    let mut out = String::new();
    let _ = writeln!(
        out,
        "idle window {} days; below {} free, work idle over {} days goes early",
        preview.idle_days,
        gigabytes(preview.low_space_bytes),
        preview.recent_floor_days
    );
    for volume in &preview.volumes {
        let _ = writeln!(
            out,
            "{} free on the volume of {}",
            gigabytes(volume.free_bytes),
            volume.path
        );
    }
    if preview.decisions.is_empty() {
        out.push_str("attn tracks no worktrees\n");
        print_stdout(&out);
        return Ok(());
    }
    out.push('\n');
    let mut rows = vec![
        ["ACTION", "WORKTREE", "BRANCH", "FREES", "WHY"]
            .map(String::from)
            .to_vec(),
    ];
    for decision in &preview.decisions {
        rows.push(vec![
            decision.action.as_str().to_owned(),
            decision.path.clone(),
            decision.branch.clone().unwrap_or_default(),
            decision
                .reclaimable_bytes
                .map_or_else(String::new, format_bytes),
            decision.reasons.join("; "),
        ]);
    }
    out.push_str(&format_table(&rows));
    print_stdout(&out);
    Ok(())
}

fn gigabytes(bytes: i64) -> String {
    let tenths = (bytes + 50_000_000) / 100_000_000;
    format!("{}.{} GB", tenths / 10, tenths % 10)
}

pub fn format_table(rows: &[Vec<String>]) -> String {
    let Some(header) = rows.first() else {
        return String::new();
    };
    let mut widths = vec![0; header.len()];
    for row in rows {
        for (width, cell) in widths.iter_mut().zip(row) {
            *width = (*width).max(cell.len());
        }
    }
    let mut out = String::new();
    for row in rows {
        let mut line = String::new();
        for (index, cell) in row.iter().enumerate() {
            line.push_str(cell);
            if index + 1 < row.len() {
                line.push_str(&" ".repeat(widths[index] - cell.len() + 2));
            }
        }
        out.push_str(line.trim_end_matches(' '));
        out.push('\n');
    }
    out
}
