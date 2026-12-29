#![allow(clippy::disallowed_methods, clippy::disallowed_types)]

use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::Path;

use attn_documents::bot::skills::{Found, files_hash, read_skill, write_skill};
use attn_rt::files::here;

const LIMIT: u64 = 1000;

const FLAT: &str = "---\nname: compare-a-flat\ndescription: When the user sends a flat\nlicense: MIT\nmetadata:\n  title: Compare a flat\n---\n\n1. Read the listing.\n";

fn put(folder: &Path, path: &str, content: &str) {
    let at = folder.join(path);
    fs::create_dir_all(at.parent().unwrap()).unwrap();
    fs::write(at, content).unwrap();
}

fn found(folder: &Path) -> Found {
    here(|fs| read_skill(fs, folder.to_str().unwrap(), LIMIT))
}

#[test]
fn a_folder_is_read_as_a_skill_or_says_why_not() {
    let unreadable = [
        (
            "compare-a-flat",
            "1. Read the listing.",
            "does not start with lines between",
        ),
        (
            "compare-a-flat",
            "---\nname: compare-a-flat\n1. Read",
            "does not start with lines between",
        ),
        (
            "compare-a-flat",
            "---\nname: compare-a-flat\n---\n1. Read",
            "has no description",
        ),
        (
            "compare-a-flat",
            "---\nname: other\ndescription: d\n---\n",
            "its folder is compare-a-flat",
        ),
        ("compare-a-flat", "---\nname: [a\n---\n", "cannot be read"),
        (
            "Compare a flat",
            FLAT,
            "lowercase letters, digits and single hyphens",
        ),
        (
            "compare--a-flat",
            FLAT,
            "lowercase letters, digits and single hyphens",
        ),
    ];
    for (name, text, why) in unreadable {
        let home = tempfile::tempdir().unwrap();
        let folder = home.path().join(name);
        put(&folder, "SKILL.md", text);
        match found(&folder) {
            Found::Unreadable(said) => assert!(said.contains(why), "{name}: {said}"),
            other => panic!("{name} with {text:?} is {other:?}"),
        }
    }

    let home = tempfile::tempdir().unwrap();
    let folder = home.path().join("compare-a-flat");
    assert_eq!(found(&folder), Found::Nothing);
    fs::create_dir(&folder).unwrap();
    assert_eq!(found(&folder), Found::Nothing);
    put(&folder, "scripts/check-fee.py", "print(1)");
    assert!(matches!(found(&folder), Found::Unreadable(why) if why.contains("no SKILL.md")));
    put(&folder, "SKILL.md", FLAT);
    put(&folder, ".DS_Store", "x");
    put(&folder, "SKILL.md~", "x");
    let Found::Skill(text, files) = found(&folder) else {
        panic!("the folder is a skill");
    };
    assert_eq!(text.title, "Compare a flat");
    assert_eq!(text.description, "When the user sends a flat");
    assert_eq!(text.steps, "1. Read the listing.");
    assert_eq!(
        files.keys().collect::<Vec<_>>(),
        ["SKILL.md", "scripts/check-fee.py"]
    );

    put(
        &folder,
        "SKILL.md",
        "---\nname: compare-a-flat\ndescription: d\n---\n",
    );
    assert!(matches!(found(&folder), Found::Skill(text, _) if text.title == "compare-a-flat"));

    put(&folder, "big", &"x".repeat(1001));
    assert!(
        matches!(found(&folder), Found::Unreadable(why) if why.contains("more than 1000 bytes"))
    );
    fs::remove_file(folder.join("big")).unwrap();
    symlink("/etc/hostname", folder.join("link")).unwrap();
    assert!(matches!(found(&folder), Found::Unreadable(why) if why.contains("link is a link")));
}

#[test]
fn a_skill_is_written_back_whole_and_leaves_what_is_not_part_of_it() {
    let home = tempfile::tempdir().unwrap();
    let folder = home.path().join("compare-a-flat");
    put(&folder, "SKILL.md", FLAT);
    put(&folder, "scripts/old/check-fee.py", "print(1)");
    let script = folder.join("scripts/old/check-fee.py");
    fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
    let Found::Skill(_, before) = found(&folder) else {
        panic!("the folder is a skill");
    };

    fs::remove_dir_all(folder.join("scripts")).unwrap();
    put(&folder, "SKILL.md", &FLAT.replace("Read", "Skip"));
    put(&folder, "notes/new/fees.md", "19 900 kr");
    put(&folder, ".cache", "x");
    let Found::Skill(_, after) = found(&folder) else {
        panic!("the folder is a skill");
    };
    assert_ne!(files_hash(&before), files_hash(&after));

    let at = folder.to_str().unwrap();
    here(|fs| write_skill(fs, at, &after, &before)).unwrap();
    let Found::Skill(_, restored) = found(&folder) else {
        panic!("the folder is a skill");
    };
    assert_eq!(files_hash(&restored), files_hash(&before));
    assert_eq!(restored, before);
    assert!(!folder.join("notes").exists());
    assert!(folder.join(".cache").exists());

    fs::remove_file(folder.join(".cache")).unwrap();
    here(|fs| write_skill(fs, at, &before, &Default::default())).unwrap();
    assert!(!folder.exists());
    assert!(home.path().exists());
}
