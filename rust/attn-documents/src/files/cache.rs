use std::collections::{HashMap, HashSet};
use std::fs::{FileTimes, OpenOptions};
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use attn_rt::files::{self, Fs};
use attn_rt::golang::text::{PathError, os_error};
use attn_rt::golang::{self, filepath, quote};
use attn_rt::{CancelCtx, pausepoint};
use futures_util::StreamExt;
use futures_util::future::BoxFuture;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::local::is_inside;
use super::{Error, File};
use crate::disk::{self, is_missing};
use crate::notebook::hex;

/// The 619 videos in one profile's seeds hold 1.6 GB together, and the largest holds 84.8 MB (2026-12-23).
pub const CACHE_LIMIT: u64 = 2 << 30;

/// The user chose 7 days (ask a-8qvc6n).
pub const CACHE_KEPT: Duration = Duration::from_hours(7 * 24);

/// Three times the largest of those 619 videos (2026-12-23).
pub const KEPT_COPY_LIMIT: u64 = 256 << 20;

/// Where a machine's data folder keeps brought files. The app names a file sent to an agent by it and `HELD_NAME`.
pub const FOLDER_NAME: &str = "file-cache";
pub const HELD_NAME: &str = "files";

/// Names a file in the cache. A kept copy has an owner, the ask or chat that links it. A file brought for a program has
/// none.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Key {
    pub profile: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub owner: String,
    pub machine: String,
    pub path: String,
    pub version: String,
}

/// The copy of a linked file that the cache holds for the link's owner.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Kept {
    #[serde(default)]
    pub key: Key,
    #[serde(default)]
    pub name: String,
    /// An RFC 3339 time.
    #[serde(default)]
    pub made: String,
    #[serde(skip)]
    pub path: String,
}

/// Whether the copies of an owner stay however long nobody uses them.
pub trait Lasts: Send + Sync {
    fn lasts<'a>(&'a self, owner: &'a str) -> BoxFuture<'a, Result<bool, String>>;
}

type Now = Box<dyn Fn() -> SystemTime + Send + Sync>;

#[derive(Clone)]
pub struct Cache {
    held: Arc<Held>,
    owners: Arc<dyn Lasts>,
}

struct Held {
    folder: String,
    limit: u64,
    now: Now,
    changes: Mutex<()>,
}

/// The owners asked about before the change that needs to know. One who came later counts as lasting.
type Lasting = HashMap<String, bool>;

/// A folder of the cache that a file is copied into. Whoever leaves without putting it in its place removes it.
struct Staged(Option<String>);

impl Drop for Staged {
    fn drop(&mut self) {
        if let Some(folder) = self.0.take() {
            drop(files::start(move |fs| {
                let _ = fs.remove_dir_all(folder);
            }));
        }
    }
}

impl Staged {
    fn remove(mut self, fs: &Fs) {
        if let Some(folder) = self.0.take() {
            let _ = fs.remove_dir_all(folder);
        }
    }

    fn folder(&self) -> &str {
        self.0.as_deref().unwrap_or_default()
    }
}

impl Cache {
    pub fn new(
        folder: String,
        limit: u64,
        now: impl Fn() -> SystemTime + Send + Sync + 'static,
        owners: Arc<dyn Lasts>,
    ) -> Cache {
        let held = Arc::new(Held {
            folder,
            limit,
            now: Box::new(now),
            changes: Mutex::new(()),
        });
        Cache { held, owners }
    }

    async fn change<T: Send + 'static>(
        &self,
        work: impl FnOnce(&Held, &Fs) -> T + Send + 'static,
    ) -> T {
        let held = self.held.clone();
        files::run(move |fs| {
            let _changes = held.changes.lock();
            work(&held, fs)
        })
        .await
    }

    async fn lasting(&self) -> Result<Lasting, String> {
        let held = self.held.clone();
        let owners = files::run(move |fs| held.owners(fs)).await?;
        let mut lasting = Lasting::new();
        for owner in owners {
            let lasts = self.owners.lasts(&owner).await?;
            lasting.insert(owner, lasts);
        }
        Ok(lasting)
    }

    pub async fn put(&self, ctx: &CancelCtx, key: &Key, file: &dyn File) -> Result<String, Error> {
        let info = file.info();
        let (name, bytes, limit) = (info.name.clone(), info.bytes, self.held.limit);
        if !filepath::is_local(&name) || name == "." || filepath::base(&name) != name {
            return Err(format!("{} is not a file's name", quote(&name)).into());
        }
        if bytes > limit {
            return Err(format!(
                "{name} is larger than {} GiB, the most attn brings to a machine",
                limit >> 30
            )
            .into());
        }
        let path = filepath::join(&[&self.held.folder_of(key), &name]);
        let wanted = path.clone();
        if self
            .change(move |held, fs| held.uses(fs, &wanted, bytes))
            .await?
        {
            return Ok(path);
        }
        let staged = self.stage(ctx, file).await?;
        pausepoint::at("file-staged").await;
        let lasting = self.lasting().await?;
        let (ctx, wanted) = (ctx.clone(), path.clone());
        self.change(move |held, fs| {
            let kept = match ctx.err() {
                Some(err) => Err(Error::Ended(err)),
                None => held
                    .keep(fs, staged.folder(), &wanted, bytes, &lasting)
                    .map_err(Error::Other),
            };
            staged.remove(fs);
            kept
        })
        .await?;
        Ok(path)
    }

    async fn stage(&self, ctx: &CancelCtx, file: &dyn File) -> Result<Staged, Error> {
        let staging = self.held.staging();
        let staged = files::run(move |fs| {
            filepath::mkdir_all(fs, &staging, 0o700).map_err(|err| err.to_string())?;
            let made = fs.create_temp_dir(&staging, "");
            let made = made.map_err(|err| PathError::new("mkdir", &staging, err).to_string())?;
            Ok::<_, String>(Staged(Some(made.to_string_lossy().into_owned())))
        })
        .await?;
        let path = filepath::join(&[staged.folder(), &file.info().name]);
        if let Err(err) = copy_into(ctx, path, file).await {
            files::run(move |fs| staged.remove(fs)).await;
            return Err(err);
        }
        Ok(staged)
    }

    /// Holds a copy of the file for the key's owner in place of the copy of an earlier version.
    pub async fn keep(&self, ctx: &CancelCtx, key: &Key, file: &dyn File) -> Result<(), Error> {
        let info = file.info();
        if info.bytes > KEPT_COPY_LIMIT {
            return Err(format!(
                "{} is larger than {} MiB, the most attn keeps a copy of",
                info.name,
                KEPT_COPY_LIMIT >> 20
            )
            .into());
        }
        self.put(ctx, key, file).await?;
        let (key, name) = (key.clone(), info.name.clone());
        let kept = self.change(move |held, fs| held.keep_for_owner(fs, key, name));
        Ok(kept.await?)
    }

    /// The copy of the file at the key's path, of whichever version. It counts as a use of it.
    pub async fn kept(&self, key: &Key) -> Result<Option<Kept>, String> {
        let row = self.held.row_of(key);
        self.change(move |held, fs| {
            let kept = held.read_row(fs, &row)?;
            if let Some(kept) = &kept {
                held.used_now(fs, &filepath::dir(&kept.path))?;
            }
            Ok(kept)
        })
        .await
    }

    pub async fn recover(&self) -> Result<(), String> {
        let staging = self.held.staging();
        let removed = files::run(move |fs| remove_all(fs, &staging)).await;
        joined([removed, self.prune().await])
    }

    pub async fn prune(&self) -> Result<(), String> {
        let lasting = self.lasting().await?;
        self.change(move |held, fs| held.trim_to(fs, held.limit, &lasting))
            .await
    }

    pub async fn forget(&self, profiles: Vec<String>) -> Result<(), String> {
        self.change(move |held, fs| {
            let removed = profiles
                .iter()
                .map(|profile| remove_all(fs, &filepath::join(&[&held.files(), profile])));
            let removed: Vec<_> = removed.collect();
            joined(removed.into_iter().chain([held.drop_kept_without_file(fs)]))
        })
        .await
    }

    pub async fn belong_to(&self, home: &str) -> Result<(), String> {
        let home = home.to_owned();
        self.change(move |held, fs| held.belong_to(fs, &home)).await
    }

    /// Whether the path is in the cache, also when nothing is there yet.
    pub fn holds(&self, fs: &Fs, path: &str) -> bool {
        let folders = std::iter::successors(Some(filepath::dir(path)), |folder| {
            let up = filepath::dir(folder);
            (up != *folder).then_some(up)
        });
        let there = folders
            .into_iter()
            .find(|folder| fs.metadata(folder).is_ok());
        there.is_some_and(|folder| is_inside(fs, &folder, &self.held.folder).unwrap_or(false))
    }

    /// Whether the folder is the one that a file brought for the profile is in.
    pub fn brought_for(&self, profile: &str, folder: &str) -> bool {
        !profile.is_empty()
            && filepath::dir(&filepath::clean(folder))
                == filepath::join(&[&self.held.files(), profile])
    }
}

async fn copy_into(ctx: &CancelCtx, path: String, file: &dyn File) -> Result<(), Error> {
    let mut content = file.read(ctx, 0, file.info().bytes).await?;
    let failed = |call: &'static str, path: &str, err| PathError::new(call, path, err).to_string();
    let named = path.clone();
    let mut staged = files::run(move |fs| {
        let mut how = OpenOptions::new();
        how.write(true).create_new(true).mode(0o400);
        fs.open(&how, &named)
            .map_err(|err| failed("open", &named, err))
    })
    .await?;
    while let Some(part) = content.next().await {
        let (part, named) = (part?, path.clone());
        staged = files::run(move |_| {
            let written = staged.write_all(&part);
            written.map_err(|err| failed("write", &named, err))?;
            Ok::<_, String>(staged)
        })
        .await?;
    }
    let kept = files::run(move |_| {
        let synced = staged.sync_all().map_err(|err| failed("sync", &path, err));
        let closed = files::close(staged).map_err(|err| failed("close", &path, err));
        synced.and(closed)
    });
    Ok(kept.await?)
}

struct HeldFile {
    folder: String,
    bytes: u64,
    used: SystemTime,
    lasts: bool,
}

impl Held {
    fn files(&self) -> String {
        filepath::join(&[&self.folder, HELD_NAME])
    }

    fn staging(&self) -> String {
        filepath::join(&[&self.folder, "staging"])
    }

    fn index(&self) -> String {
        filepath::join(&[&self.folder, "kept"])
    }

    fn folder_of(&self, key: &Key) -> String {
        filepath::join(&[&self.files(), &key.profile, &hash_of(key)])
    }

    fn row_of(&self, key: &Key) -> String {
        let any_version = Key {
            version: String::new(),
            ..key.clone()
        };
        filepath::join(&[&self.index(), &hash_of(&any_version)])
    }

    fn rows(&self, fs: &Fs) -> Result<Vec<String>, String> {
        let index = self.index();
        match disk::read_dir(fs, &index) {
            Ok(entries) => Ok(entries
                .iter()
                .map(|entry| filepath::join(&[&index, &entry.file_name().to_string_lossy()]))
                .collect()),
            Err(err) if is_missing(&err) => Ok(Vec::new()),
            Err(err) => Err(err.to_string()),
        }
    }

    /// Nothing when the row holds no copy, or names one whose file has left.
    fn read_row(&self, fs: &Fs, row: &str) -> Result<Option<Kept>, String> {
        let written = match disk::read(fs, row) {
            Ok(written) => written,
            Err(err) if is_missing(&err) => return Ok(None),
            Err(err) => return Err(err.to_string()),
        };
        let kept = serde_json::from_str(&golang::tolerant_text(&written)).ok();
        let kept = kept.filter(|kept: &Kept| {
            kept.made.is_empty() || golang::parse_rfc3339(&kept.made).is_some()
        });
        let Some(mut kept) = kept else {
            return Ok(None);
        };
        kept.path = filepath::join(&[&self.folder_of(&kept.key), &kept.name]);
        match disk::lstat(fs, &kept.path) {
            Ok(_) => Ok(Some(kept)),
            Err(err) if is_missing(&err) => Ok(None),
            Err(err) => Err(err.to_string()),
        }
    }

    fn keep_for_owner(&self, fs: &Fs, key: Key, name: String) -> Result<(), String> {
        let row = self.row_of(&key);
        let earlier = self.read_row(fs, &row)?;
        if earlier.as_ref().is_some_and(|earlier| earlier.key == key) {
            return Ok(());
        }
        let made = golang::rfc3339_nano((self.now)());
        let path = String::new();
        self.write_row(
            fs,
            &row,
            &Kept {
                key,
                name,
                made,
                path,
            },
        )?;
        earlier.map_or(Ok(()), |earlier| {
            remove_all(fs, &filepath::dir(&earlier.path))
        })
    }

    fn write_row(&self, fs: &Fs, row: &str, kept: &Kept) -> Result<(), String> {
        let written = golang::json(kept).map_err(|err| err.to_string())?;
        for folder in [self.staging(), self.index()] {
            filepath::mkdir_all(fs, &folder, 0o700).map_err(|err| err.to_string())?;
        }
        let staging = self.staging();
        let staged = fs.create_temp(&staging, "");
        let (mut opened, staged) =
            staged.map_err(|err| PathError::new("open", &staging, err).to_string())?;
        let name = staged.to_string_lossy();
        let failed = |call: &'static str, err| PathError::new(call, &name, err).to_string();
        let put = opened.write_all(written.as_bytes());
        let put = put.map_err(|err| failed("write", err));
        let closed = files::close(opened).map_err(|err| failed("close", err));
        let done = put.and(closed).and_then(|()| {
            let renamed = fs.rename(&staged, row);
            renamed.map_err(|err| format!("rename {name} {row}: {}", os_error(&err)))
        });
        if done.is_err() {
            let _ = fs.remove_file(&staged);
        }
        done
    }

    fn drop_kept_without_file(&self, fs: &Fs) -> Result<(), String> {
        for row in self.rows(fs)? {
            if self.read_row(fs, &row)?.is_none() {
                fs.remove_file(&row)
                    .map_err(|err| PathError::new("remove", &row, err).to_string())?;
            }
        }
        Ok(())
    }

    fn owners(&self, fs: &Fs) -> Result<HashSet<String>, String> {
        let mut owners = HashSet::new();
        for row in self.rows(fs)? {
            owners.extend(self.read_row(fs, &row)?.map(|kept| kept.key.owner));
        }
        Ok(owners)
    }

    fn lasting_folders(&self, fs: &Fs, lasting: &Lasting) -> Result<HashSet<String>, String> {
        let mut folders = HashSet::new();
        for row in self.rows(fs)? {
            if let Some(kept) = self.read_row(fs, &row)?
                && lasting.get(&kept.key.owner).copied().unwrap_or(true)
            {
                folders.insert(filepath::dir(&kept.path));
            }
        }
        Ok(folders)
    }

    fn uses(&self, fs: &Fs, path: &str, bytes: u64) -> Result<bool, String> {
        match disk::lstat(fs, path) {
            Ok(stat) if !stat.is_file() || stat.len() != bytes => Ok(false),
            Ok(_) => self.used_now(fs, &filepath::dir(path)).map(|()| true),
            Err(err) if is_missing(&err) => Ok(false),
            Err(err) => Err(err.to_string()),
        }
    }

    fn used_now(&self, fs: &Fs, folder: &str) -> Result<(), String> {
        let now = (self.now)();
        let times = FileTimes::new().set_accessed(now).set_modified(now);
        fs.open(OpenOptions::new().read(true), folder)
            .and_then(|opened| opened.set_times(times))
            .map_err(|err| PathError::new("chtimes", folder, err).to_string())
    }

    fn keep(
        &self,
        fs: &Fs,
        staged: &str,
        path: &str,
        bytes: u64,
        lasting: &Lasting,
    ) -> Result<(), String> {
        if self.uses(fs, path, bytes)? {
            return Ok(());
        }
        self.trim_to(fs, self.limit - bytes, lasting)?;
        let folder = filepath::dir(path);
        filepath::mkdir_all(fs, &filepath::dir(&folder), 0o700).map_err(|err| err.to_string())?;
        remove_all(fs, &folder)?;
        fs.rename(staged, &folder)
            .map_err(|err| format!("rename {staged} {folder}: {}", os_error(&err)))?;
        self.used_now(fs, &folder)
    }

    fn trim_to(&self, fs: &Fs, limit: u64, lasting: &Lasting) -> Result<(), String> {
        let held = self.first_to_leave(fs, lasting)?;
        let mut total: u64 = held.iter().map(|file| file.bytes).sum();
        let expired = (self.now)() - CACHE_KEPT;
        for file in held {
            if total <= limit && (file.lasts || file.used > expired) {
                break;
            }
            remove_all(fs, &file.folder)?;
            total -= file.bytes;
        }
        self.drop_kept_without_file(fs)
    }

    fn first_to_leave(&self, fs: &Fs, lasting: &Lasting) -> Result<Vec<HeldFile>, String> {
        let profiles = folders_in(fs, &self.files())?;
        let lasting = self.lasting_folders(fs, lasting)?;
        let mut held = Vec::new();
        for profile in profiles {
            for folder in folders_in(fs, &profile)? {
                let lasts = lasting.contains(&folder);
                held.push(read_held(fs, folder, lasts)?);
            }
        }
        held.sort_by_key(|file| (file.lasts, file.used));
        Ok(held)
    }

    fn belong_to(&self, fs: &Fs, home: &str) -> Result<(), String> {
        let marker = filepath::join(&[&self.folder, "home"]);
        match disk::read(fs, &marker) {
            Ok(owner) if owner == home.as_bytes() => return Ok(()),
            Err(err) if !is_missing(&err) => return Err(err.to_string()),
            _ => {}
        }
        joined([remove_all(fs, &self.files()), remove_all(fs, &self.index())])?;
        filepath::mkdir_all(fs, &self.folder, 0o700).map_err(|err| err.to_string())?;
        disk::write(fs, &marker, home.as_bytes(), 0o600).map_err(|err| err.to_string())
    }
}

fn hash_of(key: &Key) -> String {
    let named = golang::json(key).unwrap_or_else(|err| panic!("a key is always JSON: {err}"));
    hex(&Sha256::digest(named))
}

fn remove_all(fs: &Fs, path: &str) -> Result<(), String> {
    match fs.remove_dir_all(path) {
        Err(err) if err.kind() != std::io::ErrorKind::NotFound => {
            Err(PathError::new("unlinkat", path, err).to_string())
        }
        _ => Ok(()),
    }
}

/// Go's errors.Join.
fn joined(done: impl IntoIterator<Item = Result<(), String>>) -> Result<(), String> {
    let failed: Vec<String> = done.into_iter().filter_map(Result::err).collect();
    if failed.is_empty() {
        return Ok(());
    }
    Err(failed.join("\n"))
}

fn folders_in(fs: &Fs, parent: &str) -> Result<Vec<String>, String> {
    let entries = match disk::read_dir(fs, parent) {
        Ok(entries) => entries,
        Err(err) if is_missing(&err) => return Ok(Vec::new()),
        Err(err) => return Err(err.to_string()),
    };
    let folders = entries
        .iter()
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()));
    Ok(folders
        .map(|entry| filepath::join(&[parent, &entry.file_name().to_string_lossy()]))
        .collect())
}

fn read_held(fs: &Fs, folder: String, lasts: bool) -> Result<HeldFile, String> {
    let failed = |err: PathError| err.to_string();
    let stat = disk::stat(fs, &folder).map_err(failed)?;
    let used = stat.modified().map_err(|err| os_error(&err))?;
    let mut bytes = 0;
    for entry in disk::read_dir(fs, &folder).map_err(failed)? {
        let path = filepath::join(&[&folder, &entry.file_name().to_string_lossy()]);
        bytes += disk::lstat(fs, &path).map_err(failed)?.len();
    }
    Ok(HeldFile {
        folder,
        bytes,
        used,
        lasts,
    })
}
