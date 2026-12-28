use attn_features as _;
use std::sync::{OnceLock, RwLock};

use rune::{Color, KeyPlatform, Shadow};

pub mod block_gallery;
pub mod blocks;
pub mod board_gallery;
pub mod calendar;
pub mod chat_gallery;
pub mod chrome_gallery;
pub mod colors;
pub mod desk_gallery;
pub mod floating_gallery;
pub mod panel_gallery;
pub mod reading_gallery;
mod scroll_bar;
pub mod settings_gallery;
pub mod system;
pub mod tile_gallery;

pub use scroll_bar::{
    asks_scroll_bar, code_scroll_bar, dialog_scroll_bar, document_scroll_bar, page_scroll_bar,
    scroll_bar, thin_scroll_bar,
};

static ACTS_AS: OnceLock<KeyPlatform> = OnceLock::new();

/// The platform whose keys and words attn uses: the one it runs on, unless a test acts as another.
pub fn platform() -> KeyPlatform {
    *ACTS_AS.get_or_init(KeyPlatform::current)
}

/// Has the whole process act as `platform`. The first call, or the first read, decides.
pub fn act_as(platform: KeyPlatform) {
    let _ = ACTS_AS.set(platform);
}

/// The interface's colors in one appearance, named by meaning, and how wide the person lets the
/// wide blocks of their documents run.
#[derive(Clone, Copy, Debug, Hash, PartialEq)]
pub struct Tokens {
    pub dark: bool,
    pub bg_app: Color,
    pub bg_panel: Color,
    pub bg_elevated: Color,
    pub bg_selected: Color,
    pub bg_input: Color,
    pub bg_tile: Color,
    pub bg_button: Color,
    pub bg_overlay: Color,
    pub border: Color,
    pub border_hover: Color,
    pub border_focus: Color,
    pub border_subtle: Color,
    pub scrollbar_thumb: Color,
    pub scrollbar_hover: Color,
    pub text_primary: Color,
    pub text_secondary: Color,
    pub text_tertiary: Color,
    pub text_muted: Color,
    pub text_dimmed: Color,
    pub accent: Color,
    pub brand: Color,
    pub error: Color,
    pub warning: Color,
    /// The one main action's fill, and what is chosen in a switch, a check or a choice.
    pub primary: Color,
    /// Words and marks on a `primary` fill.
    pub on_primary: Color,
    /// The ring a control draws while the keyboard is on it.
    pub focus: Color,
    pub success: Color,
    pub merged: Color,
    /// Text and icons on an `accent` fill.
    pub on_accent: Color,
    /// Text on a `brand` fill.
    pub on_brand: Color,
    /// Shadows and scrims, at the opacity each draws with.
    pub shadow: Color,
    /// A light edge over a raised surface.
    pub highlight: Color,
    pub state_idle: Color,
    pub state_working: Color,
    pub state_waiting: Color,
    pub state_approval: Color,
    pub state_scheduled: Color,
    pub state_unknown: Color,
    /// The fill behind the number of messages the person has not seen.
    pub unread: Color,
    /// The wash over what a find or filter matched.
    pub find: Color,
    /// What the person marked to comment on.
    pub annotation: Color,
    /// A turn that settles on its own: its mark, and the chip's ink while it counts down and
    /// once it paused or was kept.
    pub settle: Color,
    pub settle_ink: Color,
    pub settle_ink_quiet: Color,
    /// The widest a document's tables, pictures, diagrams and code run in points, once the person
    /// chose to hold them.
    pub document_blocks: Option<u16>,
}

impl Tokens {
    /// The widest a document's tables, pictures, diagrams and code run, never narrower than its
    /// text.
    pub fn document_block(&self) -> f32 {
        f32::from(self.document_blocks.unwrap_or(u16::MAX)).max(blocks::DOCUMENT)
    }
}

/// How the user chose the window's look: the daemon setting `theme`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Appearance {
    #[default]
    Dark,
    Light,
    System,
}

impl Appearance {
    /// The `theme` setting's value; anything else is the default, dark.
    pub fn from_setting(value: Option<&str>) -> Appearance {
        match value {
            Some("light") => Appearance::Light,
            Some("system") => Appearance::System,
            _ => Appearance::Dark,
        }
    }

    pub fn is_dark(self, system_dark: bool) -> bool {
        match self {
            Appearance::Dark => true,
            Appearance::Light => false,
            Appearance::System => system_dark,
        }
    }
}

/// The kits made of each set of tokens, each made once: every button of every view reads one.
struct Kits(RwLock<Vec<(Tokens, &'static rune_kit::Kit)>>);

impl Kits {
    const fn new() -> Kits {
        Kits(RwLock::new(Vec::new()))
    }

    fn of(&self, t: &Tokens, make: fn(&Tokens) -> rune_kit::Kit) -> &'static rune_kit::Kit {
        let made = |kits: &[(Tokens, &'static rune_kit::Kit)]| {
            kits.iter()
                .find(|(tokens, _)| tokens == t)
                .map(|&(_, kit)| kit)
        };
        if let Some(kit) = made(&self.0.read().unwrap_or_else(|e| e.into_inner())) {
            return kit;
        }
        let mut kits = self.0.write().unwrap_or_else(|e| e.into_inner());
        if let Some(kit) = made(&kits) {
            return kit;
        }
        let kit: &'static rune_kit::Kit = Box::leak(Box::new(make(t)));
        kits.push((*t, kit));
        kit
    }
}

/// rune-kit's tokens, painted with `t`, for the kit's components.
pub fn kit(t: &Tokens) -> &'static rune_kit::Kit {
    static KITS: Kits = Kits::new();
    KITS.of(t, painted)
}

/// [`kit`] for a [`rune_kit::Select`].
pub fn select_kit(t: &Tokens) -> &'static rune_kit::Kit {
    static KITS: Kits = Kits::new();
    KITS.of(t, for_selects)
}

pub(crate) fn row_menu_kit(t: &Tokens) -> &'static rune_kit::Kit {
    static KITS: Kits = Kits::new();
    KITS.of(t, for_row_menus)
}

fn painted(t: &Tokens) -> rune_kit::Kit {
    let mut kit = system::door::neutral_kit(t.dark);
    let p = &mut kit.c;
    p.page = t.bg_app;
    p.bg_base = t.bg_panel;
    p.bg_deep = t.bg_app;
    p.layer_01 = t.bg_elevated;
    p.surface_raised = t.bg_elevated;
    p.surface_raised_hover = t.bg_selected;
    p.bg_button_neutral = t.bg_button;
    p.layer_04 = t.border_hover;
    p.bg_accent = t.accent;
    p.bg_icon_button_contrast = t.brand;
    p.submit_fg = ink_on(t.brand, t);
    p.submit_icon = ink_on(t.brand, t);
    if ink_on(t.brand, t).luminance() > t.brand.luminance() {
        p.submit_hover = t.shadow.alpha(SUBMIT_HOVER);
        p.submit_highlight = t.shadow.alpha(SUBMIT_PRESSED);
        p.contrast_pressed = t.shadow.alpha(SUBMIT_PRESSED);
    }
    p.text_base = t.text_primary;
    p.text_muted = t.text_secondary;
    p.text_faint = t.text_tertiary;
    p.text_weak = t.text_tertiary;
    p.text_accent = t.accent;
    p.icon_base = t.text_secondary;
    p.icon_muted = t.text_tertiary;
    p.icon_faint = t.text_muted;
    p.border_muted = t.border_subtle;
    p.border_base = t.border;
    p.std_border = t.border;
    p.border_strong = t.border_hover;
    p.border_focus = t.border_focus;
    p.hover = t.bg_elevated;
    p.pressed = t.bg_selected;
    p.danger.fg = t.error;
    p.scrim = t.bg_overlay;
    kit.metrics.keybind = Some(keycap::kit_cap(&kit));
    kit.elevation.button_neutral = Vec::new();
    kit.elevation = std::mem::take(&mut kit.elevation).with_input(vec![input_ring(t)]);
    kit.elevation.floating = vec![popover_shadow(t)];
    kit.elevation.md = vec![popover_shadow(t)];
    kit.elevation.overlay = vec![popover_shadow(t)];
    kit.ty.small = rune::TextStyle {
        size: 12.0,
        ..kit.ty.small
    };
    kit.ty.small_medium = rune::TextStyle {
        size: 12.0,
        ..kit.ty.small_medium
    };
    kit
}

/// rune-kit's own steps over a submit fill, taken toward black under light ink so the ink keeps
/// reading on it.
const SUBMIT_HOVER: f32 = 0.12;
const SUBMIT_PRESSED: f32 = 0.20;

/// The words on a solid status or brand `fill`: the first that reads there of the scheme's inks
/// for a coloured fill and the fill's own shade 12% from black.
pub fn ink_on(fill: Color, t: &Tokens) -> Color {
    colors::first_that_reads(
        fill,
        [
            t.on_brand,
            t.on_accent,
            colors::mix_srgb(fill, t.shadow, 0.88),
        ],
    )
}

/// The kit of a row's menu: its rows a compact control high with their words at a compact
/// control's inset, inside the menu's own small inset.
fn for_row_menus(t: &Tokens) -> rune_kit::Kit {
    /// The room rune-kit's standard menu leaves above and below a row's words.
    const ROW_PADDING: f32 = 4.0;
    let mut kit = painted(t);
    kit.radius.md = system::Radius::Card.pt();
    kit.radius.sm = system::Radius::Control.pt();
    kit.ty.text_small_medium = rune::TextStyle {
        line_height: system::Size::Compact.height() - 2.0 * ROW_PADDING,
        ..system::door::style(system::Type::Small)
    };
    kit.c.text_strong = t.text_secondary;
    kit.c.text_muted = t.text_tertiary.alpha(0.75);
    kit.c.layer_02 = Color::TRANSPARENT;
    kit.c.border_base = Color::TRANSPARENT;
    kit
}

/// The kit of a [`rune_kit::Select`], whose trigger wears a pop-up button's two chevrons.
fn for_selects(t: &Tokens) -> rune_kit::Kit {
    let mut kit = painted(t);
    kit.glyph.chevron_down = &icon::CHEVRON_UP_DOWN;
    kit.glyph.chevron_up = &icon::CHEVRON_UP_DOWN;
    kit
}

/// A field's outline: 1 point of `border`.
fn input_ring(t: &Tokens) -> Shadow {
    Shadow {
        spread: 1.0,
        color: t.border,
        inset: true,
        ..Shadow::default()
    }
}

fn popover_shadow(t: &Tokens) -> Shadow {
    Frame::menu(t).shadow()
}

static INTER_REGULAR: &[u8] = include_bytes!("../fonts/Inter-Regular.ttf");
static INTER_MEDIUM: &[u8] = include_bytes!("../fonts/Inter-Medium.ttf");
static INTER_SEMIBOLD: &[u8] = include_bytes!("../fonts/Inter-SemiBold.ttf");
static SYMBOLS: &[u8] = include_bytes!("../fonts/SymbolsNerdFontMono-Regular.ttf");
static PLEX_MONO: &[u8] = include_bytes!("../fonts/IBMPlexMono-Regular.ttf");

/// The faces the interface draws in: Inter, and Symbols Nerd Font Mono for the icon glyphs a
/// terminal shows. Rune's own Inter goes once an app registers fonts, so attn carries it. A
/// host that shows no notes, such as the phone's tiles, registers these alone.
pub const INTERFACE_FONTS: &[&[u8]] = &[INTER_REGULAR, INTER_MEDIUM, INTER_SEMIBOLD, SYMBOLS];

/// Every face attn draws in: the interface's sans face (`Inter`), Symbols Nerd Font Mono, and
/// `IBM Plex Mono` fallback for monospace spans when no system monospace is installed.
pub const FONTS: &[&[u8]] = &[
    INTER_REGULAR,
    INTER_MEDIUM,
    INTER_SEMIBOLD,
    SYMBOLS,
    PLEX_MONO,
];

/// The sans and mono families, as `AppSpec::families` takes them. Mono is the terminal's chain:
/// the installed Iosevka, then Menlo and the other named monospaces, then whatever monospace the
/// system has (Rune's `ui-monospace`, which loads its file), then attn's own. Neither names Symbols Nerd Font
/// Mono: Rune falls back to a registered font only when no slot names it, and every family draws
/// icons from it.
pub const FAMILIES: (&str, &str) = (
    "Inter",
    "Iosevka, Menlo, Monaco, DejaVu Sans Mono, Courier New, ui-monospace, IBM Plex Mono",
);

pub mod backdrop;
pub use backdrop::Backdrop;
pub use blocks::Dialog;
pub mod finder;
pub mod frame;
pub use frame::Frame;
pub mod glyph;
mod glyph_button;
pub mod icon;
pub mod keycap;
pub mod markdown;
pub use glyph_button::{Glyph, GlyphButton};
pub mod gallery;
pub use gallery::{Library, STORIES, Showcase, playground};
