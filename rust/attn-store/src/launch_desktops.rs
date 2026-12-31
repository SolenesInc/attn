use std::collections::{HashMap, HashSet};
use std::time::{Duration, SystemTime};

use attn_garden::crew;
use attn_garden::layouttree::DIRECTION_VERTICAL;
use attn_garden::profilemigration::PHASE_COMPLETE;
use attn_garden::profiles::{self, Desktop, PANE_STATUS_READY, Profile};
use attn_protocol::{ChatSignInPlace, ProfileErrorCode, ProfileID, SessionID};
use attn_rt::bus::Event;
use attn_rt::docstore::{self, Change, Write, Written};
use attn_rt::golang::{self, quote};
use rusqlite::{Connection, OptionalExtension, Params, params};

use crate::asks::{OPEN_ASK, expect_open_ask};
use crate::bus;
use crate::error::{Doing, Kind, Result, StoreError};
use crate::files::Files;
use crate::profile_migration::{ProfileMigration, save_migration_row};
use crate::profiles::{
    Arranging, SessionPlacementRequest, delete_desktop, insert_desktop, load_desktop,
    load_launch_desktop, load_live_profile, new_profile_entity_id, open_session_profile_id,
    place_session_in_tree, profile_desktops, refused, write_arrangement,
};
use crate::session_labels::session_label_in;
use crate::sql::{Row, Sql};
use crate::store::Store;

/// Where an automation or a crew member opens its sessions: a desktop of its own, a new one of this name, or the one
/// with this id.
#[derive(Debug, Clone, Default)]
pub struct LaunchDesktopSetting {
    pub desktop_id: String,
    pub desktop_name: String,
    pub own: bool,
}

#[derive(Debug, Clone, Default)]
pub struct LaunchDesktopItem {
    pub kind: String,
    pub id: String,
    pub name: String,
    pub profile_id: String,
    pub profile_name: String,
    /// Empty while it has no desktop. The desktop may be gone, or not made yet.
    pub desktop_id: String,
    pub label: String,
    pub confirmed: bool,
}

/// A terminal and what holds it: a session, an ask, the check of a home move, or a chat that signs in.
#[derive(Debug, Clone, Default)]
pub struct TerminalBinding {
    pub terminal_id: String,
    pub session_id: SessionID,
    pub copied: bool,
    pub ask_id: String,
    pub move_check: String,
    pub chat_sign_in: ChatSignInPlace,
}

/// It runs under the store's lock on the writer's thread, which is no thread of the runtime. It may only touch memory: a
/// channel or a `Notify` hands the work to a task.
pub(crate) type BindingsHook = Box<dyn Fn(Vec<TerminalBinding>) + Send + Sync>;

const HOME_BINDINGS: &str = "SELECT b.terminal_id, b.session_id, COALESCE(b.ask_id, ''), COALESCE(b.move_check, ''), COALESCE(b.chat_sign_in_agent, '') FROM terminal_bindings b
 LEFT JOIN desktop_panes p ON p.runtime_id = b.terminal_id
 ORDER BY COALESCE(p.created_at, ''), COALESCE(p.pane_id, ''), b.terminal_id";
const COPIED_BINDINGS: &str = "SELECT terminal_id, session_id, COALESCE(ask_id, ''), COALESCE(move_check, ''), COALESCE(chat_sign_in_agent, '') FROM terminal_bindings ORDER BY terminal_id";

fn bindings(
    conn: &Connection,
    query: &str,
    copied: bool,
) -> rusqlite::Result<Vec<TerminalBinding>> {
    let binding = |row: &Row| {
        Ok(TerminalBinding {
            terminal_id: row.get(0)?,
            session_id: row.scalar(1)?,
            copied,
            ask_id: row.get(2)?,
            move_check: row.get(3)?,
            chat_sign_in: ChatSignInPlace { agent: row.get(4)? },
        })
    };
    conn.all(query, [], binding)
}

impl Files<'_> {
    fn terminal_bindings(&self) -> Result<Vec<TerminalBinding>> {
        let mut all =
            bindings(self.home(), HOME_BINDINGS, false).doing(|| "listing terminal bindings")?;
        if let Some(mirror) = self.mirror() {
            all.extend(
                bindings(mirror, COPIED_BINDINGS, true)
                    .doing(|| "listing mirror terminal bindings")?,
            );
        }
        Ok(all)
    }

    /// Go's announceTerminalBindingsLocked, called after the commit and before the lock goes.
    pub(crate) fn announce_terminal_bindings(&self) {
        if let Some(hook) = &*self.store.terminal_bindings.lock() {
            match self.terminal_bindings() {
                Ok(bindings) => hook(bindings),
                Err(err) => self.store.log(err),
            }
        }
    }
}

impl Store {
    /// The hook gets every binding now and after each change, in the order of the commits.
    pub async fn on_terminal_bindings(
        &self,
        hook: impl Fn(Vec<TerminalBinding>) + Send + Sync + 'static,
    ) -> Result<()> {
        let listen = move |files: &mut Files| {
            *files.store.terminal_bindings.lock() = Some(Box::new(hook));
            files.announce_terminal_bindings();
            Ok(())
        };
        self.0.locked(listen).await
    }
}

const LAUNCH_ITEMS: [(&str, &str); 2] = [
    (
        "automation",
        "SELECT CAST(id AS TEXT) FROM automation_definitions WHERE deleted_at = '' AND COALESCE(json_extract(spec_json, '$.member'), '') = '' AND json_extract(spec_json, '$.command') IS NULL AND profile_id IN (SELECT id FROM profiles WHERE deleted_at = '') ORDER BY id",
    ),
    (
        "crew",
        "SELECT member_key FROM crew_members WHERE retired_at = '' AND profile_id IN (SELECT id FROM profiles WHERE deleted_at = '') ORDER BY member_key",
    ),
];

fn not_found(err: &StoreError) -> bool {
    err.is(Kind::Profile(ProfileErrorCode::NotFound))
}

fn launch_desktop_name(tx: &Connection, desktop: &Desktop) -> Result<String> {
    if !desktop.name.is_empty() {
        return Ok(desktop.name.clone());
    }
    let sibling = |row: &Row| {
        let id: String = row.get(0)?;
        Ok(Desktop {
            shortcut_slot: profiles::desktop_slot(&id),
            id,
            order_key: row.get(1)?,
            ..Desktop::default()
        })
    };
    let siblings = tx.all(
        "SELECT id, order_key FROM desktops WHERE profile_id = ?",
        [desktop.profile_id.as_str()],
        sibling,
    )?;
    Ok(profiles::desktop_label(desktop, &siblings))
}

fn label_with_slot(name: &str, slot: i64) -> String {
    match slot {
        0 => format!("{name} (no ⌘ number)"),
        _ => format!("{slot} · {name}"),
    }
}

fn label_of_desktop(tx: &Connection, id: &str) -> Result<String> {
    let desktop = load_desktop(tx, id)?;
    let name = launch_desktop_name(tx, &desktop)?;
    Ok(label_with_slot(&name, desktop.shortcut_slot))
}

fn load_launch_item(tx: &Connection, kind: &str, id: &str) -> Result<LaunchDesktopItem> {
    let query = match kind {
        "automation" => {
            "SELECT name,profile_id FROM automation_definitions WHERE id = ? AND deleted_at = ''"
        }
        "crew" => "SELECT name,profile_id FROM crew_members WHERE member_key = ?",
        _ => {
            let reason = format!("unknown launch desktop kind {}", quote(kind));
            return Err(refused(ProfileErrorCode::Invalid, reason));
        }
    };
    let found: Option<(String, String)> = tx
        .one(query, [id], |row| Ok((row.get(0)?, row.get(1)?)))
        .optional()?;
    let Some((name, profile_id)) = found else {
        let reason = format!("{kind} {} does not exist", quote(id));
        return Err(refused(ProfileErrorCode::NotFound, reason));
    };
    let profile_name = tx.value("SELECT name FROM profiles WHERE id = ?", [&profile_id])?;
    let desktop: Option<(String, bool)> = tx
        .one(
            "SELECT desktop_id,confirmed FROM launch_desktops WHERE kind = ? AND item_id = ?",
            [kind, id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?;
    let label = match &desktop {
        None => format!("{name} (new)"),
        Some((desktop_id, _)) => match label_of_desktop(tx, desktop_id) {
            Err(err) if !desktop_id.is_empty() && not_found(&err) => {
                label_with_slot(&name, profiles::desktop_slot(desktop_id))
            }
            label => label?,
        },
    };
    let (desktop_id, confirmed) = desktop.unwrap_or_default();
    Ok(LaunchDesktopItem {
        kind: kind.into(),
        id: id.into(),
        name,
        profile_id,
        profile_name,
        desktop_id,
        label,
        confirmed,
    })
}

fn launch_items(tx: &Connection) -> Result<Vec<LaunchDesktopItem>> {
    let mut items = Vec::new();
    for (kind, query) in LAUNCH_ITEMS {
        for id in tx.column::<String>(query, [])? {
            items.push(load_launch_item(tx, kind, &id)?);
        }
    }
    Ok(items)
}

/// What the automation does in place of starting an agent on a desktop.
fn opens_no_desktop(tx: &Connection, automation_id: &str) -> Result<Option<&'static str>> {
    let query = "SELECT COALESCE(json_extract(spec_json, '$.member'), '') <> '', json_extract(spec_json, '$.command') IS NOT NULL FROM automation_definitions WHERE id = ? AND deleted_at = ''";
    let targets = |row: &Row| Ok((row.get(0)?, row.get(1)?));
    Ok(match tx.one(query, [automation_id], targets).optional()? {
        Some((true, _)) => Some("messages a member"),
        Some((_, true)) => Some("runs a command"),
        _ => None,
    })
}

pub(crate) fn save_launch_setting(
    tx: &Connection,
    now: &str,
    kind: &str,
    id: &str,
    setting: &LaunchDesktopSetting,
    bump_automation_revision: bool,
) -> Result<()> {
    if kind == "automation"
        && let Some(does) = opens_no_desktop(tx, id)?
    {
        let reason = format!("an automation that {does} opens no desktop");
        return Err(refused(ProfileErrorCode::Invalid, reason));
    }
    let item = load_launch_item(tx, kind, id)?;
    let mut desktop_id = setting.desktop_id.clone();
    let name = setting.desktop_name.trim();
    if setting.own {
        desktop_id = new_profile_entity_id("desktop");
    } else if !name.is_empty() {
        let slot = profiles::desktop_slot(&desktop_id);
        desktop_id = insert_desktop(tx, now, &item.profile_id, name, slot)?.id;
    } else if desktop_id.is_empty() || desktop_id != item.desktop_id {
        let profile = Profile {
            id: ProfileID::new(item.profile_id),
            ..Profile::default()
        };
        load_launch_desktop(tx, &profile, &desktop_id)?;
        if !desktop_id.is_empty() {
            tx.exec(
                "UPDATE desktops SET ephemeral = 0 WHERE id = ?",
                [&desktop_id],
            )?;
        }
    }
    if kind == "automation" && bump_automation_revision && desktop_id != item.desktop_id {
        tx.exec(
            "UPDATE automation_definitions SET revision = revision + 1 WHERE id = ?",
            [id],
        )?;
    }
    tx.exec(
        "INSERT INTO launch_desktops(kind,item_id,desktop_id,confirmed) VALUES (?,?,?,1)
		ON CONFLICT(kind,item_id) DO UPDATE SET desktop_id = excluded.desktop_id, confirmed = 1",
        [kind, id, &desktop_id],
    )?;
    Ok(())
}

/// Nothing while the old workspaces still wait for their launch desktops: `finish_launch_migration` gives one to each.
pub(crate) fn start_on_own_desktop(tx: &Connection, kind: &str, id: &str) -> Result<()> {
    let query = "SELECT launch_review_complete FROM profile_migration WHERE id = 1";
    match tx.value(query, [])? {
        true => create_own_launch_desktop(tx, kind, id, false),
        false => Ok(()),
    }
}

fn create_own_launch_desktop(tx: &Connection, kind: &str, id: &str, confirmed: bool) -> Result<()> {
    if load_launch_item(tx, kind, id)?.desktop_id.is_empty() {
        let desktop_id = new_profile_entity_id("desktop");
        tx.exec(
            "INSERT INTO launch_desktops(kind,item_id,desktop_id,confirmed) VALUES (?,?,?,?)",
            params![kind, id, desktop_id, confirmed],
        )?;
    }
    Ok(())
}

pub(crate) fn mark_ephemeral_desktops(
    tx: &Connection,
    profile_id: &str,
    desktops: &mut [Desktop],
) -> Result<()> {
    if desktops.is_empty() {
        return Ok(());
    }
    let ids: Vec<String> = tx.column(
        "SELECT id FROM desktops WHERE profile_id = ? AND ephemeral != 0",
        [profile_id],
    )?;
    let ids: HashSet<String> = ids.into_iter().collect();
    for desktop in desktops {
        desktop.ephemeral = ids.contains(&desktop.id);
    }
    Ok(())
}

pub(crate) fn load_desktop_ephemeral(tx: &Connection, desktop: &mut Desktop) -> Result<()> {
    let ephemeral: i64 = tx.value("SELECT ephemeral FROM desktops WHERE id = ?", [&desktop.id])?;
    desktop.ephemeral = ephemeral != 0;
    Ok(())
}

pub(crate) fn place_every_profiles_remainder(tx: &Connection, now: &str) -> Result<()> {
    let ids: Vec<String> = tx.column("SELECT id FROM profiles WHERE deleted_at = ''", [])?;
    for id in ids {
        let profile = load_live_profile(tx, &id)?;
        place_migration_remainder(tx, now, &profile)?;
    }
    Ok(())
}

/// Places the profile's open sessions that no desktop has.
pub(crate) fn place_migration_remainder(
    tx: &Connection,
    now: &str,
    profile: &Profile,
) -> Result<()> {
    let ids: Vec<String> = tx.column(
        "SELECT id FROM sessions WHERE profile_id = ? AND closed_at = '' AND NOT EXISTS(SELECT 1 FROM desktop_panes WHERE session_id = sessions.id) ORDER BY id",
        [profile.id.as_str()],
    )?;
    if ids.is_empty() {
        return Ok(());
    }
    let mut desktop = load_launch_desktop(tx, profile, "")?;
    for session_id in ids {
        let request = SessionPlacementRequest {
            session_id,
            direction: DIRECTION_VERTICAL.into(),
            status: PANE_STATUS_READY.into(),
            ..SessionPlacementRequest::default()
        };
        desktop = place_session_in_tree(tx, desktop, &request, &new_profile_entity_id("pane"))?;
    }
    write_arrangement(tx, now, desktop, &HashMap::new())?;
    Ok(())
}

pub(crate) fn finish_launch_migration(tx: &Connection, view: &mut ProfileMigration) -> Result<()> {
    for item in launch_items(tx)? {
        create_own_launch_desktop(tx, &item.kind, &item.id, true)?;
    }
    tx.exec("UPDATE launch_desktops SET confirmed = 1", [])?;
    view.state.phase = PHASE_COMPLETE.into();
    tx.exec(
        "UPDATE profile_migration SET launch_review_complete = 1 WHERE id = 1",
        [],
    )?;
    save_migration_row(tx, view)
}

/// The desktop of the item, made when it is not there. The profile's current one for no item, and for one without.
fn launch_item_desktop(at: &Arranging, profile: &Profile, kind: &str, id: &str) -> Result<Desktop> {
    if kind.is_empty() {
        return load_launch_desktop(at.tx, profile, "");
    }
    let desktop_id: Option<String> = at
        .tx
        .value(
            "SELECT desktop_id FROM launch_desktops WHERE kind = ? AND item_id = ?",
            [kind, id],
        )
        .optional()?;
    let Some(desktop_id) = desktop_id.filter(|id| !id.is_empty()) else {
        return load_launch_desktop(at.tx, profile, "");
    };
    let desktop =
        match load_or_create_numbered_desktop(at.tx, at.now, profile.id.as_str(), &desktop_id) {
            Err(err) if not_found(&err) => {
                insert_named_launch_desktop(at, profile.id.as_str(), kind, id, &desktop_id)?
            }
            Err(err) => return Err(err),
            Ok((_, false)) => return load_launch_desktop(at.tx, profile, &desktop_id),
            Ok((desktop, true)) => desktop,
        };
    append_launch_desktop_facts(at, &desktop.id)?;
    Ok(desktop)
}

/// A desktop that attn made for the item goes by the item's name.
pub(crate) fn rename_ephemeral_launch_desktop(
    tx: &Connection,
    kind: &str,
    item_id: &str,
    name: &str,
) -> Result<()> {
    let name = name.trim();
    if !name.is_empty() {
        tx.exec(
            "UPDATE desktops SET name = ? WHERE ephemeral != 0 AND id IN (SELECT desktop_id FROM launch_desktops WHERE kind = ? AND item_id = ?)",
            [name, kind, item_id],
        )?;
    }
    Ok(())
}

fn insert_named_launch_desktop(
    at: &Arranging,
    profile_id: &str,
    kind: &str,
    id: &str,
    missing_id: &str,
) -> Result<Desktop> {
    let item = load_launch_item(at.tx, kind, id)?;
    let mut desktop = insert_desktop(at.tx, at.now, profile_id, &item.name, 0)?;
    desktop.ephemeral = at.tx.value(
        "SELECT COUNT(*) = 1 FROM launch_desktops WHERE desktop_id = ?",
        [missing_id],
    )?;
    if desktop.ephemeral {
        at.tx.exec(
            "UPDATE desktops SET ephemeral = 1 WHERE id = ?",
            [&desktop.id],
        )?;
    }
    rebind_launch_desktop(at, missing_id, &desktop.id)?;
    Ok(desktop)
}

/// Every item of the old desktop goes to the new one, and its own revision with it.
fn rebind_launch_desktop(at: &Arranging, old_id: &str, new_id: &str) -> Result<()> {
    at.tx.exec(
        "UPDATE automation_definitions SET revision = revision + 1
  WHERE id IN (SELECT item_id FROM launch_desktops WHERE kind = 'automation' AND desktop_id = ?)",
        [old_id],
    )?;
    let members = docstore::collection_in(at.tx, crew::NAMESPACE, crew::COLLECTION_MEMBERS)?;
    if let Some(members) = members {
        let ids: Vec<String> = at.tx.column(
            "SELECT item_id FROM launch_desktops WHERE kind = 'crew' AND desktop_id = ?",
            [old_id],
        )?;
        for id in ids {
            let Some(member) = docstore::document_in(at.tx, &members, &id)? else {
                continue;
            };
            let write = Write {
                namespace: crew::NAMESPACE.into(),
                collection: crew::COLLECTION_MEMBERS.into(),
                id,
                change: Change::Put(member.body),
                expected: Some(member.rev),
            };
            let now = at.store.clock.wall();
            at.store.documents.writing().commit(at.tx, &[write], now)?;
        }
    }
    at.tx.exec(
        "UPDATE launch_desktops SET desktop_id = ? WHERE desktop_id = ?",
        [new_id, old_id],
    )?;
    Ok(())
}

/// Makes a desktop that is not there only for a numbered id. Whether it was made is the second of the answer.
pub(crate) fn load_or_create_numbered_desktop(
    tx: &Connection,
    now: &str,
    profile_id: &str,
    id: &str,
) -> Result<(Desktop, bool)> {
    match load_desktop(tx, id) {
        Err(err) if not_found(&err) && profiles::is_numbered_desktop_id(profile_id, id) => {
            let slot = profiles::desktop_slot(id);
            Ok((insert_desktop(tx, now, profile_id, "", slot)?, true))
        }
        loaded => Ok((loaded?, false)),
    }
}

/// The desktop that the session was last on, when it is still one of its profile, or else the item's.
fn background_desktop(
    at: &Arranging,
    profile: &Profile,
    session_id: &str,
    kind: &str,
    id: &str,
    reopen: bool,
) -> Result<Desktop> {
    if reopen {
        let query = "SELECT last_desktop_id FROM sessions WHERE id = ?";
        let last: String = at.tx.value(query, [session_id])?;
        match load_or_create_numbered_desktop(at.tx, at.now, profile.id.as_str(), &last) {
            Ok((desktop, _))
                if desktop.profile_id == profile.id && !at.store.unlisted_home(&desktop) =>
            {
                return Ok(desktop);
            }
            Err(err) if !not_found(&err) => return Err(err),
            _ => {}
        }
    }
    let desktop = launch_item_desktop(at, profile, kind, id)?;
    match at.store.unlisted_home(&desktop) {
        true => load_launch_desktop(at.tx, profile, ""),
        false => Ok(desktop),
    }
}

const REMOVABLE_DESKTOP: &str = "tree_json = '' AND id != (SELECT current_desktop_id FROM profiles WHERE id = desktops.profile_id) AND NOT EXISTS (SELECT 1 FROM profile_migration WHERE phase = 'placement_required') AND ((name = '' AND NOT EXISTS (SELECT 1 FROM launch_desktops WHERE desktop_id = desktops.id)) OR ephemeral != 0) AND kind = 'desktop'";

pub(crate) fn has_stale_stamps(tx: &Connection) -> Result<bool> {
    let query = format!(
        "SELECT EXISTS(SELECT 1 FROM desktops WHERE (empty_since = '') = ({REMOVABLE_DESKTOP}))"
    );
    Ok(tx.value(&query, [])?)
}

/// Notes since when each desktop that may go is empty. True when one became so now.
pub(crate) fn stamp_empty_desktops(tx: &Connection, now: &str) -> Result<bool> {
    if !has_stale_stamps(tx)? {
        return Ok(false);
    }
    tx.exec(
        &format!("UPDATE desktops SET empty_since = '' WHERE empty_since != '' AND NOT ({REMOVABLE_DESKTOP})"),
        [],
    )?;
    let stamped = tx.exec(
        &format!(
            "UPDATE desktops SET empty_since = ? WHERE empty_since = '' AND {REMOVABLE_DESKTOP}"
        ),
        [now],
    )?;
    Ok(stamped > 0)
}

fn stored_moment(text: &str) -> Result<SystemTime> {
    golang::parse_rfc3339(text)
        .ok_or_else(|| StoreError::new(format!("parsing time {}", quote(text))))
}

/// Tells of the automations and the crew members that open on the desktop.
pub(crate) fn append_launch_desktop_facts(at: &Arranging, desktop_id: &str) -> Result<()> {
    let items: Vec<(String, String)> = at.tx.all(
        "SELECT kind,item_id FROM launch_desktops WHERE desktop_id = ?",
        [desktop_id],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    for (kind, id) in items {
        let name = match &kind[..] {
            "automation" => "automation.changed",
            _ => "crew.updated",
        };
        bus::append(at.tx, &[Event::new(name, &id)], at.store.clock.wall())?;
    }
    Ok(())
}

/// Go's bindTerminalTx: the terminal is the session's, and no longer an ask's, a check's or a sign-in's.
pub(crate) fn bind_terminal(tx: &Connection, terminal: &str, session: &str) -> Result<()> {
    tx.exec(
        "INSERT INTO terminal_bindings (terminal_id, session_id) VALUES (?, ?)
 ON CONFLICT(terminal_id) DO UPDATE SET session_id = excluded.session_id, ask_id = NULL, move_check = NULL, chat_sign_in_agent = NULL",
        [terminal, session],
    )?;
    Ok(())
}

impl Store {
    pub async fn launch_desktop_label(&self, desktop_id: &str) -> Result<String> {
        let id = desktop_id.to_string();
        let read = move |at: &Arranging| label_of_desktop(at.tx, &id);
        self.0.profiles_read(read).await
    }

    /// `kind` is automation or crew.
    pub(crate) async fn launch_desktop_item(
        &self,
        kind: &str,
        id: &str,
    ) -> Result<LaunchDesktopItem> {
        let (kind, id) = (kind.to_string(), id.to_string());
        let read = move |at: &Arranging| load_launch_item(at.tx, &kind, &id);
        self.0.profiles_read(read).await
    }

    pub(crate) async fn launch_desktop_items(
        &self,
        profile_id: &str,
    ) -> Result<Vec<LaunchDesktopItem>> {
        let profile_id = profile_id.to_string();
        let read = move |at: &Arranging| {
            let mut items = launch_items(at.tx)?;
            items.retain(|item| item.profile_id == profile_id);
            Ok(items)
        };
        self.0.profiles_read(read).await
    }

    /// The item, and the desktops of its profile.
    pub(crate) async fn launch_desktop_choices(
        &self,
        kind: &str,
        id: &str,
    ) -> Result<(LaunchDesktopItem, Vec<Desktop>)> {
        let (kind, id) = (kind.to_string(), id.to_string());
        let read = move |at: &Arranging| {
            let item = load_launch_item(at.tx, &kind, &id)?;
            let desktops = profile_desktops(at.tx, &item.profile_id)?;
            let mut desktops = at.store.listed_desktops(desktops);
            mark_ephemeral_desktops(at.tx, &item.profile_id, &mut desktops)?;
            Ok((item, desktops))
        };
        self.0.profiles_read(read).await
    }

    pub(crate) async fn set_launch_desktop(
        &self,
        kind: &str,
        id: &str,
        setting: LaunchDesktopSetting,
        facts: Vec<Event>,
    ) -> Result<()> {
        let (kind, id) = (kind.to_string(), id.to_string());
        let set = move |at: &Arranging| {
            save_launch_setting(at.tx, at.now, &kind, &id, &setting, true)?;
            bus::append(at.tx, &facts, at.store.clock.wall())?;
            Ok(())
        };
        self.0.profiles_tx(set).await
    }

    /// Places a session that nobody waits for on the desktop of the item that launched it, without the focus. One that
    /// opens again goes to the desktop it was on. The answer has the new pane's id.
    pub async fn place_background_session(
        &self,
        session_id: &str,
        pane_kind: &str,
        runtime_id: &str,
        kind: &str,
        id: &str,
        reopen: bool,
    ) -> Result<(Desktop, String)> {
        let [session_id, pane_kind, runtime_id, kind, id] =
            [session_id, pane_kind, runtime_id, kind, id].map(str::to_string);
        let place = move |at: &Arranging| {
            let profile_id = open_session_profile_id(at.tx, &session_id)?;
            let profile = load_live_profile(at.tx, &profile_id)?;
            let desktop = background_desktop(at, &profile, &session_id, &kind, &id, reopen)?;
            let request = SessionPlacementRequest {
                title: session_label_in(at.tx, &session_id)?,
                session_id,
                kind: pane_kind,
                runtime_id,
                direction: DIRECTION_VERTICAL.into(),
                status: PANE_STATUS_READY.into(),
                ..SessionPlacementRequest::default()
            };
            let pane_id = new_profile_entity_id("pane");
            let placed = place_session_in_tree(at.tx, desktop, &request, &pane_id)?;
            let desktop = write_arrangement(at.tx, at.now, placed, &HashMap::new())?;
            Ok((desktop, pane_id))
        };
        self.0.profiles_tx(place).await
    }

    /// Writes a crew member's document together with its launch desktop.
    pub async fn commit_crew_settings(
        &self,
        write: Write,
        now: SystemTime,
        setting: LaunchDesktopSetting,
        extra: Vec<Event>,
    ) -> Result<Written> {
        let commit = move |at: &Arranging| {
            let member = write.id.clone();
            let mut written = at.store.documents.writing().commit(at.tx, &[write], now)?;
            save_launch_setting(at.tx, at.now, "crew", &member, &setting, false)?;
            bus::append(at.tx, &extra, now)?;
            Ok(written.remove(0))
        };
        self.0.profiles_tx(commit).await
    }

    /// The hook gets the moment when a desktop became one that `remove_empty_desktops` removes after its grace. It runs
    /// where the hook of `on_terminal_bindings` does, under the same rule.
    pub fn on_empty_desktop(&self, hook: impl Fn(SystemTime) + Send + Sync + 'static) {
        self.0.profiles.on_empty_desktop(Box::new(hook));
    }

    /// Removes the desktops that have been empty for as long as `grace`. The answer are the profiles that lost one, and
    /// when the next desktop is due.
    pub async fn remove_empty_desktops(
        &self,
        grace: Duration,
    ) -> Result<(Vec<String>, Option<SystemTime>)> {
        let remove = move |at: &Arranging| {
            stamp_empty_desktops(at.tx, at.now)?;
            let cutoff = golang::sortable(stored_moment(at.now)? - grace);
            let due = "empty_since != '' AND empty_since <= ?";
            let profile_ids = at.tx.column(
                &format!("SELECT DISTINCT profile_id FROM desktops WHERE {due}"),
                [&cutoff],
            )?;
            let ids: Vec<String> = at
                .tx
                .column(&format!("SELECT id FROM desktops WHERE {due}"), [&cutoff])?;
            for id in ids {
                delete_desktop(at.tx, &id)?;
            }
            let earliest: String = at.tx.value(
                "SELECT COALESCE(MIN(empty_since), '') FROM desktops WHERE empty_since != ''",
                [],
            )?;
            let next = match &earliest[..] {
                "" => None,
                since => Some(stored_moment(since)? + grace),
            };
            Ok((profile_ids, next))
        };
        self.0.profiles_tx(remove).await
    }

    async fn bind_elsewhere(&self, query: &'static str, params: [String; 3]) -> Result<()> {
        let bind = move |at: &Arranging| {
            at.tx.exec(query, params)?;
            Ok(())
        };
        self.0.profiles_tx(bind).await
    }

    pub async fn bind_without_tile(&self, session: &str, terminal: &str) -> Result<()> {
        let (session, terminal) = (session.to_string(), terminal.to_string());
        let bind = move |at: &Arranging| bind_terminal(at.tx, &terminal, &session);
        self.0.profiles_tx(bind).await
    }

    /// Shows the terminal in an ask that is still open.
    pub async fn place_in_ask(&self, session: &str, terminal: &str, ask_id: &str) -> Result<()> {
        let params = [terminal, session, ask_id, ask_id].map(str::to_string);
        let place = move |at: &Arranging| {
            let query = format!(
                "INSERT INTO terminal_bindings (terminal_id, session_id, ask_id)
 SELECT ?, ?, ? WHERE EXISTS (SELECT 1 FROM asks WHERE id = ? AND {OPEN_ASK})
 ON CONFLICT(terminal_id) DO UPDATE SET session_id = excluded.session_id, ask_id = excluded.ask_id, move_check = NULL, chat_sign_in_agent = NULL"
            );
            expect_open_ask(at.tx.exec(&query, params))
        };
        self.0.profiles_tx(place).await
    }

    pub async fn place_in_move_check(
        &self,
        session: &str,
        terminal: &str,
        check: &str,
    ) -> Result<()> {
        self.bind_elsewhere(
            "INSERT INTO terminal_bindings (terminal_id, session_id, move_check) VALUES (?, ?, ?)
 ON CONFLICT(terminal_id) DO UPDATE SET session_id = excluded.session_id, ask_id = NULL, move_check = excluded.move_check, chat_sign_in_agent = NULL",
            [terminal, session, check].map(str::to_string),
        )
        .await
    }

    pub async fn place_in_chat_sign_in(
        &self,
        session: &str,
        terminal: &str,
        sign_in: ChatSignInPlace,
    ) -> Result<()> {
        self.bind_elsewhere(
            "INSERT INTO terminal_bindings (terminal_id, session_id, chat_sign_in_agent) VALUES (?, ?, ?)
 ON CONFLICT(terminal_id) DO UPDATE SET session_id = excluded.session_id, ask_id = NULL, move_check = NULL, chat_sign_in_agent = excluded.chat_sign_in_agent",
            [terminal.into(), session.into(), sign_in.agent],
        )
        .await
    }

    async fn terminals_held(
        &self,
        query: String,
        params: impl Params + Send + 'static,
        holder: fn(&mut TerminalBinding) -> &mut String,
    ) -> Result<Vec<TerminalBinding>> {
        let binding = move |row: &Row| {
            let mut binding = TerminalBinding {
                terminal_id: row.get(0)?,
                session_id: row.scalar(1)?,
                ..TerminalBinding::default()
            };
            *holder(&mut binding) = row.get(2)?;
            Ok(binding)
        };
        let read = move |files: &Files| Ok(files.home().all(&query, params, binding)?);
        self.0.read(read).await
    }

    /// Of the sessions on one host.
    pub async fn terminals_of_move_checks(&self, host: &str) -> Result<Vec<TerminalBinding>> {
        let query = format!("{MOVE_CHECK_TERMINALS} AND s.host = ? ORDER BY b.terminal_id");
        self.terminals_held(query, [host.to_string()], |held| &mut held.move_check)
            .await
    }

    pub async fn terminals_of_all_move_checks(&self) -> Result<Vec<TerminalBinding>> {
        let query = format!("{MOVE_CHECK_TERMINALS} ORDER BY b.terminal_id");
        self.terminals_held(query, [], |held| &mut held.move_check)
            .await
    }

    pub async fn terminals_of_closed_asks(&self) -> Result<Vec<TerminalBinding>> {
        let query = format!(
            "SELECT b.terminal_id, b.session_id, b.ask_id FROM terminal_bindings b JOIN sessions s ON s.id = b.session_id
 WHERE b.ask_id IS NOT NULL
 AND NOT EXISTS (SELECT 1 FROM asks a WHERE a.id = b.ask_id AND a.{OPEN_ASK}) ORDER BY b.terminal_id"
        );
        self.terminals_held(query, [], |held| &mut held.ask_id)
            .await
    }
}

const MOVE_CHECK_TERMINALS: &str = "SELECT b.terminal_id, b.session_id, b.move_check FROM terminal_bindings b JOIN sessions s ON s.id = b.session_id
 WHERE b.move_check IS NOT NULL";
