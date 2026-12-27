//! The `surface` commands, with which an agent opens, reads, closes and uses a surface.

use std::sync::Arc;

use attn_foundation::command::{
    CODE_BAD_VALUE, CODE_NO_TARGET, CODE_NOT_FOUND, CODE_NOT_SHOWN, Caller, HandlerError,
    SurfaceCloseArgs, SurfaceGuideArgs, SurfaceLsArgs, SurfaceOpenArgs, SurfacePressArgs,
    SurfaceReadArgs, SurfaceShotArgs, Then, TilePressArgs, refuse, usage,
};
use attn_foundation::setting::{MODULES_ENABLED, SURFACES_ENABLED};
use attn_garden::layouttree::{TILE_KIND_MODULE, TILE_KIND_SURFACE};
use attn_modules::modules::{Error, Place};
use attn_modules::surface;
use attn_modules::surface::{Refusal, Surface};
use attn_protocol::{
    SurfaceCloseResult, SurfaceListResult, SurfaceListing, SurfaceOpenResult, SurfacePressResult,
    SurfaceReadResult, SurfaceRefusal, SurfaceShotResult, TileDocument, TileDocumentReadMessage,
    TileRequestMessage, TileResultMessage,
};
use attn_rt::CancelCtx;
use attn_rt::golang::filepath;
use attn_store::StoreError;

use crate::module_source::filled;
use crate::prelude::*;
use crate::surface_session::{SurfaceKey, or, surface_address, surface_meta_changes};
use attnd_base::desktops_files::caller_paths::{caller_destination, caller_file};
use attnd_base::desktops_files::tile_commands::PlacedTile;
use attnd_base::desktops_files::tile_requests::tile_press_request;
use attnd_base::modules::module_source::module_tile_of;
use attnd_base::modules::surface_session::parse_surface_tile_params;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;
use attnd_state::modules::surface_session::{SessionSurface, SessionSurfaces};

pub fn register(f: &mut Features) {
    f.catalog("surface guide", Daemon::run_surface_guide);
    f.catalog("surface open", Daemon::run_surface_open);
    f.catalog("surface ls", Daemon::run_surface_ls);
    f.catalog("surface read", Daemon::run_surface_read);
    f.catalog("surface shot", Daemon::run_surface_shot);
    f.catalog("surface press", Daemon::run_surface_press);
    f.catalog("surface close", Daemon::run_surface_close);
}

/// The surface that a file holds.
pub struct SurfaceFile {
    path: String,
    host: String,
    frames: Vec<surface::Frame>,
    title: String,
}

fn default_title(path: &str) -> String {
    let base = filepath::base(path);
    let suffixes = [".surface.jsonl", ".surface.json", ".jsonl", ".json"];
    let mut cut = suffixes.iter().filter_map(|end| base.strip_suffix(end));
    let trimmed = cut.find(|trimmed| !trimmed.is_empty());
    trimmed.unwrap_or(base).to_owned()
}

fn wire_refusals(refused: Vec<Refusal>) -> Option<Vec<SurfaceRefusal>> {
    let refused = refused.into_iter().map(|refused| SurfaceRefusal {
        op: refused.op.map(|op| op as i64),
        id: filled(&refused.id),
        reason: refused.reason,
    });
    Some(refused.collect::<Vec<_>>()).filter(|refused| !refused.is_empty())
}

fn shows_surface(placed: &PlacedTile, target: &str) -> bool {
    match (target.split_once('/'), placed.kind.as_str()) {
        (Some((module, screen)), TILE_KIND_MODULE) => {
            let tile = module_tile_of(&placed.params);
            tile.is_some_and(|tile| tile.module == module && tile.screen == screen)
        }
        (None, TILE_KIND_SURFACE) => {
            parse_surface_tile_params(&placed.params).is_ok_and(|tile| tile.surface == target)
        }
        _ => false,
    }
}

#[methods]
impl Daemon {
    async fn run_surface_guide(
        self: Arc<Self>,
        _: CancelCtx,
        _: Caller,
        a: SurfaceGuideArgs,
    ) -> Result<Then, HandlerError> {
        if !self.on(&SURFACES_ENABLED) {
            return Err(SURFACES_ENABLED.refusal().into());
        }
        match a.part.as_str() {
            "" => Then::teach(surface::guide()),
            "kinds" => Then::teach(surface::reference()),
            part => {
                let reason =
                    format!("the surface guide has no part {part}; pass kinds or leave it out");
                Err(refuse(CODE_NOT_FOUND, reason).into())
            }
        }
    }

    async fn read_surface_file(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        caller: &Caller,
        profile: &str,
        path: &str,
    ) -> Result<SurfaceFile, HandlerError> {
        let path = self.caller_path(ctx, caller, caller_file("path", path));
        let (path, _) = path.await?;
        let host = self.origin_host(ctx);
        let read = TileDocumentReadMessage {
            path: path.clone(),
            profile_id: profile.into(),
            host: filled(&host),
            ..TileDocumentReadMessage::default()
        };
        let doc: TileDocument = match self.call(ctx, read).await {
            Ok(doc) => doc,
            Err(err) => return Err(self.tile_document_error(&host, &err).await.into()),
        };
        if let Some(reason) = doc.error {
            return Err(refuse(CODE_NOT_FOUND, reason).into());
        }
        let parsed = surface::parse_input(doc.content.as_bytes());
        let (frames, title) =
            parsed.map_err(|err| refuse(CODE_BAD_VALUE, format!("{path}: {err}")))?;
        Ok(SurfaceFile {
            path,
            host,
            frames,
            title,
        })
    }

    async fn run_surface_open(
        self: Arc<Self>,
        ctx: CancelCtx,
        caller: Caller,
        a: SurfaceOpenArgs,
    ) -> Result<Then, HandlerError> {
        let profile = self.surfaces_profile(&caller).await?.id;
        if a.path.trim().is_empty() {
            let how =
                "pass a surface file path (or pipe lines into {attn surface open} on the CLI)";
            return Err(usage(how).into());
        }
        let file = self.read_surface_file(&ctx, &caller, &profile, &a.path);
        let file = file.await?;
        let session = caller.session.trim();
        if session.is_empty() {
            let reason = "opening a surface file requires a calling session; pass --session or run from an attn session";
            return Err(refuse(CODE_NO_TARGET, reason).into());
        }
        let location = self.current_agent_in_profile(session, &profile).await?;
        let from_path = default_title(&file.path);
        let title = or(or(a.title.trim(), file.title.trim()), &from_path);
        let created = a.id.is_empty();
        let id = match created {
            false => a.id,
            true => SessionSurfaces::add(
                &mut self.modules.surfaces.0.lock(),
                SessionSurface {
                    profile: profile.clone(),
                    session: session.into(),
                    title: title.into(),
                    ..SessionSurface::default()
                },
            ),
        };
        let key = SurfaceKey { profile, id };
        let drawn = self.with_surface(&key, |s| {
            if !a.title.is_empty() || !file.title.is_empty() {
                s.title = title.into();
            }
            s.host.clone_from(&file.host);
            let refused = surface::apply_frames(&mut s.tree, &file.frames);
            s.tree.resolve_media(&filepath::dir(&file.path));
            let mut changes = s.tree.changes(&key.id);
            changes.extend(surface_meta_changes(&key.id, &s.title, &s.host));
            s.tree.commit();
            (refused, changes, s.tree.count(), s.title.clone())
        });
        let (refused, changes, nodes, title) = drawn?;
        let agent = location.session.clone();
        let opened =
            self.open_surface_tile(&key, &title, &file.host, &agent, location, !a.no_focus);
        let (desktop_id, tile_id) = match opened.await {
            Ok(opened) => opened,
            Err(err) => {
                if created {
                    self.modules.surfaces.0.lock().remove(&key.id);
                }
                return Err(err.into());
            }
        };
        self.place_surface_tile(&key, &desktop_id, &tile_id);
        self.broadcast_surface_changes(&key, changes);
        Then::answer(&SurfaceOpenResult {
            address: surface_address(&key.id),
            surface: key.id,
            title: filled(&title),
            desktop_id,
            tile_id,
            nodes: nodes as i64,
            refused: wire_refusals(refused),
        })
    }

    async fn run_surface_ls(
        self: Arc<Self>,
        _: CancelCtx,
        caller: Caller,
        _: SurfaceLsArgs,
    ) -> Result<Then, HandlerError> {
        let profile = self.surfaces_profile(&caller).await?.id;
        let surfaces = self.modules.surfaces.0.lock();
        let of_profile = surfaces.iter().filter(|(_, s)| s.profile == profile);
        let surfaces = of_profile.map(|(id, s)| SurfaceListing {
            surface: id.clone(),
            title: filled(&s.title),
            address: surface_address(id),
            nodes: s.tree.count() as i64,
            session_id: filled(&s.session),
            desktop_id: filled(&s.desktop),
            tile_id: filled(&s.tile),
            streaming: s.stream.is_some().then_some(true),
        });
        Then::answer(&SurfaceListResult {
            surfaces: surfaces.collect(),
        })
    }

    async fn run_surface_read(
        self: Arc<Self>,
        ctx: CancelCtx,
        caller: Caller,
        a: SurfaceReadArgs,
    ) -> Result<Then, HandlerError> {
        let profile = self.surfaces_profile(&caller).await?.id;
        if !a.path.is_empty() {
            let file = self.read_surface_file(&ctx, &caller, &profile, &a.path);
            let file = file.await?;
            let mut tree = Surface::load(None);
            let refused = surface::apply_frames(&mut tree, &file.frames);
            return Then::answer(&SurfaceReadResult {
                surface: filepath::base(&file.path).into(),
                title: filled(&file.title),
                plain: surface::plain(&tree),
                nodes: tree.count() as i64,
                refused: wire_refusals(refused),
                ..SurfaceReadResult::default()
            });
        }
        if let Some((module, data)) = a.surface.split_once('/') {
            if !self.on(&MODULES_ENABLED) {
                return Err(MODULES_ENABLED.refusal().into());
            }
            let manifest = self.running_module(&profile, module).await?.manifest;
            if !manifest.surface(data) {
                let reason = format!("{module} has no surface {data}");
                return Err(refuse(CODE_NOT_FOUND, reason).into());
            }
            let data = data.to_owned();
            let read = self.with_module_data(move |d, fs, trees| {
                let tree = trees.tree(d, fs, &profile, &manifest)?;
                Ok::<_, Error>(Surface::load(tree.get(&[data.as_str(), "nodes"])))
            });
            let tree = read.await?;
            return Then::answer(&SurfaceReadResult {
                plain: surface::plain(&tree),
                nodes: tree.count() as i64,
                surface: a.surface,
                ..SurfaceReadResult::default()
            });
        }
        if a.surface.is_empty() {
            let reason = "pass a surface id, <module>/<surface>, or --path <file>";
            return Err(refuse(CODE_NO_TARGET, reason).into());
        }
        let key = SurfaceKey {
            profile,
            id: a.surface,
        };
        let mut read = self.with_surface(&key, |s| SurfaceReadResult {
            surface: key.id.clone(),
            title: filled(&s.title),
            plain: surface::plain(&s.tree),
            nodes: s.tree.count() as i64,
            answers: s
                .answers
                .clone()
                .map(|answers| answers.into_iter().collect()),
            ..SurfaceReadResult::default()
        })?;
        let tiles = self.surface_tiles(&key.profile, &key.id).await?;
        read.shown = Some(!tiles.is_empty());
        Then::answer(&read)
    }

    async fn run_surface_close(
        self: Arc<Self>,
        _: CancelCtx,
        caller: Caller,
        a: SurfaceCloseArgs,
    ) -> Result<Then, HandlerError> {
        let key = SurfaceKey {
            profile: self.surfaces_profile(&caller).await?.id,
            id: a.surface,
        };
        self.with_surface(&key, |_| ())?;
        self.close_session_surface(&key).await;
        Then::answer(&SurfaceCloseResult {
            surface: key.id,
            closed: true,
        })
    }

    async fn surface_tile_profile(
        &self,
        caller: &Caller,
        target: &str,
    ) -> Result<String, HandlerError> {
        if !target.contains('/') {
            return Ok(self.surfaces_profile(caller).await?.id);
        }
        if !self.on(&MODULES_ENABLED) {
            return Err(MODULES_ENABLED.refusal().into());
        }
        let profile = self.resolve_garden_profile(&caller.session, &caller.profile, "");
        Ok(profile.await?.id)
    }

    async fn run_surface_shot(
        self: Arc<Self>,
        ctx: CancelCtx,
        caller: Caller,
        a: SurfaceShotArgs,
    ) -> Result<Then, HandlerError> {
        let profile = self.surface_tile_profile(&caller, &a.surface).await?;
        let beside = format!("{}.shot.png", a.surface.replace('/', "-"));
        let to = caller_destination("to", or(&a.to, &beside));
        let (file, _) = self.caller_path(&ctx, &caller, to).await?;
        let request = TileRequestMessage {
            action: "shot".into(),
            ..TileRequestMessage::default()
        };
        let shown = self.ask_surface_tile(&profile, &a.surface, request).await?;
        let picture = shown.png.unwrap_or_default();
        let (width, height) = self.save_shot(&ctx, &file, picture).await?;
        Then::answer(&SurfaceShotResult {
            file,
            width,
            height,
        })
    }

    async fn run_surface_press(
        self: Arc<Self>,
        _: CancelCtx,
        caller: Caller,
        a: SurfacePressArgs,
    ) -> Result<Then, HandlerError> {
        let profile = self.surface_tile_profile(&caller, &a.surface).await?;
        let mut request = tile_press_request(TilePressArgs {
            keys: a.keys,
            hover: a.hover,
            at: a.at,
            from: a.from,
            to: a.to,
            ..TilePressArgs::default()
        })?;
        request.agent = self.presser(&caller).await;
        let pressed = self.ask_surface_tile(&profile, &a.surface, request).await?;
        Then::answer(&SurfacePressResult {
            missed: pressed.missed.filter(|missed| !missed.is_empty()),
        })
    }

    /// The tiles that show the surface, or the screen of a module that is written <module>/<screen>.
    pub(super) async fn surface_tiles(
        &self,
        profile: &str,
        target: &str,
    ) -> Result<Vec<PlacedTile>, StoreError> {
        let mut tiles = self.placed_tiles(profile).await?;
        tiles.retain(|tile| shows_surface(tile, target));
        Ok(tiles)
    }

    async fn no_surface_tile(&self, profile: &str, target: &str) -> HandlerError {
        if !target.contains('/') {
            let reason = format!(
                "no tile shows surface {target}; open it again with {{attn surface open}}, passing its file and the id {target}"
            );
            return refuse(CODE_NOT_SHOWN, reason).into();
        }
        let screen = match self.module_screen_named(profile, target).await {
            Ok(screen) => screen,
            Err(err) => return err,
        };
        let place = match screen.place {
            Place::TitleBar => "in the title bar",
            Place::Shelf => "as the title bar's shelf",
            Place::Chat => "in a chat card",
            Place::Tile | Place::Sidebar => {
                let reason = format!(
                    "no tile shows {target}; put it in one with {{attn module open}}, then try again"
                );
                return refuse(CODE_NOT_SHOWN, reason).into();
            }
        };
        let reason = format!(
            "{target} draws {place}, so no tile shows it and attn cannot picture or press it. Check its problems with {{attn module show}} instead"
        );
        refuse(CODE_NOT_SHOWN, reason).into()
    }

    async fn ask_surface_tile(
        &self,
        profile: &str,
        target: &str,
        request: TileRequestMessage,
    ) -> Result<TileResultMessage, HandlerError> {
        if target.contains('/') {
            self.module_screen_named(profile, target).await?;
        } else {
            let key = SurfaceKey {
                profile: profile.into(),
                id: target.into(),
            };
            self.with_surface(&key, |_| ())?;
        }
        let tiles = self.surface_tiles(profile, target).await?;
        if tiles.is_empty() {
            return Err(self.no_surface_tile(profile, target).await);
        }
        let asked = self.ask_placed_tiles(profile, target, &tiles, request);
        Ok(asked.await?)
    }
}
