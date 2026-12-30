use std::collections::{BTreeMap, BTreeSet};
use std::path::{Component, Path};
use std::sync::Arc;

use attn_foundation::command::{
    Caller, HandlerError, ModuleNewArgs, ModuleOpenArgs, ModulePullArgs, ModulePushArgs, Then,
    refuse,
};
use attn_foundation::config;
use attn_garden::layouttree::{Node, TILE_KIND_MODULE, TileLeaf};
use attn_garden::profiles::Code;
use attn_modules::modules;
use attn_modules::modules::{
    Copy, Error, Files, MANIFEST_NAME, Pulled, Start, codes, part_of_module, read_copy,
    record_pull, write_copy,
};
use attn_protocol::{
    ModuleFile, ModuleFolderRead, ModuleFolderReadMessage, ModuleFolderRefusal,
    ModuleFolderWriteMessage, ModuleFolderWritten, ModuleNewResult, ModuleOpenResult,
    ModulePullResult, ModulePulled, ModulePushResult,
};
use attn_rt::golang::{filepath, quote};
use attn_rt::receive::PartError;
use attn_rt::{CancelCtx, files, gojson, golang};
use attn_store::Kind;
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;

use crate::module_programs::STARTED;
use crate::module_source::{filled, maker_of};
use crate::prelude::*;
use attnd_base::desktops_files::caller_paths::{caller_destination, caller_file, explain};
use attnd_base::modules::module_source::{ModuleTile, refused_module};
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;
use attnd_state::modules::module_data::ModuleKey;
use attnd_state::modules::module_programs::{AT_HOME, ProgramKey};

const CODE_NOT_FOUND: &str = "not_found";

const CODE_NO_TARGET: &str = "no_target";

const CODE_WRITE_FAILED: &str = "write_failed";

fn on_the_wire(pulled: Pulled) -> ModulePulled {
    ModulePulled {
        hash: pulled.hash,
        module: pulled.module,
    }
}

fn off_the_wire(pulled: ModulePulled) -> Pulled {
    Pulled {
        hash: pulled.hash,
        module: pulled.module,
    }
}

fn wire_module_files(copy: &Copy) -> Vec<ModuleFile> {
    let files = copy.files.iter();
    files
        .map(|(path, content)| ModuleFile {
            path: path.clone(),
            content: BASE64.encode(content),
            executable: copy.executables.contains(path),
        })
        .collect()
}

/// Whether the path stays in the folder it is relative to.
fn is_local(path: &str) -> bool {
    let mut depth = 0_usize;
    for part in Path::new(path).components() {
        match part {
            Component::Normal(_) => depth += 1,
            Component::CurDir => {}
            Component::ParentDir if depth > 0 => depth -= 1,
            _ => return false,
        }
    }
    !path.is_empty()
}

/// Reads files another machine sent. A path outside the folder, or one that is no part of a module, is refused before
/// anything writes there.
fn module_copy(files: Vec<ModuleFile>) -> Result<Copy, Error> {
    let mut copy = Copy::default();
    for ModuleFile {
        path,
        content,
        executable,
    } in files
    {
        if !is_local(&path) || !part_of_module(&path) {
            return Err(Error::Refused(modules::Refusal {
                code: codes::BAD_FOLDER,
                message: format!("{path} is no part of a module's folder"),
                problems: Vec::new(),
            }));
        }
        let content = golang::decode_base64(&content).map_err(Error::Other)?;
        if executable {
            copy.executables.insert(path.clone());
        }
        copy.files.insert(path, content);
    }
    Ok(copy)
}

fn wire_module_refusal(err: Error) -> Result<ModuleFolderRefusal, PartError> {
    match err.refusal() {
        Some(refusal) => Ok(ModuleFolderRefusal {
            code: refusal.code.into(),
            message: refusal.message.clone(),
        }),
        None => Err(err.into()),
    }
}

fn caller_folder_path(path: &str) -> String {
    let home = config::user_home_dir().unwrap_or_default();
    let rest = path.trim().strip_prefix('~');
    let rest = rest.filter(|rest| rest.is_empty() || rest.starts_with('/'));
    match rest {
        Some(rest) if !home.is_empty() => filepath::join(&[&home, rest]),
        _ => filepath::clean(path),
    }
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

#[derive(Default)]
pub struct ProgramsBefore {
    declared: BTreeSet<String>,
    started: BTreeMap<String, Start>,
}

#[methods]
impl Daemon {
    async fn run_module_new(
        self: Arc<Self>,
        ctx: CancelCtx,
        caller: Caller,
        a: ModuleNewArgs,
    ) -> Result<Then, HandlerError> {
        self.require_active_home_module()?;
        let profile = self.modules_profile(&caller).await?;
        let (of, name) = (profile, a.module.clone());
        self.modules
            .on_disk(move |store, fs| store.can_create(fs, &of, &name))
            .await
            .map_err(refused_module)?;
        let to = if a.to.is_empty() { &a.module } else { &a.to };
        let (to, _) = self
            .caller_path(&ctx, &caller, caller_destination("to", to))
            .await?;
        let copy = Copy {
            files: starter_module(&a.module),
            executables: Default::default(),
            pulled: None,
        };
        let write = ModuleFolderWriteMessage {
            folder: to,
            files: Some(wire_module_files(&copy)),
            pulled: None,
            ..ModuleFolderWriteMessage::default()
        };
        let folder = self.write_caller_module(&ctx, write).await?;
        Then::answer(&ModuleNewResult {
            module: a.module,
            folder,
            files: copy.files.len() as i64,
        })
    }

    async fn run_module_pull(
        self: Arc<Self>,
        ctx: CancelCtx,
        caller: Caller,
        a: ModulePullArgs,
    ) -> Result<Then, HandlerError> {
        let copy = self.pull_module(&caller, &a.module).await?;
        let to = if a.to.is_empty() { &a.module } else { &a.to };
        let to = self.caller_path(&ctx, &caller, caller_destination("to", to));
        let (to, _) = to.await?;
        let write = ModuleFolderWriteMessage {
            folder: to,
            files: Some(wire_module_files(&copy)),
            pulled: copy.pulled.clone().map(on_the_wire),
            ..ModuleFolderWriteMessage::default()
        };
        let folder = self.write_caller_module(&ctx, write).await?;
        Then::answer(&ModulePullResult {
            module: a.module,
            folder,
            files: copy.files.len() as i64,
        })
    }

    async fn pull_module(
        self: &Arc<Self>,
        caller: &Caller,
        module: &str,
    ) -> Result<Copy, HandlerError> {
        let (key, _turn) = self.module_turn(caller, module).await?;
        let pulled = self
            .modules
            .on_disk(move |store, fs| store.pull(fs, &key.profile, &key.module));
        pulled.await.map_err(refused_module)
    }

    async fn run_module_push(
        self: Arc<Self>,
        ctx: CancelCtx,
        caller: Caller,
        a: ModulePushArgs,
    ) -> Result<Then, HandlerError> {
        self.modules_profile(&caller).await?;
        let read = self.read_caller_module(&ctx, &caller, &a.folder);
        let (folder, copy) = read.await?;
        let name = copy.module_name().map_err(refused_module)?;
        let record = copy.pulled.is_some().then(|| copy.record(&name));
        let result = self.push_module(&caller, &name, copy).await?;
        if let Some(pulled) = record {
            let record = ModuleFolderWriteMessage {
                folder: folder.clone(),
                pulled: Some(on_the_wire(pulled)),
                ..ModuleFolderWriteMessage::default()
            };
            if let Err(err) = self.write_caller_module(&ctx, record).await {
                let version = result.version;
                let message = format!(
                    "{name} runs the pushed files as version {version}, but attn could not record the push in {folder}: {err}"
                );
                return Err(refuse(CODE_WRITE_FAILED, message).into());
            }
        }
        Then::answer(&result)
    }

    async fn push_module(
        self: &Arc<Self>,
        caller: &Caller,
        name: &str,
        copy: Copy,
    ) -> Result<ModulePushResult, HandlerError> {
        let (key, _turn) = self.module_turn(caller, name).await?;
        let before = self.programs_before(&key).await;
        let (of, by, now) = (key.clone(), maker_of(caller), self.clock.wall());
        let check = self.module_check().await;
        let push = self.modules.checking(move |store, fs| {
            store.push(fs, &of.profile, &of.module, &copy, by, &*check, now)
        });
        let pushed = push.await.map_err(refused_module)?;
        let started = match pushed.ran {
            true => self.module_version_changed(&key, &before).await,
            false => Vec::new(),
        };
        let waiting = self.waiting_programs(&key).await?;
        Ok(ModulePushResult {
            module: name.into(),
            version: pushed.module.running,
            made: pushed.made,
            ran: pushed.ran,
            started,
            waiting,
        })
    }

    /// The programs of the version that runs before a change, none when none runs.
    pub(super) async fn programs_before(&self, key: &ModuleKey) -> ProgramsBefore {
        let Ok(source) = self.running_module(&key.profile, &key.module).await else {
            return ProgramsBefore::default();
        };
        let mut started = self.program_starts(&key.profile, &key.module).await;
        started.retain(|name, start| {
            let program = source.manifest.program_named(name);
            program.is_some_and(|program| source.keeps(program, start))
        });
        let programs = source.manifest.programs.into_iter();
        ProgramsBefore {
            declared: programs.map(|program| program.name).collect(),
            started,
        }
    }

    /// Records a start on the running version for each program that is new in it, and for each started one that it
    /// changed, whose process it ends. The next sync starts them. Those of a version that a plugin ships wait for a start.
    pub(super) async fn carry_starts(
        &self,
        key: &ModuleKey,
        before: &ProgramsBefore,
    ) -> Vec<String> {
        let mut carried = Vec::new();
        let Ok(source) = self.running_module(&key.profile, &key.module).await else {
            return carried;
        };
        if source.version == 0 {
            return carried;
        }
        for program in &source.manifest.programs {
            let name = &program.name;
            let is_new = !before.declared.contains(name);
            let started = before.started.get(name);
            let is_changed = started.is_some_and(|start| !source.keeps(program, start));
            if !is_new && !is_changed {
                continue;
            }
            let of = ProgramKey::on(&key.profile, &key.module, name, AT_HOME);
            self.stop_program(&of).await;
            let start = Some(source.start_of(program));
            match self.set_program_start(key, name, start).await {
                Ok(()) => carried.push(name.clone()),
                Err(err) => self.logf(&format!(
                    "module {} program {name}: recording its start: {err}",
                    key.module
                )),
            }
        }
        carried
    }

    async fn waiting_programs(&self, key: &ModuleKey) -> Result<Vec<String>, HandlerError> {
        let source = self.running_module(&key.profile, &key.module).await;
        let source = source?;
        let listed = self.module_programs_event(&key.profile, &source).await;
        let waiting = listed.programs.into_iter();
        let waiting = waiting.filter(|program| program.state != STARTED);
        Ok(waiting.map(|program| program.program).collect())
    }

    async fn read_caller_module(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        caller: &Caller,
        value: &str,
    ) -> Result<(String, Copy), HandlerError> {
        let path = self.caller_path(ctx, caller, caller_file("folder", value));
        let (folder, absent) = path.await?;
        let host = self.origin_host(ctx);
        let read = ModuleFolderReadMessage {
            folder,
            host: filled(&host),
            ..ModuleFolderReadMessage::default()
        };
        let answer: ModuleFolderRead = match self.call(ctx, read).await {
            Ok(answer) => answer,
            Err(err) => return Err(self.tile_document_error(&host, &err).await.into()),
        };
        if let Some(refused) = answer.refused {
            let refused = Err(refuse(&refused.code, refused.message).into());
            return explain(&absent, refused);
        }
        let mut copy = module_copy(answer.files).map_err(refused_module)?;
        copy.pulled = answer.pulled.map(off_the_wire);
        Ok((answer.folder, copy))
    }

    async fn write_caller_module(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        mut write: ModuleFolderWriteMessage,
    ) -> Result<String, HandlerError> {
        let (host, folder) = (self.origin_host(ctx), write.folder.clone());
        write.host = filled(&host);
        let written: ModuleFolderWritten = match self.call(ctx, write).await {
            Ok(written) => written,
            Err(err) => {
                let why = self.tile_document_error(&host, &err).await;
                let message = format!("write {folder}: {why}");
                return Err(refuse(CODE_WRITE_FAILED, message).into());
            }
        };
        match written.refused {
            Some(refused) => Err(refuse(&refused.code, refused.message).into()),
            None => Ok(written.folder),
        }
    }

    async fn read_module_folder(
        self: Arc<Self>,
        _: CancelCtx,
        msg: ModuleFolderReadMessage,
    ) -> Result<ModuleFolderRead, PartError> {
        let folder = caller_folder_path(&msg.folder);
        let at = folder.clone();
        let mut answer = ModuleFolderRead {
            folder,
            ..ModuleFolderRead::default()
        };
        match files::outside(move |fs| read_copy(fs, &at)).await {
            Ok(copy) => {
                answer.files = wire_module_files(&copy);
                answer.pulled = copy.pulled.map(on_the_wire);
            }
            Err(err) => answer.refused = Some(wire_module_refusal(err)?),
        }
        Ok(answer)
    }

    async fn write_module_folder(
        self: Arc<Self>,
        _: CancelCtx,
        msg: ModuleFolderWriteMessage,
    ) -> Result<ModuleFolderWritten, PartError> {
        let folder = caller_folder_path(&msg.folder);
        let (at, pulled) = (folder.clone(), msg.pulled.map(off_the_wire));
        let mut answer = ModuleFolderWritten {
            folder,
            ..ModuleFolderWritten::default()
        };
        let sent = msg.files.unwrap_or_default();
        if sent.is_empty() {
            if let Some(pulled) = pulled {
                files::outside(move |fs| record_pull(fs, &at, &pulled)).await?;
            }
            return Ok(answer);
        }
        let copy = module_copy(sent)?;
        let written = files::outside(move |fs| write_copy(fs, &at, &copy, pulled.as_ref()));
        if let Err(err) = written.await {
            answer.refused = Some(wire_module_refusal(err)?);
        }
        Ok(answer)
    }

    async fn run_module_open(
        self: Arc<Self>,
        _: CancelCtx,
        caller: Caller,
        a: ModuleOpenArgs,
    ) -> Result<Then, HandlerError> {
        let id = self.modules_profile(&caller).await?;
        let profile = self.store.get_profile(&id).await?;
        let mut desktop = profile.current_desktop_id.clone();
        if !a.desktop.is_empty() {
            desktop = match self.desktop_named(&profile, &a.desktop).await {
                Ok(desktop) => desktop.id,
                Err(err) if err.is(Kind::Profile(Code::NotFound)) => {
                    return Err(refuse(CODE_NOT_FOUND, err.to_string()).into());
                }
                Err(err) => return Err(err.into()),
            };
        }
        let opened = self.open_module_screen(&id, &desktop, &a.module, &a.screen);
        Then::answer(&opened.await?)
    }

    /// Shows a module's screen in a tile of the desktop, screen being the one that opens in a tile when it is empty.
    pub async fn open_module_screen(
        self: &Arc<Self>,
        profile: &str,
        desktop: &str,
        module: &str,
        screen: &str,
    ) -> Result<ModuleOpenResult, HandlerError> {
        let named = self.tile_screen(profile, module, screen).await?;
        let (of, on) = (golang::json(&module)?, golang::json(&named)?);
        let tile = Node {
            kind: "tile".into(),
            tile_id: format!("tile-module-{module}-{named}"),
            tile_kind: TILE_KIND_MODULE.into(),
            tile_params: format!(r#"{{"module":{of},"screen":{on}}}"#),
            ..Node::default()
        };
        let (module_shown, screen_shown) = (module.to_owned(), named.clone());
        let shows = move |leaf: &TileLeaf| {
            let shown = gojson::read::<Option<ModuleTile>>(leaf.tile_params.as_bytes());
            leaf.tile_kind == TILE_KIND_MODULE
                && shown.map(Option::unwrap_or_default).is_some_and(|shown| {
                    shown.module == module_shown
                        && shown.screen == screen_shown
                        && !shown.subject.is_present()
                })
        };
        let (tile_id, added) = self.show_tile(profile, desktop, tile, shows).await?;
        Ok(ModuleOpenResult {
            screen: format!("{module}/{named}"),
            desktop_id: desktop.into(),
            tile_id,
            added,
        })
    }

    /// The module's screen of that name, or its one screen that opens in a tile.
    async fn tile_screen(
        &self,
        profile: &str,
        module: &str,
        screen: &str,
    ) -> Result<String, HandlerError> {
        let source = self.running_module(profile, module).await;
        let source = source?;
        let in_tiles = (source.manifest.screens.iter()).filter(|screen| screen.opens_in_a_tile());
        let (bare, of_files): (Vec<_>, Vec<_>) =
            in_tiles.partition(|screen| screen.opens.is_empty());
        let opens: Vec<&str> = bare.iter().map(|screen| screen.name.as_str()).collect();
        let of_a_file = match screen {
            "" if opens.is_empty() => of_files.first(),
            _ => of_files.iter().find(|of| of.name == screen),
        };
        if let Some(of) = of_a_file {
            let of = &of.name;
            let message = format!("{module}/{of} needs a file. Run {{attn open}} <file> instead");
            return Err(refuse(codes::NOT_ALLOWED, message).into());
        }
        if !screen.is_empty() {
            if opens.contains(&screen) {
                return Ok(screen.into());
            }
            self.module_screen_named(profile, &format!("{module}/{screen}"))
                .await?;
            let others = match opens.is_empty() {
                true => "none".into(),
                false => opens.join(", "),
            };
            let message = format!(
                "{module}/{screen} does not open in a tile; the screens of {module} that do: {others}"
            );
            return Err(refuse(codes::NOT_ALLOWED, message).into());
        }
        let none = |message: String| Err(refuse(CODE_NO_TARGET, message).into());
        match opens[..] {
            [] => none(format!("no screen of {module} opens in a tile")),
            [screen] => Ok(screen.into()),
            _ => none(format!(
                "{module} has several screens that open in a tile: {}",
                opens.join(", ")
            )),
        }
    }

    /// The screen that a text names as <module>/<screen>, of the version of the module that runs.
    pub async fn module_screen_named(
        &self,
        profile: &str,
        target: &str,
    ) -> Result<modules::Screen, HandlerError> {
        let (module, name) = target.split_once('/').unwrap_or((target, ""));
        let mut screens = self.running_module(profile, module).await?.manifest.screens;
        if let Some(at) = screens.iter().position(|screen| screen.name == name) {
            return Ok(screens.swap_remove(at));
        }
        let names: Vec<&str> = screens.iter().map(|screen| screen.name.as_str()).collect();
        let names = match names.is_empty() {
            true => "none".into(),
            false => names.join(", "),
        };
        let message = format!("module {module} has no screen {name}; its screens: {names}");
        Err(refuse(CODE_NOT_FOUND, message).into())
    }
}

pub fn register(f: &mut Features) {
    f.catalog("module new", Daemon::run_module_new);
    f.catalog("module pull", Daemon::run_module_pull);
    f.catalog("module push", Daemon::run_module_push);
    f.catalog("module open", Daemon::run_module_open);
    f.commands.machine(true, Daemon::read_module_folder);
    f.commands.machine(false, Daemon::write_module_folder);
}
