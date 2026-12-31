use std::collections::HashMap;

use attn_foundation::rankkey;
use attn_garden::layouttree;
use attn_garden::profiles::{self, Desktop, Placement, Profile};
use attn_protocol::ProfileErrorCode;
use attn_rt::golang::{self, quote};

use super::edits::no_leaf;
use super::place::{place_shown_session, session_tiles, shown_session_tile};
use super::rows::{lowest_free_shortcut_slot, save_desktop};
use super::{
    Arranging, delete_desktop, insert_desktop, load_desktop, load_live_profile,
    open_session_profile_id, profile_desktops, refused, require_revision, touch_profile_use,
    write_profile,
};
use crate::error::Result;
use crate::home_desktop::{HOME_UNLISTED, refuse_home_desktop};
use crate::launch_desktops::{
    append_launch_desktop_facts, load_desktop_ephemeral, mark_ephemeral_desktops,
};
use crate::sql::Sql;
use crate::store::{Shared, Store};

impl Shared {
    /// Changes what a desktop's row says of it, and not its tiles.
    pub(crate) async fn edit_desktop_row(
        self: &std::sync::Arc<Self>,
        id: &str,
        edit: impl FnOnce(&Arranging, &mut Desktop) -> Result<()> + Send + 'static,
    ) -> Result<Desktop> {
        let id = id.to_string();
        let change = move |at: &Arranging| {
            let mut desktop = load_desktop(at.tx, &id)?;
            load_desktop_ephemeral(at.tx, &mut desktop)?;
            edit(at, &mut desktop)?;
            save_desktop(at.tx, at.now, &mut desktop)?;
            Ok(desktop)
        };
        self.profiles_tx(change).await
    }
}

fn neighbour_key(at: &Arranging, desktop: &Desktop, neighbour_id: &str) -> Result<String> {
    if neighbour_id.is_empty() {
        return Ok(String::new());
    }
    if neighbour_id == desktop.id {
        let reason = format!("desktop {neighbour_id} cannot be ordered against itself");
        return Err(refused(ProfileErrorCode::Invalid, reason));
    }
    let neighbour = load_desktop(at.tx, neighbour_id)?;
    if neighbour.profile_id != desktop.profile_id {
        let reason = format!(
            "desktop {neighbour_id} belongs to profile {}, not {}",
            neighbour.profile_id, desktop.profile_id
        );
        return Err(refused(ProfileErrorCode::CrossProfile, reason));
    }
    Ok(neighbour.order_key)
}

/// Each desktop of the profile once, as `ids` have them.
fn in_order(profile_id: &str, desktops: Vec<Desktop>, ids: &[String]) -> Result<Vec<Desktop>> {
    if ids.len() != desktops.len() {
        let reason = format!(
            "desktop order for profile {profile_id} requires all {} desktops exactly once, received {}",
            desktops.len(),
            ids.len()
        );
        return Err(refused(ProfileErrorCode::Invalid, reason));
    }
    let desktops = desktops.into_iter();
    let mut remaining: HashMap<String, Desktop> = desktops
        .map(|desktop| (desktop.id.clone(), desktop))
        .collect();
    let take = |id: &String| {
        remaining.remove(id).ok_or_else(|| {
            let reason = format!(
                "desktop order for profile {profile_id} contains unknown or repeated desktop {id}"
            );
            refused(ProfileErrorCode::Invalid, reason)
        })
    };
    ids.iter().map(take).collect()
}

fn save_focus(at: &Arranging, desktop: Desktop, leaf_id: &str) -> Result<Desktop> {
    let active = desktop.active_pane_id.clone();
    let desktop = profiles::focus(profiles::focus(desktop, &active), leaf_id);
    let history = golang::json(&desktop.focus_history)?;
    at.tx.exec(
        "UPDATE desktops SET active_pane_id = ?, focus_history = ?, updated_at = ? WHERE id = ?",
        [leaf_id, &history, at.now, &desktop.id],
    )?;
    Ok(desktop)
}

fn make_current(at: &Arranging, profile: &mut Profile, desktop_id: &str) -> Result<()> {
    profile.current_desktop_id = desktop_id.into();
    profile.last_used_at = at.now.into();
    at.tx.exec(
        "UPDATE profiles SET current_desktop_id = ?, last_used_at = ? WHERE id = ?",
        [desktop_id, at.now, profile.id.as_str()],
    )?;
    Ok(())
}

/// Gives the leaf the focus, and shows its desktop unless the leaf has a window of its own.
fn show_leaf(
    at: &Arranging,
    mut profile: Profile,
    desktop: Desktop,
    leaf_id: &str,
) -> Result<(Profile, Desktop)> {
    if !layouttree::has_leaf(&desktop.tree, leaf_id) {
        return Err(no_leaf(leaf_id, &desktop.id));
    }
    let desktop = save_focus(at, desktop, leaf_id)?;
    match layouttree::popped(&desktop.tree, leaf_id) {
        true => touch_profile_use(at, &mut profile)?,
        false => make_current(at, &mut profile, &desktop.id)?,
    }
    Ok((profile, desktop))
}

pub(crate) fn order_desktops(
    at: &Arranging,
    profile_id: &str,
    ids: &[String],
) -> Result<Vec<Desktop>> {
    load_live_profile(at.tx, profile_id)?;
    let desktops = profile_desktops(at.tx, profile_id)?;
    let mut desktops = at.store.listed_desktops(desktops);
    mark_ephemeral_desktops(at.tx, profile_id, &mut desktops)?;
    let mut ordered = in_order(profile_id, desktops, ids)?;
    let keys = rankkey::seed(ordered.len());
    for (desktop, key) in ordered.iter_mut().zip(keys) {
        desktop.order_key = key;
        save_desktop(at.tx, at.now, desktop)?;
    }
    Ok(ordered)
}

impl Store {
    /// Makes the desktop the profile's current one. `take_free_slot` gives it the lowest free slot when `shortcut_slot` is 0.
    pub(crate) async fn create_desktop(
        &self,
        profile_id: &str,
        name: &str,
        shortcut_slot: i64,
        take_free_slot: bool,
    ) -> Result<(Profile, Desktop)> {
        let (profile_id, name) = (profile_id.to_string(), name.to_string());
        let create = move |at: &Arranging| {
            let mut profile = load_live_profile(at.tx, &profile_id)?;
            let slot = match shortcut_slot {
                0 if take_free_slot => lowest_free_shortcut_slot(at.tx, &profile_id)?,
                slot => slot,
            };
            let desktop = insert_desktop(at.tx, at.now, &profile_id, &name, slot)?;
            profile.current_desktop_id.clone_from(&desktop.id);
            write_profile(at.tx, &mut profile)?;
            Ok((profile, desktop))
        };
        self.0.profiles_tx(create).await
    }

    pub(crate) async fn get_desktop(&self, id: &str) -> Result<Desktop> {
        let id = id.to_string();
        let read = move |at: &Arranging| {
            let mut desktop = load_desktop(at.tx, &id)?;
            load_desktop_ephemeral(at.tx, &mut desktop)?;
            Ok(desktop)
        };
        self.0.profiles_read(read).await
    }

    /// A desktop that got a name is no longer ephemeral.
    pub(crate) async fn rename_desktop(&self, id: &str, name: &str) -> Result<Desktop> {
        let name = name.trim().to_string();
        let rename = move |at: &Arranging, desktop: &mut Desktop| {
            refuse_home_desktop(desktop, "Home cannot be renamed")?;
            if desktop.name == name && !desktop.ephemeral {
                return Ok(());
            }
            (desktop.name, desktop.ephemeral) = (name, false);
            at.tx.exec(
                "UPDATE desktops SET ephemeral = 0 WHERE id = ?",
                [&desktop.id],
            )?;
            append_launch_desktop_facts(at, &desktop.id)
        };
        self.0.edit_desktop_row(id, rename).await
    }

    /// An empty neighbour leaves its side open.
    pub(crate) async fn reorder_desktop(
        &self,
        id: &str,
        previous_id: &str,
        next_id: &str,
    ) -> Result<Desktop> {
        let (previous_id, next_id) = (previous_id.to_string(), next_id.to_string());
        let reorder = move |at: &Arranging, desktop: &mut Desktop| {
            let previous = neighbour_key(at, desktop, &previous_id)?;
            let next = neighbour_key(at, desktop, &next_id)?;
            desktop.order_key = rankkey::between(&previous, &next).map_err(|err| {
                let reason = format!(
                    "desktop {} cannot be ordered between {} and {}: {err}",
                    desktop.id,
                    quote(&previous_id),
                    quote(&next_id)
                );
                refused(ProfileErrorCode::Invalid, reason)
            })?;
            Ok(())
        };
        self.0.edit_desktop_row(id, reorder).await
    }

    pub(crate) async fn set_desktop_order(
        &self,
        profile_id: &str,
        ids: Vec<String>,
    ) -> Result<Vec<Desktop>> {
        let profile_id = profile_id.to_string();
        let set = move |at: &Arranging| order_desktops(at, &profile_id, &ids);
        self.0.profiles_tx(set).await
    }

    /// The desktop before it, or else the one after it, takes its place when it was the current one.
    pub(crate) async fn close_desktop(&self, id: &str, expected_revision: i64) -> Result<Profile> {
        let id = id.to_string();
        let close = move |at: &Arranging| {
            let desktop = load_desktop(at.tx, &id)?;
            require_revision("desktop", &id, expected_revision, desktop.revision)?;
            refuse_home_desktop(&desktop, "Home cannot be closed; close its tiles instead")?;
            let mut profile = load_live_profile(at.tx, desktop.profile_id.as_str())?;
            let desktops = profile_desktops(at.tx, profile.id.as_str())?;
            let desktops = at.store.listed_desktops(desktops);
            if desktops.len() == 1 {
                let reason = format!("Cannot close the only desktop in profile {}", profile.name);
                return Err(refused(ProfileErrorCode::LastDesktop, reason));
            }
            if profile.current_desktop_id == id
                && let Some(position) = desktops.iter().position(|desktop| desktop.id == id)
            {
                let neighbour = if position == 0 { 1 } else { position - 1 };
                profile
                    .current_desktop_id
                    .clone_from(&desktops[neighbour].id);
            }
            append_launch_desktop_facts(at, &id)?;
            delete_desktop(at.tx, &id)?;
            write_profile(at.tx, &mut profile)?;
            Ok(profile)
        };
        self.0.profiles_tx(close).await
    }

    pub(crate) async fn set_current_desktop(
        &self,
        profile_id: &str,
        desktop_id: &str,
    ) -> Result<Profile> {
        let (profile_id, desktop_id) = (profile_id.to_string(), desktop_id.to_string());
        let set = move |at: &Arranging| {
            let mut profile = load_live_profile(at.tx, &profile_id)?;
            let desktop = load_desktop(at.tx, &desktop_id)?;
            if desktop.profile_id.as_str() != profile_id {
                let reason = format!(
                    "desktop {desktop_id} belongs to profile {}, not {profile_id}",
                    desktop.profile_id
                );
                return Err(refused(ProfileErrorCode::CrossProfile, reason));
            }
            if at.store.unlisted_home(&desktop) {
                return Err(refused(ProfileErrorCode::Invalid, HOME_UNLISTED));
            }
            make_current(at, &mut profile, &desktop_id)?;
            Ok(profile)
        };
        self.0.profiles_tx(set).await
    }

    /// Focuses the leaf, and leaves the profile on the desktop it shows.
    pub(crate) async fn set_active_pane(
        &self,
        desktop_id: &str,
        pane_id: &str,
    ) -> Result<(Profile, Desktop)> {
        let (desktop_id, pane_id) = (desktop_id.to_string(), pane_id.to_string());
        let set = move |at: &Arranging| {
            let desktop = load_desktop(at.tx, &desktop_id)?;
            if !layouttree::has_leaf(&desktop.tree, &pane_id) {
                return Err(no_leaf(&pane_id, &desktop_id));
            }
            let mut profile = load_live_profile(at.tx, desktop.profile_id.as_str())?;
            let desktop = save_focus(at, desktop, &pane_id)?;
            touch_profile_use(at, &mut profile)?;
            Ok((profile, desktop))
        };
        self.0.profiles_tx(set).await
    }

    /// The last of the answer is the leaf's id.
    pub(crate) async fn show_leaf(
        &self,
        desktop_id: &str,
        leaf_id: &str,
    ) -> Result<(Profile, Desktop, String)> {
        let [desktop_id, leaf_id] = [desktop_id, leaf_id].map(|id| id.trim().to_string());
        let show = move |at: &Arranging| {
            if desktop_id.is_empty() || leaf_id.is_empty() {
                return Err(refused(
                    ProfileErrorCode::Invalid,
                    "showing a leaf needs desktop_id and leaf_id",
                ));
            }
            let desktop = load_desktop(at.tx, &desktop_id)?;
            if at.store.unlisted_home(&desktop) {
                return Err(refused(ProfileErrorCode::Invalid, HOME_UNLISTED));
            }
            let profile = load_live_profile(at.tx, desktop.profile_id.as_str())?;
            let (profile, desktop) = show_leaf(at, profile, desktop, &leaf_id)?;
            Ok((profile, desktop, leaf_id))
        };
        self.0.profiles_tx(show).await
    }

    /// Shows a tile of the session, one with a window of its own first. A session without a tile gets one.
    pub(crate) async fn show_session(
        &self,
        session_id: &str,
        beside: Option<Placement>,
    ) -> Result<(Profile, Desktop, String)> {
        let session_id = session_id.trim().to_string();
        let show = move |at: &Arranging| {
            if session_id.is_empty() {
                return Err(refused(
                    ProfileErrorCode::Invalid,
                    "showing a session needs session_id",
                ));
            }
            let profile_id = open_session_profile_id(at.tx, &session_id)?;
            if profile_id.is_empty() {
                let reason = format!("session {session_id} belongs to no profile yet");
                return Err(refused(ProfileErrorCode::NotFound, reason));
            }
            let profile = load_live_profile(at.tx, &profile_id)?;
            let tiles = session_tiles(at.tx, &session_id)?;
            let (desktop, leaf_id) = match shown_session_tile(at.tx, tiles)? {
                Some(shown) => shown,
                None => place_shown_session(at, &profile, &session_id, beside.as_ref())?,
            };
            let (profile, desktop) = show_leaf(at, profile, desktop, &leaf_id)?;
            Ok((profile, desktop, leaf_id))
        };
        self.0.profiles_tx(show).await
    }
}
