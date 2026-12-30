use attn_app::{Action, Binding, Keymap};
use rune::{Chord, ChordKey, ChordMod, KeyPlatform};

/// A person reaches these from the palette and the launcher, or gives them a key.
const WITHOUT_A_DEFAULT_KEY: [Action; 2] = [Action::NotebookOpenTile, Action::NoteNew];

fn with_a_default_key() -> impl Iterator<Item = &'static Action> {
    (Action::ALL.iter()).filter(|action| !WITHOUT_A_DEFAULT_KEY.contains(action))
}

fn chord(keymap: &Keymap, action: &Action) -> Chord {
    match keymap.binding(action) {
        Some(Binding::Chord(chord)) => chord,
        other => panic!("{} defaults to {other:?}, not one chord", action.id()),
    }
}

fn letter(chord: &Chord) -> Option<char> {
    match chord.key() {
        ChordKey::Char(c) if c.is_ascii_alphabetic() => Some(c),
        _ => None,
    }
}

#[test]
fn every_linux_default_leaves_plain_ctrl_and_a_letter_to_the_shell() {
    let linux = Keymap::from_setting(None, KeyPlatform::Linux);
    for action in with_a_default_key() {
        let mods = chord(&linux, action).mods_on(KeyPlatform::Linux);
        assert!(
            mods.contains(&ChordMod::Primary),
            "{} needs Ctrl",
            action.id()
        );
        assert!(
            mods.contains(&ChordMod::Shift) || mods.contains(&ChordMod::Alt),
            "{} needs Shift or Alt beside Ctrl",
            action.id()
        );
    }
}

#[test]
fn no_linux_default_takes_a_ctrl_alt_chord_the_ubuntu_desktop_reserves() {
    let linux = Keymap::from_setting(None, KeyPlatform::Linux);
    for action in with_a_default_key() {
        let chord = chord(&linux, action);
        if !chord.has(ChordMod::Alt) || chord.has(ChordMod::Shift) {
            continue;
        }
        let reserved = matches!(
            chord.key(),
            ChordKey::Char('t')
                | ChordKey::Delete
                | ChordKey::Tab
                | ChordKey::Escape
                | ChordKey::Left
                | ChordKey::Right
                | ChordKey::Up
                | ChordKey::Down
        );
        assert!(!reserved, "{} takes a reserved ctrl+alt chord", action.id());
    }
}

/// Ctrl with Shift, with Alt, and with both.
const LINUX_CHORDS_OF_A_LETTER: usize = 3;

#[test]
fn a_mac_cmd_and_letter_action_keeps_its_letter_on_linux_while_another_action_leaves_it_free() {
    let mac = Keymap::from_setting(None, KeyPlatform::Mac);
    let linux = Keymap::from_setting(None, KeyPlatform::Linux);
    for action in with_a_default_key() {
        let on_mac = chord(&mac, action);
        let Some(key) = letter(&on_mac) else { continue };
        if !on_mac.has(ChordMod::Primary) || on_mac.has(ChordMod::Shift) {
            continue;
        }
        let on_linux = chord(&linux, action);
        let others = with_a_default_key().filter(|other| *other != action);
        let taken = others.filter(|other| letter(&chord(&linux, other)) == Some(key));
        if taken.count() == LINUX_CHORDS_OF_A_LETTER {
            continue;
        }
        assert_eq!(letter(&on_linux), Some(key), "{}", action.id());
        assert!(
            on_linux.has(ChordMod::Shift) || on_linux.has(ChordMod::Alt),
            "{}",
            action.id()
        );
    }
}

#[test]
fn the_actions_named_as_having_no_default_key_have_none() {
    for platform in [KeyPlatform::Mac, KeyPlatform::Linux] {
        let keymap = Keymap::from_setting(None, platform);
        for action in &WITHOUT_A_DEFAULT_KEY {
            assert_eq!(keymap.binding(action), None, "{}", action.id());
        }
    }
}

fn custom(overrides: &str, platform: KeyPlatform) -> Keymap {
    let setting = format!(r#"{{"version":1,"overrides":{overrides}}}"#);
    Keymap::from_setting(Some(&setting), platform)
}

#[test]
fn a_key_the_person_set_stays_with_its_action_when_a_new_default_takes_the_same_one() {
    let (note, page) = (Action::NoteOpen, Action::BrowserOpenTile);
    for platform in [KeyPlatform::Mac, KeyPlatform::Linux] {
        let defaults = Keymap::from_setting(None, platform);
        let shift = platform == KeyPlatform::Linux;
        let overrides = format!(
            r#"{{"session.settle":{{"key":"n","code":"KeyN","meta":true,"alt":true,"shift":{shift}}},
                "notebook.openTile":{{"key":"p","code":"KeyP","meta":true,"alt":true}}}}"#
        );
        let keymap = custom(&overrides, platform);
        assert_eq!(
            chord(&keymap, &Action::SessionSettle),
            chord(&defaults, &note)
        );
        assert_eq!(
            chord(&keymap, &Action::NotebookOpenTile),
            chord(&defaults, &page)
        );
        assert_eq!(keymap.binding(&note), None);
        assert_eq!(keymap.binding(&page), None);
    }
}

#[test]
fn an_action_that_lost_its_default_key_keeps_the_one_the_person_gave_it() {
    let old = r#"{"note.new":{"key":"w","code":"KeyW","meta":true,"alt":true},
        "browser.openTile":{"key":"b","code":"KeyB","meta":true,"shift":true}}"#;
    let keymap = custom(old, KeyPlatform::Mac);
    let at = |spec: &str| Chord::parse(spec).unwrap();
    assert_eq!(chord(&keymap, &Action::NoteNew), at("mod+alt+w"));
    assert_eq!(chord(&keymap, &Action::BrowserOpenTile), at("mod+shift+b"));
}
