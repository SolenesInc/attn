use rune::{El, col, row};
use rune_kit::ScrollBar;

use crate::Tokens;
use crate::system::{
    IconSize, Radius, Space, Type, door, icon, layers, meter_of, meter_ticked, tonal_chip, words,
};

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
/// The context meter's length beside its numbers, as pictures 6–8 on s-0yca5z draw it.
const CONTEXT_METER: f32 = 44.0;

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

pub fn chat_notice(said: impl Into<String>, ink: rune::Color) -> El {
    words(said.into(), Type::Small, ink).w_full().wrap()
}

/// A compaction as a divider across the chat: the compaction mark and `said` in `ink`, then
/// `at`, the time it happened, when there is one.
pub fn chat_compaction(said: String, at: Option<String>, ink: rune::Color, t: &Tokens) -> El {
    let rule = || {
        rune::el()
            .h(1.0)
            .grow(1.0)
            .min_w(Space::S16.pt())
            .fill(t.border_subtle)
    };
    door::gap(row().w_full().items_center().min_w(0.0), Space::S8)
        .min_h(CALL_LINE)
        .child(rule())
        .child(icon(&crate::icon::COMPACTION, IconSize::Small, ink))
        .child(words(said, Type::Small, ink).wrap().shrink().min_w(0.0))
        .children(at.map(|at| words(at, Type::Small, t.text_dimmed).single_line()))
        .child(rule())
}

/// How full a chat's context is: a meter with `used` of it filled and a tick at `limit`, both
/// shares of the window, beside `said`.
pub fn chat_meter(
    key: impl Into<String>,
    (used, limit): (f32, Option<f32>),
    said: String,
    t: &Tokens,
) -> El {
    let used = used.clamp(0.0, 1.0);
    let parts = [(used, t.text_secondary), (1.0 - used, t.border)];
    let bar = match limit {
        Some(at) => meter_ticked(CONTEXT_METER, parts, (at, t.text_tertiary)),
        None => meter_of(CONTEXT_METER, parts),
    };
    let key = key.into();
    door::gap(row().items_center().shrink().min_w(0.0), Space::S8)
        .key(key.clone())
        .label(said.clone())
        .child(bar.key(format!("{key}.bar")))
        .child(
            words(said, Type::Mono, t.text_tertiary)
                .single_line()
                .truncate()
                .shrink()
                .min_w(0.0),
        )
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
        let ink = t.text_secondary;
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

/// A call that waits on the person's answer, drawn where the call stands: what it needs in the
/// warning ink, the question its agent asked, what the call would run or change, why its agent's
/// mode left it to the person when the agent says, and `foot`, the
/// buttons that answer it or the reason line with its own. The selected card is the one the keys
/// answer, edged in the warning ink.
pub fn approval_card(
    head: String,
    question: Option<String>,
    (shown, why): (Vec<(DiffSign, String)>, Option<String>),
    foot: Vec<El>,
    selected: bool,
    t: &Tokens,
) -> El {
    let edge = if selected {
        t.warning
    } else {
        t.warning.alpha(0.35)
    };
    let shown = (!shown.is_empty()).then(|| call_detail(shown, Kept::Whole, None, t));
    let card = door::gap(
        door::inset(
            col().w_full().fill(t.warning.alpha(0.06)).border(1.0, edge),
            Space::S12,
            Space::S12,
        ),
        Space::S8,
    )
    .child(words(head, Type::Small, t.warning).single_line().truncate())
    .children(question.map(|asked| words(asked, Type::Name, t.text_primary).w_full().wrap()))
    .children(shown)
    .children(why.map(|why| {
        words(format!("Why it asks: {why}"), Type::Small, t.text_secondary)
            .w_full()
            .wrap()
    }))
    .children(foot);
    door::corner(card, Radius::Card)
}

/// The buttons that answer an approval card, in one row that wraps.
pub fn approval_answers(buttons: Vec<El>) -> El {
    door::gaps(
        row().w_full().flex_wrap().items_center(),
        Space::S8,
        Space::S8,
    )
    .children(buttons)
}

/// The line under an approval card's answers: the patterns its lasting answers would allow, and
/// the keys that change them when the card offers more than one choice.
pub fn approval_pattern(patterns: String, changes: bool, t: &Tokens) -> El {
    door::gap(row().w_full().flex_wrap().items_center(), Space::S8)
        .child(
            words(
                "This session or Always allows",
                Type::Small,
                t.text_tertiary,
            )
            .single_line(),
        )
        .child(words(patterns, Type::Mono, t.text_primary).wrap())
        .children(
            changes.then(|| words("← → change it", Type::Small, t.text_tertiary).single_line()),
        )
}

/// What became of the rules an answered approval made: the patterns they allow, `place` where
/// they hold, how they stand, and `revoke` while they are in force.
pub fn approval_kept(
    (patterns, place): (String, &'static str),
    standing: Option<&'static str>,
    revoke: Option<El>,
    t: &Tokens,
) -> El {
    let dot = || words("·", Type::Small, t.text_tertiary);
    door::gap(row().w_full().flex_wrap().items_center(), Space::S8)
        .child(words("Allows", Type::Small, t.text_tertiary).single_line())
        .child(words(patterns, Type::Mono, t.text_secondary).wrap())
        .child(words(place, Type::Small, t.text_tertiary).single_line())
        .children(
            standing
                .map(|standing| {
                    [
                        dot(),
                        words(standing, Type::Small, t.text_secondary).single_line(),
                    ]
                })
                .into_iter()
                .flatten(),
        )
        .children(revoke.map(|revoke| [dot(), revoke]).into_iter().flatten())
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

pub fn chat_footer(model: Option<El>, acts: Vec<El>) -> El {
    door::gap(row().w_full().items_center().min_w(0.0), Space::S8)
        .children(model)
        .child(el_fill())
        .children(acts)
}
