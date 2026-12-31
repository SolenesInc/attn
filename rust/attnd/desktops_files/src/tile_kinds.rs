use attn_foundation::filetypes;
use attn_garden::layouttree::*;
use attn_protocol::ProfileErrorCode;
use attn_rt::golang::{filepath, quote};
use attn_rt::{gojson, golang};
use attn_store::StoreError;
use serde::Serialize;

use crate::browser::validate_browser_url;
use crate::prelude::*;
use crate::refused;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;

/// What holds for every tile of a kind.
pub struct TileKindRules {
    pub kind: &'static str,
    pub may_drop_params: bool,
    pub has_tabs: bool,
    /// The file types that it shows, in lists.
    opens: &'static [&'static [&'static str]],
    /// Whether it opens a file only when the user chose it for that type.
    pub opens_when_chosen: bool,
    /// The commands that act on what it shows.
    pub methods: MethodFamily,
    /// Whether an app's browser draws it, and so pictures it.
    pub browser_page: bool,
    /// Why an agent may not press in it, when it may not.
    pub refuses_press: &'static str,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct MethodFamily {
    pub family: &'static str,
    /// The argument that names what the tile shows, which the tile fills in. Empty when none does.
    pub filled_arg: &'static str,
}

const fn methods(family: &'static str, filled_arg: &'static str) -> MethodFamily {
    MethodFamily { family, filled_arg }
}

pub const TILE_KIND_TERMINAL: &str = "terminal";

pub const TILE_KIND_CHAT: &str = "chat";

const PRESS_COUNTS_AS_THE_USERS: &str = "a press in this tile would count as the user's own; {attn tile show} lists its methods, and {attn tile call} runs one";

impl TileKindRules {
    pub fn opens(&self, file_type: &str) -> bool {
        self.opens.iter().any(|types| types.contains(&file_type))
    }

    pub fn file_types(&self) -> Vec<String> {
        let types = self.opens.iter().copied().flatten();
        types.map(|file_type| (*file_type).into()).collect()
    }
}

const fn plain(kind: &'static str) -> TileKindRules {
    TileKindRules {
        kind,
        may_drop_params: false,
        has_tabs: false,
        opens: &[],
        opens_when_chosen: false,
        methods: methods("", ""),
        browser_page: false,
        refuses_press: "",
    }
}

/// The kinds of a tile that shows a session, which the arrangement keeps as a pane.
const PANE_KINDS: &[TileKindRules] = &[
    TileKindRules {
        methods: methods("terminal", "terminal"),
        refuses_press: "a terminal's keys go through {attn terminal send}, which checks who may type there",
        ..plain(TILE_KIND_TERMINAL)
    },
    TileKindRules {
        methods: methods("agent", "target"),
        refuses_press: "a press in a chat could answer a question that is for the user; message its agent with {attn agent msg}",
        ..plain(TILE_KIND_CHAT)
    },
];

pub const TILE_KINDS: &[TileKindRules] = &[
    TileKindRules {
        opens: &[filetypes::MARKDOWN],
        methods: methods("doc", "path"),
        refuses_press: PRESS_COUNTS_AS_THE_USERS,
        ..plain(TILE_KIND_MARKDOWN)
    },
    TileKindRules {
        may_drop_params: true,
        has_tabs: true,
        browser_page: true,
        methods: methods("browser", "tile"),
        refuses_press: "a browser page takes its input through {attn browser click}, {attn browser type} and {attn browser press}, which take the tile too",
        ..plain(TILE_KIND_BROWSER)
    },
    TileKindRules {
        methods: methods("seed", "seed"),
        refuses_press: PRESS_COUNTS_AS_THE_USERS,
        ..plain(TILE_KIND_SEED)
    },
    TileKindRules {
        may_drop_params: true,
        opens: &[filetypes::MARKDOWN, filetypes::TEXT],
        opens_when_chosen: true,
        methods: methods("doc", "path"),
        refuses_press: PRESS_COUNTS_AS_THE_USERS,
        ..plain(TILE_KIND_NOTEBOOK)
    },
    TileKindRules {
        methods: methods("machine", ""),
        refuses_press: PRESS_COUNTS_AS_THE_USERS,
        ..plain(TILE_KIND_MACHINES)
    },
    TileKindRules {
        browser_page: true,
        methods: methods("artifact", "artifact"),
        refuses_press: "an artifact's page takes no input from agents; ask the user to try it",
        ..plain(TILE_KIND_ARTIFACT)
    },
    plain(TILE_KIND_MODULE),
    TileKindRules {
        methods: methods("surface", "surface"),
        ..plain(TILE_KIND_SURFACE)
    },
];

pub fn rules_of_tile_kind(kind: &str) -> Option<&'static TileKindRules> {
    TILE_KINDS.iter().find(|rules| rules.kind == kind)
}

/// The rules of any tile, with those that show a session.
pub fn rules_of_placed_kind(kind: &str) -> &'static TileKindRules {
    const UNKNOWN: &TileKindRules = &plain("");
    let mut panes = PANE_KINDS.iter();
    let pane = panes.find(|rules| rules.kind == kind);
    pane.or_else(|| rules_of_tile_kind(kind)).unwrap_or(UNKNOWN)
}

fn tile_kind_names() -> String {
    let names: Vec<&str> = TILE_KINDS.iter().map(|rules| rules.kind).collect();
    let (last, others) = names.split_last().expect("there are tile kinds");
    format!("{} or {last}", others.join(", "))
}

gojson::from_json! {
    /// The file that an editor tile shows. Its params are the path alone, or this as JSON.
    #[derive(Clone, PartialEq, Eq, Serialize)]
    pub struct NotebookTile {
        #[serde(skip_serializing_if = "String::is_empty")]
        pub host: String,
        pub root: String,
        pub path: String,
    }
}

gojson::to_json!(NotebookTile);

#[methods]
impl Daemon {
    /// The params that a new tile of the kind keeps.
    pub(super) async fn validated_new_tile_params(
        &self,
        profile: &str,
        kind: &str,
        params: &str,
    ) -> Result<String, StoreError> {
        match kind {
            TILE_KIND_MARKDOWN => self.file_tile_params(params),
            TILE_KIND_BROWSER if params.is_empty() => Ok(String::new()),
            TILE_KIND_BROWSER => {
                validate_browser_url(params).map_err(|err| refused(ProfileErrorCode::Invalid, err))
            }
            TILE_KIND_SEED => match self.read_seed(params).await {
                Ok(_) => Ok(params.into()),
                Err(err) => Err(refused(ProfileErrorCode::NotFound, err.to_string())),
            },
            TILE_KIND_NOTEBOOK => self.notebook_tile_params(params),
            TILE_KIND_MACHINES => Ok(String::new()),
            TILE_KIND_ARTIFACT => self.artifact_tile_params(profile, params).await,
            TILE_KIND_MODULE => self.module_tile_params(params),
            TILE_KIND_SURFACE => self.surface_tile_params(profile, params),
            _ => {
                let names = tile_kind_names();
                let reason = format!("tile kind {} is not one of {names}", quote(kind));
                Err(refused(ProfileErrorCode::Invalid, reason))
            }
        }
    }

    /// The params that a tile keeps when a caller asks for others. One that shows a file or a module's screen keeps it.
    pub(super) async fn effective_tile_params(
        &self,
        profile: &str,
        tile: &TileLeaf,
        requested: &str,
    ) -> Result<String, StoreError> {
        if requested.is_empty() || requested == tile.tile_params {
            return Ok(tile.tile_params.clone());
        }
        match tile.tile_kind.as_str() {
            TILE_KIND_MARKDOWN => self.kept_tile_file(tile, requested),
            TILE_KIND_MODULE => self.kept_module_screen(tile, requested),
            kind if kind != TILE_KIND_MACHINES && rules_of_tile_kind(kind).is_some() => {
                self.validated_new_tile_params(profile, kind, requested)
                    .await
            }
            kind => {
                let kind = quote(kind);
                let reason = format!("tile parameters cannot be updated for tile kind {kind}");
                Err(refused(ProfileErrorCode::Invalid, reason))
            }
        }
    }

    pub(super) async fn require_tile_params_in_profile(
        &self,
        profile: &str,
        kind: &str,
        params: &str,
    ) -> Result<(), StoreError> {
        match kind {
            TILE_KIND_SEED => {
                let belongs = self.require_seed_in_profile(params, profile, false).await;
                belongs.map_err(|err| StoreError::new(err.to_string()))
            }
            _ => Ok(()),
        }
    }

    fn file_tile_params(&self, params: &str) -> Result<String, StoreError> {
        let document = self.file_tile_document(params);
        let document = document.map_err(|err| refused(ProfileErrorCode::Invalid, err))?;
        Ok(self.stored_tile_params(&document))
    }

    fn kept_tile_file(&self, tile: &TileLeaf, requested: &str) -> Result<String, StoreError> {
        let shown = self.file_tile_document(&tile.tile_params);
        match (shown, self.file_tile_document(requested)) {
            (Ok(shown), Ok(wanted)) if shown == wanted => Ok(self.stored_tile_params(&shown)),
            _ => {
                let (kind, id, params) = (&tile.tile_kind, &tile.tile_id, &tile.tile_params);
                let reason = format!(
                    "{kind} tile {id} keeps its file {params}; dock a new tile for another file"
                );
                Err(refused(ProfileErrorCode::Invalid, reason))
            }
        }
    }

    fn notebook_tile_params(&self, params: &str) -> Result<String, StoreError> {
        let shown = super::tile_subjects::notebook_file_of(params);
        if shown.host.is_empty() {
            return Ok(params.into());
        }
        if !filepath::is_abs(&shown.root) || shown.path.is_empty() {
            let reason = format!(
                "an editor tile of another machine needs the absolute root and the path of its file, not {params}"
            );
            return Err(refused(ProfileErrorCode::Invalid, reason));
        }
        self.located_notebook_params(shown)
            .map_err(StoreError::from)
    }

    pub(super) fn located_notebook_params(
        &self,
        mut shown: NotebookTile,
    ) -> serde_json::Result<String> {
        shown.host = self.machine_for(&shown.host).outpost().into();
        golang::json(&shown)
    }

    fn kept_module_screen(&self, tile: &TileLeaf, requested: &str) -> Result<String, StoreError> {
        let want = self.module_tile_params(requested)?;
        match self.module_tile_params(&tile.tile_params) {
            Ok(shown) if shown == want => Ok(shown),
            _ => {
                let (id, params) = (&tile.tile_id, &tile.tile_params);
                let reason = format!(
                    "module tile {id} keeps its screen {params}; dock a new tile for another screen"
                );
                Err(refused(ProfileErrorCode::Invalid, reason))
            }
        }
    }
}
