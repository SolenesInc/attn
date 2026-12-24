use attn_rt::files::Fs;
use attn_rt::gojson;
use attn_rt::golang::{self, filepath};
use serde::Serialize;

use crate::bridge::Build;
use crate::disk;

const SOURCE_FILE: &str = "build-source.json";

gojson::from_json! {
    /// The machine that sent this build, which has the source it was built from.
    #[derive(Clone, PartialEq, Serialize)]
    pub struct Source {
        pub build: Build,
        pub machine_id: String,
        pub name: String,
    }
}
gojson::to_json!(Source);

pub fn write_source(fs: &Fs, data_dir: &str, source: &Source) -> Result<(), String> {
    let data = golang::json(source).map_err(|err| err.to_string())?;
    let path = filepath::join(&[data_dir, SOURCE_FILE]);
    let written = format!("{path}.tmp");
    disk::write(fs, &written, data.as_bytes(), 0o600)?;
    disk::rename(fs, &written, &path)
}

pub fn forget_source(fs: &Fs, data_dir: &str) -> Result<(), String> {
    let removed = disk::remove(fs, &filepath::join(&[data_dir, SOURCE_FILE]));
    removed.map_err(|err| err.to_string())
}

/// Who sent `build`, or nothing when the file is of another build or cannot be read.
pub fn source_of(fs: &Fs, data_dir: &str, build: &Build) -> Option<Source> {
    let data = fs.read(filepath::join(&[data_dir, SOURCE_FILE])).ok()?;
    let source: Source = gojson::parse(&data).ok()?;
    (source.build == *build && !source.machine_id.is_empty()).then_some(source)
}
