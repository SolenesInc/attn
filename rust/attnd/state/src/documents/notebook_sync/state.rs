use std::collections::BTreeMap;

use attn_rt::golang::zero_if_null;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "PascalCase")]
pub struct NotebookState {
    #[serde(deserialize_with = "zero_if_null")]
    pub home: String,
    #[serde(
        skip_serializing_if = "String::is_empty",
        deserialize_with = "zero_if_null"
    )]
    pub home_device: String,
    /// The Go index as attnsync found it when it took over from the Go engine. None if the Go engine synced last.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub go_index: Option<String>,
    /// None in a file from before a home synced more than one folder.
    pub folders: Option<BTreeMap<String, FolderState>>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "PascalCase")]
pub struct FolderState {
    #[serde(deserialize_with = "zero_if_null")]
    pub root: String,
    #[serde(deserialize_with = "zero_if_null")]
    pub epoch: String,
    /// The daemon that was the home when the Go engine synced last, until attnsync has been in sync once.
    #[serde(
        skip_serializing_if = "String::is_empty",
        deserialize_with = "zero_if_null"
    )]
    pub go_home: String,
    /// Where the files went that were in the folder before its first sync.
    #[serde(deserialize_with = "zero_if_null")]
    pub previous_root: String,
    #[serde(deserialize_with = "zero_if_null")]
    pub initialized: bool,
    /// The daemons with which a first sync has completed.
    #[serde(deserialize_with = "zero_if_null")]
    pub completed: BTreeMap<String, bool>,
    /// Where each outpost has its copy.
    #[serde(
        skip_serializing_if = "BTreeMap::is_empty",
        deserialize_with = "zero_if_null"
    )]
    pub copies: BTreeMap<String, String>,
    /// The profiles that use the folder. Without any it leaves the sync.
    #[serde(deserialize_with = "zero_if_null")]
    pub profiles: Vec<String>,
}

/// How the outpost says that its folders stand, in the JSON that homes and outposts of earlier versions read.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "PascalCase")]
pub struct Report {
    #[serde(deserialize_with = "zero_if_null")]
    pub folders: BTreeMap<String, FolderReport>,
    #[serde(deserialize_with = "zero_if_null")]
    pub error: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "PascalCase")]
pub struct FolderReport {
    #[serde(deserialize_with = "zero_if_null")]
    pub root: String,
    #[serde(deserialize_with = "zero_if_null")]
    pub previous_root: String,
    #[serde(deserialize_with = "zero_if_null")]
    pub scan_complete: bool,
    #[serde(deserialize_with = "zero_if_null")]
    pub local_sequence: i64,
    #[serde(deserialize_with = "zero_if_null")]
    pub peer_sequence: i64,
    #[serde(deserialize_with = "zero_if_null")]
    pub need_items: i64,
    #[serde(deserialize_with = "zero_if_null")]
    pub need_deletes: i64,
    #[serde(deserialize_with = "zero_if_null")]
    pub need_bytes: i64,
    #[serde(deserialize_with = "zero_if_null")]
    pub error: String,
}
