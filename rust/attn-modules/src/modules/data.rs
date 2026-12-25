use std::collections::BTreeSet;

use attn_markdown::json::{Map, Value};
use attn_markdown::nested::deep;
use attn_rt::files::Fs;
use attn_rt::golang::text::{PathError, os_error};
use attn_rt::golang::{compact_json, filepath, json, quote, tolerant_text};

use super::folder::{read_file, remove};
use super::manifest::{DataName, Error, Manifest, Refusal, codes, is_missing, refused};
use super::programs::{put_in_place, stage_file};
use super::store::{Store, not_found};

/// Prints a module data path as a JSON list of text.
pub fn format_path(path: &[String]) -> String {
    json(&path).unwrap_or_default()
}

/// Puts the value at the path in a module's data, or with no value removes what is there. The path starts with a name the
/// module declares under [data], and each part after it is a key.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Change {
    pub path: Vec<String>,
    pub value: Option<Value>,
}

impl Change {
    pub fn put(path: Vec<String>, value: Value) -> Change {
        Change {
            path,
            value: Some(value),
        }
    }

    pub fn remove(path: Vec<String>) -> Change {
        Change { path, value: None }
    }
}

/// One module's data by top-level name. It applies a change as attn-tile's Store does.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Tree(pub Map);

impl Tree {
    /// Says whether the change moved anything: a put of the value already there, or a removal of nothing, does not.
    pub fn apply(&mut self, change: Change) -> bool {
        let value = change.value.filter(|value| !value.is_null());
        set(&mut self.0, &change.path, value)
    }

    /// The values of the names alone, so that changes to them leave this tree as it is.
    pub fn only(&self, names: &BTreeSet<String>) -> Tree {
        let held = names
            .iter()
            .filter_map(|name| Some((name.clone(), self.0.get(name)?.clone())));
        Tree(held.collect())
    }

    /// Gives each of the names the value it has in `other`, or none.
    pub fn take_from(&mut self, names: &BTreeSet<String>, mut other: Tree) {
        for name in names {
            match other.0.remove(name) {
                Some(value) => self.0.insert(name.clone(), value),
                None => self.0.remove(name),
            };
        }
    }

    pub fn get<S: AsRef<str>>(&self, path: &[S]) -> Option<&Value> {
        let (first, rest) = path.split_first()?;
        rest.iter()
            .try_fold(self.0.get(first.as_ref())?, |at, part| {
                at.as_object()?.get(part.as_ref())
            })
    }
}

fn set(map: &mut Map, path: &[String], value: Option<Value>) -> bool {
    let Some((first, rest)) = path.split_first() else {
        return false;
    };
    if rest.is_empty() {
        return match value {
            None => map.remove(first).is_some(),
            Some(value) if map.get(first) == Some(&value) => false,
            Some(value) => {
                map.insert(first.clone(), value);
                true
            }
        };
    }
    if !matches!(map.get(first), Some(Value::Object(_))) {
        if value.is_none() {
            return false;
        }
        map.insert(first.clone(), Value::Object(Map::new()));
    }
    match map.get_mut(first) {
        Some(Value::Object(child)) => deep(|| set(child, rest, value)),
        _ => false,
    }
}

/// Reads one JSON value, keeping numbers as written.
pub fn decode_value(raw: &[u8]) -> Result<Value, Error> {
    let text = tolerant_text(raw);
    let refuse = |message: String| refused(codes::BAD_VALUE, message);
    let (value, end) =
        Value::parse_first(&text).map_err(|err| refuse(format!("the value is not JSON: {err}")))?;
    let after = text[end..].trim_start_matches([' ', '\t', '\r', '\n']);
    if after.starts_with(|next| next != ']' && next != '}') {
        return Err(refuse("the value holds more than one JSON value".into()).into());
    }
    if value.is_null() {
        return Err(
            refuse("a put needs a value: remove the path instead of putting null".into()).into(),
        );
    }
    Ok(value)
}

impl Manifest {
    /// Refuses a change whose path does not start with a declared name that the home holds or has an empty key, so a
    /// refused change leaves the data as it was.
    pub fn check_change(&self, change: &Change) -> Result<&DataName, Error> {
        let Some(first) = change.path.first() else {
            let message = "a path starts with one of the module's data names";
            return Err(refused(codes::BAD_PATH, message).into());
        };
        let Some(declared) = self.data_named(first) else {
            let message = format!("{} declares no data {}", self.name, quote(first));
            return Err(refused(codes::NOT_DECLARED, message).into());
        };
        if let Some(held_in) = declared.held_in {
            let message = format!(
                "{} keeps its data {} in the app (in = {}), where only its screens read and write it",
                self.name,
                quote(&declared.name),
                quote(held_in.text())
            );
            return Err(refused(codes::NOT_ALLOWED, message).into());
        }
        if change.path.iter().any(String::is_empty) {
            let message = format!("the path {} has an empty key", format_path(&change.path));
            return Err(refused(codes::BAD_PATH, message).into());
        }
        Ok(declared)
    }
}

impl Store {
    /// Reads the module's saved data: one JSON file for each name declared with saved = true.
    pub fn load_saved(&self, fs: &Fs, profile: &str, manifest: &Manifest) -> Result<Tree, Error> {
        let mut tree = Tree::default();
        for data in manifest.data.iter().filter(|data| data.saved) {
            let file = self.saved_file(profile, &manifest.name, &data.name);
            let content = match read_file(fs, &file) {
                Ok(content) => content,
                Err(err) if is_missing(&err) => continue,
                Err(err) => return Err(err.into()),
            };
            let value = decode_value(&content).map_err(|err| {
                let doing = format!("saved data {} of {}", data.name, manifest.name);
                match err {
                    Error::Refused(refusal) => Error::While(doing, refusal),
                    err => Error::Other(format!("{doing}: {err}")),
                }
            })?;
            tree.0.insert(data.name.clone(), value);
        }
        Ok(tree)
    }

    /// Writes the value of each top-level name whole, or removes the file of a name the tree holds no value for: all of
    /// them, or none.
    pub fn save(
        &self,
        fs: &Fs,
        profile: &str,
        module: &str,
        tree: &Tree,
        names: &[String],
    ) -> Result<(), Error> {
        let mut changes = Vec::new();
        let saved = self.replace_saved(fs, profile, module, tree, names, false, &mut changes);
        clear(fs, &changes);
        saved
    }

    /// `save` that then runs `next`. When `next` returns false, the files go back to what they held.
    pub fn save_and(
        &self,
        fs: &Fs,
        profile: &str,
        module: &str,
        tree: &Tree,
        names: &[String],
        next: impl FnOnce() -> bool,
    ) -> Result<(), Error> {
        let mut changes = Vec::new();
        let saved = self
            .replace_saved(fs, profile, module, tree, names, true, &mut changes)
            .and_then(|()| {
                if next() {
                    return Ok(());
                }
                let _state = self.state();
                put_back(fs, &changes).map_err(|err| {
                    Error::NotSaved(SaveError {
                        name: names[0].clone(),
                        cause: err.to_string(),
                        reason: os_error(&err.err),
                        unrestored: true,
                    })
                })
            });
        clear(fs, &changes);
        saved
    }

    #[allow(clippy::too_many_arguments)]
    fn replace_saved(
        &self,
        fs: &Fs,
        profile: &str,
        module: &str,
        tree: &Tree,
        names: &[String],
        may_go_back: bool,
        changes: &mut Vec<SavedChange>,
    ) -> Result<(), Error> {
        if names.is_empty() {
            return Ok(());
        }
        let state = self.state();
        let versions = self.versions_folder(profile, module);
        if state.shipped(module).is_none() && fs.metadata(&versions).is_err() {
            return Err(not_found(module).into());
        }
        for name in names {
            let path = self.saved_file(profile, module, name);
            changes.push(stage_saved(fs, path, tree, name)?);
        }
        for at in 0..changes.len() {
            let kept = match may_go_back || at + 1 < changes.len() {
                true => changes[at].keep_before(fs),
                false => Ok(()),
            };
            if let Err(err) = kept.and_then(|()| changes[at].replace(fs)) {
                let unrestored = put_back(fs, &changes[..at]).is_err();
                return Err(Error::NotSaved(SaveError {
                    unrestored,
                    ..SaveError::of(&changes[at].name, &err)
                }));
            }
        }
        Ok(())
    }

    fn saved_file(&self, profile: &str, module: &str, name: &str) -> String {
        filepath::join(&[&self.data_folder(profile, module), &format!("{name}.json")])
    }
}

/// Which name's value could not be written, and why. `unrestored` says that a file written before it could not be put back
/// either.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SaveError {
    pub name: String,
    pub cause: String,
    reason: String,
    pub unrestored: bool,
}

impl SaveError {
    fn of(name: &str, err: &PathError) -> SaveError {
        SaveError {
            name: name.into(),
            cause: err.to_string(),
            reason: os_error(&err.err),
            unrestored: false,
        }
    }

    /// Tells the caller that nothing was saved, why, and what holds instead.
    pub fn refusal(&self, title: &str, holds: &str) -> Refusal {
        let mut letters = self.reason.chars();
        let first = letters.next().map(|first| first.to_ascii_uppercase());
        let reason: String = first.into_iter().chain(letters).collect();
        let name = quote(&self.name);
        let message = format!("Could not save {name} in {title}. {reason}. {holds}");
        refused(codes::NOT_SAVED, message)
    }
}

/// One name's file on its way to a new value. `staged` holds the value, and is none for a removal. `before` holds what
/// the file held, and is none when there was no file.
struct SavedChange {
    name: String,
    path: String,
    staged: Option<String>,
    before: Option<String>,
}

fn stage_saved(fs: &Fs, path: String, tree: &Tree, name: &str) -> Result<SavedChange, Error> {
    let mut change = SavedChange {
        name: name.into(),
        path,
        staged: None,
        before: None,
    };
    let Some(value) = tree.0.get(name) else {
        return Ok(change);
    };
    if nests_past(value, MAX_LEVELS) {
        let reason = "exceeded max depth";
        return Err(Error::NotSaved(SaveError {
            name: name.into(),
            cause: reason.into(),
            reason: reason.into(),
            unrestored: false,
        }));
    }
    let mut content = String::new();
    write_indented(value, 0, &mut content);
    content.push('\n');
    let staged = stage_file(fs, &change.path, content.as_bytes(), false);
    change.staged = Some(staged.map_err(|err| Error::NotSaved(SaveError::of(name, &err)))?);
    Ok(change)
}

impl SavedChange {
    fn keep_before(&mut self, fs: &Fs) -> Result<(), PathError> {
        let held = match read_file(fs, &self.path) {
            Err(err) if is_missing(&err) => return Ok(()),
            held => held?,
        };
        self.before = Some(stage_file(fs, &self.path, &held, false)?);
        Ok(())
    }

    fn replace(&self, fs: &Fs) -> Result<(), PathError> {
        put_or_remove(fs, self.staged.as_deref(), &self.path)
    }
}

fn put_or_remove(fs: &Fs, content: Option<&str>, path: &str) -> Result<(), PathError> {
    match content {
        Some(content) => put_in_place(fs, content, path),
        None => match remove(fs, path) {
            Err(err) if !is_missing(&err) => Err(err),
            _ => Ok(()),
        },
    }
}

fn put_back(fs: &Fs, changes: &[SavedChange]) -> Result<(), PathError> {
    let mut result = Ok(());
    for change in changes {
        result = result.and(put_or_remove(fs, change.before.as_deref(), &change.path));
    }
    result
}

fn clear(fs: &Fs, changes: &[SavedChange]) {
    let left = |change: &SavedChange| [change.staged.clone(), change.before.clone()];
    for left in changes.iter().flat_map(left).flatten() {
        let _ = fs.remove_file(&left);
    }
}

/// How deep Go's encoding/json writes and reads.
const MAX_LEVELS: usize = 10_000;

fn nests_past(value: &Value, levels: usize) -> bool {
    deep(|| match value {
        Value::Array(items) => levels == 0 || items.iter().any(|item| nests_past(item, levels - 1)),
        Value::Object(fields) => {
            levels == 0 || fields.values().any(|field| nests_past(field, levels - 1))
        }
        _ => false,
    })
}

/// Go's json.MarshalIndent with two spaces.
fn write_indented(value: &Value, depth: usize, out: &mut String) {
    let line = |out: &mut String, depth: usize| {
        out.push('\n');
        out.extend(std::iter::repeat_n("  ", depth));
    };
    match value {
        Value::Array(items) if !items.is_empty() => {
            out.push('[');
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                line(out, depth + 1);
                deep(|| write_indented(item, depth + 1, out));
            }
            line(out, depth);
            out.push(']');
        }
        Value::Object(fields) if !fields.is_empty() => {
            out.push('{');
            for (i, (key, field)) in fields.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                line(out, depth + 1);
                out.push_str(&compact_json(&Value::String(key.clone()).to_string()));
                out.push_str(": ");
                deep(|| write_indented(field, depth + 1, out));
            }
            line(out, depth);
            out.push('}');
        }
        scalar => out.push_str(&compact_json(&scalar.to_string())),
    }
}
