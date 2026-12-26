//! Which tile opens a file of each type: the one that the user chose, or the first that says it does.

use std::collections::BTreeMap;
use std::sync::Arc;

use attn_documents::files::{Address, Error, Viewer};
use attn_documents::notebook;
use attn_foundation::command::HandlerError;
use attn_foundation::{filetypes, setting};
use attn_garden::layouttree::{TILE_KIND_MODULE, TILE_KIND_NOTEBOOK};
use attn_protocol::{FileAddress, PathAddress};
use attn_rt::CancelCtx;
use attn_rt::files::outside;
use attn_rt::golang::{self, filepath, quote};
use serde::Serialize;
use serde_json::json;

use super::agent_tiles::AgentTile;
use super::tile_kinds::{NotebookTile, TILE_KINDS, rules_of_tile_kind};
use crate::daemon::{Daemon, Features};
use crate::modules::parse_module_screen;

const SYSTEM_OPENER: &str = "system";

#[derive(Default, Serialize)]
struct FileOpeners {
    #[serde(skip_serializing_if = "String::is_empty")]
    opener: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    default: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    chosen: String,
    options: Vec<String>,
}

pub fn register(f: &mut Features) {
    f.setting_check(&setting::FILE_OPENERS, |_, _, value| async move {
        validate_file_openers(&value)
    });
}

fn openers_of(file_type: &str, screens: &[String], chosen: &str) -> FileOpeners {
    let mut of = FileOpeners {
        chosen: chosen.into(),
        options: screens.to_vec(),
        ..FileOpeners::default()
    };
    for rules in TILE_KINDS {
        if !rules.opens(file_type) {
            continue;
        }
        if rules.opens_when_chosen {
            of.options.push(rules.kind.into());
        } else {
            of.default = rules.kind.into();
        }
    }
    if filetypes::opens_in_system_app(file_type) {
        of.options.push(SYSTEM_OPENER.into());
    }
    if let (true, Some(first)) = (of.default.is_empty(), screens.first()) {
        of.default.clone_from(first);
        of.opener.clone_from(first);
    }
    if of.options.iter().any(|option| option == chosen) {
        of.opener = match chosen {
            SYSTEM_OPENER => String::new(),
            chosen => chosen.into(),
        };
    }
    of
}

fn parse_file_openers(value: &str) -> Result<BTreeMap<String, String>, String> {
    if value.trim().is_empty() {
        return Ok(BTreeMap::new());
    }
    let chosen: Result<Option<BTreeMap<String, String>>, _> = serde_json::from_str(value);
    let chosen = chosen.map_err(|err| {
        format!(
            "{} is JSON from file type to opener, such as {{\"csv\": \"tables/grid\"}}: {err}",
            setting::FILE_OPENERS.key
        )
    })?;
    Ok(chosen.unwrap_or_default())
}

fn validate_file_openers(value: &str) -> Result<(), String> {
    for (file_type, opener) in parse_file_openers(value)? {
        if file_type.is_empty() || filetypes::of(&format!("file.{file_type}")) != file_type {
            return Err(format!(
                "a file type is a lower-case extension without its dot, such as csv, not {}",
                quote(&file_type)
            ));
        }
        if opener == SYSTEM_OPENER {
            if !filetypes::opens_in_system_app(&file_type) {
                return Err(format!(
                    "attn does not hand .{file_type} files to the system's app from a link"
                ));
            }
        } else if let Some(rules) = rules_of_tile_kind(&opener) {
            if !rules.opens(&file_type) {
                return Err(format!("a {opener} tile does not open .{file_type} files"));
            }
        } else if parse_module_screen(&opener).is_err() {
            return Err(format!(
                "{} does not open files: name {SYSTEM_OPENER}, a tile kind or a module's screen as <module>/<screen>",
                quote(&opener)
            ));
        }
    }
    Ok(())
}

pub struct PlacedFile {
    pub at: Address,
    /// Empty for this machine.
    pub host: String,
    pub path: String,
}

impl Daemon {
    async fn file_openers_of(&self, profile: &str) -> BTreeMap<String, FileOpeners> {
        if profile.is_empty() || !setting::parse_bool(&self.setting(&setting::TILE_CALLS_ENABLED)) {
            return BTreeMap::new();
        }
        let declared = self.module_screens_by_file_type(profile).await;
        let key = &setting::FILE_OPENERS.key;
        let chosen = self.store.profile_setting(profile, key).await;
        let chosen = parse_file_openers(&chosen).unwrap_or_else(|err| {
            self.logf(&format!("file openers of profile {profile}: {err}"));
            BTreeMap::new()
        });
        let types = declared.keys().chain(chosen.keys());
        let openers = types.map(|file_type| {
            let screens = declared.get(file_type).map_or(&[][..], Vec::as_slice);
            let choice = chosen.get(file_type).map_or("", String::as_str);
            (file_type.clone(), openers_of(file_type, screens, choice))
        });
        openers.collect()
    }

    async fn module_screens_by_file_type(&self, profile: &str) -> BTreeMap<String, Vec<String>> {
        if !setting::parse_bool(&self.setting(&setting::MODULES_ENABLED)) {
            return BTreeMap::new();
        }
        let sources = self.running_modules(profile).await.unwrap_or_else(|err| {
            self.logf(&format!("modules of profile {profile}: {err}"));
            Vec::new()
        });
        let shows_surfaces = setting::parse_bool(&self.setting(&setting::SURFACES_ENABLED));
        let mut by_type: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for source in &sources {
            for screen in &source.manifest.screens {
                if !screen.surface.is_empty() && !shows_surfaces {
                    continue;
                }
                for file_type in &screen.opens {
                    let screens = by_type.entry(file_type.clone()).or_default();
                    screens.push(format!("{}/{}", source.name, screen.name));
                }
            }
        }
        by_type.values_mut().for_each(|screens| screens.sort());
        by_type
    }

    /// The file types that a module opens or that the user chose an opener for, as JSON. Empty without any.
    pub async fn file_openers_setting(&self, profile: &str) -> String {
        let openers = self.file_openers_of(profile).await;
        if openers.is_empty() {
            return String::new();
        }
        golang::json(&openers).unwrap_or_default()
    }

    /// Tells the apps which tiles open which files, after the screens of the modules changed.
    pub async fn send_file_openers(self: &Arc<Self>) {
        if self.on(&setting::TILE_CALLS_ENABLED) {
            let key = &setting::FILE_OPENERS_EFFECTIVE.key;
            self.project_settings_updated(key).await;
        }
    }

    async fn takes_remote_files(&self, profile: &str, opener: &str) -> bool {
        let Ok((module, screen)) = parse_module_screen(opener) else {
            return false;
        };
        let source = self.running_module(profile, module).await;
        source.is_ok_and(|source| {
            let mut screens = source.manifest.screens.iter();
            screens.any(|declared| declared.name == screen && declared.remote_files)
        })
    }

    /// The file at the path on the machine, opened, with the machine and the path that the app shows it under.
    pub async fn placed_file(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        profile: &str,
        host: &str,
        path: &str,
    ) -> Result<PlacedFile, Error> {
        let address = FileAddress {
            path: Some(PathAddress {
                host: Some(host.into()),
                path: path.into(),
            }),
            ..FileAddress::default()
        };
        let at = self.file_address(profile, address).await?;
        let by = Viewer {
            profile_id: profile.into(),
        };
        let files = self.addressed_files().await;
        let file = files.open(ctx, &by, &at).await?;
        let (host, path) = files.place(&at, &*file);
        Ok(PlacedFile { at, host, path })
    }

    /// Opens the file in the tile that the user or a module chose for its type. False when there is
    /// none, no such file, or a file on an outpost that the tile does not take.
    pub(super) async fn open_in_chosen_tile(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        host: &str,
        path: &str,
        caller: &str,
        profile: &str,
    ) -> Result<bool, HandlerError> {
        let location = self.current_agent_in_profile(caller, profile).await?;
        let path = filepath::clean(path);
        let mut openers = self.file_openers_of(&location.profile).await;
        let of_type = openers.remove(&filetypes::of(&path)).unwrap_or_default();
        let opener = of_type.opener;
        if opener.is_empty() {
            return Ok(false);
        }
        let (host, path) = if host.is_empty() {
            let named = path.clone();
            if !outside(move |fs| fs.metadata(&named).is_ok_and(|info| info.is_file())).await {
                return Ok(false);
            }
            (String::new(), path)
        } else {
            if !self.takes_remote_files(&location.profile, &opener).await {
                return Ok(false);
            }
            let found = self.placed_file(ctx, &location.profile, host, &path);
            match found.await {
                Ok(found) if !found.path.is_empty() => (found.host, found.path),
                _ => return Ok(false),
            }
        };
        let tile = AgentTile {
            session: location.session.clone(),
            ..self.file_tile(&opener, &host, &path)?
        };
        self.record_opened_file(&location, &host, &path).await;
        let _opening = self.desktops_files.opening_tiles.lock().await;
        let (desktop, tile) = self.open_agent_tile(location, &tile, false).await?;
        let desktop = desktop.id;
        self.logf(&format!(
            "open: {path} in {opener} as {tile} on desktop {desktop}"
        ));
        Ok(true)
    }

    fn file_tile(&self, opener: &str, host: &str, path: &str) -> Result<AgentTile, HandlerError> {
        if opener == TILE_KIND_NOTEBOOK {
            let shown = NotebookTile {
                host: String::new(),
                root: filepath::dir(path),
                path: filepath::base(path).into(),
            };
            return Ok(AgentTile {
                id: format!("notebook-tile-{}", uuid::Uuid::new_v4()),
                kind: opener.into(),
                params: golang::json(&shown)?,
                session: String::new(),
            });
        }
        let (module, screen) = parse_module_screen(opener)?;
        let mut subject = json!({"path": path});
        if !host.is_empty() {
            subject["machine"] = host.into();
        }
        let requested = json!({"module": module, "screen": screen, "subject": subject});
        let params = self.module_tile_params(&requested.to_string())?;
        let hash = notebook::hash(params.as_bytes());
        Ok(AgentTile {
            id: format!("tile-module-{}", &hash[..16]),
            kind: TILE_KIND_MODULE.into(),
            params,
            session: String::new(),
        })
    }
}
