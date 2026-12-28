use rune::{El, row};

use crate::Tokens;
use crate::system::{
    DotShape, DotSize, IconButton, Radius, Size, Space, TextInput, Type, door, dot, focus, layers,
    words,
};

/// The widest a tab stands before its name gives way.
const TAB_MEASURE: f32 = 220.0;
/// The narrowest a tab or a link stands, so one named by an emoji or a letter is easy to press.
pub(super) const LEAST_MEASURE: f32 = 32.0;
/// How wide the field stands that a name is typed in.
const NAME_FIELD: f32 = 160.0;
/// The pin in a tab's corner, small enough to stand clear of a name one emoji wide.
const CORNER_PIN: f32 = 9.0;
/// As high as a tab with a control in it, so a tab keeps its height when its pin moves to the
/// corner.
const PINNED_HEIGHT: f32 = Size::Small.height() + 2.0 * Space::S4.pt();
/// How far a mark in a tab's corner stands from its edges.
const CORNER_INSET: f32 = 2.0;
/// How much of the brand tints the tab shown, and its edge.
const SHOWN: f32 = 0.12;
const SHOWN_EDGE: f32 = 0.38;

/// A strip of tabs across the top of a panel, one for each thing it can show, the shown one
/// tinted with the brand; a strip too narrow for them scrolls.
pub struct Tabs {
    key: String,
    label: String,
    tabs: Vec<El>,
}

/// One tab of a [`Tabs`] strip.
pub struct Tab {
    key: String,
    name: String,
    shown: bool,
    control: Option<IconButton>,
    corner_pin: bool,
    news: bool,
}

impl Tab {
    /// A tab keyed `key` named `name`.
    pub fn new(key: impl Into<String>, name: impl Into<String>) -> Tab {
        Tab {
            key: key.into(),
            name: name.into(),
            shown: false,
            control: None,
            corner_pin: false,
            news: false,
        }
    }

    pub fn shown(mut self, shown: bool) -> Self {
        self.shown = shown;
        self
    }

    /// A control before the name.
    pub fn control(mut self, control: Option<IconButton>) -> Self {
        self.control = control;
        self
    }

    /// A pin in the tab's corner, which takes no room from its name.
    pub fn corner_pin(mut self, pinned: bool) -> Self {
        self.corner_pin = pinned;
        self
    }

    /// A dot in the tab's other corner: something waits there that its name does not say.
    pub fn news(mut self, news: bool) -> Self {
        self.news = news;
        self
    }

    pub fn build(self, t: &Tokens) -> El {
        let (ink, fill, edge) = if self.shown {
            (
                t.text_primary,
                t.brand.alpha(SHOWN),
                t.brand.alpha(SHOWN_EDGE),
            )
        } else {
            (
                t.text_secondary,
                rune::Color::TRANSPARENT,
                rune::Color::TRANSPARENT,
            )
        };
        let said = words(self.name.clone(), Type::Control, ink)
            .single_line()
            .truncate()
            .shrink();
        let inset = Some(CORNER_INSET);
        let pin = self.corner_pin.then(|| {
            door::icon_at(&crate::icon::PIN, CORNER_PIN)
                .color(t.accent)
                .a11y_hidden()
                .pin(inset, inset, None, None)
        });
        let news = self
            .news
            .then(|| dot(t.accent, DotShape::Filled, DotSize::Small).pin(None, inset, inset, None));
        let tab = door::gap(row().center(), Space::S4)
            .children(self.control.map(|control| El::from(control.build(t))))
            .child(said)
            .children(pin)
            .children(news)
            .key(self.key)
            .role("tab")
            .label(self.name)
            .checked(self.shown)
            .w_fit()
            .min_w(LEAST_MEASURE)
            .max_w(TAB_MEASURE)
            .min_h(if self.corner_pin { PINNED_HEIGHT } else { 0.0 })
            .fill(fill)
            .border(1.0, edge)
            .hover(if self.shown {
                fill
            } else {
                layers::hover_layer(t.bg_elevated, t)
            });
        door::corner(door::inset(tab, Space::S8, Space::S4), Radius::Control)
    }
}

/// A field in the place of a tab or a link, as high as its words, that its name is typed in.
pub fn name_field(input: TextInput, t: &Tokens) -> El {
    let size = Size::Small;
    let field = door::line(input.plain(), Type::Control)
        .width(None)
        .height(size.height())
        .build(crate::system::kit(t));
    let frame = row()
        .w(NAME_FIELD)
        .items_center()
        .fill(t.bg_input)
        .border(1.0, t.border)
        .child(field);
    focus::ring_within(
        door::corner(door::inset(frame, Space::S4, Space::S0), Radius::Control),
        t,
    )
}

impl Tabs {
    pub fn new(key: impl Into<String>, label: impl Into<String>) -> Tabs {
        Tabs {
            key: key.into(),
            label: label.into(),
            tabs: Vec::new(),
        }
    }

    /// A [`Tab`] with what pressing it does, or the [`name_field`] in its place.
    pub fn push(mut self, tab: El) -> Self {
        self.tabs.push(tab);
        self
    }

    pub fn build(self, t: &Tokens) -> El {
        let strip = row()
            .key(self.key)
            .role("tablist")
            .label(self.label)
            .w_full()
            .items_center()
            .fill(t.bg_elevated)
            .border_sides([0.0, 0.0, 1.0, 0.0], t.border)
            .scroll_x()
            .children(self.tabs);
        door::gap(door::inset(strip, Space::S12, Space::S6), Space::S4)
    }
}
