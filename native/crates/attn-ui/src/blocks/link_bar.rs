use rune::{El, Tx, row};

use crate::Tokens;
use crate::system::{IconButton, Radius, Space, Type, door, layers, words};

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

    /// A link keyed `key` named `name` that `press` opens, and `aside` opens on a middle press.
    pub fn link<S: 'static>(
        mut self,
        key: impl Into<String>,
        name: impl Into<String>,
        control: IconButton,
        t: &Tokens,
        press: impl Fn(&mut S, &mut Tx) + 'static,
        aside: impl Fn(&mut S, &mut Tx) + 'static,
    ) -> Self {
        let name = name.into();
        let said = words(name.clone(), Type::Control, t.text_secondary)
            .single_line()
            .truncate()
            .shrink();
        let link = door::gap(row().items_center(), Space::S2)
            .child(said)
            .child(El::from(control.build(t)).group_opacity(0.0, 1.0))
            .key(key.into())
            .role("link")
            .label(name)
            .w_fit()
            .max_w(LINK_MEASURE)
            .hover_group()
            .hover(layers::hover_layer(t.bg_elevated, t))
            .on_press_tx(press)
            .on_middle_press(aside);
        self.links.push(door::corner(
            door::inset(link, Space::S6, Space::S2),
            Radius::Control,
        ));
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
