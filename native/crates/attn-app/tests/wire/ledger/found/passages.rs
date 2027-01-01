use super::super::super::palette::{chord, press};
use super::*;

/// A message, what its row shows of it, one text for each part, and the words with a wash.
type Shown = (
    &'static str,
    &'static [&'static str],
    &'static [&'static str],
);

const KINDS: [(&str, Shown); 14] = [
    (
        "prose",
        (
            "The pier is dark.\n\nHang a lantern\nby the steps.",
            &["Hang a lantern by the steps."],
            &["lantern"],
        ),
    ),
    (
        "a match far into prose",
        (
            "The harbor crew walked the whole pier twice on Sunday evening and then wrote down that the lantern by the steps is out.",
            &[
                "…pier twice on Sunday evening and then wrote down that the lantern by the steps is out.",
            ],
            &["lantern"],
        ),
    ),
    (
        "a heading",
        (
            "Intro.\n\n## The **brass** lantern\n\nSalt does not harm it.\n\nMore.",
            &["The brass lantern", "Salt does not harm it."],
            &["lantern"],
        ),
    ),
    (
        "a list item",
        (
            "- Oil the hinge\n- Light the lantern\n- Go home",
            &["•", "Light the lantern"],
            &["lantern"],
        ),
    ),
    (
        "a numbered item",
        (
            "3. Oil the hinge\n4. Light the lantern",
            &["4.", "Light the lantern"],
            &["lantern"],
        ),
    ),
    (
        "a code block",
        (
            "Run this:\n\n```sh\ncd pier\n  lantern --on\n  lamp --list\nexit\n```",
            &["lantern --on", "lamp --list"],
            &["lantern"],
        ),
    ),
    (
        "a fence that never closes",
        (
            "```\nlantern **--on**\n\nexit",
            &["lantern **--on**", "exit"],
            &["lantern"],
        ),
    ),
    (
        "a table with code and an escaped pipe",
        (
            "| Place | Light | Note |\n|---|---|---|\n| Quay | none | dark |\n| Pier | `on \\| lantern` | bright |",
            &["Place", "Pier", "Light", "on | lantern"],
            &["lantern"],
        ),
    ),
    (
        "a match in a table's header",
        (
            "| Place | The lantern |\n|---|---|\n| Quay | out |\n| Pier | lit |",
            &["Place", "Quay", "The lantern", "out"],
            &["lantern"],
        ),
    ),
    (
        "inline code",
        (
            "Type `lantern on` and wait.",
            &["Type lantern on and wait."],
            &["lantern"],
        ),
    ),
    (
        "bold",
        (
            "Keep **the lantern dry** &amp; lit.",
            &["Keep the lantern dry & lit."],
            &["lantern"],
        ),
    ),
    (
        "a link's words",
        (
            "Read [the lantern page](https://harbor.test/lantern) first.",
            &["Read the lantern page first."],
            &["lantern"],
        ),
    ),
    (
        "only a link's address",
        (
            "Read [this page](https://harbor.test/lantern) first.",
            &["Read this page harbor.test/lantern first."],
            &["lantern"],
        ),
    ),
    (
        "HTML that attn draws",
        (
            "<details><summary>Lights</summary>\n\nA <b>lantern</b> is out.\n\n</details>",
            &["A lantern is out."],
            &["lantern"],
        ),
    ),
];

const ROW: &str = "ledger.row.said.lamp";

/// What the row shows after who said it, one text for each part.
fn passage(world: &World) -> Vec<String> {
    let row = world.screen().descendants(Target::key(ROW)).into_iter();
    row.skip_while(|n| n.key.as_deref() != Some("ledger.row.said.lamp.excerpt.who"))
        .skip(1)
        .filter_map(|n| n.name)
        .collect()
}

fn best(text: &str) -> Vec<SaidConversation> {
    vec![SaidConversation {
        best: said(1, "final", text),
        ..conversation(closed_lamp(), 1, 1)
    }]
}

#[test]
fn a_match_shows_as_the_kind_of_text_it_is_in_without_the_signs_of_markdown() {
    for (kind, (text, parts, washed)) in KINDS {
        let mut world = world();
        world
            .daemon
            .on("conversation_search", move |r| found(r, best(text)));
        search(&mut world, "lantern");
        assert_eq!(passage(&world), parts, "{kind}");
        assert_eq!(world.washed_in(ROW), washed, "{kind}");
    }
}

#[test]
fn the_part_with_the_most_words_shows_and_words_side_by_side_have_one_wash() {
    let mut world = world();
    world.daemon.on("conversation_search", |r| {
        let text = "A lantern is out.\n\nThe brass lantern is lit.";
        let mut found_here = best(text);
        let marks = [(2, 9), (23, 28), (29, 36)].map(|(start, end)| TextMark { start, end });
        found_here[0].best.marks = marks.to_vec();
        found(r, found_here)
    });
    search(&mut world, "brass lantern");
    assert_eq!(passage(&world), ["The brass lantern is lit."]);
    assert_eq!(world.washed_in(ROW), ["brass lantern"]);
}

#[test]
fn code_indented_with_wide_spaces_shows_its_words() {
    let mut world = world();
    world.daemon.on("conversation_search", |r| {
        found(r, best("```\n\u{a0}\u{a0}lantern\n pier\n```"))
    });
    search(&mut world, "lantern");
    assert_eq!(passage(&world), ["\u{a0}\u{a0}lantern", " pier"]);
}

#[test]
fn a_table_shows_the_words_that_were_found_however_many_columns_it_has() {
    let head = "| A long name of a column |".repeat(11).replace("||", "|");
    let rule = "|---|".repeat(11).replace("||", "|");
    let cells = "| The keeper fills it with oil at dusk |"
        .repeat(10)
        .replace("||", "|");
    let text = format!("{head}\n{rule}\n{cells} and then trims the wick of the lantern |");
    for window in [(1400.0, 900.0), (800.0, 600.0)] {
        let mut world = world();
        world.resize(window);
        let message = text.clone();
        world
            .daemon
            .on("conversation_search", move |r| found(r, best(&message)));
        search(&mut world, "lantern");
        assert_eq!(world.washed_in(ROW), ["lantern"], "Sessions, {window:?}");

        press(&mut world, Key::Escape);
        world.gesture(|app| app.key(chord(Action::UiActionMenu)));
        world.gesture(|app| app.type_text("lantern"));
        world.advance(PAUSE);
        assert_eq!(
            world.washed_in("palette.row.said:lamp"),
            ["lantern"],
            "the palette, {window:?}"
        );
    }
}

#[test]
fn a_found_row_says_who_when_and_what_and_the_open_conversation_says_where() {
    let mut world = world();
    world.daemon.on("conversation_search", |r| {
        let mut lamp = conversation(closed_lamp(), 2, 1);
        lamp.session.branch = Some("main".into());
        found(r, vec![lamp])
    });
    search(&mut world, "lantern");
    let row = world.screen().descendants(Target::key(ROW));
    let shown: Vec<String> = row.into_iter().filter_map(|n| n.name).collect();
    assert_eq!(
        shown,
        [
            "10h",
            "More for Harbor lights",
            "agent",
            "The brass lantern, because salt does not harm it.",
        ]
    );
    assert_eq!(
        name(&world, "ledger.inspector.kicker"),
        "closed · claude · ~/projects/lamp · main"
    );
}
