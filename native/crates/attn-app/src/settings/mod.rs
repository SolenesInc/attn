//! The settings dialog: its pages, its search and the autosave that keeps each change.

mod agents;
mod analytics;
pub(crate) mod appearance;
pub(crate) mod autosave;
mod background;
mod brout;
mod bus;
mod catalogs;
pub(crate) mod chat;
mod costs;
mod delegation;
mod desktop;
mod experimental;
mod github;
mod skills;

pub(crate) use brout::STATE as BROUT_STATE;
pub(crate) use catalogs::discover_at as discover_models_at;
pub(crate) use desktop::{EDITOR, EDITOR_IN_TERMINAL};
pub(crate) use plugins::source_chosen as plugin_source_chosen;
mod controls;
pub(crate) mod harnesses;
mod hygiene;
pub(crate) mod machines;
mod models;
mod phone_rules;
pub(crate) mod phones;
mod plugins;
pub(crate) mod route;
mod sections;
mod senders;
mod tasks;
mod updates;
mod view;

use attn_client::Slices;
use rune::{TextEdit, Tx};

use crate::State;
use crate::action::Action;
use crate::shell::Layer;
pub(crate) use analytics::long_ago;
pub(crate) use appearance::{MAX_SCALE as LARGEST_TEXT_SCALE, garden_scale, text_scale};
pub(crate) use route::{
    EffortMode, Route, RouteHarness, Rules, Target as RouteTarget, view as route_view,
};
pub(crate) use sections::Section;
pub(crate) use updates::updatable;
pub(crate) use view::dialog;

/// A route chip outside the dialog, such as a crew member's launch settings, with its parts
/// labelled.
pub(crate) fn route_chip(
    state: &State,
    t: &attn_ui::Tokens,
    target: RouteTarget,
    label: &str,
) -> rune::El {
    route::field_chip(state, t, target, label)
}

/// The models `harness` offers in a session of `kind` on `host`, once discovered; the empty
/// host is the home.
pub(crate) fn discovered_models<'a>(
    state: &'a State,
    host: &str,
    harness: &str,
    kind: &'static str,
    discovery: bool,
) -> &'a [attn_protocol::HarnessModel] {
    catalogs::at(state, host, false, harness, kind, discovery)
        .catalog
        .map_or(&[], |c| c.models.as_slice())
}

/// The model picker a route chip outside the dialog opened.
pub(crate) fn route_overlay(
    state: &State,
    t: &attn_ui::Tokens,
    scale: f32,
    layers: &mut Vec<rune::El>,
) {
    route::overlay(state, t, scale, layers);
}

/// Opens the model picker over the window for `target`, or closes it when it is open on it;
/// closing it gives the keyboard to `opener`.
pub(crate) fn open_route_picker(
    state: &mut State,
    target: RouteTarget,
    opener: String,
    tx: &mut Tx,
) {
    route::toggle(state, target, opener, tx);
}

/// Opens the picker of `target` on `harness`; closing it gives the keyboard to `opener`, else
/// to what holds it now.
pub(crate) fn open_route_picker_on(
    state: &mut State,
    target: RouteTarget,
    harness: &str,
    opener: Option<String>,
    tx: &mut Tx,
) {
    route::open(state, target, (Some(harness), opener), tx);
}

/// Opens the model picker over the window for `target` on its effort column, or closes it when
/// already open on `target`; closing it gives the keyboard to `opener`.
pub(crate) fn open_route_picker_effort(
    state: &mut State,
    target: RouteTarget,
    opener: String,
    tx: &mut Tx,
) {
    route::open_effort(state, target, opener, tx);
}

pub(crate) fn close_route_picker(state: &mut State, tx: &mut Tx) {
    if state.window.settings.route_picker.is_some() {
        route::close(state, tx);
    }
}

/// While the crew panel shows: discovers the models of its route chip and open picker.
pub(crate) fn crew_poll(state: &mut State, tx: &mut Tx) -> bool {
    let wanted = crate::crew::selected(state)
        .map(|m| m.id.clone())
        .and_then(|member| {
            let (value, rules) = crate::crew::launch::route(state, &member)?;
            let harness = if value.harness.is_empty() {
                rules.inherited.clone()?.harness
            } else {
                value.harness
            };
            let h = rules.harnesses.iter().find(|h| h.id == harness)?;
            Some((h.id.clone(), h.discovery))
        });
    route::discover_wanted(state, false, wanted.into_iter().collect(), tx)
}

/// While the Chief's setup shows: discovers the models of `wanted`.
pub(crate) fn chief_poll(state: &mut State, wanted: Option<(String, bool)>, tx: &mut Tx) -> bool {
    route::discover_wanted(state, false, wanted.into_iter().collect(), tx)
}

/// Asks `harness` for its models again.
pub(crate) fn rediscover_models(state: &mut State, harness: &str, tx: &mut Tx) {
    catalogs::discover(state, false, harness, true, tx);
}

/// The text fields the dialog shows, each the daemon setting it edits, and whether its value
/// goes to the daemon trimmed.
const TEXT_FIELDS: &[(&str, bool)] = &[
    (appearance::NARROWEST_TILE_COLS, true),
    (crate::sidebar::width::SETTING, true),
    (desktop::EDITOR, false),
    (desktop::PROJECTS_DIRECTORY, false),
    (desktop::NOTEBOOK_ROOT, false),
    (hygiene::AUTO_SETTLE_ARM, true),
    (hygiene::AUTO_SETTLE_COUNTDOWN, true),
];

/// The dialog's page, search and edits. They outlast the dialog closing while the app runs.
#[derive(Default)]
pub(crate) struct Dialog {
    pub(crate) section: Section,
    pub(crate) search: TextEdit,
    pub(crate) autosave: autosave::Autosave,
    anchors: controls::Anchors,
    tasks: tasks::Tasks,
    analytics: analytics::Analytics,
    updates: updates::Updates,
    bus: bus::Bus,
    plugins: plugins::Plugins,
    hygiene: hygiene::Hygiene,
    background: background::Background,
    agents: agents::Agents,
    harnesses: harnesses::Harnesses,
    catalogs: catalogs::Catalogs,
    delegation: delegation::Delegation,
    machines: machines::Machines,
    phones: phones::Phones,
    senders: senders::Senders,
    costs: costs::Costs,
    brout: brout::Brout,
    chat: chat::Chat,
    pub(crate) route_picker: Option<route::Picker>,
    /// Whether what the page lists changed since it was last brought up to date: the
    /// settings, plugins, harnesses or connection, or the page itself.
    stale: bool,
    /// What waits for the fields to land: the dialog closing, or another page.
    after_flush: Option<Leave>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Leave {
    Close,
    Show(Section),
}

/// The page's scrolling body.
pub(crate) const BODY: &str = "settings.body";

/// The key of the input that edits `setting`; the Field around it is `{key}.field`.
pub(crate) fn field_key(setting: &str) -> String {
    format!("settings.setting.{setting}")
}

/// The key of the field that edits `part` of the setting `setting`, for a setting several fields
/// edit together.
pub(crate) fn part_field_key(setting: &str, part: &str) -> String {
    format!("settings.setting.{setting}#{part}")
}

/// The fields the page shows besides the dialog's own, each with how it reads and saves.
fn page_fields(state: &State) -> Vec<(String, autosave::Codec)> {
    match state.window.settings.section {
        Section::Agents => agents::fields(state),
        Section::Chat => chat::fields(state),
        Section::BackgroundAgents => background::fields(),
        Section::Models => models::fields(),
        _ => Vec::new(),
    }
}

/// Follows the fields the page shows, before it first draws them; whether one is new.
fn ensure_page_fields(state: &mut State) -> bool {
    let mut added = false;
    for (key, codec) in page_fields(state) {
        let fields = &mut state.window.settings.autosave;
        added |= fields.field(&key).is_none();
        fields.ensure(&key, &crate::machine::settings(&state.facts), codec);
    }
    added
}

/// Brings the page up to what it lists: its fields, the drafts its own fields show, the
/// harnesses and the model catalogs. Runs once each time one of them changed.
fn refresh(state: &mut State, tx: &mut Tx) -> bool {
    if !state
        .window
        .settings
        .section
        .item()
        .shown(&state.facts.settings)
    {
        go(state, Leave::Show(Section::Agents), tx);
    }
    let mut shown = ensure_page_fields(state);
    shown |= background::follow(state);
    shown |= agents::follow(state);
    chat::follow(state, tx);
    shown | harnesses::ensure(state, tx) | discover(state, tx)
}

/// Discovers the models of the harnesses chips outside the dialog show.
pub(crate) fn discover_routes(state: &mut State, targets: &[RouteTarget], tx: &mut Tx) -> bool {
    let wanted: Vec<(String, bool, String, &'static str)> = targets
        .iter()
        .filter_map(|target| route::wanted_at(state, target))
        .collect();
    let mut asked = false;
    for (host, machine, harness, kind) in wanted {
        asked |= catalogs::discover_at(state, &host, machine, &harness, kind, false, tx);
    }
    asked | route::discover_wanted(state, false, Vec::new(), tx)
}

/// Has the page brought up to date before the next frame.
fn invalidate(state: &mut State) {
    state.window.settings.stale = true;
}

pub(crate) fn is_open(state: &State) -> bool {
    state.window.layer == Some(Layer::Settings)
}

/// ⌘, opens the dialog, and closes it when it is open.
pub(crate) fn toggle(state: &mut State, tx: &mut Tx) {
    if is_open(state) {
        close(state, tx);
    } else {
        let section = state.window.settings.section;
        open(state, section, tx);
    }
}

pub(crate) fn open(state: &mut State, section: Section, tx: &mut Tx) {
    crate::chief::dismiss(state, false, tx);
    state.window.settings.section = section;
    let settings = crate::machine::settings(&state.facts).into_owned();
    for (key, trim) in TEXT_FIELDS {
        let codec = if *trim {
            autosave::TRIMMED
        } else {
            autosave::PLAIN
        };
        state.window.settings.autosave.ensure(key, &settings, codec);
    }
    ensure_page_fields(state);
    invalidate(state);
    harnesses::opened(state);
    state.window.settings.after_flush = None;
    hygiene::forget(state);
    state.window.layer = Some(Layer::Settings);
    plugins::open(state, tx);
    arrive(state, tx);
}

/// Records the page just shown, and reads what it lists from the daemon.
fn arrive(state: &mut State, tx: &mut Tx) {
    let section = state.window.settings.section.id();
    crate::app_actions::record(state, "settings_section", &[("section", section.into())]);
    tasks::arrive(state, tx);
    bus::arrive(state, tx);
    analytics::arrive(state, tx);
    updates::arrive(state);
    delegation::arrive(state, tx);
    machines::arrive(state);
    phones::arrive(state);
    senders::arrive(state);
    costs::arrive(state, tx);
}

/// Closes the dialog once every field has landed; a refused field keeps it open, showing why.
pub(crate) fn close(state: &mut State, tx: &mut Tx) {
    leave(state, Leave::Close, tx);
}

pub(crate) fn select(state: &mut State, section: Section, tx: &mut Tx) {
    leave(state, Leave::Show(section), tx);
}

fn leave(state: &mut State, to: Leave, tx: &mut Tx) {
    if !state.window.settings.autosave.needs_flush() {
        go(state, to, tx);
        return;
    }
    state.window.settings.after_flush = Some(to);
    autosave::flush(state, tx);
    flushed(state, tx);
}

/// Goes where the dialog was asked to once the fields it flushed have landed, unless one was
/// refused: then it stays where it is, and the refusal shows.
pub(crate) fn flushed(state: &mut State, tx: &mut Tx) {
    let dialog = &state.window.settings;
    if dialog.autosave.saving() {
        return;
    }
    let Some(to) = state.window.settings.after_flush.take() else {
        return;
    };
    let dialog = &state.window.settings;
    let refused = dialog
        .autosave
        .refusals()
        .next()
        .map(|(key, _)| dialog.anchors.focus(key));
    match refused {
        Some(focus) => tx.focus(focus, false),
        None => go(state, to, tx),
    }
}

fn go(state: &mut State, to: Leave, tx: &mut Tx) {
    go_to(state, to, tx);
    crate::accounts::end_unasked(state, tx);
}

fn go_to(state: &mut State, to: Leave, tx: &mut Tx) {
    match to {
        Leave::Close => {
            brout::forget(state);
            chat::forget(state);
            if is_open(state) {
                state.window.settings.route_picker = None;
                state.window.layer = None;
                crate::picker::refocus_inline(state, tx);
            }
        }
        Leave::Show(section) if section != state.window.settings.section => {
            state.window.settings.section = section;
            state.window.settings.route_picker = None;
            brout::forget(state);
            chat::forget(state);
            ensure_page_fields(state);
            invalidate(state);
            arrive(state, tx);
        }
        Leave::Show(_) => {}
    }
}

/// Forgets the unmutes the lost connection may have dropped, so their rows show again.
pub(crate) fn disconnected(state: &mut State) {
    hygiene::forget(state);
}

/// Takes the daemon's settings into the fields the user has not changed, and reads the tasks
/// again when they changed under the Task runner page.
pub(crate) fn follow(state: &mut State, changed: Slices, home_closed: bool, tx: &mut Tx) {
    let listed = Slices::SETTINGS
        | Slices::HARNESSES
        | Slices::PLUGINS
        | Slices::DELEGATION
        | Slices::CONNECTION;
    if changed.intersects(listed) {
        invalidate(state);
    }
    if changed.intersects(Slices::HARNESSES) {
        harnesses::follow_catalog(state);
    }
    let settings = crate::machine::settings(&state.facts);
    state.window.settings.autosave.sync(&settings);
    catalogs::follow(state);
    tasks::follow(state, tx);
    machines::follow(state, changed, home_closed, tx);
    chat::follow(state, tx);
    phones::follow(state, changed);
}

/// Before each frame: reads the event bus when its refresh is due, forgets unmutes the daemon
/// has taken, cancels pairing codes the Phones page left, and lets Saved marks go; whether one
/// went.
pub(crate) fn poll(state: &mut State, now: f64, tx: &mut Tx) -> bool {
    hygiene::poll(state);
    phones::poll(state, tx);
    route::follow_layer(state, tx);
    route::follow_move(state, tx);
    let mut shown = false;
    if is_open(state) && std::mem::take(&mut state.window.settings.stale) {
        shown |= refresh(state, tx);
    }
    bus::poll(state, now, tx);
    let plugin_marks_went = plugins::poll(state, now);
    state.window.settings.autosave.expire(now) | plugin_marks_went | shown
}

/// Discovers the models the page's route fields and the open picker show.
fn discover(state: &mut State, tx: &mut Tx) -> bool {
    if state.window.settings.section == Section::Chat {
        return discover_routes(state, &[chat::target()], tx);
    }
    if state.window.settings.section == Section::Models {
        return models::discover(state, tx);
    }
    let (machine, wanted) = match state.window.settings.section {
        Section::Agents => (false, agents::wanted(state)),
        Section::BackgroundAgents => (true, background::wanted(state)),
        Section::Delegation => (true, delegation::wanted(state)),
        _ => (false, Vec::new()),
    };
    route::discover_wanted(state, machine, wanted, tx)
}

/// Runs the settings actions a key or the palette can ask for.
pub(crate) fn dispatch(state: &mut State, action: &Action, tx: &mut Tx) -> bool {
    match action {
        Action::UiOpenSettings => toggle(state, tx),
        Action::UiIncreaseFontSize | Action::UiDecreaseFontSize | Action::UiResetFontSize => {
            appearance::step_ui_scale(state, action, tx)
        }
        _ => return false,
    }
    true
}

/// The dialog as the automation `state` reports it: whether it is open, its page and its
/// search.
pub(crate) fn automation_state(state: &State) -> serde_json::Value {
    let dialog = &state.window.settings;
    serde_json::json!({
        "open": is_open(state),
        "activeSection": dialog.section.id(),
        "search": dialog.search.text,
        "saving": dialog.autosave.saving(),
        "refusals": dialog.autosave.refusals().map(|(k, r)| serde_json::json!({"key": k, "reason": r})).collect::<Vec<_>>(),
    })
}

/// The kit the settings pages build their rune-kit controls with: primary actions in `primary`,
/// where the rest of the app paints them in `brand`.
pub(in crate::settings) fn kit(t: &attn_ui::Tokens) -> &'static rune_kit::Kit {
    attn_ui::kit(&attn_ui::Tokens {
        brand: t.primary,
        ..*t
    })
}
