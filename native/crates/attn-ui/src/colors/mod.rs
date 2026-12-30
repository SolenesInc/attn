#![expect(
    clippy::disallowed_methods,
    reason = "the one door to Rune's colour constructors"
)]

mod derive;
mod oklch;
mod syntax;

use std::collections::BTreeSet;
use std::sync::LazyLock;

use rune::Color;
use serde_json::Value;

use crate::Tokens;

pub use syntax::github as syntax;

/// An sRGB color as its three bytes, as a terminal's cells carry it.
pub type Rgb = [u8; 3];

#[derive(Clone, Debug)]
pub struct ColorScheme {
    pub id: &'static str,
    pub name: String,
    pub dark: Colors,
    pub light: Colors,
}

/// Everything drawn in one appearance: the interface's tokens and the terminals' colors.
#[derive(Clone, Copy, Debug)]
pub struct Colors {
    pub ui: Tokens,
    pub terminal: TerminalColors,
}

/// What a terminal draws with until its program sets its own colors, and what lies over its
/// cells.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct TerminalColors {
    pub fg: Rgb,
    pub bg: Rgb,
    pub cursor: Rgb,
    pub selection: Rgb,
    pub find: Rgb,
    pub annotation: Rgb,
    /// A command block's wash and outline.
    pub block: Rgb,
    /// A seed id's mark.
    pub seed: Rgb,
    /// An agent's role icon: the interface's accent.
    pub accent: Rgb,
    pub ansi: [Rgb; 16],
}

/// The terminal colors before the window first draws: the default scheme's, in dark.
impl Default for TerminalColors {
    fn default() -> TerminalColors {
        scheme_for(None).dark.terminal
    }
}

const SCHEME_FILES: &[(&str, &str)] = &[
    (
        "attn",
        include_str!("../../../../../internal/colors/schemes/attn.json"),
    ),
    (
        "catppuccin",
        include_str!("../../../../../internal/colors/schemes/catppuccin.json"),
    ),
    (
        "catppuccin-frappe",
        include_str!("../../../../../internal/colors/schemes/catppuccin-frappe.json"),
    ),
    (
        "catppuccin-macchiato",
        include_str!("../../../../../internal/colors/schemes/catppuccin-macchiato.json"),
    ),
    (
        "classic",
        include_str!("../../../../../internal/colors/schemes/classic.json"),
    ),
    (
        "tokyo-night",
        include_str!("../../../../../internal/colors/schemes/tokyo-night.json"),
    ),
];

pub static SCHEMES: LazyLock<Vec<ColorScheme>> = LazyLock::new(|| {
    SCHEME_FILES
        .iter()
        .map(|&(id, json)| ColorScheme::parse(id, json))
        .collect()
});

/// The scheme the `color_scheme` setting names; attn's when it names none or one attn lacks.
pub fn scheme_for(setting: Option<&str>) -> &'static ColorScheme {
    SCHEMES
        .iter()
        .find(|s| Some(s.id) == setting)
        .unwrap_or(&SCHEMES[0])
}

impl ColorScheme {
    fn parse(id: &'static str, json: &str) -> ColorScheme {
        let file: Value = serde_json::from_str(json)
            .unwrap_or_else(|e| panic!("color scheme {id} is not JSON: {e}"));
        ColorScheme {
            id,
            name: file["name"].as_str().unwrap_or(id).to_owned(),
            dark: Colors::layered(&file["dark"], true, None),
            light: Colors::layered(&file["light"], false, None),
        }
    }

    pub fn colors(&self, dark: bool) -> &Colors {
        if dark { &self.dark } else { &self.light }
    }

    /// This scheme under the `color_overrides` setting's colors: as it is where the setting
    /// names no color, or holds none the daemon would accept.
    pub fn with_overrides(&self, overrides: &str) -> ColorScheme {
        let Ok(layer) = serde_json::from_str::<Value>(overrides) else {
            return self.clone();
        };
        ColorScheme {
            dark: Colors::layered(&layer["dark"], true, Some(&self.dark)),
            light: Colors::layered(&layer["light"], false, Some(&self.light)),
            ..self.clone()
        }
    }
}

/// Whether the `color_overrides` setting names at least one color.
pub fn has_overrides(overrides: &str) -> bool {
    let Ok(Value::Object(appearances)) = serde_json::from_str::<Value>(overrides) else {
        return false;
    };
    appearances
        .values()
        .filter_map(Value::as_object)
        .flat_map(|groups| groups.values())
        .filter_map(Value::as_object)
        .any(|names| !names.is_empty())
}

impl Colors {
    /// The colors `layer` names, over `under` where it names none. A scheme file has no
    /// `under` and names every color.
    fn layered(layer: &Value, dark: bool, under: Option<&Colors>) -> Colors {
        let ui = match under {
            None => tokens(&layer["ui"], dark, None).0,
            Some(base) => {
                let seeded = derive::parse_seed(&layer["seed"])
                    .map(|seed| derive::derive_ui_from_seed(&seed, dark, &base.ui));
                let (mut ui, explicit) = tokens(
                    &layer["ui"],
                    dark,
                    Some(seeded.as_ref().unwrap_or(&base.ui)),
                );
                derive::apply_contrast_guardrails(&mut ui, &explicit);
                ui
            }
        };
        Colors {
            terminal: terminal(
                &layer["terminal"],
                opaque(ui.accent),
                under.map(|u| &u.terminal),
            ),
            ui,
        }
    }
}

fn missing<T>(group: &str, name: &str) -> T {
    panic!("a color scheme has no {group} color {name}")
}

fn ui_color(ui: &Value, name: &str) -> Option<Color> {
    from_hex(ui.get(name)?.as_str()?)
}

macro_rules! tokens {
    ($($name:ident)*) => {
        fn tokens(
            ui: &Value,
            dark: bool,
            under: Option<&Tokens>,
        ) -> (Tokens, BTreeSet<&'static str>) {
            let mut explicit = BTreeSet::new();
            let parsed = Tokens {
                dark,
                document_blocks: None,
                $($name: match ui_color(ui, stringify!($name)) {
                    Some(color) => {
                        if under.is_some() {
                            explicit.insert(stringify!($name));
                        }
                        color
                    }
                    None => under
                        .map(|u| u.$name)
                        .unwrap_or_else(|| missing("ui", stringify!($name))),
                },)*
            };
            (parsed, explicit)
        }
    };
}

tokens!(
    bg_app bg_panel bg_elevated bg_selected bg_input bg_tile bg_button bg_overlay
    border border_hover border_focus border_subtle scrollbar_thumb scrollbar_hover
    text_primary text_secondary text_tertiary text_muted text_dimmed
    accent brand error warning primary on_primary focus success merged on_accent on_brand shadow highlight
    state_idle state_working state_waiting state_approval state_scheduled state_unknown unread
    find annotation settle settle_ink settle_ink_quiet
);

const ANSI: [&str; 16] = [
    "black",
    "red",
    "green",
    "yellow",
    "blue",
    "magenta",
    "cyan",
    "white",
    "bright_black",
    "bright_red",
    "bright_green",
    "bright_yellow",
    "bright_blue",
    "bright_magenta",
    "bright_cyan",
    "bright_white",
];

fn terminal_color(terminal: &Value, name: &str) -> Option<Rgb> {
    let hex = terminal.get(name)?.as_str()?.strip_prefix('#')?;
    if hex.len() != 6 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let value = u32::from_str_radix(hex, 16).ok()?;
    Some([(value >> 16) as u8, (value >> 8) as u8, value as u8])
}

fn opaque(color: Color) -> Rgb {
    let byte =
        |at: usize| u8::from_str_radix(&color.hex()[at..at + 2], 16).expect("two hex digits");
    [byte(1), byte(3), byte(5)]
}

fn terminal(terminal: &Value, accent: Rgb, under: Option<&TerminalColors>) -> TerminalColors {
    let pick = |name: &str, under: Option<Rgb>| {
        terminal_color(terminal, name)
            .or(under)
            .unwrap_or_else(|| missing("terminal", name))
    };
    TerminalColors {
        fg: pick("fg", under.map(|u| u.fg)),
        bg: pick("bg", under.map(|u| u.bg)),
        cursor: pick("cursor", under.map(|u| u.cursor)),
        selection: pick("selection", under.map(|u| u.selection)),
        find: pick("find", under.map(|u| u.find)),
        annotation: pick("annotation", under.map(|u| u.annotation)),
        block: pick("block", under.map(|u| u.block)),
        seed: pick("seed", under.map(|u| u.seed)),
        accent,
        ansi: std::array::from_fn(|i| pick(ANSI[i], under.map(|u| u.ansi[i]))),
    }
}

pub fn rgb([r, g, b]: Rgb) -> Color {
    c(&to_hex([r, g, b]))
}

pub fn from_hex(value: &str) -> Option<Color> {
    rune::color::hex(value)
}

/// `#rrggbb`, as the daemon takes a terminal color.
pub fn to_hex([r, g, b]: Rgb) -> String {
    format!("#{r:02x}{g:02x}{b:02x}")
}

/// `t` of the way from `a` to `b` in encoded sRGB, as CSS `color-mix(in srgb, ..)`.
pub fn mix_srgb(a: Color, b: Color, t: f32) -> Color {
    let m = |x: f32, y: f32| {
        let (x, y) = (rune::color::srgb_encode(x), rune::color::srgb_encode(y));
        rune::color::srgb_decode(x + (y - x) * t)
    };
    Color {
        r: m(a.r, b.r),
        g: m(a.g, b.g),
        b: m(a.b, b.b),
        a: a.a + (b.a - a.a) * t,
    }
}

/// The inks that tell a river's streams apart, in the order they are given out. Chosen on
/// s-6gfarz so that neighbours differ to an eye with any of the common color deficiencies and
/// each stands 3:1 off a tile's ground.
pub fn stream_inks(t: &Tokens) -> [Color; 5] {
    let inks = if t.bg_app.luminance() < t.text_primary.luminance() {
        ["#338ced", "#e76624", "#00a888", "#d28e05", "#e24d8b"]
    } else {
        ["#257de0", "#f47230", "#00b894", "#f2a600", "#ee7fac"]
    };
    inks.map(c)
}

/// The ink of a seed's drawing in `status`.
pub fn seed_state(status: &str, t: &Tokens) -> Color {
    match status {
        "planted" => mix_srgb(t.text_secondary, t.warning, 0.23),
        "growing" => mix_srgb(t.text_primary, t.success, 0.5),
        "parked" => mix_srgb(t.text_secondary, t.accent, 0.3),
        "harvested" => mix_srgb(t.text_primary, t.warning, 0.55),
        "withered" => mix_srgb(t.text_secondary, t.error, 0.34),
        "plot" => t.text_secondary,
        _ => t.text_tertiary,
    }
}

fn c(value: &str) -> Color {
    from_hex(value).unwrap_or_else(|| panic!("token {value:?} is not a hex color"))
}

/// `moving`, taken toward `toward` only as far as it needs to stand `floor` from `against`: a
/// fill deepened under its words, or words deepened on a wash.
pub fn moved_until_it_reads(moving: Color, toward: Color, against: Color, floor: f32) -> Color {
    if contrast(moving, against) >= floor {
        return moving;
    }
    let (mut low, mut high) = (0.0f32, 1.0f32);
    for _ in 0..24 {
        let mid = (low + high) / 2.0;
        if contrast(mix_srgb(moving, toward, mid), against) < floor {
            low = mid;
        } else {
            high = mid;
        }
    }
    mix_srgb(moving, toward, high)
}

/// How far apart two colours read, as WCAG counts it.
pub fn contrast(a: Color, b: Color) -> f32 {
    let (a, b) = (a.luminance(), b.luminance());
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

/// Whichever of `inks` reads furthest on `ground`, the first of them on a tie.
pub fn reads_furthest(ground: Color, inks: impl IntoIterator<Item = Color>) -> Color {
    inks.into_iter()
        .reduce(|best, ink| {
            if contrast(ink, ground) > contrast(best, ground) {
                ink
            } else {
                best
            }
        })
        .expect("an ink")
}

/// The first of `inks` that reads on `ground` at 4.5:1, else whichever reads furthest.
pub fn first_that_reads(ground: Color, inks: impl IntoIterator<Item = Color> + Clone) -> Color {
    inks.clone()
        .into_iter()
        .find(|&ink| reads_on(ink, ground))
        .unwrap_or_else(|| reads_furthest(ground, inks))
}

/// Whether `ink` reads on `ground` at the 4.5:1 body text needs.
pub fn reads_on(ink: Color, ground: Color) -> bool {
    contrast(ink, ground) >= READS
}

/// The contrast body text needs.
pub const READS: f32 = 4.5;
/// The contrast a mark needs to be told from its ground.
pub const MARK_READS: f32 = 3.0;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_scheme_file_is_a_scheme_attn_first_then_by_id() {
        let dir = std::path::PathBuf::from(
            std::env::var_os("CARGO_MANIFEST_DIR")
                .unwrap_or_else(|| env!("CARGO_MANIFEST_DIR").into()),
        )
        .join("../../../internal/colors/schemes");
        let mut files: Vec<String> = std::fs::read_dir(dir)
            .unwrap()
            .filter_map(|e| {
                let name = e.unwrap().file_name().into_string().unwrap();
                name.strip_suffix(".json").map(str::to_owned)
            })
            .collect();
        files.sort_by_key(|id| (id != "attn", id.clone()));
        let schemes: Vec<&str> = SCHEMES.iter().map(|s| s.id).collect();
        assert_eq!(schemes, files);
    }

    #[test]
    fn inline_code_reads_in_every_scheme() {
        for scheme in SCHEMES.iter() {
            for t in [&scheme.dark.ui, &scheme.light.ui] {
                let span = crate::system::code_span(rune::Span::new(0, 1), Some(t));
                let code = span.color.expect("an ink");
                for ground in [t.bg_tile, t.bg_panel, t.bg_elevated] {
                    let read = contrast(code, ground);
                    assert!(read >= READS, "{}: {read} on {ground:?}", scheme.id);
                }
            }
        }
    }
}
