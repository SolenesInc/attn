use rune::{Chord, GesturePhase, Key, KeyEvent, Mods, PhysicalInput, Runtime, Tx, WheelEvent};
use rune_core::input_scope::time;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::target::{Found, Target, moving_at};

/// What the app adds to the protocol: whether it is ready to be driven, its actions by id,
/// and named slices of its state.
pub trait Hooks<S>: Send + Sync + 'static {
    fn ready(&self, state: &S) -> bool;
    fn run(&self, state: &mut S, name: &str, tx: &mut Tx) -> Result<(), String>;
    /// A named slice, or `None` while it is not there yet, such as a terminal the window has
    /// not drawn.
    fn state(&self, state: &mut S, of: &str) -> Result<Option<Value>, String>;
    /// The driver is about to press, scroll or type as a person does.
    fn acted(&self) {}
}

/// Has the input inside the returned scope count as having reached the app `ago` before now.
#[expect(
    clippy::disallowed_methods,
    reason = "input arrives on the platform's monotonic clock"
)]
pub fn arrived(ago: std::time::Duration) -> time::Scope {
    time::scope(Some(std::time::Instant::now() - ago))
}

/// One request, as the scenario runner's Node client sends it.
#[derive(Clone, Debug, Deserialize)]
pub struct Request {
    #[serde(default)]
    pub id: Value,
    #[serde(default)]
    pub token: String,
    pub action: String,
    #[serde(default)]
    pub payload: Value,
}

/// One attempt at a request on the runtime.
#[derive(Debug)]
pub enum Attempt {
    Done(Value),
    /// The request waits for the screen: its element is missing, still moving, or scrolling
    /// into view. The text says what it waits for.
    Wait(String),
    Fail(String),
}

#[derive(Deserialize)]
struct Aimed {
    target: Target,
    /// Where in the element, as fractions of its box from the top left; the center by default.
    #[serde(default = "center")]
    at: (f32, f32),
}

fn center() -> (f32, f32) {
    (0.5, 0.5)
}

#[derive(Deserialize)]
struct Drag {
    #[serde(flatten)]
    from: Aimed,
    #[serde(default)]
    to: Option<Target>,
    /// Points from the start, when `to` is not given.
    #[serde(default)]
    by: Option<(f32, f32)>,
}

#[derive(Deserialize)]
struct Scroll {
    #[serde(flatten)]
    over: Aimed,
    #[serde(default)]
    dx: f32,
    #[serde(default)]
    dy: f32,
}

/// What the system clipboard holds when the person pastes: text, a PNG read from a file,
/// copied files, or several of them.
#[derive(Deserialize)]
struct Clipboard {
    #[serde(default)]
    text: String,
    image: Option<std::path::PathBuf>,
    #[serde(default)]
    files: Vec<std::path::PathBuf>,
}

/// Files a file manager drops on `target`.
#[derive(Deserialize)]
struct Dropped {
    #[serde(flatten)]
    aimed: Aimed,
    files: Vec<std::path::PathBuf>,
}

#[derive(Deserialize)]
struct Chorded {
    chord: String,
}

#[derive(Deserialize)]
struct Held {
    mods: String,
}

/// What an input method commits, as a dead key's accent does.
#[derive(Deserialize)]
struct Composed {
    text: String,
}

#[derive(Deserialize)]
struct Typed {
    text: String,
    #[serde(default)]
    target: Option<Target>,
}

#[derive(Deserialize)]
struct Named {
    name: String,
}

#[derive(Deserialize)]
struct Of {
    of: String,
    /// Waits until a row of a text slice, such as a terminal's, contains this text.
    #[serde(default)]
    includes: Option<String>,
    /// Waits until each of these fields of the slice has its value here, nested objects
    /// field by field, `{"$some": …}` an item of a list, and `{"$includes": "…"}` a text.
    #[serde(default)]
    expect: Option<Value>,
}

#[derive(Deserialize)]
struct Waited {
    target: Target,
    #[serde(default)]
    gone: bool,
}

fn parse<T: for<'de> Deserialize<'de>>(action: &str, payload: &Value) -> Result<T, Attempt> {
    serde_json::from_value(payload.clone())
        .map_err(|e| Attempt::Fail(format!("{action}: bad payload {payload}: {e}")))
}

macro_rules! args {
    ($action:expr, $payload:expr) => {
        match parse($action, $payload) {
            Ok(args) => args,
            Err(fail) => return fail,
        }
    };
}

/// The accessibility tree of the last frame, as the protocol sends it.
pub fn tree<S>(rt: &Runtime<S>) -> Value {
    serde_json::from_str(&rt.accessibility_json().to_string())
        .expect("Rune prints its tree as JSON")
}

/// Runs one attempt at `action` on the runtime. Input it queues is handled by the host before
/// the next inspection; a pointer action's receipt says which element the press landed on.
pub fn act<S: 'static>(
    rt: &mut Runtime<S>,
    hooks: &dyn Hooks<S>,
    action: &str,
    payload: &Value,
) -> Attempt {
    match action {
        "ping" => Attempt::Done(json!({"pong": true, "frontendReady": hooks.ready(&rt.state)})),
        "tree" => Attempt::Done(tree(rt)),
        "at_rest" => {
            let leaving: Vec<String> = rt
                .elements()
                .into_iter()
                .filter(|e| e.exiting)
                .map(|e| e.key.unwrap_or(e.path))
                .collect();
            if rt.animating || !leaving.is_empty() {
                Attempt::Wait(format!(
                    "the window to stop moving, with {leaving:?} still leaving"
                ))
            } else {
                Attempt::Done(json!({}))
            }
        }
        "find" => {
            let Aimed { target, .. } = args!(action, payload);
            Attempt::Done(serde_json::to_value(target.find(rt)).unwrap_or(Value::Null))
        }
        "wait" => {
            let Waited { target, gone } = args!(action, payload);
            match (target.find(rt), gone) {
                (None, true) => Attempt::Done(Value::Null),
                (Some(_), true) => Attempt::Wait(format!("{target:?} to go")),
                (Some(found), false) if !found.moving => Attempt::Done(json!(found)),
                (None, false) => Attempt::Wait(format!("{target:?} to appear")),
                (_, false) => Attempt::Wait(format!("{target:?} to stop moving")),
            }
        }
        "press" | "double_press" => {
            let aimed: Aimed = args!(action, payload);
            let presses = if action == "press" { 1 } else { 2 };
            pointer(rt, &aimed, |rt, (x, y)| {
                hooks.acted();
                rt.pointer_move(x, y);
                for _ in 0..presses {
                    rt.pointer_down(x, y);
                    rt.pointer_up(x, y);
                }
            })
        }
        "hover" => {
            let aimed: Aimed = args!(action, payload);
            pointer(rt, &aimed, |rt, (x, y)| rt.pointer_move(x, y))
        }
        "drag" => {
            let drag: Drag = args!(action, payload);
            let end = match (&drag.to, drag.by) {
                (Some(to), _) => match to
                    .find(rt)
                    .filter(|f| !f.moving)
                    .and_then(|f| f.point(center()))
                {
                    Some(end) => Some(end),
                    None => return Attempt::Wait(format!("{to:?} to show and stop moving")),
                },
                (None, Some(_)) => None,
                (None, None) => return Attempt::Fail("drag: give `to` or `by`".into()),
            };
            pointer(rt, &drag.from, |rt, (x, y)| {
                let (ex, ey) = end.unwrap_or_else(|| {
                    let (dx, dy) = drag.by.unwrap_or_default();
                    (x + dx, y + dy)
                });
                hooks.acted();
                rt.pointer_move(x, y);
                rt.pointer_down(x, y);
                rt.pointer_move((x + ex) / 2.0, (y + ey) / 2.0);
                rt.pointer_move(ex, ey);
                rt.pointer_up(ex, ey);
            })
        }
        "scroll" => {
            let scroll: Scroll = args!(action, payload);
            pointer(rt, &scroll.over, |rt, (x, y)| {
                hooks.acted();
                rt.wheel_event(
                    WheelEvent::new(-scroll.dx, -scroll.dy)
                        .at(x, y)
                        .phase(GesturePhase::Ended),
                );
            })
        }
        "key" => {
            let Chorded { chord } = args!(action, payload);
            match Chord::parse(&chord)
                .map_err(|e| e.to_string())
                .and_then(|c| crate::key_event(&c, rt.key_platform()))
            {
                Ok(ev) => {
                    hooks.acted();
                    rt.key(ev);
                    Attempt::Done(json!({"handled": true}))
                }
                Err(why) => Attempt::Fail(format!("key: {chord:?}: {why}")),
            }
        }
        "paste" => {
            let Clipboard { text, image, files } = args!(action, payload);
            let mut content = rune::ClipboardContent::new(text).with_files(files);
            if let Some(path) = image {
                let image = std::fs::read(&path)
                    .ok()
                    .and_then(rune::ClipboardImage::from_png);
                let Some(image) = image else {
                    return Attempt::Fail(format!(
                        "paste: {} is not a readable PNG",
                        path.display()
                    ));
                };
                content = content.with_image(image);
            }
            rt.paste_content(content);
            Attempt::Done(json!({"pasted": true}))
        }
        "drop" => {
            let Dropped { aimed, files } = args!(action, payload);
            pointer(rt, &aimed, |rt, point| rt.drop_files(files, Some(point)))
        }
        "hold" => {
            let Held { mods } = args!(action, payload);
            match crate::chord::held_mods(&mods, rt.key_platform()) {
                Ok(held) => {
                    rt.physical_input(PhysicalInput::Modifiers(held));
                    Attempt::Done(json!({"held": mods}))
                }
                Err(why) => Attempt::Fail(format!("hold: {mods:?}: {why}")),
            }
        }
        "type" => {
            let Typed { text, target } = args!(action, payload);
            if let Some(target) = target {
                let Some(found) = target.find(rt) else {
                    return Attempt::Wait(format!("{target:?} to appear"));
                };
                if !rt.elements()[found.index].focused {
                    let aimed = Aimed {
                        target,
                        at: center(),
                    };
                    return match pointer(rt, &aimed, |rt, (x, y)| {
                        rt.pointer_down(x, y);
                        rt.pointer_up(x, y);
                    }) {
                        Attempt::Done(_) => Attempt::Wait("the field to take focus".into()),
                        other => other,
                    };
                }
            }
            hooks.acted();
            let _arrival = arrived(std::time::Duration::ZERO);
            for c in text.chars() {
                rt.key(KeyEvent {
                    key: Key::Text(c.to_string()),
                    mods: Mods::default(),
                });
            }
            Attempt::Done(json!({"handled": true}))
        }
        "compose" => {
            let Composed { text } = args!(action, payload);
            rt.ime(rune::Ime::Commit(text));
            Attempt::Done(json!({"handled": true}))
        }
        "run" => {
            let Named { name } = args!(action, payload);
            let mut result = Ok(());
            rt.update(|state, tx| result = hooks.run(state, &name, tx));
            match result {
                Ok(()) => Attempt::Done(json!({"handled": true})),
                Err(why) => Attempt::Fail(format!("run {name:?}: {why}")),
            }
        }
        "state" => {
            let Of {
                of,
                includes,
                expect,
            } = args!(action, payload);
            let waits = includes.is_some() || expect.is_some();
            match hooks.state(&mut rt.state, &of) {
                Err(why) => Attempt::Fail(format!("state {of:?}: {why}")),
                Ok(None) if waits => Attempt::Wait(format!("state {of:?} to be there")),
                Ok(None) => Attempt::Fail(format!("state {of:?} is not there yet")),
                Ok(Some(value)) => {
                    if let Some(text) = &includes {
                        if rows(&value).is_none() {
                            return Attempt::Fail(format!(
                                "state {of:?} is not text, so `includes` would match its words in any field; wait with `expect` on the fields the step asserts, `{{\"$some\": {{…}}}}` for an item of a list and `{{\"$includes\": \"…\"}}` for a text"
                            ));
                        }
                        if !holds(&value, text) {
                            return Attempt::Wait(format!("state {of:?} to include {text:?}"));
                        }
                    }
                    if let Some(expected) = &expect
                        && !agrees(&value, expected)
                    {
                        return Attempt::Wait(format!(
                            "state {of:?} to agree with {expected}; it reads {value}"
                        ));
                    }
                    Attempt::Done(value)
                }
            }
        }
        other => Attempt::Fail(format!(
            "unknown action {other:?}; actions: ping, tree, find, wait, press, hover, drag, scroll, key, hold, type, run, state, native_windows, drawn, shot, set_window_bounds"
        )),
    }
}

/// Whether each field `expect` names has its value in `value`, objects field by field, arrays
/// item by item, `{"$some": item}` by any item of an array, `{"$includes": text}` by a string
/// that contains the text, and numbers by value, as a JSON client that writes `1` for `1.0`
/// means them.
fn agrees(value: &Value, expect: &Value) -> bool {
    match (value, operator(expect)) {
        (Value::Array(have), Some(("$some", item))) => return have.iter().any(|h| agrees(h, item)),
        (Value::String(have), Some(("$includes", Value::String(text)))) => {
            return have.contains(text.as_str());
        }
        (_, Some(_)) => return false,
        (_, None) => {}
    }
    match (value, expect) {
        (Value::Object(have), Value::Object(want)) => want
            .iter()
            .all(|(k, w)| have.get(k).is_some_and(|h| agrees(h, w))),
        (Value::Array(have), Value::Array(want)) => {
            have.len() == want.len() && have.iter().zip(want).all(|(h, w)| agrees(h, w))
        }
        (Value::Number(have), Value::Number(want)) => have.as_f64() == want.as_f64(),
        _ => value == expect,
    }
}

fn operator(expect: &Value) -> Option<(&str, &Value)> {
    match expect {
        Value::Object(fields) if fields.len() == 1 => fields
            .iter()
            .next()
            .filter(|(name, _)| name.starts_with('$'))
            .map(|(name, operand)| (name.as_str(), operand)),
        _ => None,
    }
}

/// The rows of a text slice: one string, or a list of strings.
fn rows(value: &Value) -> Option<Vec<&str>> {
    match value {
        Value::String(s) => Some(vec![s.as_str()]),
        Value::Array(items) => items.iter().map(Value::as_str).collect(),
        _ => None,
    }
}

fn holds(value: &Value, text: &str) -> bool {
    rows(value).is_some_and(|rows| rows.iter().any(|row| row.contains(text)))
}

/// Aims at the element once it shows and stops moving, scrolling it into view first when
/// its ancestors clip it out, then sends `input` there and receipts where it landed.
fn pointer<S: 'static>(
    rt: &mut Runtime<S>,
    aimed: &Aimed,
    input: impl FnOnce(&mut Runtime<S>, (f32, f32)),
) -> Attempt {
    let Some(found) = aimed.target.find(rt) else {
        return Attempt::Wait(format!("{:?} to appear", aimed.target));
    };
    if found.moving {
        return Attempt::Wait(format!("{:?} to stop moving", aimed.target));
    }
    let Some(point) = found.point(aimed.at) else {
        return scroll_into_view(rt, &found);
    };
    if !found.drawn_at(rt, point) {
        return Attempt::Wait(format!("{:?} to show", aimed.target));
    }
    let (landed, matched) = Target::landed(rt, &found, point);
    if !matched && moving_at(rt, point) {
        return Attempt::Wait(format!(
            "{:?} to be uncovered by {}, which still moves",
            aimed.target,
            landed.unwrap_or_default()
        ));
    }
    input(rt, point);
    Attempt::Done(json!({
        "handled": true,
        "matched": matched,
        "landed": landed,
        "target": found,
    }))
}

/// Asks the window to scroll the element into view through every scroll view around it.
fn scroll_into_view<S: 'static>(rt: &mut Runtime<S>, found: &Found) -> Attempt {
    let elements = rt.elements();
    let shown =
        std::iter::successors(elements[found.index].parent, |&i| elements[i].parent).any(|p| {
            let [_, _, w, h] = elements[p].visible;
            w > 0.0 && h > 0.0
        });
    if !shown {
        return Attempt::Fail(format!(
            "{:?} is laid out but nothing of it shows",
            found.key
        ));
    }
    let views: Vec<String> =
        std::iter::successors(elements[found.index].parent, |&i| elements[i].parent)
            .filter(|&i| elements[i].scroll_axes.contains(&true))
            .map(|i| elements[i].path.clone())
            .collect();
    let Some((_, inner)) = views.split_last() else {
        return Attempt::Fail(format!(
            "{:?} is outside its scroll view and does not scroll into view",
            found.key.as_deref().unwrap_or(&found.path)
        ));
    };
    rt.update(|_, tx| {
        for path in std::iter::once(&found.drawn_by).chain(inner) {
            tx.scroll_into_view(path.clone());
        }
    });
    Attempt::Wait("the element to scroll into view".into())
}

#[cfg(test)]
mod tests {
    use rune::{Cx, El, Env, Link, ScrollSpec, Spring, col, el, row, text};

    use super::*;

    struct Hooksless;

    impl Hooks<bool> for Hooksless {
        fn ready(&self, _: &bool) -> bool {
            true
        }

        fn run(&self, _: &mut bool, name: &str, _: &mut Tx) -> Result<(), String> {
            Err(format!("no action {name}"))
        }

        fn state(&self, _: &mut bool, of: &str) -> Result<Option<Value>, String> {
            Err(format!("no slice {of}"))
        }
    }

    fn view(cleared: &bool, _: &mut Cx<bool>) -> El {
        el().w(200.0)
            .h(40.0)
            .child(
                el().key("button")
                    .w(40.0)
                    .h(20.0)
                    .on_press(|_: &mut bool| {}),
            )
            .child(
                el().key("cover")
                    .w(40.0)
                    .h(20.0)
                    .absolute(0.0, 0.0)
                    .on_press(|_: &mut bool| {})
                    .offset(if *cleared { 120.0 } else { 0.0 }, 0.0)
                    .offset_motion(Spring::new(0.4, 0.0)),
            )
    }

    #[test]
    fn an_expectation_agrees_with_the_fields_it_names_and_its_operators() {
        let window = json!({
            "on_screen": "s1",
            "keyboard": {"pane": "p1"},
            "notice": "This tile has 400px, so it moved beside instead.",
            "panes": [{"id": "p1", "size": [80, 24]}, {"id": "p2", "size": [40, 12]}],
        });
        for (expect, agreed) in [
            (json!({"on_screen": "s1", "keyboard": {"pane": "p1"}}), true),
            (json!({"keyboard": {"pane": "p2"}}), false),
            (json!({"notice": {"$includes": "moved beside"}}), true),
            (json!({"notice": {"$includes": "stacked"}}), false),
            (json!({"on_screen": {"$some": "s1"}}), false),
            (
                json!({"panes": {"$some": {"id": "p2", "size": [40, 12]}}}),
                true,
            ),
            (
                json!({"panes": {"$some": {"id": "p2", "size": [12, 40]}}}),
                false,
            ),
            (json!({"panes": [{"id": "p1"}]}), false),
            (json!({"notice": {"$unknown": "x"}}), false),
        ] {
            assert_eq!(agrees(&window, &expect), agreed, "{expect}");
        }
    }

    #[test]
    fn a_press_waits_while_what_covers_its_target_still_moves_away() {
        let mut rt = Runtime::new(false, view, (200.0, 40.0), Env::default());
        rt.frame(0.0);
        rt.update(|cleared, _| *cleared = true);
        rt.frame(0.016);
        let press = json!({"target": {"key": "button"}});

        let early = act(&mut rt, &Hooksless, "press", &press);
        assert!(matches!(early, Attempt::Wait(_)), "{early:?}");

        rt.frame(3.0);
        let Attempt::Done(receipt) = act(&mut rt, &Hooksless, "press", &press) else {
            panic!("the press did not land once the cover stopped");
        };
        assert_eq!(receipt["matched"], true, "{receipt}");
    }

    fn told(_: &bool, _: &mut Cx<bool>) -> El {
        let layer = || el().absolute(0.0, 0.0).w_full().h_full();
        el().w(200.0)
            .h(40.0)
            .child(
                el().key("button")
                    .w(40.0)
                    .h(20.0)
                    .on_press(|pressed: &mut bool| *pressed = true),
            )
            .child(layer().child(text("Saved").role("status")))
    }

    #[test]
    fn a_press_under_a_status_drawn_over_the_window_lands_on_its_target() {
        let mut rt = Runtime::new(false, told, (200.0, 40.0), Env::default());
        rt.frame(0.0);
        let press = json!({"target": {"key": "button"}});

        let Attempt::Done(receipt) = act(&mut rt, &Hooksless, "press", &press) else {
            panic!("the press did not reach the button");
        };
        rt.frame(0.016);
        assert_eq!(receipt["matched"], true, "{receipt}");
        assert!(rt.state, "the button was pressed");
    }

    fn letter(_: &bool, _: &mut Cx<bool>) -> El {
        const LETTER: &str = "Continue from the receipt.";
        el().w(300.0).h(40.0).child(
            text(LETTER)
                .key("letter")
                .link(Link::new(14..25, "s-receipt"))
                .on_link(|followed: &mut bool, _: &str, _: &mut Tx| *followed = true),
        )
    }

    #[test]
    fn a_press_on_a_link_in_a_text_lands_on_the_link_and_follows_it() {
        let mut rt = Runtime::new(false, letter, (300.0, 40.0), Env::default());
        rt.frame(0.0);
        let press = json!({"target": {"role": "link", "name": "the receipt"}});

        let Attempt::Done(receipt) = act(&mut rt, &Hooksless, "press", &press) else {
            panic!("the press did not reach the link");
        };
        rt.frame(0.016);
        assert_eq!(receipt["matched"], true, "{receipt}");
        assert!(rt.state, "the link was followed");
    }

    fn tall_section(_: &bool, _: &mut Cx<bool>) -> El {
        col()
            .h(200.0)
            .scroll(ScrollSpec {
                stick_bottom: false,
            })
            .child(
                col().key("section").child(col().h(600.0)).child(
                    row()
                        .role("button")
                        .label("Save")
                        .h(20.0)
                        .on_press(|saved: &mut bool| *saved = true)
                        .child(text("Save")),
                ),
            )
    }

    #[test]
    fn a_press_by_role_scrolls_an_unkeyed_button_into_view_inside_a_keyed_section_taller_than_its_scroll_view()
     {
        let mut rt = Runtime::new(false, tall_section, (300.0, 200.0), Env::default());
        rt.frame(0.0);
        let press = json!({"target": {"role": "button", "name": "Save"}});

        let mut attempt = act(&mut rt, &Hooksless, "press", &press);
        for frame in 1..20 {
            let Attempt::Wait(_) = attempt else { break };
            rt.frame(frame as f64 * 0.016);
            attempt = act(&mut rt, &Hooksless, "press", &press);
        }
        let Attempt::Done(receipt) = attempt else {
            panic!("the press never landed: {attempt:?}");
        };
        rt.frame(1.0);
        assert_eq!(receipt["matched"], true, "{receipt}");
        assert!(rt.state, "the button was pressed");
    }

    #[test]
    fn a_role_and_name_the_tree_prints_find_an_option_and_the_first_that_shows_wins() {
        fn options(_: &bool, _: &mut Cx<bool>) -> El {
            col()
                .child(
                    col()
                        .h(20.0)
                        .scroll(ScrollSpec {
                            stick_bottom: false,
                        })
                        .child(col().h(40.0))
                        .child(
                            row()
                                .role("option")
                                .on_press(|_: &mut bool| {})
                                .child(text("Notebook")),
                        ),
                )
                .child(
                    row()
                        .role("option")
                        .on_press(|picked: &mut bool| *picked = true)
                        .child(text("Notebook")),
                )
        }
        let mut rt = Runtime::new(false, options, (300.0, 200.0), Env::default());
        rt.frame(0.0);
        let press = json!({"target": {"role": "list-box-option", "name": "Notebook"}});

        let Attempt::Done(receipt) = act(&mut rt, &Hooksless, "press", &press) else {
            panic!("the press did not reach the option");
        };
        rt.frame(0.016);
        assert_eq!(receipt["target"]["role"], "list-box-option", "{receipt}");
        assert!(rt.state, "the option that shows was pressed");
    }

    #[test]
    fn a_press_by_a_key_two_elements_share_lands_on_the_one_that_shows() {
        fn twice(_: &bool, _: &mut Cx<bool>) -> El {
            col()
                .child(
                    col()
                        .h(20.0)
                        .scroll(ScrollSpec {
                            stick_bottom: false,
                        })
                        .child(col().h(40.0))
                        .child(el().key("save").w(40.0).h(20.0).on_press(|_: &mut bool| {})),
                )
                .child(
                    el().key("save")
                        .w(40.0)
                        .h(20.0)
                        .on_press(|saved: &mut bool| *saved = true),
                )
        }
        let mut rt = Runtime::new(false, twice, (300.0, 200.0), Env::default());
        rt.frame(0.0);

        let Attempt::Done(receipt) = act(
            &mut rt,
            &Hooksless,
            "press",
            &json!({"target": {"key": "save"}}),
        ) else {
            panic!("the press did not land");
        };
        rt.frame(0.016);
        assert_eq!(receipt["matched"], true, "{receipt}");
        assert!(rt.state, "the save that shows was pressed");
    }
}
