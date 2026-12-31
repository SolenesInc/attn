use std::collections::{HashMap, HashSet};

use attn_foundation::rankkey;
use attn_garden::profilemigration::{
    self, GroupState, Manifest, Outcome, PHASE_COMPLETE, PHASE_PLACEMENT_REQUIRED, Plan,
};
use attn_garden::profiles::{Desktop, MigrationState, Profile};
use attn_protocol::ProfileErrorCode;
use attn_rt::golang::quote;
use rusqlite::{Connection, OptionalExtension, params};

use crate::error::{Result, StoreError};
use crate::home_desktop::ordinary_desktops;
use crate::launch_desktops::{
    finish_launch_migration, place_every_profiles_remainder, place_migration_remainder,
};
use crate::profiles::{
    Arranging, delete_desktop, load_live_profile, new_desktop_id, new_split_id, profile_desktops,
    refused, write_arrangement, write_profile,
};
use crate::sql::Sql;
use crate::store::Store;

/// Go writes a plan that was never made with a null.
const NO_PLAN: &str = r#"{"desktops":null}"#;

#[derive(Default)]
pub(crate) struct ProfileMigration {
    pub state: MigrationState,
    manifest: Manifest,
    plan: Plan,
    live: Vec<GroupState>,
}

impl ProfileMigration {
    fn placement_required(&self) -> bool {
        self.state.phase == PHASE_PLACEMENT_REQUIRED
    }
}

fn load_profile_migration(tx: &Connection) -> Result<ProfileMigration> {
    let state = tx.one(
        "SELECT schema_version, phase, revision, imported_groups, draft FROM profile_migration WHERE id = 1",
        [],
        |row| {
            Ok(MigrationState {
                schema_version: row.get(0)?,
                phase: row.get(1)?,
                revision: row.get(2)?,
                imported_groups: row.get(3)?,
                draft: row.get(4)?,
            })
        },
    );
    let Some(state) = state.optional()? else {
        let reason = "no workspace conversion is recorded in this database";
        return Err(refused(ProfileErrorCode::NotFound, reason));
    };
    let manifest = profilemigration::decode_manifest(&state.imported_groups)?;
    let mut view = ProfileMigration {
        state,
        manifest,
        ..ProfileMigration::default()
    };
    if !view.placement_required() {
        return Ok(view);
    }
    let plan = profilemigration::decode_plan(&view.state.draft)?;
    let desktops = profile_desktops(tx, &view.manifest.profile_id)?;
    view.live = profilemigration::live_groups(&view.manifest, &desktops);
    view.plan = plan.reconcile(&desktops).retire(&view.live);
    Ok(view)
}

pub(crate) fn save_migration_row(tx: &Connection, view: &mut ProfileMigration) -> Result<()> {
    view.state.draft = match view.plan.desktops.is_empty() {
        true => NO_PLAN.into(),
        false => profilemigration::encode_plan(&view.plan)?,
    };
    view.state.revision += 1;
    tx.exec(
        "UPDATE profile_migration SET phase = ?, revision = ?, draft = ? WHERE id = 1",
        params![view.state.phase, view.state.revision, view.state.draft],
    )?;
    Ok(())
}

fn finish_placement(at: &Arranging, view: &mut ProfileMigration) -> Result<()> {
    let mut profile = load_live_profile(at.tx, &view.manifest.profile_id)?;
    let current = ordinary_desktops(profile_desktops(at.tx, profile.id.as_str())?);
    let destinations: Vec<String> = at
        .tx
        .column("SELECT DISTINCT desktop_id FROM launch_desktops", [])?;
    let destinations: HashSet<String> = destinations.into_iter().collect();
    let outcome = profilemigration::materialize(
        &view.plan,
        &view.live,
        &current,
        &destinations,
        new_split_id,
    )?;
    write_outcome(at, &mut profile, &current, outcome)?;
    view.state.phase = PHASE_COMPLETE.into();
    place_migration_remainder(at.tx, at.now, &profile)
}

fn write_outcome(
    at: &Arranging,
    profile: &mut Profile,
    current: &[Desktop],
    outcome: Outcome,
) -> Result<()> {
    let (tx, now) = (at.tx, at.now);
    for desktop in current {
        tx.exec(
            "DELETE FROM desktop_panes WHERE desktop_id = ?",
            [&desktop.id],
        )?;
    }
    for id in &outcome.deleted {
        delete_desktop(tx, id)?;
    }
    let keys = current.iter().map(|desktop| &desktop.order_key);
    let mut last_key = keys.max().cloned().unwrap_or_default();
    let mut written = Vec::with_capacity(outcome.desktops.len());
    for mut desktop in outcome.desktops {
        if desktop.id.is_empty() {
            last_key = rankkey::after(&last_key);
            desktop.order_key.clone_from(&last_key);
            desktop.id = new_desktop_id(profile.id.as_str(), desktop.shortcut_slot);
            desktop.profile_id.clone_from(&profile.id);
            desktop.revision = 0;
            tx.exec(
                "INSERT INTO desktops (id, profile_id, name, order_key, tree_json, active_pane_id, revision, created_at, updated_at)
				VALUES (?, ?, '', ?, '', '', 0, ?, ?)",
                params![desktop.id, profile.id.as_str(), desktop.order_key, now, now],
            )?;
        }
        written.push(write_arrangement(tx, now, desktop, &HashMap::new())?.id);
    }
    let Some(first) = written.first() else {
        return Err(StoreError::new(
            "finishing the migration would leave the Default profile without a desktop",
        ));
    };
    if !written.contains(&profile.current_desktop_id) {
        profile.current_desktop_id.clone_from(first);
    }
    write_profile(tx, profile)
}

pub(crate) fn ensure_no_pending_migration(tx: &Connection, profile: &Profile) -> Result<()> {
    let found: Option<(String, String)> = tx
        .one(
            "SELECT phase, imported_groups FROM profile_migration WHERE id = 1",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?;
    let Some((_, groups)) = found.filter(|(phase, _)| phase == PHASE_PLACEMENT_REQUIRED) else {
        return Ok(());
    };
    if profilemigration::decode_manifest(&groups)?.profile_id == profile.id.as_str() {
        let reason = format!(
            "profile {} holds the workspace migration that is still waiting for placement; finish the migration before deleting it",
            quote(&profile.name)
        );
        return Err(refused(ProfileErrorCode::Invalid, reason));
    }
    Ok(())
}

impl Store {
    /// Finishes the conversion of the old workspaces without asking anyone. Nothing happens when it is complete.
    pub async fn finish_pending_profile_migration(&self) -> Result<()> {
        let finish = |at: &Arranging| {
            let found: Option<(String, bool)> = at
                .tx
                .one(
                    "SELECT phase, launch_review_complete FROM profile_migration WHERE id = 1",
                    [],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .optional()?;
            if found.is_none_or(|(phase, reviewed)| phase == PHASE_COMPLETE && reviewed) {
                return Ok(());
            }
            let mut view = load_profile_migration(at.tx)?;
            match view.placement_required() {
                true => finish_placement(at, &mut view)?,
                false => place_every_profiles_remainder(at.tx, at.now)?,
            }
            finish_launch_migration(at.tx, &mut view)
        };
        self.0.profiles_tx(finish).await
    }
}
