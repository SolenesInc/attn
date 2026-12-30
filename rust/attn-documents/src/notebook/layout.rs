use attn_rt::golang::filepath;
use attn_rt::golang::quote;
use attn_rt::golang::text::to_lower;

pub const FILE_INDEX: &str = "index.md";
pub const FILE_LOG: &str = "log.md";

pub const DIR_JOURNAL: &str = "journal";
pub const DIR_KNOWLEDGE: &str = "knowledge";

const MACHINE_DIR: &str = ".attn";

pub fn default_root(home: &str, instance: &str) -> String {
    let base = filepath::join(&[home, "attn-notebook"]);
    match to_lower(instance.trim()).as_str() {
        "" | "default" => base,
        instance => format!("{base}-{instance}"),
    }
}

pub fn folder_key(home_path: &str) -> String {
    super::hash(home_path.as_bytes())[..8].to_owned()
}

pub fn copy_name(home_path: &str) -> String {
    to_lower(filepath::base(home_path))
        .chars()
        .map(|c| match c {
            'a'..='z' | '0'..='9' | '.' | '_' | '-' => c,
            _ => '-',
        })
        .collect()
}

pub fn outpost_copy_root(base: &str, name: &str, key: &str) -> String {
    format!("{base}-{name}-{key}")
}

pub fn seed_files_dir(root: &str, seed_id: &str) -> String {
    filepath::join(&[root, "seeds", seed_id])
}

/// Named by the profile, because several can share the default Notebook.
pub fn profile_instructions_file(root: &str, profile_id: &str) -> String {
    filepath::join(&[root, "profiles", profile_id, "INSTRUCTIONS.md"])
}

pub fn seed_file_transfers_dir(root: &str) -> String {
    filepath::join(&[root, MACHINE_DIR, "seed-artifact-transfers"])
}

pub fn is_note_ext(path: &str) -> bool {
    let lower = to_lower(path);
    lower.ends_with(".md") || lower.ends_with(".attndoc")
}

pub fn clean_path(path: &str) -> Result<String, String> {
    let trimmed = path.trim();
    if trimmed.is_empty() {
        return Err("notebook: empty path".to_owned());
    }
    let rel = below_root(trimmed);
    if rel.is_empty() {
        return Err(format!("notebook: {} is the root, not a file", quote(path)));
    }
    if !is_note_ext(&rel) {
        return Err(format!(
            "notebook: {} must be a .md or .attndoc file",
            quote(path)
        ));
    }
    if rel.split('/').any(|part| part.starts_with('.')) {
        return Err(format!(
            "notebook: {} has a dotfile/dotdir segment",
            quote(path)
        ));
    }
    Ok(rel)
}

/// The path from a root that it cannot climb out of.
pub(crate) fn below_root(path: &str) -> String {
    let rooted = format!("/{}", path.strip_prefix('/').unwrap_or(path));
    filepath::clean(&rooted)[1..].to_owned()
}

pub(super) fn scaffold_dirs() -> Vec<String> {
    let below = PARA_INDEXES
        .iter()
        .map(|(dir, _)| format!("{DIR_KNOWLEDGE}/{dir}"));
    [DIR_JOURNAL, DIR_KNOWLEDGE]
        .map(str::to_owned)
        .into_iter()
        .chain(below)
        .collect()
}

pub(super) fn scaffold_files() -> Vec<(String, &'static str)> {
    let below = PARA_INDEXES
        .iter()
        .map(|&(dir, content)| (format!("{DIR_KNOWLEDGE}/{dir}/{FILE_INDEX}"), content));
    [
        (FILE_INDEX.to_owned(), INDEX),
        (FILE_LOG.to_owned(), LOG),
        (format!("{DIR_KNOWLEDGE}/{FILE_INDEX}"), KNOWLEDGE_INDEX),
    ]
    .into_iter()
    .chain(below)
    .collect()
}

const INDEX: &str = r#"# Notebook

A durable, instance-wide markdown bundle — the journal attn writes on your behalf
and the knowledge base the chief of staff maintains. It outlives any single
agent and is yours to read, edit, and sync.

- `journal/` — dated narrative of what was done, newest entries appended per day.
- `knowledge/` — the PARA-organized knowledge base (projects, areas, resources, archive).
- `log.md` — global change history, newest first.

This is one OKF bundle (Open Knowledge Format): every note carries a `type`
frontmatter field, and links are root-absolute markdown, e.g.
[an area note](/knowledge/areas/example.md) — not wikilinks.

<!-- okf_version: 0.1 -->
"#;

const LOG: &str = r#"# Log

Change history, newest first.
"#;

const KNOWLEDGE_INDEX: &str = r#"# Knowledge base

The chief of staff's durable knowledge, organized by the PARA method (the
directory axis) with an OKF `type` on every note (the frontmatter axis).

- `projects/` — bounded efforts with an end (one folder per project/epic).
- `areas/` — ongoing responsibilities and subsystems, with no end.
- `resources/` — reference material worth keeping.
- `archive/` — finished or inactive items, moved here when a project closes.

Every note is grounded — carry resolvable `sources:` (journal anchors
or URLs), never paraphrase alone.
"#;

const PARA_INDEXES: [(&str, &str); 4] = [
    (
        "projects",
        "# Projects\n\nBounded efforts with an end. One folder per project or epic; a\nproject's `index.md` links the plot that tracks it with\n`resource: attn:seed/<plot-id>`.\n",
    ),
    (
        "areas",
        "# Areas\n\nOngoing responsibilities and subsystems, with no end. Durable knowledge\npromoted out of finished projects lands here.\n",
    ),
    (
        "resources",
        "# Resources\n\nReference material worth keeping across projects and areas.\n",
    ),
    (
        "archive",
        "# Archive\n\nFinished or inactive items. A project folder is moved here when its\nplot is harvested.\n",
    ),
];
