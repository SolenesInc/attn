use std::sync::Arc;

use attn_foundation::command::{CODE_NOT_ALLOWED, Caller, Refusal, Then, refuse};
use attn_modules::catalog::Effect;
use attn_network::json::Raw;
use attn_network::mcpserver::Content;
use attn_rt::golang::quote;
use attn_rt::{CancelCtx, golang};
use attn_script as script;
use parking_lot::Mutex;
use serde_json::Value;
use serde_json::value::RawValue;
use tokio::sync::oneshot;

use crate::prelude::*;
use attnd_base::agents::agent_script::{
    CODE_ACTS, CODE_CALL_LIMIT, CODE_CHANGE_LIMIT, CODE_CLIENT_GONE, CODE_COMMAND_LIMIT,
    EFFECT_KNOWN_ONLY_AT_HOME, LEDGER_RECEIPT_CHARS, NO_COMMAND_RAN, RUN_THE_REST, ReadOnce,
    SCRIPT_COMMAND_LIMIT, SCRIPT_LEDGER_CHARS, SCRIPT_PICTURE_LIMIT, ScriptTool, SoFar, call_limit,
    effect_rank, ledger_call, ledger_value, may_have_taken_effect, refusal, refused, script_answer,
};
use attnd_base::agents::agent_tools::{AgentCall, tool_json};
use attnd_state::agents::agent_tools::AgentTool;
use attnd_state::daemon::Daemon;

pub struct ScriptRun {
    pub d: Arc<Daemon>,
    pub call: Arc<AgentCall>,
    pub tool: ScriptTool,
    /// Ends when the script is killed.
    pub whole: CancelCtx,
    /// Ends when no further command runs.
    pub working: CancelCtx,
    pub so_far: Mutex<SoFar>,
}

impl ScriptRun {
    pub fn home_runs_only_reads(&self, tool: &AgentTool) -> bool {
        EFFECT_KNOWN_ONLY_AT_HOME.contains(&&tool.def.command[..]) && self.tool.most != Effect::ACT
    }

    pub async fn command(self: &Arc<Self>, name: &str, args: &str) -> script::Answer {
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

    /// Counts one more command, or refuses it because the call is at a limit.
    pub fn admit(&self, changes: bool) -> Result<(), Refusal> {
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

    pub fn check(&self, tool: &AgentTool, args: &Raw) -> Result<(), Refusal> {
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
