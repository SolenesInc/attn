use super::super::super::palette::{chord, press, titles};
use super::*;

const SEE_ALL: &str = "palette.row.said-all";

/// A message of each kind whose part in a row takes two lines.
const TALL: [&str; 5] = [
    "| Place | Light |\n|---|---|\n| Pier | brass lantern |",
    "```sh\nlight lantern\nwatch pier\n```",
    "## The lantern\n\nIt hangs on the pier.",
    "- The lantern on the pier burns all night, and the keeper fills it with oil at dusk, trims the wick, wipes the glass, writes the hour in the book and leaves the key under the third stone by the gate",
    "The lantern on the pier burns all night, and the keeper fills it with oil at dusk, trims the wick, wipes the glass, writes the hour in the book and leaves the key under the third stone by the gate",
];

fn open_agents(world: &mut World) {
    let keys = chord(Action::UiActionMenu);
    world.gesture(|app| app.key(keys));
}

fn typed(world: &mut World, text: &str) {
    world.gesture(|app| app.type_text(text));
}

fn found_rows(world: &World) -> Vec<String> {
    let nodes = world.screen().all(Target::role("list-box-option"));
    nodes
        .into_iter()
        .filter_map(|n| Some(n.key?.strip_prefix("palette.row.said:")?.to_owned()))
        .collect()
}

fn highlighted(world: &World) -> String {
    let option = world.screen().active_option();
    option.and_then(|n| n.key).unwrap_or_default()
}

fn answer(world: &mut World, request: &Request, conversations: Vec<SaidConversation>) {
    world
        .daemon
        .reply_to(request, found(request, conversations));
    world.settle();
}

#[test]
fn agents_show_at_once_and_the_conversations_that_arrive_below_leave_the_highlight_on_the_agent() {
    let mut world = world();
    world.daemon.on("conversation_search", |r| {
        found(r, vec![conversation(closed_lamp(), 2, 1)])
    });
    open_agents(&mut world);
    typed(&mut world, "api");
    assert_eq!(highlighted(&world), "palette.row.agent:api");
    assert!(searches(&world).is_empty());

    world.advance(PAUSE);
    assert_eq!(searches(&world), ["api"]);
    assert_eq!(found_rows(&world), ["lamp"]);
    assert!(text_in(&world, "palette.row.said:lamp").contains("The brass lantern"));
    assert_eq!(highlighted(&world), "palette.row.agent:api");

    press(&mut world, Key::Enter);
    assert!(!has(&world, "palette.dialog"));
    assert!(!has(&world, "ledger.list"));
}

#[test]
fn a_conversation_opens_in_sessions_at_its_best_match() {
    let mut world = world();
    open_agents(&mut world);
    typed(&mut world, "lantern");
    world.advance(PAUSE);
    assert_eq!(found_rows(&world), ["lamp", "api"]);
    press(&mut world, Key::Up);
    assert_eq!(highlighted(&world), "palette.row.said:api");

    press(&mut world, Key::Enter);
    assert!(!has(&world, "palette.dialog"));
    assert_eq!(super::super::query_text(&world), "lantern");
    assert_eq!(selected(&world).as_deref(), Some("said.api"));
    assert!(text_in(&world, "ledger.reader").contains("One lantern is left."));
    assert!(world.daemon.sent_of("session_reopen").is_empty());
}

#[test]
fn results_that_arrive_leave_the_highlight_and_the_place_of_the_row_that_opens_sessions() {
    for message in TALL {
        let mut world = world();
        let held = hold(&world, "conversation_search");
        open_agents(&mut world);
        typed(&mut world, "lantern");
        world.advance(PAUSE);
        assert_eq!(highlighted(&world), SEE_ALL);
        let before = world.screen().bounds(Target::key(SEE_ALL));
        world.advance(Duration::from_millis(30));
        assert!(has(&world, "palette.said.searching"));

        let asked = held.lock().unwrap()[0].clone();
        let lamps = ["lamp", "pier", "quay"].map(|id| {
            let session = closed(entry(id, "Harbor lights", 600), "user");
            SaidConversation {
                session,
                best: said(1, "final", message),
                ..conversation(closed_lamp(), 2, 1)
            }
        });
        let mut most_words = found(&asked, lamps.to_vec());
        most_words["result"]["has_every_word"] = false.into();
        world.daemon.reply_to(&asked, most_words);
        world.settle();
        assert_eq!(found_rows(&world), ["lamp", "pier", "quay"]);
        assert!(has(&world, "palette.said.partial"));
        assert!(!has(&world, "palette.said.searching"));
        assert_eq!(highlighted(&world), SEE_ALL);
        let after = world.screen().bounds(Target::key(SEE_ALL));
        assert_eq!(after, before, "{message}");

        press(&mut world, Key::Enter);
        assert_eq!(super::super::query_text(&world), "lantern");
        assert_eq!(selected(&world).as_deref(), Some("said.lamp"));
    }
}

#[test]
fn a_chosen_conversation_that_a_newer_answer_drops_gives_the_highlight_to_the_way_to_sessions() {
    let mut world = world();
    let held = hold(&world, "conversation_search");
    open_agents(&mut world);
    typed(&mut world, "ap");
    world.advance(PAUSE);
    let asked = held.lock().unwrap()[0].clone();
    answer(&mut world, &asked, vec![conversation(closed_lamp(), 2, 1)]);
    typed(&mut world, "i");
    press(&mut world, Key::Down);
    assert_eq!(highlighted(&world), "palette.row.said:lamp");

    world.advance(PAUSE);
    let asked = held.lock().unwrap()[1].clone();
    answer(&mut world, &asked, vec![]);
    assert!(has(&world, "palette.said.none"));
    assert_eq!(highlighted(&world), SEE_ALL);
}

#[test]
fn enter_before_the_results_opens_sessions_with_the_search() {
    let mut world = world();
    open_agents(&mut world);
    typed(&mut world, "lantern");
    press(&mut world, Key::Enter);
    assert!(!has(&world, "palette.dialog"));
    assert_eq!(super::super::query_text(&world), "lantern");
    world.advance(Duration::from_millis(1));
    assert_eq!(searches(&world), ["lantern"]);
    assert_eq!(said_rows(&world), ["lamp", "api"]);
}

#[test]
fn a_search_left_in_sessions_shows_nothing_in_the_palette_that_opens_over_it() {
    let mut world = world();
    search(&mut world, "lantern");
    assert_eq!(said_rows(&world), ["lamp", "api"]);
    let held = hold(&world, "conversation_search");

    open_agents(&mut world);
    typed(&mut world, "qq");
    assert!(found_rows(&world).is_empty());
    world.advance(PAUSE);
    assert!(found_rows(&world).is_empty());
    let asked = held.lock().unwrap()[0].clone();
    answer(&mut world, &asked, vec![conversation(closed_lamp(), 2, 1)]);
    assert_eq!(found_rows(&world), ["lamp"]);
}

#[test]
fn escape_closes_the_palette_and_ends_its_search() {
    let mut world = world();
    open_agents(&mut world);
    typed(&mut world, "lantern");
    world.advance(PAUSE);
    press(&mut world, Key::Escape);
    assert!(!has(&world, "palette.dialog"));
    assert!(world.comes_to_rest());

    open_agents(&mut world);
    typed(&mut world, "lantern");
    assert!(found_rows(&world).is_empty());
    world.advance(PAUSE);
    assert_eq!(searches(&world), ["lantern", "lantern"]);
}

#[test]
fn commands_short_words_and_the_setting_turned_off_search_for_no_messages() {
    let mut world = world();
    open_agents(&mut world);
    typed(&mut world, "l");
    world.advance(PAUSE);
    assert!(!has(&world, SEE_ALL));
    press(&mut world, Key::Backspace);
    typed(&mut world, ">lantern");
    world.advance(PAUSE);
    assert!(!has(&world, SEE_ALL));
    assert!(searches(&world).is_empty());

    let mut off = World::start(searching_daemon(false));
    open_agents(&mut off);
    typed(&mut off, "api");
    off.advance(Duration::from_secs(1));
    assert_eq!(titles(&off), ["api"]);
    assert!(searches(&off).is_empty());
}
