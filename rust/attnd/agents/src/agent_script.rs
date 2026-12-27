//! Runs an agent's script of attn's commands, and says what it returned and what it changed.

use std::sync::{Arc, LazyLock};
use std::time::{Duration, Instant};

use attn_foundation::command::{CODE_USAGE, Refusal};
use attn_modules::catalog::{Effect, SearchOptions};
use attn_network::mcpserver::{Answer, Content};
use attn_protocol::AgentInboxBatchResult;
use attn_rt::golang::duration_string;
use attn_rt::{BoxFuture, CancelCtx, CancelGuard, CtxError, golang};
use attn_script as script;
use attn_script::{Job, Limits, Output, RESULT_TEXT};
use parking_lot::Mutex;
use regex::{Captures, Regex};
use serde::Deserialize;

use crate::prelude::*;
use attnd_api::agents::agent_script::ScriptRun;
use attnd_base::agents::agent_script::{
    NO_COMMAND_RAN, SCRIPT_CALL_LIMIT, SCRIPT_PICTURE_LIMIT, ScriptTool, SoFar, call_limit, chars,
    cut_end, effect_rank, ledger_value, refused,
};
use attnd_base::agents::agent_tools::{AgentCall, logged_read, tool_json};
use attnd_macros::methods;
use attnd_state::daemon::Daemon;

const SCRIPT_CALL_GRACE: Duration = Duration::from_secs(2); // 200 scripts ended within 2 ms of their last answer on ai-sandbox.

const SCRIPT_CALL_TIMER: &str = "agent-script-call";

const SCRIPT_KILL_TIMER: &str = "agent-script-kill";

const LOGGED_ENDING_CHARS: usize = 1_000; // As long as a refusal in the log.

const LONGEST_FENCE: usize = 16; // The longest run of backticks in the repository's markdown and catalog is 4.

const DISTINCT_CONTENT_CHARS: usize = 80; // Of 1,293 inbox items agents read on oma in a week, 45 were empty and one other was under 80 characters; the rest ran from 95 to the median of 341.

#[methods]
impl Daemon {
    pub async fn run_agent_script(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        call: &Arc<AgentCall>,
        tool: ScriptTool,
        source: String,
    ) -> Answer {
        let (whole, kill) = ctx.with_cancel();
        let (working, end) = whole.with_cancel();
        let ends = |guard: CancelGuard| {
            move || -> BoxFuture<()> {
                Box::pin(async move { guard.cancel_cause(CtxError::Cause(call_limit())) })
            }
        };
        let kill_after = SCRIPT_CALL_LIMIT + SCRIPT_CALL_GRACE;
        let _end =
            self.life
                .after_func(&self.clock, SCRIPT_CALL_TIMER, SCRIPT_CALL_LIMIT, ends(end));
        let _kill = self
            .life
            .after_func(&self.clock, SCRIPT_KILL_TIMER, kill_after, ends(kill));

        #[expect(clippy::disallowed_methods, reason = "it times a script, for the log")]
        let started = Instant::now();
        let run = Arc::new(ScriptRun {
            d: self.clone(),
            call: call.clone(),
            tool,
            whole,
            working,
            so_far: Mutex::default(),
        });
        let searching = run.clone();
        let job = Job {
            source,
            functions: run.tool.offered.names.clone(),
            limits: Limits::default(),
            search: Some(Box::new(move |options| searching.search(options))),
        };
        let commanding = run.clone();
        let out = script::run(&run.whole, job, move |name, args| {
            let run = commanding.clone();
            async move { run.command(&name, &args).await }
        });
        let out = out.await;
        let mut so_far = std::mem::take(&mut *run.so_far.lock());
        if run.working.err() == Some(CtxError::Cause(call_limit())) {
            so_far.limit = call_limit();
            so_far.limit_stops = NO_COMMAND_RAN;
        }
        let failure = so_far.failure(&out);
        let ending = match failure.lines().next() {
            Some(first) => cut_end(first, LOGGED_ENDING_CHARS),
            None => "ok".into(),
        };
        let (ran, changed) = (so_far.ran, so_far.ledger.len());
        let text = so_far.text(&out);
        let took = golang::round(started.elapsed(), Duration::from_millis(1));
        self.logf(&format!(
            "agent tools: {} by {} (session {}) ran {ran} commands, {changed} changed something, answered {} characters, in {}: {ending}",
            run.tool.name,
            call.who,
            call.caller.session,
            text.chars().count(),
            duration_string(took),
        ));
        let mut content = vec![Content::Text { text }];
        content.append(&mut so_far.pictures);
        Answer {
            content,
            is_error: !failure.is_empty(),
        }
    }
}

#[methods]
impl ScriptRun {
    fn search(&self, raw: &str) -> script::Answer {
        if let Err(refusal) = self.admit(false) {
            return refused("search", &refusal);
        }
        let options = parse_search_options(raw);
        self.d.log_agent_command(
            &self.call,
            &logged_read("search", raw),
            options.as_ref().err(),
        );
        let options = match options {
            Ok(options) => options,
            Err(refusal) => return refused("search", &refusal),
        };
        let mut result = self.tool.offered.search.search(&options);
        if self.tool.most != Effect::ACT {
            let most = effect_rank(&self.tool.most);
            for item in result
                .items
                .iter_mut()
                .filter(|item| effect_rank(&item.effect) > most)
            {
                item.note = if self.home_runs_only_reads(&self.tool.offered.tools[&item.name]) {
                    "what it runs decides: one that reads runs here, any other in attn_do"
                } else if item.effect == Effect::RECORD {
                    "changes state; call this command in attn_do"
                } else {
                    "acts; call this command in attn_do"
                }
                .into();
            }
        }
        let json = tool_json(&result);
        self.so_far.lock().results.push(json.clone());
        script::Answer {
            json,
            ..script::Answer::default()
        }
    }
}

fn parse_search_options(raw: &str) -> Result<SearchOptions, Refusal> {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Asked {
        query: Option<String>,
        family: Option<String>,
        limit: Option<i64>,
        offset: Option<i64>,
    }
    let refuse = |message: String| Refusal {
        code: CODE_USAGE.into(),
        message,
        fix: "Call search with a query string or {query?, family?, limit?, offset?}.".into(),
        arguments: true,
    };
    let asked = serde_json::from_str::<Asked>(raw);
    let asked = asked.map_err(|err| refuse(attn_foundation::command::as_go_says(&err)))?;
    if asked.limit.is_some_and(|limit| limit < 1) {
        return Err(refuse("limit must be at least 1".into()));
    }
    if asked.offset.is_some_and(|offset| offset < 0) {
        return Err(refuse("offset must be at least 0".into()));
    }
    Ok(SearchOptions {
        query: asked.query.unwrap_or_default(),
        family: asked.family.unwrap_or_default(),
        limit: asked.limit.unwrap_or_default(),
        offset: asked.offset.unwrap_or_default(),
    })
}

#[methods]
impl SoFar {
    /// The script's own words, then attn's: what it returned, whether it failed, and what it changed.
    fn text(&self, out: &Output) -> String {
        let mut body = out.logs.clone();
        if out.has {
            body.push(out.returned.clone());
        } else if out.logs.is_empty() && out.failed.is_empty() {
            body = self.results.clone();
        }
        let (said, said_shortened) = plain_backticks(&body.join("\n"));
        let (threw, threw_shortened) = plain_backticks(&out.failed);
        let failed = !self.failure(out).is_empty();
        let fence = fence_for(&format!("{said}{threw}"));
        let around = 2 * fence.len() + "\n".len() * 3 + "\n\n".len() * 2;
        let room = RESULT_TEXT - around - *LEFT_OUT_NOTICE_CHARS;
        let mut attn_says = self.attn_lines(out, failed, &self.unshown_reads(&said));
        let script_chars = chars(&join_parts(&[&said, &threw], "\n\n")) + out.dropped;
        if script_chars + chars(&attn_says) > room {
            attn_says = self.attn_lines(out, failed, &self.unshown_reads(""));
        }
        if chars(&attn_says) > room {
            let others = chars(&self.attn_lines(out, failed, "")) + "\n\n".len() + "…".len();
            let reads = cut_end(&self.short_reads(), room.saturating_sub(others));
            attn_says = self.attn_lines(out, failed, &reads);
        }
        let shortened = said_shortened + threw_shortened;
        let left = room.saturating_sub(chars(&attn_says));
        let (output, left_out) = fit_script_text(&said, &threw, out.dropped, shortened, left);
        let script_says = match output.is_empty() {
            true => output,
            false => format!("{fence}\n{output}\n{fence}"),
        };
        let script_says = join_parts(&[&script_says, &left_out], "\n");
        let text = join_parts(&[&script_says, &attn_says], "\n\n");
        match text.is_empty() {
            true => "The script ran and returned nothing.".into(),
            false => text,
        }
    }

    fn attn_lines(&self, out: &Output, failed: bool, reads: &str) -> String {
        let (passed, stands) = match failed {
            true => (self.limit_passed(out), self.what_stands(out)),
            false => Default::default(),
        };
        let unshown = match self.unshown {
            0 => String::new(),
            unshown => format!(
                "attn shows the first {SCRIPT_PICTURE_LIMIT} pictures of a call; read the other {unshown} from their files."
            ),
        };
        let changed = match self.ledger.is_empty() {
            true => String::new(),
            false => format!("changed:\n{}", self.ledger.join("\n")),
        };
        join_parts(&[&passed, &stands, reads, &unshown, &changed], "\n\n")
    }

    fn failure(&self, out: &Output) -> String {
        join_parts(&[&out.failed, &self.limit_passed(out)], "\n")
    }

    fn limit_passed(&self, out: &Output) -> String {
        if self.limit.is_empty() || out.failed.contains(&self.limit) {
            return String::new();
        }
        format!(
            "The call reached a limit: {}. The script went on, and {}.",
            self.limit, self.limit_stops
        )
    }

    fn what_stands(&self, out: &Output) -> String {
        let stands = if !self.ledger.is_empty() {
            "The changes below stand, so do not run the script again."
        } else if !self.read_once.is_empty() {
            "Nothing changed, but what the script read is marked read now."
        } else {
            "Nothing changed."
        };
        match out.line {
            0 => stands.into(),
            line => format!("Nothing after line {line} ran. {stands}"),
        }
    }

    /// The results marked read that the script did not say itself.
    fn unshown_reads(&self, said: &str) -> String {
        let unshown = self
            .read_once
            .iter()
            .filter(|read| !read_shown(said, &read.result));
        let lines: Vec<_> = unshown
            .map(|read| format!("{} -> {}", read.call, read.result))
            .collect();
        match lines.is_empty() {
            true => String::new(),
            false => format!("marked read:\n{}", lines.join("\n")),
        }
    }

    fn short_reads(&self) -> String {
        if self.read_once.is_empty() {
            return String::new();
        }
        let mut ids =
            vec!["marked read; agent_inbox({message: id}) reads one message whole:".to_string()];
        let mut said = vec!["what they hold, with long text cut:".to_string()];
        for read in &self.read_once {
            ids.push(format!(
                "{} -> {}",
                read.call,
                inbox_item_ids(&read.result).join(", ")
            ));
            said.push(format!(
                "{} -> {}",
                read.call,
                ledger_value(&read.result, usize::MAX)
            ));
        }
        format!("{}\n\n{}", ids.join("\n"), said.join("\n"))
    }
}

fn read_shown(said: &str, result: &str) -> bool {
    if said.contains(result) {
        return true;
    }
    let contents = inbox_contents(result);
    if said.is_empty() || contents.is_empty() {
        return false;
    }
    contents.iter().all(|content| {
        let escaped = golang::json(content).unwrap_or_default();
        content.len() >= DISTINCT_CONTENT_CHARS
            && (said.contains(content) || said.contains(escaped.trim_matches('"')))
    })
}

fn inbox_batch(result: &str) -> AgentInboxBatchResult {
    serde_json::from_str(result).unwrap_or_default()
}

fn inbox_contents(result: &str) -> Vec<String> {
    let batch = inbox_batch(result);
    let items = batch.items.into_iter().chain(batch.item);
    let mut contents: Vec<_> = items.map(|item| item.content).collect();
    contents.extend(batch.message.map(|message| message.content));
    contents.extend(batch.text);
    contents
}

fn inbox_item_ids(result: &str) -> Vec<String> {
    let batch = inbox_batch(result);
    let items = batch.items.into_iter().chain(batch.item);
    let mut ids: Vec<_> = items.map(|item| item.item_id).collect();
    ids.extend(batch.message.map(|message| message.message_id));
    ids
}

static BACKTICK_RUN: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"`(?:[\p{Cf}\p{Mn}]*`)*").expect("the pattern is valid"));

fn backticks(run: &str) -> usize {
    run.bytes().filter(|byte| *byte == b'`').count()
}

/// The text with each run of backticks short enough to fence, and how many characters that took.
fn plain_backticks(text: &str) -> (String, usize) {
    let mut shortened = 0;
    let plain = BACKTICK_RUN.replace_all(text, |run: &Captures<'_>| {
        let run = &run[0];
        if backticks(run) < LONGEST_FENCE {
            return run.to_string();
        }
        shortened += chars(run) - (LONGEST_FENCE - 1);
        "`".repeat(LONGEST_FENCE - 1)
    });
    (plain.into_owned(), shortened)
}

fn fence_for(text: &str) -> String {
    let runs = BACKTICK_RUN.find_iter(text);
    let longest = runs.map(|run| backticks(run.as_str())).max();
    "`".repeat(longest.map_or(3, |longest| 3.max(longest + 1)))
}

fn join_parts(parts: &[&str], separator: &str) -> String {
    let kept: Vec<&str> = parts
        .iter()
        .copied()
        .filter(|part| !part.is_empty())
        .collect();
    kept.join(separator)
}

fn left_out_notice(left_out: usize, total: usize) -> String {
    format!(
        "attn left out {left_out} of {total} characters the script returned, logged or threw. Return only the parts you need."
    )
}

fn shortened_run_note(longest: usize) -> String {
    format!(" attn shortens each run of backticks to {longest}.")
}

static LEFT_OUT_NOTICE_CHARS: LazyLock<usize> = LazyLock::new(|| {
    let most = i64::MAX as usize;
    left_out_notice(most, most).len() + shortened_run_note(LONGEST_FENCE).len()
});

/// What fits of the script's words, and a line that says what did not.
fn fit_script_text(
    said: &str,
    threw: &str,
    dropped: usize,
    shortened: usize,
    limit: usize,
) -> (String, String) {
    let first = |text: &str, count: usize| text.chars().take(count).collect::<String>();
    let (said_chars, threw_chars) = (chars(said), chars(threw));
    let total = said_chars + threw_chars + dropped + shortened;
    let mut output = join_parts(&[said, threw], "\n\n");
    let (mut kept_said, mut kept_threw) = (said_chars, threw_chars);
    if chars(&output) + dropped > limit {
        kept_threw = threw_chars.min(limit);
        kept_said = said_chars.min((limit - kept_threw).saturating_sub("\n\n".len()));
        output = join_parts(
            &[&first(said, kept_said), &first(threw, kept_threw)],
            "\n\n",
        );
    }
    let left_out = total - kept_said - kept_threw;
    if left_out == 0 {
        return (output, String::new());
    }
    let mut notice = left_out_notice(left_out, total);
    if shortened > 0 {
        notice += &shortened_run_note(LONGEST_FENCE - 1);
    }
    (output, notice)
}
