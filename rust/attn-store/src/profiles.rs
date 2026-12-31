//! Profiles, the desktops of each, and the tiles where sessions show.

mod arrange;
mod delete;
mod desktops;
mod edits;
mod moves;
mod place;
mod rows;

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::SystemTime;

use attn_garden::profiles::{self, Desktop, FIRST_SHORTCUT_SLOT, Profile};
use attn_protocol::{LeafMoved, ProfileErrorCode, ProfileID};
use attn_rt::bus::Event;
use attn_rt::golang::{self, quote};
use parking_lot::Mutex;
use rusqlite::{Connection, OptionalExtension, Transaction, params};

use crate::bus;
use crate::error::{Kind, Result, StoreError};
use crate::files::Files;
use crate::home_desktop::insert_home_desktop;
use crate::launch_desktops::{has_stale_stamps, mark_ephemeral_desktops, stamp_empty_desktops};
use crate::sql::Sql;
use crate::store::{Shared, Store};

pub(crate) use arrange::{checked_edit, pane_creation_times, write_arrangement};
pub use delete::DeleteProfileFacts;
pub(crate) use desktops::order_desktops;
pub use moves::{LeafMove, LeafMoveRequest, SessionDesktopMove};
pub use place::SessionPlacementRequest;
pub(crate) use place::{
    load_launch_desktop, open_session_profile_id, place_session_in_tree, remove_session_placement,
    remove_session_tiles, require_terminal,
};
pub(crate) use rows::{
    delete_desktop, insert_desktop, load_desktop, load_live_profile, load_profile, new_desktop_id,
    profile_desktops, write_profile,
};

/// It gets the moment when a desktop became empty. It runs where a `BindingsHook` does, under the same rule.
type EmptyDesktopHook = Box<dyn Fn(SystemTime) + Send + Sync>;

/// What the store keeps in memory about profiles.
#[derive(Default)]
pub(crate) struct ProfilesMemory {
    home_listed: AtomicBool,
    changes: Mutex<Changes>,
    empty_desktop: Mutex<Option<EmptyDesktopHook>>,
}

#[derive(Default)]
struct Changes {
    seq: i64,
    /// For each profile whose arrangement was read, where its next move goes.
    tails: HashMap<String, Arc<MoveBatch>>,
}

/// The leaves that one move carried, and the place for the next move. Only those who hold an earlier batch keep it.
#[derive(Default)]
struct MoveBatch(OnceLock<(Vec<LeafMoved>, Arc<MoveBatch>)>);

impl Drop for MoveBatch {
    /// One after the other: a client that has not read for long lets go of a chain longer than the stack.
    fn drop(&mut self) {
        let mut rest = self.0.take();
        while let Some((_, next)) = rest {
            rest = Arc::into_inner(next).and_then(|mut next| next.0.take());
        }
    }
}

/// How far the reader of an arrangement knows its profile's changes.
#[derive(Clone, Default)]
pub struct ArrangementCursor {
    pub seq: i64,
    profile_id: String,
    tail: Arc<MoveBatch>,
}

impl ArrangementCursor {
    pub fn moves_since(&self, previous: &ArrangementCursor) -> Vec<LeafMoved> {
        let mut moved = Vec::new();
        if previous.profile_id != self.profile_id || previous.seq >= self.seq {
            return moved;
        }
        let mut batch = &previous.tail;
        while !Arc::ptr_eq(batch, &self.tail) {
            let Some((leaves, next)) = batch.0.get() else {
                break;
            };
            moved.extend_from_slice(leaves);
            batch = next;
        }
        moved
    }
}

impl ProfilesMemory {
    pub(crate) fn home_listed(&self) -> bool {
        self.home_listed.load(Ordering::Acquire)
    }

    /// Who reads the arrangement next sees that it changed.
    pub(crate) fn count_change(&self) {
        self.changes.lock().seq += 1;
    }

    pub(crate) fn list_home(&self, listed: bool) {
        self.home_listed.store(listed, Ordering::Release);
    }

    fn cursor(&self, profile_id: &str) -> ArrangementCursor {
        let mut changes = self.changes.lock();
        let tail = changes.tails.entry(profile_id.into()).or_default().clone();
        ArrangementCursor {
            seq: changes.seq,
            profile_id: profile_id.into(),
            tail,
        }
    }

    fn moved(&self, done: &LeafMove) {
        let mut changes = self.changes.lock();
        let Some(tail) = changes.tails.get_mut(done.source.profile_id.as_str()) else {
            return;
        };
        let next = Arc::<MoveBatch>::default();
        let told = tail.0.set((done.moved.clone(), next.clone()));
        debug_assert!(told.is_ok(), "a tail holds no move yet");
        *tail = next;
    }

    pub(crate) fn on_empty_desktop(&self, hook: EmptyDesktopHook) {
        *self.empty_desktop.lock() = Some(hook);
    }

    pub(crate) fn announce_empty_desktop(&self, emptied_at: SystemTime) {
        if let Some(hook) = &*self.empty_desktop.lock() {
            hook(emptied_at);
        }
    }
}

/// What a change of the arrangement works with.
pub(crate) struct Arranging<'a> {
    pub tx: &'a Transaction<'a>,
    /// The moment of the change, as the rows hold it.
    pub now: &'a str,
    pub store: &'a Shared,
}

pub(crate) fn refused(code: ProfileErrorCode, reason: impl Into<String>) -> StoreError {
    StoreError::of(Kind::Profile(code), reason)
}

pub(crate) fn new_profile_entity_id(prefix: &str) -> String {
    format!("{prefix}-{}", uuid::Uuid::new_v4())
}

pub(crate) fn new_split_id() -> String {
    new_profile_entity_id("split")
}

impl Files<'_> {
    /// Go's profilesTx, for a caller that has the writer already. An error of `work` writes nothing.
    pub(crate) fn arrange<T, E>(
        &self,
        moved: fn(&T) -> Option<&LeafMove>,
        work: impl FnOnce(&Arranging) -> std::result::Result<T, E>,
    ) -> Result<std::result::Result<T, E>> {
        let store = self.store;
        store.profiles.changes.lock().seq += 1;
        let tx = self.begin()?;
        let at = store.clock.wall();
        let now = &golang::sortable(at)[..];
        let done = match work(&Arranging {
            tx: &tx,
            now,
            store,
        }) {
            Ok(done) => done,
            Err(err) => return Ok(Err(err)),
        };
        self.commit_arrangement(tx, at, moved(&done))?;
        Ok(Ok(done))
    }

    /// Commits rows that may have emptied a desktop, and then says what changed.
    fn commit_arrangement(
        &self,
        tx: Transaction,
        at: SystemTime,
        moved: Option<&LeafMove>,
    ) -> Result<()> {
        let emptied = stamp_empty_desktops(&tx, &golang::sortable(at))?;
        tx.commit()?;
        if let Some(moved) = moved.filter(|moved| !moved.moved.is_empty()) {
            self.store.profiles.moved(moved);
        }
        self.announce_terminal_bindings();
        if emptied {
            self.store.profiles.announce_empty_desktop(at);
        }
        Ok(())
    }
}

impl Shared {
    pub(crate) async fn profiles_tx<T: Send + 'static>(
        self: &Arc<Self>,
        work: impl FnOnce(&Arranging) -> Result<T> + Send + 'static,
    ) -> Result<T> {
        self.profiles_move_tx(|_| None, work).await
    }

    /// `profiles_tx` for work that changes nothing. A desktop that another write emptied is stamped by whoever works with
    /// the profiles next, so then the work goes to the writer.
    pub(crate) async fn profiles_read<T: Send + 'static>(
        self: &Arc<Self>,
        work: impl FnOnce(&Arranging) -> Result<T> + Send + 'static,
    ) -> Result<T> {
        let read = self.read_tx(move |files, tx| {
            if has_stale_stamps(tx)? {
                return Ok(Err(work));
            }
            files.store.profiles.changes.lock().seq += 1;
            let now = golang::sortable(files.store.clock.wall());
            let done = work(&Arranging {
                tx,
                now: &now,
                store: files.store,
            })?;
            files.announce_terminal_bindings();
            Ok(Ok(done))
        });
        match read.await? {
            Ok(done) => Ok(done),
            Err(work) => self.profiles_tx(work).await,
        }
    }

    /// Who reads the arrangement next hears of the leaves of the move that `moved` finds in the answer.
    async fn profiles_move_tx<T: Send + 'static>(
        self: &Arc<Self>,
        moved: fn(&T) -> Option<&LeafMove>,
        work: impl FnOnce(&Arranging) -> Result<T> + Send + 'static,
    ) -> Result<T> {
        let arrange = move |files: &mut Files| files.arrange(moved, work)?;
        self.locked(arrange).await
    }
}

fn ensure_live_profile_name_free(tx: &Connection, name: &str, except_id: &str) -> Result<()> {
    let holder: Option<(String, String)> = tx
        .one(
            "SELECT id, name FROM profiles WHERE name = ? COLLATE NOCASE AND deleted_at = '' AND id != ?",
            [name, except_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?;
    let Some((holder, holder_name)) = holder else {
        return Ok(());
    };
    let (name, holder_name) = (quote(name), quote(&holder_name));
    Err(refused(
        ProfileErrorCode::NameTaken,
        format!(
            "profile name {name} is already used by profile {holder_name} ({holder}); names ignore case"
        ),
    ))
}

impl Store {
    /// The fact is empty when nobody is to hear of the new profile.
    pub async fn create_profile(
        &self,
        name: &str,
        created_fact: &str,
    ) -> Result<(Profile, Desktop)> {
        let (name, created_fact) = (name.to_string(), created_fact.to_string());
        let create = move |at: &Arranging| {
            let (tx, now) = (at.tx, at.now);
            let name = profiles::validate_name("profile", &name)?;
            ensure_live_profile_name_free(tx, name, "")?;
            let mut profile = Profile {
                id: ProfileID::new(new_profile_entity_id("profile")),
                name: name.into(),
                revision: 1,
                ..Profile::default()
            };
            let desktop = insert_desktop(tx, now, profile.id.as_str(), "", FIRST_SHORTCUT_SLOT)?;
            insert_home_desktop(tx, now, profile.id.as_str())?;
            profile.current_desktop_id = match at.store.profiles.home_listed() {
                true => profiles::home_desktop_id(profile.id.as_str()),
                false => desktop.id.clone(),
            };
            tx.exec(
                "INSERT INTO profiles (id, name, current_desktop_id, last_used_at, revision, created_at, deleted_at)
			VALUES (?, ?, ?, '', 1, ?, '')",
                params![profile.id.as_str(), profile.name, profile.current_desktop_id, now],
            )?;
            if !created_fact.is_empty() {
                let created = Event::new(&created_fact, profile.id.as_str());
                bus::append(tx, &[created], at.store.clock.wall())?;
            }
            Ok((profile, desktop))
        };
        self.0.profiles_tx(create).await
    }

    pub async fn live_profile(&self, id: &str) -> Result<Profile> {
        let id = id.to_string();
        let read = move |at: &Arranging| load_live_profile(at.tx, &id);
        self.0.profiles_read(read).await
    }

    pub async fn get_profile(&self, id: &str) -> Result<Profile> {
        let id = id.to_string();
        let read = move |at: &Arranging| load_profile(at.tx, &id);
        self.0.profiles_read(read).await
    }

    pub async fn list_profiles(&self, include_deleted: bool) -> Result<Vec<Profile>> {
        let which = match include_deleted {
            true => "",
            false => " WHERE deleted_at = ''",
        };
        let list = move |at: &Arranging| rows::profiles(at.tx, which, "created_at, id");
        self.0.profiles_read(list).await
    }

    pub async fn most_recently_used_profile(&self) -> Result<Profile> {
        let read = |at: &Arranging| {
            let order = "last_used_at DESC, created_at, id LIMIT 1";
            let mut found = rows::profiles(at.tx, " WHERE deleted_at = ''", order)?;
            found
                .pop()
                .ok_or_else(|| refused(ProfileErrorCode::NotFound, "no profile exists"))
        };
        self.0.profiles_read(read).await
    }

    pub async fn rename_profile(
        &self,
        id: &str,
        name: &str,
        expected_revision: i64,
        facts: Vec<Event>,
    ) -> Result<Profile> {
        let (id, name) = (id.to_string(), name.to_string());
        let rename = move |at: &Arranging| {
            let name = profiles::validate_name("profile", &name)?;
            let mut profile = load_live_profile(at.tx, &id)?;
            require_revision("profile", &id, expected_revision, profile.revision)?;
            ensure_live_profile_name_free(at.tx, name, &id)?;
            profile.name = name.into();
            write_profile(at.tx, &mut profile)?;
            bus::append(at.tx, &facts, at.store.clock.wall())?;
            Ok(profile)
        };
        self.0.profiles_tx(rename).await
    }

    pub async fn select_profile(&self, id: &str) -> Result<Profile> {
        let id = id.to_string();
        let select = move |at: &Arranging| {
            let mut profile = load_live_profile(at.tx, &id)?;
            touch_profile_use(at, &mut profile)?;
            Ok(profile)
        };
        self.0.profiles_tx(select).await
    }

    pub(crate) async fn profile_arrangement(&self, id: &str) -> Result<(Profile, Vec<Desktop>)> {
        let (profile, desktops, _) = self.profile_arrangement_seq(id).await?;
        Ok((profile, desktops))
    }

    pub(crate) async fn profile_arrangement_seq(
        &self,
        id: &str,
    ) -> Result<(Profile, Vec<Desktop>, ArrangementCursor)> {
        let id = id.to_string();
        let read = move |at: &Arranging| {
            let profile = load_profile(at.tx, &id)?;
            let mut desktops = at.store.listed_desktops(profile_desktops(at.tx, &id)?);
            let cursor = at.store.profiles.cursor(&id);
            mark_ephemeral_desktops(at.tx, &id, &mut desktops)?;
            Ok((profile, desktops, cursor))
        };
        self.0.profiles_read(read).await
    }

    pub async fn profile_session_ids(&self, profile_id: &str) -> Result<Vec<String>> {
        let id = profile_id.to_string();
        let query = "SELECT id FROM sessions WHERE profile_id = ?";
        self.0
            .read(move |files| Ok(files.home().column(query, [id])?))
            .await
    }

    /// The chief's session of each profile that has one.
    pub async fn profile_chiefs(&self) -> Result<HashMap<String, String>> {
        let read = |at: &Arranging| {
            let query = "SELECT id, chief_session_id FROM profiles WHERE deleted_at = '' AND chief_session_id != ''";
            let chiefs = at.tx.all(query, [], |row| Ok((row.get(0)?, row.get(1)?)))?;
            Ok(chiefs.into_iter().collect())
        };
        self.0.profiles_read(read).await
    }
}

fn require_revision(entity: &str, id: &str, expected: i64, current: i64) -> Result<()> {
    if expected != current {
        return Err(profiles::Error::stale(entity, id, expected, current).into());
    }
    Ok(())
}

fn touch_profile_use(at: &Arranging, profile: &mut Profile) -> Result<()> {
    profile.last_used_at = at.now.into();
    at.tx.exec(
        "UPDATE profiles SET last_used_at = ? WHERE id = ?",
        [at.now, profile.id.as_str()],
    )?;
    Ok(())
}
