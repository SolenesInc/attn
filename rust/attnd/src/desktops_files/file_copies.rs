//! The copies that attn keeps of the files that asks and chats link, for when the file or its machine is gone.

use std::sync::Arc;

use attn_asks::ask::link_targets;
use attn_documents::files::{self as held, Address, Error, Kept, Key, Viewer};
use attn_protocol::{AskReference, FileAddress, FileOwner, FilesLinkedMessage, PathAddress};
use attn_rt::files;
use attn_rt::golang::url::path_unescape;
use attn_rt::golang::{filepath, text};
use attn_rt::receive::PartError;
use attn_rt::{CancelCtx, pausepoint};
use attn_store::{Ask, Kind};
use serde_json::{Value, json};

use crate::daemon::facts::{ASK_AMENDED, ASK_OPENED};
use crate::daemon::{Daemon, Features, Step};
use crate::pausepoints;

/// The kind of an ask's reference that names a file.
const LINKS_A_FILE: &str = "file";

/// A file that a message links, on the machine that its writer worked on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LinkedFile {
    pub host: String,
    pub path: String,
}

impl LinkedFile {
    pub fn of(reference: &AskReference) -> LinkedFile {
        LinkedFile {
            host: reference.host.clone().unwrap_or_default(),
            path: held::without_line(&reference.path).to_owned(),
        }
    }

    pub fn address(&self) -> FileAddress {
        FileAddress {
            path: Some(PathAddress {
                host: Some(self.host.clone()),
                path: self.path.clone(),
            }),
            ..FileAddress::default()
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
        if reference.kind == LINKS_A_FILE && !linked.contains(&file) {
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

impl Daemon {
    async fn keep_ask_files(self: &Arc<Self>, ctx: &CancelCtx, ask: &str) {
        let shown = match self.store.get_ask(ask).await {
            Err(err) if err.is(Kind::AskGone) => return,
            Ok(stored) => self.read_ask(stored).await,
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

    /// Tells the home which files a message of a chat links, so that it keeps copies of them.
    #[expect(dead_code, reason = "no agent's messages are heard yet")]
    pub async fn report_linked_files(self: &Arc<Self>, session: &str, message: &str) {
        let message = message.to_owned();
        let targets = files::run(move |_| link_targets(&message)).await;
        if targets.is_empty() {
            return;
        }
        let directory = match self.store.session(session).await {
            Some(session) => self.local_directory(&session).await,
            None => String::new(),
        };
        let mut paths: Vec<String> = Vec::new();
        for target in targets {
            if let Some(path) = chat_link_path(&directory, &target)
                && !paths.contains(&path)
            {
                paths.push(path);
            }
        }
        if !paths.is_empty() {
            let linked = FilesLinkedMessage {
                session_id: session.into(),
                paths,
                ..FilesLinkedMessage::default()
            };
            self.enqueue_home_report(linked).await;
        }
    }

    async fn take_linked_files(
        self: Arc<Self>,
        ctx: CancelCtx,
        msg: FilesLinkedMessage,
    ) -> Result<Value, PartError> {
        let session = msg.session_id.to_string();
        let host = self.origin_host(&ctx);
        let place = self.session_place(&session).await;
        if !place.known() || place.outpost() != host {
            let refusal =
                format!("session {session} does not run on the machine that reports its files");
            return Err(refusal.into());
        }
        let profile = self.store.session_profile_id(&session).await?;
        let linked = msg.paths.into_iter().map(|path| LinkedFile {
            host: host.clone(),
            path,
        });
        let linked: Vec<LinkedFile> = linked.collect();
        let d = self.clone();
        self.spawn_at_home("keepChatFiles", |home| async move {
            d.keep_copies(&home, &profile, &session, linked).await;
        });
        Ok(json!({}))
    }
}
