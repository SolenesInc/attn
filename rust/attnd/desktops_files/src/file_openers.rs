//! Which tile opens a file of each type: the one that the user chose, or the first that says it does.

use std::collections::BTreeMap;
use std::sync::Arc;

use attn_documents::files::{Address, Error as FileError, Viewer};
use attn_documents::notebook;
use attn_foundation::command::{HandlerError, refuse};
use attn_foundation::{filetypes, setting};
use attn_garden::layouttree::{TILE_KIND_MODULE, TILE_KIND_NOTEBOOK};
use attn_modules::modules::{AttnKind, LocatedValue, codes};
use attn_protocol::{
    FileAddress, InspectFolderMessage, InspectFolderResult, PathAddress, ProfileID,
};
use attn_rt::files::outside;
use attn_rt::golang::{filepath, quote};
use attn_rt::{CancelCtx, golang};
use serde::Serialize;
use serde_json::json;

use crate::prelude::*;
use crate::tile_kinds::{NotebookTile, TILE_KINDS, rules_of_tile_kind};
use attnd_base::desktops_files::agent_tiles::AgentTile;
use attnd_base::modules::module_source::parse_module_screen;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;

const SYSTEM_OPENER: &str = "system";

#[derive(Default, Serialize)]
pub struct FileOpeners {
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

fn file_on(host: &str, path: &str) -> FileAddress {
    FileAddress {
        path: Some(PathAddress {
            host: Some(host.into()),
            path: path.into(),
        }),
        ..FileAddress::default()
    }
}

#[methods]
impl Daemon {
    async fn file_openers_of(&self, profile: &str) -> BTreeMap<String, FileOpeners> {
        if profile.is_empty() || !self.on(&setting::MODULES_ENABLED) {
            return BTreeMap::new();
        }
        let declared = self.module_screens_by_file_type(profile).await;
        let key = &setting::FILE_OPENERS.key;
        let chosen = self.store.for_profile(profile).setting(key).await;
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
        let sources = self.running_modules(profile).await.unwrap_or_else(|err| {
            self.logf(&format!("modules of profile {profile}: {err}"));
            Vec::new()
        });
        let mut by_type: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for source in &sources {
            for screen in &source.manifest.screens {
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
        if self.on(&setting::MODULES_ENABLED) {
            let key = &setting::FILE_OPENERS_EFFECTIVE.key;
            self.project_settings_updated(key).await;
        }
    }

    async fn machine_display_label(&self, host: &str) -> String {
        if self.is_here(host) {
            return self.name_of_this_machine().await;
        }
        if let Ok(machines) = self.machine_names().await
            && let Some(found) = machines.into_iter().find(|m| m.id == host)
            && !found.name.is_empty()
        {
            return found.name;
        }
        host.to_owned()
    }

    async fn open_placed_file(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        profile: &str,
        host: &str,
        path: &str,
        at: Address,
    ) -> Result<(String, String), HandlerError> {
        let by = Viewer {
            profile_id: profile.into(),
        };
        let files = self.addressed_files().await;
        let file = match files.open(ctx, &by, &at).await {
            Ok(file) => file,
            Err(FileError::Unreachable(_)) => {
                let name = self.machine_display_label(host).await;
                return Err(refuse(
                    codes::OFFLINE,
                    format!("{name} is not connected. Connect it and try again."),
                )
                .into());
            }
            Err(err) => return Err(refuse(codes::BAD_VALUE, err.to_string()).into()),
        };
        let (resolved_host, canonical) = files.place(&at, &*file);
        if canonical.is_empty() {
            let name = self.machine_display_label(host).await;
            return Err(refuse(
                codes::BAD_VALUE,
                format!("there is no file at {path} on {name}"),
            )
            .into());
        }
        Ok((self.machine_id_of(&resolved_host), canonical))
    }

    pub async fn placed_file(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        profile: &str,
        host: &str,
        path: &str,
    ) -> Result<(String, String), HandlerError> {
        let wire_host = if self.is_here(host) { "" } else { host };
        let at = Address::Path {
            host: wire_host.into(),
            path: path.into(),
        };
        self.open_placed_file(ctx, profile, host, path, at).await
    }

    async fn place_for_open(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        profile: &str,
        host: &str,
        path: &str,
    ) -> Result<(String, String), HandlerError> {
        let wire_host = if self.is_here(host) { "" } else { host };
        let at = self
            .file_address(profile, file_on(wire_host, path))
            .await
            .map_err(|err| HandlerError::from(refuse(codes::BAD_VALUE, err.to_string())))?;
        self.open_placed_file(ctx, profile, host, path, at).await
    }

    pub async fn placed_folder(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        profile: &str,
        host: &str,
        path: &str,
    ) -> Result<(String, String), HandlerError> {
        let target_host = (!self.is_here(host)).then(|| host.to_owned());
        let msg = InspectFolderMessage {
            host: target_host,
            profile_id: ProfileID::new(profile),
            path: path.into(),
            ..InspectFolderMessage::default()
        };
        let found: InspectFolderResult = match self.call(ctx, msg).await {
            Ok(found) => found,
            Err(err) => {
                let disconnected = self.outpost_unreachable(&err)
                    || err
                        .downcast_ref::<attn_links::bridge::Error>()
                        .is_some_and(|bridge| bridge.call_rejected().is_none());
                if !self.is_here(host) && disconnected {
                    let name = self.machine_display_label(host).await;
                    return Err(refuse(
                        codes::OFFLINE,
                        format!("{name} is not connected. Connect it and try again."),
                    )
                    .into());
                }
                return Err(err);
            }
        };
        let shown_path = found.path.as_deref().unwrap_or(path);
        if let Some(error) = found.error {
            let name = self.machine_display_label(host).await;
            let message = match error.as_str() {
                "not_found" => format!("there is no folder at {shown_path} on {name}"),
                "not_folder" => format!("{shown_path} on {name} is not a folder"),
                other => format!("{shown_path} on {name}: {other}"),
            };
            return Err(refuse(codes::BAD_VALUE, message).into());
        }
        Ok((self.machine_id_of(host), shown_path.to_owned()))
    }

    /// Opens the file in the tile that the user or a module chose for its type. False when there is none, or no such file.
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
            let found = self.place_for_open(ctx, &location.profile, host, &path);
            match found.await {
                Ok((host, path)) if !path.is_empty() => (host, path),
                _ => return Ok(false),
            }
        };
        let tile = AgentTile {
            session: location.session.clone(),
            ..self.file_tile(&opener, &host, &path)?
        };
        let record_host = if self.is_here(&host) { "" } else { &host };
        self.record_opened_file(&location, record_host, &path).await;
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
            let record_host = if self.is_here(host) { "" } else { host };
            let shown = NotebookTile {
                host: record_host.into(),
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
        let machine = self.machine_id_of(host);
        let subject = LocatedValue::new(AttnKind::File, path, &machine).to_serde_value();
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
