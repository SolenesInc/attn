use attn_protocol::ProfileErrorCode;
use attn_rt::golang::quote;
use attn_rt::golang::text::equal_fold;

use super::{
    DESKTOP_KIND_HOME, Desktop, Error, HOME_DESKTOP_LABEL, LAST_SHORTCUT_SLOT, Profile,
    shortcut_digit,
};

pub fn desktop_label(desktop: &Desktop, desktops: &[Desktop]) -> String {
    if desktop.kind == DESKTOP_KIND_HOME {
        return HOME_DESKTOP_LABEL.into();
    }
    match desktop.name.trim() {
        "" => format!("Desktop {}", desktop_number(desktop, desktops)),
        name => name.into(),
    }
}

/// Desktops without a slot count on from the last one, in their order.
fn desktop_number(desktop: &Desktop, desktops: &[Desktop]) -> i64 {
    if desktop.shortcut_slot != 0 {
        return desktop.shortcut_slot;
    }
    let mut number = LAST_SHORTCUT_SLOT;
    for entry in ordered_desktops(desktops) {
        if entry.shortcut_slot != 0 || entry.kind == DESKTOP_KIND_HOME {
            continue;
        }
        number += 1;
        if entry.id == desktop.id {
            break;
        }
    }
    number
}

fn ordered_desktops(desktops: &[Desktop]) -> Vec<&Desktop> {
    let mut ordered: Vec<&Desktop> = desktops.iter().collect();
    ordered.sort_by(|a, b| a.order_key.cmp(&b.order_key));
    ordered
}

/// The desktop of this profile that a digit, an id or a name means.
pub fn resolve_desktop_ref<'a>(
    profile: &Profile,
    desktops: &'a [Desktop],
    reference: &str,
) -> Result<&'a Desktop, Error> {
    let reference = reference.trim();
    let name = quote(&profile.name);
    let directory = || desktop_directory(profile, desktops);
    if reference.is_empty() {
        let directory = directory();
        return Err(Error::new(
            ProfileErrorCode::Invalid,
            format!(
                "empty desktop; pass a shortcut digit, a desktop name or a desktop id ({directory})"
            ),
        ));
    }
    if let Some(slot) = shortcut_digit(reference) {
        let holder = desktops.iter().find(|entry| entry.shortcut_slot == slot);
        return holder.ok_or_else(|| {
            let directory = directory();
            Error::new(
                ProfileErrorCode::NotFound,
                format!("no desktop holds shortcut {slot} in profile {name}; {directory}"),
            )
        });
    }
    if let Some(desktop) = desktops.iter().find(|entry| entry.id == reference) {
        return Ok(desktop);
    }
    let named = |entry: &&Desktop| equal_fold(&desktop_label(entry, desktops), reference);
    let matches: Vec<&Desktop> = desktops.iter().filter(named).collect();
    let reference = quote(reference);
    match matches[..] {
        [only] => Ok(only),
        [] => {
            let directory = directory();
            Err(Error::new(
                ProfileErrorCode::NotFound,
                format!("unknown desktop {reference} in profile {name}; {directory}"),
            ))
        }
        _ => {
            let entries = desktop_entries(&matches, desktops);
            Err(Error::new(
                ProfileErrorCode::Invalid,
                format!(
                    "desktop {reference} is ambiguous in profile {name}: {entries}; pass its digit or id"
                ),
            ))
        }
    }
}

pub fn desktop_directory(profile: &Profile, desktops: &[Desktop]) -> String {
    let entries = desktop_entries(&ordered_desktops(desktops), desktops);
    format!("desktops in profile {}: {entries}", quote(&profile.name))
}

fn desktop_entries(listed: &[&Desktop], desktops: &[Desktop]) -> String {
    let entries = listed.iter().map(|desktop| {
        let slot = match desktop.shortcut_slot {
            0 => "-".into(),
            slot => slot.to_string(),
        };
        format!(
            "{slot} {} ({})",
            desktop_label(desktop, desktops),
            desktop.id
        )
    });
    entries.collect::<Vec<_>>().join(", ")
}
