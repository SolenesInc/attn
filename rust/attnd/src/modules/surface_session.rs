//! The surfaces that sessions and scripts open. They live in memory, each in a tile, and travel to the apps as the data of a
//! module whose name no real one can have.

use std::collections::BTreeMap;
use std::sync::Arc;

use attn_asks::ask::link_targets;
use attn_foundation::command::{CODE_NOT_FOUND, Caller, HandlerError, refuse};
use attn_foundation::setting::SURFACES_ENABLED;
use attn_garden::inbox::{Item, NOTICE, SURFACE_ANSWERS};
use attn_garden::layouttree::{self, Node, TILE_KIND_SURFACE, TileLeaf};
use attn_garden::profiles::{self, Code, Desktop, Profile};
use attn_markdown::json::Value;
use attn_modules::modules::Change;
use attn_modules::surface::Surface;
use attn_protocol::go_values::STATE_PENDING_APPROVAL;
use attn_protocol::{LeafMoved, SurfaceActionMessage, SurfaceActionResultEvent};
use attn_rt::gojson::{self, Decoded};
use attn_rt::golang::{self, quote};
use attn_rt::receive::{Beside, From, Recovery, Refusal, Rules, within_profile};
use attn_store::{Ask, StoreError};
use attn_transcript::prompts::render_text;
use parking_lot::Mutex;
use serde::Serialize;
use serde_json::{Map, Value as Json};

use super::module_data::{DataChange, data_changed, raw};
use super::surface_stream::{CallOutcome, SurfaceStream};
use crate::daemon::facts::ASK_CLOSED;
use crate::daemon::websocket::WsClient;
use crate::daemon::{Daemon, Features, Step};

/// A module's name starts with a letter, so none can be this.
const OWNER_MODULE: &str = "_surface";
const ADDRESS_START: &str = "attn://surface/";
const ID_PREFIX: &str = "sf-";

pub const OK: &str = "ok";
pub const REFUSED: &str = "refused";
pub const UNKNOWN: &str = "unknown";

/// The open surfaces by id. An id is never given again.
#[derive(Default)]
pub struct SessionSurfaces(pub Mutex<BTreeMap<String, SessionSurface>>);

#[derive(Default)]
pub struct SessionSurface {
    /// What the script calls it.
    pub name: String,
    pub profile: String,
    pub session: String,
    pub title: String,
    pub host: String,
    pub desktop: String,
    pub tile: String,
    pub tree: Surface,
    pub answers: Option<Map<String, Json>>,
    pub stream: Option<Arc<SurfaceStream>>,
}

#[derive(Clone)]
pub struct SurfaceKey {
    pub profile: String,
    pub id: String,
}

gojson::from_json! {
    pub struct SurfaceTile {
        pub surface: String,
        pub title: String,
        pub host: String,
    }
}

impl SessionSurfaces {
    pub fn is_live(&self, profile: &str, id: &str) -> bool {
        let surfaces = self.0.lock();
        surfaces.get(id).is_some_and(|s| s.profile == profile)
    }

    /// Adds the surface under a new id.
    pub fn add(surfaces: &mut BTreeMap<String, SessionSurface>, mut s: SessionSurface) -> String {
        let id = loop {
            let id = mint_surface_id();
            if !surfaces.contains_key(&id) {
                break id;
            }
        };
        s.tile = surface_tile_id(&id);
        surfaces.insert(id.clone(), s);
        id
    }

    fn keys(&self, matching: impl Fn(&str, &SessionSurface) -> bool) -> Vec<SurfaceKey> {
        let surfaces = self.0.lock();
        let matching = surfaces.iter().filter(|(id, s)| matching(id, s));
        matching
            .map(|(id, s)| SurfaceKey {
                profile: s.profile.clone(),
                id: id.clone(),
            })
            .collect()
    }

    /// The surface tiles that show no open surface of the profile.
    fn orphans(&self, profile: &str, tree: &Node) -> Vec<String> {
        let leaves = layouttree::tile_leaves(tree).into_iter();
        leaves
            .filter(|leaf| {
                leaf.tile_kind == TILE_KIND_SURFACE
                    && !parse_surface_tile_params(&leaf.tile_params)
                        .is_ok_and(|tile| self.is_live(profile, &tile.surface))
            })
            .map(|leaf| leaf.tile_id)
            .collect()
    }
}

pub fn or<'a>(first: &'a str, second: &'a str) -> &'a str {
    if first.is_empty() { second } else { first }
}

pub fn surface_address(id: &str) -> String {
    format!("{ADDRESS_START}{id}")
}

pub fn surface_tile_id(id: &str) -> String {
    format!("tile-surface-{id}")
}

fn mint_surface_id() -> String {
    const ALPHABET: &[u8] = b"0123456789abcdefghijklmnopqrstuvwxyz";
    let mut drawn = [0_u8; 6];
    getrandom::fill(&mut drawn).expect("the system has random bytes");
    let letters = drawn.map(|byte| char::from(ALPHABET[usize::from(byte) % ALPHABET.len()]));
    ID_PREFIX.chars().chain(letters).collect()
}

pub fn encode_surface_tile_params(id: &str, title: &str, host: &str) -> String {
    #[derive(Serialize)]
    struct Kept<'a> {
        surface: &'a str,
        #[serde(skip_serializing_if = "str::is_empty")]
        title: &'a str,
        #[serde(skip_serializing_if = "str::is_empty")]
        host: &'a str,
    }
    let kept = Kept {
        surface: id,
        title,
        host,
    };
    golang::json(&kept).unwrap_or_default()
}

pub fn parse_surface_tile_params(raw: &str) -> Result<SurfaceTile, String> {
    let tile: SurfaceTile = gojson::parse_in_any_case(raw.as_bytes())
        .map_err(|_| format!("surface tile_params {raw} are not {{\"surface\", \"title\"?}}"))?;
    if !is_surface_id(&tile.surface) {
        let named = quote(&tile.surface);
        return Err(format!(
            "surface tile_params name {named}, expected an id such as sf-7k3f9m"
        ));
    }
    Ok(tile)
}

pub fn is_surface_id(id: &str) -> bool {
    let rest = id.strip_prefix(ID_PREFIX).unwrap_or_default();
    let mut letters = rest.bytes();
    !rest.is_empty() && letters.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
}

pub fn title_change(id: &str, title: &str) -> Change {
    text_change(id, "title", title)
}

pub fn surface_meta_changes(id: &str, title: &str, host: &str) -> [Change; 2] {
    [title_change(id, title), text_change(id, "host", host)]
}

fn text_change(id: &str, name: &str, value: &str) -> Change {
    let path = vec![id.into(), name.into()];
    match value.is_empty() {
        true => Change::remove(path),
        false => Change::put(path, Value::String(value.into())),
    }
}

fn wire(change: Change) -> DataChange {
    DataChange {
        value: change.value.as_ref().and_then(raw),
        path: change.path,
    }
}

fn ask_links_surface(asked: &Ask, id: &str) -> bool {
    let address = surface_address(id);
    let amended = asked.amendments.iter().map(|amendment| &amendment.markdown);
    let mut written = [&asked.subject, &asked.markdown].into_iter().chain(amended);
    written.any(|markdown| {
        markdown.contains(&address)
            && link_targets(markdown)
                .iter()
                .any(|target| target.split('#').next() == Some(&address))
    })
}

fn go_json(value: &Json) -> String {
    golang::json(&Decoded(value)).unwrap_or_default()
}

fn format_surface_answers(recorded: &Map<String, Json>) -> String {
    let filled = |value: Option<&Json>| {
        let object = value.and_then(Json::as_object);
        object.filter(|object| !object.is_empty()).cloned()
    };
    let mut lines = Vec::new();
    for (item, entry) in filled(recorded.get("items")).unwrap_or_default() {
        let verdict = entry.get("verdict").and_then(Json::as_str);
        let verdict = verdict.unwrap_or_default();
        lines.push(match filled(entry.get("values")) {
            Some(values) => format!("- {item} ({verdict}): {}", go_json(&Json::Object(values))),
            None => format!("- {item}: {verdict}"),
        });
    }
    if lines.is_empty() {
        for (key, value) in filled(recorded.get("values")).unwrap_or_default() {
            lines.push(format!("- {key} = {}", go_json(&value)));
        }
    }
    match lines.is_empty() {
        true => go_json(&Json::Object(recorded.clone())),
        false => lines.join("\n"),
    }
}

/// What the person did in a surface.
pub struct SurfaceAction {
    pub profile: String,
    pub surface: String,
    pub node: String,
    pub action: String,
    pub run_id: String,
    pub args: Map<String, Json>,
    /// The agent whose press led to it, or none when the person did it.
    pub agent: Option<String>,
}

impl Daemon {
    /// The params that the tile of a surface keeps.
    pub fn surface_tile_params(&self, profile: &str, params: &str) -> Result<String, StoreError> {
        self.needs_on("surface", &SURFACES_ENABLED)?;
        let tile = parse_surface_tile_params(params)
            .map_err(|reason| profiles::Error::new(Code::Invalid, reason))?;
        let id = &tile.surface;
        let surfaces = self.modules.surfaces.0.lock();
        let Some(s) = surfaces.get(id).filter(|s| s.profile == profile) else {
            let reason = format!("no surface {id} in this profile");
            return Err(profiles::Error::new(Code::NotFound, reason).into());
        };
        let (title, host) = (or(&tile.title, &s.title), or(&tile.host, &s.host));
        Ok(encode_surface_tile_params(id, title, host))
    }

    pub(super) async fn surfaces_profile(&self, caller: &Caller) -> Result<Profile, HandlerError> {
        if !self.on(&SURFACES_ENABLED) {
            return Err(SURFACES_ENABLED.refusal().into());
        }
        let profile = self.resolve_garden_profile(&caller.session, &caller.profile, "");
        Ok(profile.await?)
    }

    /// Reads or changes an open surface of the profile in one step.
    pub(super) fn with_surface<T>(
        &self,
        key: &SurfaceKey,
        work: impl FnOnce(&mut SessionSurface) -> T,
    ) -> Result<T, HandlerError> {
        let mut surfaces = self.modules.surfaces.0.lock();
        let held = surfaces.get_mut(&key.id);
        match held.filter(|s| s.profile == key.profile) {
            Some(s) => Ok(work(s)),
            None => {
                let reason = format!("no surface {} in this profile", key.id);
                Err(refuse(CODE_NOT_FOUND, reason).into())
            }
        }
    }

    /// The title and the nodes of an open surface.
    pub fn shown_surface(
        &self,
        profile: &str,
        id: &str,
    ) -> Result<(String, attn_markdown::json::Map), HandlerError> {
        let key = SurfaceKey {
            profile: profile.into(),
            id: id.into(),
        };
        self.with_surface(&key, |s| (s.title.clone(), s.tree.snapshot()))
    }

    /// The machine that an open surface was drawn on, and the paths that it shows a file of.
    pub fn surface_files(
        &self,
        profile: &str,
        id: &str,
    ) -> Result<(String, Vec<String>), HandlerError> {
        let key = SurfaceKey {
            profile: profile.into(),
            id: id.into(),
        };
        self.with_surface(&key, |s| {
            let files = s.tree.files().into_iter().map(Into::into).collect();
            (s.host.clone(), files)
        })
    }

    pub(super) fn broadcast_surface_changes(&self, key: &SurfaceKey, changes: Vec<Change>) {
        if changes.is_empty() {
            return;
        }
        let changes = changes.into_iter().map(wire).collect();
        let event = data_changed(&key.profile, OWNER_MODULE, changes);
        self.to_profile_clients(&key.profile, &event);
        self.phone_surface_changed(&key.id);
    }

    pub(super) fn send_session_surfaces(&self, client: &Arc<WsClient>) {
        let profile = client.selected_profile();
        if profile.is_empty() || !self.on(&SURFACES_ENABLED) {
            return;
        }
        let mut changes = Vec::new();
        for (id, s) in self.modules.surfaces.0.lock().iter() {
            if s.profile != profile {
                continue;
            }
            let nodes = vec![id.clone(), "nodes".into()];
            changes.push(Change::put(nodes, Value::Object(s.tree.snapshot())));
            let meta = surface_meta_changes(id, &s.title, &s.host).into_iter();
            changes.extend(meta.filter(|change| change.value.is_some()));
        }
        if !changes.is_empty() {
            let changes = changes.into_iter().map(wire).collect();
            self.send_to_client(client, &data_changed(&profile, OWNER_MODULE, changes));
        }
    }

    pub(super) async fn surfaces_setting_changed(&self, is_on: bool) {
        if is_on {
            for client in self.hub.clients() {
                self.send_session_surfaces(&client);
            }
            return;
        }
        self.close_surfaces(|_, _| true).await;
    }

    async fn close_surfaces(&self, matching: impl Fn(&str, &SessionSurface) -> bool) {
        for key in self.modules.surfaces.keys(matching) {
            self.close_session_surface(&key).await;
        }
    }

    pub(super) async fn close_session_surface(&self, key: &SurfaceKey) {
        let closed = self.modules.surfaces.0.lock().remove(&key.id);
        let Some(closed) = closed else {
            return;
        };
        if let Some(stream) = &closed.stream {
            stream.notify_closed(or(&closed.name, &key.id));
        }
        self.broadcast_surface_changes(key, vec![Change::remove(vec![key.id.clone()])]);
        self.sweep_orphan_surface_tiles(&key.profile).await;
    }

    async fn sweep_every_orphan_surface_tile(&self) {
        for profile in self.store.list_profiles(false).await.unwrap_or_default() {
            self.sweep_orphan_surface_tiles(&profile.id).await;
        }
    }

    async fn sweep_orphan_surface_tiles(&self, profile: &str) {
        let Ok((_, desktops)) = self.store.profile_arrangement(profile).await else {
            return;
        };
        let mut changed = false;
        for desktop in desktops {
            if self
                .modules
                .surfaces
                .orphans(profile, &desktop.tree)
                .is_empty()
            {
                continue;
            }
            let (surfaces, of) = (self.modules.surfaces.clone(), profile.to_owned());
            let edited =
                self.store
                    .edit_desktop_arrangement(&desktop.id, move |mut now: Desktop| {
                        for tile in surfaces.orphans(&of, &now.tree) {
                            now.tree = layouttree::remove(&now.tree, &tile).unwrap_or(now.tree);
                        }
                        Ok::<_, StoreError>(now)
                    });
            changed |= edited.await.is_ok_and(|now| now.tree != desktop.tree);
        }
        if changed {
            self.publish_arrangement_changed(profile).await;
        }
    }

    /// Closes the surface that the tile showed, unless an ask shows it. `shown` is the tile when it was a surface's.
    pub async fn surface_tile_closed(
        &self,
        desktop: &Desktop,
        tile: &str,
        shown: Option<TileLeaf>,
    ) {
        let shown = shown.and_then(|leaf| parse_surface_tile_params(&leaf.tile_params).ok());
        let shown = shown.map(|tile| tile.surface);
        let surfaces = &self.modules.surfaces;
        let named = surfaces
            .keys(|id, s| Some(id) == shown.as_deref() && s.profile == desktop.profile_id)
            .pop();
        let closed = named.or_else(|| {
            let of_tile = surfaces
                .keys(|_, s| s.tile == tile && (s.desktop.is_empty() || s.desktop == desktop.id));
            of_tile.into_iter().next()
        });
        if let Some(key) = closed {
            self.close_surface_unless_asked(&key).await;
        }
    }

    async fn close_surface_unless_asked(&self, key: &SurfaceKey) {
        self.place_surface_tile(key, "", "");
        if !self.open_ask_links_surface(key).await {
            return self.close_session_surface(key).await;
        }
        match self.surface_tiles(&key.profile, &key.id).await {
            Ok(tiles) => {
                if let Some(tile) = tiles.first() {
                    self.place_surface_tile(key, &tile.desktop_id, &tile.tile_id);
                }
            }
            Err(err) => self.logf(&format!(
                "surface {}: finding its other tiles: {err}",
                key.id
            )),
        }
    }

    pub(super) fn place_surface_tile(&self, key: &SurfaceKey, desktop: &str, tile: &str) {
        if let Some(s) = self.modules.surfaces.0.lock().get_mut(&key.id) {
            (s.desktop, s.tile) = (desktop.into(), tile.into());
        }
    }

    async fn open_ask_links_surface(&self, key: &SurfaceKey) -> bool {
        let asks = match self.store.open_asks().await {
            Ok(asks) => asks,
            Err(err) => {
                self.logf(&format!(
                    "surface {}: reading the open asks that may link it: {err}",
                    key.id
                ));
                return true;
            }
        };
        for asked in asks
            .iter()
            .filter(|asked| ask_links_surface(asked, &key.id))
        {
            let owner = self.store.session_profile_id(&asked.session_id).await;
            if owner.is_ok_and(|owner| owner == key.profile) {
                return true;
            }
        }
        false
    }

    async fn close_surfaces_no_ask_links(&self) {
        for key in self.modules.surfaces.keys(|_, s| s.tile.is_empty()) {
            let tiles = self.surface_tiles(&key.profile, &key.id).await;
            if tiles.is_ok_and(|tiles| tiles.is_empty()) && !self.open_ask_links_surface(&key).await
            {
                self.close_session_surface(&key).await;
            }
        }
    }

    /// The open surfaces go with their tiles.
    pub fn surface_tiles_moved(&self, moved: &[LeafMoved]) {
        let mut surfaces = self.modules.surfaces.0.lock();
        for moved in moved {
            for s in surfaces.values_mut() {
                if s.tile == moved.from_leaf_id
                    && (s.desktop.is_empty() || s.desktop == moved.from_desktop_id)
                {
                    s.desktop.clone_from(&moved.to_desktop_id);
                    s.tile.clone_from(&moved.to_leaf_id);
                }
            }
        }
    }

    /// Closes the surfaces that the desktop showed, unless an ask shows them.
    pub async fn close_desktop_surfaces(&self, desktop: &Desktop) {
        if desktop.id.is_empty() {
            return;
        }
        let leaves = layouttree::tile_leaves(&desktop.tree).into_iter();
        let shown: Vec<String> = leaves
            .filter(|leaf| leaf.tile_kind == TILE_KIND_SURFACE)
            .filter_map(|leaf| parse_surface_tile_params(&leaf.tile_params).ok())
            .map(|tile| tile.surface)
            .collect();
        let owned = self.modules.surfaces.keys(|id, s| {
            s.desktop == desktop.id
                || (s.profile == desktop.profile_id && shown.iter().any(|shown| shown == id))
        });
        for key in owned {
            self.close_surface_unless_asked(&key).await;
        }
    }

    pub async fn close_profile_surfaces(&self, profile: &str) {
        self.close_surfaces(|_, s| s.profile == profile).await;
    }

    pub async fn close_session_surfaces(&self, session: &str) {
        if !session.is_empty() {
            self.close_surfaces(|_, s| s.session == session).await;
        }
    }

    async fn handle_surface_action(self: Arc<Self>, from: From<Daemon>, msg: SurfaceActionMessage) {
        let agent = match msg.tile_request_id.as_deref() {
            Some(press) => Some(
                self.presser_name(&from.client, &msg.profile_id, press)
                    .await,
            ),
            None => None,
        };
        let args = msg.args.unwrap_or_default().into_iter();
        let ran = self.run_surface_action(SurfaceAction {
            profile: msg.profile_id,
            surface: msg.surface,
            node: msg.node_id,
            action: msg.action,
            run_id: msg.run_id,
            args: args.collect(),
            agent,
        });
        let mut event = action_result(msg.request_id);
        match ran.await {
            Ok(ran) => {
                event.success = true;
                event.outcome = Some(ran.outcome.into());
                event.reason = Some(ran.reason).filter(|reason| !reason.is_empty());
            }
            Err(err) => event.error = Some(err.to_string()),
        }
        self.send_to_client(&from.client, &event);
    }

    async fn presser_name(&self, app: &WsClient, profile: &str, press: &str) -> String {
        const UNNAMED: &str = "An agent";
        let presser = self.caller_in_app(app, profile, Some(press)).await;
        let session = presser.map(|presser| presser.session).unwrap_or_default();
        match &self.launch_requester(&session, "").await[..] {
            "" => UNNAMED.into(),
            name => format!("Agent {name}"),
        }
    }

    pub async fn run_surface_action(
        self: &Arc<Self>,
        a: SurfaceAction,
    ) -> Result<CallOutcome, HandlerError> {
        if !self.on(&SURFACES_ENABLED) {
            return Err(SURFACES_ENABLED.refusal().into());
        }
        let key = SurfaceKey {
            profile: a.profile.clone(),
            id: a.surface.clone(),
        };
        let listening = |s: &mut SessionSurface| (s.stream.clone(), or(&s.name, &key.id).into());
        let (stream, name): (_, String) = self.with_surface(&key, listening)?;
        if let Some(stream) = stream {
            let mut args = a.args;
            args.insert("surface".into(), name.into());
            args.entry("id").or_insert(a.node.into());
            return Ok(stream
                .call(
                    &self.life,
                    &a.run_id,
                    &a.action,
                    &Json::Object(args),
                    a.agent.as_deref(),
                )
                .await);
        }
        Ok(match self.deliver_surface_answers(&key, a).await {
            Ok(()) => CallOutcome::new(OK, ""),
            Err(reason) => CallOutcome::new(REFUSED, reason),
        })
    }

    async fn deliver_surface_answers(
        self: &Arc<Self>,
        key: &SurfaceKey,
        a: SurfaceAction,
    ) -> Result<(), String> {
        let id = &key.id;
        let mut recorded = a.args;
        recorded.retain(|name, _| name != "surface" && name != "id");
        if recorded.is_empty() {
            recorded.insert("action".into(), a.action.into());
            recorded.insert("node_id".into(), a.node.into());
        }
        let recorded = golang::json(&Decoded(&Json::Object(recorded)));
        let recorded: Map<String, Json> = recorded
            .and_then(|text| serde_json::from_str(&text))
            .map_err(|err| err.to_string())?;
        let owner = |s: &mut SessionSurface| (s.session.clone(), or(&s.title, id).to_owned());
        let owner = self.with_surface(key, owner);
        let (session, title) = owner.map_err(|err| err.to_string())?;
        if session.is_empty() {
            return Err(format!(
                "no script or session is listening for answers from surface {id}"
            ));
        }
        let to = self.work_mail_of(&session).await.ok_or_else(|| {
            format!("session {session} is not reachable to receive answers from surface {id}")
        })?;
        let summary = format_surface_answers(&recorded);
        let by_agent = a.agent.is_some();
        let (kind, event) = match by_agent {
            true => (NOTICE, "answers-sent-by-agent"),
            false => (SURFACE_ANSWERS, "answers-sent"),
        };
        let agent = a.agent.unwrap_or_default();
        let title_quoted = quote(&title);
        let mut values = vec![
            ("title", &*title_quoted),
            ("surface", &id[..]),
            ("summary", &summary),
        ];
        if by_agent {
            values.push(("agent", &agent));
        }
        let sent = self.send_to_inbox(Item {
            to: to.clone(),
            kind: kind.into(),
            source: title,
            text: render_text("surface", event, &values),
            id: String::new(),
            hint: String::new(),
            key: String::new(),
            notice: None,
        });
        sent.await.map_err(|err| {
            self.logf(&format!("surface {id}: sending answers to inbox: {err}"));
            format!("could not deliver answers to session {session}: {err}")
        })?;
        if by_agent {
            return Ok(());
        }
        let _ = self.with_surface(key, |s| s.answers = Some(recorded));
        if let Some(holder) = self.inbox_holder(&to).await
            && holder.state != STATE_PENDING_APPROVAL
        {
            self.hand_back_turn(&holder.id).await;
        }
        Ok(())
    }

    fn refuse_surface_action(
        &self,
        client: &Arc<WsClient>,
        msg: &SurfaceActionMessage,
        refusal: &Refusal,
    ) {
        let mut event = action_result(msg.request_id.clone());
        event.error = Some(refusal.reason().into());
        self.send_to_client(client, &event);
    }
}

fn action_result(request_id: Option<String>) -> SurfaceActionResultEvent {
    SurfaceActionResultEvent {
        request_id,
        ..SurfaceActionResultEvent::default()
    }
}

pub fn register(f: &mut Features) {
    f.commands.app(
        Daemon::handle_surface_action,
        Beside,
        within_profile(|d: &Daemon, profile, m: &SurfaceActionMessage| {
            Box::pin(d.require_client_profile(profile, &m.profile_id))
        }),
        Recovery::Served,
        Rules {
            refuses: Some(Daemon::refuse_surface_action),
            ..Rules::default()
        },
    );
    f.reactions.on([ASK_CLOSED], |d, _| async move {
        let closing = d.clone();
        d.life.go("closeSurfacesNoAskLinks", async move {
            closing.close_surfaces_no_ask_links().await;
        });
    });
    f.step(Step::SweepOrphanSurfaceTiles, |d, _| async move {
        d.sweep_every_orphan_surface_tile().await;
        Ok(())
    });
}
