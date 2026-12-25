use std::collections::BTreeMap;

use attn_rt::files::{self, Fs};
use attn_rt::golang::text::PathError;
use attn_rt::golang::{filepath, json_indent, zero_if_null};
use serde::{Deserialize, Deserializer, Serialize};

use super::folder::read_file;
use super::manifest::is_missing;
use super::manifest::{Caller, Command, Effect, Error, Manifest, Program};
use super::store::{Source, Store, known_name};

/// A program as the person started it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Start {
    pub hash: String,
    /// None in a start that was recorded before attn kept labels.
    pub commands: Option<Labels>,
}

#[derive(Deserialize)]
struct StartFields {
    #[serde(default, deserialize_with = "zero_if_null")]
    hash: String,
    #[serde(default)]
    commands: Option<Labels>,
}

impl<'de> Deserialize<'de> for Start {
    fn deserialize<D: Deserializer<'de>>(from: D) -> Result<Start, D::Error> {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Written {
            HashAlone(Option<String>),
            Fields(StartFields),
        }
        Ok(match Written::deserialize(from)? {
            Written::HashAlone(hash) => Start {
                hash: hash.unwrap_or_default(),
                commands: None,
            },
            Written::Fields(fields) => Start {
                hash: fields.hash,
                commands: fields.commands,
            },
        })
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Label {
    #[serde(default, deserialize_with = "zero_if_null")]
    pub effect: String,
    #[serde(default, deserialize_with = "zero_if_null")]
    pub allow: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Labels(pub BTreeMap<String, Label>);

impl Labels {
    pub fn cover(&self, command: &Command) -> bool {
        let unknown = Label {
            effect: Effect::Act.text().into(),
            allow: vec![Caller::Person.text().into()],
        };
        let label = self.0.get(&command.name).unwrap_or(&unknown);
        command.effect.text() == label.effect
            && command
                .allow
                .iter()
                .all(|caller| label.allow.iter().any(|allowed| allowed == caller.text()))
    }
}

impl Manifest {
    pub fn labels(&self, program: &str) -> Labels {
        let commands = self.commands.iter();
        let of_program = commands.filter(|command| command.program == program);
        let label = |command: &Command| {
            let allow = command.allow.iter();
            let label = Label {
                effect: command.effect.text().into(),
                allow: allow.map(|caller| caller.text().into()).collect(),
            };
            (command.name.clone(), label)
        };
        Labels(of_program.map(label).collect())
    }
}

impl Source {
    pub fn start_of(&self, program: &Program) -> Start {
        Start {
            hash: self.program_hash(program),
            commands: Some(self.manifest.labels(&program.name)),
        }
    }

    pub fn keeps(&self, program: &Program, start: &Start) -> bool {
        if start.hash != self.program_hash(program) {
            return false;
        }
        let none = Labels::default();
        let labels = start.commands.as_ref().unwrap_or(&none);
        let commands = self.manifest.commands.iter();
        let mut of_program = commands.filter(|command| command.program == program.name);
        of_program.all(|command| labels.cover(command))
    }
}

impl Store {
    fn starts_file(&self, profile: &str, name: &str) -> String {
        filepath::join(&[self.root(), profile, ".programs", &format!("{name}.json")])
    }

    pub(super) fn starts_file_path(&self, profile: &str, name: &str) -> String {
        self.starts_file(profile, name)
    }

    /// Each program the person started, as they started it. It runs while the running version keeps that start.
    pub fn starts(
        &self,
        fs: &Fs,
        profile: &str,
        name: &str,
    ) -> Result<BTreeMap<String, Start>, Error> {
        let state = self.state();
        self.starts_of(fs, &state, profile, name)
    }

    fn starts_of(
        &self,
        fs: &Fs,
        state: &super::store::State,
        profile: &str,
        name: &str,
    ) -> Result<BTreeMap<String, Start>, Error> {
        let content = match read_file(fs, &self.starts_file(profile, name)) {
            Ok(content) => content,
            Err(err) if is_missing(&err) => return Ok(BTreeMap::new()),
            Err(err) => return Err(err.into()),
        };
        let read: Option<BTreeMap<String, Start>> =
            serde_json::from_slice(&content).map_err(|err| Error::Other(err.to_string()))?;
        let mut starts = read.unwrap_or_default();
        self.label_starts(fs, state, profile, name, &mut starts)?;
        Ok(starts)
    }

    fn label_starts(
        &self,
        fs: &Fs,
        state: &super::store::State,
        profile: &str,
        name: &str,
        starts: &mut BTreeMap<String, Start>,
    ) -> Result<(), Error> {
        if starts.values().all(|start| start.commands.is_some()) {
            return Ok(());
        }
        let Ok(source) = self.running_source(fs, state, profile, name) else {
            return Ok(());
        };
        let mut labeled = false;
        for program in &source.manifest.programs {
            let Some(start) = starts.get(&program.name) else {
                continue;
            };
            if start.commands.is_none() && start.hash == source.program_hash(program) {
                starts.insert(program.name.clone(), source.start_of(program));
                labeled = true;
            }
        }
        match labeled {
            true => self.write_starts(fs, profile, name, starts),
            false => Ok(()),
        }
    }

    fn write_starts(
        &self,
        fs: &Fs,
        profile: &str,
        name: &str,
        starts: &BTreeMap<String, Start>,
    ) -> Result<(), Error> {
        let content = json_indent(starts).map_err(|err| Error::Other(err.to_string()))?;
        write_whole(fs, &self.starts_file(profile, name), content.as_bytes())
    }

    /// Records the person's start of a program, or with no start, the person's stop.
    pub fn set_start(
        &self,
        fs: &Fs,
        profile: &str,
        name: &str,
        program: &str,
        start: Option<Start>,
    ) -> Result<(), Error> {
        known_name(name)?;
        let state = self.state();
        let mut starts = self.starts_of(fs, &state, profile, name)?;
        match start {
            None => {
                starts.remove(program);
            }
            Some(start) => {
                starts.insert(program.to_owned(), start);
            }
        }
        self.write_starts(fs, profile, name, &starts)
    }
}

pub(super) fn write_whole(fs: &Fs, path: &str, content: &[u8]) -> Result<(), Error> {
    replace_file(fs, path, content, false)
}

/// `write_whole` for a file that a power cut must not leave empty.
pub(super) fn write_durably(fs: &Fs, path: &str, content: &[u8]) -> Result<(), Error> {
    replace_file(fs, path, content, true)
}

fn replace_file(fs: &Fs, path: &str, content: &[u8], durably: bool) -> Result<(), Error> {
    let staged = stage_file(fs, path, content, durably)?;
    let renamed = put_in_place(fs, &staged, path);
    if renamed.is_err() {
        let _ = fs.remove_file(&staged);
    }
    Ok(renamed?)
}

pub(super) fn put_in_place(fs: &Fs, staged: &str, path: &str) -> Result<(), PathError> {
    fs.rename(staged, path)
        .map_err(|err| PathError::new("rename", &format!("{staged} {path}"), err))
}

/// Writes the content beside the path, for a rename to put in its place.
pub(super) fn stage_file(
    fs: &Fs,
    path: &str,
    content: &[u8],
    durably: bool,
) -> Result<String, PathError> {
    use std::io::Write as _;

    let folder = filepath::dir(path);
    filepath::mkdir_all(fs, &folder, 0o700)?;
    let prefix = format!(".{}.", filepath::base(path));
    let (mut file, staged) = fs
        .create_temp(&folder, &prefix)
        .map_err(|err| PathError::new("open", &filepath::join(&[&folder, &prefix]), err))?;
    let staged = staged.to_string_lossy().into_owned();
    let written = file
        .write_all(content)
        .map_err(|err| PathError::new("write", &staged, err))
        .and_then(|()| match durably {
            true => file
                .sync_all()
                .map_err(|err| PathError::new("sync", &staged, err)),
            false => Ok(()),
        });
    let closed = files::close(file).map_err(|err| PathError::new("close", &staged, err));
    match written.and(closed) {
        Ok(()) => Ok(staged),
        Err(err) => {
            let _ = fs.remove_file(&staged);
            Err(err)
        }
    }
}
