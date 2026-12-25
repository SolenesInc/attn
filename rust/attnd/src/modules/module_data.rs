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
pub struct Trees(HashMap<ModuleKey, Tree>);

impl Trees {
    pub fn tree(
        &mut self,
        d: &Daemon,
        fs: &Fs,
        profile: &str,
        manifest: &Manifest,
    ) -> Result<&mut Tree, modules::Error> {
        let key = ModuleKey::new(profile, &manifest.name);
        if !self.0.contains_key(&key) {
            let tree = d.modules.store.load_saved(fs, profile, manifest)?;
            self.0.insert(key.clone(), tree);
        }
        Ok(self.0.entry(key).or_default())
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
        let tree = trees
            .tree(self, fs, profile, manifest)
            .map_err(refused_module)?;
        let changes = frame(tree)?;
        let mut saved = BTreeMap::new();
        for change in &changes {
            let declared = manifest.check_change(change).map_err(refused_module)?;
            saved.insert(declared.name.clone(), declared.saved);
        }
        let mut draft = saved
            .values()
            .any(|saved| *saved)
            .then(|| tree.only(saved.keys()));
        let changed = draft.as_mut().unwrap_or(&mut *tree);
        let (mut sent, mut saves) = (Vec::new(), BTreeSet::new());
        for change in changes {
            let told = DataChange {
                path: change.path.clone(),
                value: change
                    .value
                    .as_ref()
                    .filter(|value| !value.is_null())
                    .and_then(raw),
            };
            if changed.apply(change) {
                if saved.get(&told.path[0]) == Some(&true) {
                    saves.insert(told.path[0].clone());
                }
                sent.push(told);
            }
        }
        if sent.is_empty() {
            return Ok(false);
        }
        if let Some(draft) = draft {
            let holds = |name: &str| match tree.0.contains_key(name) {
                _ if saved.len() > 1 => "No value in this change was updated.",
                true => "The previous value is unchanged.",
                false => "It still has no value.",
            };
            self.save_module_data(fs, profile, manifest, &draft, &Vec::from_iter(saves), holds)
                .map_err(refused_module)?;
            tree.take_from(saved.keys(), draft);
        }
        self.to_profile_clients(profile, &data_changed(profile, &manifest.name, sent));
        self.card_module_changed(&manifest.name);
        Ok(true)
    }

    /// Saves all of the names or none. A refusal says why, and what `holds` gives for the name that failed.
    fn save_module_data(
        &self,
        fs: &Fs,
        profile: &str,
        manifest: &Manifest,
        tree: &Tree,
        names: &[String],
        holds: impl FnOnce(&str) -> &'static str,
    ) -> Result<(), modules::Error> {
        let (store, module) = (&self.modules.store, &manifest.name);
        match store.save(fs, profile, module, tree, names) {
            Err(modules::Error::NotSaved(failed)) => {
                let (name, cause) = (&failed.name, &failed.cause);
                self.logf(&format!("module {module}: saving data {name}: {cause}"));
                Err(failed.refusal(&manifest.title, holds(name)).into())
            }
            saved => saved,
        }
    }

    /// Writes each value that a version about to run saves and that no file holds, so none is lost when it runs. The store
    /// calls it from the thread that it changes the module on.
    pub(super) fn save_newly_saved_data(
        &self,
        fs: &Fs,
        profile: &str,
        to: &Manifest,
    ) -> Result<(), modules::Error> {
        let trees = self.modules.data.blocking_lock();
        let Some(tree) = trees.0.get(&ModuleKey::new(profile, &to.name)) else {
            return Ok(());
        };
        let in_files = self.modules.store.load_saved(fs, profile, to);
        let names = tree.not_in_files(&in_files.unwrap_or_default(), to);
        self.save_module_data(
            fs,
            profile,
            to,
            tree,
            &names,
            |_| "The running version stays.",
        )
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
    /// from its file unless it has a value, which the file then gets.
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
            let (saved, tree) = (saved.unwrap_or_default(), trees.0.entry(key).or_default());
            let names: Vec<String> = tree.0.keys().cloned().collect();
            let gone = names
                .into_iter()
                .filter(|name| manifest.home_data(name).is_none());
            let mut changes = Vec::new();
            for name in gone {
                tree.0.remove(&name);
                changes.push(DataChange {
                    path: vec![name],
                    value: None,
                });
            }
            let unsaved = tree.not_in_files(&saved, &manifest);
            if let Err(err) = d.modules.store.save(fs, &profile, module, tree, &unsaved) {
                d.logf(&format!("module {module}: saving its data: {err}"));
            }
            for (name, value) in saved.0.iter() {
                if !tree.0.contains_key(name) {
                    tree.0.insert(name.clone(), value.clone());
                    changes.push(holds(name, value));
                }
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
