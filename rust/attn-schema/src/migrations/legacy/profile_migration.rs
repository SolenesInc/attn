//! What a legacy migration needs of Go's internal/store/profile_migration.go, and the records it decodes.

use attn_rt::golang;
use attn_rt::golang::text::equal_fold;
use rusqlite::Connection;

use super::profiles::list_desktops;
use crate::error::{Error, Result};
use crate::go_json::{self, Target};
use crate::scan;

/// Go's profilemigration.PhasePlacementRequired.
const PHASE_PLACEMENT_REQUIRED: &str = "placement_required";

#[derive(Clone, Copy)]
enum Field {
    Text(&'static str),
    Texts,
    Int,
    Float,
    Records(&'static str, &'static Record),
    Record(&'static str, &'static Record),
}

struct Record {
    go_type: &'static str,
    fields: &'static [(&'static str, Field)],
}

const STRING: Field = Field::Text("string");
const SESSION: Field = Field::Text("protocol.SessionID");

static GROUP: Record = Record {
    go_type: "profilemigration.Group",
    fields: &[
        ("id", STRING),
        ("title", STRING),
        ("directory", STRING),
        ("desktop_id", STRING),
        ("shortcut_slot", Field::Int),
        ("leaf_ids", Field::Texts),
    ],
};

static DROPPED_WORKSPACE: Record = Record {
    go_type: "profilemigration.DroppedWorkspace",
    fields: &[
        ("workspace_id", STRING),
        ("title", STRING),
        ("reason", STRING),
    ],
};

static DROPPED_PLACEMENT: Record = Record {
    go_type: "profilemigration.DroppedPlacement",
    fields: &[
        ("session_id", SESSION),
        ("workspace_id", STRING),
        ("pane_id", STRING),
        ("kept_workspace_id", STRING),
        ("kept_pane_id", STRING),
    ],
};

static DROPPED_PANE: Record = Record {
    go_type: "profilemigration.DroppedPane",
    fields: &[
        ("workspace_id", STRING),
        ("pane_id", STRING),
        ("session_id", SESSION),
        ("reason", STRING),
    ],
};

static RENAMED_PANE: Record = Record {
    go_type: "profilemigration.RenamedPane",
    fields: &[("workspace_id", STRING), ("from", STRING), ("to", STRING)],
};

static MANIFEST: Record = Record {
    go_type: "profilemigration.Manifest",
    fields: &[
        ("profile_id", STRING),
        ("groups", Field::Records("[]profilemigration.Group", &GROUP)),
        (
            "dropped_workspaces",
            Field::Records("[]profilemigration.DroppedWorkspace", &DROPPED_WORKSPACE),
        ),
        (
            "dropped_placements",
            Field::Records("[]profilemigration.DroppedPlacement", &DROPPED_PLACEMENT),
        ),
        (
            "dropped_panes",
            Field::Records("[]profilemigration.DroppedPane", &DROPPED_PANE),
        ),
        (
            "renamed_panes",
            Field::Records("[]profilemigration.RenamedPane", &RENAMED_PANE),
        ),
        ("unplaced_sessions", Field::Texts),
    ],
};

static NODE: Record = Record {
    go_type: "profilemigration.Node",
    fields: &[
        ("group", STRING),
        ("direction", Field::Text("layouttree.Direction")),
        ("ratio", Field::Float),
        ("children", Field::Records("[]profilemigration.Node", &NODE)),
    ],
};

static DESKTOP: Record = Record {
    go_type: "profilemigration.Desktop",
    fields: &[
        ("key", STRING),
        ("desktop_id", STRING),
        ("shortcut_slot", Field::Int),
        ("tree", Field::Record("profilemigration.Node", &NODE)),
    ],
};

static PLAN: Record = Record {
    go_type: "profilemigration.Plan",
    fields: &[(
        "desktops",
        Field::Records("[]profilemigration.Desktop", &DESKTOP),
    )],
};

/// Refuses what Go's Unmarshal into the record refuses, and hands each string field of the outermost record to `read`.
fn check(
    at: &Target,
    value: &[u8],
    go_type: &str,
    record: &'static Record,
    read: &mut dyn FnMut(&str, String),
) -> Result<()> {
    let Some(members) = at.object(value, go_type)? else {
        return Ok(());
    };
    for (name, value) in members {
        let Some((known, field)) = record
            .fields
            .iter()
            .find(|(known, _)| equal_fold(&name, known))
        else {
            continue;
        };
        let at = at.at(&name);
        match *field {
            Field::Text(go_type) => {
                if let Some(text) = at.named_string(value, go_type)? {
                    read(known, text);
                }
            }
            Field::Texts => {
                at.strings(value)?;
            }
            Field::Int => {
                at.int(value)?;
            }
            Field::Float => {
                at.float64(value)?;
            }
            Field::Record(go_type, inner) => {
                check(&at, value, go_type, inner, &mut |_, _| {})?;
            }
            Field::Records(go_type, inner) => {
                for (index, item) in at
                    .list(value, go_type)?
                    .unwrap_or_default()
                    .iter()
                    .enumerate()
                {
                    attn_markdown::nested::deep(|| {
                        check(&at.at(index), item, inner.go_type, inner, &mut |_, _| {})
                    })?;
                }
            }
        }
    }
    Ok(())
}

/// The profile that the stored manifest names.
fn manifest_profile(raw: &[u8]) -> Result<String> {
    let mut profile = String::new();
    if golang::tolerant_text(raw).trim().is_empty() {
        return Ok(profile);
    }
    go_json::valid(raw)
        .and_then(|value| {
            let at = Target::of("Manifest");
            check(
                &at,
                value,
                MANIFEST.go_type,
                &MANIFEST,
                &mut |name, text| {
                    if name == "profile_id" {
                        profile = text;
                    }
                },
            )
        })
        .map_err(|err| {
            Error::new(format!(
                "the stored migration manifest does not decode: {err}"
            ))
        })?;
    Ok(profile)
}

fn check_plan(raw: &[u8]) -> Result<()> {
    go_json::valid(raw)
        .and_then(|value| {
            check(
                &Target::of("Plan"),
                value,
                PLAN.go_type,
                &PLAN,
                &mut |_, _| {},
            )
        })
        .map_err(|err| Error::new(format!("the stored migration draft does not decode: {err}")))
}

/// The profile of the conversion. What Go then works out from the plan and the desktops has no lasting effect here, so
/// only what can fail is kept.
pub fn load_profile_migration(conn: &Connection) -> Result<String> {
    let found = scan::first_row(
        conn,
        "SELECT schema_version, phase, revision, imported_groups, draft FROM profile_migration WHERE id = 1",
        [],
        |row| {
            scan::int(row, 0)?;
            let phase = scan::text(row, 1)?;
            scan::int64(row, 2)?;
            Ok((phase, scan::text(row, 3)?, scan::text(row, 4)?))
        },
    )?;
    let Some((phase, imported_groups, draft)) = found else {
        return Err(Error::new(
            "no workspace conversion is recorded in this database",
        ));
    };
    let profile = manifest_profile(&imported_groups.0)?;
    if phase.0 != PHASE_PLACEMENT_REQUIRED.as_bytes() {
        return Ok(profile);
    }
    check_plan(&draft.0)?;
    list_desktops(conn, &profile)?;
    Ok(profile)
}
