use attn_foundation::rankkey;
use attn_garden::layouttree;
use attn_garden::profiles::{self, DESKTOP_KIND_HOME, Desktop};
use attn_protocol::ProfileErrorCode;
use rusqlite::{Connection, OptionalExtension, params};

use crate::error::{Result, StoreError};
use crate::profiles::{
    Arranging, checked_edit, load_desktop, new_split_id, order_desktops, profile_desktops, refused,
};
use crate::sql::Sql;
use crate::store::{Shared, Store};

pub(crate) const HOME_UNLISTED: &str = "Home is a desktop only while modules_enabled is on";

impl Shared {
    pub(crate) fn listed_desktops(&self, desktops: Vec<Desktop>) -> Vec<Desktop> {
        match self.profiles.home_listed() {
            true => desktops,
            false => ordinary_desktops(desktops),
        }
    }

    pub(crate) fn unlisted_home(&self, desktop: &Desktop) -> bool {
        desktop.kind == DESKTOP_KIND_HOME && !self.profiles.home_listed()
    }
}

pub(crate) fn ordinary_desktops(mut desktops: Vec<Desktop>) -> Vec<Desktop> {
    desktops.retain(|desktop| desktop.kind != DESKTOP_KIND_HOME);
    desktops
}

pub(crate) fn insert_home_desktop(tx: &Connection, now: &str, profile_id: &str) -> Result<()> {
    let first: String = tx.value(
        "SELECT COALESCE(MIN(order_key), '') FROM desktops WHERE profile_id = ?",
        [profile_id],
    )?;
    let order_key = rankkey::between("", &first)?;
    if !first.is_empty() && order_key >= first {
        return Err(StoreError::new(format!(
            "no order key sorts before {first}"
        )));
    }
    let tree = layouttree::encode_layout(&profiles::home_tree())?;
    let id = profiles::home_desktop_id(profile_id);
    tx.exec(
        "INSERT INTO desktops (id, profile_id, name, kind, order_key, tree_json, active_pane_id, revision, created_at, updated_at)
		VALUES (?, ?, '', 'home', ?, ?, '', 1, ?, ?)",
        params![id, profile_id, order_key, tree, now, now],
    )?;
    Ok(())
}

pub(crate) fn refuse_home_desktop(desktop: &Desktop, refusal: &str) -> Result<()> {
    match desktop.kind == DESKTOP_KIND_HOME {
        true => Err(refused(ProfileErrorCode::Invalid, refusal)),
        false => Ok(()),
    }
}

fn home_of(at: &Arranging, profile_id: &str) -> Result<Desktop> {
    let query = "SELECT id FROM desktops WHERE profile_id = ? AND kind = 'home'";
    let id: Option<String> = at.tx.value(query, [profile_id]).optional()?;
    let Some(id) = id else {
        let reason = format!("profile {profile_id} has no Home desktop");
        return Err(refused(ProfileErrorCode::NotFound, reason));
    };
    load_desktop(at.tx, &id)
}

impl Store {
    /// Says whether a Home is one of its profile's desktops. It is none until this is called.
    pub fn list_home_desktop(&self, listed: bool) {
        self.0.profiles.list_home(listed);
    }

    /// The profile's Home, listed or not.
    pub(crate) async fn home_desktop(&self, profile_id: &str) -> Result<Desktop> {
        let profile_id = profile_id.to_string();
        let read = move |at: &Arranging| home_of(at, &profile_id);
        self.0.profiles_read(read).await
    }

    /// Gives Home its built-in tiles back, and puts it first.
    pub(crate) async fn reset_home_desktop(&self, profile_id: &str) -> Result<Vec<Desktop>> {
        let profile_id = profile_id.to_string();
        let reset = move |at: &Arranging| {
            let home = home_of(at, &profile_id)?;
            if at.store.unlisted_home(&home) {
                return Err(refused(ProfileErrorCode::Invalid, HOME_UNLISTED));
            }
            checked_edit(at, &home.id, |desktop| {
                let tree = profiles::reset_home_tree(&desktop.tree, new_split_id);
                Ok(Desktop { tree, ..desktop })
            })?;
            let desktops = profile_desktops(at.tx, &profile_id)?;
            let desktops = at.store.listed_desktops(desktops).into_iter();
            let others = desktops.map(|desktop| desktop.id);
            let others = others.filter(|id| *id != home.id);
            let order: Vec<String> = std::iter::once(home.id.clone()).chain(others).collect();
            order_desktops(at, &profile_id, &order)
        };
        self.0.profiles_tx(reset).await
    }
}
