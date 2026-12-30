//! The files of agents' conversations, which are read and restored without following a link.
#![expect(
    clippy::disallowed_methods,
    reason = "test code exercises runtime and filesystem primitives directly"
)]

use std::fs;
use std::io::Read;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::time::{Duration, SystemTime};

use attn_harness::harness::{ConversationDirEntry, ConversationFileError, ConversationFileSystem};
use attn_rt::files::here;

fn at() -> SystemTime {
    SystemTime::UNIX_EPOCH + Duration::from_secs(1_784_980_800)
}

#[test]
fn a_conversation_is_restored_once_and_stays_as_it_is() {
    let home = tempfile::tempdir().unwrap();
    let path = home.path().join("projects/a/one.jsonl");
    here(|fs| {
        let files = ConversationFileSystem::open_home(fs, home.path().to_str().unwrap()).unwrap();
        for text in ["first", "second"] {
            files
                .restore(fs, &mut text.as_bytes(), "projects/a/one.jsonl", at())
                .unwrap();
        }
        files.restore_dir(fs, "projects/a/sub").unwrap();
        let entry = |name: &str, is_dir| ConversationDirEntry {
            name: name.into(),
            is_dir,
        };
        let listed = files.read_dir(fs, "projects/a").unwrap();
        assert_eq!(listed, [entry("one.jsonl", false), entry("sub", true)]);
        let mut text = String::new();
        files
            .open(fs, "projects/a/one.jsonl")
            .unwrap()
            .read_to_string(&mut text)
            .unwrap();
        assert_eq!(text, "first");
    });
    let made = fs::metadata(&path).unwrap();
    assert_eq!(
        (made.permissions().mode() & 0o777, made.modified().unwrap()),
        (0o600, at())
    );
    let folder = fs::metadata(path.parent().unwrap()).unwrap();
    assert_eq!(folder.permissions().mode() & 0o777, 0o700);
}

#[test]
fn a_link_is_never_followed() {
    let (home, outside) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    fs::write(outside.path().join("secret"), "secret").unwrap();
    symlink(outside.path(), home.path().join("folder")).unwrap();
    symlink(outside.path().join("secret"), home.path().join("file")).unwrap();
    here(|fs| {
        let files = ConversationFileSystem::open_home(fs, home.path().to_str().unwrap()).unwrap();
        let restore = |name: &str| files.restore(fs, &mut "x".as_bytes(), name, at());
        assert!(files.open(fs, "file").is_err());
        assert!(files.open(fs, "folder/secret").is_err());
        assert!(files.read_dir(fs, "folder").is_err());
        assert!(files.restore_dir(fs, "folder").is_err());
        assert!(restore("folder/new").is_err());
        let kept = restore("file").unwrap_err();
        assert!(
            matches!(kept, ConversationFileError::NotRegular(_)),
            "{kept}"
        );
        for name in ["", ".", "..", "../x", "/x", "a//b", "a/"] {
            let refused = restore(name).unwrap_err();
            assert!(
                matches!(refused, ConversationFileError::InvalidPath(_)),
                "{name:?}: {refused}"
            );
        }
        assert!(files.open(fs, "missing").unwrap_err().not_found());
    });
    assert_eq!(fs::read_dir(outside.path()).unwrap().count(), 1);
}
