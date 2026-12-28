use std::collections::BTreeSet;

use serde_json::Value;

use super::oklch::{
    ACCENT_CONTRAST, BLACK, ContrastDirection, FOCUS_CONTRAST, Oklch, TEXT_CONTRAST_DARK,
    TEXT_CONTRAST_LIGHT, WHITE, clamp, derive_hue_tones, derive_neutral_surfaces,
    distinct_hue_seed, ensure_contrast, ensure_contrast_in_direction, oklch_to_rgb_exact,
    prefers_light_foreground, rgb_to_oklch,
};
use super::{Rgb, opaque, rgb, terminal_color};
use crate::Tokens;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct SeedPalette {
    pub bg: Option<Rgb>,
    pub neutral: Option<Rgb>,
    pub accent: Option<Rgb>,
    pub ink: Option<Rgb>,
    pub error: Option<Rgb>,
    pub warning: Option<Rgb>,
    pub success: Option<Rgb>,
    pub focus: Option<Rgb>,
}

impl SeedPalette {
    fn is_empty(&self) -> bool {
        self.bg.is_none()
            && self.neutral.is_none()
            && self.accent.is_none()
            && self.ink.is_none()
            && self.error.is_none()
            && self.warning.is_none()
            && self.success.is_none()
            && self.focus.is_none()
    }
}

pub(super) fn parse_seed(value: &Value) -> Option<SeedPalette> {
    if !value.is_object() {
        return None;
    }
    let seed = SeedPalette {
        bg: terminal_color(value, "bg"),
        neutral: terminal_color(value, "neutral"),
        accent: terminal_color(value, "accent"),
        ink: terminal_color(value, "ink"),
        error: terminal_color(value, "error"),
        warning: terminal_color(value, "warning"),
        success: terminal_color(value, "success"),
        focus: terminal_color(value, "focus"),
    };
    (!seed.is_empty()).then_some(seed)
}

fn semantic_fg(seed: Rgb, dark: bool, bg_tile: Rgb, bg_panel: Rgb) -> Rgb {
    let dir = if dark {
        ContrastDirection::Lighter
    } else {
        ContrastDirection::Darker
    };
    let raw = derive_hue_tones(seed, dark, bg_tile, false).accent;
    let over_tile = ensure_contrast_in_direction(raw, bg_tile, ACCENT_CONTRAST, dir);
    ensure_contrast_in_direction(over_tile, bg_panel, ACCENT_CONTRAST, dir)
}

fn state_fg(
    color: Rgb,
    bg_tile: Rgb,
    bg_panel: Rgb,
    bg_selected: Rgb,
    dir: ContrastDirection,
) -> Rgb {
    let over_tile = ensure_contrast_in_direction(color, bg_tile, ACCENT_CONTRAST, dir);
    let over_panel = ensure_contrast_in_direction(over_tile, bg_panel, FOCUS_CONTRAST, dir);
    ensure_contrast_in_direction(over_panel, bg_selected, FOCUS_CONTRAST, dir)
}

pub(super) fn derive_ui_from_seed(seed: &SeedPalette, dark: bool, base: &Tokens) -> Tokens {
    let has_neutral = seed.bg.is_some() || seed.neutral.is_some();
    let neutral_seed = seed
        .bg
        .or(seed.neutral)
        .unwrap_or_else(|| opaque(base.bg_app));
    let ink_seed = if let Some(ink) = seed.ink {
        ink
    } else if has_neutral {
        let n = rgb_to_oklch(neutral_seed);
        oklch_to_rgb_exact(Oklch {
            l: if dark { 0.95 } else { 0.18 },
            c: (n.c * 0.5).min(0.02),
            h: n.h,
        })
    } else {
        opaque(base.text_primary)
    };
    let accent_seed = seed.accent.unwrap_or_else(|| opaque(base.accent));
    let error_seed = seed.error.unwrap_or_else(|| opaque(base.error));
    let warning_seed = seed.warning.unwrap_or_else(|| opaque(base.warning));
    let success_seed = seed.success.unwrap_or_else(|| opaque(base.success));

    let surfaces = derive_neutral_surfaces(neutral_seed, ink_seed, dark);
    let dir = if dark {
        ContrastDirection::Lighter
    } else {
        ContrastDirection::Darker
    };
    let bg_app = surfaces.bg_app;
    let bg_tile = surfaces.bg_tile;
    let bg_input = surfaces.bg_input;
    let bg_panel = surfaces.bg_panel;
    let bg_elevated = surfaces.bg_elevated;
    let bg_button = surfaces.bg_button;
    let bg_selected = surfaces.bg_selected;
    let border_subtle = surfaces.border_subtle;
    let border = surfaces.border;
    let border_hover = surfaces.border_hover;
    let border_focus =
        ensure_contrast_in_direction(surfaces.border_focus_base, bg_tile, FOCUS_CONTRAST, dir);

    let raw_ink = rgb_to_oklch(ink_seed);
    let prose_ink = oklch_to_rgb_exact(Oklch {
        l: raw_ink.l,
        c: raw_ink.c.min(0.085),
        h: raw_ink.h,
    });
    let panel_text_min = if dark {
        TEXT_CONTRAST_DARK
    } else {
        TEXT_CONTRAST_LIGHT
    };
    let text_primary = ensure_contrast_in_direction(
        ensure_contrast_in_direction(
            ensure_contrast_in_direction(prose_ink, bg_tile, TEXT_CONTRAST_LIGHT, dir),
            bg_panel,
            panel_text_min,
            dir,
        ),
        bg_elevated,
        ACCENT_CONTRAST,
        dir,
    );

    let primary_oklch = rgb_to_oklch(text_primary);
    let bg_l = rgb_to_oklch(bg_tile).l;
    let sec_l = if dark {
        clamp(primary_oklch.l - 0.12, bg_l + 0.42, primary_oklch.l - 0.08)
    } else {
        clamp(primary_oklch.l + 0.14, primary_oklch.l + 0.08, bg_l - 0.42)
    };
    let text_secondary = ensure_contrast_in_direction(
        ensure_contrast_in_direction(
            oklch_to_rgb_exact(Oklch {
                l: sec_l,
                c: primary_oklch.c.min(0.055),
                h: primary_oklch.h,
            }),
            bg_tile,
            5.5,
            dir,
        ),
        bg_panel,
        ACCENT_CONTRAST,
        dir,
    );

    let ter_l = if dark {
        clamp(primary_oklch.l - 0.22, bg_l + 0.34, 0.77)
    } else {
        clamp(primary_oklch.l + 0.26, 0.40, bg_l - 0.32)
    };
    let text_tertiary = ensure_contrast_in_direction(
        ensure_contrast_in_direction(
            oklch_to_rgb_exact(Oklch {
                l: ter_l,
                c: primary_oklch.c.min(0.055),
                h: primary_oklch.h,
            }),
            bg_tile,
            ACCENT_CONTRAST,
            dir,
        ),
        bg_panel,
        4.5,
        dir,
    );

    let tertiary_oklch = rgb_to_oklch(text_tertiary);
    let mut_l = if dark {
        clamp(
            tertiary_oklch.l - 0.08,
            bg_l + 0.28,
            tertiary_oklch.l - 0.04,
        )
    } else {
        clamp(
            tertiary_oklch.l + 0.08,
            tertiary_oklch.l + 0.04,
            bg_l - 0.26,
        )
    };
    let text_muted = ensure_contrast_in_direction(
        ensure_contrast_in_direction(
            oklch_to_rgb_exact(Oklch {
                l: mut_l,
                c: tertiary_oklch.c * 0.9,
                h: tertiary_oklch.h,
            }),
            bg_tile,
            4.5,
            dir,
        ),
        bg_panel,
        4.5,
        dir,
    );

    let muted_oklch = rgb_to_oklch(text_muted);
    let dim_l = if dark {
        clamp(muted_oklch.l - 0.10, bg_l + 0.22, muted_oklch.l - 0.06)
    } else {
        clamp(muted_oklch.l + 0.10, muted_oklch.l + 0.06, bg_l - 0.20)
    };
    let text_dimmed = ensure_contrast_in_direction(
        ensure_contrast_in_direction(
            oklch_to_rgb_exact(Oklch {
                l: dim_l,
                c: muted_oklch.c * 0.8,
                h: muted_oklch.h,
            }),
            bg_tile,
            FOCUS_CONTRAST,
            dir,
        ),
        bg_panel,
        FOCUS_CONTRAST,
        dir,
    );

    let mono = rgb_to_oklch(accent_seed).c < 0.025;
    let accent_tones = derive_hue_tones(accent_seed, dark, bg_tile, mono);
    let accent = ensure_contrast_in_direction(
        ensure_contrast_in_direction(accent_tones.accent, bg_tile, ACCENT_CONTRAST, dir),
        bg_panel,
        ACCENT_CONTRAST,
        dir,
    );
    let on_accent = ensure_contrast(bg_app, accent, ACCENT_CONTRAST);
    let primary = accent;
    let on_primary = on_accent;

    let brand = ensure_contrast_in_direction(
        ensure_contrast_in_direction(accent_tones.brand, bg_tile, ACCENT_CONTRAST, dir),
        bg_panel,
        ACCENT_CONTRAST,
        dir,
    );
    let on_brand = ensure_contrast(bg_app, brand, ACCENT_CONTRAST);

    let raw_focus = if let Some(focus_seed) = seed.focus {
        let f_mono = rgb_to_oklch(focus_seed).c < 0.025;
        derive_hue_tones(focus_seed, dark, bg_tile, f_mono).focus
    } else {
        accent_tones.focus
    };
    let focus = ensure_contrast_in_direction(
        ensure_contrast_in_direction(
            ensure_contrast_in_direction(
                ensure_contrast_in_direction(raw_focus, bg_tile, FOCUS_CONTRAST, dir),
                bg_panel,
                FOCUS_CONTRAST,
                dir,
            ),
            bg_elevated,
            FOCUS_CONTRAST,
            dir,
        ),
        bg_selected,
        FOCUS_CONTRAST,
        dir,
    );

    let error = semantic_fg(error_seed, dark, bg_tile, bg_panel);
    let warning = semantic_fg(warning_seed, dark, bg_tile, bg_panel);
    let success = semantic_fg(success_seed, dark, bg_tile, bg_panel);
    let merged_seed = distinct_hue_seed(opaque(base.merged), accent_seed, 28.0, 48.0);
    let merged = semantic_fg(merged_seed, dark, bg_tile, bg_panel);

    let state_working = state_fg(accent, bg_tile, bg_panel, bg_selected, dir);
    let state_approval = state_fg(warning, bg_tile, bg_panel, bg_selected, dir);
    let waiting_seed = distinct_hue_seed(opaque(base.state_waiting), accent_seed, 28.0, 56.0);
    let state_waiting = state_fg(
        semantic_fg(waiting_seed, dark, bg_tile, bg_panel),
        bg_tile,
        bg_panel,
        bg_selected,
        dir,
    );
    let state_scheduled = state_fg(
        semantic_fg(opaque(base.state_scheduled), dark, bg_tile, bg_panel),
        bg_tile,
        bg_panel,
        bg_selected,
        dir,
    );
    let state_idle = ensure_contrast_in_direction(
        ensure_contrast_in_direction(text_secondary, bg_panel, FOCUS_CONTRAST, dir),
        bg_selected,
        FOCUS_CONTRAST,
        dir,
    );
    let state_unknown = ensure_contrast_in_direction(
        ensure_contrast_in_direction(text_muted, bg_panel, FOCUS_CONTRAST, dir),
        bg_selected,
        FOCUS_CONTRAST,
        dir,
    );

    let find = ensure_contrast_in_direction(warning, bg_tile, FOCUS_CONTRAST, dir);
    let annotation = ensure_contrast_in_direction(focus, bg_tile, FOCUS_CONTRAST, dir);
    let settle = ensure_contrast_in_direction(merged, bg_tile, FOCUS_CONTRAST, dir);
    let settle_hue = rgb_to_oklch(settle).h;
    let settle_ink = ensure_contrast_in_direction(
        ensure_contrast_in_direction(
            oklch_to_rgb_exact(Oklch {
                l: if dark { 0.88 } else { 0.32 },
                c: 0.09,
                h: settle_hue,
            }),
            bg_tile,
            ACCENT_CONTRAST,
            dir,
        ),
        bg_elevated,
        ACCENT_CONTRAST,
        dir,
    );
    let settle_ink_quiet = ensure_contrast_in_direction(
        ensure_contrast_in_direction(
            oklch_to_rgb_exact(Oklch {
                l: if dark { 0.78 } else { 0.44 },
                c: 0.07,
                h: settle_hue,
            }),
            bg_tile,
            ACCENT_CONTRAST,
            dir,
        ),
        bg_elevated,
        ACCENT_CONTRAST,
        dir,
    );

    let bg_overlay = if dark {
        rgb(bg_app).alpha(0xb8 as f32 / 255.0)
    } else {
        rgb(text_primary).alpha(0x4d as f32 / 255.0)
    };

    Tokens {
        document_blocks: base.document_blocks,
        dark,
        bg_app: rgb(bg_app),
        bg_panel: rgb(bg_panel),
        bg_elevated: rgb(bg_elevated),
        bg_selected: rgb(bg_selected),
        bg_input: rgb(bg_input),
        bg_tile: rgb(bg_tile),
        bg_button: rgb(bg_button),
        bg_overlay,
        border: rgb(border),
        border_hover: rgb(border_hover),
        border_focus: rgb(border_focus),
        border_subtle: rgb(border_subtle),
        scrollbar_thumb: rgb(border),
        scrollbar_hover: rgb(border_hover),
        text_primary: rgb(text_primary),
        text_secondary: rgb(text_secondary),
        text_tertiary: rgb(text_tertiary),
        text_muted: rgb(text_muted),
        text_dimmed: rgb(text_dimmed),
        accent: rgb(accent),
        brand: rgb(brand),
        error: rgb(error),
        warning: rgb(warning),
        primary: rgb(primary),
        on_primary: rgb(on_primary),
        focus: rgb(focus),
        success: rgb(success),
        merged: rgb(merged),
        on_accent: rgb(on_accent),
        on_brand: rgb(on_brand),
        shadow: rgb(BLACK),
        highlight: rgb(WHITE),
        state_idle: rgb(state_idle),
        state_working: rgb(state_working),
        state_waiting: rgb(state_waiting),
        state_approval: rgb(state_approval),
        state_scheduled: rgb(state_scheduled),
        state_unknown: rgb(state_unknown),
        unread: base.unread,
        find: rgb(find),
        annotation: rgb(annotation),
        settle: rgb(settle),
        settle_ink: rgb(settle_ink),
        settle_ink_quiet: rgb(settle_ink_quiet),
    }
}

fn surface_rgb(tokens: &Tokens, name: &str) -> Rgb {
    match name {
        "bg_tile" => opaque(tokens.bg_tile),
        "bg_app" => opaque(tokens.bg_app),
        "bg_panel" => opaque(tokens.bg_panel),
        "bg_elevated" => opaque(tokens.bg_elevated),
        "bg_selected" => opaque(tokens.bg_selected),
        _ => opaque(tokens.bg_tile),
    }
}

fn overridden_surfaces(
    names: &[&'static str],
    tokens: &Tokens,
    explicit: &BTreeSet<&'static str>,
) -> Vec<(&'static str, Rgb)> {
    names
        .iter()
        .copied()
        .filter(|name| explicit.contains(name))
        .map(|name| (name, surface_rgb(tokens, name)))
        .collect()
}

fn calibrate_over_surfaces(
    fg: Rgb,
    surfaces: &[(&'static str, Rgb)],
    min_for: impl Fn(&str) -> f64,
) -> Rgb {
    let Some(&(first_name, first_bg)) = surfaces.first() else {
        return fg;
    };
    let prefers_light = prefers_light_foreground(first_bg);
    let dir = if prefers_light {
        ContrastDirection::Lighter
    } else {
        ContrastDirection::Darker
    };
    let mut out = ensure_contrast_in_direction(fg, first_bg, min_for(first_name), dir);
    for &(name, bg) in &surfaces[1..] {
        if prefers_light_foreground(bg) == prefers_light {
            out = ensure_contrast_in_direction(out, bg, min_for(name), dir);
        }
    }
    out
}

fn update_if_changed(slot: &mut rune::Color, next: Rgb) -> bool {
    let current = opaque(*slot);
    if next != current {
        *slot = rgb(next);
        true
    } else {
        false
    }
}

pub(super) fn apply_contrast_guardrails(tokens: &mut Tokens, explicit: &BTreeSet<&'static str>) {
    if explicit.is_empty() {
        return;
    }

    let all_surfaces = overridden_surfaces(
        &["bg_tile", "bg_app", "bg_panel", "bg_elevated"],
        tokens,
        explicit,
    );
    let main_surfaces = overridden_surfaces(&["bg_tile", "bg_app", "bg_panel"], tokens, explicit);
    let focus_surfaces = overridden_surfaces(
        &[
            "bg_tile",
            "bg_panel",
            "bg_elevated",
            "bg_selected",
            "bg_app",
        ],
        tokens,
        explicit,
    );
    let mark_surfaces =
        overridden_surfaces(&["bg_panel", "bg_selected", "bg_tile"], tokens, explicit);
    let primary_surfaces = overridden_surfaces(&["bg_tile", "bg_app"], tokens, explicit);

    let text_primary_min = if tokens.dark {
        TEXT_CONTRAST_DARK
    } else {
        TEXT_CONTRAST_LIGHT
    };

    if !all_surfaces.is_empty() {
        if !explicit.contains("text_primary") {
            let next =
                calibrate_over_surfaces(opaque(tokens.text_primary), &all_surfaces, |name| {
                    if name == "bg_elevated" {
                        ACCENT_CONTRAST
                    } else {
                        text_primary_min
                    }
                });
            update_if_changed(&mut tokens.text_primary, next);
        }
        if !explicit.contains("text_secondary") {
            let next =
                calibrate_over_surfaces(opaque(tokens.text_secondary), &all_surfaces, |_| {
                    ACCENT_CONTRAST
                });
            update_if_changed(&mut tokens.text_secondary, next);
        }
    }

    let mut accent_moved = false;
    let mut primary_moved = false;
    let mut brand_moved = false;

    if !main_surfaces.is_empty() {
        if !explicit.contains("text_tertiary") {
            let next =
                calibrate_over_surfaces(opaque(tokens.text_tertiary), &main_surfaces, |_| 4.5);
            update_if_changed(&mut tokens.text_tertiary, next);
        }
        if !explicit.contains("text_muted") {
            let next = calibrate_over_surfaces(opaque(tokens.text_muted), &main_surfaces, |_| 4.5);
            update_if_changed(&mut tokens.text_muted, next);
        }
        if !explicit.contains("accent") {
            let next =
                calibrate_over_surfaces(opaque(tokens.accent), &main_surfaces, |_| ACCENT_CONTRAST);
            accent_moved = update_if_changed(&mut tokens.accent, next);
        }
        if !explicit.contains("primary") {
            let next =
                calibrate_over_surfaces(opaque(tokens.primary), &main_surfaces, |_| FOCUS_CONTRAST);
            primary_moved = update_if_changed(&mut tokens.primary, next);
        }
        if !explicit.contains("brand") {
            let next =
                calibrate_over_surfaces(opaque(tokens.brand), &main_surfaces, |_| ACCENT_CONTRAST);
            brand_moved = update_if_changed(&mut tokens.brand, next);
        }
        if !explicit.contains("error") {
            let next =
                calibrate_over_surfaces(opaque(tokens.error), &main_surfaces, |_| ACCENT_CONTRAST);
            update_if_changed(&mut tokens.error, next);
        }
        if !explicit.contains("warning") {
            let next = calibrate_over_surfaces(opaque(tokens.warning), &main_surfaces, |_| {
                ACCENT_CONTRAST
            });
            update_if_changed(&mut tokens.warning, next);
        }
        if !explicit.contains("success") {
            let next = calibrate_over_surfaces(opaque(tokens.success), &main_surfaces, |_| {
                ACCENT_CONTRAST
            });
            update_if_changed(&mut tokens.success, next);
        }
    }

    if !primary_surfaces.is_empty() && !explicit.contains("text_dimmed") {
        let next = calibrate_over_surfaces(opaque(tokens.text_dimmed), &primary_surfaces, |_| {
            FOCUS_CONTRAST
        });
        update_if_changed(&mut tokens.text_dimmed, next);
    }

    if !focus_surfaces.is_empty() {
        if !explicit.contains("focus") {
            let next =
                calibrate_over_surfaces(opaque(tokens.focus), &focus_surfaces, |_| FOCUS_CONTRAST);
            update_if_changed(&mut tokens.focus, next);
        }
        if !explicit.contains("border_focus") {
            let next =
                calibrate_over_surfaces(opaque(tokens.border_focus), &focus_surfaces, |_| {
                    FOCUS_CONTRAST
                });
            update_if_changed(&mut tokens.border_focus, next);
        }
    }

    if !mark_surfaces.is_empty() {
        for (name, slot) in [
            ("state_idle", &mut tokens.state_idle),
            ("state_working", &mut tokens.state_working),
            ("state_waiting", &mut tokens.state_waiting),
            ("state_approval", &mut tokens.state_approval),
            ("state_scheduled", &mut tokens.state_scheduled),
            ("state_unknown", &mut tokens.state_unknown),
        ] {
            if !explicit.contains(name) {
                let next =
                    calibrate_over_surfaces(opaque(*slot), &mark_surfaces, |_| FOCUS_CONTRAST);
                update_if_changed(slot, next);
            }
        }
    }

    if (explicit.contains("accent") || accent_moved) && !explicit.contains("on_accent") {
        let next = ensure_contrast(
            opaque(tokens.on_accent),
            opaque(tokens.accent),
            ACCENT_CONTRAST,
        );
        update_if_changed(&mut tokens.on_accent, next);
    }
    if (explicit.contains("primary") || primary_moved) && !explicit.contains("on_primary") {
        let next = ensure_contrast(
            opaque(tokens.on_primary),
            opaque(tokens.primary),
            ACCENT_CONTRAST,
        );
        update_if_changed(&mut tokens.on_primary, next);
    }
    if (explicit.contains("brand") || brand_moved) && !explicit.contains("on_brand") {
        let next = ensure_contrast(
            opaque(tokens.on_brand),
            opaque(tokens.brand),
            ACCENT_CONTRAST,
        );
        update_if_changed(&mut tokens.on_brand, next);
    }
}

#[cfg(test)]
mod tests {
    use super::super::oklch::{
        ACCENT_CONTRAST, FOCUS_CONTRAST, TEXT_CONTRAST_DARK, TEXT_CONTRAST_LIGHT, contrast_ratio,
    };
    use super::super::{Rgb, SCHEMES, has_overrides, opaque, scheme_for, to_hex};
    use super::{SeedPalette, derive_ui_from_seed};

    struct SplitMix64(u64);

    impl SplitMix64 {
        fn next_u64(&mut self) -> u64 {
            self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
            let mut z = self.0;
            z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
            z ^ (z >> 31)
        }

        fn rgb(&mut self) -> Rgb {
            let v = self.next_u64();
            [
                (v & 0xff) as u8,
                ((v >> 8) & 0xff) as u8,
                ((v >> 16) & 0xff) as u8,
            ]
        }
    }

    fn assert_palette_meets_wcag(label: &str, t: crate::Tokens, dark: bool) {
        let tp_min = if dark {
            TEXT_CONTRAST_DARK
        } else {
            TEXT_CONTRAST_LIGHT
        };
        let cr = |a, b| contrast_ratio(opaque(a), opaque(b));

        assert!(
            cr(t.text_primary, t.bg_tile) >= tp_min,
            "{label}: text_primary/bg_tile = {:.2}",
            cr(t.text_primary, t.bg_tile)
        );
        assert!(
            cr(t.text_primary, t.bg_app) >= tp_min,
            "{label}: text_primary/bg_app = {:.2}",
            cr(t.text_primary, t.bg_app)
        );
        assert!(
            cr(t.text_primary, t.bg_panel) >= tp_min,
            "{label}: text_primary/bg_panel = {:.2}",
            cr(t.text_primary, t.bg_panel)
        );
        assert!(
            cr(t.text_primary, t.bg_elevated) >= ACCENT_CONTRAST,
            "{label}: text_primary/bg_elevated = {:.2}",
            cr(t.text_primary, t.bg_elevated)
        );
        assert!(cr(t.text_secondary, t.bg_tile) >= 5.5, "{label}");
        assert!(
            cr(t.text_secondary, t.bg_panel) >= ACCENT_CONTRAST,
            "{label}"
        );
        assert!(cr(t.text_tertiary, t.bg_tile) >= ACCENT_CONTRAST, "{label}");
        assert!(cr(t.text_tertiary, t.bg_panel) >= 4.5, "{label}");
        assert!(cr(t.text_muted, t.bg_tile) >= 4.5, "{label}");
        assert!(cr(t.text_muted, t.bg_panel) >= 4.5, "{label}");
        assert!(cr(t.text_dimmed, t.bg_tile) >= FOCUS_CONTRAST, "{label}");
        assert!(cr(t.text_dimmed, t.bg_panel) >= FOCUS_CONTRAST, "{label}");
        assert!(cr(t.accent, t.bg_tile) >= ACCENT_CONTRAST, "{label}");
        assert!(cr(t.accent, t.bg_panel) >= ACCENT_CONTRAST, "{label}");
        assert!(cr(t.brand, t.bg_tile) >= ACCENT_CONTRAST, "{label}");
        assert!(cr(t.brand, t.bg_panel) >= ACCENT_CONTRAST, "{label}");
        assert!(cr(t.on_accent, t.accent) >= ACCENT_CONTRAST, "{label}");
        assert!(cr(t.on_primary, t.primary) >= ACCENT_CONTRAST, "{label}");
        assert!(cr(t.on_brand, t.brand) >= ACCENT_CONTRAST, "{label}");
        assert!(cr(t.focus, t.bg_tile) >= FOCUS_CONTRAST, "{label}");
        assert!(cr(t.focus, t.bg_panel) >= FOCUS_CONTRAST, "{label}");
        assert!(cr(t.focus, t.bg_elevated) >= FOCUS_CONTRAST, "{label}");
        assert!(cr(t.focus, t.bg_selected) >= FOCUS_CONTRAST, "{label}");
        assert!(cr(t.border_focus, t.bg_tile) >= FOCUS_CONTRAST, "{label}");
        assert!(cr(t.error, t.bg_tile) >= ACCENT_CONTRAST, "{label}");
        assert!(cr(t.warning, t.bg_tile) >= ACCENT_CONTRAST, "{label}");
        assert!(cr(t.success, t.bg_tile) >= ACCENT_CONTRAST, "{label}");
        assert!(cr(t.merged, t.bg_tile) >= ACCENT_CONTRAST, "{label}");
        for state in [
            t.state_idle,
            t.state_working,
            t.state_waiting,
            t.state_approval,
            t.state_scheduled,
            t.state_unknown,
        ] {
            assert!(cr(state, t.bg_selected) >= FOCUS_CONTRAST, "{label}");
            assert!(cr(state, t.bg_panel) >= FOCUS_CONTRAST, "{label}");
        }
        assert!(cr(t.settle_ink, t.bg_tile) >= ACCENT_CONTRAST, "{label}");
        assert!(
            cr(t.settle_ink, t.bg_elevated) >= ACCENT_CONTRAST,
            "{label}"
        );
        assert!(
            cr(t.settle_ink_quiet, t.bg_tile) >= ACCENT_CONTRAST,
            "{label}"
        );
        assert!(
            cr(t.settle_ink_quiet, t.bg_elevated) >= ACCENT_CONTRAST,
            "{label}"
        );
    }

    #[test]
    fn shipped_schemes_stay_identical_when_overrides_empty_or_absent() {
        let noops = [
            "",
            "{}",
            r#"{"dark":{}}"#,
            r#"{"light":{}}"#,
            r#"{"dark":{"ui":{},"seed":{},"terminal":{}},"light":{"ui":{},"seed":{},"terminal":{}}}"#,
            r##"{"dark":{"seed":{"bg":"#14182080","accent":"red","ink":"+#12345"}}}"##,
        ];
        for scheme in SCHEMES.iter() {
            for overrides in noops {
                let resolved = scheme.with_overrides(overrides);
                assert_eq!(
                    resolved.dark.ui, scheme.dark.ui,
                    "{}: {overrides}",
                    scheme.id
                );
                assert_eq!(
                    resolved.light.ui, scheme.light.ui,
                    "{}: {overrides}",
                    scheme.id
                );
                assert_eq!(resolved.dark.terminal, scheme.dark.terminal);
                assert_eq!(resolved.light.terminal, scheme.light.terminal);
            }

            let light_only = scheme
                .with_overrides(r##"{"light":{"seed":{"bg":"#f4f6fa","accent":"#2563eb"}}}"##);
            assert_eq!(light_only.dark.ui, scheme.dark.ui);
            assert_eq!(light_only.dark.terminal, scheme.dark.terminal);

            let terminal_only =
                scheme.with_overrides(r##"{"dark":{"terminal":{"bg":"#112233"}}}"##);
            assert_eq!(terminal_only.dark.ui, scheme.dark.ui);
            assert_eq!(terminal_only.light.ui, scheme.light.ui);
        }
    }

    #[test]
    fn seed_derived_palettes_satisfy_wcag_thresholds_for_extreme_and_random_inputs() {
        let cases = [
            (
                "balanced-slate",
                r##"{"bg":"#141820","accent":"#5ecad6","ink":"#e8ecf2"}"##,
            ),
            (
                "neutral-alias",
                r##"{"neutral":"#f4f6fa","accent":"#2563eb"}"##,
            ),
            (
                "pure-black",
                r##"{"bg":"#000000","accent":"#00ff00","ink":"#000000"}"##,
            ),
            (
                "pure-white",
                r##"{"bg":"#ffffff","accent":"#ffff00","ink":"#ffffff"}"##,
            ),
            (
                "mid-grey",
                r##"{"bg":"#808080","accent":"#808080","ink":"#808080"}"##,
            ),
            (
                "neon",
                r##"{"bg":"#ff00ff","accent":"#00ffff","ink":"#ffff00","error":"#ff0000","warning":"#ffff00","success":"#00ff00","focus":"#0000ff"}"##,
            ),
            (
                "low-chroma-grey",
                r##"{"bg":"#1f1f1f","accent":"#666666","ink":"#333333"}"##,
            ),
            ("accent-only", r##"{"accent":"#ffeb3b"}"##),
            ("bg-only", r##"{"bg":"#102030"}"##),
        ];

        let base = scheme_for(Some("attn"));
        for (label, seed_json) in cases {
            for (mode, dark) in [("dark", true), ("light", false)] {
                let overrides = format!(r#"{{"{mode}":{{"seed":{seed_json}}}}}"#);
                assert!(has_overrides(&overrides), "{label} {mode}");
                let resolved = base.with_overrides(&overrides);
                assert_palette_meets_wcag(
                    &format!("{label} {mode}"),
                    resolved.colors(dark).ui,
                    dark,
                );
            }
        }

        let mut rng = SplitMix64(0x0003_5eed_0a77_beef);
        for i in 0..200 {
            let dark = i % 2 == 0;
            let seed = SeedPalette {
                bg: Some(rng.rgb()),
                accent: Some(rng.rgb()),
                ink: Some(rng.rgb()),
                ..SeedPalette::default()
            };
            let derived = derive_ui_from_seed(&seed, dark, &base.colors(dark).ui);
            assert_palette_meets_wcag(&format!("random-{i} dark={dark}"), derived, dark);
        }
    }

    #[test]
    fn seed_bg_takes_precedence_over_neutral_alias() {
        let base = scheme_for(Some("attn"));
        let via_bg = base.with_overrides(r##"{"dark":{"seed":{"bg":"#141820"}}}"##);
        let via_neutral = base.with_overrides(r##"{"dark":{"seed":{"neutral":"#141820"}}}"##);
        let both =
            base.with_overrides(r##"{"dark":{"seed":{"bg":"#141820","neutral":"#201414"}}}"##);

        assert_eq!(via_bg.dark.ui, via_neutral.dark.ui);
        assert_eq!(both.dark.ui, via_bg.dark.ui);
    }

    #[test]
    fn partial_ui_overrides_calibrate_unoverridden_dependents_and_preserve_explicit_values() {
        let base = scheme_for(Some("attn"));
        let cr = |a, b| contrast_ratio(opaque(a), opaque(b));

        let bright_yellow_light = base.with_overrides(r##"{"light":{"ui":{"accent":"#ffeb3b"}}}"##);
        let t = bright_yellow_light.light.ui;
        assert_eq!(to_hex(opaque(t.accent)), "#ffeb3b");
        assert!(
            cr(t.on_accent, t.accent) >= ACCENT_CONTRAST,
            "on_accent on #ffeb3b: {:.2}",
            cr(t.on_accent, t.accent)
        );

        let dark_navy_dark = base.with_overrides(r##"{"dark":{"ui":{"accent":"#1a237e"}}}"##);
        let t = dark_navy_dark.dark.ui;
        assert_eq!(to_hex(opaque(t.accent)), "#1a237e");
        assert!(cr(t.on_accent, t.accent) >= ACCENT_CONTRAST);

        let bright_primary_and_brand =
            base.with_overrides(r##"{"light":{"ui":{"primary":"#ffeb3b","brand":"#ffeb3b"}}}"##);
        let t = bright_primary_and_brand.light.ui;
        assert_eq!(to_hex(opaque(t.primary)), "#ffeb3b");
        assert_eq!(to_hex(opaque(t.brand)), "#ffeb3b");
        assert!(cr(t.on_primary, t.primary) >= ACCENT_CONTRAST);
        assert!(cr(t.on_brand, t.brand) >= ACCENT_CONTRAST);

        let near_white_panel_in_dark =
            base.with_overrides(r##"{"dark":{"ui":{"bg_panel":"#f5f5f5"}}}"##);
        let t = near_white_panel_in_dark.dark.ui;
        assert_eq!(to_hex(opaque(t.bg_panel)), "#f5f5f5");
        assert!(cr(t.text_primary, t.bg_panel) >= TEXT_CONTRAST_DARK);
        assert!(cr(t.text_secondary, t.bg_panel) >= ACCENT_CONTRAST);
        assert!(cr(t.text_muted, t.bg_panel) >= 4.5);
        assert!(cr(t.accent, t.bg_panel) >= ACCENT_CONTRAST);
        assert!(cr(t.brand, t.bg_panel) >= ACCENT_CONTRAST);
        assert!(cr(t.on_accent, t.accent) >= ACCENT_CONTRAST);
        assert!(cr(t.on_brand, t.brand) >= ACCENT_CONTRAST);
        assert!(cr(t.focus, t.bg_panel) >= FOCUS_CONTRAST);
        assert!(cr(t.border_focus, t.bg_panel) >= FOCUS_CONTRAST);
        for state in [
            t.state_idle,
            t.state_working,
            t.state_waiting,
            t.state_approval,
            t.state_scheduled,
            t.state_unknown,
        ] {
            assert!(cr(state, t.bg_panel) >= FOCUS_CONTRAST);
        }

        let dark_app_in_light = base.with_overrides(r##"{"light":{"ui":{"bg_app":"#0a0a0c"}}}"##);
        let t = dark_app_in_light.light.ui;
        assert_eq!(to_hex(opaque(t.bg_app)), "#0a0a0c");
        assert!(cr(t.text_primary, t.bg_app) >= TEXT_CONTRAST_LIGHT);
        assert!(cr(t.accent, t.bg_app) >= ACCENT_CONTRAST);
        assert!(cr(t.focus, t.bg_app) >= FOCUS_CONTRAST);

        let explicit_both = base.with_overrides(
            r##"{"light":{"ui":{"accent":"#ffeb3b","on_accent":"#ffffff","bg_tile":"#0a0a0c","text_primary":"#121216","state_working":"#111111"}}}"##,
        );
        let t = explicit_both.light.ui;
        assert_eq!(to_hex(opaque(t.accent)), "#ffeb3b");
        assert_eq!(to_hex(opaque(t.on_accent)), "#ffffff");
        assert_eq!(to_hex(opaque(t.bg_tile)), "#0a0a0c");
        assert_eq!(to_hex(opaque(t.text_primary)), "#121216");
        assert_eq!(to_hex(opaque(t.state_working)), "#111111");

        let seed_with_ui = base.with_overrides(
            r##"{"dark":{"seed":{"bg":"#141820","accent":"#5ecad6","ink":"#e8ecf2"},"ui":{"bg_panel":"#2a2b3c","accent":"#ffeb3b"}}}"##,
        );
        let t = seed_with_ui.dark.ui;
        assert_eq!(to_hex(opaque(t.bg_app)), "#141820");
        assert_eq!(to_hex(opaque(t.bg_panel)), "#2a2b3c");
        assert_eq!(to_hex(opaque(t.accent)), "#ffeb3b");
        assert!(cr(t.on_accent, t.accent) >= ACCENT_CONTRAST);
    }
}
