use std::borrow::Cow;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;

use attn_foundation::command::{Caller, HandlerError, Then, refuse};
use attn_foundation::command::{
    ModuleGuideArgs, ModuleLsArgs, ModuleNewArgs, ModuleRemoveArgs, ModuleRestoreArgs,
    ModuleShowArgs, ModuleUndoArgs,
};
use attn_foundation::config;
use attn_foundation::setting::{
    BOTS_ENABLED, CHAT_AGENTS_ENABLED, MODULES_ENABLED, SHELF_SCREEN, SIDEBAR_SCREEN,
    SURFACES_ENABLED,
};
use attn_garden::profiles::{self, Code};
use attn_modules::modules::{
    self, CHECKER_NAME, Error, Files, MANIFEST_NAME, Manifest, Module, Problem, Source, Store,
    When, codes, valid_name, wire_files,
};
use attn_modules::surface;
use attn_protocol::go_values::REFUSAL_WRONG_STATE;
use attn_protocol::{
    AttachmentOwner, ModuleCaller, ModuleData, ModuleListResult, ModuleListing, ModuleLocalData,
    ModulePersonCommand, ModuleProblem, ModuleProgram, ModuleRemoveResult, ModuleRemovedEvent,
    ModuleResult, ModuleScreen, ModuleScreenProgram, ModuleScreenShown, ModuleSource,
    ModuleUndoResult, ModuleVersion, ModuleVersionMaker,
};
use attn_rt::files::{self, Fs};
use attn_rt::golang::{self, filepath, quote};
use attn_rt::{CancelCtx, CtxError, gojson, process};
use attn_store::StoreError;
use serde::Serialize;
use serde_json::value::RawValue;
use tokio::sync::oneshot;

use super::module_data::{ModuleKey, raw};
use super::module_folders::{maker_of, wire_problems};
use super::module_programs::is_person;
use super::module_screen_reports::ScreenRun;
use crate::daemon::websocket::WsClient;
use crate::daemon::{Daemon, Features};
use crate::desktops_files::file_openers::file_on;

// The checker compiles a module's scripts and starts each screen once, each start fenced at 150 ms by attn-tile. Sessions
// checks in 0.1 s on ai-sandbox (2026-12-19); this is a tripwire for a checker that hangs.
const MODULE_CHECK_WITHIN: Duration = Duration::from_secs(60);

const MODULE_CHECKER_ENV: &str = "ATTN_MODULE_CHECK_BIN";

// Go's own number and receipt: a subject is a small JSON identifier such as {"item":"a","kind":"page"}, ~27 bytes; 4 KiB
// sits past real use as a tripwire against oversized tile parameters.
const MODULE_TILE_SUBJECT_MAX_BYTES: usize = 4 << 10;

gojson::from_json! {
    pub struct ModuleTile {
        pub module: String,
        pub screen: String,
        | pub subject,
    }

    struct ModuleTileSubject {
        path: String,
    }
}

const SUBJECT_MACHINE: &str = "machine";

impl ModuleTile {
    /// The screen, and the file that it shows.
    pub fn title(&self) -> String {
        let subject = gojson::read::<ModuleTileSubject>(self.subject.text().as_bytes());
        let path = subject.unwrap_or_default().path;
        let file = match path.is_empty() {
            true => "",
            false => golang::filepath::base(&path),
        };
        let shown = format!("{}/{} {file}", self.module, self.screen);
        shown.trim().into()
    }
}

/// What the tile of a module shows, or None when its params are not a module's.
pub fn module_tile_of(params: &str) -> Option<ModuleTile> {
    gojson::parse_in_any_case(params.as_bytes()).ok()
}

pub fn refused_module(err: Error) -> HandlerError {
    match err.refusal() {
        Some(refusal) => refuse(refusal.code, refusal.message.clone()).into(),
        None => err.into(),
    }
}

/// A module as an app loads it.
#[derive(Serialize)]
pub struct Loaded {
    #[serde(flatten)]
    source: ModuleSource,
    pub data: BTreeMap<String, Box<RawValue>>,
    programs: Vec<ModuleScreenProgram>,
}

impl Loaded {
    pub fn new(source: &Source, programs: Vec<ModuleScreenProgram>) -> Loaded {
        Loaded {
            source: module_source(source),
            data: BTreeMap::new(),
            programs,
        }
    }
}

#[derive(Serialize)]
struct SourceEvent<'a> {
    event: &'static str,
    profile_id: &'a str,
    #[serde(flatten)]
    source: ModuleSource,
}

fn module_source_event<'a>(profile: &'a str, source: &Source) -> SourceEvent<'a> {
    SourceEvent {
        event: "module_source",
        profile_id: profile,
        source: module_source(source),
    }
}

fn module_source(source: &Source) -> ModuleSource {
    let manifest = &source.manifest;
    let local = manifest.data.iter().filter_map(|data| {
        Some(ModuleLocalData {
            name: data.name.clone(),
            r#in: data.held_in?.text().into(),
        })
    });
    let commands = manifest.commands_for_person().into_iter();
    let commands = commands.map(|command| ModulePersonCommand {
        name: command.name.clone(),
        title: command.title.clone(),
    });
    ModuleSource {
        module: source.name.clone(),
        title: manifest.title.clone(),
        version: source.version,
        built_in: is_shipped(source).then_some(true),
        files: wire_files(&source.files),
        screens: manifest.screens.iter().map(module_screen).collect(),
        local_data: local.collect(),
        commands: commands.collect(),
    }
}

/// Whether what runs is attn's own version of one of its modules.
pub fn is_shipped(source: &Source) -> bool {
    source.version == 0 && source.plugin.is_empty() && modules::built_in(&source.name)
}

pub fn filled(text: &str) -> Option<String> {
    (!text.is_empty()).then(|| text.to_owned())
}

pub fn module_screen(screen: &modules::Screen) -> ModuleScreen {
    ModuleScreen {
        name: screen.name.clone(),
        place: screen.place.text().into(),
        script: filled(&screen.script),
        surface: filled(&screen.surface),
        title: filled(&screen.title),
        at: screen.at.map(|at| at.text().into()),
    }
}

fn module_removed(profile: &str, module: &str) -> ModuleRemovedEvent {
    ModuleRemovedEvent {
        profile_id: profile.into(),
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
    allow: Vec<ModuleCaller>,
    #[serde(skip_serializing_if = "Option::is_none")]
    args: Option<Box<RawValue>>,
    effect: &'static str,
    name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    program: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    result: Option<Box<RawValue>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    title: Option<String>,
}

fn callers(allowed: &[modules::Caller]) -> Vec<ModuleCaller> {
    allowed.iter().map(|caller| caller.text().into()).collect()
}

fn starter_module(name: &str) -> Files {
    let script = format!("{name}.luau");
    let (named, of_script) = (quote(name), quote(&script));
    let manifest = format!(
        "name  = {named}\ntitle = {named}\n\n[screen.{name}]\nscript = {of_script}\nplace  = \"tile\"\n"
    );
    let source = format!(
        "local ui = require(\"@rune/ui\")\n\nreturn {{\n\trender = function()\n\t\treturn ui.text({named})\n\tend,\n}}\n"
    );
    Files::from([
        (MANIFEST_NAME.into(), manifest.into_bytes()),
        (script, source.into_bytes()),
    ])
}

fn module_listing(store: &Store, fs: &Fs, profile: &str, module: Module) -> ModuleListing {
    let mut problems = wire_problems(&module.problems);
    let mut title = None;
    if module.runs() {
        match store.running(fs, profile, &module.name) {
            Ok(source) => title = Some(source.manifest.title),
            Err(err) => problems.push(ModuleProblem {
                text: format!(
                    "version {}, which runs, does not load: {err}",
                    module.running
                ),
                ..Default::default()
            }),
        }
    }
    let versions = module.versions.into_iter().map(|version| {
        let kind = String::from(version.made_by.kind);
        let made_by = (!kind.is_empty()).then(|| ModuleVersionMaker {
            kind,
            session_id: filled(&version.made_by.session),
        });
        ModuleVersion {
            version: version.number,
            ran: !version.not_run,
            applied_at: golang::rfc3339(version.applied_at),
            made_by,
        }
    });
    ModuleListing {
        name: module.name,
        built_in: module.built_in,
        running: module.running,
        stored_bytes: module.stored_bytes,
        changed: module.changed,
        plugin: filled(&module.plugin),
        folder: filled(&module.folder),
        title,
        problems,
        versions: versions.collect(),
    }
}

pub fn parse_module_screen(value: &str) -> Result<(&str, &str), String> {
    let (module, screen) = value.trim().split_once('/').unwrap_or((value.trim(), ""));
    if valid_name(module) && valid_name(screen) {
        return Ok((module, screen));
    }
    Err(format!(
        "a module screen is <module>/<screen>, such as sessions/sessions, not {}",
        quote(value)
    ))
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

    /// Where the module's programs keep their own files, across versions and restarts.
    pub fn module_files_folder(&self, profile: &str, name: &str) -> PathBuf {
        self.modules.store.files_folder(profile, name).into()
    }

    /// The folder that a person edits the module in. Without a name it is the folder of all of the profile's modules.
    pub fn module_folder(&self, profile: &str, name: &str) -> String {
        self.modules.store.folder(profile, name)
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
    pub async fn modules_profile_of(&self, profile: &str) -> Result<String, HandlerError> {
        let caller = Caller {
            profile: profile.into(),
            ..Caller::default()
        };
        self.modules_profile(&caller).await
    }

    pub async fn modules_profile(&self, caller: &Caller) -> Result<String, HandlerError> {
        if !self.on(&MODULES_ENABLED) {
            return Err(MODULES_ENABLED.refusal().into());
        }
        let profile = self.resolve_garden_profile(&caller.session, &caller.profile, "");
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
            "surface" if !self.on(&SURFACES_ENABLED) => Err(SURFACES_ENABLED.refusal().into()),
            "surface" => Then::teach(format!(
                "{}\n{}",
                modules::SURFACE_GUIDE,
                surface::reference()
            )),
            part => Err(refuse(
                codes::NOT_FOUND,
                format!(
                    "the module guide has no part {part}, only luau, programs, types and surface"
                ),
            )
            .into()),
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
            let modules = store.list(fs, &profile)?.into_iter();
            Ok(modules
                .map(|module| module_listing(store, fs, &profile, module))
                .collect())
        });
        let modules = listed.await.map_err(refused_module)?;
        Then::answer(&ModuleListResult { modules })
    }

    async fn module_result(&self, key: &ModuleKey) -> Result<ModuleListing, HandlerError> {
        let key = key.clone();
        let listed = self.modules.on_disk(move |store, fs| {
            let module = store.get(fs, &key.profile, &key.module)?;
            Ok(module_listing(store, fs, &key.profile, module))
        });
        listed.await.map_err(refused_module)
    }

    async fn run_module_show(
        self: Arc<Self>,
        _: CancelCtx,
        caller: Caller,
        a: ModuleShowArgs,
    ) -> Result<Then, HandlerError> {
        let profile = self.named_module(&caller, &a.module).await?;
        let of = profile.clone();
        let read = self.modules.on_disk(move |store, fs| {
            let module = store.get(fs, &of, &a.module)?;
            let runs = module.runs();
            let listing = module_listing(store, fs, &of, module);
            let source = runs.then(|| store.running(fs, &of, &a.module));
            Ok::<_, Error>((listing, source.transpose()?))
        });
        let (module, source) = read.await.map_err(refused_module)?;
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
            let state = self.module_screen_state(&profile, &run);
            let declared = module_screen(screen);
            ModuleScreenShown {
                name: declared.name,
                title: declared.title,
                script: declared.script,
                surface: declared.surface,
                place: declared.place,
                at: declared.at,
                shown: state.shown,
                problems: state.problems,
                warnings: state.warnings,
            }
        });
        shown.screens = screens.collect();
        let data = manifest.data.iter().map(|data| ModuleData {
            name: data.name.clone(),
            saved: data.saved,
            r#in: data.held_in.map(|held_in| held_in.text().into()),
            allow: callers(&data.allow),
        });
        shown.data = data.collect();
        let programs = manifest.programs.iter().map(|program| ModuleProgram {
            name: program.name.clone(),
            run: program.run.clone(),
            always: program.when == Some(When::Always),
            on_call: program.when == Some(When::OnCall),
            when: program.when.map(|when| when.text().into()),
            every: (!program.every.is_zero()).then(|| golang::duration_string(program.every)),
        });
        shown.programs = programs.collect();
        let commands = manifest.commands.iter().map(|command| CommandShown {
            allow: callers(&command.allow),
            args: command.args.as_ref().and_then(|args| raw(&args.declared())),
            effect: command.effect.text(),
            name: command.name.clone(),
            program: filled(&command.program),
            result: command.result.as_ref().and_then(|of| raw(&of.declared())),
            title: filled(&command.title),
        });
        shown.commands = commands.collect();
        Then::answer(&shown)
    }

    async fn run_module_new(
        self: Arc<Self>,
        _: CancelCtx,
        caller: Caller,
        a: ModuleNewArgs,
    ) -> Result<Then, HandlerError> {
        let (key, _turn) = self.module_turn(&caller, &a.module).await?;
        let of = key.clone();
        let made = self.modules.on_disk(move |store, fs| {
            store.create(fs, &of.profile, &of.module, starter_module(&of.module))
        });
        made.await.map_err(refused_module)?;
        let (_, taken) = self.take_module(&key, maker_of(&caller)).await;
        if let Err(err) = &taken {
            self.logf(&format!("new module {}: {err}", a.module));
        }
        let mut made = ModuleResult {
            module: self.module_result(&key).await?,
            opened: None,
        };
        if taken.is_ok() && is_person(&caller) {
            let desktop = self
                .store
                .get_profile(&key.profile)
                .await?
                .current_desktop_id;
            let opened = self.open_module_screen(&key.profile, &desktop, &key.module, "");
            made.opened = Some(opened.await?);
        }
        Then::answer(&made)
    }

    async fn run_module_undo(
        self: Arc<Self>,
        _: CancelCtx,
        caller: Caller,
        a: ModuleUndoArgs,
    ) -> Result<Then, HandlerError> {
        self.undo_module(&caller, &a.module, a.to).await
    }

    async fn run_module_restore(
        self: Arc<Self>,
        _: CancelCtx,
        caller: Caller,
        a: ModuleRestoreArgs,
    ) -> Result<Then, HandlerError> {
        self.undo_module(&caller, &a.module, Some(0)).await
    }

    async fn undo_module(
        self: &Arc<Self>,
        caller: &Caller,
        module: &str,
        to: Option<i64>,
    ) -> Result<Then, HandlerError> {
        let (key, _turn) = self.module_turn(caller, module).await?;
        self.settle_module_in_turn(&key).await;
        let check = self.module_check().await;
        let (of, now) = (key.clone(), self.clock.wall());
        let undo = self
            .modules
            .checking(move |store, fs| store.undo(fs, &of.profile, &of.module, to, &*check, now));
        let (undone, result) = undo.await;
        if undone.ran {
            self.module_version_changed(&key.profile, module).await;
        }
        if undone.problems_changed {
            self.to_profile_clients(&key.profile, &self.module_folder_event(&key));
        }
        result.map_err(refused_module)?;
        self.settle_module_in_turn(&key).await;
        Then::answer(&ModuleUndoResult {
            module: self.module_result(&key).await?,
            ran: undone.ran,
            kept: Some(undone.kept).filter(|kept| *kept > 0),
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
        let removed = self
            .modules
            .on_disk(move |store, fs| store.remove(fs, &of.profile, &of.module));
        removed.await.map_err(refused_module)?;
        self.modules.folders.forget(|other| *other == key).await;
        let profile = &key.profile;
        self.sync_module_programs(profile, &a.module).await;
        self.forget_module_data(profile, &a.module).await;
        let owner = AttachmentOwner {
            kind: "module".into(),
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
        Then::answer(&ModuleRemoveResult { module: a.module })
    }

    pub async fn module_version_changed(self: &Arc<Self>, profile: &str, name: &str) {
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
                self.to_profile_clients(profile, &module_source_event(profile, &source));
                self.reconcile_module_data(profile, &source.manifest).await;
                self.sync_module_programs(profile, name).await;
            }
        }
        self.card_module_changed(name);
        self.send_file_openers().await;
    }

    /// The modules that the client's profile shows, with what is wrong with the folder of each.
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
        let listed = self.modules.on_disk(move |store, fs| store.list(fs, &of));
        match listed.await {
            Ok(listed) => {
                for module in listed.iter().filter(|module| !module.folder.is_empty()) {
                    let key = ModuleKey::new(&profile, &module.name);
                    self.send_while_on(client, &profile, &self.module_folder_event(&key));
                }
            }
            Err(err) => failed(err),
        }
    }

    async fn send_module_sources_to_all(self: &Arc<Self>) {
        for client in self.hub.clients() {
            self.send_module_sources(&client).await;
        }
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
            self.modules.folders.forget(|key| key.module == name).await;
            self.stop_module_programs(|key| key.module == name).await;
        }
        for client in self.hub.clients() {
            let profile = client.selected_profile();
            if profile.is_empty() {
                continue;
            }
            if !is_on {
                self.send_while_on(&client, &profile, &module_removed(&profile, name));
                continue;
            }
            match self.running_module(&profile, name).await {
                Ok(source) => {
                    self.send_while_on(&client, &profile, &module_source_event(&profile, &source));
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
        if is_on {
            self.set_up_modules().await;
        }
    }

    async fn modules_turned(self: &Arc<Self>, on: bool) {
        if !on {
            self.stop_modules().await;
        }
        self.send_module_sources_to_all().await;
        self.every_card_module_changed();
        if on {
            self.set_up_modules().await;
        }
    }

    async fn sync_surface_modules(self: &Arc<Self>, on: bool) {
        self.built_in_module_changed("about").await;
        self.built_in_module_changed("pull-requests").await;
        let of_plugins = self.modules.store.plugin_module_names();
        if self.on(&MODULES_ENABLED) && !of_plugins.is_empty() {
            match on {
                true => {
                    self.send_module_sources_to_all().await;
                    self.set_up_again(&of_plugins).await;
                }
                false => self.drop_plugin_modules(&of_plugins).await,
            }
        }
        self.every_card_module_changed();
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
            let Ok(source) = self.running_module(&profile, name).await else {
                continue;
            };
            self.send_while_on(client, &profile, &module_source_event(&profile, &source));
            self.send_module_data(client, &profile, &source.manifest)
                .await;
            let programs = self.module_programs_event(&profile, &source).await;
            self.send_while_on(client, &profile, &programs);
        }
    }

    async fn drop_plugin_modules(self: &Arc<Self>, names: &[String]) {
        match self.store.list_profiles(true).await {
            Ok(profiles) => {
                for profile in profiles {
                    for name in names {
                        self.sync_module_programs(&profile.id, name).await;
                    }
                }
            }
            Err(err) => self.logf(&format!("list profiles to sync surface modules: {err}")),
        }
        for client in self.hub.clients() {
            let profile = client.selected_profile();
            if profile.is_empty() {
                continue;
            }
            for name in names {
                if self.running_module(&profile, name).await.is_err() {
                    self.send_while_on(&client, &profile, &module_removed(&profile, name));
                }
            }
        }
    }

    pub fn to_profile_clients(&self, profile: &str, message: &impl Serialize) {
        for client in self.hub.clients() {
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

    pub fn needs_on(
        &self,
        tile: &str,
        setting: &attn_foundation::setting::Setting,
    ) -> Result<(), StoreError> {
        if self.on(setting) {
            return Ok(());
        }
        let reason = format!("a {tile} tile needs the setting {} on", setting.key);
        Err(profiles::Error::new(Code::Invalid, reason).into())
    }

    /// What a module's tile was opened for. A file of this machine names no machine, also when it was stored before the
    /// home moved to its machine.
    pub fn located_subject<'a>(&self, subject: &'a str) -> Cow<'a, str> {
        let fields = serde_json::from_str::<BTreeMap<String, Box<RawValue>>>(subject);
        let Ok(mut fields) = fields else {
            return subject.into();
        };
        let text = |name: &str| {
            let value = fields.get(name)?.get();
            serde_json::from_str::<String>(value).ok()
        };
        let here = text(SUBJECT_MACHINE).is_some_and(|machine| self.is_here(&machine));
        if !here || text("path").is_none() {
            return subject.into();
        }
        fields.remove(SUBJECT_MACHINE);
        serde_json::to_string(&fields).map_or(subject.into(), Cow::Owned)
    }

    /// What a module's program gets as the subject of its tile. A program runs at the home, so it gets a copy there of a file on an outpost, which attn makes again only when the file has changed.
    pub async fn subject_for_program(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        profile: &str,
        subject: &str,
    ) -> Result<String, HandlerError> {
        let subject = self.located_subject(subject).into_owned();
        let Ok(mut fields) = serde_json::from_str::<BTreeMap<String, Box<RawValue>>>(&subject)
        else {
            return Ok(subject);
        };
        let text = |name: &str| {
            let value = fields.get(name)?.get();
            serde_json::from_str::<String>(value).ok()
        };
        let (Some(machine), Some(path)) = (text(SUBJECT_MACHINE), text("path")) else {
            return Ok(subject);
        };
        let copied = async {
            let at = self.file_address(profile, file_on(&machine, &path)).await?;
            let copied = self.bring_file(ctx, profile, at, "", |_, _| ()).await;
            copied.map_err(|err| err.to_string())
        };
        let copied = copied.await.map_err(|why| {
            let message = format!("attn could not copy {path} to the home for the program: {why}");
            refuse(codes::NOT_FOUND, message)
        })?;
        fields.remove(SUBJECT_MACHINE);
        fields.insert(
            "path".into(),
            RawValue::from_string(golang::json(&copied)?)?,
        );
        Ok(serde_json::to_string(&fields)?)
    }

    /// The params of a module's tile as the app gets them, when they differ from the stored ones.
    pub fn wire_module_params(&self, params: &str) -> Option<String> {
        let tile = module_tile_of(params)?;
        match self.located_subject(tile.subject.text()) {
            Cow::Borrowed(_) => None,
            Cow::Owned(subject) => module_params(&tile.module, &tile.screen, Some(&subject)).ok(),
        }
    }

    /// The params that a module's tile keeps. A tile opens on a screen that no module has yet, as in Go.
    pub fn module_tile_params(&self, params: &str) -> Result<String, StoreError> {
        self.needs_on("module", &MODULES_ENABLED)?;
        let invalid =
            |reason: String| StoreError::from(profiles::Error::new(Code::Invalid, reason));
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
        let subject = self.located_subject(subject.text());
        let subject = canonical_module_subject(&subject).map_err(invalid)?;
        Ok(module_params(&module, &screen, subject.as_deref())?)
    }
}

pub fn register(f: &mut Features) {
    f.catalog("module guide", Daemon::run_module_guide);
    f.catalog("module ls", Daemon::run_module_ls);
    f.catalog("module show", Daemon::run_module_show);
    f.catalog("module new", Daemon::run_module_new);
    f.catalog("module undo", Daemon::run_module_undo);
    f.catalog("module restore", Daemon::run_module_restore);
    f.catalog("module remove", Daemon::run_module_remove);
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
    f.setting_changed([&SURFACES_ENABLED], |d, _| async move {
        d.sync_surface_modules(d.on(&SURFACES_ENABLED)).await;
        d.restart_surface_programs().await;
        d.surfaces_setting_changed(d.on(&SURFACES_ENABLED)).await;
    });
    f.setting_changed([&BOTS_ENABLED, &CHAT_AGENTS_ENABLED], |d, _| async move {
        d.built_in_module_changed("bots").await;
    });
}
