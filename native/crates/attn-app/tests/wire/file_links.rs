use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use attn_protocol::{
    AskReference, DesktopTileContentMessage, FileBringProgressMessage, InitialStateMessage,
    OutpostInfo, Session, SettingsUpdatedMessage,
};
use attn_testkit::tree::{pane, row};
use attn_testkit::{Daemon, Target, World, message};
use rune::{Mods, PhysicalInput};
use serde_json::{Value, json};

use super::terminal_links::edited;

const FILES: [&str; 4] = ["held.txt", "gone.pdf", "away.log", "odd.xyz"];

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Shown {
    Ask,
    Chat,
    Document,
    Seed,
    Terminal,
}

/// The app showing a link to `/far/<file>` for each of `files`, from the outpost box wherever
/// `shown` can be on one: an ask and a seed are the home's.
pub(super) fn linking(shown: Shown, files: &[&str]) -> World {
    let links: Vec<String> = (files.iter())
        .map(|file| format!("[{file}](/far/{file})"))
        .collect();
    let links = links.join("\n\n");
    match shown {
        Shown::Ask => {
            let mut asked =
                super::asks::ask("a-1", "api", "Files", 5, vec![super::asks::prose(&links)]);
            asked.base_dir = "/far".into();
            let state = super::queue::one_desktop(vec![super::asks::api_working()]);
            let mut world = super::asks::start_on(state, vec![asked], &[]);
            super::asks::open_sheet(&mut world);
            world
        }
        Shown::Chat => chat_saying(Daemon::scripted(), &links),
        Shown::Document => {
            let document = super::markdown::document_tile("m", "/far/notes.md");
            let mut world = super::markdown::start_with_state(
                row(vec![pane("a"), document]),
                InitialStateMessage {
                    outposts: Some(vec![outpost()]),
                    ..InitialStateMessage::new()
                },
            );
            world.daemon.emit(DesktopTileContentMessage {
                host: Some("box".into()),
                path: "/far/notes.md".into(),
                ..super::markdown::content(&links)
            });
            world.settle();
            world
        }
        Shown::Seed => super::garden::linking(links.replace("](/far/", "](file:///far/")),
        Shown::Terminal => {
            let mut world = World::start(super::terminal_links::in_directory("/far", Some("box")));
            world.open_desktop();
            let lines = format!("{}\r\n", files.join("\r\n"));
            super::terminal::output(&world, 1, lines.as_bytes());
            world.settle();
            world
        }
    }
}

fn chat_saying(daemon: Daemon, words: &str) -> World {
    let session = Session {
        host: Some("box".into()),
        ..super::chat_tile::chat_session(None)
    };
    let on_box = |state| InitialStateMessage {
        outposts: Some(vec![outpost()]),
        ..state
    };
    let mut world = super::chat_tile::start_with(daemon, session, on_box);
    world.open_desktop();
    let rows = json!([{"_tag": "assistant", "id": "a1", "entry": 1, "text": words}]);
    let said = super::chat_tile::timeline(rows, super::chat_tile::idle());
    super::chat_tile::emit(&mut world, 1, true, said);
    world
}

pub(super) fn outpost() -> OutpostInfo {
    OutpostInfo {
        id: "box".into(),
        name: "box".into(),
        state: attn_protocol::OutpostState::Connected,
        reach: attn_protocol::OutpostReach::Reachable,
        ..OutpostInfo::default()
    }
}

pub(super) fn follow(world: &mut World, shown: Shown, file: &str, line: usize) {
    if shown != Shown::Terminal {
        world.gesture(|app| app.click(Target::role("link").name(file)));
        return world.settle();
    }
    let held = Mods {
        logo: crate::wire::mac(),
        cmd: true,
        ctrl: !crate::wire::mac(),
        ..Mods::default()
    };
    world.gesture(|app| app.runtime.physical_input(PhysicalInput::Modifiers(held)));
    let at = super::terminal::cell(world, 1, line as u16);
    world.gesture(|app| {
        app.runtime.pointer_down(at.0, at.1);
        app.runtime.pointer_up(at.0, at.1);
    });
    let released = PhysicalInput::Modifiers(Mods::default());
    world.gesture(|app| app.runtime.physical_input(released));
    world.settle();
}

pub(super) fn notice(world: &World) -> Option<String> {
    world.screen().find(Target::key("notice.text"))?.name
}

#[test]
fn a_file_that_cannot_open_says_why_wherever_its_link_is_shown() {
    for shown in [
        Shown::Ask,
        Shown::Chat,
        Shown::Document,
        Shown::Seed,
        Shown::Terminal,
    ] {
        let mut world = linking(shown, &FILES);
        world.daemon.on_file_open(|at| {
            let path = at["path"]["path"].as_str().unwrap_or_default();
            match path.rsplit('/').next() {
                Some("held.txt") => Err("it is in attn's own data folder".into()),
                Some("gone.pdf") => Err("no such file or directory".into()),
                Some("away.log") => Err("box is unreachable".into()),
                _ => Ok(Vec::new()),
            }
        });
        for (line, (file, why)) in (FILES.into_iter())
            .zip([
                "it is in attn's own data folder",
                "no such file or directory",
                "box is unreachable",
                "attn knows no app for odd.xyz, so it is shown in its folder",
            ])
            .enumerate()
        {
            follow(&mut world, shown, file, line);
            let said = notice(&world).unwrap_or_default();
            assert!(said.contains(why), "{shown:?} {file}: {said:?}");
            assert!(said.contains(file), "{shown:?} names {file}: {said:?}");
            assert!(world.opened_links().is_empty(), "{shown:?} {file}");
        }
        let revealed = world.revealed_paths();
        assert_eq!(revealed.len(), 1, "{shown:?}: {revealed:?}");
        assert!(revealed[0].ends_with("/odd.xyz"), "{shown:?}: {revealed:?}");
    }
}

#[test]
fn a_video_on_an_outpost_says_how_much_of_it_came_until_it_opens_in_the_systems_app() {
    for shown in [Shown::Chat, Shown::Document, Shown::Terminal] {
        let mut world = linking(shown, &["clip.mp4"]);
        world.daemon.on("file_bring", |_| Vec::<Value>::new());
        follow(&mut world, shown, "clip.mp4", 0);
        assert_eq!(
            notice(&world).as_deref(),
            Some("Bringing clip.mp4 from box…"),
            "{shown:?}"
        );

        let asked = world.daemon.sent_of("file_bring").remove(0);
        assert_eq!(
            asked["address"],
            json!({"path": {"path": "/far/clip.mp4", "host": "box"}})
        );
        world.daemon.emit(FileBringProgressMessage {
            request_id: asked["request_id"].as_str().unwrap().into(),
            bytes: 42,
            total: 100,
            ..FileBringProgressMessage::new()
        });
        world.settle();
        assert_eq!(
            notice(&world).as_deref(),
            Some("Bringing clip.mp4 from box: 42%"),
            "{shown:?}"
        );

        world.daemon.reply_to(
            &asked,
            json!({"event": "file_bring_result", "success": true, "path": "/brought/clip.mp4"}),
        );
        world.settle();
        assert_eq!(
            world.opened_links(),
            ["file:///brought/clip.mp4"],
            "{shown:?}"
        );
        assert_eq!(notice(&world), None, "{shown:?}");
    }
}

#[test]
fn text_the_editor_tile_cannot_read_opens_in_the_systems_app_and_what_could_run_shows_in_its_folder()
 {
    for shown in [Shown::Chat, Shown::Document, Shown::Terminal] {
        let mut world = linking(
            shown,
            &["large.log", "latin1.yml", "packed.py", "report.html"],
        );
        world.daemon.on_file_open(|at| {
            let path = at["path"]["path"].as_str().unwrap_or_default();
            Ok(match path.rsplit('/').next() {
                Some("large.log") => vec![b'a'; (2 << 20) + 1],
                Some("latin1.yml") => b"name: caf\xe9".to_vec(),
                _ => b"\0packed".to_vec(),
            })
        });
        follow(&mut world, shown, "large.log", 0);
        follow(&mut world, shown, "latin1.yml", 1);
        follow(&mut world, shown, "packed.py", 2);
        follow(&mut world, shown, "report.html", 3);
        assert_eq!(
            notice(&world).as_deref(),
            Some("report.html could run if opened, so it is shown in its folder"),
            "{shown:?}"
        );
        assert_eq!(
            world.opened_links(),
            ["file:///brought/large.log", "file:///brought/latin1.yml"],
            "{shown:?}"
        );
        assert_eq!(
            world.revealed_paths(),
            ["/brought/packed.py", "/brought/report.html"],
            "{shown:?} runs nothing"
        );
        assert_eq!(edited(&world), Vec::<Value>::new(), "{shown:?}");
    }
}

#[test]
fn text_on_an_outpost_opens_in_the_editor_where_it_is_wherever_its_link_is_shown() {
    for shown in [Shown::Chat, Shown::Document, Shown::Terminal] {
        let mut world = linking(shown, &["main.go", ".golangci.yml"]);
        world
            .daemon
            .on_file_open(|_| Ok(b"package main\n".to_vec()));
        follow(&mut world, shown, "main.go", 0);
        follow(&mut world, shown, ".golangci.yml", 1);
        assert_eq!(
            edited(&world),
            [
                json!({"host": "box", "root": "/far", "path": "main.go"}),
                json!({"host": "box", "root": "/far", "path": ".golangci.yml"}),
            ],
            "{shown:?}"
        );
        assert!(
            world.daemon.sent_of("file_bring").is_empty(),
            "{shown:?} copies nothing to the home"
        );
    }
}

fn dock_tiles(world: &World) {
    world.daemon.on("desktop_dock_tile", |asked| {
        let tile = json!({"type": "tile", "tile_id": asked["tile_id"], "tile_kind": "notebook", "tile_params": asked["tile_params"]});
        let mut arranged = super::chat_tile::arranged(row(vec![pane("c"), tile]), 2);
        arranged.desktops[0].active_pane_id = asked["tile_id"].as_str().unwrap().into();
        vec![
            message(arranged),
            json!({"event": "profile_action_result", "request_id": asked["request_id"], "success": true}),
        ]
    });
}

#[test]
fn a_link_to_text_opens_the_file_it_leads_to_by_that_files_own_name() {
    let leading = |world: &World, host: Option<&'static str>, to: &'static str| {
        world.daemon.on("file_open", move |asked| {
            let path = asked["address"]["path"]["path"].as_str().unwrap();
            json!({
                "event": "file_open_result", "success": true,
                "file": {
                    "ticket": "ticket-0", "name": path.rsplit('/').next(), "media_type": "text/plain",
                    "version": "1", "bytes": 13, "text": true,
                    "place": {"path": path, "host": host}, "leads_to": to,
                },
            })
        });
    };

    let mut world = linking(Shown::Chat, &["current.go"]);
    leading(&world, Some("box"), "/far/releases/7.go");
    follow(&mut world, Shown::Chat, "current.go", 0);
    assert_eq!(
        edited(&world),
        [json!({"host": "box", "root": "/far/releases", "path": "7.go"})]
    );

    let mut world = linking(Shown::Seed, &[".golangci.yml", "shown.yml"]);
    leading(&world, None, "/far/golangci.yml");
    follow(&mut world, Shown::Seed, ".golangci.yml", 0);
    let opened = [json!({"root": "/far", "path": "golangci.yml"})];
    assert_eq!(edited(&world), opened);
    leading(&world, None, "/far/.hidden.yml");
    follow(&mut world, Shown::Seed, "shown.yml", 1);
    assert_eq!(
        edited(&world),
        opened,
        "the home's editor tile reads no file whose own name starts with a dot"
    );
}

const MAIN_GO: &str = "package main\n\nfunc main() {}\n";

#[test]
fn an_outposts_code_opens_at_the_links_line_saves_there_and_an_agents_change_stops_the_save() {
    let mut world = linking(Shown::Chat, &["main.go:3"]);
    world
        .daemon
        .on_file_open(|_| Ok(MAIN_GO.as_bytes().to_vec()));
    let changed = Arc::new(AtomicBool::new(false));
    let agent_changed = changed.clone();
    world.daemon.on("tile_document_write", move |_| {
        if agent_changed.load(Ordering::Relaxed) {
            json!({"event": "tile_document_write_result", "success": true, "conflict": true, "current_hash": "h-agent"})
        } else {
            json!({"event": "tile_document_write_result", "success": true, "hash": "h-2"})
        }
    });
    dock_tiles(&world);
    follow(&mut world, Shown::Chat, "main.go:3", 0);

    let docked = world.daemon.sent_of("desktop_dock_tile").remove(0);
    let tile = docked["tile_id"].as_str().unwrap().to_owned();
    let told = |content: &str, hash: &str| DesktopTileContentMessage {
        desktop_id: "work/desktop_1".into(),
        tile_id: tile.clone(),
        tile_kind: "notebook".into(),
        host: Some("box".into()),
        path: "/far/main.go".into(),
        content: content.into(),
        hash: Some(hash.into()),
        ..DesktopTileContentMessage::new()
    };
    world.daemon.emit(told(MAIN_GO, "h-1"));
    world.advance(Duration::from_secs(1));
    let place = Target::key(format!("notebook.tile.{tile}.place"));
    assert_eq!(
        world.screen().find(place).and_then(|said| said.name),
        Some("box:/far".into()),
        "the header names the machine and the folder:\n{}",
        world.screen()
    );

    world.gesture(|app| app.type_text("// mine\n"));
    world.advance(Duration::from_secs(2));
    let mine = "package main\n\n// mine\nfunc main() {}\n";
    let saved = world.daemon.sent_of("tile_document_write");
    assert_eq!(saved.len(), 1, "one save:\n{}", world.screen());
    assert_eq!(
        (
            &saved[0]["host"],
            &saved[0]["path"],
            &saved[0]["profile_id"]
        ),
        (&json!("box"), &json!("/far/main.go"), &json!("work"))
    );
    assert_eq!(
        (&saved[0]["content"], &saved[0]["base_hash"]),
        (&json!(mine), &json!("h-1")),
        "what is typed lands at the start of line 3"
    );

    changed.store(true, Ordering::Relaxed);
    world.gesture(|app| app.type_text("// more\n"));
    world
        .daemon
        .emit(told("package main // the agent's\n", "h-agent"));
    world.advance(Duration::from_secs(2));
    let stopped = world.daemon.sent_of("tile_document_write");
    assert_eq!(stopped.len(), 2, "nothing saves over the agent's change");
    assert_eq!(stopped[1]["base_hash"], "h-2");
    let conflict = Target::key(format!("notebook.tile.{tile}.document.conflict"));
    assert!(
        world.screen().find(conflict).is_some(),
        "the tile says the file changed:\n{}",
        world.screen()
    );
    world.advance(Duration::from_secs(7));
    assert_eq!(world.daemon.sent_of("tile_document_write").len(), 2);
    assert!(world.runtime_is_at_rest());
}

#[test]
fn a_picture_in_a_message_of_an_agent_on_an_outpost_draws_from_that_outpost() {
    let mut world = linking(Shown::Chat, &[]);
    world
        .daemon
        .on_file_open(|_| Ok(super::chat_pictures::png(4, 3)));
    let text = "Here it is:\n\n![shot](/far/shot.png)";
    let rows = json!([{"_tag": "assistant", "id": "a2", "entry": 2, "text": text}]);
    let said = super::chat_tile::timeline(rows, super::chat_tile::idle());
    super::chat_tile::emit(&mut world, 1, true, said);
    world.settle();

    assert_eq!(
        world.daemon.sent_of("file_open")[0]["address"],
        json!({"path": {"path": "/far/shot.png", "host": "box"}})
    );
    world.gesture(|app| app.click(Target::role("image").name("shot")));
    assert!(
        world
            .screen()
            .find(Target::key("image-preview.picture"))
            .is_some(),
        "a press shows it larger:\n{}",
        world.screen()
    );
}

#[test]
fn a_link_in_a_document_beside_an_ask_opens_as_another_tab_of_that_ask() {
    let mut world = linking(Shown::Ask, &["notes.md"]);
    world.daemon.on("tile_document_read", |asked| {
        let content = match asked["path"].as_str() {
            Some("/far/notes.md") => "Read [the rest](more/rest.md).\n",
            _ => "# The rest\n",
        };
        json!({"event": "tile_document_read_result", "request_id": asked["request_id"], "success": true, "content": content})
    });
    follow(&mut world, Shown::Ask, "notes.md", 0);
    follow(&mut world, Shown::Ask, "the rest", 0);
    let tab = |i: usize| {
        world
            .screen()
            .find(Target::key(format!("asks.panel.tab.{i}")))
    };
    assert_eq!(tab(1).and_then(|tab| tab.name).as_deref(), Some("rest.md"));
    assert!(world.screen().find(Target::key("asks.ask")).is_some());
    let read = world.daemon.sent_of("tile_document_read");
    assert_eq!(read.last().unwrap()["path"], "/far/more/rest.md");
    assert!(world.daemon.sent_of("open_markdown").is_empty());
}

#[test]
fn a_link_in_a_document_open_beside_two_asks_opens_beside_the_ask_on_screen() {
    let asked = |id: &str| {
        let words = vec![super::asks::prose("[notes.md](/far/notes.md)")];
        let mut asked = super::asks::ask(id, "api", id, 5, words);
        asked.base_dir = "/far".into();
        asked
    };
    let state = super::queue::one_desktop(vec![super::asks::api_working()]);
    let mut world = super::asks::start_on(state, vec![asked("a-1"), asked("a-2")], &[]);
    world.daemon.on("tile_document_read", |asked| {
        json!({"event": "tile_document_read_result", "request_id": asked["request_id"], "success": true, "content": "Read [the rest](more/rest.md).\n"})
    });
    super::asks::open_sheet(&mut world);
    for ask in ["a-1", "a-2"] {
        super::asks::click(&mut world, &format!("asks.row.{ask}"));
        follow(&mut world, Shown::Ask, "notes.md", 0);
    }
    super::asks::click(&mut world, "asks.row.a-1");
    follow(&mut world, Shown::Ask, "the rest", 0);
    assert!(super::asks::has(&world, "asks.panel.tab.1"));
    assert_eq!(super::asks::name(&world, "asks.panel.tab.1"), "rest.md");
}

#[test]
fn a_file_that_arrives_late_is_a_tab_of_the_ask_it_was_pressed_in_and_of_no_ask_once_that_closed() {
    let asks = || {
        let words = vec![super::asks::prose(
            "[plan.md](/far/plan.md) and [notes.md](/far/notes.md)",
        )];
        let mut asked = super::asks::ask("a-1", "api", "First", 5, words);
        asked.base_dir = "/far".into();
        let other = vec![super::asks::question("q1", "text", "Ready?", &[])];
        vec![asked, super::asks::ask("a-2", "api", "Second", 4, other)]
    };
    let state = super::queue::one_desktop(vec![super::asks::api_working()]);
    let mut world = super::asks::start_on(state, asks(), &[]);
    super::asks::reads_documents(&world);
    world.daemon.on("file_open", |_| Vec::<Value>::new());
    super::asks::open_sheet(&mut world);
    let arrives = |world: &mut World, at: usize| {
        let asked = world.daemon.sent_of("file_open").remove(at);
        let path = asked["address"]["path"]["path"].as_str().unwrap();
        let opened = json!({
            "event": "file_open_result", "success": true,
            "file": {
                "ticket": "ticket-0", "name": path.rsplit('/').next(), "media_type": "text/markdown",
                "version": "1", "bytes": 13, "text": true, "place": {"path": path},
            },
        });
        world.daemon.reply_to(&asked, opened);
        world.settle();
    };
    let has = super::asks::has;

    super::asks::click(&mut world, "asks.row.a-1");
    follow(&mut world, Shown::Ask, "plan.md", 0);
    follow(&mut world, Shown::Ask, "notes.md", 0);
    super::asks::click(&mut world, "asks.row.a-2");
    super::asks::type_into(&mut world, "asks.q.q1.text.field", "half a thou");
    arrives(&mut world, 0);
    assert!(
        !has(&world, "asks.panel"),
        "nothing opens beside the other ask"
    );
    world.gesture(|app| app.type_text("ght"));
    let typed = super::asks::field_text(&world, "asks.q.q1.text.field");
    assert_eq!(typed, "half a thought", "the keyboard stays in the answer");

    super::asks::click(&mut world, "asks.row.a-1");
    assert_eq!(super::asks::name(&world, "asks.panel.tab.0"), "plan.md");
    assert!(!has(&world, "asks.panel.tab.1"));

    super::asks::update_asks(&mut world, asks().split_off(1));
    arrives(&mut world, 1);
    assert!(has(&world, "asks.sheet"));
    assert!(!has(&world, "asks.panel"));
    assert!(world.daemon.sent_of("open_markdown").is_empty());
    assert_eq!(notice(&world), None);
}

fn text_beside(host: Option<&str>) -> World {
    let words = super::asks::prose("[main.go:3](/far/main.go:3) and [run.log](/far/run.log)");
    let question = super::asks::question("q1", "text", "Ready?", &[]);
    let mut asked = super::asks::ask("a-1", "api", "First", 5, vec![words, question.clone()]);
    asked.base_dir = "/far".into();
    asked.host = host.map(str::to_owned);
    asked.references = Some(vec![AskReference {
        kind: attn_protocol::AskReferenceKind::File,
        text: "/far/main.go:3".into(),
        host: host.map(str::to_owned),
        path: "/far/main.go".into(),
        line: 1,
    }]);
    let other = super::asks::ask("a-2", "api", "Second", 4, vec![question]);
    let mut state = super::queue::one_desktop(vec![super::asks::api_working()]);
    state.outposts = Some(vec![outpost()]);
    let mut world = super::asks::start_on(state, vec![asked, other], &[]);
    world
        .daemon
        .on_file_open(|_| Ok(MAIN_GO.as_bytes().to_vec()));
    world.daemon.on("tile_document_read", |asked| {
        json!({"event": "tile_document_read_result", "request_id": asked["request_id"], "success": true, "content": MAIN_GO, "hash": "h-1"})
    });
    super::asks::open_sheet(&mut world);
    super::asks::click(&mut world, "asks.row.a-1");
    super::asks::type_into(&mut world, "asks.q.q1.text.field", "half a ");
    world
}

fn written(world: &World) -> Option<String> {
    let screen = world.screen();
    screen
        .find(Target::role("multiline-text-input").name("File contents"))?
        .value
}

pub(super) fn to_the_right() -> &'static str {
    if crate::wire::mac() {
        "mod+alt+right"
    } else {
        "mod+shift+right"
    }
}

pub(super) fn to_the_left() -> &'static str {
    if crate::wire::mac() {
        "mod+alt+left"
    } else {
        "mod+shift+left"
    }
}

const MINE: &str = "package main\n\n// mine\nfunc main() {}\n";

#[test]
fn code_pressed_in_an_ask_opens_beside_it_at_its_line_saves_where_it_is_and_gives_the_keys_back() {
    for host in [None, Some("box")] {
        let mut world = text_beside(host);
        let disk = Arc::new(Mutex::new(MAIN_GO.to_owned()));
        let read = disk.clone();
        world.daemon.on("tile_document_read", move |asked| {
            json!({"event": "tile_document_read_result", "request_id": asked["request_id"], "success": true, "content": *read.lock().unwrap(), "hash": "h-1"})
        });
        world.daemon.on("tile_document_write", move |asked| {
            asked["content"].as_str().unwrap().clone_into(&mut disk.lock().unwrap());
            json!({"event": "tile_document_write_result", "request_id": asked["request_id"], "success": true, "hash": "h-1"})
        });
        follow(&mut world, Shown::Ask, "main.go:3", 0);
        let tab = super::asks::name(&world, "asks.panel.tab.0");
        assert_eq!(tab, host.map_or("main.go", |_| "main.go · box"));
        world.gesture(|app| app.type_text("// mine\n"));
        world.advance(Duration::from_secs(2));
        assert_eq!(written(&world).as_deref(), Some(MINE), "{host:?}");
        let saved = world.daemon.sent_of("tile_document_write");
        assert_eq!(saved.len(), 1, "{host:?}: one save:\n{}", world.screen());
        assert_eq!(saved[0].get("host").and_then(Value::as_str), host);
        assert_eq!(saved[0]["path"], "/far/main.go");
        assert_eq!(saved[0]["content"], MINE);
        assert_eq!(saved[0]["base_hash"], "h-1");

        world.gesture(|app| app.press("escape"));
        world.gesture(|app| app.type_text("thou"));
        world.gesture(|app| app.press(to_the_right()));
        world.gesture(|app| app.type_text("// and mine\n"));
        world.gesture(|app| app.press(to_the_left()));
        world.gesture(|app| app.type_text("ght"));
        let answer = super::asks::field_text(&world, "asks.q.q1.text.field");
        assert_eq!(answer, "half a thought", "{host:?}");
        let both = MINE.replace("// mine\n", "// mine\n// and mine\n");
        assert_eq!(written(&world), Some(both), "{host:?}");
        assert!(super::asks::has(&world, "asks.panel.tab.0"), "{host:?}");
        assert!(edited(&world).is_empty(), "{host:?} docks no tile");

        world.advance(Duration::from_secs(1));
        follow(&mut world, Shown::Ask, "main.go:3", 1);
        world.gesture(|app| app.type_text("// again\n"));
        let all = MINE.replace("// mine\n", "// again\n// mine\n// and mine\n");
        assert_eq!(written(&world), Some(all), "{host:?} pressed again");
        world.advance(Duration::from_secs(2));
        world.advance(Duration::from_secs(3));
        super::asks::rest_but_for_ages(&mut world);
    }
}

#[test]
fn text_beside_an_ask_that_could_not_be_saved_is_there_after_a_change_of_tab_of_ask_and_closing_it()
{
    let mut world = text_beside(None);
    world.daemon.on("tile_document_write", |asked| {
        json!({"event": "tile_document_write_result", "request_id": asked["request_id"], "success": false, "error": "no space left on device"})
    });
    follow(&mut world, Shown::Ask, "main.go:3", 0);
    world.gesture(|app| app.type_text("// mine\n"));
    world.advance(Duration::from_secs(2));

    follow(&mut world, Shown::Ask, "run.log", 0);
    assert_eq!(written(&world).as_deref(), Some(MAIN_GO));
    world.gesture(|app| app.press("mod+shift+["));
    assert_eq!(written(&world).as_deref(), Some(MINE), "another tab");

    super::asks::click(&mut world, "asks.row.a-2");
    assert_eq!(written(&world), None);
    super::asks::click(&mut world, "asks.row.a-1");
    assert_eq!(written(&world).as_deref(), Some(MINE), "another ask");

    world.daemon.on("tile_document_read", |asked| {
        json!({"event": "tile_document_read_result", "request_id": asked["request_id"], "success": true, "content": "it grew\n", "hash": "h-2"})
    });
    super::asks::click(&mut world, "asks.panel.close-tab");
    let left = written(&world);
    assert_eq!(left.as_deref(), Some("it grew\n"), "run.log, read again");
    follow(&mut world, Shown::Ask, "main.go:3", 0);
    world.gesture(|app| app.type_text("// more\n"));
    assert_eq!(
        written(&world),
        Some(MINE.replace("// mine\n", "// more\n// mine\n")),
        "closed and reopened"
    );
    let answer = super::asks::field_text(&world, "asks.q.q1.text.field");
    assert_eq!(answer, "half a ");
}

#[test]
fn unsaved_text_beside_an_ask_moves_to_a_tile_on_the_desktop_and_the_ask_can_still_be_answered() {
    for host in [None, Some("box")] {
        let mut world = text_beside(host);
        dock_tiles(&world);
        world.daemon.on("tile_document_write", |asked| {
            json!({"event": "tile_document_write_result", "request_id": asked["request_id"], "success": false, "error": "no space left on device"})
        });
        follow(&mut world, Shown::Ask, "main.go:3", 0);
        world.gesture(|app| app.type_text("// mine\n"));
        world.advance(Duration::from_secs(2));

        super::asks::click(&mut world, "asks.panel.move");
        assert!(!super::asks::has(&world, "asks.sheet"), "{host:?}");
        assert_eq!(written(&world).as_deref(), Some(MINE), "{host:?}");
        world.daemon.on("tile_document_write", |asked| {
            json!({"event": "tile_document_write_result", "request_id": asked["request_id"], "success": true, "hash": "h-2"})
        });
        world.daemon.on("fs_write", |asked| {
            json!({"event": "fs_write_result", "request_id": asked["request_id"], "success": true, "result": {"path": asked["path"], "hash": "h-2"}})
        });
        let docked = world.daemon.sent_of("desktop_dock_tile").remove(0);
        let editor = format!(
            "notebook.tile.{}.editor",
            docked["tile_id"].as_str().unwrap()
        );
        super::asks::click(&mut world, &editor);
        world.gesture(|app| app.type_text("// more\n"));
        world.advance(Duration::from_secs(2));
        let (command, place) = match host {
            Some(host) => ("tile_document_write", json!([host, null, "/far/main.go"])),
            None => ("fs_write", json!([null, "/far", "main.go"])),
        };
        let saved = world.daemon.sent_of(command);
        let saved = saved.last().unwrap();
        assert_eq!(json!([saved["host"], saved["root"], saved["path"]]), place);
        assert_eq!(saved["base_hash"], "h-1");
        let content = saved["content"].as_str().unwrap();
        assert!(content.contains("// mine"), "{host:?}: {content}");
        assert!(content.contains("// more"), "{host:?}: {content}");

        super::asks::open_sheet(&mut world);
        super::asks::click(&mut world, "asks.row.a-1");
        assert!(!super::asks::has(&world, "asks.panel"), "{host:?}");
        let answer = super::asks::field_text(&world, "asks.q.q1.text.field");
        assert_eq!(answer, "half a ", "{host:?}");
    }
}

#[test]
fn unsaved_text_whose_tile_the_daemon_refuses_is_back_beside_its_ask() {
    let mut world = text_beside(None);
    world.daemon.on("tile_document_write", |asked| {
        json!({"event": "tile_document_write_result", "request_id": asked["request_id"], "success": false, "error": "no space left on device"})
    });
    world.daemon.on("desktop_dock_tile", |asked| {
        json!({"event": "profile_action_result", "request_id": asked["request_id"], "success": false, "error": "the desktop is gone"})
    });
    follow(&mut world, Shown::Ask, "main.go:3", 0);
    world.gesture(|app| app.type_text("// mine\n"));
    world.advance(Duration::from_secs(2));

    super::asks::click(&mut world, "asks.panel.move");
    let said = notice(&world).unwrap_or_default();
    assert!(said.contains("the desktop is gone"), "{said:?}");
    super::asks::open_sheet(&mut world);
    super::asks::click(&mut world, "asks.row.a-1");
    assert_eq!(super::asks::name(&world, "asks.panel.tab.0"), "main.go");
    assert_eq!(written(&world).as_deref(), Some(MINE));
}

const COPIED: &str = "2026-01-02T12:00:00Z";
const COPY_MADE: &str = "copy made ";

#[test]
fn a_link_that_opens_a_copy_says_when_the_copy_was_made_and_shows_the_copy() {
    for (shown, shown_by) in [
        (Shown::Ask, json!({"ask_id": "a-1"})),
        (Shown::Chat, json!({"session_id": "sess-chat"})),
    ] {
        let mut world = linking(shown, &["clip.mp4", "odd.xyz", "shot.png"]);
        world
            .daemon
            .on_copy_open(COPIED, super::chat_pictures::png(4, 3));
        follow(&mut world, shown, "clip.mp4", 0);
        assert_eq!(
            world.daemon.sent_of("file_open")[0]["shown_by"],
            shown_by,
            "{shown:?}"
        );
        assert_eq!(
            world.opened_links(),
            [format!("file://{}/clip.mp4", Daemon::COPIES)],
            "{shown:?}"
        );
        let said = notice(&world).unwrap_or_default();
        assert!(
            said.contains("clip.mp4") && said.contains(COPY_MADE),
            "{shown:?}: {said:?}"
        );

        follow(&mut world, shown, "odd.xyz", 1);
        let said = notice(&world).unwrap_or_default();
        assert!(
            said.contains("shown in its folder") && said.contains(COPY_MADE),
            "{shown:?}: {said:?}"
        );

        follow(&mut world, shown, "shot.png", 2);
        let caption = (world.screen().find(Target::key("gallery.caption.0")))
            .and_then(|caption| caption.name)
            .unwrap_or_default();
        assert!(
            caption.contains("shot.png") && caption.contains(COPY_MADE),
            "{shown:?}: {caption:?}"
        );
    }
}

#[test]
fn a_tile_restored_on_a_copy_of_a_markdown_file_says_it_is_a_read_only_copy_and_takes_no_typing() {
    let path = format!("{}/plan.md", Daemon::COPIES);
    let document = super::markdown::document_tile("m", &path);
    let mut world = super::markdown::start_with_state(
        row(vec![pane("a"), document]),
        InitialStateMessage::new(),
    );
    world.daemon.emit(SettingsUpdatedMessage {
        settings: Some([("attn_docs_enabled".to_owned(), "true".to_owned())].into()),
        ..SettingsUpdatedMessage::new()
    });
    let written = "Ship the first version.\n\n| Service | Owner |\n| --- | --- |\n| api | ada |\n";
    world.daemon.emit(DesktopTileContentMessage {
        path,
        ..super::markdown::content(written)
    });
    world.settle();
    let place = Target::key("notebook.tile.m.place");
    assert_eq!(
        world.screen().find(place).and_then(|said| said.name),
        Some("Read-only copy".into())
    );
    for changes in ["collab.button", "doc.convert-in-place"] {
        let button = Target::key(format!("notebook.tile.m.{changes}"));
        assert!(world.screen().find(button).is_none(), "{}", world.screen());
    }

    world.gesture(|app| app.click(Target::key("notebook.tile.m.editor")));
    world.gesture(|app| app.type_text("mine"));
    world.gesture(|app| app.key(rune::Key::Backspace.into()));
    world.advance(Duration::from_secs(2));
    let screen = world.screen().to_string();
    assert!(screen.contains("Ship the first version."), "{screen}");
    assert!(!screen.contains("mine"), "{screen}");

    world.gesture(|app| app.click(Target::key("notebook.tile.m.editor.line.2")));
    world.gesture(|app| app.type_text("mine"));
    world.advance(Duration::from_secs(2));
    let screen = world.screen().to_string();
    assert!(
        screen.contains("api") && !screen.contains("mine"),
        "{screen}"
    );
    assert!(world.daemon.sent_of("tile_document_write").is_empty());
}

#[test]
fn a_copy_of_code_opens_at_the_links_line_says_it_is_a_read_only_copy_and_takes_no_typing() {
    let mut world = linking(Shown::Chat, &["main.go:3"]);
    (world.daemon).on_copy_open(COPIED, MAIN_GO.as_bytes().to_vec());
    world.daemon.on("tile_document_read", |_| {
        json!({"event": "tile_document_read_result", "success": true, "content": MAIN_GO, "hash": "h-1"})
    });
    dock_tiles(&world);
    follow(&mut world, Shown::Chat, "main.go:3", 0);
    assert_eq!(
        edited(&world),
        [json!({"root": Daemon::COPIES, "path": "main.go"})]
    );
    let said = notice(&world).unwrap_or_default();
    assert!(
        said.contains("main.go") && said.contains(COPY_MADE),
        "{said:?}"
    );
    world.advance(Duration::from_secs(1));
    let docked = world.daemon.sent_of("desktop_dock_tile").remove(0);
    let tile = docked["tile_id"].as_str().unwrap().to_owned();
    let named = |world: &World, part: &str| {
        let key = Target::key(format!("notebook.tile.{tile}.{part}"));
        world.screen().find(key).and_then(|found| found.name)
    };
    assert_eq!(named(&world, "place"), Some("Read-only copy".into()));
    let screen = world.screen().to_string();
    assert!(screen.contains("func main()"), "{screen}");
    let folder = Daemon::COPIES.rsplit('/').next().unwrap();
    assert!(
        !screen.contains(folder),
        "the cache's folder shows:\n{screen}"
    );

    world.gesture(|app| app.type_text("// mine\n"));
    world.advance(Duration::from_secs(2));
    let screen = world.screen().to_string();
    assert!(!screen.contains("// mine"), "{screen}");
    assert!(world.daemon.sent_of("tile_document_write").is_empty());
    assert!(world.daemon.sent_of("fs_write").is_empty());
}

#[test]
fn a_copy_brought_from_the_home_to_the_apps_outpost_says_when_it_was_made_once_it_opens() {
    let daemon = Daemon::scripted().relaying_to("box", "studio");
    let mut world = chat_saying(daemon, "[clip.mp4](/far/clip.mp4)");
    world.daemon.on_copy_open(COPIED, Vec::new());
    follow(&mut world, Shown::Chat, "clip.mp4", 0);
    assert_eq!(world.opened_links(), ["file:///brought/clip.mp4"]);
    let said = notice(&world).unwrap_or_default();
    assert!(
        said.contains("clip.mp4") && said.contains(COPY_MADE),
        "{said:?}"
    );
}

#[test]
fn a_picture_in_a_message_that_draws_from_a_copy_says_when_the_copy_was_made() {
    let mut world = linking(Shown::Chat, &[]);
    world
        .daemon
        .on_copy_open(COPIED, super::chat_pictures::png(4, 3));
    let text = "Here it is:\n\n![shot](/far/shot.png)";
    let rows = json!([{"_tag": "assistant", "id": "a2", "entry": 2, "text": text}]);
    let said = super::chat_tile::timeline(rows, super::chat_tile::idle());
    super::chat_tile::emit(&mut world, 1, true, said);
    world.settle();

    let screen = world.screen().to_string();
    assert!(
        screen.contains(&format!("shot.png · {COPY_MADE}")),
        "{screen}"
    );
}
