use std::collections::{BTreeMap, BTreeSet};
use std::path::{Component, Path};
use std::sync::Arc;

use attn_foundation::command::{
    Caller, HandlerError, ModuleForkArgs, ModuleInstallArgs, ModuleNewArgs, ModuleOpenArgs,
    ModuleReloadArgs, ModuleUpdateArgs, Then, refuse,
};
use attn_foundation::config;
use attn_foundation::protocol::cli_text;
use attn_garden::layouttree::{Node, TILE_KIND_MODULE, TileLeaf};
use attn_modules::git_source::{
    REDACTED_SECRET, clone_git_source, git_head, is_git_source, redact_git_source,
};
use attn_modules::modules;
use attn_modules::modules::{
    Copy, Error, Files, MANIFEST_NAME, Origin, Start, codes, part_of_module, read_copy, write_copy,
};
use attn_protocol::{
    ModuleFile, ModuleFolderRead, ModuleFolderReadMessage, ModuleFolderRefusal,
    ModuleFolderWriteMessage, ModuleFolderWritten, ModuleForkResult, ModuleInstallResult,
    ModuleNewResult, ModuleOpenResult, ModuleRefreshMessage, ModuleRefreshResultEvent,
    ProfileErrorCode,
};
use attn_rt::golang::{filepath, quote};
use attn_rt::receive::{Beside, From, PartError, Recovery, Rules, own_view};
use attn_rt::{CancelCtx, files, golang};
use attn_store::Kind;
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use uuid::Uuid;

use crate::module_source::{filled, maker_of};
use crate::prelude::*;
use attnd_base::desktops_files::caller_paths::{caller_destination, caller_file, explain};
use attnd_base::modules::module_source::refused_module;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;
use attnd_state::modules::module_data::ModuleKey;
use attnd_state::modules::module_programs::{AT_HOME, ProgramKey};

const CODE_NOT_FOUND: &str = "not_found";

const CODE_NO_TARGET: &str = "no_target";

const CODE_WRITE_FAILED: &str = "write_failed";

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
            .on_disk(move |store, fs| store.can_create(fs, of.as_str(), &name))
            .await
            .map_err(refused_module)?;
        let to = if a.to.is_empty() { &a.module } else { &a.to };
        let (to, _) = self
            .caller_path(&ctx, &caller, caller_destination("to", to))
            .await?;
        let copy = Copy {
            files: starter_module(&a.module),
            executables: Default::default(),
        };
        let write = ModuleFolderWriteMessage {
            folder: to,
            files: wire_module_files(&copy),
            ..ModuleFolderWriteMessage::default()
        };
        let folder = self.write_caller_module(&ctx, write).await?;
        Then::answer(&ModuleNewResult {
            module: a.module,
            folder,
            files: copy.files.len() as i64,
        })
    }

    async fn run_module_fork(
        self: Arc<Self>,
        ctx: CancelCtx,
        caller: Caller,
        a: ModuleForkArgs,
    ) -> Result<Then, HandlerError> {
        let copy = self.export_running_module(&caller, &a.module).await?;
        let to = if a.to.is_empty() { &a.module } else { &a.to };
        let (to, _) = self
            .caller_path(&ctx, &caller, caller_destination("to", to))
            .await?;
        let write = ModuleFolderWriteMessage {
            folder: to,
            files: wire_module_files(&copy),
            ..ModuleFolderWriteMessage::default()
        };
        let folder = self.write_caller_module(&ctx, write).await?;
        Then::answer(&ModuleForkResult {
            module: a.module,
            folder,
            files: copy.files.len() as i64,
        })
    }

    async fn export_running_module(
        self: &Arc<Self>,
        caller: &Caller,
        module: &str,
    ) -> Result<Copy, HandlerError> {
        let (key, _turn) = self.module_turn(caller, module).await?;
        let exported = self
            .modules
            .on_disk(move |store, fs| store.export_running(fs, &key.profile, &key.module));
        exported.await.map_err(refused_module)
    }

    async fn run_module_install(
        self: Arc<Self>,
        ctx: CancelCtx,
        caller: Caller,
        a: ModuleInstallArgs,
    ) -> Result<Then, HandlerError> {
        self.require_active_home_module()?;
        self.modules_profile(&caller).await?;
        let source = a.source.trim();
        let git_ref = a.ref_.trim();
        let (copy, origin) = if is_git_source(source) {
            self.clone_module_git(&ctx, source, git_ref).await?
        } else {
            if !git_ref.is_empty() {
                return Err(refuse(
                    codes::BAD_VALUE,
                    format!(
                        "Git ref \"{git_ref}\" can be used only with a Git URL, not local folder {source}"
                    ),
                )
                .into());
            }
            let (folder, copy) = self.read_caller_module(&ctx, &caller, source).await?;
            copy.check_not_plugin(&folder).map_err(refused_module)?;
            let machine = self.machine_id_of(&self.origin_host(&ctx));
            (
                copy,
                Origin::Folder {
                    machine,
                    path: folder,
                },
            )
        };
        let name = copy.module_name().map_err(refused_module)?;
        let (key, _turn) = self.module_turn(&caller, &name).await?;
        let result = self
            .commit_module_in_turn(&caller, &key, copy, origin)
            .await?;
        Then::answer(&result)
    }

    async fn run_module_update(
        self: Arc<Self>,
        ctx: CancelCtx,
        caller: Caller,
        a: ModuleUpdateArgs,
    ) -> Result<Then, HandlerError> {
        Then::answer(&self.update_module(&ctx, &caller, &a.module).await?)
    }

    async fn update_module(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        caller: &Caller,
        module_name: &str,
    ) -> Result<ModuleInstallResult, HandlerError> {
        let (key, _turn) = self.module_turn(caller, module_name).await?;
        let of = key.clone();
        let module = self
            .modules
            .on_disk(move |store, fs| store.get(fs, &of.profile, &of.module))
            .await
            .map_err(refused_module)?;
        let (url, git_ref) = if module.running == 0 && module.built_in {
            return Err(refuse(
                codes::WRONG_SOURCE,
                format!("{} is a built-in module and updates with attn", key.module),
            )
            .into());
        } else if module.running == 0 && !module.plugin.is_empty() {
            return Err(refuse(
                codes::WRONG_SOURCE,
                format!(
                    "{} comes from plugin {}. Run attn plugin update {} instead",
                    key.module, module.plugin, module.plugin
                ),
            )
            .into());
        } else {
            match module.running_origin() {
                Some(Origin::Git { url, git_ref, .. }) => (url.clone(), git_ref.clone()),
                Some(Origin::Folder { machine, path }) => {
                    let machine_name = self.module_machine_name(machine).await;
                    return Err(refuse(
                        codes::WRONG_SOURCE,
                        format!(
                            "{} was installed from local folder {machine_name}:{path}. Run {{attn module reload {}}} instead",
                            key.module, key.module
                        ),
                    )
                    .into());
                }
                None => {
                    return Err(refuse(
                        codes::WRONG_SOURCE,
                        format!(
                            "{} has no recorded source. Install it again from a folder or a Git URL with {{attn module install <git-url|folder>}}",
                            key.module
                        ),
                    )
                    .into());
                }
            }
        };
        if url.contains(REDACTED_SECRET) {
            return Err(refuse(
                codes::CLONE_FAILED,
                format!(
                    "{url} was saved without its credentials. Run {{attn module install <git-url>}} with the authenticated URL to update {}",
                    key.module
                ),
            )
            .into());
        }
        let (copy, origin) = self.clone_module_git(ctx, &url, &git_ref).await?;
        let found = copy.module_name().map_err(refused_module)?;
        if found != key.module {
            return Err(refuse(
                codes::BAD_MANIFEST,
                format!(
                    "{url} now declares name \"{found}\" in {MANIFEST_NAME}, not \"{}\"",
                    key.module
                ),
            )
            .into());
        }
        self.commit_module_in_turn(caller, &key, copy, origin).await
    }

    async fn run_module_reload(
        self: Arc<Self>,
        ctx: CancelCtx,
        caller: Caller,
        a: ModuleReloadArgs,
    ) -> Result<Then, HandlerError> {
        Then::answer(&self.reload_module(&ctx, &caller, &a.module).await?)
    }

    async fn reload_module(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        caller: &Caller,
        module_name: &str,
    ) -> Result<ModuleInstallResult, HandlerError> {
        let (key, _turn) = self.module_turn(caller, module_name).await?;
        let of = key.clone();
        let module = self
            .modules
            .on_disk(move |store, fs| store.get(fs, &of.profile, &of.module))
            .await
            .map_err(refused_module)?;
        let (machine, path) = if module.running == 0 && module.built_in {
            return Err(refuse(
                codes::WRONG_SOURCE,
                format!(
                    "{} is a built-in module and updates with attn. To edit a local copy, run {{attn module fork {}}} and install that folder",
                    key.module, key.module
                ),
            )
            .into());
        } else if module.running == 0 && !module.plugin.is_empty() {
            return Err(refuse(
                codes::WRONG_SOURCE,
                format!(
                    "{} comes from plugin {}. Run attn plugin reload {} to reload the plugin, or {{attn module fork {}}} to edit a profile copy",
                    key.module, module.plugin, module.plugin, key.module
                ),
            )
            .into());
        } else {
            match module.running_origin() {
                Some(Origin::Folder { machine, path }) => (machine.clone(), path.clone()),
                Some(Origin::Git { url, .. }) => {
                    return Err(refuse(
                        codes::WRONG_SOURCE,
                        format!(
                            "{} was installed from Git ({url}). Run {{attn module update {}}} instead",
                            key.module, key.module
                        ),
                    )
                    .into());
                }
                None => {
                    return Err(refuse(
                        codes::WRONG_SOURCE,
                        format!(
                            "{} has no recorded source. Install it again from a folder or a Git URL with {{attn module install <git-url|folder>}}",
                            key.module
                        ),
                    )
                    .into());
                }
            }
        };
        let machine_name = self.module_machine_name(&machine).await;
        let host = (!self.is_here(&machine)).then(|| machine.clone());
        let read = ModuleFolderReadMessage {
            folder: path.clone(),
            host: host.clone(),
            ..ModuleFolderReadMessage::default()
        };
        let answer: ModuleFolderRead = match self.call(ctx, read).await {
            Ok(answer) => answer,
            Err(err) => {
                if host.is_some() && (self.outpost_unreachable(&err) || !self.bridge_answered(&err))
                {
                    return Err(refuse(
                        codes::OFFLINE,
                        format!(
                            "source machine {machine_name} is offline. Bring {machine_name} online and try again, or install a copy from another machine with {{attn module install <folder>}}"
                        ),
                    )
                    .into());
                }
                return Err(self
                    .tile_document_error(host.as_deref().unwrap_or_default(), &err)
                    .await
                    .into());
            }
        };
        if let Some(refused) = answer.refused {
            if refused.code == codes::NOT_FOUND {
                return Err(refuse(
                    codes::NOT_FOUND,
                    format!(
                        "source folder {machine_name}:{path} was not found. If you moved it, run {{attn module install <new-path>}}; to recreate it from the running version, run {{attn module fork {}}}",
                        key.module
                    ),
                )
                .into());
            }
            return Err(refuse(&refused.code, refused.message).into());
        }
        let copy = module_copy(answer.files).map_err(refused_module)?;
        let label = format!("{machine_name}:{path}");
        copy.check_not_plugin(&label).map_err(refused_module)?;
        let found = copy.module_name().map_err(refused_module)?;
        if found != key.module {
            return Err(refuse(
                codes::BAD_MANIFEST,
                format!(
                    "{label} declares name \"{found}\" in {MANIFEST_NAME}, not \"{}\". Put name = \"{}\" back, or install it as {found} with {{attn module install <folder>}}",
                    key.module, key.module
                ),
            )
            .into());
        }
        let origin = Origin::Folder { machine, path };
        self.commit_module_in_turn(caller, &key, copy, origin).await
    }

    async fn handle_module_refresh(self: Arc<Self>, from: From<Daemon>, msg: ModuleRefreshMessage) {
        let person = Caller {
            profile: from.profile,
            ..Caller::default()
        };
        let ctx = self.life.ctx();
        let result = match msg.action.as_str() {
            "reload" => self.reload_module(ctx, &person, &msg.module).await,
            "update" => self.update_module(ctx, &person, &msg.module).await,
            other => Err(refuse(
                codes::BAD_VALUE,
                format!(
                    "unknown module refresh action {other:?}; expected \"reload\" or \"update\""
                ),
            )
            .into()),
        };
        let mut event = ModuleRefreshResultEvent {
            request_id: msg.request_id,
            success: result.is_ok(),
            ..Default::default()
        };
        match result {
            Ok(installed) => {
                event.version = Some(installed.version);
                event.changed = Some(installed.ran);
            }
            Err(err) => {
                event.error = Some(cli_text(&err.to_string()).into_owned());
            }
        }
        self.send_to_client(&from.client, &event);
    }

    async fn clone_module_git(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        url: &str,
        git_ref: &str,
    ) -> Result<(Copy, Origin), HandlerError> {
        let scratch = filepath::join(&[
            &files::temp_dir().to_string_lossy(),
            &format!("attn-module-git-{}", Uuid::new_v4()),
        ]);
        let checkout = filepath::join(&[&scratch, "checkout"]);
        let make = scratch.clone();
        files::run(move |fs| fs.create_dir_all(&make, 0o700))
            .await
            .map_err(|err| {
                refuse(
                    codes::CLONE_FAILED,
                    format!("create module clone directory: {err}"),
                )
            })?;
        let env = self.plugin_command_env(&[]).await;
        let cloner = self.git_source_cloner();
        let ref_arg = (!git_ref.is_empty()).then_some(git_ref);
        let outcome = async {
            clone_git_source(
                ctx,
                url,
                &checkout,
                ref_arg,
                Some(&env),
                &cloner,
                "clone module repository",
            )
            .await
            .map_err(|err| HandlerError::from(refuse(codes::CLONE_FAILED, err)))?;
            let commit = git_head(ctx, &checkout, Some(&env), "read cloned module commit")
                .await
                .map_err(|err| HandlerError::from(refuse(codes::CLONE_FAILED, err)))?;
            let read_dir = checkout.clone();
            let copy = files::run(move |fs| read_copy(fs, &read_dir))
                .await
                .map_err(refused_module)?;
            let redacted = redact_git_source(url);
            copy.check_not_plugin(&redacted).map_err(refused_module)?;
            Ok::<_, HandlerError>((
                copy,
                Origin::Git {
                    url: redacted,
                    git_ref: git_ref.to_owned(),
                    commit,
                },
            ))
        }
        .await;
        let cleanup = scratch.clone();
        let _ = files::run(move |fs| fs.remove_dir_all(&cleanup)).await;
        outcome
    }

    async fn commit_module_in_turn(
        self: &Arc<Self>,
        caller: &Caller,
        key: &ModuleKey,
        copy: Copy,
        origin: Origin,
    ) -> Result<ModuleInstallResult, HandlerError> {
        let before = self.programs_before(key).await;
        let (of, by, now) = (key.clone(), maker_of(caller), self.clock.wall());
        let check = self.module_check().await;
        let committed = self
            .modules
            .checking(move |store, fs| {
                store.commit(fs, &of.profile, &of.module, &copy, origin, by, &*check, now)
            })
            .await
            .map_err(refused_module)?;
        let started = match committed.ran {
            true => self.module_version_changed(key, &before).await,
            false => Vec::new(),
        };
        let waiting = self.waiting_programs(key).await?;
        let has_tile_screen = self
            .running_module(&key.profile, &key.module)
            .await
            .is_ok_and(|source| {
                source
                    .manifest
                    .screens
                    .iter()
                    .any(|screen| screen.opens_in_a_tile() && screen.opens.is_empty())
            });
        let source = self.wire_origin(&committed.origin).await;
        let previous_source = match committed.previous_running {
            None => None,
            Some(previous) => {
                self.wire_source_origin(
                    previous,
                    committed.module.built_in,
                    &committed.module.plugin,
                    committed.previous_origin.as_ref(),
                )
                .await
            }
        };
        Ok(ModuleInstallResult {
            module: key.module.clone(),
            version: committed.version,
            made: committed.made,
            ran: committed.ran,
            source,
            previous_source,
            has_tile_screen: has_tile_screen.then_some(true),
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
        let waiting =
            waiting.filter(|program| program.state != attn_protocol::ModuleProgramStatus::Started);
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
        let copy = module_copy(answer.files).map_err(refused_module)?;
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
            Ok(copy) => answer.files = wire_module_files(&copy),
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
        let at = folder.clone();
        let mut answer = ModuleFolderWritten {
            folder,
            ..ModuleFolderWritten::default()
        };
        let copy = module_copy(msg.files)?;
        let written = files::outside(move |fs| write_copy(fs, &at, &copy));
        if let Err(err) = written.await {
            answer.refused = Some(wire_module_refusal(err)?);
        }
        Ok(answer)
    }

    async fn run_module_open(
        self: Arc<Self>,
        ctx: CancelCtx,
        caller: Caller,
        a: ModuleOpenArgs,
    ) -> Result<Then, HandlerError> {
        let id = self.modules_profile(&caller).await?;
        let profile = self.store.get_profile(id.as_str()).await?;
        let mut desktop = profile.current_desktop_id.clone();
        if !a.desktop.is_empty() {
            desktop = match self.desktop_named(&profile, &a.desktop).await {
                Ok(desktop) => desktop.id,
                Err(err) if err.is(Kind::Profile(ProfileErrorCode::NotFound)) => {
                    return Err(refuse(CODE_NOT_FOUND, err.to_string()).into());
                }
                Err(err) => return Err(err.into()),
            };
        }
        let has_subject = !a.subject.trim().is_empty();
        let screen = self
            .tile_screen(id.as_str(), &a.module, &a.screen, has_subject)
            .await?;
        let subject = if has_subject {
            let Some(declared) = &screen.subject else {
                let message = format!("{}/{} takes no subject.", a.module, screen.name);
                return Err(refuse(codes::BAD_VALUE, message).into());
            };
            let trimmed = a.subject.trim();
            let parsed = if matches!(
                declared.kind,
                modules::TypeKind::File | modules::TypeKind::Folder
            ) && !trimmed.starts_with('{')
                && !trimmed.starts_with('"')
            {
                attn_markdown::json::Value::String(a.subject.clone())
            } else {
                modules::decode_value(a.subject.as_bytes()).map_err(|_| {
                    HandlerError::from(refuse(
                        codes::BAD_VALUE,
                        format!("subject is not valid JSON: {}", a.subject),
                    ))
                })?
            };
            let resolved = self
                .resolve_handed_value(&ctx, &caller, id.as_str(), declared, "subject", parsed)
                .await?;
            declared
                .check("subject", &resolved)
                .map_err(refused_module)?;
            Some(golang::compact_json_unescaped(&resolved.to_string()))
        } else {
            None
        };
        let opened = self.open_module_screen(
            id.as_str(),
            &desktop,
            &a.module,
            &screen.name,
            subject.as_deref(),
        );
        Then::answer(&opened.await?)
    }

    /// Shows a module's screen in a tile of the desktop, with an optional canonical JSON subject.
    pub async fn open_module_screen(
        self: &Arc<Self>,
        profile: &str,
        desktop: &str,
        module: &str,
        screen: &str,
        subject: Option<&str>,
    ) -> Result<ModuleOpenResult, HandlerError> {
        let (of, on) = (golang::json(&module)?, golang::json(&screen)?);
        let raw_params = match subject {
            Some(subject) => format!(r#"{{"module":{of},"screen":{on},"subject":{subject}}}"#),
            None => format!(r#"{{"module":{of},"screen":{on}}}"#),
        };
        let tile_params = self.module_tile_params(&raw_params)?;
        let tile_id = match subject {
            Some(_) => {
                let hash = attn_documents::notebook::hash(tile_params.as_bytes());
                format!("tile-module-{}", &hash[..16])
            }
            None => format!("tile-module-{module}-{screen}"),
        };
        let tile = Node {
            kind: "tile".into(),
            tile_id,
            tile_kind: TILE_KIND_MODULE.into(),
            tile_params: tile_params.clone(),
            ..Node::default()
        };
        let expected_params = tile_params;
        let shows = move |leaf: &TileLeaf| {
            leaf.tile_kind == TILE_KIND_MODULE && leaf.tile_params == expected_params
        };
        let (tile_id, added) = self.show_tile(profile, desktop, tile, shows).await?;
        Ok(ModuleOpenResult {
            screen: format!("{module}/{screen}"),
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
        has_subject: bool,
    ) -> Result<modules::Screen, HandlerError> {
        let source = self.running_module(profile, module).await?;
        let in_tiles: Vec<&modules::Screen> = source
            .manifest
            .screens
            .iter()
            .filter(|screen| screen.opens_in_a_tile())
            .collect();
        let (bare, of_files): (Vec<_>, Vec<_>) = in_tiles
            .iter()
            .copied()
            .partition(|screen| screen.opens.is_empty());
        let opens: Vec<&str> = bare.iter().map(|screen| screen.name.as_str()).collect();
        if !has_subject {
            let of_a_file = match screen {
                "" if opens.is_empty() => of_files.first().copied(),
                _ => of_files.iter().copied().find(|of| of.name == screen),
            };
            if let Some(of) = of_a_file {
                let of = &of.name;
                let message = format!(
                    "{module}/{of} needs a file. Run {{attn open}} <file>, or pass {{subject}} <file>."
                );
                return Err(refuse(codes::NOT_ALLOWED, message).into());
            }
        }
        if !screen.is_empty() {
            let candidates = if has_subject { &in_tiles } else { &bare };
            if let Some(found) = candidates.iter().copied().find(|s| s.name == screen) {
                return Ok(found.clone());
            }
            self.module_screen_named(profile, &format!("{module}/{screen}"))
                .await?;
            let others: Vec<&str> = candidates.iter().map(|s| s.name.as_str()).collect();
            let others = match others.is_empty() {
                true => "none".into(),
                false => others.join(", "),
            };
            let message = format!(
                "{module}/{screen} does not open in a tile; the screens of {module} that do: {others}"
            );
            return Err(refuse(codes::NOT_ALLOWED, message).into());
        }
        let none = |message: String| Err(refuse(CODE_NO_TARGET, message).into());
        let candidates = if has_subject { &in_tiles } else { &bare };
        let names: Vec<&str> = candidates.iter().map(|s| s.name.as_str()).collect();
        match candidates[..] {
            [] => none(format!("no screen of {module} opens in a tile")),
            [found] => Ok(found.clone()),
            _ => none(format!(
                "{module} has several screens that open in a tile: {}",
                names.join(", ")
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
    f.catalog_legacy("module new", Daemon::run_module_new);
    f.catalog_legacy("module fork", Daemon::run_module_fork);
    f.catalog_legacy("module install", Daemon::run_module_install);
    f.catalog_legacy("module update", Daemon::run_module_update);
    f.catalog_legacy("module reload", Daemon::run_module_reload);
    f.catalog_legacy("module open", Daemon::run_module_open);
    f.commands.app(
        Daemon::handle_module_refresh,
        Beside,
        own_view(),
        Recovery::Served,
        Rules::default(),
    );
    f.commands.machine(true, Daemon::read_module_folder);
    f.commands.machine(false, Daemon::write_module_folder);
}
