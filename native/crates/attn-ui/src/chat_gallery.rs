//! The gallery's story for a chat's rows: a person's message, a work row open on its calls, an
//! open call with its change and output (cut short in `Cut`), a notice, a compaction's line, the
//! strip under them with its context meter, and
//! the dock over its composer.

use rune::{Cx, El, Playground, Story, col, row};

use crate::blocks::{
    ActionTone, BackgroundTask, CallLine, CallMark, CallWhat, ChatTreeLines, Chipped, ComposerTop,
    DiffSign, Kept, LimitColumn, LiveCalls, LiveMark, RowGap, Setup, Stack, TreePlace, UserRun,
    Waiting, WaitingAs, approval_answers, approval_card, call_diff_card, chat_background_line,
    chat_compaction, chat_composer_card, chat_dock, chat_failed_start, chat_failure_bar,
    chat_failure_card, chat_field, chat_from_line, chat_icon_action, chat_limits, chat_live_card,
    chat_live_line, chat_measure, chat_meter, chat_notice, chat_place_line, chat_place_panel,
    chat_place_words, chat_queue_tray, chat_row, chat_rows, chat_stash_drawer, chat_stash_row,
    chat_stash_shoulder, chat_summary_words, chat_tree, chat_tree_row, chat_under_said,
    chat_version, chat_went_on, chat_writing_area, folded_body, minimap_preview, minimap_tick,
    person_said, spaced_row, thought_row, thought_said, within_work, work_line, work_rail,
};
use crate::colors::scheme_for;
use crate::glyph;
use crate::system::{
    Button, IconSize, Look, Part, Said, Size, Type, icon_button, keys_hint, words,
};

#[derive(Default)]
pub struct Chats {
    pub long: bool,
    pub width: Width,
    pub cut: bool,
    pub details: bool,
    pub step: Step,
    pub focused: bool,
    pub thoughts_only: bool,
    pub open: bool,
}

/// Which step the setup's story shows.
#[derive(Default, Clone, Copy)]
pub enum Step {
    #[default]
    SignIn,
    Download,
    Downloading,
    Terminal,
    Checking,
    Failed,
}

#[derive(Default, Clone, Copy)]
pub enum Width {
    #[default]
    Wide,
    Narrow,
    Smallest,
}

impl Width {
    fn points(self) -> f32 {
        match self {
            Width::Wide => 760.0,
            Width::Narrow => 533.0,
            Width::Smallest => 533.0 / 2.0,
        }
    }
}

pub const CHAT_SUBJECTS: &[(&str, &[&str], &[&str])] = &[
    ("Blocks/Chat", &["chat.stage"], &["Cut"]),
    (
        "Blocks/Chat live",
        &["live.stage"],
        &["Thoughts only", "Open"],
    ),
    (
        "Blocks/Chat failure",
        &["failure.stage"],
        &["Details", "Not live"],
    ),
    (
        "Blocks/Setup",
        &["setup.stage"],
        &[
            "Download",
            "Downloading",
            "Terminal",
            "Terminal focused",
            "Checking",
            "Failed",
        ],
    ),
];

const LONG_SUBJECT: &str = "cargo test -p attn-app --test wire chat_tile -- --nocapture --test-threads 1 --include-ignored";

pub fn stories<S: 'static>(playground: Playground<S>) -> Playground<S> {
    let step = |story: Story<Chats>, name: &'static str, step: Step| {
        story.variant(name, move |s| s.step = step)
    };
    let setup = [
        ("Download", Step::Download),
        ("Downloading", Step::Downloading),
        ("Terminal", Step::Terminal),
        ("Checking", Step::Checking),
        ("Failed", Step::Failed),
    ]
    .into_iter()
    .fold(
        Story::new("Blocks/Setup", Chats::default, setup).variant("Rest", |_| {}),
        |story, (name, state)| step(story, name, state),
    )
    .variant("Terminal focused", |s| {
        s.step = Step::Terminal;
        s.focused = true;
    })
    .variant("Long", |s| {
        s.long = true;
        s.step = Step::Failed;
    })
    .variant("Narrow", |s| {
        s.width = Width::Narrow;
        s.step = Step::Terminal;
    })
    .variant("Narrow long", |s| {
        s.width = Width::Narrow;
        s.long = true;
        s.step = Step::Terminal;
    })
    .variant("Smallest long", |s| {
        s.width = Width::Smallest;
        s.long = true;
        s.step = Step::Terminal;
    });
    let failure = Story::new("Blocks/Chat failure", Chats::default, failure)
        .variant("Rest", |_| {})
        .variant("Details", |s| s.details = true)
        .variant("Not live", |s| s.cut = true)
        .variant("Long", |s| {
            s.long = true;
            s.details = true;
        })
        .variant("Narrow", |s| s.width = Width::Narrow)
        .variant("Narrow long", |s| {
            s.width = Width::Narrow;
            s.long = true;
            s.details = true;
        })
        .variant("Smallest long", |s| {
            s.width = Width::Smallest;
            s.long = true;
            s.details = true;
        });
    let live = Story::new("Blocks/Chat live", Chats::default, live_thought_card)
        .variant("Rest", |_| {})
        .variant("Thoughts only", |s| s.thoughts_only = true)
        .variant("Open", |s| s.open = true)
        .variant("Long", |s| s.long = true)
        .variant("Narrow", |s| s.width = Width::Narrow)
        .variant("Narrow long", |s| {
            s.width = Width::Narrow;
            s.long = true;
        })
        .variant("Smallest long", |s| {
            s.width = Width::Smallest;
            s.long = true;
        });
    playground.story(setup).story(failure).story(live).story(
        Story::new("Blocks/Chat", Chats::default, chat)
            .variant("Rest", |_| {})
            .variant("Long", |s| s.long = true)
            .variant("Cut", |s| s.cut = true)
            .variant("Narrow", |s| s.width = Width::Narrow)
            .variant("Narrow long", |s| {
                s.width = Width::Narrow;
                s.long = true;
            })
            .variant("Smallest long", |s| {
                s.width = Width::Smallest;
                s.long = true;
            }),
    )
}

/// A chat whose newest run failed, as its card at the end of the chat and as the bar above the
/// composer, with a message that waits.
fn failure(s: &Chats, cx: &mut Cx<Chats>) -> El {
    let t = scheme_for(None).colors(cx.system_dark()).ui;
    let sentence = match (s.cut, s.long) {
        (true, _) => "Not live: studio can't be reached",
        (false, false) => "Weekly limit reached until Thu 14:00",
        (false, true) => LONG_SUBJECT,
    };
    let error = |key: &str| {
        let why = "Claude Code ended the run: You have hit your limit".to_owned();
        (key.to_owned(), why)
    };
    let button = |label: &'static str, key: &str, look: Look| {
        let button = Button::new(label).look(look).size(Size::Compact);
        El::from(button.build(&t)).key(key.to_owned())
    };
    let steps = |under: &str| match s.cut {
        true => Vec::new(),
        false => vec![button(
            "Choose another model",
            &format!("{under}.choose_model"),
            Look::Primary,
        )],
    };
    let dismiss = |key: &str| -> El {
        let glyph = &rune_kit::glyphs::CLOSE;
        icon_button(key, "Dismiss", glyph, IconSize::Small)
            .build(&t)
            .into()
    };
    let details = (!s.cut).then(|| {
        let label = if s.details { "Hide details" } else { "Details" };
        button(label, "failure.bar.details", Look::Quiet)
    });
    let bar = chat_failure_bar(
        "failure.bar",
        sentence.to_owned(),
        None,
        (details, s.details.then(|| error("failure.bar.error"))),
        steps("failure.bar"),
        Some(dismiss("failure.bar.dismiss")),
        &t,
    );
    let tray = chat_queue_tray(
        "failure.queue_tray",
        vec![Waiting {
            key: "failure.queue_tray.0".to_owned(),
            said: "Then run the tests".to_owned().into(),
            standing: WaitingAs::Held,
            act: None,
        }],
        &t,
    );
    let card = (!s.cut).then(|| {
        chat_failure_card(
            "failure",
            sentence.to_owned(),
            None,
            Some(error("failure.error")),
            steps("failure"),
            Some(dismiss("failure.dismiss")),
            &t,
        )
    });
    let stage = Stack::apart()
        .key("failure.stage")
        .w(s.width.points())
        .fill(t.bg_tile)
        .children(card)
        .child(chat_dock("failure.dock", vec![bar, tray], &t));
    row().items_start().child(stage)
}

fn live_thought_card(s: &Chats, cx: &mut Cx<Chats>) -> El {
    let t = scheme_for(None).colors(cx.system_dark()).ui;
    let thought = if s.long {
        Said::parts([
            Part::Text("Verifying ".to_owned()),
            Part::Code("drive_attn::helper_ownership".to_owned()),
            Part::Text(" cleanup across isolated cgroups and process groups".to_owned()),
        ])
    } else {
        Said::from("Checking process IDs")
    };
    let calls = if s.thoughts_only {
        LiveCalls {
            count: 0,
            failed: 0,
            thoughts: 3,
            thought: Some(thought),
            current: None,
            open: s.open,
        }
    } else {
        LiveCalls {
            count: 26,
            failed: 1,
            thoughts: 11,
            thought: Some(thought),
            current: Some(
                CallLine {
                    kind: &crate::icon::TERMINAL,
                    verb: None,
                    what: Some(CallWhat::Said(if s.long {
                        LONG_SUBJECT.to_owned()
                    } else {
                        "Inspect drive-attn env exports and PIDs on ai-sandbox".to_owned()
                    })),
                    summary: None,
                    added: None,
                    removed: None,
                    repeat: None,
                    took: Some("190ms".to_owned()),
                    mark: CallMark::Done,
                    acts: Vec::new(),
                    opens: None,
                }
                .build(&t),
            ),
            open: s.open,
        }
    };
    let line = chat_live_line(
        "live.status",
        "Working for 70m 54s".to_owned(),
        t.state_working,
        LiveMark::Still,
        Some(calls),
        &t,
    )
    .key("live.card");
    let stage = col()
        .key("live.stage")
        .w(s.width.points())
        .fill(t.bg_tile)
        .child(chat_live_card(vec![line], &t));
    row().items_start().child(stage)
}

fn chat(s: &Chats, cx: &mut Cx<Chats>) -> El {
    let t = scheme_for(None).colors(cx.system_dark()).ui;
    let said = |text: &str| {
        words(text.to_owned(), Type::Body, t.text_primary)
            .w_full()
            .wrap()
    };
    let subject = |short: &str| {
        if s.long {
            LONG_SUBJECT.to_owned()
        } else {
            short.to_owned()
        }
    };
    let call = |key: &str,
                verb: &str,
                short: &str,
                mark: CallMark,
                opens: Option<bool>,
                repeat: Option<usize>| {
        CallLine {
            kind: &crate::icon::TERMINAL,
            verb: Some(verb.to_owned()),
            what: Some(CallWhat::Subject(subject(short))),
            summary: s
                .long
                .then(|| "What the model said the call is for, at length".to_owned()),
            added: (opens == Some(true)).then_some(3),
            removed: (opens == Some(true)).then_some(2),
            repeat,
            took: (mark == CallMark::Done).then(|| "1.4s".to_owned()),
            mark,
            acts: Vec::new(),
            opens,
        }
        .build(&t)
        .key(key.to_owned())
    };
    let change = vec![
        (DiffSign::Kept, " fn parse_line(line: &str) {".to_owned()),
        (DiffSign::Removed, "-    tokens.pop();".to_owned()),
        (DiffSign::Added, "+    out.extend(tokens);".to_owned()),
    ];
    let button = |label: &'static str, key: &str, look: Look| {
        El::from(Button::new(label).look(look).size(Size::Compact).build(&t)).key(key.to_owned())
    };
    let rows = chat_rows("chat")
        .w(s.width.points())
        .child(spaced_row(
            chat_notice("Switched to Opus 5.5", t.text_tertiary),
            RowGap::Large,
        ))
        .child(spaced_row(
            chat_compaction(
                "Compacted while idle · 412k → 38k tokens".to_owned(),
                Some("22:39".to_owned()),
                t.text_tertiary,
                &t,
            )
            .key("chat.compaction"),
            RowGap::Medium,
        ))
        .child(spaced_row(
            chat_from_line(
                false,
                if s.long {
                    format!("From the seed {LONG_SUBJECT}")
                } else {
                    "From Builder fix-login".to_owned()
                },
                Some("· 14:02".to_owned()),
                Some(button("Open agent", "chat.from.source", Look::Quiet)),
                &t,
            )
            .key("chat.from"),
            RowGap::Large,
        ))
        .child(spaced_row(
            chat_compaction(
                if s.long {
                    format!("Compaction failed: {LONG_SUBJECT}")
                } else {
                    "Compaction failed: prompt is too long".to_owned()
                },
                Some("14:06".to_owned()),
                t.warning,
                &t,
            )
            .key("chat.compaction.failed"),
            RowGap::Large,
        ))
        .children(
            [("chat.start", false), ("chat.start.open", true)].map(|(key, open)| {
                let sentence = match s.long {
                    true => LONG_SUBJECT,
                    false => "Agent did not start",
                };
                let why = "open /home/ana/agent-key: permission denied".to_owned();
                spaced_row(
                    chat_row(
                        chat_failed_start(
                            key,
                            sentence,
                            (Some(why), open),
                            None,
                            &t,
                            |_: &mut Chats| {},
                        ),
                        false,
                        &t,
                    ),
                    RowGap::Large,
                )
            }),
        )
        .child(spaced_row(
            person_said(
                None,
                Some(folded_body(
                    said("The parser drops the last token. Can you fix it?"),
                    false,
                )),
                UserRun {
                    above: false,
                    below: true,
                },
                None,
                (None, None),
                None,
                &t,
            )
            .key("chat.person"),
            RowGap::Joined,
        ))
        .child(spaced_row(
            person_said(
                None,
                Some(folded_body(said("Keep the existing tests green."), false)),
                UserRun {
                    above: true,
                    below: false,
                },
                None,
                (None, None),
                Some("👍"),
                &t,
            )
            .key("chat.person.joined"),
            RowGap::Large,
        ))
        .child(spaced_row(
            chat_row(
                thought_row(
                    false,
                    false,
                    "Thought · 3s".to_owned(),
                    Some("Checking parser bounds before editing src/parser.rs".into()),
                    None,
                    &t,
                ),
                false,
                &t,
            )
            .key("chat.thought"),
            RowGap::Small,
        ))
        .child(spaced_row(
            chat_row(
                thought_said(
                    Said::parts([
                        Part::Text("The loop stops one token early, so ".to_owned()),
                        Part::Code("parse_line".to_owned()),
                        Part::Text(" drops the last word of each line.".to_owned()),
                    ]),
                    &t,
                ),
                false,
                &t,
            )
            .key("chat.thought.said"),
            RowGap::Medium,
        ))
        .child(spaced_row(
            chat_row(
                work_line(
                    true,
                    "Worked for 16s".to_owned(),
                    "1 edit in 1 file · ran 1 command · read 1 file".to_owned(),
                    None,
                    &t,
                ),
                false,
                &t,
            ),
            RowGap::Small,
        ))
        .child(within_work(
            work_rail(&t).key("chat.work.rail"),
            chat_row(
                call(
                    "chat.read",
                    "Read",
                    "src/parser.rs",
                    CallMark::Done,
                    None,
                    Some(3),
                ),
                false,
                &t,
            ),
            RowGap::Small,
        ))
        .child(within_work(
            work_rail(&t).key("chat.work.rail.edit"),
            chat_row(
                col()
                    .key("chat.edit.open")
                    .w_full()
                    .child(call(
                        "chat.edit",
                        "Edited",
                        "src/parser.rs",
                        CallMark::Done,
                        Some(true),
                        None,
                    ))
                    .child(call_diff_card(
                        "src/parser.rs".to_owned(),
                        (Some(2), Some(1)),
                        change,
                        if s.cut { Kept::Start } else { Kept::Whole },
                        Some((
                            "edited src/parser.rs".to_owned(),
                            if s.cut { Kept::End } else { Kept::Whole },
                        )),
                        None,
                        &t,
                    )),
                true,
                &t,
            ),
            RowGap::Small,
        ))
        .child(spaced_row(
            chat_row(
                call(
                    "chat.running",
                    "Running",
                    "cargo test",
                    CallMark::Running,
                    Some(false),
                    None,
                ),
                false,
                &t,
            ),
            RowGap::Medium,
        ))
        .child(spaced_row(
            chat_row(
                approval_card(
                    "Needs your OK · Run a command".to_owned(),
                    Some("Run git push on main?".to_owned()),
                    (
                        vec![(DiffSign::Kept, subject("git push origin main"))],
                        Some(
                            "Your auto mode rule: a push to main needs explicit confirmation."
                                .to_owned(),
                        ),
                    ),
                    vec![approval_answers(vec![
                        El::from(
                            Button::new("Now")
                                .look(Look::Primary)
                                .size(Size::Compact)
                                .keycap("↩")
                                .build(&t),
                        )
                        .key("chat.card.answer.now"),
                        El::from(
                            Button::new("Refuse")
                                .size(Size::Compact)
                                .keycap("Esc")
                                .build(&t),
                        )
                        .key("chat.card.answer.refuse"),
                        El::from(
                            Button::new("Refuse with a reason…")
                                .size(Size::Compact)
                                .keycap("R")
                                .build(&t),
                        )
                        .key("chat.card.answer.reason"),
                    ])],
                    true,
                    &t,
                )
                .key("chat.card.selected"),
                false,
                &t,
            ),
            RowGap::Small,
        ))
        .child(spaced_row(
            chat_row(
                approval_card(
                    "Needs your OK · Edit a file".to_owned(),
                    Some("Edit a file outside the chat's folder?".to_owned()),
                    (
                        vec![
                            (DiffSign::Kept, subject("~/notes/arc.md")),
                            (DiffSign::Removed, "- zfs_arc_max_gb: 0".to_owned()),
                            (DiffSign::Added, "+ zfs_arc_max_gb: 12".to_owned()),
                        ],
                        None,
                    ),
                    vec![approval_answers(vec![button(
                        "Now",
                        "chat.card.next.now",
                        Look::Primary,
                    )])],
                    false,
                    &t,
                )
                .key("chat.card.next"),
                false,
                &t,
            ),
            RowGap::Medium,
        ))
        .child(spaced_row(
            said("Fixed: the loop now reads to the end of the input."),
            RowGap::None,
        ));
    let working = chat_live_line(
        "chat.status",
        "Working for 16s".to_owned(),
        t.state_working,
        LiveMark::Moving,
        Some(LiveCalls {
            count: 12,
            failed: 1,
            thoughts: 0,
            thought: None,
            current: Some(
                CallLine {
                    kind: &crate::icon::TERMINAL,
                    verb: None,
                    what: Some(CallWhat::Said(subject("Run the parser's tests"))),
                    summary: None,
                    added: None,
                    removed: None,
                    repeat: None,
                    took: None,
                    mark: CallMark::Done,
                    acts: Vec::new(),
                    opens: None,
                }
                .build(&t),
            ),
            open: false,
        }),
        &t,
    );
    let background = chat_background_line(
        "chat.background",
        ("Running in the background".to_owned(), t.state_working),
        Some("4 commands".to_owned()),
        Some(BackgroundTask {
            key: "chat.background.latest".to_owned(),
            kind: &crate::icon::TERMINAL,
            said: subject("Run the parser's tests on unmodified main"),
            since: None,
            acts: Vec::new(),
        }),
        Some(false),
        &t,
    );
    let status = chat_live_card(vec![working, background], &t).w(s.width.points());
    let width = s.width.points();
    let queued = chat_queue_tray(
        "chat.queue_tray",
        vec![
            Waiting {
                key: "chat.queue_tray.0".to_owned(),
                said: if s.long {
                    LONG_SUBJECT.to_owned()
                } else {
                    "Also check edge cases in the lexer".to_owned()
                }
                .into(),
                standing: WaitingAs::Steering,
                act: None,
            },
            Waiting {
                key: "chat.queue_tray.1".to_owned(),
                said: "Then run clippy".to_owned().into(),
                standing: WaitingAs::Queued,
                act: None,
            },
            Waiting {
                key: "chat.queue_tray.2".to_owned(),
                said: Chipped {
                    text: "Is this right? report.pdf · 42%".to_owned(),
                    chips: vec![(15..25, None)],
                },
                standing: WaitingAs::Sending,
                act: Some(
                    icon_button(
                        "chat.queue_tray.2.take_back",
                        "Take back",
                        glyph::UNDO,
                        IconSize::Small,
                    )
                    .build(&t)
                    .into(),
                ),
            },
        ],
        &t,
    );
    let stash = chat_stash_drawer(
        "chat.stash_menu",
        2,
        vec![
            chat_stash_row(
                "chat.stash_menu.0",
                if s.long {
                    LONG_SUBJECT.to_owned()
                } else {
                    "Follow up on parser benchmarks".to_owned()
                }
                .into(),
                true,
                button("×", "chat.stash_menu.del.0", Look::Quiet),
                &t,
            ),
            chat_stash_row(
                "chat.stash_menu.1",
                "Check error spans".to_owned().into(),
                false,
                button("×", "chat.stash_menu.del.1", Look::Quiet),
                &t,
            ),
        ],
        keys_hint(["↑↓", "↩"], "restore", &t),
        &t,
    );
    let writing = chat_dock(
        "chat.dock",
        vec![
            chat_stash_shoulder(button("Stash · 2", "chat.stash_badge", Look::Quiet)),
            stash,
            queued,
            chat_composer_card(
                None,
                chat_writing_area(
                    chat_field(
                        &rune::TextEdit::default(),
                        Vec::new(),
                        "Message the chat",
                        &t,
                    )
                    .key("chat.composer"),
                ),
                vec![
                    words("Opus 5.5 · high".to_owned(), Type::Small, t.text_secondary)
                        .key("chat.model")
                        .single_line()
                        .truncate()
                        .shrink()
                        .min_w(0.0),
                ],
                chat_meter(
                        "chat.meter",
                        (0.82, Some(0.95)),
                        "212k / 258k".to_owned(),
                        &t,
                    )
                .into_iter()
                .chain([
                    chat_limits(
                        "chat.limits",
                        "5-hour limit 91% used, resets in 1h 48m. Weekly limit 74% used, resets in 4d 6h"
                            .to_owned(),
                        [(0.09, 0.36, t.error), (0.26, 0.61, t.warning)]
                            .map(|(left, time, ink)| LimitColumn { left, time, ink }),
                        false,
                        &t,
                    ),
                ])
                .collect(),
                vec![
                    chat_icon_action(
                        "chat.send",
                        &crate::icon::STEER,
                        "Steer",
                        ActionTone::Primary,
                        &t,
                    ),
                    chat_icon_action(
                        "chat.stop",
                        &crate::icon::STOP_SOLID,
                        "Stop",
                        ActionTone::Danger,
                        &t,
                    ),
                ],
                None,
                &t,
            )
            .key("chat.composer.card"),
        ],
        &t,
    );
    let first = match s.long {
        true => LONG_SUBJECT,
        false => "Add a test for the last token",
    };
    let act = |key: &str, label: &'static str, look: Look| {
        let button = Button::new(label).look(look).size(Size::Compact);
        El::from(button.on_press(|_: &mut Chats| {}).build(&t)).key(key.to_owned())
    };
    let control = |key: &str, label: &'static str, glyph: &'static rune::Icon| {
        let button = icon_button(key.to_owned(), label, glyph, IconSize::Small);
        El::from(button.on_press(|_: &mut Chats| {}).build(&t))
    };
    let count = if s.long { 12_345 } else { 6 };
    let panel = chat_place_panel(
        "chat.place",
        format!("New version of “{first}”"),
        act("chat.place.latest", "Back to latest", Look::Quiet),
        vec![
            chat_place_line(
                "chat.place.files",
                &crate::icon::FILE,
                chat_place_words(
                    Some(format!("{count} files")),
                    "stay as they are now".to_owned(),
                    &t,
                ),
                vec![
                    act("chat.place.files.view", "View changes", Look::Quiet),
                    act("chat.place.files.restore", "Restore", Look::Plain),
                ],
                &t,
            ),
            chat_place_line(
                "chat.place.summary",
                &crate::icon::MESSAGE,
                chat_place_words(None, format!("The agent forgets {count} messages"), &t),
                vec![act("chat.place.summary.ask", "Add a summary", Look::Plain)],
                &t,
            ),
        ],
        &t,
    );
    let away = chat_composer_card(
        None,
        chat_writing_area(
            chat_summary_words(&rune::TextEdit::new(first), &t).key("chat.away.composer"),
        ),
        Vec::new(),
        Vec::new(),
        vec![chat_icon_action(
            "chat.away.send",
            &crate::icon::ARROW_UP,
            "Send",
            ActionTone::Primary,
            &t,
        )],
        Some(ComposerTop::Away(panel)),
        &t,
    );
    let went = chat_went_on(
        "chat.went",
        &crate::icon::CHAT_TREE,
        "New branch".to_owned(),
        vec![
            act("chat.went.files", "49 files went back", Look::Quiet),
            act("chat.went.summary", "The agent got a summary", Look::Quiet),
        ],
        &t,
    );
    let under = chat_under_said(vec![
        act("chat.edit", "Edit", Look::Quiet),
        chat_version(
            control("chat.version.before", "Version before", &crate::icon::BACK),
            "2 / 3".to_owned(),
            control("chat.version.next", "Next version", &crate::icon::FORWARD),
            &t,
        ),
    ]);
    let edited = person_said(
        None,
        Some(said(first)),
        UserRun::default(),
        None,
        (Some(went), Some(under)),
        None,
        &t,
    );
    let place = |i: usize, said: &str, depth, lines, shown: bool| {
        let place = TreePlace {
            said: subject(said),
            added: count,
            removed: 2,
            depth,
            on_the_way: shown || i == 0,
            lines,
            shown,
            latest: i == 2,
        };
        chat_tree_row(format!("chat.tree.{i}"), &place, 1, &t)
    };
    let lines = |from, on| ChatTreeLines {
        from,
        on,
        ..ChatTreeLines::default()
    };
    let places = col()
        .child(place(
            0,
            "Read the config",
            0,
            lines(None, Some(true)),
            false,
        ))
        .child(place(
            1,
            "Add tabs",
            1,
            ChatTreeLines {
                past: vec![(0, false)],
                from: Some(true),
                branches_off: true,
                on: None,
            },
            true,
        ))
        .child(place(2, "Add spaces", 0, lines(Some(false), None), false));
    let tree = chat_tree("chat.tree", places, false, &t);
    let branches = col()
        .key("chat.branches")
        .child(edited)
        .child(away)
        .child(tree);
    let minimap_sample = col()
        .key("chat.minimap.sample")
        .child(minimap_tick(24.0, true, true, &t))
        .child(minimap_tick(16.0, false, false, &t))
        .child(minimap_preview(
            "chat.minimap.preview",
            "Fix the parser bug".to_owned(),
            Some("Updated parse_line so the last token is kept.".to_owned()),
            &t,
        ));
    col()
        .key("chat.stage")
        .fill(t.bg_tile)
        .child(chat_measure(rows).w(width))
        .child(chat_measure(branches).w(width))
        .child(status)
        .child(writing.w(width))
        .child(minimap_sample)
}

/// A provider's setup in a picker's pane, in the step the variant sets.
fn setup(s: &Chats, cx: &mut Cx<Chats>) -> El {
    let t = scheme_for(None).colors(cx.system_dark()).ui;
    let button = |label: &'static str, key: &str, look: Look| {
        El::from(Button::new(label).look(look).build(&t)).key(key.to_owned())
    };
    let primary = |label: &'static str| {
        El::from(Button::new(label).look(Look::Primary).keycap("↩").build(&t)).key("setup.go")
    };
    let width = PANE.0.min(s.width.points());
    let machine = if s.long {
        "build-server-in-the-basement-rack-two"
    } else {
        "this Mac"
    };
    let mark = || &crate::icon::AGENT;
    let pane = match s.step {
        Step::SignIn => Setup::new("setup", "Claude", format!("Not signed in on {machine}"))
            .mark(mark())
            .line(primary("Sign in")),
        Step::Download => Setup::new("setup", "OpenCode", format!("Not installed on {machine}"))
            .mark(mark())
            .line(primary("Download")),
        Step::Downloading => Setup::new("setup", "OpenCode", format!("Downloading to {machine}…"))
            .mark(mark())
            .line(button("Cancel", "setup.cancel", Look::Plain)),
        Step::Checking => {
            Setup::new("setup", "OpenCode", "Checking your account…").mark(mark())
        }
        Step::Failed => Setup::new(
            "setup",
            "OpenCode",
            if s.long {
                "OpenCode's sign-in ended with an error. Sign in again, and finish in the terminal before you close it."
            } else {
                "OpenCode still asks you to sign in"
            },
        )
        .mark(mark())
        .line(primary("Try again")),
        Step::Terminal => {
            let terminal = scheme_for(None).colors(cx.system_dark()).terminal;
            let ground = crate::colors::rgb(terminal.bg);
            let ink = crate::colors::rgb(terminal.fg);
            let link = crate::colors::rgb(terminal.ansi[4]);
            let hint = if crate::platform() == rune::KeyPlatform::Mac {
                "⌘-click links"
            } else {
                "Ctrl-click links"
            };
            let command = if s.long {
                "codex login --device-auth --config /home/me/.config/codex"
            } else {
                "claude auth login"
            };
            let screen = col()
                .key("setup.shell")
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .child(words(format!("$ {command}"), Type::Mono, ink).wrap())
                .child(words("Open this URL in your browser:", Type::Mono, ink).wrap())
                .child(
                    words(
                        "https://accounts.google.com/o/oauth2/v2/auth?client_id=1071006060591&redirect_uri=http%3A%2F%2Flocalhost%3A51121%2Foauth&scope=openid%20profile%20email&code_challenge=G6emRZ5pH1N7QwKv&state=example",
                        Type::Mono,
                        link,
                    )
                    .wrap_anywhere(),
                )
                .child(words("Paste code here if prompted >", Type::Mono, ink).wrap());
            return col().center().child(
                col()
                    .key("setup.stage")
                    .w(width)
                    .h(PANE.1)
                    .fill(t.bg_elevated)
                    .child(
                        crate::blocks::SetupTerminal::new("setup", command, machine, screen)
                            .ground(ground)
                            .focused(s.focused)
                            .hint(hint)
                            .inset(true)
                            .build(&t),
                    ),
            );
        }
    };
    col().center().child(
        col()
            .key("setup.stage")
            .w(width)
            .h(PANE.1)
            .fill(t.bg_elevated)
            .child(pane.build(&t)),
    )
}

/// The pane a picker gives a setup: the picker less its sources column, as tall as its columns.
const PANE: (f32, f32) = (464.0, 302.0);
