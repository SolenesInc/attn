//! The gallery's story for a chat's rows: a person's message, a work row open on its calls, an
//! open call with its change and output (cut short in `Cut`), a notice, and the strip under them.

use rune::{Cx, El, Playground, Story, col};

use crate::blocks::{
    CallLine, CallMark, DiffSign, Kept, SignInCard, call_detail, chat_ask, chat_composer,
    chat_dock, chat_field, chat_footer, chat_notice, chat_row, chat_rows, chat_state, person_said,
    within_work, work_line,
};
use crate::colors::scheme_for;
use crate::system::{Button, FieldState, Look, Size, Type, keys_hint, line_box, words};

/// What a chat story shows: the state its variant sets.
#[derive(Default)]
pub struct Chats {
    pub long: bool,
    pub width: Width,
    pub cut: bool,
    pub card: Card,
    pub paste: rune::TextEdit,
}

/// Which state the sign-in card's story shows.
#[derive(Default, Clone, Copy)]
pub enum Card {
    #[default]
    SignedOut,
    SignedOutMidChat,
    PasteCode,
    Browser,
    Shell,
    Checking,
    Failed,
    NotInstalled,
    Installing,
}

/// How wide the chat's tile stands.
#[derive(Default, Clone, Copy)]
pub enum Width {
    /// Wide enough for the chat's whole reading measure and its inset.
    #[default]
    Wide,
    /// One tile filling the smallest window, 800 by 600 at 150% text: 533 points.
    Narrow,
    /// That window split in two tiles side by side.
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

/// The chat stories, by name, with the keys of what they draw and the variants they add to the
/// common ones: what the state sheets and the rule tests read.
pub const CHAT_SUBJECTS: &[(&str, &[&str], &[&str])] = &[
    ("Blocks/Chat", &["chat.stage"], &["Cut"]),
    (
        "Blocks/Sign-in card",
        &["sign_in.stage"],
        &[
            "Signed out mid-chat",
            "Paste code",
            "Browser",
            "Sign-in shell",
            "Checking",
            "Failed",
            "Not installed",
            "Installing",
        ],
    ),
];

/// A subject too long for any call line: a command with its whole argument list.
const LONG_SUBJECT: &str = "cargo test -p attn-app --test wire chat_tile -- --nocapture --test-threads 1 --include-ignored";

pub fn stories<S: 'static>(playground: Playground<S>) -> Playground<S> {
    let card = |story: Story<Chats>, name: &'static str, card: Card| {
        story.variant(name, move |s| s.card = card)
    };
    let sign_in = [
        ("Signed out mid-chat", Card::SignedOutMidChat),
        ("Paste code", Card::PasteCode),
        ("Browser", Card::Browser),
        ("Sign-in shell", Card::Shell),
        ("Checking", Card::Checking),
        ("Failed", Card::Failed),
        ("Not installed", Card::NotInstalled),
        ("Installing", Card::Installing),
    ]
    .into_iter()
    .fold(
        Story::new("Blocks/Sign-in card", Chats::default, sign_in_card).variant("Rest", |_| {}),
        |story, (name, state)| card(story, name, state),
    )
    .variant("Long", |s| {
        s.long = true;
        s.card = Card::PasteCode;
    })
    .variant("Narrow", |s| {
        s.width = Width::Narrow;
        s.card = Card::PasteCode;
    })
    .variant("Narrow long", |s| {
        s.width = Width::Narrow;
        s.long = true;
        s.card = Card::PasteCode;
    })
    .variant("Smallest long", |s| {
        s.width = Width::Smallest;
        s.long = true;
        s.card = Card::PasteCode;
    });
    playground.story(sign_in).story(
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
    let call = |key: &str, verb: &str, short: &str, mark: CallMark, opens: Option<bool>| {
        CallLine {
            kind: &crate::icon::TERMINAL,
            verb: verb.to_owned(),
            subject: Some(subject(short)),
            summary: s
                .long
                .then(|| "What the model said the call is for, at length".to_owned()),
            added: (opens == Some(true)).then_some(3),
            removed: (opens == Some(true)).then_some(2),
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
    let rows = chat_rows("chat")
        .w(s.width.points())
        .child(chat_notice("Started with claude-opus-5-5", t.text_tertiary))
        .child(
            person_said(said("The parser drops the last token. Can you fix it?"), &t)
                .key("chat.person"),
        )
        .child(chat_row(
            work_line(
                true,
                "Worked for 16s".to_owned(),
                "read 1 file · 1 edit in 1 file · ran 1 command".to_owned(),
                None,
                &t,
            ),
            false,
            &t,
        ))
        .child(within_work(
            chat_row(
                call("chat.read", "Read", "src/parser.rs", CallMark::Done, None),
                false,
                &t,
            ),
            &t,
        ))
        .child(within_work(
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
            &t,
        ))
        .child(chat_row(
            call(
                "chat.running",
                "Running",
                "cargo test",
                CallMark::Running,
                Some(false),
            ),
            false,
            &t,
        ))
        .child(chat_row(
            call(
                "chat.waiting",
                "Wants to run",
                "rm -rf target",
                CallMark::Waiting,
                None,
            ),
            false,
            &t,
        ))
        .child(said("Fixed: the loop now reads to the end of the input."));
    let strip = chat_state(
        "chat.state",
        vec![
            (
                "chat.status".to_owned(),
                "Waiting for you: 1 approval".to_owned(),
                t.state_approval,
            ),
            (
                "chat.jobs".to_owned(),
                "1 job in the background".to_owned(),
                t.text_secondary,
            ),
        ],
        vec![
            ("chat.model".to_owned(), "claude-opus-5-5 · high".to_owned()),
            ("chat.tokens".to_owned(), "48.2k tokens".to_owned()),
        ],
        &t,
    );
    let width = s.width.points();
    let button = |label: &'static str, key: &str, look: Look| {
        El::from(Button::new(label).look(look).size(Size::Compact).build(&t)).key(key.to_owned())
    };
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
    let writing = chat_dock(
        "chat.dock",
        vec![
            chat_composer(
                chat_field(&rune::TextEdit::default(), "Message the chat", &t).key("chat.composer"),
                &t,
            ),
            chat_footer(
                Some(words(
                    "claude-opus-5-5 · high".to_owned(),
                    Type::Small,
                    t.text_secondary,
                )),
                vec![
                    button("Continue", "chat.continue", Look::Plain),
                    button("Send", "chat.send", Look::Primary),
                ],
            ),
        ],
        &t,
    );
    col()
        .key("chat.stage")
        .fill(t.bg_tile)
        .child(rows)
        .child(strip.w(width))
        .child(asked.w(width))
        .child(writing.w(width))
}

/// The sign-in card in a chat's dock above its composer, in the state the variant sets.
fn sign_in_card(s: &Chats, cx: &mut Cx<Chats>) -> El {
    let t = scheme_for(None).colors(cx.system_dark()).ui;
    let width = s.width.points();
    let button = |label: &'static str, key: &str, look: Look| {
        El::from(Button::new(label).look(look).size(Size::Compact).build(&t)).key(key.to_owned())
    };
    let primary = |label: &'static str| {
        El::from(
            Button::new(label)
                .look(Look::Primary)
                .size(Size::Compact)
                .keycap("↩")
                .build(&t),
        )
        .key("sign_in.go")
    };
    let cancel = || keys_hint(["esc"], "cancel", &t);
    let machine = if s.long {
        " on build-server-in-the-basement-rack-two"
    } else {
        ""
    };
    let paste = |placeholder: &'static str| {
        let input = rune_kit::TextInput::new(&s.paste)
            .key("sign_in.paste")
            .label(placeholder)
            .placeholder(placeholder)
            .on_edit(|s: &mut Chats| &mut s.paste);
        crate::blocks::Inline::loose()
            .w_full()
            .child(
                El::from(line_box(input, FieldState::Ready, &t))
                    .grow(1.0)
                    .min_w(0.0),
            )
            .child(button("Continue", "sign_in.continue", Look::Primary))
    };
    let card = match s.card {
        Card::SignedOut => SignInCard::new("sign_in", format!("Sign in to Claude{machine}"))
            .said("Claude Code on this machine has no account yet.")
            .action(primary("Sign in")),
        Card::SignedOutMidChat => SignInCard::new("sign_in", "Claude signed you out")
            .said("Sign in again to carry on. Your chat is kept.")
            .action(primary("Sign in")),
        Card::PasteCode => SignInCard::new("sign_in", format!("Sign in to agy{machine}"))
            .said(if s.long {
                "Google's sign-in page opened in your browser. Paste the code it shows you, or the whole address of the page it lands on once you have chosen the account to use."
            } else {
                "Google's sign-in page opened in your browser. Paste the code it shows you."
            })
            .body(paste("Code from the page"))
            .action(button("Open the page again", "sign_in.open", Look::Quiet))
            .action(button("Copy link", "sign_in.copy", Look::Quiet))
            .aside(cancel()),
        Card::Browser => SignInCard::new("sign_in", format!("Sign in to ChatGPT{machine}"))
            .said("OpenAI's sign-in page opened in your browser. If it ends on a page that does not load, paste that page's address.")
            .body(paste("Address of the page"))
            .action(button("Open the page again", "sign_in.open", Look::Quiet))
            .action(button("Copy link", "sign_in.copy", Look::Quiet))
            .aside(cancel()),
        Card::Shell => SignInCard::new("sign_in", format!("Sign in to Claude{machine}"))
            .said("Claude Code signs in here. Follow it, and it opens Claude's page in your browser.")
            .body(
                col()
                    .key("sign_in.shell")
                    .h(240.0)
                    .fill(t.bg_tile)
                    .border(1.0, t.border),
            )
            .aside(cancel()),
        Card::Checking => SignInCard::new("sign_in", format!("Sign in to agy{machine}"))
            .said("Checking the account…"),
        Card::Failed => SignInCard::new("sign_in", format!("Sign in to agy{machine}"))
            .said("That code did not work. The page gives a new code each time.")
            .action(primary("Try again")),
        Card::NotInstalled => SignInCard::new("sign_in", format!("agy is not installed{machine}"))
            .said("attn can download it from Google and put it on this machine.")
            .action(primary("Download agy")),
        Card::Installing => SignInCard::new("sign_in", format!("Installing agy{machine}"))
            .said("Downloading…")
            .aside(cancel()),
    };
    let dock = chat_dock(
        "sign_in.dock",
        vec![
            card.build(&t),
            chat_composer(
                chat_field(&rune::TextEdit::default(), "Message the chat", &t).key("chat.composer"),
                &t,
            )
            .key("chat.composer.frame"),
            chat_footer(
                Some(words("agy".to_owned(), Type::Small, t.text_secondary)),
                vec![
                    El::from(
                        Button::new("Send")
                            .look(Look::Primary)
                            .size(Size::Compact)
                            .disabled(true)
                            .build(&t),
                    )
                    .key("chat.send"),
                ],
            ),
        ],
        &t,
    );
    col()
        .key("sign_in.stage")
        .fill(t.bg_tile)
        .child(dock.w(width))
}
