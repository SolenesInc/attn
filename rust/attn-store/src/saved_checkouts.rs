use std::time::SystemTime;

use attn_rt::gojson::{self, is_default};
use attn_rt::golang::{self, quote, rfc3339_nano, zero_if_null};
use rusqlite::params;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::value::RawValue;

use crate::error::{Result, StoreError};
use crate::files::{Files, begin};
use crate::sql::{Row, Sql};
use crate::store::Store;
use crate::worktree::{SetupPlugins, read_setup, setup_column};

pub const SAVED_CHECKOUT_SAVING: &str = "saving";
pub const SAVED_CHECKOUT_SAVED: &str = "saved";
pub const SAVED_CHECKOUT_RESTORING: &str = "restoring";

/// A checkout whose files are kept in git, so that its folder can go.
#[derive(Debug, Clone, Default)]
pub struct SavedCheckout {
    pub generation: String,
    pub main_repo: String,
    pub path: String,
    pub branch: String,
    pub phase: String,
    pub git_ref: String,
    pub commit: String,
    pub head: String,
    pub git_dir: String,
    pub ignored: Vec<String>,
    pub failure: String,
    pub created_at: Option<SystemTime>,
    pub owner: String,
    pub plugins: SetupPlugins,
    pub setup: Vec<PluginSetup>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct PluginSetup {
    #[serde(deserialize_with = "zero_if_null")]
    pub plugin: String,
    /// The plugin's own JSON. A null is one too.
    #[serde(
        skip_serializing_if = "Option::is_none",
        serialize_with = "compact",
        deserialize_with = "as_it_is"
    )]
    pub setup: Option<Box<RawValue>>,
    #[serde(
        skip_serializing_if = "Vec::is_empty",
        deserialize_with = "zero_if_null"
    )]
    pub rebuildable: Vec<Rebuildable>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Rebuildable {
    pub path: String,
    #[serde(skip_serializing_if = "is_default")]
    pub from: String,
    #[serde(skip_serializing_if = "is_default")]
    pub sha256: String,
}

fn compact<S: Serializer>(
    setup: &Option<Box<RawValue>>,
    to: S,
) -> std::result::Result<S::Ok, S::Error> {
    let raw = setup.as_deref().map_or("null", RawValue::get);
    RawValue::from_string(golang::compact_json(raw))
        .map_err(serde::ser::Error::custom)?
        .serialize(to)
}

fn as_it_is<'de, D: Deserializer<'de>>(
    from: D,
) -> std::result::Result<Option<Box<RawValue>>, D::Error> {
    Box::<RawValue>::deserialize(from).map(Some)
}

fn parse_list<T: serde::de::DeserializeOwned>(text: &str) -> Result<Vec<T>> {
    Ok(gojson::parse::<Option<Vec<T>>>(text.as_bytes())?.unwrap_or_default())
}

/// What of a row is read after it left the database.
struct Texts {
    ignored: String,
    created_at: String,
    plugins: Option<String>,
    setup: String,
}

fn columns(row: &Row) -> rusqlite::Result<(SavedCheckout, Texts)> {
    let saved = SavedCheckout {
        generation: row.get(0)?,
        main_repo: row.get(1)?,
        path: row.get(2)?,
        branch: row.get(3)?,
        phase: row.get(4)?,
        git_ref: row.get(5)?,
        commit: row.get(6)?,
        head: row.get(7)?,
        git_dir: row.get(8)?,
        failure: row.get(10)?,
        owner: row.get(14)?,
        ..SavedCheckout::default()
    };
    let texts = Texts {
        ignored: row.get(9)?,
        created_at: row.get(11)?,
        plugins: row.get(12)?,
        setup: row.get(13)?,
    };
    Ok((saved, texts))
}

fn saved_checkout((saved, texts): (SavedCheckout, Texts)) -> Result<SavedCheckout> {
    let ignored = parse_list(&texts.ignored)?;
    let setup = parse_list(&texts.setup)?;
    let plugins = read_setup(texts.plugins)?;
    let created_at = golang::parse_rfc3339(&texts.created_at)
        .ok_or_else(|| StoreError::new(format!("parsing time {}", quote(&texts.created_at))))?;
    Ok(SavedCheckout {
        ignored,
        setup,
        plugins,
        created_at: Some(created_at),
        ..saved
    })
}

impl Files<'_> {
    fn mark_saved_checkout_removed(&self, generation: &str, at: &str) -> Result<Vec<String>> {
        let tx = begin(self.machine())?;
        let moved = tx.exec(
            "UPDATE saved_checkouts SET phase = ?, failure = '', updated_at = ? WHERE generation = ? AND phase = ?",
            [SAVED_CHECKOUT_SAVED, at, generation, SAVED_CHECKOUT_SAVING],
        )?;
        if moved != 1 {
            return Err(StoreError::new(format!(
                "generation {generation} was not being saved"
            )));
        }
        let superseded = tx.column(
            "DELETE FROM saved_checkouts WHERE generation <> ?1
		AND (main_repo, path, branch) = (SELECT main_repo, path, branch FROM saved_checkouts WHERE generation = ?1)
		RETURNING ref",
            [generation],
        )?;
        tx.exec(
            "UPDATE saved_checkouts SET phase = ?1, failure = '', updated_at = ?2 WHERE phase = ?3
		AND (main_repo, path) = (SELECT main_repo, path FROM saved_checkouts WHERE generation = ?4)",
            [
                SAVED_CHECKOUT_SAVED,
                at,
                SAVED_CHECKOUT_RESTORING,
                generation,
            ],
        )?;
        tx.commit()?;
        Ok(superseded)
    }
}

impl Store {
    pub async fn begin_saving_checkout(&self, saved: SavedCheckout, now: SystemTime) -> Result<()> {
        let at = rfc3339_nano(now);
        let (setup, plugins) = (golang::json(&saved.setup)?, setup_column(&saved.plugins)?);
        self.0
            .machine_exec(
                "INSERT INTO saved_checkouts (generation, main_repo, path, branch, phase, ref, setup_plugins, setup, owner_profile, created_at, updated_at)
		VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
                (
                    saved.generation,
                    saved.main_repo,
                    saved.path,
                    saved.branch,
                    SAVED_CHECKOUT_SAVING,
                    saved.git_ref,
                    plugins,
                    setup,
                    saved.owner,
                    at.clone(),
                    at,
                ),
            )
            .await
    }

    /// Where git keeps the files, once it does.
    pub async fn record_saved_checkout(&self, saved: SavedCheckout, now: SystemTime) -> Result<()> {
        let ignored = golang::json(&saved.ignored)?;
        self.0.machine_exec(
            "UPDATE saved_checkouts SET git_commit = ?, head = ?, git_dir = ?, ignored = ?, updated_at = ? WHERE generation = ?",
            [saved.commit, saved.head, saved.git_dir, ignored, rfc3339_nano(now), saved.generation],
        ).await
    }

    /// False when it was not in the phase `from`.
    pub async fn move_saved_checkout(
        &self,
        generation: &str,
        from: &str,
        to: &str,
        failure: &str,
        now: SystemTime,
    ) -> Result<bool> {
        let [generation, from, to, failure] = [generation, from, to, failure].map(str::to_string);
        let change = move |files: &Files| {
            let moved = files.machine().exec(
                "UPDATE saved_checkouts SET phase = ?, failure = ?, updated_at = ? WHERE generation = ? AND phase = ?",
                params![to, failure, rfc3339_nano(now), generation, from],
            )?;
            Ok(moved == 1)
        };
        self.0.machine_locked(change).await
    }

    pub async fn note_saved_checkout_failure(
        &self,
        generation: &str,
        failure: &str,
        now: SystemTime,
    ) -> Result<()> {
        let [generation, failure] = [generation, failure].map(str::to_string);
        self.0
            .machine_exec(
                "UPDATE saved_checkouts SET failure = ?, updated_at = ? WHERE generation = ?",
                [failure, rfc3339_nano(now), generation],
            )
            .await
    }

    pub async fn forget_saved_checkout(&self, generation: &str) -> Result<()> {
        let query = "DELETE FROM saved_checkouts WHERE generation = ?";
        self.0.machine_exec(query, [generation.to_string()]).await
    }

    pub async fn set_saved_checkout_owner(
        &self,
        generation: &str,
        profile: &str,
        now: SystemTime,
    ) -> Result<()> {
        let [generation, profile] = [generation, profile].map(str::to_string);
        self.0
            .machine_exec(
                "UPDATE saved_checkouts SET owner_profile = ?, updated_at = ? WHERE generation = ?",
                [profile, rfc3339_nano(now), generation],
            )
            .await
    }

    /// The folder is gone and the checkout is saved. Answers with the refs of the older ones of the same branch and
    /// folder, which it replaces.
    pub async fn mark_saved_checkout_removed(
        &self,
        generation: &str,
        now: SystemTime,
    ) -> Result<Vec<String>> {
        let (generation, at) = (generation.to_string(), rfc3339_nano(now));
        self.0
            .machine_locked(move |files| files.mark_saved_checkout_removed(&generation, &at))
            .await
    }

    async fn query_saved_checkouts(
        &self,
        only: &'static str,
        of: Vec<String>,
    ) -> Result<Vec<SavedCheckout>> {
        let read = move |files: &Files| {
            let query = format!(
                "SELECT generation, main_repo, path, branch, phase, ref, git_commit, head, git_dir, ignored, failure, created_at, setup_plugins, setup, owner_profile FROM saved_checkouts {only} ORDER BY created_at, generation"
            );
            let of = rusqlite::params_from_iter(of);
            let rows = files.machine().all(&query, of, columns)?;
            rows.into_iter().map(saved_checkout).collect()
        };
        self.0.machine_read(read).await
    }

    /// Those of the folder, and those of the branch wherever they were.
    pub async fn saved_checkouts_for(
        &self,
        main_repo: &str,
        path: &str,
        branch: &str,
    ) -> Result<Vec<SavedCheckout>> {
        let of = [path, main_repo, branch].map(str::to_string);
        let only = "WHERE path = ? OR (main_repo = ? AND branch = ?)";
        self.query_saved_checkouts(only, of.into()).await
    }

    /// Those whose saving or restoring has not ended.
    pub async fn unsettled_saved_checkouts(&self) -> Result<Vec<SavedCheckout>> {
        let phases = [SAVED_CHECKOUT_SAVING, SAVED_CHECKOUT_RESTORING].map(str::to_string);
        self.query_saved_checkouts("WHERE phase IN (?, ?)", phases.into())
            .await
    }

    /// Those of one repository, or of all.
    pub async fn saved_checkouts(&self, main_repo: &str) -> Result<Vec<SavedCheckout>> {
        if main_repo.is_empty() {
            return self.query_saved_checkouts("", Vec::new()).await;
        }
        self.query_saved_checkouts("WHERE main_repo = ?", vec![main_repo.into()])
            .await
    }
}
