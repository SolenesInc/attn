//! How wide the tables, pictures, diagrams and code of a document run: the daemon setting
//! `document_block_width`.

use std::collections::BTreeMap;

pub(crate) const SETTING: &str = "document_block_width";
pub(crate) const NARROWEST: u16 = 320;
pub(crate) const WIDEST: u16 = 4000;
const FULL: &str = "full";

/// Every step by its name in the setting and on screen.
pub(crate) const STEPS: &[(&str, &str)] = &[
    ("narrow", "Narrow"),
    ("medium", "Medium"),
    ("wide", "Wide"),
    (FULL, "Full"),
];

fn points(value: &str) -> Option<u16> {
    match value {
        "narrow" => Some(800),
        "medium" => Some(1200),
        "wide" => Some(1600),
        typed => typed
            .parse()
            .ok()
            .filter(|points| (NARROWEST..=WIDEST).contains(points)),
    }
}

/// The points the person chose, or nothing while these blocks take the whole tile.
pub(crate) fn chosen(settings: &BTreeMap<String, String>) -> Option<u16> {
    points(settings.get(SETTING)?.trim())
}

/// The step the setting stands on, or nothing while it holds a width of its own.
pub(crate) fn step(settings: &BTreeMap<String, String>) -> &'static str {
    let now = chosen(settings);
    STEPS
        .iter()
        .find(|(step, _)| points(step) == now)
        .map_or("", |(step, _)| step)
}

/// The setting in points, or nothing while these blocks take the whole tile.
pub(crate) fn typed(settings: &BTreeMap<String, String>) -> String {
    chosen(settings).map_or_else(String::new, |points| points.to_string())
}

/// The width one `step` from the `typed` one, within the widths the setting takes. The whole
/// tile, which types nothing, steps from the widest.
pub(crate) fn stepped(typed: &str, step: i32, up: bool) -> String {
    let now = typed.trim().parse().unwrap_or(i32::from(WIDEST));
    let next = if up { now + step } else { now - step };
    next.clamp(NARROWEST.into(), WIDEST.into()).to_string()
}
