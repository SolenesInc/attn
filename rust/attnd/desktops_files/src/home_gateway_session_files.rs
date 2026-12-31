//! The files that a session showed or named, as a phone lists and opens them.

use std::collections::HashSet;
use std::sync::Arc;
use std::time::Duration;

use attn_documents::files::{Error, Info};
use attn_documents::named_paths::{is_hidden, is_within, named_paths};
use attn_foundation::config;
use attn_git::checkout::LocalPath;
use attn_links::homegateway::*;
use attn_protocol::{
    FindMissingFilesMessage, MissingFiles, MonitorLastAssistantMessage, MonitorLastAssistantResult,
    SessionID, TerminalReadTextMessage, TerminalText,
};
use attn_rt::receive::PartError;
use attn_rt::{CancelCtx, files};
use attn_store::{SessionFile, SessionFileUse};

use crate::prelude::*;
use attnd_base::daemon::settings_registry::canonicalize_for_comparison;
use attnd_base::desktops_files::file_copies::LinkedFile;
use attnd_base::phones::home_gateway_commands::session_files_unread;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;

const LISTED: usize = 200;
/// The rows of a session's terminal, and the paths in them, that one list looks at.
const READ_ROWS: i64 = 1000;
const LOOKED_UP: usize = 400;
const READ_TIME: Duration = Duration::from_secs(3);

const NOT_SHOWN: &str = "this session has not shown or named that file";
const HIDDEN: &str = "a phone opens no hidden files";
const LEADS_OUT: &str = "this path is a link to a file that the session has not shown or named";

/// Where a session of the phone's profile works.
pub struct Workplace {
    session: String,
    /// The outpost that it runs on, or empty for the home.
    host: String,
    folder: String,
    /// The folders below which a step of a path that starts with a dot is hidden.
    folders: Vec<String>,
}

pub fn register(f: &mut Features) {
    f.gateway(
        "session_files",
        session_files_unread,
        |d, conn, asked: HomeGatewaySessionFiles| async move {
            let life = d.life.clone();
            life.go("homeGatewaySessionFiles", async move {
                let listed = d.list_session_files(&conn.ctx, &conn.phone.profile_id, &asked);
                let result = match listed.await {
                    Ok(result) => result,
                    Err(err) => HomeGatewaySessionFilesResult {
                        error: Some(err),
                        ..HomeGatewaySessionFilesResult::new()
                    },
                };
                let _ = conn
                    .send(&HomeGatewaySessionFilesResult {
                        request_id: asked.request_id,
                        ..result
                    })
                    .await;
            });
            Ok(())
        },
    );
}

fn file_for_phone(file: SessionFile) -> HomeGatewaySessionFile {
    let how = match file.how {
        SessionFileUse::Edited => HOME_GATEWAY_SESSION_FILE_USE_EDITED,
        SessionFileUse::Shown => HOME_GATEWAY_SESSION_FILE_USE_SHOWN,
        SessionFileUse::Named => HOME_GATEWAY_SESSION_FILE_USE_NAMED,
    };
    HomeGatewaySessionFile {
        path: file.path,
        how: how.into(),
        at: file.at.into(),
    }
}

/// Why a phone does not get the file that a path on the home leads to. A folder's own place may be behind a link, such as
/// macOS's /tmp.
fn refusal_of(fs: &files::Fs, path: &str, folders: &[String]) -> Option<&'static str> {
    let resolved = canonicalize_for_comparison(fs, path);
    if is_hidden(path, folders) || is_hidden(&resolved, folders) {
        return Some(HIDDEN);
    }
    let is_link = || {
        let info = fs.symlink_metadata(path);
        info.is_ok_and(|info| info.is_symlink())
    };
    let leads_out = !is_within(&resolved, folders) && (is_within(path, folders) || is_link());
    leads_out.then_some(LEADS_OUT)
}

#[methods]
impl Daemon {
    async fn workplace(&self, profile: &str, session: &str) -> Result<Workplace, String> {
        let Some(shown) = self.store.for_profile(profile).session(session).await else {
            return Err("this session is closed, or is not one of this pairing's profile".into());
        };
        let host = self.session_place(session).await.outpost().to_owned();
        let folder = match host.is_empty() {
            true => self
                .local_directory(&shown)
                .await
                .map(LocalPath::into_string)
                .unwrap_or_default(),
            false => shown.directory.into_unverified_string(),
        };
        let mut folders = vec![folder.clone()];
        if host.is_empty() {
            folders.push(self.notebook_root(profile).await?);
            let named = folders.clone();
            let resolved = files::outside(move |fs| {
                let resolve = |folder: &String| canonicalize_for_comparison(fs, folder);
                named.iter().map(resolve).collect::<Vec<_>>()
            });
            folders.extend(resolved.await);
        }
        Ok(Workplace {
            session: session.to_owned(),
            host,
            folder,
            folders,
        })
    }

    async fn list_session_files(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        profile: &str,
        asked: &HomeGatewaySessionFiles,
    ) -> Result<HomeGatewaySessionFilesResult, String> {
        let place = self.workplace(profile, &asked.session_id).await?;
        self.record_files_on_screen(ctx, &place).await;
        let listed = self.store.session_files(&place.session).await;
        let listed = listed.map_err(|err| err.to_string())?;
        let mut shown = self.shown_to_phone(profile, &place, listed).await;
        let mut more = shown.len() > LISTED;
        if !place.host.is_empty() {
            shown.truncate(LISTED);
            let paths = shown.iter().map(|file| file.path.clone()).collect();
            if let Ok(missing) = self.missing_on(ctx, &place.host, paths).await {
                shown.retain(|file| !missing.contains(&file.path));
            }
        }
        more &= !shown.is_empty();
        Ok(HomeGatewaySessionFilesResult {
            folder: place.folder,
            files: shown.into_iter().take(LISTED).map(file_for_phone).collect(),
            more,
            ..HomeGatewaySessionFilesResult::new()
        })
    }

    /// What the session shows now: the last rows of its terminal, or its chat's last reply.
    async fn text_on_screen(self: &Arc<Self>, ctx: &CancelCtx, session: &str) -> Option<String> {
        let terminal = self.primary_terminal(session).await;
        if terminal.is_empty() {
            let last = MonitorLastAssistantMessage {
                session_id: SessionID::new(session),
                ..MonitorLastAssistantMessage::new()
            };
            let last: Result<MonitorLastAssistantResult, PartError> = self.call(ctx, last).await;
            return last.ok().map(|last| last.text);
        }
        let read = TerminalReadTextMessage {
            terminal_id: terminal,
            mode: attn_protocol::TerminalReadMode::Scrollback,
            lines: READ_ROWS,
            ..TerminalReadTextMessage::new()
        };
        let read: Result<TerminalText, PartError> = self.call(ctx, read).await;
        read.ok().map(|read| read.text)
    }

    /// Keeps the files that the session names on its screen, before they leave a terminal's scrollback, and before the
    /// report of a chat's reply that has just ended is here.
    async fn record_files_on_screen(self: &Arc<Self>, ctx: &CancelCtx, place: &Workplace) {
        let (soon, _done) = ctx.with_timeout(READ_TIME);
        let Some(text) = self.text_on_screen(&soon, &place.session).await else {
            return;
        };
        let (folder, is_here) = (place.folder.clone(), place.host.is_empty());
        let named = files::outside(move |fs| {
            let home = config::user_home_dir().filter(|_| is_here);
            let mut named = named_paths(&text, &folder, &home.unwrap_or_default(), LOOKED_UP);
            if is_here {
                named.retain(|path| fs.metadata(path).is_ok_and(|info| info.is_file()));
            }
            named
        });
        let mut named = named.await;
        if !is_here {
            let Ok(missing) = self.missing_on(&soon, &place.host, named.clone()).await else {
                return;
            };
            named.retain(|path| !missing.contains(path));
        }
        let machine = self.machine_for(&place.host).id().to_owned();
        let (session, now) = (&place.session, self.clock.wall());
        let record =
            self.store
                .record_session_files(session, &machine, named, SessionFileUse::Named, now);
        record.await;
    }

    async fn missing_on(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        host: &str,
        paths: Vec<String>,
    ) -> Result<HashSet<String>, PartError> {
        let (soon, _done) = ctx.with_timeout(READ_TIME);
        let ask = FindMissingFilesMessage {
            host: Some(host.to_owned()),
            paths,
            ..FindMissingFilesMessage::default()
        };
        let found: MissingFiles = self.call(&soon, ask).await?;
        Ok(found.missing.into_iter().collect())
    }

    /// Those of a session's files that a phone may open. On the home, only those that are there.
    async fn shown_to_phone(
        &self,
        profile: &str,
        place: &Workplace,
        mut listed: Vec<SessionFile>,
    ) -> Vec<SessionFile> {
        let folders = place.folders.clone();
        listed.retain(|file| !is_hidden(&file.path, &folders));
        if !place.host.is_empty() {
            return listed;
        }
        let others = self.notebooks_of_others(profile).await;
        let shown = files::outside(move |fs| {
            listed.retain(|file| {
                fs.metadata(&file.path).is_ok_and(|info| info.is_file())
                    && refusal_of(fs, &file.path, &folders).is_none()
                    && !others.hold(fs, &file.path)
            });
            listed
        });
        shown.await
    }

    /// The file at a path that a session of the profile showed or named, or why a phone does not get it.
    pub async fn session_file(
        &self,
        profile: &str,
        session: &str,
        path: &str,
    ) -> Result<LinkedFile, String> {
        let place = self.workplace(profile, session).await?;
        let is_shown = self.store.has_session_file(session, path).await;
        if !is_shown.map_err(|err| err.to_string())? {
            return Err(NOT_SHOWN.into());
        }
        if let Some(refusal) = self.refusal_in(&place, path).await {
            return Err(refusal.into());
        }
        if place.host.is_empty() {
            self.refuse_other_profiles_notebook(profile, path).await?;
        }
        Ok(LinkedFile {
            host: place.host,
            path: path.to_owned(),
        })
    }

    async fn refusal_in(&self, place: &Workplace, path: &str) -> Option<&'static str> {
        if !place.host.is_empty() {
            return is_hidden(path, &place.folders).then_some(HIDDEN);
        }
        let (path, folders) = (path.to_owned(), place.folders.clone());
        files::outside(move |fs| refusal_of(fs, &path, &folders)).await
    }

    /// Refuses an open file of a session whose path turned out to lead to a hidden file, or out of the session's folder.
    pub async fn refuse_link_outside(
        &self,
        profile: &str,
        session: &str,
        path: &str,
        info: &Info,
    ) -> Result<(), Error> {
        let place = self.workplace(profile, session).await?;
        if info.resolved.is_empty() {
            if place.host.is_empty() {
                return Ok(());
            }
            let name = self.outpost_name(&place.host).await;
            let why = format!(
                "{name} runs an attn that cannot say where a path leads; update attn on {name}"
            );
            return Err(why.into());
        }
        let folders = &place.folders;
        let is_in_folder = is_within(path, folders);
        let is_linked = is_within(&info.last_link, folders)
            || info.last_link == path
            || info.last_link == info.path;
        if is_in_folder && !is_linked {
            return Ok(());
        }
        if is_hidden(&info.resolved, folders) {
            return Err(Error::Other(HIDDEN.into()));
        }
        match is_linked && !is_within(&info.resolved, folders) {
            true => Err(Error::Other(LEADS_OUT.into())),
            false => Ok(()),
        }
    }

    /// Keeps the file of a link that a phone followed in a chat, so that comments can name it by its path. None for a file
    /// that a phone gets by no other way than that link.
    pub async fn keep_followed_link(
        &self,
        profile: &str,
        session: &str,
        path: &str,
    ) -> Option<String> {
        let place = self.workplace(profile, session).await.ok()?;
        if self.refusal_in(&place, path).await.is_some() {
            return None;
        }
        let machine = self.machine_for(&place.host).id().to_owned();
        let (paths, now) = (vec![path.to_owned()], self.clock.wall());
        self.store
            .record_session_files(session, &machine, paths, SessionFileUse::Named, now)
            .await;
        Some(path.to_owned())
    }
}
