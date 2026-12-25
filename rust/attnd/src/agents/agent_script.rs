//! Runs an agent's script of attn's commands, and says what it returned and what it changed.

use std::fmt::Write;
use std::sync::{Arc, LazyLock};
use std::time::{Duration, Instant};

use attn_foundation::command::{
    CODE_NOT_ALLOWED, CODE_RUN_UNKNOWN, CODE_USAGE, Caller, Refusal, Then, refuse,
};
use attn_modules::catalog::{Effect, SearchOptions};
use attn_network::json::Raw;
use attn_network::mcpserver::{Answer, Content};
use attn_protocol::AgentInboxBatchResult;
use attn_rt::golang::{self, duration_string, quote};
use attn_rt::{BoxFuture, CancelCtx, CancelGuard, CtxError};
use attn_script::{self as script, Job, Limits, Output, RESULT_TEXT};
use parking_lot::Mutex;
use regex::{Captures, Regex};
use serde::Deserialize;
use serde::de::{Deserializer, MapAccess, Visitor};
use serde_json::Value;
use serde_json::value::RawValue;
use tokio::sync::oneshot;

use super::agent_tools::{
    AgentCall, AgentTool, OfferedTools, logged_read, tool_catalog, tool_json,
};
use crate::daemon::Daemon;

const SCRIPT_COMMAND_LIMIT: usize = 1000; // Reading and noting each child of a plot with 96 children is 192 commands.
const SCRIPT_CALL_LIMIT: Duration = Duration::from_secs(50); // The entry attn gives Claude Code times out at 60 s, and two delegate calls of 20 s fit.
const SCRIPT_CALL_GRACE: Duration = Duration::from_secs(2); // 200 scripts ended within 2 ms of their last answer on ai-sandbox.
const SCRIPT_CALL_TIMER: &str = "agent-script-call";
const SCRIPT_KILL_TIMER: &str = "agent-script-kill";

const SCRIPT_LEDGER_CHARS: usize = 30_000; // attn's lines take their room before the script's text, so the ledger, with one more line of at most LEDGER_ARGS_CHARS and LEDGER_RECEIPT_CHARS, stays within RESULT_TEXT. 192 notes of 190 characters, each after a read, took 41,294: a call now makes about 140 of them.
const LEDGER_STRING_CHARS: usize = 120; // The notes a script cut out of other text wrongly were 44 to 60.
const LEDGER_ARGS_CHARS: usize = 1_000; // The longest of 131 changing calls in the stored bench runs, a plot, wrote 719.
const LEDGER_RECEIPT_CHARS: usize = 20_000; // A plot of 96 children answered 12,940.

const SCRIPT_PICTURE_LIMIT: usize = 16; // The busiest script of 185 benchmarked agent runs took 8 shots.
const LOGGED_ENDING_CHARS: usize = 1_000; // As long as a refusal in the log.
const LONGEST_FENCE: usize = 16; // The longest run of backticks in the repository's markdown and catalog is 4.
const DISTINCT_CONTENT_CHARS: usize = 80; // Of 1,293 inbox items agents read on oma in a week, 45 were empty and one other was under 80 characters; the rest ran from 95 to the median of 341.

const CODE_ACTS: &str = "acts";
const CODE_COMMAND_LIMIT: &str = "command_limit";
const CODE_CHANGE_LIMIT: &str = "change_limit";
const CODE_CALL_LIMIT: &str = "call_limit";
const CODE_CLIENT_GONE: &str = "client_gone";
const CODE_HOME_LOST: &str = "home_lost";

const NO_COMMAND_RAN: &str = "no command after the limit ran";
const RUN_THE_REST: &str = "Run the rest in another call.";
const EFFECT_KNOWN_ONLY_AT_HOME: [&str; 2] = ["module run", "tile call"];

/// Why a call of the tools ended, which a home hears of a command that it runs for one.
pub fn call_limit() -> String {
    format!("one call runs at most {} s", SCRIPT_CALL_LIMIT.as_secs())
}

fn refusal(code: &str, message: impl Into<String>, fix: impl Into<String>) -> Refusal {
    Refusal {
        code: code.into(),
        message: message.into(),
        fix: fix.into(),
        arguments: false,
    }
}

/// The tool that a script came through, and what the script may run.
pub struct ScriptTool {
    pub name: String,
    /// The most that a command of the script may do.
    pub most: Effect,
    /// Whether it is served to clients outside attn.
    pub external: bool,
    pub offered: Arc<OfferedTools>,
}

fn effect_rank(effect: &Effect) -> u8 {
    [Effect::READ, Effect::RECORD, Effect::ACT]
        .iter()
        .position(|known| known == effect)
        .map_or(3, |rank| rank as u8)
}

struct ScriptRun {
    d: Arc<Daemon>,
    call: Arc<AgentCall>,
    tool: ScriptTool,
    /// Ends when the script is killed.
    whole: CancelCtx,
    /// Ends when no further command runs.
    working: CancelCtx,
    so_far: Mutex<SoFar>,
}

/// What the script has done.
#[derive(Default)]
struct SoFar {
    ran: usize,
    limit: String,
    limit_stops: &'static str,
    results: Vec<String>,
    ledger: Vec<String>,
    ledger_chars: usize,
    read_once: Vec<ReadOnce>,
    pictures: Vec<Content>,
    unshown: usize,
}

/// A result that no later call shows again.
struct ReadOnce {
    call: String,
    result: String,
}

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

/// Refuses what a caller that only reads asked for, unless it reads.
pub fn refuse_unless_it_reads(caller: &Caller, effect: &Effect, what: &str) -> Result<(), Refusal> {
    if !caller.only_reads || *effect == Effect::READ {
        return Ok(());
    }
    Err(refusal(
        CODE_ACTS,
        format!(
            "attn_record runs only what reads here, and {what} has effect {}",
            effect.as_str()
        ),
        "Call it in a script for attn_do.",
    ))
}

fn refused(name: &str, refusal: &Refusal) -> script::Answer {
    script::Answer {
        refusal: Some(script::Refusal {
            code: refusal.code.clone(),
            message: tool_catalog().tool_text(&refusal.message),
            fix: tool_catalog().tool_text(&refusal.fix),
            command: name.into(),
        }),
        ..script::Answer::default()
    }
}

/// What a command answers a script: text as it is, a guide in the tools' own words, anything else as JSON.
pub fn script_answer(then: &Then) -> script::Answer {
    let (text, json) = match then.text() {
        Some(text) if then.teaching => (tool_catalog().teaching_tool_text(&text), String::new()),
        Some(text) => (text, String::new()),
        None => (String::new(), tool_json(&then.result)),
    };
    script::Answer {
        text,
        json,
        refusal: None,
    }
}

fn may_have_taken_effect(refusal: &Refusal) -> bool {
    [
        CODE_CALL_LIMIT,
        CODE_CLIENT_GONE,
        CODE_HOME_LOST,
        CODE_RUN_UNKNOWN,
    ]
    .contains(&&refusal.code[..])
}

impl ScriptRun {
    fn home_runs_only_reads(&self, tool: &AgentTool) -> bool {
        EFFECT_KNOWN_ONLY_AT_HOME.contains(&&tool.def.command[..]) && self.tool.most != Effect::ACT
    }

    async fn command(self: &Arc<Self>, name: &str, args: &str) -> script::Answer {
        let Some(tool) = self.tool.offered.tools.get(name) else {
            return script::Answer::default();
        };
        let mut tool = tool.clone();
        let args: Raw = serde_json::from_str(args).unwrap_or_default();
        let args = tool.input.whole_numbers_as_text(&args);
        let mut caller = self.call.caller.clone();
        if self.home_runs_only_reads(&tool) {
            tool.effect = Effect::READ;
            caller.only_reads = true;
        }
        if let Err(refusal) = self.admit(tool.changes()) {
            self.d.log_agent_refusal(&self.call, name, &refusal);
            return refused(name, &refusal);
        }
        let ran = match self.check(&tool, &args) {
            Err(refusal) => Err(refusal),
            Ok(()) if self.tool.external && name == "skill" => {
                self.tool.offered.external_skill(&args)
            }
            Ok(()) => self
                .run_while_live(caller, &tool, &args)
                .await
                .inspect_err(|refusal| {
                    if tool.changes() && may_have_taken_effect(refusal) {
                        let called = ledger_call(name, args.text());
                        self.so_far.lock().record(format!(
                            "{called} -> {}: it may have taken effect",
                            refusal.code
                        ));
                    }
                }),
        };
        self.d
            .log_agent_command(&self.call, &tool.logged(&args), ran.as_ref().err());
        let then = match ran {
            Ok(then) => then,
            Err(refusal) => return refused(name, &refusal),
        };
        let answer = script_answer(&then);
        let mut shown = format!("{}{}", answer.text, answer.json);
        let mut line = None;
        if tool.changes() {
            let mut called = ledger_call(name, args.text());
            if !tool.receipt.whole() {
                let receipt = tool_json(&tool.answer(&then.result));
                called += &format!(" -> {}", ledger_value(&receipt, LEDGER_RECEIPT_CHARS));
                shown.clear();
            }
            line = Some(called);
        }
        let picture = match tool.def.picture.is_empty() {
            true => None,
            false => self.picture(&tool, &then.result).await,
        };
        let mut so_far = self.so_far.lock();
        if let Some(line) = line {
            so_far.record(line);
        }
        if then.shown_once {
            so_far.read_once.push(ReadOnce {
                call: ledger_call(name, args.text()),
                result: tool_json(&then.result),
            });
        }
        so_far.pictures.extend(picture);
        if !shown.is_empty() && shown != "{}" {
            so_far.results.push(shown);
        }
        answer
    }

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

    /// Counts one more command, or refuses it because the call is at a limit.
    fn admit(&self, changes: bool) -> Result<(), Refusal> {
        let mut so_far = self.so_far.lock();
        if so_far.ran == SCRIPT_COMMAND_LIMIT {
            so_far.limit = format!("one call runs at most {SCRIPT_COMMAND_LIMIT} commands");
            so_far.limit_stops = NO_COMMAND_RAN;
            return Err(refusal(CODE_COMMAND_LIMIT, &so_far.limit, RUN_THE_REST));
        }
        if changes && so_far.ledger_chars > SCRIPT_LEDGER_CHARS {
            so_far.limit = format!(
                "one call's answer shows at most {SCRIPT_LEDGER_CHARS} characters of changes"
            );
            so_far.limit_stops = "attn refused each change after the limit";
            return Err(refusal(CODE_CHANGE_LIMIT, &so_far.limit, RUN_THE_REST));
        }
        if self.working.err().is_some() {
            let passed = format!("{}, and they have passed", call_limit());
            return Err(refusal(CODE_CALL_LIMIT, passed, RUN_THE_REST));
        }
        so_far.ran += 1;
        Ok(())
    }

    fn check(&self, tool: &AgentTool, args: &Raw) -> Result<(), Refusal> {
        let (runner, name) = (&self.tool.name, &tool.def.name);
        let for_clients = self.tool.external || self.call.caller.client.is_some();
        if for_clients && !tool.def.external {
            let message = format!("{} is not available to external clients", quote(name));
            return Err(refuse(CODE_NOT_ALLOWED, message));
        }
        if effect_rank(&tool.effect) > effect_rank(&self.tool.most) {
            let message = match self.tool.most == Effect::READ {
                true => format!("{runner} runs commands that only read, and {name} changes state"),
                false => format!("{runner} runs commands that read or record, and {name} acts"),
            };
            let fix = "Call it in a script for attn_do.";
            return Err(refusal(CODE_ACTS, message, fix));
        }
        tool.check(args)
    }

    /// Runs a command of a client only while its token stands, and keeps the answer from one whose token fell meanwhile.
    async fn run_while_live(
        &self,
        caller: Caller,
        tool: &AgentTool,
        args: &Raw,
    ) -> Result<Then, Refusal> {
        const GONE: &str = "the user revoked this client or turned external MCP off";
        if !self.d.call_is_live(&self.call).await {
            return Err(refuse(CODE_NOT_ALLOWED, GONE));
        }
        let ran = self.run_in_time(caller, tool, args).await;
        if !self.d.call_is_live(&self.call).await {
            let message = format!("{GONE} while {} ran", tool.def.name);
            return Err(refuse(CODE_CLIENT_GONE, message));
        }
        ran
    }

    /// Runs a command that outlives the call when the call is killed: it may already have changed something.
    async fn run_in_time(
        &self,
        caller: Caller,
        tool: &AgentTool,
        args: &Raw,
    ) -> Result<Then, Refusal> {
        let (answered, mut waiting) = oneshot::channel::<Result<Then, Refusal>>();
        let (d, working) = (self.d.clone(), self.working.clone());
        let (command, args) = (tool.def.command.clone(), args.clone());
        let running = self
            .d
            .life
            .go(&format!("agent command {}", tool.def.name), async move {
                let ran = d
                    .run_agent_command(working, caller, &command, args.text())
                    .await;
                if let Err(Ok(Then {
                    after: Some(after), ..
                })) = answered.send(ran)
                {
                    after.await;
                }
            });
        if !running {
            return Err(refusal(
                "stopping",
                "attn's daemon is stopping",
                "Call it again once the daemon is back.",
            ));
        }
        let ran = tokio::select! {
            biased;
            ran = &mut waiting => ran.ok(),
            _ = self.whole.done() => {
                waiting.close();
                waiting.try_recv().ok()
            }
        };
        match ran {
            None => Err(self.cut_off(tool)),
            Some(Err(_)) if self.working.err().is_some() => Err(self.cut_off(tool)),
            Some(Err(refusal)) => Err(tool.with_rules(refusal)),
            Some(Ok(mut then)) => {
                self.call.after.lock().extend(then.after.take());
                Ok(then)
            }
        }
    }

    fn cut_off(&self, tool: &AgentTool) -> Refusal {
        let message = format!("{}, and {} had not ended", call_limit(), tool.def.name);
        let fix = match tool.changes() {
            true => "It may have taken effect. Read what it changes before you call it again.",
            false => "It changed nothing. Run it again in another call.",
        };
        refusal(CODE_CALL_LIMIT, message, fix)
    }

    /// The picture that a result names, for an agent whose harness shows it one.
    async fn picture(&self, tool: &AgentTool, result: &RawValue) -> Option<Content> {
        let session = &self.call.caller.session;
        if session.is_empty() || !self.d.session_shows_tool_images(session).await {
            return None;
        }
        {
            let mut so_far = self.so_far.lock();
            if so_far.pictures.len() == SCRIPT_PICTURE_LIMIT {
                so_far.unshown += 1;
                return None;
            }
        }
        let result: Value = serde_json::from_str(result.get()).unwrap_or_default();
        let path = result.get(&tool.def.picture).and_then(Value::as_str);
        let path = path.unwrap_or_default().to_string();
        let read = attn_rt::files::outside(move |fs| {
            fs.read(&path)
                .map_err(|err| golang::text::PathError::new("open", &path, err))
        });
        match read.await {
            Ok(data) => Some(Content::Image {
                mime_type: golang::mime::detect(&data).into(),
                data,
            }),
            Err(err) => {
                self.d.logf(&format!(
                    "agent tools: {} by {} (session {session}): its picture: {err}",
                    tool.def.name, self.call.who
                ));
                None
            }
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

fn chars(text: &str) -> usize {
    text.chars().count()
}

impl SoFar {
    fn record(&mut self, line: String) {
        self.ledger_chars += chars(&line) + 1;
        self.ledger.push(line);
    }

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

fn ledger_call(name: &str, args: &str) -> String {
    format!("{name} {}", ledger_value(args, LEDGER_ARGS_CHARS))
}

/// JSON as a script would write it, on one line, with its long strings cut.
pub fn ledger_value(raw: &str, limit: usize) -> String {
    let mut out = String::new();
    write_ledger_value(&mut out, raw.trim());
    cut_end(&out, limit)
}

/// The fields of an object in the order they were written, also one that comes twice.
struct Fields<'a>(Vec<(String, &'a RawValue)>);

impl<'de: 'a, 'a> Deserialize<'de> for Fields<'a> {
    fn deserialize<D: Deserializer<'de>>(from: D) -> Result<Self, D::Error> {
        struct Read;
        impl<'de> Visitor<'de> for Read {
            type Value = Fields<'de>;

            fn expecting(&self, to: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                to.write_str("an object")
            }

            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Fields<'de>, A::Error> {
                let mut fields = Vec::new();
                while let Some(field) = map.next_entry()? {
                    fields.push(field);
                }
                Ok(Fields(fields))
            }
        }
        from.deserialize_map(Read)
    }
}

fn write_ledger_value(out: &mut String, raw: &str) {
    static IDENTIFIER: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^[A-Za-z_$][A-Za-z0-9_$]*$").expect("the pattern is valid"));
    match raw.bytes().next() {
        Some(b'{') => {
            let Fields(fields) = serde_json::from_str(raw).unwrap_or(Fields(Vec::new()));
            out.push('{');
            for (at, (key, value)) in fields.iter().enumerate() {
                let lead = if at > 0 { ", " } else { "" };
                let key = match IDENTIFIER.is_match(key) {
                    true => key.clone(),
                    false => tool_json(key),
                };
                let _ = write!(out, "{lead}{key}: ");
                write_ledger_value(out, value.get());
            }
            out.push('}');
        }
        Some(b'[') => {
            let items: Vec<&RawValue> = serde_json::from_str(raw).unwrap_or_default();
            out.push('[');
            for (at, item) in items.iter().enumerate() {
                if at > 0 {
                    out.push_str(", ");
                }
                write_ledger_value(out, item.get());
            }
            out.push(']');
        }
        Some(b'"') => {
            let text: String = serde_json::from_str(raw).unwrap_or_default();
            out.push_str(&tool_json(&cut_end(&text, LEDGER_STRING_CHARS)));
        }
        _ => out.push_str(raw),
    }
}

pub fn cut_end(text: &str, limit: usize) -> String {
    match text.char_indices().nth(limit) {
        None => text.into(),
        Some((at, _)) => format!("{}…", &text[..at]),
    }
}
