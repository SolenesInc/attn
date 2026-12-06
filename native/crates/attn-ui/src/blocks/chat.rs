use rune::{El, ScrollSpec, col, row};
use rune_kit::ScrollBar;

use crate::Tokens;
use crate::system::{IconSize, Radius, Space, Type, door, icon, words};

/// The column a chat's rows stand in, centred at a reading width with the same space between
/// every row. The chat makes it a virtual list of its rows.
pub fn chat_rows(key: impl Into<String>) -> El {
    let rows = col().key(key.into()).w_full().max_w(CHAT_MEASURE);
    door::gap(door::inset(rows, Space::S16, Space::S16), Space::S12)
}

/// How wide a chat's rows read: T3 Code's 46rem message lane, which the replayed prototype on
/// seed s-b7122f draws its rows in.
const CHAT_MEASURE: f32 = 736.0;

/// What a person wrote, in a bubble on the right, at most `PERSON_SHARE` of the row's width.
pub fn person_said(body: El, t: &Tokens) -> El {
    let bubble = door::inset(
        col().fill(t.bg_elevated).max_w_frac(PERSON_SHARE),
        Space::S12,
        Space::S8,
    )
    .child(body);
    row()
        .w_full()
        .justify_end()
        .child(door::corner(bubble, Radius::Panel))
}

/// The share of a chat's width a person's bubble takes at most, so the answer under it reads
/// as the other voice: T3 Code's bubble, 80% of its lane.
const PERSON_SHARE: f32 = 0.8;

/// Something that happened to the conversation, between its messages, in one quiet line.
pub fn chat_notice(said: impl Into<String>, ink: rune::Color) -> El {
    words(said.into(), Type::Small, ink).w_full().wrap()
}

/// How a call stands, as the mark at the end of its line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CallMark {
    Running,
    Waiting,
    Done,
    Failed,
    Interrupted,
}

/// One call of a tool on one line: what kind of call, what it did to what, its counts, and
/// how it stands. `opens` says the call has a body the line opens, and whether it is open.
pub struct CallLine {
    pub kind: &'static rune::Icon,
    pub verb: String,
    pub subject: Option<String>,
    pub summary: Option<String>,
    pub added: Option<i64>,
    pub removed: Option<i64>,
    pub took: Option<String>,
    pub mark: CallMark,
    pub opens: Option<bool>,
}

impl CallLine {
    pub fn build(self, t: &Tokens) -> El {
        let asks = self.mark == CallMark::Waiting;
        let ink = if asks {
            t.text_primary
        } else {
            t.text_secondary
        };
        let mut line = door::gap(row().w_full().items_center().min_w(0.0), Space::S8)
            .min_h(CALL_LINE)
            .child(icon(self.kind, IconSize::Small, t.text_tertiary))
            .child(words(self.verb, Type::Small, ink).single_line());
        if let Some(subject) = self.subject {
            line = line.child(
                words(subject, Type::Mono, ink)
                    .single_line()
                    .truncate()
                    .shrink()
                    .min_w(0.0),
            );
        }
        line = line.child(match self.summary {
            Some(summary) => words(summary, Type::Small, t.text_dimmed)
                .single_line()
                .truncate()
                .grow(1.0)
                .min_w(0.0),
            None => el_fill(),
        });
        if let Some(added) = self.added {
            line = line.child(words(format!("+{added}"), Type::Mono, t.success).single_line());
        }
        if let Some(removed) = self.removed {
            line = line.child(words(format!("−{removed}"), Type::Mono, t.error).single_line());
        }
        if let Some(took) = self.took {
            line = line.child(words(took, Type::Mono, t.text_dimmed).single_line());
        }
        let (mark, mark_ink) = match self.mark {
            CallMark::Running => (&crate::icon::WORKING, t.state_working),
            CallMark::Waiting => (&crate::icon::NEEDS_YOU, t.state_approval),
            CallMark::Done => (&crate::icon::CHECK, t.text_tertiary),
            CallMark::Failed => (&crate::icon::FAILED, t.error),
            CallMark::Interrupted => (&crate::icon::UNFOCUS, t.text_dimmed),
        };
        line = line.child(icon(mark, IconSize::Small, mark_ink));
        match self.opens {
            Some(open) => line.child(
                icon(&crate::icon::CHEVRON_DOWN, IconSize::Small, t.text_dimmed).rotate(if open {
                    0.0
                } else {
                    -std::f32::consts::FRAC_PI_2
                }),
            ),
            None => line,
        }
    }
}

/// How tall a call's line stands, whatever its words: the prototype's 24 point line.
const CALL_LINE: f32 = 24.0;

fn el_fill() -> El {
    rune::el().grow(1.0)
}

/// A line of an edit's change, as the unified diff marks it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DiffSign {
    Added,
    Removed,
    Kept,
}

/// How much of a call's change or output its producer kept: all of it, or only its start or
/// its end, which the call then says.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kept {
    Whole,
    Start,
    End,
}

fn kept_part(body: El, kept: Kept, what: &str, t: &Tokens) -> El {
    let cut = |part: &str| {
        chat_notice(
            format!("Only the {part} of {what} is shown."),
            t.text_tertiary,
        )
    };
    match kept {
        Kept::Whole => body,
        Kept::Start => door::gap(col().w_full(), Space::S4)
            .child(body)
            .child(cut("start")),
        Kept::End => door::gap(col().w_full(), Space::S4)
            .child(cut("end"))
            .child(body),
    }
}

/// What an open call shows under its line: its change, each line marked, and what it printed,
/// each saying when its producer kept only part of it.
pub fn call_detail(
    change: Vec<(DiffSign, String)>,
    change_kept: Kept,
    output: Option<(String, Kept)>,
    t: &Tokens,
) -> El {
    let lines = (!change.is_empty()).then(|| {
        let lines = col()
            .w_full()
            .children(change.into_iter().map(|(sign, line)| {
                let ink = match sign {
                    DiffSign::Added => t.success,
                    DiffSign::Removed => t.error,
                    DiffSign::Kept => t.text_secondary,
                };
                words(line, Type::Mono, ink).w_full().wrap()
            }));
        kept_part(lines, change_kept, "this change", t)
    });
    let printed = output.map(|(output, kept)| {
        let printed = words(output, Type::Mono, t.text_secondary).w_full().wrap();
        kept_part(printed, kept, "the output", t)
    });
    let detail = door::gap(col().w_full().fill(t.bg_input), Space::S8)
        .children(lines)
        .children(printed);
    door::corner(door::inset(detail, Space::S12, Space::S8), Radius::Card)
}

/// A finished run's calls folded into one line: how long it worked and what it did. `open`
/// turns its mark, and `note` says how reading its calls goes, as "Reading…".
pub fn work_line(
    open: bool,
    lead: String,
    did: String,
    note: Option<(&str, rune::Color)>,
    t: &Tokens,
) -> El {
    let line = door::gap(row().w_full().items_center().min_w(0.0), Space::S8)
        .min_h(CALL_LINE)
        .child(
            icon(&crate::icon::CHEVRON_DOWN, IconSize::Small, t.text_dimmed).rotate(if open {
                0.0
            } else {
                -std::f32::consts::FRAC_PI_2
            }),
        )
        .child(words(lead, Type::Name, t.text_secondary).single_line())
        .child(
            words(did, Type::Small, t.text_tertiary)
                .single_line()
                .truncate()
                .shrink()
                .min_w(0.0),
        );
    match note {
        Some((said, ink)) => line.child(words(said.to_owned(), Type::Small, ink).single_line()),
        None => line,
    }
}

/// A row that a work row stands for, shown under it while it is open: set in under a rule.
pub fn within_work(inner: El, t: &Tokens) -> El {
    let rule = rune::el().w(1.0).h_full().fill(t.border_subtle);
    door::gap(row().w_full().items_stretch(), Space::S12)
        .child(rule)
        .child(col().w_full().min_w(0.0).shrink().child(inner))
}

/// A chat's row, marked while the keyboard is on it.
pub fn chat_row(inner: El, selected: bool, t: &Tokens) -> El {
    let ground = if selected {
        t.bg_selected
    } else {
        rune::Color::TRANSPARENT
    };
    door::corner(
        door::inset(
            col().w_full().fill(ground).child(inner),
            Space::S8,
            Space::S4,
        ),
        Radius::Control,
    )
}

/// One background job of a chat on one line: its kind, what its call said of its work, who runs
/// it when `by` names someone, that it still works, and its `stop` at the line's end.
pub fn job_line(
    kind: &'static rune::Icon,
    title: String,
    by: Option<String>,
    stop: El,
    selected: bool,
    t: &Tokens,
) -> El {
    let line = door::gap(row().w_full().items_center().min_w(0.0), Space::S8)
        .min_h(CALL_LINE)
        .child(icon(kind, IconSize::Small, t.text_tertiary))
        .child(
            words(title, Type::Mono, t.text_secondary)
                .single_line()
                .truncate()
                .grow(1.0)
                .min_w(0.0),
        )
        .children(by.map(|by| words(by, Type::Small, t.text_dimmed).single_line()))
        .child(icon(
            &crate::icon::WORKING,
            IconSize::Small,
            t.state_working,
        ))
        .child(stop);
    chat_row(line, selected, t)
}

/// A chat's background jobs over its composer: `head` says how many there are, `aside` what a
/// key or one press does to them, then `lines`, one each, in a list keyed `key` that scrolls
/// past [`JOBS_SHOWN`] of them.
pub fn chat_jobs(
    key: impl Into<String>,
    head: String,
    aside: Vec<El>,
    lines: Vec<El>,
    t: &Tokens,
) -> El {
    let head = door::gap(row().w_full().items_center().min_w(0.0), Space::S8)
        .child(
            words(head, Type::Small, t.text_tertiary)
                .single_line()
                .truncate()
                .shrink()
                .min_w(0.0),
        )
        .child(el_fill())
        .children(aside);
    let line = CALL_LINE + 2.0 * Space::S4.pt();
    let list = col()
        .key(key.into())
        .role("list")
        .label("Background jobs")
        .w_full()
        .max_h(JOBS_SHOWN * line)
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .children(lines)
        .scroll_bar_styled(crate::scroll_bar(t));
    let card = door::gap(col().w_full().fill(t.bg_elevated), Space::S4)
        .child(door::inset(head, Space::S8, Space::S4))
        .child(list);
    door::corner(door::inset(card, Space::S4, Space::S4), Radius::Panel)
}

/// How many jobs the list shows before it scrolls. A chat rarely leaves more than three things
/// running; six lines stand 192 points, which leaves the smallest tile, 600 points less its
/// dock, more than half its height for the chat's rows.
const JOBS_SHOWN: f32 = 6.0;

/// The strip under a chat that says how it stands: each of `said`, keyed, on one line, then
/// `aside` at the end, the last ones giving way first.
pub fn chat_state(
    key: impl Into<String>,
    said: Vec<(String, String, rune::Color)>,
    aside: Vec<(String, String)>,
    t: &Tokens,
) -> El {
    let said = said.into_iter().map(|(key, said, ink)| {
        words(said.clone(), Type::Small, ink)
            .key(key)
            .label(said)
            .single_line()
            .truncate()
    });
    let aside = aside.into_iter().map(|(key, said)| {
        words(said.clone(), Type::Mono, t.text_tertiary)
            .key(key)
            .label(said)
            .single_line()
            .truncate()
    });
    let strip = row()
        .key(key.into())
        .role("status")
        .w_full()
        .items_center()
        .fill(t.bg_panel)
        .children(said)
        .child(el_fill())
        .children(aside);
    door::gap(door::inset(strip, Space::S12, Space::S6), Space::S12)
}

/// Where the person writes to a chat and answers it, under its rows, in the rows' reading width.
pub fn chat_dock(key: impl Into<String>, parts: Vec<El>, t: &Tokens) -> El {
    let lane = door::gap(col().w_full().max_w(CHAT_MEASURE), Space::S8).children(parts);
    door::inset(
        col()
            .key(key.into())
            .w_full()
            .items_center()
            .fill(t.bg_tile)
            .child(lane),
        Space::S16,
        Space::S12,
    )
}

/// The words a person writes to a chat, set as its rows are, `placeholder` until it holds any.
pub fn chat_field(edit: &rune::TextEdit, placeholder: impl Into<String>, t: &Tokens) -> El {
    crate::system::text_input(edit, Type::Body)
        .w_full()
        .color(t.text_primary)
        .placeholder(placeholder.into(), t.text_muted)
        .caret(t.text_primary, crate::kit(t).selection())
}

/// The field a person writes to a chat in, framed on the tile.
pub fn chat_composer(field: El, t: &Tokens) -> El {
    door::corner(
        door::inset(
            col()
                .w_full()
                .fill(t.bg_input)
                .border(1.0, t.border_subtle)
                .child(field),
            Space::S12,
            Space::S8,
        ),
        Radius::Panel,
    )
}

/// A call the chat asks the person to allow, in the composer's place: the question, then its
/// answers.
pub fn chat_ask(question: El, answers: Vec<El>, t: &Tokens) -> El {
    let answers = door::gap(row().items_center(), Space::S8).children(answers);
    let card = door::gap(col().w_full().fill(t.bg_elevated), Space::S8)
        .child(question)
        .child(answers);
    door::corner(door::inset(card, Space::S12, Space::S8), Radius::Panel)
}

/// The line under a chat's composer: the chip of what it runs on, then what it can do now.
pub fn chat_footer(model: Option<El>, acts: Vec<El>) -> El {
    door::gap(row().w_full().items_center().min_w(0.0), Space::S8)
        .children(model)
        .child(el_fill())
        .children(acts)
}
