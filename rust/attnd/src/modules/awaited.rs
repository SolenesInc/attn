use attn_foundation::setting::SURFACES_ENABLED;
use attn_garden::layouttree::TileLeaf;
use attn_garden::profiles::{self, Code, Desktop};
use attn_protocol::LeafMoved;
use attn_rt::gojson;
use attn_rt::golang::quote;
use attn_store::StoreError;

use crate::daemon::Daemon;

gojson::from_json! {
    pub struct SurfaceTile {
        pub surface: String,
        pub title: String,
        pub host: String,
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
        let folder = self.data_dir.join("modules").join(profile);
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
        let modules = self.data_dir.join("modules");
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
        let modules = self.data_dir.join("modules");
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
