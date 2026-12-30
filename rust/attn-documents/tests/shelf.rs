#![expect(
    clippy::disallowed_methods,
    reason = "test code exercises runtime and filesystem primitives directly"
)]
#![expect(clippy::unwrap_used, reason = "integration test helpers")]

use std::os::unix::fs::symlink;
use std::path::Path;
use std::time::{Duration, SystemTime};

use attn_documents::fsdoc;
use attn_documents::notebook::{Found, Shelf};
use attn_rt::files::{Fs, run};

fn put(path: &Path, content: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, content).unwrap();
}

fn put_at(path: &Path, content: &str, minute: u64) {
    put(path, content);
    let changed = SystemTime::UNIX_EPOCH + Duration::from_mins(minute);
    let file = std::fs::File::options().write(true).open(path).unwrap();
    file.set_modified(changed).unwrap();
}

async fn on_shelf<T: Send + 'static>(
    root: &Path,
    read: impl FnOnce(&Shelf, &Fs) -> T + Send + 'static,
) -> T {
    let shelf = Shelf::new(fsdoc::Store::new(root.to_str().unwrap()));
    run(move |fs| read(&shelf, fs)).await
}

fn paths(found: &Found) -> Vec<&str> {
    found
        .entries
        .iter()
        .map(|entry| entry.path.as_str())
        .collect()
}

#[tokio::test]
async fn the_latest_notes_come_first_also_ignored_ones_and_no_hidden_ones() {
    let folder = tempfile::tempdir().unwrap();
    let root = folder.path().join("notes");
    put_at(&root.join("old.md"), "# Old\n", 1);
    put_at(&root.join("journal/today.md"), "# Today\n", 3);
    put_at(&root.join("private/ignored.md"), "# Ignored by git\n", 2);
    put_at(&root.join(".gitignore"), "private/\n", 9);
    put_at(&root.join(".attn/machine.md"), "# Hidden\n", 9);
    put_at(&root.join(".draft.md"), "# Hidden\n", 9);
    put_at(&root.join("shot.png"), "not a note", 9);

    let found = on_shelf(&root, |shelf, fs| shelf.notes(fs, " ")).await;

    let found = found.unwrap();
    assert_eq!(
        paths(&found),
        ["journal/today.md", "private/ignored.md", "old.md"]
    );
    assert_eq!(found.entries[0].title, "Today");
    assert!(!found.more);
}

#[tokio::test]
async fn words_find_notes_by_name_and_title_before_those_whose_folder_holds_them() {
    let folder = tempfile::tempdir().unwrap();
    let root = folder.path().join("notes");
    put_at(&root.join("garden/tools.md"), "# Tools\n", 9);
    put_at(&root.join("2026-w51.md"), "# The Garden in winter\n", 1);
    put_at(&root.join("Garden Plan.md"), "", 2);
    put_at(&root.join("other.md"), "the garden is only in the text", 9);

    let garden = on_shelf(&root, |shelf, fs| shelf.notes(fs, "gARDEN")).await;
    let both = on_shelf(&root, |shelf, fs| shelf.notes(fs, "winter garden")).await;

    let garden = garden.unwrap();
    assert_eq!(
        paths(&garden),
        ["Garden Plan.md", "2026-w51.md", "garden/tools.md"]
    );
    assert_eq!(paths(&both.unwrap()), ["2026-w51.md"]);
}

#[tokio::test]
async fn a_long_folder_and_a_long_search_say_that_there_is_more() {
    let folder = tempfile::tempdir().unwrap();
    let root = folder.path().join("notes");
    for note in 0..1001 {
        put(&root.join(format!("{note:04}.md")), "");
    }

    let listed = on_shelf(&root, |shelf, fs| shelf.folder(fs, "")).await;
    let found = on_shelf(&root, |shelf, fs| shelf.notes(fs, "00")).await;

    let (listed, found) = (listed.unwrap(), found.unwrap());
    assert_eq!((listed.entries.len(), listed.more), (1000, true));
    assert_eq!((found.entries.len(), found.more), (50, true));
}

#[tokio::test]
async fn a_link_opens_what_it_names_in_the_notebook_and_nothing_hidden_or_outside() {
    let folder = tempfile::tempdir().unwrap();
    let root = folder.path().join("notes");
    let outside = folder.path().join("outside");
    put(&outside.join("secret.md"), "secret");
    put(&root.join("areas/home.md"), "");
    put(&root.join("areas/near.md"), "");
    put(&root.join("With Space.md"), "");
    put(&root.join("100%.md"), "");
    put(&root.join(".attn/machine.md"), "");
    symlink(&outside, root.join("way-out")).unwrap();
    symlink(outside.join("secret.md"), root.join("leads-out.md")).unwrap();
    symlink(root.join(".attn"), root.join("way-in")).unwrap();
    let outside = outside.join("secret.md").to_str().unwrap().to_owned();

    let opens = [
        ("near.md", "areas/near.md"),
        ("./near.md#Part%20two", "areas/near.md"),
        ("#here", "areas/home.md"),
        ("/areas/near.md?x=1", "areas/near.md"),
        ("../With%20Space.md", "With Space.md"),
        ("../With Space.md", "With Space.md"),
        ("../100%.md", "100%.md"),
        ("../../../areas/near.md", "areas/near.md"),
    ];
    for (link, at) in opens {
        let opened = on_shelf(&root, move |shelf, fs| {
            shelf.linked(fs, "areas/home.md", link)
        });
        assert_eq!(opened.await, Ok(at.to_owned()), "{link}");
    }
    let refused = [
        "missing.md",
        "../../outside/secret.md",
        "%2e%2e/%2e%2e/outside/secret.md",
        &outside,
        &format!("file://{outside}"),
        "/way-out/secret.md",
        "/leads-out.md",
        "/.attn/machine.md",
        "/%2eattn/machine.md",
        "/way-in/machine.md",
        "/areas",
        "/",
    ];
    for link in refused {
        let named = link.to_owned();
        let linked = on_shelf(&root, move |shelf, fs| {
            shelf.linked(fs, "areas/home.md", &named)
        });
        assert!(linked.await.is_err(), "{link} opened as a link");
        let named = link.to_owned();
        let file = on_shelf(&root, move |shelf, fs| shelf.file(fs, &named));
        assert!(file.await.is_err(), "{link} opened as a file");
    }
    for folder in ["way-out", "way-in", ".attn", "../outside", "missing"] {
        let listed = on_shelf(&root, move |shelf, fs| shelf.folder(fs, folder)).await;
        let seen = listed.map(|found| found.entries).unwrap_or_default();
        assert!(
            seen.iter()
                .all(|entry| !entry.path.contains("secret") && !entry.path.contains("machine")),
            "{folder} lists {seen:?}"
        );
    }
    let listed = on_shelf(&root, |shelf, fs| shelf.folder(fs, "")).await;
    assert_eq!(
        paths(&listed.unwrap()),
        ["areas", "100%.md", "With Space.md"]
    );
}
