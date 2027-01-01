//! The gallery's stories for the controls the app's chrome is built from: list rows, icon
//! buttons, chips and group heads. One story per control, a variant per state.

use rune::{Cx, El, Playground, Story, Tx, col, el};

use crate::Tokens;
use crate::blocks::{Passage, PassageColumn, PassageLine, PassageLook, PassageMarker, PassageRoom};
use crate::colors::scheme_for;
use crate::icon;
use crate::system::{
    GroupHead, IconButton, IconSize, ListRow, Reveal, Size, Space, Tone, count_badge, door,
    icon_button, number_chip, tag,
};

/// What a chrome story shows: the state its variant sets.
#[derive(Default)]
pub struct Chrome {
    pub rings: bool,
    pub lit: bool,
    pub chosen: bool,
    pub open: bool,
    pub long: bool,
    pub narrow: bool,
    pub disabled: bool,
    pub presses: u32,
}

/// How wide the sidebar's rows are: the sidebar at its default width and at its narrowest, less
/// its inset on both sides.
const WIDE: f32 = 240.0 - 2.0 * 6.0;
const NARROW: f32 = 200.0 - 2.0 * 6.0;
/// How wide a list in the Automations drawer is, where a select row lives: the drawer at its
/// share of a 1280-point window and at its narrowest, 420, less its body's 16 points each side.
const DRAWER_WIDE: f32 = 1280.0 * 0.42 - 2.0 * 16.0;
const DRAWER_NARROW: f32 = 420.0 - 2.0 * 16.0;

/// How wide the agents picker is under the waiting count, and room for 12 agents of a chain.
const CHAIN_WIDTH: f32 = 600.0;
const CHAIN_ROOM: f32 = 280.0;

/// How wide a found conversation's row is: in the agents picker, and in Sessions beside the open
/// conversation in a narrow window.
const FOUND_WIDE: f32 = 600.0;
const FOUND_NARROW: f32 = 320.0;
const LONG_SAID: &str =
    "and the keeper fills it at dusk, trims the wick, wipes the glass and writes the hour down";

/// The longest names a row meets: a session named after its worktree's folder, and a desktop
/// named by a person.
const LONG_AGENT: &str = "attn--ds-page-blocks-delegation-appearance-landing-two";
const LONG_DESKTOP: &str = "Design system review with the Orchestrator and five Builders";

/// One sheet a state sheet draws from a chrome story: its name, its story, the keys it draws in
/// rows, and its columns as label, variant, gesture (`""`, `"hover"`, `"press"`, `"tab"`) and
/// the suffix of the key the gesture lands on.
pub struct ChromeSheet {
    pub name: &'static str,
    pub story: &'static str,
    pub keys: &'static [&'static str],
    pub columns: &'static [(&'static str, &'static str, &'static str, &'static str)],
}

const PRESSABLE: &[(&str, &str, &str, &str)] = &[
    ("Rest", "Rest", "", ""),
    ("Hover", "Rest", "hover", ""),
    ("Pressed", "Rest", "press", ""),
    ("Focus", "Rest", "tab", ""),
    ("In view", "In view", "", ""),
    ("In view, hover", "In view", "hover", ""),
    ("In view, focus", "In view", "tab", ""),
    ("Chosen", "Chosen", "", ""),
    ("Chosen, hover", "Chosen", "hover", ""),
    ("Chosen, focus", "Chosen", "tab", ""),
    ("Long", "Long", "", ""),
    ("Long, hover", "Long", "hover", ""),
    ("Narrow long", "Narrow long", "", ""),
];

pub const CHROME_SHEETS: &[ChromeSheet] = &[
    ChromeSheet {
        name: "chrome-list-row",
        story: "Chrome/List row",
        keys: &["row.agent", "row.nav", "row.tile", "row.two"],
        columns: PRESSABLE,
    },
    ChromeSheet {
        name: "chrome-list-row-kinds",
        story: "Chrome/List row",
        keys: &[
            "row.select",
            "row.keyed",
            "row.quiet",
            "row.crew",
            "row.tree",
            "row.dimmed",
            "row.still",
            "row.wrap",
            "row.wrapped",
        ],
        columns: &[
            ("Rest", "Rest", "", ""),
            ("Hover", "Rest", "hover", ""),
            ("Pressed", "Rest", "press", ""),
            ("Focus", "Rest", "tab", ""),
            ("Selected", "In view", "", ""),
            ("Selected, focus", "In view", "tab", ""),
            ("Long", "Long", "", ""),
            ("Narrow long", "Narrow long", "", ""),
            ("Disabled", "Disabled", "", ""),
        ],
    },
    ChromeSheet {
        name: "chrome-icon-button",
        story: "Chrome/Icon button",
        keys: &[
            "icon.18-in-26",
            "icon.mark-18-in-26",
            "icon.16-in-32",
            "icon.18-counted",
            "icon.18-dot",
            "icon.14-keys",
        ],
        columns: &[
            ("Rest", "Rest", "", ""),
            ("Hover", "Rest", "hover", ""),
            ("Pressed", "Rest", "press", ""),
            ("Focus", "Rest", "tab", ""),
            ("Open", "Open", "", ""),
            ("+ hover", "Open", "hover", ""),
            ("+ focus", "Open", "tab", ""),
            ("Disabled", "Disabled", "", ""),
            ("128", "Long", "", ""),
        ],
    },
    ChromeSheet {
        name: "chrome-found-passage",
        story: "Chrome/Found passage",
        keys: &[
            "found.prose",
            "found.heading",
            "found.item",
            "found.task",
            "found.code",
            "found.table",
        ],
        columns: &[
            ("Rest", "Rest", "", ""),
            ("Hover", "Rest", "hover", ""),
            ("In view", "In view", "", ""),
            ("Long", "Long", "", ""),
            ("Narrow long", "Narrow long", "", ""),
        ],
    },
    ChromeSheet {
        name: "chrome-group-head",
        story: "Chrome/Group head",
        keys: &[
            "head.current",
            "head.named",
            "head.empty",
            "head.section",
            "head.toggle",
        ],
        columns: &[
            ("Rest", "Rest", "", ""),
            ("Hover", "Rest", "hover", ""),
            ("Pressed", "Rest", "press", ""),
            ("Focus", "Rest", "tab", ""),
            ("Open", "Open", "", ""),
            ("Disabled", "Disabled", "", ""),
            ("Long", "Long", "", ""),
            ("Narrow long", "Narrow long", "", ""),
        ],
    },
    ChromeSheet {
        name: "chrome-agent-chain",
        story: "Chrome/Agent chain",
        keys: &["chain"],
        columns: &[("Rest", "Rest", "", ""), ("Long", "Long", "", "")],
    },
    ChromeSheet {
        name: "chrome-chip",
        story: "Chrome/Chip",
        keys: &[
            "chip.current",
            "chip.plain",
            "chip.empty",
            "chip.wide",
            "chip.count",
            "chip.count.wide",
            "chip.dots",
            "chip.pill",
            "chip.keys",
        ],
        columns: &[("Rest", "Rest", "", "")],
    },
];

pub fn stories<S: 'static>(playground: Playground<S>) -> Playground<S> {
    playground
        .story(
            Story::new("Chrome/List row", Chrome::default, list_rows)
                .variant("Rest", |_| {})
                .variant("Disabled", |s| s.disabled = true)
                .variant("In view", |s| s.lit = true)
                .variant("Chosen", |s| s.chosen = true)
                .variant("Long", |s| s.long = true)
                .variant("Narrow long", |s| {
                    s.narrow = true;
                    s.long = true;
                }),
        )
        .story(
            Story::new(
                "Chrome/Attributed group",
                Chrome::default,
                attributed_groups,
            )
            .variant("Rest", |_| {})
            .variant("In view", |s| s.lit = true)
            .variant("Long", |s| s.long = true)
            .variant("Narrow long", |s| {
                s.narrow = true;
                s.long = true;
            }),
        )
        .story(
            Story::new("Chrome/Found passage", Chrome::default, found_passages)
                .variant("Rest", |_| {})
                .variant("In view", |s| s.lit = true)
                .variant("Long", |s| s.long = true)
                .variant("Narrow long", |s| {
                    s.narrow = true;
                    s.long = true;
                }),
        )
        .story(
            Story::new("Chrome/Icon button", Chrome::default, icon_buttons)
                .variant("Rest", |_| {})
                .variant("Open", |s| s.open = true)
                .variant("Disabled", |s| s.disabled = true)
                .variant("Long", |s| s.long = true),
        )
        .story(
            Story::new("Chrome/Group head", Chrome::default, group_heads)
                .variant("Rest", |_| {})
                .variant("Open", |s| s.open = true)
                .variant("Disabled", |s| s.disabled = true)
                .variant("Long", |s| s.long = true)
                .variant("Narrow long", |s| {
                    s.narrow = true;
                    s.long = true;
                }),
        )
        .story(Story::new("Chrome/Chip", Chrome::default, chips).variant("Rest", |_| {}))
        .story(
            Story::new("Chrome/Agent chain", Chrome::default, chain)
                .variant("Rest", |_| {})
                .variant("Long", |s| s.long = true),
        )
        .story(
            Story::new("Chrome/Window", Chrome::default, window)
                .variant("Rest", |_| {})
                .variant("Lights", |s| s.lit = true),
        )
}

/// The chain of an agent that two others stand above, one of them closed, and in the long variant
/// one deeper than its panel has room to indent.
fn chain(s: &Chrome, cx: &mut Cx<Chrome>) -> El {
    let t = tokens(cx);
    let depth = if s.long { 14 } else { 3 };
    let lines = (1..=depth).map(|level| crate::blocks::ChainLine {
        name: match s.long {
            true => format!("{LONG_AGENT}-{level}"),
            false => ["Release plan", "Cache store", "Stream reader"][level - 1].to_owned(),
        },
        mark: (&icon::AGENT).into(),
        ink: t.text_tertiary,
        state: (level == 2).then(|| "closed".to_owned()),
        role: match s.long {
            true => Some(LONG_DESKTOP.to_owned()),
            false => (level == 1).then(|| "Orchestrator".to_owned()),
        },
        own: level == depth,
        closed: level == 2,
    });
    let chain = crate::blocks::agent_chain("chain", lines.collect(), CHAIN_WIDTH, &t);
    door::inset(col(), Space::S24, Space::S24)
        .w_full()
        .h_full()
        .fill(t.bg_panel)
        .child(col().w(CHAIN_WIDTH).h(CHAIN_ROOM).child(chain))
}

/// The title bar with its tools, a ring pointing at one of them, and a word at the window's
/// foot: past the window's own controls when it shows them.
fn window(s: &Chrome, cx: &mut Cx<Chrome>) -> El {
    let t = tokens(cx);
    let lights = s.lit.then_some(86.0);
    let tool = icon_button("window.tool", "Rename", &icon::PENCIL, IconSize::Regular).build(&t);
    let bar = crate::blocks::WindowBar::across(lights, None, &t)
        .key("window.bar")
        .child(tool.into());
    let said = crate::system::words("Ctrl+B then…", crate::system::Type::Body, t.text_primary);
    el().key("window")
        .w(640.0)
        .h(240.0)
        .fill(t.bg_app)
        .child(col().w_full().child(bar))
        .child(crate::blocks::pointing_ring(
            "window.ring",
            [lights.unwrap_or(8.0), 6.0, 28.0, 28.0],
            &t,
        ))
        .child(crate::blocks::at_foot(
            "window.foot",
            crate::Frame::panel(&t).draw_holding(said),
            crate::blocks::Foot::Centre,
        ))
}

fn tokens(cx: &Cx<Chrome>) -> Tokens {
    scheme_for(None).colors(cx.system_dark()).ui
}

/// Why a piece the story draws disabled is unavailable, and no words while it is available.
fn unavailable_because(s: &Chrome, why: &'static str) -> &'static str {
    if s.disabled { why } else { "" }
}

fn press(s: &mut Chrome, _: &mut Tx) {
    s.presses += 1;
}

/// The controls in a column as wide as the sidebar's rows, on the sidebar's surface.
fn stage(s: &Chrome, cx: &mut Cx<Chrome>, t: &Tokens, items: Vec<El>) -> El {
    if s.rings {
        cx.force_focus_rings();
    }
    let width = if s.narrow { NARROW } else { WIDE };
    el().key("stage.presses")
        .label(s.presses.to_string())
        .w_full()
        .h_full()
        .fill(t.bg_panel)
        .child(
            door::inset(col(), Space::S24, Space::S24)
                .child(door::gap(col(), Space::S12).w(width).children(items)),
        )
}

fn dot(t: &Tokens) -> El {
    door::corner(
        el().size(8.0, 8.0).fill(t.state_waiting),
        crate::system::Radius::Round,
    )
}

/// A row's hover controls, three of them.
fn row_controls(key: &str) -> Vec<IconButton> {
    vec![
        icon_button(
            format!("{key}.snooze"),
            "Snooze",
            crate::glyph::MOON,
            IconSize::Small,
        )
        .on_press(press),
        icon_button(
            format!("{key}.rename"),
            "Rename",
            &icon::PENCIL,
            IconSize::Small,
        )
        .on_press(press),
        icon_button(
            format!("{key}.close"),
            "Close",
            crate::glyph::TIMES,
            IconSize::Small,
        )
        .on_press(press),
    ]
}

fn list_rows(s: &Chrome, cx: &mut Cx<Chrome>) -> El {
    let t = tokens(cx);
    let name = if s.long { LONG_AGENT } else { "api-review" };
    let rows = vec![
        ListRow::new("row.agent", format!("Open {name}"))
            .lead(dot(&t))
            .title(name)
            .aside(crate::system::words(
                "5m",
                crate::system::Type::Small,
                t.text_tertiary,
            ))
            .badge(tag("row.agent.tag", "Builder", Tone::Neutral, &t))
            .hover_controls(row_controls("row.agent"))
            .in_view(s.lit)
            .chosen(s.chosen)
            .disabled(s.disabled)
            .build(&t)
            .on_press(press)
            .help(unavailable_because(s, "chrome's machine is offline")),
        ListRow::new("row.nav", "Home")
            .lead(crate::system::icon(
                &icon::HOME,
                IconSize::Regular,
                t.text_secondary,
            ))
            .quiet_title(if s.long {
                "Desktop overview of every desktop"
            } else {
                "Home"
            })
            .keys(Some("⌘⇧H".to_owned()), &t)
            .current(s.lit)
            .build(&t)
            .on_press(press),
        ListRow::new("row.tile", "Open notes.md")
            .lead(crate::system::icon(
                &icon::MARKDOWN,
                IconSize::Regular,
                t.text_tertiary,
            ))
            .title(if s.long { LONG_DESKTOP } else { "notes.md" })
            .aside(tag("row.tile.tag", "Doc", Tone::Neutral, &t))
            .hover_controls(row_controls("row.tile"))
            .in_view(s.lit)
            .build(&t)
            .on_press(press),
        ListRow::new("row.keyed", format!("Open {name}"))
            .lead(dot(&t))
            .title(name)
            .hover_controls([
                icon_button("row.keyed.reload", "Reload", &icon::PENCIL, IconSize::Small)
                    .keys(Some("⌘⇧R".to_owned()))
                    .on_press(press),
                icon_button("row.keyed.asks", "Asks", &icon::ASKS, IconSize::Small)
                    .count(Some("3".to_owned()))
                    .on_press(press),
            ])
            .build(&t)
            .on_press(press),
        ListRow::new("row.cursor", "Open calc.go")
            .role("option")
            .unfocusable()
            .title("calc.go")
            .cursor(s.lit)
            .selected(s.lit)
            .build(&t)
            .on_press(press),
        ListRow::new("row.chosen", "Open util.go")
            .role("option")
            .unfocusable()
            .title("util.go")
            .selected(s.lit)
            .build(&t)
            .on_press(press),
        ListRow::new("row.shown", "Open agent b")
            .unfocusable()
            .title("agent b")
            .in_view(s.lit)
            .build(&t)
            .on_press(press),
        ListRow::new("row.shown-cursor", "Open agent a")
            .unfocusable()
            .title("agent a")
            .in_view(s.lit)
            .cursor(s.lit)
            .build(&t)
            .on_press(press),
        rune::col().fill(t.bg_elevated).child(
            ListRow::new("row.raised", "Move to Doing")
                .title("Doing")
                .on(t.bg_elevated)
                .selected(true)
                .build(&t)
                .on_press(press),
        ),
        ListRow::new("row.wrapped", "Open the failed run")
            .lead(dot(&t))
            .title("Run failed: connect ECONNREFUSED /tmp/attn-501/daemon.sock")
            .tag(tag("row.wrapped.tag", "Failed", Tone::Bad, &t))
            .subtitle("Every day at 09:00", &t)
            .hover_controls(row_controls("row.wrapped"))
            .wrap()
            .build(&t)
            .on_press(press),
        ListRow::new("row.kept", "Open the failed task")
            .lead(dot(&t))
            .title("cargo test -p attn-app --test wire settings::outposts")
            .tag(tag("row.kept.tag", "Failed", Tone::Bad, &t))
            .controls(
                [crate::system::Button::new("Retry")
                    .size(Size::Compact)
                    .on_press(press)
                    .build(&t)
                    .key("row.kept.retry")
                    .into()],
                Reveal::Always,
            )
            .wrap()
            .build(&t)
            .on_press(press),
        ListRow::new("row.two", "Open the agent chain")
            .lead(dot(&t))
            .title(if s.long { LONG_AGENT } else { "chrome" })
            .subtitle(
                if s.long {
                    LONG_DESKTOP
                } else {
                    "Builder · `ai-sandbox`"
                },
                &t,
            )
            .hover_controls(row_controls("row.two"))
            .in_view(s.lit)
            .build(&t)
            .on_press(press),
        ListRow::new("row.select", "Nightly triage")
            .lead(dot(&t))
            .title(if s.long {
                LONG_DESKTOP
            } else {
                "Nightly triage"
            })
            .subtitle(
                if s.long {
                    LONG_AGENT
                } else {
                    "Every day at 09:00"
                },
                &t,
            )
            .tag(tag("row.select.tag", "Failed", Tone::Bad, &t))
            .controls(
                [crate::system::Button::new("Run now")
                    .size(Size::Compact)
                    .on_press(press)
                    .build(&t)
                    .key("row.select.run")
                    .into()],
                Reveal::Always,
            )
            .hover_controls(row_controls("row.select"))
            .select("row.select.open", "Open Nightly triage", press)
            .description("Every day at 09:00")
            .selected(s.lit)
            .checked(s.lit)
            .disabled(s.disabled)
            .build(&t)
            .w(if s.narrow { DRAWER_NARROW } else { DRAWER_WIDE }),
        ListRow::new("row.quiet", "Session api-review")
            .title(if s.long { LONG_AGENT } else { "api-review" })
            .subtitle("`~/projects/victor/attn--api-review`", &t)
            .controls(
                row_controls("row.quiet")
                    .into_iter()
                    .map(|b| b.build(&t).into()),
                Reveal::Quiet,
            )
            .selected(s.lit)
            .build(&t)
            .on_press(press),
        ListRow::new("row.tree", "Open notes")
            .depth(2)
            .lead(crate::system::icon(
                &icon::FOLDER,
                IconSize::Regular,
                t.text_tertiary,
            ))
            .title(if s.long { LONG_DESKTOP } else { "notes" })
            .selected(s.lit)
            .build(&t)
            .on_press(press),
        ListRow::new("row.branch", "Open Settings plan")
            .depth(1)
            .tree_lines(
                crate::system::TreeLines {
                    more: true,
                    ..Default::default()
                }
                .full_lead(),
            )
            .lead(crate::system::icon(
                &icon::AGENT,
                IconSize::Regular,
                t.text_secondary,
            ))
            .quiet_title(if s.long { LONG_AGENT } else { "Settings plan" })
            .subtitle("Orchestrator · idle", &t)
            .selected(s.lit)
            .build(&t)
            .on_press(press),
        ListRow::new("row.crew", "Start Archivist")
            .lead(dot(&t))
            .title(if s.long { LONG_AGENT } else { "Archivist" })
            .hover_controls([
                icon_button("row.crew.actions", "Actions", "•••", IconSize::Small).on_press(press),
            ])
            .controls(
                [
                    icon_button("row.crew.start", "Start", &icon::CREW_SUN, IconSize::Small)
                        .on_press(press)
                        .build(&t)
                        .into(),
                ],
                Reveal::Always,
            )
            .selected(s.lit)
            .build(&t)
            .on_press(press),
        ListRow::new("row.still", "Split right")
            .lead(dot(&t))
            .title("Split right")
            .subtitle(
                if s.long {
                    "Opens the focused tile's terminal beside it on the same desktop"
                } else {
                    "Beside the focused tile"
                },
                &t,
            )
            .aside(crate::system::keycaps(["⌘", "D"], &t))
            .still()
            .build(&t),
        ListRow::new("row.wrap", "docs-pass")
            .lead(dot(&t).key("row.wrap.lead"))
            .title("docs-pass")
            .subtitle(
                if s.long {
                    "Turn running. Gets up to 60s to finish, then it is stopped."
                } else {
                    "Idle."
                },
                &t,
            )
            .still()
            .wrap()
            .build(&t),
        ListRow::new("row.dimmed", "Closed session docs-pass")
            .lead(dot(&t))
            .title(if s.long { LONG_AGENT } else { "docs-pass" })
            .aside(crate::system::words(
                "2h",
                crate::system::Type::Small,
                t.text_tertiary,
            ))
            .dimmed(true)
            .selected(s.lit)
            .build(&t)
            .on_press(press),
    ];
    stage(s, cx, &t, rows)
}

/// Rows under who they come from, as the Asks sheet lists each agent's asks: an agent with two,
/// a section's name, and an agent with one.
fn attributed_groups(s: &Chrome, cx: &mut Cx<Chrome>) -> El {
    let t = tokens(cx);
    let name = if s.long { LONG_AGENT } else { "api-review" };
    let row = |key: &str, title: &str, age: &str| {
        ListRow::new(key.to_owned(), format!("{title} {age}"))
            .title(title.to_owned())
            .aside(crate::system::words(
                age.to_owned(),
                crate::system::Type::Mono,
                t.text_tertiary,
            ))
            .selected(s.lit && key == "group.a.one")
            .compact()
            .build(&t)
            .on_press(press)
    };
    let byline = |key: &str, said: &str| {
        crate::system::words(said.to_owned(), crate::system::Type::Small, t.text_tertiary)
            .key(key.to_owned())
            .single_line()
            .truncate()
    };
    let groups = col()
        .w_full()
        .child(ListRow::attributed(
            "group.a",
            true,
            Some(dot(&t).key("group.a.mark")),
            byline("group.a.by", name),
            [
                row("group.a.one", "Cache store", "12m"),
                row("group.a.two", "Drop the legacy session index?", "4m"),
            ],
        ))
        .child(ListRow::section_note("group.section", false, "Snoozed", &t))
        .child(ListRow::attributed(
            "group.b",
            true,
            Some(dot(&t)),
            byline("group.b.by", "release-bot"),
            [row("group.b.one", "Ship on that date?", "30m")],
        ));
    stage(s, cx, &t, vec![groups])
}

/// A line with a wash over each `lantern` in it.
fn found_line(said: &str) -> PassageLine {
    let marks = said.match_indices("lantern");
    PassageLine {
        text: said.to_owned(),
        marks: marks.map(|(at, word)| at..at + word.len()).collect(),
        ..PassageLine::default()
    }
}

fn found_passages(s: &Chrome, cx: &mut Cx<Chrome>) -> El {
    let t = tokens(cx);
    let more = |said: &str| match s.long {
        true => found_line(&format!("{said}, {LONG_SAID}")),
        false => found_line(said),
    };
    let looks = vec![
        (4..17, PassageLook::Strong),
        (26..34, PassageLook::Code),
        (42..50, PassageLook::Link),
    ];
    let prose = PassageLine {
        looks,
        ..more("The brass lantern hangs by pier.txt and a red buoy")
    };
    let column = |head: &str, cell: &str| PassageColumn {
        head: found_line(head),
        cell: more(cell),
    };
    let kinds = [
        ("prose", Passage::Prose(prose)),
        (
            "heading",
            Passage::Heading(more("The lantern"), Some(more("It hangs on the pier"))),
        ),
        (
            "item",
            Passage::Item(PassageMarker::Number(12), more("Fill the lantern")),
        ),
        (
            "task",
            Passage::Item(
                PassageMarker::Task { done: true },
                more("Trim the lantern's wick"),
            ),
        ),
        (
            "code",
            Passage::Code(vec![more("light lantern"), more("    watch pier")]),
        ),
        (
            "table",
            Passage::Table {
                columns: vec![
                    column("Place", "Pier"),
                    column("Light", "brass lantern"),
                    column("Keeper", "Ada"),
                ],
                found: 1,
            },
        ),
    ];
    let room = match s.narrow {
        true => PassageRoom::Narrow,
        false => PassageRoom::Wide,
    };
    let rows = kinds.map(|(kind, passage)| {
        let key = format!("found.{kind}");
        let title = if s.long { LONG_SAID } else { "Harbor lights" };
        let passage = passage.build(format!("{key}.part"), "you", &["agent", "you"], room, &t);
        ListRow::new(key, title)
            .lead(dot(&t))
            .title(title.to_owned())
            .aside(crate::system::words(
                "4m",
                crate::system::Type::Mono,
                t.text_tertiary,
            ))
            .body(passage)
            .selected(s.lit)
            .build(&t)
            .on_press(press)
    });
    let width = if s.narrow { FOUND_NARROW } else { FOUND_WIDE };
    stage(s, cx, &t, vec![col().w(width).children(rows)])
}

fn icon_buttons(s: &Chrome, cx: &mut Cx<Chrome>) -> El {
    let t = tokens(cx);
    let count = if s.long { "128" } else { "3" };
    let button = |key: &str, glyph: crate::Glyph, size: IconSize| {
        icon_button(key, key, glyph, size)
            .expanded(s.open)
            .disabled(s.disabled)
            .help(unavailable_because(s, "Nothing waits here yet"))
            .on_press(press)
    };
    let items = vec![
        button("icon.18-in-26", (&icon::BELL).into(), IconSize::Large)
            .build(&t)
            .into(),
        button(
            "icon.mark-18-in-26",
            crate::glyph::TIMES.into(),
            IconSize::Large,
        )
        .build(&t)
        .into(),
        button("icon.16-in-32", (&icon::PENCIL).into(), IconSize::Regular)
            .size(Size::Regular)
            .build(&t)
            .into(),
        button("icon.18-counted", (&icon::ASKS).into(), IconSize::Large)
            .count(Some(count.to_owned()))
            .build(&t)
            .into(),
        button("icon.18-dot", (&icon::BELL).into(), IconSize::Large)
            .dot(Some(if s.long { t.error } else { t.accent }))
            .build(&t)
            .into(),
        button("icon.14-keys", (&icon::PENCIL).into(), IconSize::Small)
            .keys(Some(if s.long { "⌘⇧⌫" } else { "R" }.to_owned()))
            .build(&t)
            .into(),
    ];
    stage(
        s,
        cx,
        &t,
        items.into_iter().map(|e: El| e.self_start()).collect(),
    )
}

fn group_heads(s: &Chrome, cx: &mut Cx<Chrome>) -> El {
    let t = tokens(cx);
    let name = if s.long { LONG_DESKTOP } else { "Reviews" };
    let heads = vec![
        GroupHead::new("head.current", "Open Desktop 1")
            .mark(number_chip(1, true, false, &t))
            .keys(Some("⌃1".to_owned()))
            .build(&t)
            .on_press(press),
        GroupHead::new("head.named", format!("Open {name}"))
            .mark(number_chip(2, false, false, &t))
            .name(name)
            .keys(Some("⌃2".to_owned()))
            .build(&t)
            .on_press(press),
        GroupHead::new("head.empty", "Open Desktop 12")
            .mark(number_chip(12, false, true, &t))
            .controls(row_controls("head.empty"))
            .disabled(s.disabled)
            .build(&t)
            .on_press(press)
            .help(unavailable_because(
                s,
                "Desktop 12 is on a machine that is offline",
            )),
        GroupHead::new("head.section", "Crew")
            .heading()
            .section("Crew")
            .trailing(
                crate::system::Button::new("manage")
                    .look(crate::system::Look::Quiet)
                    .size(Size::Compact)
                    .on_press(press)
                    .build(&t)
                    .into(),
            )
            .build(&t),
        GroupHead::new("head.toggle", "2 more agents")
            .open(s.open)
            .section(if s.long {
                LONG_DESKTOP
            } else {
                "2 more agents"
            })
            .keys(Some("⌘⇧A".to_owned()))
            .disabled(s.disabled)
            .build(&t)
            .on_press(press),
    ];
    stage(s, cx, &t, heads)
}

/// Every state dot: filled, hollow and square, small and regular.
fn dots(t: &Tokens) -> El {
    use crate::system::{DotShape, DotSize, dot};
    door::gap(rune::row().items_center(), Space::S8).children(
        [DotSize::Small, DotSize::Regular]
            .into_iter()
            .flat_map(|size| {
                [DotShape::Filled, DotShape::Hollow, DotShape::Square]
                    .map(|shape| dot(t.state_working, shape, size))
            }),
    )
}

fn chips(s: &Chrome, cx: &mut Cx<Chrome>) -> El {
    let t = tokens(cx);
    let items = vec![
        number_chip(1, true, false, &t).key("chip.current"),
        number_chip(2, false, false, &t).key("chip.plain"),
        number_chip(3, false, true, &t).key("chip.empty"),
        number_chip(12, false, false, &t).key("chip.wide"),
        count_badge(3, t.warning, crate::ink_on(t.warning, &t)).key("chip.count"),
        count_badge(128, t.warning, crate::ink_on(t.warning, &t)).key("chip.count.wide"),
        dots(&t).key("chip.dots"),
        crate::system::pill("chip.pill", "Set up ⏎", &t),
        crate::system::keys_hint(["⌘", "⇧", "K"], "Open the palette", &t).key("chip.keys"),
    ];
    stage(
        s,
        cx,
        &t,
        items.into_iter().map(|e| e.self_start()).collect(),
    )
}
