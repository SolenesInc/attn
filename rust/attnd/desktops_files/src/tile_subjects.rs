//! What a tile shows, as the commands that act on it name it and as a person reads it.

use attn_foundation::command::{Caller, HandlerError, refuse};
use attn_garden::layouttree::*;
use attn_rt::gojson;
use attn_rt::golang::filepath;

use crate::desktop_tiles::artifact_of_link;
use crate::prelude::*;
use crate::tile_kinds::{NotebookTile, TILE_KIND_CHAT, TILE_KIND_TERMINAL};
use attnd_base::desktops_files::tile_commands::PlacedTile;
use attnd_base::desktops_files::tile_subjects::session_display_name;
use attnd_base::modules::module_source::module_tile_of;
use attnd_base::modules::surface_session::parse_surface_tile_params;
use attnd_base::sessions::launch_request::name_after_repository;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;

const CODE_SHOWS_NOTHING: &str = "shows_nothing";

const CODE_OTHER_MACHINE: &str = "other_machine";

pub fn notebook_file_of(params: &str) -> NotebookTile {
    let shown: Option<Option<NotebookTile>> = gojson::read(params.as_bytes());
    match shown {
        Some(shown) => shown.unwrap_or_default(),
        None => NotebookTile {
            path: params.into(),
            ..NotebookTile::default()
        },
    }
}

fn shows_nothing(tile: &PlacedTile, what: &str) -> HandlerError {
    refuse(CODE_SHOWS_NOTHING, format!("{} {what}", tile.name)).into()
}

#[methods]
impl Daemon {
    /// What the tile shows, as an argument of a command names it.
    pub(super) async fn tile_subject(
        &self,
        caller: &Caller,
        tile: &PlacedTile,
    ) -> Result<String, HandlerError> {
        match tile.kind.as_str() {
            TILE_KIND_TERMINAL if tile.pane.runtime_id.is_empty() => {
                Err(shows_nothing(tile, "shows no terminal yet"))
            }
            TILE_KIND_TERMINAL => Ok(tile.pane.runtime_id.clone()),
            TILE_KIND_CHAT => Ok(tile.pane.session_id.as_str().to_owned()),
            TILE_KIND_BROWSER => Ok(tile.name.clone()),
            TILE_KIND_SEED => Ok(tile.params.clone()),
            TILE_KIND_ARTIFACT => Ok(artifact_of_link(&tile.params).into()),
            TILE_KIND_SURFACE => Ok(parse_surface_tile_params(&tile.params)?.surface),
            TILE_KIND_MARKDOWN => {
                let document = self.file_tile_document(&tile.params)?;
                self.require_on_callers_machine(caller, tile, &document.host)
                    .await?;
                Ok(document.path)
            }
            TILE_KIND_NOTEBOOK => self.shown_notebook_file(caller, tile).await,
            _ => Err(shows_nothing(tile, "shows nothing that a command can name")),
        }
    }

    pub(super) async fn tile_title(&self, tile: &PlacedTile) -> String {
        let store = self.store.for_profile(&tile.profile_id);
        let title = match tile.kind.as_str() {
            TILE_KIND_TERMINAL | TILE_KIND_CHAT => {
                let id = tile.pane.session_id.as_str();
                let Some(mut session) = store.session(id).await else {
                    return tile.pane.title.clone();
                };
                name_after_repository(&mut session, self.store.session_launch(id).await.as_ref());
                return session_display_name(&session);
            }
            TILE_KIND_SEED => {
                let seed = self.read_seed(&tile.params).await;
                seed.ok().map(|(seed, _)| seed.title)
            }
            TILE_KIND_ARTIFACT => {
                let artifact = store.artifact(artifact_of_link(&tile.params)).await;
                artifact.ok().map(|artifact| artifact.name)
            }
            TILE_KIND_SURFACE => parse_surface_tile_params(&tile.params)
                .ok()
                .map(|shown| shown.title),
            TILE_KIND_MODULE => {
                let bots = store.bots().await.unwrap_or_default();
                module_tile_of(&tile.params).map(|shown| shown.title(&bots))
            }
            TILE_KIND_MARKDOWN => {
                let document = self.file_tile_document(&tile.params).ok();
                document.map(|document| filepath::base(&document.path).into())
            }
            TILE_KIND_NOTEBOOK => match notebook_file_of(&tile.params).path {
                path if path.is_empty() => Some("Notebook".into()),
                path => Some(path),
            },
            TILE_KIND_MACHINES => Some("Machines".into()),
            _ => None,
        };
        title.unwrap_or_else(|| tile.params.clone())
    }

    async fn shown_notebook_file(
        &self,
        caller: &Caller,
        tile: &PlacedTile,
    ) -> Result<String, HandlerError> {
        let mut shown = notebook_file_of(&tile.params);
        if shown.path.is_empty() {
            return Err(shows_nothing(tile, "shows no file yet"));
        }
        if shown.root.is_empty() {
            shown.root = self.notebook_root(&tile.profile_id).await?;
        }
        let host = self.machine_for(&shown.host);
        self.require_on_callers_machine(caller, tile, host.outpost())
            .await?;
        Ok(filepath::join(&[&shown.root, &shown.path]))
    }

    async fn require_on_callers_machine(
        &self,
        caller: &Caller,
        tile: &PlacedTile,
        host: &str,
    ) -> Result<(), HandlerError> {
        let store = self.store.for_profile(&tile.profile_id);
        let session = store.session(caller.session.trim()).await;
        let callers = match session {
            Some(session) => {
                let machine = self.machine_for(session.host.as_deref().unwrap_or_default());
                machine.outpost().to_owned()
            }
            None => String::new(),
        };
        if callers == host {
            return Ok(());
        }
        let reason = format!(
            "{} shows a file of another machine, and the {{attn doc}} commands read and write only files of the machine you run on",
            tile.name
        );
        Err(refuse(CODE_OTHER_MACHINE, reason).into())
    }
}
