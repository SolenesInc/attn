//! Which folder is trusted, on real repositories.
#![expect(
    clippy::disallowed_methods,
    reason = "test code exercises runtime and filesystem primitives directly"
)]
#![expect(clippy::unwrap_used, reason = "integration test helpers")]

use std::path::Path;

use attn_git::foldertrust::{Worked, trusts};
use attn_git::git::parse_remote;
use serde::Deserialize;

const CASES: &str = include_str!("../../../internal/foldertrust/testdata/cases.json");

#[derive(Deserialize)]
struct Case {
    name: String,
    folder: String,
    worked: Vec<String>,
    trusted: bool,
}

const ORIGINS: [(&str, &str); 4] = [
    ("shop", "https://github.com/acme/shop.git"),
    ("shop-review", "git@github.com:Acme/Shop.git"),
    ("team-shop", "https://gitlab.example/a/team/shop.git"),
    ("other-shop", "https://gitlab.example/b/team/shop.git"),
];

fn git(folder: &Path, args: &[&str]) {
    let mut command = std::process::Command::new("git");
    command.args(["-c", "user.name=Test", "-c", "user.email=test@example.com"]);
    command.args(["-c", "commit.gpgsign=false"]);
    let ran = command.args(args).current_dir(folder).output().unwrap();
    assert!(ran.status.success(), "git {args:?}: {ran:?}");
}

#[tokio::test]
async fn a_folder_is_trusted_under_a_trusted_root_or_where_an_agent_of_the_profile_worked() {
    let made = tempfile::tempdir().unwrap();
    let root = made.path().canonicalize().unwrap();
    let origins = ORIGINS.map(|(name, _)| name);
    for name in origins.iter().chain(&["warehouse", "projects/garden"]) {
        let folder = root.join(name);
        std::fs::create_dir_all(&folder).unwrap();
        git(&folder, &["init", "-b", "main"]);
        git(&folder, &["commit", "--allow-empty", "-m", "start"]);
    }
    let nightly = root.join("shop--nightly");
    let nightly = nightly.to_str().unwrap();
    git(
        &root.join("shop"),
        &["worktree", "add", "-b", "nightly", nightly],
    );
    for name in [
        "shop/pkg1",
        "shop/pkg2",
        "notes/drafts",
        "projects/scratch",
        "projects-old/scratch",
        "notebook/crew/keel",
        "downloads/.git",
        "downloads/invoices",
        "downloads/photos",
    ] {
        std::fs::create_dir_all(root.join(name)).unwrap();
    }
    let path = |name: &str| root.join(name).to_str().unwrap().to_string();
    let origin_of = |folder: &str| {
        let mut known = ORIGINS.iter();
        let known = known.find(|(name, _)| path(name) == folder);
        known
            .and_then(|(_, remote)| parse_remote(remote))
            .map(|id| id.to_string())
            .unwrap_or_default()
    };
    let cases: Vec<Case> = serde_json::from_str(CASES).unwrap();
    for case in cases {
        let directories: Vec<String> = case.worked.iter().map(|name| path(name)).collect();
        let origins = directories.iter().map(|folder| origin_of(folder));
        let worked = Worked {
            origins: origins.filter(|origin| !origin.is_empty()).collect(),
            directories,
        };
        let roots = vec![path("projects"), path("notebook")];
        let folder = path(&case.folder);
        let trusted = trusts(&folder, roots, &worked, async |repository| {
            origin_of(&repository)
        });
        assert_eq!(trusted.await, case.trusted, "{}", case.name);
    }
}
