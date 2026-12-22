use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use attn_ui::Tokens;
use attn_ui::colors::{ColorScheme, scheme_for};
use rune::Color;

/// The colour scheme the scripts of a window draw in, as its host last gave it: attn's own until
/// it gives one.
pub(crate) struct Inks {
    scheme: RefCell<Rc<ColorScheme>>,
    given: Cell<u64>,
    packed: RefCell<[HashMap<String, u32>; 2]>,
    fallback: rune_luau::Palette,
}

impl Default for Inks {
    fn default() -> Inks {
        Inks {
            scheme: RefCell::new(Rc::new(scheme_for(None).clone())),
            given: Cell::new(0),
            packed: RefCell::default(),
            fallback: rune_luau::default_palette(),
        }
    }
}

impl Inks {
    pub(crate) fn give(&self, scheme: &Rc<ColorScheme>) {
        if Rc::ptr_eq(&self.scheme.borrow(), scheme) {
            return;
        }
        *self.scheme.borrow_mut() = scheme.clone();
        self.given.set(self.given.get() + 1);
        *self.packed.borrow_mut() = Default::default();
    }

    /// A count that moves whenever the host gives another scheme.
    pub(crate) fn given(&self) -> u64 {
        self.given.get()
    }

    pub(crate) fn tokens(&self, dark: bool) -> Tokens {
        self.scheme.borrow().colors(dark).ui
    }

    /// The colour `name` as a canvas packs it with `pack`, kept until the scheme changes.
    pub(crate) fn packed(
        &self,
        name: &str,
        dark: bool,
        pack: impl Fn(Color) -> u32,
    ) -> Option<u32> {
        let at = usize::from(dark);
        if let Some(c) = self.packed.borrow()[at].get(name) {
            return Some(*c);
        }
        let c = pack(self.named(name, dark)?);
        self.packed.borrow_mut()[at].insert(name.to_owned(), c);
        Some(c)
    }

    /// The colour a script names, by what it means in attn.
    pub(crate) fn named(&self, name: &str, dark: bool) -> Option<Color> {
        let t = self.tokens(dark);
        Some(match name {
            "bg" => t.bg_app,
            "panel" => t.bg_panel,
            "tile" => t.bg_tile,
            "elevated" => t.bg_elevated,
            "selected" => t.bg_selected,
            "input" => t.bg_input,
            "button" => t.bg_button,
            "border" | "separator" => t.border,
            "border-hover" => t.border_hover,
            "border-subtle" => t.border_subtle,
            "focus" => t.focus,
            "text" => t.text_primary,
            "text-2" => t.text_secondary,
            "text-3" => t.text_tertiary,
            "muted" => t.text_muted,
            "dimmed" => t.text_dimmed,
            "accent" => t.accent,
            "brand" => t.brand,
            "primary" => t.primary,
            "on-primary" => t.on_primary,
            "success" => t.success,
            "warning" => t.warning,
            "error" => t.error,
            "working" => t.state_working,
            "waiting" => t.state_waiting,
            "idle" => t.state_idle,
            "approval" => t.state_approval,
            "scheduled" => t.state_scheduled,
            "unknown" => t.state_unknown,
            _ => return (self.fallback)(name, dark),
        })
    }

    pub(crate) fn palette(self: &Rc<Self>) -> rune_luau::Palette {
        let inks = self.clone();
        Rc::new(move |name, dark| inks.named(name, dark))
    }
}
