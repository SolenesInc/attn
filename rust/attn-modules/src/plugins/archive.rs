use std::fs::{File, OpenOptions};
use std::io::{self, ErrorKind, Read};
use std::os::unix::fs::OpenOptionsExt;

use attn_rt::files::{self, Fs};
use attn_rt::golang::filepath;
use attn_rt::golang::quote;
use attn_rt::golang::text::{PathError, os_error};
use flate2::read::MultiGzDecoder;

use super::{Error, MANIFEST_NAME, make_folders, path_within_dir};

pub(super) fn is_archive_source(source: &str) -> bool {
    let lower = attn_rt::golang::text::to_lower(source);
    lower.ends_with(".tgz") || lower.ends_with(".tar.gz")
}

pub(super) fn extract_archive(fs: &Fs, archive_path: &str, target_dir: &str) -> Result<(), Error> {
    let file = fs
        .open(OpenOptions::new().read(true), archive_path)
        .map_err(|err| {
            let err = PathError::new("open", archive_path, err);
            Error::new(format!("open plugin archive: {err}"))
        })?;
    let unreadable = |why: String| Error::new(format!("read plugin archive: {why}"));
    let compressed = gzip_reader(file, archive_path).map_err(unreadable)?;
    let mut archive = tar::Archive::new(compressed);
    let entries = archive
        .entries()
        .map_err(|err| unreadable(in_gos_words(&err)))?;
    for entry in entries {
        let mut entry = entry.map_err(|err| unreadable(in_gos_words(&err)))?;
        let name = String::from_utf8_lossy(&entry.path_bytes()).into_owned();
        let shown = quote(&name);
        let refused = |why: &str| Err(Error::new(format!("plugin archive entry {shown} {why}")));
        if std::str::from_utf8(&entry.path_bytes()).is_err() {
            return refused("has a name that is not UTF-8");
        }
        if filepath::is_abs(&name) {
            return refused("has an absolute path");
        }
        let target_path = filepath::join(&[target_dir, &name]);
        if !path_within_dir(target_dir, &target_path) {
            return refused("leaves the archive");
        }
        let mode = entry
            .header()
            .mode()
            .map_err(|err| unreadable(in_gos_words(&err)))?
            & 0o777;
        let sparse = entry
            .pax_extensions()
            .map_err(|err| unreadable(in_gos_words(&err)))?
            .is_some_and(|records| {
                records
                    .flatten()
                    .any(|record| record.key_bytes().starts_with(b"GNU.sparse."))
            });
        let failed = |why: String| Error::new(format!("extract {name}: {why}"));
        let mut kind = entry.header().entry_type();
        if entry.header().as_bytes()[156] == 0 && name.ends_with('/') {
            kind = tar::EntryType::Directory;
        }
        match kind {
            _ if sparse => return refused("has an unsupported type"),
            tar::EntryType::Directory => {
                make_folders(fs, &target_path, mode | 0o700)
                    .map_err(|err| failed(err.to_string()))?;
            }
            tar::EntryType::Regular => {
                make_folders(fs, &filepath::dir(&target_path), 0o755)
                    .map_err(|err| failed(err.to_string()))?;
                let size = entry.size();
                write_archive_file(fs, &mut entry, size, &target_path, mode).map_err(failed)?;
            }
            tar::EntryType::Symlink | tar::EntryType::Link => {
                return refused("is a link; links are not supported in plugin installs");
            }
            tar::EntryType::XGlobalHeader => {}
            _ => return refused("has an unsupported type"),
        }
    }
    Ok(())
}

fn gzip_reader(mut file: File, path: &str) -> Result<impl Read + use<>, String> {
    let mut header = Vec::new();
    Read::by_ref(&mut file)
        .take(10)
        .read_to_end(&mut header)
        .map_err(|err| PathError::new("read", path, err).to_string())?;
    match header.as_slice() {
        [] => Err("EOF".into()),
        header if header.len() < 10 => Err("unexpected EOF".into()),
        [0x1f, 0x8b, 8, ..] => Ok(MultiGzDecoder::new(io::Cursor::new(header).chain(file))),
        _ => Err("gzip: invalid header".into()),
    }
}

fn in_gos_words(err: &io::Error) -> String {
    let text = err.to_string();
    let cut_short = ["unexpected EOF", "failed to read entire block"];
    if err.kind() == ErrorKind::UnexpectedEof || cut_short.iter().any(|cut| text.contains(cut)) {
        "unexpected EOF".into()
    } else if text.contains("matching checksum") {
        "gzip: invalid checksum".into()
    } else if text.contains("deflate") {
        "flate: corrupt input".into()
    } else if err.raw_os_error().is_some() {
        os_error(err)
    } else {
        "archive/tar: invalid tar header".into()
    }
}

fn write_archive_file(
    fs: &Fs,
    source: &mut impl Read,
    size: u64,
    target_path: &str,
    mode: u32,
) -> Result<(), String> {
    let mut how = OpenOptions::new();
    how.write(true).create_new(true).mode(mode);
    let mut target = fs
        .open(&how, target_path)
        .map_err(|err| PathError::new("open", target_path, err).to_string())?;
    let written = io::copy(source, &mut target).map_err(|err| match err.raw_os_error() {
        Some(_) => PathError::new("write", target_path, err).to_string(),
        None => in_gos_words(&err),
    })?;
    if written < size {
        return Err("unexpected EOF".into());
    }
    files::close(target).map_err(|err| PathError::new("close", target_path, err).to_string())
}

pub(super) fn archive_plugin_root(fs: &Fs, extract_root: &str) -> Result<String, Error> {
    let holds_manifest = |dir: &str| fs.metadata(filepath::join(&[dir, MANIFEST_NAME])).is_ok();
    if holds_manifest(extract_root) {
        return Ok(extract_root.to_owned());
    }
    let entries = fs.read_dir(extract_root).map_err(|err| {
        let err = PathError::new("open", extract_root, err);
        Error::new(format!("inspect plugin archive: {err}"))
    })?;
    if let [only] = entries.as_slice()
        && only.file_type().is_ok_and(|kind| kind.is_dir())
    {
        let name = only.file_name().to_string_lossy().into_owned();
        let root = filepath::join(&[extract_root, &name]);
        if holds_manifest(&root) {
            return Ok(root);
        }
    }
    Err(Error::new(format!(
        "plugin archive holds no {MANIFEST_NAME} at its root or inside a single top-level directory"
    )))
}
