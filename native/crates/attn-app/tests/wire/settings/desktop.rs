use attn_protocol::{BrowseDirectoryResultMessage, DirectoryEntry, RecentLocationsResultMessage};
use attn_testkit::{Target, World, message};
use rune::{FileDialogKind, Key};

use super::{
    accepting, click, field, keeping, named, nav, open, press, rest, retype, tab_to, value, writes,
};

const EFFECTIVE: (&str, &str) = ("notebook.root.effective", "/Users/me/attn-notebook");

fn on_desktop(world: &mut World) {
    open(world);
    click(world, "settings.nav.desktop");
}

#[test]
fn a_cancelled_browse_saves_nothing_and_a_browsed_notebook_folder_the_daemon_refuses_shows_why_and_keeps_the_folder_in_use()
 {
    let refusal = "profile Side's Notebook folder /Users/me/attn-notebook/side is inside the default Notebook folder /Users/me/attn-notebook";
    let (daemon, _) = keeping(
        &[("notebook.root", "~/attn-notebook"), EFFECTIVE],
        move |key, _| (key == "notebook.root").then(|| refusal.to_owned()),
    );
    let mut world = World::start(daemon);
    on_desktop(&mut world);

    click(&mut world, "settings.browse.notebook.root");
    assert_eq!(
        world.file_dialog(),
        Some((FileDialogKind::Folder, "Select Notebook Folder".to_owned()))
    );
    world.answer_file_dialog(None);
    assert!(writes(&world).is_empty());
    assert_eq!(value(&world, &field("notebook.root")), "~/attn-notebook");

    click(&mut world, "settings.browse.notebook.root");
    world.answer_file_dialog(Some("/Users/me/attn-notebook/browsed"));

    assert_eq!(
        writes(&world),
        [(
            "notebook.root".to_owned(),
            "/Users/me/attn-notebook/browsed".to_owned()
        )]
    );
    assert_eq!(
        value(&world, &field("notebook.root")),
        "/Users/me/attn-notebook/browsed"
    );
    assert_eq!(
        named(&world, "settings.refusal.notebook.root").as_deref(),
        Some(refusal)
    );
    assert!(
        world
            .screen()
            .find(Target::key("settings.saved.notebook.root"))
            .is_none()
    );
    assert_eq!(
        named(&world, "settings.notebook.effective").as_deref(),
        Some("In use /Users/me/attn-notebook")
    );
    rest(&mut world);
}

#[test]
fn with_the_home_on_another_machine_browse_lists_the_homes_folders_and_saves_only_the_one_chosen() {
    let (daemon, _) = accepting(&[("projects_directory", "/home/me/old")]);
    let daemon = daemon.relaying_to("mac", "oma");
    daemon.on("get_recent_locations", |_| {
        message(RecentLocationsResultMessage {
            success: true,
            home_path: Some("/home/me".into()),
            ..RecentLocationsResultMessage::new()
        })
    });
    daemon.on("browse_directory", |r| {
        let directory = match r["input_path"].as_str().unwrap() {
            "~/" | "~" => "/home/me",
            other => other.trim_end_matches('/'),
        };
        message(BrowseDirectoryResultMessage {
            success: true,
            input_path: r["input_path"].as_str().unwrap().into(),
            home_path: Some("/home/me".into()),
            directory: directory.into(),
            entries: ["code", "projects"]
                .iter()
                .map(|name| DirectoryEntry {
                    name: (*name).into(),
                    path: format!("{directory}/{name}"),
                    is_dir: true,
                    is_repo: Some(false),
                })
                .collect(),
            ..BrowseDirectoryResultMessage::new()
        })
    });
    let mut world = World::start(daemon);
    on_desktop(&mut world);
    assert!(world.screen().to_string().contains("\"home on oma\""));

    click(&mut world, "settings.browse.projects_directory");
    assert!(
        world
            .screen()
            .find(Target::key("new-session.title"))
            .is_some()
    );
    world.gesture(|d| d.press("escape"));
    world.gesture(|d| d.press("escape"));
    assert!(
        world
            .screen()
            .find(Target::key("new-session.title"))
            .is_none()
    );
    assert!(writes(&world).is_empty());
    assert!(
        world
            .screen()
            .find(Target::key("settings.browse.projects_directory"))
            .is_some()
    );

    click(&mut world, "settings.browse.projects_directory");
    assert_eq!(world.file_dialog(), None);
    assert_eq!(
        named(&world, "new-session.title").as_deref(),
        Some("Select Projects Directory on oma")
    );
    let hosts: Vec<_> = world
        .daemon
        .sent_of("browse_directory")
        .iter()
        .map(|r| r["host"].clone())
        .collect();
    assert!(
        !hosts.is_empty() && hosts.iter().all(serde_json::Value::is_null),
        "{hosts:?}"
    );
    for _ in 0..3 {
        world.gesture(|d| d.press("down"));
    }
    world.gesture(|d| d.press("enter"));

    assert_eq!(
        writes(&world),
        [(
            "projects_directory".to_owned(),
            "/home/me/projects".to_owned()
        )]
    );
    assert!(
        world
            .screen()
            .find(Target::key("new-session.title"))
            .is_none()
    );
    assert_eq!(
        value(&world, &field("projects_directory")),
        "/home/me/projects"
    );
    rest(&mut world);
}

#[test]
fn with_the_home_on_another_machine_the_editor_is_this_machines_and_saves_on_its_own_daemon() {
    let (daemon, _) = accepting(&[("editor_executable", "home-editor")]);
    let daemon = daemon.relaying_to("mac", "oma");
    let mine: super::Settings = std::sync::Arc::new(std::sync::Mutex::new(
        [("editor_executable".to_owned(), "zed".to_owned())].into(),
    ));
    let machine =
        attn_testkit::Daemon::of_this_machine(&daemon).state(attn_protocol::InitialStateMessage {
            protocol_version: Some(attn_protocol::PROTOCOL_VERSION.into()),
            daemon_instance_id: Some("mac-daemon".into()),
            settings: Some(mine.lock().unwrap().clone()),
            ..attn_protocol::InitialStateMessage::new()
        });
    let kept = mine.clone();
    machine.on("set_setting", move |r| {
        super::write(&kept, &|_: &str, _: &str| None, r)
    });
    let mut world = World::start_relaying(daemon, machine, attn_testkit::VIEWPORT);
    on_desktop(&mut world);
    let editor = field("editor_executable");
    assert_eq!(value(&world, &editor), "zed");

    retype(&mut world, &editor, "zed --wait");
    press(&mut world, Key::Enter);

    assert_eq!(writes(&world), []);
    assert_eq!(
        mine.lock()
            .unwrap()
            .get("editor_executable")
            .map(String::as_str),
        Some("zed --wait")
    );
    assert!(
        world
            .screen()
            .find(Target::key("settings.saved.editor_executable"))
            .is_some()
    );

    let in_terminal = Target::key("settings.switch.editor_in_terminal_enabled");
    world.gesture(|app| app.click(in_terminal.clone()));
    assert_eq!(writes(&world), []);
    assert_eq!(
        mine.lock()
            .unwrap()
            .get("editor_in_terminal_enabled")
            .map(String::as_str),
        Some("true")
    );
    world.gesture(|app| app.click(in_terminal.clone()));
    assert_eq!(
        mine.lock()
            .unwrap()
            .get("editor_in_terminal_enabled")
            .map(String::as_str),
        Some("false")
    );
    rest(&mut world);
}

#[test]
fn with_the_home_on_another_machine_the_folder_chooser_asks_only_the_home_even_for_a_folder_it_lacks()
 {
    let (daemon, _) = accepting(&[("projects_directory", "/home/me/old")]);
    let daemon = daemon.relaying_to("mac", "oma");
    daemon.on("get_recent_locations", |_| {
        message(RecentLocationsResultMessage {
            success: true,
            home_path: Some("/home/me".into()),
            ..RecentLocationsResultMessage::new()
        })
    });
    daemon.on("browse_directory", |r| {
        let input = r["input_path"].as_str().unwrap();
        let found = input.starts_with('~');
        message(BrowseDirectoryResultMessage {
            success: found,
            error: (!found).then(|| "no such directory".into()),
            input_path: input.into(),
            home_path: Some("/home/me".into()),
            directory: if found {
                "/home/me".into()
            } else {
                input.trim_end_matches('/').into()
            },
            ..BrowseDirectoryResultMessage::new()
        })
    });
    daemon.on("inspect_path", |r| {
        let path = r["path"].as_str().unwrap();
        message(attn_protocol::InspectPathResultMessage {
            success: true,
            inspection: Some(attn_protocol::PathInspection {
                input_path: path.into(),
                resolved_path: path.into(),
                home_path: Some("/home/me".into()),
                exists: false,
                is_directory: false,
                repo_root: None,
            }),
            ..attn_protocol::InspectPathResultMessage::new()
        })
    });
    let mut world = World::start(daemon);
    world.daemon.emit(attn_protocol::OutpostsUpdatedMessage {
        outposts: vec![attn_protocol::OutpostInfo {
            id: "box".into(),
            name: "box".into(),
            destination: "box:2200".into(),
            state: "connected".into(),
            reach: "reachable".into(),
            state_since: "2026-05-16T16:00:00Z".into(),
            ..attn_protocol::OutpostInfo::default()
        }],
        ..attn_protocol::OutpostsUpdatedMessage::new()
    });
    world.settle();
    on_desktop(&mut world);

    click(&mut world, "settings.browse.projects_directory");
    retype(&mut world, "new-session.path.field", "/srv/absent/");
    world.settle();
    assert!(
        world
            .daemon
            .sent_of("inspect_path")
            .iter()
            .any(|r| r["path"] == "/srv/absent" && r["host"].is_null())
    );

    let elsewhere: Vec<_> = [
        "browse_directory",
        "inspect_path",
        "agent_catalog",
        "get_recent_locations",
    ]
    .into_iter()
    .flat_map(|cmd| world.daemon.sent_of(cmd))
    .filter(|r| !r["host"].is_null())
    .map(|r| (r["cmd"].clone(), r["host"].clone()))
    .collect();
    assert_eq!(
        elsewhere,
        Vec::<(serde_json::Value, serde_json::Value)>::new()
    );
    assert!(
        world
            .daemon
            .sent_of("browse_directory")
            .iter()
            .any(|r| r["input_path"] == "/srv/absent/")
    );
    rest(&mut world);
}

fn agent_edit_choice(world: &World, name: &str) -> bool {
    world
        .screen()
        .descendants(Target::key("settings.choice.notebook.agent_edits"))
        .into_iter()
        .find(|n| n.role == "radio-button" && n.name.as_deref() == Some(name))
        .unwrap_or_else(|| panic!("no {name} agent edit choice"))
        .is("checked")
}

#[test]
fn the_agent_edit_choice_starts_on_suggest_on_my_text_and_saves_each_pick() {
    let (daemon, _) = accepting(&[EFFECTIVE]);
    let mut world = World::start(daemon);
    world.resize((960.0, 1400.0));
    on_desktop(&mut world);
    assert!(agent_edit_choice(&world, "Suggest on my text"));

    for (name, value) in [("Apply all", "apply_all"), ("Suggest all", "suggest_all")] {
        world
            .automate(
                "press",
                serde_json::json!({"target": {"role": "radio-button", "name": name}}),
            )
            .unwrap_or_else(|why| panic!("press {name}: {why}"));
        world.settle();
        assert!(agent_edit_choice(&world, name), "{value}");
    }
    assert_eq!(
        writes(&world),
        [
            ("notebook.agent_edits".to_owned(), "apply_all".to_owned()),
            ("notebook.agent_edits".to_owned(), "suggest_all".to_owned()),
        ]
    );
    rest(&mut world);
}

#[test]
fn keyboard_tab_and_search_reach_every_files_and_locations_control() {
    let (daemon, _) = accepting(&[
        ("projects_directory", "~/projects"),
        ("worktree_cleanup_idle_days", "7"),
        EFFECTIVE,
    ]);
    let mut world = World::start(daemon);
    open(&mut world);

    for query in [
        "files and locations",
        "projects directory",
        "editor",
        "notebook",
        "worktree cleanup",
        "worktree sweep",
        "idle days",
        "sent files",
        "agent edits",
    ] {
        retype(&mut world, "settings.search.field", query);
        assert!(
            nav(&world)
                .iter()
                .any(|name| name.starts_with("Files and locations")),
            "search {query:?} finds Files and locations: {:?}",
            nav(&world)
        );
    }
    click(&mut world, "settings.nav.desktop");
    world.settle();
    assert_eq!(
        named(&world, "settings.block.worktree-sweep.heading").as_deref(),
        Some("Worktree cleanup")
    );
    assert_eq!(
        named(&world, "settings.switch.worktree_sweep_dirty_enabled").as_deref(),
        Some("Remove worktrees with unfinished changes")
    );

    world.gesture(|app| app.runtime.set_full_keyboard_access(true));
    for key in [
        &field("projects_directory"),
        "settings.browse.projects_directory",
        &field("editor_executable"),
        "settings.switch.editor_in_terminal_enabled",
        "settings.switch.open_sent_files_enabled",
        &field("notebook.root"),
        "settings.browse.notebook.root",
        "settings.switch.worktree_sweep_enabled",
        &field("worktree_cleanup_idle_days"),
        "settings.switch.worktree_sweep_dirty_enabled",
    ] {
        tab_to(&mut world, key);
    }

    tab_to(&mut world, "settings.switch.worktree_sweep_dirty_enabled");
    press(&mut world, Key::Text(" ".into()));
    assert_eq!(
        writes(&world).last(),
        Some(&("worktree_sweep_dirty_enabled".to_owned(), "true".to_owned()))
    );

    retype(&mut world, &field("worktree_cleanup_idle_days"), "14");
    press(&mut world, Key::Enter);
    assert_eq!(
        writes(&world).last(),
        Some(&("worktree_cleanup_idle_days".to_owned(), "14".to_owned()))
    );
    rest(&mut world);
}
