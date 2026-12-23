use attn_protocol::{
    DesktopTileContentMessage, FileBringProgressMessage, InitialStateMessage, OutpostInfo, Session,
};
use attn_testkit::tree::{pane, row};
use attn_testkit::{Daemon, Target, World};
use rune::{Mods, PhysicalInput};
use serde_json::{Value, json};

const FILES: [&str; 4] = ["held.txt", "gone.pdf", "away.log", "odd.xyz"];

#[derive(Clone, Copy, Debug, PartialEq)]
enum Shown {
    Ask,
    Chat,
    Document,
    Seed,
    Terminal,
}

/// The app showing a link to `/far/<file>` for each of `files`, from the outpost box wherever
/// `shown` can be on one: an ask and a seed are the home's.
fn linking(shown: Shown, files: &[&str]) -> World {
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
        Shown::Chat => {
            let session = Session {
                host: Some("box".into()),
                ..super::chat_tile::chat_session(None)
            };
            let on_box = |state| InitialStateMessage {
                outposts: Some(vec![outpost()]),
                ..state
            };
            let mut world = super::chat_tile::start_with(Daemon::scripted(), session, on_box);
            world.open_desktop();
            let rows = json!([{"_tag": "assistant", "id": "a1", "entry": 1, "text": links}]);
            let said = super::chat_tile::timeline(rows, super::chat_tile::idle());
            super::chat_tile::emit(&mut world, 1, true, said);
            world
        }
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

fn outpost() -> OutpostInfo {
    OutpostInfo {
        id: "box".into(),
        name: "box".into(),
        state: "connected".into(),
        reach: "reachable".into(),
        ..OutpostInfo::default()
    }
}

fn follow(world: &mut World, shown: Shown, file: &str, line: usize) {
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

fn notice(world: &World) -> Option<String> {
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
fn text_the_editor_tile_cannot_read_opens_in_the_systems_app_and_a_script_shows_in_its_folder() {
    for shown in [Shown::Chat, Shown::Document, Shown::Terminal] {
        let mut world = linking(shown, &["large.log", ".golangci.yml", ".setup.py"]);
        world.daemon.on_file_open(|at| {
            let path = at["path"]["path"].as_str().unwrap_or_default();
            let large = path.ends_with("large.log");
            Ok(vec![b'a'; if large { (2 << 20) + 1 } else { 1 }])
        });
        follow(&mut world, shown, "large.log", 0);
        follow(&mut world, shown, ".golangci.yml", 1);
        follow(&mut world, shown, ".setup.py", 2);
        assert_eq!(
            world.opened_links(),
            ["file:///brought/large.log", "file:///brought/.golangci.yml"],
            "{shown:?}"
        );
        assert_eq!(
            world.revealed_paths(),
            ["/brought/.setup.py"],
            "{shown:?} runs nothing"
        );
    }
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
