use std::io::ErrorKind;

use attn_asks::homemove;
use attn_rt::files::Fs;
use attn_rt::golang::decode_base64;
use attn_rt::{gojson, golang};
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::home::home_move_unit::{at, write_private};

pub fn moved_home_path(root: &str, id: &str) -> String {
    format!("{}/moved-home.json", homemove::dir(root, id))
}

/// A Notebook folder whose home has ended its role, and what the next home needs to take it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FrozenFolder {
    /// As the sync engines of both machines name it.
    pub id: String,
    #[serde(serialize_with = "to_base64", deserialize_with = "from_base64")]
    pub frozen: Vec<u8>,
}

fn to_base64<S: Serializer>(bytes: &[u8], to: S) -> Result<S::Ok, S::Error> {
    to.serialize_str(&STANDARD.encode(bytes))
}

fn from_base64<'de, D: Deserializer<'de>>(from: D) -> Result<Vec<u8>, D::Error> {
    decode_base64(&String::deserialize(from)?).map_err(D::Error::custom)
}

fn frozen_notebook_path(root: &str, id: &str) -> String {
    format!("{}/notebook.json", homemove::dir(root, id))
}

pub fn keep_frozen_notebook(
    fs: &Fs,
    root: &str,
    id: &str,
    folders: &[FrozenFolder],
) -> Result<(), String> {
    let written = golang::json(&folders).map_err(|err| err.to_string())?;
    write_private(fs, &frozen_notebook_path(root, id), written.as_bytes())
}

/// Empty for a move from a home whose engine freezes nothing.
pub fn frozen_notebook(fs: &Fs, root: &str, id: &str) -> Result<Vec<FrozenFolder>, String> {
    let path = frozen_notebook_path(root, id);
    match fs.read(&path) {
        Err(err) if err.kind() == ErrorKind::NotFound => Ok(Vec::new()),
        read => gojson::parse(&read.map_err(at("open", &path))?).map_err(|err| err.to_string()),
    }
}
