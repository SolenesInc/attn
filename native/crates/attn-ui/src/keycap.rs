use rune::{Color, El, KeyPlatform, Shadow, row, text};

use crate::Tokens;
use crate::system::{Radius, Space, Type, door, words};

/// The two keycaps. `Raised` is the shortcut sheet's and the palette's key: bold sans on a lifted
/// chip. `Outlined` is the `kbd` hint in drawers, footers and sentences: quiet monospace in a thin
/// frame; `Ledged` is that frame with a 2-point bottom edge, as the ledger, the analytics list and
/// the settings notes draw it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Look {
    Raised,
    Outlined,
    Ledged,
}

/// A raised keycap's height, so a row that carries one and a row that does not line up.
pub const RAISED_H: f32 = 19.0;

const RAISED_TYPE: Type = Type::Control;
const HINT_TYPE: Type = Type::Mono;

/// Keys drawn as keycaps, one cap per key, named as this platform writes the chord: `⇧⌘K` on
/// a Mac, `Ctrl+Shift+K` elsewhere.
pub struct Keys {
    caps: Vec<String>,
    look: Look,
    colors: Option<[Color; 3]>,
}

impl Keys {
    pub fn new<S: AsRef<str>>(look: Look, caps: &[S]) -> Keys {
        Keys {
            caps: caps.iter().map(|c| c.as_ref().to_owned()).collect(),
            look,
            colors: None,
        }
    }

    pub fn raised<S: AsRef<str>>(caps: &[S]) -> Keys {
        Keys::new(Look::Raised, caps)
    }

    pub fn outlined<S: AsRef<str>>(caps: &[S]) -> Keys {
        Keys::new(Look::Outlined, caps)
    }

    pub fn ledged<S: AsRef<str>>(caps: &[S]) -> Keys {
        Keys::new(Look::Ledged, caps)
    }

    /// An outlined hint's own ink, frame and fill, for a cap on a coloured surface such as a
    /// filled button.
    pub fn colors(mut self, ink: Color, edge: Color, fill: Color) -> Self {
        self.colors = Some([ink, edge, fill]);
        self
    }

    fn said(&self) -> String {
        self.caps.join(if crate::platform() == KeyPlatform::Mac {
            ""
        } else {
            "+"
        })
    }

    pub fn build(self, t: &Tokens) -> El {
        let label = self.said();
        let (look, colors) = (self.look, self.colors);
        door::gap(row(), Space::S2)
            .role("group")
            .label(label)
            .items_center()
            .children(
                self.caps
                    .into_iter()
                    .map(move |key| cap(key, look, colors, t)),
            )
    }
}

fn cap(key: String, look: Look, colors: Option<[Color; 3]>, t: &Tokens) -> El {
    let raised = look == Look::Raised;
    let [ink, edge, fill] = colors.unwrap_or(if raised {
        [t.text_primary, Color::TRANSPARENT, t.bg_button]
    } else {
        hint_colors(t.text_tertiary)
    });
    let face = door::font(text(key), if raised { RAISED_TYPE } else { HINT_TYPE }).color(ink);
    let cap = row().center().a11y_hidden().child(face);
    match look {
        Look::Raised => raised_cap(cap, fill),
        Look::Outlined | Look::Ledged => {
            let bottom = if look == Look::Ledged { 2.0 } else { 1.0 };
            door::corner(door::inset(cap, Space::S4, Space::S0), Radius::Tag)
                .fill(fill)
                .border_sides([1.0, 1.0, bottom, 1.0], edge)
                .border_layout()
        }
    }
}

/// An outlined cap in `ink`, its frame and its face washed from the ink, so it stands as a key on
/// whatever surface carries it: the panel, a hovered row or a picked one.
pub(crate) fn hint_colors(ink: Color) -> [Color; 3] {
    [ink, ink.alpha(0.4), ink.alpha(0.06)]
}

/// An outlined cap in `ink` on a filled surface, such as a Primary button's: washed stronger
/// than [`hint_colors`], whose frame and face vanish on the fill.
pub(crate) fn on_fill_colors(ink: Color) -> [Color; 3] {
    [ink, ink.alpha(0.45), ink.alpha(0.12)]
}

/// Groups of outlined keys in a row ending on its end, each whole or gone: a group that does not
/// fit after those before it leaves, the last first, down to none.
pub fn giving_way(groups: impl IntoIterator<Item = El>) -> El {
    let line = door::line_height(HINT_TYPE) + 2.0;
    let line_start = door::behind_start(rune::el().w(0.0).h(line), Space::S6.pt());
    door::clip(
        door::gap(row(), Space::S6)
            .flex_wrap()
            .justify_end()
            .h(line)
            .shrink()
            .min_w(0.0)
            .child(line_start)
            .children(groups),
    )
}

/// A chip lifted by a drop shadow, a faint ring and a top light, in literal black and white.
fn raised_cap(cap: El, fill: Color) -> El {
    door::corner(door::inset(cap, Space::S6, Space::S0), Radius::Tag)
        .min_w(18.0)
        .h(RAISED_H)
        .fill(fill)
        .box_shadow(Shadow {
            y: 1.0,
            blur: 2.0,
            color: Color::BLACK.alpha(0.35),
            ..Shadow::default()
        })
        .box_shadow(Shadow {
            spread: 1.0,
            color: Color::WHITE.alpha(0.07),
            ..Shadow::default()
        })
        .box_shadow(Shadow {
            y: 1.0,
            color: Color::WHITE.alpha(0.08),
            inset: true,
            ..Shadow::default()
        })
}

/// A raised key in the kit's colors, which `crate::kit` paints from the tokens: what rune-kit's
/// `Keybind`, and so the shortcut recorder, draws each key with.
pub(crate) fn kit_cap(k: &rune_kit::Kit) -> rune_kit::KeybindMetrics {
    rune_kit::KeybindMetrics {
        height: RAISED_H,
        padding_x: Space::S6.pt(),
        radius: Radius::Tag.pt(),
        label: door::style(RAISED_TYPE),
        fill: Some(k.c.bg_button_neutral),
        text_color: Some(k.c.text_base),
        ..rune_kit::KeybindMetrics::kit(k)
    }
}

/// Alternative shortcuts for one action, such as `⌘ ↑ / ⌘ ↓`: each a group of keycaps, a dim
/// slash before each one after the first. Where one line cannot hold them all, the groups wrap
/// onto lines of their own, each group whole, flush to the end.
pub fn alternatives(groups: Vec<Keys>, t: &Tokens) -> El {
    let label = groups.iter().map(Keys::said).collect::<Vec<_>>().join("/");
    let children = groups.into_iter().enumerate().map(|(i, group)| {
        let keys = group.build(t).a11y_hidden();
        if i == 0 {
            return keys;
        }
        door::gap(row().items_center(), Space::S6)
            .child(words("/", Type::Small, t.text_dimmed).a11y_hidden())
            .child(keys)
    });
    door::gap(row().flex_wrap().justify_end(), Space::S6)
        .role("group")
        .label(label)
        .items_center()
        .shrink()
        .min_w(0.0)
        .children(children)
}
