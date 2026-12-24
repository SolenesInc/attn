use std::io::ErrorKind;
use std::os::unix::fs::{FileTypeExt, MetadataExt};
use std::time::Duration;

use attn_foundation::config;
use attn_rt::files::{self, Fs};
use attn_rt::golang::text::PathError;
use attn_rt::golang::{filepath, tolerant_text};
use attn_rt::{CancelCtx, gojson};

use crate::disk::{self, stat};
use crate::process::{Tool, output};

/// The app only prints a constant.
const PRINTS_WITHIN: Duration = Duration::from_secs(2);

/// Go's os.Getwd: the name that the shell gave the folder, while it still is that folder.
pub(super) fn working_dir(fs: &Fs) -> String {
    let named = config::env("PWD");
    let same =
        |a: std::fs::Metadata, b: std::fs::Metadata| (a.dev(), a.ino()) == (b.dev(), b.ino());
    if filepath::is_abs(&named)
        && let (Ok(named), Ok(here)) = (fs.metadata(&named), fs.metadata("."))
        && same(named, here)
    {
        return config::env("PWD");
    }
    let here = std::env::current_dir().unwrap_or_default();
    here.to_string_lossy().into_owned()
}

pub(super) fn writable(fs: &Fs, dir: &str) -> Result<(), String> {
    let info = stat(fs, dir).map_err(|err| err.to_string())?;
    if !info.is_dir() {
        return Err("not a directory".into());
    }
    const PROBE: &str = ".attn-preflight-";
    let (file, path) = fs.create_temp(dir, PROBE).map_err(|err| {
        let probe = filepath::join(&[dir, PROBE]);
        PathError::new("open", &probe, err).to_string()
    })?;
    let path = path.to_string_lossy();
    let closed = disk::close(file, &path);
    let removed = fs.remove_file(&*path);
    closed.and(removed.map_err(|err| PathError::new("remove", &path, err).to_string()))
}

/// A cache that is not there yet can be made when the nearest folder above it can be written.
pub(super) fn writable_cache(fs: &Fs, path: &str) -> Result<(), String> {
    if !filepath::is_abs(path) {
        return Err("path is not absolute".into());
    }
    let mut path = path.to_string();
    loop {
        let err = match fs.symlink_metadata(&path) {
            Ok(_) => return writable(fs, &path),
            Err(err) => err,
        };
        let parent = filepath::dir(&path);
        if err.kind() != ErrorKind::NotFound || parent == path {
            return Err(PathError::new("lstat", &path, err).to_string());
        }
        path = parent;
    }
}

pub(super) fn require_socket(fs: &Fs, path: &str) -> Result<(), String> {
    let info = stat(fs, path).map_err(|err| err.to_string())?;
    match info.file_type().is_socket() {
        true => Ok(()),
        false => Err("path is not a Unix socket".into()),
    }
}

gojson::from_json! {
    struct GoCaches {
        #[serde(rename = "GOCACHE")]
        build: String,
        #[serde(rename = "GOMODCACHE")]
        module: String,
    }
}

pub(super) async fn go_cache_paths(ctx: &CancelCtx) -> Result<[String; 2], String> {
    let printed = output(
        ctx,
        &Tool::new("go", ["env", "-json", "GOCACHE", "GOMODCACHE"]),
    )
    .await;
    printed.ended.map_err(|failure| failure.text)?;
    let caches: GoCaches = gojson::parse(&printed.stdout).map_err(|err| err.to_string())?;
    if caches.build.is_empty() || caches.module.is_empty() {
        return Err("go returned an empty cache path".into());
    }
    Ok([caches.build, caches.module])
}

pub(super) async fn app_protocol(ctx: &CancelCtx, app_path: &str) -> Result<String, String> {
    let binary = config::app_daemon_binary_in_tree(app_path);
    let path = binary.clone();
    files::run(move |fs| stat(fs, &path).map_err(|err| format!("{path}: {err}"))).await?;
    let (ctx, _cancel) = ctx.with_timeout(PRINTS_WITHIN);
    let printed = output(&ctx, &Tool::new(&binary, ["--protocol-version"])).await;
    printed.ended.map_err(|failure| failure.text)?;
    match tolerant_text(&printed.stdout).trim() {
        "" => Err("app returned an empty protocol version".into()),
        version => Ok(version.into()),
    }
}
