mod desktop_ref;
mod home;

use std::collections::HashSet;
use std::fmt;

use attn_protocol::SessionID;
use attn_rt::golang::quote;

use crate::layouttree::{self, Node};

pub use desktop_ref::{desktop_directory, desktop_label, resolve_desktop_ref};
pub use home::{
    DESKTOP_KIND_DESKTOP, DESKTOP_KIND_HOME, HOME_DESKTOP_LABEL, home_built_in_tile,
    home_desktop_id, home_tree, reset_home_tree,
};

pub const FIRST_SHORTCUT_SLOT: i64 = 1;
pub const LAST_SHORTCUT_SLOT: i64 = 9;

pub const PANE_KIND_AGENT: &str = "agent";
/// Shows a session that is a chat: it holds no terminal, so its `runtime_id` is empty.
pub const PANE_KIND_CHAT: &str = "chat";

pub const PANE_STATUS_SPAWNING: &str = "spawning";
pub const PANE_STATUS_READY: &str = "ready";
pub const PANE_STATUS_FAILED: &str = "failed";

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Profile {
    pub id: String,
    pub name: String,
    pub current_desktop_id: String,
    pub last_used_at: String,
    pub revision: i64,
    pub deleted_at: String,
    pub chief_session_id: SessionID,
}

impl Profile {
    pub fn deleted(&self) -> bool {
        !self.deleted_at.is_empty()
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Desktop {
    pub id: String,
    pub profile_id: String,
    pub name: String,
    pub kind: String,
    /// 0 for a desktop without one.
    pub shortcut_slot: i64,
    pub ephemeral: bool,
    pub order_key: String,
    pub tree: Node,
    pub narrowest_cols: i64,
    pub active_pane_id: String,
    pub focus_history: Vec<String>,
    pub panes: Vec<Pane>,
    pub revision: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Pane {
    pub pane_id: String,
    pub desktop_id: String,
    pub kind: String,
    pub session_id: SessionID,
    pub runtime_id: String,
    pub title: String,
    pub status: String,
    pub error: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MigrationState {
    pub schema_version: i64,
    pub phase: String,
    pub revision: i64,
    pub imported_groups: String,
    pub draft: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Placement {
    pub profile_id: String,
    pub desktop_id: String,
    pub pane_id: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Code {
    Invalid,
    LastDesktop,
    NotFound,
    StaleRevision,
    NameTaken,
    SlotTaken,
    LastProfile,
    ProfileDeleted,
    CrossProfile,
    AlreadyPlaced,
    SessionClosed,
    Unavailable,
    Internal,
}

impl Code {
    pub fn as_str(self) -> &'static str {
        match self {
            Code::Invalid => "invalid",
            Code::LastDesktop => "last_desktop",
            Code::NotFound => "not_found",
            Code::StaleRevision => "stale_revision",
            Code::NameTaken => "name_taken",
            Code::SlotTaken => "slot_taken",
            Code::LastProfile => "last_profile",
            Code::ProfileDeleted => "profile_deleted",
            Code::CrossProfile => "cross_profile",
            Code::AlreadyPlaced => "already_placed",
            Code::SessionClosed => "session_closed",
            Code::Unavailable => "unavailable",
            Code::Internal => "internal",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Error {
    pub code: Code,
    pub message: String,
}

impl Error {
    pub fn new(code: Code, message: impl Into<String>) -> Error {
        let message = message.into();
        Error { code, message }
    }

    pub fn stale(entity: &str, id: &str, expected: i64, current: i64) -> Error {
        Error::new(
            Code::StaleRevision,
            format!(
                "{entity} {id} is at revision {current}, the edit was made against revision {expected}; re-read and retry"
            ),
        )
    }

    pub fn is_not_found(&self) -> bool {
        self.code == Code::NotFound
    }
}

impl fmt::Display for Error {
    fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
        to.write_str(&self.message)
    }
}

impl std::error::Error for Error {}

pub fn validate_name<'a>(entity: &str, name: &'a str) -> Result<&'a str, Error> {
    match name.trim() {
        "" => Err(Error::new(Code::Invalid, format!("{entity} name is empty"))),
        trimmed => Ok(trimmed),
    }
}

pub fn validate_shortcut_slot(slot: i64) -> Result<(), Error> {
    if slot == 0 || (FIRST_SHORTCUT_SLOT..=LAST_SHORTCUT_SLOT).contains(&slot) {
        return Ok(());
    }
    Err(Error::new(
        Code::Invalid,
        format!("shortcut slot {slot} is outside {FIRST_SHORTCUT_SLOT}-{LAST_SHORTCUT_SLOT}"),
    ))
}

const NUMBERED_DESKTOP_PREFIX: &str = "desktop_";

pub fn numbered_desktop_id(profile_id: &str, slot: i64) -> String {
    format!("{profile_id}/{NUMBERED_DESKTOP_PREFIX}{slot}")
}

/// The slot that a numbered desktop's id names, or 0.
pub fn desktop_slot(id: &str) -> i64 {
    let suffix = id.rsplit('/').next().unwrap_or(id);
    let slot = suffix.strip_prefix(NUMBERED_DESKTOP_PREFIX);
    slot.and_then(|slot| slot.parse().ok()).unwrap_or(0)
}

pub fn is_numbered_desktop_id(profile_id: &str, id: &str) -> bool {
    let slot = desktop_slot(id);
    slot != 0 && id == numbered_desktop_id(profile_id, slot)
}

fn shortcut_digit(reference: &str) -> Option<i64> {
    let slot = reference.parse().ok()?;
    (FIRST_SHORTCUT_SLOT..=LAST_SHORTCUT_SLOT)
        .contains(&slot)
        .then_some(slot)
}

/// The id of the numbered desktop of this profile that a digit or an id names.
pub fn numbered_desktop_ref(profile_id: &str, reference: &str) -> Option<String> {
    let reference = reference.trim();
    if let Some(slot) = shortcut_digit(reference) {
        return Some(numbered_desktop_id(profile_id, slot));
    }
    is_numbered_desktop_id(profile_id, reference).then(|| reference.to_owned())
}

fn check_pane_rows(desktop: &Desktop, in_tree: &[String]) -> Result<(), Error> {
    let refused = |reason: String| Err(invalid(desktop, reason));
    let mut rows = HashSet::new();
    for pane in &desktop.panes {
        let id = &pane.pane_id;
        if !in_tree.contains(id) {
            return refused(format!("pane {id} has a row but no leaf in the tree"));
        }
        if !rows.insert(id) {
            return refused(format!("pane {id} has two rows"));
        }
        match &pane.kind[..] {
            PANE_KIND_CHAT if !pane.runtime_id.is_empty() => {
                return refused(format!(
                    "chat pane {id} holds terminal {}; a chat pane holds none",
                    pane.runtime_id
                ));
            }
            PANE_KIND_AGENT | PANE_KIND_CHAT => {}
            kind => {
                return refused(format!(
                    "pane {id} has kind {}, want \"{PANE_KIND_AGENT}\" or \"{PANE_KIND_CHAT}\"",
                    quote(kind)
                ));
            }
        }
        if pane.session_id.trim().is_empty() {
            return refused(format!("pane {id} names no session"));
        }
        let (PANE_STATUS_SPAWNING | PANE_STATUS_READY | PANE_STATUS_FAILED) = &pane.status[..]
        else {
            return refused(format!("pane {id} has status {}", quote(&pane.status)));
        };
    }
    match in_tree.iter().find(|id| !rows.contains(id)) {
        Some(id) => refused(format!("leaf {id} is in the tree but has no pane row")),
        None => Ok(()),
    }
}

fn invalid(desktop: &Desktop, reason: impl fmt::Display) -> Error {
    Error::new(Code::Invalid, format!("desktop {}: {reason}", desktop.id))
}

fn check_active_leaf(desktop: &Desktop) -> Result<(), Error> {
    let active = &desktop.active_pane_id;
    if layouttree::layout_empty(&desktop.tree) {
        if active.is_empty() {
            return Ok(());
        }
        let reason = format!("active leaf {active} is set but the desktop has no leaves");
        return Err(invalid(desktop, reason));
    }
    if !layouttree::has_leaf(&desktop.tree, active) {
        let active = quote(active);
        let reason = format!("active leaf {active} does not belong to the desktop");
        return Err(invalid(desktop, reason));
    }
    Ok(())
}

pub fn check_desktop(desktop: &Desktop) -> Result<(), Error> {
    layouttree::validate(&desktop.tree).map_err(|err| invalid(desktop, err))?;
    validate_shortcut_slot(desktop.shortcut_slot)?;
    check_pane_rows(desktop, &layouttree::pane_ids(&desktop.tree))?;
    check_active_leaf(desktop)
}

pub fn settle(desktop: Desktop) -> Desktop {
    settle_after(desktop, &Node::default(), recent_then_left)
}

/// Who gets the focus when the active leaf closes: asked with the tree before, the closed leaf, the leaves that the main
/// window still shows, and those of them that had the focus, the last one first.
pub trait CloseFocus: Fn(&Node, &str, &HashSet<String>, &[String]) -> Option<String> {}

impl<F: Fn(&Node, &str, &HashSet<String>, &[String]) -> Option<String>> CloseFocus for F {}

pub fn recent_then_left(
    previous_tree: &Node,
    closed_leaf_id: &str,
    live: &HashSet<String>,
    history: &[String],
) -> Option<String> {
    let recent = history.first().cloned();
    recent.or_else(|| layouttree::left_neighbour(previous_tree, closed_leaf_id, live))
}

pub fn recent_then_position(
    previous_tree: &Node,
    closed_leaf_id: &str,
    live: &HashSet<String>,
    history: &[String],
) -> Option<String> {
    let recent = history.first().cloned();
    recent.or_else(|| layouttree::next_in_position(previous_tree, closed_leaf_id, live, history))
}

/// Balances the tree, and moves the focus to a leaf that is still there.
pub fn settle_after(
    mut desktop: Desktop,
    previous_tree: &Node,
    close_focus: impl CloseFocus,
) -> Desktop {
    desktop.tree = layouttree::rebalance(desktop.tree);
    let leaves = layouttree::leaf_ids(&desktop.tree);
    desktop.focus_history.retain(|id| leaves.contains(id));
    let mut active = std::mem::take(&mut desktop.active_pane_id);
    if !leaves.contains(&active) {
        let main = layouttree::main_leaf_ids(&desktop.tree);
        let in_main: HashSet<String> = main.iter().cloned().collect();
        let mut history = desktop.focus_history.clone();
        history.retain(|id| in_main.contains(id));
        active = close_focus(previous_tree, &active, &in_main, &history)
            .or_else(|| main.into_iter().chain(leaves).next())
            .unwrap_or_default();
    }
    focus(desktop, &active)
}

pub fn focus(mut desktop: Desktop, leaf_id: &str) -> Desktop {
    desktop.focus_history.retain(|id| id != leaf_id);
    if !leaf_id.is_empty() {
        desktop.focus_history.insert(0, leaf_id.into());
    }
    desktop.active_pane_id = leaf_id.into();
    desktop
}
