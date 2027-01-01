use rune::{Color, El, Tx, col, el, row};

use super::{
    Control, IconSize, Radius, Reading, Said, Size, Space, Type, disabled, door, focus, glyph,
    layers, read_as, words,
};
use crate::Tokens;

const DOT: f32 = 14.0;

struct Marks {
    draw: Box<dyn FnOnce(El) -> El>,
    links: bool,
}

impl Marks {
    fn drawn(marks: Option<Marks>, words: El) -> El {
        match marks {
            Some(Marks { draw, links: true }) => draw(words),
            Some(Marks { draw, links: false }) => draw(words.a11y_hidden()),
            None => words.a11y_hidden(),
        }
    }
}

/// What a choice says of itself to assistive technology. It stands on the whole choice, or, once
/// the choice takes no press, on a part beside its words, whose links keep acting.
struct Spoken {
    key: String,
    role: &'static str,
    name: String,
    described: Option<String>,
    checked: bool,
    at: (usize, usize),
}

impl Spoken {
    fn on(self, e: El) -> El {
        let (i, n) = self.at;
        let e = e
            .key(self.key)
            .role(self.role)
            .label(self.name)
            .checked(self.checked)
            .position_in_set(i + 1, n);
        match self.described {
            Some(described) => e.description(described),
            None => e,
        }
    }
}

const INSET: Space = Space::S12;

/// The narrowest a choice's name gets beside its mark before it takes a line of its own under
/// it: the longest word of a colour scheme's name, "Catppuccin", measures 72.5 in `Name`.
const NAME_FLOOR: f32 = 80.0;

/// One option of a list of choices: a row with its mark, its name and a note under it.
pub struct Choice {
    key: String,
    name: Said,
    note: Option<Said>,
    name_marks: Option<Marks>,
    note_marks: Option<Marks>,
    leading: Option<El>,
    tag: Option<El>,
    trailing: Option<El>,
    many: bool,
    chosen: bool,
    disabled: bool,
    selectable: bool,
    reads: bool,
    size: Size,
}

impl Choice {
    pub fn new(key: impl Into<String>, name: impl Into<Said>) -> Choice {
        Choice {
            key: key.into(),
            name: name.into(),
            note: None,
            name_marks: None,
            note_marks: None,
            leading: None,
            tag: None,
            trailing: None,
            many: false,
            chosen: false,
            disabled: false,
            selectable: false,
            reads: false,
            size: Size::Regular,
        }
    }

    pub fn note(mut self, note: impl Into<Said>) -> Self {
        self.note = Some(note.into());
        self
    }

    /// Draws on the words its name shows what marks them, such as bold words or links. Words
    /// with `links` read to assistive tools on their own, so the links can be reached.
    pub fn name_marks(mut self, marks: impl FnOnce(El) -> El + 'static, links: bool) -> Self {
        self.name_marks = Some(Marks {
            draw: Box::new(marks),
            links,
        });
        self
    }

    /// Draws on the words its note shows what marks them, as [`Choice::name_marks`] does.
    pub fn note_marks(mut self, marks: impl FnOnce(El) -> El + 'static, links: bool) -> Self {
        self.note_marks = Some(Marks {
            draw: Box::new(marks),
            links,
        });
        self
    }

    /// What marks it before its name, such as a swatch.
    pub fn leading(mut self, mark: El) -> Self {
        self.leading = Some(mark);
        self
    }

    /// A tag after its name, such as the one it is recommended to choose.
    pub fn tag(mut self, tag: impl Into<El>) -> Self {
        self.tag = Some(tag.into());
        self
    }

    /// What ends its row, such as the key that picks it.
    pub fn trailing(mut self, end: El) -> Self {
        self.trailing = Some(end);
        self
    }

    /// Any number of its list may be chosen, not only one: a box that takes a check, read as a
    /// checkbox, in place of a dot.
    pub fn many(mut self, many: bool) -> Self {
        self.many = many;
        self
    }

    /// A choice read as part of a document, such as an ask's: its name and note at the sizes
    /// the document's own words read at.
    pub fn reads(mut self) -> Self {
        self.reads = true;
        self
    }

    /// A choice a compact control high, for a list in a small surface such as a popover.
    pub fn compact(mut self) -> Self {
        self.size = Size::Compact;
        self
    }

    pub fn chosen(mut self, chosen: bool) -> Self {
        self.chosen = chosen;
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// Its name and note select and copy as text, a press off a drag still choosing it. Once it is
    /// unavailable they stay selectable, and their links still act.
    pub fn selectable(mut self, selectable: bool) -> Self {
        self.selectable = selectable;
        self
    }

    /// Its row, the `i`th of `n`, chosen with `press`.
    pub fn build<S: 'static>(
        self,
        (i, n): (usize, usize),
        t: &Tokens,
        press: impl Fn(&mut S, &mut Tx) + 'static,
    ) -> Control {
        let marked = self.chosen && !self.disabled;
        let ink = if self.chosen {
            t.text_primary
        } else {
            t.text_secondary
        };
        let fill = if self.chosen {
            t.bg_elevated
        } else {
            t.bg_panel
        };
        let mark_ink = match (marked, self.chosen) {
            (true, _) => t.primary,
            (false, _) => t.text_tertiary,
        };
        let dot = if self.many {
            let square = door::corner(el().size(DOT, DOT).center(), Radius::Tag);
            if self.chosen {
                square
                    .fill(mark_ink)
                    .child(glyph(crate::glyph::CHECK, IconSize::Small, t.bg_app))
            } else {
                square.border(1.0, mark_ink)
            }
        } else {
            door::corner(el().size(DOT, DOT), Radius::Round)
                .border(if self.chosen { 4.0 } else { 1.0 }, mark_ink)
        }
        .key(format!("{}.mark", self.key));
        let name = words(self.name.clone(), Type::Name, ink);
        let name = if self.reads {
            read_as(name, Reading::Subheading)
        } else {
            name
        };
        let name = Marks::drawn(
            self.name_marks,
            name.key(format!("{}.name", self.key))
                .selectable(self.selectable)
                .wrap(),
        );
        let name = match self.tag {
            Some(tag) => door::gaps(row().flex_wrap().items_center(), Space::S2, Space::S8)
                .child(name.shrink())
                .child(tag),
            None => name,
        };
        let described = self.note.clone();
        let note_marks = self.note_marks;
        let named = door::gap(col().grow(1.0).flex_basis(NAME_FLOOR).min_w(0.0), Space::S2)
            .child(name)
            .children(self.note.map(|note| {
                let note = words(note, Type::Small, t.text_tertiary);
                let note = if self.reads {
                    read_as(note, Reading::Minor)
                } else {
                    note
                };
                Marks::drawn(note_marks, note.selectable(self.selectable).wrap())
            }));
        let said = door::gaps(
            row().grow(1.0).flex_wrap().items_center(),
            Space::S8,
            Space::S12,
        )
        .children(self.leading)
        .child(named);
        let control = Spoken {
            key: self.key,
            role: if self.many { "checkbox" } else { "radio" },
            name: self.name.text(),
            described: described.map(|note| note.text()),
            checked: self.chosen,
            at: (i, n),
        };
        let read_only = self.disabled && self.selectable;
        let whole = row().key(format!("{}.row", control.key));
        let (dot, row) = match read_only {
            true => (disabled::unavailable(control.on(dot)), whole),
            false => {
                let chosen = control.checked;
                let row = control.on(whole).focusable(true).focus_selected(chosen);
                (dot.a11y_hidden(), row)
            }
        };
        let row = row
            .w_full()
            .min_h(self.size.height())
            .items_center()
            .fill(if self.chosen {
                fill
            } else {
                Color::TRANSPARENT
            })
            .child(dot)
            .child(said)
            .children(self.trailing);
        let rows = match self.size {
            Size::Regular => Space::S8,
            Size::Compact | Size::Small => Space::S4,
        };
        let row = door::inset(door::gap(row, Space::S12), INSET, rows);
        let row = door::corner(row, Radius::Card);
        if read_only {
            return Control::new(row.layer_opacity(disabled::STRENGTH), self.size);
        }
        if self.disabled {
            return Control::new(disabled::dim(row), self.size);
        }
        let row = layers::pressable(row, fill, t).on_press(press);
        Control::new(focus::ring_on_edge(row, t), self.size)
    }
}

/// One option of a short question as a capsule beside its others, in the group [`pills`] draws,
/// where a press answers.
pub struct ChoicePill {
    key: String,
    name: Said,
    note: Option<Said>,
    name_marks: Option<Marks>,
    note_marks: Option<Marks>,
    wide: bool,
    aside: Option<Said>,
    chosen: bool,
    disabled: bool,
}

impl ChoicePill {
    pub fn new(key: impl Into<String>, name: impl Into<Said>) -> ChoicePill {
        ChoicePill {
            key: key.into(),
            name: name.into(),
            note: None,
            name_marks: None,
            note_marks: None,
            wide: false,
            aside: None,
            chosen: false,
            disabled: false,
        }
    }

    /// Draws on the words its name shows what marks them, as [`Choice::name_marks`] does.
    pub fn name_marks(mut self, marks: impl FnOnce(El) -> El + 'static, links: bool) -> Self {
        self.name_marks = Some(Marks {
            draw: Box::new(marks),
            links,
        });
        self
    }

    /// As wide as its group, for a question of which any choice has a note, with words that a
    /// person can select.
    pub fn wide(mut self, wide: bool) -> Self {
        self.wide = wide;
        self
    }

    /// Words under its name, in one that is [`ChoicePill::wide`].
    pub fn note(mut self, note: impl Into<Said>) -> Self {
        self.note = Some(note.into());
        self
    }

    /// Draws on the words its note shows what marks them, as [`Choice::note_marks`] does.
    pub fn note_marks(mut self, marks: impl FnOnce(El) -> El + 'static, links: bool) -> Self {
        self.note_marks = Some(Marks {
            draw: Box::new(marks),
            links,
        });
        self
    }

    /// Words after its name, such as that it is the one recommended.
    pub fn aside(mut self, aside: Option<impl Into<Said>>) -> Self {
        self.aside = aside.map(Into::into);
        self
    }

    pub fn chosen(mut self, chosen: bool) -> Self {
        self.chosen = chosen;
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// Its capsule, the `i`th of `n`, which answers with `press`.
    pub fn build<S: 'static>(
        self,
        (i, n): (usize, usize),
        t: &Tokens,
        press: impl Fn(&mut S, &mut Tx) + 'static,
    ) -> El {
        let (ink, edge) = match self.chosen {
            true => (t.accent, t.accent),
            false => (t.text_primary, t.border),
        };
        let kind = if self.wide { Type::Name } else { Type::Body };
        let name = Marks::drawn(
            self.name_marks,
            words(self.name.clone(), kind, ink)
                .key(format!("{}.name", self.key))
                .selectable(self.wide)
                .wrap()
                .shrink()
                .min_w(0.0),
        );
        let described: Vec<String> = (self.aside.iter())
            .chain(self.note.iter())
            .map(Said::text)
            .collect();
        let described = (!described.is_empty()).then(|| described.join(". "));
        let named = door::gap(row().items_center().max_w_frac(1.0).min_w(0.0), Space::S8)
            .child(name)
            .children(
                self.aside
                    .map(|aside| words(aside, Type::Small, t.accent).a11y_hidden()),
            );
        let said = match self.note {
            Some(note) => door::gap(col().grow(1.0).min_w(0.0), Space::S2)
                .child(named)
                .child(Marks::drawn(
                    self.note_marks,
                    words(note, Type::Small, t.text_secondary)
                        .selectable(true)
                        .wrap(),
                )),
            None => named,
        };
        let control = Spoken {
            key: self.key,
            role: "radio",
            name: self.name.text(),
            described,
            checked: self.chosen,
            at: (i, n),
        };
        let pill = row()
            .key(format!("{}.row", control.key))
            .min_h(Size::Regular.height())
            .max_w_frac(1.0)
            .min_w(0.0)
            .items_center()
            .border(1.0, edge);
        let pill = match self.disabled {
            true => pill.child(disabled::unavailable(control.on(el()))),
            false => control.on(pill).focusable(true),
        }
        .child(said);
        let pill = match self.wide {
            true => door::corner(door::inset(pill.w_full(), INSET, Space::S8), Radius::Card),
            false => door::corner(door::inset(pill, INSET, Space::S4), Radius::Round),
        };
        if self.disabled {
            return pill;
        }
        focus::ring(layers::pressable(pill, t.bg_panel, t).on_press(press), t)
    }
}

/// The group that holds a question's [`ChoicePill`]s, each its own stop of Tab, side by side
/// and wrapping where they run out of room.
pub fn pills(key: impl Into<String>, label: &str) -> El {
    let group = row()
        .key(key.into())
        .role("radiogroup")
        .label(label.to_owned())
        .w_full()
        .flex_wrap()
        .items_center();
    door::gaps(group, Space::S8, Space::S8)
}

/// The group that holds a list of choices any number of which may be on: each is a stop of Tab
/// of its own.
pub fn checks(key: impl Into<String>, label: &str) -> El {
    let group = col()
        .key(key.into())
        .role("group")
        .label(label.to_owned())
        .w_full();
    door::gap(group, Space::S4)
}

/// The group that holds a list of choices each of which is its own stop of Tab, as a form's
/// answers are, where Tab reaches every answer of a question in turn.
pub fn answers(key: impl Into<String>, label: &str) -> El {
    let group = col()
        .key(key.into())
        .role("radiogroup")
        .label(label.to_owned())
        .w_full();
    door::gap(group, Space::S4)
}

/// The group that holds a list of choices: the arrows move the choice.
pub fn choices(key: impl Into<String>, label: &str) -> El {
    let group = col()
        .key(key.into())
        .role("radiogroup")
        .label(label.to_owned())
        .focus_group()
        .w_full();
    door::gap(group, Space::S4)
}

/// `key`, the key after a field under a list of choices, such as an "Other…" answer's, set in to
/// end where the choices' own keys end.
pub fn key_under_choices(key: El) -> El {
    row().child(door::room_after(key, INSET.pt()))
}
