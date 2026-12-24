use attn_protocol::SessionID;
use attn_rt::gojson::{self, from_json, is_default, to_json};
use attn_rt::golang;

pub const PHASE_PLACEMENT_REQUIRED: &str = "placement_required";
pub const PHASE_COMPLETE: &str = "complete";
pub const PHASE_LAUNCH_REQUIRED: &str = "launch_required";

pub const DROP_REASON_DOCUMENT_ONLY: &str = "document_only";
pub const DROP_REASON_EMPTY: &str = "empty";
pub const DROP_REASON_NO_PANE_ROW: &str = "no_pane_row";
pub const DROP_REASON_NO_SESSION: &str = "no_session";
pub const DROP_REASON_SESSION_CLOSED: &str = "session_closed";

from_json! {
    #[derive(Clone, PartialEq, serde::Serialize)]
    pub struct Manifest {
        pub profile_id: String,
        pub groups: Vec<Group>,
        #[serde(skip_serializing_if = "is_default")]
        pub dropped_workspaces: Vec<DroppedWorkspace>,
        #[serde(skip_serializing_if = "is_default")]
        pub dropped_placements: Vec<DroppedPlacement>,
        #[serde(skip_serializing_if = "is_default")]
        pub dropped_panes: Vec<DroppedPane>,
        #[serde(skip_serializing_if = "is_default")]
        pub renamed_panes: Vec<RenamedPane>,
        #[serde(skip_serializing_if = "is_default")]
        pub unplaced_sessions: Vec<String>,
    }

    #[derive(Clone, PartialEq, serde::Serialize)]
    pub struct Group {
        pub id: String,
        pub title: String,
        pub directory: String,
        pub desktop_id: String,
        #[serde(skip_serializing_if = "is_default")]
        pub shortcut_slot: i64,
        pub leaf_ids: Vec<String>,
    }

    #[derive(Clone, PartialEq, serde::Serialize)]
    pub struct DroppedWorkspace {
        pub workspace_id: String,
        pub title: String,
        pub reason: String,
    }

    #[derive(Clone, PartialEq, serde::Serialize)]
    pub struct DroppedPlacement {
        pub session_id: SessionID,
        pub workspace_id: String,
        pub pane_id: String,
        pub kept_workspace_id: String,
        pub kept_pane_id: String,
    }

    #[derive(Clone, PartialEq, serde::Serialize)]
    pub struct DroppedPane {
        pub workspace_id: String,
        pub pane_id: String,
        #[serde(skip_serializing_if = "is_default")]
        pub session_id: SessionID,
        pub reason: String,
    }

    #[derive(Clone, PartialEq, serde::Serialize)]
    pub struct RenamedPane {
        pub workspace_id: String,
        pub from: String,
        pub to: String,
    }
}
to_json!(
    Manifest,
    Group,
    DroppedWorkspace,
    DroppedPlacement,
    DroppedPane,
    RenamedPane
);

pub fn encode_manifest(manifest: &Manifest) -> Result<String, String> {
    golang::json(manifest).map_err(|err| format!("encoding the migration manifest: {err}"))
}

pub fn decode_manifest(raw: &str) -> Result<Manifest, String> {
    if raw.trim().is_empty() {
        return Ok(Manifest::default());
    }
    gojson::parse(raw.as_bytes())
        .map_err(|err| format!("the stored migration manifest does not decode: {err}"))
}
