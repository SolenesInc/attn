#[expect(
    dead_code,
    reason = "shared test harness module; each integration test uses a subset"
)]
mod world;

use std::collections::BTreeMap;
use std::sync::{Mutex, MutexGuard};

use attn_tile::store::Change;
use attn_tile::{Body, Data, Fields};
use rune::{Key, KeyEvent, Mods};
use world::{Window, World};

const BOARD: &str = r#"
local ui = require("@rune/ui")
return {
	render = function()
		return ui.col({ grow = 1 }, { ui.surface({ from = "board" }) })
	end,
}
"#;

fn map(fields: &[(&str, Data)]) -> Data {
    Data::Map(
        fields
            .iter()
            .map(|(k, v)| ((*k).to_owned(), v.clone()))
            .collect(),
    )
}

fn at(id: &str) -> Vec<String> {
    ["kanban", "board", "nodes", id].map(str::to_owned).to_vec()
}

fn node(id: &str, kind: &str, parent: &str, position: &str, props: Data) -> Change {
    Change::put(
        at(id),
        map(&[
            ("k", Data::from(kind)),
            ("p", props),
            ("parent", Data::from(parent)),
            ("at", Data::from(position)),
        ]),
    )
}

fn text(id: &str, parent: &str, position: &str, said: &str) -> Change {
    node(
        id,
        "text",
        parent,
        position,
        map(&[("text", Data::from(said))]),
    )
}

fn card(id: &str, parent: &str, position: &str, title: &str) -> Vec<Change> {
    vec![
        node(
            id,
            "card",
            parent,
            position,
            map(&[("drag", Data::Bool(true))]),
        ),
        text(&format!("{id}.t"), id, "a", title),
    ]
}

fn column(id: &str, position: &str, head: &str) -> Change {
    node(
        id,
        "col",
        "main",
        position,
        map(&[("head", Data::from(head)), ("drop", Data::from("move"))]),
    )
}

fn field(value: &str) -> Change {
    node(
        "todo.new",
        "field",
        "todo",
        "z",
        map(&[
            ("placeholder", Data::from("Add card")),
            ("value", Data::from(value)),
            ("actions", map(&[("submit", Data::from("add"))])),
        ]),
    )
}

fn start() -> Vec<Change> {
    let mut changes = vec![
        node("main", "row", "", "a", map(&[])),
        column("todo", "a", "Todo"),
        column("doing", "b", "Doing"),
    ];
    changes.extend(card("c1", "todo", "a", "Write the changelog"));
    changes.extend(card("c2", "todo", "b", "Fix the flaky test"));
    changes.extend(card("c3", "todo", "c", "Ship it"));
    changes.push(field(""));
    changes
}

fn end() -> Vec<Change> {
    let mut changes = vec![
        node("main", "row", "", "a", map(&[])),
        column("todo", "a", "Todo"),
        column("doing", "b", "Doing"),
    ];
    changes.extend(card("c1", "todo", "a", "Write the release notes"));
    changes.extend(card("c2", "doing", "a", "Fix the flaky test"));
    changes.push(field(""));
    changes
}

fn fields(world: &mut World) -> &mut Fields {
    world.scripts.fields_mut()
}

fn boards(names: &[&str]) -> Window {
    boards_sized(names, world::CELL)
}

fn boards_sized(names: &[&str], cell: (f32, f32)) -> Window {
    let screens: Vec<(&str, &str)> = names.iter().map(|name| (*name, BOARD)).collect();
    Window::module_screens("kanban", &screens, cell, |world| {
        world.scripts.keep_fields(fields);
    })
}

fn apply(window: &mut Window, changes: Vec<Change>) {
    window.update(|world| world.scripts.apply(changes));
    window.frames(3);
}

fn said(window: &Window) -> String {
    window.rt.accessibility_json().to_string()
}

#[test]
fn a_surface_built_from_changes_draws_as_the_same_surface_built_whole() {
    let mut changed = boards(&["board"]);
    apply(&mut changed, start());
    assert!(said(&changed).contains("Ship it"), "{}", said(&changed));
    let put = |path: [&str; 5], value: &str| {
        Change::put(path.map(str::to_owned).to_vec(), Data::from(value))
    };
    apply(
        &mut changed,
        vec![Change::put(
            ["kanban", "board", "nodes", "c1.t", "p", "text"]
                .map(str::to_owned)
                .to_vec(),
            Data::from("Write the release notes"),
        )],
    );
    apply(
        &mut changed,
        vec![
            put(["kanban", "board", "nodes", "c2", "parent"], "doing"),
            put(["kanban", "board", "nodes", "c2", "at"], "a"),
        ],
    );
    apply(&mut changed, vec![Change::remove(at("c3.t"))]);
    apply(&mut changed, vec![Change::remove(at("c3"))]);

    let mut whole = boards(&["board"]);
    apply(&mut whole, end());

    let drawn = said(&changed);
    assert!(!drawn.contains("Ship it"), "{drawn}");
    assert!(drawn.contains("Write the release notes"), "{drawn}");
    let doing = drawn.find("Doing").expect("the Doing column is drawn");
    let moved = drawn
        .find("Fix the flaky test")
        .expect("the moved card is drawn");
    assert!(moved > doing, "the moved card is under Doing: {drawn}");
    assert_eq!(drawn, said(&whole));
}

fn input<'a>(node: &'a serde_json::Value, key: &str) -> Option<&'a serde_json::Value> {
    if node["role"] == "text-input" && node["key"] == key {
        return Some(node);
    }
    node["children"]
        .as_array()?
        .iter()
        .find_map(|child| input(child, key))
}

/// The text the field `id` of `tile` draws, and whether it holds the keyboard.
fn drawn_field(window: &Window, tile: &str, id: &str) -> (String, bool) {
    let tree = window.tree();
    let name = format!("{tile}/kanban.board/{id}");
    let node = input(&tree, &name).unwrap_or_else(|| panic!("no field {name}"));
    let focused = node["states"]
        .as_array()
        .is_some_and(|s| s.iter().any(|s| s == "focused"));
    (
        node["value"].as_str().unwrap_or_default().to_owned(),
        focused,
    )
}

/// The text the field of `tile` draws, and whether it holds the keyboard.
fn drawn_input(window: &Window, tile: &str) -> (String, bool) {
    drawn_field(window, tile, "todo.new")
}

/// Rune keeps one drag for the whole process, across windows, so tests that press or drag take
/// turns, as Rune's own drag tests do.
static POINTER: Mutex<()> = Mutex::new(());

fn pointer() -> MutexGuard<'static, ()> {
    POINTER
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn press_at(window: &mut Window, key: &str) {
    let (x, y) = window
        .rt
        .find(key)
        .unwrap_or_else(|| panic!("{key} is drawn: {}", said(window)));
    window.rt.pointer_down(x, y);
    window.rt.pointer_up(x, y);
    window.frames(2);
}

fn type_text(window: &mut Window, text: &str) {
    for c in text.chars() {
        window.rt.key(KeyEvent {
            key: Key::Text(c.to_string()),
            mods: Mods::default(),
        });
        window.frames(1);
    }
    window.frames(1);
}

fn end_of_line(window: &mut Window) {
    window.rt.key(KeyEvent {
        key: Key::End,
        mods: Mods::default(),
    });
    window.frames(1);
}

#[test]
fn two_tiles_of_one_surface_keep_their_own_focus_and_typed_text() {
    let _turn = pointer();
    let mut window = boards(&["left", "right"]);
    apply(&mut window, start());

    press_at(&mut window, "left/kanban.board/todo.new");
    type_text(&mut window, "left card");
    assert_eq!(drawn_input(&window, "left"), ("left card".to_owned(), true));
    assert_eq!(
        drawn_input(&window, "right"),
        (String::new(), false),
        "the right tile's field holds nothing"
    );

    press_at(&mut window, "right/kanban.board/todo.new");
    type_text(&mut window, "right");
    assert_eq!(drawn_input(&window, "right"), ("right".to_owned(), true));
    assert_eq!(
        drawn_input(&window, "left"),
        ("left card".to_owned(), false),
        "the left tile keeps its text and loses the keyboard"
    );
}

#[test]
fn a_field_keeps_the_persons_text_when_the_program_sets_its_value_while_they_type() {
    let _turn = pointer();
    let mut window = boards(&["board"]);
    apply(&mut window, start());
    apply(&mut window, vec![field("from the program")]);
    assert_eq!(drawn_input(&window, "board").0, "from the program");

    press_at(&mut window, "board/kanban.board/todo.new");
    end_of_line(&mut window);
    type_text(&mut window, " and me");
    apply(&mut window, vec![field("changed by the program")]);

    assert_eq!(
        drawn_input(&window, "board"),
        ("from the program and me".to_owned(), true)
    );
}

#[test]
fn a_field_takes_the_programs_value_only_while_the_person_is_not_in_it() {
    let _turn = pointer();
    let mut window = boards(&["board"]);
    apply(&mut window, start());
    apply(&mut window, vec![field("first")]);
    press_at(&mut window, "board/kanban.board/todo.new");

    apply(&mut window, vec![field("second")]);
    assert_eq!(drawn_input(&window, "board"), ("first".to_owned(), true));

    let (x, y, _, _) = bounds(&window, "board/kanban.board/todo");
    window.rt.pointer_down(x + 4.0, y + 4.0);
    window.rt.pointer_up(x + 4.0, y + 4.0);
    window.frames(3);
    assert_eq!(drawn_input(&window, "board"), ("second".to_owned(), false));
}

fn press_return(window: &mut Window) {
    press_key(window, Key::Enter);
}

#[test]
fn a_field_takes_the_programs_new_value_after_submit_or_removal() {
    let _turn = pointer();
    let mut window = boards(&["board"]);
    let details_field = |value: &str| {
        node(
            "details.title",
            "field",
            "doing",
            "z",
            map(&[
                ("placeholder", Data::from("Title")),
                ("value", Data::from(value)),
                ("actions", map(&[("submit", Data::from("rename"))])),
            ]),
        )
    };
    let mut changes = start();
    changes.push(details_field("Write the changelog"));
    apply(&mut window, changes);
    assert_eq!(
        drawn_field(&window, "board", "details.title"),
        ("Write the changelog".to_owned(), false)
    );

    press_at(&mut window, "board/kanban.board/details.title");
    end_of_line(&mut window);
    type_text(&mut window, "!");
    press_return(&mut window);
    let mut runs = calls(&mut window);
    assert_eq!(runs.len(), 1);
    let run = runs.remove(0);
    assert_eq!(run.command, "rename");
    let Data::Map(args) = &run.args else {
        panic!("args are a map: {:?}", run.args)
    };
    assert_eq!(args.get("text"), Some(&Data::from("Write the changelog!")));

    window.update(|_| run.outcome.ok());
    window.frames(3);

    let (x, y, _, _) = bounds(&window, "board/kanban.board/todo");
    window.rt.pointer_down(x + 4.0, y + 4.0);
    window.rt.pointer_up(x + 4.0, y + 4.0);
    window.frames(2);
    apply(&mut window, vec![details_field("Fix the flaky test")]);
    assert_eq!(
        drawn_field(&window, "board", "details.title"),
        ("Fix the flaky test".to_owned(), false),
        "after a submitted edit, opening another card shows that card's title"
    );

    press_at(&mut window, "board/kanban.board/details.title");
    press_return(&mut window);
    let mut runs = calls(&mut window);
    assert_eq!(runs.len(), 1);
    let run = runs.remove(0);
    let Data::Map(args) = &run.args else {
        panic!("args are a map: {:?}", run.args)
    };
    assert_eq!(
        args.get("text"),
        Some(&Data::from("Fix the flaky test")),
        "Return on the second card does not rewrite it with the first card's title"
    );
    window.update(|_| run.outcome.ok());
    window.frames(2);

    end_of_line(&mut window);
    type_text(&mut window, " v2");
    press_return(&mut window);
    let mut runs = calls(&mut window);
    assert_eq!(runs.len(), 1);
    let run = runs.remove(0);
    type_text(&mut window, " draft");
    window.update(|_| run.outcome.ok());
    window.frames(3);
    window.rt.pointer_down(x + 4.0, y + 4.0);
    window.rt.pointer_up(x + 4.0, y + 4.0);
    window.frames(2);
    apply(&mut window, vec![details_field("Fix the flaky test v2")]);
    assert_eq!(
        drawn_field(&window, "board", "details.title"),
        ("Fix the flaky test v2 draft".to_owned(), false),
        "typing added while a submit was in flight is not overwritten on ok"
    );

    apply(&mut window, vec![Change::remove(at("details.title"))]);
    apply(&mut window, vec![details_field("Ship it")]);
    assert_eq!(
        drawn_field(&window, "board", "details.title"),
        ("Ship it".to_owned(), false),
        "removing a field node forgets its unsubmitted text"
    );
}

fn backspace(window: &mut Window, times: usize) {
    for _ in 0..times {
        window.rt.key(KeyEvent {
            key: Key::Backspace,
            mods: Mods::default(),
        });
        window.frames(1);
    }
}

fn the_only_call(window: &mut Window) -> attn_tile::Called {
    let mut runs = calls(window);
    assert_eq!(runs.len(), 1, "one call waits: {runs:?}");
    runs.remove(0)
}

fn answer(window: &mut Window, run: attn_tile::Called, give: impl FnOnce(attn_tile::Outcome)) {
    window.update(|_| give(run.outcome));
    window.frames(3);
}

fn clearing_entry() -> Change {
    node(
        "entry",
        "field",
        "f",
        "a",
        map(&[
            ("clears", Data::Bool(true)),
            ("actions", map(&[("submit", Data::from("send"))])),
        ]),
    )
}

fn clearing_form() -> Vec<Change> {
    vec![
        node("f", "form", "", "a", map(&[("submit", Data::from("Read"))])),
        clearing_entry(),
    ]
}

/// What a press on the form `f` of `tile` sends now.
fn form_values(window: &mut Window, tile: &str) -> BTreeMap<String, Data> {
    press_at(window, &format!("{tile}/kanban.board/f.submit"));
    let run = the_only_call(window);
    let values = values_of(&run);
    answer(window, run, attn_tile::Outcome::ok);
    values
}

fn values_of(run: &attn_tile::Called) -> BTreeMap<String, Data> {
    let Data::Map(args) = &run.args else {
        panic!("args are a map: {:?}", run.args)
    };
    let Some(Data::Map(values)) = args.get("values") else {
        panic!("a submission carries values: {args:?}")
    };
    values.clone()
}

#[test]
fn a_field_that_clears_keeps_what_the_person_typed_after_the_submission_that_the_answer_is_for() {
    let _turn = pointer();
    let mut window = boards(&["board"]);
    apply(&mut window, clearing_form());

    press_at(&mut window, "board/kanban.board/entry");
    type_text(&mut window, "First");
    press_return(&mut window);
    let first = the_only_call(&mut window);
    backspace(&mut window, "First".len());
    type_text(&mut window, "Second");
    answer(&mut window, first, attn_tile::Outcome::ok);
    assert_eq!(
        drawn_field(&window, "board", "entry"),
        ("Second".to_owned(), true),
        "the answer to First leaves Second"
    );
    assert_eq!(
        form_values(&mut window, "board").get("entry"),
        Some(&Data::from("Second"))
    );

    let refused = |outcome: attn_tile::Outcome| outcome.refused("Not now");
    let unknown = |outcome: attn_tile::Outcome| outcome.unknown(Some("Not now".to_owned()));
    let failures: [fn(attn_tile::Outcome); 2] = [refused, unknown];
    for give in failures {
        press_at(&mut window, "board/kanban.board/entry");
        end_of_line(&mut window);
        press_return(&mut window);
        let run = the_only_call(&mut window);
        type_text(&mut window, "+");
        let typed = drawn_field(&window, "board", "entry").0;
        answer(&mut window, run, give);
        assert_eq!(drawn_field(&window, "board", "entry").0, typed);
        assert!(said(&window).contains("Not now"), "{}", said(&window));
        assert_eq!(
            form_values(&mut window, "board").get("entry"),
            Some(&Data::from(typed.as_str()))
        );
    }

    press_at(&mut window, "board/kanban.board/entry");
    press_return(&mut window);
    let last = the_only_call(&mut window);
    answer(&mut window, last, attn_tile::Outcome::ok);
    assert_eq!(
        drawn_field(&window, "board", "entry").0,
        "",
        "an ok empties a field that nobody typed in since"
    );
    assert_eq!(
        form_values(&mut window, "board").get("entry"),
        Some(&Data::from(""))
    );
}

#[test]
fn an_answer_reaches_only_the_drawing_and_the_node_that_sent_the_submission() {
    let _turn = pointer();
    let mut window = boards(&["left", "right"]);
    apply(&mut window, clearing_form());
    press_at(&mut window, "right/kanban.board/entry");
    type_text(&mut window, "First");
    press_at(&mut window, "left/kanban.board/entry");
    type_text(&mut window, "First");
    press_return(&mut window);
    let left = the_only_call(&mut window);
    answer(&mut window, left, attn_tile::Outcome::ok);
    assert_eq!(drawn_field(&window, "left", "entry").0, "");
    assert_eq!(drawn_field(&window, "right", "entry").0, "First");

    press_at(&mut window, "right/kanban.board/entry");
    press_return(&mut window);
    let before = the_only_call(&mut window);
    apply(&mut window, vec![Change::remove(at("entry"))]);
    apply(&mut window, vec![clearing_entry()]);
    press_at(&mut window, "right/kanban.board/entry");
    type_text(&mut window, "Other");
    press_return(&mut window);
    let now = the_only_call(&mut window);
    answer(&mut window, before, attn_tile::Outcome::ok);
    assert_eq!(
        drawn_field(&window, "right", "entry").0,
        "Other",
        "the answer to the removed node leaves the node that took its id"
    );
    press_return(&mut window);
    assert!(
        calls(&mut window).is_empty(),
        "the new node still waits for its own answer"
    );
    answer(&mut window, now, attn_tile::Outcome::ok);
    assert_eq!(drawn_field(&window, "right", "entry").0, "");
}

fn choice(id: &str, position: &str, options: &[&str], props: &[(&str, Data)]) -> Change {
    let options = Data::List(options.iter().map(|option| Data::from(*option)).collect());
    let props: Vec<(&str, Data)> = [("options", options)]
        .into_iter()
        .chain(props.iter().cloned())
        .collect();
    node(id, "choice", "item", position, map(&props))
}

/// Presses the option `option` of the choice `id`.
fn pick(window: &mut Window, id: &str, option: usize) {
    press_at(window, &format!("board/kanban.board/{id}.opt.{option}"));
}

fn picked(window: &Window, id: &str, options: usize) -> Vec<usize> {
    (0..options)
        .filter(|option| checked(window, "board", &format!("{id}.opt.{option}")))
        .collect()
}

#[test]
fn a_pick_the_program_does_not_take_goes_back_and_stays_out_of_the_next_submission() {
    let _turn = pointer();
    let refused = |outcome: attn_tile::Outcome| outcome.refused("Ink unavailable");
    let unknown = |outcome: attn_tile::Outcome| outcome.unknown(Some("Ink unavailable".to_owned()));
    let failures: [fn(attn_tile::Outcome); 2] = [refused, unknown];
    for (around, give) in ["form", "steps"]
        .into_iter()
        .flat_map(|around| failures.map(|give| (around, give)))
    {
        let mut window = boards_sized(&["board"], (300.0, 800.0));
        let changes = |action: &str| ("actions", map(&[("change", Data::from(action))]));
        apply(
            &mut window,
            vec![
                node("f", around, "", "a", map(&[("submit", Data::from("Read"))])),
                node("item", "col", "f", "a", map(&[])),
                choice(
                    "ink",
                    "a",
                    &["Teal", "Ochre"],
                    &[("value", Data::from("Teal")), changes("pick")],
                ),
                choice(
                    "tags",
                    "b",
                    &["core", "apps"],
                    &[("multiple", Data::Bool(true)), changes("tag")],
                ),
                choice(
                    "draft",
                    "c",
                    &["Gray", "Green"],
                    &[("value", Data::from("Gray"))],
                ),
            ],
        );
        let submitted = |window: &mut Window| {
            if around == "steps" {
                press_at(window, "board/kanban.board/f.next");
                window.frames(60);
                press_at(window, "board/kanban.board/f.send");
                let run = the_only_call(window);
                let values = values_of(&run);
                answer(window, run, attn_tile::Outcome::ok);
                press_at(window, "board/kanban.board/f.dot.0");
                window.frames(60);
                return values;
            }
            form_values(window, "board")
        };
        let values = |ink: &str, tags: &[&str], draft: &str| {
            BTreeMap::from([
                ("ink".to_owned(), Data::from(ink)),
                (
                    "tags".to_owned(),
                    Data::List(tags.iter().map(|tag| Data::from(*tag)).collect()),
                ),
                ("draft".to_owned(), Data::from(draft)),
            ])
        };

        pick(&mut window, "ink", 1);
        assert_eq!(picked(&window, "ink", 2), [1], "the pick shows at once");
        let run = the_only_call(&mut window);
        pick(&mut window, "draft", 1);
        answer(&mut window, run, give);
        assert_eq!(picked(&window, "ink", 2), [0], "Teal is back");
        assert!(
            said(&window).contains("Ink unavailable"),
            "{}",
            said(&window)
        );
        assert_eq!(submitted(&mut window), values("Teal", &[], "Green"));

        pick(&mut window, "tags", 0);
        let run = the_only_call(&mut window);
        answer(&mut window, run, attn_tile::Outcome::ok);
        for option in [1, 0] {
            pick(&mut window, "tags", option);
            let run = the_only_call(&mut window);
            answer(&mut window, run, give);
            assert_eq!(picked(&window, "tags", 2), [0], "only core was taken");
        }
        assert_eq!(submitted(&mut window), values("Teal", &["core"], "Green"));

        pick(&mut window, "ink", 1);
        let run = the_only_call(&mut window);
        answer(&mut window, run, attn_tile::Outcome::ok);
        pick(&mut window, "ink", 0);
        let run = the_only_call(&mut window);
        answer(&mut window, run, give);
        assert_eq!(
            submitted(&mut window),
            values("Ochre", &["core"], "Green"),
            "a refusal goes back to the last pick the program took"
        );
    }
}

fn bounds(window: &Window, key: &str) -> (f32, f32, f32, f32) {
    let tree = window.tree();
    let node = find_key(&tree, key).unwrap_or_else(|| panic!("no node {key}"));
    let at = |i: usize| node["bounds"][i].as_f64().expect("bounds") as f32;
    (at(0), at(1), at(2), at(3))
}

fn set(id: &str, prop: &str, value: Data) -> Change {
    Change::put(
        ["kanban", "board", "nodes", id, "p", prop]
            .map(str::to_owned)
            .to_vec(),
        value,
    )
}

#[test]
fn a_node_dropped_on_itself_or_on_a_node_under_it_runs_nothing_and_stays() {
    let _turn = pointer();
    let mut window = boards(&["board"]);
    apply(&mut window, start());
    apply(
        &mut window,
        vec![
            set("todo", "drag", Data::Bool(true)),
            set("c1", "drop", Data::from("nest")),
        ],
    );
    let before = said(&window);
    let (x, y, _, _) = bounds(&window, "board/kanban.board/todo");
    let head = (x + 6.0, y + 6.0);

    drag(&mut window, head, (head.0 + 30.0, head.1 + 2.0));
    assert!(calls(&mut window).is_empty(), "{}", said(&window));
    assert_eq!(said(&window), before);

    let card = window
        .rt
        .find("board/kanban.board/c1")
        .expect("c1 is drawn");
    drag(&mut window, head, card);
    assert!(calls(&mut window).is_empty(), "{}", said(&window));
    assert_eq!(said(&window), before);
}

#[test]
fn a_surface_replaced_whole_draws_every_node_anew() {
    let mut window = boards(&["board"]);
    apply(&mut window, start());
    let mut nodes = BTreeMap::new();
    for change in end() {
        nodes.insert(change.path[3].clone(), change.value.expect("a put"));
    }
    apply(
        &mut window,
        vec![Change::put(
            ["kanban", "board", "nodes"].map(str::to_owned).to_vec(),
            Data::Map(nodes),
        )],
    );
    let mut whole = boards(&["board"]);
    apply(&mut whole, end());
    assert_eq!(said(&window), said(&whole));
}

fn check(id: &str, parent: &str, label: &str, checked: bool) -> Change {
    node(
        id,
        "check",
        parent,
        "0",
        map(&[
            ("label", Data::from(label)),
            ("checked", Data::Bool(checked)),
            ("actions", map(&[("change", Data::from("done"))])),
        ]),
    )
}

fn checked(window: &Window, tile: &str, id: &str) -> bool {
    let tree = window.tree();
    let key = format!("{tile}/kanban.board/{id}");
    let node = find_key(&tree, &key).unwrap_or_else(|| panic!("no node {key}"));
    node["states"]
        .as_array()
        .is_some_and(|states| states.iter().any(|state| state == "checked"))
}

fn find_key<'a>(node: &'a serde_json::Value, key: &str) -> Option<&'a serde_json::Value> {
    if node["key"] == key {
        return Some(node);
    }
    node["children"]
        .as_array()?
        .iter()
        .find_map(|child| find_key(child, key))
}

fn calls(window: &mut Window) -> Vec<attn_tile::Called> {
    window.frames(2);
    let mut taken = Vec::new();
    window.update(|world| taken = std::mem::take(&mut world.called));
    taken
}

#[test]
fn a_check_whose_action_runs_ignores_a_second_press_and_shows_a_refusal() {
    let _turn = pointer();
    let mut window = boards(&["board"]);
    let mut changes = start();
    changes.push(set("c1", "actions", map(&[("press", Data::from("open"))])));
    changes.push(check("c1.done", "c1", "Done", false));
    apply(&mut window, changes);

    let (x, y) = window
        .rt
        .find("board/kanban.board/c1.done")
        .expect("the check is drawn");
    for _ in 0..2 {
        window.rt.pointer_down(x, y);
        window.rt.pointer_up(x, y);
    }
    let mut runs = calls(&mut window);
    window.rt.pointer_down(x, y);
    window.rt.pointer_up(x, y);
    let again: Vec<String> = calls(&mut window).into_iter().map(|c| c.command).collect();
    assert!(
        again.is_empty(),
        "a second press while the first runs reaches nothing, not the card's open under the check: {again:?}"
    );
    assert_eq!(
        runs.len(),
        1,
        "two presses before a frame run the check's action once"
    );
    let run = runs.remove(0);
    assert_eq!(run.command, "done");
    assert_eq!(
        run.owner.as_deref(),
        Some("kanban"),
        "the action runs a command of the module that owns the surface"
    );
    let Data::Map(args) = &run.args else {
        panic!("args are a map: {:?}", run.args)
    };
    assert_eq!(args.get("surface"), Some(&Data::from("board")));
    assert_eq!(args.get("id"), Some(&Data::from("c1.done")));
    assert_eq!(args.get("checked"), Some(&Data::Bool(true)));
    assert!(
        checked(&window, "board", "c1.done"),
        "the mark holds while the action runs"
    );

    apply(
        &mut window,
        vec![text("c2.t", "c2", "a", "Fix the flaky test, again")],
    );
    assert!(
        checked(&window, "board", "c1.done"),
        "other changes keep the held mark"
    );

    window.update(|_| run.outcome.refused("the board is read-only"));
    window.frames(3);
    assert!(
        !checked(&window, "board", "c1.done"),
        "a refusal puts the mark back"
    );
    assert!(
        said(&window).contains("the board is read-only"),
        "{}",
        said(&window)
    );

    press_at(&mut window, "board/kanban.board/c1.done");
    assert_eq!(
        calls(&mut window).len(),
        1,
        "after the outcome a press runs again"
    );
}

#[test]
fn a_kept_node_with_an_empty_id_is_not_drawn() {
    let mut window = boards(&["board"]);
    let mut changes = start();
    changes.push(node("", "col", "", "z", map(&[])));
    apply(&mut window, changes);
    assert!(
        window.rt.find("board/kanban.board/c1").is_some(),
        "the board draws around a node with an empty id: {}",
        said(&window)
    );
}

#[test]
fn a_deeply_nested_surface_draws_within_the_depth_limit_without_aborting() {
    let mut window = boards(&["board"]);
    let mut changes = Vec::with_capacity(1002);
    for i in 0..1000 {
        let parent = if i == 0 {
            String::new()
        } else {
            format!("d{}", i - 1)
        };
        changes.push(node(&format!("d{i}"), "col", &parent, "a", map(&[])));
    }
    changes.push(text("d0.t", "d0", "b", "top visible"));
    changes.push(text("d999.t", "d999", "a", "too deep"));
    apply(&mut window, changes);
    let drawn = said(&window);
    assert!(drawn.contains("top visible"), "{drawn}");
    assert!(
        !drawn.contains("too deep"),
        "nodes past the depth limit are omitted: {drawn}"
    );

    let mut reparented = boards(&["board"]);
    let mut chain_a = Vec::with_capacity(64);
    for i in 0..63 {
        let parent = if i == 0 {
            String::new()
        } else {
            format!("a{}", i - 1)
        };
        chain_a.push(node(&format!("a{i}"), "col", &parent, "a", map(&[])));
    }
    chain_a.push(text("a62.t", "a62", "a", "moved deep"));
    apply(&mut reparented, chain_a);
    assert!(said(&reparented).contains("moved deep"));

    let mut chain_b = Vec::with_capacity(63);
    for i in 0..62 {
        let parent = if i == 0 {
            String::new()
        } else {
            format!("b{}", i - 1)
        };
        chain_b.push(node(&format!("b{i}"), "col", &parent, "a", map(&[])));
    }
    chain_b.push(Change::put(
        ["kanban", "board", "nodes", "a0", "parent"]
            .map(str::to_owned)
            .to_vec(),
        Data::from("b61"),
    ));
    apply(&mut reparented, chain_b);
    assert!(
        !said(&reparented).contains("moved deep"),
        "reparenting a memoized subtree deeper still enforces the depth limit"
    );
}

fn drag(window: &mut Window, from: (f32, f32), to: (f32, f32)) {
    window.rt.pointer_down(from.0, from.1);
    for step in 1..=10 {
        let t = step as f32 / 10.0;
        window
            .rt
            .pointer_move(from.0 + (to.0 - from.0) * t, from.1 + (to.1 - from.1) * t);
        window.frames(1);
    }
    window.rt.pointer_up(to.0, to.1);
}

#[test]
fn a_card_dropped_back_on_its_own_place_runs_nothing_and_stays() {
    let _turn = pointer();
    let mut window = boards(&["board"]);
    apply(&mut window, start());
    let before = said(&window);
    let card = window
        .rt
        .find("board/kanban.board/c2")
        .expect("c2 is drawn");
    drag(&mut window, card, (card.0 + 20.0, card.1 - 2.0));
    assert!(calls(&mut window).is_empty(), "{}", said(&window));
    assert_eq!(said(&window), before);
}

#[test]
fn a_card_dropped_on_another_column_runs_the_columns_action_and_stays_until_the_outcome() {
    let _turn = pointer();
    let mut window = boards(&["board"]);
    apply(&mut window, start());
    let from = window
        .rt
        .find("board/kanban.board/c2")
        .expect("c2 is drawn");
    let to = window
        .rt
        .find("board/kanban.board/doing")
        .expect("doing is drawn");
    drag(&mut window, from, to);
    let mut runs = calls(&mut window);
    assert_eq!(runs.len(), 1, "{}", said(&window));
    let run = runs.remove(0);
    assert_eq!(run.command, "move");
    let Data::Map(args) = &run.args else {
        panic!("args are a map: {:?}", run.args)
    };
    assert_eq!(args.get("id"), Some(&Data::from("doing")));
    assert_eq!(args.get("dragged"), Some(&Data::from("c2")));
    let drawn = said(&window);
    let doing = drawn.find("Doing").expect("Doing is drawn");
    let card = drawn.find("Fix the flaky test").expect("the card is drawn");
    assert!(
        card > doing,
        "the dropped card is held under Doing: {drawn}"
    );

    let held = window
        .rt
        .find("board/kanban.board/c2")
        .expect("c2 is drawn");
    let back = window
        .rt
        .find("board/kanban.board/c1")
        .expect("c1 is drawn");
    drag(&mut window, held, back);
    assert!(
        calls(&mut window).is_empty(),
        "a card held by a drop takes no second drop until the outcome"
    );

    window.update(|_| run.outcome.unknown(None));
    window.frames(3);
    let drawn = said(&window);
    let doing = drawn.find("Doing").expect("Doing is drawn");
    let card = drawn.find("Fix the flaky test").expect("the card is drawn");
    assert!(
        card < doing,
        "an unknown outcome puts the card back: {drawn}"
    );
}

fn click(window: &mut Window, pt: (f32, f32)) {
    window.rt.pointer_down(pt.0, pt.1);
    window.rt.pointer_up(pt.0, pt.1);
    window.frames(2);
}

const POST: &str = r#"
local ui = require("@rune/ui")
local attn = require("@attn/attn")
local taken = {}
local notify = false
local own = "own unpressed"

local function take(event)
	table.insert(taken, { values = event.values, title = attn.text("title") })
end

local function told(i, one)
	local held = {}
	for key, value in one.values do
		table.insert(held, `{key}={typeof(value)}:{value}`)
	end
	table.sort(held)
	return ui.text(`{attn.drawing()} {i} {table.concat(held, ",")} read {one.title}`, { key = "told" .. i })
end

local function check(item)
	return ui.check({ key = item.key, label = "Notify", checked = notify, onChange = function(event)
		notify = event.checked
	end })
end

return {
	render = function()
		local lines = {}
		for i, one in taken do
			lines[i] = told(i, one)
		end
		return ui.col({ grow = 1 }, {
			ui.field({ key = "loose" }),
			ui.form({ key = "post", submit = "Save", onSubmit = take }, {
				ui.col({}, ui.each({ { key = "notify", on = tostring(notify) } }, "key", "on", check)),
				ui.button({ key = "own", label = "Own", onPress = function(event)
					own = `own {typeof(event.values)}`
				end }),
				ui.row({}, { ui.col({ grow = 1 }, { ui.field({ key = "note" }), ui.field({ key = "title" }) }) }),
			}),
			ui.form({ key = "reply", submit = "Reply", onSubmit = take }, { ui.field({ key = "body" }) }),
			ui.text(own, {}),
			ui.col({}, lines),
		})
	end,
}
"#;

#[test]
fn a_scripts_form_hands_its_submit_what_the_inputs_inside_it_hold_at_the_press() {
    let _turn = pointer();
    let screens = [("left", POST), ("right", POST)];
    let mut window = Window::module_screens("post", &screens, (500.0, 600.0), |world| {
        world.scripts.keep_fields(fields);
    });
    window.frames(3);
    let part = attn_tile::part_key;

    press_at(&mut window, &part("left", "title.input"));
    type_text(&mut window, "Trip to Rome");
    press_at(&mut window, "post.submit");
    let first =
        "left 1 note=string:,notify=boolean:false,title=string:Trip to Rome read Trip to Rome";
    assert!(said(&window).contains(first), "{}", said(&window));

    press_at(&mut window, &part("left", "title.input"));
    end_of_line(&mut window);
    type_text(&mut window, "!");
    press_at(&mut window, "notify");
    assert!(said(&window).contains(first), "{}", said(&window));
    press_at(&mut window, "post.submit");
    let second =
        "left 2 note=string:,notify=boolean:true,title=string:Trip to Rome! read Trip to Rome!";
    assert!(said(&window).contains(first), "{}", said(&window));
    assert!(said(&window).contains(second), "{}", said(&window));
    assert!(!said(&window).contains("left 3"), "{}", said(&window));

    press_at(&mut window, "reply.submit");
    assert!(
        said(&window).contains("left 3 body=string: read"),
        "{}",
        said(&window)
    );

    press_at(&mut window, &part("left", "own"));
    assert!(said(&window).contains("own nil"), "{}", said(&window));
    assert!(!said(&window).contains("left 4"), "{}", said(&window));

    press_at(&mut window, &part("right", "title.input"));
    type_text(&mut window, "Paris");
    window.rt.key(KeyEvent {
        key: Key::Tab,
        mods: Mods::default(),
    });
    window.frames(2);
    type_text(&mut window, " ");
    let beside = "right 1 note=string:,notify=boolean:false,title=string:Paris read Paris";
    assert!(said(&window).contains(beside), "{}", said(&window));
}

const PICKS: &str = r#"
local ui = require("@rune/ui")
local attn = require("@attn/attn")
local heard, asks = {}, true

local function show(value)
	return if typeof(value) == "table" then `[{table.concat(value, "+")}]` else tostring(value)
end

local function hear(what)
	return function(event)
		table.insert(heard, `{what} {#heard + 1} {show(event.value)} {show(event.values)}`)
	end
end

local function send(event)
	local v = event.values
	table.insert(heard, `sent {#heard + 1} {show(v.ink)} {show(v.tags)} {show(v.size)}`)
end

local function size(item)
	return ui.choice({ key = item.key, label = "Size", options = { "S", "M" }, value = "M" })
end

return {
	render = function()
		local lines = {}
		for i, line in heard do
			lines[i] = ui.text(`{attn.drawing()} {line}`, { key = "heard" .. i })
		end
		return ui.col({ grow = 1 }, {
			ui.form({ key = "f", submit = "Send", onSubmit = send }, {
				if asks then ui.choice({ key = "ink", options = INKS, recommended = "Ochre", onChange = hear("ink") }) else nil,
				ui.choice({ key = "tags", options = { "core", "apps" }, multiple = true, value = "core", onChange = hear("tags") }),
				ui.col({}, ui.each({ { key = "size", on = "1" } }, "key", "on", size)),
			}),
			ui.button({ key = "fold", label = "Fold", onPress = function() asks = not asks end }),
			ui.button({ key = "reach", label = "Reach", onPress = function() attn.focus("tags") end }),
			ui.col({}, lines),
		})
	end,
}
"#;

#[test]
fn a_scripts_choice_keeps_the_persons_picks_and_its_form_hands_them_on() {
    let _turn = pointer();
    let source = PICKS.replace("INKS", r#"{ "Teal", "Ochre" }"#);
    let screens = [("left", source.as_str()), ("right", source.as_str())];
    let mut window = Window::module_screens("post", &screens, (500.0, 700.0), |world| {
        world.scripts.keep_fields(fields);
    });
    window.frames(3);
    let part = |tile: &str, key: &str| attn_tile::part_key(tile, key);
    let picked = |window: &Window, tile: &str, id: &str| -> Vec<usize> {
        let tree = window.tree();
        let picked = |option: &usize| {
            let key = part(tile, &format!("{id}.opt.{option}"));
            let row = find_key(&tree, &key).unwrap_or_else(|| panic!("no node {key}"));
            (row["states"].as_array()).is_some_and(|states| states.iter().any(|s| s == "checked"))
        };
        (0..2).filter(picked).collect()
    };
    let hears = |window: &Window, line: &str| {
        assert!(said(window).contains(line), "{line}: {}", said(window));
    };

    assert_eq!(picked(&window, "left", "ink"), [] as [usize; 0]);
    press_at(&mut window, "f.submit");
    hears(&window, "left sent 1 nil [core] M");

    press_at(&mut window, &part("left", "ink.opt.0"));
    assert_eq!(picked(&window, "left", "ink"), [0]);
    hears(&window, "left ink 2 Teal nil");
    press_at(&mut window, &part("left", "size.opt.0"));
    assert_eq!(picked(&window, "left", "size"), [0]);

    press_at(&mut window, &part("left", "reach"));
    type_text(&mut window, "2");
    assert_eq!(picked(&window, "left", "tags"), [0, 1]);
    hears(&window, "left tags 3 nil [core+apps]");
    type_text(&mut window, "1");
    assert_eq!(picked(&window, "left", "tags"), [1]);
    hears(&window, "left tags 4 nil [apps]");

    press_at(&mut window, &part("left", "fold"));
    window.frames(60);
    press_at(&mut window, "f.submit");
    hears(&window, "left sent 5 nil [apps] S");
    press_at(&mut window, &part("left", "fold"));
    window.frames(60);
    assert_eq!(
        picked(&window, "left", "ink"),
        [0],
        "folded and drawn again"
    );
    press_at(&mut window, "f.submit");
    hears(&window, "left sent 6 Teal [apps] S");

    assert_eq!(picked(&window, "right", "ink"), [] as [usize; 0]);
    assert_eq!(picked(&window, "right", "tags"), [0]);
    assert_eq!(picked(&window, "right", "size"), [1]);

    let reload = |window: &mut Window, inks: &str| {
        let source = PICKS.replace("INKS", inks);
        window.update(|world| world.screens[0].2 = world::files(&source));
        window.frames(3);
    };
    reload(&mut window, r#"{ "Ochre", "Teal" }"#);
    assert_eq!(
        picked(&window, "left", "ink"),
        [1],
        "the same option, moved"
    );
    reload(&mut window, r#"{ "Paper", "Linen" }"#);
    assert_eq!(picked(&window, "left", "ink"), [] as [usize; 0]);
}

/// Types `text` while each of Cmd, Ctrl and Alt is held, one after another.
fn type_with_each_modifier(window: &mut Window, text: &str) {
    let none = Mods::default();
    for mods in [
        Mods { cmd: true, ..none },
        Mods { ctrl: true, ..none },
        Mods { alt: true, ..none },
    ] {
        window.rt.key(KeyEvent {
            key: Key::Text(text.into()),
            mods,
        });
        window.frames(2);
    }
}

#[test]
fn a_shortcut_with_a_digit_leaves_the_picks_of_the_choice_that_has_the_keyboard() {
    let _turn = pointer();
    let mut surface = boards(&["board"]);
    apply(
        &mut surface,
        vec![
            node("item", "col", "", "a", map(&[])),
            choice("ink", "a", &["Teal", "Ochre"], &[]),
        ],
    );
    pick(&mut surface, "ink", 0);
    type_with_each_modifier(&mut surface, "2");
    assert_eq!(picked(&surface, "ink", 2), [0]);
    type_text(&mut surface, "2");
    assert_eq!(picked(&surface, "ink", 2), [1]);

    let source = PICKS.replace("INKS", r#"{ "Teal", "Ochre" }"#);
    let screens = [("left", source.as_str())];
    let mut screen = Window::module_screens("post", &screens, (500.0, 700.0), |_| {});
    screen.frames(3);
    press_at(&mut screen, &attn_tile::part_key("left", "reach"));
    type_with_each_modifier(&mut screen, "2");
    assert!(!said(&screen).contains("left tags"), "{}", said(&screen));
    type_text(&mut screen, "2");
    assert!(
        said(&screen).contains("left tags 1 nil [core+apps]"),
        "{}",
        said(&screen)
    );
}

#[test]
fn a_choice_alone_inside_a_screens_keys_picks_by_digit_and_leaves_them_the_other_keys() {
    let _turn = pointer();
    let source = r#"
local ui = require("@rune/ui")
local attn = require("@attn/attn")
local heard = ""
local function hears(what)
	return function(event) heard ..= `{what}({event.text or event.value or "Escape"})` end
end
return { render = function()
	return ui.col({ grow = 1 }, {
		ui.keys({ key = "around", keys = { "Escape" }, onKey = hears("key"), onText = hears("text") }, {
			ui.choice({ key = "ink", options = { "Teal", "Ochre" }, onChange = hears("pick") }),
		}),
		ui.button({ key = "reach", label = "Reach", onPress = function() attn.focus("ink") end }),
		ui.text("heard " .. heard, {}),
	})
end }
"#;
    let mut window = Window::module_screens("post", &[("left", source)], (500.0, 500.0), |_| {});
    window.frames(3);
    press_at(&mut window, &attn_tile::part_key("left", "reach"));
    type_text(&mut window, "2 ");
    press_key(&mut window, Key::Escape);
    assert!(
        said(&window).contains("heard pick(Ochre)text( )key(Escape)"),
        "{}",
        said(&window)
    );
}

const REVIEW: &str = r#"
local ui = require("@rune/ui")
local attn = require("@attn/attn")
local agreed, sent, stray, hidden = false, {}, {}, nil
local posts = ORDER

local function show(value)
	if typeof(value) ~= "table" then
		return tostring(value)
	end
	local parts = {}
	for key, held in value do
		table.insert(parts, `{key}={show(held)}`)
	end
	table.sort(parts)
	return `({table.concat(parts, " ")})`
end

local function body(name)
	if name == "rome" then
		return {
			ui.text("Trip to Rome", {}),
			ui.field({ key = "note" }),
			ui.choice({ key = "ink", options = { "Teal", "Ochre" }, onChange = function(event)
				table.insert(stray, `ink {event.value}`)
			end }),
		}
	end
	return {
		ui.text(`A day in {name}`, {}),
		ui.check({ key = name .. "-ok", label = "Agreed", checked = agreed, onChange = function(event)
			agreed = event.checked
		end }),
		ui.choice({ key = name .. "-tags", options = { "core", "apps" }, multiple = true }),
		ui.keys({ key = name .. "-keys", keys = { { "x", "stray" }, { "Escape", "stray" } }, onKey = function(event)
			table.insert(stray, `{name} {event.name}`)
		end }, {}),
	}
end

return {
	render = function()
		local items = {}
		for i, name in posts do
			items[i] = ui.col({ key = name, label = `Post {name}` }, body(name))
		end
		return ui.col({ grow = 1 }, {
			ui.steps({ key = "review", submit = "Finish", onSubmit = function(event)
				table.insert(sent, show(event.items) .. " all " .. show(event.values))
			end }, items),
			ui.button({ key = "reach", label = "Reach", onPress = function() attn.focus("review") end }),
			ui.text(`{attn.drawing()} sent {#sent}: {sent[#sent] or ""}`, {}),
			ui.text(`{attn.drawing()} heard {table.concat(stray, ",")}`, {}),
		})
	end,
}
"#;

fn reviews(screens: &[&str], order: &str) -> Window {
    let source = REVIEW.replace("ORDER", order);
    let screens: Vec<(&str, &str)> = (screens.iter())
        .map(|name| (*name, source.as_str()))
        .collect();
    let mut window = Window::module_screens("post", &screens, (900.0, 500.0), |world| {
        world.scripts.keep_fields(fields);
    });
    window.frames(3);
    window
}

fn press_key(window: &mut Window, key: Key) {
    window.rt.key(KeyEvent {
        key,
        mods: Mods::default(),
    });
    window.frames(3);
}

#[test]
fn a_scripts_steps_show_one_item_at_a_time_and_send_what_the_person_decided() {
    let _turn = pointer();
    let mut window = reviews(&["left", "right"], r#"{ "rome", "oslo" }"#);
    let left = |key: &str| attn_tile::part_key("left", key);
    let says = |window: &Window, line: &str| {
        assert!(said(window).contains(line), "{line}: {}", said(window));
    };
    let drawn = |window: &Window, key: &str| window.rt.find(&left(key)).is_some();

    says(&window, "Item 1 of 2");
    says(&window, "Trip to Rome");
    assert!(!said(&window).contains("A day in oslo"));

    press_at(&mut window, &left("note.input"));
    type_text(&mut window, "se1");
    press_at(&mut window, &left("review.next"));
    says(&window, "A day in oslo");
    assert!(!drawn(&window, "note.input"), "one item at a time");
    press_at(&mut window, &left("oslo-tags.opt.1"));
    press_at(&mut window, &left("review.skip"));
    says(&window, "Summary — 2 items");
    says(&window, "Post rome");
    says(&window, "Post oslo");
    assert!(!drawn(&window, "oslo-tags"), "the summary shows no item");
    says(&window, "left sent 0: ");

    press_at(&mut window, &left("review.sum.0"));
    says(&window, "Trip to Rome");
    press_at(&mut window, &left("note.input"));
    end_of_line(&mut window);
    type_text(&mut window, "!");
    press_at(&mut window, &left("review.dot.1"));
    press_at(&mut window, &left("review.back"));
    press_at(&mut window, &left("review.skip"));
    press_at(&mut window, &left("review.next"));
    press_at(&mut window, &left("review.send"));
    says(
        &window,
        "left sent 1: (oslo=(values=(oslo-ok=false oslo-tags=(1=apps)) verdict=kept) \
         rome=(values=(note=se1!) verdict=skipped)) all (note=se1! oslo-ok=false oslo-tags=(1=apps))",
    );
    says(&window, "right sent 0: ");
    says(&window, "Item 1 of 2");
}

#[test]
fn the_keys_of_a_scripts_steps_reach_only_the_item_shown() {
    let _turn = pointer();
    let mut window = reviews(&["left"], r#"{ "rome", "oslo" }"#);
    let left = |key: &str| attn_tile::part_key("left", key);
    let says = |window: &Window, line: &str| {
        assert!(said(window).contains(line), "{line}: {}", said(window));
    };
    let bound = |window: &mut Window| {
        let mut bound = 0;
        window.update_tx(|world, tx| bound = world.scripts.keys(&"left".to_owned(), tx).len());
        bound
    };

    assert_eq!(bound(&mut window), 0, "the ui.keys of the item not shown");
    press_at(&mut window, &left("reach"));
    type_text(&mut window, "x");
    type_text(&mut window, "2");
    says(&window, "left heard ink Ochre\"");
    type_text(&mut window, "e");
    type_text(&mut window, "s2");
    says(&window, "Item 1 of 2");

    press_at(&mut window, &left("reach"));
    press_key(&mut window, Key::Enter);
    says(&window, "Item 2 of 2");
    assert_eq!(bound(&mut window), 1, "the ui.keys of the item shown");
    type_text(&mut window, "1");
    press_key(&mut window, Key::Left);
    says(&window, "Item 1 of 2");
    press_key(&mut window, Key::Right);
    press_key(&mut window, Key::Right);
    says(&window, "Summary");
    press_key(&mut window, Key::Enter);
    says(
        &window,
        "left sent 1: (oslo=(values=(oslo-ok=false oslo-tags=(1=core)) verdict=unseen) \
         rome=(values=(ink=Ochre note=s2) verdict=kept))",
    );
    says(&window, "left heard ink Ochre\"");
}

#[test]
fn a_scripts_steps_stay_with_the_item_shown_when_others_come_and_go() {
    let _turn = pointer();
    let mut window = reviews(&["left"], r#"{ "rome", "oslo" }"#);
    let left = |key: &str| attn_tile::part_key("left", key);
    let says = |window: &Window, line: &str| {
        assert!(said(window).contains(line), "{line}: {}", said(window));
    };
    let reload = |window: &mut Window, order: &str| {
        let source = REVIEW.replace("ORDER", order);
        window.update(|world| world.screens[0].2 = world::files(&source));
        window.frames(3);
    };

    reload(&mut window, r#"{ "bergen", "rome", "oslo" }"#);
    says(&window, "Item 2 of 3");
    says(&window, "Trip to Rome");
    press_at(&mut window, &left("review.next"));
    reload(&mut window, r#"{ "oslo", "bergen" }"#);
    says(&window, "Item 1 of 2");
    says(&window, "A day in oslo");
    press_at(&mut window, &left("review.skip"));
    press_at(&mut window, &left("review.dot.1"));
    reload(&mut window, r#"{ "oslo", "rome" }"#);
    says(&window, "Item 2 of 2");
    press_at(&mut window, &left("review.skip"));
    press_at(&mut window, &left("review.send"));
    says(
        &window,
        "(oslo=(values=(oslo-ok=false oslo-tags=()) verdict=skipped) rome=(values=(note=) verdict=skipped))",
    );
}

#[test]
fn a_form_collects_choice_field_and_local_check_values_on_submit() {
    let _turn = pointer();
    let mut window = boards(&["board"]);
    apply(
        &mut window,
        vec![
            node("f", "form", "", "a", map(&[("submit", Data::from("Ship"))])),
            node(
                "env",
                "choice",
                "f",
                "a",
                map(&[
                    ("label", Data::from("Environment")),
                    (
                        "options",
                        Data::List(vec![Data::from("staging"), Data::from("prod")]),
                    ),
                    ("value", Data::from("staging")),
                    ("recommended", Data::from("staging")),
                ]),
            ),
            node(
                "tag",
                "field",
                "f",
                "b",
                map(&[
                    ("label", Data::from("Tag")),
                    ("placeholder", Data::from("v2.0")),
                ]),
            ),
            node(
                "notify",
                "check",
                "f",
                "c",
                map(&[
                    ("label", Data::from("Notify")),
                    ("checked", Data::Bool(false)),
                ]),
            ),
        ],
    );

    let prod = window
        .rt
        .find("board/kanban.board/env.opt.1")
        .expect("second option is drawn");
    click(&mut window, prod);

    let field_pt = window
        .rt
        .find("board/kanban.board/tag.input")
        .or_else(|| window.rt.find("board/kanban.board/tag"))
        .expect("tag field is drawn");
    click(&mut window, field_pt);
    for ch in "v2.4".chars() {
        window.rt.key(KeyEvent {
            key: Key::Text(ch.to_string()),
            mods: Mods::default(),
        });
    }
    window.frames(2);

    let chk = window
        .rt
        .find("board/kanban.board/notify")
        .expect("check is drawn");
    click(&mut window, chk);

    let submit = window
        .rt
        .find("board/kanban.board/f.submit")
        .expect("submit button is drawn");
    click(&mut window, submit);

    let runs = calls(&mut window);
    assert_eq!(runs.len(), 1, "expected 1 submit call: {runs:?}");
    assert_eq!(runs[0].command, "submit");
    let Data::Map(args) = &runs[0].args else {
        panic!("expected map args: {:?}", runs[0].args);
    };
    let Some(Data::Map(values)) = args.get("values") else {
        panic!("expected values map in submit args: {args:?}");
    };
    assert_eq!(values.get("env"), Some(&Data::from("prod")));
    assert_eq!(values.get("tag"), Some(&Data::from("v2.4")));
    assert_eq!(values.get("notify"), Some(&Data::Bool(true)));
}

#[test]
fn steps_walks_items_with_press_surface_key_and_submits_verdicts_and_values() {
    let _turn = pointer();
    let mut window = boards(&["board"]);
    apply(
        &mut window,
        vec![
            node(
                "review",
                "steps",
                "",
                "a",
                map(&[("submit", Data::from("Finish"))]),
            ),
            node(
                "item1",
                "col",
                "review",
                "a",
                map(&[("head", Data::from("First item"))]),
            ),
            node(
                "pick1",
                "choice",
                "item1",
                "a",
                map(&[
                    ("label", Data::from("Verdict")),
                    (
                        "options",
                        Data::List(vec![Data::from("Keep"), Data::from("Drop")]),
                    ),
                ]),
            ),
            node(
                "item2",
                "col",
                "review",
                "b",
                map(&[("head", Data::from("Second item"))]),
            ),
            text("t2", "item2", "a", "Body of second item"),
        ],
    );

    assert!(said(&window).contains("Item 1 of 2"), "{}", said(&window));
    assert!(said(&window).contains("First item"), "{}", said(&window));
    assert!(
        !said(&window).contains("Body of second item"),
        "{}",
        said(&window)
    );

    let press = |window: &mut Window, key: Key| {
        window.update_tx(|w, tx| {
            let ev = KeyEvent {
                key,
                mods: Mods::default(),
            };
            assert!(w.scripts.press_surface_key(&"board".to_owned(), &ev, tx));
        });
        window.frames(2);
    };

    press(&mut window, Key::Text("2".into()));
    press(&mut window, Key::Enter);
    assert!(said(&window).contains("Item 2 of 2"), "{}", said(&window));
    assert!(
        said(&window).contains("Body of second item"),
        "{}",
        said(&window)
    );

    press(&mut window, Key::Text("s".into()));
    assert!(said(&window).contains("Summary"), "{}", said(&window));
    assert!(said(&window).contains("kept"), "{}", said(&window));
    assert!(said(&window).contains("skipped"), "{}", said(&window));

    let send = window
        .rt
        .find("board/kanban.board/review.send")
        .expect("Finish button is drawn on summary");
    click(&mut window, send);

    let runs = calls(&mut window);
    assert_eq!(runs.len(), 1, "expected 1 submit call: {runs:?}");
    assert_eq!(runs[0].command, "submit");
    let Data::Map(args) = &runs[0].args else {
        panic!("expected map args: {:?}", runs[0].args);
    };
    let Some(Data::Map(items)) = args.get("items") else {
        panic!("expected items map: {args:?}");
    };
    let Some(Data::Map(first)) = items.get("item1") else {
        panic!("expected item1 entry: {items:?}");
    };
    assert_eq!(first.get("verdict"), Some(&Data::from("kept")));
    let Some(Data::Map(first_vals)) = first.get("values") else {
        panic!("expected item1 values: {first:?}");
    };
    assert_eq!(first_vals.get("pick1"), Some(&Data::from("Drop")));
    let Some(Data::Map(second)) = items.get("item2") else {
        panic!("expected item2 entry: {items:?}");
    };
    assert_eq!(second.get("verdict"), Some(&Data::from("skipped")));
}

#[test]
fn an_agents_key_in_a_surface_leaves_the_keyboard_in_the_field_the_person_types_in() {
    let _turn = pointer();
    let mut window = boards(&["left", "right"]);
    let marks = map(&[("keys", map(&[("x", Data::from("mark"))]))]);
    let mut nodes = vec![
        node("review", "steps", "", "a", map(&[])),
        node("item", "col", "review", "a", map(&[])),
        node("note", "field", "item", "a", map(&[])),
        node("marks", "col", "", "b", marks),
        text("marked", "marks", "a", "Mark me"),
    ];
    nodes.extend(clearing_form());
    apply(&mut window, nodes);
    press_at(&mut window, "right/kanban.board/entry");

    for key in ["e", "x", "x"] {
        window.update_tx(|world, tx| {
            let _tag = rune_luau::input_tag::scope(Some("agent's".into()));
            let ev = KeyEvent {
                key: Key::Text(key.into()),
                mods: Mods::default(),
            };
            assert!((world.scripts).press_surface_key(&"left".to_owned(), &ev, tx));
        });
        window.frames(2);
        if key == "x" {
            let marked = the_only_call(&mut window);
            assert_eq!(marked.command, "mark");
            answer(&mut window, marked, attn_tile::Outcome::ok);
        }
        type_text(&mut window, key);
    }
    assert_eq!(
        drawn_field(&window, "right", "entry"),
        ("exx".to_owned(), true)
    );
}

#[test]
fn steps_stay_with_the_item_the_person_sees_when_the_program_adds_one_before_it() {
    let _turn = pointer();
    let mut window = boards(&["board"]);
    let item = |id: &str, at: &str| {
        [
            node(id, "col", "review", at, map(&[])),
            text(&format!("{id}.text"), id, "a", &format!("Body of {id}")),
        ]
    };
    let shows = |window: &Window, place: &str, body: &str| {
        let said = said(window);
        assert!(said.contains(place) && said.contains(body), "{said}");
    };
    let steps = node("review", "steps", "", "a", map(&[]));
    let first: Vec<Change> = [steps]
        .into_iter()
        .chain(item("rome", "h"))
        .chain(item("oslo", "m"))
        .collect();
    apply(&mut window, first);
    shows(&window, "Item 1 of 2", "Body of rome");

    apply(&mut window, item("bergen", "c").into());
    shows(&window, "Item 2 of 3", "Body of rome");
    press_at(&mut window, "board/kanban.board/review.next");
    apply(&mut window, item("lima", "a").into());
    shows(&window, "Item 4 of 4", "Body of oslo");
}

#[test]
fn a_popover_in_an_item_not_shown_leaves_the_keyboard_to_the_window() {
    let _turn = pointer();
    let source = r#"
local ui = require("@rune/ui")
return { render = function()
	return ui.col({ grow = 1 }, {
		ui.button({ key = "hint", label = "Hint" }),
		ui.popover({ key = "peek", anchor = "hint", open = true, w = 80 }, { ui.text("Peek", {}) }),
		ui.steps({ key = "review" }, {
			ui.text("First", { key = "a" }),
			ui.col({ key = "b" }, {
				ui.button({ key = "more", label = "More" }),
				ui.popover({ key = "form", anchor = "more", open = true, title = "Rename", onDismiss = function() end }, {}),
			}),
		}),
	})
end }
"#;
    let mut window = Window::module_screens("post", &[("left", source)], (900.0, 500.0), |_| {});
    window.frames(3);
    let modals = |window: &mut Window| {
        let mut modals = 0;
        window.update(|world| modals = world.scripts.with_modals().len());
        modals
    };
    assert_eq!(modals(&mut window), 0);
    press_at(&mut window, &attn_tile::part_key("left", "review.next"));
    assert_eq!(modals(&mut window), 1);
}

#[test]
fn facts_table_and_media_render_their_content() {
    let mut window = boards(&["board"]);
    apply(
        &mut window,
        vec![
            node(
                "info",
                "facts",
                "",
                "a",
                map(&[(
                    "rows",
                    Data::List(vec![
                        Data::List(vec![Data::from("Branch"), Data::from("main")]),
                        Data::List(vec![Data::from("SHA"), Data::from("abc123")]),
                    ]),
                )]),
            ),
            node(
                "tbl",
                "table",
                "",
                "b",
                map(&[
                    (
                        "head",
                        Data::List(vec![Data::from("File"), Data::from("Status")]),
                    ),
                    (
                        "rows",
                        Data::List(vec![Data::List(vec![
                            Data::from("main.go"),
                            Data::from("clean"),
                        ])]),
                    ),
                ]),
            ),
            node(
                "clip",
                "media",
                "",
                "c",
                map(&[
                    ("src", Data::from("take1.wav")),
                    ("alt", Data::from("Clip 1")),
                    ("caption", Data::from("4.2s recording")),
                ]),
            ),
        ],
    );
    let out = said(&window);
    for want in [
        "Branch",
        "main",
        "SHA",
        "abc123",
        "File",
        "Status",
        "main.go",
        "clean",
        "Audio",
        "Clip 1",
        "4.2s recording",
    ] {
        assert!(out.contains(want), "missing {want:?} in:\n{out}");
    }
}

fn data(value: &serde_json::Value) -> Data {
    match value {
        serde_json::Value::Null => Data::Nil,
        serde_json::Value::Bool(b) => Data::Bool(*b),
        serde_json::Value::Number(n) => match n.as_i64() {
            Some(whole) => Data::Integer(whole),
            None => Data::Number(n.as_f64().expect("a number")),
        },
        serde_json::Value::String(s) => Data::from(s.as_str()),
        serde_json::Value::Array(items) => Data::List(items.iter().map(data).collect()),
        serde_json::Value::Object(fields) => Data::Map(
            fields
                .iter()
                .map(|(key, value)| (key.clone(), data(value)))
                .collect(),
        ),
    }
}

fn example_nodes(nodes: &serde_json::Value) -> Vec<Change> {
    nodes
        .as_object()
        .expect("nodes by id")
        .iter()
        .map(|(id, node)| Change::put(at(id), data(node)))
        .collect()
}

/// The Luau that draws `id` of a surface's `nodes` and everything under it.
fn as_script(nodes: &serde_json::Value, id: &str) -> String {
    let node = &nodes[id];
    let mut under: Vec<(&str, &String)> = (nodes.as_object().expect("nodes by id").iter())
        .filter(|(_, node)| node["parent"] == id)
        .map(|(id, node)| (node["at"].as_str().expect("a position"), id))
        .collect();
    under.sort();
    let under: Vec<String> = under.iter().map(|(_, id)| as_script(nodes, id)).collect();
    let kind = node["k"].as_str().expect("a kind");
    let mut props = vec![format!("key = {id:?}")];
    for (name, value) in node["p"].as_object().into_iter().flatten() {
        match (kind, name.as_str()) {
            ("col", "head") => props.push(format!("label = {value}")),
            ("text", "text") | (_, "actions") => {}
            (_, "options") => {
                let options = value.to_string().replace('[', "{").replace(']', "}");
                props.push(format!("options = {options}"));
            }
            _ => props.push(format!("{name} = {value}")),
        }
    }
    if kind == "steps" {
        props.push("onSubmit = send".to_owned());
    }
    match kind {
        "text" => format!("ui.text({}, {{ {} }})", node["p"]["text"], props.join(", ")),
        _ => format!(
            "ui.{kind}({{ {} }}, {{ {} }})",
            props.join(", "),
            under.join(", ")
        ),
    }
}

fn example_step(
    window: &mut Window,
    nodes: &serde_json::Value,
    step: &serde_json::Value,
    lead: &str,
) {
    let (what, on) = step
        .as_object()
        .and_then(|step| step.iter().next())
        .expect("a step names one thing the person does");
    let id = (on.as_str().or_else(|| on[0].as_str())).unwrap_or_default();
    let last = |ending: &str| format!("{lead}{id}{ending}");
    match what.as_str() {
        "pick" => {
            let option = nodes[id]["p"]["options"]
                .as_array()
                .and_then(|options| options.iter().position(|option| *option == on[1]))
                .expect("an option of the choice");
            press_at(window, &last(&format!(".opt.{option}")));
        }
        "type" => {
            press_at(window, &last(""));
            type_text(window, on[1].as_str().expect("text"));
        }
        "retype" => {
            press_at(window, &last(""));
            end_of_line(window);
            for _ in 0..20 {
                press_key(window, Key::Backspace);
            }
            type_text(window, on[1].as_str().expect("text"));
        }
        "refuses" => {
            let run = calls(window);
            assert!(run.is_empty(), "nothing is sent: {run:?}");
            let fields = on.as_object().expect("reasons by field");
            for (id, why) in fields {
                let shown = format!("{lead}{id}.error");
                assert!(window.rt.find(&shown).is_some(), "{shown} shows");
                assert!(said(window).contains(why.as_str().expect("a reason")));
            }
            let tree = window.tree();
            let has_keyboard = |id: &String| {
                let field = input(&tree, &format!("{lead}{id}"));
                let states = field.and_then(|field| field["states"].as_array());
                states.is_some_and(|states| states.iter().any(|state| state == "focused"))
            };
            assert!(
                fields.keys().any(has_keyboard),
                "a refused field has the keyboard"
            );
        }
        "submit" if nodes[id]["k"] == "field" => press_return(window),
        "check" | "press" => press_at(window, &last("")),
        "keep" => press_at(window, &last(".next")),
        "skip" => press_at(window, &last(".skip")),
        "jump" => press_at(window, &last(&format!(".dot.{}", on[1]))),
        "submit" => {
            let ending = if nodes[id]["k"] == "steps" {
                ".send"
            } else {
                ".submit"
            };
            press_at(window, &last(ending));
        }
        other => panic!("no such step {other}"),
    }
}

#[test]
fn a_surface_sends_the_answers_of_the_examples_the_phone_shares() {
    let _turn = pointer();
    let examples: serde_json::Value = serde_json::from_str(include_str!(
        "../../../../internal/surface/testdata/answers.json"
    ))
    .expect("the examples are JSON");
    for example in examples.as_array().expect("a list of examples") {
        let name = &example["name"];
        let nodes = &example["nodes"];
        let mut window = boards_sized(&["board"], (300.0, 800.0));
        apply(&mut window, example_nodes(nodes));
        for step in example["does"].as_array().expect("steps") {
            example_step(&mut window, nodes, step, "board/kanban.board/");
        }
        let runs = calls(&mut window);
        assert_eq!(runs.len(), 1, "{name}: {runs:?}");
        let sends = &example["sends"];
        let mut args = sends["args"].clone();
        args["id"] = sends["node_id"].clone();
        args["surface"] = "board".into();
        assert_eq!(sends["action"], runs[0].command.as_str(), "{name}");
        assert_eq!(data(&args), runs[0].args, "{name}");
    }
}

#[test]
fn a_scripts_steps_send_the_answers_a_surfaces_steps_do() {
    let _turn = pointer();
    let examples: serde_json::Value = serde_json::from_str(include_str!(
        "../../../../internal/surface/testdata/answers.json"
    ))
    .expect("the examples are JSON");
    let steps = |example: &&serde_json::Value| {
        let sender = example["sends"]["node_id"].as_str().expect("a node");
        let typed = |node: &serde_json::Value| !node["p"]["type"].is_null();
        let mut nodes = example["nodes"].as_object().expect("nodes by id").values();
        example["nodes"][sender]["k"] == "steps" && !nodes.any(typed)
    };
    let examples = examples.as_array().expect("a list of examples");
    let mut compared = 0;
    for example in examples.iter().filter(steps) {
        let (name, nodes) = (&example["name"], &example["nodes"]);
        let source = format!(
            r#"
local ui = require("@rune/ui")
local attn = require("@attn/attn")
local function send(event)
	attn.run("send", {{ items = event.items, values = event.values }})
end
return {{ render = function() return ui.col({{ grow = 1 }}, {{ {} }}) end }}
"#,
            as_script(nodes, example["sends"]["node_id"].as_str().expect("a node"))
        );
        let screens = [("board", source.as_str())];
        let mut window = Window::module_screens("post", &screens, (300.0, 800.0), |world| {
            world.scripts.keep_fields(fields);
        });
        window.frames(3);
        for step in example["does"].as_array().expect("steps") {
            example_step(&mut window, nodes, step, &attn_tile::part_key("board", ""));
        }
        let runs = calls(&mut window);
        assert_eq!(runs.len(), 1, "{name}: {runs:?}");
        let sends = &example["sends"]["args"];
        assert_eq!(data(sends), runs[0].args, "{name}");
        compared += 1;
    }
    assert!(compared > 1, "the examples have steps");
}

#[test]
fn nested_steps_and_digit_press_preserve_multiple_initial_value_and_dispatch_change() {
    let mut window = boards(&["board"]);
    apply(
        &mut window,
        vec![
            node(
                "wrap",
                "col",
                "",
                "a",
                map(&[("head", Data::from("Wrapper"))]),
            ),
            node("review", "steps", "wrap", "a", map(&[])),
            node(
                "item1",
                "col",
                "review",
                "a",
                map(&[("head", Data::from("Step 1"))]),
            ),
            node(
                "tags",
                "choice",
                "item1",
                "a",
                map(&[
                    ("label", Data::from("Tags")),
                    (
                        "options",
                        Data::List(vec![Data::from("alpha"), Data::from("beta")]),
                    ),
                    ("multiple", Data::Bool(true)),
                    ("value", Data::from("alpha")),
                    ("actions", map(&[("change", Data::from("tag_changed"))])),
                ]),
            ),
            node(
                "item2",
                "col",
                "review",
                "b",
                map(&[("head", Data::from("Step 2"))]),
            ),
            text("t2", "item2", "a", "Second step body"),
        ],
    );

    window.update_tx(|w, tx| {
        let ev = KeyEvent {
            key: Key::Text("2".into()),
            mods: Mods::default(),
        };
        assert!(w.scripts.press_surface_key(&"board".to_owned(), &ev, tx));
    });
    window.frames(2);

    let runs = calls(&mut window);
    assert_eq!(runs.len(), 1, "expected change action call: {runs:?}");
    assert_eq!(runs[0].command, "tag_changed");
    let Data::Map(args) = &runs[0].args else {
        panic!("expected map args: {:?}", runs[0].args);
    };
    assert_eq!(
        args.get("values"),
        Some(&Data::List(vec![Data::from("alpha"), Data::from("beta")]))
    );

    window.update_tx(|w, tx| {
        let ev = KeyEvent {
            key: Key::Enter,
            mods: Mods::default(),
        };
        assert!(w.scripts.press_surface_key(&"board".to_owned(), &ev, tx));
    });
    window.frames(2);
    assert!(
        said(&window).contains("Second step body"),
        "{}",
        said(&window)
    );
}

#[test]
fn press_surface_key_runs_bound_keys_and_ignores_inactive_steps() {
    let _turn = pointer();
    let mut window = boards(&["board"]);
    apply(
        &mut window,
        vec![
            node(
                "review",
                "steps",
                "",
                "a",
                map(&[("submit", Data::from("Finish"))]),
            ),
            node(
                "item1",
                "col",
                "review",
                "a",
                map(&[
                    ("head", Data::from("Step 1")),
                    ("keys", map(&[("x", Data::from("act_one"))])),
                ]),
            ),
            node(
                "item2",
                "col",
                "review",
                "b",
                map(&[
                    ("head", Data::from("Step 2")),
                    ("keys", map(&[("y", Data::from("act_two"))])),
                ]),
            ),
        ],
    );

    window.update_tx(|w, tx| {
        let inactive = KeyEvent {
            key: Key::Text("y".into()),
            mods: Mods::default(),
        };
        assert!(
            !w.scripts
                .press_surface_key(&"board".to_owned(), &inactive, tx)
        );
        let active = KeyEvent {
            key: Key::Text("x".into()),
            mods: Mods::default(),
        };
        assert!(
            w.scripts
                .press_surface_key(&"board".to_owned(), &active, tx)
        );
    });
    window.frames(2);

    let runs = calls(&mut window);
    assert_eq!(runs.len(), 1, "expected 1 bound key call: {runs:?}");
    assert_eq!(runs[0].command, "act_one");
}

#[test]
fn closing_a_surface_screen_with_key_handlers_frees_its_screen() {
    let _turn = pointer();
    let pictures: attn_tile::Pictures = std::rc::Rc::new(std::collections::HashMap::new());
    let mut window = boards(&["board"]);
    window.update(|w| {
        w.pictures = Some(pictures.clone());
    });
    apply(
        &mut window,
        vec![
            node(
                "review",
                "steps",
                "",
                "a",
                map(&[("submit", Data::from("Finish"))]),
            ),
            node(
                "item1",
                "col",
                "review",
                "a",
                map(&[
                    ("head", Data::from("Step 1")),
                    ("keys", map(&[("x", Data::from("act_one"))])),
                ]),
            ),
            node(
                "pick1",
                "choice",
                "item1",
                "a",
                map(&[
                    ("label", Data::from("Pick")),
                    (
                        "options",
                        Data::List(vec![Data::from("Keep"), Data::from("Drop")]),
                    ),
                ]),
            ),
        ],
    );
    assert_eq!(
        std::rc::Rc::strong_count(&pictures),
        3,
        "expected test, world, and live screen to hold pictures"
    );

    window.update_tx(|w, tx| {
        let ev = KeyEvent {
            key: Key::Text("x".into()),
            mods: Mods::default(),
        };
        assert!(w.scripts.press_surface_key(&"board".to_owned(), &ev, tx));
        w.shown.clear();
        w.screens.clear();
        w.pictures = None;
        w.scripts.forget(&std::collections::HashSet::new());
    });
    window.frames(2);

    assert_eq!(
        std::rc::Rc::strong_count(&pictures),
        1,
        "closed surface screen stayed alive after forget"
    );
}

#[test]
fn a_surface_draws_again_in_the_scheme_its_host_changes_to() {
    let mut window = boards(&["a"]);
    apply(&mut window, vec![text("said", "", "a", "Ship it")]);
    let ink = |window: &Window| {
        (window.rt.elements().into_iter())
            .find(|e| e.text.as_deref() == Some("Ship it"))
            .expect("the text is drawn")
            .text_color
    };
    let tokyo = std::rc::Rc::new(attn_ui::colors::scheme_for(Some("tokyo-night")).clone());
    let before = ink(&window);
    window.update(|world| world.scripts.draw_in(&tokyo));
    window.frames(2);
    assert_ne!(ink(&window), before);
    assert_eq!(ink(&window), Some(tokyo.colors(true).ui.text_primary));
}

/// A node as an asker writes it, its props in `props` and its children in `children`.
fn part(id: &str, kind: &str, props: &[(&str, Data)], children: Vec<Data>) -> Data {
    map(&[
        ("id", Data::from(id)),
        ("k", Data::from(kind)),
        ("p", map(props)),
        ("c", Data::List(children)),
    ])
}

#[test]
fn what_a_person_put_in_a_dialog_outlasts_a_change_of_its_body_and_stays_while_attn_checks() {
    let _turn = pointer();
    const DIALOG: &str = r#"
local ui = require("@rune/ui")
return { render = function() return ui.surface({ from = "body" }) end }
"#;
    let body = |lead: &str| {
        let label = |text: &str| ("label", Data::from(text));
        let options = ["Red", "Blue"].map(Data::from).to_vec();
        let inputs = vec![
            part("name", "field", &[label("Name")], Vec::new()),
            part(
                "ink",
                "choice",
                &[label("Ink"), ("options", Data::List(options))],
                Vec::new(),
            ),
            part("seal", "check", &[label("Seal it")], Vec::new()),
        ];
        let lead = part("lead", "text", &[("text", Data::from(lead))], Vec::new());
        Body::of(&[lead, part("all", "col", &[], inputs)]).expect("a body that fits")
    };
    let mut window = Window::module_screens("asks", &[("ask", DIALOG)], (400.0, 300.0), |world| {
        world.scripts.keep_fields(fields);
        world.body_held = Some(false);
    });
    let put = |window: &mut Window, body: &Body| {
        window.update(|world| world.scripts.put_body(Some(body)));
        window.frames(3);
    };
    let answers = |window: &mut Window| {
        let mut given = None;
        window.update_tx(|world, tx| {
            given = Some(world.scripts.answers(&"ask".to_owned(), true, tx));
        });
        given.expect("the update ran").expect("everything fits")
    };
    let wanted = |name: &str, ink: &str, seal: bool| {
        BTreeMap::from([
            ("name".to_owned(), Data::from(name)),
            ("ink".to_owned(), Data::from(ink)),
            ("seal".to_owned(), Data::Bool(seal)),
        ])
    };
    put(&mut window, &body("Two letters wait."));
    press_at(&mut window, "ask/dialog.body/name");
    type_text(&mut window, "Ada");
    press_at(&mut window, "ask/dialog.body/ink.opt.1");
    press_at(&mut window, "ask/dialog.body/seal");
    assert_eq!(answers(&mut window), wanted("Ada", "Blue", true));

    put(&mut window, &body("Three letters wait."));
    assert!(said(&window).contains("Three letters wait."));
    assert_eq!(answers(&mut window), wanted("Ada", "Blue", true));

    window.update(|world| world.body_held = Some(true));
    window.frames(3);
    press_at(&mut window, "ask/dialog.body/ink.opt.0");
    press_at(&mut window, "ask/dialog.body/seal");
    assert_eq!(
        answers(&mut window),
        wanted("Ada", "Blue", true),
        "nothing changes while the asker checks"
    );
}

#[test]
fn the_fields_of_a_row_share_the_width_that_its_other_parts_leave_and_go_below_what_leaves_none() {
    let _turn = pointer();
    let drawn = |width: f32, lead: &str, props: &[(&str, Data)]| {
        let mut window = boards_sized(&["board"], (width, 300.0));
        let lead = map(&[("text", Data::from(lead))]);
        let send = map(&[("label", Data::from("Send"))]);
        apply(
            &mut window,
            vec![
                node("line", "row", "", "a", map(&[])),
                node("lead", "text", "line", "a", lead),
                node("from", "field", "line", "b", map(props)),
                node("to", "field", "line", "c", map(props)),
                node("send", "button", "line", "d", send),
            ],
        );
        ["from", "to", "send"].map(|id| {
            let at = bounds(&window, &format!("board/kanban.board/{id}"));
            assert!(at.0 >= 0.0 && at.0 + at.2 < width + 1.0, "{id}: {at:?}");
            at
        })
    };
    let named = [("label", Data::from("Name"))];
    for props in [&[][..], &named] {
        let [from, to, send] = drawn(400.0, "By", props);
        assert!((from.2 - to.2).abs() < 1.0, "{from:?} {to:?}");
        assert!(from.0 + from.2 <= to.0 && to.0 + to.2 <= send.0);
        assert!(from.2 > 130.0 && send.2 > 20.0, "{from:?} {send:?}");

        let asks = "Which branch should the agent rebase this change onto before it lands on main?";
        for (width, lead) in [(300.0, asks), (160.0, "By")] {
            let [from, to, send] = drawn(width, lead, props);
            assert!(from.2 > 100.0 && to.2 > 100.0, "{from:?} {to:?}");
            assert!(send.2 > 20.0, "{send:?}");
        }
    }
}
