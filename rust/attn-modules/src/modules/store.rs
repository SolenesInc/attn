use std::collections::{BTreeMap, BTreeSet};
use std::ops::Deref;
use std::sync::Arc;
use std::time::SystemTime;

use attn_rt::files::Fs;
use attn_rt::golang::{filepath, parse_rfc3339, quote, rfc3339_nano, tolerant_text};
use parking_lot::{Mutex, MutexGuard, RwLock};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use sha2::{Digest, Sha256};

use super::folder::{
    Contents, Executables, Files, SHIPPED_BUILT_INS, ShippedModule, hex, is_folder, part_of_module,
    remove_all, write_folder,
};
use super::manifest::{
    ApiRange, Error, MANIFEST_NAME, Manifest, Program, RESERVED_NAME, Refusal, When, codes,
    parse_manifest, refused, valid_name,
};
use super::problem::{Problem, problems_of};

pub const CHECKER_NAME: &str = "attn-module-check";

pub fn has_scripts(files: &Files) -> bool {
    files.keys().any(|name| name.ends_with(".luau"))
}

/// The files an app needs to run the module's screens: the manifest and the scripts.
pub fn wire_files(files: &Files) -> BTreeMap<String, String> {
    let needed = |name: &str| {
        let base = filepath::base(name);
        name == MANIFEST_NAME || base.ends_with(".luau") || base == ".luaurc"
    };
    let files = files.iter().filter(|(name, _)| needed(name));
    files
        .map(|(name, content)| (name.clone(), tolerant_text(content).into_owned()))
        .collect()
}

const BUILT_IN_FILES: &[(&str, &[u8])] = include!(concat!(env!("OUT_DIR"), "/builtin.rs"));

pub fn built_ins() -> Vec<&'static str> {
    let folder_of = |(path, _): &(&'static str, &[u8])| path.split_once('/').map(|(name, _)| name);
    let names: BTreeSet<&str> = BUILT_IN_FILES.iter().filter_map(folder_of).collect();
    names.into_iter().collect()
}

pub fn built_in(name: &str) -> bool {
    built_ins().contains(&name)
}

/// The files of a built-in module as attn ships them.
pub fn shipped(name: &str) -> Option<Files> {
    let files: Files = BUILT_IN_FILES
        .iter()
        .filter_map(|(path, content)| {
            let file = path.strip_prefix(name)?.strip_prefix('/')?;
            Some((file.to_owned(), content.to_vec()))
        })
        .collect();
    (!files.is_empty()).then_some(files)
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "String", into = "String")]
pub enum MakerKind {
    Folder,
    Person,
    Agent,
    /// A kind another attn wrote, empty in a version from before versions named their maker.
    Other(String),
}

impl Default for MakerKind {
    fn default() -> MakerKind {
        MakerKind::Other(String::new())
    }
}

impl From<String> for MakerKind {
    fn from(kind: String) -> MakerKind {
        match kind.as_str() {
            "folder" => MakerKind::Folder,
            "person" => MakerKind::Person,
            "agent" => MakerKind::Agent,
            _ => MakerKind::Other(kind),
        }
    }
}

impl From<MakerKind> for String {
    fn from(kind: MakerKind) -> String {
        match kind {
            MakerKind::Folder => "folder".into(),
            MakerKind::Person => "person".into(),
            MakerKind::Agent => "agent".into(),
            MakerKind::Other(kind) => kind,
        }
    }
}

/// Who made a version: a save in the folder, or the person or agent session that asked.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Maker {
    #[serde(default)]
    pub kind: MakerKind,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub session: String,
}

/// One state of a module's folder. `not_run` marks one that attn kept before it wrote over the folder, until a check of
/// the same files passes.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Version {
    #[serde(default, rename = "version")]
    pub number: i64,
    #[serde(serialize_with = "write_time", deserialize_with = "read_time")]
    pub applied_at: SystemTime,
    #[serde(default)]
    pub made_by: Maker,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub not_run: bool,
    #[serde(default)]
    pub hash: String,
    #[serde(default)]
    pub files: Option<BTreeMap<String, StoredFile>>,
}

fn write_time<S: Serializer>(at: &SystemTime, to: S) -> Result<S::Ok, S::Error> {
    to.serialize_str(&rfc3339_nano(*at))
}

fn read_time<'de, D: Deserializer<'de>>(from: D) -> Result<SystemTime, D::Error> {
    let text = String::deserialize(from)?;
    parse_rfc3339(&text).ok_or_else(|| {
        serde::de::Error::custom(format!(
            "parsing time {}: not an RFC 3339 time",
            quote(&text)
        ))
    })
}

/// A file's content in the module's store, named by its hash.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoredFile {
    #[serde(default)]
    pub hash: String,
    #[serde(default)]
    pub size: i64,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub executable: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Module {
    pub name: String,
    pub built_in: bool,
    pub plugin: String,
    pub folder: String,
    pub running: i64,
    pub versions: Vec<Version>,
    pub stored_bytes: i64,
    pub changed: bool,
    pub problems: Vec<Problem>,
}

impl Module {
    pub fn runs(&self) -> bool {
        self.running > 0 || self.built_in || !self.plugin.is_empty()
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PluginModule {
    pub plugin: String,
    pub files: Files,
    pub executables: Executables,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Source {
    pub name: String,
    pub plugin: String,
    pub version: i64,
    pub manifest: Manifest,
    pub files: Files,
    pub executables: Executables,
}

/// Refuses, or lets a module through.
pub type Gate = Arc<dyn Fn() -> Result<(), Error> + Send + Sync>;

/// Hears the manifest of a version before a take, push or undo may run it, and can refuse it.
pub type BeforeRun = Arc<dyn Fn(&Fs, &str, &Manifest) -> Result<(), Error> + Send + Sync>;

/// What the last take of a module's folder found in it.
#[derive(Clone, Debug, Default)]
pub(super) struct FoundFolder {
    pub(super) hash: String,
    pub(super) problems: Vec<Problem>,
}

/// What attn and plugins ship, and whether each may be used now.
#[derive(Clone, Default)]
pub(super) struct Shipped {
    plugin_modules: BTreeMap<String, Arc<ShippedModule>>,
    gates: BTreeMap<String, Gate>,
}

/// The store's lock, held by a call that reads or writes a profile's folders, with what was shipped when it took it.
pub(super) struct State<'a> {
    pub(super) removed_profiles: MutexGuard<'a, BTreeSet<String>>,
    shipped: Shipped,
}

impl Deref for State<'_> {
    type Target = Shipped;
    fn deref(&self) -> &Shipped {
        &self.shipped
    }
}

impl Shipped {
    fn built_in_refusal(&self, name: &str) -> Result<(), Error> {
        match self.gates.get(name) {
            Some(gate) if built_in(name) => gate(),
            _ => Ok(()),
        }
    }

    pub(super) fn access(&self, name: &str) -> Result<(), Error> {
        known_name(name)?;
        self.built_in_refusal(name)
    }

    pub(super) fn is_built_in(&self, name: &str) -> bool {
        built_in(name) && self.built_in_refusal(name).is_ok()
    }

    fn plugin_module(&self, name: &str) -> Option<&ShippedModule> {
        if built_in(name) {
            return None;
        }
        self.plugin_modules.get(name).map(Arc::as_ref)
    }

    /// The module as attn or a plugin ships it, when one does.
    pub(super) fn shipped(&self, name: &str) -> Option<&ShippedModule> {
        if self.is_built_in(name) {
            return SHIPPED_BUILT_INS.get(name);
        }
        self.plugin_module(name)
    }
}

/// Keeps each profile's modules: the folder a person or agent edits at `<root>/<profile>/<name>/`, and its history at
/// `<root>/<profile>/.versions/<name>/versions.json`, beside files/, which holds each file of the versions once, named
/// by the hash of its content. Its calls block.
pub struct Store {
    root: String,
    supported_api: ApiRange,
    state: Mutex<BTreeSet<String>>,
    shipped: RwLock<Shipped>,
    pub(super) found: Mutex<BTreeMap<(String, String), FoundFolder>>,
    before_run: RwLock<Option<BeforeRun>>,
}

/// Makes the folder hold these files and nothing else, for a program that runs in it.
pub fn fill_run_folder(
    fs: &Fs,
    dir: &str,
    files: Files,
    executables: Executables,
) -> Result<(), Error> {
    remove_all(fs, dir)?;
    let contents = Contents { files, executables };
    let _none_starts = attn_rt::process::hold_starts();
    write_folder(fs, dir, &Contents::default(), &contents)?;
    Ok(())
}

impl Store {
    pub fn new(root: &str) -> Store {
        Store::with_supported_api(root, ApiRange::BASELINE)
    }

    pub fn with_supported_api(root: &str, supported_api: ApiRange) -> Store {
        Store {
            root: root.to_owned(),
            supported_api,
            state: Mutex::default(),
            shipped: RwLock::default(),
            found: Mutex::default(),
            before_run: RwLock::default(),
        }
    }

    pub(super) fn supported_api(&self) -> ApiRange {
        self.supported_api
    }

    pub(super) fn parse_supported(&self, name: &str, files: &Files) -> Result<Manifest, Error> {
        let manifest = parse_manifest(name, files)?;
        manifest.check_api(self.supported_api)?;
        Ok(manifest)
    }

    pub(super) fn parse_runnable(&self, name: &str, files: &Files) -> Result<Manifest, Error> {
        let manifest = self.parse_supported(name, files)?;
        manifest.refuse_commands_that_no_program_runs()?;
        Ok(manifest)
    }

    pub(super) fn root(&self) -> &str {
        &self.root
    }

    pub(super) fn state(&self) -> State<'_> {
        let removed_profiles = self.state.lock();
        State {
            removed_profiles,
            shipped: self.shipped_now(),
        }
    }

    fn shipped_now(&self) -> Shipped {
        self.shipped.read().clone()
    }

    pub fn set_before_run(&self, hear: BeforeRun) {
        *self.before_run.write() = Some(hear);
    }

    /// The caller holds no lock of the store.
    pub(super) fn may_run(&self, fs: &Fs, profile: &str, to: &Manifest) -> Result<(), Error> {
        let before_run = self.before_run.read().clone();
        before_run.map_or(Ok(()), |hear| hear(fs, profile, to))
    }

    pub fn set_built_in_gate(&self, name: &str, gate: Gate) {
        self.shipped.write().gates.insert(name.to_owned(), gate);
    }

    pub fn built_in_refusal(&self, name: &str) -> Result<(), Error> {
        self.shipped_now().built_in_refusal(name)
    }

    /// Refuses a name no module has, and a built-in module whose setting is off.
    pub fn access(&self, name: &str) -> Result<(), Error> {
        self.shipped_now().access(name)
    }

    pub fn set_plugin_modules(&self, provided: BTreeMap<String, PluginModule>) {
        let shipped = |(name, entry): (String, PluginModule)| {
            let contents = Contents {
                files: entry.files,
                executables: entry.executables,
            };
            let hash = contents.hash();
            let module = ShippedModule {
                plugin: entry.plugin,
                contents,
                hash,
            };
            (name, Arc::new(module))
        };
        let modules = provided.into_iter().map(shipped).collect();
        self.shipped.write().plugin_modules = modules;
    }

    pub fn folder(&self, profile: &str, name: &str) -> String {
        filepath::join(&[&self.root, profile, name])
    }

    pub(super) fn versions_folder(&self, profile: &str, name: &str) -> String {
        filepath::join(&[&self.root, profile, ".versions", name])
    }

    /// Holds the module's saved data, one JSON file per top-level name.
    pub fn data_folder(&self, profile: &str, name: &str) -> String {
        filepath::join(&[&self.root, profile, ".data", name])
    }

    /// Where the module's programs keep their own files, such as a session or a cache, across versions and restarts. A
    /// program finds it in ATTN_MODULE_FILES.
    pub fn files_folder(&self, profile: &str, name: &str) -> String {
        filepath::join(&[&self.root, profile, ".files", name])
    }

    /// A fresh copy of a version's files for one program to run in, so what the program writes beside itself never
    /// changes the version.
    pub fn run_folder(
        &self,
        fs: &Fs,
        profile: &str,
        program: &str,
        source: &Source,
    ) -> Result<String, Error> {
        let dir = filepath::join(&[&self.run_folders(profile, &source.name), program]);
        fill_run_folder(fs, &dir, source.files.clone(), source.executables.clone())?;
        Ok(dir)
    }

    /// Holds what an outpost keeps of its home's programs while its daemon runs: their run folders and the files that the
    /// home sent.
    pub fn outpost_folder(&self) -> String {
        filepath::join(&[&self.root, ".outpost"])
    }

    fn run_folders(&self, profile: &str, name: &str) -> String {
        filepath::join(&[&self.root, profile, ".run", name])
    }

    /// Holds a record of each program process the home runs, so the next home ends them.
    pub fn process_records(&self) -> String {
        filepath::join(&[&self.root, ".processes"])
    }

    /// Holds each program's stderr.
    pub fn program_logs(&self) -> String {
        filepath::join(&[&self.root, ".logs"])
    }

    pub fn list(&self, fs: &Fs, profile: &str) -> Result<Vec<Module>, Error> {
        let state = self.state();
        let mut names: BTreeSet<String> = built_ins()
            .into_iter()
            .filter(|name| state.built_in_refusal(name).is_ok())
            .map(str::to_owned)
            .collect();
        let shown = state.plugin_modules.keys();
        names.extend(
            shown
                .filter(|name| state.plugin_module(name).is_some())
                .cloned(),
        );
        let profile_folder = filepath::join(&[&self.root, profile]);
        let versions = filepath::join(&[&self.root, profile, ".versions"]);
        for dir in [profile_folder, versions] {
            for entry in read_dir_or_none(fs, &dir)? {
                let name = entry.file_name().to_string_lossy().into_owned();
                if entry.file_type().is_ok_and(|kind| kind.is_dir()) && valid_name(&name) {
                    names.insert(name);
                }
            }
        }
        let mut modules = Vec::new();
        for name in names {
            if state.built_in_refusal(&name).is_err() {
                continue;
            }
            let module = match self.module(fs, &state, profile, &name) {
                Ok(module) => module,
                Err(Error::Refused(refusal)) if refusal.code == codes::NOT_FOUND => continue,
                Err(err) => {
                    let folder = self.folder(profile, &name);
                    Module {
                        built_in: state.is_built_in(&name),
                        problems: problems_of(&err),
                        folder: match is_folder(fs, &folder) {
                            true => folder,
                            false => String::new(),
                        },
                        name,
                        ..Module::default()
                    }
                }
            };
            modules.push(module);
        }
        Ok(modules)
    }

    pub fn get(&self, fs: &Fs, profile: &str, name: &str) -> Result<Module, Error> {
        let state = self.state();
        state.access(name)?;
        self.module(fs, &state, profile, name)
    }

    pub(super) fn module(
        &self,
        fs: &Fs,
        state: &State,
        profile: &str,
        name: &str,
    ) -> Result<Module, Error> {
        let history = self.history(fs, profile, name)?;
        let folder = self.folder(profile, name);
        let mut module = Module {
            name: name.to_owned(),
            built_in: state.is_built_in(name),
            running: history.running(),
            stored_bytes: history.stored_bytes(),
            ..Module::default()
        };
        if let Some(shipped) = state.plugin_module(name) {
            module.plugin = shipped.plugin.clone();
        }
        if is_folder(fs, &folder) {
            module.folder = folder;
        }
        if module.folder.is_empty() && !module.runs() && history.versions.is_empty() {
            return Err(not_found(name).into());
        }
        let key = (profile.to_owned(), name.to_owned());
        let found = self.found.lock().get(&key).cloned();
        if let Some(found) = found
            && !module.folder.is_empty()
        {
            module.problems = found.problems.clone();
            module.changed =
                !found.problems.is_empty() || found.hash != running_hash(state, name, &history);
        }
        module.versions = history.versions;
        Ok(module)
    }

    /// The version of the module that runs, with its files.
    pub fn running(&self, fs: &Fs, profile: &str, name: &str) -> Result<Source, Error> {
        let state = self.state();
        state.access(name)?;
        self.running_source(fs, &state, profile, name)
    }

    pub(super) fn running_source(
        &self,
        fs: &Fs,
        state: &State,
        profile: &str,
        name: &str,
    ) -> Result<Source, Error> {
        let history = self.history(fs, profile, name)?;
        let version = history.running();
        if version == 0 && state.shipped(name).is_none() {
            return Err(not_found(name).into());
        }
        let running = self.version_contents(fs, state, profile, name, &history, version)?;
        let manifest = self.parse_supported(name, &running.files)?;
        let plugin = match state.plugin_module(name) {
            Some(shipped) if version == 0 => shipped.plugin.clone(),
            _ => String::new(),
        };
        Ok(Source {
            name: name.to_owned(),
            plugin,
            version,
            manifest,
            files: running.files,
            executables: running.executables,
        })
    }

    /// Every module of the profile that can run, as it runs; a module whose running version cannot be read or parsed is
    /// left out so it fails alone.
    pub fn sources(&self, fs: &Fs, profile: &str) -> Result<Vec<Source>, Error> {
        let modules = self.list(fs, profile)?;
        let state = self.state();
        let runnable = modules.iter().filter(|module| module.runs());
        Ok(runnable
            .filter_map(|module| self.running_source(fs, &state, profile, &module.name).ok())
            .collect())
    }

    /// Deletes one of the profile's own modules, its folder and its versions.
    pub fn remove(&self, fs: &Fs, profile: &str, name: &str) -> Result<(), Error> {
        let state = self.state();
        state.access(name)?;
        if state.is_built_in(name) {
            let message =
                format!("{name} is a built-in module: restore it to run it as attn ships it");
            return Err(refused(codes::BUILT_IN, message).into());
        }
        if let Some(shipped) = state.plugin_module(name) {
            let message = format!(
                "{name} comes from plugin {}: restore it to run it as the plugin ships it, or disable the plugin to remove it",
                shipped.plugin
            );
            return Err(refused(codes::BUILT_IN, message).into());
        }
        self.module(fs, &state, profile, name)?;
        for owned in [
            self.folder(profile, name),
            self.versions_folder(profile, name),
            self.data_folder(profile, name),
            self.files_folder(profile, name),
            self.run_folders(profile, name),
            self.starts_file_path(profile, name),
        ] {
            remove_all(fs, &owned)?;
        }
        self.found
            .lock()
            .remove(&(profile.to_owned(), name.to_owned()));
        Ok(())
    }

    pub fn remove_profile(&self, fs: &Fs, profile: &str) -> Result<(), Error> {
        let profile = profile.trim();
        if profile.is_empty() {
            return Ok(());
        }
        let mut state = self.state();
        state.removed_profiles.insert(profile.to_owned());
        self.found.lock().retain(|(of, _), _| of != profile);
        Ok(remove_all(fs, &filepath::join(&[&self.root, profile]))?)
    }

    /// Writes a new module's folder. A take of the folder runs it.
    pub fn create(
        &self,
        fs: &Fs,
        profile: &str,
        name: &str,
        files: Files,
    ) -> Result<Module, Error> {
        refuse_bad_name(name)?;
        let state = self.state();
        state.built_in_refusal(name)?;
        if state.is_built_in(name) {
            let message = format!(
                "{name} is a built-in module: to change it, pull it and push the changed copy"
            );
            return Err(refused(codes::EXISTS, message).into());
        }
        if let Some(shipped) = state.plugin_module(name) {
            let message = format!(
                "{name} comes from plugin {}: to change it, pull it and push the changed copy",
                shipped.plugin
            );
            return Err(refused(codes::EXISTS, message).into());
        }
        match self.module(fs, &state, profile, name) {
            Ok(_) => {
                let message = format!("this profile already has a module {name}");
                return Err(refused(codes::EXISTS, message).into());
            }
            Err(Error::Refused(refusal)) if refusal.code == codes::NOT_FOUND => {}
            Err(err) => return Err(err),
        }
        let contents = Contents {
            files,
            executables: Executables::new(),
        };
        write_folder(
            fs,
            &self.folder(profile, name),
            &Contents::default(),
            &contents,
        )?;
        self.module(fs, &state, profile, name)
    }
}

pub(super) fn read_dir_or_none(fs: &Fs, dir: &str) -> Result<Vec<std::fs::DirEntry>, Error> {
    match fs.read_dir(dir) {
        Ok(entries) => Ok(entries),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(err) => Err(attn_rt::golang::text::PathError::new("open", dir, err).into()),
    }
}

fn running_hash(state: &State, name: &str, history: &super::versions::History) -> String {
    let running = history.running();
    if running == 0 {
        let shipped = state.shipped(name);
        return shipped
            .map(|shipped| shipped.hash.clone())
            .unwrap_or_default();
    }
    let version = history.version(running);
    version
        .map(|version| version.hash.clone())
        .unwrap_or_default()
}

pub(super) fn known_name(name: &str) -> Result<(), Error> {
    match valid_name(name) {
        true => Ok(()),
        false => Err(not_found(name).into()),
    }
}

pub(super) fn not_found(name: &str) -> Refusal {
    refused(
        codes::NOT_FOUND,
        format!("this profile has no module {name}"),
    )
}

pub(super) fn refuse_bad_name(name: &str) -> Result<(), Error> {
    let message = if !valid_name(name) {
        format!(
            "{} is not a module name: use lowercase letters, digits and dashes, starting with a letter",
            quote(name)
        )
    } else if name == RESERVED_NAME {
        format!(
            "{} is where screens read attn's own data; name the module otherwise",
            quote(name)
        )
    } else {
        return Ok(());
    };
    Err(refused(codes::BAD_NAME, message).into())
}

pub(super) fn is_luau_file(name: &str) -> bool {
    name.ends_with(".luau") || filepath::base(name) == ".luaurc"
}

impl Source {
    fn runs_luau(&self) -> bool {
        let mentions = |content: &[u8]| {
            let lowered = content.to_ascii_lowercase();
            lowered.windows(4).any(|window| window == b"luau")
        };
        let programs = self.manifest.programs.iter();
        let run_lines = programs.flat_map(|program| &program.run);
        run_lines.into_iter().any(|arg| mentions(arg.as_bytes()))
            || self.files.iter().any(|(name, content)| {
                name != MANIFEST_NAME && !is_luau_file(name) && mentions(content)
            })
    }

    /// Names what a program runs from: every file of the version except module.toml (and the module's Luau files unless
    /// a program's run line or another non-Luau file mentions luau), plus the program's own entry.
    pub fn program_hash(&self, program: &Program) -> String {
        let count_luau = self.runs_luau();
        let mut sum = Sha256::new();
        let mut field = |content: &[u8]| {
            sum.update(format!("{}:", content.len()));
            sum.update(content);
        };
        for arg in &program.run {
            field(arg.as_bytes());
        }
        field(
            format!(
                "always={} every={}",
                program.when == Some(When::Always),
                attn_rt::golang::duration_string(program.every)
            )
            .as_bytes(),
        );
        if program.when == Some(When::Shown) {
            field(b"when=shown");
        }
        for (name, content) in &self.files {
            if name == MANIFEST_NAME || !part_of_module(name) || !count_luau && is_luau_file(name) {
                continue;
            }
            field(name.as_bytes());
            field(content);
        }
        hex(&sum.finalize())
    }
}
