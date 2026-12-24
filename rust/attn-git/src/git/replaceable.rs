use std::collections::{HashMap, HashSet};
use std::io::Read;
use std::path::Path;

use attn_rt::files::Fs;
use attn_rt::golang::filepath::{clean, is_abs, rel};
use bstr::{BStr, BString, ByteSlice};
use sha2::{Digest, Sha256};

use super::rebuildable::Rebuildable;
use super::repository::canonicalize_path;
use crate::Result;
use crate::disk;
use crate::error::Error;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct IgnoredEntries {
    pub replaceable: Vec<BString>,
    pub kept: Vec<BString>,
}

/// Opens a CACHEDIR.TAG file under the Cache Directory Tagging Specification (https://bford.info/cachedir/). Cargo writes
/// one at the top of every target directory.
const CACHE_DIR_TAG_SIGNATURE: &[u8] = b"Signature: 8a477f597d28d172789f06886806bc55";

struct InstalledDir {
    name: &'static str,
    markers: &'static [&'static str],
    manifests: &'static [&'static str],
}

const PYTHON_MANIFESTS: &[&str] = &[
    "pyproject.toml",
    "requirements.txt",
    "uv.lock",
    "poetry.lock",
    "Pipfile",
];

const INSTALLED_DIRS: [InstalledDir; 4] = [
    InstalledDir {
        name: "node_modules",
        markers: &[
            ".package-lock.json",
            ".modules.yaml",
            ".yarn-state.yml",
            ".yarn-integrity",
        ],
        manifests: &["package.json"],
    },
    InstalledDir {
        name: ".venv",
        markers: &["pyvenv.cfg"],
        manifests: PYTHON_MANIFESTS,
    },
    InstalledDir {
        name: "venv",
        markers: &["pyvenv.cfg"],
        manifests: PYTHON_MANIFESTS,
    },
    InstalledDir {
        name: "target",
        markers: &[],
        manifests: &["Cargo.toml"],
    },
];

const SYSTEM_LITTER: &str = ".DS_Store";

const BAZEL_WORKSPACE_FILES: &[&str] = &["MODULE.bazel", "WORKSPACE.bazel", "WORKSPACE"];

/// A file that an agent says holds the same bytes as another, outside the checkout.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Vouched {
    pub path: String,
    pub from: String,
}

type Ignored<'a> = HashSet<&'a [u8]>;

fn without_slash(entry: &BStr) -> &[u8] {
    entry.strip_suffix(b"/").unwrap_or(entry)
}

pub fn sort_ignored(
    fs: &Fs,
    root: &str,
    ignored: &[BString],
    vouched: &[Vouched],
    rebuildable: &Rebuildable,
) -> IgnoredEntries {
    let ignored_set: Ignored = ignored
        .iter()
        .map(|entry| without_slash(entry.as_ref()))
        .collect();
    let vouched: HashMap<String, &Vouched> = vouched
        .iter()
        .map(|claim| (clean(&claim.path), claim))
        .collect();
    let mut sorted = IgnoredEntries::default();
    for entry in ignored {
        let entry: &BStr = entry.as_ref();
        if replaceable_ignored(fs, root, entry, &ignored_set)
            || vouched_ignored(fs, root, entry, &vouched)
            || rebuildable.covers(entry)
        {
            sorted.replaceable.push(entry.into());
        } else {
            sorted.kept.push(entry.into());
        }
    }
    sorted
}

/// The folder of a path inside the repository, empty at the top, and the name in it.
fn split(path: &[u8]) -> (&[u8], &[u8]) {
    match path.rfind_byte(b'/') {
        Some(slash) => (&path[..slash], &path[slash + 1..]),
        None => (b"", path),
    }
}

fn beside(dir: &[u8], name: &str) -> BString {
    if dir.is_empty() {
        return name.into();
    }
    [dir, b"/", name.as_bytes()].concat().into()
}

fn replaceable_ignored(fs: &Fs, root: &str, entry: &BStr, ignored: &Ignored) -> bool {
    let rel = without_slash(entry);
    if matches!(rel, b"" | b".") || rel.starts_with(b"../") {
        return false;
    }
    let full = disk::inside(root, rel.into());
    let Ok(info) = disk::lstat(fs, &full) else {
        return false;
    };
    let (dir, name) = split(rel);
    let mut at = dir;
    while !at.is_empty() {
        if has_cache_dir_tag(fs, &disk::inside(root, at.into())) {
            return true;
        }
        at = split(at).0;
    }
    let manifest_beside = |manifests: &[&str]| {
        manifests.iter().any(|manifest| {
            let beside = beside(dir, manifest);
            !ignored.contains(&beside[..])
                && is_regular_file(fs, &disk::inside(root, beside.as_ref()))
        })
    };
    let installed = INSTALLED_DIRS
        .iter()
        .find(|installed| name == installed.name.as_bytes());
    if info.is_file() {
        return name == SYSTEM_LITTER.as_bytes();
    }
    if info.is_symlink() {
        return installed.is_some_and(|installed| manifest_beside(installed.manifests))
            || (name.starts_with(b"bazel-") && manifest_beside(BAZEL_WORKSPACE_FILES));
    }
    if !info.is_dir() {
        return false;
    }
    if has_cache_dir_tag(fs, &full) || is_empty_dir(fs, &full) {
        return true;
    }
    if name == b"__pycache__" {
        return holds_only_compiled_python(fs, &full);
    }
    if name == b"node_modules"
        && manifest_beside(&["package.json"])
        && in_pnpm_workspace(fs, root, dir, ignored)
    {
        return true;
    }
    installed.is_some_and(|installed| {
        !installed.markers.is_empty()
            && manifest_beside(installed.manifests)
            && installed
                .markers
                .iter()
                .any(|marker| disk::lstat(fs, full.join(marker)).is_ok())
    })
}

fn vouched_ignored(fs: &Fs, root: &str, entry: &BStr, vouched: &HashMap<String, &Vouched>) -> bool {
    let rel = without_slash(entry);
    if matches!(rel, b"" | b"." | b"..") || rel.starts_with(b"../") {
        return false;
    }
    let claim = std::str::from_utf8(rel)
        .ok()
        .and_then(|rel| vouched.get(rel));
    claim.is_some_and(|claim| {
        let path = disk::inside(root, rel.into());
        !claim.from.is_empty() && same_bytes(fs, &path, &claim.from, root).is_ok()
    })
}

/// Refuses with the reason when the file does not hold the same bytes as the source, or the source proves nothing.
pub fn same_bytes(fs: &Fs, path: &Path, source: &str, root: &str) -> Result<()> {
    if !is_abs(source) {
        return Err(Error::new(format!(
            "source {source} is not an absolute path"
        )));
    }
    let way = rel(&canonicalize_path(fs, root), &canonicalize_path(fs, source));
    let real = fs
        .canonicalize(root)
        .and_then(|root| Ok((root, fs.canonicalize(source)?)));
    if way.is_ok_and(|way| way != ".." && !way.starts_with("../"))
        || real.is_ok_and(|(root, source)| source.starts_with(root))
    {
        return Err(Error::new(format!(
            "source {source} is inside the checkout"
        )));
    }
    let want = regular_file_bytes(fs, Path::new(source))
        .map_err(|err| err.within(&format!("source {source}")))?;
    if regular_file_bytes(fs, path)? != want {
        return Err(Error::new(format!(
            "does not hold the same bytes as {source}"
        )));
    }
    Ok(())
}

pub fn file_sum(fs: &Fs, path: &Path) -> Result<String> {
    let sum = Sha256::digest(regular_file_bytes(fs, path)?);
    Ok(sum.iter().map(|byte| format!("{byte:02x}")).collect())
}

fn regular_file_bytes(fs: &Fs, path: &Path) -> Result<Vec<u8>> {
    if !disk::lstat(fs, path)?.is_file() {
        return Err(Error::new(format!(
            "{} is not a regular file",
            path.display()
        )));
    }
    disk::read(fs, path)
}

fn holds_only_compiled_python(fs: &Fs, dir: &Path) -> bool {
    disk::read_dir(fs, dir).is_ok_and(|entries| {
        entries.iter().all(|entry| {
            entry.file_type().is_ok_and(|kind| kind.is_file())
                && entry.file_name().to_string_lossy().ends_with(".pyc")
        })
    })
}

fn in_pnpm_workspace(fs: &Fs, root: &str, dir: &[u8], ignored: &Ignored) -> bool {
    let mut at = dir;
    loop {
        let workspace = beside(at, "pnpm-workspace.yaml");
        let state = beside(at, "node_modules/.modules.yaml");
        if !ignored.contains(&workspace[..])
            && is_regular_file(fs, &disk::inside(root, workspace.as_ref()))
            && is_regular_file(fs, &disk::inside(root, state.as_ref()))
        {
            return true;
        }
        if at.is_empty() {
            return false;
        }
        at = split(at).0;
    }
}

fn is_regular_file(fs: &Fs, path: &Path) -> bool {
    disk::lstat(fs, path).is_ok_and(|info| info.is_file())
}

fn is_empty_dir(fs: &Fs, dir: &Path) -> bool {
    disk::read_dir(fs, dir).is_ok_and(|entries| entries.is_empty())
}

fn has_cache_dir_tag(fs: &Fs, dir: &Path) -> bool {
    let tag = dir.join("CACHEDIR.TAG");
    if !is_regular_file(fs, &tag) {
        return false;
    }
    let mut head = [0; CACHE_DIR_TAG_SIGNATURE.len()];
    disk::open(fs, &tag).is_ok_and(|mut file| file.read_exact(&mut head).is_ok())
        && head == CACHE_DIR_TAG_SIGNATURE
}
