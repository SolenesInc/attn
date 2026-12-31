//! The files that a seed holds in the folder of its own in the Notebook.

use std::collections::HashSet;
use std::ffi::OsStr;
use std::io::{Error as IoError, ErrorKind};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::sync::Arc;

use attn_documents::notebook::seed_files_dir;
use attn_foundation::command::{
    CODE_DETACH_NEEDS_TO, CODE_NO_DOCUMENT, CODE_REFERENCE_NEEDS_PATH,
    CODE_TRANSFER_NEEDS_LOCAL_PATH, CODE_TRANSFER_NEEDS_MANAGED_PATH, CODE_TRANSFER_NEEDS_MODE,
    CODE_TRANSFER_WITH_NOTE, CODE_TWO_DOCUMENTS, Caller, SeedAttachArgs, SeedDetachArgs, Then,
    refuse as refuse_command,
};
use attn_foundation::who::Actor;
use attn_garden::garden::events::{CausePayload, FILE_CHANGED};
use attn_garden::garden::{
    LinkedDocument, Seed, current_linked_documents, validate_id, validate_linked_document,
};
use attn_git::git::Operation;
use attn_git::git_executor::{GitTask, GitTaskKind};
use attn_protocol::go_values::{NOTE_KIND_ATTACH, NOTE_KIND_DETACH};
use attn_protocol::{
    ProfileID, ProfileRef, SeedFile, SeedFileTransferHereMessage, SeedFileTransferMessage,
    SeedFileTransferResult, SeedLinkedDocument, SeedNoteMessage, SessionID,
};
use attn_rt::files::Fs;
use attn_rt::golang::text::PathError;
use attn_rt::golang::url::{path_escape, path_escape_bytes};
use attn_rt::golang::{filepath, quote};
use attn_rt::{BoxFuture, CancelCtx, files, golang};
use serde::{Deserialize, Serialize};

use crate::commands::Answer;
use crate::error::failure;
use crate::notes::linked_document;
use crate::prelude::*;
use attnd_base::desktops_files::caller_paths::{caller_destination, caller_file, explain};
use attnd_base::garden::commands::some_text;
use attnd_base::garden::error::{Error, Result};
use attnd_base::garden::file_transfers::{
    Receipt, Transfer, checksum, hash_regular_file, validate_source,
};
use attnd_base::garden::log::SeedChange;
use attnd_base::garden::notes::NewNote;
use attnd_base::garden::scope::Scope;
use attnd_base::garden::seed_files::seed_file_name;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;

/// What the machine that has a file did with it, in the words that machines exchange.
#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "PascalCase")]
pub struct MachineTransfer {
    pub result: Option<SeedFileTransferResult>,
    pub receipt: Option<Receipt>,
    /// Nothing moved: the seed holds a file of that name with other contents.
    pub would_replace: bool,
}

#[derive(Serialize)]
struct ObservedFile {
    filename: String,
    relative_target: String,
    size: i64,
    modified_ns: i64,
    changed_ns: i64,
    inode: u64,
}

/// An error, and whether it says that something is not there.
struct Unread {
    missing: bool,
    text: String,
}

fn unread(op: &'static str, path: &str, err: IoError) -> Unread {
    Unread {
        missing: err.kind() == ErrorKind::NotFound,
        text: PathError::new(op, path, err).to_string(),
    }
}

impl From<String> for Unread {
    fn from(text: String) -> Unread {
        Unread {
            missing: false,
            text,
        }
    }
}

/// The seed whose file a path in the Notebook names, or None for any other path.
fn seed_of_notebook_path(path: &str) -> Option<String> {
    let clean = filepath::clean(path);
    let parts: Vec<&str> = clean.split('/').collect();
    let ["seeds", seed, name] = parts[..] else {
        return None;
    };
    (validate_id(seed).is_ok() && seed_file_name(name).is_ok()).then(|| seed.into())
}

/// Whether both folders above a seed's files are real folders. One that is missing passes.
fn check_folders(fs: &Fs, dir: &str) -> std::result::Result<(), Unread> {
    for folder in [filepath::dir(dir), dir.to_string()] {
        let info = match fs.symlink_metadata(&folder) {
            Err(err) if err.kind() == ErrorKind::NotFound => continue,
            info => info.map_err(|err| unread("lstat", &folder, err))?,
        };
        if !info.is_dir() {
            return Err(format!("seed folder {} is not a real directory", quote(&folder)).into());
        }
    }
    Ok(())
}

fn create_folders(fs: &Fs, root: &str, dir: &str) -> std::result::Result<(), String> {
    let real = |path: &str| match fs.symlink_metadata(path) {
        Ok(info) if info.is_dir() => Ok(()),
        Ok(_) => Err("not a real directory".to_string()),
        Err(err) => Err(PathError::new("lstat", path, err).to_string()),
    };
    real(root).map_err(|err| format!("notebook root {}: {err}", quote(root)))?;
    for folder in [filepath::dir(dir), dir.to_string()] {
        match fs.create_dir(&folder, 0o755) {
            Err(err) if err.kind() != ErrorKind::AlreadyExists => {
                let err = PathError::new("mkdir", &folder, err);
                return Err(format!("create the seed's folder: {err}"));
            }
            _ => {}
        }
        real(&folder).map_err(|err| format!("seed folder {}: {err}", quote(&folder)))?;
    }
    Ok(())
}

/// The name of a file on the disk, whose bytes may be no text.
struct SeenName {
    shown: String,
    target: String,
}

impl SeenName {
    pub fn of(name: &OsStr) -> SeenName {
        SeenName {
            shown: golang::tolerant_text(name.as_bytes()).into_owned(),
            target: path_escape_bytes(name.as_bytes()),
        }
    }
}

/// The visible regular files of a folder by name, each with what the disk says of it.
fn visible_files(
    fs: &Fs,
    dir: &str,
) -> std::result::Result<Vec<(SeenName, std::fs::Metadata)>, Unread> {
    if let Err(err) = check_folders(fs, dir) {
        return if err.missing {
            Ok(Vec::new())
        } else {
            Err(err)
        };
    }
    let entries = match fs.read_dir(dir) {
        Err(err) if err.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
        entries => entries.map_err(|err| unread("open", dir, err))?,
    };
    let mut found = Vec::with_capacity(entries.len());
    for entry in entries {
        let name = SeenName::of(&entry.file_name());
        if seed_file_name(&name.shown).is_err() {
            continue;
        }
        let info = fs.symlink_metadata(entry.path());
        if let Some(info) = info.ok().filter(|info| info.is_file()) {
            found.push((name, info));
        }
    }
    Ok(found)
}

fn observation_checksum(fs: &Fs, dir: &str) -> std::result::Result<String, String> {
    let files = visible_files(fs, dir).map_err(|err| err.text)?;
    let observed = files.into_iter().map(|(name, info)| ObservedFile {
        relative_target: name.target,
        filename: name.shown,
        size: info.len() as i64,
        modified_ns: info.mtime() * 1_000_000_000 + info.mtime_nsec(),
        changed_ns: info.ctime() * 1_000_000_000 + info.ctime_nsec(),
        inode: info.ino(),
    });
    let snapshot = golang::json(&observed.collect::<Vec<_>>()).map_err(|err| err.to_string())?;
    Ok(checksum(snapshot.as_bytes()))
}

fn absolute(path: Option<&str>, label: &str) -> std::result::Result<String, String> {
    match path.unwrap_or_default() {
        "" => Err(format!("{label} is required")),
        path if !filepath::is_abs(path) => Err(format!(
            "{label} {} must be absolute so the daemon resolves the intended file",
            quote(path)
        )),
        path => Ok(filepath::clean(path)),
    }
}

fn is_within(dir: &str, path: &str) -> bool {
    filepath::rel(dir, path).is_ok_and(|rel| filepath::is_local(&rel))
}

/// What a message asks, with its paths. The files themselves are not looked at.
fn transfer_asked(
    m: &SeedFileTransferMessage,
    root: &str,
) -> std::result::Result<Transfer, String> {
    let seed = m.seed_id.trim().to_string();
    let operation = golang::text::to_lower(&m.operation).trim().to_string();
    let named = m.filename.as_deref().unwrap_or_default();
    let dir = seed_files_dir(root, &seed);
    let (source, destination, filename) = match &operation[..] {
        "detach" => {
            let filename = seed_file_name(named)?.to_string();
            let destination = absolute(m.destination_path.as_deref(), "detach destination")?;
            if is_within(&dir, &destination) {
                return Err(format!(
                    "detach destination {} is still inside this seed's folder",
                    quote(&destination)
                ));
            }
            if m.source_path.is_some() || m.legacy_reference.is_some() {
                return Err("detach accepts a filename and destination, not a source path or legacy reference".into());
            }
            (filepath::join(&[&dir, &filename]), destination, filename)
        }
        "move" | "copy" => {
            let source = absolute(m.source_path.as_deref(), "seed file source")?;
            let filename = match named {
                "" => filepath::base(&source),
                named => named,
            };
            let filename = seed_file_name(filename)?.to_string();
            if m.destination_path.is_some() {
                return Err(
                    "move and copy choose the seed-owned destination; --to belongs to detach"
                        .into(),
                );
            }
            (source, filepath::join(&[&dir, &filename]), filename)
        }
        _ => {
            return Err(format!(
                "seed file operation {} is not move, copy, or detach",
                quote(&m.operation)
            ));
        }
    };
    Ok(Transfer {
        root: root.into(),
        seed,
        operation,
        source,
        destination,
        filename,
        legacy: None,
    })
}

/// For a file that may not replace another: what to answer without a transfer. `held` is the hash of the seed's file at
/// the home, or the empty string for none.
fn keep_held_file(
    fs: &Fs,
    transfer: &Transfer,
    held: &str,
) -> std::result::Result<Option<MachineTransfer>, String> {
    let source = hash_regular_file(fs, &transfer.source).map_err(|err| err.text)?;
    let here = match hash_regular_file(fs, &transfer.destination) {
        Err(err) if err.missing => String::new(),
        here => here.map_err(|err| err.text)?,
    };
    if [held, &here]
        .iter()
        .any(|held| !held.is_empty() && **held != source)
    {
        return Ok(Some(MachineTransfer {
            would_replace: true,
            ..MachineTransfer::default()
        }));
    }
    Ok((!held.is_empty()).then(MachineTransfer::default))
}

/// Where git keeps the file, when git tracks it.
async fn tracked_by_git(d: &Daemon, source: &str) -> std::result::Result<Option<String>, String> {
    let resolving = source.to_string();
    let resolved = files::outside(move |fs| filepath::eval_symlinks(fs, &resolving)).await;
    let resolved =
        resolved.map_err(|err| format!("resolve source for Git tracking check: {err}"))?;
    let looking = GitTask::interactive(GitTaskKind::SeedFile);
    let git = &d.repositories.git;
    let ctx = CancelCtx::background();
    let tracked = git.run(&ctx, looking, |ctx, client| async move {
        let failed = |why: String| attn_git::Error::new(why);
        let dir = filepath::dir(&resolved);
        let asked = ["rev-parse", "--show-toplevel"];
        let top = client.output(&ctx, Operation::Metadata, &dir, &asked).await;
        let top = match top {
            Err(no) if no.error.exit().is_some() => return Ok(None),
            Err(no) => return Err(failed(format!("check source repository: {}", no.error))),
            Ok(top) => String::from_utf8_lossy(&top).trim().to_string(),
        };
        let below = filepath::rel(&top, &resolved).ok();
        let Some(relative) = below.filter(|rel| filepath::is_local(rel)) else {
            return Ok(None);
        };
        let literal = format!(":(literal){relative}");
        let args = ["ls-files", "--error-unmatch", "--", &literal];
        match client
            .combined(&ctx, Operation::Metadata, &top, &args)
            .await
        {
            Ok(_) => Ok(Some(relative)),
            Err(no) if no.error.exited_with(1) => Ok(None),
            Err(no) => Err(failed(format!(
                "check whether {relative} is tracked by Git: {}: {}",
                no.error,
                String::from_utf8_lossy(&no.output).trim()
            ))),
        }
    });
    tracked.await.map_err(|err| err.to_string())
}

/// What `seed attach` and `seed detach` name.
#[derive(Default)]
pub struct Named {
    seed: String,
    path: String,
    repo: String,
    notebook: String,
    url: String,
    mode: String,
    to: String,
    reference: bool,
    note: String,
}

#[methods]
impl Daemon {
    pub async fn seed_notebook_root(&self, id: &str) -> Result<String> {
        let (seed, _) = self.read_seed(id).await?;
        self.notebook_root_of(&seed).await
    }

    async fn notebook_root_of(&self, seed: &Seed) -> Result<String> {
        let profile = match &seed.profile_id[..] {
            "" => {
                let planter = seed.planter.as_ref().and_then(Actor::party);
                let session = [planter.as_ref(), seed.tender.as_ref()]
                    .into_iter()
                    .flatten()
                    .find_map(|party| party.as_session());
                let session = session.unwrap_or_default();
                self.resolve_garden_profile(session, &ProfileRef::default(), "")
                    .await?
                    .id
            }
            profile => ProfileID::new(profile),
        };
        let root = self.notebook_root(profile.as_str()).await?;
        match root.trim() {
            "" => Err(Error::Other("notebook is not configured".into())),
            _ => Ok(root),
        }
    }

    /// The folder of a seed's files, once neither it nor the one above it is a link that leads elsewhere.
    pub async fn seed_folder(self: &Arc<Self>, id: &str) -> Result<String> {
        let root = self.seed_notebook_root(id).await?;
        validate_id(id)?;
        let dir = seed_files_dir(&root, id);
        let looked = dir.clone();
        let checked = files::outside(move |fs| check_folders(fs, &looked)).await;
        checked.map_err(|err| Error::Other(err.text))?;
        self.ensure_notebook_watcher(&root).await;
        Ok(dir)
    }

    pub async fn seed_files(self: &Arc<Self>, id: &str) -> Result<Vec<SeedFile>> {
        let dir = self.seed_folder(id).await?;
        let files = files::outside(move |fs| visible_files(fs, &dir)).await;
        let files = files.map_err(|err| Error::Other(err.text))?;
        let files = files.into_iter().map(|(name, info)| SeedFile {
            relative_target: name.target,
            filename: name.shown,
            size: info.len() as i64,
            modified_at: info
                .modified()
                .map(golang::rfc3339_nano)
                .unwrap_or_default(),
        });
        Ok(files.collect())
    }

    async fn seed_files_checksum(self: &Arc<Self>, id: &str) -> Result<String> {
        let dir = self.seed_folder(id).await?;
        let checksum = files::outside(move |fs| observation_checksum(fs, &dir)).await;
        Ok(checksum?)
    }

    /// Tells the garden that the files of a seed changed, when they are not as they were last seen.
    pub async fn record_observed_seed_files(self: &Arc<Self>, id: &str) -> Result<()> {
        let _changing = self.garden.files.lock().await;
        let checksum = self.seed_files_checksum(id).await?;
        let cause = CausePayload {
            caused_by: Actor::ATTN.to_string(),
            ..CausePayload::default()
        };
        let change = SeedChange {
            events: vec![FILE_CHANGED.occur(id, &cause)?.into()],
            ..SeedChange::default()
        };
        let event = change.log()?.events.swap_remove(0);
        let now = self.clock.wall();
        let recording = self
            .store
            .append_garden_seed_file_observation(&checksum, event, now);
        let (_, changed) = recording.await?;
        if changed {
            self.announce_garden_commit().await;
        }
        Ok(())
    }

    /// Records what happened to the seeds' files among these paths of a Notebook folder.
    pub fn seed_files_changed(self: &Arc<Self>, paths: &[String]) -> BoxFuture<()> {
        let seeds: HashSet<String> = paths
            .iter()
            .filter_map(|path| seed_of_notebook_path(path))
            .collect();
        let d = self.clone();
        Box::pin(async move {
            if seeds.is_empty() {
                return;
            }
            let recording = async {
                for seed in &seeds {
                    if let Err(err) = d.record_observed_seed_files(seed).await {
                        d.logf(&format!("Garden seed file observation for {seed}: {err}"));
                    }
                }
            };
            d.snapshots.coalesce(recording).await;
        })
    }

    /// Looks for what happened to the files of seeds while no daemon ran.
    pub async fn reconcile_seed_file_observations(self: &Arc<Self>) -> Result<()> {
        let read = self.read_garden("").await?;
        let observed = self.store.garden_seeds_with_file_observation().await;
        let observed = observed.map_err(|err| format!("read seed file observations: {err}"))?;
        let mut failed: Vec<String> = Vec::new();
        for seed in read.seeds().iter() {
            let id = &seed.id;
            let root = match self.notebook_root_of(seed).await {
                Ok(root) => root,
                Err(err) => {
                    failed.push(format!("resolve the Notebook of {id}: {err}"));
                    continue;
                }
            };
            let dir = seed_files_dir(&root, id);
            let looking = dir.clone();
            let info = files::outside(move |fs| {
                let info = fs.symlink_metadata(&looking);
                info.map_err(|err| unread("lstat", &looking, err))
            });
            let doing = match info.await {
                Err(err) if err.missing && !observed.contains(id) => continue,
                Err(err) if err.missing => "reconcile removed seed files",
                Err(err) => {
                    failed.push(format!("inspect seed files for {id}: {}", err.text));
                    continue;
                }
                Ok(info) if !info.is_dir() => {
                    failed.push(format!(
                        "seed folder {} is not a real directory",
                        quote(&dir)
                    ));
                    continue;
                }
                Ok(_) => "reconcile seed files",
            };
            if let Err(err) = self.record_observed_seed_files(id).await {
                failed.push(format!("{doing} for {id}: {err}"));
            }
        }
        match failed.is_empty() {
            true => Ok(()),
            false => Err(Error::Other(failed.join("\n"))),
        }
    }

    pub async fn transfer_seed_file(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        m: &SeedFileTransferMessage,
        by: Option<&Actor>,
    ) -> Result<SeedFileTransferResult> {
        let carried = self.carry_seed_file(ctx, m, None).await?;
        self.observe_seed_file_transfer(m, carried, by).await
    }

    /// Has the machine that has the file transfer it. With `held`, a file that would replace another stays.
    pub async fn carry_seed_file(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        m: &SeedFileTransferMessage,
        held: Option<String>,
    ) -> Result<MachineTransfer> {
        self.read_seed(m.seed_id.trim()).await?;
        let mut here = SeedFileTransferHereMessage {
            transfer: m.clone(),
            held_hash: held,
            ..SeedFileTransferHereMessage::new()
        };
        let named = m.host.as_deref().unwrap_or_default();
        let from = match self.origin_of(ctx) {
            Some(origin) => {
                if let Some(id) = &m.source_session_id
                    && self.session_host(id.as_str()).await != origin.host
                {
                    return Err(Error::Other(format!(
                        "session {id} does not run on {}",
                        origin.name
                    )));
                }
                Some((origin.host.clone(), origin.session.clone()))
            }
            None if self.is_here(named) => None,
            None => Some((named.into(), self.outpost_session_for(named).await?)),
        };
        if let Some((host, _)) = &from {
            here.host = host.clone();
            here.notebook_folder = Some(self.seed_notebook_folder(m.seed_id.trim()).await?);
        }
        let transferred: MachineTransfer = self.call(ctx, here).await?;
        if let (Some((host, session)), Some(receipt)) = (&from, &transferred.receipt) {
            self.wait_for_notebook_seed_file(ctx, session, host, receipt)
                .await?;
        }
        Ok(transferred)
    }

    pub async fn transfer_seed_file_here(
        self: &Arc<Self>,
        m: SeedFileTransferHereMessage,
    ) -> Result<MachineTransfer> {
        let root = match &m.notebook_folder {
            Some(folder) => self.outpost_notebook_copy(folder).await?,
            None => self.seed_notebook_root(&m.transfer.seed_id).await?,
        };
        let id = m.transfer.seed_id.trim();
        validate_id(id)?;
        let mut transfer = transfer_asked(&m.transfer, &root)?;
        let detaches = transfer.operation == "detach";
        if !detaches {
            let looking = transfer.clone();
            let resumes = files::outside(move |fs| {
                let resumes = looking.earlier(fs)?.resumable.is_some();
                if !resumes {
                    validate_source(fs, &looking.source)?;
                }
                Ok::<_, String>(resumes)
            });
            if !resumes.await? {
                if transfer.operation == "move"
                    && let Some(path) = tracked_by_git(self, &transfer.source).await?
                {
                    return Err(Error::Other(format!(
                        "{path} is tracked by Git. Make the file untracked in Git first, then run this command again. Use --copy if it should remain tracked."
                    )));
                }
                let (root, dir) = (root.clone(), seed_files_dir(&root, id));
                files::outside(move |fs| create_folders(fs, &root, &dir)).await?;
            }
        }
        let dir = seed_files_dir(&root, id);
        let checked = files::outside(move |fs| check_folders(fs, &dir)).await;
        checked.map_err(|err| Error::Other(err.text))?;
        self.ensure_notebook_watcher(&root).await;
        if let Some(legacy) = &m.transfer.legacy_reference {
            transfer.legacy = Some(validate_linked_document(&linked_document(legacy))?);
        }
        let changing = self.garden.files.clone().lock_owned().await;
        let (held, running) = (m.held_hash, transfer.clone());
        let done = files::outside(move |fs| {
            let _changing = changing;
            if let Some(held) = held
                && let Some(kept) = keep_held_file(fs, &running, &held)?
            {
                return Ok(Err(kept));
            }
            running.run(fs).map(Ok)
        });
        let done = match done.await.map_err(Error::Other)? {
            Ok(done) => done,
            Err(kept) => return Ok(kept),
        };
        let filename = &transfer.filename;
        let relative_target = path_escape(filename);
        let result = SeedFileTransferResult {
            operation_id: done.receipt.id.clone(),
            seed_id: id.into(),
            operation: transfer.operation.clone(),
            source_path: transfer.source.clone(),
            destination_path: transfer.destination.clone(),
            relative_target: relative_target.clone(),
            recovered: done.recovered,
            replaced: done.replaced.then_some(true),
            file: (!detaches).then(|| SeedFile {
                filename: filename.clone(),
                relative_target,
                size: done.receipt.size,
                modified_at: golang::rfc3339_nano(done.receipt.modified_at()),
            }),
        };
        let changed = filepath::join(&["seeds", id, filename]);
        self.broadcast_fs_changed(&root, "agent", &[changed]).await;
        Ok(MachineTransfer {
            result: Some(result),
            receipt: Some(done.receipt),
            would_replace: false,
        })
    }

    /// Tells the garden of a transfer. The same command run again goes on where this stopped.
    pub async fn observe_seed_file_transfer(
        self: &Arc<Self>,
        m: &SeedFileTransferMessage,
        transferred: MachineTransfer,
        by: Option<&Actor>,
    ) -> Result<SeedFileTransferResult> {
        let (Some(receipt), Some(result)) = (transferred.receipt, transferred.result) else {
            return Err("the machine sent no receipt for the seed file"
                .to_string()
                .into());
        };
        let session = m.source_session_id.clone().unwrap_or_default();
        let _changing = self.garden.files.lock().await;
        if let Some(legacy) = &receipt.legacy {
            let detached = self.detach_legacy(&receipt.seed_id, session.as_str(), by, legacy);
            detached.await.map_err(|err| {
                format!("seed file transferred but linked file is still associated: {err}; run the same command again")
            })?;
        }
        let cause = CausePayload {
            caused_by_session_id: session,
            caused_by: by.map(Actor::to_string).unwrap_or_default(),
        };
        let pending = |what: &str, err: &dyn std::fmt::Display| {
            Error::Other(format!(
                "seed file transfer {} is complete but its Garden {what} is pending; retry the same command: {err}",
                receipt.id
            ))
        };
        let checksum = self.seed_files_checksum(&receipt.seed_id).await;
        let checksum = checksum.map_err(|err| pending("observation", &err))?;
        let change = SeedChange {
            events: vec![FILE_CHANGED.occur(&receipt.seed_id, &cause)?.into()],
            ..SeedChange::default()
        };
        let event = change.log()?.events.swap_remove(0);
        let recording = self.store.append_garden_seed_file_transfer_observation(
            receipt.event_source(),
            &receipt.replaces_event_source,
            &checksum,
            event,
            self.clock.wall(),
        );
        let (_, inserted) = recording.await.map_err(|err| pending("event", &err))?;
        if inserted {
            self.announce_garden_commit().await;
        }
        Ok(result)
    }

    async fn detach_legacy(
        &self,
        id: &str,
        session: &str,
        by: Option<&Actor>,
        legacy: &LinkedDocument,
    ) -> Result<()> {
        let notes = match self.read_every_note(id).await {
            Ok(notes) => notes,
            Err(err) => {
                self.logf(&format!(
                    "garden: reading the linked documents of {id}: {err}"
                ));
                return Ok(());
            }
        };
        let current = current_linked_documents(&notes);
        if !current
            .iter()
            .any(|held| held.identity() == legacy.identity())
        {
            return Ok(());
        }
        let detach = NewNote {
            kind: NOTE_KIND_DETACH,
            document: Some(legacy.clone()),
            cause: SessionID::new(session.trim()),
            ..NewNote::default()
        };
        self.append_seed_note(id, by.cloned(), detach).await?;
        Ok(())
    }

    async fn attach_or_detach(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        caller: &Caller,
        attaches: bool,
        named: Named,
    ) -> Answer {
        let [repo, notebook, url] = [&named.repo, &named.notebook, &named.url].map(|s| s.trim());
        let alone = repo.is_empty() && notebook.is_empty() && url.is_empty();
        let plain = !named.path.is_empty() && alone && !named.reference;
        if plain || matches!(&named.mode[..], "move" | "copy") || !named.to.is_empty() {
            return self.transfer_for(ctx, caller, attaches, named, plain).await;
        }
        if named.reference && (named.path.is_empty() || !alone) {
            let text = "{reference} removes one old linked {path} without {repo}";
            return Err(refuse_command(CODE_REFERENCE_NEEDS_PATH, text).into());
        }
        let path = named.path.trim();
        let given = [("{notebook}", notebook), ("{path}", path), ("{url}", url)];
        let given = given.iter().filter(|(_, value)| !value.is_empty());
        let given: Vec<&str> = given.map(|(name, _)| *name).collect();
        if given.is_empty() {
            let text = "name the document: {path} <file> [{repo} <repository>], {notebook} <document-id>, or {url} <url>";
            return Err(refuse_command(CODE_NO_DOCUMENT, text).into());
        }
        if given.len() > 1 {
            let text = format!(
                "{} were all given and a reference names one document; run it once per document",
                given.join(" and ")
            );
            return Err(refuse_command(CODE_TWO_DOCUMENTS, text).into());
        }
        let kind = match given[0] {
            "{path}" => "markdown_file",
            "{notebook}" => "notebook",
            _ => "url",
        };
        let msg = SeedNoteMessage {
            seed_id: named.seed.clone(),
            body: named.note.clone(),
            kind: Some(
                match attaches {
                    true => NOTE_KIND_ATTACH,
                    false => NOTE_KIND_DETACH,
                }
                .into(),
            ),
            document: Some(SeedLinkedDocument {
                kind: kind.into(),
                notebook_document_id: some_text(notebook),
                path: some_text(path),
                repository: some_text(repo).filter(|_| !path.is_empty()),
                url: some_text(url),
            }),
            ..SeedNoteMessage::default()
        };
        Then::answer(&self.note_for(caller, msg).await?)
    }

    async fn transfer_for(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        caller: &Caller,
        attaches: bool,
        named: Named,
        plain: bool,
    ) -> Answer {
        let refused = if !named.note.is_empty() {
            Some((
                CODE_TRANSFER_WITH_NOTE,
                "seed file transfers carry their own receipt; {note} applies to log associations",
            ))
        } else if attaches && !plain {
            Some((
                CODE_TRANSFER_NEEDS_LOCAL_PATH,
                "{mode} applies only to a local {path} without {repo}",
            ))
        } else if attaches && named.mode.is_empty() {
            Some((
                CODE_TRANSFER_NEEDS_MODE,
                "attaching a local {path} needs {mode}",
            ))
        } else if !attaches && !plain {
            Some((
                CODE_TRANSFER_NEEDS_MANAGED_PATH,
                "{to} applies only to a managed {path} without {repo}",
            ))
        } else if !attaches && named.to.is_empty() {
            Some((
                CODE_DETACH_NEEDS_TO,
                "managed detach requires {to} <destination>; use {reference} to remove an old linked path",
            ))
        } else {
            None
        };
        if let Some((code, text)) = refused {
            return Err(refuse_command(code, text).into());
        }
        let asked = Scope {
            seed: named.seed,
            ..Scope::default()
        };
        let scope = self.command_scope(caller, asked).await?;
        let mut msg = SeedFileTransferMessage {
            seed_id: scope.seed,
            profile_id: Some(ProfileRef::new(scope.profile.as_str())),
            source_session_id: some_text(&scope.session).map(SessionID::new),
            ..SeedFileTransferMessage::default()
        };
        if attaches {
            msg.operation = named.mode;
            msg.source_path = Some(named.path);
        } else {
            msg.operation = "detach".into();
            msg.filename = Some(named.path);
            msg.destination_path = Some(named.to);
        }
        let by = self.caller_actor(caller).await;
        let transferred = self.transfer_seed_file(ctx, &msg, by.as_ref()).await;
        Then::answer(&transferred.map_err(failure("file"))?)
    }

    pub async fn seed_attach_command(
        self: Arc<Self>,
        ctx: CancelCtx,
        caller: Caller,
        mut args: SeedAttachArgs,
    ) -> Answer {
        let mut absent = Vec::new();
        let alone = args.repo.is_empty() && args.notebook.is_empty() && args.url.is_empty();
        if !args.mode.is_empty() && alone {
            let asked = caller_file("path", &args.path);
            (args.path, absent) = self.caller_path(&ctx, &caller, asked).await?;
        }
        let named = Named {
            seed: args.seed,
            path: args.path,
            repo: args.repo,
            notebook: args.notebook,
            url: args.url,
            mode: args.mode,
            note: args.note,
            ..Named::default()
        };
        let attached = self.attach_or_detach(&ctx, &caller, true, named).await;
        explain(&absent, attached)
    }

    pub async fn seed_detach_command(
        self: Arc<Self>,
        ctx: CancelCtx,
        caller: Caller,
        args: SeedDetachArgs,
    ) -> Answer {
        let asked = caller_destination("to", &args.to);
        let (to, _) = self.caller_path(&ctx, &caller, asked).await?;
        let named = Named {
            to,
            seed: args.seed,
            path: args.path,
            repo: args.repo,
            notebook: args.notebook,
            url: args.url,
            reference: args.reference,
            note: args.note,
            ..Named::default()
        };
        self.attach_or_detach(&ctx, &caller, false, named).await
    }
}
