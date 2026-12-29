use std::collections::BTreeMap;
use std::io::ErrorKind;
use std::ops::RangeFrom;
use std::os::unix::fs::PermissionsExt;

use attn_rt::files::Fs;
use attn_rt::golang::filepath::{self, Walk};
use attn_rt::golang::text::{PathError, os_error};
use serde::{Deserialize, Serialize};
use unicode_normalization::UnicodeNormalization;
use unicode_normalization::char::is_combining_mark;

use crate::notebook::frontmatter::{self, Frontmatter, Nested};
use crate::notebook::hash;

pub const SKILLS_DIR: &str = "skills";

pub const SKILL_FILE: &str = "SKILL.md";

/// Leaves room for a number in the 64 characters that a name can have.
const NEW_NAME_LENGTH: usize = 60;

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
    pub description: String,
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
    /// Why attn cannot take the folder as a skill, and its files where those can be read.
    Unreadable(String, SkillFiles),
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

/// Agents write text with a colon in it without quotes, which YAML refuses, so such a line is then read as it stands.
fn decode_top(top: &str) -> Result<(Frontmatter, Nested), String> {
    frontmatter::decode_with_nested(top).or_else(|refused| {
        let lines: Vec<String> = top.lines().map(quoted_when_it_has_a_colon).collect();
        frontmatter::decode_with_nested(&lines.join("\n")).map_err(|_| refused)
    })
}

fn quoted_when_it_has_a_colon(line: &str) -> String {
    match line.split_once(": ") {
        Some((field, value))
            if (value.contains(": ") || value.trim_end().ends_with(':'))
                && !value.starts_with(['"', '\'', '[', '{']) =>
        {
            format!("{field}: {}", serde_json::Value::from(value.trim_end()))
        }
        _ => line.to_owned(),
    }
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
    let (fields, nested) = decode_top(top)
        .map_err(|err| format!("the lines at the top of {SKILL_FILE} cannot be read: {err}"))?;
    let given = |field: Option<&Option<String>>| {
        let text = field.cloned().flatten().unwrap_or_default();
        text.split_whitespace().collect::<Vec<_>>().join(" ")
    };
    let description = given(fields.get("description"));
    if description.is_empty() {
        return Err(format!("{SKILL_FILE} has no description"));
    }
    let title = given(nested.get("metadata").and_then(|held| held.get("title")));
    Ok(SkillText {
        title: if title.is_empty() {
            name.to_owned()
        } else {
            title
        },
        description,
        steps: steps.trim().to_owned(),
    })
}

/// A folder name for a new skill with that title that is not in `taken`.
pub fn skill_name(title: &str, taken: &[String]) -> String {
    let plain: String = title.nfkd().filter(|c| !is_combining_mark(*c)).collect();
    let lower = plain.to_lowercase();
    let words = lower.split(|c: char| !c.is_ascii_alphanumeric());
    let mut base = String::new();
    for word in words.filter(|word| !word.is_empty()) {
        let longer = if base.is_empty() {
            word.to_owned()
        } else {
            format!("{base}-{word}")
        };
        if longer.len() > NEW_NAME_LENGTH {
            break;
        }
        base = longer;
    }
    if base.is_empty() {
        base = "skill".into();
    }
    let numbered = (2..).map(|n| format!("{base}-{n}"));
    let mut names = std::iter::once(base.clone()).chain(numbered);
    names.find(|name| !taken.contains(name)).unwrap_or(base)
}

/// The text of a new SKILL.md in the folder `name`.
pub fn new_skill_text(name: &str, says: &SkillText) -> Result<String, String> {
    edited_skill_text(
        name,
        &format!("---\nname: {name}\ndescription:\n---\n"),
        says,
    )
}

/// The text of the SKILL.md in the folder `name`, changed so that it says `says`. Every other line at its top stays.
pub fn edited_skill_text(name: &str, text: &str, says: &SkillText) -> Result<String, String> {
    let (top, _) = split(text).ok_or("its top cannot be read")?;
    let mut lines: Vec<String> = top.lines().map(str::to_owned).collect();
    set_field(&mut lines, 0.., "", "description", &says.description);
    let metadata = lines
        .iter()
        .position(|line| starts_field(line, "", "metadata"));
    let above = metadata.unwrap_or_else(|| {
        lines.push("metadata:".into());
        lines.len() - 1
    });
    let indent = lines.get(above + 1).map_or("", |line| indent_of(line));
    let indent = if indent.is_empty() { "  " } else { indent }.to_owned();
    set_field(&mut lines, above + 1.., &indent, "title", &says.title);
    let steps = says.steps.trim();
    let edited = format!("---\n{}\n---\n\n{steps}\n", lines.join("\n"));
    let same = parse_skill(name, &edited).is_ok_and(|read| {
        read.title == says.title && read.description == says.description && read.steps == steps
    });
    if !same || !keeps_other_fields(top, &lines.join("\n")) {
        return Err(format!(
            "the lines at the top of {SKILL_FILE} are written in a way that attn cannot change"
        ));
    }
    Ok(edited)
}

fn indent_of(line: &str) -> &str {
    &line[..line.len() - line.trim_start().len()]
}

fn starts_field(line: &str, indent: &str, field: &str) -> bool {
    let rest = line
        .strip_prefix(indent)
        .and_then(|rest| rest.strip_prefix(field));
    rest.is_some_and(|rest| rest.starts_with(':'))
}

/// Puts one line in place of the lines of a field, or first in `within` when the field is not there.
fn set_field(
    lines: &mut Vec<String>,
    within: RangeFrom<usize>,
    indent: &str,
    field: &str,
    value: &str,
) {
    let ends = |line: &String| !line.trim().is_empty() && indent_of(line).len() < indent.len();
    let from = within.start;
    let block = lines[from..]
        .iter()
        .position(ends)
        .map_or(lines.len(), |n| from + n);
    let at = lines[from..block]
        .iter()
        .position(|line| starts_field(line, indent, field));
    let next = |at: usize| {
        let goes_on =
            |line: &&String| line.trim().is_empty() || indent_of(line).len() > indent.len();
        at + 1 + lines[at + 1..].iter().take_while(goes_on).count()
    };
    let replaced = at.map_or(from..from, |at| from + at..next(from + at));
    lines.splice(replaced, [format!("{indent}{field}: {}", scalar(value))]);
}

/// The value as one line of YAML, without quotes when it reads the same.
fn scalar(value: &str) -> String {
    let read = frontmatter::decode(&format!("a: {value}")).ok();
    let plain = read.and_then(|mut read| read.remove("a").flatten());
    if plain.as_deref() == Some(value) {
        return value.to_owned();
    }
    serde_json::Value::from(value).to_string()
}

fn keeps_other_fields(before: &str, after: &str) -> bool {
    let others = |top: &str| {
        let (mut fields, mut nested) = decode_top(top).ok()?;
        fields.remove("description");
        fields.remove("metadata");
        nested.entry("metadata".into()).or_default().remove("title");
        Some((fields, nested))
    };
    others(before) == others(after)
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
    let unreadable = |why: String| Found::Unreadable(why, SkillFiles::new());
    match fs.symlink_metadata(folder) {
        Ok(info) if info.is_dir() => {}
        Ok(_) => return unreadable("it is not a folder".into()),
        Err(err) if err.kind() == ErrorKind::NotFound => return Found::Nothing,
        Err(err) => return unreadable(format!("attn cannot read it: {}", os_error(&err))),
    }
    let files = match read_files(fs, folder, limit) {
        Ok(files) if files.is_empty() => return Found::Nothing,
        Ok(files) => files,
        Err(why) => return unreadable(why),
    };
    let text = (files.get(SKILL_FILE).ok_or("it has no"))
        .and_then(|held| std::str::from_utf8(&held.content).map_err(|_| "it needs text in its"))
        .map_err(|why| format!("{why} {SKILL_FILE}"));
    match text.and_then(|text| parse_skill(filepath::base(folder), text)) {
        Ok(text) => Found::Skill(text, files),
        Err(why) => Found::Unreadable(why, files),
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
