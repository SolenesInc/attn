mod agents;
mod analytics;
pub(crate) mod appearance;
mod approvals;
pub(crate) mod autosave;
mod background;
mod brout;
mod browser;
mod bus;
pub(crate) mod catalogs;
pub(crate) mod chat;
mod chrome;
mod costs;
mod delegation;
mod desktop;
mod experimental;
mod extensions;
mod github;
mod history;
mod permissions;
mod skills;

pub(crate) use brout::ENDPOINT_STATE as BROUT_ENDPOINT_STATE;
pub(crate) use brout::STATE as BROUT_STATE;
pub(crate) use catalogs::{discover_at as discover_models_at, follow as follow_catalogs};
pub(crate) use desktop::{EDITOR, EDITOR_IN_TERMINAL};
pub(crate) use plugins::source_chosen as plugin_source_chosen;
mod controls;
pub(crate) mod harnesses;
mod hygiene;
mod instructions;
pub(crate) mod machines;
mod models;
mod openers;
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

pub(crate) fn route_chip(
    state: &State,
    t: &attn_ui::Tokens,
    target: RouteTarget,
    label: &str,
) -> rune::El {
    route::field_chip(state, t, target, label)
}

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

pub(crate) fn route_overlay(
    state: &State,
    t: &attn_ui::Tokens,
    scale: f32,
    layers: &mut Vec<rune::El>,
) {
    route::overlay(state, t, scale, layers);
}

pub(crate) fn open_route_picker(
    state: &mut State,
    target: RouteTarget,
    opener: String,
    tx: &mut Tx,
) {
    route::toggle(state, target, opener, tx);
}

pub(crate) fn open_route_picker_at(
    state: &mut State,
    target: RouteTarget,
    anchor: Option<String>,
    opener: Option<String>,
    tx: &mut Tx,
) {
    route::toggle_at(state, target, anchor, opener, tx);
}

pub(crate) fn open_route_picker_on(
    state: &mut State,
    target: RouteTarget,
    harness: &str,
    opener: Option<String>,
    tx: &mut Tx,
) {
    route::open(state, target, (Some(harness), opener), tx);
}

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
            Some((h.id.clone(), h.discovery, h.kind()))
        });
    route::discover_wanted(state, false, wanted.into_iter().collect(), tx)
}

pub(crate) fn chief_poll(state: &mut State, wanted: Option<(String, bool)>, tx: &mut Tx) -> bool {
    let wanted = wanted.map(|(id, discovery)| {
        let kind = crate::harness::catalog::launch_kind(&state.facts.harnesses, &id);
        let kind = crate::harness::catalog::kind_named(kind.as_deref());
        (id, discovery, kind)
    });
    route::discover_wanted(state, false, wanted.into_iter().collect(), tx)
}

pub(crate) fn rediscover_models(state: &mut State, harness: &str, tx: &mut Tx) {
    catalogs::discover(state, false, harness, true, tx);
}

pub(crate) fn catalogs_revision(state: &State) -> u64 {
    state.window.settings.catalogs.revision
}

/// The text fields the dialog shows, each the daemon setting it edits, and whether its value
/// goes to the daemon trimmed.
const TEXT_FIELDS: &[(&str, bool)] = &[
    (crate::block_width::SETTING, true),
    (appearance::NARROWEST_TILE_COLS, true),
    (crate::sidebar::width::SETTING, true),
    (desktop::EDITOR, false),
    (desktop::PROJECTS_DIRECTORY, false),
    (desktop::NOTEBOOK_ROOT, false),
    (hygiene::AUTO_SETTLE_ARM, true),
    (hygiene::AUTO_SETTLE_COUNTDOWN, true),
    (desktop::WORKTREE_CLEANUP_IDLE_DAYS, true),
];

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
    extensions: extensions::Extensions,
    permissions: permissions::Permissions,
    history: history::History,
    whole: browser::Whole,
    imports: chrome::Imports,
    hygiene: hygiene::Hygiene,
    instructions: instructions::Editor,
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
    stale: bool,
    after_flush: Option<Leave>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Leave {
    Close,
    Show(Section),
}

/// The page's scrolling body.
pub(crate) const BODY: &str = "settings.body";

pub(crate) fn field_key(setting: &str) -> String {
    format!("settings.setting.{setting}")
}

pub(crate) fn part_field_key(setting: &str, part: &str) -> String {
    format!("settings.setting.{setting}#{part}")
}

fn page_fields(state: &State) -> Vec<(String, autosave::Codec)> {
    match state.window.settings.section {
        Section::Agents => agents::fields(state),
        Section::Chat => chat::fields(state),
        Section::BackgroundAgents => background::fields(),
        Section::Models => models::fields(),
        Section::Phones => phone_rules::fields(),
        _ => Vec::new(),
    }
}

fn ensure_text_fields(state: &mut State) -> bool {
    let settings = crate::machine::settings(&state.facts).into_owned();
    let ready = state.facts.profile_settings_ready;
    let mut added = false;
    for (key, trim) in TEXT_FIELDS {
        if !ready && autosave::is_profile_scoped(key) {
            continue;
        }
        let codec = match *trim {
            _ if *key == crate::block_width::SETTING => appearance::BLOCK_WIDTH,
            true => autosave::TRIMMED,
            false => autosave::PLAIN,
        };
        let fields = &mut state.window.settings.autosave;
        added |= fields.field(key).is_none();
        fields.ensure(key, &settings, codec);
    }
    added
}

fn ensure_page_fields(state: &mut State) -> bool {
    let ready = state.facts.profile_settings_ready;
    let mut added = false;
    for (key, codec) in page_fields(state) {
        if !ready && autosave::is_profile_scoped(&key) {
            continue;
        }
        let fields = &mut state.window.settings.autosave;
        added |= fields.field(&key).is_none();
        fields.ensure(&key, &crate::machine::settings(&state.facts), codec);
    }
    added
}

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
    let mut shown = ensure_text_fields(state);
    shown |= ensure_page_fields(state);
    shown |= background::follow(state);
    shown |= agents::follow(state);
    if state.window.settings.section == Section::Browser {
        extensions::follow(state);
        permissions::follow(state);
    }
    chat::follow(state, tx);
    shown | harnesses::ensure(state, tx) | discover(state, tx)
}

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

fn invalidate(state: &mut State) {
    state.window.settings.stale = true;
}

pub(crate) fn is_open(state: &State) -> bool {
    state.window.layer() == Some(Layer::Settings)
}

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
    state
        .window
        .settings
        .autosave
        .follow_profile(&state.facts.profiles.selected);
    ensure_text_fields(state);
    ensure_page_fields(state);
    invalidate(state);
    harnesses::opened(state);
    state.window.settings.after_flush = None;
    hygiene::forget(state);
    chrome::forget_told(state);
    state.window.settings.whole = browser::Whole::default();
    state.window.open_layer(Layer::Settings);
    plugins::open(state, tx);
    arrive(state, tx);
}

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
    approvals::arrive(state, tx);
    hygiene::arrive(state);
    instructions::follow(state, tx);
    if state.window.settings.section == Section::Browser {
        extensions::reread(state);
    }
}

/// The download of a Chrome extension the person added in `profile` ended.
pub(crate) fn extension_added(
    state: &mut State,
    profile: &str,
    result: Result<crate::browser::extensions::Added, String>,
) {
    extensions::added(state, profile, result);
}

pub(crate) use chrome::{imported as chrome_imported, sites_read as chrome_sites_read};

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
        Some(focus) => tx.focus_and_reveal(focus, false),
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
                state
                    .window
                    .leave_overlay(crate::focus::Overlay::RoutePicker);
                crate::focus::close_layer(state, Layer::Settings, tx);
            }
        }
        Leave::Show(section) if section != state.window.settings.section => {
            state.window.settings.section = section;
            state.window.settings.route_picker = None;
            state
                .window
                .leave_overlay(crate::focus::Overlay::RoutePicker);
            brout::forget(state);
            chat::forget(state);
            ensure_page_fields(state);
            invalidate(state);
            arrive(state, tx);
        }
        Leave::Show(_) => {}
    }
}

pub(crate) fn disconnected(state: &mut State) {
    hygiene::forget(state);
}

pub(crate) fn reconnected(state: &mut State, tx: &mut Tx) {
    instructions::reconnected(state, tx);
}

pub(crate) fn follow(state: &mut State, changed: Slices, home_closed: bool, tx: &mut Tx) {
    let profile_switched = state
        .window
        .settings
        .autosave
        .follow_profile(&state.facts.profiles.selected);
    let listed = Slices::SETTINGS
        | Slices::HARNESSES
        | Slices::PLUGINS
        | Slices::DELEGATION
        | Slices::CONNECTION;
    if profile_switched || changed.intersects(listed) {
        invalidate(state);
    }
    if changed.intersects(Slices::HARNESSES) {
        harnesses::follow_catalog(state);
    }
    let settings = crate::machine::settings(&state.facts);
    state.window.settings.autosave.sync(&settings);
    if profile_switched {
        senders::profile_switched(state);
        flushed(state, tx);
    }
    tasks::follow(state, tx);
    machines::follow(state, changed, home_closed, tx);
    chat::follow(state, tx);
    approvals::follow(state, tx);
    phones::follow(state, changed);
    instructions::follow(state, tx);
    route::follow_target(state, tx);
}

pub(crate) fn follow_route_picker(state: &mut State, tx: &mut Tx) {
    if state.window.settings.route_picker.is_none() {
        return;
    }
    invalidate(state);
    route::follow_target(state, tx);
}

pub(crate) fn poll_route_picker(state: &mut State, tx: &mut Tx) -> bool {
    if state.window.settings.route_picker.is_some()
        && std::mem::take(&mut state.window.settings.stale)
    {
        return route::discover_wanted(state, false, Vec::new(), tx);
    }
    false
}

pub(crate) fn poll(state: &mut State, now: f64, tx: &mut Tx) -> bool {
    hygiene::poll(state);
    phones::poll(state, tx);
    let mut shown = instructions::poll(state, now, tx);
    if is_open(state) && std::mem::take(&mut state.window.settings.stale) {
        shown |= refresh(state, tx);
    } else if state.window.settings.route_picker.is_some()
        && std::mem::take(&mut state.window.settings.stale)
    {
        shown |= route::discover_wanted(state, false, Vec::new(), tx);
    }
    bus::poll(state, now, tx);
    let plugin_marks_went = plugins::poll(state, now);
    state.window.settings.autosave.expire(now) | plugin_marks_went | shown
}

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

pub(in crate::settings) fn kit(t: &attn_ui::Tokens) -> &'static rune_kit::Kit {
    attn_ui::kit(&in_primary(t))
}

pub(in crate::settings) fn select_kit(t: &attn_ui::Tokens) -> &'static rune_kit::Kit {
    attn_ui::select_kit(&in_primary(t))
}

fn in_primary(t: &attn_ui::Tokens) -> attn_ui::Tokens {
    attn_ui::Tokens {
        brand: t.primary,
        ..*t
    }
}
