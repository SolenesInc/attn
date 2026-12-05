use super::Rgb;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Oklch {
    pub l: f64,
    pub c: f64,
    pub h: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ContrastDirection {
    Auto,
    Lighter,
    Darker,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct NeutralSurfaces {
    pub bg_app: Rgb,
    pub bg_tile: Rgb,
    pub bg_input: Rgb,
    pub bg_panel: Rgb,
    pub bg_elevated: Rgb,
    pub bg_button: Rgb,
    pub bg_selected: Rgb,
    pub border_subtle: Rgb,
    pub border: Rgb,
    pub border_hover: Rgb,
    pub border_focus_base: Rgb,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct HueTones {
    pub accent: Rgb,
    pub brand: Rgb,
    pub focus: Rgb,
}

pub(super) const TEXT_CONTRAST_DARK: f64 = 6.2;
pub(super) const TEXT_CONTRAST_LIGHT: f64 = 7.0;
pub(super) const ACCENT_CONTRAST: f64 = 4.6;
pub(super) const FOCUS_CONTRAST: f64 = 3.1;

pub(super) const WHITE: Rgb = [255, 255, 255];
pub(super) const BLACK: Rgb = [0, 0, 0];

const GAMUT_SEARCH_STEPS: usize = 24;
const CONTRAST_SEARCH_STEPS: usize = 24;

pub(super) fn clamp(v: f64, min: f64, max: f64) -> f64 {
    if min > max { min } else { v.clamp(min, max) }
}

pub(super) fn normalize_hue(h: f64) -> f64 {
    let wrapped = h.rem_euclid(360.0);
    if wrapped >= 360.0 { 0.0 } else { wrapped }
}

pub(super) fn hue_distance(a: f64, b: f64) -> f64 {
    let diff = (normalize_hue(a) - normalize_hue(b)).abs();
    if diff > 180.0 { 360.0 - diff } else { diff }
}

pub(super) fn srgb_to_linear(c: f64) -> f64 {
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

pub(super) fn linear_to_srgb(c: f64) -> f64 {
    if c <= 0.0031308 {
        c * 12.92
    } else {
        1.055 * c.powf(1.0 / 2.4) - 0.055
    }
}

pub(super) fn srgb_to_oklch(r: f64, g: f64, b: f64) -> Oklch {
    let lr = srgb_to_linear(r);
    let lg = srgb_to_linear(g);
    let lb = srgb_to_linear(b);

    let l_ = 0.4122214708 * lr + 0.5363325363 * lg + 0.0514459929 * lb;
    let m_ = 0.2119034982 * lr + 0.6806995451 * lg + 0.1073969566 * lb;
    let s_ = 0.0883024619 * lr + 0.2817188376 * lg + 0.6299787005 * lb;

    let l = l_.cbrt();
    let m = m_.cbrt();
    let s = s_.cbrt();

    let ok_l = 0.2104542553 * l + 0.793617785 * m - 0.0040720468 * s;
    let a = 1.9779984951 * l - 2.428592205 * m + 0.4505937099 * s;
    let b_ok = 0.0259040371 * l + 0.7827717662 * m - 0.808675766 * s;

    let c = a.hypot(b_ok);
    let h = normalize_hue(b_ok.atan2(a).to_degrees());

    Oklch { l: ok_l, c, h }
}

pub(super) fn oklch_to_srgb(oklch: Oklch) -> [f64; 3] {
    let rad = oklch.h.to_radians();
    let a = oklch.c * rad.cos();
    let b = oklch.c * rad.sin();

    let l = oklch.l + 0.3963377774 * a + 0.2158037573 * b;
    let m = oklch.l - 0.1055613458 * a - 0.0638541728 * b;
    let s = oklch.l - 0.0894841775 * a - 1.291485548 * b;

    let l3 = l * l * l;
    let m3 = m * m * m;
    let s3 = s * s * s;

    let lr = 4.0767416621 * l3 - 3.3077115913 * m3 + 0.2309699292 * s3;
    let lg = -1.2684380046 * l3 + 2.6097574011 * m3 - 0.3413193965 * s3;
    let lb = -0.0041960863 * l3 - 0.7034186147 * m3 + 1.707614701 * s3;

    [linear_to_srgb(lr), linear_to_srgb(lg), linear_to_srgb(lb)]
}

pub(super) fn rgb_to_oklch([r, g, b]: Rgb) -> Oklch {
    srgb_to_oklch(r as f64 / 255.0, g as f64 / 255.0, b as f64 / 255.0)
}

pub(super) fn in_srgb_gamut([r, g, b]: [f64; 3]) -> bool {
    (0.0..=1.0).contains(&r) && (0.0..=1.0).contains(&g) && (0.0..=1.0).contains(&b)
}

pub(super) fn fit_oklch_exact(l: f64, c: f64, h: f64) -> Oklch {
    let base = Oklch {
        l: clamp(l, 0.0, 1.0),
        c: c.max(0.0),
        h: normalize_hue(h),
    };
    if in_srgb_gamut(oklch_to_srgb(base)) {
        return base;
    }

    let mut lo = 0.0;
    let mut hi = base.c;
    for _ in 0..GAMUT_SEARCH_STEPS {
        let mid = (lo + hi) * 0.5;
        if in_srgb_gamut(oklch_to_srgb(Oklch { c: mid, ..base })) {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    Oklch { c: lo, ..base }
}

pub(super) fn oklch_to_rgb_exact(oklch: Oklch) -> Rgb {
    let [r, g, b] = oklch_to_srgb(fit_oklch_exact(oklch.l, oklch.c, oklch.h));
    let byte = |v: f64| (clamp(v, 0.0, 1.0) * 255.0).round() as u8;
    [byte(r), byte(g), byte(b)]
}

pub(super) fn relative_luminance([r, g, b]: Rgb) -> f64 {
    0.2126 * srgb_to_linear(r as f64 / 255.0)
        + 0.7152 * srgb_to_linear(g as f64 / 255.0)
        + 0.0722 * srgb_to_linear(b as f64 / 255.0)
}

pub(super) fn contrast_ratio(fg: Rgb, bg: Rgb) -> f64 {
    let a = relative_luminance(fg);
    let b = relative_luminance(bg);
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

pub(super) fn prefers_light_foreground(bg: Rgb) -> bool {
    contrast_ratio(WHITE, bg) >= contrast_ratio(BLACK, bg)
}

pub(super) fn ensure_contrast(fg: Rgb, bg: Rgb, min_ratio: f64) -> Rgb {
    ensure_contrast_in_direction(fg, bg, min_ratio, ContrastDirection::Auto)
}

pub(super) fn ensure_contrast_in_direction(
    fg: Rgb,
    bg: Rgb,
    min_ratio: f64,
    direction: ContrastDirection,
) -> Rgb {
    if contrast_ratio(fg, bg) >= min_ratio {
        return fg;
    }

    let base = rgb_to_oklch(fg);
    let go_lighter = match direction {
        ContrastDirection::Lighter => true,
        ContrastDirection::Darker => false,
        ContrastDirection::Auto => prefers_light_foreground(bg),
    };

    let extreme = if go_lighter { WHITE } else { BLACK };
    if contrast_ratio(extreme, bg) < min_ratio {
        return extreme;
    }

    let (mut lo, mut hi) = if go_lighter {
        (base.l, 1.0)
    } else {
        (0.0, base.l)
    };

    for _ in 0..CONTRAST_SEARCH_STEPS {
        let mid = (lo + hi) * 0.5;
        let candidate = oklch_to_rgb_exact(Oklch { l: mid, ..base });
        let passes = contrast_ratio(candidate, bg) >= min_ratio;
        if go_lighter {
            if passes {
                hi = mid;
            } else {
                lo = mid;
            }
        } else if passes {
            lo = mid;
        } else {
            hi = mid;
        }
    }

    oklch_to_rgb_exact(Oklch {
        l: if go_lighter { hi } else { lo },
        ..base
    })
}

pub(super) fn mix_oklch(a: Rgb, b: Rgb, t: f64) -> Rgb {
    let c1 = rgb_to_oklch(a);
    let c2 = rgb_to_oklch(b);
    let delta = ((c2.h - c1.h).rem_euclid(360.0) + 180.0).rem_euclid(360.0) - 180.0;
    oklch_to_rgb_exact(Oklch {
        l: c1.l + (c2.l - c1.l) * t,
        c: c1.c + (c2.c - c1.c) * t,
        h: c1.h + delta * t,
    })
}

pub(super) fn shift_oklch(rgb: Rgb, dl: f64, c_mul: f64, dh: f64) -> Rgb {
    let base = rgb_to_oklch(rgb);
    oklch_to_rgb_exact(Oklch {
        l: base.l + dl,
        c: base.c * c_mul,
        h: base.h + dh,
    })
}

pub(super) fn distinct_hue_seed(
    candidate: Rgb,
    reference: Rgb,
    min_distance: f64,
    fallback_shift: f64,
) -> Rgb {
    if hue_distance(rgb_to_oklch(candidate).h, rgb_to_oklch(reference).h) >= min_distance {
        return candidate;
    }
    shift_oklch(candidate, 0.0, 1.0, fallback_shift)
}

pub(super) fn derive_neutral_surfaces(neutral: Rgb, ink: Rgb, dark: bool) -> NeutralSurfaces {
    let n = rgb_to_oklch(neutral);
    let k = rgb_to_oklch(ink);
    let hue = if n.c >= 0.004 {
        n.h
    } else if k.c >= 0.004 {
        k.h
    } else {
        0.0
    };
    let base_c = if n.c >= 0.004 {
        n.c.min(0.062)
    } else {
        (k.c * 0.25).min(0.008)
    };

    if dark {
        let l1100 = clamp(n.l, 0.0, 0.36);
        let pure_black = l1100 < 0.06;
        let l1200 = if pure_black {
            0.0
        } else {
            (l1100 - 0.052).max(0.08)
        };
        let span = clamp(0.475 - l1100, 0.13, 0.275);
        let l1000 = if pure_black {
            0.165
        } else {
            l1100 + span * 0.21
        };
        let l900 = if pure_black {
            0.215
        } else {
            l1100 + span * 0.38
        };
        let l800 = if pure_black {
            0.275
        } else {
            l1100 + span * 0.56
        };
        let l700 = if pure_black { 0.375 } else { l1100 + span };
        let l100 = clamp(k.l, 0.86, 0.985);
        let l600 = l700 + (l100 - l700) * 0.26;

        let step = |l: f64, chroma_scale: f64| {
            oklch_to_rgb_exact(Oklch {
                l,
                c: base_c * chroma_scale,
                h: hue,
            })
        };
        let bg_tile = step(l1100, 1.0);
        let bg_elevated = step(l1000, 1.0);
        let bg_selected = step(l800, 1.0);
        return NeutralSurfaces {
            bg_app: bg_tile,
            bg_tile,
            bg_input: step(l1200, 0.88),
            bg_panel: mix_oklch(bg_tile, bg_elevated, 0.5),
            bg_elevated,
            bg_button: step(l900, 1.0),
            bg_selected,
            border_subtle: bg_elevated,
            border: bg_selected,
            border_hover: step(l700, 1.0),
            border_focus_base: step(l600, 0.55),
        };
    }

    let l50 = clamp(n.l, 0.87, 1.0);
    let l100 = l50 - 0.022;
    let l200 = l50 - 0.048;
    let l300 = l50 - 0.072;
    let l400 = l50 - 0.118;
    let l800 = clamp(k.l, 0.16, 0.28) + 0.15;
    let mid_span = l400 - l800;
    let l500 = l400 - mid_span * 0.20;
    let l600 = l400 - mid_span * 0.46;

    let step = |l: f64, chroma_scale: f64| {
        oklch_to_rgb_exact(Oklch {
            l,
            c: (base_c * chroma_scale).min(0.072),
            h: hue,
        })
    };
    let bg_tile = step(l50, 1.0);
    let bg_button = step(l300, 1.28);
    let bg_selected = step(l400, 1.28);
    NeutralSurfaces {
        bg_app: bg_tile,
        bg_tile,
        bg_input: bg_tile,
        bg_panel: step(l100, 1.14),
        bg_elevated: step(l200, 1.24),
        bg_button,
        bg_selected,
        border_subtle: bg_button,
        border: bg_selected,
        border_hover: step(l500, 0.85),
        border_focus_base: step(l600, 0.85),
    }
}

pub(super) fn derive_hue_tones(seed: Rgb, dark: bool, bg_base: Rgb, monochrome: bool) -> HueTones {
    let base = rgb_to_oklch(seed);
    let mono = monochrome && base.c < 0.025;
    let chroma = if mono {
        base.c
    } else {
        clamp(base.c, 0.075, 0.22)
    };
    let h = base.h;

    if dark {
        let bg_base_l = rgb_to_oklch(bg_base).l;
        let raw_accent = oklch_to_rgb_exact(Oklch {
            l: clamp(base.l, 0.73, 0.82),
            c: (chroma * 0.88).min(0.185),
            h,
        });
        let accent = ensure_contrast_in_direction(
            raw_accent,
            bg_base,
            TEXT_CONTRAST_DARK,
            ContrastDirection::Lighter,
        );
        let badge_ground = oklch_to_rgb_exact(Oklch {
            l: clamp(bg_base_l + 0.035, 0.2, 0.31),
            c: if mono {
                chroma * 0.42
            } else {
                clamp(chroma * 0.42, 0.035, 0.072)
            },
            h,
        });
        let raw_brand = oklch_to_rgb_exact(Oklch {
            l: 0.67,
            c: (chroma * 1.02).min(0.2),
            h,
        });
        let over_badge =
            ensure_contrast_in_direction(raw_brand, badge_ground, 5.2, ContrastDirection::Lighter);
        let brand =
            ensure_contrast_in_direction(over_badge, bg_base, 5.0, ContrastDirection::Lighter);
        return HueTones {
            accent,
            brand,
            focus: accent,
        };
    }

    let raw_focus = oklch_to_rgb_exact(Oklch {
        l: 0.67,
        c: (chroma * 1.02).min(0.2),
        h,
    });
    let focus = ensure_contrast_in_direction(
        raw_focus,
        bg_base,
        FOCUS_CONTRAST,
        ContrastDirection::Darker,
    );
    let raw_accent = oklch_to_rgb_exact(Oklch {
        l: clamp(base.l, 0.48, 0.55),
        c: (chroma * 1.12).min(0.235),
        h,
    });
    let accent = ensure_contrast_in_direction(
        raw_accent,
        bg_base,
        ACCENT_CONTRAST,
        ContrastDirection::Darker,
    );
    let l_accent = rgb_to_oklch(accent).l;
    let raw_brand = oklch_to_rgb_exact(Oklch {
        l: (l_accent - 0.055).max(0.36),
        c: (chroma * 1.14).min(0.24),
        h,
    });
    let brand = ensure_contrast_in_direction(raw_brand, bg_base, 5.5, ContrastDirection::Darker);
    HueTones {
        accent,
        brand,
        focus,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct SplitMix64(u64);

    impl SplitMix64 {
        fn next_u64(&mut self) -> u64 {
            self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
            let mut z = self.0;
            z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
            z ^ (z >> 31)
        }

        fn f64_range(&mut self, lo: f64, hi: f64) -> f64 {
            let unit = (self.next_u64() >> 11) as f64 / ((1u64 << 53) as f64);
            lo + (hi - lo) * unit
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

    #[test]
    fn oklch_round_trip_preserves_srgb_cube() {
        for r in (0u8..=255).step_by(17) {
            for g in (0u8..=255).step_by(17) {
                for b in (0u8..=255).step_by(17) {
                    let sr = r as f64 / 255.0;
                    let sg = g as f64 / 255.0;
                    let sb = b as f64 / 255.0;
                    let oklch = srgb_to_oklch(sr, sg, sb);
                    let [rr, rg, rb] = oklch_to_srgb(oklch);
                    assert!(
                        (rr - sr).abs() < 2e-6 && (rg - sg).abs() < 2e-6 && (rb - sb).abs() < 2e-6,
                        "round-trip drift for ({r},{g},{b}): got ({rr},{rg},{rb})"
                    );
                    assert_eq!(
                        oklch_to_rgb_exact(rgb_to_oklch([r, g, b])),
                        [r, g, b],
                        "8-bit round-trip mismatch for ({r},{g},{b})"
                    );
                }
            }
        }
    }

    #[test]
    fn fit_oklch_exact_always_stays_in_gamut_and_preserves_in_gamut_chroma() {
        let check = |l: f64, c: f64, h: f64| {
            let want_l = clamp(l, 0.0, 1.0);
            let want_c = c.max(0.0);
            let want_h = normalize_hue(h);
            let orig = Oklch {
                l: want_l,
                c: want_c,
                h: want_h,
            };
            let fitted = fit_oklch_exact(l, c, h);
            assert!(
                in_srgb_gamut(oklch_to_srgb(fitted)),
                "fitted {fitted:?} fell outside sRGB gamut"
            );
            assert_eq!(fitted.l, want_l);
            assert_eq!(fitted.h, want_h);
            if in_srgb_gamut(oklch_to_srgb(orig)) {
                assert_eq!(
                    fitted.c, want_c,
                    "in-gamut chroma changed for {orig:?}: got {fitted:?}"
                );
            } else {
                assert!(fitted.c <= want_c);
                let nudged = Oklch {
                    c: (fitted.c + 1e-4).min(want_c),
                    ..fitted
                };
                assert!(
                    !in_srgb_gamut(oklch_to_srgb(nudged)),
                    "binary search stopped too early for {orig:?}: {fitted:?}"
                );
            }
        };

        for li in 0..=20 {
            let l = li as f64 / 20.0;
            for c in [-0.1, 0.0, 0.04, 0.12, 0.22, 0.35, 0.55] {
                for hi in (0..360).step_by(15) {
                    check(l, c, hi as f64);
                }
            }
        }

        let mut rng = SplitMix64(0x0001_0a77_5eed_cafe);
        for _ in 0..1000 {
            let l = rng.f64_range(-0.2, 1.2);
            let c = rng.f64_range(-0.1, 0.7);
            let h = rng.f64_range(-720.0, 720.0);
            check(l, c, h);
        }
    }

    #[test]
    fn contrast_ratio_matches_wcag_references() {
        assert!((contrast_ratio(WHITE, BLACK) - 21.0).abs() < 1e-6);
        assert!((contrast_ratio(BLACK, WHITE) - 21.0).abs() < 1e-6);
        assert!((contrast_ratio([120, 45, 200], [120, 45, 200]) - 1.0).abs() < 1e-6);
        let mid = contrast_ratio([0x76, 0x76, 0x76], WHITE);
        assert!(mid > 4.53 && mid < 4.55, "expected ~4.54, got {mid}");
        let blue = contrast_ratio([0, 0, 255], WHITE);
        assert!(blue > 8.58 && blue < 8.60, "expected ~8.59, got {blue}");
    }

    #[test]
    fn ensure_contrast_reaches_target_across_dark_light_and_midtone_backgrounds() {
        let backgrounds: &[Rgb] = &[
            [0x00, 0x00, 0x00],
            [0x09, 0x09, 0x0c],
            [0x14, 0x18, 0x20],
            [0x30, 0x34, 0x46],
            [0x75, 0x75, 0x75],
            [0x76, 0x76, 0x76],
            [0x80, 0x80, 0x80],
            [0xcc, 0x00, 0xaa],
            [0x00, 0x88, 0x77],
            [0xff, 0xeb, 0x3b],
            [0x1d, 0x4e, 0xd8],
            [0xd6, 0xd8, 0xdf],
            [0xf3, 0xf3, 0xf5],
            [0xff, 0xff, 0xff],
        ];
        let foregrounds: &[Rgb] = &[
            [0x00, 0x00, 0x00],
            [0x22, 0x22, 0x28],
            [0x80, 0x80, 0x80],
            [0xff, 0x00, 0x00],
            [0x00, 0xff, 0x00],
            [0x00, 0x00, 0xff],
            [0x5e, 0xca, 0xd6],
            [0xb0, 0x8c, 0xff],
            [0xff, 0xeb, 0x3b],
            [0xff, 0xff, 0xff],
        ];
        let targets = [
            FOCUS_CONTRAST,
            ACCENT_CONTRAST,
            TEXT_CONTRAST_DARK,
            TEXT_CONTRAST_LIGHT,
        ];
        let check = |fg: Rgb, bg: Rgb, target: f64| {
            let max_possible = contrast_ratio(WHITE, bg).max(contrast_ratio(BLACK, bg));
            let result = ensure_contrast(fg, bg, target);
            if contrast_ratio(fg, bg) >= target {
                assert_eq!(result, fg);
                return;
            }
            let achieved = contrast_ratio(result, bg);
            let expected = target.min(max_possible);
            assert!(
                achieved + 1e-6 >= expected,
                "ensure_contrast({fg:?}, {bg:?}, {target}) -> {result:?} gave {achieved:.3}, want >= {expected:.3}"
            );
        };

        for &bg in backgrounds {
            for &fg in foregrounds {
                for target in targets {
                    check(fg, bg, target);
                }
            }
        }

        let mut rng = SplitMix64(0x0002_0a77_c0a7_5eed);
        for i in 0..500 {
            let fg = rng.rgb();
            let bg = rng.rgb();
            let target = targets[i % targets.len()];
            check(fg, bg, target);
        }
    }
}
