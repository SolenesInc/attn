use rune::{El, row};

use super::tabs::LEAST_MEASURE;
use crate::Tokens;
use crate::system::{IconButton, Radius, Size, Space, Type, door, layers, words};

/// The widest a link stands before its name gives way.
const LINK_MEASURE: f32 = 160.0;

/// A bar of links the person keeps at hand, such as a browser's favorites, each with a control
/// that shows under the pointer; a bar too narrow for them scrolls.
pub struct LinkBar {
    key: String,
    label: String,
    links: Vec<El>,
}

impl LinkBar {
    pub fn new(key: impl Into<String>, label: impl Into<String>) -> LinkBar {
        LinkBar {
            key: key.into(),
            label: label.into(),
            links: Vec::new(),
        }
    }

    /// A [`bar_link`] with what pressing it does, or the [`name_field`](super::name_field) in its
    /// place.
    pub fn push(mut self, link: El) -> Self {
        self.links.push(link);
        self
    }

    pub fn build(self, t: &Tokens) -> El {
        let bar = row()
            .key(self.key)
            .role("toolbar")
            .label(self.label)
            .w_full()
            .items_center()
            .fill(t.bg_elevated)
            .border_sides([0.0, 0.0, 1.0, 0.0], t.border)
            .scroll_x()
            .children(self.links);
        door::gap(door::inset(bar, Space::S12, Space::S4), Space::S2)
    }
}

/// A link of a [`LinkBar`] keyed `key` named `name`, with room for a `control` that shows under
/// the pointer.
pub fn bar_link(
    key: impl Into<String>,
    name: impl Into<String>,
    control: Option<IconButton>,
    t: &Tokens,
) -> El {
    let name = name.into();
    let said = words(name.clone(), Type::Control, t.text_secondary)
        .single_line()
        .truncate()
        .shrink();
    let control = control.map(|control| El::from(control.build(t)).group_opacity(0.0, 1.0));
    let link = door::gap(row().center(), Space::S2)
        .child(said)
        .children(control)
        .key(key.into())
        .role("link")
        .label(name)
        .w_fit()
        .min_w(LEAST_MEASURE)
        .min_h(Size::Small.height() + 2.0 * Space::S2.pt())
        .max_w(LINK_MEASURE)
        .hover_group()
        .hover(layers::hover_layer(t.bg_elevated, t));
    door::corner(door::inset(link, Space::S6, Space::S2), Radius::Control)
}
