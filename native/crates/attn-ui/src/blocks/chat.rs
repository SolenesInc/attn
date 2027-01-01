use std::ops::Range;

use rune::{Color, El, LoopSpec, PillStyle, Pixels, TextHighlight, col, row};
use rune_kit::ScrollBar;

use super::checklist::{error_box, error_tinted, ink_on_error_tint};
use crate::Tokens;
use crate::colors::{READS, moved_until_it_reads};
use crate::system::{
    BusyDots, IconSize, Radius, Said, Space, Type, door, focus, glyph, icon, layers, meter_of,
    meter_ticked, shimmer_words, tonal_chip, width_of, words,
};

pub const CHAT_MEASURE: f32 = 736.0;
pub const MINIMAP_GUTTER: f32 = 48.0;
pub const USER_FOLD_HEIGHT: f32 = 176.0;

const PERSON_SHARE: f32 = 0.8;
/// The card in the look approved on s-1t1f3d.
const FAILURE_CARD_W: f32 = 640.0;
const CALL_LINE: f32 = 24.0;
const RING_TURN: f64 = 1.2;
const RING_FPS: f32 = 30.0;
const CALL_DETAIL_MAX_H: f32 = 320.0;
const COMPOSER_LINES: usize = 8;
const THOUGHT_PREVIEW_MAX_H: f32 = 68.0;
const THOUGHT_LINES: usize = 3;
const WORK_RAIL_WIDTH: f32 = 14.0;
const QUEUE_TRAY_MAX_H: f32 = 96.0;
const STASH_MENU_MAX_H: f32 = 160.0;
const COMMAND_MENU_MAX_H: f32 = 220.0;
const MINIMAP_PREVIEW_W: f32 = 260.0;
const MINIMAP_PREVIEW_REPLY_MAX_H: f32 = 54.0;
const MINIMAP_TICK_H: f32 = 8.0;
const MINIMAP_TICK_HIT_W: f32 = 32.0;
const CIRCLE_ACTION: f32 = 28.0;
/// The offer over the message, as the chosen prototype draws it: a compact button with 6 around it.
const OFFER_LINE: f32 = 38.0;
const GLOW: f32 = 3.0;
/// The context meter's length beside its numbers, as pictures 6–8 on s-0yca5z draw it.
const CONTEXT_METER: f32 = 44.0;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum RowGap {
    #[default]
    None,
    Joined,
    /// To the card that belongs to the message above it.
    ToItsCard,
    Small,
    Medium,
    Large,
}

impl RowGap {
    const fn space(self) -> Space {
        match self {
            RowGap::None => Space::S0,
            RowGap::Joined => Space::S2,
            RowGap::ToItsCard => Space::S0,
            RowGap::Small => Space::S4,
            RowGap::Medium => Space::S8,
            RowGap::Large => Space::S24,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct UserRun {
    pub above: bool,
    pub below: bool,
}

/// Full-width virtual row list; individual rows apply [`chat_measure`] for prose while wide
/// markdown tables, code blocks, and diagrams break out to the viewport width.
pub fn chat_rows(key: impl Into<String>) -> El {
    let rows = col().key(key.into()).w_full();
    door::inset(rows, Space::S32, Space::S16)
}

/// The ink of what the agent did between its words, told from them and still read as text.
fn activity_ink(t: &Tokens) -> Color {
    moved_until_it_reads(t.text_muted, t.text_primary, t.bg_tile, READS)
}

/// Centers a chat row at [`CHAT_MEASURE`], aligning user bubbles, work rows, cards, and composer.
pub fn chat_measure(inner: El) -> El {
    col()
        .w_full()
        .max_w(CHAT_MEASURE)
        .self_center()
        .child(inner)
}

/// The busy dots where the next line of a reply will stand, under the agent's own words or under
/// the person's message.
pub fn chat_reply_dots(key: impl Into<String>, under_words: bool, t: &Tokens) -> El {
    let dots = row()
        .key(key.into())
        .h(24.0)
        .items_center()
        .child(BusyDots::Large.build(None, t));
    let dots = chat_measure(door::inset(dots, Space::S8, Space::S0));
    let above = if under_words { Space::S0 } else { Space::S12 };
    door::frame(col().w_full().child(dots), above, Space::S0, Space::S16)
}

pub fn spaced_row(inner: El, gap: RowGap) -> El {
    match gap {
        RowGap::None => inner,
        gap => door::below(col().w_full().child(inner), gap.space()),
    }
}

/// Pictures sent to a chat, side by side while they fit.
pub fn chat_pictures(tiles: Vec<El>) -> El {
    door::gaps(row().flex_wrap(), Space::S8, Space::S8)
        .max_w_frac(1.0)
        .children(tiles)
}

/// The height of the mark that holds an emoji, as react-2-proposed.png on s-nb7wj8 draws it.
const REACTION: f32 = 24.0;

/// The emoji that a bot put on what stands above it, over its lower right corner.
fn reaction_mark(emoji: &str, up: Space, end: Space, t: &Tokens) -> El {
    let face = door::inset(
        row().items_center().justify_center().h(REACTION),
        Space::S6,
        Space::S0,
    )
    .fill(t.bg_panel)
    .border(1.0, t.border)
    .child(words(emoji.to_owned(), Type::Body, t.text_primary).single_line());
    let ring = door::inset(row().fill(t.bg_tile), Space::S2, Space::S2);
    let mark = door::corner(ring, Radius::Round).child(door::corner(face, Radius::Round));
    door::over_lower_edge(row().w_full().justify_end().child(mark), up, end)
}

/// The emoji that a bot put on the answer of the card it stands over.
pub fn card_reaction(emoji: &str, t: &Tokens) -> El {
    reaction_mark(emoji, Space::S12, Space::S12, t)
}

/// A person's message, with what goes `above` and `under` it, and the emoji that a bot put on it.
pub fn person_said(
    pictures: Option<El>,
    body: Option<El>,
    run: UserRun,
    fold: Option<El>,
    (above, under): (Option<El>, Option<El>),
    reaction: Option<&str>,
    t: &Tokens,
) -> El {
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
    .children(pictures)
    .children(body)
    .children(fold);
    let bubble = door::round_corners(bubble, corners);
    col()
        .w_full()
        .items_end()
        .hover_group()
        .children(above)
        .child(bubble)
        .children(reaction.map(|emoji| reaction_mark(emoji, Space::S8, Space::S6, t)))
        .children(under)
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
        .children(at.map(|at| words(at, Type::Small, activity_ink(t)).single_line()))
        .child(rule())
}

/// A start that failed before a later one worked, as one line that `press` opens to its error:
/// a cross, the sentence, and the mark that the line opens. The line is
/// keyed `{key}.fold`, and the error `{key}.error`.
pub fn chat_failed_start<S: 'static>(
    key: &str,
    sentence: &str,
    (error, open): (Option<String>, bool),
    close: Option<El>,
    t: &Tokens,
    press: impl Fn(&mut S) + 'static,
) -> El {
    let said = row().grow(1.0).shrink().min_w(0.0).a11y_hidden().child(
        words(sentence.to_owned(), Type::Name, t.error)
            .truncate()
            .shrink()
            .min_w(0.0),
    );
    let line = door::gap(
        row().grow(1.0).shrink().items_center().min_w(0.0),
        Space::S4,
    )
    .key(format!("{key}.fold"))
    .role("button")
    .label(sentence.to_owned())
    .expanded(open)
    .focusable(true)
    .min_h(CALL_LINE)
    .child(glyph(crate::glyph::TIMES, IconSize::Regular, t.error).a11y_hidden())
    .child(said)
    .child(
        icon(&crate::icon::CHEVRON_DOWN, IconSize::Small, t.text_muted).rotate(if open {
            0.0
        } else {
            -std::f32::consts::FRAC_PI_2
        }),
    );
    let line = focus::ring(door::corner(line, Radius::Control), t).on_press(press);
    let error = error.filter(|_| open).map(|error| {
        door::gap(row().w_full(), Space::S4)
            .child(rune::el().w(IconSize::Regular.pt()))
            .child(col().grow(1.0).shrink().min_w(0.0).child(error_box(
                format!("{key}.error"),
                error,
                t,
            )))
    });
    let line = door::gap(row().w_full().items_center().min_w(0.0), Space::S8)
        .child(line)
        .children(close);
    door::gap(col().w_full(), Space::S8)
        .child(line)
        .children(error)
}

/// What attn handed the agent: where it came from and `at`, the time it did, then a mark that the line opens, and `source`,
/// the press that opens where it came from.
pub fn chat_from_line(
    open: bool,
    from: String,
    at: Option<String>,
    source: Option<El>,
    t: &Tokens,
) -> El {
    door::gap(row().w_full().items_center().min_w(0.0), Space::S8)
        .min_h(CALL_LINE)
        .child(icon(&crate::icon::BELL, IconSize::Small, t.text_muted))
        .child(
            words(from, Type::Small, t.text_tertiary)
                .single_line()
                .truncate()
                .shrink()
                .min_w(0.0),
        )
        .children(at.map(|at| words(at, Type::Small, activity_ink(t)).single_line()))
        .child(
            icon(&crate::icon::CHEVRON_DOWN, IconSize::Small, t.text_muted).rotate(if open {
                0.0
            } else {
                -std::f32::consts::FRAC_PI_2
            }),
        )
        .child(rune::el().grow(1.0))
        .children(source)
}

/// The whole text attn handed the agent, under the line that names where it came from.
pub fn chat_given(text: String, copy: El, t: &Tokens) -> El {
    let title = words("What the agent was given", Type::Small, t.text_tertiary).single_line();
    let said = words(text, Type::Mono, t.text_secondary).w_full().wrap();
    let body = col()
        .w_full()
        .max_h(CALL_DETAIL_MAX_H)
        .scroll(rune::ScrollSpec {
            stick_bottom: false,
        })
        .scroll_bar_styled(crate::scroll_bar(t))
        .child(door::inset(
            col().w_full().child(said),
            Space::S12,
            Space::S8,
        ));
    call_card(call_card_header(title, Some(copy), t), body, t)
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
    door::gap(
        row()
            .items_center()
            .shrink_by(crate::system::FIRST_TO_SHRINK)
            .min_w(0.0),
        Space::S6,
    )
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

/// The width under which a chat says how much of the week is used without when it resets.
pub const CHAT_WEEK_WHOLE: f32 = 640.0;

/// How much of a week's limit is used, beside the context meter. The composer gives up when it `resets`
/// before anything of what is `used`.
pub fn chat_week(
    key: impl Into<String>,
    label: String,
    used: (String, rune::Color),
    resets: Option<String>,
    t: &Tokens,
) -> El {
    let (used, ink) = used;
    row()
        .key(key.into())
        .label(label)
        .items_center()
        .shrink_by(crate::system::FIRST_TO_SHRINK)
        .min_w(width_of(used.clone(), Type::Mono))
        .child(words(used, Type::Mono, ink).single_line())
        .children(resets.map(|resets| {
            words(resets, Type::Mono, t.text_tertiary)
                .single_line()
                .truncate()
                .shrink()
                .min_w(0.0)
        }))
}

/// The card above the composer that says what a chat does now: its live line, what it runs in the
/// background, or both.
pub fn chat_live_card(sections: Vec<El>, t: &Tokens) -> El {
    let mut card = door::gap(col().w_full(), Space::S4);
    for (i, section) in sections.into_iter().enumerate() {
        if i > 0 {
            card = card.child(rune::el().w_full().h(1.0).fill(t.border_subtle));
        }
        card = card.child(section);
    }
    door::corner(
        door::inset(
            card.fill(t.bg_panel).border(1.0, t.border_subtle),
            Space::S4,
            Space::S4,
        ),
        Radius::Card,
    )
}

/// The live card's line while a chat works, compacts or waits: its status and, once it made
/// calls or folded thoughts, the latest thought pulse, the current call, how many there are and
/// how many failed.
pub fn chat_live_line(
    key: impl Into<String>,
    said: String,
    ink: rune::Color,
    mark: LiveMark,
    calls: Option<LiveCalls>,
    t: &Tokens,
) -> El {
    let ring = || icon(&crate::icon::WORKING, IconSize::Small, ink);
    let head = match mark {
        LiveMark::None => live_head(key, said, ink, None),
        LiveMark::Still => live_head(key, said, ink, Some(ring())),
        LiveMark::Moving => live_head_of(
            Some(ring().looping(LoopSpec::rotation(RING_TURN).fps(RING_FPS))),
            shimmer_words(key, said, Type::Small, ink, t.bg_panel),
        ),
    };
    let Some(calls) = calls else {
        return live_section(head, None, None, t);
    };
    let plural =
        |n: usize, one: &str, many: &str| format!("{n} {}", if n == 1 { one } else { many });
    let count = match (calls.count, calls.thoughts) {
        (0, 0) => None,
        (n, 0) => Some(plural(n, "call", "calls")),
        (0, m) => Some(plural(m, "thought", "thoughts")),
        (n, m) => Some(format!(
            "{} · {}",
            plural(n, "call", "calls"),
            plural(m, "thought", "thoughts")
        )),
    };
    let head =
        head.children((calls.failed > 0).then(|| {
            words(format!("{} failed", calls.failed), Type::Small, t.error).single_line()
        }))
        .children(count.map(|count| {
            words(count, Type::Small, activity_ink(t))
                .single_line()
                .truncate()
                .shrink()
                .min_w(0.0)
        }));
    let thought = calls.thought.filter(|said| !said.is_empty()).map(|said| {
        door::gap(row().w_full().items_center().min_w(0.0), Space::S8)
            .min_h(CALL_LINE)
            .child(icon(&crate::icon::BRAIN, IconSize::Small, t.text_tertiary))
            .child(
                words(said, Type::Small, t.text_secondary)
                    .single_line()
                    .truncate()
                    .grow(1.0)
                    .min_w(0.0),
            )
    });
    live_section(
        head,
        thought.into_iter().chain(calls.current),
        Some(calls.open),
        t,
    )
}

/// What stands before a live line's words.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LiveMark {
    None,
    /// The working ring at rest, for someone who asked for less motion.
    Still,
    /// The working ring turning while light runs through the words.
    Moving,
}

pub struct LiveCalls {
    pub count: usize,
    pub failed: usize,
    pub thoughts: usize,
    pub thought: Option<Said>,
    pub current: Option<El>,
    pub open: bool,
}

/// The live card's line for what a chat runs in the background: under it the `latest` task, and
/// `open` once it opens the list.
pub fn chat_background_line(
    key: impl Into<String>,
    (said, ink): (String, rune::Color),
    aside: Option<String>,
    latest: Option<BackgroundTask>,
    open: Option<bool>,
    t: &Tokens,
) -> El {
    let head = live_head(
        key,
        said,
        ink,
        Some(icon(&crate::icon::BACKGROUND, IconSize::Small, ink)),
    )
    .children(aside.map(|aside| words(aside, Type::Small, activity_ink(t)).single_line()));
    live_section(head, latest.map(|task| task.build(t)), open, t)
}

pub fn chat_background_list(tasks: Vec<BackgroundTask>, t: &Tokens) -> El {
    col()
        .w_full()
        .role("list")
        .max_h(CALL_DETAIL_MAX_H)
        .scroll(rune::ScrollSpec {
            stick_bottom: false,
        })
        .children(tasks.into_iter().map(|task| {
            let said = match &task.since {
                Some(since) => format!("{}, {since}", task.said),
                None => task.said.clone(),
            };
            door::inset(task.build(t), Space::S8, Space::S0)
                .role("listitem")
                .label(said)
        }))
        .scroll_bar_styled(crate::scroll_bar(t))
}

pub struct BackgroundTask {
    pub key: String,
    pub kind: &'static rune::Icon,
    pub said: String,
    pub since: Option<String>,
}

impl BackgroundTask {
    fn build(self, t: &Tokens) -> El {
        door::gap(row().w_full().items_center().min_w(0.0), Space::S8)
            .key(self.key)
            .min_h(CALL_LINE)
            .child(icon(self.kind, IconSize::Small, t.text_tertiary))
            .child(
                words(self.said, Type::Small, t.text_secondary)
                    .single_line()
                    .truncate()
                    .grow(1.0)
                    .min_w(0.0),
            )
            .children(
                self.since
                    .map(|since| words(since, Type::Small, activity_ink(t)).single_line()),
            )
    }
}

fn live_head(key: impl Into<String>, said: String, ink: rune::Color, mark: Option<El>) -> El {
    let label = words(said.clone(), Type::Small, ink)
        .key(key.into())
        .label(said)
        .single_line()
        .truncate();
    live_head_of(mark, label)
}

fn live_head_of(mark: Option<El>, label: El) -> El {
    door::gap(row().w_full().items_center().min_w(0.0), Space::S8)
        .min_h(CALL_LINE)
        .children(mark)
        .child(label.grow(1.0).min_w(0.0))
}

fn live_section(
    head: El,
    below: impl IntoIterator<Item = El>,
    open: Option<bool>,
    t: &Tokens,
) -> El {
    let chevron = open.map(|open| {
        icon(&crate::icon::CHEVRON_DOWN, IconSize::Small, t.text_dimmed).rotate(if open {
            0.0
        } else {
            -std::f32::consts::FRAC_PI_2
        })
    });
    let section = door::corner(
        door::inset(
            col().w_full().child(head.children(chevron)).children(below),
            Space::S8,
            Space::S2,
        ),
        Radius::Control,
    );
    match open {
        Some(open) => layers::pressable(section, t.bg_panel, t)
            .role("button")
            .expanded(open),
        None => section,
    }
}

/// Floating pill pinned near the bottom of the timeline when scrolled away from the latest row.
pub fn chat_scroll_to_end(key: impl Into<String>, t: &Tokens) -> El {
    let pill = door::gap(
        door::inset(
            row().items_center().fill(t.bg_panel).border(1.0, t.border),
            Space::S12,
            Space::S4,
        ),
        Space::S6,
    )
    .child(icon(
        &crate::icon::CHEVRON_DOWN,
        IconSize::Small,
        t.text_secondary,
    ))
    .child(words("Scroll to end", Type::Small, t.text_secondary).single_line());
    door::raised(layers::pressable(pill, t.bg_panel, t), Radius::Round, t)
        .key(key.into())
        .role("button")
        .label("Scroll to end")
}

pub fn thought_said(said: Said, t: &Tokens) -> El {
    words(said, Type::Body, t.text_secondary)
        .w_full()
        .wrap()
        .max_lines(THOUGHT_LINES)
}

pub fn thought_row(
    open: bool,
    streaming: bool,
    lead: String,
    preview: Option<Said>,
    body: Option<El>,
    t: &Tokens,
) -> El {
    let ink = if streaming {
        t.text_secondary
    } else {
        t.text_tertiary
    };
    let head_label = match (open || streaming, preview) {
        (false, Some(snippet)) if !snippet.is_empty() => words(snippet, Type::Small, ink)
            .single_line()
            .truncate()
            .grow(1.0)
            .min_w(0.0),
        _ => words(lead, Type::Small, ink)
            .single_line()
            .grow(1.0)
            .min_w(0.0),
    };
    let head = door::gap(row().w_full().items_center().min_w(0.0), Space::S8)
        .min_h(CALL_LINE)
        .child(icon(&crate::icon::BRAIN, IconSize::Small, t.text_muted))
        .child(head_label)
        .child(
            icon(&crate::icon::CHEVRON_DOWN, IconSize::Small, t.text_muted).rotate(if open {
                0.0
            } else {
                -std::f32::consts::FRAC_PI_2
            }),
        );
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
        .child(door::sides(
            col().w_full().child(body),
            Space::S24,
            Space::S0,
        ))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CallMark {
    Running,
    Done,
    Failed,
    Interrupted,
}

pub enum CallWhat {
    /// What it acts on: a file, a command, a pattern.
    Subject(String),
    /// What its agent said it does.
    Said(String),
}

pub struct CallLine {
    pub kind: &'static rune::Icon,
    pub verb: Option<String>,
    pub what: Option<CallWhat>,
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
            .children(
                self.verb
                    .map(|verb| words(verb, Type::Small, ink).single_line()),
            );
        if let Some(what) = self.what {
            let what = match what {
                CallWhat::Subject(subject) => {
                    words(subject, Type::Mono, t.text_primary.alpha(0.85))
                }
                CallWhat::Said(said) => words(said, Type::Small, ink),
            };
            line = line.child(what.single_line().truncate().shrink().min_w(0.0));
        }
        line = line.child(match self.summary {
            Some(summary) => words(summary, Type::Small, activity_ink(t))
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
            line = line.child(words(took, Type::Mono, activity_ink(t)).single_line());
        }
        let status_icon = match self.mark {
            CallMark::Running => Some((&crate::icon::WORKING, t.state_working)),
            CallMark::Done => None,
            CallMark::Failed => Some((&crate::icon::FAILED, t.error)),
            CallMark::Interrupted => Some((&crate::icon::STOP, t.text_dimmed)),
        };
        if let Some((mark, mark_ink)) = status_icon {
            line = line.child(icon(mark, IconSize::Small, mark_ink));
        }
        match self.opens {
            Some(open) => line.child(
                icon(&crate::icon::CHEVRON_DOWN, IconSize::Small, t.text_muted).rotate(if open {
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
    Hunk,
    Kept,
}

impl DiffSign {
    pub(super) fn inks(self, t: &Tokens) -> (rune::Color, rune::Color) {
        match self {
            DiffSign::Added => (t.success.alpha(0.11), t.success),
            DiffSign::Removed => (t.error.alpha(0.11), t.error),
            DiffSign::Hunk => (t.bg_elevated.alpha(0.45), t.text_tertiary),
            DiffSign::Kept => (rune::Color::TRANSPARENT, t.text_secondary),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kept {
    Whole,
    Start,
    End,
}

fn kept_part(body: El, kept: Kept, what: &str, t: &Tokens) -> El {
    let cut = |part: &str| {
        door::inset(
            chat_notice(
                format!("Only the {part} of {what} is shown."),
                t.text_tertiary,
            ),
            Space::S12,
            Space::S4,
        )
    };
    match kept {
        Kept::Whole => body,
        Kept::Start => col().w_full().child(body).child(cut("start")),
        Kept::End => col().w_full().child(cut("end")).child(body),
    }
}

fn call_card(header: El, body: El, t: &Tokens) -> El {
    let card = col()
        .w_full()
        .fill(t.bg_panel)
        .border(1.0, t.border_subtle)
        .child(header)
        .child(body);
    door::above(door::corner(card, Radius::Card), Space::S4)
}

fn call_card_header(left: El, copy: Option<El>, t: &Tokens) -> El {
    door::gap(
        door::inset(
            row()
                .w_full()
                .items_center()
                .min_w(0.0)
                .fill(t.bg_elevated.alpha(0.35))
                .border_sides([0.0, 0.0, 1.0, 0.0], t.border_subtle),
            Space::S12,
            Space::S6,
        ),
        Space::S8,
    )
    .child(left.grow(1.0).min_w(0.0))
    .children(copy)
}

fn scroll_xy_pane(inner: El, t: &Tokens) -> El {
    col()
        .w_full()
        .max_h(CALL_DETAIL_MAX_H)
        .scroll_xy()
        .child(inner)
        .scroll_bars_xy_styled(crate::scroll_bar(t), crate::scroll_bar(t).horizontal())
}

/// Framed file-read card: path header + copy action, optional fixed line-number gutter, and
/// non-wrapping syntax-highlighted code.
pub fn call_read_card(
    path: String,
    numbers: Option<String>,
    code: String,
    lang: Option<&str>,
    kept: Kept,
    copy: Option<El>,
    t: &Tokens,
) -> El {
    let left = door::gap(row().items_center().min_w(0.0), Space::S6)
        .child(icon(&crate::icon::FILE, IconSize::Small, t.text_tertiary))
        .child(
            words(path, Type::Mono, t.text_secondary)
                .single_line()
                .truncate()
                .shrink()
                .min_w(0.0),
        );
    let code_el = door::code_text(code, lang, t.text_primary.alpha(0.9), t);
    let content = match numbers {
        Some(nums) => door::gap(row().items_start(), Space::S12)
            .child(door::line_numbers(nums, t.text_dimmed))
            .child(code_el),
        None => code_el,
    };
    let padded = door::inset(content, Space::S12, Space::S8);
    let body = kept_part(scroll_xy_pane(padded, t), kept, "the file", t);
    call_card(call_card_header(left, copy, t), body, t)
}

/// Framed shell-command card matching T3 Code's `ShellCommandBlock`: `$ <command>` header strip
/// with bash syntax highlighting, followed by a scrollable mono output region.
pub fn call_shell_card(
    (command, command_kept): (String, Kept),
    output: Option<(String, Kept)>,
    running: bool,
    copy: Option<El>,
    t: &Tokens,
) -> El {
    let typed = door::gap(row().w_full().items_start().min_w(0.0), Space::S6)
        .child(words("$", Type::Mono, t.text_dimmed).single_line())
        .child(
            door::code_line(command, Some("bash"), t.text_primary, t)
                .wrap()
                .grow(1.0)
                .min_w(0.0),
        );
    let typed = col()
        .min_w(0.0)
        .max_h(CALL_DETAIL_MAX_H)
        .scroll(rune::ScrollSpec {
            stick_bottom: false,
        })
        .child(typed)
        .scroll_bar_styled(crate::scroll_bar(t));
    let left = kept_part(typed, command_kept, "the command", t);
    let header = call_card_header(left, copy, t);
    let body = match output {
        Some((text, kept)) if !text.trim().is_empty() => {
            let printed = door::inset(
                door::code_text(text, None, t.text_secondary, t),
                Space::S12,
                Space::S8,
            );
            kept_part(scroll_xy_pane(printed, t), kept, "the output", t)
        }
        _ => door::inset(
            words(
                if running {
                    "No output yet"
                } else {
                    "No output"
                },
                Type::Small,
                t.text_dimmed,
            )
            .single_line(),
            Space::S12,
            Space::S8,
        ),
    };
    call_card(header, body, t)
}

/// Framed edit/diff card with file path + `+N −M` header and full-width tinted diff lines.
pub fn call_diff_card(
    path: String,
    (added, removed): (Option<i64>, Option<i64>),
    lines: Vec<(DiffSign, String)>,
    kept: Kept,
    output: Option<(String, Kept)>,
    copy: Option<El>,
    t: &Tokens,
) -> El {
    let mut left = door::gap(row().items_center().min_w(0.0), Space::S8)
        .child(icon(&crate::icon::PENCIL, IconSize::Small, t.text_tertiary))
        .child(
            words(path, Type::Mono, t.text_secondary)
                .single_line()
                .truncate()
                .shrink()
                .min_w(0.0),
        );
    if let Some(a) = added {
        left = left.child(words(format!("+{a}"), Type::Mono, t.success).single_line());
    }
    if let Some(r) = removed {
        left = left.child(words(format!("−{r}"), Type::Mono, t.error).single_line());
    }
    let header = call_card_header(left, copy, t);
    let diff_rows = col()
        .w_full()
        .children(lines.into_iter().map(|(sign, line)| {
            let (bg, ink) = sign.inks(t);
            door::inset(
                row()
                    .w_full()
                    .fill(bg)
                    .child(door::code_line(line, None, ink, t)),
                Space::S12,
                Space::S2,
            )
        }));
    let mut body_col = col().w_full().child(kept_part(
        scroll_xy_pane(door::rows(diff_rows, Space::S4, Space::S4), t).key("diff"),
        kept,
        "this change",
        t,
    ));
    if let Some((out, out_kept)) = output
        && !out.trim().is_empty()
    {
        let extra = door::rule_above(
            kept_part(
                scroll_xy_pane(
                    door::inset(
                        door::code_text(out, None, t.text_secondary, t),
                        Space::S12,
                        Space::S8,
                    ),
                    t,
                )
                .key("output"),
                out_kept,
                "the output",
                t,
            ),
            t.border_subtle,
        );
        body_col = body_col.child(extra);
    }
    call_card(header, body_col, t)
}

/// Framed inspector card for MCP and generic tool calls, highlighting JSON outputs when valid.
pub fn call_tool_card(
    glyph: &'static rune::Icon,
    title: String,
    output: String,
    lang: Option<&str>,
    kept: Kept,
    copy: Option<El>,
    t: &Tokens,
) -> El {
    let left = door::gap(row().items_center().min_w(0.0), Space::S6)
        .child(icon(glyph, IconSize::Small, t.text_tertiary))
        .child(
            words(title, Type::Mono, t.text_secondary)
                .single_line()
                .truncate()
                .shrink()
                .min_w(0.0),
        );
    let content = door::inset(
        door::code_text(output, lang, t.text_secondary, t),
        Space::S12,
        Space::S8,
    );
    let body = kept_part(scroll_xy_pane(content, t), kept, "the output", t);
    call_card(call_card_header(left, copy, t), body, t)
}

/// Compact detail box used inside approval cards and fallback callers.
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
                let (bg, ink) = match sign {
                    DiffSign::Added => (t.success.alpha(0.11), t.success),
                    DiffSign::Removed => (t.error.alpha(0.11), t.error),
                    DiffSign::Hunk => (t.bg_elevated.alpha(0.45), t.text_tertiary),
                    DiffSign::Kept => (rune::Color::TRANSPARENT, t.text_secondary),
                };
                door::inset(
                    row()
                        .w_full()
                        .fill(bg)
                        .child(words(line, Type::Mono, ink).w_full().wrap()),
                    Space::S8,
                    Space::S2,
                )
            }));
        kept_part(lines, change_kept, "this change", t)
    });
    let printed = output.map(|(output, kept)| {
        let printed = door::inset(
            words(output, Type::Mono, t.text_secondary).w_full().wrap(),
            Space::S8,
            Space::S4,
        );
        kept_part(printed, kept, "the output", t)
    });
    let detail = door::gap(
        col().w_full().fill(t.bg_panel).border(1.0, t.border_subtle),
        Space::S4,
    )
    .children(lines)
    .children(printed);
    let box_el = door::rows(detail, Space::S4, Space::S4)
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

/// Quiet T3-Code-style work group header (`Worked for 5.9s ∨`) with subtle hairline below.
pub fn work_line(
    open: bool,
    lead: String,
    did: String,
    note: Option<(&str, rune::Color)>,
    t: &Tokens,
) -> El {
    let line = door::gap(row().w_full().items_center().min_w(0.0), Space::S8)
        .min_h(CALL_LINE)
        .child(words(lead, Type::Small, t.text_tertiary).single_line())
        .child(
            icon(&crate::icon::CHEVRON_DOWN, IconSize::Small, t.text_muted).rotate(if open {
                0.0
            } else {
                -std::f32::consts::FRAC_PI_2
            }),
        )
        .child(
            words(did, Type::Small, activity_ink(t))
                .single_line()
                .truncate()
                .shrink()
                .min_w(0.0),
        );
    let line = match note {
        Some((said, ink)) => line.child(words(said.to_owned(), Type::Small, ink).single_line()),
        None => line,
    };
    let rule = rune::el().w_full().h(1.0).fill(t.border_subtle);
    door::gap(col().w_full(), Space::S4).child(line).child(rule)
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
    chat_ground(inner, selected, t).w_full()
}

fn chat_ground(inner: El, selected: bool, t: &Tokens) -> El {
    let ground = if selected {
        t.bg_selected
    } else {
        rune::Color::TRANSPARENT
    };
    door::corner(
        door::inset(col().fill(ground).child(inner), Space::S8, Space::S4),
        Radius::Control,
    )
}

/// A card's row, whose card has the edges of the messages and of the composer. The ground of a
/// selected one shows around the card, `light` lies over its border, and `reaction` over
/// its corner.
pub fn chat_card_row(
    card: El,
    light: Option<El>,
    reaction: Option<El>,
    selected: bool,
    t: &Tokens,
) -> El {
    let card = col().w_full().child(card).children(light);
    let card = col().w_full().child(card).children(reaction);
    let ground = chat_ground(card, selected, t);
    col().w_full().child(door::hang(ground, Space::S8))
}

/// `light` spread over the whole of a card, keyed `key`.
pub fn chat_over_card(key: impl Into<String>, light: El) -> El {
    col()
        .key(key.into())
        .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
        .inert()
        .child(light)
}

/// The light over the border of a question's card, in the colour of a bot's question.
pub fn chat_card_light(key: impl Into<String>, t: &Tokens) -> El {
    door::corner(
        col()
            .key(key.into())
            .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
            .border(2.0, t.state_waiting)
            .inert(),
        Radius::Card,
    )
}

/// `body` with `copy`, the control that copies it: on a line of its own under `body`, or over
/// the end of its last line when a card of the message follows.
pub fn chat_answer(body: El, copy: El, card_follows: bool) -> El {
    let copy = chat_measure(row().w_full().justify_end().child(copy));
    let copy = match card_follows {
        true => col()
            .w_full()
            .justify_end()
            .child(copy)
            .pin(None, Some(0.0), Some(0.0), Some(0.0)),
        false => copy,
    };
    col().w_full().hover_group().child(body).child(copy)
}

pub fn chat_dock(key: impl Into<String>, parts: Vec<El>, t: &Tokens) -> El {
    let lane = door::gap(col().w_full().max_w(CHAT_MEASURE).shrink(), Space::S8).children(parts);
    door::inset(
        col()
            .key(key.into())
            .w_full()
            .shrink()
            .scroll(rune::ScrollSpec::stick_bottom())
            .items_center()
            .fill(t.bg_tile)
            .child(lane),
        Space::S16,
        Space::S12,
    )
}

pub enum WaitingAs {
    Steering,
    Queued,
    Sending,
    /// Nobody works on the chat, so the message stays until something goes on with it.
    Held,
}

/// Room for the longest sentence on two lines. In less, the steps go under it.
const FAILURE_SENTENCE_W: f32 = 200.0;

/// Why a chat stands still, above its composer: the sentence, what opens the raw error, and the
/// next steps on one line, with the error under them while it is open.
pub fn chat_failure_bar(
    key: impl Into<String>,
    sentence: String,
    note: Option<String>,
    (details, error): (Option<El>, Option<(String, String)>),
    steps: Vec<El>,
    close: Option<El>,
    t: &Tokens,
) -> El {
    let key = key.into();
    let sentence = words(sentence, Type::Name, ink_on_error_tint(t))
        .key(format!("{key}.says"))
        .wrap()
        .shrink()
        .min_w(0.0);
    let message = match note {
        None => sentence,
        Some(note) => door::gap(col().shrink().min_w(0.0), Space::S4)
            .child(sentence)
            .child(failure_note(&key, note, t)),
    };
    let said = door::gap(
        row()
            .items_center()
            .min_w(FAILURE_SENTENCE_W)
            .grow(1.0)
            .shrink(),
        Space::S8,
    )
    .child(icon(&crate::icon::FAILED, IconSize::Small, t.error))
    .child(message);
    let line = door::gaps(
        row()
            .grow(1.0)
            .shrink()
            .min_w(0.0)
            .flex_wrap()
            .items_center(),
        Space::S8,
        Space::S8,
    )
    .child(said)
    .child(
        door::gaps(
            row().flex_wrap().items_center().max_w_full(),
            Space::S8,
            Space::S8,
        )
        .children(details)
        .children(steps),
    );
    let bar = door::gap(
        door::inset(
            error_tinted(col().key(key).role("status").w_full(), t),
            Space::S12,
            Space::S8,
        ),
        Space::S8,
    )
    .child(
        door::gap(row().w_full().items_center(), Space::S8)
            .child(line)
            .children(close),
    )
    .children(error.map(|(key, error)| error_box(key, error, t)));
    door::corner(bar, Radius::Card)
}

/// Why a run failed, in the timeline: the heading, what the provider or attn said, and the next
/// steps.
pub fn chat_failure_card(
    key: impl Into<String>,
    heading: String,
    note: Option<String>,
    error: Option<(String, String)>,
    steps: Vec<El>,
    close: Option<El>,
    t: &Tokens,
) -> El {
    let key = key.into();
    let foot = (!steps.is_empty()).then(|| {
        door::gaps(
            row().w_full().flex_wrap().items_center(),
            Space::S8,
            Space::S8,
        )
        .children(steps)
    });
    let card = door::gap(
        door::inset(
            error_tinted(
                col()
                    .key(format!("{key}.card"))
                    .role("group")
                    .label(heading.clone())
                    .w_full()
                    .max_w(FAILURE_CARD_W)
                    .self_center(),
                t,
            ),
            Space::S16,
            Space::S16,
        ),
        Space::S12,
    )
    .child(
        door::gap(row().w_full().items_center(), Space::S8)
            .child(
                words(heading, Type::Heading, ink_on_error_tint(t))
                    .key(format!("{key}.title"))
                    .wrap()
                    .grow(1.0)
                    .shrink()
                    .min_w(0.0),
            )
            .children(close),
    )
    .children(note.map(|note| failure_note(&key, note, t)))
    .children(error.map(|(key, error)| error_box(key, error, t)))
    .children(foot);
    door::corner(card, Radius::Card)
}

fn failure_note(key: &str, note: String, t: &Tokens) -> El {
    words(note, Type::Body, ink_on_error_tint(t))
        .key(format!("{key}.note"))
        .wrap()
}

/// A picture or file in a line of words, as the composer draws it.
pub fn chat_chip(t: &Tokens) -> PillStyle {
    PillStyle::new().bg(t.bg_elevated).fg(t.text_primary)
}

/// [`chat_chip`] in a message the person sent, whose bubble has the composer chip's colour.
pub fn said_chip(t: &Tokens) -> PillStyle {
    chat_chip(t).bg(t.bg_panel)
}

/// A line of words with a chip over each range, and the picture before the chip's label.
#[derive(Clone, Default)]
pub struct Chipped {
    pub text: String,
    pub chips: Vec<(Range<usize>, Option<Pixels>)>,
}

impl From<String> for Chipped {
    fn from(text: String) -> Chipped {
        Chipped {
            text,
            chips: Vec::new(),
        }
    }
}

fn chipped_line(line: Chipped, ink: rune::Color, t: &Tokens) -> El {
    let chip = chat_chip(t);
    let drawn = words(line.text, Type::Small, ink);
    (line.chips.into_iter())
        .fold(drawn, |drawn, (at, picture)| match picture {
            Some(picture) => drawn.pill_with_image(at, chip, picture),
            None => drawn.pill(at, chip),
        })
        .single_line()
        .truncate()
        .min_w(0.0)
}

pub struct Waiting {
    pub key: String,
    pub said: Chipped,
    pub standing: WaitingAs,
    pub act: Option<El>,
}

pub fn chat_queue_tray(key: impl Into<String>, items: Vec<Waiting>, t: &Tokens) -> El {
    let rows = items.into_iter().map(|item| {
        let drawn = |mark| icon(mark, IconSize::Small, t.text_tertiary);
        let (mark, says) = match item.standing {
            WaitingAs::Steering => (drawn(&crate::icon::STEER), "Steering"),
            WaitingAs::Queued => (drawn(&crate::icon::QUEUE_ADD), "Queued"),
            WaitingAs::Sending => (drawn(&crate::icon::ARROW_UP), "Sending"),
            WaitingAs::Held => (
                glyph(crate::glyph::CLOCK, IconSize::Small, t.text_tertiary),
                "Waiting",
            ),
        };
        door::gap(row().w_full().items_center().min_w(0.0), Space::S8)
            .key(item.key)
            .child(mark)
            .child(words(says, Type::Tag, t.text_tertiary).single_line())
            .child(chipped_line(item.said, t.text_secondary, t).shrink())
            .children(item.act)
    });
    let tray = door::gap(col().w_full(), Space::S2)
        .children(rows)
        .max_h(QUEUE_TRAY_MAX_H)
        .scroll(rune::ScrollSpec {
            stick_bottom: false,
        })
        .scroll_bar_styled(crate::scroll_bar(t));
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
    snippet: Chipped,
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
    .child(chipped_line(snippet, ink, t).grow(1.0))
    .child(delete);
    door::corner(layers::pressable(line, ground, t), Radius::Control)
}

/// Filterable `/` slash command popup anchored above `anchor` (the unified composer card).
pub fn chat_command_drawer(
    key: impl Into<String>,
    anchor: impl Into<String>,
    rows: Vec<El>,
    t: &Tokens,
) -> El {
    let list = door::gap(col().w_full().shrink().min_h(0.0), Space::S2)
        .children(rows)
        .max_h(COMMAND_MENU_MAX_H)
        .scroll(rune::ScrollSpec {
            stick_bottom: false,
        })
        .scroll_bar_styled(crate::scroll_bar(t))
        .w_full()
        .shrink()
        .min_h(0.0);
    let card = door::inset(
        col()
            .key(key.into())
            .role("listbox")
            .label("Slash commands")
            .w_full()
            .min_h(0.0)
            .fill(t.bg_panel)
            .border(1.0, t.border)
            .child(list),
        Space::S6,
        Space::S6,
    )
    .instant_changes();
    door::raised(card, Radius::Card, t)
        .anchored_fit(anchor, rune::Side::Top, rune::Align::Start, Space::S8.pt())
        .anchored_flip(false)
        .transition(rune::Transition::scale_anchor(
            0.96,
            rune::Vec2::new(0.5, 1.0),
        ))
        .token_motion(crate::kit(t).motion.overlay)
}

pub fn chat_command_row(
    key: impl Into<String>,
    mark: &'static rune::Icon,
    name: String,
    hint: Option<String>,
    description: Option<String>,
    highlighted: bool,
    t: &Tokens,
) -> El {
    let ground = if highlighted {
        t.bg_selected
    } else {
        rune::Color::TRANSPARENT
    };
    let name_ink = if highlighted {
        t.text_primary
    } else {
        t.text_secondary
    };
    let mut line = door::gap(
        door::inset(
            row()
                .key(key.into())
                .role("option")
                .w_full()
                .items_center()
                .min_w(0.0)
                .fill(ground),
            Space::S8,
            Space::S6,
        ),
        Space::S8,
    )
    .child(icon(mark, IconSize::Small, t.text_tertiary))
    .child(words(format!("/{name}"), Type::Mono, name_ink).single_line());
    if let Some(hint) = hint.filter(|h| !h.is_empty()) {
        line = line.child(words(hint, Type::Mono, t.text_dimmed).single_line());
    }
    if let Some(desc) = description.filter(|d| !d.is_empty()) {
        line = line.child(
            words(desc, Type::Small, t.text_tertiary)
                .single_line()
                .truncate()
                .grow(1.0)
                .min_w(0.0),
        );
    }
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

/// The field a chat message is written in; `commands` are the parts of it that name a command the
/// chat has.
pub fn chat_field(
    edit: &rune::TextEdit,
    commands: Vec<std::ops::Range<usize>>,
    placeholder: impl Into<String>,
    t: &Tokens,
) -> El {
    crate::system::text_input(edit, Type::Body)
        .rich_style(door::composer_rich_style(t))
        .pill_style({
            let chip = chat_chip(t);
            move |_| chip
        })
        .w_full()
        .wrap_anywhere()
        .reveal_caret_on_focus(true)
        .color(t.text_primary)
        .placeholder(placeholder.into(), t.text_muted)
        .caret(t.text_primary, crate::kit(t).selection())
        .text_highlights(
            (commands.into_iter())
                .map(|name| TextHighlight::new(name, t.accent.alpha(0.16)).color(t.accent)),
        )
}

pub fn chat_writing_area(field: El) -> El {
    rune::auto_grow(field, 1, COMPOSER_LINES)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ActionTone {
    Primary,
    Muted,
    Danger,
}

/// Circular icon-only action button placed at the bottom-right inside the unified composer card.
pub fn chat_icon_action(
    key: impl Into<String>,
    glyph: &'static rune::Icon,
    label: &'static str,
    tone: ActionTone,
    t: &Tokens,
) -> El {
    let (bg, fg) = match tone {
        ActionTone::Primary => (t.primary, t.on_primary),
        ActionTone::Muted => (t.bg_elevated, t.text_dimmed),
        ActionTone::Danger => (t.error.alpha(0.18), t.error),
    };
    let circle = row()
        .size(CIRCLE_ACTION, CIRCLE_ACTION)
        .center()
        .fill(bg)
        .child(icon(glyph, IconSize::Small, fg));
    door::corner(layers::pressable(circle, bg, t), Radius::Round)
        .key(key.into())
        .role("button")
        .label(label)
        .focusable(true)
}

/// Disabled circular button shown in place of Stop while waiting for the agent to stop.
pub fn chat_stopping_action(key: impl Into<String>, still: bool, t: &Tokens) -> El {
    let ring = icon(&crate::icon::WORKING, IconSize::Small, t.text_dimmed);
    let ring = match still {
        true => ring,
        false => ring.looping(LoopSpec::rotation(RING_TURN).fps(RING_FPS)),
    };
    let circle = row()
        .size(CIRCLE_ACTION, CIRCLE_ACTION)
        .center()
        .fill(t.bg_elevated)
        .child(ring);
    door::corner(circle, Radius::Round)
        .key(key.into())
        .role("button")
        .label("Stopping")
        .disabled(true)
}

pub enum ComposerTop {
    Away(El),
    Offer(El),
}

pub fn chat_composer_offer(
    key: impl Into<String>,
    said: &'static str,
    taken: bool,
    act: El,
    t: &Tokens,
) -> El {
    let key = key.into();
    let said = door::gap(row().items_center().grow(1.0).min_w(0.0), Space::S8)
        .children(taken.then(|| icon(&crate::icon::CHECK, IconSize::Small, t.accent)))
        .child(
            words(said, Type::Body, t.text_secondary)
                .key(format!("{key}.said"))
                .single_line()
                .truncate()
                .min_w(0.0)
                .shrink(),
        );
    let end = match taken {
        true => Space::S4,
        false => Space::S12,
    };
    let edge = Radius::Panel.pt();
    let line = door::gap(row().w_full().h(OFFER_LINE).items_center(), Space::S12)
        .fill(t.bg_panel)
        .border_sides([1.0, 1.0, 0.0, 1.0], t.border)
        .key(key)
        .child(said)
        .child(act);
    door::round_corners(door::sides(line, Space::S12, end), [edge, edge, 0.0, 0.0])
}

/// Unified T3-Code-style composer card: rich multiline input on top, model trigger + context
/// meter + circular icon action buttons on the bottom toolbar inside the same rounded frame.
/// The pictures that go with the message sit above the input.
pub fn chat_composer_card(
    pictures: Option<El>,
    field: El,
    chips: Vec<El>,
    meters: Vec<El>,
    acts: Vec<El>,
    top: Option<ComposerTop>,
    t: &Tokens,
) -> El {
    let toolbar = door::gap(row().w_full().items_center().min_w(0.0), Space::S8)
        .children(chips)
        .child(el_fill())
        .children(meters.into_iter().enumerate().flat_map(|(at, meter)| {
            let dot = words("·", Type::Mono, t.text_tertiary)
                .single_line()
                .shrink_by(crate::system::FIRST_TO_SHRINK)
                .min_w(0.0)
                .truncate();
            [(at > 0).then_some(dot), Some(meter)].into_iter().flatten()
        }))
        .children(acts);
    let away = matches!(top, Some(ComposerTop::Away(_)));
    let edge = if away { t.focus } else { t.border };
    let inset = |part| door::sides(part, Space::S12, Space::S12);
    let written = door::gap(
        door::inset(col().w_full().shrink(), Space::S0, Space::S12),
        Space::S8,
    )
    .children(pictures.map(inset))
    .child(inset(field).scroll_bar_styled(crate::scroll_bar(t)))
    .child(inset(toolbar));
    let written = match top {
        Some(_) => written.border_sides([1.0, 0.0, 0.0, 0.0], t.border),
        None => written,
    };
    let card = col()
        .w_full()
        .shrink()
        .fill(t.bg_input)
        .border(1.0, edge)
        .children(top.map(|(ComposerTop::Away(top) | ComposerTop::Offer(top))| top))
        .child(written);
    let card = match away {
        true => card.box_shadow(rune::Shadow {
            spread: GLOW,
            color: t.focus.alpha(0.13),
            ..rune::Shadow::default()
        }),
        false => card,
    };
    door::corner(card, Radius::Panel)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::colors::{SCHEMES, contrast};

    #[test]
    fn an_error_reads_on_its_own_tint_in_every_scheme() {
        for scheme in SCHEMES.iter() {
            for (theme, t) in [("dark", &scheme.dark.ui), ("light", &scheme.light.ui)] {
                let tint = |ground| crate::colors::mix_srgb(ground, t.error, 0.08);
                for ground in [t.bg_tile, t.bg_panel] {
                    for ground in [tint(ground), tint(tint(ground))] {
                        let read = contrast(ink_on_error_tint(t), ground);
                        assert!(read >= READS, "{} {theme}: {read}", scheme.id);
                    }
                }
            }
        }
    }

    #[test]
    fn a_chats_activity_reads_in_every_scheme() {
        for scheme in SCHEMES.iter() {
            for t in [&scheme.dark.ui, &scheme.light.ui] {
                let read = contrast(activity_ink(t), t.bg_tile);
                assert!(read >= READS, "{}: {read}", scheme.id);
            }
        }
    }
}
