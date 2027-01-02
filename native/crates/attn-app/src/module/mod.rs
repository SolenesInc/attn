use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::sync::Arc;

use attn_client::{Facts, ModuleData, SkillChangeRef, TileKey};
use attn_protocol::{
    AskGetMessage, AutomationStatesGetMessage, AutomationVersionsGetMessage,
    BotExchangesGetMessage, BotMemoryGetMessage, BotSkillChangeGetMessage, BotSkillsGetMessage,
    BotVersionsGetMessage, ChangeModuleDataMessage, ChangeModuleDataResultEvent,
    GardenPlotGetMessage, ModuleAt, ModulePlace, ModuleRunTile, RunModuleCommandMessage,
    RunModuleCommandResultEvent, Seed, SeedAnswer, Session,
};
use attn_tile::give_way;
use attn_tile::store::Change;
use attn_tile::{Called, Data, Opens, PartAt, PartCall, PlacePart};
use attn_ui::Tokens;
use attn_ui::blocks::{Block, Reader, cut_past_badge};
use rune::{El, Tx, col};

use crate::State;

mod app_data;
pub(crate) mod editor;
mod escape;
mod file_drop;
pub(crate) mod fill;
mod found_seeds;
mod messages;
pub(crate) mod offered;
mod problems;
mod programs;
pub(crate) mod refresh;
pub(crate) mod typing;
mod whole_seeds;

pub(crate) use escape::unfocused as escape_unfocused;
pub(crate) use file_drop::dragged_over;
pub(crate) use found_seeds::ask_seeds;
pub(crate) use programs::{Refusals, notices_read, unfocused as start_unfocused};
pub(crate) use whole_seeds::ask_whole_seeds;

pub(crate) fn escape_order(drawn: El, place: TileKey, leave_tile: bool) -> El {
    escape::order(
        drawn,
        place,
        if leave_tile {
            escape::Last::LeaveTile
        } else {
            escape::Last::GiveBack
        },
    )
}
pub(crate) mod commands;
mod pastes;
use crate::sidebar::bar_peek::{self, Peek};
use crate::sidebar::{actions, snooze};
pub(crate) use pastes::{Pastes, pasted};

pub(crate) const KIND: &str = "module";
pub(crate) const SIDEBAR_SETTING: &str = "sidebar.screen";
const SIDEBAR: &str = "module.sidebar";
pub(crate) const SHELF_SETTING: &str = "shelf.screen";
const TITLE_BAR: &str = "module.title-bar";
const SHELF: &str = "module.shelf";
const CHAT: &str = "module.chat";
pub(crate) const DIALOG_SETTING: &str = "dialog.screen";
pub(crate) const DIALOG: &str = "module.dialog";
/// The name a dialog is drawn under, whichever screen draws it.
pub(crate) const DIALOG_DRAWING: &str = "dialog";
const SHIPPED_DIALOG: (&str, &str) = (
    "dialog.luau",
    include_str!("../../../../../internal/modules/builtin/dialogs/dialog.luau"),
);

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum At {
    Start,
    Middle,
    End,
}

impl At {
    fn of(at: Option<&ModuleAt>) -> At {
        match at {
            Some(ModuleAt::Start) => At::Start,
            Some(ModuleAt::Middle) => At::Middle,
            _ => At::End,
        }
    }
}

#[derive(Clone)]
pub(crate) struct Screen {
    pub(crate) module: String,
    pub(crate) name: String,
    pub(crate) title: String,
    pub(crate) place: ModulePlace,
    at: At,
    opens_files: bool,
    draws: Draws,
    files: Arc<BTreeMap<String, String>>,
}

/// What a screen runs: its Luau script, or the surface its module keeps under a data name.
#[derive(Clone)]
enum Draws {
    Script(String),
    Surface(String),
}

impl Screen {
    pub(crate) fn named(&self) -> String {
        format!("{}/{}", self.module, self.name)
    }

    pub(crate) fn opens_in_a_tile(&self) -> bool {
        matches!(self.place, ModulePlace::Tile | ModulePlace::Sidebar)
    }

    /// Whether it shows something without a file, so the palette offers it.
    pub(crate) fn opens_alone_in_a_tile(&self) -> bool {
        self.opens_in_a_tile() && !self.opens_files
    }

    pub(crate) fn draw(
        &self,
        state: &State,
        key: &TileKey,
        name: &str,
        subject: Data,
        t: &Tokens,
    ) -> El {
        let scripts = &state.scripts;
        let references = crate::references::of_screen(state, key, t);
        match &self.draws {
            Draws::Script(entry) => {
                let pictures =
                    (state.pictures).of_module(&state.facts.profiles.selected, &self.module);
                let in_title_bar = in_title_bar(key);
                let given = attn_tile::Given {
                    dark: t.dark,
                    subject,
                    reaches_out: in_title_bar || key.desktop == DIALOG,
                    hugs: key.desktop == DIALOG,
                    body_held: (state.dialogs.body_held()).filter(|_| key.desktop == DIALOG),
                    bar_step: in_title_bar.then(|| crate::sidebar::crowding::step(state)),
                    fills_window: fill::may_fill(key).then(|| fill::fills(state, key)),
                    view_only: false,
                    references,
                };
                scripts.draw_screen(
                    state,
                    key,
                    name,
                    &self.module,
                    entry,
                    &self.files,
                    Some(&pictures),
                    given,
                )
            }
            Draws::Surface(data) => {
                let pictures =
                    (state.pictures).of_module(&state.facts.profiles.selected, &self.module);
                let given = attn_tile::Given {
                    dark: t.dark,
                    references,
                    ..attn_tile::Given::default()
                };
                scripts.draw_surface_screen(key, name, &self.module, data, Some(&pictures), given)
            }
        }
    }
}

pub(crate) fn screens(facts: &Facts) -> Vec<Screen> {
    (facts.modules.iter())
        .flat_map(|(module, source)| {
            source.screens.iter().filter_map(|screen| {
                let draws = match (&screen.script, &screen.surface) {
                    (Some(script), _) => Draws::Script(script.clone()),
                    (None, Some(surface)) => Draws::Surface(surface.clone()),
                    (None, None) => return None,
                };
                Some(Screen {
                    module: module.clone(),
                    name: screen.name.clone(),
                    title: titled(source, screen),
                    place: screen.place.clone(),
                    at: At::of(screen.at.as_ref()),
                    opens_files: screen.opens.is_some(),
                    draws,
                    files: source.files.clone(),
                })
            })
        })
        .collect()
}

fn screen(facts: &Facts, named: &str) -> Option<Screen> {
    let (module, name) = named.split_once('/')?;
    screens(facts)
        .into_iter()
        .find(|s| s.module == module && s.name == name)
}

pub(crate) fn sidebar_screen(facts: &Facts) -> Option<Screen> {
    let named = facts.settings.get(SIDEBAR_SETTING)?;
    screen(facts, named.trim()).filter(|s| s.place == ModulePlace::Sidebar)
}

/// The module screen the person picked for the title bar's shelf, while a running module has it.
pub(crate) fn shelf_screen(facts: &Facts) -> Option<Screen> {
    let named = facts.settings.get(SHELF_SETTING)?;
    screen(facts, named.trim()).filter(|s| s.place == ModulePlace::Shelf)
}

/// The module screen that draws dialogs: the one the person picked, else the built-in one.
pub(crate) fn dialog_screen(facts: &Facts) -> Option<Screen> {
    let picked = (facts.settings.get(DIALOG_SETTING)).map_or("", |named| named.trim());
    [picked, "dialogs/dialog"]
        .into_iter()
        .filter_map(|named| screen(facts, named))
        .find(|s| s.place == ModulePlace::Dialog)
}

/// The built-in screen for dialogs as the app carries it, for when no module's screen draws one.
pub(crate) fn shipped_dialog_screen() -> Screen {
    let (script, text) = SHIPPED_DIALOG;
    Screen {
        module: "dialogs".to_owned(),
        name: "dialog".to_owned(),
        title: "Dialogs".to_owned(),
        place: ModulePlace::Dialog,
        at: At::End,
        opens_files: false,
        draws: Draws::Script(script.to_owned()),
        files: Arc::new(BTreeMap::from([(script.to_owned(), text.to_owned())])),
    }
}

fn shelf_key(screen: &Screen) -> TileKey {
    TileKey {
        desktop: SHELF.to_owned(),
        tile: screen.named(),
    }
}

fn title_bar_key(screen: &Screen) -> TileKey {
    TileKey {
        desktop: TITLE_BAR.to_owned(),
        tile: screen.named(),
    }
}

/// The title bar's module screens at `at`. A screen in the middle stands in for attn's own
/// attention queue bar, so it shows only while its module fills the sidebar place, and only
/// where attn's bar would show: in the queue flow, with the sidebar hidden.
fn title_bar_screens(state: &State, at: At) -> Vec<Screen> {
    let in_middle = || {
        let sidebar = sidebar_screen(&state.facts)?;
        (actions::queue_flow(state) && state.window.sidebar_hidden).then_some(sidebar.module)
    };
    let module = match at {
        At::Middle => match in_middle() {
            Some(module) => Some(module),
            None => return Vec::new(),
        },
        At::Start | At::End => None,
    };
    (screens(&state.facts).into_iter())
        .filter(|s| s.place == ModulePlace::TitleBar && s.at == at)
        .filter(|s| module.as_ref().is_none_or(|m| *m == s.module))
        .collect()
}

/// The module screens the title bar draws at `at`: at the start after attn's own tools, at the
/// end before attn's own panels, each as wide as what it draws.
pub(crate) fn title_bar(state: &State, at: At, t: &Tokens) -> Vec<El> {
    (title_bar_screens(state, at).into_iter())
        .map(|screen| {
            let key = title_bar_key(&screen);
            let drawn = screen.draw(
                state,
                &key,
                &format!("titlebar.{}", screen.named()),
                Data::Nil,
                t,
            );
            let drawn = escape::order(drawn, key, escape::Last::GiveBack)
                .h_full()
                .justify_center();
            let drawn = match at {
                At::Middle => cut_past_badge(drawn).grow(1.0).min_w(0.0),
                At::Start | At::End => cut_past_badge(drawn.w_fit().grow(0.0)),
            };
            let row = rune::row()
                .key(title_bar_slot(&screen))
                .h_full()
                .items_center()
                .child(drawn);
            match at {
                At::Middle => row.grow(1.0).min_w(0.0),
                At::Start | At::End => row,
            }
        })
        .collect()
}

/// The shelf of attn's own title bar: none once the bar gave it up, or while the picked screen draws
/// nothing.
pub(crate) fn shelf(state: &State, t: &Tokens) -> Option<El> {
    if crate::sidebar::crowding::step(state) >= give_way::SHELF {
        return None;
    }
    shelf_drawing(state, t).0
}

/// The picked screen, else attn's own shelf, and what moves when that drawing does: no drawing
/// while the picked screen draws nothing.
fn shelf_drawing(state: &State, t: &Tokens) -> (Option<El>, u64) {
    let Some(screen) = shelf_screen(&state.facts) else {
        let (drawn, version) = crate::desktop::own_shelf(state, t);
        return (Some(drawn), version);
    };
    let key = shelf_key(&screen);
    let name = commands::drawing_name(&key);
    let drawn = screen.draw(state, &key, &name, Data::Nil, t);
    let mut version = std::hash::DefaultHasher::new();
    (&key.tile, state.scripts.drawn_version(&key)).hash(&mut version);
    if state.scripts.returned_nil(&key) {
        return (None, version.finish());
    }
    let drawn = escape::order(drawn, key, escape::Last::GiveBack)
        .h_full()
        .justify_center();
    let drawn = cut_past_badge(drawn.w_fit().grow(1.0));
    let slot = crate::desktop::shelf_slot().child(drawn);
    (Some(slot), version.finish())
}

/// What a module screen draws with `ui.screen`, or why it cannot.
pub(crate) fn placed(
    state: &State,
    part: &PlacePart<TileKey>,
) -> Result<attn_tile::Placed, String> {
    if part.place != ModulePlace::Shelf.as_str() {
        return Err(format!(
            "the place it draws is \"shelf\", not {:?}",
            part.place
        ));
    }
    let middle: Vec<TileKey> = (title_bar_screens(state, At::Middle).iter())
        .map(title_bar_key)
        .collect();
    let Some(at) = middle.iter().position(|bar| bar == part.screen) else {
        return Err("only a title-bar screen with at = \"middle\" can draw the shelf".to_owned());
    };
    if let Some(first) = (middle[..at].iter()).find(|bar| state.scripts.draws_a_place(bar)) {
        return Err(format!(
            "a window draws one shelf, and {} draws it in this one",
            first.tile
        ));
    }
    let gone = crate::sidebar::crowding::step(state) >= give_way::SHELF;
    let (drawn, version) = match gone {
        true => (None, 0),
        false => shelf_drawing(state, &crate::colors(&state.facts.settings, part.dark).ui),
    };
    Ok(attn_tile::Placed {
        drawn,
        goes_at: give_way::SHELF,
        version,
    })
}

/// The picked screen of the shelf while the title bar has one to draw it in.
fn shelf_drawn(state: &State) -> Option<TileKey> {
    if crate::sidebar::crowding::step(state) >= give_way::SHELF {
        return None;
    }
    let screen = shelf_screen(&state.facts)?;
    let middle = title_bar_screens(state, At::Middle);
    let drawn = middle.is_empty()
        || (middle.iter()).any(|bar| state.scripts.draws_a_place(&title_bar_key(bar)));
    drawn.then(|| shelf_key(&screen))
}

fn title_bar_slot(screen: &Screen) -> String {
    format!("module.title-bar.{}", screen.named())
}

/// Where a module's screen stands in the title bar.
#[derive(PartialEq)]
pub(crate) enum Stands {
    Beside,
    Middle,
    InTheMiddle,
}

/// A module's screen in the title bar, as it was last drawn.
pub(crate) struct TitleBarDrawing {
    pub(crate) key: String,
    pub(crate) stands: Stands,
    pub(crate) gives_way: attn_tile::give_way::GivesWay,
}

pub(crate) fn title_bar_drawings(state: &State) -> Vec<TitleBarDrawing> {
    if !crate::connection::shows_desktops(&state.facts.connection) {
        return Vec::new();
    }
    ([At::Start, At::Middle, At::End].into_iter())
        .flat_map(|at| {
            title_bar_screens(state, at)
                .into_iter()
                .zip(std::iter::repeat(at))
        })
        .map(|(screen, at)| TitleBarDrawing {
            key: title_bar_slot(&screen),
            stands: match at {
                At::Middle => Stands::Middle,
                At::Start | At::End => Stands::Beside,
            },
            gives_way: state.scripts.gives_way(&title_bar_key(&screen)),
        })
        .chain(shelf_drawn(state).map(|key| TitleBarDrawing {
            key: crate::desktop::SHELF_SLOT.to_owned(),
            stands: Stands::InTheMiddle,
            gives_way: state.scripts.gives_way(&key),
        }))
        .collect()
}

/// The middle of the title bar when a module screen stands in for attn's attention queue bar.
pub(crate) fn title_middle(state: &State, t: &Tokens) -> Option<El> {
    let mut middle = title_bar(state, At::Middle, t);
    (!middle.is_empty()).then(|| {
        rune::row()
            .h_full()
            .grow(1.0)
            .min_w(0.0)
            .items_center()
            .children(middle.drain(..))
    })
}

/// The popovers of the module screens the person sees, for the window's layers. Draws the chat
/// cards first: a chat builds its rows after the window's layers, too late to read what a card
/// opened.
pub(crate) fn popovers(state: &State, t: &Tokens) -> Vec<El> {
    crate::chat::draw_cards(state, t);
    (popover_screens(state).iter())
        .flat_map(|key| state.scripts.popovers(key))
        .collect()
}

pub(crate) fn has_popover(state: &State) -> bool {
    !popover_screens(state).is_empty()
}

/// Whether a screen that the person sees has a menu open, or a popover that holds the keyboard.
pub(crate) fn has_modal(state: &State) -> bool {
    !in_view(state, state.scripts.with_modals()).is_empty()
}

/// Whether the screen at `place` is in the person's view and draws the part `at`.
pub(crate) fn draws_part(state: &State, place: &TileKey, at: &PartAt) -> bool {
    state.scripts.draws_part(place, at) && !in_view(state, vec![place.clone()]).is_empty()
}

/// Does what attn does for what the person did on a part of the screen at `place` that opens
/// something of attn's own.
pub(crate) fn on_part(
    state: &mut State,
    place: &TileKey,
    at: &PartAt,
    call: PartCall,
    tx: &mut Tx,
) {
    if call != PartCall::Left && !draws_part(state, place, at) {
        return;
    }
    match &at.opens {
        Opens::AgentCard(agent) => {
            crate::desktop::header_pop::on_module_row(state, place, at, agent, call, tx);
        }
        Opens::WaitingList => bar_peek::on_module_part(state, Peek::Waiting, place, at, call, tx),
        Opens::RunsList => bar_peek::on_module_part(state, Peek::Runs, place, at, call, tx),
        Opens::Notifications if call == PartCall::Pressed => crate::notifications::open(state, tx),
        Opens::Notifications => {}
    }
}

/// The part that opens the list of who waits, where a screen in the title bar draws one.
pub(crate) fn waiting_part(state: &State) -> Option<(TileKey, PartAt)> {
    title_bar_keys(state).find_map(|place| {
        let at = state.scripts.part_opening(&place, &Opens::WaitingList)?;
        draws_part(state, &place, &at).then_some((place, at))
    })
}

/// Whether a module's screen stands in for attn's own queue bar.
pub(crate) fn fills_title_bar(state: &State) -> bool {
    !title_bar_screens(state, At::Middle).is_empty()
}

pub(crate) fn in_title_bar(place: &TileKey) -> bool {
    place.desktop == TITLE_BAR || place.desktop == SHELF
}

/// Where a card opens beside a row of the screen at `place`. A row as wide as its tile can leave no
/// room to its right.
pub(crate) fn beside_a_row(place: &TileKey) -> rune_kit::Placement {
    match place.desktop.as_str() {
        SIDEBAR => rune_kit::Placement::RightStart,
        TITLE_BAR | SHELF => rune_kit::Placement::BottomStart,
        _ => rune_kit::Placement::BottomEnd,
    }
}

fn popover_screens(state: &State) -> Vec<TileKey> {
    in_view(state, state.scripts.with_popovers())
}

/// Those of `open` that the person sees.
fn in_view(state: &State, mut open: Vec<TileKey>) -> Vec<TileKey> {
    if open.is_empty() {
        return Vec::new();
    }
    let seen = seen(state);
    open.retain(|key| seen.contains(key));
    open
}

/// The screens in the person's view.
fn seen(state: &State) -> HashSet<TileKey> {
    let vis = crate::visibility::SurfaceVisibility::layout(state);
    shown(state, &vis.seen_by_the_person())
}

pub(crate) fn is_sidebar(screen: &TileKey) -> bool {
    screen.desktop == SIDEBAR
}

fn sidebar_key(screen: &Screen) -> TileKey {
    TileKey {
        desktop: SIDEBAR.to_owned(),
        tile: screen.named(),
    }
}

/// The desktop a part on `path` of the sidebar screen or a title-bar screen takes a dragged tile to,
/// by its `ui.drop` or `ui.desktopChip`.
pub(crate) fn desktop_at(state: &State, path: &str) -> Option<String> {
    let desktop = (sidebar_drawn(state).map(|screen| sidebar_key(&screen)))
        .into_iter()
        .chain(title_bar_keys(state))
        .find_map(|key| state.scripts.drop_at(&key, path))?;
    (state.facts.desktops.iter())
        .any(|d| d.id == desktop && in_profile(&state.facts, d.profile_id.as_str()))
        .then_some(desktop)
}

/// The module screens the title bar draws, the one in its shelf too.
fn title_bar_keys(state: &State) -> impl Iterator<Item = TileKey> {
    [At::Start, At::Middle, At::End]
        .into_iter()
        .flat_map(|at| title_bar_screens(state, at))
        .map(|screen| title_bar_key(&screen))
        .chain(shelf_drawn(state))
}

pub(crate) fn draws_in_title_bar(state: &State) -> bool {
    title_bar_keys(state).next().is_some()
}

pub(crate) fn draws_sidebar(state: &State) -> bool {
    sidebar_drawn(state).is_some()
}

fn sidebar_drawn(state: &State) -> Option<Screen> {
    if !actions::queue_flow(state)
        || crate::desktop::shows_an_agent_alone(state)
        || state.window.sidebar_hidden
    {
        return None;
    }
    sidebar_screen(&state.facts)
}

/// Hands `action` to the screen that fills the place whose own drawing in attn shows what the
/// action acts on. Returns whether that screen takes it.
pub(crate) fn take_action(state: &State, action: &crate::Action, tx: &mut Tx) -> bool {
    let filled = match action {
        crate::Action::SidebarAgentList => sidebar_drawn(state).map(|screen| sidebar_key(&screen)),
        _ => None,
    };
    filled.is_some_and(|key| ScreenAction::without_args(action.id()).hand(state, &key, tx))
}

fn sidebar_in_view(state: &State, vis: &crate::visibility::SurfaceVisibility) -> Option<Screen> {
    if !vis.window_visible || vis.window_held {
        return None;
    }
    sidebar_drawn(state)
}

pub(crate) fn sidebar(state: &State, t: &Tokens) -> Option<El> {
    let screen = sidebar_drawn(state)?;
    let islands = crate::desktop::shows_islands(state);
    let key = sidebar_key(&screen);
    let drawn = screen.draw(state, &key, "sidebar", Data::Nil, t);
    let notices = problems::notices(state, &key, "sidebar", t);
    let column = col()
        .key("module.sidebar")
        .role("navigation")
        .label("Sidebar")
        .w(crate::sidebar::width::of(state))
        .h_full()
        .fill(t.bg_panel)
        .border_sides(
            [0.0, crate::sidebar::line_against_tiles(islands), 0.0, 0.0],
            t.border,
        )
        .children(above(notices, t))
        .child(escape::order(drawn, key, escape::Last::GiveBack));
    Some(crate::sidebar::frame(state, t, column))
}

fn tile_module(params: &str) -> Option<String> {
    let named: serde_json::Value = serde_json::from_str(params).ok()?;
    let module = named.get("module")?.as_str()?.trim();
    (!module.is_empty()).then(|| module.to_owned())
}

fn tile_screen(facts: &Facts, params: &str) -> Result<Screen, String> {
    let named: serde_json::Value = serde_json::from_str(params).unwrap_or_default();
    let field = |name: &str| {
        named
            .get(name)
            .and_then(serde_json::Value::as_str)
            .unwrap_or("")
    };
    let named = format!("{}/{}", field("module"), field("screen"));
    screen(facts, &named).ok_or_else(|| format!("No module screen {named} in this profile"))
}

/// What the tile with `params` says while the link to the machine that its programs run on is away.
pub(crate) fn link_notice(facts: &Facts, params: &str) -> Option<crate::outpost::LinkNotice> {
    let screen = tile_screen(facts, params).ok()?;
    programs::link_notice(facts, &screen.module, tile_subject(params).as_ref())
}

/// What the tile with `params` was opened for, when it was opened for something.
fn tile_subject(params: &str) -> Option<serde_json::Value> {
    let mut named: serde_json::Value = serde_json::from_str(params).ok()?;
    named.get_mut("subject").map(serde_json::Value::take)
}

/// The path of the tagged file or folder that the tile with `params` was opened for.
pub(crate) fn file_shown(params: &str) -> Option<String> {
    let subject = tile_subject(params)?;
    attn_tile::read_located_json(&subject).map(|located| located.path.to_owned())
}

/// The title of a tile that shows a module screen: the name of the file or the bot it was opened for,
/// else the screen's title while its module runs.
pub(crate) fn tile_title(modules: &Modules, bots: &[attn_protocol::Bot], params: &str) -> String {
    let named: serde_json::Value = serde_json::from_str(params).unwrap_or_default();
    let shown = file_shown(params).unwrap_or_default();
    if let Some(file) = (std::path::Path::new(&shown).file_name()).and_then(|name| name.to_str()) {
        return file.to_owned();
    }
    let bot = named.pointer("/subject/bot").and_then(|id| id.as_str());
    if let Some(bot) = bot.and_then(|id| bots.iter().find(|bot| bot.id == id)) {
        return bot.name.clone();
    }
    let field = |name: &str| named.get(name).and_then(serde_json::Value::as_str);
    let name = field("screen").unwrap_or("Module");
    let source = field("module").and_then(|module| modules.get(module));
    (source.and_then(|source| {
        let screen = source.screens.iter().find(|s| s.name == name)?;
        Some(titled(source, screen))
    }))
    .unwrap_or_else(|| title_of(name))
}

/// The modules of the selected profile, by name, as the home sent them.
pub(crate) type Modules = BTreeMap<String, Arc<attn_client::ModuleSource>>;

/// What a module screen is called on its tile and its palette command: the module's title alone
/// when the module has one screen that opens in a tile or the screen has the module's title, and
/// `<module title>: <screen title>` otherwise, where a screen's title is the one module.toml gives it, or its name.
fn titled(source: &attn_client::ModuleSource, screen: &attn_protocol::ModuleScreen) -> String {
    let in_tiles = (source.screens.iter())
        .filter(|s| matches!(s.place, ModulePlace::Tile | ModulePlace::Sidebar))
        .count();
    if in_tiles == 1 {
        return source.title.clone();
    }
    let own = (screen.title.clone()).unwrap_or_else(|| title_of(&screen.name));
    if own == source.title {
        return own;
    }
    format!("{}: {own}", source.title)
}

fn title_of(name: &str) -> String {
    let mut chars = name.chars();
    (chars
        .next()
        .map(|c| c.to_uppercase().collect::<String>())
        .unwrap_or_default()
        + chars.as_str())
    .replace(['-', '_'], " ")
}

/// The element that holds all a module tile draws, so its picture and its points cover the
/// notice above the screen too.
pub(crate) fn body_key(leaf: &str) -> String {
    format!("module.{leaf}.body")
}

/// attn's notices above a module's screen, none when there are none.
fn above(notices: Vec<Block>, t: &Tokens) -> Option<El> {
    (!notices.is_empty()).then(|| Reader::new().push_all(notices).bare(t))
}

pub(crate) fn tile_body(state: &State, desktop: &str, leaf: &str, params: &str, t: &Tokens) -> El {
    let key = TileKey {
        desktop: desktop.to_owned(),
        tile: leaf.to_owned(),
    };
    in_its_place(state, key, params, escape::Last::LeaveTile, t)
}

pub(crate) fn panel_body(state: &State, place: &TileKey, params: &str, t: &Tokens) -> El {
    in_its_place(state, place.clone(), params, escape::Last::Ask, t)
}

fn in_its_place(state: &State, key: TileKey, params: &str, last: escape::Last, t: &Tokens) -> El {
    match fill::fills(state, &key) {
        true => fill::stand_in(&key, t),
        false => body(state, key, params, last, t),
    }
}

fn body(state: &State, key: TileKey, params: &str, last: escape::Last, t: &Tokens) -> El {
    let leaf = key.tile.clone();
    let leaf = leaf.as_str();
    let ground = fill::ground(state, &key, t);
    match tile_screen(&state.facts, params) {
        Ok(screen) => {
            let subject = tile_subject(params);
            let away = programs::link_notice(&state.facts, &screen.module, subject.as_ref());
            let subject = subject.map_or(Data::Nil, |s| crate::scripts::data_of(&s));
            let drawn = screen.draw(state, &key, leaf, subject, t);
            let drawn = typing::composing(state, drawn, &key);
            let notices = (programs::notice(state, &screen.module, leaf, t).into_iter())
                .chain(problems::notices(state, &key, leaf, t))
                .collect();
            let body = col()
                .key(body_key(leaf))
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .fill(ground)
                .children(above(notices, t))
                .child(
                    col()
                        .key(format!("module.{leaf}.screen"))
                        .w_full()
                        .grow(1.0)
                        .min_h(0.0)
                        .child(escape::order(drawn, key.clone(), last))
                        .children(
                            (away.as_ref())
                                .filter(|away| away.is_cut)
                                .map(|_| crate::desktop::away_veil(leaf, t)),
                        ),
                )
                .children(away.map(|away| programs::strip(leaf, away, t)));
            let body = programs::keys(body, key.clone());
            file_drop::taken(state, body, key, &screen, t)
        }
        Err(why) => {
            if let Some(module) = tile_module(params)
                && let Some(notice) = problems::module(state, &module, leaf, t)
            {
                return col()
                    .key(body_key(leaf))
                    .w_full()
                    .grow(1.0)
                    .min_h(0.0)
                    .fill(ground)
                    .children(above(vec![notice], t));
            }
            col()
                .key(body_key(leaf))
                .w_full()
                .grow(1.0)
                .fill(ground)
                .center()
                .child(attn_ui::system::words(
                    why,
                    attn_ui::system::Type::Small,
                    t.text_muted,
                ))
        }
    }
}

/// The module tile holding attn's keyboard, by its id.
pub(crate) fn held(state: &State) -> Option<String> {
    if !state.window.tiles_in_front() {
        return None;
    }
    if let Some(tile) = crate::surface::held(state) {
        return Some(tile);
    }
    let holder = state.window.keyboard.as_ref()?;
    module_tiles(&state.facts)
        .find(|(key, _)| key.desktop == holder.desktop && key.tile == holder.pane)
        .filter(|(_, params)| tile_screen(&state.facts, params).is_ok())
        .map(|(key, _)| key.tile)
}

fn in_profile(facts: &Facts, profile_id: &str) -> bool {
    let selected = &facts.profiles.selected;
    selected.is_empty() || profile_id.is_empty() || profile_id == selected
}

fn module_tiles(facts: &Facts) -> impl Iterator<Item = (TileKey, &str)> + '_ {
    (facts.desktops.iter())
        .filter(move |d| in_profile(facts, d.profile_id.as_str()) && d.has_tile_of(KIND))
        .flat_map(|d| d.leaves().into_iter().map(move |leaf| (d, leaf)))
        .filter_map(|(d, leaf)| {
            let (kind, params) = leaf.tile()?;
            (kind == KIND).then(|| {
                (
                    TileKey {
                        desktop: d.id.clone(),
                        tile: leaf.id.clone(),
                    },
                    params,
                )
            })
        })
}

/// The places of module screens to keep.
pub(crate) fn places(state: &State) -> Vec<TileKey> {
    let facts = &state.facts;
    (sidebar_screen(facts).map(|s| sidebar_key(&s)).into_iter())
        .chain(
            [At::Start, At::Middle, At::End]
                .into_iter()
                .flat_map(|at| title_bar_screens(state, at))
                .map(|s| title_bar_key(&s)),
        )
        .chain(shelf_screen(facts).map(|s| shelf_key(&s)))
        .chain(
            module_tiles(facts)
                .filter(|(_, params)| tile_screen(facts, params).is_ok())
                .map(|(key, _)| key),
        )
        .chain(ask_screens(state).map(|(key, _)| key))
        .chain(crate::chat::cards_in_view(state))
        .chain(crate::surface::tiles(facts).map(|(key, _)| key))
        .chain(crate::asks::panel::surface_places(state))
        .chain(crate::dialog::keys(state))
        .collect()
}

fn ask_screens(state: &State) -> impl Iterator<Item = (TileKey, String)> {
    let home = state.facts.home_machine_id.as_str();
    crate::asks::panel::screen_tabs(state)
        .map(move |(key, file)| (key, file.params(home)))
        .filter(|(_, params)| tile_screen(&state.facts, params).is_ok())
}

fn params_at(state: &State, key: &TileKey) -> Option<String> {
    if key.desktop == attn_client::ASKS_DESKTOP {
        return ask_screens(state)
            .find(|(at, _)| at == key)
            .map(|(_, params)| params);
    }
    module_tiles(&state.facts)
        .find(|(at, _)| at == key)
        .map(|(_, params)| params.to_owned())
}

fn opened_at(state: &State, key: &TileKey) -> Option<Screen> {
    tile_screen(&state.facts, &params_at(state, key)?).ok()
}

/// The key of the card `card` in the chat of `session`, which never holds attn's keyboard.
pub(crate) fn card_key(session: &str, card: &str) -> TileKey {
    TileKey {
        desktop: CHAT.to_owned(),
        tile: format!("{session}/{card}"),
    }
}

/// The screen `named` drawn as the card at `key` in the chat in `pane`, opened for `subject`:
/// none when no running module has that screen with place chat, or the screen's
/// render returned nil.
pub(crate) fn card(
    state: &State,
    pane: &str,
    key: &TileKey,
    named: &str,
    subject: Data,
    t: &Tokens,
) -> Option<El> {
    let screen = screen(&state.facts, named).filter(|s| s.place == ModulePlace::Chat)?;
    let drawn = screen.draw(state, key, &key.tile, subject, t);
    if state.scripts.returned_nil(key) {
        return None;
    }
    Some(escape::order(
        drawn,
        key.clone(),
        escape::Last::Composer(pane.into()),
    ))
}

/// Whether a running module has the screen `named` for cards in a chat.
pub(crate) fn has_card(facts: &Facts, named: &str) -> bool {
    screen(facts, named).is_some_and(|s| s.place == ModulePlace::Chat)
}

/// The module screen drawn at `key` and the module version it runs, while its module runs.
pub(crate) fn running_at(state: &State, key: &TileKey) -> Option<(Screen, i64)> {
    let facts = &state.facts;
    let screen = match key.desktop.as_str() {
        SIDEBAR | TITLE_BAR | SHELF => screen(facts, &key.tile)?,
        DIALOG => screen(facts, key.tile.split_once('#')?.0)?,
        CHAT => screen(facts, &crate::chat::card_screen_at(state, key)?)
            .filter(|s| s.place == ModulePlace::Chat)?,
        _ => opened_at(state, key)?,
    };
    let version = facts.modules.get(&screen.module)?.version;
    Some((screen, version))
}

pub(crate) fn shown(state: &State, vis: &crate::visibility::SurfaceVisibility) -> HashSet<TileKey> {
    let mut shown: HashSet<TileKey> = HashSet::new();
    shown.extend(sidebar_in_view(state, vis).map(|s| sidebar_key(&s)));
    if vis.window_visible && crate::connection::shows_desktops(&state.facts.connection) {
        shown.extend(title_bar_keys(state));
    }
    if let Some((desktop, leaves)) = vis.bodies(&state.facts) {
        shown.extend(
            module_tiles(&state.facts)
                .filter(|(key, _)| key.desktop == desktop.id && leaves.contains(&key.tile))
                .filter(|(_, params)| tile_screen(&state.facts, params).is_ok())
                .map(|(key, _)| key),
        );
        shown.extend(
            crate::surface::tiles(&state.facts)
                .filter(|(key, _)| key.desktop == desktop.id && leaves.contains(&key.tile))
                .map(|(key, _)| key),
        );
    }
    if vis.window_visible {
        shown.extend(crate::dialog::keys(state));
    }
    if vis.window_visible
        && let Some((place, _)) = crate::asks::panel::shown_screen(state)
        && opened_at(state, &place).is_some()
    {
        shown.insert(place);
    }
    if let Some((place, _)) = crate::asks::panel::shown_surface(state) {
        shown.insert(place);
    }
    shown.extend(
        (crate::chat::cards_shown(state, vis).into_iter())
            .filter(|key| running_at(state, key).is_some()),
    );
    shown
}

/// The screens of `shown` that attn draws for an agent alone.
pub(crate) fn unseen(
    state: &State,
    vis: &crate::visibility::SurfaceVisibility,
    shown: &HashSet<TileKey>,
) -> HashSet<TileKey> {
    if vis.unseen_leaves.is_empty() {
        return HashSet::new();
    }
    let seen = self::shown(state, &vis.seen_by_the_person());
    shown.difference(&seen).cloned().collect()
}

#[derive(Default)]
pub(crate) struct Feed {
    profile: Option<String>,
    sessions_at: usize,
    revisions_at: usize,
    desktops_at: usize,
    current_desktop: Option<String>,
    settings_at: usize,
    home_open: bool,
    reach_at: (usize, usize, bool),
    asks_at: usize,
    garden_at: (usize, usize),
    plots_fed: BTreeSet<String>,
    sessions: HashMap<attn_protocol::SessionID, u64>,
    slices: HashMap<&'static str, BTreeMap<String, Data>>,
    module_data_at: usize,
    module_data: BTreeMap<String, Arc<ModuleData>>,
    second: Option<i64>,
    shown: (Option<String>, Vec<String>),
    dragged_over: Option<TileKey>,
    notifications: Option<attn_client::Notifications>,
    crew_at: usize,
    bots_at: (usize, usize, usize, usize),
    exchanges_at: usize,
    /// What `Facts::bots_changed` was when the app last asked for each exchange between bots.
    exchanges_asked: BTreeMap<String, u64>,
    bot_maker_at: Option<u64>,
    versions_asked: BTreeMap<String, (i64, i64)>,
    /// The count of changes a bot's skills had when the app last asked for them.
    skills_asked: BTreeMap<String, i64>,
    skill_changes_asked: BTreeMap<SkillChangeRef, i64>,
    /// The count of changes a bot's memory had when the app last asked for it.
    memory_asked: BTreeMap<String, i64>,
    asks_asked: BTreeSet<String>,
    /// The seeds that the subjects of the shown screens name.
    plots_named: BTreeSet<String>,
    /// The garden and the sessions that the app last compared the plots with.
    plots_seen: (usize, usize),
    /// What the garden and the sessions showed of each plot when the app last asked for it.
    plots_asked: BTreeMap<String, u64>,
    found_seeds: found_seeds::FoundSeeds,
    whole_seeds: whole_seeds::WholeSeeds,
    asks_drawn: BTreeMap<TileKey, BTreeSet<String>>,
    bots_enabled: bool,
    automations_at: (usize, usize),
    /// What `Facts::automations_changed` was when the app last asked for automations.
    automations_asked: Option<u64>,
    automation_versions_asked: BTreeMap<i64, i64>,
    chats_global_at: (usize, usize, u64, u64),
    chats_inputs: BTreeMap<String, app_data::ChatInput>,
    chief: Option<crate::chief::View>,
    harnesses_at: usize,
    phones_at: usize,
    phones_asked: bool,
    programs_at: usize,
    pull_requests_at: (usize, usize, usize),
    keymap_at: usize,
    drag: Option<Option<(String, Option<String>)>>,
    following: Option<bool>,
    asks_from: [usize; 5],
    queue_from: ([usize; 10], bool, BTreeSet<String>),
}

/// What the app alone knows, fed beside the home's data.
pub(crate) struct Seen<'a> {
    on_screen: Option<String>,
    tiles: Vec<String>,
    keymap: &'a Arc<crate::Keymap>,
    drag: Option<(String, Option<String>)>,
    following: bool,
    chats: Option<BTreeMap<String, Data>>,
    chief: Option<crate::chief::View>,
    home_open: bool,
    now_ms: i64,
    bots: &'a crate::sidebar::bots::ProfileState,
    merged: &'a HashSet<String>,
    open_runs: &'a BTreeSet<String>,
}

fn at<T>(arc: &Arc<T>) -> usize {
    Arc::as_ptr(arc) as *const () as usize
}

fn path(parts: &[&str]) -> Vec<String> {
    parts.iter().map(|part| (*part).to_owned()).collect()
}

impl Feed {
    fn slice(
        &mut self,
        name: &'static str,
        now: BTreeMap<String, Data>,
        changes: &mut Vec<Change>,
    ) {
        let old = self.slices.entry(name).or_default();
        for (key, value) in &now {
            if old.get(key) != Some(value) {
                changes.push(Change::put(path(&["attn", name, key]), value.clone()));
            }
        }
        for key in old.keys().filter(|key| !now.contains_key(*key)) {
            changes.push(Change::remove(path(&["attn", name, key])));
        }
        *old = now;
    }

    fn feed(&mut self, facts: &Facts, seen: Seen) -> Vec<Change> {
        let mut changes = Vec::new();
        let profile = facts.profiles.selected.clone();
        if self.profile.as_ref() != Some(&profile) {
            for id in self.sessions.keys() {
                changes.push(Change::remove(path(&["attn", "sessions", id.as_str()])));
            }
            for (name, slice) in &self.slices {
                for key in slice.keys() {
                    changes.push(Change::remove(path(&["attn", name, key])));
                }
            }
            self.own_data(&BTreeMap::new(), &mut changes);
            *self = Feed {
                profile: Some(profile.clone()),
                ..Feed::default()
            };
        }
        let mine: Vec<&Session> = (facts.sessions.iter())
            .filter(|s| in_profile(facts, s.profile_id.as_str()))
            .collect();
        let sessions_moved = at(&facts.sessions) != self.sessions_at;
        if sessions_moved || at(&facts.session_revisions) != self.revisions_at {
            self.revisions_at = at(&facts.session_revisions);
            let mut seen = HashSet::with_capacity(mine.len());
            for session in &mine {
                seen.insert(session.id.as_str());
                let revision = facts
                    .session_revisions
                    .of
                    .get(&session.id)
                    .copied()
                    .unwrap_or(0);
                if self.sessions.get(&session.id) != Some(&revision) {
                    self.sessions.insert(session.id.clone(), revision);
                    let value = serde_json::to_value(session).unwrap_or_default();
                    changes.push(Change::put(
                        path(&["attn", "sessions", session.id.as_str()]),
                        crate::scripts::data_of(&value),
                    ));
                }
            }
            self.sessions.retain(|id, _| {
                let kept = seen.contains(id.as_str());
                if !kept {
                    changes.push(Change::remove(path(&["attn", "sessions", id.as_str()])));
                }
                kept
            });
        }
        let current_desktop = facts.current_desktop().map(|d| d.id.clone());
        if sessions_moved
            || at(&facts.desktops) != self.desktops_at
            || at(&facts.crew) != self.crew_at
            || current_desktop != self.current_desktop
        {
            self.desktops_at = at(&facts.desktops);
            self.current_desktop = current_desktop;
            let (desktops, placements) = desktops_and_placements(facts, &mine);
            self.slice("desktops", desktops, &mut changes);
            self.slice("placements", placements, &mut changes);
        }
        let settings_moved = at(&facts.settings) != self.settings_at;
        if settings_moved || seen.home_open != self.home_open {
            self.home_open = seen.home_open;
            self.slice("app", app_data::app(facts, seen.home_open), &mut changes);
        }
        if settings_moved {
            self.settings_at = at(&facts.settings);
            let settings = (facts.settings.iter())
                .map(|(key, value)| (key.clone(), Data::from(value.as_str())))
                .collect();
            self.slice("settings", settings, &mut changes);
        }
        let reach_at = (
            at(&facts.sessions),
            at(&facts.outposts),
            facts.machine.connected,
        );
        if reach_at != self.reach_at {
            self.reach_at = reach_at;
            let machines = machines(facts, &mine);
            self.slice("machines", machines, &mut changes);
        }
        let asks_moved = sessions_moved || at(&facts.asks) != self.asks_at;
        if asks_moved {
            self.asks_at = at(&facts.asks);
            let open_asks = crate::asks::OpenAsks::of(facts);
            let asks = (mine.iter())
                .map(|s| (s.id.clone(), open_asks.of_session(s).count()))
                .filter(|(_, open)| *open > 0)
                .map(|(id, open)| {
                    (
                        id.into_inner(),
                        Data::Map(BTreeMap::from([(
                            "open".to_owned(),
                            Data::Integer(open as i64),
                        )])),
                    )
                })
                .collect();
            self.slice("open_asks", asks, &mut changes);
        }
        let garden_at = (at(&facts.garden), at(&facts.plots_read));
        if sessions_moved || garden_at != self.garden_at || self.plots_named != self.plots_fed {
            self.garden_at = garden_at;
            self.plots_fed.clone_from(&self.plots_named);
            let (seeds, beds) = seeds_and_beds(facts, &mine, &self.plots_named);
            self.slice("seeds", seeds, &mut changes);
            self.slice("beds", beds, &mut changes);
        }
        if sessions_moved {
            self.slice("runs", app_data::runs(facts, &mine), &mut changes);
        }
        let shown = (seen.on_screen, seen.tiles);
        if shown != self.shown {
            self.slice(
                "shown",
                app_data::shown(shown.0.as_deref(), &shown.1),
                &mut changes,
            );
            self.shown = shown;
        }
        if self.notifications.as_ref() != Some(&facts.notifications) {
            self.notifications = Some(facts.notifications.clone());
            let notifications = app_data::notifications(&facts.notifications);
            self.slice("notifications", notifications, &mut changes);
        }
        if self.drag.as_ref() != Some(&seen.drag) {
            self.slice("drag", app_data::drag(seen.drag.as_ref()), &mut changes);
            self.drag = Some(seen.drag);
        }
        if self.following != Some(seen.following) {
            self.following = Some(seen.following);
            self.slice("window", app_data::window(seen.following), &mut changes);
        }
        let asks_from = [
            at(&facts.sessions),
            at(&facts.asks),
            at(&facts.garden),
            at(&facts.harnesses),
            at(&facts.crew),
        ];
        if asks_from != self.asks_from {
            self.asks_from = asks_from;
            self.slice("asks", app_data::asks(facts), &mut changes);
            self.slice("waits", app_data::waits(facts), &mut changes);
            self.slice("chains", app_data::chains(facts, &mine), &mut changes);
        }
        let queue_from = (
            [
                at(&facts.sessions),
                at(&facts.asks),
                at(&facts.garden),
                at(&facts.settings),
                at(&facts.desktops),
                at(&facts.outposts),
                at(&facts.bots),
                at(&facts.automations),
                at(&facts.queue_order),
                at(&facts.harnesses),
            ],
            facts.machine.connected,
            seen.open_runs.clone(),
        );
        if queue_from != self.queue_from {
            self.queue_from = queue_from;
            self.slice("queue", app_data::queue(facts, seen.now_ms), &mut changes);
            let tree = app_data::queue_tree(facts, seen.open_runs, seen.now_ms);
            self.slice("queue_tree", tree, &mut changes);
        }
        if at(&facts.crew) != self.crew_at || self.chief != seen.chief {
            self.crew_at = at(&facts.crew);
            let crew = app_data::crew(facts, seen.chief.as_ref());
            self.slice("crew", crew, &mut changes);
            self.chief = seen.chief;
        }
        let automations_at = (at(&facts.automations), at(&facts.automation_versions));
        let automations_moved = automations_at != self.automations_at;
        self.automations_at = automations_at;
        let bots_on = crate::sidebar::bots::enabled(facts);
        let bots_at = (
            at(&facts.bots),
            at(&facts.bot_versions),
            at(&facts.bot_skills),
            at(&facts.bot_memory),
        );
        if asks_moved
            || automations_moved
            || bots_at != self.bots_at
            || bots_on != self.bots_enabled
        {
            self.bots_at = bots_at;
            self.bots_enabled = bots_on;
            self.slice("bots", app_data::bots(facts), &mut changes);
        }
        if asks_moved || at(&facts.bot_exchanges) != self.exchanges_at {
            self.exchanges_at = at(&facts.bot_exchanges);
            let exchanges = app_data::bot_exchanges(facts);
            self.slice("bot_exchanges", exchanges, &mut changes);
        }
        if self.bot_maker_at != Some(seen.bots.revision) {
            self.bot_maker_at = Some(seen.bots.revision);
            let maker = app_data::bot_maker(seen.bots.make.as_ref());
            self.slice("bot_maker", maker, &mut changes);
        }
        if automations_moved {
            self.slice("automations", app_data::automations(facts), &mut changes);
        }
        if let Some(chats) = seen.chats {
            self.slice("chats", chats, &mut changes);
        }
        if at(&facts.harnesses) != self.harnesses_at {
            self.harnesses_at = at(&facts.harnesses);
            self.slice("harnesses", app_data::harnesses(facts), &mut changes);
        }
        if at(&facts.phones) != self.phones_at {
            self.phones_at = at(&facts.phones);
            self.slice("phones", app_data::phones(facts), &mut changes);
        }
        if at(&facts.module_programs) != self.programs_at {
            self.programs_at = at(&facts.module_programs);
            self.slice("programs", app_data::programs(facts), &mut changes);
        }
        let pull_requests_at = (
            at(&facts.pull_requests),
            at(&facts.github),
            seen.merged.len(),
        );
        if pull_requests_at != self.pull_requests_at {
            self.pull_requests_at = pull_requests_at;
            self.slice(
                "pull_requests",
                app_data::pull_requests(facts, seen.merged),
                &mut changes,
            );
            self.slice(
                "pull_requests_meta",
                app_data::pull_requests_meta(facts),
                &mut changes,
            );
        }
        if at(seen.keymap) != self.keymap_at {
            self.keymap_at = at(seen.keymap);
            self.slice("keys", app_data::keys(seen.keymap), &mut changes);
        }
        if at(&facts.module_data) != self.module_data_at {
            self.module_data_at = at(&facts.module_data);
            self.own_data(&facts.module_data, &mut changes);
        }
        if std::mem::take(&mut self.found_seeds.moved) {
            self.slice("found_seeds", self.found_seeds.slice(), &mut changes);
        }
        if std::mem::take(&mut self.whole_seeds.moved) {
            self.slice("whole_seeds", self.whole_seeds.slice(), &mut changes);
        }
        self.sessions_at = at(&facts.sessions);
        changes
    }

    /// Feeds the data the home holds for each module under `[<module>, <name>, ...]`, compared map
    /// by map down to what differs and skipping every part whose pointer is unchanged, so a put
    /// of one message inside one chat reaches the screen as that message's change.
    fn own_data(&mut self, now: &BTreeMap<String, Arc<ModuleData>>, changes: &mut Vec<Change>) {
        let empty = Arc::new(ModuleData::default());
        let gone = (self.module_data.keys()).filter(|module| !now.contains_key(*module));
        for module in now.keys().chain(gone) {
            diff(
                &mut path(&[module]),
                self.module_data.get(module).unwrap_or(&empty),
                now.get(module).unwrap_or(&empty),
                changes,
            );
        }
        self.module_data = now.clone();
    }
}

fn diff(
    at: &mut Vec<String>,
    was: &Arc<ModuleData>,
    is: &Arc<ModuleData>,
    changes: &mut Vec<Change>,
) {
    if Arc::ptr_eq(was, is) {
        return;
    }
    let (ModuleData::Map(was), ModuleData::Map(is)) = (&**was, &**is) else {
        if was != is {
            changes.push(Change::put(at.clone(), data_of(is)));
        }
        return;
    };
    for (key, value) in is {
        match was.get(key) {
            Some(had) if Arc::ptr_eq(had, value) => {}
            Some(had) => {
                at.push(key.clone());
                diff(at, had, value, changes);
                at.pop();
            }
            None => {
                at.push(key.clone());
                changes.push(Change::put(at.clone(), data_of(value)));
                at.pop();
            }
        }
    }
    for key in was.keys().filter(|key| !is.contains_key(*key)) {
        at.push(key.clone());
        changes.push(Change::remove(at.clone()));
        at.pop();
    }
}

fn data_of(data: &ModuleData) -> Data {
    match data {
        ModuleData::Map(fields) => Data::Map(
            (fields.iter())
                .map(|(key, value)| (key.clone(), data_of(value)))
                .collect(),
        ),
        ModuleData::Value(value) => crate::scripts::data_of(value),
    }
}

fn desktops_and_placements(
    facts: &Facts,
    mine: &[&Session],
) -> (BTreeMap<String, Data>, BTreeMap<String, Data>) {
    let ours: Vec<&attn_client::Desktop> = (facts.desktops.iter())
        .filter(|d| in_profile(facts, d.profile_id.as_str()))
        .collect();
    let current = facts.current_desktop().map(|d| d.id.as_str());
    let listing = crate::sidebar::model::Listing::of(facts);
    let desktops = (ours.iter())
        .map(|d| {
            let fields = BTreeMap::from([
                ("order_key".to_owned(), Data::from(d.order_key.as_str())),
                (
                    "slot".to_owned(),
                    Data::Integer(d.shortcut_slot.filter(|s| *s > 0).unwrap_or(0)),
                ),
                (
                    "name".to_owned(),
                    Data::from(crate::sidebar::model::desktop_title(d, &facts.desktops)),
                ),
                ("id".to_owned(), Data::from(d.id.as_str())),
                (
                    "current".to_owned(),
                    Data::Bool(current == Some(d.id.as_str())),
                ),
                ("home".to_owned(), Data::Bool(d.is_home())),
                (
                    "empty".to_owned(),
                    Data::Bool(crate::desktop::holds_nothing(d)),
                ),
                (
                    "listed".to_owned(),
                    Data::Bool(listing.lists(d, current == Some(d.id.as_str()))),
                ),
            ]);
            (d.id.clone(), Data::Map(fields))
        })
        .collect();
    let desktop_of: HashMap<&str, &str> = (ours.iter())
        .flat_map(|d| {
            d.panes
                .iter()
                .map(|p| (p.session_id.as_str(), d.id.as_str()))
        })
        .collect();
    let mut order: HashMap<&str, i64> = HashMap::new();
    let placements = (mine.iter())
        .filter_map(|s| {
            let desktop = *desktop_of.get(s.id.as_str())?;
            let at = order.entry(desktop).or_default();
            *at += 1;
            let fields = BTreeMap::from([
                ("desktop".to_owned(), Data::from(desktop)),
                ("order".to_owned(), Data::Integer(*at)),
            ]);
            Some((s.id.as_str().to_owned(), Data::Map(fields)))
        })
        .collect();
    (desktops, placements)
}

fn answer_of(answer: &SeedAnswer) -> Data {
    let text = |value: &Option<String>| value.as_deref().map(Data::from);
    let fields = [
        ("question", Some(Data::from(answer.question.as_str()))),
        ("answer", Some(Data::from(answer.answer.as_str()))),
        ("by", text(&answer.answered_by)),
        ("reason", text(&answer.reason)),
        ("answered_at", Some(Data::from(answer.answered_at.as_str()))),
    ];
    Data::Map(
        (fields.into_iter())
            .filter_map(|(name, value)| Some((name.to_owned(), value?)))
            .collect(),
    )
}

fn seeds_and_beds(
    facts: &Facts,
    mine: &[&Session],
    named: &BTreeSet<String>,
) -> (BTreeMap<String, Data>, BTreeMap<String, Data>) {
    let selected = &facts.profiles.selected;
    let garden = facts.garden.of(selected);
    let staked: HashSet<&str> = (mine.iter()).filter_map(|s| s.seed_id.as_deref()).collect();
    let read: Vec<_> = (named.iter())
        .filter_map(|id| facts.plots_read.get(id))
        .collect();
    let answers = |seed: &str| {
        let given = (read.iter())
            .filter_map(|read| read.answers.as_ref())
            .find(|given| given.iter().any(|answer| answer.seed_id == seed))?;
        let given = given.iter().filter(|answer| answer.seed_id == seed);
        Some(Data::List(given.map(answer_of).collect()))
    };
    let result = |seed: &str| {
        let mut results = (read.iter())
            .filter_map(|read| read.results.as_ref())
            .flatten();
        let result = results.find(|result| result.seed_id == seed)?;
        let fields = [
            (
                "reader",
                result.reader.as_ref().map(attn_protocol::SessionID::as_str),
            ),
            ("told_at", result.told_at.as_deref()),
        ];
        let fields = (fields.into_iter())
            .filter_map(|(name, value)| Some((name.to_owned(), Data::from(value?))));
        Some(Data::Map(fields.collect()))
    };
    let plots = crate::garden::model::Plots::of(garden);
    let live = (named.iter()).flat_map(|id| plots.plot(id));
    let staked = (garden.iter()).filter(|seed| staked.contains(seed.id.as_str()));
    let seeds = (read.iter().flat_map(|read| &read.seeds))
        .chain(live.chain(staked).map(Arc::as_ref))
        .map(|seed| {
            let mut fields = found_seeds::fields_of(seed);
            let read = [("answers", answers(&seed.id)), ("result", result(&seed.id))];
            let read = read.into_iter();
            fields.extend(read.filter_map(|(name, value)| Some((name.to_owned(), value?))));
            (seed.id.clone(), Data::Map(fields))
        })
        .collect();
    let beds = (facts.garden.beds_of(selected).iter())
        .map(|bed| {
            let fields = BTreeMap::from([
                ("id".to_owned(), Data::from(bed.id.as_str())),
                ("name".to_owned(), Data::from(bed.name.as_str())),
                ("slug".to_owned(), Data::from(bed.slug.as_str())),
            ]);
            (bed.id.clone(), Data::Map(fields))
        })
        .collect();
    (seeds, beds)
}

fn machines(facts: &Facts, mine: &[&Session]) -> BTreeMap<String, Data> {
    let reachable = |host: Option<&str>| {
        let reach = !crate::outpost::reach(host, facts).offline();
        Data::Map(BTreeMap::from([(
            "reachable".to_owned(),
            Data::Bool(reach),
        )]))
    };
    let mut machines = BTreeMap::from([("local".to_owned(), reachable(None))]);
    for host in mine.iter().filter_map(|s| s.host.as_deref()) {
        if !machines.contains_key(host) {
            machines.insert(host.to_owned(), reachable(Some(host)));
        }
    }
    machines
}

fn apply(state: &State, changes: Vec<Change>, ran_attns: bool) -> bool {
    if changes.is_empty() {
        return false;
    }
    match ran_attns {
        true => state.scripts.apply_pressed(changes),
        false => state.scripts.apply(changes),
    }
    true
}

/// Gives screens what changed in the data they read, animated when one of attn's commands that a
/// screen ran made the change, and returns whether anything did.
pub(crate) fn feed(
    state: &mut State,
    vis: &crate::visibility::SurfaceVisibility,
    ran_attns: bool,
) -> bool {
    let bots = &state.facts.bots;
    let is_there = |id: &String| bots.iter().any(|bot| bot.id == *id);
    (state.modules.versions_asked).retain(|id, _| is_there(id));
    (state.modules.skills_asked).retain(|id, _| is_there(id));
    (state.modules.memory_asked).retain(|id, _| is_there(id));
    (state.modules.skill_changes_asked).retain(|change, _| is_there(&change.bot));
    if state.facts.profiles.selected.is_empty() {
        return false;
    }
    let at_home = crate::machine::Machines::of(&state.facts).on_app_machine(None);
    (state.scripts).let_files_out(at_home);
    let local_machine = if !state.facts.machine.id.is_empty() {
        state.facts.machine.id.as_str()
    } else if at_home {
        state.facts.home_machine_id.as_str()
    } else {
        ""
    };
    (state.scripts).set_local_machine(local_machine);
    let chats_global_key = (
        at(&state.facts.harnesses),
        at(&state.facts.settings),
        state.window.accounts.revision,
        crate::settings::catalogs_revision(state),
    );
    let next_inputs = app_data::chat_inputs(&state.facts);
    let profile_changed =
        state.modules.profile.as_deref() != Some(state.facts.profiles.selected.as_str());
    let chats = if profile_changed || chats_global_key != state.modules.chats_global_at {
        Some(app_data::chats(state))
    } else if next_inputs != state.modules.chats_inputs {
        let mut next = state
            .modules
            .slices
            .get("chats")
            .cloned()
            .unwrap_or_default();
        next.retain(|id, _| next_inputs.contains_key(id));
        for (id, input) in &next_inputs {
            if state.modules.chats_inputs.get(id) != Some(input)
                && let Some(session) = state
                    .facts
                    .sessions
                    .iter()
                    .find(|s| s.id.as_str() == id.as_str())
            {
                next.insert(id.clone(), app_data::chat_entry(state, session));
            }
        }
        Some(next)
    } else {
        None
    };
    ask_plots(state, vis);
    let seen = Seen {
        on_screen: state
            .window
            .on_screen(&state.facts)
            .map(attn_protocol::SessionID::into_inner),
        tiles: vis
            .bodies(&state.facts)
            .map(|(desktop, leaves)| {
                (desktop.panes.iter())
                    .filter(|pane| leaves.contains(&pane.pane_id))
                    .filter(|pane| !vis.unseen_leaves.contains(&pane.pane_id))
                    .map(|pane| pane.session_id.clone())
                    .collect()
            })
            .unwrap_or_default(),
        keymap: &state.keymap,
        now_ms: state.window.now_ms,
        drag: (state.window.desk.drag.as_ref()).and_then(|d| d.desktop_marks()),
        following: state.window.follow_next_turn,
        home_open: crate::home::shown(state),
        chats,
        chief: crate::chief::view(state),
        bots: &state.window.profile.bots,
        merged: &state.window.pull_requests.merged,
        open_runs: &state.window.open_runs,
    };
    let changes = state.modules.feed(&state.facts, seen);
    state.modules.chats_global_at = chats_global_key;
    state.modules.chats_inputs = next_inputs;
    state
        .module_starts
        .forget_moved(&state.facts.module_programs);
    if state.facts.phones.is_none()
        && !state.modules.phones_asked
        && crate::setting::on(&state.facts.settings, "phone_access_enabled")
    {
        state.modules.phones_asked = true;
        let _ = state.daemon.send(&attn_protocol::PhonesGetMessage::new());
    }
    ask_bot_versions(state, vis);
    ask_bot_skills(state, vis);
    ask_bot_memory(state, vis);
    if profile_changed {
        state.modules.exchanges_asked.clear();
    }
    ask_bot_exchanges(state, vis);
    if profile_changed {
        state.modules.automations_asked = None;
        state.modules.automation_versions_asked.clear();
    }
    ask_automations(state);
    ask_automation_versions(state, vis);
    ask_unlisted_asks(state, vis);
    let fed = apply(state, changes, ran_attns);
    let logos_at = {
        use std::hash::{Hash, Hasher};
        let mut h = std::hash::DefaultHasher::new();
        let on = crate::sidebar::logos(state);
        (on, state.logos.revision(), at(&state.facts.harnesses)).hash(&mut h);
        h.finish()
    };
    state.scripts.set_logos(logos_at, || {
        let terminal = crate::harness::catalog::TERMINAL.to_owned();
        if !crate::sidebar::logos(state) {
            return attn_tile::screen::Logos {
                terminal,
                ..Default::default()
            };
        }
        attn_tile::screen::Logos {
            of: (state.facts.harnesses.iter())
                .map(|h| (h.id.clone(), crate::harness::logo::of(state, &h.id)))
                .chain([(
                    crate::harness::catalog::TERMINAL.to_owned(),
                    crate::harness::logo::of(state, crate::harness::catalog::TERMINAL),
                )])
                .collect(),
            other: Some(crate::harness::logo::of(state, "")),
            terminal,
        }
    });
    (state.scripts).set_member_icons(at(&state.facts.crew) as u64, || {
        use crate::desktop::role_icon::MemberIcon;
        (state.facts.crew.iter())
            .map(|member| (member.id.clone(), MemberIcon::of(member)))
            .filter(|(_, icon)| !icon.is_default())
            .map(|(id, icon)| (id, icon.glyph(&state.pictures)))
            .collect()
    });
    (state.scripts).set_hour_cycle(crate::calendar::hour_cycle());
    state.scripts.set_now_ms(state.wall_ms());
    let second = state.wall_ms().div_euclid(1000);
    if Some(second) != state.modules.second {
        state.modules.second = Some(second);
        state.scripts.set_now(&crate::calendar::iso(second * 1000));
    }
    fed
}

/// What `named` finds in the subjects of the shown screens, in tiles and in chats.
fn named_by_subjects<T: Ord>(
    state: &State,
    vis: &crate::visibility::SurfaceVisibility,
    named: impl Fn(&serde_json::Value) -> Option<T>,
) -> BTreeSet<T> {
    let mut found: BTreeSet<T> = crate::chat::subjects_shown(state, vis)
        .filter_map(&named)
        .collect();
    if let Some((desktop, leaves)) = vis.bodies(&state.facts) {
        found.extend(
            module_tiles(&state.facts)
                .filter(|(key, _)| key.desktop == desktop.id && leaves.contains(&key.tile))
                .filter_map(|(_, params)| named(&tile_subject(params)?)),
        );
    }
    found
}

/// Asks the home for the profile's automations once, then again for each one it says changed.
fn ask_automations(state: &mut State) {
    let changed = state.facts.automations_changed;
    let definition_ids = match state.modules.automations_asked {
        Some(asked) if asked == changed => return,
        Some(asked) => Some(
            (state.facts.automation_changes.iter())
                .filter(|(_, at)| **at > asked)
                .map(|(id, _)| *id)
                .collect(),
        ),
        None => None,
    };
    let asked = state.daemon.send(&AutomationStatesGetMessage {
        definition_ids,
        ..AutomationStatesGetMessage::new()
    });
    if asked.is_ok() {
        state.modules.automations_asked = Some(changed);
    }
}

/// Asks the home for the kept versions of each automation a shown screen's subject names, and
/// again once the automation has a newer one.
fn ask_automation_versions(state: &mut State, vis: &crate::visibility::SurfaceVisibility) {
    for id in named_by_subjects(state, vis, automation_named) {
        let Some(revision) = state.facts.automations.get(&id).map(|a| a.revision) else {
            continue;
        };
        if state.modules.automation_versions_asked.get(&id) == Some(&revision) {
            continue;
        }
        let asked = state.daemon.send(&AutomationVersionsGetMessage {
            definition_id: id,
            ..AutomationVersionsGetMessage::new()
        });
        if asked.is_ok() {
            (state.modules.automation_versions_asked).insert(id, revision);
        }
    }
}

fn id_named(subject: &serde_json::Value, kind: &str) -> Option<String> {
    Some(subject.get(kind)?.as_str()?.to_owned())
}

/// The automation a screen's subject names, as `automation` or as `routine`.
pub(crate) fn automation_named(subject: &serde_json::Value) -> Option<i64> {
    (subject.get("automation").or_else(|| subject.get("routine")))?.as_i64()
}

/// Asks the home for each ask that a shown screen's subject or a card of a shown chat names
/// outside the listed asks, once for each time it left the list.
fn ask_unlisted_asks(state: &mut State, vis: &crate::visibility::SurfaceVisibility) {
    let facts = &state.facts;
    let listed = |id: &String| facts.asks.iter().any(|ask| ask.id == *id);
    state.modules.asks_asked.retain(|id| !listed(id));
    let mut unlisted = named_by_subjects(state, vis, |subject| id_named(subject, "ask"));
    unlisted.extend(crate::chat::asks_named(state, vis));
    unlisted.retain(|id| !listed(id) && !state.modules.asks_asked.contains(id));
    for ask_id in unlisted {
        let asked = state.daemon.send(&AskGetMessage {
            ask_id: ask_id.clone(),
            ..AskGetMessage::new()
        });
        if asked.is_ok() {
            state.modules.asks_asked.insert(ask_id);
        }
    }
}

/// Asks the home for the plot of each seed that a shown screen's subject names. It asks again once the garden shows
/// another seed of it, or one in another state, because the garden holds no closed seed, and once an agent of it, or
/// one that has yet to read what came of it, goes to another state.
fn ask_plots(state: &mut State, vis: &crate::visibility::SurfaceVisibility) {
    let named = named_by_subjects(state, vis, |subject| id_named(subject, "seed"));
    let seen = (at(&state.facts.garden), at(&state.facts.sessions));
    let moved = std::mem::replace(&mut state.modules.plots_seen, seen) != seen;
    if named == state.modules.plots_named
        && !moved
        && named.len() == state.modules.plots_asked.len()
    {
        return;
    }
    (state.modules.plots_asked).retain(|id, _| named.contains(id));
    let sessions: HashMap<&str, &Session> = (state.facts.sessions.iter())
        .map(|session| (session.id.as_str(), session))
        .collect();
    let at_work = |seed: &Seed| {
        let agent = sessions.get(seed.last_execution_id.as_ref()?.as_str())?;
        Some(agent.state.as_str()).filter(|state| *state != "idle")
    };
    let plots =
        crate::garden::model::Plots::of(state.facts.garden.of(&state.facts.profiles.selected));
    for id in &named {
        let mut hasher = std::hash::DefaultHasher::new();
        for seed in plots.plot(id) {
            (&seed.id, &seed.status, at_work(seed)).hash(&mut hasher);
        }
        if let Some(read) = state.facts.plots_read.get(id) {
            let readers = read.results.iter().flatten();
            let untold = readers.filter(|result| result.told_at.is_none());
            for reader in untold
                .filter_map(|result| result.reader.as_ref().map(attn_protocol::SessionID::as_str))
            {
                (sessions.get(reader))
                    .map(|reader| (&reader.state, &reader.turn_settled_at))
                    .hash(&mut hasher);
            }
            for state in read.seeds.iter().filter_map(at_work) {
                state.hash(&mut hasher);
            }
        }
        let shown = hasher.finish();
        if state.modules.plots_asked.get(id) == Some(&shown) {
            continue;
        }
        let asked = state.daemon.send(&GardenPlotGetMessage {
            seed_id: id.clone(),
            ..GardenPlotGetMessage::new()
        });
        if asked.is_ok() {
            state.modules.plots_asked.insert(id.clone(), shown);
        }
    }
    state.modules.plots_named = named;
}

/// Whether a screen was drawn first, or draws other asks, since this last said so.
pub(crate) fn asks_drawn_moved(state: &mut State) -> bool {
    let drawn = state.scripts.asks_by_screen();
    let moved = drawn != state.modules.asks_drawn;
    state.modules.asks_drawn = drawn;
    moved
}

/// Asks the home for the kept versions of each bot a shown screen's subject names, and again once
/// either text of the bot has changed.
fn ask_bot_versions(state: &mut State, vis: &crate::visibility::SurfaceVisibility) {
    if !crate::sidebar::bots::enabled(&state.facts) {
        return;
    }
    for id in named_by_subjects(state, vis, |subject| id_named(subject, "bot")) {
        let Some(bot) = state.facts.bots.iter().find(|bot| bot.id == id) else {
            continue;
        };
        let now = (bot.instructions_version, bot.description_version);
        if state.modules.versions_asked.get(&id) == Some(&now) {
            continue;
        }
        let asked = state.daemon.send(&BotVersionsGetMessage {
            bot: id.clone(),
            ..BotVersionsGetMessage::new()
        });
        if asked.is_ok() {
            state.modules.versions_asked.insert(id, now);
        }
    }
}

/// Asks the home for each exchange between bots that a shown screen's subject names, and again once a bot has changed.
fn ask_bot_exchanges(state: &mut State, vis: &crate::visibility::SurfaceVisibility) {
    let named = named_by_subjects(state, vis, |subject| id_named(subject, "exchange"));
    (state.modules.exchanges_asked).retain(|id, _| named.contains(id));
    let changed = state.facts.bots_changed;
    for exchange in named {
        if state.modules.exchanges_asked.get(&exchange) == Some(&changed) {
            continue;
        }
        let asked = state.daemon.send(&BotExchangesGetMessage {
            exchange: exchange.clone(),
            ..BotExchangesGetMessage::new()
        });
        if asked.is_ok() {
            state.modules.exchanges_asked.insert(exchange, changed);
        }
    }
}

/// The bot whose memory a screen reads: one that its subject names, for all of it or for one change.
fn bot_with_memory_named(subject: &serde_json::Value) -> Option<String> {
    let is_change = subject.get("what").is_some_and(|what| what == "memory");
    let all = bot_with_skills_named(subject);
    all.or_else(|| id_named(subject, "bot").filter(|_| is_change))
}

/// Asks the home for the memory of each bot that a shown screen reads it of, and again once it has changed.
fn ask_bot_memory(state: &mut State, vis: &crate::visibility::SurfaceVisibility) {
    if !crate::sidebar::bots::enabled(&state.facts) {
        return;
    }
    for bot in named_by_subjects(state, vis, bot_with_memory_named) {
        let now = state.facts.bots.iter().find(|b| b.id == bot);
        let Some(now) = now.map(|bot| bot.memory_version) else {
            continue;
        };
        if state.modules.memory_asked.get(&bot) == Some(&now) {
            continue;
        }
        let asked = state.daemon.send(&BotMemoryGetMessage {
            bot: bot.clone(),
            ..BotMemoryGetMessage::new()
        });
        if asked.is_ok() {
            state.modules.memory_asked.insert(bot, now);
        }
    }
}

/// The bot whose skills a screen reads: one that its subject names, unless that is about one change or a routine.
fn bot_with_skills_named(subject: &serde_json::Value) -> Option<String> {
    let names = |field| subject.get(field).is_some_and(|named| !named.is_null());
    id_named(subject, "bot").filter(|_| !names("what") && !names("routine"))
}

pub(crate) fn skill_change_named(subject: &serde_json::Value) -> Option<SkillChangeRef> {
    Some(SkillChangeRef {
        bot: id_named(subject, "bot")?,
        skill: id_named(subject, "skill")?,
        version: subject.get("version")?.as_i64()?,
    })
}

/// Asks the home for the skills and the changes of skills that shown screens' subjects name, and
/// again once a skill of the bot has changed.
fn ask_bot_skills(state: &mut State, vis: &crate::visibility::SurfaceVisibility) {
    if !crate::sidebar::bots::enabled(&state.facts) {
        return;
    }
    let changes_of = |state: &State, bot: &str| {
        let bot = state.facts.bots.iter().find(|b| b.id == bot);
        bot.map(|bot| bot.skills_version)
    };
    for bot in named_by_subjects(state, vis, bot_with_skills_named) {
        let Some(now) = changes_of(state, &bot) else {
            continue;
        };
        if state.modules.skills_asked.get(&bot) == Some(&now) {
            continue;
        }
        let asked = state.daemon.send(&BotSkillsGetMessage {
            bot: bot.clone(),
            ..BotSkillsGetMessage::new()
        });
        if asked.is_ok() {
            state.modules.skills_asked.insert(bot, now);
        }
    }
    for change in named_by_subjects(state, vis, skill_change_named) {
        let Some(now) = changes_of(state, &change.bot) else {
            continue;
        };
        if state.modules.skill_changes_asked.get(&change) == Some(&now) {
            continue;
        }
        let asked = state.daemon.send(&BotSkillChangeGetMessage {
            bot: change.bot.clone(),
            skill: change.skill.clone(),
            version: change.version,
            ..BotSkillChangeGetMessage::new()
        });
        if asked.is_ok() {
            state.modules.skill_changes_asked.insert(change, now);
        }
    }
}

/// Lets the automations and all that the screens in view name be asked for again on a new connection.
pub(crate) fn reconnected(state: &mut State) {
    state.modules.versions_asked.clear();
    state.modules.exchanges_asked.clear();
    state.modules.skills_asked.clear();
    state.modules.memory_asked.clear();
    state.modules.skill_changes_asked.clear();
    state.modules.automations_asked = None;
    state.modules.automation_versions_asked.clear();
    state.modules.asks_asked.clear();
    state.modules.plots_asked.clear();
    state.modules.found_seeds.reconnected();
    state.modules.whole_seeds.reconnected();
}

/// Lets go of this window's screens, for a window that closes or shows another tile.
pub(crate) fn forget_screens(state: &mut State) {
    state.scripts.forget(&HashSet::new());
}

fn until_of(until: &str, now_ms: i64) -> Option<String> {
    if let Some(choice) = snooze::CHOICES.into_iter().find(|c| c.id() == until) {
        return Some(crate::calendar::iso(choice.until(now_ms)));
    }
    crate::calendar::ms_of_rfc3339(until).map(|_| until.to_owned())
}

const SHOW_SCREEN: &str = "module.showScreen";

/// Whether a script ran one of attn's own commands, which changes at once what screens read.
pub(crate) fn runs_attns(called: &Called<TileKey>) -> bool {
    called.owner.is_none() && commands::is_attns(&called.command)
}

pub(crate) fn carry_out(state: &mut State, called: Called<TileKey>, tx: &mut Tx) {
    let Some(called) = state.module_pastes.hold(called) else {
        return;
    };
    let Called {
        tile,
        owner,
        command,
        args,
        write,
        agent,
        pressed,
        outcome,
    } = called;
    if let Some(change) = write {
        return change_data(state, &tile, change, outcome, tx);
    }
    if owner.as_deref() == Some(crate::surface::OWNER) {
        return crate::surface::act(state, &tile, command, &args, agent.as_deref(), outcome, tx);
    }
    if owner.is_none() && commands::is_attns(&command) {
        return commands::run(state, &tile, &command, &args, pressed, outcome, tx);
    }
    let Some(module) = owner.or_else(|| module_of(state, &tile)) else {
        return outcome.refused(format!(
            "attn.run(\"{command}\"): the screen's module is gone"
        ));
    };
    let run = RunModuleCommandMessage {
        args: match crate::scripts::value_of(&args) {
            serde_json::Value::Object(fields) => Some(fields.into_iter().collect()),
            _ => None,
        },
        command,
        module,
        tile: run_tile(state, &tile),
        ..RunModuleCommandMessage::new()
    };
    run_command(state, run, outcome, tx);
}

fn run_tile(state: &State, place: &TileKey) -> Option<ModuleRunTile> {
    let beside_an_ask = ask_screens(state).find(|(at, _)| at == place);
    let subject = beside_an_ask.and_then(|(_, params)| tile_subject(&params));
    let is_tile = || module_tiles(&state.facts).any(|(at, _)| at == *place);
    (subject.is_some() || is_tile()).then(|| ModuleRunTile {
        desktop_id: place.desktop.clone(),
        tile_id: place.tile.clone(),
        subject,
    })
}

fn show_desktop(state: &mut State, id: &str, tx: &mut Tx) -> Result<(), String> {
    let facts = &state.facts;
    if !(facts.desktops.iter()).any(|d| d.id == id && in_profile(facts, d.profile_id.as_str())) {
        return Err(format!("No desktop {id} in this profile"));
    }
    crate::sidebar::open_desktop(state, id, tx);
    Ok(())
}

fn module_of(state: &State, key: &TileKey) -> Option<String> {
    if key.desktop == SIDEBAR || key.desktop == DIALOG || in_title_bar(key) {
        return key
            .tile
            .split_once('/')
            .map(|(module, _)| module.to_owned());
    }
    opened_at(state, key).map(|screen| screen.module)
}

fn is_shipped_builtin(state: &State, key: &TileKey) -> bool {
    module_of(state, key)
        .and_then(|name| state.facts.modules.get(&name))
        .is_some_and(|source| source.built_in && source.version == 0)
}

/// Shows the screen `args.screen` of the module `args.module`, or of the screen's own module, in a
/// tile opened for `args.subject`.
fn show_screen(
    state: &mut State,
    key: &TileKey,
    args: &commands::Args,
    outcome: attn_tile::Outcome,
    tx: &mut Tx,
) {
    let Some(name) = args.text("screen") else {
        return outcome.refused(format!(
            "attn.run(\"{SHOW_SCREEN}\") needs screen, the name of the screen to show"
        ));
    };
    let module = match args.text("module") {
        Some(module) => module,
        None => match module_of(state, key) {
            Some(module) => module,
            None => {
                return outcome.refused(format!(
                    "attn.run(\"{SHOW_SCREEN}\"): the screen's module is gone"
                ));
            }
        },
    };
    let subject = (args.get("subject").filter(|s| !matches!(s, Data::Nil)))
        .map(|s| crate::scripts::value_of(s).to_string());
    match show_tile(state, &module, &name, subject.as_deref(), tx) {
        Ok(()) => outcome.ok(),
        Err(why) => outcome.refused(why),
    }
}

/// Puts a value into the screen's module's data, or removes one, at the home.
fn change_data(
    state: &mut State,
    key: &TileKey,
    change: Change,
    outcome: attn_tile::Outcome,
    tx: &mut Tx,
) {
    let Some(module) = module_of(state, key) else {
        let name = if change.value.is_some() {
            "store.put"
        } else {
            "store.remove"
        };
        return outcome.refused(format!("{name}: the screen's module is gone"));
    };
    let value = change.value.as_ref().map(crate::scripts::value_of);
    let profile_id = state.facts.profiles.selected.clone();
    let key = key.clone();
    state.ask(
        |request_id| ChangeModuleDataMessage {
            module,
            path: change.path,
            profile_id: attn_protocol::ProfileRef::new(profile_id),
            value,
            request_id: Some(request_id),
            ..ChangeModuleDataMessage::new()
        },
        move |state, answer, tx| {
            match answer.parse::<ChangeModuleDataResultEvent>() {
                Some(ChangeModuleDataResultEvent { success: true, .. }) => outcome.ok(),
                Some(ChangeModuleDataResultEvent { error, .. }) => {
                    outcome.refused(error.unwrap_or_default())
                }
                None => drop(outcome),
            }
            crate::focus::apply_pending_script_focus(state, &key, tx);
        },
        tx,
    );
}

/// How a module's command ended on the home.
enum Ended {
    Ok(Option<serde_json::Value>),
    Refused(String),
    Unknown(Option<String>),
    /// The home gave no answer.
    Lost(String),
}

/// Runs a module's own command on the home for a screen's `attn.run` or for the action of a node of
/// the surface a module owns.
fn run_command(
    state: &mut State,
    run: RunModuleCommandMessage,
    mut outcome: attn_tile::Outcome,
    tx: &mut Tx,
) {
    let run_id = state.next_request_id();
    outcome.run(&run_id);
    let run = RunModuleCommandMessage { run_id, ..run };
    ask_home(
        state,
        run,
        move |_, ended, _| match ended {
            Ended::Ok(Some(result)) => outcome.answered(crate::scripts::data_of(&result)),
            Ended::Ok(None) => outcome.ok(),
            Ended::Refused(why) => outcome.refused(why),
            Ended::Unknown(why) => outcome.unknown(why),
            Ended::Lost(_) => drop(outcome),
        },
        tx,
    );
}

/// Runs a module's command of the selected profile on the home, which answers with how it ended.
fn ask_home(
    state: &mut State,
    run: RunModuleCommandMessage,
    then: impl FnOnce(&mut State, Ended, &mut Tx) + 'static,
    tx: &mut Tx,
) {
    let profile_id = state.facts.profiles.selected.clone();
    state.ask(
        |request_id| RunModuleCommandMessage {
            profile_id: attn_protocol::ProfileRef::new(profile_id),
            request_id: Some(request_id),
            ..run
        },
        move |state, answer, tx| {
            let ended = match answer.parse::<RunModuleCommandResultEvent>() {
                Some(RunModuleCommandResultEvent {
                    result: Some(run), ..
                }) => match run.outcome {
                    attn_protocol::ModuleCommandOutcome::Ok => Ended::Ok(run.result),
                    attn_protocol::ModuleCommandOutcome::Refused => {
                        Ended::Refused(run.reason.unwrap_or_default())
                    }
                    attn_protocol::ModuleCommandOutcome::Unknown
                    | attn_protocol::ModuleCommandOutcome::Unrecognized(_) => {
                        Ended::Unknown(run.reason)
                    }
                },
                Some(RunModuleCommandResultEvent {
                    success: false,
                    error,
                    ..
                }) => Ended::Refused(error.unwrap_or_default()),
                _ => Ended::Lost(answer.outcome().err().unwrap_or_default()),
            };
            then(state, ended, tx);
        },
        tx,
    );
}

pub(crate) fn step(state: &mut State, action: &crate::Action, tx: &mut Tx) -> Option<bool> {
    let by = match action {
        crate::Action::SessionPrev => -1,
        crate::Action::SessionNext => 1,
        _ => return None,
    };
    if !actions::queue_flow(state) {
        return None;
    }
    let screen = sidebar_screen(&state.facts)?;
    let order = state.scripts.order(&sidebar_key(&screen))?;
    let reachable: Vec<&str> = (order.iter())
        .map(String::as_str)
        .filter(|id| {
            (state.facts.sessions.iter())
                .find(|s| s.id.as_str() == *id)
                .is_some_and(|s| !crate::outpost::offline(s, &state.facts))
        })
        .collect();
    let n = reachable.len() as isize;
    if n == 0 {
        return Some(false);
    }
    let on_screen = state.window.on_screen(&state.facts);
    let next = match reachable
        .iter()
        .position(|id| Some(*id) == on_screen.as_ref().map(attn_protocol::SessionID::as_str))
    {
        None if by > 0 => 0,
        None => n - 1,
        Some(at) => (at as isize + by).rem_euclid(n),
    };
    let id = attn_protocol::SessionID::new(reachable[next as usize]);
    crate::sidebar::open_agent(state, &id, tx);
    Some(true)
}

/// Goes to the tile of this desktop that shows the screen `module`/`name` opened for `subject`,
/// JSON text, or docks one: each subject has a tile of its own.
pub(crate) fn show_tile(
    state: &mut State,
    module: &str,
    name: &str,
    subject: Option<&str>,
    tx: &mut Tx,
) -> Result<(), String> {
    show_tile_beside(state, module, name, subject, None, None, tx).map(|_| ())
}

/// What a screen hears as its exported `action(name, args)`.
#[derive(Clone)]
pub(crate) struct ScreenAction {
    pub(crate) name: String,
    pub(crate) args: BTreeMap<String, serde_json::Value>,
}

impl ScreenAction {
    pub(crate) fn without_args(name: &str) -> ScreenAction {
        ScreenAction {
            name: name.to_owned(),
            args: BTreeMap::new(),
        }
    }

    fn hand(&self, state: &State, place: &TileKey, tx: &mut Tx) -> bool {
        let args =
            (self.args.iter()).map(|(arg, value)| (arg.clone(), crate::scripts::data_of(value)));
        let args = Data::Map(args.collect());
        state.scripts.act(place, &self.name, args, tx)
    }
}

/// What a tile's screen is to hear once it runs in this window.
#[derive(Clone)]
pub(crate) struct AwaitedAction {
    place: TileKey,
    action: ScreenAction,
}

/// Hands the action this window awaits to its screen, once that runs here.
pub(crate) fn hand_awaited_action(state: &mut State, tx: &mut Tx) {
    if let Some(awaited) = (state.awaited_action).take_if(|a| state.scripts.runs(&a.place)) {
        awaited.action.hand(state, &awaited.place, tx);
    }
}

/// Shows the screen as [`show_tile`] does, docked `beside` a leaf of a desktop when it is not open
/// there yet, and hands it `action`.
pub(crate) fn show_tile_beside(
    state: &mut State,
    module: &str,
    name: &str,
    subject: Option<&str>,
    beside: Option<(String, String)>,
    action: Option<ScreenAction>,
    tx: &mut Tx,
) -> Result<TileKey, String> {
    let named = format!("{module}/{name}");
    let screen = (screen(&state.facts, &named).filter(Screen::opens_in_a_tile))
        .ok_or_else(|| format!("No module screen {named} opens in a tile in this profile"))?;
    let subject: Option<serde_json::Value> = subject
        .map(|text| serde_json::from_str(text).map_err(|e| format!("The subject is not JSON: {e}")))
        .transpose()?;
    let (desktop, anchor) = match beside {
        Some((desktop_id, anchor_id)) => {
            let desktop = state
                .facts
                .desktops
                .iter()
                .find(|d| d.id == desktop_id)
                .ok_or("No desktop shows, to put the screen's tile on")?;
            (desktop, Some(anchor_id))
        }
        None => (
            state
                .facts
                .current_desktop()
                .ok_or("No desktop shows, to put the screen's tile on")?,
            None,
        ),
    };
    let shown = (desktop.leaves().into_iter())
        .find(|leaf| {
            leaf.tile().is_some_and(|(kind, p)| {
                kind == KIND
                    && tile_screen(&state.facts, p).is_ok_and(|s| s.named() == screen.named())
                    && tile_subject(p) == subject
            })
        })
        .map(|leaf| leaf.id.clone());
    let mut params = serde_json::json!({ "module": screen.module, "screen": screen.name });
    let mut tile = format!("tile-module-{}-{}", screen.module, screen.name);
    if let Some(subject) = subject {
        use std::hash::{Hash, Hasher};
        let mut h = std::hash::DefaultHasher::new();
        subject.to_string().hash(&mut h);
        tile = format!("{tile}-{:016x}", h.finish());
        params["subject"] = subject;
    }
    let docked = crate::desktop::Docked {
        desktop: desktop.id.clone(),
        anchor,
        tile,
        kind: KIND,
        params: params.to_string(),
        refused: "Could not show the screen",
    };
    let at = TileKey {
        desktop: docked.desktop.clone(),
        tile: shown.clone().unwrap_or_else(|| docked.tile.clone()),
    };
    let awaited = action.map(|action| AwaitedAction {
        place: at.clone(),
        action,
    });
    if awaited.is_some() && crate::desktop::is_popped(state, &at.desktop, &at.tile) {
        let there = awaited.clone();
        let hears = move |state: &mut State, _: &mut Tx| state.awaited_action = there;
        let windows = &state.window.desk.windows;
        if windows.focus_window(&at.desktop, &at.tile, Box::new(hears)) {
            return Ok(at);
        }
    }
    state.awaited_action = awaited;
    crate::desktop::show_or_dock(state, shown, docked, tx);
    Ok(at)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn changed(feed: &mut Feed, data: &BTreeMap<String, Arc<ModuleData>>) -> Vec<Change> {
        let facts = Facts {
            module_data: Arc::new(data.clone()),
            ..Facts::default()
        };
        let mut changes = Vec::new();
        feed.own_data(&facts.module_data, &mut changes);
        changes
    }

    fn at(path: &str) -> Vec<String> {
        path.split('/').map(str::to_owned).collect()
    }

    #[test]
    fn each_change_to_a_modules_data_reaches_the_screen_as_the_narrowest_path_that_differs() {
        let mut feed = Feed::default();
        let mut data = BTreeMap::new();
        let first = json!({"todo": {"a": {"title": "Buy milk"}}, "done": {}});
        data.insert("tasks".to_owned(), Arc::new(ModuleData::of(first.clone())));
        assert_eq!(
            changed(&mut feed, &data),
            vec![
                Change::put(at("tasks/done"), crate::scripts::data_of(&first["done"])),
                Change::put(at("tasks/todo"), crate::scripts::data_of(&first["todo"])),
            ],
            "a module's first data arrives name by name"
        );

        let steps: Vec<(&str, &str, Option<serde_json::Value>, Vec<Change>)> = vec![
            (
                "a field inside one item",
                "todo/a/title",
                Some(json!("Buy oat milk")),
                vec![Change::put(
                    at("tasks/todo/a/title"),
                    Data::String("Buy oat milk".into()),
                )],
            ),
            (
                "a new item",
                "todo/b",
                Some(json!({"title": "Call Ada"})),
                vec![Change::put(
                    at("tasks/todo/b"),
                    crate::scripts::data_of(&json!({"title": "Call Ada"})),
                )],
            ),
            (
                "a removed item",
                "todo/a",
                None,
                vec![Change::remove(at("tasks/todo/a"))],
            ),
            (
                "a remove of what is not there",
                "todo/gone/title",
                None,
                vec![],
            ),
            (
                "a map replaced by a value",
                "done",
                Some(json!(3)),
                vec![Change::put(at("tasks/done"), Data::Integer(3))],
            ),
            (
                "a value replaced by a map",
                "done/b",
                Some(json!({"at": "now"})),
                vec![Change::put(
                    at("tasks/done"),
                    crate::scripts::data_of(&json!({"b": {"at": "now"}})),
                )],
            ),
            (
                "a removed name",
                "done",
                None,
                vec![Change::remove(at("tasks/done"))],
            ),
        ];
        for (what, path, value, want) in steps {
            Arc::make_mut(data.get_mut("tasks").unwrap()).change(&at(path), value);
            assert_eq!(changed(&mut feed, &data), want, "{what}");
        }

        data.remove("tasks");
        assert_eq!(
            changed(&mut feed, &data),
            vec![Change::remove(at("tasks/todo"))],
            "a removed module"
        );
    }
}
