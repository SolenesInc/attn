use rune::{Color, El, IntoPressHandler, col, el, row};

use super::{
    Control, Radius, Said, Size, Space, Type, disabled, door, focus, layers, width_of, words,
};
use crate::Tokens;

/// How far layout rounds a width, which is no reason to stack the options.
const ROUNDING: f32 = 0.5;

/// One choice among a few, all in view: the arrow keys move it. Where its options don't fit on
/// one line at their whole names, they stand one under another, each as wide as the control,
/// so no option's name gives way to another's.
pub struct Segmented {
    key: String,
    label: String,
    options: Vec<Segment>,
    disabled: bool,
    tab_stops: bool,
    needed: bool,
}

/// One option of a [`Segmented`].
pub struct Segment {
    key: String,
    name: Said,
    chosen: bool,
    disabled: bool,
    missing: bool,
    cut_middle: bool,
    help: Option<String>,
    shortcut: Option<String>,
    room: Option<Said>,
    leading: Option<rune::IconSource>,
    trailing: Option<El>,
    press: Option<Box<dyn FnOnce(El) -> El>>,
}

impl Segment {
    pub fn new(key: impl Into<String>, name: impl Into<Said>) -> Segment {
        Segment {
            key: key.into(),
            name: name.into(),
            chosen: false,
            disabled: false,
            missing: false,
            cut_middle: false,
            help: None,
            shortcut: None,
            room: None,
            leading: None,
            trailing: None,
            press: None,
        }
    }

    pub fn chosen(mut self, chosen: bool) -> Self {
        self.chosen = chosen;
        self
    }

    /// Shown but not chosen by a press: what it needs is missing.
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// Chosen by a press, but missing where it would be used: its name is struck through.
    pub fn missing(mut self, missing: bool) -> Self {
        self.missing = missing;
        self
    }

    /// The name, cut short, keeps its start and its end, so names that differ only at the end,
    /// such as two branches of one release, stay apart.
    pub fn cut_middle(mut self) -> Self {
        self.cut_middle = true;
        self
    }

    /// Why it is the way it is, as a tooltip and its accessible description.
    /// Lays the option out as wide as the widest of `names`, so a name that follows a selection
    /// elsewhere, such as the branch a highlighted row starts from, keeps the control in one
    /// form and one width while the selection moves.
    pub fn room_for<N: Into<Said>>(mut self, names: impl IntoIterator<Item = N>) -> Self {
        self.room = names.into_iter().map(Into::into).max_by(|a, b| {
            width_of(a.clone(), Type::Control).total_cmp(&width_of(b.clone(), Type::Control))
        });
        self
    }

    pub fn help(mut self, help: impl Into<String>) -> Self {
        self.help = Some(help.into());
        self
    }

    /// The keys that choose it, as the platform writes them, for assistive technology to read
    /// with its name; draw them in [`Self::trailing`] for the eye.
    pub fn shortcut(mut self, keys: impl Into<String>) -> Self {
        self.shortcut = Some(keys.into());
        self
    }

    /// A mark before the name, such as the harness it starts, in the name's ink.
    pub fn leading(mut self, mark: impl Into<rune::IconSource>) -> Self {
        self.leading = Some(mark.into());
        self
    }

    /// A mark after the name, such as a sign that it is still being checked.
    pub fn trailing(mut self, mark: El) -> Self {
        self.trailing = Some(mark);
        self
    }

    pub fn on_press<M>(mut self, press: impl IntoPressHandler<M>) -> Self {
        let press = press.into_tx_handler();
        self.press = Some(Box::new(move |e: El| e.on_press(press)));
        self
    }

    fn trailing_key(&self) -> String {
        format!("{}.trailing", self.key)
    }

    /// How wide the option stands with its name whole.
    fn whole_width(&self) -> f32 {
        let beside = Space::S4.pt();
        let name = self
            .room
            .as_ref()
            .map_or(0.0, |room| width_of(room.clone(), Type::Control));
        let name = name.max(width_of(self.name.clone(), Type::Control));
        let leading = self
            .leading
            .as_ref()
            .map_or(0.0, |_| super::IconSize::Regular.pt() + beside);
        let trailing = self.trailing.as_ref().map_or(0.0, |_| {
            let drawn = rune::memo::layout_with(&self.trailing_key(), |[_, _, w, _]| w);
            drawn.unwrap_or(0.0) + beside
        });
        2.0 * Size::Compact.inset().pt() + leading + name + trailing
    }

    fn build(self, (i, n): (usize, usize), track_disabled: bool, tab_stop: bool, t: &Tokens) -> El {
        let trailing_key = self.trailing_key();
        let (fill, ink) = if self.chosen {
            (t.bg_selected, t.text_primary)
        } else {
            (Color::TRANSPARENT, t.text_secondary)
        };
        let name = words(self.name.clone(), Type::Control, ink);
        let name = if self.missing {
            name.strike(0, self.name.text().len(), None)
        } else {
            name
        };
        let name = if self.cut_middle {
            name.truncate_middle()
        } else {
            name.truncate()
        };
        let leading = self.leading.map(|mark| {
            let drawn = mark.name().to_owned();
            super::icon(mark, super::IconSize::Regular, ink)
                .key(format!("{}.mark", self.key))
                .test_id(drawn)
                .a11y_hidden()
        });
        let option = row()
            .key(self.key)
            .role("radio")
            .label(self.name.text())
            .checked(self.chosen)
            .position_in_set(i + 1, n)
            .focusable(tab_stop)
            .focus_selected(self.chosen)
            .min_h(Size::Compact.height())
            .shrink()
            .min_w(0.0)
            .center()
            .fill(fill)
            .children(leading)
            .child(room_for(
                cut_name_help(name, &self.name, self.help.as_deref())
                    .shrink()
                    .min_w(0.0)
                    .a11y_hidden(),
                self.room,
            ))
            .children(
                self.trailing
                    .map(|mark| row().key(trailing_key).items_center().child(mark)),
            );
        let option = door::inset(option, Size::Compact.inset(), Space::S4);
        let option = door::gap(door::corner(option, Radius::Control), Space::S4);
        let option = focus::ring(option, t);
        let option = if self.chosen {
            option.border(1.0, t.border_hover)
        } else {
            option
        };
        let option = match self.help {
            Some(help) => option.help(help.clone()).description(help),
            None => option,
        };
        let option = match self.shortcut {
            Some(keys) => option.shortcut_hint(keys),
            None => option,
        };
        if self.disabled {
            return disabled::dim(option);
        }
        if track_disabled {
            return option.disabled(true);
        }
        let option = layers::pressable(option, if self.chosen { fill } else { t.bg_input }, t);
        match self.press {
            Some(press) => press(option),
            None => option,
        }
    }
}

/// `name` over an unseen line of `room`, which only gives it width.
fn room_for(name: El, room: Option<Said>) -> El {
    match room {
        Some(room) => col().shrink().min_w(0.0).items_center().child(name).child(
            words(room, Type::Control, Color::TRANSPARENT)
                .truncate()
                .shrink()
                .min_w(0.0)
                .h(0.0)
                .opacity(0.0)
                .a11y_hidden(),
        ),
        None => name,
    }
}

/// While the name is cut short, it says the whole name under the pointer, and then why the
/// option is the way it is, so the reason the option's own tooltip gives is never hidden.
fn cut_name_help(name: El, said: &Said, help: Option<&str>) -> El {
    let name = name.help_when_truncated(said.text());
    match help {
        Some(help) => name.help_row(help),
        None => name,
    }
}

impl Segmented {
    pub fn new(key: impl Into<String>, label: impl Into<String>) -> Segmented {
        Segmented {
            key: key.into(),
            label: label.into(),
            options: Vec::new(),
            disabled: false,
            tab_stops: true,
            needed: false,
        }
    }

    /// Nothing is chosen and something waits on a choice: the track wears the accent edge.
    pub fn needed(mut self, needed: bool) -> Self {
        self.needed = needed;
        self
    }

    /// The keys that choose live elsewhere, such as Alt and a letter beside each name, so no
    /// option takes a Tab stop.
    pub fn without_tab_stops(mut self) -> Self {
        self.tab_stops = false;
        self
    }

    /// The whole control can't be changed now: every option is drawn and read as unavailable.
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn option(mut self, option: Segment) -> Self {
        self.options.push(option);
        self
    }

    pub fn options(mut self, options: impl IntoIterator<Item = Segment>) -> Self {
        self.options.extend(options);
        self
    }

    pub fn build(self, t: &Tokens) -> Control {
        let n = self.options.len();
        let inset = Space::S2.pt();
        let whole = self.options.iter().map(Segment::whole_width).sum::<f32>()
            + inset * n.saturating_sub(1) as f32
            + 2.0 * inset;
        let room_key = format!("{}.room", self.key);
        let stacked =
            rune::memo::layout_with(&room_key, move |[_, _, given, _]| given < whole - ROUNDING)
                .unwrap_or(false);
        let track = if stacked {
            col().items_stretch()
        } else {
            row().items_center()
        };
        let track = track
            .instant_changes()
            .min_w(0.0)
            .key(self.key)
            .role("radiogroup")
            .label(self.label)
            .focus_group()
            .fill(t.bg_input)
            .border(
                if self.needed { 2.0 } else { 1.0 },
                if self.needed { t.accent } else { t.border },
            )
            .children(
                self.options
                    .into_iter()
                    .enumerate()
                    .map(|(i, option)| option.build((i, n), self.disabled, self.tab_stops, t)),
            );
        let track = door::inset(door::gap(track, Space::S2), Space::S2, Space::S2);
        let track = door::corner(track, Radius::Card);
        let track = if self.disabled {
            disabled::dim(track)
        } else {
            track
        };
        let room = col()
            .key(room_key)
            .shrink()
            .min_w(0.0)
            .max_w_frac(1.0)
            .child(el().w(whole).h(0.0).a11y_hidden())
            .child(track);
        Control::new(room, Size::Regular)
    }
}
