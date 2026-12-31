//! The copies that attn keeps of the files that asks and chats link, for when the file or its machine is gone.

use std::sync::Arc;

use attn_asks::ask::link_targets;
use attn_documents::files as held;
use attn_documents::files::{Address, Error, Kept, Key, Viewer};
use attn_documents::named_paths::named_paths;
use attn_foundation::config;
use attn_git::checkout::LocalPath;
use attn_protocol::{AskReference, FileOwner, FilesLinkedMessage, SessionID};
use attn_rt::golang::url::path_unescape;
use attn_rt::golang::{filepath, text};
use attn_rt::receive::PartError;
use attn_rt::{CancelCtx, files, pausepoint};
use attn_store::{Ask, Kind, SessionFileUse};

use crate::prelude::*;
use attnd_base::daemon::facts::{ASK_AMENDED, ASK_OPENED};
use attnd_base::daemon::route::Nothing;
use attnd_base::desktops_files::file_copies::LinkedFile;
use attnd_base::pausepoints;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;
use attnd_state::daemon::steps::Step;

/// The paths of one message that are looked for on the disk.
const WRITTEN_PATHS: usize = 200;

#[methods]
impl LinkedFile {
    pub fn of(reference: &AskReference) -> LinkedFile {
        LinkedFile {
            host: reference.host.clone().unwrap_or_default(),
            path: held::without_line(&reference.path).to_owned(),
        }
    }
}

pub fn register(f: &mut Features) {
    f.reactions
        .on([ASK_OPENED, ASK_AMENDED], |d, event| async move {
            let keeping = d.clone();
            d.spawn_at_home("keepAskFiles", |home| async move {
                keeping.keep_ask_files(&home, &event.subject).await;
            });
        });
    f.step(Step::KeepMissingAskFiles, |d, _| async move {
        let keeping = d.clone();
        d.spawn_at_home("keepMissingAskFiles", |home| async move {
            keeping.keep_missing_ask_files(&home, "").await;
        });
        Ok(())
    });
    f.commands.machine(false, Daemon::take_linked_files);
}

pub fn ask_references(stored: &Ask) -> impl Iterator<Item = &AskReference> {
    let amended = stored.amendments.iter();
    let amended = amended.flat_map(|amendment| &amendment.references);
    stored.references.iter().chain(amended)
}

fn files_linked_by(stored: &Ask) -> Vec<LinkedFile> {
    let mut linked = Vec::new();
    for reference in ask_references(stored) {
        let file = LinkedFile::of(reference);
        if reference.kind == attn_protocol::AskReferenceKind::File && !linked.contains(&file) {
            linked.push(file);
        }
    }
    linked
}

fn is_gone_or_unreachable(err: &Error) -> bool {
    match err {
        Error::NoFile(none) => !none.irregular,
        Error::Unreachable(_) => true,
        _ => false,
    }
}

/// The path that the app opens for a link of a chat whose agent works in the directory, as links.rs resolves it.
pub fn chat_link_path(directory: &str, target: &str) -> Option<String> {
    let mut target = target.trim().to_owned();
    if target.is_empty() || target.starts_with('#') || target.starts_with("//") {
        return None;
    }
    let mut base = directory;
    if let Some((scheme, rest)) = target.split_once(':')
        && is_url_scheme(scheme)
        && !names_line_of_file(&target)
    {
        if !text::equal_fold(scheme, "file") {
            return None;
        }
        let path = match rest.strip_prefix("//") {
            None => rest,
            Some(authority) => {
                let (host, path) = authority.split_once('/').unwrap_or((authority, ""));
                if !host.is_empty() && !text::equal_fold(host, "localhost") {
                    return None;
                }
                path
            }
        };
        let path = path.strip_prefix('/').unwrap_or(path);
        (target, base) = (format!("/{path}"), "/");
    }
    if base.is_empty() {
        return None;
    }
    if let Some(cut) = target.find(['?', '#']) {
        target.truncate(cut);
    }
    let decoded = path_unescape(&target).ok();
    target = decoded
        .and_then(|text| String::from_utf8(text).ok())
        .unwrap_or(target);
    if !filepath::is_abs(&target) {
        target = filepath::join(&[base, &target]);
    }
    Some(filepath::clean(held::without_line(&target)))
}

fn is_url_scheme(scheme: &str) -> bool {
    let mut letters = scheme.bytes();
    letters
        .next()
        .is_some_and(|first| first.is_ascii_alphabetic())
        && letters.all(|c| c.is_ascii_alphanumeric() || matches!(c, b'+' | b'.' | b'-'))
}

/// Tells store.go:141 from a URL, as links.rs does.
fn names_line_of_file(target: &str) -> bool {
    let path = held::without_line(target);
    if path == target || path.contains("://") {
        return false;
    }
    path.contains('/') || path.starts_with('~') || !filepath::ext(path).is_empty()
}

#[methods]
impl Daemon {
    async fn keep_ask_files(self: &Arc<Self>, ctx: &CancelCtx, ask: &str) {
        let shown = match self
            .store
            .across_profiles("ask file copy keeper loads ask by id to resolve its profile")
            .get_ask(ask)
            .await
        {
            Err(err) if err.is(Kind::AskGone) => return,
            Ok(stored) => self
                .read_ask(stored)
                .await
                .map_err(attn_foundation::command::HandlerError::from),
            Err(err) => Err(err.into()),
        };
        match shown {
            Ok(shown) => {
                let linked = files_linked_by(&shown.stored);
                self.keep_copies(ctx, &shown.profile, ask, linked).await;
            }
            Err(err) => self.logf(&format!("file copies: read the links of ask {ask}: {err}")),
        }
    }

    /// Makes the copies that open asks lack of files on the machine, which is empty for the home.
    pub async fn keep_missing_ask_files(self: &Arc<Self>, ctx: &CancelCtx, host: &str) {
        for shown in self.shown_asks().await {
            if shown.stored.reply.is_some() {
                continue;
            }
            let mut missing = files_linked_by(&shown.stored);
            missing.retain(|linked| self.machine_for(&linked.host).outpost() == host);
            let mut lacking = Vec::new();
            for linked in missing {
                let LinkedFile { host, path } = &linked;
                let key = self.copy_key(&shown.profile, &shown.stored.id, host, path);
                if self.look_for_copy(&key, path).await.is_none() {
                    lacking.push(linked);
                }
            }
            self.keep_copies(ctx, &shown.profile, &shown.stored.id, lacking)
                .await;
        }
    }

    async fn look_for_copy(&self, key: &Key, path: &str) -> Option<Kept> {
        let kept = self.file_cache().kept(key).await;
        kept.unwrap_or_else(|err| {
            self.logf(&format!("file copies: look for the copy of {path}: {err}"));
            None
        })
    }

    async fn keep_copies(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        profile: &str,
        owner: &str,
        linked: Vec<LinkedFile>,
    ) {
        for file in linked {
            if ctx.err().is_some() {
                return;
            }
            let kept = self.keep_copy(ctx, profile, owner, &file).await;
            let failed = kept.err().map(|err| err.to_string());
            if let Some(err) = &failed
                && ctx.err().is_none()
            {
                let path = &file.path;
                self.logf(&format!("file copies: keep {path} for {owner}: {err}"));
            }
            pausepoint::done(pausepoints::FILE_COPY_KEPT, failed.as_deref()).await;
        }
    }

    async fn keep_copy(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        profile: &str,
        owner: &str,
        linked: &LinkedFile,
    ) -> Result<(), Error> {
        let at = self.file_address(profile, linked.address()).await?;
        let Address::Path { host, path } = &at else {
            return Ok(());
        };
        let by = Viewer {
            profile_id: profile.into(),
        };
        let file = self.addressed_files().await.open(ctx, &by, &at).await?;
        let info = file.info();
        if !info.leads_to.is_empty() {
            return Err(Error::Other(format!(
                "{} is a symbolic link, and attn keeps no copy of one",
                info.name
            )));
        }
        let key = Key {
            version: info.version.clone(),
            ..self.copy_key(profile, owner, host, path)
        };
        self.file_cache().keep(ctx, &key, &*file).await
    }

    fn copy_key(&self, profile: &str, owner: &str, host: &str, path: &str) -> Key {
        Key {
            profile: profile.into(),
            owner: owner.into(),
            machine: self.machine_for(host).id().into(),
            path: filepath::clean(path),
            ..Key::default()
        }
    }

    /// The copy of a linked file, for whoever sees the ask or the chat that links it, when the file itself is gone.
    pub(super) async fn kept_copy(
        &self,
        profile: &str,
        shown_by: Option<&FileOwner>,
        at: &Address,
        failed: &Error,
    ) -> Option<Kept> {
        let (Address::Path { host, path }, Some(shown_by)) = (at, shown_by) else {
            return None;
        };
        if !is_gone_or_unreachable(failed) {
            return None;
        }
        let session = shown_by.session_id.as_ref().map(ToString::to_string);
        let owner = session.or(shown_by.ask_id.clone()).unwrap_or_default();
        let key = self.copy_key(profile, &owner, host, path);
        self.look_for_copy(&key, path).await
    }

    /// Tells the home which files a message of a chat links, so that it keeps copies of them, and which it names.
    pub async fn report_linked_files(self: &Arc<Self>, session: &str, message: &str) {
        let directory = match self
            .store
            .across_profiles("chat linked-file reporter resolves session directory by id")
            .session(session)
            .await
        {
            Some(session) => self
                .local_directory(&session)
                .await
                .map(LocalPath::into_string)
                .unwrap_or_default(),
            None => String::new(),
        };
        let (message, folder) = (message.to_owned(), directory.clone());
        let read = files::run(move |_| {
            let home = config::user_home_dir().unwrap_or_default();
            let written = named_paths(&message, &folder, &home, WRITTEN_PATHS);
            (link_targets(&message), written)
        });
        let (targets, mut named) = read.await;
        let mut paths: Vec<String> = Vec::new();
        for target in targets {
            if let Some(path) = chat_link_path(&directory, &target)
                && !paths.contains(&path)
            {
                paths.push(path);
            }
        }
        named.extend(paths.iter().cloned());
        let named = files::outside(move |fs| {
            named.retain(|path| fs.metadata(path).is_ok_and(|info| info.is_file()));
            named
        });
        let named = named.await;
        if !paths.is_empty() || !named.is_empty() {
            let linked = FilesLinkedMessage {
                session_id: SessionID::new(session),
                paths,
                named: Some(named),
                ..FilesLinkedMessage::default()
            };
            self.enqueue_home_report(linked, None);
        }
    }

    async fn take_linked_files(
        self: Arc<Self>,
        ctx: CancelCtx,
        msg: FilesLinkedMessage,
    ) -> Result<Nothing, PartError> {
        let session = msg.session_id.to_string();
        let host = self.origin_host(&ctx);
        let place = self.session_place(&session).await;
        if !place.known() || place.outpost() != host {
            let refusal =
                format!("session {session} does not run on the machine that reports its files");
            return Err(refusal.into());
        }
        let machine = self.machine_for(&host).id().to_owned();
        let (named, now) = (msg.named.unwrap_or_default(), self.clock.wall());
        self.store
            .record_session_files(&session, &machine, named, SessionFileUse::Named, now)
            .await;
        if msg.paths.is_empty() {
            return Ok(Nothing {});
        }
        let profile = self.store.session_profile_id(&session).await?;
        let linked = msg.paths.into_iter().map(|path| LinkedFile {
            host: host.clone(),
            path,
        });
        let linked: Vec<LinkedFile> = linked.collect();
        let d = self.clone();
        self.spawn_at_home("keepChatFiles", |home| async move {
            d.keep_copies(&home, profile.as_str(), &session, linked)
                .await;
        });
        Ok(Nothing {})
    }
}
