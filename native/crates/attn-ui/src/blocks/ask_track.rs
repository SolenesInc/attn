use std::f32::consts::FRAC_PI_4;

use rune::{Color, El, IntoPressHandler, el, row};

use crate::Tokens;
use crate::system::{
    Button, DotShape, DotSize, IconButton, IconSize, Look, Radius, Size, Space, Type, door, dot,
    drawn_icon_button, icon, icon_button, words,
};

/// The line between two things on the track, and the room it keeps when the track is tight.
const LINK: f32 = 12.0;
const LINK_HEIGHT: f32 = 1.0;
/// The side of a notice's square, which stands on a corner as wide as a regular dot.
const NOTICE: f32 = 6.0;

/// What a thing on an agent's track is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TrackMark {
    /// An open ask with a question.
    Question,
    /// An open ask that asks nothing.
    Notice,
    /// An ask that closed while the agent waited.
    Closed,
    /// The agent's terminal, and whether it waits for an approval.
    Terminal { approval: bool },
    /// The agent's chat, and whether it waits for an approval.
    Chat { approval: bool },
}

/// One thing on an agent's track, which a press shows in the tile.
pub struct TrackNode {
    key: String,
    label: String,
    mark: TrackMark,
    current: bool,
}

impl TrackNode {
    /// A thing keyed `key` and read as `label`.
    pub fn new(key: impl Into<String>, label: impl Into<String>, mark: TrackMark) -> TrackNode {
        TrackNode {
            key: key.into(),
            label: label.into(),
            mark,
            current: false,
        }
    }

    /// The tile shows this one now.
    pub fn current(mut self, current: bool) -> Self {
        self.current = current;
        self
    }

    pub fn build<M>(self, t: &Tokens, press: impl IntoPressHandler<M>) -> El {
        let current = self.current;
        let button = match self.mark {
            TrackMark::Question => {
                let shape = match current {
                    true => DotShape::Filled,
                    false => DotShape::Hollow,
                };
                let draw = move |_, ink| dot(ink, shape, DotSize::Regular);
                self.drawn(draw, t.accent)
            }
            TrackMark::Notice => self.drawn(move |_, ink| notice(ink, current), t.settle_ink),
            TrackMark::Closed => self.icon(&crate::icon::CHECK).ink(t.success),
            TrackMark::Terminal { approval } => {
                waits(self.icon(&crate::icon::TERMINAL), approval, t)
            }
            TrackMark::Chat { approval } => waits(self.icon(&crate::icon::MESSAGE), approval, t),
        };
        let node: El = button
            .size(Size::Small)
            .selected(current)
            .on_press(press)
            .build(t)
            .into();
        node.a11y_selected(current)
    }

    fn drawn(&self, draw: impl FnOnce(f32, Color) -> El + 'static, ink: Color) -> IconButton {
        drawn_icon_button(self.key.clone(), self.label.clone(), draw, IconSize::Small)
            .help(self.label.clone())
            .ink(ink)
    }

    fn icon(&self, glyph: &'static rune::Icon) -> IconButton {
        icon_button(self.key.clone(), self.label.clone(), glyph, IconSize::Small)
            .help(self.label.clone())
    }
}

fn waits(button: IconButton, approval: bool, t: &Tokens) -> IconButton {
    match approval {
        true => button.ink(t.state_approval).dot(Some(t.state_approval)),
        false => button,
    }
}

fn notice(ink: Color, current: bool) -> El {
    let square = el().size(NOTICE, NOTICE).rotate(FRAC_PI_4).a11y_hidden();
    match current {
        true => square.fill(ink),
        false => square.border(1.0, ink),
    }
}

/// What an agent wants from the person, in a row that ends with the agent itself. Tight, the
/// lines between its things go.
pub struct AskTrack;

impl AskTrack {
    pub fn view(key: impl Into<String>, nodes: Vec<El>, tight: bool, t: &Tokens) -> El {
        let mut track = door::gap(row().items_center(), Space::S0)
            .key(key.into())
            .role("group")
            .label("Asks")
            .h(Size::Small.height() + 2.0 * Space::S2.pt())
            .border(1.0, t.border_subtle);
        for (at, node) in nodes.into_iter().enumerate() {
            if at > 0 && !tight {
                track = track.child(el().w(LINK).h(LINK_HEIGHT).fill(t.border).a11y_hidden());
            }
            track = track.child(node);
        }
        door::corner(door::inset(track, Space::S2, Space::S0), Radius::Control)
    }

    /// How wide a track of `nodes` things stands, and how wide when it is tight.
    pub fn widths(nodes: usize) -> (f32, f32) {
        let tight = nodes as f32 * Size::Small.height() + 2.0 * Space::S2.pt();
        (tight + nodes.saturating_sub(1) as f32 * LINK, tight)
    }
}

/// The button in an agent's headline that settles its turn: its word and its keys, or a check
/// where the headline is short of room.
pub struct SettleButton;

impl SettleButton {
    const SAID: &'static str = "Settle";

    pub fn view<M>(
        key: impl Into<String>,
        keys: Option<&str>,
        mark_only: bool,
        t: &Tokens,
        press: impl IntoPressHandler<M>,
    ) -> El {
        let help = match keys {
            Some(keys) => format!("{} ({keys})", Self::SAID),
            None => Self::SAID.to_owned(),
        };
        if mark_only {
            return icon_button(key, Self::SAID, &crate::icon::CHECK, IconSize::Small)
                .size(Size::Small)
                .edged()
                .help(help)
                .on_press(press)
                .build(t)
                .into();
        }
        let button = Button::new(Self::SAID)
            .size(Size::Small)
            .look(Look::Plain)
            .leading(icon(&crate::icon::CHECK, IconSize::Small, t.text_secondary))
            .help(help);
        let button = match keys {
            Some(keys) => button.trailing(words(keys.to_owned(), Type::Mono, t.text_tertiary)),
            None => button,
        };
        El::from(button.on_press(press).build(t)).key(key.into())
    }

    /// How wide the button stands with its word, and as its mark alone.
    pub fn widths(keys: Option<&str>) -> (f32, f32) {
        let gap = Space::S4.pt();
        let keys = keys.map_or(0.0, |keys| gap + door::width(keys, Type::Mono));
        let word = Button::new(Self::SAID).natural_width(Size::Small);
        (
            IconSize::Small.pt() + gap + word + keys,
            Size::Small.height(),
        )
    }
}
