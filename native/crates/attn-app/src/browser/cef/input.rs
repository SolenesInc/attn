use std::collections::HashMap;

use serde_json::{Map, Value, json};

/// An agent's input as Chrome's protocol takes it: calls in order, with waits between ticks.
#[derive(Debug, PartialEq)]
pub(super) enum Step {
    Call(&'static str, Value),
    Pause(u64),
}

const ALT: u32 = 1;
const CONTROL: u32 = 2;
const META: u32 = 4;
const SHIFT: u32 = 8;

/// A key an agent names, as WebDriver's code points or by its `key`:
/// `(names, key, code, windows key code, text, location)`.
type Named = (
    &'static [&'static str],
    &'static str,
    &'static str,
    u32,
    &'static str,
    u32,
);

const NAMED: &[Named] = &[
    (
        &["\u{E003}", "Backspace"],
        "Backspace",
        "Backspace",
        8,
        "",
        0,
    ),
    (&["\u{E004}", "Tab"], "Tab", "Tab", 9, "", 0),
    (
        &["\u{E006}", "\u{E007}", "Enter"],
        "Enter",
        "Enter",
        13,
        "\r",
        0,
    ),
    (&["\u{E008}", "Shift"], "Shift", "ShiftLeft", 16, "", 1),
    (
        &["\u{E009}", "Control"],
        "Control",
        "ControlLeft",
        17,
        "",
        1,
    ),
    (&["\u{E00A}", "Alt"], "Alt", "AltLeft", 18, "", 1),
    (&["\u{E00B}", "Pause"], "Pause", "Pause", 19, "", 0),
    (&["\u{E00C}", "Escape"], "Escape", "Escape", 27, "", 0),
    (&["\u{E00D}", " "], " ", "Space", 32, " ", 0),
    (&["\u{E00E}", "PageUp"], "PageUp", "PageUp", 33, "", 0),
    (&["\u{E00F}", "PageDown"], "PageDown", "PageDown", 34, "", 0),
    (&["\u{E010}", "End"], "End", "End", 35, "", 0),
    (&["\u{E011}", "Home"], "Home", "Home", 36, "", 0),
    (
        &["\u{E012}", "ArrowLeft"],
        "ArrowLeft",
        "ArrowLeft",
        37,
        "",
        0,
    ),
    (&["\u{E013}", "ArrowUp"], "ArrowUp", "ArrowUp", 38, "", 0),
    (
        &["\u{E014}", "ArrowRight"],
        "ArrowRight",
        "ArrowRight",
        39,
        "",
        0,
    ),
    (
        &["\u{E015}", "ArrowDown"],
        "ArrowDown",
        "ArrowDown",
        40,
        "",
        0,
    ),
    (&["\u{E016}", "Insert"], "Insert", "Insert", 45, "", 0),
    (&["\u{E017}", "Delete"], "Delete", "Delete", 46, "", 0),
    (&["\u{E031}", "F1"], "F1", "F1", 112, "", 0),
    (&["\u{E032}", "F2"], "F2", "F2", 113, "", 0),
    (&["\u{E033}", "F3"], "F3", "F3", 114, "", 0),
    (&["\u{E034}", "F4"], "F4", "F4", 115, "", 0),
    (&["\u{E035}", "F5"], "F5", "F5", 116, "", 0),
    (&["\u{E036}", "F6"], "F6", "F6", 117, "", 0),
    (&["\u{E037}", "F7"], "F7", "F7", 118, "", 0),
    (&["\u{E038}", "F8"], "F8", "F8", 119, "", 0),
    (&["\u{E039}", "F9"], "F9", "F9", 120, "", 0),
    (&["\u{E03A}", "F10"], "F10", "F10", 121, "", 0),
    (&["\u{E03B}", "F11"], "F11", "F11", 122, "", 0),
    (&["\u{E03C}", "F12"], "F12", "F12", 123, "", 0),
    (&["\u{E03D}", "Meta"], "Meta", "MetaLeft", 91, "", 1),
];

/// US keyboard punctuation: `(unshifted, shifted, code, windows key code)`.
const PUNCTUATION: &[(char, char, &str, u32)] = &[
    ('`', '~', "Backquote", 192),
    ('-', '_', "Minus", 189),
    ('=', '+', "Equal", 187),
    ('[', '{', "BracketLeft", 219),
    (']', '}', "BracketRight", 221),
    ('\\', '|', "Backslash", 220),
    (';', ':', "Semicolon", 186),
    ('\'', '"', "Quote", 222),
    (',', '<', "Comma", 188),
    ('.', '>', "Period", 190),
    ('/', '?', "Slash", 191),
];

const SHIFTED_DIGITS: &str = ")!@#$%^&*(";

/// macOS turns these keys into editing commands before a page sees them, and Chrome's protocol
/// skips that step, so the commands go with the key: `(modifiers, code, commands)`.
const COMMANDS: &[(u32, &str, &[&str])] = &[
    (0, "Backspace", &["deleteBackward"]),
    (0, "Delete", &["deleteForward"]),
    (0, "ArrowLeft", &["moveLeft"]),
    (0, "ArrowRight", &["moveRight"]),
    (0, "ArrowUp", &["moveUp"]),
    (0, "ArrowDown", &["moveDown"]),
    (0, "Home", &["scrollToBeginningOfDocument"]),
    (0, "End", &["scrollToEndOfDocument"]),
    (0, "PageUp", &["scrollPageUp"]),
    (0, "PageDown", &["scrollPageDown"]),
    (SHIFT, "ArrowLeft", &["moveLeftAndModifySelection"]),
    (SHIFT, "ArrowRight", &["moveRightAndModifySelection"]),
    (SHIFT, "ArrowUp", &["moveUpAndModifySelection"]),
    (SHIFT, "ArrowDown", &["moveDownAndModifySelection"]),
    (ALT, "ArrowLeft", &["moveWordLeft"]),
    (ALT, "ArrowRight", &["moveWordRight"]),
    (ALT, "Backspace", &["deleteWordBackward"]),
    (META, "ArrowLeft", &["moveToLeftEndOfLine"]),
    (META, "ArrowRight", &["moveToRightEndOfLine"]),
    (META, "ArrowUp", &["moveToBeginningOfDocument"]),
    (META, "ArrowDown", &["moveToEndOfDocument"]),
    (META, "Backspace", &["deleteToBeginningOfLine"]),
    (META, "KeyA", &["selectAll"]),
    (META, "KeyZ", &["undo"]),
    (META | SHIFT, "KeyZ", &["redo"]),
];

#[derive(Debug, PartialEq)]
struct Key {
    key: String,
    code: &'static str,
    vk: u32,
    text: String,
    location: u32,
}

impl Key {
    fn modifier(&self) -> u32 {
        match self.key.as_str() {
            "Alt" => ALT,
            "Control" => CONTROL,
            "Meta" => META,
            "Shift" => SHIFT,
            _ => 0,
        }
    }
}

fn key(value: &str) -> Result<Key, String> {
    if let Some(&(_, key, code, vk, text, location)) =
        NAMED.iter().find(|(names, ..)| names.contains(&value))
    {
        return Ok(Key {
            key: key.into(),
            code,
            vk,
            text: text.into(),
            location,
        });
    }
    let mut chars = value.chars();
    match (chars.next(), chars.next()) {
        (Some(c), None) => Ok(char_key(c)),
        _ => Err(format!(
            "{value:?} is not a key: name one key, such as Enter, Tab or a"
        )),
    }
}

fn char_key(c: char) -> Key {
    let (code, vk) = us_key(c).unwrap_or(("", 0));
    Key {
        key: c.into(),
        code,
        vk,
        text: c.into(),
        location: 0,
    }
}

fn us_key(c: char) -> Option<(&'static str, u32)> {
    const LETTERS: [&str; 26] = [
        "KeyA", "KeyB", "KeyC", "KeyD", "KeyE", "KeyF", "KeyG", "KeyH", "KeyI", "KeyJ", "KeyK",
        "KeyL", "KeyM", "KeyN", "KeyO", "KeyP", "KeyQ", "KeyR", "KeyS", "KeyT", "KeyU", "KeyV",
        "KeyW", "KeyX", "KeyY", "KeyZ",
    ];
    const DIGITS: [&str; 10] = [
        "Digit0", "Digit1", "Digit2", "Digit3", "Digit4", "Digit5", "Digit6", "Digit7", "Digit8",
        "Digit9",
    ];
    if c.is_ascii_alphabetic() {
        let upper = c.to_ascii_uppercase();
        return Some((LETTERS[(upper as u8 - b'A') as usize], upper as u32));
    }
    if let Some(digit) = c.to_digit(10) {
        return Some((DIGITS[digit as usize], '0' as u32 + digit));
    }
    if let Some(digit) = SHIFTED_DIGITS.find(c) {
        return Some((DIGITS[digit], '0' as u32 + digit as u32));
    }
    if c == ' ' {
        return Some(("Space", 32));
    }
    (PUNCTUATION.iter())
        .find(|(plain, shifted, ..)| c == *plain || c == *shifted)
        .map(|&(_, _, code, vk)| (code, vk))
}

fn key_event(kind: &str, key: &Key, modifiers: u32) -> Step {
    let chord = modifiers & !SHIFT != 0;
    let text = if kind == "keyUp" || chord {
        ""
    } else {
        &key.text
    };
    let kind = match kind {
        "keyDown" if text.is_empty() => "rawKeyDown",
        kind => kind,
    };
    let mut event = json!({
        "type": kind,
        "modifiers": modifiers,
        "key": key.key,
        "code": key.code,
        "windowsVirtualKeyCode": key.vk,
        "location": key.location,
    });
    if !text.is_empty() {
        event["text"] = Value::from(text);
        event["unmodifiedText"] = Value::from(text);
    }
    if kind != "keyUp"
        && let Some((_, _, commands)) =
            (COMMANDS.iter()).find(|(held, code, _)| *held == modifiers && *code == key.code)
    {
        event["commands"] = Value::from(commands.to_vec());
    }
    Step::Call("Input.dispatchKeyEvent", event)
}

/// One key pressed and released, with no modifier held.
pub(super) fn press(value: &str) -> Result<Vec<Step>, String> {
    let key = key(value)?;
    Ok(vec![
        key_event("keyDown", &key, 0),
        key_event("keyUp", &key, 0),
    ])
}

/// Backspace, which deletes the focused field's selection.
pub(super) fn erase() -> Vec<Step> {
    press("Backspace").unwrap_or_default()
}

/// `text` typed into the focused field: printable ASCII as key presses, so the page hears each
/// key, and every other character inserted as text, as an input method would.
pub(super) fn typing(text: &str) -> Vec<Step> {
    let mut steps = Vec::new();
    let mut inserted = String::new();
    for c in text.chars() {
        if !(' '..='~').contains(&c) {
            inserted.push(c);
            continue;
        }
        if !inserted.is_empty() {
            steps.push(insert(&std::mem::take(&mut inserted)));
        }
        let key = char_key(c);
        steps.push(key_event("keyDown", &key, 0));
        steps.push(key_event("keyUp", &key, 0));
    }
    if !inserted.is_empty() {
        steps.push(insert(&inserted));
    }
    steps
}

fn insert(text: &str) -> Step {
    Step::Call("Input.insertText", json!({"text": text}))
}

/// A left click at a point of the page's viewport.
pub(super) fn click(x: f64, y: f64) -> Vec<Step> {
    let mut state = State::default();
    let mut steps = Vec::new();
    state.pointer_move(x, y, &mut steps);
    state.pointer_button(true, 0, &mut steps);
    state.pointer_button(false, 0, &mut steps);
    steps
}

/// The element references WebDriver actions use as an origin, whose points the translation
/// needs.
pub(super) fn origins(params: &Map<String, Value>) -> Vec<String> {
    let mut found = Vec::new();
    for source in sources(params) {
        for action in actions_of(source) {
            let id = if scrolls_at_view(action) {
                Some(VIEW.to_owned())
            } else {
                element_id(action.get("origin"))
            };
            if let Some(id) = id
                && !found.contains(&id)
            {
                found.push(id);
            }
        }
    }
    found
}

/// The origin of a scroll that names no point, as `attn browser scroll` sends it: the centre of
/// the frame the agent selected, where a person's pointer rests to scroll the page.
pub(super) const VIEW: &str = "view";

fn scrolls_at_view(action: &Map<String, Value>) -> bool {
    action.get("type").and_then(Value::as_str) == Some("scroll")
        && ["origin", "x", "y"]
            .iter()
            .all(|key| action.get(*key).is_none())
}

/// WebDriver's `perform_actions`, tick by tick, with each element origin at its point.
pub(super) fn actions(
    params: &Map<String, Value>,
    points: &HashMap<String, (f64, f64)>,
) -> Result<Vec<Step>, String> {
    let sources: Vec<_> = sources(params).into_iter().map(actions_of).collect();
    let ticks = sources.iter().map(Vec::len).max().unwrap_or(0);
    let mut state = State::default();
    let mut steps = Vec::new();
    for tick in 0..ticks {
        let mut pause = 0;
        for source in &sources {
            let Some(action) = source.get(tick) else {
                continue;
            };
            let kind = action.get("type").and_then(Value::as_str).unwrap_or("");
            let number = |key: &str| action.get(key).and_then(Value::as_f64).unwrap_or(0.0);
            match kind {
                "pause" => pause = pause.max(number("duration").max(0.0) as u64),
                "keyDown" | "keyUp" => {
                    let value = action.get("value").and_then(Value::as_str).unwrap_or("");
                    state.key(kind == "keyDown", &key(value)?, &mut steps);
                }
                "pointerMove" => {
                    let (x, y) = state.point_of(action, points)?;
                    state.pointer_move(x, y, &mut steps);
                }
                "pointerDown" | "pointerUp" => {
                    let button = number("button") as u32;
                    state.pointer_button(kind == "pointerDown", button, &mut steps);
                }
                "scroll" => {
                    let (x, y) = if scrolls_at_view(action) {
                        *points.get(VIEW).ok_or("no point to scroll the page at")?
                    } else {
                        state.point_of(action, points)?
                    };
                    steps.push(state.mouse(
                        "mouseWheel",
                        x,
                        y,
                        json!({"deltaX": number("deltaX"), "deltaY": number("deltaY")}),
                    ));
                }
                other => return Err(format!("unsupported input action: {other}")),
            }
        }
        if pause > 0 {
            steps.push(Step::Pause(pause));
        }
    }
    Ok(steps)
}

fn sources(params: &Map<String, Value>) -> Vec<&Map<String, Value>> {
    (params.get("actions").and_then(Value::as_array))
        .map(|sources| sources.iter().filter_map(Value::as_object).collect())
        .unwrap_or_default()
}

fn actions_of(source: &Map<String, Value>) -> Vec<&Map<String, Value>> {
    (source.get("actions").and_then(Value::as_array))
        .map(|actions| actions.iter().filter_map(Value::as_object).collect())
        .unwrap_or_default()
}

fn element_id(origin: Option<&Value>) -> Option<String> {
    let reference = origin?.as_object()?;
    (reference.values().next()?.as_str()).map(str::to_owned)
}

#[derive(Default)]
struct State {
    modifiers: u32,
    x: f64,
    y: f64,
    buttons: u32,
    last_press: Option<(f64, f64, u32)>,
    clicks: u32,
}

const BUTTONS: [(&str, u32); 5] = [
    ("left", 1),
    ("middle", 4),
    ("right", 2),
    ("back", 8),
    ("forward", 16),
];

impl State {
    fn key(&mut self, down: bool, key: &Key, steps: &mut Vec<Step>) {
        if down {
            self.modifiers |= key.modifier();
        } else {
            self.modifiers &= !key.modifier();
        }
        let kind = if down { "keyDown" } else { "keyUp" };
        steps.push(key_event(kind, key, self.modifiers));
    }

    fn point_of(
        &self,
        action: &Map<String, Value>,
        points: &HashMap<String, (f64, f64)>,
    ) -> Result<(f64, f64), String> {
        let number = |key: &str| action.get(key).and_then(Value::as_f64).unwrap_or(0.0);
        let (x, y) = (number("x"), number("y"));
        match action.get("origin") {
            None | Some(Value::Null) => Ok((x, y)),
            Some(Value::String(origin)) if origin == "viewport" => Ok((x, y)),
            Some(Value::String(origin)) if origin == "pointer" => Ok((self.x + x, self.y + y)),
            origin => {
                let id =
                    element_id(origin).ok_or("origin must be viewport, pointer or an element")?;
                let (ex, ey) = points
                    .get(&id)
                    .ok_or_else(|| format!("stale element reference: {id}"))?;
                Ok((ex + x, ey + y))
            }
        }
    }

    fn mouse(&self, kind: &str, x: f64, y: f64, extra: Value) -> Step {
        let mut event = json!({
            "type": kind,
            "x": x,
            "y": y,
            "modifiers": self.modifiers,
            "buttons": self.buttons,
            "pointerType": "mouse",
        });
        if let (Some(event), Value::Object(extra)) = (event.as_object_mut(), extra) {
            event.extend(extra);
        }
        Step::Call("Input.dispatchMouseEvent", event)
    }

    fn pointer_move(&mut self, x: f64, y: f64, steps: &mut Vec<Step>) {
        (self.x, self.y) = (x, y);
        let held = (BUTTONS.iter())
            .find(|(_, bit)| self.buttons & bit != 0)
            .map_or("none", |(name, _)| name);
        steps.push(self.mouse("mouseMoved", x, y, json!({"button": held})));
    }

    fn pointer_button(&mut self, down: bool, button: u32, steps: &mut Vec<Step>) {
        let (name, bit) = BUTTONS.get(button as usize).copied().unwrap_or(BUTTONS[0]);
        let at = (self.x, self.y, button);
        if down {
            self.clicks = if self.last_press == Some(at) {
                self.clicks + 1
            } else {
                1
            };
            self.last_press = Some(at);
            self.buttons |= bit;
        } else {
            self.buttons &= !bit;
        }
        let kind = if down {
            "mousePressed"
        } else {
            "mouseReleased"
        };
        let extra = json!({"button": name, "clickCount": self.clicks.max(1)});
        steps.push(self.mouse(kind, self.x, self.y, extra));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn call(step: &Step) -> (&'static str, &Value) {
        match step {
            Step::Call(method, params) => (method, params),
            Step::Pause(ms) => panic!("a pause of {ms} ms where a call was expected"),
        }
    }

    fn keys(steps: &[Step]) -> Vec<String> {
        steps
            .iter()
            .map(|step| {
                let (method, event) = call(step);
                assert_eq!(method, "Input.dispatchKeyEvent");
                let mut line = format!(
                    "{} {} {} {} m{}",
                    event["type"].as_str().unwrap(),
                    event["key"].as_str().unwrap(),
                    event["code"].as_str().unwrap(),
                    event["windowsVirtualKeyCode"],
                    event["modifiers"],
                );
                if let Some(text) = event.get("text") {
                    line += &format!(" text={text}");
                }
                if let Some(commands) = event.get("commands") {
                    line += &format!(" commands={commands}");
                }
                line
            })
            .collect()
    }

    #[test]
    fn a_pressed_key_reaches_the_page_as_the_key_a_person_presses_on_a_us_keyboard() {
        let table: &[(&str, &[&str])] = &[
            (
                "Enter",
                &[
                    "keyDown Enter Enter 13 m0 text=\"\\r\"",
                    "keyUp Enter Enter 13 m0",
                ],
            ),
            (
                "\u{E007}",
                &[
                    "keyDown Enter Enter 13 m0 text=\"\\r\"",
                    "keyUp Enter Enter 13 m0",
                ],
            ),
            ("Tab", &["rawKeyDown Tab Tab 9 m0", "keyUp Tab Tab 9 m0"]),
            (
                "\u{E003}",
                &[
                    "rawKeyDown Backspace Backspace 8 m0 commands=[\"deleteBackward\"]",
                    "keyUp Backspace Backspace 8 m0",
                ],
            ),
            (
                "ArrowLeft",
                &[
                    "rawKeyDown ArrowLeft ArrowLeft 37 m0 commands=[\"moveLeft\"]",
                    "keyUp ArrowLeft ArrowLeft 37 m0",
                ],
            ),
            (
                "Escape",
                &[
                    "rawKeyDown Escape Escape 27 m0",
                    "keyUp Escape Escape 27 m0",
                ],
            ),
            (
                " ",
                &["keyDown   Space 32 m0 text=\" \"", "keyUp   Space 32 m0"],
            ),
            (
                "a",
                &["keyDown a KeyA 65 m0 text=\"a\"", "keyUp a KeyA 65 m0"],
            ),
            (
                "A",
                &["keyDown A KeyA 65 m0 text=\"A\"", "keyUp A KeyA 65 m0"],
            ),
            (
                "7",
                &["keyDown 7 Digit7 55 m0 text=\"7\"", "keyUp 7 Digit7 55 m0"],
            ),
            (
                "@",
                &["keyDown @ Digit2 50 m0 text=\"@\"", "keyUp @ Digit2 50 m0"],
            ),
            (
                "?",
                &["keyDown ? Slash 191 m0 text=\"?\"", "keyUp ? Slash 191 m0"],
            ),
            ("é", &["keyDown é  0 m0 text=\"é\"", "keyUp é  0 m0"]),
        ];
        for (value, want) in table {
            assert_eq!(keys(&press(value).unwrap()), *want, "press {value:?}");
        }
        assert!(press("Enter please").is_err());
        assert!(press("").is_err());
    }

    #[test]
    fn typed_text_presses_each_printable_ascii_key_and_inserts_everything_else() {
        let steps = typing("a b");
        assert_eq!(
            keys(&steps),
            [
                "keyDown a KeyA 65 m0 text=\"a\"",
                "keyUp a KeyA 65 m0",
                "keyDown   Space 32 m0 text=\" \"",
                "keyUp   Space 32 m0",
                "keyDown b KeyB 66 m0 text=\"b\"",
                "keyUp b KeyB 66 m0",
            ]
        );
        let steps = typing("hé\nlo\u{1F600}");
        let methods: Vec<_> = steps.iter().map(|step| call(step).0).collect();
        assert_eq!(
            methods,
            [
                "Input.dispatchKeyEvent",
                "Input.dispatchKeyEvent",
                "Input.insertText",
                "Input.dispatchKeyEvent",
                "Input.dispatchKeyEvent",
                "Input.dispatchKeyEvent",
                "Input.dispatchKeyEvent",
                "Input.insertText",
            ]
        );
        assert_eq!(call(&steps[2]).1["text"], "é\n");
        assert_eq!(call(&steps[7]).1["text"], "\u{1F600}");
        assert!(typing("").is_empty());
    }

    fn perform(chain: Value, points: &[(&str, (f64, f64))]) -> Result<Vec<Step>, String> {
        let points = (points.iter())
            .map(|(id, point)| ((*id).to_owned(), *point))
            .collect();
        actions(json!({"actions": chain}).as_object().unwrap(), &points)
    }

    fn mouse(step: &Step) -> String {
        let (method, event) = call(step);
        assert_eq!(method, "Input.dispatchMouseEvent");
        let mut line = format!(
            "{} {},{} buttons={} m{}",
            event["type"].as_str().unwrap(),
            event["x"],
            event["y"],
            event["buttons"],
            event["modifiers"],
        );
        for key in ["button", "clickCount", "deltaX", "deltaY"] {
            if let Some(value) = event.get(key) {
                line += &format!(" {key}={value}");
            }
        }
        line
    }

    #[test]
    fn webdriver_actions_become_chrome_input_events_tick_by_tick() {
        let element = json!({"element-6066-11e4-a52e-4f735466cecf": "attn-element-3"});
        let cases: Vec<(&str, Value, Vec<String>)> = vec![
            (
                "a click at a point",
                json!([{"type": "pointer", "id": "mouse", "actions": [
                    {"type": "pointerMove", "x": 10, "y": 20},
                    {"type": "pointerDown", "button": 0},
                    {"type": "pointerUp", "button": 0},
                ]}]),
                vec![
                    "mouseMoved 10.0,20.0 buttons=0 m0 button=\"none\"".into(),
                    "mousePressed 10.0,20.0 buttons=1 m0 button=\"left\" clickCount=1".into(),
                    "mouseReleased 10.0,20.0 buttons=0 m0 button=\"left\" clickCount=1".into(),
                ],
            ),
            (
                "a double click, then a right click on an element, and a move from the pointer",
                json!([{"type": "pointer", "id": "mouse", "actions": [
                    {"type": "pointerMove", "x": 5, "y": 5},
                    {"type": "pointerDown"}, {"type": "pointerUp"},
                    {"type": "pointerDown"}, {"type": "pointerUp"},
                    {"type": "pointerMove", "origin": element.clone(), "x": 1, "y": -1},
                    {"type": "pointerDown", "button": 2}, {"type": "pointerUp", "button": 2},
                    {"type": "pointerMove", "origin": "pointer", "x": 4, "y": 0},
                ]}]),
                vec![
                    "mouseMoved 5.0,5.0 buttons=0 m0 button=\"none\"".into(),
                    "mousePressed 5.0,5.0 buttons=1 m0 button=\"left\" clickCount=1".into(),
                    "mouseReleased 5.0,5.0 buttons=0 m0 button=\"left\" clickCount=1".into(),
                    "mousePressed 5.0,5.0 buttons=1 m0 button=\"left\" clickCount=2".into(),
                    "mouseReleased 5.0,5.0 buttons=0 m0 button=\"left\" clickCount=2".into(),
                    "mouseMoved 101.0,199.0 buttons=0 m0 button=\"none\"".into(),
                    "mousePressed 101.0,199.0 buttons=2 m0 button=\"right\" clickCount=1".into(),
                    "mouseReleased 101.0,199.0 buttons=0 m0 button=\"right\" clickCount=1".into(),
                    "mouseMoved 105.0,199.0 buttons=0 m0 button=\"none\"".into(),
                ],
            ),
            (
                "a drag holds the button through the move",
                json!([{"type": "pointer", "id": "mouse", "actions": [
                    {"type": "pointerDown"},
                    {"type": "pointerMove", "x": 30, "y": 0},
                    {"type": "pointerUp"},
                ]}]),
                vec![
                    "mousePressed 0.0,0.0 buttons=1 m0 button=\"left\" clickCount=1".into(),
                    "mouseMoved 30.0,0.0 buttons=1 m0 button=\"left\"".into(),
                    "mouseReleased 30.0,0.0 buttons=0 m0 button=\"left\" clickCount=1".into(),
                ],
            ),
            (
                "a scroll that names no point wheels over the page, and one that names it there",
                json!([{"type": "wheel", "id": "wheel", "actions": [
                    {"type": "scroll", "deltaX": 0, "deltaY": 200},
                    {"type": "scroll", "x": 10, "y": 20, "deltaX": 5, "deltaY": 0},
                ]}]),
                vec![
                    "mouseWheel 600.0,400.0 buttons=0 m0 deltaX=0.0 deltaY=200.0".into(),
                    "mouseWheel 10.0,20.0 buttons=0 m0 deltaX=5.0 deltaY=0.0".into(),
                ],
            ),
        ];
        for (name, actions, want) in cases {
            let points = [("attn-element-3", (100.0, 200.0)), (VIEW, (600.0, 400.0))];
            let steps = perform(actions, &points).unwrap();
            assert_eq!(steps.iter().map(mouse).collect::<Vec<_>>(), want, "{name}");
        }
    }

    #[test]
    fn a_held_modifier_shapes_the_keys_and_clicks_of_its_tick_and_after() {
        let steps = perform(
            json!([
                {"type": "key", "id": "keyboard", "actions": [
                    {"type": "keyDown", "value": "\u{E03D}"},
                    {"type": "keyDown", "value": "a"},
                    {"type": "keyUp", "value": "a"},
                    {"type": "pause"},
                    {"type": "keyUp", "value": "\u{E03D}"},
                ]},
                {"type": "pointer", "id": "mouse", "actions": [
                    {"type": "pause"},
                    {"type": "pause"},
                    {"type": "pause"},
                    {"type": "pointerDown"},
                    {"type": "pause", "duration": 40},
                ]},
            ]),
            &[],
        )
        .unwrap();
        let (keyboard, rest) = steps.split_at(3);
        assert_eq!(
            keys(keyboard),
            [
                "rawKeyDown Meta MetaLeft 91 m4",
                "rawKeyDown a KeyA 65 m4 commands=[\"selectAll\"]",
                "keyUp a KeyA 65 m4",
            ]
        );
        assert_eq!(
            mouse(&rest[0]),
            "mousePressed 0.0,0.0 buttons=1 m4 button=\"left\" clickCount=1"
        );
        assert_eq!(keys(&rest[1..2]), ["keyUp Meta MetaLeft 91 m0"]);
        assert_eq!(rest[2], Step::Pause(40));
        assert_eq!(rest.len(), 3);
    }

    #[test]
    fn origins_are_listed_once_and_an_unknown_one_or_action_is_refused() {
        let element = json!({"element-6066-11e4-a52e-4f735466cecf": "attn-element-9"});
        let params = json!({"actions": [{"type": "pointer", "id": "mouse", "actions": [
            {"type": "pointerMove", "origin": element.clone()},
            {"type": "pointerMove", "origin": element.clone()},
        ]}]});
        assert_eq!(origins(params.as_object().unwrap()), ["attn-element-9"]);
        let scroll = json!({"actions": [{"type": "wheel", "actions": [
            {"type": "scroll", "deltaY": 100},
            {"type": "scroll", "deltaY": 100},
            {"type": "scroll", "x": 0, "y": 0, "deltaY": 100},
        ]}]});
        assert_eq!(origins(scroll.as_object().unwrap()), [VIEW]);
        let actions = params["actions"].clone();
        assert_eq!(
            perform(actions, &[]).unwrap_err(),
            "stale element reference: attn-element-9"
        );
        let unknown = json!([{"type": "key", "actions": [{"type": "keyDown", "value": "Hyper"}]}]);
        assert!(perform(unknown, &[]).is_err());
        let swipe = json!([{"type": "pointer", "actions": [{"type": "swipe"}]}]);
        assert_eq!(
            perform(swipe, &[]).unwrap_err(),
            "unsupported input action: swipe"
        );
    }
}
