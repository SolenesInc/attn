//! Where the keyboard is as a chat is shown, covered and shown again: in its composer, unless the
//! person reads its rows or has a call to answer.

use attn_app::{Action, Binding, Keymap};
use attn_protocol::{DesktopPane, Session};
use attn_testkit::tree::{below, pane, row as split};
use attn_testkit::{Daemon, Target, World, key_event};
use rune::Key;
use serde_json::{Value, json};

use super::asks::{cache_store, copied, open_sheet};
use super::chat_sign_in::settings_chord;
use super::chat_tile::{
    COMPOSER, change, chat_session, emit, focused, idle, press, start_with, timeline,
    two_chats_with,
};

const OTHER_COMPOSER: &str = "tile.d.chat.composer";

fn click(world: &mut World, key: &str) {
    world.input_at_rest(|app| app.click(Target::key(key)));
}

fn composed(world: &World, composer: &str) -> String {
    let field = world.screen().get(Target::key(composer));
    field.value.unwrap_or_default()
}

/// Two chats and a terminal side by side with their rows held, vim keys on and an open ask.
fn vim_chats() -> World {
    vim_chats_in(split(vec![pane("c"), below(pane("d"), pane("e"))]))
}

fn vim_chats_in(tree: Value) -> World {
    two_chats_with(Daemon::scripted(), |mut state| {
        state.settings = Some([("vim_mode_enabled".to_owned(), "true".to_owned())].into());
        state.asks = Some(vec![cache_store()]);
        state.sessions.as_mut().unwrap().push(Session {
            id: attn_protocol::SessionID::new("sess-term"),
            label: "Terminal".into(),
            kind: attn_protocol::SessionKind::default(),
            ..chat_session(None)
        });
        let desktop = &mut state.desktops.as_mut().unwrap()[0];
        desktop.tree_json = tree.to_string();
        desktop.panes.push(DesktopPane {
            desktop_id: desktop.id.clone(),
            pane_id: "e".into(),
            session_id: attn_protocol::SessionID::new("sess-term"),
            kind: attn_protocol::LayoutPaneKind::Agent,
            runtime_id: attn_protocol::TerminalID::new("rt-term"),
            ..DesktopPane::default()
        });
        state
    })
}

fn drag_assistant_message(world: &mut World) {
    let [x, y, w, _] = (world.screen())
        .bounds(Target::key("chat.sess-chat.a1"))
        .unwrap();
    let (from, to) = ((x + 9.0, y + 14.0), (x + w - 4.0, y + 14.0));
    world.gesture(|app| {
        app.drag_from(from, to);
        app.release(to);
    });
}

fn types_into(world: &mut World, composer: &str, after: &str) {
    assert_eq!(focused(world).as_deref(), Some(composer), "{after}");
    let before = composed(world, composer);
    world.input_at_rest(|app| app.type_text("jk"));
    assert_eq!(composed(world, composer), format!("{before}jk"), "{after}");
}

#[test]
fn a_chat_takes_typing_as_it_is_shown_and_once_what_covered_it_closes_with_vim_keys_on_too() {
    let mut world = vim_chats();
    types_into(&mut world, COMPOSER, "the desktop shown");

    click(&mut world, "sidebar.session.sess-chat-2");
    types_into(&mut world, OTHER_COMPOSER, "its row pressed in the sidebar");

    click(&mut world, "chat.sess-chat.w1");
    types_into(&mut world, COMPOSER, "a row pressed in its tile");

    let [x, y, w, h] = world.screen().bounds(Target::key("tile.c.chat")).unwrap();
    let empty_timeline = (x + w - 8.0, y + h - 8.0);

    click(&mut world, "sidebar.session.sess-chat-2");
    click(&mut world, "chat.sess-chat.a1");
    assert_eq!(
        focused(&world).as_deref(),
        Some(COMPOSER),
        "a message pressed in an inactive chat from another chat"
    );

    click(&mut world, "sidebar.session.sess-chat-2");
    world.input_at_rest(|app| app.click_at(empty_timeline));
    assert_eq!(
        focused(&world).as_deref(),
        Some(COMPOSER),
        "empty timeline pressed in an inactive chat from another chat"
    );

    click(&mut world, "tile.e");
    click(&mut world, "chat.sess-chat.w1");
    assert_eq!(
        focused(&world).as_deref(),
        Some(COMPOSER),
        "a work row pressed in an inactive chat from a terminal"
    );

    click(&mut world, "tile.e");
    click(&mut world, "chat.sess-chat.a1");
    types_into(
        &mut world,
        COMPOSER,
        "a message pressed in an inactive chat from a terminal",
    );

    open_sheet(&mut world);
    world.settle();
    assert_ne!(focused(&world).as_deref(), Some(COMPOSER));
    open_sheet(&mut world);
    world.settle();
    types_into(&mut world, COMPOSER, "the Asks sheet closed");

    settings_chord(&mut world);
    assert_ne!(focused(&world).as_deref(), Some(COMPOSER));
    press(&mut world, Key::Escape);
    types_into(&mut world, COMPOSER, "Settings closed");

    click(&mut world, "settings.route.chat.sess-chat");
    assert_eq!(
        focused(&world).as_deref(),
        Some("settings.route-picker.filter")
    );
    press(&mut world, Key::Escape);
    types_into(&mut world, COMPOSER, "the model picker closed");
}

#[test]
fn a_chat_being_read_keeps_the_keyboard_out_of_its_composer_until_it_or_its_composer_is_selected() {
    let mut world = vim_chats();
    press(&mut world, Key::Escape);
    assert_ne!(focused(&world).as_deref(), Some(COMPOSER));
    change(&mut world, 2, json!([["s", ["state", "tokens"], 1300]]));
    assert_ne!(
        focused(&world).as_deref(),
        Some(COMPOSER),
        "it is still being read once the agent says more"
    );

    open_sheet(&mut world);
    world.settle();
    open_sheet(&mut world);
    world.settle();
    assert_ne!(
        focused(&world).as_deref(),
        Some(COMPOSER),
        "it is still being read once the sheet over it closes"
    );
    click(&mut world, "sidebar.session.sess-chat");
    types_into(&mut world, COMPOSER, "its row pressed in the sidebar");

    press(&mut world, Key::Escape);
    click(&mut world, COMPOSER);
    open_sheet(&mut world);
    world.settle();
    open_sheet(&mut world);
    world.settle();
    types_into(
        &mut world,
        COMPOSER,
        "its composer pressed, then a sheet over it closed",
    );

    click(&mut world, "chat.sess-chat.a1");
    assert_ne!(
        focused(&world).as_deref(),
        Some(COMPOSER),
        "pressing a message in the held chat leaves its composer for reading"
    );
    click(&mut world, COMPOSER);
    types_into(&mut world, COMPOSER, "its composer pressed after reading");

    drag_assistant_message(&mut world);
    assert!(
        copied(&mut world).is_some_and(|words| words.contains("Fixed")),
        "words selected in the held chat are the ones copied"
    );

    click(&mut world, "sidebar.session.sess-chat-2");
    assert_eq!(focused(&world).as_deref(), Some(OTHER_COMPOSER));
    drag_assistant_message(&mut world);
    assert_ne!(
        focused(&world).as_deref(),
        Some(COMPOSER),
        "dragging across an inactive chat keeps its composer out of the way"
    );
    assert!(
        copied(&mut world).is_some_and(|words| words.contains("Fixed")),
        "words dragged in an inactive chat from another chat are the ones copied"
    );

    click(&mut world, "tile.e");
    assert_ne!(focused(&world).as_deref(), Some(COMPOSER));
    drag_assistant_message(&mut world);
    assert_ne!(
        focused(&world).as_deref(),
        Some(COMPOSER),
        "dragging across an inactive chat from a terminal keeps its composer out of the way"
    );
    assert!(
        copied(&mut world).is_some_and(|words| words.contains("Fixed")),
        "words dragged in an inactive chat from a terminal are the ones copied"
    );
}

#[test]
fn a_chat_entered_from_the_keyboard_takes_it_in_its_composer_though_its_words_were_selected() {
    let mut world = vim_chats_in(split(vec![pane("c"), pane("e"), pane("d")]));
    drag_assistant_message(&mut world);
    assert!(copied(&mut world).is_some_and(|words| words.contains("Fixed")));
    let walk = |world: &mut World, to: Action| {
        let keymap = Keymap::from_setting(None, attn_testkit::platform());
        let Some(Binding::Chord(chord)) = keymap.binding(&to) else {
            panic!("{} has no single chord", to.id());
        };
        let chord = key_event(&chord);
        world.gesture(|app| app.key(chord));
    };
    walk(&mut world, Action::TerminalFocusRight);
    assert_eq!(focused(&world).as_deref(), Some("terminal.rt-term"));
    walk(&mut world, Action::TerminalFocusLeft);
    types_into(&mut world, COMPOSER, "the keyboard came back to the chat");
}

#[test]
fn a_chat_with_a_call_to_answer_leaves_the_keyboard_to_its_card_until_the_call_is_answered() {
    for pressed in [false, true] {
        let mut world = start_with(Daemon::scripted(), chat_session(None), |state| state);
        world.open_desktop();
        let waiting = json!([
            {"_tag": "user", "id": "u1", "entry": 1, "text": "Ship it"},
            {"_tag": "call", "id": "c1", "entry": 2, "kind": "execute", "name": "Bash",
             "status": "running", "subject": "make ship", "summary": "Run make ship?",
             "approval": {"state": "waiting"}},
        ]);
        emit(&mut world, 1, true, timeline(waiting, idle()));
        assert_ne!(focused(&world).as_deref(), Some(COMPOSER));

        if pressed {
            click(&mut world, "tile.c.chat.card.now");
            assert_eq!(world.daemon.sent_of("chat_approve").len(), 1);
        }
        change(
            &mut world,
            2,
            json!([["s", ["rows", 1, "approval"], {"state": "allowed"}]]),
        );
        assert_eq!(
            focused(&world).as_deref(),
            Some(COMPOSER),
            "answered by a press on its card: {pressed}"
        );
    }
}
