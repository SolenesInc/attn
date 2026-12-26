use std::sync::Arc;

use attn_foundation::command::ModuleRunArgs;
use attn_foundation::command::{Caller, HandlerError, Then, refuse};
use attn_garden::layouttree::{TILE_KIND_MODULE, tile_leaves};
use attn_markdown::json::Value;
use attn_modules::catalog;
use attn_modules::modules::{Command, Effect, Program, Source, When, codes, decode_value};
use attn_protocol::{ModuleRunTile, RunModuleCommandMessage};
use attn_rt::CancelCtx;
use attn_rt::gojson::{self, Raw};
use attn_rt::golang::{self, compact_json_unescaped, quote};
use attn_rt::receive::{Beside, From, Recovery, Rules, within_profile};
use attn_store::ModuleCommandRun;
use parking_lot::Mutex;
use serde::Serialize;
use serde_json::value::RawValue;
use tokio_util::sync::CancellationToken;

use super::module_data::raw;
use super::module_programs::{ProgramKey, ProgramProcess, caller_kind, join_callers};
use super::module_source::{ModuleTile, refused_module};
use crate::agents::refuse_unless_it_reads;
use crate::daemon::{Daemon, Features, Step};

const ENDED_WITH_THE_HOME: &str = "attn restarted while it ran";

pub const CALL_PROGRAM_STOPPED: &str = "the program stopped before it received the call";

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct RunKey {
    pub profile: String,
    pub run_id: String,
}

/// How a run of a module's command ended.
#[derive(Clone, Debug, Default, Serialize)]
pub struct RunResult {
    pub command: String,
    pub module: String,
    pub outcome: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub result: Option<Box<RawValue>>,
    pub run_id: String,
}

/// An error that everyone who waits for a run gets.
#[derive(Clone, Debug)]
struct Shared(Arc<HandlerError>);

impl std::fmt::Display for Shared {
    fn fmt(&self, to: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(to)
    }
}

impl std::error::Error for Shared {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(&**self.0)
    }
}

/// A run that the home watches: claimed under its id before anything else happens, so a second caller with the same id
/// waits for the first one's answer instead of running it again.
pub struct CommandRun {
    key: RunKey,
    command: Command,
    state: Mutex<RunState>,
    done: CancellationToken,
}

struct RunState {
    process: Option<Arc<ProgramProcess>>,
    ending: bool,
    result: RunResult,
    err: Option<Shared>,
}

impl CommandRun {
    pub fn given_to(&self, p: &Arc<ProgramProcess>) {
        self.state.lock().process = Some(p.clone());
    }

    pub fn is_given_to(&self, p: &Arc<ProgramProcess>) -> bool {
        let state = self.state.lock();
        let process = state.process.as_ref();
        process.is_some_and(|process| Arc::ptr_eq(process, p))
    }

    /// Lets one ending through: a program's answer, its exit, or a failed hand-over.
    fn claim_end(&self) -> bool {
        !std::mem::replace(&mut self.state.lock().ending, true)
    }

    fn is_recorded(&self) -> bool {
        self.command.effect != Effect::Read
    }

    async fn answer(&self, ctx: &CancelCtx) -> Result<RunResult, HandlerError> {
        ctx.wait(self.done.cancelled()).await?;
        let state = self.state.lock();
        match &state.err {
            Some(err) => Err(Box::new(err.clone())),
            None => Ok(state.result.clone()),
        }
    }
}

#[derive(Serialize)]
struct ProgramCall<'a> {
    run: &'a str,
    command: &'a str,
    args: Option<Box<RawValue>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    tile: Option<ProgramTile>,
}

#[derive(Serialize)]
struct ProgramTile {
    id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    subject: Option<Box<RawValue>>,
}

pub struct ModuleCall {
    pub module: String,
    pub command: String,
    pub run_id: String,
    /// An object, or null for none.
    pub args: Value,
    /// The tile that it was called from.
    pub tile: Option<ModuleRunTile>,
    /// Whether a screen made it without a press or a key of the person.
    pub unprompted: bool,
}

pub fn argument_object(text: &str) -> Result<Value, HandlerError> {
    if text.is_empty() {
        return Ok(Value::Object(Default::default()));
    }
    let given = decode_value(text.as_bytes()).ok();
    let given = given.filter(|value| value.as_object().is_some());
    given.ok_or_else(|| {
        let message = format!("the arguments are not one JSON object: {text}");
        refuse(codes::BAD_VALUE, message).into()
    })
}

fn kept_json(text: &str) -> Option<Box<RawValue>> {
    RawValue::from_string(compact_json_unescaped(text)).ok()
}

#[derive(Serialize)]
struct RunAnswer {
    event: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    request_id: Option<String>,
    success: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    result: Option<RunResult>,
}

impl RunAnswer {
    fn new(request_id: Option<String>, ran: Result<RunResult, String>) -> RunAnswer {
        RunAnswer {
            event: "run_module_command_result",
            request_id,
            success: ran.is_ok(),
            error: ran.as_ref().err().cloned(),
            result: ran.ok(),
        }
    }
}

impl Daemon {
    async fn run_module_run(
        self: Arc<Self>,
        ctx: CancelCtx,
        caller: Caller,
        a: ModuleRunArgs,
    ) -> Result<Then, HandlerError> {
        let profile = self.named_module(&caller, &a.module).await?;
        let call = ModuleCall {
            args: argument_object(&a.args)?,
            module: a.module,
            command: a.command,
            run_id: a.run,
            tile: None,
            unprompted: false,
        };
        let ran = self.run_module_command(&ctx, &caller, &profile, call);
        Then::answer(&ran.await?)
    }

    async fn handle_run_module_command(
        self: Arc<Self>,
        from: From<Daemon>,
        msg: RunModuleCommandMessage,
    ) {
        let person = Caller {
            profile: msg.profile_id.clone(),
            ..Caller::default()
        };
        let request_id = msg.request_id.clone();
        let ran = self.run_command_of_app(&person, msg).await;
        let ran = ran.map_err(|err| err.to_string());
        self.send_to_client(&from.client, &RunAnswer::new(request_id, ran));
    }

    async fn run_command_of_app(
        self: &Arc<Self>,
        person: &Caller,
        msg: RunModuleCommandMessage,
    ) -> Result<RunResult, HandlerError> {
        let profile = self.modules_profile(person).await?;
        let args = match msg.args {
            Some(args) => {
                let args = serde_json::Value::Object(args.into_iter().collect());
                decode_value(golang::json(&gojson::Decoded(&args))?.as_bytes())?
            }
            None => Value::Null,
        };
        let call = ModuleCall {
            module: msg.module,
            command: msg.command,
            run_id: msg.run_id,
            args,
            tile: msg.tile,
            unprompted: msg.unprompted.unwrap_or_default(),
        };
        let ctx = self.life.ctx();
        self.run_module_command(ctx, person, &profile, call).await
    }

    /// Hands a call to the program that runs the command and waits for the program's answer. It records the run of a
    /// command that does more than read, and does not run a recorded run id again: the caller gets the outcome and result
    /// recorded for it.
    pub async fn run_module_command(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        caller: &Caller,
        profile: &str,
        call: ModuleCall,
    ) -> Result<RunResult, HandlerError> {
        self.require_active_home_module()?;
        let (module, name) = (call.module.as_str(), call.command.as_str());
        let source = self.running_module(profile, module).await;
        let source = source?;
        let declared = source.manifest.command_named(name);
        let Some(declared) = declared.filter(|declared| !declared.program.is_empty()) else {
            let message = format!("{module} declares no command {name} that a program runs");
            return Err(refuse(codes::NOT_DECLARED, message).into());
        };
        let kind = caller_kind(caller);
        if !declared.allow.contains(&kind) {
            let message = format!(
                "command {name} of {module} is run by {}, not by the {}",
                join_callers(&declared.allow),
                kind.text()
            );
            return Err(refuse(codes::NOT_ALLOWED, message).into());
        }
        let effect = declared.effect.text();
        refuse_unless_it_reads(
            caller,
            &catalog::Effect(effect.into()),
            &format!("command {name} of {module}"),
        )?;
        if call.unprompted && declared.effect != Effect::Read {
            let message = format!(
                "command {name} of {module} has effect {effect}, and a screen runs it only from the person's press or key"
            );
            return Err(refuse(codes::NOT_ALLOWED, message).into());
        }
        let run_id = match call.run_id.is_empty() {
            true => uuid::Uuid::new_v4().to_string(),
            false => call.run_id.clone(),
        };
        let key = RunKey {
            profile: profile.into(),
            run_id: run_id.clone(),
        };
        let run = Arc::new(CommandRun {
            key: key.clone(),
            command: declared.clone(),
            state: Mutex::new(RunState {
                process: None,
                ending: false,
                result: RunResult {
                    module: module.into(),
                    command: name.into(),
                    run_id,
                    ..RunResult::default()
                },
                err: None,
            }),
            done: CancellationToken::new(),
        });
        let earlier = {
            let mut state = self.modules.programs.state.lock();
            let earlier = state.runs.get(&key).cloned();
            if earlier.is_none() {
                state.runs.insert(key, run.clone());
            }
            earlier
        };
        if let Some(earlier) = earlier {
            return earlier.answer(ctx).await;
        }
        if let Err(err) = self
            .hand_over_run(ctx, &source, &run, &call, kind.text())
            .await
        {
            self.settle_command_run(&run, Some(err));
        }
        run.answer(ctx).await
    }

    /// Settles the run, or hands it to its program, whose answer or end settles it. An error settles it too.
    async fn hand_over_run(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        source: &Source,
        run: &Arc<CommandRun>,
        call: &ModuleCall,
        caller: &str,
    ) -> Result<(), HandlerError> {
        let (declared, RunKey { profile, run_id }) = (&run.command, &run.key);
        let (module, name) = (call.module.as_str(), call.command.as_str());
        if let Some(recorded) = self.store.module_command_run(profile, run_id).await? {
            if recorded.module != module || recorded.command != name {
                let message = format!(
                    "run {run_id} was a run of command {} of {}; give this run an id of its own",
                    recorded.command, recorded.module
                );
                return Err(refuse(codes::BAD_VALUE, message).into());
            }
            {
                let mut state = run.state.lock();
                let told = &mut state.result;
                told.outcome = recorded.outcome;
                told.reason = optional(&recorded.reason);
                told.result = recorded.result.as_deref().and_then(kept_json);
                if told.outcome.is_empty() {
                    told.outcome = "unknown".into();
                    told.reason = Some(ENDED_WITH_THE_HOME.into());
                }
            }
            self.settle_command_run(run, None);
            return Ok(());
        }
        let mut args = match &call.args {
            Value::Null => Value::Object(Default::default()),
            args => args.clone(),
        };
        if let Some(of) = &declared.args {
            args = of.with_luau_empty_lists(args);
            of.check("args", &args).map_err(refused_module)?;
        }
        let of_program = &declared.program;
        let program = ProgramKey::new(profile, module, of_program);
        let decl = source.manifest.program_named(of_program);
        let decl = decl.cloned().unwrap_or_default();
        let Some(started) = self.takes_calls(&program, &decl) else {
            let message = format!(
                "program {of_program} of {module}, which runs command {name}, is not running"
            );
            return Err(refuse(codes::NOT_RUNNING, message).into());
        };
        if !started.manifest.labels(of_program).cover(declared) {
            let message = format!(
                "command {name} of {module} changed its effect or allow since the person started program {of_program}, which runs it"
            );
            return Err(refuse(codes::NOT_RUNNING, message).into());
        }
        let tile = self.run_tile(ctx, profile, module, call.tile.as_ref());
        let tile = tile.await?;
        if run.is_recorded() {
            let started = ModuleCommandRun {
                profile_id: profile.clone(),
                run_id: run_id.clone(),
                module: module.into(),
                command: name.into(),
                program: of_program.clone(),
                caller: caller.into(),
                outcome: String::new(),
                reason: String::new(),
                result: None,
                started_at: self.clock.now(),
            };
            self.store.start_module_command_run(started).await?;
        }
        let handed = match decl.when {
            Some(When::OnCall) => self.call_process(ctx, &program, run).await,
            _ => {
                let state = self.modules.programs.state.lock();
                let p = state.processes.get(&program).filter(|p| !p.is_stopped());
                p.map(|p| run.given_to(p))
                    .ok_or_else(|| CALL_PROGRAM_STOPPED.to_owned())
            }
        };
        if let Err(why) = handed {
            if run.claim_end() {
                self.end_command_run(run, "refused", why, None).await;
            }
            return Ok(());
        }
        let call = ProgramCall {
            run: run_id,
            command: name,
            args: raw(&args),
            tile,
        };
        let process = run.state.lock().process.clone();
        let Some(process) = process else {
            return Ok(());
        };
        if let Err(err) = process.say(&call).await
            && run.claim_end()
        {
            let why = format!("attn could not hand the call to the program: {err}");
            self.end_command_run(run, "unknown", why, None).await;
        }
        Ok(())
    }

    async fn run_tile(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        profile: &str,
        module: &str,
        from: Option<&ModuleRunTile>,
    ) -> Result<Option<ProgramTile>, HandlerError> {
        let Some(from) = from else {
            return Ok(None);
        };
        let subject = match &from.subject {
            Some(subject) => Some(subject.to_string()),
            None => self.subject_of_tile(profile, module, from).await,
        };
        let Some(subject) = subject else {
            return Ok(None);
        };
        let subject = self.subject_for_program(ctx, profile, &subject).await?;
        Ok(Some(ProgramTile {
            id: format!("{}/{}", from.desktop_id, from.tile_id),
            subject: kept_json(&subject),
        }))
    }

    /// The subject that the module's tile keeps, empty for a tile without one. None when the module shows no such tile.
    async fn subject_of_tile(
        &self,
        profile: &str,
        module: &str,
        from: &ModuleRunTile,
    ) -> Option<String> {
        let store = self.store.for_profile(profile);
        let desktop = store.get_desktop(&from.desktop_id).await.ok()?;
        let mut leaves = tile_leaves(&desktop.tree).into_iter();
        let leaf = leaves.find(|leaf| leaf.tile_id == from.tile_id)?;
        let shown = gojson::read::<Option<ModuleTile>>(leaf.tile_params.as_bytes())?;
        let shown = shown.unwrap_or_default();
        if leaf.tile_kind != TILE_KIND_MODULE || shown.module != module {
            return None;
        }
        Some(shown.subject.text().to_owned())
    }

    /// The version that the program started from, when it takes calls.
    fn takes_calls(&self, key: &ProgramKey, program: &Program) -> Option<Arc<Source>> {
        let state = self.modules.programs.state.lock();
        if program.when == Some(When::OnCall) {
            return state.on_call.get(key).map(|o| o.lock().source.clone());
        }
        let p = state.processes.get(key).filter(|p| !p.is_stopped())?;
        Some(p.source())
    }

    /// Records how a claimed run ended and answers everyone waiting on it.
    async fn end_command_run(
        &self,
        run: &Arc<CommandRun>,
        outcome: &str,
        reason: String,
        result: Option<&str>,
    ) {
        let RunKey { profile, run_id } = &run.key;
        if run.is_recorded() {
            let ended = self.store.end_module_command_run(
                profile,
                run_id,
                outcome,
                &reason,
                result,
                self.clock.now(),
            );
            if let Err(err) = ended.await {
                let module = run.state.lock().result.module.clone();
                self.logf(&format!(
                    "module {module} command {}: recording the end of run {run_id}: {err}",
                    run.command.name
                ));
            }
        }
        {
            let mut state = run.state.lock();
            state.result.outcome = outcome.into();
            state.result.reason = optional(&reason);
            state.result.result = result.and_then(kept_json);
        }
        self.settle_command_run(run, None);
    }

    fn settle_command_run(&self, run: &Arc<CommandRun>, err: Option<HandlerError>) {
        let process = {
            let mut programs = self.modules.programs.state.lock();
            programs.runs.remove(&run.key);
            let mut state = run.state.lock();
            state.err = err.map(|err| Shared(Arc::new(err)));
            state.process.clone()
        };
        if let Some(p) = process {
            self.end_idle_call_process(&p);
        }
        run.done.cancel();
    }

    /// Makes each run the program never answered unknown, once its lines are all read.
    pub(super) async fn end_unanswered_runs(&self, p: &Arc<ProgramProcess>) {
        let unanswered: Vec<Arc<CommandRun>> = {
            let state = self.modules.programs.state.lock();
            let given = state.runs.values().filter(|run| run.is_given_to(p));
            given.filter(|run| run.claim_end()).cloned().collect()
        };
        for run in unanswered {
            let why = "the program ended before it answered".into();
            self.end_command_run(&run, "unknown", why, None).await;
        }
    }

    pub(super) async fn program_answered(
        &self,
        p: &Arc<ProgramProcess>,
        run_id: &str,
        (outcome, reason, result): (&str, String, Raw),
    ) {
        let key = RunKey {
            profile: p.key.profile.clone(),
            run_id: run_id.into(),
        };
        let claimed = {
            let state = self.modules.programs.state.lock();
            let run = state.runs.get(&key).filter(|run| run.is_given_to(p));
            run.filter(|run| run.claim_end()).cloned()
        };
        let Some(run) = claimed else {
            let why = format!("answer for run {run_id}, which it was not given or already ended");
            return self.complain(p, &why).await;
        };
        let (ended, reason) = match outcome {
            "ok" => match self.check_result(p, &run.command, &result).await {
                Ok(()) => ("ok", reason),
                Err(err) => {
                    let name = &run.command.name;
                    let why = format!(
                        "the program answered ok with a result that {name} does not declare: {err}"
                    );
                    ("unknown", why)
                }
            },
            "refused" => ("refused", reason),
            "unknown" if reason.is_empty() => (
                "unknown",
                "the program could not tell whether it ran".into(),
            ),
            "unknown" => ("unknown", reason),
            outcome => {
                let outcome = quote(outcome);
                let why = format!(
                    "the program answered with outcome {outcome}, which is not ok, refused or unknown"
                );
                ("unknown", why)
            }
        };
        let is_kept = ended == "ok" && run.command.result.is_some();
        let result = is_kept.then(|| result.text());
        self.end_command_run(&run, ended, reason, result).await;
    }

    async fn check_result(
        &self,
        p: &Arc<ProgramProcess>,
        declared: &Command,
        result: &Raw,
    ) -> Result<(), String> {
        let Some(of) = &declared.result else {
            let name = &declared.name;
            if result.is_present() && p.logged_undeclared.lock().insert(name.clone()) {
                let why = format!(
                    "command {name} answers with a result that module.toml does not declare, so attn drops it; declare its type as result under [command.{name}]"
                );
                self.complain(p, &why).await;
            }
            return Ok(());
        };
        if !result.is_present() {
            return Err("the answer has no result".into());
        }
        let checked = of.check_json("result", result.text().as_bytes());
        checked.map_err(|err| err.to_string())
    }
}

fn optional(reason: &str) -> Option<String> {
    (!reason.is_empty()).then(|| reason.to_owned())
}

pub fn register(f: &mut Features) {
    f.catalog("module run", Daemon::run_module_run);
    f.commands.app(
        Daemon::handle_run_module_command,
        Beside,
        within_profile(|d: &Daemon, profile, m: &RunModuleCommandMessage| {
            Box::pin(d.require_client_profile(profile, &m.profile_id))
        }),
        Recovery::Served,
        Rules {
            refuses: Some(|d, client, m, refusal| {
                let refused = RunAnswer::new(m.request_id.clone(), Err(refusal.reason().into()));
                d.send_to_client(client, &refused);
            }),
            ..Rules::default()
        },
    );
    f.step(Step::EndRunningModuleCommandRuns, |d, _| async move {
        let before = d.modules.opened_at;
        let ended = d
            .store
            .end_running_module_command_runs(before, ENDED_WITH_THE_HOME);
        if let Err(err) = ended.await {
            d.logf(&format!(
                "module commands: ending the runs no daemon watches: {err}"
            ));
        }
        Ok(())
    });
}
