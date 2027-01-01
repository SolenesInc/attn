//! The gallery's stories for what a desktop's tiles draw over and around their terminals: the
//! find and filter bars, the notices over a terminal, the strip under it, the review tabs and
//! the marks a drag leaves. One story each, a variant per state.

use rune::{Cx, El, Playground, Story, TextEdit, Tx, col, el};

use crate::blocks::{
    Block, Card, Checklist, FloatingPanel, HeaderEnd, IdLabel, IdMark, IdPlace, Inline, LaunchCard,
    LinkBar, Notice, Prose, Settling, SettlingChip, Stack, Status, StepMark, Tab, Tabs,
    TerminalBar, TileHeader, Verdict, VerdictChip, bar_link, drag_ghost, drop_target, id_list,
    id_scrim, lantern, machine_status, name_in_place, terminal_notices, tip,
};
use crate::colors::scheme_for;
use crate::system::{
    Button, DotShape, DotSize, IconSize, Look, Size, Space, TextInput, Type, Unread, door, dot,
    icon_button, words,
};
use crate::{Glyph, Tokens};

/// What a tile story shows: the state its variant sets.
#[derive(Default)]
pub struct Tiles {
    pub settling: Option<Settling>,
    pub mark_only: bool,
    pub on: bool,
    pub long: bool,
    pub empty: bool,
    pub smallest: bool,
    pub presses: u32,
    pub field: TextEdit,
}

/// The narrowest tile a terminal stands in: the smallest window, 800 by 600 at 150% text, split
/// in two side by side.
const SMALLEST: f32 = 533.0 / 2.0;
/// A story's terminal, as tall as a tile in the smallest window.
const TERMINAL_H: f32 = 260.0;
/// A tile at the default window's share of a row of two.
const WIDE: f32 = 620.0;

/// Every story of this module, by sheet: its name, its story, the keys of what it draws, its
/// variants in order (the first is its rest), and the key suffix hover and pressed aim at, or
/// `None` for a story that takes no pointer.
pub type TileSubject = (
    &'static str,
    &'static str,
    &'static [&'static str],
    &'static [&'static str],
    Option<&'static str>,
);

pub const TILE_SUBJECTS: &[TileSubject] = &[
    (
        "tile-find-bar",
        "Tiles/Find bar",
        &["story.tile"],
        &["Rest", "Focus", "Case on", "Long", "Smallest long"],
        Some(".find.case"),
    ),
    (
        "tile-filter",
        "Tiles/Filter",
        &["story.tile"],
        &["Rest", "Empty", "Long", "Smallest long"],
        Some(".filter.line.1"),
    ),
    (
        "tile-notices",
        "Tiles/Notices",
        &["story.tile"],
        &["Rest", "Focus", "Long", "Smallest long"],
        Some(".stale.reload"),
    ),
    (
        "tile-status",
        "Tiles/Status",
        &["story.tile"],
        &["Rest", "Long", "Smallest long"],
        None,
    ),
    (
        "tile-tabs",
        "Tiles/Tabs",
        &["story.tabs"],
        &["Rest", "Renamed", "Long", "Smallest long"],
        Some(".tab.1"),
    ),
    (
        "tile-link-bar",
        "Tiles/Link bar",
        &["story.links"],
        &["Rest", "Renamed", "Long", "Smallest long"],
        Some(".link.1"),
    ),
    (
        "tile-header",
        "Tiles/Header",
        &["story.agent", "story.doc"],
        &["Rest", "Focus", "Paused", "Kept", "Long", "Smallest long"],
        Some(".popout"),
    ),
    (
        "tile-annotations",
        "Tiles/Annotations",
        &["story.tile"],
        &["Rest", "Long", "Smallest long"],
        Some(".panel.send"),
    ),
    (
        "tile-id-labels",
        "Tiles/Id labels",
        &["story.tile"],
        &[
            "Rest",
            "Name in place",
            "Two letters",
            "Empty",
            "Long",
            "Smallest long",
        ],
        None,
    ),
    (
        "tile-launch",
        "Tiles/Launch",
        &["story.tile"],
        &["Rest", "Failed", "Long", "Smallest long"],
        Some(".launch.retry"),
    ),
    (
        "tile-drag",
        "Tiles/Drag",
        &["story.tile"],
        &["Rest", "Long"],
        None,
    ),
];

const LONG_COUNT: &str = "1,204 of 18,311";
const LONG_LINE: &str = "error[E0308]: mismatched types in attn--ds-chrome-tiles/native/crates/attn-app/src/desktop/view.rs:1325 expected `El`, found `Control`";
const LONG_PEER: &str = "“attn--ds-page-blocks-delegation-appearance-landing-two” on Design system review with the Orchestrator and five Builders";
const LONG_HOST: &str = "attn-linux-landing-runner-with-a-long-hostname";
const LONG_DOCUMENT: &str = "docs/internal/a-very-long-folder-name/trunk-based-development.md";

pub fn stories<S: 'static>(playground: Playground<S>) -> Playground<S> {
    let common = |story: Story<Tiles>| {
        story
            .variant("Long", |s| s.long = true)
            .variant("Smallest long", |s| {
                s.long = true;
                s.smallest = true;
            })
    };
    playground
        .story(common(
            Story::new("Tiles/Find bar", Tiles::default, find_story)
                .variant("Rest", |_| {})
                .variant("Focus", |_| {})
                .variant("Case on", |s| s.on = true),
        ))
        .story(common(
            Story::new("Tiles/Filter", Tiles::default, filter_story)
                .variant("Rest", |_| {})
                .variant("Empty", |s| s.empty = true),
        ))
        .story(common(
            Story::new("Tiles/Notices", Tiles::default, notices_story)
                .variant("Rest", |_| {})
                .variant("Focus", |_| {}),
        ))
        .story(common(
            Story::new("Tiles/Status", Tiles::default, status_story).variant("Rest", |_| {}),
        ))
        .story(common(
            Story::new("Tiles/Tabs", Tiles::default, tabs_story)
                .variant("Rest", |_| {})
                .variant("Renamed", |s| s.on = true),
        ))
        .story(common(
            Story::new("Tiles/Link bar", Tiles::default, link_bar_story)
                .variant("Rest", |_| {})
                .variant("Renamed", |s| s.on = true),
        ))
        .story(common(
            Story::new("Tiles/Header", Tiles::default, header_story)
                .variant("Rest", |s| s.settling = Some(Settling::Counting))
                .variant("Focus", |s| s.settling = Some(Settling::Counting))
                .variant("Paused", |s| s.settling = Some(Settling::Paused))
                .variant("Kept", |s| s.settling = Some(Settling::Kept)),
        ))
        .story(common(
            Story::new("Tiles/Annotations", Tiles::default, annotations_story)
                .variant("Rest", |_| {}),
        ))
        .story(common(
            Story::new("Tiles/Id labels", Tiles::default, id_labels_story)
                .variant("Rest", |_| {})
                .variant("Name in place", |s| s.on = true)
                .variant("Two letters", |s| s.mark_only = true)
                .variant("Empty", |s| s.empty = true),
        ))
        .story(common(
            Story::new("Tiles/Launch", Tiles::default, launch_story)
                .variant("Rest", |_| {})
                .variant("Failed", |s| s.on = true),
        ))
        .story(
            Story::new("Tiles/Drag", Tiles::default, drag_story)
                .variant("Rest", |_| {})
                .variant("Long", |s| s.long = true),
        )
}

fn tokens(cx: &Cx<Tiles>) -> Tokens {
    scheme_for(None).colors(cx.system_dark()).ui
}

fn pressed(s: &mut Tiles, _: &mut Tx) {
    s.presses += 1;
}

/// A tile's terminal, as wide as the variant's tile, with what lies over it.
fn terminal(s: &Tiles, t: &Tokens, over: Vec<El>) -> El {
    let width = if s.smallest { SMALLEST } else { WIDE };
    let tile = el()
        .key("story.tile")
        .w(width)
        .h(TERMINAL_H)
        .fill(t.bg_tile)
        .border(1.0, t.border)
        .children(over);
    stage(t, tile)
}

fn stage(t: &Tokens, content: El) -> El {
    let content = door::frame(col().child(content), Space::S24, Space::S24, Space::S24);
    el().w_full()
        .h_full()
        .fill(t.bg_panel)
        .child(col().w_full().h_full().center().child(content))
}

fn find_story(s: &Tiles, cx: &mut Cx<Tiles>) -> El {
    let t = tokens(cx);
    let key = "story.tile";
    let field = TextInput::new(&s.field)
        .key(format!("{key}.find.field"))
        .label("Find")
        .placeholder("Find")
        .on_edit(|s: &mut Tiles| &mut s.field);
    let bar = TerminalBar::new(format!("{key}.find"))
        .field(field, 160.0, &t)
        .push(
            TerminalBar::button(format!("{key}.find.case"), "Match case", "Aa", s.on)
                .on_press(pressed)
                .build(&t),
        )
        .count(
            format!("{key}.find.count"),
            if s.long { LONG_COUNT } else { "3 of 12" },
            &t,
        )
        .push(
            TerminalBar::button(
                format!("{key}.find.prev"),
                "Previous match",
                crate::glyph::PREVIOUS,
                false,
            )
            .on_press(pressed)
            .build(&t),
        )
        .push(
            TerminalBar::button(
                format!("{key}.find.next"),
                "Next match",
                crate::glyph::NEXT,
                false,
            )
            .on_press(pressed)
            .build(&t),
        )
        .push(
            TerminalBar::button(
                format!("{key}.find.close"),
                "Close find",
                crate::glyph::TIMES,
                false,
            )
            .on_press(pressed)
            .build(&t),
        )
        .build(&t);
    terminal(s, &t, vec![TerminalBar::corner(vec![bar])])
}

fn filter_story(s: &Tiles, cx: &mut Cx<Tiles>) -> El {
    let t = tokens(cx);
    let key = "story.tile";
    let field = TextInput::new(&s.field)
        .key(format!("{key}.filter.field"))
        .label("Filter block output")
        .placeholder("Filter block output")
        .on_edit(|s: &mut Tiles| &mut s.field);
    let bar = TerminalBar::new(format!("{key}.filter"))
        .field(field, 200.0, &t)
        .push(
            TerminalBar::button(format!("{key}.filter.case"), "Match case", "Aa", false).build(&t),
        )
        .count(
            format!("{key}.filter.count"),
            if s.empty { "0 lines" } else { "3 lines" },
            &t,
        )
        .push(
            TerminalBar::button(
                format!("{key}.filter.close"),
                "Close filter",
                crate::glyph::TIMES,
                false,
            )
            .build(&t),
        )
        .build(&t);
    let wash = t.find.alpha(0.45);
    let lines = if s.empty {
        vec![TerminalBar::none(
            format!("{key}.filter.empty"),
            "No matching lines",
            &t,
        )]
    } else {
        let said = |i: usize| match (s.long, i) {
            (true, _) => LONG_LINE.to_owned(),
            (false, 0) => "error: could not compile `attn-app`".to_owned(),
            (false, 1) => "error[E0308]: mismatched types".to_owned(),
            (false, _) => "error: aborting due to 2 previous errors".to_owned(),
        };
        (0..3)
            .map(|i| {
                TerminalBar::line(
                    format!("{key}.filter.line.{i}"),
                    "Scroll to line",
                    said(i),
                    &[(0, 5)],
                    wash,
                    &t,
                    |s: &mut Tiles| s.presses += 1,
                )
            })
            .collect()
    };
    let list = TerminalBar::list(format!("{key}.filter.results"), 160.0, lines, &t);
    terminal(s, &t, vec![TerminalBar::corner(vec![bar, list])])
}

fn notices_story(s: &Tiles, cx: &mut Cx<Tiles>) -> El {
    let t = tokens(cx);
    let peer = if s.long {
        LONG_PEER
    } else {
        "“reviewer” on this desktop"
    };
    let shared = Notice::warn(
        "story.tile.shared",
        format!(
            "This conversation is also open in {peer}. Two agent processes on one conversation split its history. Close one of them."
        ),
    )
    .build(&t);
    let reload = Button::new("Reload session")
        .look(Look::Plain)
        .size(Size::Compact)
        .on_press(pressed)
        .build(&t)
        .key("story.tile.stale.reload");
    let dismiss = icon_button(
        "story.tile.stale.dismiss",
        "Dismiss older-terminal notice",
        crate::glyph::TIMES,
        IconSize::Regular,
    )
    .on_press(pressed)
    .build(&t);
    let stale = Notice::info(
        "story.tile.stale",
        "This session is running an older terminal. Reload it to bring it up to date. An update normally swaps this out on its own. This one could not.",
    )
    .action(Inline::joined().child(reload.into()).child(dismiss.into()))
    .build(&t);
    terminal(
        s,
        &t,
        vec![terminal_notices(
            "story.tile.notices",
            vec![shared, stale],
            TERMINAL_H - 4.0 * 18.0,
            &t,
        )],
    )
}

fn status_story(s: &Tiles, cx: &mut Cx<Tiles>) -> El {
    let t = tokens(cx);
    let host = if s.long { LONG_HOST } else { "ai-sandbox" };
    let said = vec![
        (
            "story.tile.reach".to_owned(),
            format!("Reconnecting to {host}…"),
        ),
        (
            "story.tile.screen-on".to_owned(),
            format!("The screen is on {host}."),
        ),
        (
            "story.tile.refused".to_owned(),
            "3 keys may not have been sent".to_owned(),
        ),
    ];
    let label = said
        .iter()
        .map(|(_, said)| said.as_str())
        .collect::<Vec<_>>()
        .join(" ");
    let strip = machine_status("story.tile.status", label, said, true, &t);
    terminal(
        s,
        &t,
        vec![
            col()
                .pin(Some(0.0), None, Some(0.0), Some(0.0))
                .child(strip),
        ],
    )
}

/// A session's tile while its launch runs: its steps on a card, and in "Failed" or a long variant,
/// the failed step's error under it with Retry, Change…, Open terminal and Close.
fn launch_story(s: &Tiles, cx: &mut Cx<Tiles>) -> El {
    let t = tokens(cx);
    let key = "story.tile.launch";
    let failed = s.on || s.long;
    let (branch, error) = if s.long {
        (LONG_HOST, LONG_LINE)
    } else {
        (
            "brisk-heron",
            "fatal: a branch named 'brisk-heron' already exists",
        )
    };
    let worktree = format!("Create worktree {branch} from origin/main");
    let steps = Checklist::new(format!("{key}.steps"), "Steps")
        .step(
            format!("{key}.step.0"),
            "Read shop",
            StepMark::Done,
            Some("150 ms".into()),
        )
        .step(
            format!("{key}.step.1"),
            worktree,
            if failed {
                StepMark::Failed
            } else {
                StepMark::Running
            },
            (!failed).then(|| "3s".into()),
        );
    let steps = if failed {
        steps.error(format!("{key}.failed"), error)
    } else {
        steps.warning(format!("{LONG_HOST} not responding"))
    };
    let steps = steps.step(
        format!("{key}.step.2"),
        "Start Claude Code",
        StepMark::Pending,
        None,
    );
    let place = if s.long { LONG_DOCUMENT } else { "~/src/shop" };
    let title = if failed {
        "Claude Code did not start"
    } else {
        "Starting Claude Code"
    };
    let card = LaunchCard::new(key, title).place(place).steps(steps);
    let card = if failed {
        let button = |name: &'static str, cap: &str, look: Look, part: &str| {
            Button::new(name)
                .look(look)
                .size(Size::Compact)
                .keycap(cap)
                .on_press(pressed)
                .build(&t)
                .key(format!("{key}.{part}"))
        };
        card.action(button("Retry", "Enter", Look::Primary, "retry"))
            .action(button("Change…", "C", Look::Plain, "change"))
            .action(button("Open terminal", "T", Look::Plain, "terminal"))
            .close(button("Close", "Esc", Look::Plain, "close"))
            .note(
                Prose::hint(
                    format!("{key}.made"),
                    "Close removes this worktree and everything in it:",
                )
                .code(format!("~/src/shop--{branch}")),
            )
    } else {
        card
    };
    terminal(s, &t, vec![card.build(&t)])
}

fn tabs_story(s: &Tiles, cx: &mut Cx<Tiles>) -> El {
    let t = tokens(cx);
    let names = if s.long {
        [LONG_DOCUMENT, "plan.md", "glossary.md"]
    } else {
        ["plan.md", "review.md", "glossary.md"]
    };
    let tabs = names
        .iter()
        .enumerate()
        .fold(
            Tabs::new("story.tabs", "Open review documents"),
            |tabs, (i, name)| {
                let key = format!("story.tabs.tab.{i}");
                let close = icon_button(
                    format!("{key}.close"),
                    format!("Close {name}"),
                    crate::glyph::TIMES,
                    IconSize::Small,
                )
                .size(Size::Small)
                .on_press(pressed);
                let tab = Tab::new(key, *name)
                    .shown(i == 0)
                    .close((!s.on).then_some(close))
                    .corner_pin(s.on)
                    .unread(match i {
                        1 if s.on => Some(Unread::Some),
                        2 if s.on => Some(Unread::Count("3".into())),
                        _ => None,
                    });
                tabs.push(tab.build(&t).on_press(pressed))
            },
        )
        .build(&t);
    let width = if s.smallest { SMALLEST } else { WIDE };
    stage(&t, col().w(width).child(tabs))
}

fn link_bar_story(s: &Tiles, cx: &mut Cx<Tiles>) -> El {
    let t = tokens(cx);
    let names = if s.long {
        [LONG_DOCUMENT, "Mailbox", "Calendar"]
    } else if s.on {
        ["M", "D", "C"]
    } else {
        ["Mailbox", "Calendar", "Chat"]
    };
    let bar = names
        .iter()
        .enumerate()
        .fold(
            LinkBar::new("story.links", "Favorites"),
            |bar, (i, name)| {
                let key = format!("story.links.link.{i}");
                let control = icon_button(
                    format!("{key}.remove"),
                    "Remove from favorites",
                    crate::glyph::TIMES,
                    IconSize::Small,
                )
                .size(Size::Small);
                bar.push(
                    bar_link(key, *name, (!s.on).then_some(control), &t)
                        .on_press(pressed)
                        .on_middle_press(pressed),
                )
            },
        )
        .build(&t);
    let width = if s.smallest { SMALLEST } else { WIDE };
    stage(&t, col().w(width).child(bar))
}

fn id_labels_story(s: &Tiles, cx: &mut Cx<Tiles>) -> El {
    let t = tokens(cx);
    let named = if s.long {
        "attn--ds-page-blocks-delegation-appearance-landing-two"
    } else {
        "Fix the retry uploader"
    };
    let keys = if s.mark_only {
        ["ss", "sd", "sf"]
    } else {
        ["s", "d", "f"]
    };
    let typed = usize::from(s.mark_only);
    let label = |i: usize, mark, id, name, state, ink| IdLabel {
        keys: keys[i],
        typed,
        mark,
        id,
        name,
        state,
        ink,
    };
    let growing = IdMark::Glyph(Glyph::Icon(crate::icon::seed("growing")));
    let person = IdMark::Glyph(Glyph::from(crate::glyph::PERSON));
    let labels = if s.empty {
        Vec::new()
    } else {
        vec![
            label(0, person, "7yd2rk", named, "working", t.state_working),
            label(
                1,
                IdMark::Hollow,
                "rqm1y1",
                "Map uploads",
                "closed",
                t.text_muted,
            ),
            label(2, growing, "7k3f9m", named, "growing", t.success),
        ]
    };
    let pane = (if s.smallest { SMALLEST } else { WIDE }, TERMINAL_H);
    let places = [(0.0, 4.0), (110.0, 4.0), (pane.0 - 72.0, 44.0)];
    let drawing = if s.on { name_in_place } else { lantern };
    let over = labels
        .iter()
        .zip(places)
        .enumerate()
        .map(|(i, (label, (x, y)))| {
            let place = IdPlace {
                at: [x, y, 72.0, 20.0],
                room: if i == 0 { 110.0 } else { pane.0 - x },
                pane,
            };
            drawing(format!("story.tile.label.{i}"), label, place, &t)
        });
    let list = (!s.on).then(|| {
        let copies = (!s.empty).then_some("L");
        id_list("story.tile.labels", &labels, copies, pane, &t)
    });
    let layers = [id_scrim(t.bg_tile, s.on)]
        .into_iter()
        .chain(over)
        .chain(list)
        .collect();
    terminal(s, &t, layers)
}

fn drag_story(s: &Tiles, cx: &mut Cx<Tiles>) -> El {
    let t = tokens(cx);
    let name = if s.long {
        "attn--ds-page-blocks-delegation-appearance-landing-two"
    } else {
        "reviewer"
    };
    let target = drop_target("story.tile.target", "s1 right", &t)
        .absolute(310.0, 0.0)
        .w(310.0)
        .h(TERMINAL_H);
    let ghost = drag_ghost("story.tile.ghost", name, &t).absolute(120.0, 120.0);
    terminal(s, &t, vec![target, ghost])
}

const LONG_AGENT: &str = "attn--ds-page-blocks-delegation-appearance-landing-two · migrate-production-permissions-worktree";

fn header_story(s: &Tiles, cx: &mut Cx<Tiles>) -> El {
    let t = tokens(cx);
    let width = if s.smallest { SMALLEST } else { WIDE };
    let name = if s.long { LONG_AGENT } else { "reviewer" };
    let button =
        |key: &str, label: &str, icon: &'static rune::Icon, size: Size, glyph: IconSize| -> El {
            icon_button(key, label, icon, glyph)
                .size(size)
                .ink(t.text_dimmed)
                .on_press(pressed)
                .build(&t)
                .into()
        };
    let stands = s.settling.unwrap_or(Settling::Counting);
    let (said, verb) = match stands {
        Settling::Counting => ("SETTLING…", "keep"),
        Settling::Paused => ("SETTLING PAUSED", "keep"),
        Settling::Kept => ("TURN KEPT", "undo"),
    };
    let chip = SettlingChip::new("story.agent.settling", "Keep this turn", said, stands)
        .keys(Some(("Ctrl+K".to_owned(), verb)))
        .mark_only(s.smallest)
        .build(&t, |s: &mut Tiles| s.presses += 1);
    let piece = |said: &str| words(said.to_owned(), Type::Small, t.text_secondary).single_line();
    let (end_label, end_mark, end_said) = match s.smallest {
        true => (
            "Close the tree",
            Glyph::from(crate::glyph::TIMES),
            Some("Close"),
        ),
        false => ("Show the tree", Glyph::from(&crate::icon::CHAT_TREE), None),
    };
    let end = HeaderEnd::new("story.agent.end", end_label, end_mark, end_said)
        .expanded(s.smallest)
        .on_press(pressed)
        .build(&t);
    let agent = TileHeader::agent("story.agent")
        .mark(dot(t.state_working, DotShape::Filled, DotSize::Small))
        .title(name, t.text_primary)
        .hover(
            vec![
                button(
                    "story.agent.rename",
                    "Rename session",
                    &crate::icon::PENCIL,
                    Size::Small,
                    IconSize::Small,
                ),
                button(
                    "story.agent.popout",
                    "Pop out tile",
                    &crate::icon::POP_OUT,
                    Size::Small,
                    IconSize::Small,
                ),
            ],
            t.bg_tile,
        )
        .push(chip)
        .push(
            VerdictChip::new(
                "story.agent.verdict",
                Verdict::Open,
                "unread report",
                "Its 02:10 report hasn't reached you\nOpened by the supervisor",
            )
            .mark_only(s.smallest)
            .build(&t),
        )
        .subline(
            "story.agent.subline",
            vec![
                piece("s-bbdh9w"),
                piece("Builder"),
                piece("ai-sandbox"),
                piece("d8d9038a"),
            ],
            1.0,
        )
        .track(el().w_full().h_full().fill(t.settle.alpha(0.4)))
        .end(Some(end))
        .build();
    let doc = TileHeader::tile("story.doc")
        .title(
            if s.long { LONG_AGENT } else { "plan.md" },
            t.text_secondary,
        )
        .actions(vec![
            Button::new("Focus")
                .look(Look::Plain)
                .size(Size::Compact)
                .on_press(pressed)
                .build(&t)
                .key("story.doc.focus")
                .into(),
            button(
                "story.doc.popout",
                "Pop out tile",
                &crate::icon::POP_OUT,
                Size::Compact,
                IconSize::Regular,
            ),
            icon_button(
                "story.doc.close",
                "Close tile",
                crate::glyph::TIMES,
                IconSize::Regular,
            )
            .size(Size::Compact)
            .ink(t.text_muted)
            .on_press(pressed)
            .build(&t)
            .into(),
        ])
        .build();
    let address = rune::TextEdit::new(if s.long {
        "https://github.com/SolenesInc/attn/pull/4127/files#diff-native-crates-attn-app-src-desktop-view"
    } else {
        "localhost:4317"
    });
    let step = |key: &str, label: &str, icon: &'static rune::Icon, disabled: bool| -> El {
        icon_button(key, label, icon, IconSize::Regular)
            .size(Size::Compact)
            .ink(t.text_muted)
            .disabled(disabled)
            .on_press(pressed)
            .build(&t)
            .into()
    };
    let browser = TileHeader::tile("story.browser")
        .before_title(vec![
            step("story.browser.back", "Back", &crate::icon::BACK, false),
            step(
                "story.browser.forward",
                "Forward",
                &crate::icon::FORWARD,
                true,
            ),
        ])
        .title_field(
            crate::system::TextInput::new(&address)
                .key("story.browser.address")
                .label("Browser address"),
            Some(
                icon_button(
                    "story.browser.new-tab",
                    "New tab",
                    crate::glyph::PLUS,
                    IconSize::Small,
                )
                .size(Size::Small)
                .ink(t.text_muted)
                .on_press(pressed)
                .build(&t)
                .into(),
            ),
            &t,
        )
        .actions(vec![
            icon_button(
                "story.browser.reload",
                "Reload browser",
                crate::glyph::RELOAD,
                IconSize::Regular,
            )
            .size(Size::Compact)
            .ink(t.text_muted)
            .on_press(pressed)
            .build(&t)
            .into(),
        ])
        .build();
    let tile = |key: &str, header: El| {
        col()
            .key(key)
            .w(width)
            .fill(t.bg_tile)
            .border(1.0, t.border)
            .child(header.fill(t.bg_elevated))
            .child(el().h(60.0))
    };
    stage(
        &t,
        door::gap(col(), Space::S24)
            .child(tile("story.agent", agent))
            .child(tile("story.doc", doc))
            .child(tile("story.browser", browser)),
    )
}

fn annotations_story(s: &Tiles, cx: &mut Cx<Tiles>) -> El {
    let t = tokens(cx);
    let quote = if s.long {
        "error[E0308]: mismatched types in attn--ds-chrome-tiles/native/crates/attn-app/src/desktop/view.rs:1325 expected `El`, found `Control` — migrate the production permissions worktree"
    } else {
        "error: could not compile `attn-app`"
    };
    let card = |i: usize, comment: &str| {
        let face = Inline::top()
            .child(crate::system::glyph(
                "❌",
                IconSize::Small,
                t.text_secondary,
            ))
            .child(
                Stack::tight()
                    .grow(1.0)
                    .min_w(0.0)
                    .child(
                        words(quote.to_owned(), Type::Small, t.text_secondary)
                            .wrap()
                            .max_lines(2),
                    )
                    .child(
                        words(comment.to_owned(), Type::Small, t.text_primary)
                            .wrap()
                            .max_lines(2),
                    ),
            )
            .child(
                icon_button(
                    format!("story.tile.card.{i}.remove"),
                    "Remove annotation",
                    crate::glyph::TIMES,
                    IconSize::Small,
                )
                .size(Size::Small)
                .build(&t)
                .into(),
            );
        Card::new(format!("story.tile.card.{i}"))
            .push(face)
            .build(&t)
    };
    let send = Button::new("Send all")
        .look(Look::Plain)
        .size(Size::Compact)
        .trailing(words("Ctrl+Enter", Type::Small, t.text_tertiary))
        .on_press(pressed)
        .build(&t)
        .key("story.tile.panel.send");
    let foot = Inline::joined()
        .w_full()
        .child(words("2 annotations", Type::Small, t.text_secondary).grow(1.0))
        .child(send.into());
    let width = if s.smallest { 240.0 } else { 300.0 };
    let panel = FloatingPanel::new("story.tile.panel", "Annotations", width)
        .max_height(260.0 - 2.0 * 16.0)
        .aside(words("2", Type::Small, t.text_secondary))
        .push_all(s.long.then(|| {
            Status::new(
                "story.tile.unreachable",
                "attn-linux-landing-runner-with-a-long-hostname is unreachable",
                true,
            )
            .build(&t)
        }))
        .push(Block::custom(
            "story.tile.cards",
            Stack::tight()
                .w_full()
                .child(card(0, "This should take the Control"))
                .child(card(1, "Same here")),
        ))
        .foot(foot)
        .build(&t, |_: &mut Tiles, _: &mut rune::Drag, _: &mut Tx| {})
        .pin(None, None, Some(16.0), Some(16.0));
    let notice = tip(
        "story.tile.tip",
        "Drag across text to annotate it",
        220.0,
        &t,
    )
    .absolute(24.0, 24.0);
    terminal(s, &t, vec![panel, notice])
}
