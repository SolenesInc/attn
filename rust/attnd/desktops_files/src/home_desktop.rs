use std::sync::Arc;

use attn_foundation::setting::{MODULES_ENABLED, SURFACES_ENABLED, Setting, parse_bool};
use attn_garden::layouttree;
use attn_garden::layouttree::{DIRECTION_VERTICAL, Node};
use attn_garden::profiles::{Profile, home_built_in_tile};
use attn_protocol::DesktopResetHomeMessage;
use attn_rt::receive::From;
use attn_store::{LeafMoveRequest, StoreError};

use crate::prelude::*;
use attnd_api::profile_action;
use attnd_base::daemon::profile_action::ProfileActionOutcome;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;
use attnd_state::daemon::steps::Step;

static LISTING_SETTINGS: [&Setting; 2] = [&MODULES_ENABLED, &SURFACES_ENABLED];

pub fn register(f: &mut Features) {
    f.step(Step::ListHomeDesktops, |d, _| async move {
        d.store.list_home_desktop(d.home_desktop_listed());
        Ok(())
    });
    f.step(Step::SettleHiddenHomeDesktops, |d, _| async move {
        d.settle_hidden_home_desktops().await;
        Ok(())
    });
    f.step(Step::HomeDesktopsListingChanged, |d, _| async move {
        d.home_desktops_listing_changed().await;
        Ok(())
    });
    f.setting_changed(LISTING_SETTINGS, |d, _| async move {
        d.home_desktops_listing_changed().await;
    });
    profile_action!(
        f,
        Daemon::desktop_reset_home,
        Served,
        |d, profile, m: DesktopResetHomeMessage| {
            d.require_client_profile(profile, &m.profile_id)
        }
    );
}

/// The leaves of Home that are not its own built-in tiles.
fn home_work(tree: &Node) -> Vec<String> {
    let tiles = layouttree::tile_leaves(tree).into_iter();
    let added = tiles.filter(|tile| !home_built_in_tile(tile));
    let panes = layouttree::pane_ids(tree).into_iter();
    panes.chain(added.map(|tile| tile.tile_id)).collect()
}

#[methods]
impl Daemon {
    fn home_desktop_listed(&self) -> bool {
        parse_bool(&self.setting(&SURFACES_ENABLED)) && parse_bool(&self.setting(&MODULES_ENABLED))
    }

    async fn home_desktops_listing_changed(&self) {
        self.store.list_home_desktop(self.home_desktop_listed());
        self.settle_hidden_home_desktops().await;
        let profiles = self.profiles_with_home().await.into_iter();
        let profiles: Vec<String> = profiles.map(|profile| profile.id).collect();
        self.publish_arrangements_changed(&profiles).await;
    }

    async fn profiles_with_home(&self) -> Vec<Profile> {
        let live = self.store.list_profiles(false).await;
        live.unwrap_or_else(|err| {
            self.logf(&format!("home desktop: list profiles: {err}"));
            Vec::new()
        })
    }

    /// A Home that is no longer listed gives what the user put there to a desktop that is.
    async fn settle_hidden_home_desktops(&self) {
        if self.home_desktop_listed() {
            return;
        }
        for profile in self.profiles_with_home().await {
            if let Err(err) = self.leave_hidden_home(&profile).await {
                let id = &profile.id;
                self.logf(&format!("home desktop: leave Home of profile {id}: {err}"));
            }
        }
    }

    async fn leave_hidden_home(&self, profile: &Profile) -> Result<(), StoreError> {
        let home = self.store.home_desktop(&profile.id).await?;
        let work = home_work(&home.tree);
        let shows_home = profile.current_desktop_id == home.id;
        if !shows_home && work.is_empty() {
            return Ok(());
        }
        let target = match shows_home {
            true => self.first_ordinary_desktop(&profile.id).await?,
            false => profile.current_desktop_id.clone(),
        };
        for leaf_id in work {
            let request = LeafMoveRequest {
                source_desktop_id: home.id.clone(),
                target_desktop_id: target.clone(),
                leaf_id,
                direction: DIRECTION_VERTICAL.into(),
                ..LeafMoveRequest::default()
            };
            self.store.move_leaf(request).await?;
        }
        Ok(())
    }

    async fn first_ordinary_desktop(&self, profile_id: &str) -> Result<String, StoreError> {
        let (_, desktops) = self.store.profile_arrangement(profile_id).await?;
        let Some(first) = desktops.into_iter().next() else {
            let (_, created) = self.store.create_desktop(profile_id, "", 0, true).await?;
            return Ok(created.id);
        };
        self.store
            .set_current_desktop(profile_id, &first.id)
            .await?;
        Ok(first.id)
    }

    async fn desktop_reset_home(self: Arc<Self>, from: From<Self>, m: DesktopResetHomeMessage) {
        let client = &from.client;
        self.run_profile_action(client, &m.cmd, &m.request_id, async {
            let profile_id = client.selected_profile();
            let store = self.store.for_profile(&profile_id);
            Ok(ProfileActionOutcome {
                desktops: store.reset_home_desktop().await?,
                arranges: true,
                publish: self.publishing_arrangement(&profile_id, Vec::new()),
                ..ProfileActionOutcome::default()
            })
        })
        .await;
    }
}
