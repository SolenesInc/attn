use std::collections::HashSet;

use attn_foundation::shortid;
use attn_protocol::go_values::{
    MAX_BED_NAME_CHARS, MAX_BED_NOTE_CHARS, MAX_PULSE_CHARS, REFUSAL_INVALID_INPUT, REFUSAL_LIMIT,
};
use attn_rt::docstore::Schema;
use attn_rt::gojson::{self, from_json, is_default, to_json};
use attn_rt::golang::text::{equal_fold, is_digit, is_letter, to_lower};
use attn_rt::golang::{self, filepath, quote};

use super::{PlotTree, Refusable, Seed, chars, cut_slug, parent_of, refuse, schema};

pub const COLLECTION_BEDS: &str = "beds";
pub const MAX_BED_REPOS: usize = 32;

const BED_ID_PREFIX: &str = "b-";
const RESERVED_BED_NAMES: [&str; 3] = ["all", "unassigned", "automations"];

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Bed {
    pub id: String,
    pub profile_id: String,
    pub name: String,
    pub slug: String,
    pub note: String,
    pub repositories: BedRepositories,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct BedRepositories {
    pub names: Vec<String>,
    pub paths: Vec<RepoPath>,
}

from_json! {
    #[derive(Clone, PartialEq, serde::Serialize)]
    pub struct RepoPath {
        pub path: String,
        pub machine: String,
    }

    #[derive(serde::Serialize)]
    struct StoredBed {
        id: String,
        profile_id: String,
        name: String,
        slug: String,
        #[serde(skip_serializing_if = "is_default")]
        note: String,
        #[serde(skip_serializing_if = "is_default")]
        repos: Vec<String>,
        #[serde(skip_serializing_if = "is_default")]
        repo_paths: Vec<RepoPath>,
    }
}
to_json!(RepoPath, StoredBed);

pub fn beds_schema() -> Schema {
    schema(
        COLLECTION_BEDS,
        &[("profile_id", "string"), ("slug", "string")],
        &[],
    )
}

pub fn new_bed_id() -> String {
    shortid::new(BED_ID_PREFIX)
}

impl Bed {
    pub fn encode(&self) -> serde_json::Result<String> {
        let bed = self.clone();
        golang::json(&StoredBed {
            id: bed.id,
            profile_id: bed.profile_id,
            name: bed.name,
            slug: bed.slug,
            note: bed.note,
            repos: bed.repositories.names,
            repo_paths: bed.repositories.paths,
        })
    }

    pub fn decode(body: &[u8]) -> Result<Bed, String> {
        let bed: StoredBed = gojson::parse(body)
            .map_err(|err| format!("this bed's stored body is not readable: {err}"))?;
        Ok(Bed {
            id: bed.id,
            profile_id: bed.profile_id,
            name: bed.name,
            slug: bed.slug,
            note: bed.note,
            repositories: BedRepositories {
                names: bed.repos,
                paths: bed.repo_paths,
            },
        })
    }
}

pub fn bed_slug(name: &str) -> String {
    let name = to_lower(name.trim());
    let words = name.split(|c| !is_letter(c) && !is_digit(c));
    let words: Vec<&str> = words.filter(|word| !word.is_empty()).collect();
    match cut_slug(words.join("-"), MAX_BED_NAME_CHARS) {
        slug if slug.is_empty() => "bed".into(),
        slug => slug,
    }
}

pub fn validate_bed_name(raw: &str) -> Refusable<&str> {
    let name = raw.trim();
    if name.is_empty() {
        return refuse(
            REFUSAL_INVALID_INPUT,
            "a bed needs a name: {attn seed bed add \"<name>\"}",
        );
    }
    if name.contains(['\n', '\r']) {
        return refuse(REFUSAL_INVALID_INPUT, "a bed name must be one line");
    }
    let length = chars(name);
    if length > MAX_BED_NAME_CHARS {
        return refuse(
            REFUSAL_LIMIT,
            format!("that bed name is {length} characters and the limit is {MAX_BED_NAME_CHARS}"),
        );
    }
    if RESERVED_BED_NAMES.contains(&&to_lower(name)[..])
        || RESERVED_BED_NAMES.contains(&&bed_slug(name)[..])
    {
        return refuse(
            REFUSAL_INVALID_INPUT,
            format!(
                "{} is a reserved garden view name; choose another bed name",
                quote(name)
            ),
        );
    }
    Ok(name)
}

pub fn validate_bed_note(raw: &str) -> Refusable<&str> {
    let note = raw.trim();
    if note.contains(['\n', '\r']) {
        return refuse(REFUSAL_INVALID_INPUT, "a bed note must be one line");
    }
    let length = chars(note);
    if length > MAX_BED_NOTE_CHARS {
        return refuse(
            REFUSAL_LIMIT,
            format!("that bed note is {length} characters and the limit is {MAX_BED_NOTE_CHARS}"),
        );
    }
    Ok(note)
}

pub fn validate_bed_repo(entry: &str) -> Refusable<&str> {
    let entry = entry.trim();
    if entry.is_empty() {
        return refuse(REFUSAL_INVALID_INPUT, "a bed repo cannot be empty");
    }
    if entry.contains(['\n', '\r']) {
        return refuse(REFUSAL_INVALID_INPUT, "a bed repo must be one line");
    }
    Ok(entry)
}

pub fn find_bed<'a>(beds: &'a [Bed], reference: &str) -> Option<&'a Bed> {
    let reference = reference.trim();
    if reference.is_empty() {
        return None;
    }
    let by_id = beds.iter().find(|bed| bed.id == reference);
    let by_name = || beds.iter().find(|bed| equal_fold(&bed.name, reference));
    let by_slug = || beds.iter().find(|bed| equal_fold(&bed.slug, reference));
    by_id.or_else(by_name).or_else(by_slug)
}

/// The bed whose path into the repository is the longest, else the one that names its folder. The lower id wins a tie.
pub fn match_bed_for_repo<'a>(
    beds: &'a [Bed],
    repo_path: &str,
    path_matches: impl Fn(&RepoPath) -> bool,
) -> Option<&'a Bed> {
    let repo_path = repo_path.trim();
    if repo_path.is_empty() {
        return None;
    }
    let mut by_path: Option<(usize, &Bed)> = None;
    for bed in beds {
        for target in &bed.repositories.paths {
            let closer = by_path.is_none_or(|(longest, held)| {
                target.path.len() > longest || target.path.len() == longest && bed.id < held.id
            });
            if closer && path_matches(target) {
                by_path = Some((target.path.len(), bed));
            }
        }
    }
    if let Some((_, bed)) = by_path {
        return Some(bed);
    }
    let folder = filepath::base(repo_path);
    if folder == "." || folder == "/" {
        return None;
    }
    let named = beds.iter().filter(|bed| {
        let names = &bed.repositories.names;
        !bed.id.is_empty() && names.iter().any(|name| equal_fold(name, folder))
    });
    named.min_by(|a, b| a.id.cmp(&b.id))
}

/// A seed of a plot is in the bed of the plot's root.
pub fn effective_bed_id<'a>(seed: &'a Seed, plots: &'a PlotTree) -> &'a str {
    let mut root = seed;
    let mut seen = HashSet::from([&seed.id[..]]);
    while let Some(parent) = parent_of(root) {
        let Some(parent) = plots.seed(parent) else {
            break;
        };
        if !seen.insert(&parent.id) {
            break;
        }
        root = parent;
    }
    &root.bed_id
}

pub fn validate_pulse(raw: &str) -> Refusable<&str> {
    let text = raw.trim();
    if text.is_empty() {
        return refuse(
            REFUSAL_INVALID_INPUT,
            "a pulse needs one line saying where the work stands: {attn seed pulse <id> -m \"<one-line status>\"}",
        );
    }
    if text.contains(['\n', '\r']) {
        return refuse(
            REFUSAL_INVALID_INPUT,
            "a pulse is one line; put longer detail on the log with {attn seed note <id> -m \"…\"}",
        );
    }
    let length = chars(text);
    if length > MAX_PULSE_CHARS {
        return refuse(
            REFUSAL_LIMIT,
            format!(
                "that pulse is {length} characters and the limit is {MAX_PULSE_CHARS}; put longer detail on the log with {{attn seed note <id> -m \"…\"}}"
            ),
        );
    }
    Ok(text)
}
