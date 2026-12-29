use std::collections::BTreeMap;
use std::io::ErrorKind;
use std::os::unix::fs::PermissionsExt;

use attn_rt::files::Fs;
use attn_rt::golang::filepath::{self, Walk};
use attn_rt::golang::text::{PathError, os_error};
use serde::{Deserialize, Serialize};

use crate::notebook::{frontmatter, hash};

pub const SKILLS_DIR: &str = "skills";

pub const SKILL_FILE: &str = "SKILL.md";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SkillFile {
    pub content: Vec<u8>,
    pub executable: bool,
}

/// The files of a skill by their path in its folder.
pub type SkillFiles = BTreeMap<String, SkillFile>;

/// A file of a kept version, whose content attn keeps once by its hash.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeptFile {
    pub path: String,
    pub hash: String,
    pub executable: bool,
}

/// A copy that attn keeps of a skill. One without files says that the skill was removed.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SkillVersion {
    pub skill: String,
    pub version: i64,
    pub title: String,
    pub files: Vec<KeptFile>,
    pub restored_from: Option<i64>,
    pub saved_at: String,
}

/// What the top of a SKILL.md says, and the steps below it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SkillText {
    /// The name that the user sees. The folder's name when the file gives none.
    pub title: String,
    pub description: String,
    pub steps: String,
}

/// What a folder of a skill holds now.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Found {
    Skill(SkillText, SkillFiles),
    /// Why attn cannot take the folder as a skill.
    Unreadable(String),
    Nothing,
}

fn is_name(name: &str) -> bool {
    let is_part = |part: &str| {
        !part.is_empty()
            && part
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
    };
    name.len() <= 64 && name.split('-').all(is_part)
}

fn split(text: &str) -> Option<(&str, &str)> {
    let rest = text.strip_prefix("---")?;
    let rest = rest.strip_prefix("\r\n").or(rest.strip_prefix('\n'))?;
    let mut at = 0;
    for line in rest.split_inclusive('\n') {
        if line.trim_end() == "---" {
            return Some((&rest[..at], &rest[at + line.len()..]));
        }
        at += line.len();
    }
    None
}

/// Reads the text of the SKILL.md in the folder `name`.
pub fn parse_skill(name: &str, text: &str) -> Result<SkillText, String> {
    if !is_name(name) {
        return Err(format!(
            "the folder {name} needs a name of at most 64 lowercase letters, digits and single hyphens"
        ));
    }
    let (top, steps) = split(text)
        .ok_or_else(|| format!("{SKILL_FILE} does not start with lines between --- and ---"))?;
    let (fields, nested) = frontmatter::decode_with_nested(top)
        .map_err(|err| format!("the lines at the top of {SKILL_FILE} cannot be read: {err}"))?;
    let given = |field: Option<&Option<String>>| {
        let text = field.cloned().flatten().unwrap_or_default();
        text.split_whitespace().collect::<Vec<_>>().join(" ")
    };
    let named = given(fields.get("name"));
    if named != name {
        return Err(format!(
            "{SKILL_FILE} has the name \"{named}\", and its folder is {name}"
        ));
    }
    let description = given(fields.get("description"));
    if description.is_empty() {
        return Err(format!("{SKILL_FILE} has no description"));
    }
    let title = given(nested.get("metadata").and_then(|held| held.get("title")));
    Ok(SkillText {
        title: if title.is_empty() { named } else { title },
        description,
        steps: steps.trim().to_owned(),
    })
}

/// Whether a path belongs to a skill. A name that starts with a dot does not, nor does a copy that an editor leaves.
fn part_of_skill(path: &str) -> bool {
    path.split('/').all(|part| {
        !(part.starts_with('.')
            || part.ends_with('~')
            || part.starts_with('#') && part.ends_with('#'))
    })
}

/// Reads the files of a skill, which may hold `limit` bytes. None are there when the folder is not.
pub fn read_files(fs: &Fs, folder: &str, limit: u64) -> Result<SkillFiles, String> {
    let (mut files, mut size) = (SkillFiles::new(), 0_u64);
    filepath::walk_dir(fs, folder, &mut |at, entry| {
        let path = filepath::rel(folder, at)?;
        let unreadable =
            |err: &PathError| format!("attn cannot read {path}: {}", os_error(&err.err));
        let kind = match entry {
            Ok(kind) => kind,
            Err(err) if err.err.kind() == ErrorKind::NotFound => return Ok(Walk::On),
            Err(err) => return Err(unreadable(&err)),
        };
        if at != folder && !part_of_skill(&path) {
            return Ok(if kind.is_dir() {
                Walk::PastDir
            } else {
                Walk::On
            });
        }
        if kind.is_dir() {
            return Ok(Walk::On);
        }
        if !kind.is_file() {
            return Err(format!(
                "{path} is a link, and attn keeps only files and folders"
            ));
        }
        let read = fs.symlink_metadata(at).and_then(|info| {
            size = size.saturating_add(info.len());
            let content = if size > limit {
                Vec::new()
            } else {
                fs.read(at)?
            };
            Ok((info.permissions().mode() & 0o111 != 0, content))
        });
        match read {
            Ok(_) if size > limit => Err(format!("its files hold more than {limit} bytes")),
            Ok((executable, content)) => {
                files.insert(
                    path,
                    SkillFile {
                        content,
                        executable,
                    },
                );
                Ok(Walk::On)
            }
            Err(err) if err.kind() == ErrorKind::NotFound => Ok(Walk::On),
            Err(err) => Err(unreadable(&PathError::new("open", at, err))),
        }
    })?;
    Ok(files)
}

/// Reads the skill in `folder`, whose files may hold `limit` bytes.
pub fn read_skill(fs: &Fs, folder: &str, limit: u64) -> Found {
    match fs.symlink_metadata(folder) {
        Ok(info) if info.is_dir() => {}
        Ok(_) => return Found::Unreadable("it is not a folder".into()),
        Err(err) if err.kind() == ErrorKind::NotFound => return Found::Nothing,
        Err(err) => return Found::Unreadable(format!("attn cannot read it: {}", os_error(&err))),
    }
    let files = match read_files(fs, folder, limit) {
        Ok(files) if files.is_empty() => return Found::Nothing,
        Ok(files) => files,
        Err(why) => return Found::Unreadable(why),
    };
    let Some(held) = files.get(SKILL_FILE) else {
        return Found::Unreadable(format!("it has no {SKILL_FILE}"));
    };
    let Ok(text) = std::str::from_utf8(&held.content) else {
        return Found::Unreadable(format!("{SKILL_FILE} is not text"));
    };
    match parse_skill(filepath::base(folder), text) {
        Ok(text) => Found::Skill(text, files),
        Err(why) => Found::Unreadable(why),
    }
}

/// The files as a version keeps them, in the order of their paths.
pub fn kept_files(files: &SkillFiles) -> Vec<KeptFile> {
    let kept = files.iter().map(|(path, file)| KeptFile {
        path: path.clone(),
        hash: hash(&file.content),
        executable: file.executable,
    });
    kept.collect()
}

/// Makes `folder` hold the files `with` in place of the files `held`. What is no part of the skill stays.
pub fn write_skill(
    fs: &Fs,
    folder: &str,
    held: &SkillFiles,
    with: &SkillFiles,
) -> Result<(), PathError> {
    for path in held.keys().filter(|path| !with.contains_key(*path)) {
        let gone = filepath::join(&[folder, path]);
        match fs.remove_file(&gone) {
            Err(err) if err.kind() != ErrorKind::NotFound => {
                return Err(PathError::new("remove", &gone, err));
            }
            _ => {}
        }
        let mut above = filepath::dir(&gone);
        while above.len() >= folder.len() && fs.remove_dir(&above).is_ok() {
            above = filepath::dir(&above);
        }
    }
    for (path, file) in with
        .iter()
        .filter(|(path, file)| held.get(*path) != Some(file))
    {
        let at = filepath::join(&[folder, path]);
        filepath::mkdir_all(fs, &filepath::dir(&at), 0o755)?;
        let mode = if file.executable { 0o755 } else { 0o644 };
        fs.write(&at, &file.content, mode)
            .and_then(|()| fs.set_permissions(&at, std::fs::Permissions::from_mode(mode)))
            .map_err(|err| PathError::new("open", &at, err))?;
    }
    Ok(())
}

/// The skills in the folder that holds them, by name. None when attn cannot tell which there are.
pub fn read_skills(fs: &Fs, dir: &str, limit: u64) -> Option<Vec<(String, Found)>> {
    let held = match fs.list(dir) {
        Ok(held) => held,
        Err(err) if err.kind() == ErrorKind::NotFound => Vec::new(),
        Err(_) => return None,
    };
    let names = held.iter().filter_map(|path| path.file_name()?.to_str());
    let mut found: Vec<_> = names
        .filter(|name| part_of_skill(name))
        .filter(|name| {
            fs.metadata(filepath::join(&[dir, name]))
                .is_ok_and(|info| info.is_dir())
        })
        .map(|name| {
            let folder = filepath::join(&[dir, name]);
            (name.to_owned(), read_skill(fs, &folder, limit))
        })
        .collect();
    found.retain(|(_, found)| *found != Found::Nothing);
    found.sort_by(|(one, _), (other, _)| one.cmp(other));
    Some(found)
}
