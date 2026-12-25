use std::rc::Rc;

use rune::{El, Tx};

use super::Inline;
use crate::Tokens;
use crate::system::{
    self, Button, DotShape, DotSize, IconSize, ListRow, Size, Type, dot, width_of, words,
};

type Pressed<S> = Rc<dyn Fn(&mut S, &mut Tx)>;

/// The pill in the title bar that says how many agents wait for the person, and which come first.
pub struct WaitingPill<'a> {
    pub key: String,
    pub waiting: usize,
    /// Those that wait on a machine attn can't reach.
    pub unreachable: usize,
    /// The first agents waiting, in order.
    pub names: &'a [String],
    /// How many wait past those named.
    pub more: usize,
    /// Whether the names show after the count. A screen reader reads them either way.
    pub trail: bool,
    /// Whether the count is in words, with a caret after it, or its number alone.
    pub words: bool,
}

impl WaitingPill<'_> {
    /// The key of all after the count in the pill keyed `key`: the names and the caret.
    pub fn trail_key(key: &str) -> String {
        format!("{key}.trail")
    }

    /// The key of the caret in the trail of the pill keyed `key`.
    pub fn caret_key(key: &str) -> String {
        format!("{key}.caret")
    }

    fn width_without_names(count: &str) -> f32 {
        width_of(count.to_owned(), Type::Control)
            + DotSize::Regular.side()
            + IconSize::Small.pt()
            + 3.0 * Inline::joined_gap()
            + 2.0 * Size::Compact.inset().pt()
    }

    pub fn build<S: 'static>(self, press: impl Fn(&mut S, &mut Tx) + 'static, t: &Tokens) -> El {
        let count = owed_words(self.waiting, self.unreachable).unwrap_or_else(|| NOTHING.into());
        let names = match self.more {
            0 => self.names.join(" › "),
            more => format!("{} +{more}", self.names.join(" › ")),
        };
        let said = match self.names {
            [] => count.clone(),
            _ => format!("{count} · {names}"),
        };
        let trail = (self.trail && !self.names.is_empty()).then(|| format!("· {names}"));
        let named = trail.is_some();
        let ink = if self.waiting > 0 {
            t.warning
        } else {
            t.text_dimmed
        };
        let after = Inline::joined()
            .key(Self::trail_key(&self.key))
            .shrink()
            .children(trail.map(|trail| {
                words(trail, Type::Small, t.text_secondary)
                    .single_line()
                    .truncate()
                    .shrink()
            }))
            .children(self.words.then(|| {
                system::glyph(crate::glyph::CARET_DOWN, IconSize::Small, t.text_dimmed)
                    .key(Self::caret_key(&self.key))
            }));
        let shown = match self.words {
            true => count,
            false => self.waiting.to_string(),
        };
        let least = Self::width_without_names(&shown).max(PILL_MIN_W);
        let pill = El::from(
            Button::new(shown)
                .size(Size::Compact)
                .leading(dot(ink, DotShape::Filled, DotSize::Regular))
                .whole()
                .trailing(after)
                .on_press(press)
                .build(t),
        )
        .key(self.key)
        .label(said)
        .a11y_value(self.waiting.to_string())
        .max_w(PILL_MAX_W);
        match named {
            true => pill.shrink().min_w(least),
            false => pill,
        }
    }
}

const NOTHING: &str = "Nothing owed";

/// How many agents wait and how many of them attn can't reach, in words; none when none wait.
pub fn owed_words(waiting: usize, unreachable: usize) -> Option<String> {
    let parts: Vec<String> = [(waiting, "waiting"), (unreachable, "unreachable")]
        .into_iter()
        .filter(|(n, _)| *n > 0)
        .map(|(n, said)| format!("{n} {said}"))
        .collect();
    (!parts.is_empty()).then(|| parts.join(" · "))
}

/// The pill's narrowest while it shows names, unless its count needs more, and its widest: the
/// names cut before the pill crowds the desktops. Its dot, its count and its caret stay whole.
const PILL_MIN_W: f32 = 124.0;
const PILL_MAX_W: f32 = 640.0;

/// The chip in the title bar that counts the automation runs on desktops.
pub struct RunsChip<'a> {
    pub key: String,
    /// How many automations the runs are of.
    pub automations: usize,
    pub runs: usize,
    /// The runs that need the person, those a newer run replaced included.
    pub needing: usize,
    /// Whether a press opens the oldest run that waits.
    pub opens_oldest: bool,
    /// The keys that open the oldest too.
    pub keys: Option<&'a str>,
}

impl RunsChip<'_> {
    /// The chip, or none while there is no run to count.
    pub fn build<S: 'static>(
        self,
        press: impl Fn(&mut S, &mut Tx) + 'static,
        t: &Tokens,
    ) -> Option<El> {
        let RunsChip { runs, needing, .. } = self;
        if runs == 0 && needing == 0 {
            return None;
        }
        let description = self.description();
        let press: Pressed<S> = Rc::new(press);
        let label = format!("{runs} runs");
        let bolt = crate::glyph::BOLT;
        let chip = if needing > 0 {
            let ground = crate::colors::mix_srgb(t.bg_panel, t.warning, 0.14);
            let ink = crate::colors::moved_until_it_reads(
                t.warning,
                t.text_primary,
                ground,
                crate::colors::READS,
            );
            let counted = match runs {
                0 => bolt.to_owned(),
                _ => format!("{bolt} {runs}"),
            };
            let face = Inline::joined()
                .child(words(counted, Type::Small, t.text_secondary).single_line())
                .child(words(needing.to_string(), Type::Tag, ink).single_line());
            system::pill_button(self.key, label, face, t.warning, Size::Compact, t)
                .on_press(move |s: &mut S, tx: &mut Tx| press(s, tx))
        } else {
            El::from(
                Button::new(format!("{bolt} {runs}"))
                    .size(Size::Compact)
                    .whole()
                    .on_press(move |s: &mut S, tx: &mut Tx| press(s, tx))
                    .build(t),
            )
            .key(self.key)
            .label(label)
        };
        Some(
            chip.a11y_value(format!("{runs} runs, {needing} need you"))
                .description(description),
        )
    }

    fn description(&self) -> String {
        let plural = |n: usize, noun: &str| format!("{n} {noun}{}", if n == 1 { "" } else { "s" });
        let mut says = vec![
            plural(self.automations, "automation"),
            plural(self.runs, "run"),
        ];
        if self.needing > 0 {
            says.push(format!("{} still need you", self.needing));
        }
        says.push("these stay out of the queue".into());
        if self.opens_oldest {
            says.push(match self.keys {
                Some(keys) => format!("click or {keys} to open the oldest waiting"),
                None => "click to open the oldest waiting".into(),
            });
        }
        says.join(" · ")
    }
}

/// The notice that critical notifications are unread, with the title of the newest.
pub struct CriticalNotice<'a> {
    pub key: String,
    pub count: usize,
    pub title: Option<&'a str>,
}

impl CriticalNotice<'_> {
    /// The notice across a list, whose press is the caller's, or none while nothing critical is
    /// unread.
    pub fn build(self, t: &Tokens) -> Option<El> {
        let count = self.count;
        if count == 0 {
            return None;
        }
        let title = (self.title.filter(|title| !title.is_empty()))
            .unwrap_or("Critical notification")
            .to_owned();
        let name = if count == 1 {
            format!("1 unread critical notification: {title}. Open notifications.")
        } else {
            format!("{count} unread critical notifications, newest: {title}. Open notifications.")
        };
        let badge = (count > 1).then(|| count.to_string());
        let mut row = ListRow::new(self.key, name)
            .lead(dot(t.error, DotShape::Filled, DotSize::Regular))
            .title(title)
            .tint(Some(t.error));
        if let Some(n) = &badge {
            row = row.aside(words(n.clone(), Type::Mono, t.error));
        }
        Some(row.build(t).a11y_value(badge.unwrap_or_default()))
    }

    /// The notice as it stands in the title bar.
    pub fn in_bar(self, t: &Tokens) -> Option<El> {
        let notice = self.build(t)?;
        Some(notice.shrink().min_w(NOTICE_MIN_W).max_w(NOTICE_MAX_W))
    }
}

/// The narrowest the critical notice stands in the bar: its mark and about ten characters of its
/// sentence; past that it leaves the bar rather than cut its sentence to nothing.
const NOTICE_MIN_W: f32 = 96.0;

/// The widest the critical notice stands in the bar; it shrinks with the waiting pill when the
/// bar is tight.
const NOTICE_MAX_W: f32 = 260.0;
