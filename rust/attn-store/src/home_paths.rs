use attn_asks::automation::DefinitionSpec;
use attn_garden::crew::{self, Member};
use attn_rt::docstore::collection_in;
use attn_rt::gojson;
use attn_rt::golang::{filepath, quote};
use rusqlite::{Connection, params};

use crate::error::{Doing, Result, StoreError};
use crate::home_move::PathRemap;
use crate::sql::Sql;
use crate::store::Store;

pub const HOME_BOUND_CREW: &str = "crew";
pub const HOME_BOUND_AUTOMATION: &str = "automation";

/// A folder or a program of the home's machine that a crew member or an automation names.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HomeBoundPath {
    pub record: &'static str,
    pub id: String,
    pub name: String,
    pub field: String,
    pub path: String,
    pub profile: String,
}

struct HomeBoundField {
    at: HomeBoundPath,
    update: String,
    json_path: String,
}

fn crew_fields(conn: &Connection) -> Result<Vec<HomeBoundField>> {
    let members = collection_in(conn, crew::NAMESPACE, crew::COLLECTION_MEMBERS);
    let Some(members) = members.map_err(|err| StoreError::new(err.to_string()))? else {
        return Ok(Vec::new());
    };
    let table = members.table;
    let rows: Vec<(String, String, String, String)> = conn.all(
        &format!("SELECT d.id, d.body, COALESCE(m.name, ''), COALESCE(m.profile_id, '') FROM {table} d LEFT JOIN crew_members m ON m.member_key = d.id ORDER BY d.id"),
        [],
        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
    )?;
    let mut fields = Vec::new();
    for (id, body, name, profile) in rows {
        let member = Member::decode(body.as_bytes()).doing(|| format!("crew member {id}"))?;
        let name = match name.is_empty() {
            true => crew::name_from_key(&id),
            false => name,
        };
        let dirs = member.awareness_dirs.into_iter().enumerate();
        let dirs = dirs.map(|(n, dir)| (format!("awareness_dirs[{n}]"), dir));
        let named = [
            ("home_dir".into(), member.home),
            ("cwd".into(), member.cwd.into_unverified_string()),
        ];
        for (field, path) in named.into_iter().chain(dirs) {
            if path.is_empty() {
                continue;
            }
            fields.push(HomeBoundField {
                json_path: format!("$.{field}"),
                update: format!("UPDATE {table} SET body = json_set(body, ?, ?) WHERE id = ?"),
                at: HomeBoundPath {
                    record: HOME_BOUND_CREW,
                    id: id.clone(),
                    name: name.clone(),
                    field,
                    path,
                    profile: profile.clone(),
                },
            });
        }
    }
    Ok(fields)
}

struct SpecPath {
    field: String,
    json_path: String,
    path: String,
}

fn spec_paths(spec: DefinitionSpec) -> Vec<SpecPath> {
    let named = |field: String, json_path: String, path: String| SpecPath {
        field,
        json_path,
        path,
    };
    let sources = spec.location.repository_sources;
    let mut paths = vec![
        named(
            "location.path".into(),
            "$.location.path".into(),
            spec.location.path,
        ),
        named(
            "repository_sources.default.path".into(),
            "$.location.repository_sources.default.path".into(),
            sources.default.path,
        ),
    ];
    paths.extend(sources.overrides.into_iter().map(|(repo, source)| {
        named(
            format!("repository_sources.overrides.{repo}.path"),
            format!(
                "$.location.repository_sources.overrides.{}.path",
                quote(&repo)
            ),
            source.path,
        )
    }));
    paths.push(named(
        "launch.executable".into(),
        "$.launch.executable".into(),
        spec.launch.executable,
    ));
    paths.retain(|named| !named.path.is_empty());
    paths
}

fn automation_fields(conn: &Connection) -> Result<Vec<HomeBoundField>> {
    let rows: Vec<(i64, String, String, String)> = conn.all(
        "SELECT id, name, spec_json, profile_id FROM automation_definitions WHERE deleted_at = '' ORDER BY id",
        [],
        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
    )?;
    let mut fields = Vec::new();
    for (id, name, body, profile) in rows {
        let spec = gojson::parse(body.as_bytes()).doing(|| format!("automation {id}"))?;
        fields.extend(spec_paths(spec).into_iter().map(|named| HomeBoundField {
            json_path: named.json_path,
            update: "UPDATE automation_definitions SET spec_json = json_set(spec_json, ?, ?) WHERE id = ?".into(),
            at: HomeBoundPath {
                record: HOME_BOUND_AUTOMATION,
                id: id.to_string(),
                name: name.clone(),
                field: named.field,
                path: named.path,
                profile: profile.clone(),
            },
        }));
    }
    Ok(fields)
}

fn home_bound_fields(conn: &Connection) -> Result<Vec<HomeBoundField>> {
    let mut fields = crew_fields(conn)?;
    fields.extend(automation_fields(conn)?);
    Ok(fields)
}

fn rewrite_automation_versions(
    tx: &Connection,
    remaps: &[PathRemap],
    source_home: &str,
) -> Result<()> {
    let rows: Vec<(i64, i64, String)> = tx.all(
        "SELECT definition_id, revision, spec_json FROM automation_definition_versions",
        [],
        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
    )?;
    let mut rewrites = Vec::new();
    for (id, revision, body) in rows {
        let version = || format!("automation {id} version {revision}");
        let spec = gojson::parse(body.as_bytes()).doing(version)?;
        for named in spec_paths(spec) {
            if let Some(moved) =
                follow_notebook(&expand_from_home(&named.path, source_home), remaps)
            {
                rewrites.push((id, revision, named.json_path, moved));
            }
        }
    }
    for (id, revision, json_path, moved) in rewrites {
        tx.exec(
            "UPDATE automation_definition_versions SET spec_json = json_set(spec_json, ?, ?) WHERE definition_id = ? AND revision = ?",
            params![json_path, moved, id, revision],
        ).doing(|| format!("automation {id} version {revision}"))?;
    }
    Ok(())
}

/// Every path inside a Notebook folder that moved follows it.
pub(crate) fn rewrite_home_bound_paths(
    tx: &Connection,
    remaps: &[PathRemap],
    source_home: &str,
) -> Result<()> {
    if remaps.is_empty() {
        return Ok(());
    }
    for HomeBoundField {
        at,
        update,
        json_path,
    } in home_bound_fields(tx)?
    {
        if let Some(moved) = follow_notebook(&expand_from_home(&at.path, source_home), remaps) {
            tx.exec(&update, [&json_path, &moved, &at.id])
                .doing(|| format!("{} {} {}", at.record, at.name, at.field))?;
        }
    }
    rewrite_automation_versions(tx, remaps, source_home)
}

/// A path that starts with `~`, as it is on the machine whose user's folder is `home_dir`.
pub fn expand_from_home(path: &str, home_dir: &str) -> String {
    if home_dir.is_empty() {
        return path.into();
    }
    if path == "~" {
        return home_dir.into();
    }
    match path.strip_prefix("~/") {
        Some(rest) => filepath::join(&[home_dir, rest]),
        None => path.into(),
    }
}

/// Where the path is after the move, when it is in a Notebook folder that moved.
pub fn follow_notebook(path: &str, remaps: &[PathRemap]) -> Option<String> {
    if !filepath::is_abs(path) {
        return None;
    }
    remaps.iter().find_map(|remap| {
        let inside = filepath::rel(&remap.from, path).ok()?;
        let outside = inside == ".." || inside.starts_with("../");
        (!outside).then(|| filepath::join(&[&remap.to, &inside]))
    })
}

impl Store {
    pub async fn home_bound_paths(&self) -> Result<Vec<HomeBoundPath>> {
        self.0
            .read(|files| {
                let fields = home_bound_fields(files.home())?;
                Ok(fields.into_iter().map(|field| field.at).collect())
            })
            .await
    }
}
