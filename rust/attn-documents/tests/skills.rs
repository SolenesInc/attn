#![expect(
    clippy::disallowed_methods,
    reason = "test code exercises runtime and filesystem primitives directly"
)]
#![expect(clippy::unwrap_used, reason = "integration test helpers")]

use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::Path;

use attn_documents::bot::skills::{
    Found, SkillText, edited_skill_text, kept_files, new_skill_text, parse_skill, read_skill,
    skill_name, write_skill,
};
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
            Found::Unreadable(said, _) => assert!(said.contains(why), "{name}: {said}"),
            other => panic!("{name} with {text:?} is {other:?}"),
        }
    }

    let home = tempfile::tempdir().unwrap();
    let folder = home.path().join("compare-a-flat");
    assert_eq!(found(&folder), Found::Nothing);
    fs::create_dir(&folder).unwrap();
    assert_eq!(found(&folder), Found::Nothing);
    put(&folder, "scripts/check-fee.py", "print(1)");
    assert!(
        matches!(found(&folder), Found::Unreadable(why, files) if why.contains("no SKILL.md") && files.len() == 1)
    );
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
        matches!(found(&folder), Found::Unreadable(why, _) if why.contains("more than 1000 bytes"))
    );
    fs::remove_file(folder.join("big")).unwrap();
    symlink("/etc/hostname", folder.join("link")).unwrap();
    assert!(matches!(found(&folder), Found::Unreadable(why, _) if why.contains("link is a link")));
}

#[test]
fn a_skill_is_read_whatever_name_it_gives_and_with_a_colon_in_its_text() {
    let top = "name: flats\ndescription: When the user says: compare a flat\nlicense: \"MIT: yes\"\nmetadata:\n  title: Flats: compare";
    let text = format!("---\n{top}\n---\n\n1. Read the listing.\n");
    let says = parse_skill("compare-a-flat", &text).unwrap();
    assert_eq!(says.description, "When the user says: compare a flat");
    assert_eq!(says.title, "Flats: compare");

    let new = SkillText {
        steps: "1. Skip the listing.".into(),
        ..says
    };
    let edited = edited_skill_text("compare-a-flat", &text, &new).unwrap();
    assert_eq!(parse_skill("compare-a-flat", &edited).unwrap(), new);
    assert!(edited.contains("license: \"MIT: yes\""), "{edited}");
}

#[test]
fn a_change_of_what_a_skill_says_keeps_the_other_lines_at_its_top() {
    let name = "compare-a-flat";
    let says = SkillText {
        title: "Compare: a \"flat\"".into(),
        description: "When the user sends a flat, or # a house".into(),
        steps: "1. Skip the listing.".into(),
    };
    let tops = [
        "name: compare-a-flat\ndescription: >\n  When the user\n\n  sends a flat\nlicense: MIT\nmetadata:\n  title: Old\n  author: Ada",
        "metadata:\n    author: Ada\n# of the user\nlicense: MIT\nname: compare-a-flat\ndescription: old",
        "metadata:\n  author: Ada\n  title: |\n    Old\nname: compare-a-flat\ndescription: old\nlicense: MIT",
    ];
    for top in tops {
        let edited =
            edited_skill_text(name, &format!("---\n{top}\n---\nOld steps"), &says).unwrap();
        assert_eq!(parse_skill(name, &edited).unwrap(), says, "{edited}");
        assert!(
            edited.contains("license: MIT") && edited.contains("author: Ada"),
            "{edited}"
        );
        assert_eq!(edited_skill_text(name, &edited, &says).unwrap(), edited);
    }
    let made = new_skill_text(name, &says).unwrap();
    assert_eq!(parse_skill(name, &made).unwrap(), says);

    let inline = "---\nname: compare-a-flat\ndescription: d\nmetadata: {author: Ada}\n---\n";
    assert!(edited_skill_text(name, inline, &says).is_err());
}

#[test]
fn a_new_skill_gets_a_folder_name_from_its_title() {
    let taken = ["compare-a-flat".to_owned(), "compare-a-flat-2".to_owned()];
    let long = "word ".repeat(30);
    let cases = [
        ("Compare a flat", "compare-a-flat-3"),
        ("Brev till hyresvärden!", "brev-till-hyresvarden"),
        ("比較", "skill"),
        (
            &long,
            "word-word-word-word-word-word-word-word-word-word-word-word",
        ),
    ];
    for (title, name) in cases {
        assert_eq!(skill_name(title, &taken), name);
    }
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
    assert_ne!(kept_files(&before), kept_files(&after));

    let at = folder.to_str().unwrap();
    here(|fs| write_skill(fs, at, &after, &before)).unwrap();
    let Found::Skill(_, restored) = found(&folder) else {
        panic!("the folder is a skill");
    };
    assert_eq!(restored, before);
    assert!(!folder.join("notes").exists());
    assert!(folder.join(".cache").exists());

    fs::remove_file(folder.join(".cache")).unwrap();
    here(|fs| write_skill(fs, at, &before, &Default::default())).unwrap();
    assert!(!folder.exists());
    assert!(home.path().exists());
}
