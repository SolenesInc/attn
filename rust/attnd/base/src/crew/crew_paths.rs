use attn_foundation::config;
use attn_foundation::config::canonical_runtime_path;
use attn_garden::crew::{HANDOFFS_DIR_NAME, HOMES_DIR_NAME, Member};
use attn_rt::files::Fs;
use attn_rt::golang::text::PathError;
use attn_rt::golang::{filepath, quote};

pub fn path_within(root: &str, target: &str) -> bool {
    filepath::rel(root, target).is_ok_and(|way| way != ".." && !way.starts_with("../"))
}

pub fn resolved_crew_root(fs: &Fs, data_root: &str) -> Result<String, String> {
    canonical_runtime_path(fs, &filepath::join(&[data_root, HOMES_DIR_NAME]))
        .map_err(|err| format!("resolve this daemon's crew root: {err}"))
}

/// Refuses a member whose home or charter is not there, or leads out of where homes may be.
pub fn require_crew_files(fs: &Fs, data_root: &str, member: &Member) -> Result<(), String> {
    let name = &member.name;
    let home = crew_home_fence(fs, data_root, member)?;
    for stored in [member.home_dir(data_root), member.charter_path(data_root)] {
        let resolved = canonical_runtime_path(fs, &stored)
            .map_err(|err| format!("resolve {name}'s crew file {}: {err}", quote(&stored)))?;
        if !path_within(&home, &resolved) {
            return Err(format!(
                "refusing crew member {name}: {} resolves outside {} through a symlink",
                quote(&stored),
                quote(&home)
            ));
        }
        fs.metadata(&stored).map_err(|err| {
            let err = PathError::new("stat", &stored, err);
            format!("{name}'s crew file {stored} is unavailable: {err}")
        })?;
    }
    Ok(())
}

fn crew_home_fence(fs: &Fs, data_root: &str, member: &Member) -> Result<String, String> {
    if member.in_data_dir() {
        return resolved_crew_root(fs, data_root);
    }
    let (name, home) = (&member.name, &member.home);
    config::require_within_harness(fs, &format!("{name}'s crew home"), home)?;
    canonical_runtime_path(fs, home)
        .map_err(|err| format!("resolve {name}'s home {}: {err}", quote(home)))
}

pub fn validate_crew_letter_path(
    fs: &Fs,
    data_root: &str,
    member: &Member,
    letter_path: &str,
) -> Result<(), String> {
    let name = &member.name;
    let handoffs = validate_crew_handoffs_dir(fs, data_root, member)?;
    let root = canonical_runtime_path(fs, &handoffs)
        .map_err(|err| format!("resolve {name}'s handoffs root {}: {err}", quote(&handoffs)))?;
    let letter = canonical_runtime_path(fs, letter_path)
        .map_err(|err| format!("resolve {name}'s letter path {}: {err}", quote(letter_path)))?;
    if !filepath::is_abs(letter_path) || !path_within(&root, &letter) {
        return Err(format!(
            "refusing crew member {name}: letter path {} is outside this member's handoffs root {}; a symlink leaves the member home",
            quote(letter_path),
            quote(&root)
        ));
    }
    Ok(())
}

pub fn validate_crew_handoffs_dir(
    fs: &Fs,
    data_root: &str,
    member: &Member,
) -> Result<String, String> {
    require_crew_files(fs, data_root, member)?;
    let (name, stored_home) = (&member.name, member.home_dir(data_root));
    let home = canonical_runtime_path(fs, &stored_home)
        .map_err(|err| format!("resolve {name}'s home {}: {err}", quote(&stored_home)))?;
    let stored = filepath::join(&[&stored_home, HANDOFFS_DIR_NAME]);
    let resolved = canonical_runtime_path(fs, &stored).map_err(|err| {
        format!(
            "resolve {name}'s handoffs directory {}: {err}",
            quote(&stored)
        )
    })?;
    if !path_within(&home, &resolved) {
        return Err(format!(
            "refusing crew member {name}: handoffs directory {} resolves outside this member's home {}; a symlink leaves the member home",
            quote(&stored),
            quote(&home)
        ));
    }
    Ok(stored)
}
