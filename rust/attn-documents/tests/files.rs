#![expect(
    clippy::disallowed_methods,
    reason = "test code exercises runtime and filesystem primitives directly"
)]
#![expect(clippy::unwrap_used, reason = "integration test helpers")]

use std::io::Write;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use attn_documents::files::{
    Address, Cache, Content, Error, File, Info, KEPT_COPY_LIMIT, Key, Lasts, Local, Tickets,
    Watched, open_bundled, open_held,
};
use attn_rt::files::{here, run};
use attn_rt::{CancelCtx, CtxError};
use bytes::Bytes;
use futures_util::future::BoxFuture;
use futures_util::{StreamExt, TryStreamExt, stream};
use parking_lot::Mutex;
use tokio::sync::Notify;

struct Source {
    info: Info,
    parts: Vec<Result<Bytes, Error>>,
    /// Never gives more once the parts have been read, and says so.
    stalls: Option<Arc<Notify>>,
}

impl File for Source {
    fn info(&self) -> &Info {
        &self.info
    }

    fn read<'a>(
        &'a self,
        _ctx: &'a CancelCtx,
        _from: u64,
        _length: u64,
    ) -> BoxFuture<'a, Result<Content, Error>> {
        let parts = stream::iter(self.parts.clone());
        let stalls = self.stalls.clone();
        let rest = stream::once(async move {
            stalls?.notify_one();
            std::future::pending().await
        });
        let rest = rest.filter_map(|part: Option<_>| async { part });
        Box::pin(async { Ok(parts.chain(rest).boxed()) })
    }
}

fn file_of(name: &str, bytes: usize) -> Source {
    Source {
        info: Info {
            name: name.to_owned(),
            bytes: bytes as u64,
            version: "1".to_owned(),
            ..Info::default()
        },
        parts: vec![Ok(vec![b'x'; bytes].into())],
        stalls: None,
    }
}

struct OpenAsks;

impl Lasts for OpenAsks {
    fn lasts<'a>(&'a self, owner: &'a str) -> BoxFuture<'a, Result<bool, String>> {
        Box::pin(async move { Ok(owner == "open") })
    }
}

/// Each look at the clock is a minute after the one before.
fn cache_in(folder: &Path) -> (Cache, Arc<Mutex<SystemTime>>) {
    let now = Arc::new(Mutex::new(SystemTime::now()));
    let clock = now.clone();
    let tick = move || {
        let mut now = clock.lock();
        *now += Duration::from_mins(1);
        *now
    };
    let folder = folder.to_str().unwrap().to_owned();
    (Cache::new(folder, 10, tick, Arc::new(OpenAsks)), now)
}

fn files_under(folder: &Path) -> Vec<String> {
    let mut names = Vec::new();
    for entry in std::fs::read_dir(folder).unwrap() {
        let entry = entry.unwrap();
        if entry.file_type().unwrap().is_dir() {
            names.extend(files_under(&entry.path()));
        } else {
            names.push(entry.file_name().into_string().unwrap());
        }
    }
    names.sort();
    names
}

fn key_of(owner: &str, name: &str, version: &str) -> Key {
    Key {
        profile: "p".to_owned(),
        owner: owner.to_owned(),
        machine: "m".to_owned(),
        path: format!("/{name}"),
        version: version.to_owned(),
    }
}

#[tokio::test]
async fn the_cache_makes_room_by_letting_the_oldest_use_leave_first() {
    let folder = tempfile::tempdir().unwrap();
    let (cache, _) = cache_in(folder.path());
    let ctx = CancelCtx::background();
    let put = |file: Source| {
        let (cache, ctx) = (cache.clone(), ctx.clone());
        async move {
            cache
                .put(&ctx, &key_of("", &file.info.name, "1"), &file)
                .await
        }
    };
    for (name, bytes, held) in [
        ("a", 4, vec!["a"]),
        ("b", 4, vec!["a", "b"]),
        ("a", 4, vec!["a", "b"]),
        ("c", 4, vec!["a", "c"]),
        ("d", 2, vec!["a", "c", "d"]),
        ("whole", 10, vec!["whole"]),
    ] {
        let path = put(file_of(name, bytes)).await.unwrap();
        assert_eq!(std::fs::read(path).unwrap(), vec![b'x'; bytes]);
        assert_eq!(files_under(folder.path()), held, "after {name}");
    }
    assert!(put(file_of("larger", 11)).await.is_err());
    let mut cut = file_of("cut", 6);
    cut.parts = vec![Ok(Bytes::from_static(b"xxx")), Err(Error::CutShort)];
    assert_eq!(put(cut).await, Err(Error::CutShort));
    assert_eq!(files_under(folder.path()), ["whole"], "after two refused");
}

#[tokio::test]
async fn copies_that_last_leave_only_when_nothing_else_makes_room() {
    let folder = tempfile::tempdir().unwrap();
    let (cache, now) = cache_in(folder.path());
    let ctx = CancelCtx::background();
    let keep = async |owner: &str, name: &str, version: &str| {
        let key = key_of(owner, name, version);
        cache.keep(&ctx, &key, &file_of(name, 4)).await.unwrap();
    };
    let kept = async || {
        let mut held = Vec::new();
        for (owner, name) in [("open", "a"), ("open", "b"), ("closed", "c")] {
            if let Some(kept) = cache.kept(&key_of(owner, name, "")).await.unwrap() {
                held.push(kept.name + &kept.key.version);
            }
        }
        held
    };
    keep("open", "a", "1").await;
    keep("closed", "c", "1").await;
    assert_eq!(kept().await, ["a1", "c1"]);
    keep("open", "b", "1").await;
    assert_eq!(kept().await, ["a1", "b1"], "an open ask needs room");
    keep("open", "a", "2").await;
    assert_eq!(kept().await, ["a2", "b1"], "after a new version");
    *now.lock() += Duration::from_hours(8 * 24);
    cache.prune().await.unwrap();
    assert_eq!(kept().await, ["a2", "b1"], "after 8 days");
    let whole = key_of("", "whole", "1");
    cache
        .put(&ctx, &whole, &file_of("whole", 10))
        .await
        .unwrap();
    assert!(kept().await.is_empty(), "only lasting copies can leave");
    let mut large = file_of("large", 0);
    large.info.bytes = KEPT_COPY_LIMIT + 1;
    let key = key_of("open", "large", "1");
    assert!(cache.keep(&ctx, &key, &large).await.is_err());
}

#[test]
fn a_caller_that_leaves_while_a_file_is_brought_leaves_nothing_behind() {
    let one_file_thread = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .max_blocking_threads(1)
        .build()
        .unwrap();
    one_file_thread.block_on(leave_while_a_file_is_brought());
}

async fn leave_while_a_file_is_brought() {
    let folder = tempfile::tempdir().unwrap();
    let (cache, _) = cache_in(folder.path());
    let stalled = Arc::new(Notify::new());
    let mut file = file_of("slow", 6);
    file.parts = vec![Ok(Bytes::from_static(b"xxx"))];
    file.stalls = Some(stalled.clone());
    let ctx = CancelCtx::background();
    let key = key_of("", "slow", "1");
    {
        let bringing = std::pin::pin!(cache.put(&ctx, &key, &file));
        tokio::select! {
            _ = bringing => panic!("a file that stalls was brought"),
            () = stalled.notified() => {}
        }
        assert_eq!(files_under(folder.path()), ["slow"]);
    }
    let staging = folder.path().join("staging");
    let left = run(move |fs| fs.list(staging)).await.unwrap();
    assert!(left.is_empty(), "{left:?}");
    cache
        .put(&ctx, &key, &file_of("slow", 6))
        .await
        .expect("bring it again");
}

#[tokio::test]
async fn a_cache_belongs_to_one_home_and_forgets_a_profile() {
    let folder = tempfile::tempdir().unwrap();
    let (cache, _) = cache_in(folder.path());
    let ctx = CancelCtx::background();
    cache.belong_to("home-1").await.unwrap();
    let key = key_of("open", "a", "1");
    cache.keep(&ctx, &key, &file_of("a", 4)).await.unwrap();
    cache.belong_to("home-1").await.unwrap();
    let path = cache.kept(&key).await.unwrap().expect("kept").path;
    let held_in = Path::new(&path).parent().unwrap().to_str().unwrap();
    assert!(cache.brought_for("p", held_in));
    assert!(!cache.brought_for("q", held_in));
    assert!(here(|fs| cache.holds(fs, &path)));
    let new = format!("{held_in}/new/deeper/a");
    assert!(here(|fs| cache.holds(fs, &new)));
    let elsewhere = tempfile::tempdir().unwrap();
    let elsewhere = elsewhere.path().join("new/a");
    assert!(!here(|fs| cache.holds(fs, elsewhere.to_str().unwrap())));
    cache.forget(vec!["q".to_owned()]).await.unwrap();
    assert!(cache.kept(&key).await.unwrap().is_some());
    cache.forget(vec!["p".to_owned()]).await.unwrap();
    assert_eq!(files_under(folder.path()), ["home"]);
    cache.keep(&ctx, &key, &file_of("a", 4)).await.unwrap();
    cache.belong_to("home-2").await.unwrap();
    assert_eq!(files_under(folder.path()), ["home"]);
}

fn local(path: &Path) -> Local {
    here(|fs| open_held(fs, path.to_str().unwrap(), "f", "text/plain")).unwrap()
}

#[tokio::test]
async fn a_local_file_is_read_in_parts_until_it_changes() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("large");
    let content: Vec<u8> = (0..1_000_003_u32).map(|at| at.to_le_bytes()[0]).collect();
    std::fs::write(&path, &content).unwrap();
    let ctx = CancelCtx::background();
    let told = Arc::new(Mutex::new(Vec::new()));
    let telling = told.clone();
    let file = Watched::new(Arc::new(local(&path)), move |done| {
        telling.lock().push(done)
    });

    let read: Vec<Bytes> = file
        .read(&ctx, 7, 999_990)
        .await
        .unwrap()
        .try_collect()
        .await
        .unwrap();
    assert!(read.len() > 1, "a large file is one part");
    assert_eq!(read.concat(), content[7..999_997]);
    let told = std::mem::take(&mut *told.lock());
    assert_eq!((told[0], told[told.len() - 1]), (0, 999_990));

    let none: Vec<Bytes> = file
        .read(&ctx, 1_000_003, 0)
        .await
        .unwrap()
        .try_collect()
        .await
        .unwrap();
    assert!(none.is_empty());
    let past = file.read(&ctx, 1_000_000, 4).await.err().unwrap();
    assert_eq!(
        past.to_string(),
        "f holds 1000003 bytes, not 4 from 1000000"
    );

    let mut reading = file.read(&ctx, 0, 1_000_003).await.unwrap();
    assert!(reading.next().await.unwrap().is_ok());
    let mut writing = std::fs::OpenOptions::new()
        .append(true)
        .open(&path)
        .unwrap();
    writing.write_all(b"more").unwrap();
    assert_eq!(reading.next().await.unwrap(), Err(Error::Changed));
    assert!(reading.next().await.is_none());
    assert_eq!(file.read(&ctx, 0, 1).await.err(), Some(Error::Changed));
    std::fs::remove_file(&path).unwrap();
    assert_eq!(file.read(&ctx, 0, 1).await.err(), Some(Error::Changed));
}

#[tokio::test]
async fn a_read_ends_with_its_context() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("large");
    std::fs::write(&path, vec![0; 1_000_000]).unwrap();
    let (ctx, guard) = CancelCtx::background().with_cancel();
    let file = local(&path);
    let mut reading = file.read(&ctx, 0, 1_000_000).await.unwrap();
    assert!(reading.next().await.unwrap().is_ok());
    drop(guard);
    let ended = Err(Error::Ended(CtxError::Canceled));
    assert_eq!(reading.next().await.unwrap(), ended);
}

#[test]
fn a_ticket_lasts_as_long_as_the_connection_that_was_given_it() {
    let tickets = Tickets::default();
    let bundled = |text: &'static str| -> Arc<dyn File> {
        Arc::new(open_bundled("a.txt", || Ok(text.into())).unwrap())
    };
    let at = |id: &str| Address::Attachment { id: id.to_owned() };
    let (ctx, guard) = CancelCtx::background().with_cancel();
    let (one, other) = (tickets.scope(ctx), tickets.scope(CancelCtx::background()));

    let first = one.issue(at("a"), bundled("1"));
    assert_eq!(first.len(), 26);
    assert_eq!(one.issue(at("a"), bundled("1")), first);
    let elsewhere = other.issue(at("a"), bundled("1"));
    assert_ne!(elsewhere, first);
    let changed = one.issue(at("a"), bundled("2"));
    assert!(tickets.get(&first).is_none(), "its file has changed");
    assert_eq!(tickets.get(&changed).unwrap().file.info().bytes, 1);
    let second = one.issue(at("b"), bundled("1"));
    drop(guard);
    assert!(tickets.get(&second).is_none(), "its connection has ended");
    drop(one);
    assert!(tickets.get(&elsewhere).is_some());
    drop(other);
    assert!(tickets.get(&elsewhere).is_none());
}
