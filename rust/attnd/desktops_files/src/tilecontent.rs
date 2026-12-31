//! The files and seeds that tiles show, and opening them.

use std::sync::Arc;
use std::time::SystemTime;

use attn_foundation::command::{CODE_NO_TARGET, Caller, HandlerError, OpenArgs, Then, refuse};
use attn_foundation::filetypes;
use attn_foundation::setting::{MODULES_ENABLED, OPEN_SENT_FILES_ENABLED};
use attn_foundation::who::Party;
use attn_garden::layouttree;
use attn_garden::layouttree::{Node, TILE_KIND_MARKDOWN, TILE_KIND_NOTEBOOK, TILE_KIND_SEED};
use attn_garden::profiles::Desktop;
use attn_protocol::{
    OpenMarkdownMessage, OpenMarkdownResultMessage, OpenResult, OpenSeedMessage,
    OpenSeedResultMessage, OpenSentFilesMessage, ProfileID, ProfileRef, Response, ReviewProblem,
    SessionID, TileDocument as Answered, TileDocumentReadMessage,
};
use attn_rt::files::outside;
use attn_rt::golang::filepath;
use attn_rt::receive::{From, Holds, Recovery, Refusal, Rules, SocketCaller, within_profile};
use attn_rt::{CancelCtx, gojson, golang};
use attn_store::{FILE_ACTIVITY_OPENED, FileActivity, SessionFileUse, StoreError};
use serde::Serialize;

use crate::prelude::*;
use crate::tile_subjects::notebook_file_of;
use attnd_base::daemon::command_scope::profile_asked;
use attnd_base::desktops_files::agent_tiles::{AgentLocation, AgentTile};
use attnd_base::desktops_files::caller_paths::{caller_file, explain};
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;
use attnd_state::desktops_files::tilecontent::TileDocument;

const SEED_TILE_ID_PREFIX: &str = "tile-seed-";

macro_rules! may_open_markdown {
    () => {
        within_profile(|d: &Daemon, profile, m: &OpenMarkdownMessage| {
            Box::pin(async move {
                let session = m.session_id.as_ref().map_or("", SessionID::as_str);
                d.require_session_in_profile(profile, session).await
            })
        })
    };
}

macro_rules! may_open_seed {
    () => {
        within_profile(|d: &Daemon, profile, m: &OpenSeedMessage| {
            Box::pin(async move {
                let asked = profile_asked(&m.profile_id);
                d.require_client_profile(profile, asked).await?;
                let session = m.session_id.as_ref().map_or("", SessionID::as_str);
                d.require_session_in_profile(profile, session).await?;
                d.require_seed_ref_in_profile(profile, Some(&m.seed_id), true)
                    .await
            })
        })
    };
}

pub fn register(f: &mut Features) {
    f.commands.app(
        Daemon::open_markdown_for_app,
        Holds,
        may_open_markdown!(),
        Recovery::Refused,
        Rules {
            refuses: Some(
                |d, client, m: &OpenMarkdownMessage, refusal| match refusal {
                    Refusal::Recovering => {
                        d.send_command_error(client, "open_markdown", refusal.reason())
                    }
                    Refusal::Denied(denied) => {
                        let refused = OpenMarkdownResultMessage {
                            request_id: m.request_id.clone(),
                            path: m.path.clone(),
                            error: Some(denied.reason.clone()),
                            ..OpenMarkdownResultMessage::default()
                        };
                        d.send_to_client(client, &refused);
                    }
                },
            ),
            ..Rules::default()
        },
    );
    f.commands.app(
        Daemon::open_seed_for_app,
        Holds,
        may_open_seed!(),
        Recovery::Served,
        Rules {
            refuses: Some(|d, client, m: &OpenSeedMessage, refusal| {
                let refused = OpenSeedResultMessage {
                    request_id: m.request_id.clone(),
                    seed_id: m.seed_id.trim().into(),
                    error: Some(refusal.reason().into()),
                    ..OpenSeedResultMessage::default()
                };
                d.send_to_client(client, &refused);
            }),
            ..Rules::default()
        },
    );
    f.commands.socket(
        Daemon::open_markdown,
        may_open_markdown!(),
        Recovery::Served,
    );
    f.commands
        .socket(Daemon::open_seed, may_open_seed!(), Recovery::Served);
    f.commands.socket(
        Daemon::open_sent_files,
        within_profile(|d: &Daemon, profile, m: &OpenSentFilesMessage| {
            Box::pin(async move {
                let session = m.session_id.as_ref().map_or("", SessionID::as_str);
                d.require_session_in_profile(profile, session).await?;
                let terminal = m
                    .terminal_id
                    .as_ref()
                    .map_or("", attn_protocol::TerminalID::as_str);
                d.require_terminal_in_profile(profile, terminal).await
            })
        }),
        Recovery::Served,
    );
    f.catalog_legacy("open", Daemon::run_open);
}

fn answered(done: Result<Option<Vec<ReviewProblem>>, String>) -> Response {
    match done {
        Ok(review_problems) => Response {
            ok: true,
            review_problems,
            ..Response::default()
        },
        Err(err) => Response {
            error: Some(err),
            ..Response::default()
        },
    }
}

/// Where a tile was opened.
pub struct OpenedTile {
    desktop: String,
    tile: String,
    problems: Option<Vec<ReviewProblem>>,
}

gojson::from_json! {
    #[derive(Serialize)]
    struct LocatedTileDocument {
        #[serde(skip_serializing_if = "String::is_empty")]
        host: String,
        path: String,
    }
}

gojson::to_json!(LocatedTileDocument);

#[methods]
impl Daemon {
    pub(super) fn file_tile_document(&self, params: &str) -> Result<TileDocument, String> {
        let params = params.trim();
        if params.is_empty() {
            return Err("the tile needs the path of its file in tile_params".into());
        }
        if !params.starts_with('{') {
            return Ok(TileDocument {
                path: params.into(),
                ..TileDocument::default()
            });
        }
        let located: Option<LocatedTileDocument> = gojson::read(params.as_bytes());
        let located = located.filter(|located| !located.path.is_empty());
        let located = located.ok_or_else(|| {
            format!("tile_params {params} are neither a path nor {{\"path\", ...}}")
        })?;
        Ok(TileDocument {
            host: self.machine_for(&located.host).outpost().into(),
            path: located.path,
            ..TileDocument::default()
        })
    }

    pub(super) fn same_tile_file(&self, shown: &str, wanted: &str) -> bool {
        let shown = self.file_tile_document(shown).ok();
        shown.is_some() && shown == self.file_tile_document(wanted).ok()
    }

    /// The file of another machine that an editor tile shows. The app reads one of this machine itself.
    pub(super) fn editor_tile_document(&self, profile: &str, params: &str) -> Option<TileDocument> {
        let shown = notebook_file_of(params);
        let host = self.machine_for(&shown.host).outpost().to_owned();
        (!host.is_empty() && !shown.path.is_empty()).then(|| TileDocument {
            host,
            path: filepath::join(&[&shown.root, &shown.path]),
            profile_id: profile.into(),
            editor: true,
        })
    }

    /// The desktop keeps the machine of a file by its id, so that the file stays the same one when the home moves.
    pub(super) fn stored_tile_params(&self, document: &TileDocument) -> String {
        let located = LocatedTileDocument {
            host: self.machine_for(&document.host).id().into(),
            path: document.path.clone(),
        };
        golang::json(&located).unwrap_or_default()
    }

    /// Shows the file at its new path in the tiles that show it.
    pub async fn move_file_tiles(
        &self,
        profile: &str,
        from: &str,
        to: &str,
    ) -> Result<(), StoreError> {
        let _opening = self.desktops_files.opening_tiles.lock().await;
        let store = self.store.for_profile(profile);
        let (_, desktops) = store.arrangement().await?;
        let params = self.stored_tile_params(&TileDocument {
            path: to.into(),
            ..TileDocument::default()
        });
        let mut moved = false;
        for desktop in desktops {
            for leaf in layouttree::tile_leaves(&desktop.tree) {
                if leaf.tile_kind != TILE_KIND_MARKDOWN
                    || !self.same_tile_file(&leaf.tile_params, from)
                {
                    continue;
                }
                let params = params.clone();
                let show = move |desktop: Desktop| {
                    let tree =
                        layouttree::update_tile_params(&desktop.tree, &leaf.tile_id, &params);
                    let tree = tree.unwrap_or_else(|| desktop.tree.clone());
                    Ok::<_, StoreError>(Desktop { tree, ..desktop })
                };
                store.edit_desktop_arrangement(&desktop.id, show).await?;
                moved = true;
            }
        }
        if moved {
            self.publish_arrangement_changed(profile).await;
        }
        Ok(())
    }

    /// The app gets the path alone for a file of this machine.
    fn wire_tile_params(&self, document: &TileDocument) -> String {
        if document.host.is_empty() {
            return document.path.clone();
        }
        self.stored_tile_params(document)
    }

    pub fn wire_tree(&self, mut tree: Node) -> Node {
        for leaf in layouttree::tile_leaves(&tree) {
            let params = match leaf.tile_kind.as_str() {
                TILE_KIND_MARKDOWN => {
                    let document = self.file_tile_document(&leaf.tile_params);
                    document
                        .ok()
                        .map(|document| self.wire_tile_params(&document))
                }
                TILE_KIND_NOTEBOOK => {
                    let shown = Some(notebook_file_of(&leaf.tile_params));
                    let elsewhere = shown.filter(|shown| !shown.host.is_empty());
                    elsewhere.and_then(|shown| self.located_notebook_params(shown).ok())
                }
                _ => None,
            };
            let updated = params
                .and_then(|params| layouttree::update_tile_params(&tree, &leaf.tile_id, &params));
            tree = updated.unwrap_or(tree);
        }
        tree
    }

    pub fn open_sent_files_enabled(&self) -> bool {
        self.on(&OPEN_SENT_FILES_ENABLED)
    }

    /// Writes what an open live document holds to its file, so that a tile that opens reads it.
    async fn flush_live_doc_for(self: &Arc<Self>, document: &TileDocument) {
        let TileDocument {
            host,
            path,
            profile_id,
            ..
        } = document;
        if let Ok(backing) = self.resolve_doc_backing(profile_id, host, path, "").await {
            let writing = self.with_open_live_doc(&backing, |actor| {
                Box::pin(async move { actor.write_out_now().await })
            });
            writing.await;
        }
    }

    async fn bump_local_tile_document(self: &Arc<Self>, path: &str) {
        let watch = &self.desktops_files.tile_documents;
        let changed = watch.bump(&[path.to_owned()]).await;
        self.report_tile_documents(changed).await;
    }

    pub(super) async fn is_brought(&self, path: &str) -> bool {
        let (cache, path) = (self.file_cache().clone(), path.to_owned());
        outside(move |fs| cache.holds(fs, &path)).await
    }

    fn opened_file(&self, location: &AgentLocation, host: &str, path: &str) -> FileActivity {
        FileActivity {
            profile_id: location.profile.clone(),
            host: self.machine_for(host).id().into(),
            path: path.into(),
            source: FILE_ACTIVITY_OPENED.into(),
            session_id: SessionID::new(&location.session),
            at: self.clock.wall(),
        }
    }

    /// A file that attn brought is no file that the user works on.
    pub(super) async fn record_opened_file(
        &self,
        location: &AgentLocation,
        host: &str,
        path: &str,
    ) {
        if !self.is_brought(path).await {
            let opened = self.opened_file(location, host, path);
            self.store
                .for_profile(&location.profile)
                .record_file_activity(opened)
                .await;
        }
    }

    async fn open_markdown_tile(
        self: &Arc<Self>,
        host: &str,
        path: &str,
        caller: &str,
        focus: bool,
        profile: &str,
    ) -> Result<OpenedTile, HandlerError> {
        let path = path.trim();
        if path.is_empty() {
            return Err("path is required".into());
        }
        if !filepath::is_abs(path) {
            return Err(format!("path must be absolute: {path}").into());
        }
        let location = self.current_agent_in_profile(caller, profile).await?;
        let host = self.machine_for(host).outpost().to_owned();
        let document = TileDocument {
            host: host.clone(),
            path: filepath::clean(path),
            profile_id: location.profile.clone(),
            editor: false,
        };
        self.flush_live_doc_for(&document).await;
        let read = TileDocumentReadMessage {
            path: document.path.clone(),
            profile_id: ProfileID::new(&document.profile_id),
            host: (!host.is_empty()).then(|| host.clone()),
            ..TileDocumentReadMessage::default()
        };
        let opened: Answered = match self.call(self.life.ctx(), read).await {
            Ok(opened) => opened,
            Err(err) => return Err(self.tile_document_error(&host, &err).await.into()),
        };
        if opened.not_found.unwrap_or_default() {
            return Err(self
                .tile_document_read_error(&host, &opened)
                .await
                .unwrap_or_default()
                .into());
        }
        let problems = opened.review.map(|review| review.problems);
        if host.is_empty() {
            self.bump_local_tile_document(&document.path).await;
        }
        let machine = self.machine_for(&host).id().to_owned();
        let tile = AgentTile {
            id: layouttree::markdown_tile_id(&machine, &document.path),
            kind: TILE_KIND_MARKDOWN.into(),
            params: self.stored_tile_params(&document),
            session: location.session.clone(),
        };
        self.record_opened_file(&location, &host, &document.path)
            .await;
        let _opening = self.desktops_files.opening_tiles.lock().await;
        let (desktop, tile) = self.open_agent_tile(location, &tile, focus).await?;
        Ok(OpenedTile {
            desktop: desktop.id,
            tile,
            problems: problems.filter(|problems| !problems.is_empty()),
        })
    }

    async fn open_seed_tile(
        &self,
        named: &str,
        caller: &str,
        standalone: bool,
        focus: bool,
        requested: &ProfileRef,
        selected: &str,
    ) -> Result<OpenedTile, HandlerError> {
        let (seed, _) = self.read_seed(named).await?;
        let profile = self
            .resolve_garden_profile(caller, requested, selected)
            .await?;
        if !selected.is_empty() && profile.id.as_str() != selected {
            let owner = self.store.get_profile(selected).await?;
            let (source, app) = (golang::quote(&profile.name), golang::quote(&owner.name));
            return Err(format!(
                "source session belongs to profile {source}; app belongs to profile {app}"
            )
            .into());
        }
        self.require_seed_in_profile(named, profile.id.as_str(), false)
            .await?;
        let location = match caller.is_empty() || standalone {
            true => AgentLocation {
                profile: profile.id.into_inner(),
                desktop: profile.current_desktop_id,
                ..AgentLocation::default()
            },
            false => self.agent_location(caller).await?,
        };
        let _opening = self.desktops_files.opening_tiles.lock().await;
        let tile = AgentTile {
            id: format!("{SEED_TILE_ID_PREFIX}{}", seed.id),
            kind: TILE_KIND_SEED.into(),
            session: self
                .seed_tile_session(seed.tender.as_ref(), &location)
                .await,
            params: seed.id,
        };
        let (desktop, tile) = self.open_agent_tile(location, &tile, focus).await?;
        Ok(OpenedTile {
            desktop: desktop.id,
            tile,
            problems: None,
        })
    }

    /// The session that tends the seed, when it runs in the profile, or the one that opens it.
    async fn seed_tile_session(&self, tender: Option<&Party>, location: &AgentLocation) -> String {
        if let Some(tender) = tender
            && let Some(session) = self.live_session_of(tender).await
        {
            let store = self.store.for_profile(&location.profile);
            if store.session(session.as_str()).await.is_some() {
                return session.into_inner();
            }
        }
        location.session.clone()
    }

    async fn run_open(
        self: Arc<Self>,
        ctx: CancelCtx,
        caller: Caller,
        args: OpenArgs,
    ) -> Result<Then, HandlerError> {
        let seed = args.seed.trim();
        if !seed.is_empty() {
            let (session, own) = (&caller.session, ProfileRef::new(&caller.profile));
            let opening = self.open_seed_tile(seed, session, false, false, &own, "");
            opening.await.map_err(|err| format!("open_seed: {err}"))?;
            return Then::answer(&OpenResult {
                opened: seed.into(),
                problems: None,
            });
        }
        if args.path.is_empty() {
            let missing = "missing <file.md|seed-id> argument";
            return Err(refuse(CODE_NO_TARGET, missing).into());
        }
        let asked = caller_file("path", &args.path);
        let (path, found) = self.caller_path(&ctx, &caller, asked).await?;
        let host = self.origin_host(&ctx);
        let now = self.clock.wall();
        if self.on(&MODULES_ENABLED) {
            let (session, profile) = (&caller.session, &caller.profile);
            let opening = self.open_in_chosen_tile(&ctx, &host, &path, session, profile);
            if opening.await.map_err(|err| format!("open: {err}"))? {
                self.record_shown_file(session, &host, &path, now).await;
                return Then::answer(&OpenResult {
                    opened: filepath::clean(&path),
                    problems: None,
                });
            }
        }
        let opening =
            self.open_markdown_tile(&host, &path, &caller.session, false, &caller.profile);
        let opened = opening.await;
        if opened.is_ok() {
            self.record_shown_file(&caller.session, &host, &path, now)
                .await;
        }
        let opened = opened.map_err(|err| format!("open_markdown: {err}").into());
        Then::answer(&OpenResult {
            opened: filepath::clean(&path),
            problems: explain(&found, opened)?.problems,
        })
    }

    async fn open_markdown(
        self: Arc<Self>,
        caller: SocketCaller,
        msg: OpenMarkdownMessage,
    ) -> Response {
        let named = msg.session_id.unwrap_or_default();
        let session = match named.is_empty() {
            true => caller.session.as_str(),
            false => named.as_str(),
        };
        let host = match self.origin_of(&caller.ctx) {
            Some(origin) => origin.host.clone(),
            None => msg.host.unwrap_or_default(),
        };
        let opening = self.open_markdown_tile(&host, &msg.path, session, false, &caller.profile);
        answered(match opening.await {
            Ok(opened) => {
                let (path, tile, desktop) = (msg.path.trim(), &opened.tile, &opened.desktop);
                self.logf(&format!(
                    "open_markdown: {path} as {tile} on desktop {desktop}"
                ));
                Ok(opened.problems)
            }
            Err(err) => Err(format!("open_markdown: {err}")),
        })
    }

    async fn open_seed(self: Arc<Self>, caller: SocketCaller, msg: OpenSeedMessage) -> Response {
        let session = msg.session_id.unwrap_or_default();
        let requested = msg.profile_id.unwrap_or_default();
        let standalone = msg.standalone.unwrap_or_default();
        let (seed, selected) = (&msg.seed_id, &caller.profile);
        let opening = self.open_seed_tile(
            seed,
            session.as_str(),
            standalone,
            false,
            &requested,
            selected,
        );
        answered(match opening.await {
            Ok(OpenedTile { desktop, tile, .. }) => {
                let seed = seed.trim();
                self.logf(&format!("open_seed: {seed} as {tile} on desktop {desktop}"));
                Ok(None)
            }
            Err(err) => Err(format!("open_seed: {err}")),
        })
    }

    async fn open_markdown_for_app(self: Arc<Self>, from: From<Self>, msg: OpenMarkdownMessage) {
        let client = &from.client;
        let request_id = msg.request_id.unwrap_or_default().trim().to_owned();
        let mut result = OpenMarkdownResultMessage {
            success: true,
            path: msg.path.trim().into(),
            request_id: (!request_id.is_empty()).then(|| request_id.clone()),
            ..OpenMarkdownResultMessage::default()
        };
        let host = msg.host.unwrap_or_default();
        let session = msg.session_id.unwrap_or_default();
        self.holding_arrangements(client, async {
            let opening =
                self.open_markdown_tile(&host, &msg.path, session.as_str(), true, &from.profile);
            match opening.await {
                Ok(OpenedTile { desktop, tile, .. }) => {
                    let path = &result.path;
                    self.logf(&format!(
                        "open_markdown(ws): {path} as {tile} on desktop {desktop}"
                    ));
                    (result.desktop_id, result.tile_id) = (Some(desktop), Some(tile));
                    self.send_arrangement(client, &request_id).await;
                }
                Err(err) => (result.success, result.error) = (false, Some(err.to_string())),
            }
            self.send_to_client(client, &result);
        })
        .await;
    }

    async fn open_seed_for_app(self: Arc<Self>, from: From<Self>, msg: OpenSeedMessage) {
        let client = &from.client;
        let mut result = OpenSeedResultMessage {
            success: true,
            seed_id: msg.seed_id.trim().into(),
            request_id: msg.request_id.clone(),
            ..OpenSeedResultMessage::default()
        };
        let session = msg.session_id.unwrap_or_default();
        let requested = msg.profile_id.unwrap_or_default();
        let standalone = msg.standalone.unwrap_or_default();
        self.holding_arrangements(client, async {
            let (seed, selected) = (&msg.seed_id, &from.profile);
            let opening = self.open_seed_tile(
                seed,
                session.as_str(),
                standalone,
                true,
                &requested,
                selected,
            );
            match opening.await {
                Ok(OpenedTile { desktop, tile, .. }) => {
                    let seed = &result.seed_id;
                    self.logf(&format!(
                        "open_seed(ws): {seed} as {tile} on desktop {desktop}"
                    ));
                    (result.desktop_id, result.tile_id) = (Some(desktop), Some(tile));
                    let request_id = msg.request_id.as_deref().unwrap_or_default();
                    self.send_arrangement(client, request_id).await;
                }
                Err(err) => (result.success, result.error) = (false, Some(err.to_string())),
            }
            self.send_to_client(client, &result);
        })
        .await;
    }

    async fn open_sent_files(
        self: Arc<Self>,
        caller: SocketCaller,
        msg: OpenSentFilesMessage,
    ) -> Response {
        let session = match (&msg.terminal_id, msg.session_id) {
            (Some(terminal), _) => self.session_in_terminal(terminal.as_str().trim()).await,
            (None, Some(session)) if !session.is_empty() => session.into_inner(),
            (None, _) => caller.session,
        };
        let mut paths = Vec::new();
        for path in &msg.paths {
            let path = path.trim();
            if !filetypes::MARKDOWN.contains(&filetypes::of(path).as_str()) {
                self.logf(&format!(
                    "open_sent_files: dropped {path} (no tile can show it)"
                ));
            } else if filepath::is_abs(path) {
                paths.push(filepath::clean(path));
            } else {
                self.logf(&format!("open_sent_files: path must be absolute: {path}"));
            }
        }
        if paths.is_empty() {
            return answered(Ok(None));
        }
        let now = self.clock.wall();
        if let Some(monitor) = self.session_monitor(&session) {
            let away = self.away_from_home(&session);
            if !monitor.report_sent_files(paths, now, away).await {
                return answered(Err("sent file monitor view was not applied".into()));
            }
            return answered(Ok(None));
        }
        for path in paths {
            self.receive_sent_file(&session, &path, now, &caller.profile)
                .await;
        }
        answered(Ok(None))
    }

    /// Opens a file that an agent sent, or remembers it when the user wants none opened.
    pub async fn receive_sent_file(
        self: &Arc<Self>,
        session: &str,
        path: &str,
        at: SystemTime,
        profile: &str,
    ) {
        let host = self.session_place(session).await.outpost().to_owned();
        self.record_shown_file(session, &host, path, at).await;
        if self.open_sent_files_enabled() {
            let opening = self.open_markdown_tile(&host, path, session, false, profile);
            match opening.await {
                Ok(OpenedTile { desktop, tile, .. }) => {
                    self.logf(&format!(
                        "open_sent_files: {path} as {tile} on desktop {desktop}"
                    ));
                    return;
                }
                Err(err) => self.logf(&format!("open_sent_files: {path}: {err}")),
            }
        }
        let sent = self
            .sent_file_activity(session, &host, path, at, profile)
            .await;
        self.store
            .for_profile(&sent.profile_id)
            .record_file_activity(sent)
            .await;
    }

    /// Remembers a file that the session itself opened for the user or sent.
    pub async fn record_shown_file(&self, session: &str, host: &str, path: &str, at: SystemTime) {
        let machine = self.machine_for(host).id().to_owned();
        let paths = vec![filepath::clean(path)];
        let shown = SessionFileUse::Shown;
        self.store
            .record_session_files(session, &machine, paths, shown, at)
            .await;
    }

    pub async fn sent_file_activity(
        &self,
        session: &str,
        host: &str,
        path: &str,
        at: SystemTime,
        profile: &str,
    ) -> FileActivity {
        let current = self.current_agent_in_profile(session, profile).await;
        let mut location = current.unwrap_or_else(|_| AgentLocation {
            session: session.into(),
            profile: profile.into(),
            ..AgentLocation::default()
        });
        if location.profile.is_empty() {
            let owner = self.store.session_profile_id(&location.session).await;
            location.profile = owner.unwrap_or_default().into_inner();
        }
        FileActivity {
            at,
            ..self.opened_file(&location, host, path)
        }
    }
}
