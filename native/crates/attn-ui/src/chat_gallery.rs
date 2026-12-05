//! The gallery's story for a chat's rows: a person's message, a work row open on its calls, an
//! open call with its change and output (cut short in `Cut`), a notice, the strip under them, and
//! the dock with the chat's background jobs over its composer.

use rune::{Cx, El, Playground, Story, col};

use crate::blocks::{
    CallLine, CallMark, DiffSign, Kept, RowGap, Setup, UserRun, call_detail, chat_ask,
    chat_composer, chat_dock, chat_field, chat_footer, chat_jobs, chat_notice, chat_queue_tray,
    chat_row, chat_rows, chat_stash_drawer, chat_stash_row, chat_stash_shoulder, chat_state,
    chat_state_aside, chat_state_part, folded_body, inbound_pill, job_line, minimap_preview,
    minimap_tick, person_said, spaced_row, status_lane, thought_row, within_work, work_line,
    work_rail,
};
use crate::colors::scheme_for;
use crate::system::{Button, FieldState, Look, Size, Type, keys_hint, line_box, words};

#[derive(Default)]
pub struct Chats {
    pub long: bool,
    pub width: Width,
    pub cut: bool,
    pub step: Step,
    pub paste: rune::TextEdit,
}

/// Which step the setup's story shows.
#[derive(Default, Clone, Copy)]
pub enum Step {
    #[default]
    SignIn,
    Browser,
    Code,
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
        "Blocks/Setup",
        &["setup.stage"],
        &[
            "Browser",
            "Code",
            "Download",
            "Downloading",
            "Terminal",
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
        ("Browser", Step::Browser),
        ("Code", Step::Code),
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
    .variant("Long", |s| {
        s.long = true;
        s.step = Step::Failed;
    });
    playground.story(setup).story(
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
            verb: verb.to_owned(),
            subject: Some(subject(short)),
            summary: s
                .long
                .then(|| "What the model said the call is for, at length".to_owned()),
            added: (opens == Some(true)).then_some(3),
            removed: (opens == Some(true)).then_some(2),
            repeat,
            took: (mark == CallMark::Done).then(|| "1.4s".to_owned()),
            mark,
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
            chat_notice("Started with claude-opus-5-5", t.text_tertiary),
            RowGap::Large,
        ))
        .child(spaced_row(
            inbound_pill(
                "chief".to_owned(),
                if s.long {
                    LONG_SUBJECT.to_owned()
                } else {
                    "Seed s-123 needs a fix".to_owned()
                },
                &t,
            )
            .key("chat.inbound"),
            RowGap::Large,
        ))
        .child(spaced_row(
            person_said(
                folded_body(
                    said("The parser drops the last token. Can you fix it?"),
                    false,
                ),
                UserRun {
                    above: false,
                    below: true,
                },
                None,
                &t,
            )
            .key("chat.person"),
            RowGap::Joined,
        ))
        .child(spaced_row(
            person_said(
                folded_body(said("Keep the existing tests green."), false),
                UserRun {
                    above: true,
                    below: false,
                },
                None,
                &t,
            )
            .key("chat.person.joined"),
            RowGap::Large,
        ))
        .child(spaced_row(
            chat_row(
                thought_row(false, false, "Thought · 3s".to_owned(), None, &t),
                false,
                &t,
            )
            .key("chat.thought"),
            RowGap::Small,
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
                    .child(call_detail(
                        change,
                        if s.cut { Kept::Start } else { Kept::Whole },
                        Some((
                            "edited src/parser.rs".to_owned(),
                            if s.cut { Kept::End } else { Kept::Whole },
                        )),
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
            RowGap::Small,
        ))
        .child(spaced_row(
            chat_row(
                call(
                    "chat.waiting",
                    "Wants to run",
                    "rm -rf target",
                    CallMark::Waiting,
                    None,
                    None,
                ),
                false,
                &t,
            ),
            RowGap::Medium,
        ))
        .child(spaced_row(
            said("Fixed: the loop now reads to the end of the input."),
            RowGap::None,
        ));
    let lane = status_lane("chat.status_lane", Some("Working…".to_owned()), &t).w(s.width.points());
    let strip = chat_state(
        "chat.state",
        vec![chat_state_part(
            "chat.status",
            "Waiting for you: 1 approval".to_owned(),
            t.state_approval,
        )],
        vec![
            button("Compact", "chat.detail", Look::Quiet),
            chat_state_aside("chat.model", "Opus 5.5 · high".to_owned(), &t),
            chat_state_aside("chat.tokens", "48.2k tokens".to_owned(), &t),
        ],
        &t,
    );
    let width = s.width.points();
    let question = if s.long {
        format!("Allow bash on {LONG_SUBJECT}?")
    } else {
        "Allow bash on cargo test?".to_owned()
    };
    let asked = chat_dock(
        "chat.dock.ask",
        vec![chat_ask(
            words(question, Type::Body, t.text_primary).wrap(),
            vec![
                button("Allow", "chat.ask.allow", Look::Primary),
                button("Deny", "chat.ask.deny", Look::Plain),
                keys_hint(["↩", "esc"], "allow · deny", &t),
            ],
            &t,
        )],
        &t,
    );
    let job = |key: &str, kind: &'static rune::Icon, title: &str, by: Option<&str>, on: bool| {
        let stop = El::from(
            Button::new("Stop")
                .look(Look::Quiet)
                .size(Size::Small)
                .build(&t),
        )
        .key(format!("{key}.stop"));
        job_line(kind, subject(title), by.map(str::to_owned), stop, on, &t).key(key.to_owned())
    };
    let jobs = chat_jobs(
        "chat.jobs",
        "3 jobs in the background".to_owned(),
        vec![
            keys_hint(["⌘", "⌫"], "stop", &t),
            El::from(
                Button::new("Stop all")
                    .look(Look::Quiet)
                    .size(Size::Small)
                    .build(&t),
            )
            .key("chat.jobs.stop_all"),
        ],
        vec![
            job(
                "chat.job.dev",
                &crate::icon::TERMINAL,
                "bun run dev",
                None,
                false,
            ),
            job(
                "chat.job.site",
                &crate::icon::TERMINAL,
                "pnpm --dir website dev",
                Some("Claude Code"),
                true,
            ),
            job("chat.job.scout", &crate::icon::AGENT, "scout", None, false),
        ],
        &t,
    );
    let queued = chat_queue_tray(
        "chat.queue_tray",
        vec![
            (
                "chat.queue_tray.0".to_owned(),
                if s.long {
                    LONG_SUBJECT.to_owned()
                } else {
                    "Also check edge cases in the lexer".to_owned()
                },
            ),
            ("chat.queue_tray.1".to_owned(), "Then run clippy".to_owned()),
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
                },
                true,
                button("×", "chat.stash_menu.del.0", Look::Quiet),
                &t,
            ),
            chat_stash_row(
                "chat.stash_menu.1",
                "Check error spans".to_owned(),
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
            jobs,
            chat_stash_shoulder(button("Stash · 2", "chat.stash_badge", Look::Quiet)),
            stash,
            queued,
            chat_composer(
                chat_field(&rune::TextEdit::default(), "Message the chat", &t).key("chat.composer"),
                &t,
            ),
            chat_footer(
                Some(words(
                    "Claude › Opus 5.5 · high".to_owned(),
                    Type::Small,
                    t.text_secondary,
                )),
                vec![
                    button("Queue", "chat.send", Look::Primary),
                    button("Stop", "chat.stop", Look::Plain),
                ],
            ),
        ],
        &t,
    );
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
        .child(rows)
        .child(lane)
        .child(strip.w(width))
        .child(asked.w(width))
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
    let machine = if s.long {
        "build-server-in-the-basement-rack-two"
    } else {
        "this Mac"
    };
    let field = |placeholder: &'static str| {
        let input = rune_kit::TextInput::new(&s.paste)
            .key("setup.paste")
            .label(placeholder)
            .placeholder(placeholder)
            .on_edit(|s: &mut Chats| &mut s.paste);
        El::from(line_box(input, FieldState::Ready, &t))
    };
    let page = || {
        crate::blocks::Inline::loose()
            .w_full()
            .child(button("Open again", "setup.open", Look::Plain).grow(1.0))
            .child(button("Copy link", "setup.copy", Look::Plain).grow(1.0))
    };
    let mark = || &crate::icon::AGENT;
    let pane = match s.step {
        Step::SignIn => Setup::new("setup", "ChatGPT", format!("Not signed in on {machine}"))
            .mark(mark())
            .line(primary("Sign in with ChatGPT")),
        Step::Browser => Setup::new("setup", "ChatGPT", "Finish signing in in your browser")
            .mark(mark())
            .toward(&crate::icon::BROWSER)
            .line(page())
            .line(field("Page didn’t load? Paste its address")),
        Step::Code => Setup::new("setup", "agy", "Paste the code Google shows you")
            .mark(mark())
            .line(
                crate::blocks::Inline::loose()
                    .w_full()
                    .child(field("Code").grow(1.0).min_w(0.0))
                    .child(button("Continue", "setup.continue", Look::Primary)),
            )
            .line(page()),
        Step::Download => Setup::new("setup", "agy", format!("Not installed on {machine}"))
            .mark(mark())
            .line(primary("Download")),
        Step::Downloading => Setup::new("setup", "agy", format!("Downloading to {machine}…"))
            .mark(mark())
            .line(button("Cancel", "setup.cancel", Look::Plain)),
        Step::Checking => {
            Setup::new("setup", "agy", "Checking your account…").mark(mark())
        }
        Step::Failed => Setup::new(
            "setup",
            "agy",
            if s.long {
                "That code did not work. The page gives a new code each time you open it, so open it again and paste the code it shows now."
            } else {
                "That code did not work."
            },
        )
        .mark(mark())
        .line(primary("Try again")),
        Step::Terminal => {
            return col()
                .key("setup.stage")
                .w(PANE.0)
                .h(PANE.1)
                .fill(t.bg_elevated)
                .child(crate::blocks::setup_terminal(
                    "setup",
                    "claude auth login",
                    machine,
                    col().key("setup.shell").fill(t.bg_tile),
                    &t,
                ));
        }
    };
    col()
        .key("setup.stage")
        .w(PANE.0)
        .h(PANE.1)
        .fill(t.bg_elevated)
        .child(pane.build(&t))
}

/// The pane a picker gives a setup: the picker less its sources column, as tall as its columns.
const PANE: (f32, f32) = (464.0, 302.0);
