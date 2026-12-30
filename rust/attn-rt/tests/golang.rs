#![expect(
    clippy::disallowed_methods,
    reason = "test code exercises runtime and filesystem primitives directly"
)]
#![expect(clippy::unwrap_used, reason = "integration test helpers")]

use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::Path;

use attn_rt::files::here;
use attn_rt::gojson;
use attn_rt::golang::{filepath, float, mime, png, text};

#[derive(serde::Deserialize)]
struct Go {
    lowered: String,
    folds: String,
    errors: HashMap<String, String>,
    paths: String,
    relative: String,
    joined: String,
    lists: HashMap<String, usize>,
    tree: BTreeMap<String, String>,
    resolved: BTreeMap<String, String>,
    made: BTreeMap<String, String>,
    letters: String,
    digits: String,
    uppers: String,
    lowers: String,
    floats: BTreeMap<String, String>,
    detected: BTreeMap<String, String>,
    pictures: BTreeMap<String, String>,
}

fn go() -> Go {
    serde_json::from_str(include_str!("../testdata/golang.json")).unwrap()
}

fn bytes_of(hex: &str) -> Vec<u8> {
    let digits: Vec<char> = hex.chars().collect();
    let byte = |two: &[char]| u8::from_str_radix(&String::from_iter(two), 16).unwrap();
    digits.chunks(2).map(byte).collect()
}

fn rows(lines: &str) -> impl Iterator<Item = Vec<&str>> {
    lines.split('\n').map(|line| line.split('|').collect())
}

#[test]
fn every_letter_is_lowered_and_folded_as_gos_is() {
    let go = go();
    let letters: Vec<char> = go.lowered.chars().collect();
    let lowered: HashMap<char, char> = letters.chunks(2).map(|two| (two[0], two[1])).collect();
    let mut folded = HashMap::<char, String>::new();
    for c in '\0'..=char::MAX {
        let want = lowered.get(&c).unwrap_or(&c);
        assert_eq!(text::to_lower(&c.to_string()), want.to_string(), "{c:?}");
        folded.entry(text::fold(c)).or_default().push(c);
    }
    let sorted = |letters: &str| {
        let mut letters: Vec<char> = letters.chars().collect();
        letters.sort_unstable();
        letters
    };
    let mut want: Vec<_> = go.folds.split(' ').map(sorted).collect();
    let mut got: Vec<_> = folded.values().map(|same| sorted(same)).collect();
    got.retain(|same| same.len() > 1);
    want.sort();
    got.sort();
    assert_eq!(got, want);
    assert!(text::equal_fold("Straße K", "STRAßE \u{212a}"));
    assert!(!text::equal_fold("ab", "abc"));
}

#[test]
fn the_first_bytes_of_a_file_show_the_type_that_go_reads_in_them() {
    let differ: Vec<_> = (go().detected.into_iter())
        .filter(|(data, kind)| mime::detect(&bytes_of(data)) != kind)
        .collect();
    assert!(differ.is_empty(), "{differ:?}");
}

#[test]
fn the_header_of_a_png_is_read_and_refused_as_go_does() {
    for (file, want) in go().pictures {
        let got = png::size(&bytes_of(&file));
        let got = got.map_or_else(
            |err| err.to_string(),
            |(width, height)| format!("{width}x{height}"),
        );
        assert_eq!(got, want, "{file}");
    }
}

#[test]
fn every_character_is_a_letter_a_digit_or_a_case_as_in_go() {
    let go = go();
    let classes: [(&str, &str, fn(char) -> bool); 4] = [
        ("letter", &go.letters, text::is_letter),
        ("digit", &go.digits, text::is_digit),
        ("upper", &go.uppers, text::is_upper),
        ("lower", &go.lowers, text::is_lower),
    ];
    for (class, ends, is) in classes {
        let ends: Vec<char> = ends.chars().collect();
        let inside = |c: char| {
            let after = ends.partition_point(|end| *end < c);
            after % 2 == 1 || ends.get(after) == Some(&c)
        };
        let differ: Vec<char> = ('\0'..=char::MAX)
            .filter(|c| is(*c) != inside(*c))
            .collect();
        assert!(
            differ.is_empty(),
            "{class}: {} characters differ, the first {:?}",
            differ.len(),
            &differ[..differ.len().min(8)]
        );
    }
}

#[test]
fn errors_of_the_system_are_told_in_gos_words() {
    for line in go().errors[std::env::consts::OS].split('\n') {
        let (code, words) = line.split_once(' ').unwrap();
        let err = std::io::Error::from_raw_os_error(code.parse().unwrap());
        assert_eq!(text::os_error(&err), words, "{code}");
    }
}

#[test]
fn paths_are_taken_apart_and_joined_as_go_does() {
    let go = go();
    for row in rows(&go.paths) {
        let path = row[0];
        assert_eq!(filepath::clean(path), row[1], "clean {path}");
        assert_eq!(filepath::dir(path), row[2], "dir {path}");
        assert_eq!(filepath::base(path), row[3], "base {path}");
        assert_eq!(filepath::ext(path), row[4], "ext {path}");
    }
    for row in rows(&go.relative) {
        let way = filepath::rel(row[0], row[1]).unwrap_or_else(|err| format!("error: {err}"));
        assert_eq!(way, row[2], "from {} to {}", row[0], row[1]);
    }
    for row in rows(&go.joined) {
        assert_eq!(filepath::join(&row[..3]), row[3], "{row:?}");
    }
    for (list, count) in &go.lists {
        assert_eq!(filepath::split_list(list).len(), *count, "{list}");
    }
}

#[test]
fn links_are_followed_and_folders_made_as_go_does() {
    let go = go();
    let made = tempfile::tempdir().unwrap();
    let root = fs::canonicalize(made.path()).unwrap();
    let root = root.to_str().unwrap();
    for (name, content) in &go.tree {
        let path = Path::new(root).join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        match content.strip_prefix("-> ") {
            Some(link) => symlink(link.replace("ROOT", root), path).unwrap(),
            None => fs::write(path, "").unwrap(),
        }
    }
    let told = |answer: Result<String, text::PathError>| {
        let answer = answer.unwrap_or_else(|err| format!("error: {err}"));
        answer.replace(root, "ROOT")
    };
    std::env::set_current_dir(root).unwrap();
    for (path, want) in &go.resolved {
        let path = match path.strip_prefix("./") {
            Some(path) => path.to_string(),
            None => format!("{root}/{path}"),
        };
        assert_eq!(
            told(here(|fs| filepath::eval_symlinks(fs, &path))),
            *want,
            "{path}"
        );
    }
    assert_eq!(filepath::abs("a/../b").unwrap(), format!("{root}/b"));
    for (path, want) in &go.made {
        let answer = here(|fs| filepath::mkdir_all(fs, &format!("{root}/{path}"), 0o755));
        assert_eq!(told(answer.map(|()| "made".into())), *want, "{path}");
    }
}

#[test]
fn a_temporary_file_is_its_owners_alone_and_never_one_that_was_there() {
    let dir = tempfile::tempdir().unwrap();
    let (_, first) = here(|fs| fs.create_temp(dir.path(), ".install-")).unwrap();
    let (_, second) = here(|fs| fs.create_temp(dir.path(), ".install-")).unwrap();
    assert_ne!(first, second);
    let mode = fs::metadata(&first).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o600);
}

#[test]
fn a_rename_never_replaces_a_folder() {
    let dir = tempfile::tempdir().unwrap();
    let at = |name: &str| dir.path().join(name);
    fs::create_dir(at("from")).unwrap();
    fs::create_dir(at("empty")).unwrap();
    let told = |from, to| {
        let renamed = here(|fs| fs.rename(at(from), at(to)));
        renamed.map_err(|err| text::os_error(&err))
    };
    assert_eq!(told("from", "empty"), Err("file exists".into()));
    assert_eq!(
        told("missing", "empty"),
        Err("no such file or directory".into())
    );
    assert_eq!(told("from", "new"), Ok(()));
    assert!(at("new").is_dir() && !at("from").exists());
}

#[test]
fn floats_are_spelled_as_gos() {
    for (bits, want) in go().floats {
        let value = f64::from_bits(u64::from_str_radix(&bits, 16).unwrap());
        assert_eq!(format!("{} {}", gojson::float(value), float(value)), want);
    }
}

/// A call for each folder would take more than this stack for 400 of them.
#[test]
fn a_walk_enters_more_folders_than_a_stack_has_room_for() {
    let root = tempfile::tempdir().unwrap();
    let deepest = root.path().join(["d"; 400].join("/"));
    fs::create_dir_all(&deepest).unwrap();
    let walked = root.path().to_str().unwrap().to_string();
    let walk = move || {
        let mut folders = 0;
        let Ok(()) = here(|fs| {
            filepath::walk_dir(fs, &walked, &mut |_, kind| {
                folders += usize::from(kind.is_ok());
                Ok::<_, std::convert::Infallible>(filepath::Walk::On)
            })
        });
        folders
    };
    let small = std::thread::Builder::new().stack_size(128 << 10);
    assert_eq!(small.spawn(walk).unwrap().join().unwrap(), 401);
    for folder in deepest.ancestors().take(400) {
        fs::remove_dir(folder).unwrap();
    }
}

/// A call for each folder would take more than this stack for 400 of them.
#[test]
fn a_folder_is_made_below_more_missing_ones_than_a_stack_has_room_for() {
    let root = tempfile::tempdir().unwrap();
    let deepest = root.path().join(["d"; 400].join("/"));
    let path = deepest.to_str().unwrap().to_string();
    let make = move || here(|fs| filepath::mkdir_all(fs, &path, 0o755)).is_ok();
    let small = std::thread::Builder::new().stack_size(128 << 10);
    assert!(small.spawn(make).unwrap().join().unwrap());
    for folder in deepest.ancestors().take(400) {
        fs::remove_dir(folder).unwrap();
    }
}

#[test]
fn a_message_without_a_field_or_with_null_in_its_place_has_the_zero_value() {
    let sent = r#"{"patterns":[null,"p"],"scope":null}"#;
    let read: attn_protocol::ApprovalRulesKeepMessage = serde_json::from_str(sent).unwrap();
    assert_eq!(
        serde_json::to_string(&read).unwrap(),
        r#"{"cmd":"approval_rules_keep","patterns":["","p"],"scope":"","session_id":"","tool":""}"#
    );
}
