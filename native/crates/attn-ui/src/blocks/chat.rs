use rune::{El, ScrollSpec, col, row};
use rune_kit::ScrollBar;

use crate::Tokens;
use crate::system::{IconSize, Radius, Space, Type, door, icon, layers, tonal_chip, words};

pub const CHAT_MEASURE: f32 = 736.0;
pub const MINIMAP_GUTTER: f32 = 48.0;
pub const USER_FOLD_HEIGHT: f32 = 176.0;

const PERSON_SHARE: f32 = 0.8;
const CALL_LINE: f32 = 24.0;
const CALL_DETAIL_MAX_H: f32 = 320.0;
const THOUGHT_PREVIEW_MAX_H: f32 = 68.0;
const WORK_RAIL_WIDTH: f32 = 14.0;
const QUEUE_TRAY_MAX_H: f32 = 96.0;
const STASH_MENU_MAX_H: f32 = 160.0;
const MINIMAP_PREVIEW_W: f32 = 260.0;
const MINIMAP_PREVIEW_REPLY_MAX_H: f32 = 54.0;
const MINIMAP_TICK_H: f32 = 8.0;
const MINIMAP_TICK_HIT_W: f32 = 32.0;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum RowGap {
    #[default]
    None,
    Joined,
    Small,
    Medium,
    Large,
}

impl RowGap {
    const fn space(self) -> Space {
        match self {
            RowGap::None => Space::S0,
            RowGap::Joined => Space::S2,
            RowGap::Small => Space::S4,
            RowGap::Medium => Space::S8,
            RowGap::Large => Space::S16,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct UserRun {
    pub above: bool,
    pub below: bool,
}

pub fn chat_rows(key: impl Into<String>) -> El {
    let rows = col().key(key.into()).w_full().max_w(CHAT_MEASURE);
    door::inset(rows, Space::S16, Space::S16)
}

pub fn spaced_row(inner: El, gap: RowGap) -> El {
    match gap {
        RowGap::None => inner,
        gap => door::below(col().w_full().child(inner), gap.space()),
    }
}

pub fn person_said(body: El, run: UserRun, fold: Option<El>, t: &Tokens) -> El {
    let outer = Radius::Panel.pt();
    let inner = Radius::Tag.pt();
    let corners = [
        outer,
        if run.above { inner } else { outer },
        if run.below { inner } else { outer },
        outer,
    ];
    let bubble = door::gap(
        door::inset(
            col().fill(t.bg_elevated).max_w_frac(PERSON_SHARE),
            Space::S12,
            Space::S8,
        ),
        Space::S6,
    )
    .child(body)
    .children(fold);
    row()
        .w_full()
        .justify_end()
        .child(door::round_corners(bubble, corners))
}

pub fn folded_body(body: El, folded: bool) -> El {
    if !folded {
        return body;
    }
    col()
        .w_full()
        .max_h(USER_FOLD_HEIGHT)
        .clip_fade_linear(0.0, 0.0, 0.0, 24.0)
        .child(body)
}

pub fn inbound_pill(from: String, text: String, t: &Tokens) -> El {
    let pill = door::gap(
        door::inset(
            row()
                .items_center()
                .max_w_frac(1.0)
                .min_w(0.0)
                .fill(t.bg_panel)
                .border(1.0, t.border_subtle),
            Space::S8,
            Space::S4,
        ),
        Space::S6,
    )
    .child(icon(&crate::icon::ASKS, IconSize::Small, t.text_tertiary))
    .child(words(from, Type::Control, t.text_secondary).single_line())
    .child(
        words(text, Type::Small, t.text_tertiary)
            .single_line()
            .truncate()
            .shrink()
            .min_w(0.0),
    );
    row()
        .w_full()
        .items_center()
        .child(door::corner(pill, Radius::Round))
}

pub fn chat_notice(said: impl Into<String>, ink: rune::Color) -> El {
    words(said.into(), Type::Small, ink).w_full().wrap()
}

pub fn thought_row(open: bool, streaming: bool, lead: String, body: Option<El>, t: &Tokens) -> El {
    let ink = if streaming {
        t.text_secondary
    } else {
        t.text_tertiary
    };
    let head = door::gap(row().w_full().items_center().min_w(0.0), Space::S8)
        .min_h(CALL_LINE)
        .child(
            icon(&crate::icon::CHEVRON_DOWN, IconSize::Small, t.text_dimmed).rotate(if open {
                0.0
            } else {
                -std::f32::consts::FRAC_PI_2
            }),
        )
        .child(words(lead, Type::Small, ink).single_line());
    let Some(body) = body else {
        return head;
    };
    let body = if streaming && !open {
        col()
            .w_full()
            .max_h(THOUGHT_PREVIEW_MAX_H)
            .clip_fade_linear(0.0, 0.0, 0.0, 16.0)
            .child(body)
    } else {
        body
    };
    door::gap(col().w_full(), Space::S4)
        .child(head)
        .child(door::on_rail(col().w_full().child(body), t.border_subtle))
}

pub fn status_lane(key: impl Into<String>, label: Option<String>, t: &Tokens) -> El {
    let content = label.map(|said| {
        door::gap(row().items_center().min_w(0.0), Space::S8)
            .child(icon(
                &crate::icon::WORKING,
                IconSize::Small,
                t.state_working,
            ))
            .child(
                words(said, Type::Small, t.text_tertiary)
                    .single_line()
                    .truncate()
                    .shrink()
                    .min_w(0.0),
            )
    });
    let lane = row()
        .key(key.into())
        .w_full()
        .max_w(CHAT_MEASURE)
        .h(CALL_LINE)
        .items_center()
        .children(content);
    door::inset(lane, Space::S16, Space::S0)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CallMark {
    Running,
    Waiting,
    Done,
    Failed,
    Interrupted,
}

pub struct CallLine {
    pub kind: &'static rune::Icon,
    pub verb: String,
    pub subject: Option<String>,
    pub summary: Option<String>,
    pub added: Option<i64>,
    pub removed: Option<i64>,
    pub repeat: Option<usize>,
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
        if let Some(repeat) = self.repeat.filter(|&n| n > 1) {
            line = line.child(tonal_chip(
                words(format!("×{repeat}"), Type::Mono, t.text_secondary).single_line(),
                t,
            ));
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

fn el_fill() -> El {
    rune::el().grow(1.0)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DiffSign {
    Added,
    Removed,
    Kept,
}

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
    let box_el = door::inset(detail, Space::S12, Space::S8)
        .max_h(CALL_DETAIL_MAX_H)
        .scroll(rune::ScrollSpec {
            stick_bottom: false,
        })
        .scroll_bar_styled(crate::scroll_bar(t));
    door::corner(box_el, Radius::Card)
}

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

pub fn work_rail(t: &Tokens) -> El {
    let rule = rune::el().w(1.0).h_full().fill(t.border_subtle);
    let strip = col()
        .w(WORK_RAIL_WIDTH)
        .min_w(WORK_RAIL_WIDTH)
        .h_full()
        .items_center()
        .child(rule);
    door::corner(layers::pressable(strip, t.bg_tile, t), Radius::Tag)
}

pub fn within_work(rail: El, inner: El, gap: RowGap) -> El {
    door::gap(row().w_full().items_stretch(), Space::S4)
        .child(rail)
        .child(
            col()
                .w_full()
                .min_w(0.0)
                .shrink()
                .child(spaced_row(inner, gap)),
        )
}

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

pub fn chat_state_part(key: impl Into<String>, said: String, ink: rune::Color) -> El {
    words(said.clone(), Type::Small, ink)
        .key(key.into())
        .label(said)
        .single_line()
        .truncate()
}

pub fn chat_state_aside(key: impl Into<String>, said: String, t: &Tokens) -> El {
    words(said.clone(), Type::Mono, t.text_tertiary)
        .key(key.into())
        .label(said)
        .single_line()
        .truncate()
}

pub fn chat_state(key: impl Into<String>, said: Vec<El>, aside: Vec<El>, t: &Tokens) -> El {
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

pub fn chat_queue_tray(key: impl Into<String>, items: Vec<(String, String)>, t: &Tokens) -> El {
    let count = items.len();
    let tray = if count == 1 {
        let (item_key, text) = items.into_iter().next().unwrap();
        door::gap(row().w_full().items_center().min_w(0.0), Space::S8)
            .key(item_key)
            .child(words("Queued", Type::Tag, t.text_tertiary).single_line())
            .child(
                words(text, Type::Small, t.text_secondary)
                    .single_line()
                    .truncate()
                    .shrink()
                    .min_w(0.0),
            )
    } else {
        let header = words(format!("{count} queued"), Type::Tag, t.text_tertiary).single_line();
        let rows = door::gap(col().w_full(), Space::S2).children(items.into_iter().map(
            |(item_key, text)| {
                words(text, Type::Small, t.text_secondary)
                    .key(item_key)
                    .w_full()
                    .single_line()
                    .truncate()
            },
        ));
        let list = rows
            .max_h(QUEUE_TRAY_MAX_H)
            .scroll(rune::ScrollSpec {
                stick_bottom: false,
            })
            .scroll_bar_styled(crate::scroll_bar(t));
        door::gap(col().w_full(), Space::S4)
            .child(header)
            .child(list)
    };
    let card = door::inset(
        col()
            .key(key.into())
            .w_full()
            .fill(t.bg_panel)
            .border(1.0, t.border_subtle)
            .child(tray),
        Space::S12,
        Space::S6,
    );
    door::corner(card, Radius::Card)
}

pub fn chat_stash_shoulder(badge: El) -> El {
    row().w_full().justify_end().items_center().child(badge)
}

pub fn chat_stash_drawer(
    key: impl Into<String>,
    count: usize,
    rows: Vec<El>,
    hint: El,
    t: &Tokens,
) -> El {
    let header = door::gap(row().w_full().items_center(), Space::S8)
        .child(words("Stash", Type::Control, t.text_secondary).single_line())
        .child(tonal_chip(
            words(count.to_string(), Type::Tag, t.text_secondary).single_line(),
            t,
        ))
        .child(el_fill())
        .child(hint);
    let list = door::gap(col().w_full(), Space::S2)
        .children(rows)
        .max_h(STASH_MENU_MAX_H)
        .scroll(rune::ScrollSpec {
            stick_bottom: false,
        })
        .scroll_bar_styled(crate::scroll_bar(t));
    let card = door::gap(
        door::inset(
            col()
                .key(key.into())
                .w_full()
                .fill(t.bg_panel)
                .border(1.0, t.border),
            Space::S12,
            Space::S8,
        ),
        Space::S6,
    )
    .child(header)
    .child(list);
    door::corner(card, Radius::Card)
}

pub fn chat_stash_row(
    key: impl Into<String>,
    snippet: String,
    highlighted: bool,
    delete: El,
    t: &Tokens,
) -> El {
    let ground = if highlighted {
        t.bg_selected
    } else {
        rune::Color::TRANSPARENT
    };
    let ink = if highlighted {
        t.text_primary
    } else {
        t.text_secondary
    };
    let line = door::gap(
        door::inset(
            row()
                .key(key.into())
                .w_full()
                .items_center()
                .min_w(0.0)
                .fill(ground),
            Space::S8,
            Space::S4,
        ),
        Space::S8,
    )
    .child(
        words(snippet, Type::Small, ink)
            .single_line()
            .truncate()
            .grow(1.0)
            .min_w(0.0),
    )
    .child(delete);
    door::corner(layers::pressable(line, ground, t), Radius::Control)
}

pub fn minimap_tick(bar_width: f32, active: bool, hovered: bool, t: &Tokens) -> El {
    let ink = if hovered {
        t.text_primary
    } else if active {
        t.text_secondary
    } else {
        t.text_dimmed
    };
    let bar = door::corner(rune::el().w(bar_width).h(2.0).fill(ink), Radius::Round);
    row()
        .w(MINIMAP_TICK_HIT_W)
        .h(MINIMAP_TICK_H)
        .items_center()
        .child(bar)
}

pub fn minimap_preview(
    key: impl Into<String>,
    prompt: String,
    reply: Option<String>,
    t: &Tokens,
) -> El {
    let reply = reply.map(|said| {
        col()
            .w_full()
            .max_h(MINIMAP_PREVIEW_REPLY_MAX_H)
            .clip_fade_linear(0.0, 0.0, 0.0, 12.0)
            .child(words(said, Type::Small, t.text_secondary).w_full().wrap())
    });
    let card = door::gap(
        door::inset(col().w(MINIMAP_PREVIEW_W), Space::S12, Space::S8),
        Space::S4,
    )
    .child(
        words(prompt, Type::Name, t.text_primary)
            .w_full()
            .single_line()
            .truncate(),
    )
    .children(reply);
    door::raised(card, Radius::Card, t).key(key.into())
}

pub fn chat_field(edit: &rune::TextEdit, placeholder: impl Into<String>, t: &Tokens) -> El {
    crate::system::text_input(edit, Type::Body)
        .w_full()
        .color(t.text_primary)
        .placeholder(placeholder.into(), t.text_muted)
        .caret(t.text_primary, crate::kit(t).selection())
}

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

pub fn chat_ask(question: El, answers: Vec<El>, t: &Tokens) -> El {
    let answers = door::gap(row().items_center(), Space::S8).children(answers);
    let card = door::gap(col().w_full().fill(t.bg_elevated), Space::S8)
        .child(question)
        .child(answers);
    door::corner(door::inset(card, Space::S12, Space::S8), Radius::Panel)
}

pub fn chat_footer(model: Option<El>, acts: Vec<El>) -> El {
    door::gap(row().w_full().items_center().min_w(0.0), Space::S8)
        .children(model)
        .child(el_fill())
        .children(acts)
}
