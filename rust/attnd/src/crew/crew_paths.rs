use attn_foundation::config::{self, canonical_runtime_path};
use attn_garden::crew::{HANDOFFS_DIR_NAME, HOMES_DIR_NAME, Member};
use attn_rt::docstore::DocError;
use attn_rt::files::{self, Fs};
use attn_rt::golang::text::{PathError, os_error};
use attn_rt::golang::{filepath, quote};

use super::members::{RosterError, undeclared};
use crate::daemon::Daemon;

fn path_within(root: &str, target: &str) -> bool {
    filepath::rel(root, target).is_ok_and(|way| way != ".." && !way.starts_with("../"))
}

fn resolved_crew_root(fs: &Fs, data_root: &str) -> Result<String, String> {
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

fn is_instance_dir(name: &str) -> bool {
    name == ".attn" || name.starts_with(".attn-")
}

fn way_below(home: &str, target: &str) -> Option<String> {
    let way = filepath::rel(home, target).ok()?;
    (way != "." && way != ".." && !way.starts_with("../")).then_some(way)
}

/// The crew root of an attn instance in the user's home that holds the target, or empty.
fn instance_crew_root_containing(fs: &Fs, user_home: &str, target: &str) -> String {
    if user_home.trim().is_empty() || target.trim().is_empty() {
        return String::new();
    }
    let (Ok(mut home), Ok(mut target)) = (filepath::abs(user_home), filepath::abs(target)) else {
        return String::new();
    };
    let mut way = way_below(&home, &target);
    if way.is_none() {
        let resolved = canonical_runtime_path(fs, &home)
            .and_then(|home| Ok((home, canonical_runtime_path(fs, &target)?)));
        let Ok(resolved) = resolved else {
            return String::new();
        };
        (home, target) = resolved;
        way = way_below(&home, &target);
    }
    let way = way.unwrap_or_default();
    let mut parts = way.split('/');
    match (parts.next(), parts.next()) {
        (Some(instance), Some(HOMES_DIR_NAME)) if is_instance_dir(instance) => {
            filepath::join(&[&home, instance, HOMES_DIR_NAME])
        }
        _ => linked_instance_crew_root_containing(fs, user_home, &target),
    }
}

/// As `instance_crew_root_containing`, for an instance whose crew root is a link to elsewhere.
fn linked_instance_crew_root_containing(fs: &Fs, user_home: &str, target: &str) -> String {
    let Ok(target) = canonical_runtime_path(fs, target) else {
        return String::new();
    };
    let entries = match target.is_empty() {
        true => Vec::new(),
        false => fs.read_dir(user_home).unwrap_or_default(),
    };
    let names = entries
        .iter()
        .map(|entry| entry.file_name().to_string_lossy().into_owned());
    let mut roots = names
        .filter(|name| is_instance_dir(name))
        .map(|name| filepath::join(&[user_home, &name, HOMES_DIR_NAME]));
    let holds = |stored: &String| {
        canonical_runtime_path(fs, stored).is_ok_and(|root| path_within(&root, &target))
    };
    roots.find(holds).unwrap_or_default()
}

fn absolute_crew_dir(dir: &str) -> Result<String, String> {
    let dir = dir.trim();
    if dir.is_empty() {
        return Ok(String::new());
    }
    let dir = match (dir.strip_prefix('~'), config::user_home_dir()) {
        (Some(below), Some(home)) => filepath::join(&[&home, below]),
        _ => dir.into(),
    };
    filepath::abs(&dir).map_err(|err| format!("{dir} is not a usable path: {}", os_error(&err)))
}

fn resolve_crew_dir(fs: &Fs, dir: &str) -> Result<String, String> {
    let absolute = absolute_crew_dir(dir)?;
    if absolute.is_empty() {
        return Ok(absolute);
    }
    match fs.metadata(&absolute) {
        Err(_) => Err(format!("{absolute} is not there")),
        Ok(info) if !info.is_dir() => Err(format!("{absolute} is not a directory")),
        Ok(_) => Ok(absolute),
    }
}

/// The folder as an absolute path, refused when it is in the crew root of another instance.
pub fn resolve_crew_work_dir(fs: &Fs, data_root: &str, dir: &str) -> Result<String, String> {
    let quoted = quote(dir);
    let user_home = config::user_home_dir().ok_or_else(|| {
        format!(
            "resolve the user home while checking crew directory {quoted}: $HOME is not defined"
        )
    })?;
    let original = absolute_crew_dir(dir)?;
    if original.is_empty() {
        return Ok(original);
    }
    let resolved = canonical_runtime_path(fs, &original)
        .map_err(|err| format!("resolve crew directory {quoted}: {err}"))?;
    let mut stored = instance_crew_root_containing(fs, &user_home, &original);
    if stored.is_empty() {
        stored = instance_crew_root_containing(fs, &user_home, &resolved);
    }
    if stored.is_empty() {
        return Ok(original);
    }
    let foreign = canonical_runtime_path(fs, &stored)
        .map_err(|err| format!("resolve foreign crew root {}: {err}", quote(&stored)))?;
    let own = resolved_crew_root(fs, data_root)?;
    if foreign == own {
        return Ok(original);
    }
    let (own, shown) = (quote(&own), quote(&foreign));
    Err(match stored == foreign {
        true => format!(
            "refusing crew directory {quoted}: it resolves inside another instance's crew root {shown}; this daemon's crew root is {own}"
        ),
        false => format!(
            "refusing crew directory {quoted}: it is inside another instance's crew root {}, which resolves to {shown}; this daemon's crew root is {own}",
            quote(&stored)
        ),
    })
}

/// As `resolve_crew_work_dir`, for a folder that is to be recorded and so has to be there.
#[expect(dead_code, reason = "the settings of a member are not converted")]
pub fn resolve_crew_recorded_dir(fs: &Fs, data_root: &str, dir: &str) -> Result<String, String> {
    let resolved = resolve_crew_dir(fs, dir)?;
    match resolved.is_empty() {
        true => Ok(resolved),
        false => resolve_crew_work_dir(fs, data_root, &resolved),
    }
}

#[expect(dead_code, reason = "no member starts yet")]
pub fn validate_crew_work_dirs(fs: &Fs, data_root: &str, member: &Member) -> Result<(), String> {
    resolve_crew_work_dir(fs, data_root, &member.cwd)
        .map_err(|err| format!("{}'s cwd: {err}", member.name))?;
    validate_crew_awareness_dirs(fs, data_root, member)
}

#[expect(dead_code, reason = "no member starts yet")]
pub fn validate_crew_awareness_dirs(
    fs: &Fs,
    data_root: &str,
    member: &Member,
) -> Result<(), String> {
    for dir in &member.awareness_dirs {
        resolve_crew_work_dir(fs, data_root, dir)
            .map_err(|err| format!("{}'s awareness directory: {err}", member.name))?;
    }
    Ok(())
}

impl Daemon {
    /// The folder where the session's plugin starts, which for a member may not be in another instance's crew.
    #[expect(dead_code, reason = "no launch by a plugin is converted")]
    pub async fn validate_crew_bound_launch_dir(
        &self,
        session: &str,
        dir: &str,
    ) -> Result<String, RosterError> {
        let roster = match self.read_crew_members().await {
            Err(err) if undeclared(&err) => return Ok(dir.into()),
            read => read?,
        };
        let mut members = roster.members.into_iter();
        let Some(member) = members.find(|member| member.binding_session == session) else {
            return Ok(dir.into());
        };
        let (data_root, dir) = (self.data_root_text(), dir.to_string());
        let resolved = files::outside(move |fs| resolve_crew_work_dir(fs, &data_root, &dir)).await;
        resolved.map_err(|err| {
            DocError::Other(format!("{}'s plugin launch directory: {err}", member.name)).into()
        })
    }
}
