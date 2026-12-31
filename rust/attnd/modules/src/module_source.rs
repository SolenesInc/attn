use std::collections::BTreeMap;
use std::path::PathBuf;
use std::pin::Pin;
use std::process::Stdio;
use std::sync::Arc;
use std::task::{Context, Poll, Waker};
use std::time::Duration;

use attn_foundation::command::{
    Caller, HandlerError, ModuleGuideArgs, ModuleLsArgs, ModuleRemoveArgs, ModuleRestoreArgs,
    ModuleShowArgs, ModuleUndoArgs, Then, refuse,
};
use attn_foundation::config;
use attn_foundation::setting::{
    BOARD_ENABLED, BOTS_ENABLED, CHAT_AGENTS_ENABLED, MODULES_ENABLED, SHELF_SCREEN, SIDEBAR_SCREEN,
};
use attn_garden::profiles;
use attn_modules::modules::{
    CHECKER_NAME, Command, CommandWhere, Error, Maker, MakerKind, Manifest, Module, Origin,
    Problem, Source, Store, When, codes, decode_value, stamp_untyped, wire_files,
};
use attn_modules::{modules, surface};
use attn_protocol::go_values::REFUSAL_WRONG_STATE;
use attn_protocol::{
    AttachmentOwner, ModuleAsk, ModuleData, ModuleItemList, ModuleListResult, ModuleListing,
    ModuleOrigin, ModulePersonCommand, ModuleProblem, ModuleProblemsEvent, ModuleProgram,
    ModuleRemoveResult, ModuleRemovedEvent, ModuleScreen, ModuleScreenProgram, ModuleScreenShown,
    ModuleSource, ModuleUndoResult, ModuleVersion, ModuleVersionMaker, ProfileErrorCode, ProfileID,
    ProfileRef,
};
use attn_rt::files::Fs;
use attn_rt::golang::filepath;
use attn_rt::{BoxFuture, CancelCtx, CtxError, KeyedGuard, files, golang, pausepoint, process};
use attn_store::StoreError;
use serde::Serialize;
use serde_json::value::RawValue;
use tokio::sync::oneshot;

use crate::module_copies::ProgramsBefore;
use crate::module_programs::is_person;
use crate::prelude::*;
use attnd_base::modules::module_data::raw;
use attnd_base::modules::module_source::{
    ModuleTile, is_shipped, module_tile_of, parse_module_screen, refused_module,
};
use attnd_base::pausepoints;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;
use attnd_state::daemon::steps::Step;
use attnd_state::daemon::websocket::WsClient;
use attnd_state::modules::module_data::ModuleKey;
use attnd_state::modules::module_screen_reports::ScreenRun;
use attnd_state::modules::module_turns::ModuleTurns;

pub type Turn = KeyedGuard<ModuleKey>;

/// A place in the queue for a module's turns, taken before the caller goes on.
pub enum Queued {
    Now(Turn),
    Behind(BoxFuture<Turn>),
}

impl Queued {
    pub async fn turn(self) -> Turn {
        match self {
            Queued::Now(turn) => turn,
            Queued::Behind(before) => {
                pausepoint::at(pausepoints::MODULE_AWAITS_TURN).await;
                before.await
            }
        }
    }
}

#[methods]
impl ModuleTurns {
    pub fn queue(&self, key: &ModuleKey) -> Queued {
        let (turns, key) = (self.turns.clone(), key.clone());
        let mut turn: BoxFuture<Turn> = Box::pin(async move { turns.lock(key).await });
        let first_look = Pin::new(&mut turn).poll(&mut Context::from_waker(Waker::noop()));
        match first_look {
            Poll::Ready(turn) => Queued::Now(turn),
            Poll::Pending => Queued::Behind(turn),
        }
    }
}

pub fn wire_problems(problems: &[Problem]) -> Vec<ModuleProblem> {
    let wire = |problem: &Problem| ModuleProblem {
        text: problem.text.clone(),
        file: Some(problem.file.clone()).filter(|file| !file.is_empty()),
        line: Some(problem.line).filter(|line| *line > 0),
    };
    problems.iter().map(wire).collect()
}

pub fn maker_of(caller: &Caller) -> Maker {
    match is_person(caller) {
        true => Maker {
            kind: MakerKind::Person,
            session: String::new(),
        },
        false => Maker {
            kind: MakerKind::Agent,
            session: caller.session.clone(),
        },
    }
}

// The checker compiles a module's scripts and starts each screen once, each start fenced at 150 ms by attn-tile. Sessions
// checks in 0.1 s on ai-sandbox (2026-12-19); this is a tripwire for a checker that hangs.
const MODULE_CHECK_WITHIN: Duration = Duration::from_secs(60);

const MODULE_CHECKER_ENV: &str = "ATTN_MODULE_CHECK_BIN";

// Go's own number and receipt: a subject is a small JSON identifier such as {"item":"a","kind":"page"}, ~27 bytes; 4 KiB
// sits past real use as a tripwire against oversized tile parameters.
const MODULE_TILE_SUBJECT_MAX_BYTES: usize = 4 << 10;

/// A module as an app loads it.
#[derive(Serialize)]
pub struct Loaded {
    #[serde(flatten)]
    source: ModuleSource,
    pub data: BTreeMap<String, Box<RawValue>>,
    programs: Vec<ModuleScreenProgram>,
}

impl Loaded {
    pub fn new(source: ModuleSource, programs: Vec<ModuleScreenProgram>) -> Loaded {
        Loaded {
            source,
            data: BTreeMap::new(),
            programs,
        }
    }
}

#[derive(Serialize)]
pub struct SourceEvent<'a> {
    event: &'static str,
    profile_id: &'a str,
    #[serde(flatten)]
    source: ModuleSource,
}

fn module_source_with_origin(source: &Source, origin: Option<ModuleOrigin>) -> ModuleSource {
    let manifest = &source.manifest;
    let commands = manifest.commands_for_person().into_iter();
    let commands = commands.map(|command| person_command(manifest, command));
    ModuleSource {
        module: source.name.clone(),
        title: manifest.title.clone(),
        version: source.version,
        built_in: is_shipped(source).then_some(true),
        origin,
        files: wire_files(&source.files),
        screens: manifest.screens.iter().map(module_screen).collect(),
        commands: commands.collect(),
    }
}

fn person_command(manifest: &Manifest, command: &Command) -> ModulePersonCommand {
    let ask = command.asked().map(|field| {
        let data = manifest.data_named(&field.field_type.item_of);
        let list = data.and_then(|data| Some((data, data.list.as_ref()?)));
        ModuleAsk {
            words: command.ask.clone(),
            arg: field.name.clone(),
            optional: field.optional,
            list: list.map(|(data, list)| ModuleItemList {
                data: data.name.clone(),
                title: list.title.clone(),
                newest: filled(&list.newest),
            }),
        }
    });
    ModulePersonCommand {
        name: command.name.clone(),
        title: command.title.clone(),
        description: filled(&command.description),
        search: (!command.search.is_empty()).then(|| command.search.clone()),
        icon: filled(&command.icon),
        screen: command.screen().map(str::to_owned),
        data: command.data().map(str::to_owned),
        ask,
        new: filled(&command.new),
    }
}

pub fn filled(text: &str) -> Option<String> {
    (!text.is_empty()).then(|| text.to_owned())
}

pub fn module_screen(screen: &modules::Screen) -> ModuleScreen {
    ModuleScreen {
        name: screen.name.clone(),
        place: attn_protocol::ModulePlace::from_wire(screen.place.text()),
        script: filled(&screen.script),
        surface: filled(&screen.surface),
        title: filled(&screen.title),
        at: screen
            .at
            .map(|at| attn_protocol::ModuleAt::from_wire(at.text())),
        opens: (!screen.opens.is_empty()).then(|| screen.opens.clone()),
        subject: screen
            .subject
            .as_ref()
            .and_then(|subject| serde_json::from_str(&subject.declared().to_string()).ok()),
    }
}

fn module_removed(profile: &str, module: &str) -> ModuleRemovedEvent {
    ModuleRemovedEvent {
        profile_id: ProfileID::new(profile),
        module: module.into(),
        ..Default::default()
    }
}

#[derive(Serialize)]
struct ModuleShown {
    commands: Vec<CommandShown>,
    data: Vec<ModuleData>,
    module: ModuleListing,
    programs: Vec<ModuleProgram>,
    screens: Vec<ModuleScreenShown>,
}

#[derive(Serialize)]
struct CommandShown {
    #[serde(skip_serializing_if = "Option::is_none")]
    args: Option<Box<RawValue>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    data: Option<String>,
    name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    program: Option<String>,
    read_only: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    result: Option<Box<RawValue>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    screen: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    title: Option<String>,
    #[serde(rename = "where", skip_serializing_if = "Option::is_none")]
    where_runs: Option<String>,
}

fn module_listing(store: &Store, fs: &Fs, profile: &str, module: Module) -> ModuleListing {
    let mut problems = wire_problems(&module.problems);
    let mut title = None;
    if module.runs() {
        match store.running(fs, profile, &module.name) {
            Ok(source) => title = Some(source.manifest.title),
            Err(err) => {
                let already_shown = err.refusal().is_some_and(|refusal| {
                    !refusal.problems.is_empty()
                        && wire_problems(&refusal.problems).iter().all(|added| {
                            problems.iter().any(|existing| {
                                existing.file == added.file
                                    && existing.line == added.line
                                    && existing.text == added.text
                            })
                        })
                });
                if !already_shown {
                    let which = if module.running > 0 {
                        format!("version {}", module.running)
                    } else if module.built_in {
                        "built-in version".into()
                    } else if !module.plugin.is_empty() {
                        format!("plugin {}", module.plugin)
                    } else {
                        format!("version {}", module.running)
                    };
                    problems.push(ModuleProblem {
                        text: format!("{which} does not load: {err}"),
                        ..Default::default()
                    });
                }
            }
        }
    }
    let versions = module.versions.into_iter().map(|version| {
        let made_by = match version.made_by.kind {
            MakerKind::Person => Some(ModuleVersionMaker {
                kind: attn_protocol::ModuleMakerKind::Person,
                session_id: None,
            }),
            MakerKind::Agent => Some(ModuleVersionMaker {
                kind: attn_protocol::ModuleMakerKind::Agent,
                session_id: filled(&version.made_by.session),
            }),
            MakerKind::Other(_) => None,
        };
        ModuleVersion {
            version: version.number,
            applied_at: golang::rfc3339(version.applied_at),
            made_by,
            source: None,
        }
    });
    ModuleListing {
        name: module.name,
        built_in: module.built_in,
        running: module.running,
        stored_bytes: module.stored_bytes,
        plugin: filled(&module.plugin),
        source: None,
        title,
        problems,
        versions: versions.collect(),
    }
}

fn module_params(module: &str, screen: &str, subject: Option<&str>) -> serde_json::Result<String> {
    let (module, screen) = (golang::json(&module)?, golang::json(&screen)?);
    let subject = subject.map(|subject| format!(r#","subject":{subject}"#));
    let subject = subject.unwrap_or_default();
    Ok(format!(
        r#"{{"module":{module},"screen":{screen}{subject}}}"#
    ))
}

fn canonical_module_subject(raw: &str) -> Result<Option<String>, String> {
    let too_long = |bytes: usize| {
        format!(
            "module tile subject is {bytes} bytes; at most {MODULE_TILE_SUBJECT_MAX_BYTES} are supported"
        )
    };
    if raw.is_empty() || raw == "null" {
        return Ok(None);
    }
    if raw.len() > MODULE_TILE_SUBJECT_MAX_BYTES {
        return Err(too_long(raw.len()));
    }
    let canonical = canonical_json(raw).map_err(|err| err.to_string())?;
    match canonical.len() {
        bytes if bytes > MODULE_TILE_SUBJECT_MAX_BYTES => Err(too_long(bytes)),
        _ => Ok(Some(canonical)),
    }
}

/// The JSON with its names in order and without spaces. A number keeps its spelling.
fn canonical_json(raw: &str) -> serde_json::Result<String> {
    match raw.as_bytes().first() {
        Some(b'{') => {
            let fields: BTreeMap<String, Box<RawValue>> = serde_json::from_str(raw)?;
            let fields = fields.iter().map(|(name, value)| {
                Ok(format!(
                    "{}:{}",
                    golang::json(name)?,
                    canonical_json(value.get())?
                ))
            });
            let fields: Vec<String> = fields.collect::<serde_json::Result<_>>()?;
            Ok(format!("{{{}}}", fields.join(",")))
        }
        Some(b'[') => {
            let items: Vec<Box<RawValue>> = serde_json::from_str(raw)?;
            let items = items.iter().map(|item| canonical_json(item.get()));
            let items: Vec<String> = items.collect::<serde_json::Result<_>>()?;
            Ok(format!("[{}]", items.join(",")))
        }
        Some(b'"') => golang::json(&serde_json::from_str::<String>(raw)?),
        _ => Ok(raw.into()),
    }
}

fn is_executable(fs: &Fs, path: &str) -> bool {
    use std::os::unix::fs::PermissionsExt;
    let info = fs.metadata(path);
    info.is_ok_and(|info| !info.is_dir() && info.permissions().mode() & 0o111 != 0)
}

fn module_checker(fs: &Fs) -> Result<String, String> {
    let explicit = std::env::var(MODULE_CHECKER_ENV).unwrap_or_default();
    let explicit = explicit.trim();
    if !explicit.is_empty() {
        return match is_executable(fs, explicit) {
            true => Ok(explicit.into()),
            false => Err(format!(
                "{MODULE_CHECKER_ENV} names {explicit}, which is not an executable file"
            )),
        };
    }
    let executable = config::executable().unwrap_or_default();
    let beside = filepath::join(&[&filepath::dir(executable), CHECKER_NAME]);
    match is_executable(fs, &beside) {
        true => Ok(beside),
        false => Err(format!(
            "{CHECKER_NAME} is not installed beside {}",
            filepath::base(executable)
        )),
    }
}

async fn check_module_scripts(
    life: &CancelCtx,
    checker: String,
    dir: &str,
    manifest: &Manifest,
) -> Result<Vec<Problem>, Error> {
    let failed = |why: String| Error::Other(format!("checking the module's scripts: {why}"));
    let (ctx, _done) = life.with_timeout(MODULE_CHECK_WITHIN);
    let mut command = process::command(&checker);
    command
        .arg(dir)
        .arg(&manifest.name)
        .args(manifest.scripts());
    command.stdin(Stdio::null()).kill_on_drop(true);
    command.stdout(Stdio::piped()).stderr(Stdio::piped());
    let run = async {
        let child = process::spawn(MODULE_CHECK_WITHIN, command).await?;
        child.wait_with_output().await
    };
    let ran = match ctx.wait(run).await {
        Err(CtxError::Canceled) => return Err(Error::Canceled),
        Err(ended) => return Err(failed(ended.to_string())),
        Ok(Err(err)) => {
            let why = attn_machine::run::start_error(&checker, &err);
            return Err(failed(format!("{why}: ")));
        }
        Ok(Ok(ran)) => ran,
    };
    if ran.status.success() {
        return Ok(Vec::new());
    }
    if ran.status.code() != Some(1) {
        let exit = attn_machine::supervise::exit_of(&Ok(ran.status)).error;
        let detail = golang::tolerant_text(&ran.stderr);
        return Err(failed(format!("{exit}: {}", detail.trim())));
    }
    let found = golang::tolerant_text(&ran.stdout);
    let found = serde_json::Deserializer::from_str(&found).into_iter::<Problem>();
    found
        .collect::<Result<_, _>>()
        .map_err(|err| Error::Other(format!("reading what {CHECKER_NAME} found: {err}")))
}

pub type RunCheck = Box<dyn Fn(&str, &Manifest) -> Result<Vec<Problem>, Error> + Send>;

#[methods]
impl Daemon {
    /// Checks a module's scripts. The store calls it from the thread that it changes the module on, which waits.
    pub async fn module_check(self: &Arc<Self>) -> RunCheck {
        let (d, checker) = (self.clone(), files::run(module_checker).await);
        Box::new(move |dir, manifest| {
            let checker = checker.clone().map_err(|err| {
                Error::Refused(modules::Refusal {
                    code: codes::NO_CHECKER,
                    message: format!("attn cannot check the module's scripts, so the running version stays: {err}"),
                    problems: Vec::new(),
                })
            })?;
            let (life, dir, manifest) = (d.life.ctx().clone(), dir.to_owned(), manifest.clone());
            let (found, checked) = oneshot::channel();
            d.transports.go("checkModuleScripts", async move {
                let check = check_module_scripts(&life, checker, &dir, &manifest);
                let _ = found.send(check.await);
            });
            checked.blocking_recv().unwrap_or(Err(Error::Canceled))
        })
    }

    /// Starts saved programs for every module in every profile without holding up the caller.
    pub async fn start_saved_module_programs(self: &Arc<Self>) {
        if self.life.ended() || !self.role.active() || !self.on(&MODULES_ENABLED) {
            return;
        }
        let profiles = match self.store.list_profiles(false).await {
            Ok(all) => all,
            Err(err) => {
                self.logf(&format!("list profiles to start module programs: {err}"));
                return;
            }
        };
        for profile in profiles {
            let of = profile.id.clone();
            let listed = self
                .modules
                .on_disk(move |store, fs| store.list(fs, of.as_str()));
            let listed = match listed.await {
                Ok(listed) => listed,
                Err(err) => {
                    self.logf(&format!("modules of profile {}: {err}", profile.id));
                    continue;
                }
            };
            for module in listed {
                let (d, key) = (
                    self.clone(),
                    ModuleKey::new(profile.id.as_str(), &module.name),
                );
                self.life.go("startModulePrograms", async move {
                    let _turn = d.modules.turns.queue(&key).turn().await;
                    d.start_module_programs(&key).await;
                });
            }
        }
    }

    /// The caller's turn to change the module it names.
    pub async fn module_turn(
        self: &Arc<Self>,
        caller: &Caller,
        module: &str,
    ) -> Result<(ModuleKey, Turn), HandlerError> {
        let key = self.changed_module(caller, module).await?;
        let turn = self.modules.turns.queue(&key).turn().await;
        self.changed_module(caller, module).await?;
        Ok((key, turn))
    }

    /// The module the caller may change now, or why it may not: modules may be turned off, or the home held, while the
    /// caller waits for its turn.
    async fn changed_module(
        &self,
        caller: &Caller,
        module: &str,
    ) -> Result<ModuleKey, HandlerError> {
        self.require_active_home_module()?;
        let profile = self.modules_profile(caller).await?;
        Ok(ModuleKey::new(profile.as_str(), module))
    }

    /// Where the module's programs keep their own files, across versions and restarts.
    pub fn module_files_folder(&self, profile: &str, name: &str) -> PathBuf {
        self.modules.store.files_folder(profile, name).into()
    }

    /// Refuses a module that the profile does not run.
    pub async fn require_running_module(
        &self,
        profile: &str,
        name: &str,
    ) -> Result<(), HandlerError> {
        let running = self.running_module(profile, name).await;
        running.map(drop)
    }

    /// The versions of all modules that the profile runs.
    pub async fn running_modules(&self, profile: &str) -> Result<Vec<Source>, HandlerError> {
        let profile = profile.to_owned();
        let read = self
            .modules
            .on_disk(move |store, fs| store.sources(fs, &profile));
        read.await.map_err(refused_module)
    }

    /// The profile whose modules a caller works with, when it named only the profile.
    pub async fn modules_profile_of(&self, profile: &str) -> Result<ProfileID, HandlerError> {
        let caller = Caller {
            profile: profile.into(),
            ..Caller::default()
        };
        self.modules_profile(&caller).await
    }

    pub async fn modules_profile(&self, caller: &Caller) -> Result<ProfileID, HandlerError> {
        let own = ProfileRef::new(&caller.profile);
        self.modules_profile_named(&caller.session, &own).await
    }

    pub async fn modules_profile_named(
        &self,
        session: &str,
        named: &ProfileRef,
    ) -> Result<ProfileID, HandlerError> {
        if !self.on(&MODULES_ENABLED) {
            return Err(MODULES_ENABLED.refusal().into());
        }
        let profile = self.resolve_garden_profile(session, named, "");
        Ok(profile.await?.id)
    }

    pub fn require_active_home_module(&self) -> Result<(), HandlerError> {
        match self.role.refusal("only the home runs modules") {
            Some(refusal) => Err(refuse(REFUSAL_WRONG_STATE, refusal).into()),
            None => Ok(()),
        }
    }

    /// The version of the module that the profile runs.
    pub async fn running_module(&self, profile: &str, name: &str) -> Result<Source, HandlerError> {
        let (profile, name) = (profile.to_owned(), name.to_owned());
        let read = self
            .modules
            .on_disk(move |store, fs| store.running(fs, &profile, &name));
        read.await.map_err(refused_module)
    }

    async fn run_module_guide(
        self: Arc<Self>,
        _: CancelCtx,
        _: Caller,
        a: ModuleGuideArgs,
    ) -> Result<Then, HandlerError> {
        if !self.on(&MODULES_ENABLED) {
            return Err(MODULES_ENABLED.refusal().into());
        }
        match a.part.as_str() {
            "" => Then::teach(modules::GUIDE),
            "luau" => Then::teach(modules::LUAU_GUIDE),
            "programs" => Then::teach(modules::PROGRAMS_GUIDE),
            "types" => Then::teach(modules::types()),
            "board" => Then::teach(modules::BOARD_GUIDE),
            "surface" => Then::teach(format!(
                "{}\n{}",
                modules::SURFACE_GUIDE,
                surface::reference()
            )),
            part => Err(refuse(
                codes::NOT_FOUND,
                format!(
                    "the module guide has no part {part}, only luau, programs, types, surface and board"
                ),
            )
            .into()),
        }
    }

    pub(super) async fn module_machine_name(&self, machine_id: &str) -> String {
        if self.is_here(machine_id) {
            self.name_of_this_machine().await
        } else {
            self.outpost_name(machine_id).await
        }
    }

    pub(super) async fn wire_origin(&self, origin: &Origin) -> ModuleOrigin {
        match origin {
            Origin::Git {
                url,
                git_ref,
                commit,
            } => ModuleOrigin {
                kind: attn_protocol::ModuleOriginKind::Git,
                url: Some(url.clone()),
                r#ref: filled(git_ref),
                commit: filled(commit),
                ..Default::default()
            },
            Origin::Folder { machine, path } => ModuleOrigin {
                kind: attn_protocol::ModuleOriginKind::Folder,
                machine: Some(self.module_machine_name(machine).await),
                path: Some(path.clone()),
                ..Default::default()
            },
        }
    }

    pub(super) async fn wire_source_origin(
        &self,
        version: i64,
        built_in: bool,
        plugin: &str,
        origin: Option<&Origin>,
    ) -> Option<ModuleOrigin> {
        if version == 0 {
            if built_in {
                return Some(ModuleOrigin {
                    kind: attn_protocol::ModuleOriginKind::BuiltIn,
                    ..Default::default()
                });
            }
            if !plugin.is_empty() {
                return Some(ModuleOrigin {
                    kind: attn_protocol::ModuleOriginKind::Plugin,
                    plugin: Some(plugin.to_owned()),
                    ..Default::default()
                });
            }
            return None;
        }
        match origin {
            Some(origin) => Some(self.wire_origin(origin).await),
            None => None,
        }
    }

    pub(super) async fn module_source_wire(&self, source: &Source) -> ModuleSource {
        let origin = self
            .wire_source_origin(
                source.version,
                is_shipped(source),
                &source.plugin,
                source.origin.as_ref(),
            )
            .await;
        module_source_with_origin(source, origin)
    }

    async fn module_source_event<'a>(&self, profile: &'a str, source: &Source) -> SourceEvent<'a> {
        SourceEvent {
            event: "module_source",
            profile_id: profile,
            source: self.module_source_wire(source).await,
        }
    }

    async fn fill_listing_sources(&self, listing: &mut ModuleListing, module: &Module) {
        listing.source = self
            .wire_source_origin(
                module.running,
                module.built_in,
                &module.plugin,
                module.running_origin(),
            )
            .await;
        for (wire, stored) in listing.versions.iter_mut().zip(&module.versions) {
            wire.source = match stored.origin.as_ref() {
                Some(origin) => Some(self.wire_origin(origin).await),
                None => None,
            };
        }
    }

    async fn run_module_ls(
        self: Arc<Self>,
        _: CancelCtx,
        caller: Caller,
        _: ModuleLsArgs,
    ) -> Result<Then, HandlerError> {
        let profile = self.modules_profile(&caller).await?;
        let listed = self.modules.on_disk(move |store, fs| {
            let modules = store.list(fs, profile.as_str())?;
            Ok(modules
                .into_iter()
                .map(|module| {
                    let listing = module_listing(store, fs, profile.as_str(), module.clone());
                    (listing, module)
                })
                .collect::<Vec<_>>())
        });
        let pairs = listed.await.map_err(refused_module)?;
        let mut modules = Vec::with_capacity(pairs.len());
        for (mut listing, module) in pairs {
            self.fill_listing_sources(&mut listing, &module).await;
            modules.push(listing);
        }
        Then::answer(&ModuleListResult { modules })
    }

    async fn module_result(&self, key: &ModuleKey) -> Result<ModuleListing, HandlerError> {
        let key = key.clone();
        let listed = self.modules.on_disk(move |store, fs| {
            let module = store.get(fs, &key.profile, &key.module)?;
            let listing = module_listing(store, fs, &key.profile, module.clone());
            Ok((listing, module))
        });
        let (mut listing, module) = listed.await.map_err(refused_module)?;
        self.fill_listing_sources(&mut listing, &module).await;
        Ok(listing)
    }

    async fn run_module_show(
        self: Arc<Self>,
        _: CancelCtx,
        caller: Caller,
        a: ModuleShowArgs,
    ) -> Result<Then, HandlerError> {
        let profile = self.modules_profile(&caller).await?;
        let of = profile.clone();
        let read = self.modules.on_disk(move |store, fs| {
            let module = store.get(fs, of.as_str(), &a.module)?;
            let runs = module.runs();
            let listing = module_listing(store, fs, of.as_str(), module.clone());
            let source = runs
                .then(|| store.running(fs, of.as_str(), &a.module).ok())
                .flatten();
            Ok::<_, Error>((listing, module, source))
        });
        let (mut module, stored, source) = read.await.map_err(refused_module)?;
        self.fill_listing_sources(&mut module, &stored).await;
        let mut shown = ModuleShown {
            module,
            screens: Vec::new(),
            data: Vec::new(),
            programs: Vec::new(),
            commands: Vec::new(),
        };
        let Some(source) = source else {
            return Then::answer(&shown);
        };
        let manifest = &source.manifest;
        let screens = manifest.screens.iter().map(|screen| {
            let run = ScreenRun {
                module: source.name.clone(),
                screen: screen.name.clone(),
                version: source.version,
            };
            let state = self.module_screen_state(profile.as_str(), &run);
            let declared = module_screen(screen);
            ModuleScreenShown {
                name: declared.name,
                title: declared.title,
                script: declared.script,
                surface: declared.surface,
                place: declared.place,
                at: declared.at,
                opens: declared.opens,
                subject: declared.subject,
                shown: state.shown,
                problems: state.problems,
                warnings: state.warnings,
            }
        });
        shown.screens = screens.collect();
        let data = manifest.data.iter().map(|data| ModuleData {
            name: data.name.clone(),
            saved: data.saved,
        });
        shown.data = data.collect();
        let programs = manifest.programs.iter().map(|program| ModuleProgram {
            name: program.name.clone(),
            run: program.run.clone(),
            always: program.when == Some(When::Always),
            on_call: program.when == Some(When::OnCall),
            when: program
                .when
                .map(|when| attn_protocol::ModuleProgramWhen::from_wire(when.text())),
            every: (!program.every.is_zero()).then(|| golang::duration_string(program.every)),
        });
        shown.programs = programs.collect();
        let commands = manifest.commands.iter().map(|command| CommandShown {
            args: command.args.as_ref().and_then(|args| raw(&args.declared())),
            data: command.data().map(str::to_owned),
            name: command.name.clone(),
            program: command.program().map(str::to_owned),
            read_only: command.read_only,
            result: command.result.as_ref().and_then(|of| raw(&of.declared())),
            screen: command.screen().map(str::to_owned),
            title: filled(&command.title),
            where_runs: command.where_runs.as_ref().map(CommandWhere::text),
        });
        shown.commands = commands.collect();
        Then::answer(&shown)
    }

    async fn run_module_undo(
        self: Arc<Self>,
        _: CancelCtx,
        caller: Caller,
        a: ModuleUndoArgs,
    ) -> Result<Then, HandlerError> {
        let (key, _turn) = self.module_turn(&caller, &a.module).await?;
        let before = self.programs_before(&key).await;
        let of = key.clone();
        let undone = self
            .modules
            .on_disk(move |store, fs| store.undo(fs, &of.profile, &of.module, a.to))
            .await
            .map_err(refused_module)?;
        if undone.ran {
            self.module_version_changed(&key, &before).await;
        }
        Then::answer(&ModuleUndoResult {
            module: self.module_result(&key).await?,
            ran: undone.ran,
        })
    }

    async fn run_module_restore(
        self: Arc<Self>,
        _: CancelCtx,
        caller: Caller,
        a: ModuleRestoreArgs,
    ) -> Result<Then, HandlerError> {
        let (key, _turn) = self.module_turn(&caller, &a.module).await?;
        let before = self.programs_before(&key).await;
        let of = key.clone();
        let restored = self
            .modules
            .on_disk(move |store, fs| store.restore(fs, &of.profile, &of.module))
            .await
            .map_err(refused_module)?;
        if restored.ran {
            self.module_version_changed(&key, &before).await;
        }
        Then::answer(&ModuleUndoResult {
            module: self.module_result(&key).await?,
            ran: restored.ran,
        })
    }

    async fn run_module_remove(
        self: Arc<Self>,
        _: CancelCtx,
        caller: Caller,
        a: ModuleRemoveArgs,
    ) -> Result<Then, HandlerError> {
        let (key, _turn) = self.module_turn(&caller, &a.module).await?;
        let of = key.clone();
        let removed_origin = self
            .modules
            .on_disk(move |store, fs| store.remove(fs, &of.profile, &of.module))
            .await
            .map_err(refused_module)?;
        let source = match removed_origin.as_ref() {
            Some(origin) => Some(self.wire_origin(origin).await),
            None => None,
        };
        let profile = &key.profile;
        self.sync_module_programs(profile, &a.module).await;
        self.forget_module_data(profile, &a.module).await;
        let owner = AttachmentOwner {
            kind: attn_protocol::AttachmentOwnerKind::Module,
            id: a.module.clone(),
        };
        if let Err(err) = self.forget_pastes(profile, &owner).await {
            self.logf(&format!(
                "module {}: removing its pasted pictures: {err}",
                a.module
            ));
        }
        self.to_profile_clients(profile, &module_removed(profile, &a.module));
        self.card_module_changed(&a.module);
        self.send_file_openers().await;
        Then::answer(&ModuleRemoveResult {
            module: a.module,
            source,
        })
    }

    /// Tells the apps of the version that runs now and runs its programs. The answer names those that it started, the new
    /// ones and the started ones that changed.
    pub(super) async fn module_version_changed(
        self: &Arc<Self>,
        key: &ModuleKey,
        before: &ProgramsBefore,
    ) -> Vec<String> {
        let (profile, name) = (key.profile.as_str(), key.module.as_str());
        let started = self.carry_starts(key, before).await;
        match self.running_module(profile, name).await {
            Err(err) => {
                self.logf(&format!(
                    "module {name}: reading the version that runs: {err}"
                ));
                self.sync_module_programs(profile, name).await;
                self.forget_module_data(profile, name).await;
                self.to_profile_clients(profile, &module_removed(profile, name));
            }
            Ok(source) => {
                let event = self.module_source_event(profile, &source).await;
                self.to_profile_clients(profile, &event);
                self.reconcile_module_data(profile, &source.manifest).await;
                self.sync_module_programs(profile, name).await;
            }
        }
        self.card_module_changed(name);
        self.send_file_openers().await;
        started
    }

    /// The modules that the client's profile shows, with any load problem of each.
    pub async fn send_module_sources(self: &Arc<Self>, client: &Arc<WsClient>) {
        self.send_session_surfaces(client);
        let profile = client.selected_profile();
        if profile.is_empty() {
            return;
        }
        let failed = |err: Error| self.logf(&format!("modules of profile {profile}: {err}"));
        let mut sources = Vec::new();
        if self.on(&MODULES_ENABLED) {
            let of = profile.clone();
            let read = self
                .modules
                .on_disk(move |store, fs| store.sources(fs, &of));
            sources = match read.await {
                Ok(sources) => sources,
                Err(err) => return failed(err),
            };
        }
        self.send_every_module(client, &profile, sources).await;
        if !self.on(&MODULES_ENABLED) {
            return;
        }
        let of = profile.clone();
        let listed = self.modules.on_disk(move |store, fs| {
            let modules = store.list(fs, &of)?;
            Ok::<_, Error>(
                modules
                    .into_iter()
                    .map(|module| module_listing(store, fs, &of, module))
                    .collect::<Vec<_>>(),
            )
        });
        match listed.await {
            Ok(listed) => {
                for listing in listed
                    .into_iter()
                    .filter(|listing| !listing.problems.is_empty())
                {
                    self.send_while_on(
                        client,
                        &profile,
                        &ModuleProblemsEvent {
                            profile_id: ProfileID::new(&profile),
                            module: listing.name,
                            problems: listing.problems,
                            ..Default::default()
                        },
                    );
                }
            }
            Err(err) => failed(err),
        }
    }

    async fn send_module_sources_to_all(self: &Arc<Self>) {
        self.hub
            .for_each_shown_profile(|_, clients| async move {
                for client in clients {
                    self.send_module_sources(&client).await;
                }
            })
            .await;
    }

    async fn built_in_module_changed(self: &Arc<Self>, name: &str) {
        if self.on(&MODULES_ENABLED) {
            self.show_or_remove_built_in(name).await;
        }
        self.card_module_changed(name);
    }

    async fn show_or_remove_built_in(self: &Arc<Self>, name: &str) {
        let is_on = self.modules.store.built_in_refusal(name).is_ok();
        if !is_on {
            self.stop_module_programs(|key| key.module == name).await;
        }
        self.hub
            .for_each_shown_profile(|profile, clients| async move {
                if profile.is_empty() {
                    return;
                }
                if !is_on {
                    let removed = module_removed(&profile, name);
                    for client in clients {
                        self.send_while_on(&client, &profile, &removed);
                    }
                    return;
                }
                for client in clients {
                    match self.running_module(&profile, name).await {
                        Ok(source) => {
                            let event = self.module_source_event(&profile, &source).await;
                            self.send_while_on(&client, &profile, &event);
                            self.send_module_data(&client, &profile, &source.manifest)
                                .await;
                            let programs = self.module_programs_event(&profile, &source).await;
                            self.send_while_on(&client, &profile, &programs);
                        }
                        Err(err) => self.logf(&format!(
                            "module {name}: reading the version that runs: {err}"
                        )),
                    }
                }
            })
            .await;
        if is_on {
            self.start_saved_module_programs().await;
        }
    }

    async fn modules_turned(self: &Arc<Self>, on: bool) {
        if !on {
            self.stop_modules().await;
            self.close_surfaces(|_, _| true).await;
        }
        self.send_module_sources_to_all().await;
        self.every_card_module_changed();
        if on {
            self.start_saved_module_programs().await;
        }
    }

    /// Tells the client which modules of plugins its profile no longer has, and what it runs of the others.
    pub async fn send_modules_of_plugins(
        self: &Arc<Self>,
        client: &Arc<WsClient>,
        removed: &[String],
        active: &[String],
    ) {
        let profile = client.selected_profile();
        if profile.is_empty() {
            return;
        }
        for name in removed {
            if self.running_module(&profile, name).await.is_err() {
                self.send_while_on(client, &profile, &module_removed(&profile, name));
            }
        }
        for name in active {
            match self.running_module(&profile, name).await {
                Ok(source) => {
                    let event = self.module_source_event(&profile, &source).await;
                    self.send_while_on(client, &profile, &event);
                    self.send_module_data(client, &profile, &source.manifest)
                        .await;
                    let programs = self.module_programs_event(&profile, &source).await;
                    self.send_while_on(client, &profile, &programs);
                }
                Err(_) => {
                    self.send_while_on(client, &profile, &module_removed(&profile, name));
                    let key = ModuleKey::new(&profile, name);
                    if let Ok(listing) = self.module_result(&key).await
                        && !listing.problems.is_empty()
                    {
                        self.send_while_on(
                            client,
                            &profile,
                            &ModuleProblemsEvent {
                                profile_id: ProfileID::new(&profile),
                                module: listing.name,
                                problems: listing.problems,
                                ..Default::default()
                            },
                        );
                    }
                }
            }
        }
    }

    pub fn to_profile_clients(&self, profile: &str, message: &impl Serialize) {
        for client in self.hub.clients_of(profile) {
            self.send_while_on(&client, profile, message);
        }
    }

    /// Sends what belongs to the profile, unless the client has turned to another since it was read.
    pub(super) fn send_while_on(
        &self,
        client: &Arc<WsClient>,
        profile: &str,
        message: &impl Serialize,
    ) {
        if client.selected_profile() == profile {
            self.send_to_client(client, message);
        }
    }

    pub fn needs_modules(&self, tile: &str) -> Result<(), StoreError> {
        if self.on(&MODULES_ENABLED) {
            return Ok(());
        }
        let reason = format!("a {tile} tile needs the setting {} on", MODULES_ENABLED.key);
        Err(profiles::Error::new(ProfileErrorCode::Invalid, reason).into())
    }

    /// The params that a module's tile keeps. A tile opens on a screen that no module has yet, as in Go.
    pub fn module_tile_params(&self, params: &str) -> Result<String, StoreError> {
        self.needs_modules("module")?;
        let invalid = |reason: String| {
            StoreError::from(profiles::Error::new(ProfileErrorCode::Invalid, reason))
        };
        let tile = module_tile_of(params).ok_or_else(|| {
            invalid(format!(
                "module tile_params {params} are not {{\"module\", \"screen\"}}"
            ))
        })?;
        let ModuleTile {
            module,
            screen,
            subject,
        } = tile;
        parse_module_screen(&format!("{module}/{screen}")).map_err(invalid)?;
        let raw_subject = subject.text();
        let stamped = if !raw_subject.is_empty() && raw_subject != "null" {
            if let Ok(mut parsed) = decode_value(raw_subject.as_bytes())
                && stamp_untyped(&mut parsed, self.store.machine_id())
            {
                Some(parsed.to_string())
            } else {
                None
            }
        } else {
            None
        };
        let subject =
            canonical_module_subject(stamped.as_deref().unwrap_or(raw_subject)).map_err(invalid)?;
        Ok(module_params(&module, &screen, subject.as_deref())?)
    }
}

pub fn register(f: &mut Features) {
    f.catalog_legacy("module guide", Daemon::run_module_guide);
    f.catalog_legacy("module ls", Daemon::run_module_ls);
    f.catalog_legacy("module show", Daemon::run_module_show);
    f.catalog_legacy("module undo", Daemon::run_module_undo);
    f.catalog_legacy("module restore", Daemon::run_module_restore);
    f.catalog_legacy("module remove", Daemon::run_module_remove);
    f.step(Step::StartModulePrograms, |d, _| async move {
        d.start_saved_module_programs().await;
        Ok(())
    });
    for picked in [&SIDEBAR_SCREEN, &SHELF_SCREEN] {
        f.setting_check(picked, |_, _, value| async move {
            match value.trim() {
                "" => Ok(()),
                _ => parse_module_screen(&value).map(drop),
            }
        });
    }
    f.setting_changed([&MODULES_ENABLED], |d, _| async move {
        d.modules_turned(d.on(&MODULES_ENABLED)).await;
    });
    f.setting_changed([&BOTS_ENABLED, &CHAT_AGENTS_ENABLED], |d, _| async move {
        d.built_in_module_changed("bots").await;
    });
    f.setting_changed([&BOARD_ENABLED], |d, _| async move {
        d.built_in_module_changed("draw").await;
    });
}
