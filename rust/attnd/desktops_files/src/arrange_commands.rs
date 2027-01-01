//! The commands with which an agent arranges the user's desktops: `tile move` and `desktop rename`.

use std::sync::Arc;

use attn_foundation::command::{
    CODE_NOT_FOUND, Caller, CommandError, DesktopRenameArgs, HandlerError, Refusal, RefusalCode,
    Then, TileMoveArgs, as_refusal, usage,
};
use attn_garden::profiles::{Profile, desktop_label};
use attn_protocol::{DesktopRenameResult, TileMoveResult};
use attn_rt::CancelCtx;

use crate::prelude::*;
use attnd_base::desktops_files::tile_commands::PlacedTile;
use attnd_base::sessions::session_resolve::NotOneSession;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;

const SHELL: &str = "shell";

pub fn register(f: &mut Features) {
    f.catalog("tile move", Daemon::run_tile_move);
    f.catalog("desktop rename", Daemon::run_desktop_rename);
}

#[methods]
impl Daemon {
    async fn run_tile_move(
        self: Arc<Self>,
        _: CancelCtx,
        caller: Caller,
        args: TileMoveArgs,
    ) -> Result<Then, CommandError> {
        let moved = self.move_tile_as(&caller, &args).await;
        #[expect(
            clippy::disallowed_methods,
            reason = "calls legacy interface SessionsInterface::require_act_on_session"
        )]
        let moved = moved.map_err(|err| CommandError::from_legacy("move tile", err))?;
        Then::answer(&moved)
    }

    async fn run_desktop_rename(
        self: Arc<Self>,
        _: CancelCtx,
        caller: Caller,
        args: DesktopRenameArgs,
    ) -> Result<Then, CommandError> {
        let renamed = self.rename_desktop_as(&caller, &args).await;
        #[expect(
            clippy::disallowed_methods,
            reason = "calls legacy interface GardenInterface::resolve_garden_profile"
        )]
        let renamed = renamed.map_err(|err| CommandError::from_legacy("rename desktop", err))?;
        Then::answer(&renamed)
    }

    async fn move_tile_as(
        self: &Arc<Self>,
        caller: &Caller,
        args: &TileMoveArgs,
    ) -> Result<TileMoveResult, HandlerError> {
        let profile = self.tiles_profile(caller).await?;
        let named = match args.tile.trim() {
            "" if caller.session.is_empty() => {
                return Err(usage("{tile} is missing, and no session asks").into());
            }
            "" => caller.session.as_str(),
            named => named,
        };
        let tile = self.tile_or_tile_of_session(&profile, named).await?;
        self.require_may_move(caller, &profile, &tile).await?;
        let target = self.resolve_desktop_target(&profile, &args.desktop).await?;
        let store = self.store.for_profile(profile.id.as_str());
        let moved = store
            .move_tile_to_desktop(&tile.desktop_id, &tile.tile_id, &target)
            .await?;
        let leaves = &moved.leaf_move.moved;
        if !leaves.is_empty() {
            self.surface_tiles_moved(leaves);
            self.publish_arrangement(profile.id.as_str(), leaves).await;
        }
        let (_, desktops) = store.arrangement().await?;
        let target = moved.leaf_move.target;
        let arrived = moved.leaf_move.final_leaf_id;
        let placed = self.placed_tiles(profile.id.as_str()).await?;
        let listed = placed
            .into_iter()
            .find(|tile| tile.desktop_id == target.id && tile.tile_id == arrived);
        Ok(TileMoveResult {
            tile: listed.map_or(arrived, |tile| tile.name),
            desktop: desktop_label(&target, &desktops),
            desktop_id: target.id,
            from_desktop_id: (!leaves.is_empty()).then_some(tile.desktop_id),
            unchanged: leaves.is_empty().then_some(true),
            desktop_created: moved.created.then_some(true),
        })
    }

    /// The tile that the name or the id of a tile means, or the one tile that shows the session it means.
    async fn tile_or_tile_of_session(
        &self,
        profile: &Profile,
        named: &str,
    ) -> Result<PlacedTile, HandlerError> {
        let profile = profile.id.as_str();
        let no_tile = match self
            .named_tile(profile, named)
            .await
            .map_err(|err| as_refusal(&*err))
        {
            Ok(tile) => return Ok(tile),
            Err(refusal) if refusal.code == CODE_NOT_FOUND => refusal,
            Err(refusal) => return Err(refusal.into()),
        };
        let session = match self.resolve_live_target_session(named, profile).await {
            Ok(session) => session.id,
            Err(NotOneSession::NotFound) => match self.crew_member_in(profile, named).await? {
                Some(member) => member.binding_session.to_string(),
                None => return Err(no_tile.into()),
            },
            Err(several) => return Err(several.refusal(named, no_tile)),
        };
        let mut shown = self.placed_tiles(profile).await?;
        shown.retain(|tile| !session.is_empty() && tile.pane.session_id.as_str() == session);
        if shown.len() > 1 {
            let tiles: Vec<&str> = shown.iter().map(|tile| &*tile.name).collect();
            let reason = format!(
                "{named} shows in {} tiles: {}",
                tiles.len(),
                tiles.join(", ")
            );
            return Err(CommandError::refuse(RefusalCode::AmbiguousSession, reason).into());
        }
        shown.pop().ok_or_else(|| {
            Refusal {
                message: format!("no tile shows {named}"),
                ..no_tile
            }
            .into()
        })
    }

    async fn require_may_move(
        &self,
        caller: &Caller,
        profile: &Profile,
        tile: &PlacedTile,
    ) -> Result<(), HandlerError> {
        let store = self.store.for_profile(profile.id.as_str());
        match store.session(tile.pane.session_id.as_str()).await {
            Some(shell) if shell.agent == SHELL => Ok(()),
            Some(agent) => self
                .require_act_on_session(&caller.session, &agent, "move")
                .await
                .map_err(|err| {
                    CommandError::refuse(RefusalCode::NotAllowed, err.to_string()).into()
                }),
            None => {
                let moving = format!("move {} from", tile.name);
                self.require_part_in_desktop(caller, profile, &tile.desktop_id, &moving)
                    .await
            }
        }
    }

    /// The user, the profile's Chief, or a session that the desktop shows or that is above one it shows.
    async fn require_part_in_desktop(
        &self,
        caller: &Caller,
        profile: &Profile,
        desktop: &str,
        action: &str,
    ) -> Result<(), HandlerError> {
        let (asking, profile) = (caller.session.as_str(), profile.id.as_str());
        let chief = self.chief_of_profile(profile).await;
        if asking.is_empty() || chief.is_some_and(|chief| chief.as_str() == asking) {
            return Ok(());
        }
        let (_, desktops) = self.store.for_profile(profile).arrangement().await?;
        let Some(shown) = desktops.iter().find(|shown| shown.id == desktop) else {
            return Ok(());
        };
        for pane in &shown.panes {
            let session = pane.session_id.as_str();
            if session == asking
                || (!session.is_empty() && self.in_delegation_chain(asking, profile, session).await)
            {
                return Ok(());
            }
        }
        let reason = format!(
            "desktop rule: a session may {action} a desktop that shows it or an agent below it in its delegation chain; the profile's chief may on any desktop. {} ({desktop}) shows neither",
            desktop_label(shown, &desktops)
        );
        Err(CommandError::refuse(RefusalCode::NotAllowed, reason).into())
    }

    async fn rename_desktop_as(
        self: &Arc<Self>,
        caller: &Caller,
        args: &DesktopRenameArgs,
    ) -> Result<DesktopRenameResult, HandlerError> {
        let name = args.name.trim();
        if name.is_empty() != args.clear {
            return Err(usage("pass {name} or {clear}, and not both").into());
        }
        let profile = self.tiles_profile(caller).await?;
        let desktop = self.desktop_named(&profile, &args.desktop).await?;
        self.require_part_in_desktop(caller, &profile, &desktop.id, "name")
            .await?;
        let store = self.store.for_profile(profile.id.as_str());
        let renamed = store.rename_desktop(&desktop.id, name).await?;
        self.publish_arrangement_changed(profile.id.as_str()).await;
        let (_, desktops) = store.arrangement().await?;
        Ok(DesktopRenameResult {
            desktop: desktop_label(&renamed, &desktops),
            desktop_id: renamed.id,
        })
    }
}
