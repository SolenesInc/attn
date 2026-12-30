#![expect(
    clippy::disallowed_methods,
    reason = "test code exercises runtime and filesystem primitives directly"
)]
#![expect(clippy::unwrap_used, reason = "integration test helpers")]

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use attn_documents::notebook::{Document, SelfWrite, Watcher, clean_path, hash};
use attn_rt::files::{OUTSIDE, outside, run};
use attn_rt::{Clock, Lifetime};
use tokio::sync::mpsc;

struct Watch {
    watcher: Watcher,
    told: mpsc::UnboundedReceiver<Vec<String>>,
    _life: Lifetime,
}

async fn watch(path: &Path, is_file: bool) -> Watch {
    let (tell, told) = mpsc::unbounded_channel();
    let on_change = move |paths| -> attn_rt::BoxFuture<()> {
        let _ = tell.send(paths);
        Box::pin(async {})
    };
    let (life, clock, path) = (Lifetime::new(), Clock::default(), path.to_str().unwrap());
    let watcher = if is_file {
        Watcher::new_for_file(&life, &clock, path, on_change).await
    } else {
        Watcher::new(&life, &clock, path, clean_path, on_change).await
    };
    Watch {
        watcher: watcher.unwrap(),
        told,
        _life: life,
    }
}

impl Watch {
    /// Everything told up to the report that names the path.
    async fn told_until(&mut self, path: &str) -> BTreeSet<String> {
        let mut told = BTreeSet::new();
        while !told.contains(path) {
            told.extend(self.told.recv().await.expect("the watch ended"));
        }
        told
    }

    async fn ends(&mut self) {
        while !self.watcher.ended() {
            self.told.recv().await.expect("the watch ended untold");
        }
    }
}

/// The temporary folder, by a path that leads through a symbolic link, as a Mac's own does.
fn linked(folder: &Path) -> PathBuf {
    let (root, link) = (folder.join("root"), folder.join("link"));
    std::fs::create_dir(&root).unwrap();
    std::os::unix::fs::symlink("root", &link).unwrap();
    link
}

fn put(path: &Path, content: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, content).unwrap();
}

fn set<const N: usize>(paths: [&str; N]) -> BTreeSet<String> {
    paths.map(str::to_owned).into()
}

#[tokio::test]
async fn a_watched_folder_tells_of_the_notes_that_change_anywhere_below_it() {
    let folder = tempfile::tempdir().unwrap();
    let root = linked(folder.path());
    put(&root.join("a/deep/old.md"), "old");
    put(&root.join(".git/hidden.md"), "hidden");
    let mut watch = watch(&root, false).await;

    put(&root.join(".git/hidden.md"), "changed");
    put(&root.join("a/other.txt"), "no note");
    put(&root.join("a/deep/old.md"), "new");
    let told = watch.told_until("a/deep/old.md").await;
    assert_eq!(told, set(["a/deep/old.md"]));

    put(&root.join("b/c/made.md"), "made with its folders");
    watch.told_until("b/c/made.md").await;
    put(
        &root.join("b/c/later.md"),
        "in a folder made while watching",
    );
    watch.told_until("b/c/later.md").await;

    std::fs::rename(root.join("b"), root.join("moved")).unwrap();
    watch.told_until("moved/c/made.md").await;
    put(&root.join("moved/c/made.md"), "changed where it moved to");
    put(&root.join("last.md"), "last");
    let mut told = watch.told_until("last.md").await;
    if !told.contains("moved/c/made.md") {
        told.extend(watch.told_until("moved/c/made.md").await);
    }

    std::fs::remove_file(root.join("moved/c/made.md")).unwrap();
    watch.told_until("moved/c/made.md").await;
}

#[tokio::test]
async fn a_folder_is_still_watched_after_it_and_the_folder_above_it_moved_at_once() {
    let folder = tempfile::tempdir().unwrap();
    let root = linked(folder.path());
    for name in ["a", "x"] {
        put(&root.join(name).join("in/sub/old.md"), "old");
    }
    let mut watch = watch(&root, false).await;

    std::fs::create_dir(root.join("made")).unwrap();
    std::fs::rename(root.join("a"), root.join("made/a")).unwrap();
    std::fs::rename(root.join("x"), root.join("y")).unwrap();
    std::fs::rename(root.join("y/in"), root.join("y/out")).unwrap();
    put(&root.join("moved.md"), "after the moves");
    watch.told_until("moved.md").await;

    for later in [
        "made/a/later.md",
        "made/a/in/sub/later.md",
        "y/later.md",
        "y/out/later.md",
        "y/out/sub/later.md",
    ] {
        put(&root.join(later), "later");
        watch.told_until(later).await;
    }
}

#[tokio::test]
async fn changes_are_told_while_more_of_them_keep_coming() {
    let folder = tempfile::tempdir().unwrap();
    let root = linked(folder.path());
    let mut watch = watch(&root, false).await;
    let is_told = Arc::new(AtomicBool::new(false));
    let writers: Vec<_> = (0..4)
        .map(|writer| {
            let (root, is_told) = (root.clone(), is_told.clone());
            std::thread::spawn(move || {
                for note in (0..50).cycle() {
                    if is_told.load(Ordering::Acquire) {
                        break;
                    }
                    put(&root.join(format!("{writer}-{note}.md")), "busy");
                }
            })
        })
        .collect();
    let told = watch.told.recv().await;
    is_told.store(true, Ordering::Release);
    for writer in writers {
        writer.join().unwrap();
    }
    assert!(told.is_some());
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn a_watch_that_missed_changes_tells_so_and_watches_the_folders_made_meanwhile() {
    use std::io::Write as _;

    let folder = tempfile::tempdir().unwrap();
    let root = linked(folder.path());
    let mut watch = watch(&root, false).await;

    let queued = std::fs::read_to_string("/proc/sys/fs/inotify/max_queued_events").unwrap();
    let mut busy = ["a.md", "b.md"].map(|name| std::fs::File::create(root.join(name)).unwrap());
    for change in 0..queued.trim().parse().unwrap() {
        busy[change % 2].write_all(b".").unwrap();
    }
    put(&root.join("made/deep/missed.md"), "no room to tell of it");
    let mut told = BTreeSet::from_iter(watch.told.recv().await.expect("the watch ended"));
    put(&root.join("next.md"), "told again");
    told.extend(watch.told_until("next.md").await);
    assert!(told.contains("."), "{told:?}");

    put(&root.join("made/deep/later.md"), "in a folder it missed");
    put(&root.join("last.md"), "last");
    let told = watch.told_until("last.md").await;
    assert!(told.contains("made/deep/later.md"), "{told:?}");
}

#[tokio::test]
async fn a_watch_closes_while_no_file_outside_answers() {
    let folder = tempfile::tempdir().unwrap();
    let watch = watch(folder.path(), false).await;
    let (answer, never) = std::sync::mpsc::channel::<()>();
    let never = Arc::new(std::sync::Mutex::new(never));
    let (hanging, mut hangs) = mpsc::unbounded_channel();
    let stuck: Vec<_> = (0..OUTSIDE)
        .map(|_| {
            let (hanging, never) = (hanging.clone(), never.clone());
            tokio::spawn(outside(move |_| {
                hanging.send(()).unwrap();
                never.lock().unwrap().recv().unwrap_err();
            }))
        })
        .collect();
    for _ in 0..OUTSIDE {
        hangs.recv().await.unwrap();
    }
    watch.watcher.close().await;
    drop(answer);
    for one in stuck {
        one.await.unwrap();
    }
}

#[tokio::test]
async fn what_attn_writes_itself_is_not_told() {
    let folder = tempfile::tempdir().unwrap();
    let root = linked(folder.path());
    let mut watch = watch(&root, false).await;
    let own = |path: &'static str, content: &'static str| {
        let at = root.join(path);
        move |_: &attn_rt::files::Fs| {
            put(&at, content);
            vec![SelfWrite {
                rel: path.to_owned(),
                hash: hash(content.as_bytes()),
            }]
        }
    };
    let watcher = Arc::new(watch.watcher);
    let writing = watcher.clone();
    let (own_note, overwritten) = (own("own.md", "own"), own("over.md", "own"));
    run(move |fs| {
        writing.mutate(fs, own_note);
        writing.mutate(fs, overwritten);
    })
    .await;
    put(&root.join("over.md"), "someone else's");
    put(&root.join("z.md"), "someone else's");
    let mut told = BTreeSet::new();
    while told.len() < 2 {
        told.extend(watch.told.recv().await.expect("the watch ended"));
    }
    assert_eq!(told, set(["over.md", "z.md"]));
    watcher.close().await;
    assert!(!watcher.ended());
    put(&root.join("after.md"), "nobody watches");
    drop(watcher);
    assert_eq!(watch.told.recv().await, None);
}

#[tokio::test]
async fn a_watched_file_is_told_alone_and_through_every_way_to_replace_it() {
    let folder = tempfile::tempdir().unwrap();
    let root = linked(folder.path());
    let target = root.join("target.md");
    put(&target, "v1");
    put(&root.join("sub/deep.md"), "deep");
    let mut watch = watch(&target, true).await;
    let told = set(["target.md"]);

    put(&root.join("sibling.md"), "not watched");
    put(&root.join("sub/target.md"), "not watched");
    put(&target, "written in place");
    assert_eq!(watch.told_until("target.md").await, told);
    let staged = folder.path().join("staged");
    for content in ["renamed over it", "renamed over it again"] {
        put(&staged, content);
        std::fs::rename(&staged, &target).unwrap();
        assert_eq!(watch.told_until("target.md").await, told);
    }
    put(&target, "written after it was replaced");
    assert_eq!(watch.told_until("target.md").await, told);
    std::fs::remove_file(&target).unwrap();
    assert_eq!(watch.told_until("target.md").await, told);
    put(&target, "made again");
    assert_eq!(watch.told_until("target.md").await, told);
}

#[tokio::test]
async fn a_watch_ends_when_its_folder_leaves() {
    let folder = tempfile::tempdir().unwrap();
    for (name, leaves) in [
        (
            "moved",
            (|root| std::fs::rename(root, root.with_extension("away"))) as fn(&Path) -> _,
        ),
        ("deleted", |root| std::fs::remove_dir_all(root)),
    ] {
        let root = folder.path().join(name);
        put(&root.join("a.md"), "a");
        let mut watch = watch(&root, false).await;
        leaves(&root).unwrap();
        watch.ends().await;
        watch.watcher.close().await;
    }
}

#[tokio::test]
async fn a_folder_that_is_not_there_cannot_be_watched() {
    let folder = tempfile::tempdir().unwrap();
    let life = Lifetime::new();
    let missing = folder.path().join("missing");
    let missing = missing.to_str().unwrap();
    let on_change = |_| -> attn_rt::BoxFuture<()> { Box::pin(async {}) };
    let refused = Watcher::new(&life, &Clock::default(), missing, clean_path, on_change).await;
    let want = format!("notebook watcher: stat {missing}: no such file or directory");
    assert_eq!(refused.err(), Some(want));
}

/// yaml.v3 reads these two. The YAML library here panics on them, and a panic stops the daemon.
#[test]
fn a_note_whose_front_matter_the_yaml_library_cannot_take_is_all_body() {
    for value in ["[!x, a]", "{!x, a}"] {
        let note = format!("---\ntitle: {value}\n---\nbody\n");
        assert!(Document::parse(note.as_bytes()).is_err());
        assert_eq!(
            Document::parse_permissive(note.as_bytes()).body,
            note.as_bytes()
        );
    }
}
