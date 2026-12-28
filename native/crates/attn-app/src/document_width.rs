//! How wide the text of a document runs: the daemon setting `document_width`.

use std::collections::BTreeMap;

pub(crate) const SETTING: &str = "document_width";
pub(crate) const NARROWEST: u16 = 320;
pub(crate) const WIDEST: u16 = 2000;
pub(crate) const DEFAULT: &str = "default";
const FULL: &str = "full";
const DEFAULT_POINTS: u16 = attn_ui::blocks::DOCUMENT as u16;

/// Every step by its name in the setting and on screen.
pub(crate) const STEPS: &[(&str, &str)] = &[
    ("narrow", "Narrow"),
    (DEFAULT, "Default"),
    ("wide", "Wide"),
    (FULL, "Full"),
];

fn points(step: &str) -> Option<u16> {
    match step {
        "narrow" => Some(440),
        DEFAULT | "" => Some(DEFAULT_POINTS),
        "wide" => Some(760),
        FULL => Some(u16::MAX),
        typed => typed
            .parse()
            .ok()
            .filter(|points| (NARROWEST..=WIDEST).contains(points)),
    }
}

fn stored(settings: &BTreeMap<String, String>) -> &str {
    settings.get(SETTING).map_or("", |value| value.trim())
}

/// The longest line the person chose, unless it is the default.
pub(crate) fn chosen(settings: &BTreeMap<String, String>) -> Option<u16> {
    points(stored(settings)).filter(|&points| points != DEFAULT_POINTS)
}

/// The step the setting stands on, or nothing while it holds a width of its own.
pub(crate) fn step(settings: &BTreeMap<String, String>) -> &'static str {
    let now = chosen(settings).unwrap_or(DEFAULT_POINTS);
    STEPS
        .iter()
        .find(|(step, _)| points(step) == Some(now))
        .map_or("", |(step, _)| step)
}

/// The setting in points, or nothing while the text takes the whole tile.
pub(crate) fn typed(settings: &BTreeMap<String, String>) -> String {
    match chosen(settings).unwrap_or(DEFAULT_POINTS) {
        u16::MAX => String::new(),
        points => points.to_string(),
    }
}

/// The width one `step` from the `typed` one, within the widths the setting takes. The whole
/// tile, which types nothing, steps from the widest.
pub(crate) fn stepped(typed: &str, step: i32, up: bool) -> String {
    let now = typed.trim().parse().unwrap_or(i32::from(WIDEST));
    let next = if up { now + step } else { now - step };
    next.clamp(NARROWEST.into(), WIDEST.into()).to_string()
}
