use rune::{Color, El, Tx, row};
use rune_kit::{Kit, MenuItem, Placement};

use super::{Space, Type, door, words};
use crate::Tokens;

/// A menu beside the element that opened it, which is somewhere else in the view: that element
/// has the focus again once the menu closes.
pub struct Menu {
    key: String,
    menu: rune_kit::Menu,
    kit: &'static Kit,
    anchor: String,
    placement: Placement,
    centered_in: Option<[f32; 4]>,
    gutter: f32,
    rule: Color,
    note_ink: Color,
}

impl Menu {
    pub fn new(key: impl Into<String>, t: &Tokens) -> Menu {
        let key = key.into();
        let kit = crate::kit(t);
        Menu {
            menu: rune_kit::Menu::new(key.clone()),
            anchor: format!("{key}-trigger"),
            key,
            kit,
            placement: Placement::BottomStart,
            centered_in: None,
            gutter: Space::S4.pt(),
            rule: kit.c.border_weak,
            note_ink: t.text_secondary,
        }
    }

    /// The menu a row's own button opens, such as a sidebar row's actions: near its row, its
    /// rows a compact control high.
    pub fn of_row(key: impl Into<String>, t: &Tokens) -> Menu {
        let plain = Menu::new(key, t);
        Menu {
            menu: plain
                .menu
                .standard()
                .surface_fill(t.bg_panel)
                .border_color(t.border),
            kit: crate::row_menu_kit(t),
            ..plain
        }
    }

    /// The key of the element the menu opens beside.
    pub fn anchor(mut self, key: impl Into<String>) -> Self {
        self.anchor = key.into();
        self
    }

    /// Over the middle of the window's `[x, y, width, height]`, beside no element.
    pub fn centered_in(mut self, area: [f32; 4]) -> Self {
        self.centered_in = Some(area);
        self
    }

    pub fn placement(mut self, placement: Placement) -> Self {
        self.placement = placement;
        self
    }

    pub fn min_width(mut self, points: f32) -> Self {
        self.menu = self.menu.min_width(points);
        self
    }

    pub fn label(mut self, label: impl Into<String>) -> Self {
        self.menu = self.menu.label(label);
        self
    }

    pub fn open(mut self, open: bool) -> Self {
        self.menu = self.menu.open(open);
        self
    }

    pub fn on_close<S: 'static>(self, f: impl Fn(&mut S) + 'static) -> Self {
        self.on_close_tx(move |state: &mut S, _: &mut Tx| f(state))
    }

    pub fn on_close_tx<S: 'static>(mut self, f: impl Fn(&mut S, &mut Tx) + 'static) -> Self {
        self.menu = self.menu.on_close_tx(f);
        self
    }

    pub fn item(mut self, item: MenuItem) -> Self {
        self.menu = self.menu.item(item);
        self
    }

    pub fn group_label(mut self, label: impl Into<String>) -> Self {
        self.menu = self.menu.group_label(label);
        self
    }

    pub fn separator(mut self) -> Self {
        let line = rune::el().h(1.0).fill(self.rule).role("separator");
        self.menu = self.menu.custom(door::menu_rule(line));
        self
    }

    /// Words under the rows that no key reaches, such as the keys the menu takes.
    pub fn note(mut self, said: impl Into<String>) -> Self {
        let said = words(said.into(), Type::Small, self.note_ink);
        self.menu = self
            .menu
            .custom(door::menu_note(row().child(said), self.rule));
        self
    }

    /// Pushes the menu's layers. Closing it gives focus back to what had it before it opened.
    pub fn build(self, layer: &mut Vec<El>) {
        let surface_key = format!("{}-menu", self.key);
        let gone_once_closed = surface_key.clone();
        let from = layer.len();
        self.menu
            .focus_return(gone_once_closed)
            .build_overlay(self.kit, layer);
        let surface = layer[from..]
            .iter()
            .position(|e| e.key_ref() == Some(&surface_key));
        if let Some(at) = surface.map(|at| from + at) {
            let surface = std::mem::replace(&mut layer[at], rune::el());
            layer[at] = match self.centered_in {
                Some([x, y, w, h]) => row()
                    .absolute(x, y)
                    .size(w, h)
                    .justify_center()
                    .items_center()
                    .child(surface),
                None => rune_kit::popover::anchored(
                    self.kit,
                    surface,
                    &self.anchor,
                    self.placement,
                    self.gutter,
                ),
            };
        }
    }
}
