//! Copying the ids a terminal shows, and opening what its links name.

use std::time::Duration;

use attn_protocol::{Seed, SettingsUpdatedMessage};
use attn_testkit::{Target, World};
use rune::{Cursor, Key, Mods};

use super::copy_ids::{answer, copied, menu, pick, press_secondary, takes_copied};
use super::mac;
use super::terminal::{cell, inputs, pointed};
use super::terminal_ids::{
    BUILDER, BUILDER_SHORT, MAPPER, MAPPER_SHORT, SEED, STRANGER, agent, asked, builder,
    held_accelerator, looks_up, mapped, mapper, marked, rest_on, sessions_shown, start, write,
};
use super::terminal_labels::{
    chord_mods, hold, labelled, lets_go, listed, modifiers, on_ids, press, reading,
};

const TRACKS: &str = "\x1b[?1000h\x1b[?1003h\x1b[?1006h";

fn link(to: &str, words: &str) -> String {
    format!("\x1b]8;;{to}\x1b\\{words}\x1b]8;;\x1b\\")
}

fn local(kind: &str, id: &str) -> String {
    format!("http://attn.localhost/#{kind}/{id}")
}

fn seeds_opened(world: &World) -> Vec<String> {
    let sent = world.daemon.sent_of("open_seed").into_iter();
    sent.map(|r| r["seed_id"].as_str().unwrap().to_owned())
        .collect()
}

fn click(world: &mut World, at: (u16, u16), mods: Mods) {
    let at = cell(world, at.0, at.1);
    world.gesture(|app| {
        app.hold(mods);
        app.click_at(at);
        app.hold(Mods::default());
    });
    world.advance(Duration::from_secs(1));
}

fn presses(world: &mut World, at: (u16, u16)) {
    click(world, at, Mods::default());
}

fn right_clicks(world: &mut World, at: (u16, u16)) {
    let at = cell(world, at.0, at.1);
    world.gesture(|app| press_secondary(app, at));
}

/// What the program heard, other than the pointer resting or passing over it.
fn heard(world: &World) -> Vec<(String, String)> {
    const MOVED_WITH_NO_BUTTON: u32 = 35;
    const ALL_BUT_MODIFIERS: u32 = !(4 | 8 | 16);
    let moves = |(sent, _): &(String, String)| {
        let report = sent.strip_prefix("\x1b[<").and_then(|r| r.split_once(';'));
        report.is_some_and(|(code, _)| {
            code.parse::<u32>().unwrap() & ALL_BUT_MODIFIERS == MOVED_WITH_NO_BUTTON
        })
    };
    inputs(world).into_iter().filter(|i| !moves(i)).collect()
}

#[test]
fn a_press_on_any_form_of_an_id_copies_the_short_one_and_the_program_hears_nothing() {
    let seed = Seed {
        step_slug: "map-uploader".into(),
        ..mapped()
    };
    let unmarked = agent(MAPPER, "Map where uploads retry");
    let mut world = start(vec![builder(), unmarked], vec![seed.clone()], vec![]);
    looks_up(&world.daemon, vec![seed]);
    let rows = [
        (MAPPER_SHORT, MAPPER_SHORT),
        (SEED, SEED),
        ("map-uploader", SEED),
        (BUILDER, BUILDER_SHORT),
        ("3f9a2c4e", BUILDER_SHORT),
        (BUILDER_SHORT, BUILDER_SHORT),
    ];
    let text: Vec<&str> = rows.iter().map(|(shown, _)| *shown).collect();
    write(&mut world, 1, &format!("{TRACKS}{}", text.join("\r\n")));
    for (row, (shown, short)) in rows.into_iter().enumerate() {
        presses(&mut world, (shown.len() as u16 - 1, row as u16));
        assert_eq!(takes_copied(&mut world).as_deref(), Some(short), "{shown}");
        let kind = if short == SEED { "Seed" } else { "Session" };
        assert_eq!(answer(&world), Some(format!("{kind} id copied")));
    }
    assert_eq!(sessions_shown(&world), Vec::<String>::new());
    assert_eq!(seeds_opened(&world), Vec::<String>::new());

    presses(&mut world, (1, 5));
    assert_eq!(
        sessions_shown(&world),
        [BUILDER],
        "the role's mark over the id's prefix opens the agent"
    );
    click(&mut world, (4, 1), held_accelerator());
    assert_eq!(seeds_opened(&world), [SEED]);
    assert_eq!(
        copied(&world).as_deref(),
        Some(""),
        "opening copies nothing"
    );
    assert_eq!(heard(&world), []);
    world.advance(Duration::from_secs(2));
    assert!(world.runtime_is_at_rest());
}

#[test]
fn a_press_beside_an_id_or_on_what_names_nothing_here_stays_the_programs() {
    let twin = "3f9a2c4d-0000-4000-8000-000000000001";
    let mut world = start(vec![builder(), agent(twin, "Twin")], vec![], vec![]);
    write(
        &mut world,
        1,
        &format!("{TRACKS}x 3f9a2c4e 1d4e6f90 {BUILDER_SHORT} https://example.test/3f9a2c4e"),
    );
    let whole = |col: u16| {
        let col = col + 1;
        [
            pointed(&format!("\x1b[<0;{col};1M")),
            pointed(&format!("\x1b[<0;{col};1m")),
        ]
    };
    for (n, col) in [0, 12, 22, 55].into_iter().enumerate() {
        presses(&mut world, (col, 0));
        assert_eq!(heard(&world)[2 * n..], whole(col));
    }
    assert_eq!(copied(&world), None);

    let (outside, on) = (cell(&world, 0, 0), cell(&world, 4, 0));
    world.gesture(|app| {
        app.runtime.pointer_down(outside.0, outside.1);
        app.runtime.pointer_move(on.0, on.1);
        app.runtime.pointer_up(on.0, on.1);
    });
    assert_eq!(
        heard(&world)[8..],
        [
            pointed("\x1b[<0;1;1M"),
            pointed("\x1b[<32;5;1M"),
            pointed("\x1b[<0;5;1m")
        ],
        "a drag that began outside an id ends with the program"
    );
    assert_eq!(copied(&world), None);
}

#[test]
fn a_drag_from_an_id_copies_the_letters_it_passes_and_alt_keeps_the_press_for_a_selection() {
    let mut world = start(vec![builder()], vec![], vec![]);
    write(&mut world, 1, &format!("{TRACKS}{BUILDER} went on"));
    let (from, to) = (cell(&world, 0, 0), cell(&world, 7, 0));
    for alt in [false, true] {
        world.gesture(|app| {
            app.hold(Mods {
                alt,
                ..Mods::default()
            });
            app.runtime.pointer_down(from.0, from.1);
            app.runtime.pointer_move(to.0, to.1);
            app.runtime.pointer_up(to.0, to.1);
            app.hold(Mods::default());
        });
        assert_eq!(takes_copied(&mut world).as_deref(), Some("3f9a2c4e"));
        assert_eq!(answer(&world), None);
        world.advance(Duration::from_secs(1));
    }
    let alt = Mods {
        alt: true,
        ..Mods::default()
    };
    click(&mut world, (3, 0), alt);
    assert_eq!(takes_copied(&mut world), None, "an Alt click copies no id");

    world.gesture(|app| {
        for _ in 0..2 {
            app.runtime.pointer_down(from.0, from.1);
            app.runtime.pointer_up(from.0, from.1);
        }
    });
    assert_eq!(
        copied(&world).as_deref(),
        Some(BUILDER),
        "a second click selects the word"
    );
    assert_eq!(heard(&world), []);
}

#[test]
fn a_press_acts_on_nothing_once_the_program_moved_the_id_from_under_it() {
    let mut world = start(vec![builder()], vec![], vec![]);
    write(&mut world, 1, &format!("{TRACKS}{BUILDER}"));
    let at = cell(&world, 5, 0);
    world.gesture(|app| {
        app.runtime.pointer_move(at.0, at.1);
        app.runtime.pointer_down(at.0, at.1);
    });
    write(&mut world, 2, &format!("\x1b[2J\x1b[H\r\n{BUILDER}"));
    world.gesture(|app| app.runtime.pointer_up(at.0, at.1));
    assert_eq!(copied(&world), None);
    assert_eq!(heard(&world), []);

    presses(&mut world, (5, 1));
    assert_eq!(takes_copied(&mut world).as_deref(), Some(BUILDER_SHORT));
}

#[test]
fn an_id_that_wraps_copies_from_each_of_its_rows_after_the_program_repaints_at_a_new_width() {
    let mut world = start(vec![builder()], vec![], vec![]);
    let shows = |world: &mut World, seq| {
        let cols = world.terminal_size("r1").0;
        let lead = " ".repeat(usize::from(cols) - 10);
        let id = link(&local("session", BUILDER), BUILDER);
        write(world, seq, &format!("\x1b[2J\x1b[H{lead}{id}"));
        for at in [(cols - 10, 0), (cols - 1, 0), (0, 1), (25, 1)] {
            presses(world, at);
            assert_eq!(takes_copied(world).as_deref(), Some(BUILDER_SHORT));
        }
        for at in [(cols - 11, 0), (26, 1)] {
            presses(world, at);
            assert_eq!(takes_copied(world), None, "beside the id");
        }
        cols
    };
    let wide = shows(&mut world, 1);
    world.resize((1100.0, 900.0));
    world.settle();
    assert!(shows(&mut world, 2) < wide);
}

#[test]
fn a_links_words_open_the_seed_or_agent_it_names_and_the_same_words_alone_do_not() {
    for (agent_link, seed_link) in [
        (local("session", BUILDER), local("seed", SEED)),
        (
            format!("attn://session/{BUILDER}"),
            format!("attn://seed/{SEED}"),
        ),
    ] {
        let mut world = start(vec![builder()], vec![mapped()], vec![]);
        write(
            &mut world,
            1,
            &format!(
                "{TRACKS}{} finished {}.\r\nA Heron waded in.\r\n{}",
                link(&agent_link, "Heron"),
                link(&seed_link, "the checkout fix"),
                link(&seed_link, SEED),
            ),
        );
        assert_eq!(marked(&mut world), ["Heron", "the checkout fix", SEED]);
        rest_on(&mut world, 2, 0);
        assert_eq!(world.runtime().cursor(), Cursor::Pointer);

        presses(&mut world, (2, 0));
        assert_eq!(sessions_shown(&world), [BUILDER]);
        presses(&mut world, (20, 0));
        assert_eq!(seeds_opened(&world), [SEED]);
        assert_eq!(copied(&world), None);
        assert_eq!(heard(&world), []);

        presses(&mut world, (3, 1));
        assert_eq!(heard(&world).len(), 2, "a plain Heron is the program's");
        presses(&mut world, (3, 2));
        assert_eq!(takes_copied(&mut world).as_deref(), Some(SEED));
        assert_eq!(heard(&world).len(), 2);

        right_clicks(&mut world, (2, 0));
        assert_eq!(menu(&world), ["Copy ID", "Open agent"]);
        pick(&mut world, Some("Copy ID"));
        assert_eq!(takes_copied(&mut world).as_deref(), Some(BUILDER_SHORT));
        right_clicks(&mut world, (20, 0));
        assert_eq!(menu(&world), ["Copy ID", "Open seed"]);
        pick(&mut world, Some("Open seed"));
        assert_eq!(seeds_opened(&world), [SEED, SEED]);

        assert_eq!(sessions_shown(&world).len(), 1);
        assert_eq!(heard(&world).len(), 2);
        assert_eq!(world.opened_links(), Vec::<String>::new());
    }
}

#[test]
fn a_link_goes_only_to_the_thing_it_names_whatever_its_words_say() {
    let mut world = start(vec![builder()], vec![mapped()], vec![mapper()]);
    let gone = local("session", STRANGER);
    write(
        &mut world,
        1,
        &format!(
            "{}\r\n{}\r\n{}",
            link(&local("session", MAPPER), BUILDER_SHORT),
            link(&gone, SEED),
            link("http://attn.localhost:4300/#seed/s-7k3f9m", "elsewhere"),
        ),
    );
    assert_eq!(asked(&world), [[STRANGER, MAPPER]]);
    assert_eq!(marked(&mut world), [BUILDER_SHORT]);
    presses(&mut world, (5, 0));
    assert!(
        super::terminal_ids::shown(&world, super::terminal_ids::AGENT_CARD),
        "the closed agent's card opens"
    );
    assert_eq!(copied(&world), None);
    world.gesture(|app| app.press("escape"));

    presses(&mut world, (3, 1));
    click(&mut world, (3, 1), held_accelerator());
    assert_eq!(seeds_opened(&world), Vec::<String>::new());
    assert_eq!(copied(&world), None);
    assert_eq!(world.opened_links(), Vec::<String>::new());
    let notice = world.screen().get(Target::key("notice.text")).name;
    assert!(notice.is_some_and(|said| said.starts_with("attn cannot find")));

    click(&mut world, (3, 2), held_accelerator());
    assert_eq!(
        world.opened_links(),
        ["http://attn.localhost:4300/#seed/s-7k3f9m"]
    );
}

#[test]
fn the_menu_on_an_id_adds_to_the_terminals_own() {
    let mut world = start(vec![builder()], vec![], vec![]);
    write(&mut world, 1, &format!("on {BUILDER_SHORT} now"));
    right_clicks(&mut world, (8, 0));
    assert_eq!(menu(&world), ["Copy ID", "Open agent", "Paste", "Find"]);
    pick(&mut world, Some("Copy ID"));
    assert_eq!(takes_copied(&mut world).as_deref(), Some(BUILDER_SHORT));
    right_clicks(&mut world, (0, 0));
    assert_eq!(menu(&world), ["Paste", "Find"]);
    pick(&mut world, None);
    assert_eq!(inputs(&world), []);
}

#[test]
fn the_label_key_pressed_again_makes_the_labels_copy_ids_and_types_nothing() {
    let mut world = reading();
    hold(&mut world);
    press(&mut world, 'l', true);
    assert!(
        listed(&world, "r1")[0].starts_with("S Fix the retry"),
        "holding it turns nothing"
    );
    press(&mut world, 'l', false);
    let copies = |keys: &str, short: &str, name: &str| format!("{keys} Copy {short}, {name}");
    assert_eq!(
        listed(&world, "r1"),
        [
            copies("S", BUILDER_SHORT, "Fix the retry uploader"),
            copies("D", MAPPER_SHORT, "Map where uploads retry"),
            copies("F", SEED, "Map the uploader"),
        ]
    );
    assert_eq!(on_ids(&world, "r1").len(), 4);
    press(&mut world, 'd', false);
    assert!(!labelled(&world));
    assert_eq!(copied(&world).as_deref(), Some(MAPPER_SHORT));
    assert_eq!(answer(&world).as_deref(), Some("Session id copied"));
    lets_go(&mut world);

    hold(&mut world);
    assert!(
        listed(&world, "r1")[0].starts_with("S Fix the retry"),
        "they open again"
    );
    press(&mut world, 'l', false);
    press(&mut world, 'l', false);
    press(&mut world, 's', false);
    lets_go(&mut world);
    super::terminal_ids::key(&mut world, Key::Enter);
    assert_eq!(sessions_shown(&world), [BUILDER]);
    assert_eq!(inputs(&world), []);
}

#[test]
fn a_label_key_rebound_to_a_labels_letter_still_turns_the_labels() {
    let mut world = reading();
    let keys = if mac() {
        r#"{"key":"s","meta":true}"#
    } else {
        r#"{"key":"s","ctrl":true,"shift":true}"#
    };
    let rebound =
        format!(r#"{{"version":1,"overrides":{{"terminal.labelIds":{keys}}},"dock":{{}}}}"#);
    world.daemon.emit(SettingsUpdatedMessage {
        settings: Some([("keybindings_config".to_owned(), rebound)].into()),
        ..SettingsUpdatedMessage::new()
    });
    world.settle();
    modifiers(&mut world, chord_mods());
    press(&mut world, 's', false);
    press(&mut world, 's', false);
    assert!(listed(&world, "r1")[0].starts_with(&format!("D Copy {BUILDER_SHORT}")));
    press(&mut world, 'd', false);
    assert_eq!(copied(&world).as_deref(), Some(BUILDER_SHORT));
}

#[test]
fn a_screen_reader_copies_and_opens_what_a_terminal_names_and_nobody_else_pays_for_it() {
    let mut world = start(vec![builder()], vec![mapped()], vec![]);
    write(
        &mut world,
        1,
        &format!(
            "{BUILDER_SHORT} on {}",
            link(&local("seed", SEED), "the map")
        ),
    );
    let slot = "terminal.r1";
    world.resize((1100.0, 900.0));
    world.settle();
    assert_eq!(world.screen_reader_actions(slot), Vec::<String>::new());
    world.listen_as_screen_reader();
    write(&mut world, 2, " now");
    let mut offered = world.screen_reader_actions(slot);
    offered.sort();
    assert_eq!(
        offered,
        [
            format!("Copy {BUILDER_SHORT}"),
            format!("Copy {SEED}"),
            "Open Fix the retry uploader".to_owned(),
            "Open Map the uploader".to_owned(),
        ]
    );
    world.screen_reader_does(slot, &format!("Copy {SEED}"));
    assert_eq!(takes_copied(&mut world).as_deref(), Some(SEED));
    assert_eq!(world.said(), Some(format!("Seed id copied, {SEED}")));
    world.screen_reader_does(slot, "Open Fix the retry uploader");
    assert_eq!(sessions_shown(&world), [BUILDER]);
    assert_eq!(inputs(&world), []);

    write(&mut world, 3, "\x1b[2J\x1b[Hdone");
    assert_eq!(world.screen_reader_actions(slot), Vec::<String>::new());
}
