use rune::{Color, El, row};

use super::{DotShape, DotSize, IconSize, Radius, Said, Space, Type, door, words};
use crate::Tokens;

/// A number in a small frame: a desktop's, raised on the selected surface while it is the current
/// one, soft tonal while it holds tiles, and dashed while it holds nothing.
pub fn number_chip(number: i64, current: bool, empty: bool, t: &Tokens) -> El {
    match (current, empty) {
        (true, _) => chip_frame(words(number.to_string(), Type::Tag, t.text_primary))
            .fill(t.bg_selected)
            .border(1.0, t.border_hover),
        (false, true) => chip_frame(words(number.to_string(), Type::Tag, t.text_tertiary))
            .border(
                1.0,
                crate::colors::mix_srgb(t.border_hover, t.border_focus, 0.4),
            )
            .border_dash(2.0, 2.0),
        (false, false) => {
            let fill = crate::colors::mix_srgb(t.bg_panel, t.text_primary, 0.06);
            let ink = crate::colors::moved_until_it_reads(
                t.text_tertiary,
                t.text_primary,
                fill,
                crate::colors::READS,
            );
            chip_frame(words(number.to_string(), Type::Tag, ink)).fill(fill)
        }
    }
}

/// `face` in a chip's small frame, edged as a number chip at rest, such as a host or key mark.
pub fn chip_edge(face: El, t: &Tokens) -> El {
    chip_frame(face).border(1.0, t.border)
}

/// `face` in a soft borderless tonal chip frame matching inactive [`number_chip`]s, such as the
/// overflow desktop count (`+N`) or the rail's Automations chip at rest.
pub fn tonal_chip(face: El, t: &Tokens) -> El {
    let fill = crate::colors::mix_srgb(t.bg_panel, t.text_primary, 0.06);
    chip_frame(face).fill(fill)
}

fn chip_frame(face: El) -> El {
    let chip = row()
        .min_w(door::line_height(Type::Tag) + 2.0 * Space::S2.pt())
        .justify_center()
        .items_center()
        .child(face);
    door::corner(door::inset(chip, Space::S4, Space::S0), Radius::Tag)
}

/// How wide [`chip_button`] at `size` draws a [`number_chip`] or a [`chip_edge`] that says
/// `said`.
pub fn chip_width(said: &str, size: super::Size) -> f32 {
    let frame = (door::line_height(Type::Tag) + 2.0 * Space::S2.pt())
        .max(door::width(said, Type::Tag) + 2.0 * Space::S4.pt());
    size.height().max(frame + 2.0 * Space::S4.pt())
}

/// How many things wait, as a round count in `fill` with `ink`, such as the turns waiting on a
/// desktop hung off its chip's corner.
pub fn count_badge(count: usize, fill: Color, ink: Color) -> El {
    let badge = row()
        .min_w(door::line_height(Type::Tag))
        .justify_center()
        .items_center()
        .fill(fill)
        .child(words(count.to_string(), Type::Tag, ink));
    door::corner(door::inset(badge, Space::S4, Space::S0), Radius::Round)
}

/// How many things a card or a group holds, said as `said`: words in the brand on the brand
/// mixed into the panel, round, as the count beside a card's title or a repository's name.
pub fn count_chip(said: impl Into<Said>, t: &Tokens) -> El {
    let ground = crate::colors::mix_srgb(t.bg_panel, t.brand, super::tag::PILL_WASH);
    let ink =
        crate::colors::moved_until_it_reads(t.brand, t.text_primary, ground, crate::colors::READS);
    let chip = row()
        .min_w(door::line_height(Type::Small))
        .justify_center()
        .items_center()
        .fill(ground)
        .child(words(said, Type::Small, ink).single_line());
    door::corner(door::inset(chip, Space::S6, Space::S0), Radius::Round)
}

/// Keys drawn as keys: an outlined cap for each, in the order they are pressed together.
pub fn keycaps(keys: impl IntoIterator<Item = impl Into<String>>, t: &Tokens) -> El {
    door::gap(row().items_center(), Space::S2).children(keys.into_iter().map(|key| {
        let [ink, edge, face] = crate::keycap::hint_colors(t.text_secondary);
        let cap = row()
            .fill(face)
            .border(1.0, edge)
            .child(words(key.into(), Type::Mono, ink));
        door::corner(door::inset(cap, Space::S4, Space::S0), Radius::Tag)
    }))
}

/// How wide [`keycaps`] draws `keys`.
pub fn keycaps_width<'a>(keys: impl IntoIterator<Item = &'a str>) -> f32 {
    let caps: Vec<f32> = keys
        .into_iter()
        .map(|key| door::width(key, Type::Mono) + 2.0 * Space::S4.pt())
        .collect();
    caps.iter().sum::<f32>() + Space::S2.pt() * caps.len().saturating_sub(1) as f32
}

/// How wide [`keys_hint`] draws `keys` and `what`.
pub fn keys_hint_width<'a>(keys: impl IntoIterator<Item = &'a str>, what: &str) -> f32 {
    keycaps_width(keys) + Space::S6.pt() + door::width(what, Type::Small)
}

/// What the keys `keys` do, said after their caps, read as one name.
pub fn keys_hint(
    keys: impl IntoIterator<Item = impl Into<String>>,
    what: impl Into<Said>,
    t: &Tokens,
) -> El {
    let keys: Vec<String> = keys.into_iter().map(Into::into).collect();
    let what = what.into();
    let least = keycaps_width(keys.iter().map(String::as_str));
    door::gap(row().items_center(), Space::S6)
        .min_w(least)
        .label(format!("{} {}", keys.join(" "), what.text()))
        .child(keycaps(keys, t).a11y_hidden())
        .child(
            words(what, Type::Small, t.text_tertiary)
                .single_line()
                .truncate()
                .shrink()
                .a11y_hidden(),
        )
}

/// Which desktop a thing is on, as its slot number tucked against its mark on `ground`.
pub fn slot_badge(key: Option<String>, slot: impl Into<String>, ground: Color, t: &Tokens) -> El {
    let number = words(slot.into(), Type::Tag, t.text_dimmed);
    let number = match key {
        Some(key) => number.key(key),
        None => number,
    };
    let badge = row().fill(ground).child(number);
    door::corner(door::inset(badge, Space::S2, Space::S0), Radius::Tag)
}

/// `face`, such as a number chip, as a button keyed `key` and read as `label`: a square of
/// `size` at least, filled while it is `selected`. A chip in a list's rows is `Small`; one in
/// a bar of controls is as tall as they are.
pub fn chip_button(
    key: impl Into<String>,
    label: impl Into<String>,
    face: El,
    selected: bool,
    size: super::Size,
    t: &Tokens,
) -> El {
    let side = size.height();
    let rest = if selected { t.bg_elevated } else { t.bg_panel };
    let button = row()
        .key(key.into())
        .role("button")
        .focusable(true)
        .label(label.into())
        .min_w(side)
        .h(side)
        .justify_center()
        .items_center()
        .fill(rest)
        .child(face);
    let button = door::corner(door::inset(button, Space::S4, Space::S0), Radius::Control);
    super::focus::ring(super::layers::pressable(button, rest, t), t)
}

/// `face` as a capsule button washed in `tint` over the panel, such as the automations waiting
/// count chip.
pub fn pill_button(
    key: impl Into<String>,
    label: impl Into<String>,
    face: El,
    tint: Color,
    size: super::Size,
    t: &Tokens,
) -> El {
    let ground = crate::colors::mix_srgb(t.bg_panel, tint, super::tag::PILL_WASH);
    let button = row()
        .key(key.into())
        .role("button")
        .focusable(true)
        .label(label.into())
        .h(size.height())
        .justify_center()
        .items_center()
        .fill(ground)
        .child(face);
    let button = door::corner(door::inset(button, Space::S6, Space::S0), Radius::Round);
    super::focus::ring(super::layers::pressable(button, ground, t), t)
}

/// How a compact sidebar pill sits against the panel: active on screen, running off screen,
/// quiet tonal, dashed empty, or armed for confirmation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PillLook {
    Current,
    Elevated,
    Quiet,
    Dashed,
    Armed,
}

impl PillLook {
    pub fn ground(self, t: &Tokens) -> Color {
        match self {
            PillLook::Current => t.bg_selected,
            PillLook::Elevated => t.bg_elevated,
            PillLook::Quiet => crate::colors::mix_srgb(t.bg_panel, t.text_primary, 0.04),
            PillLook::Dashed => t.bg_panel,
            PillLook::Armed => {
                crate::colors::mix_srgb(t.bg_panel, t.warning, super::tag::PILL_WASH)
            }
        }
    }
}

/// A compact tonal capsule frame for wrapping sidebar strips such as crew members and empty
/// desktops. Callers set its role, focusability, children, and press behaviour.
pub fn pill_surface(
    key: impl Into<String>,
    label: impl Into<String>,
    look: PillLook,
    t: &Tokens,
) -> El {
    let ground = look.ground(t);
    let base = door::gap(
        row()
            .key(key.into())
            .label(label.into())
            .h(super::Size::Compact.height())
            .max_w_frac(1.0)
            .min_w(0.0)
            .items_center(),
        Space::S4,
    );
    let styled = match look {
        PillLook::Current => base.fill(t.bg_selected).border(1.0, t.border_hover),
        PillLook::Elevated => base.fill(t.bg_elevated).border(1.0, t.border),
        PillLook::Quiet => base.fill(ground),
        PillLook::Dashed => base.border(1.0, t.border).border_dash(2.0, 2.0),
        PillLook::Armed => base.fill(ground).border(1.0, t.warning),
    };
    let pill = door::corner(door::inset(styled, Space::S8, Space::S0), Radius::Round);
    super::focus::ring(super::layers::pressable(pill, ground, t), t)
}

/// What a [`face_pill`] wears.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PillWears {
    /// One of the looks a pill in a strip has.
    Look(PillLook),
    /// A colour washed over the panel, for something that waits.
    Tone(Color),
}

/// What a [`face_pill`] shows, in this order.
#[derive(Default)]
pub struct PillFace {
    pub dot: bool,
    pub icon: Option<crate::Glyph>,
    pub text: Option<String>,
}

impl PillFace {
    fn parts(self, ink: Color) -> impl Iterator<Item = El> {
        let dot = (self.dot).then(|| super::dot(ink, DotShape::Filled, DotSize::Small));
        let icon = (self.icon).map(|icon| super::glyph(icon, IconSize::Small, ink));
        let text = (self.text).map(|text| words(text, Type::Small, ink).single_line());
        dot.into_iter().chain(icon).chain(text)
    }
}

/// A pill that is a button read as `label`, such as a role's filter or the count of automations
/// that wait. In a look, its label says all of it, so its face is not read, and the current one
/// says it is selected.
pub fn face_pill(
    key: impl Into<String>,
    label: impl Into<String>,
    wears: PillWears,
    face: PillFace,
    t: &Tokens,
) -> El {
    match wears {
        PillWears::Look(look) => {
            let current = look == PillLook::Current;
            let ink = if current {
                t.text_primary
            } else {
                t.text_tertiary
            };
            pill_surface(key, label, look, t)
                .role("button")
                .focusable(true)
                .a11y_value(if current { "selected" } else { "" })
                .children(face.parts(ink).map(El::a11y_hidden))
        }
        PillWears::Tone(tint) => {
            let ground = crate::colors::mix_srgb(t.bg_panel, tint, super::tag::PILL_WASH);
            let ink = crate::colors::moved_until_it_reads(
                tint,
                t.text_primary,
                ground,
                crate::colors::READS,
            );
            let face = door::gap(row().items_center(), Space::S4)
                .min_w(0.0)
                .children(face.parts(ink));
            pill_button(key, label, face, tint, super::Size::Small, t)
        }
    }
}
