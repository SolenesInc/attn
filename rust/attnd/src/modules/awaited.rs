use std::collections::BTreeMap;
use std::io::ErrorKind;
use std::path::PathBuf;
use std::sync::Arc;

use attn_foundation::command::{Caller, HandlerError};
use attn_foundation::setting::{MODULES_ENABLED, SURFACES_ENABLED, Setting, parse_bool};
use attn_garden::layouttree::TileLeaf;
use attn_garden::profiles::{self, Code, Desktop};
use attn_modules::modules::{Source, valid_name};
use attn_protocol::{LeafMoved, ModuleCommandRunResult, ModuleRunTile};
use attn_rt::CancelCtx;
use attn_rt::files;
use attn_rt::gojson;
use attn_rt::golang::filepath::join;
use attn_rt::golang::text::os_error;
use attn_rt::golang::{self, quote};
use attn_store::StoreError;
use serde_json::value::RawValue;
use serde_json::{Map, Value, json};

use crate::daemon::Daemon;
use crate::daemon::websocket::WsClient;

// Go's own number and receipt: a subject is a small JSON identifier such as {"item":"a","kind":"page"}, ~27 bytes; 4 KiB
// sits past real use as a tripwire against oversized tile parameters.
const MODULE_TILE_SUBJECT_MAX_BYTES: usize = 4 << 10;

gojson::from_json! {
    pub struct ModuleTile {
        pub module: String,
        pub screen: String,
        | subject,
    }

    struct ModuleTileSubject {
        path: String,
    }

    pub struct SurfaceTile {
        pub surface: String,
        pub title: String,
        pub host: String,
    }
}

impl ModuleTile {
    /// The screen, and the file that it shows.
    pub fn title(&self) -> String {
        let subject = gojson::read::<ModuleTileSubject>(self.subject.text().as_bytes());
        let path = subject.unwrap_or_default().path;
        let file = match path.is_empty() {
            true => "",
            false => golang::filepath::base(&path),
        };
        let shown = format!("{}/{} {file}", self.module, self.screen);
        shown.trim().into()
    }
}

/// What the tile of a module shows, or None when its params are not a module's.
pub fn module_tile_of(params: &str) -> Option<ModuleTile> {
    let tile: Option<Option<ModuleTile>> = gojson::read(params.as_bytes());
    tile.map(Option::unwrap_or_default)
}

/// A call of a command that a module's program runs.
#[expect(dead_code, reason = "the programs of modules are not converted")]
pub struct ModuleCall {
    pub module: String,
    pub command: String,
    pub run_id: String,
    pub args: Map<String, Value>,
    /// The tile that it was called from.
    pub tile: Option<ModuleRunTile>,
}

pub fn parse_module_screen(value: &str) -> Result<(&str, &str), String> {
    let (module, screen) = value.trim().split_once('/').unwrap_or((value.trim(), ""));
    if valid_name(module) && valid_name(screen) {
        return Ok((module, screen));
    }
    Err(format!(
        "a module screen is <module>/<screen>, such as sessions/sessions, not {}",
        quote(value)
    ))
}

fn canonical_module_subject(raw: &str) -> Result<Option<String>, String> {
    let too_long = |bytes: usize| {
        format!(
            "module tile subject is {bytes} bytes; at most {MODULE_TILE_SUBJECT_MAX_BYTES} are supported"
        )
    };
    if raw.is_empty() || raw == "null" {
        return Ok(None);
    }
    if raw.len() > MODULE_TILE_SUBJECT_MAX_BYTES {
        return Err(too_long(raw.len()));
    }
    let canonical = canonical_json(raw).map_err(|err| err.to_string())?;
    match canonical.len() {
        bytes if bytes > MODULE_TILE_SUBJECT_MAX_BYTES => Err(too_long(bytes)),
        _ => Ok(Some(canonical)),
    }
}

/// The JSON with its names in order and without spaces. A number keeps its spelling.
fn canonical_json(raw: &str) -> serde_json::Result<String> {
    match raw.as_bytes().first() {
        Some(b'{') => {
            let fields: BTreeMap<String, Box<RawValue>> = serde_json::from_str(raw)?;
            let fields = fields.iter().map(|(name, value)| {
                Ok(format!(
                    "{}:{}",
                    golang::json(name)?,
                    canonical_json(value.get())?
                ))
            });
            let fields: Vec<String> = fields.collect::<serde_json::Result<_>>()?;
            Ok(format!("{{{}}}", fields.join(",")))
        }
        Some(b'[') => {
            let items: Vec<Box<RawValue>> = serde_json::from_str(raw)?;
            let items = items.iter().map(|item| canonical_json(item.get()));
            let items: Vec<String> = items.collect::<serde_json::Result<_>>()?;
            Ok(format!("[{}]", items.join(",")))
        }
        Some(b'"') => golang::json(&serde_json::from_str::<String>(raw)?),
        _ => Ok(raw.into()),
    }
}

pub fn parse_surface_tile_params(raw: &str) -> Result<SurfaceTile, String> {
    let tile: Option<Option<SurfaceTile>> = gojson::read(raw.as_bytes());
    let tile = tile
        .ok_or_else(|| format!("surface tile_params {raw} are not {{\"surface\", \"title\"?}}"))?;
    let tile = tile.unwrap_or_default();
    let id = tile.surface.strip_prefix("sf-").unwrap_or_default();
    if id.is_empty()
        || !id
            .bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
    {
        let named = quote(&tile.surface);
        return Err(format!(
            "surface tile_params name {named}, expected an id such as sf-7k3f9m"
        ));
    }
    Ok(tile)
}

impl Daemon {
    /// The modules that the client's profile shows. None is loaded yet.
    pub fn send_module_sources(&self, client: &Arc<WsClient>) {
        self.send_to_client(
            client,
            &json!({"event": "module_sources", "modules": [], "profile_id": client.selected_profile()}),
        );
    }

    fn needs_on(&self, tile: &str, setting: &Setting) -> Result<(), StoreError> {
        if parse_bool(&self.setting(setting)) {
            return Ok(());
        }
        let reason = format!("a {tile} tile needs the setting {} on", setting.key);
        Err(profiles::Error::new(Code::Invalid, reason).into())
    }

    /// The params that a module's tile keeps. A tile opens on a screen that no module has yet, as in Go.
    pub fn module_tile_params(&self, params: &str) -> Result<String, StoreError> {
        self.needs_on("module", &MODULES_ENABLED)?;
        let invalid =
            |reason: String| StoreError::from(profiles::Error::new(Code::Invalid, reason));
        let tile: Option<Option<ModuleTile>> = gojson::read(params.as_bytes());
        let tile = tile.ok_or_else(|| {
            invalid(format!(
                "module tile_params {params} are not {{\"module\", \"screen\"}}"
            ))
        })?;
        let ModuleTile {
            module,
            screen,
            subject,
        } = tile.unwrap_or_default();
        let named = format!("{module}/{screen}");
        let (module, screen) = parse_module_screen(&named).map_err(invalid)?;
        let mut kept = format!(r#"{{"module":"{module}","screen":"{screen}""#);
        if let Some(subject) = canonical_module_subject(subject.text()).map_err(invalid)? {
            kept.push_str(r#","subject":"#);
            kept.push_str(&subject);
        }
        kept.push('}');
        Ok(kept)
    }

    /// The params that the tile of a surface keeps. No surface is open yet.
    pub fn surface_tile_params(&self, _profile: &str, params: &str) -> Result<String, StoreError> {
        self.needs_on("surface", &SURFACES_ENABLED)?;
        let tile = parse_surface_tile_params(params)
            .map_err(|reason| profiles::Error::new(Code::Invalid, reason))?;
        let reason = format!("no surface {} in this profile", tile.surface);
        Err(profiles::Error::new(Code::NotFound, reason).into())
    }

    /// The open surfaces go with their tiles. None is open yet.
    pub fn surface_tiles_moved(&self, _moved: &[LeafMoved]) {}

    /// Closes the surface that the tile showed, unless an ask shows it. `shown` is the tile when it was a surface's.
    pub async fn surface_tile_closed(&self, _: &Desktop, _tile: &str, _shown: Option<TileLeaf>) {}

    /// Closes the surfaces that the desktop showed, unless an ask shows them.
    pub async fn close_desktop_surfaces(&self, _: &Desktop) {}

    /// Closes the surfaces of a profile that is gone. None is open yet.
    pub async fn close_profile_surfaces(&self, _profile: &str) {}

    /// Runs the modules that the profile has a folder of. None runs yet.
    pub async fn set_up_modules_of(self: &Arc<Self>, _profile: &str) {}

    /// Ends the programs of a profile that is gone, and removes the modules with their files. No program runs yet.
    pub async fn remove_modules_of_profile(&self, profile: &str) {
        let folder = self.data_root.join("modules").join(profile);
        let removed = files::run(move |fs| fs.remove_dir_all(folder)).await;
        if let Err(err) = removed
            && err.kind() != ErrorKind::NotFound
        {
            self.logf(&format!(
                "delete profile {profile}: remove module folder: {}",
                os_error(&err)
            ));
        }
    }

    /// Where the module's programs keep their own files, across versions and restarts.
    pub fn module_files_folder(&self, profile: &str, name: &str) -> PathBuf {
        let modules = self.data_root.join("modules");
        modules.join(profile).join(".files").join(name)
    }

    /// The profile whose modules a caller works with.
    pub async fn modules_profile(&self, profile: &str) -> Result<String, HandlerError> {
        if !parse_bool(&self.setting(&MODULES_ENABLED)) {
            return Err(MODULES_ENABLED.refusal().into());
        }
        let profile = self.resolve_garden_profile("", profile, "").await?;
        Ok(profile.id)
    }

    /// The folder that a person edits the module in. Without a name it is the folder of all of the profile's modules.
    pub fn module_folder(&self, profile: &str, name: &str) -> String {
        let modules = self.data_root.join("modules");
        join(&[&modules.to_string_lossy(), profile, name])
    }

    /// The profile of a caller that names a module, once what was changed in the module's folder is taken.
    pub async fn named_module(&self, caller: &Caller, _: &str) -> Result<String, HandlerError> {
        if !parse_bool(&self.setting(&MODULES_ENABLED)) {
            return Err(MODULES_ENABLED.refusal().into());
        }
        let profile = self
            .resolve_garden_profile(&caller.session, &caller.profile, "")
            .await?;
        Ok(profile.id)
    }

    /// Hands the call to the program that runs the command. None runs yet.
    pub async fn run_module_command(
        &self,
        _: &CancelCtx,
        _: &Caller,
        profile: &str,
        call: ModuleCall,
    ) -> Result<ModuleCommandRunResult, HandlerError> {
        self.require_running_module(profile, &call.module).await?;
        Ok(ModuleCommandRunResult::default())
    }

    /// Whether a program of the module is started. None runs yet.
    pub async fn runs_a_module_program(&self, _profile: &str, _: &Source) -> bool {
        false
    }

    /// The version of the module that the profile runs. None is loaded yet.
    pub async fn running_module(&self, profile: &str, name: &str) -> Result<Source, HandlerError> {
        self.require_running_module(profile, name).await?;
        Ok(Source::default())
    }

    /// The versions of all modules that the profile runs. None is loaded yet.
    pub async fn running_modules(&self, _profile: &str) -> Result<Vec<Source>, HandlerError> {
        Ok(Vec::new())
    }

    /// Refuses a module that the profile does not run. None is loaded yet.
    pub async fn require_running_module(&self, _: &str, name: &str) -> Result<(), HandlerError> {
        Err(format!("this profile has no module {name}").into())
    }
}
