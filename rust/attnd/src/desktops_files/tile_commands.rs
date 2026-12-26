//! The `tile` commands, with which an agent sees and uses what is on a desktop.

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use attn_foundation::command::{
    self, CODE_APP_UNAVAILABLE, CODE_BAD_VALUE, CODE_NO_METHOD, CODE_NOT_FOUND, CODE_REFUSED,
    CODE_RUN_REFUSED, CODE_RUN_UNKNOWN, Caller, HandlerError, Refusal, Then, TileCallArgs,
    TileCloseArgs, TileLsArgs, TilePressArgs, TileShotArgs, TileShowArgs, refuse, usage,
};
use attn_foundation::setting::TILE_CALLS_ENABLED;
use attn_garden::layouttree::{TILE_KIND_MODULE, tile_leaves};
use attn_garden::profiles::{PANE_KIND_CHAT, Pane, Profile, desktop_label};
use attn_modules::modules::{self, Screen, Source};
use attn_network::json::Raw;
use attn_protocol::{
    BrowserControlRequestMessage, ModuleRunTile, TileCloseResult, TileListResult, TileListing,
    TileMethod, TilePressResult, TileRequestMessage, TileShotResult, TileShowResult,
};
use attn_rt::CancelCtx;
use attn_store::StoreError;
use serde_json::{Map, Value, json};

use super::browser;
use super::caller_paths::caller_destination;
use super::tile_kinds::{
    MethodFamily, TILE_KIND_CHAT, TILE_KIND_TERMINAL, TileKindRules, rules_of_placed_kind,
};
use super::tile_requests::{presser_in, tile_press_request};
use crate::agents::{AgentTool, check_arguments, refuse_unless_it_reads, tool_catalog};
use crate::daemon::{Daemon, Features};
use crate::modules::{ModuleCall, module_tile_of};

const CODE_AMBIGUOUS_TILE: &str = "ambiguous_tile";

pub fn register(f: &mut Features) {
    f.catalog("tile ls", Daemon::run_tile_ls);
    f.catalog("tile show", Daemon::run_tile_show);
    f.catalog("tile call", Daemon::run_tile_call);
    f.catalog("tile shot", Daemon::run_tile_shot);
    f.catalog("tile press", Daemon::run_tile_press);
    f.catalog("tile close", Daemon::run_tile_close);
}

/// A tile with the desktop that it is on. One that shows a session has a pane and no params.
#[derive(Clone, Default)]
pub struct PlacedTile {
    pub profile_id: String,
    pub desktop_id: String,
    pub tile_id: String,
    /// What a person calls the desktop.
    pub desktop: String,
    /// Its id, or its full name when another desktop has a tile with that id.
    pub name: String,
    pub kind: String,
    pub params: String,
    pub pane: Pane,
    pub active: bool,
}

impl PlacedTile {
    pub fn full_name(&self) -> String {
        format!("{}/{}", self.desktop_id, self.tile_id)
    }

    fn rules(&self) -> &'static TileKindRules {
        rules_of_placed_kind(&self.kind)
    }

    pub fn is_module(&self) -> bool {
        self.kind == TILE_KIND_MODULE
    }

    /// The method as attn names it, when a caller wrote the words of its command.
    fn method_name(&self, method: &str) -> String {
        match self.is_module() {
            true => method.into(),
            false => method.replace([' ', '-'], "_"),
        }
    }
}

fn refuse_with_fix(fix: &str, code: &str, reason: String) -> HandlerError {
    Refusal {
        fix: fix.into(),
        ..refuse(code, reason)
    }
    .into()
}

pub fn names_or_none<'a>(names: impl Iterator<Item = &'a str>) -> String {
    let names: Vec<&str> = names.collect();
    match names.is_empty() {
        true => "none".into(),
        false => names.join(", "),
    }
}

fn no_method(tile: &PlacedTile, method: &str, methods: &[TileMethod]) -> HandlerError {
    let names = names_or_none(methods.iter().map(|method| method.name.as_str()));
    let (name, kind) = (&tile.name, &tile.kind);
    let reason = format!("{name} is a {kind} tile with no method {method}; its methods: {names}");
    refuse(CODE_NO_METHOD, reason).into()
}

fn argument_object(raw: Option<&str>) -> Result<Map<String, Value>, Refusal> {
    let Some(raw) = raw.filter(|raw| !raw.is_empty()) else {
        return Ok(Map::new());
    };
    match serde_json::from_str(raw) {
        Ok(Value::Object(args)) => Ok(args),
        _ => {
            let reason = format!("the arguments are not one JSON object: {raw}");
            Err(refuse(CODE_BAD_VALUE, reason))
        }
    }
}

/// How a module declares the type, as JSON.
pub fn declared_type(declared: &modules::Type) -> Value {
    let mut text = String::new();
    declared.declared().write(&mut text);
    serde_json::from_str(&text).unwrap_or_default()
}

fn module_method(declared: &modules::Command) -> TileMethod {
    let args = match declared.args.as_ref().map(declared_type) {
        Some(Value::Object(args)) if !args.is_empty() => Some(args.into_iter().collect()),
        _ => None,
    };
    TileMethod {
        name: declared.name.clone(),
        effect: declared.effect.text().into(),
        args,
        result: declared.result.as_ref().map(declared_type),
        ..TileMethod::default()
    }
}

/// A command as a method of the tiles that show what it acts on.
struct BuiltInMethod {
    tool: AgentTool,
    /// The arguments that the tile fills in, or takes the place of.
    filled: Vec<String>,
}

impl BuiltInMethod {
    fn new(tool: AgentTool, from: MethodFamily) -> BuiltInMethod {
        let command = tool_catalog().command(&tool.def.command);
        let args = command.map_or(&[][..], |command| &command.args);
        let filled = args.iter().find(|arg| arg.name == from.filled_arg);
        let filled = filled.map_or_else(Vec::new, |filled| {
            let instead = args.iter().filter(|arg| {
                arg.name != filled.name && !arg.one_of.is_empty() && arg.one_of == filled.one_of
            });
            let instead = instead.map(|arg| arg.name.clone());
            std::iter::once(filled.name.clone())
                .chain(instead)
                .collect()
        });
        BuiltInMethod { tool, filled }
    }

    fn name(&self) -> &str {
        let name = &self.tool.def.name;
        name.split_once('_').map_or(name, |(_, name)| name)
    }

    fn method(&self) -> TileMethod {
        let def = &self.tool.def;
        let is_filled = |arg: &str| {
            let arg = arg.strip_suffix('?').unwrap_or(arg);
            self.filled.iter().any(|filled| filled == arg)
        };
        let args = def.args.iter().filter(|(arg, _)| !is_filled(arg));
        let args: BTreeMap<String, Value> = args
            .map(|(arg, kind)| (arg.clone(), kind.clone()))
            .collect();
        TileMethod {
            name: self.name().into(),
            effect: self.tool.effect.as_str().into(),
            summary: Some(def.title.clone()),
            command: Some(def.command.clone()),
            args: (!args.is_empty()).then_some(args),
            result: def.result.clone(),
        }
    }
}

impl Daemon {
    pub(super) async fn tiles_profile(&self, caller: &Caller) -> Result<Profile, HandlerError> {
        if !self.on(&TILE_CALLS_ENABLED) {
            return Err(TILE_CALLS_ENABLED.refusal().into());
        }
        let resolved = self.resolve_garden_profile(&caller.session, &caller.profile, "");
        Ok(resolved.await?)
    }

    pub async fn placed_tiles(&self, profile: &str) -> Result<Vec<PlacedTile>, StoreError> {
        let (_, desktops) = self.store.for_profile(profile).arrangement().await?;
        let mut tiles = Vec::new();
        for desktop in &desktops {
            let label = desktop_label(desktop, &desktops);
            let place = |id: &str| PlacedTile {
                profile_id: profile.into(),
                desktop_id: desktop.id.clone(),
                tile_id: id.into(),
                desktop: label.clone(),
                name: id.into(),
                active: desktop.active_pane_id == id,
                ..PlacedTile::default()
            };
            tiles.extend(desktop.panes.iter().map(|pane| PlacedTile {
                kind: match pane.kind == PANE_KIND_CHAT {
                    true => TILE_KIND_CHAT.into(),
                    false => TILE_KIND_TERMINAL.into(),
                },
                pane: pane.clone(),
                ..place(&pane.pane_id)
            }));
            let leaves = tile_leaves(&desktop.tree).into_iter();
            tiles.extend(leaves.map(|leaf| PlacedTile {
                kind: leaf.tile_kind,
                params: leaf.tile_params,
                ..place(&leaf.tile_id)
            }));
        }
        let mut holders: HashMap<String, usize> = HashMap::new();
        for tile in &tiles {
            *holders.entry(tile.tile_id.clone()).or_default() += 1;
        }
        for tile in tiles.iter_mut().filter(|tile| holders[&tile.tile_id] > 1) {
            tile.name = tile.full_name();
        }
        Ok(tiles)
    }

    pub(super) async fn named_tile(
        &self,
        profile: &str,
        name: &str,
    ) -> Result<PlacedTile, HandlerError> {
        let mut tiles = self.placed_tiles(profile).await?;
        if let Some(at) = tiles.iter().position(|tile| tile.full_name() == name) {
            return Ok(tiles.swap_remove(at));
        }
        tiles.retain(|tile| tile.tile_id == name);
        if tiles.len() > 1 {
            let choices = tiles
                .iter()
                .map(|tile| format!("{} (on {})", tile.name, tile.desktop));
            let choices = choices.collect::<Vec<_>>().join(", ");
            let reason = format!("{} tiles have the id {name}: {choices}", tiles.len());
            let fix = "Pass one of these names.";
            return Err(refuse_with_fix(fix, CODE_AMBIGUOUS_TILE, reason));
        }
        tiles.pop().ok_or_else(|| {
            let fix = "Name a tile that {attn tile ls} lists.";
            let reason = format!("no tile {name} in this profile");
            refuse_with_fix(fix, CODE_NOT_FOUND, reason)
        })
    }

    pub(super) async fn callers_tile(
        &self,
        caller: &Caller,
        name: &str,
    ) -> Result<PlacedTile, HandlerError> {
        let profile = self.tiles_profile(caller).await?;
        self.named_tile(&profile.id, name).await
    }

    async fn tile_listing(&self, tile: &PlacedTile) -> TileListing {
        TileListing {
            tile: tile.name.clone(),
            kind: tile.kind.clone(),
            title: self.tile_title(tile).await,
            desktop: tile.desktop.clone(),
            desktop_id: tile.desktop_id.clone(),
            active: tile.active.then_some(true),
        }
    }

    async fn run_tile_ls(
        self: Arc<Self>,
        _: CancelCtx,
        caller: Caller,
        _: TileLsArgs,
    ) -> Result<Then, HandlerError> {
        let profile = self.tiles_profile(&caller).await?;
        let mut tiles = Vec::new();
        for tile in self.placed_tiles(&profile.id).await? {
            tiles.push(self.tile_listing(&tile).await);
        }
        Then::answer(&TileListResult { tiles })
    }

    async fn run_tile_show(
        self: Arc<Self>,
        _: CancelCtx,
        caller: Caller,
        args: TileShowArgs,
    ) -> Result<Then, HandlerError> {
        let tile = self.callers_tile(&caller, &args.tile).await?;
        let (opens, mut methods) = self.tile_methods(&caller, &tile).await?;
        let mut events = self.tile_events(&caller, &tile).await?;
        if args.method.is_empty() {
            for method in &mut methods {
                (method.args, method.result) = (None, None);
            }
        } else {
            let called = tile.method_name(&args.method);
            let Some(at) = methods.iter().position(|method| method.name == called) else {
                return Err(no_method(&tile, &args.method, &methods));
            };
            methods = vec![methods.swap_remove(at)];
            events.clear();
        }
        Then::answer(&TileShowResult {
            tile: self.tile_listing(&tile).await,
            opens: (!opens.is_empty()).then_some(opens),
            methods,
            events: (!events.is_empty()).then_some(events),
        })
    }

    /// The file types that the tile opens, and its methods.
    async fn tile_methods(
        self: &Arc<Self>,
        caller: &Caller,
        tile: &PlacedTile,
    ) -> Result<(Vec<String>, Vec<TileMethod>), HandlerError> {
        if !tile.is_module() {
            let rules = tile.rules();
            let methods = self.built_in_methods(rules.methods);
            let methods = methods.iter().map(BuiltInMethod::method).collect();
            return Ok((rules.file_types(), methods));
        }
        let (source, screen) = self.tile_module(caller, tile).await?;
        let by = match caller.session.is_empty() {
            true => modules::Caller::Person,
            false => modules::Caller::Agent,
        };
        let commands = source.manifest.commands.iter();
        let runs = commands
            .filter(|declared| !declared.program.is_empty() && declared.allow.contains(&by));
        Ok((screen.opens, runs.map(module_method).collect()))
    }

    /// The module of the tile, as the profile runs it, and the screen that the tile shows.
    pub(super) async fn tile_module(
        self: &Arc<Self>,
        caller: &Caller,
        tile: &PlacedTile,
    ) -> Result<(Source, Screen), HandlerError> {
        let shown = module_tile_of(&tile.params).ok_or_else(|| {
            let params = &tile.params;
            format!("module tile_params {params} are not {{\"module\", \"screen\"}}")
        })?;
        self.named_module(caller, &shown.module).await?;
        let source = self.running_module(&tile.profile_id, &shown.module).await?;
        let mut screens = source.manifest.screens.iter();
        let screen = screens.find(|screen| screen.name == shown.screen).cloned();
        let screen = screen.ok_or_else(|| {
            let screens = source.manifest.screens.iter();
            let names = names_or_none(screens.map(|screen| screen.name.as_str()));
            let (module, screen) = (&shown.module, &shown.screen);
            let reason = format!("module {module} has no screen {screen}; its screens: {names}");
            refuse(CODE_NOT_FOUND, reason)
        })?;
        Ok((source, screen))
    }

    fn built_in_methods(&self, from: MethodFamily) -> Vec<BuiltInMethod> {
        let offered = self.offered_tools();
        let tools = offered.names.iter().map(|name| &offered.tools[name]);
        let methods = tools.filter(|tool| {
            let family = tool.def.command.split_once(' ').map(|(family, _)| family);
            let (filled, args) = (from.filled_arg, &tool.def.args);
            let takes_tile = filled.is_empty()
                || args.contains_key(filled)
                || args.contains_key(&format!("{filled}?"));
            family == Some(from.family)
                && takes_tile
                && command::runs_here(&tool.def.command) == Some(false)
        });
        methods
            .map(|tool| BuiltInMethod::new(tool.clone(), from))
            .collect()
    }

    async fn run_tile_call(
        self: Arc<Self>,
        ctx: CancelCtx,
        caller: Caller,
        args: TileCallArgs,
    ) -> Result<Then, HandlerError> {
        let tile = self.callers_tile(&caller, &args.tile).await?;
        let given = argument_object(args.args.as_ref().map(|args| args.get()))?;
        match tile.is_module() {
            true => {
                self.call_module_method(ctx, caller, tile, args, given)
                    .await
            }
            false => {
                self.call_built_in_method(ctx, caller, tile, args, given)
                    .await
            }
        }
    }

    async fn call_module_method(
        self: &Arc<Self>,
        ctx: CancelCtx,
        caller: Caller,
        tile: PlacedTile,
        asked: TileCallArgs,
        args: Map<String, Value>,
    ) -> Result<Then, HandlerError> {
        let (source, _) = self.tile_module(&caller, &tile).await?;
        let method = &asked.method;
        let declared = source.manifest.command_named(method);
        if !declared.is_some_and(|declared| !declared.program.is_empty()) {
            let (_, methods) = self.tile_methods(&caller, &tile).await?;
            return Err(no_method(&tile, method, &methods));
        }
        let call = ModuleCall {
            module: source.manifest.name.clone(),
            command: method.clone(),
            run_id: asked.run,
            args: Value::Object(args).into(),
            tile: Some(ModuleRunTile {
                desktop_id: tile.desktop_id.clone(),
                tile_id: tile.tile_id.clone(),
                subject: None,
            }),
            unprompted: false,
        };
        let running = self.run_module_command(&ctx, &caller, &tile.profile_id, call);
        let run = running.await?;
        let (module, id) = (&run.module, &run.run_id);
        let reason = run.reason.as_deref().unwrap_or_default();
        match run.outcome.as_str() {
            "ok" => match run.result {
                Some(result) => Ok(Then::as_written(result)),
                None => Then::answer(&json!({})),
            },
            "refused" => {
                let refused = format!("{module} refused {method}: {reason} (run {id})");
                Err(refuse(CODE_RUN_REFUSED, refused).into())
            }
            _ => {
                let unknown =
                    format!("{module} may or may not have run {method}: {reason} (run {id})");
                Err(refuse(CODE_RUN_UNKNOWN, unknown).into())
            }
        }
    }

    async fn call_built_in_method(
        self: &Arc<Self>,
        ctx: CancelCtx,
        caller: Caller,
        tile: PlacedTile,
        asked: TileCallArgs,
        mut args: Map<String, Value>,
    ) -> Result<Then, HandlerError> {
        let from = tile.rules().methods;
        let mut methods = self.built_in_methods(from).into_iter();
        let called = tile.method_name(&asked.method);
        let Some(method) = methods.find(|method| method.name() == called) else {
            let (_, methods) = self.tile_methods(&caller, &tile).await?;
            return Err(no_method(&tile, &asked.method, &methods));
        };
        if !asked.run.is_empty() {
            return Err(usage(format!(
                "{{run}} names a run of a module's method, and {called} runs attn's own command"
            ))
            .into());
        }
        refuse_unless_it_reads(&caller, &method.tool.effect, &format!("method {called}"))?;
        if let Some(name) = method.filled.iter().find(|name| args.contains_key(*name)) {
            return Err(usage(format!("the tile fills {name} in; leave it out")).into());
        }
        if !from.filled_arg.is_empty() {
            let subject = self.tile_subject(&caller, &tile).await?;
            args.insert(from.filled_arg.into(), subject.into());
        }
        let def = &method.tool.def;
        let args = Raw::of(&Value::Object(args));
        check_arguments(&def.name, &args, &method.tool.input)
            .map_err(|refusal| refuse(CODE_BAD_VALUE, refusal.message))?;
        let running = self.catalog.run(ctx, caller, &def.command, args.text());
        Ok(running.await?)
    }

    async fn run_tile_shot(
        self: Arc<Self>,
        ctx: CancelCtx,
        caller: Caller,
        args: TileShotArgs,
    ) -> Result<Then, HandlerError> {
        let tile = self.callers_tile(&caller, &args.tile).await?;
        let to = match args.to.is_empty() {
            true => format!("{}.shot.png", tile.name.replace('/', "-")),
            false => args.to,
        };
        let to = caller_destination("to", &to);
        let (file, _) = self.caller_path(&ctx, &caller, to).await?;
        let picture = self.picture_of(&tile).await?;
        let (width, height) = self.save_shot(&ctx, &file, picture).await?;
        Then::answer(&TileShotResult {
            file,
            width,
            height,
        })
    }

    async fn picture_of(&self, tile: &PlacedTile) -> Result<String, Refusal> {
        if !tile.rules().browser_page {
            let request = TileRequestMessage {
                action: "shot".into(),
                ..TileRequestMessage::default()
            };
            let tiles = std::slice::from_ref(tile);
            let asking = self.ask_placed_tiles(&tile.profile_id, &tile.name, tiles, request, None);
            return Ok(asking.await?.png.unwrap_or_default());
        }
        if self.browser_host_for(&tile.profile_id).is_none() {
            let reason = "the attn app is not open, so no page can be pictured";
            return Err(refuse(CODE_APP_UNAVAILABLE, reason));
        }
        let request = BrowserControlRequestMessage {
            desktop_id: tile.desktop_id.clone(),
            tile_id: tile.tile_id.clone(),
            action: "screenshot".into(),
            ..BrowserControlRequestMessage::default()
        };
        let taken = self.ask_browser_host(&tile.profile_id, request, browser::DEFAULT_TIMEOUT);
        taken.await.map_err(|err| refuse(CODE_REFUSED, err))
    }

    async fn run_tile_press(
        self: Arc<Self>,
        _: CancelCtx,
        caller: Caller,
        args: TilePressArgs,
    ) -> Result<Then, HandlerError> {
        let tile = self.callers_tile(&caller, &args.tile).await?;
        let request = tile_press_request(args)?;
        let why = tile.rules().refuses_press;
        if !why.is_empty() {
            return Err(refuse(CODE_REFUSED, why).into());
        }
        let tiles = std::slice::from_ref(&tile);
        let presser = presser_in(&tile.profile_id, &caller);
        let asking =
            self.ask_placed_tiles(&tile.profile_id, &tile.name, tiles, request, Some(&presser));
        let missed = asking.await?.missed.filter(|missed| !missed.is_empty());
        Then::answer(&TilePressResult { missed })
    }

    async fn run_tile_close(
        self: Arc<Self>,
        ctx: CancelCtx,
        caller: Caller,
        args: TileCloseArgs,
    ) -> Result<Then, HandlerError> {
        let tile = self.callers_tile(&caller, &args.tile).await?;
        let closed = Then::answer(&TileCloseResult {
            tile: tile.name.clone(),
            closed: true,
        })?;
        match tile.kind.as_str() {
            TILE_KIND_CHAT => {
                let name = &tile.name;
                let reason = format!(
                    "{name} is a chat, which ends with its agent; use {{attn agent close}}"
                );
                Err(refuse(CODE_REFUSED, reason).into())
            }
            TILE_KIND_TERMINAL => {
                let args = json!({"terminal": tile.pane.runtime_id, "desktop": tile.desktop_id});
                let args = args.to_string();
                let closing = self.catalog.run(ctx, caller, "terminal close", &args);
                Ok(Then {
                    result: closed.result,
                    ..closing.await?
                })
            }
            _ => {
                let store = self.store.for_profile(&tile.profile_id);
                self.remove_tile(&store, &tile.desktop_id, &tile.tile_id)
                    .await?;
                self.publish_arrangement_changed(&tile.profile_id).await;
                Ok(closed)
            }
        }
    }
}
