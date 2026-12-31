use std::collections::{BTreeMap, BTreeSet};
use std::io::ErrorKind;

use attn_markdown::json::{Map, Value};
use attn_markdown::nested::deep;
use attn_rt::files::Fs;
use attn_rt::golang::text::{PathError, os_error};
use attn_rt::golang::{compact_json, filepath, json, quote, tolerant_text};
use sha2::{Digest, Sha256};

use super::folder::{hex, is_folder, read_file, remove, remove_all};
use super::manifest::{DataName, Error, Manifest, Refusal, codes, is_missing, refused};
use super::programs::{put_in_place, stage_file};
use super::store::{Store, not_found};
use super::values::rekey_located;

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
    /// Gives the change that takes this one back, or none when it moved nothing: a put of the value already there, or a
    /// removal of nothing.
    pub fn apply(&mut self, change: Change) -> Option<Change> {
        let value = change.value.filter(|value| !value.is_null());
        set(&mut self.0, &change.path, value)
    }

    pub fn take_back(&mut self, change: Change) {
        set(&mut self.0, &change.path, change.value);
    }

    /// The path of each name that the manifest saves and whose value here is not the one in `files`.
    pub fn not_in_files(&self, files: &Tree, manifest: &Manifest) -> Vec<Vec<String>> {
        let saved = manifest.data.iter().filter(|data| data.saved);
        saved
            .map(|data| &data.name)
            .filter(|name| self.0.contains_key(*name) && self.0.get(*name) != files.0.get(*name))
            .map(|name| vec![name.clone()])
            .collect()
    }

    pub fn get<S: AsRef<str>>(&self, path: &[S]) -> Option<&Value> {
        let (first, rest) = path.split_first()?;
        rest.iter()
            .try_fold(self.0.get(first.as_ref())?, |at, part| {
                at.as_object()?.get(part.as_ref())
            })
    }
}

fn set(map: &mut Map, path: &[String], value: Option<Value>) -> Option<Change> {
    let (first, rest) = path.split_first()?;
    if let (Some(Value::Object(child)), false) = (map.get_mut(first), rest.is_empty()) {
        let mut back = deep(|| set(child, rest, value))?;
        back.path.insert(0, first.clone());
        return Some(back);
    }
    let was = match value {
        None if rest.is_empty() => Some(map.remove(first)?),
        None => return None,
        Some(value) if rest.is_empty() && map.get(first) == Some(&value) => return None,
        Some(value) => {
            let nested = rest.iter().rev().fold(value, |value, key| {
                let mut holds = Map::new();
                holds.insert(key.clone(), value);
                Value::Object(holds)
            });
            map.insert(first.clone(), nested)
        }
    };
    Some(Change {
        path: vec![first.clone()],
        value: was,
    })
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
    /// Refuses a change whose path does not start with a declared name or has an empty key, so a refused
    /// change leaves the data as it was.
    pub fn check_change(&self, change: &Change) -> Result<&DataName, Error> {
        let Some(first) = change.path.first() else {
            let message = "a path starts with one of the module's data names";
            return Err(refused(codes::BAD_PATH, message).into());
        };
        let Some(declared) = self.data_named(first) else {
            let message = format!("{} declares no data {}", self.name, quote(first));
            return Err(refused(codes::NOT_DECLARED, message).into());
        };
        if change.path.iter().any(String::is_empty) {
            let message = format!("the path {} has an empty key", format_path(&change.path));
            return Err(refused(codes::BAD_PATH, message).into());
        }
        Ok(declared)
    }
}

impl Store {
    /// Reads the module's saved data, from the file of each name declared with saved = true and from the files of its
    /// keys, whichever of the two the version that wrote it kept. A key's own file holds the newer value: a change that
    /// moves a name from one to the other and stops midway leaves the values from before it there.
    pub fn load_saved(&self, fs: &Fs, profile: &str, manifest: &Manifest) -> Result<Tree, Error> {
        let mut tree = Tree::default();
        for data in manifest.data.iter().filter(|data| data.saved) {
            let files = self.saved_files(profile, &manifest.name, &data.name);
            let doing = || format!("saved data {} of {}", data.name, manifest.name);
            let mut value = match read_file(fs, &files.whole) {
                Ok(content) => Some(decode_saved(&content, doing)?),
                Err(err) if is_missing(&err) => None,
                Err(err) => return Err(err.into()),
            };
            let of_keys = files.of_keys(fs)?;
            if value.is_none() && of_keys.is_some() {
                value = Some(Value::Object(Map::new()));
            }
            for file in of_keys.into_iter().flatten() {
                let Value::Object(held) = decode_saved(&read_file(fs, &file)?, doing)? else {
                    return Err(Error::Other(format!("{}: {file} holds no key", doing())));
                };
                match &mut value {
                    Some(Value::Object(keys)) => {
                        keys.extend(held.iter().map(|(key, value)| (key.clone(), value.clone())))
                    }
                    value => *value = Some(Value::Object(held)),
                }
            }
            if let Some(value) = value {
                tree.0.insert(data.name.clone(), value);
            }
        }
        Ok(tree)
    }

    /// Writes what the tree holds at each changed path, all of them or none: the whole value of its name, or of a name
    /// declared with split = true only the key that the path goes through. What the tree no longer holds loses its file.
    pub fn save(
        &self,
        fs: &Fs,
        profile: &str,
        manifest: &Manifest,
        tree: &Tree,
        changed: &[Vec<String>],
    ) -> Result<(), Error> {
        if changed.is_empty() {
            return Ok(());
        }
        let module = &manifest.name;
        let state = self.state();
        let versions = self.versions_folder(profile, module);
        if state.shipped(module).is_none() && fs.metadata(&versions).is_err() {
            return Err(not_found(module).into());
        }
        let mut names = BTreeMap::<&String, BTreeSet<Option<&String>>>::new();
        for path in changed {
            if let Some(name) = path.first() {
                names.entry(name).or_default().insert(path.get(1));
            }
        }
        let mut changes = Vec::new();
        let mut make_dirs = Vec::new();
        let mut drop_dirs = Vec::new();
        for (name, keys) in names {
            let split = manifest.data_named(name).is_some_and(|data| data.split);
            let value = tree.0.get(name);
            let files = self.saved_files(profile, module, name);
            match (split, value) {
                (true, Some(Value::Object(_))) => {
                    if !is_folder(fs, &files.keys) {
                        make_dirs.push((name.as_str(), files.keys.clone()));
                    }
                }
                _ => drop_dirs.push((name.as_str(), files.keys.clone())),
            }
            changes.extend(files.changes(fs, value, &keys, split)?);
        }
        let mut created = Vec::new();
        let mut saved = Ok(());
        for (name, dir) in &make_dirs {
            if let Err(err) = filepath::mkdir_all(fs, dir, 0o700) {
                saved = Err(SaveError::from_path(name, &err));
                break;
            }
            created.push(dir.as_str());
        }
        if saved.is_ok() {
            for change in &mut changes {
                saved = change.stage(fs);
                if saved.is_err() {
                    break;
                }
            }
        }
        let saved = saved.and_then(|()| replace_all(fs, &mut changes));
        let left = |change: &SavedChange| [change.staged.clone(), change.before.clone()];
        for left in changes.iter().flat_map(left).flatten() {
            let _ = fs.remove_file(&left);
        }
        let saved = match saved {
            Ok(()) => drop_dirs.iter().try_for_each(|(name, dir)| {
                remove_all(fs, dir).map_err(|err| SaveError::from_path(name, &err))
            }),
            Err(err) => {
                for dir in created {
                    let _ = fs.remove_dir(dir);
                }
                Err(err)
            }
        };
        saved.map_err(Error::NotSaved)
    }

    fn saved_files(&self, profile: &str, module: &str, name: &str) -> SavedFiles {
        let folder = self.data_folder(profile, module);
        SavedFiles {
            name: name.into(),
            whole: filepath::join(&[&folder, &format!("{name}.json")]),
            keys: filepath::join(&[&folder, name]),
        }
    }

    /// Rekeys tagged file and folder values in every saved data file on disk (both whole and split files).
    pub fn rekey_saved(&self, fs: &Fs, from: &str, to: &str) -> Vec<(String, Error)> {
        let mut errors = Vec::new();
        if from.is_empty() || from == to {
            return errors;
        }
        let root = self.root();
        let Ok(profiles) = fs.read_dir(root) else {
            return errors;
        };
        for profile in profiles {
            let name = profile.file_name().to_string_lossy().into_owned();
            if name.starts_with('.') || !profile.file_type().is_ok_and(|t| t.is_dir()) {
                continue;
            }
            let data_root = filepath::join(&[root, &name, ".data"]);
            let Ok(modules) = fs.read_dir(&data_root) else {
                continue;
            };
            for module in modules {
                if !module.file_type().is_ok_and(|t| t.is_dir()) {
                    continue;
                }
                let mod_name = module.file_name().to_string_lossy().into_owned();
                let folder = filepath::join(&[&data_root, &mod_name]);
                let Ok(entries) = fs.read_dir(&folder) else {
                    continue;
                };
                for entry in entries {
                    let entry_name = entry.file_name().to_string_lossy().into_owned();
                    let path = filepath::join(&[&folder, &entry_name]);
                    if entry.file_type().is_ok_and(|t| t.is_dir()) {
                        let Ok(keys) = fs.read_dir(&path) else {
                            continue;
                        };
                        for key_file in keys {
                            let key_name = key_file.file_name().to_string_lossy().into_owned();
                            if !key_file.file_type().is_ok_and(|t| t.is_dir())
                                && key_name.ends_with(".json")
                            {
                                let file = filepath::join(&[&path, &key_name]);
                                if let Err(err) = rekey_saved_file(fs, &file, from, to) {
                                    errors.push((file, err));
                                }
                            }
                        }
                    } else if entry_name.ends_with(".json")
                        && let Err(err) = rekey_saved_file(fs, &path, from, to)
                    {
                        errors.push((path, err));
                    }
                }
            }
        }
        errors
    }
}

fn rekey_saved_file(fs: &Fs, path: &str, from: &str, to: &str) -> Result<(), Error> {
    let content = match read_file(fs, path) {
        Ok(content) => content,
        Err(err) if is_missing(&err) => return Ok(()),
        Err(err) => return Err(err.into()),
    };
    let Ok(mut value) = decode_value(&content) else {
        return Ok(());
    };
    if !rekey_located(&mut value, from, to) {
        return Ok(());
    }
    let mut rendered = String::new();
    write_indented(&value, 0, &mut rendered);
    rendered.push('\n');
    let staged = stage_file(fs, path, rendered.as_bytes(), false)?;
    if let Err(err) = put_in_place(fs, &staged, path) {
        let _ = fs.remove_file(&staged);
        return Err(err.into());
    }
    Ok(())
}

fn decode_saved(content: &[u8], doing: impl Fn() -> String) -> Result<Value, Error> {
    decode_value(content).map_err(|err| match err {
        Error::Refused(refusal) => Error::While(doing(), refusal),
        err => Error::Other(format!("{}: {err}", doing())),
    })
}

/// Where one name's value is kept: whole in one file, or each of its keys in a file of its own in a folder.
struct SavedFiles {
    name: String,
    whole: String,
    keys: String,
}

impl SavedFiles {
    /// A key may hold any text, so its file is named by its hash and holds the key too.
    fn of_key(&self, key: &str) -> String {
        let hash = hex(&Sha256::digest(key.as_bytes()));
        filepath::join(&[&self.keys, &format!("{hash}.json")])
    }

    /// Every file that holds a key, or none when there is no folder for them.
    fn of_keys(&self, fs: &Fs) -> Result<Option<Vec<String>>, PathError> {
        let listed = match fs.read_dir(&self.keys) {
            Err(err) if err.kind() == ErrorKind::NotFound => return Ok(None),
            listed => listed.map_err(|err| PathError::new("open", &self.keys, err))?,
        };
        let names = listed.iter().map(|entry| entry.file_name());
        let names = names.filter_map(|name| name.into_string().ok());
        let held = names.filter(|name| !name.starts_with('.') && name.ends_with(".json"));
        let files = held.map(|name| filepath::join(&[&self.keys, &name]));
        Ok(Some(files.collect()))
    }

    /// The files to write and then to remove, so that a stop between any two of them loses no saved value.
    fn changes<'a>(
        &self,
        fs: &Fs,
        value: Option<&'a Value>,
        changed: &BTreeSet<Option<&'a String>>,
        split: bool,
    ) -> Result<Vec<SavedChange<'a>>, PathError> {
        let put = |path: String, holds: Holds<'a>| SavedChange::new(&self.name, path, Some(holds));
        let remove = |path: String| SavedChange::new(&self.name, path, None);
        let keys = match value {
            Some(Value::Object(keys)) if split => Some(keys),
            _ => None,
        };
        let is_whole = fs.metadata(&self.whole).is_ok();
        if let (Some(keys), false, false) = (keys, is_whole, changed.contains(&None)) {
            let of_key = |key: &'a String| match keys.get(key) {
                Some(value) => put(self.of_key(key), Holds::Key(key, value)),
                None => remove(self.of_key(key)),
            };
            return Ok(changed.iter().flatten().map(|key| of_key(key)).collect());
        }
        let mut changes: Vec<_> = match (keys, value) {
            (Some(keys), _) => keys
                .iter()
                .map(|(key, value)| put(self.of_key(key), Holds::Key(key, value)))
                .collect(),
            (None, Some(value)) => vec![put(self.whole.clone(), Holds::Whole(value))],
            (None, None) => Vec::new(),
        };
        let written: BTreeSet<_> = changes.iter().map(|change| change.path.clone()).collect();
        let held = self.of_keys(fs)?.into_iter().flatten();
        let gone = held.chain(std::iter::once(self.whole.clone()));
        let gone = gone.filter(|path| !written.contains(path));
        changes.extend(gone.map(remove));
        Ok(changes)
    }
}

/// Which name's value could not be written, and why.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SaveError {
    pub name: String,
    pub cause: String,
    reason: String,
}

impl SaveError {
    fn from_path(name: &str, err: &PathError) -> SaveError {
        SaveError {
            name: name.into(),
            cause: err.to_string(),
            reason: os_error(&err.err),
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

#[derive(Clone, Copy)]
enum Holds<'a> {
    Whole(&'a Value),
    Key(&'a String, &'a Value),
}

impl Holds<'_> {
    fn value(&self) -> &Value {
        match self {
            Holds::Whole(value) | Holds::Key(_, value) => value,
        }
    }

    fn content(&self) -> String {
        let mut content = String::new();
        match self {
            Holds::Whole(value) => write_indented(value, 0, &mut content),
            Holds::Key(key, value) => {
                let key = compact_json(&Value::String((*key).clone()).to_string());
                content = format!("{{{key}:{}}}", compact_json(&value.to_string()));
            }
        }
        content.push('\n');
        content
    }
}

/// One file on its way to a new value, or to its removal when it `holds` none. `staged` holds the value. `before` holds
/// what the file held, and is none when there was no file or nothing is left to go wrong.
struct SavedChange<'a> {
    name: String,
    path: String,
    holds: Option<Holds<'a>>,
    staged: Option<String>,
    before: Option<String>,
}

impl SavedChange<'_> {
    fn new<'a>(name: &str, path: String, holds: Option<Holds<'a>>) -> SavedChange<'a> {
        SavedChange {
            name: name.into(),
            path,
            holds,
            staged: None,
            before: None,
        }
    }

    fn failed(&self, err: &PathError) -> SaveError {
        SaveError::from_path(&self.name, err)
    }

    fn stage(&mut self, fs: &Fs) -> Result<(), SaveError> {
        let Some(holds) = self.holds else {
            return Ok(());
        };
        if nests_past(holds.value(), MAX_LEVELS) {
            let reason = "exceeded max depth";
            return Err(SaveError {
                name: self.name.clone(),
                cause: reason.into(),
                reason: reason.into(),
            });
        }
        let staged = stage_file(fs, &self.path, holds.content().as_bytes(), false);
        self.staged = Some(staged.map_err(|err| self.failed(&err))?);
        Ok(())
    }

    fn keep_before(&mut self, fs: &Fs) -> Result<(), PathError> {
        let held = match read_file(fs, &self.path) {
            Err(err) if is_missing(&err) => return Ok(()),
            held => held?,
        };
        self.before = Some(stage_file(fs, &self.path, &held, false)?);
        Ok(())
    }
}

fn replace_all(fs: &Fs, changes: &mut [SavedChange<'_>]) -> Result<(), SaveError> {
    for at in 0..changes.len() {
        let kept = match at + 1 < changes.len() {
            true => changes[at].keep_before(fs),
            false => Ok(()),
        };
        let change = &changes[at];
        let replaced =
            kept.and_then(|()| put_or_remove(fs, change.staged.as_deref(), &change.path));
        if let Err(err) = replaced {
            let mut failed = change.failed(&err);
            for done in &changes[..at] {
                if let Err(err) = put_or_remove(fs, done.before.as_deref(), &done.path) {
                    failed
                        .cause
                        .push_str(&format!("; putting {} back: {err}", done.name));
                }
            }
            return Err(failed);
        }
    }
    Ok(())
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
