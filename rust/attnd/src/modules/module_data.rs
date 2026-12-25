use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Arc;

use attn_foundation::command::{Caller, HandlerError, Then, refuse};
use attn_foundation::command::{ModuleDataGetArgs, ModuleDataPutArgs, ModuleDataRemoveArgs};
use attn_markdown::json::Value;
use attn_modules::modules::{
    self, Change, DataName, Manifest, Source, Tree, codes, decode_value, format_path,
};
use attn_protocol::{ChangeModuleDataMessage, ModuleDataChangeResult};
use attn_rt::files::{self, Fs};
use attn_rt::gojson::Decoded;
use attn_rt::golang::compact_json;
use attn_rt::receive::{From, Holds, Recovery, Rules, within_profile};
use serde::Serialize;
use serde_json::value::RawValue;

use super::module_programs::{caller_kind, join_callers};
use super::module_source::{Loaded, refused_module};
use crate::daemon::websocket::WsClient;
use crate::daemon::{Daemon, Features};

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ModuleKey {
    pub profile: String,
    pub module: String,
}

impl ModuleKey {
    pub fn new(profile: &str, module: &str) -> ModuleKey {
        ModuleKey {
            profile: profile.into(),
            module: module.into(),
        }
    }
}

/// The data of every module that the home has read. Whoever holds it reads, changes, saves and sends in one step.
#[derive(Default)]
pub struct Trees(HashMap<ModuleKey, Held>);

/// A module's data. `saved` has each name the running version saves, and says whether the name's file holds what the tree
/// does.
#[derive(Default)]
struct Held {
    tree: Tree,
    saved: BTreeMap<String, bool>,
}

impl Trees {
    pub fn tree(
        &mut self,
        d: &Daemon,
        fs: &Fs,
        profile: &str,
        manifest: &Manifest,
    ) -> Result<&Tree, modules::Error> {
        Ok(&self.held(d, fs, profile, manifest)?.tree)
    }

    fn held(
        &mut self,
        d: &Daemon,
        fs: &Fs,
        profile: &str,
        manifest: &Manifest,
    ) -> Result<&mut Held, modules::Error> {
        let key = ModuleKey::new(profile, &manifest.name);
        if !self.0.contains_key(&key) {
            let tree = d.modules.store.load_saved(fs, profile, manifest)?;
            let saved = manifest.data.iter().filter(|data| data.saved);
            let saved = saved.map(|data| (data.name.clone(), true)).collect();
            self.0.insert(key.clone(), Held { tree, saved });
        }
        Ok(self.0.entry(key).or_default())
    }
}

impl Held {
    fn in_files(&mut self, names: Vec<String>) {
        self.saved
            .extend(names.into_iter().map(|name| (name, true)));
    }

    /// Each name with a value that the version saves and that no file holds yet.
    fn newly_saved(&self, manifest: &Manifest) -> Vec<String> {
        let newly = |data: &&DataName| {
            let is_in_file = self.saved.get(&data.name) == Some(&true);
            data.saved && !is_in_file && self.tree.0.contains_key(&data.name)
        };
        let names = manifest.data.iter().filter(newly);
        names.map(|data| data.name.clone()).collect()
    }

    /// What the caller of a failed save hears, where `holds` says what is so instead.
    fn not_saved(
        &mut self,
        d: &Daemon,
        manifest: &Manifest,
        err: modules::Error,
        holds: impl FnOnce(&Tree, &str) -> &'static str,
    ) -> modules::Error {
        let modules::Error::NotSaved(failed) = err else {
            return err;
        };
        let (module, name) = (&manifest.name, &failed.name);
        d.logf(&format!(
            "module {module}: saving data {name}: {}",
            failed.cause
        ));
        if failed.unrestored {
            self.saved.values_mut().for_each(|in_file| *in_file = false);
        }
        failed
            .refusal(&manifest.title, holds(&self.tree, name))
            .into()
    }
}

#[derive(Serialize)]
pub(super) struct DataChange {
    pub path: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub value: Option<Box<RawValue>>,
}

#[derive(Serialize)]
pub(super) struct DataChanged<'a> {
    event: &'static str,
    profile_id: &'a str,
    module: &'a str,
    changes: Vec<DataChange>,
}

#[derive(Serialize)]
struct DataResult {
    module: String,
    path: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    value: Option<Box<RawValue>>,
}

pub(super) fn data_changed<'a>(
    profile: &'a str,
    module: &'a str,
    changes: Vec<DataChange>,
) -> DataChanged<'a> {
    DataChanged {
        event: "module_data_changed",
        profile_id: profile,
        module,
        changes,
    }
}

fn holds(name: &str, value: &Value) -> DataChange {
    DataChange {
        path: vec![name.into()],
        value: raw(value),
    }
}

pub fn raw(value: &Value) -> Option<Box<RawValue>> {
    RawValue::from_string(compact_json(&value.to_string())).ok()
}

impl Daemon {
    /// Runs to its end once it has the data, also when the caller leaves.
    pub async fn with_module_data<T: Send + 'static>(
        self: &Arc<Self>,
        work: impl FnOnce(&Arc<Daemon>, &Fs, &mut Trees) -> T + Send + 'static,
    ) -> T {
        let mut trees = self.modules.data.clone().lock_owned().await;
        let d = self.clone();
        files::run(move |fs| work(&d, fs, &mut trees)).await
    }

    /// The one way a module's data changes: it asks `frame` for the changes to make, applies and saves them all or none, and
    /// sends what changed to the profile's apps as one event.
    pub fn change_module_data(
        self: &Arc<Self>,
        fs: &Fs,
        trees: &mut Trees,
        profile: &str,
        manifest: &Manifest,
        frame: impl FnOnce(&Tree) -> Result<Vec<Change>, HandlerError>,
    ) -> Result<bool, HandlerError> {
        self.require_active_home_module()?;
        let held = trees
            .held(self, fs, profile, manifest)
            .map_err(refused_module)?;
        let changes = frame(&held.tree)?;
        let mut names = BTreeSet::new();
        for change in &changes {
            let declared = manifest.check_change(change).map_err(refused_module)?;
            names.insert(declared.name.clone());
        }
        let saves = names.iter().any(|name| held.saved.contains_key(name));
        let mut draft = saves.then(|| held.tree.only(&names));
        let tree = draft.as_mut().unwrap_or(&mut held.tree);
        let (mut sent, mut unsaved) = (Vec::new(), BTreeSet::new());
        for change in changes {
            let told = DataChange {
                path: change.path.clone(),
                value: change
                    .value
                    .as_ref()
                    .filter(|value| !value.is_null())
                    .and_then(raw),
            };
            let name = change.path[0].clone();
            let changed = tree.apply(change);
            if held
                .saved
                .get(&name)
                .is_some_and(|in_file| changed || !in_file)
            {
                unsaved.insert(name);
            }
            if changed {
                sent.push(told);
            }
        }
        if let Some(draft) = draft {
            let unsaved = Vec::from_iter(unsaved);
            let store = &self.modules.store;
            if let Err(err) = store.save(fs, profile, &manifest.name, &draft, &unsaved) {
                let holds = |tree: &Tree, name: &str| match tree.0.contains_key(name) {
                    _ if names.len() > 1 => "No value in this change was updated.",
                    true => "The previous value is unchanged.",
                    false => "It still has no value.",
                };
                return Err(refused_module(held.not_saved(self, manifest, err, holds)));
            }
            held.tree.take_from(&names, draft);
            held.in_files(unsaved);
        }
        if sent.is_empty() {
            return Ok(false);
        }
        self.to_profile_clients(profile, &data_changed(profile, &manifest.name, sent));
        self.card_module_changed(&manifest.name);
        Ok(true)
    }

    /// Has another version of a module run once the files hold each value that the version saves and the one before did
    /// not, so the switch loses none. A value that cannot be saved refuses the version. The store calls it from the thread
    /// that it changes the module on.
    pub(super) fn switch_module_data(
        &self,
        fs: &Fs,
        profile: &str,
        to: &Manifest,
        run: &mut dyn FnMut() -> bool,
    ) -> Result<(), modules::Error> {
        let mut trees = self.modules.data.blocking_lock();
        let Some(held) = trees.0.get_mut(&ModuleKey::new(profile, &to.name)) else {
            run();
            return Ok(());
        };
        let names = held.newly_saved(to);
        if names.is_empty() {
            run();
            return Ok(());
        }
        let mut ran = false;
        let store = &self.modules.store;
        let saved = store.save_and(fs, profile, &to.name, &held.tree, &names, || {
            ran = run();
            ran
        });
        if let Err(err) = saved {
            return Err(held.not_saved(self, to, err, |_, _| "The running version stays."));
        }
        if ran {
            held.in_files(names);
        }
        Ok(())
    }

    /// Replaces every module that a client holds, with the data and programs of each. The event is queued while the data
    /// is held, so no later change to the data reaches the client before it.
    pub async fn send_every_module(
        self: &Arc<Self>,
        client: &Arc<WsClient>,
        profile: &str,
        sources: Vec<Source>,
    ) {
        #[derive(Serialize)]
        struct Sources<'a> {
            event: &'static str,
            profile_id: &'a str,
            modules: Vec<Loaded>,
        }
        let mut loaded = Vec::with_capacity(sources.len());
        for source in &sources {
            let programs = self.module_programs_event(profile, source).await.programs;
            loaded.push(Loaded::new(source, programs));
        }
        let (client, profile) = (client.clone(), profile.to_owned());
        self.with_module_data(move |d, fs, trees| {
            for (source, shown) in sources.iter().zip(&mut loaded) {
                match trees.tree(d, fs, &profile, &source.manifest) {
                    Ok(tree) => {
                        let values = tree.0.iter();
                        shown.data = values
                            .filter_map(|(name, value)| Some((name.clone(), raw(value)?)))
                            .collect();
                    }
                    Err(err) => {
                        d.logf(&format!("module {}: reading its data: {err}", source.name));
                    }
                }
            }
            let event = Sources {
                event: "module_sources",
                profile_id: &profile,
                modules: loaded,
            };
            d.send_while_on(&client, &profile, &event);
        })
        .await
    }

    pub async fn send_module_data(
        self: &Arc<Self>,
        client: &Arc<WsClient>,
        profile: &str,
        manifest: &Manifest,
    ) {
        let (client, profile, manifest) = (client.clone(), profile.to_owned(), manifest.clone());
        self.with_module_data(move |d, fs, trees| {
            let module = &manifest.name;
            match trees.tree(d, fs, &profile, &manifest) {
                Ok(tree) if tree.0.is_empty() => {}
                Ok(tree) => {
                    let held = tree.0.iter().map(|(name, value)| holds(name, value));
                    let event = data_changed(&profile, module, held.collect());
                    d.send_while_on(&client, &profile, &event);
                }
                Err(err) => d.logf(&format!("module {module}: reading its data: {err}")),
            }
        })
        .await
    }

    /// For a machine that is no longer the home.
    pub(super) async fn forget_all_module_data(&self) {
        self.modules.data.lock().await.0.clear();
    }

    /// Fits the data the home holds to a version that declares other names: a name no longer declared, or no longer at the
    /// home, goes, and a saved name newly declared, or read for the first time after a broken version is fixed, comes back
    /// from its file unless it has a value.
    pub async fn reconcile_module_data(self: &Arc<Self>, profile: &str, manifest: &Manifest) {
        let (profile, manifest) = (profile.to_owned(), manifest.clone());
        self.with_module_data(move |d, fs, trees| {
            let module = &manifest.name;
            let saved = d.modules.store.load_saved(fs, &profile, &manifest);
            let failed = saved.as_ref().err().map(|err| {
                d.logf(&format!("module {module}: reading its saved data: {err}"));
            });
            let key = ModuleKey::new(&profile, module);
            if failed.is_some() && !trees.0.contains_key(&key) {
                return;
            }
            let (saved, held) = (saved.unwrap_or_default(), trees.0.entry(key).or_default());
            let names: Vec<String> = held.tree.0.keys().cloned().collect();
            let gone = names
                .into_iter()
                .filter(|name| manifest.home_data(name).is_none());
            let mut changes = Vec::new();
            for name in gone {
                held.tree.0.remove(&name);
                changes.push(DataChange {
                    path: vec![name],
                    value: None,
                });
            }
            let unsaved = held.newly_saved(&manifest);
            let before = std::mem::take(&mut held.saved);
            for data in manifest.data.iter().filter(|data| data.saved) {
                let name = &data.name;
                if !before.contains_key(name)
                    && !held.tree.0.contains_key(name)
                    && let Some(value) = saved.0.get(name)
                {
                    held.tree.0.insert(name.clone(), value.clone());
                    changes.push(holds(name, value));
                }
                held.saved.insert(name.clone(), !unsaved.contains(name));
            }
            let store = &d.modules.store;
            match store.save(fs, &profile, module, &held.tree, &unsaved) {
                Ok(()) => held.in_files(unsaved),
                Err(err) => d.logf(&format!("module {module}: saving its data: {err}")),
            }
            if !changes.is_empty() {
                d.to_profile_clients(&profile, &data_changed(&profile, module, changes));
            }
        })
        .await
    }

    pub async fn forget_module_data(&self, profile: &str, module: &str) {
        let mut trees = self.modules.data.lock().await;
        trees.0.remove(&ModuleKey::new(profile, module));
    }

    pub async fn drop_profile_module_data(&self, profile: &str) {
        let mut trees = self.modules.data.lock().await;
        trees.0.retain(|key, _| key.profile != profile);
    }
}

fn parse_data_path(raw: Option<&RawValue>) -> Result<Vec<String>, HandlerError> {
    let bad = |message: String| HandlerError::from(refuse(codes::BAD_PATH, message));
    let given: Option<Vec<Option<String>>> = raw
        .map(|raw| raw.get().trim())
        .filter(|text| text.starts_with('['))
        .and_then(|text| serde_json::from_str(text).ok());
    let given = given.ok_or_else(|| {
        bad(r#"the path must be a JSON list of text, such as ["todo","milk"]"#.into())
    })?;
    let path: Vec<String> = given.into_iter().map(Option::unwrap_or_default).collect();
    if path.is_empty() {
        return Err(bad(
            "a path starts with one of the module's data names".into()
        ));
    }
    if path.iter().any(String::is_empty) {
        let path = format_path(&path);
        return Err(bad(format!("the path {path} has an empty key")));
    }
    Ok(path)
}

/// Refuses a plain put or remove of a surface's data, which changes only through its program's surface lines, so every
/// node passes the catalog's check.
pub fn refuse_surface_write(manifest: &Manifest, path: &[String]) -> Result<(), HandlerError> {
    match path.first() {
        Some(name) if manifest.surface(name) => Err(refuse(
            codes::NOT_ALLOWED,
            format!(
                "{}'s data {name} is a surface, which changes only through its program's surface lines",
                manifest.name
            ),
        )
        .into()),
        _ => Ok(()),
    }
}

impl Daemon {
    async fn module_data_target(
        self: &Arc<Self>,
        caller: &Caller,
        module: &str,
        path: Vec<String>,
    ) -> Result<(String, Manifest, Change, DataName), HandlerError> {
        let profile = self.modules_profile(caller).await?;
        let source = self.running_module(&profile, module).await;
        let manifest = source?.manifest;
        let change = Change::remove(path);
        let declared = manifest.check_change(&change).map_err(refused_module)?;
        let declared = declared.clone();
        Ok((profile, manifest, change, declared))
    }

    async fn run_module_data_get(
        self: Arc<Self>,
        _: attn_rt::CancelCtx,
        caller: Caller,
        a: ModuleDataGetArgs,
    ) -> Result<Then, HandlerError> {
        self.named_module(&caller, &a.module).await?;
        let path = parse_data_path(a.path.as_deref())?;
        let target = self.module_data_target(&caller, &a.module, path);
        let (profile, manifest, change, _) = target.await?;
        let read = self.with_module_data(move |d, fs, trees| {
            let tree = trees.tree(d, fs, &profile, &manifest)?;
            let value = tree.get(&change.path).and_then(raw);
            Ok::<_, modules::Error>((change.path, value))
        });
        let (path, value) = read.await?;
        Then::answer(&DataResult {
            module: a.module,
            path,
            value,
        })
    }

    async fn run_module_data_put(
        self: Arc<Self>,
        _: attn_rt::CancelCtx,
        caller: Caller,
        a: ModuleDataPutArgs,
    ) -> Result<Then, HandlerError> {
        self.named_module(&caller, &a.module).await?;
        let path = parse_data_path(a.path.as_deref())?;
        let value = decode_value(a.value.as_bytes()).map_err(refused_module)?;
        let written = self.write_module_data(&caller, &a.module, path, Some(value));
        Then::answer(&written.await?)
    }

    async fn run_module_data_remove(
        self: Arc<Self>,
        _: attn_rt::CancelCtx,
        caller: Caller,
        a: ModuleDataRemoveArgs,
    ) -> Result<Then, HandlerError> {
        self.named_module(&caller, &a.module).await?;
        let path = parse_data_path(a.path.as_deref())?;
        let written = self.write_module_data(&caller, &a.module, path, None);
        Then::answer(&written.await?)
    }

    pub async fn write_module_data(
        self: &Arc<Self>,
        caller: &Caller,
        module: &str,
        path: Vec<String>,
        value: Option<Value>,
    ) -> Result<ModuleDataChangeResult, HandlerError> {
        self.require_active_home_module()?;
        let target = self.module_data_target(caller, module, path);
        let (profile, manifest, mut change, declared) = target.await?;
        refuse_surface_write(&manifest, &change.path)?;
        let kind = caller_kind(caller);
        if !declared.allow.contains(&kind) {
            let message = format!(
                "{module}'s data {} may be written by {}, and this caller is the {}",
                declared.name,
                join_callers(&declared.allow),
                kind.text()
            );
            return Err(refuse(codes::NOT_ALLOWED, message).into());
        }
        change.value = value;
        let path = change.path.clone();
        let changed = self.with_module_data(move |d, fs, trees| {
            d.change_module_data(fs, trees, &profile, &manifest, |_| Ok(vec![change]))
        });
        Ok(ModuleDataChangeResult {
            changed: changed.await?,
            module: module.into(),
            path,
        })
    }

    /// Changes a module's data for the person pressing in an app, under the same check as the CLI's put and remove.
    async fn handle_change_module_data(
        self: Arc<Self>,
        from: From<Daemon>,
        msg: ChangeModuleDataMessage,
    ) {
        let person = Caller {
            profile: msg.profile_id,
            ..Caller::default()
        };
        let value = msg.value.as_ref().map(|value| {
            let written = attn_rt::golang::json(&Decoded(value)).map_err(HandlerError::from)?;
            decode_value(written.as_bytes()).map_err(HandlerError::from)
        });
        let written = match value.transpose() {
            Ok(value) => {
                self.write_module_data(&person, &msg.module, msg.path, value)
                    .await
            }
            Err(err) => Err(err),
        };
        let event = attn_protocol::ChangeModuleDataResultEvent {
            request_id: msg.request_id,
            success: written.is_ok(),
            error: written.as_ref().err().map(ToString::to_string),
            result: written.ok(),
            ..Default::default()
        };
        self.send_to_client(&from.client, &event);
    }
}

pub fn register(f: &mut Features) {
    f.catalog("module data get", Daemon::run_module_data_get);
    f.catalog("module data put", Daemon::run_module_data_put);
    f.catalog("module data remove", Daemon::run_module_data_remove);
    f.commands.app(
        Daemon::handle_change_module_data,
        Holds,
        within_profile(|d: &Daemon, profile, m: &ChangeModuleDataMessage| {
            Box::pin(d.require_client_profile(profile, &m.profile_id))
        }),
        Recovery::Served,
        Rules {
            refuses: Some(|d, client, m, refusal| {
                let refused = attn_protocol::ChangeModuleDataResultEvent {
                    request_id: m.request_id.clone(),
                    error: Some(refusal.reason().into()),
                    ..Default::default()
                };
                d.send_to_client(client, &refused);
            }),
            ..Rules::default()
        },
    );
}
