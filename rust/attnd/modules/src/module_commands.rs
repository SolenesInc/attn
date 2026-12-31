use std::sync::Arc;

use attn_foundation::command::{Caller, HandlerError, ModuleRunArgs, Then, refuse};
use attn_garden::layouttree::{TILE_KIND_MODULE, tile_leaves};
use attn_markdown::json::Value;
use attn_modules::catalog;
use attn_modules::modules::{
    Change, Command, CommandWhere, LocatedValue, Program, Source, When, codes, decode_value,
    located_values,
};
use attn_protocol::{ModuleRunTile, RunModuleCommandMessage};
use attn_rt::gojson::Raw;
use attn_rt::golang::{compact_json_unescaped, quote};
use attn_rt::receive::{Beside, From, Recovery, Rules, within_profile};
use attn_rt::{CancelCtx, gojson, golang};
use attn_store::ModuleCommandRun;
use parking_lot::Mutex;
use serde::Serialize;
use serde_json::value::RawValue;
use tokio_util::sync::CancellationToken;

use crate::handed_values::stamp_program_typed;
use crate::module_programs::is_person;
use crate::prelude::*;
use attnd_base::agents::agent_script::refuse_unless_it_reads;
use attnd_base::modules::module_commands::{ModuleCall, argument_object};
use attnd_base::modules::module_data::raw;
use attnd_base::modules::module_source::{ModuleTile, refused_module};
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;
use attnd_state::daemon::steps::Step;
use attnd_state::modules::module_commands::{CommandRun, RunKey, RunResult, RunState, Shared};
use attnd_state::modules::module_programs::{AT_HOME, ProgramKey, ProgramProcess};

const ENDED_WITH_THE_HOME: &str = "attn restarted while it ran";

pub const CALL_PROGRAM_STOPPED: &str = "the program stopped before it received the call";

#[methods]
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
        !self.command.read_only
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
pub struct ProgramTile {
    id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    subject: Option<Box<RawValue>>,
}

fn subject_located(tile: Option<&ProgramTile>) -> Vec<(String, LocatedValue)> {
    let Some(subject) = tile.and_then(|tile| tile.subject.as_ref()) else {
        return Vec::new();
    };
    let Ok(value) = decode_value(subject.get().as_bytes()) else {
        return Vec::new();
    };
    located_values("subject", &value)
}

fn value_at<'a>(mut value: &'a Value, path: &str) -> Option<&'a Value> {
    for segment in path.split('.') {
        let Value::Object(fields) = value else {
            return None;
        };
        value = fields.get(segment)?;
    }
    Some(value)
}

fn join_clauses(clauses: &[String]) -> String {
    match clauses {
        [] => String::new(),
        [only] => only.clone(),
        [first, second] => format!("{first}, and {second}"),
        [head @ .., last] => format!("{}, and {last}", head.join(", ")),
    }
}

fn refuse_the_id_of_another_command(
    call: &ModuleCall,
    run_id: &str,
    (command, module): (&str, &str),
) -> Result<(), HandlerError> {
    if call.command == command && call.module == module {
        return Ok(());
    }
    let message = format!(
        "run {run_id} was a run of command {command} of {module}; give this run an id of its own"
    );
    Err(refuse(codes::BAD_VALUE, message).into())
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

#[methods]
impl Daemon {
    async fn run_module_run(
        self: Arc<Self>,
        ctx: CancelCtx,
        caller: Caller,
        a: ModuleRunArgs,
    ) -> Result<Then, HandlerError> {
        let profile = self.modules_profile(&caller).await?;
        let call = ModuleCall {
            args: argument_object(&a.args)?,
            module: a.module,
            command: a.command,
            run_id: a.run,
            tile: None,
        };
        let ran = self.run_module_command(&ctx, &caller, profile.as_str(), call);
        Then::answer(&ran.await?)
    }

    async fn handle_run_module_command(
        self: Arc<Self>,
        from: From<Daemon>,
        msg: RunModuleCommandMessage,
    ) {
        let request_id = msg.request_id.clone();
        let ran = self.run_command_of_app(msg).await;
        let ran = ran.map_err(|err| err.to_string());
        self.send_to_client(&from.client, &RunAnswer::new(request_id, ran));
    }

    async fn run_command_of_app(
        self: &Arc<Self>,
        msg: RunModuleCommandMessage,
    ) -> Result<RunResult, HandlerError> {
        let profile = self.modules_profile_named("", &msg.profile_id).await?;
        let person = Caller {
            profile: profile.to_string(),
            ..Caller::default()
        };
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
        };
        let ctx = self.life.ctx();
        self.run_module_command(ctx, &person, profile.as_str(), call)
            .await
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
        let Some(declared) = declared.filter(|declared| declared.by.is_some()) else {
            let message = format!("{module} declares no command {name}");
            return Err(refuse(codes::NOT_DECLARED, message).into());
        };
        if let Some(screen) = declared.screen() {
            let message = format!(
                "command {name} of {module} opens screen {} in the desktop app and cannot run here. Run {{attn module open {module} {screen}}} to open that screen in a tile",
                quote(screen)
            );
            return Err(refuse(codes::NOT_ALLOWED, message).into());
        }
        let effect = match declared.read_only {
            true => catalog::Effect::READ,
            false => catalog::Effect::ACT,
        };
        refuse_unless_it_reads(caller, &effect, &format!("command {name} of {module}"))?;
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
            let first = earlier.state.lock().result.clone();
            refuse_the_id_of_another_command(
                &call,
                &first.run_id,
                (&first.command, &first.module),
            )?;
            return earlier.answer(ctx).await;
        }
        if let Err(err) = self.hand_over_run(ctx, caller, &source, &run, &call).await {
            self.settle_command_run(&run, Some(err));
        }
        run.answer(ctx).await
    }

    /// Settles the run, or hands it to its program, whose answer or end settles it. An error settles it too.
    async fn hand_over_run(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        caller: &Caller,
        source: &Source,
        run: &Arc<CommandRun>,
        call: &ModuleCall,
    ) -> Result<(), HandlerError> {
        let by = match is_person(caller) {
            true => "person",
            false => "agent",
        };
        let (declared, RunKey { profile, run_id }) = (&run.command, &run.key);
        let (module, name) = (call.module.as_str(), call.command.as_str());
        if let Some(recorded) = self
            .store
            .for_profile(profile)
            .module_command_run(run_id)
            .await?
        {
            refuse_the_id_of_another_command(call, run_id, (&recorded.command, &recorded.module))?;
            {
                let mut state = run.state.lock();
                let told = &mut state.result;
                told.outcome = recorded.outcome.as_str().to_owned();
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
            args = self
                .resolve_handed_value(ctx, caller, profile, of, "args", args)
                .await?;
            of.check("args", &args).map_err(refused_module)?;
        }
        if let Some(data) = declared.data() {
            self.record_run_start(run, by, "").await?;
            return self.save_as_item(run, source, data, args).await;
        }
        let of_program = declared.program().unwrap_or_default();
        let tile = self.run_tile(profile, module, call.tile.as_ref()).await;
        let machine = self
            .resolve_command_machine(declared, &args, tile.as_ref())
            .await?;
        let program = ProgramKey::on(profile, module, of_program, &machine);
        let decl = source.manifest.program_named(of_program);
        let decl = decl.cloned().unwrap_or_default();
        let takes_calls = if program.is_at_home() {
            if !self.takes_calls(&program, &decl) {
                let next = self.start_after_ending(ctx, &program, source, &decl);
                next.await.map_err(|err| err.to_string())?;
            }
            self.takes_calls(&program, &decl)
        } else {
            let started = self.started_for_outpost(ctx, &program).await;
            started.map_err(|err| err.to_string())?
        };
        if !takes_calls {
            let message = format!(
                "program {of_program} of {module}, which runs command {name}, is not running"
            );
            return Err(refuse(codes::NOT_RUNNING, message).into());
        }
        if run.is_recorded() {
            self.record_run_start(run, by, of_program).await?;
        }
        let handed = match decl.when {
            Some(When::OnCall) => self.call_process(ctx, &program, run).await,
            _ if !program.is_at_home() => self.call_process(ctx, &program, run).await,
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

    async fn record_run_start(
        &self,
        run: &CommandRun,
        caller: &str,
        program: &str,
    ) -> Result<(), HandlerError> {
        let module = run.state.lock().result.module.clone();
        let started = ModuleCommandRun {
            profile_id: run.key.profile.clone(),
            run_id: run.key.run_id.clone(),
            module,
            command: run.command.name.clone(),
            program: program.into(),
            caller: caller.into(),
            outcome: attn_protocol::ModuleCommandOutcome::default(),
            reason: String::new(),
            result: None,
            started_at: self.clock.now(),
        };
        Ok(self.store.start_module_command_run(started).await?)
    }

    /// Carries out a command that saves: its arguments and the time become the item under the run's id.
    async fn save_as_item(
        self: &Arc<Self>,
        run: &Arc<CommandRun>,
        source: &Source,
        data: &str,
        args: Value,
    ) -> Result<(), HandlerError> {
        let Value::Object(mut item) = args else {
            return Err(refuse(codes::BAD_VALUE, "args must be a JSON object").into());
        };
        item.insert(
            "at".into(),
            Value::String(golang::rfc3339_nano(self.clock.now())),
        );
        let path = vec![data.to_owned(), run.key.run_id.clone()];
        let change = Change::put(path, Value::Object(item));
        let (profile, manifest) = (run.key.profile.clone(), source.manifest.clone());
        let data = data.to_owned();
        let saved = self.with_module_data(move |d, fs, trees| {
            d.change_module_data(fs, trees, &profile, &manifest, |tree| {
                if tree.get(&[&data]).is_some_and(|held| !takes_items(held)) {
                    let why = format!(
                        "data {} holds a value that is not a map of items",
                        quote(&data)
                    );
                    return Err(refuse(codes::BAD_VALUE, why).into());
                }
                Ok(vec![change])
            })
        });
        let (outcome, reason) = match saved.await {
            Ok(_) => ("ok", String::new()),
            Err(err) => ("refused", err.to_string()),
        };
        self.end_command_run(run, outcome, reason, None).await;
        Ok(())
    }

    async fn run_tile(
        &self,
        profile: &str,
        module: &str,
        from: Option<&ModuleRunTile>,
    ) -> Option<ProgramTile> {
        let from = from?;
        if let Some(subject) = &from.subject {
            return Some(ProgramTile {
                id: format!("{}/{}", from.desktop_id, from.tile_id),
                subject: kept_json(&subject.to_string()),
            });
        }
        let store = self.store.for_profile(profile);
        let desktop = store.get_desktop(&from.desktop_id).await.ok()?;
        let mut leaves = tile_leaves(&desktop.tree).into_iter();
        let leaf = leaves.find(|leaf| leaf.tile_id == from.tile_id)?;
        let shown = gojson::read::<Option<ModuleTile>>(leaf.tile_params.as_bytes())?;
        let shown = shown.unwrap_or_default();
        if leaf.tile_kind != TILE_KIND_MODULE || shown.module != module {
            return None;
        }
        Some(ProgramTile {
            id: format!("{}/{}", from.desktop_id, leaf.tile_id),
            subject: kept_json(shown.subject.text()),
        })
    }

    pub(crate) fn program_machine(&self, machine: &str) -> String {
        if self.is_here(machine) {
            AT_HOME.into()
        } else {
            machine.to_owned()
        }
    }

    async fn resolve_command_machine(
        &self,
        declared: &Command,
        args: &Value,
        tile: Option<&ProgramTile>,
    ) -> Result<String, HandlerError> {
        let places = match &declared.where_runs {
            Some(CommandWhere::Home) => return Ok(AT_HOME.into()),
            Some(CommandWhere::Subject) => subject_located(tile),
            Some(CommandWhere::Arg(field)) => {
                let at = format!("args.{field}");
                let from_arg = value_at(args, field)
                    .map(|value| located_values(&at, value))
                    .unwrap_or_default();
                if from_arg.is_empty() {
                    subject_located(tile)
                } else {
                    from_arg
                }
            }
            None => {
                let mut all = located_values("args", args);
                all.extend(subject_located(tile));
                all
            }
        };
        self.pick_command_machine(declared, places).await
    }

    async fn pick_command_machine(
        &self,
        declared: &Command,
        places: Vec<(String, LocatedValue)>,
    ) -> Result<String, HandlerError> {
        let mut by_machine: Vec<(String, String, String)> = Vec::new();
        for (place, located) in places {
            let target = self.program_machine(&located.machine);
            if !by_machine
                .iter()
                .any(|(existing, _, _)| existing == &target)
            {
                by_machine.push((target, located.machine, place));
            }
        }
        match by_machine.len() {
            0 => Ok(AT_HOME.into()),
            1 => Ok(by_machine.remove(0).0),
            _ => {
                let mut clauses = Vec::with_capacity(by_machine.len());
                for (_, raw_machine, place) in by_machine {
                    let name = self.module_machine_name(&raw_machine).await;
                    clauses.push(format!("{place} is on {name}"));
                }
                let joined = join_clauses(&clauses);
                let command = &declared.name;
                let message = match &declared.where_runs {
                    None => format!(
                        "{joined}. Command {command} needs them on one machine. If {command} only stores or shows them, its author can set where = \"home\" in module.toml."
                    ),
                    Some(where_runs) => format!(
                        "{joined}. Command {command} has where = \"{}\", which needs them on one machine.",
                        where_runs.text()
                    ),
                };
                Err(refuse(codes::BAD_VALUE, message).into())
            }
        }
    }

    fn takes_calls(&self, key: &ProgramKey, program: &Program) -> bool {
        let state = self.modules.programs.state.lock();
        if program.when == Some(When::OnCall) {
            return state.on_call.contains_key(key);
        }
        let process = state.processes.get(key);
        process.is_some_and(|process| !process.is_stopped())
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
        let (ended, reason, kept) = match outcome {
            "ok" => match self.prepare_result(p, &run.command, &result).await {
                Ok(kept) => ("ok", reason, kept),
                Err(err) => {
                    let name = &run.command.name;
                    let why = format!(
                        "the program answered ok with a result that {name} does not declare: {err}"
                    );
                    ("unknown", why, None)
                }
            },
            "refused" => ("refused", reason, None),
            "unknown" if reason.is_empty() => (
                "unknown",
                "the program could not tell whether it ran".into(),
                None,
            ),
            "unknown" => ("unknown", reason, None),
            outcome => {
                let outcome = quote(outcome);
                let why = format!(
                    "the program answered with outcome {outcome}, which is not ok, refused or unknown"
                );
                ("unknown", why, None)
            }
        };
        self.end_command_run(&run, ended, reason, kept.as_deref())
            .await;
    }

    async fn prepare_result(
        &self,
        p: &Arc<ProgramProcess>,
        declared: &Command,
        result: &Raw,
    ) -> Result<Option<String>, String> {
        let Some(of) = &declared.result else {
            let name = &declared.name;
            if result.is_present() && p.logged_undeclared.lock().insert(name.clone()) {
                let why = format!(
                    "command {name} answers with a result that module.toml does not declare, so attn drops it; declare its type as result under [command.{name}]"
                );
                self.complain(p, &why).await;
            }
            return Ok(None);
        };
        if !result.is_present() {
            return Err("the answer has no result".into());
        }
        if !of.takes_located() {
            of.check_json("result", result.text().as_bytes())
                .map_err(|err| err.to_string())?;
            return Ok(Some(result.text().to_owned()));
        }
        let mut value = decode_value(result.text().as_bytes()).map_err(|err| err.to_string())?;
        let machine = self.machine_id_of(&p.key.machine);
        let changed = stamp_program_typed(of, &mut value, &machine);
        of.check("result", &value).map_err(|err| err.to_string())?;
        Ok(Some(if changed {
            value.to_string()
        } else {
            result.text().to_owned()
        }))
    }
}

fn optional(reason: &str) -> Option<String> {
    (!reason.is_empty()).then(|| reason.to_owned())
}

pub fn register(f: &mut Features) {
    f.catalog_legacy("module run", Daemon::run_module_run);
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

fn takes_items(held: &Value) -> bool {
    held.as_object().is_some() || held.as_array().is_some_and(|items| items.is_empty())
}
