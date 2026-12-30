use std::time::{Duration, SystemTime, UNIX_EPOCH};

use attn_rt::bus::Event;
use attn_rt::golang;
use rusqlite::{Connection, OptionalExtension, Params, params};

use crate::bus::append;
use crate::error::{Kind, Result, StoreError};
use crate::sql::{Row, Sql};
use crate::store::Store;

/// A seed or a session, whichever is not empty.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ArtifactOwner {
    pub seed_id: String,
    pub session_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Artifact {
    pub id: String,
    pub profile_id: String,
    pub owner: ArtifactOwner,
    pub name: String,
    pub created_at: SystemTime,
    pub withdrawn_at: Option<SystemTime>,
    pub versions: Vec<ArtifactVersion>,
}

impl Artifact {
    pub fn latest(&self) -> Option<&ArtifactVersion> {
        self.versions.last()
    }

    /// The versions count from 1.
    pub fn version(&self, n: i64) -> Option<&ArtifactVersion> {
        let at = usize::try_from(n).ok()?.checked_sub(1)?;
        self.versions.get(at)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArtifactVersion {
    pub version: i64,
    pub sha256: String,
    pub bytes: i64,
    pub states: Vec<String>,
    pub width: i64,
    pub published_by: String,
    pub published_at: SystemTime,
}

#[derive(Debug, Clone)]
pub struct ArtifactPublish {
    pub new_id: String,
    pub profile_id: String,
    pub owner: ArtifactOwner,
    pub name: String,
    pub sha256: String,
    pub bytes: i64,
    /// None keeps those of the version before.
    pub states: Option<Vec<String>>,
    /// 0 keeps that of the version before.
    pub width: i64,
    pub by: String,
    pub at: SystemTime,
}

const ARTIFACT_COLUMNS: &str = "id, profile_id, ifnull(owner_seed_id, ''), ifnull(owner_session_id, ''), name, created_at_ms, ifnull(withdrawn_at_ms, 0)";
const LIVE_ARTIFACT_BY_NAME: &str = "profile_id = ? AND ifnull(owner_seed_id, '') = ? AND ifnull(owner_session_id, '') = ? AND name = ? AND withdrawn_at_ms IS NULL";

fn not_found() -> StoreError {
    StoreError::of(Kind::ArtifactNotFound, "no such artifact")
}

fn unix_millis(at: SystemTime) -> i64 {
    match at.duration_since(UNIX_EPOCH) {
        Ok(after) => after.as_millis() as i64,
        Err(before) => -(before.duration().as_nanos().div_ceil(1_000_000) as i64),
    }
}

fn from_unix_millis(millis: i64) -> SystemTime {
    let away = Duration::from_millis(millis.unsigned_abs());
    if millis < 0 {
        return UNIX_EPOCH - away;
    }
    UNIX_EPOCH + away
}

fn null_text(text: &str) -> Option<&str> {
    Some(text).filter(|text| !text.is_empty())
}

fn artifact_row(row: &Row) -> rusqlite::Result<Artifact> {
    let withdrawn: i64 = row.get(6)?;
    Ok(Artifact {
        id: row.get(0)?,
        profile_id: row.get(1)?,
        owner: ArtifactOwner {
            seed_id: row.get(2)?,
            session_id: row.get(3)?,
        },
        name: row.get(4)?,
        created_at: from_unix_millis(row.get(5)?),
        withdrawn_at: (withdrawn != 0).then(|| from_unix_millis(withdrawn)),
        versions: Vec::new(),
    })
}

fn versions_of(conn: &Connection, id: &str) -> Result<Vec<ArtifactVersion>> {
    let query = "SELECT version, sha256, bytes, states, width, published_by, published_at_ms FROM artifact_versions WHERE artifact_id = ? ORDER BY version";
    let rows = conn.all(query, [id], |row| {
        let version = ArtifactVersion {
            version: row.get(0)?,
            sha256: row.get(1)?,
            bytes: row.get(2)?,
            states: Vec::new(),
            width: row.get(4)?,
            published_by: row.get(5)?,
            published_at: from_unix_millis(row.get(6)?),
        };
        Ok((version, row.get::<String>(3)?))
    })?;
    rows.into_iter()
        .map(|(mut version, states)| {
            let states: Option<Vec<String>> = serde_json::from_str(&states)?;
            version.states = states.unwrap_or_default();
            Ok(version)
        })
        .collect()
}

fn load_artifact(conn: &Connection, condition: &str, args: impl Params) -> Result<Artifact> {
    let query = format!("SELECT {ARTIFACT_COLUMNS} FROM artifacts WHERE {condition}");
    let found = conn.one(&query, args, artifact_row).optional()?;
    let mut artifact = found.ok_or_else(not_found)?;
    artifact.versions = versions_of(conn, &artifact.id)?;
    Ok(artifact)
}

fn publish(
    tx: &Connection,
    p: ArtifactPublish,
    keep: impl FnOnce(&str) -> Result<()>,
    fact: impl FnOnce(&Artifact) -> Event,
) -> Result<(Artifact, bool)> {
    let owner = (&p.owner.seed_id, &p.owner.session_id);
    let by_name = params![p.profile_id, owner.0, owner.1, p.name];
    let mut artifact = match load_artifact(tx, LIVE_ARTIFACT_BY_NAME, by_name) {
        Ok(found) if found.latest().is_some_and(|last| last.sha256 == p.sha256) => {
            return Ok((found, true));
        }
        Ok(found) => found,
        Err(err) if err.is(Kind::ArtifactNotFound) => {
            tx.exec(
                "INSERT INTO artifacts (id, profile_id, owner_seed_id, owner_session_id, name, created_at_ms) VALUES (?, ?, ?, ?, ?, ?)",
                params![p.new_id, p.profile_id, null_text(owner.0), null_text(owner.1), p.name, unix_millis(p.at)],
            )?;
            Artifact {
                id: p.new_id.clone(),
                profile_id: p.profile_id.clone(),
                owner: p.owner.clone(),
                name: p.name.clone(),
                created_at: p.at,
                withdrawn_at: None,
                versions: Vec::new(),
            }
        }
        Err(err) => return Err(err),
    };
    let latest = artifact.latest();
    let states = p
        .states
        .or_else(|| latest.map(|last| last.states.clone()))
        .unwrap_or_default();
    let width = match p.width {
        0 => latest.map_or(0, |last| last.width),
        width => width,
    };
    let next = ArtifactVersion {
        version: artifact.versions.len() as i64 + 1,
        sha256: p.sha256,
        bytes: p.bytes,
        states,
        width,
        published_by: p.by,
        published_at: p.at,
    };
    let states = golang::json(&next.states)?;
    keep(&artifact.id)?;
    tx.exec(
        "INSERT INTO artifact_versions (artifact_id, version, sha256, bytes, states, width, published_by, published_at_ms) VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
        params![artifact.id, next.version, next.sha256, next.bytes, states, next.width, next.published_by, unix_millis(p.at)],
    )?;
    artifact.versions.push(next);
    append(tx, &[fact(&artifact)], p.at)?;
    Ok((artifact, false))
}

impl Store {
    pub(crate) async fn artifact(&self, id: &str) -> Result<Artifact> {
        let id = id.to_string();
        self.0
            .read(move |files| load_artifact(files.home(), "id = ?", [id]))
            .await
    }

    pub(crate) async fn live_artifact(
        &self,
        profile: &str,
        owner: &ArtifactOwner,
        name: &str,
    ) -> Result<Artifact> {
        let (profile, owner, name) = (profile.to_string(), owner.clone(), name.to_string());
        self.0
            .read(move |files| {
                let args = params![profile, owner.seed_id, owner.session_id, name];
                load_artifact(files.home(), LIVE_ARTIFACT_BY_NAME, args)
            })
            .await
    }

    pub(crate) async fn live_artifacts(&self, profile: &str) -> Result<Vec<Artifact>> {
        let profile = profile.to_string();
        self.0
            .read(move |files| {
                let query = format!(
                    "SELECT {ARTIFACT_COLUMNS} FROM artifacts WHERE profile_id = ? AND withdrawn_at_ms IS NULL ORDER BY name, id"
                );
                let mut artifacts = files.home().all(&query, [profile], artifact_row)?;
                for artifact in &mut artifacts {
                    artifact.versions = versions_of(files.home(), &artifact.id)?;
                }
                Ok(artifacts)
            })
            .await
    }

    /// `keep` stores the bytes under the artifact's id before the version is written. It and `fact` run under the
    /// store's lock, on the writer's thread. True when the newest version holds these bytes already.
    pub async fn publish_artifact(
        &self,
        publishing: ArtifactPublish,
        keep: impl FnOnce(&str) -> Result<()> + Send + 'static,
        fact: impl FnOnce(&Artifact) -> Event + Send + 'static,
    ) -> Result<(Artifact, bool)> {
        self.0
            .locked(move |files| {
                let tx = files.begin()?;
                let (artifact, unchanged) = publish(&tx, publishing, keep, fact)?;
                if !unchanged {
                    tx.commit()?;
                }
                Ok((artifact, unchanged))
            })
            .await
    }

    pub async fn withdraw_artifact(
        &self,
        id: &str,
        at: SystemTime,
        fact: impl FnOnce(&Artifact) -> Event + Send + 'static,
    ) -> Result<Artifact> {
        let id = id.to_string();
        self.0
            .locked(move |files| {
                let tx = files.begin()?;
                let live = "id = ? AND withdrawn_at_ms IS NULL";
                let mut artifact = load_artifact(&tx, live, [&id])?;
                tx.exec(
                    "UPDATE artifacts SET withdrawn_at_ms = ? WHERE id = ?",
                    params![unix_millis(at), id],
                )?;
                artifact.withdrawn_at = Some(at);
                append(&tx, &[fact(&artifact)], at)?;
                tx.commit()?;
                Ok(artifact)
            })
            .await
    }
}
