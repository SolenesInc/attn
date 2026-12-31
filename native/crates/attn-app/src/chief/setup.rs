use attn_protocol::{GetSettingsMessage, HarnessModel, ModelCapabilitySupport};
use attn_ui::Tokens;
use attn_ui::blocks::{Actions, Block, Field, Inline, Notice, Popover, Prose, Status};
use attn_ui::frame::Frame;
use attn_ui::system::{Button, Choice as ChoiceRow, Look, Segment, Segmented, Size, Type, words};
use rune::{El, Tx, el};
use rune_kit::Placement;
use rune_kit::popover::anchored;

use super::{Phase, View};
use crate::State;
use crate::harness::catalog;
use crate::settings::{EffortMode, Route, RouteHarness, Rules};

pub(crate) const POP: &str = "chief-setup";
const PRIMARY: &str = "chief-setup.primary";
const RECHECK: &str = "chief-setup.recheck";

pub(crate) struct Draft {
    pub(super) key: String,
    first_run: bool,
    route: Route,
    notebook_root: Option<String>,
    wants_focus: bool,
    last_radio: Option<Group>,
    held: bool,
    holder: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Group {
    Harness,
    Model,
    Effort,
}

impl Group {
    const ALL: [Group; 3] = [Group::Harness, Group::Model, Group::Effort];

    fn id(self) -> &'static str {
        match self {
            Group::Harness => "harness",
            Group::Model => "model",
            Group::Effort => "effort",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Group::Harness => "Chief harness",
            Group::Model => "Chief model",
            Group::Effort => "Chief effort",
        }
    }

    fn prefix(self) -> String {
        format!("{POP}.{}.", self.id())
    }
}

#[derive(Clone)]
enum Pick {
    Harness(String),
    Model(Box<HarnessModel>),
    Effort(String),
}

#[derive(Clone)]
struct Choice {
    key: String,
    label: String,
    mark: Option<String>,
    checked: bool,
    pick: Option<Pick>,
}

struct Form {
    busy: bool,
    checking: bool,
    no_harness: bool,
    harnesses: Vec<Choice>,
    models: Vec<Choice>,
    model_error: Option<String>,
    models_loading: bool,
    efforts: Vec<Choice>,
    value: Route,
    harness: Option<(String, bool)>,
    folder: String,
    current_folder: String,
    can_save: bool,
}

fn runs_the_chief(harness: &attn_protocol::Harness) -> bool {
    catalog::new_session_options(harness).is_some_and(|o| o.initial_prompt && o.launch_instructions)
}

fn chief_harnesses(state: &State) -> Vec<RouteHarness> {
    catalog::offered(&state.facts.harnesses)
        .filter(|h| catalog::available(h) && runs_the_chief(h))
        .map(|h| {
            let mut route = RouteHarness::from(h);
            route.default_effort = "low".into();
            route
        })
        .collect()
}

fn missing_chief_copy(harnesses: &[attn_protocol::Harness]) -> String {
    let names: Vec<&str> = catalog::offered(harnesses)
        .filter(|h| !catalog::available(h) && runs_the_chief(h))
        .map(|h| h.name.trim())
        .filter(|n| !n.is_empty())
        .collect();
    match names.as_slice() {
        [] => "No harness here can run the Chief. Install an agent harness to start it.".into(),
        [only] => format!("No harness here can run the Chief. Install {only} to start it."),
        [a, b] => format!("No harness here can run the Chief. Install {a} or {b} to start it."),
        [head @ .., last] => format!(
            "No harness here can run the Chief. Install {}, or {last} to start it.",
            head.join(", ")
        ),
    }
}

fn form(state: &State, draft: &Draft, busy: bool) -> Form {
    let loaded = state.facts.harnesses_loaded;
    let harnesses = chief_harnesses(state);
    let preferred = state.facts.settings.get("new_session_agent");
    let default = harnesses.iter().find(|h| Some(&h.id) == preferred);
    let harness = harnesses
        .iter()
        .find(|h| h.id == draft.route.harness)
        .or(default)
        .cloned();
    let route = match &harness {
        Some(h) if h.id == draft.route.harness => draft.route.clone(),
        _ => Route {
            harness: harness.as_ref().map(|h| h.id.clone()).unwrap_or_default(),
            effort: "low".into(),
            ..Route::default()
        },
    };
    let rules = Rules {
        harnesses: harnesses.clone(),
        require_available: true,
        tier: Some("deep"),
        ..Rules::default()
    };
    let view = crate::settings::route_view(state, &route, &rules);
    let recommended = view.default_model.cloned();
    let selected = if route.model.is_empty() {
        recommended.clone()
    } else {
        view.selected.cloned()
    };
    let value = Route {
        model: selected
            .as_ref()
            .map_or_else(|| route.model.clone(), |m| m.id.clone()),
        effort: if view.effort_mode == EffortMode::Unsupported {
            String::new()
        } else {
            route.effort.clone()
        },
        ..route.clone()
    };
    let models = view
        .options()
        .into_iter()
        .filter(|o| {
            o.model
                .as_ref()
                .is_none_or(|m| m.access != ModelCapabilitySupport::Unsupported)
        })
        .map(|o| {
            let (key, checked) = match &o.model {
                None => (
                    format!("{}{}", Group::Model.prefix(), route.model.clone()),
                    true,
                ),
                Some(m) => (
                    format!("{}{}", Group::Model.prefix(), m.id),
                    value.model == m.id,
                ),
            };
            let mark = match &o.model {
                Some(m) if recommended.as_ref().is_some_and(|r| r.id == m.id) => {
                    Some("recommended".to_owned())
                }
                Some(m) => m.tier.as_ref().map(|tier| tier.as_str().to_owned()),
                None => None,
            };
            Choice {
                key,
                label: o.label,
                mark,
                checked,
                pick: o.model.map(|m| Pick::Model(Box::new(m))),
            }
        })
        .collect();
    let efforts = if view.effort_mode == EffortMode::Levels {
        view.effort_levels
            .iter()
            .map(|level| Choice {
                key: format!("{}{level}", Group::Effort.prefix()),
                label: level.clone(),
                mark: None,
                checked: value.effort == *level,
                pick: Some(Pick::Effort(level.clone())),
            })
            .collect()
    } else {
        Vec::new()
    };
    let harness_choices = if harnesses.len() > 1 || harness.is_none() {
        harnesses
            .iter()
            .map(|h| Choice {
                key: format!("{}{}", Group::Harness.prefix(), h.id),
                label: h.name.clone(),
                mark: None,
                checked: harness.as_ref().is_some_and(|c| c.id == h.id),
                pick: Some(Pick::Harness(h.id.clone())),
            })
            .collect()
    } else {
        Vec::new()
    };
    let model_error = view.discovered.error.map(str::to_owned);
    let models_loading = view.discovered.loading;
    let current_folder = state
        .facts
        .settings
        .get("notebook.root.effective")
        .cloned()
        .unwrap_or_default();
    let folder = draft
        .notebook_root
        .clone()
        .unwrap_or_else(|| current_folder.clone());
    let can_save = !busy
        && harness.is_some()
        && !value.model.is_empty()
        && loaded
        && !models_loading
        && model_error.is_none()
        && (!draft.first_run || !folder.trim().is_empty());
    Form {
        busy,
        checking: !loaded,
        no_harness: harnesses.is_empty(),
        harnesses: harness_choices,
        models,
        model_error,
        models_loading,
        efforts,
        value,
        harness: harness.map(|h| (h.id, h.discovery)),
        folder,
        current_folder,
        can_save,
    }
}

impl Form {
    fn group(&self, group: Group) -> &[Choice] {
        match group {
            Group::Harness => &self.harnesses,
            Group::Model => &self.models,
            Group::Effort => &self.efforts,
        }
    }

    fn shows_route(&self) -> bool {
        !self.checking && !self.no_harness
    }

    fn radios_shown(&self, group: Group) -> bool {
        self.shows_route() && !self.busy && (group != Group::Model || self.model_error.is_none())
    }

    fn offers_recheck(&self) -> bool {
        !self.checking && (!self.shows_route() || self.model_error.is_some())
    }

    fn still_shows(&self, key: &str) -> bool {
        match radio_group(key) {
            Some(g) => self.radios_shown(g) && self.group(g).iter().any(|c| c.key == key),
            None if key == RECHECK => self.offers_recheck(),
            None => true,
        }
    }

    fn focus_target(&self, group: Option<Group>) -> Option<String> {
        let radio = group.filter(|g| self.radios_shown(*g)).and_then(|g| {
            self.group(g)
                .iter()
                .find(|c| c.checked)
                .map(|c| c.key.clone())
        });
        radio.or_else(|| {
            if self.shows_route() && self.can_save {
                Some(PRIMARY.to_owned())
            } else if self.offers_recheck() {
                Some(RECHECK.to_owned())
            } else {
                None
            }
        })
    }
}

fn shown(state: &State) -> Option<(View, &Draft)> {
    let view = super::view(state)?;
    let draft = state
        .window
        .chief
        .draft
        .as_ref()
        .filter(|d| d.key == view.key)?;
    Some((view, draft))
}

pub(super) fn open_draft(state: &mut State, tx: &mut Tx) {
    follow_store(state, tx);
    let Some((view, draft)) = shown(state) else {
        return;
    };
    let form = form(state, draft, view.busy);
    let target = form.focus_target(draft.last_radio);
    let wants_focus = target.is_none();
    let target = target.unwrap_or_else(|| POP.to_owned());
    if let Some(d) = state.window.chief.draft.as_mut() {
        d.wants_focus = wants_focus;
        d.held = false;
    }
    state.window.open_overlay_focus(
        crate::focus::Overlay::ChiefSetup,
        target,
        true,
        crate::focus::FocusReturn::None,
        tx,
    );
}

pub(super) fn follow_store(state: &mut State, tx: &mut Tx) {
    if !super::setup_shows(state) {
        if state.window.chief.draft.take().is_some() {
            state
                .window
                .leave_overlay(crate::focus::Overlay::ChiefSetup);
        }
        return;
    }
    let Some(view) = super::view(state) else {
        return;
    };
    let created = state
        .window
        .chief
        .draft
        .as_ref()
        .is_none_or(|d| d.key != view.key);
    if created {
        let member = super::member(state).cloned().unwrap_or_default();
        let effort = member.effort.clone().filter(|e| !e.is_empty());
        state.window.chief.draft = Some(Draft {
            key: view.key.clone(),
            first_run: view.agent.is_none(),
            route: Route::new(
                member.agent.as_deref().unwrap_or_default(),
                member.model.as_deref().unwrap_or_default(),
                effort.as_deref().unwrap_or("low"),
            ),
            notebook_root: None,
            wants_focus: true,
            last_radio: None,
            held: false,
            holder: None,
        });
    }
    let Some((view, draft)) = shown(state) else {
        return;
    };
    let built = form(state, draft, view.busy);
    if draft.route.harness.is_empty()
        && let Some((harness, _)) = &built.harness
    {
        let route = Route {
            harness: harness.clone(),
            effort: "low".into(),
            ..Route::default()
        };
        if let Some(d) = state.window.chief.draft.as_mut() {
            d.route = route;
        }
    }
    crate::settings::chief_poll(state, built.harness.clone(), tx);
    if created {
        let Some((view, draft)) = shown(state) else {
            return;
        };
        let built = form(state, draft, view.busy);
        let target = built.focus_target(None);
        let wants_focus = target.is_none();
        let target = target.unwrap_or_else(|| POP.to_owned());
        if let Some(d) = state.window.chief.draft.as_mut() {
            d.wants_focus = wants_focus;
        }
        state.window.open_overlay_focus(
            crate::focus::Overlay::ChiefSetup,
            target,
            true,
            crate::focus::FocusReturn::None,
            tx,
        );
    } else {
        reconcile_ready_focus(state, tx);
    }
}

pub(crate) fn on_catalog_settled(state: &mut State, tx: &mut Tx) {
    reconcile_ready_focus(state, tx);
}

fn reconcile_ready_focus(state: &mut State, tx: &mut Tx) {
    let Some((view, draft)) = shown(state) else {
        return;
    };
    let form = form(state, draft, view.busy);
    let focused = tx.focused().map(str::to_owned);
    let anchor = super::row_key(state).unwrap_or_default();
    let within = |f: &str, root: &str| f == root || f.starts_with(&format!("{root}."));
    let holder_went = draft
        .holder
        .as_deref()
        .is_some_and(|h| !form.still_shows(h));
    let on_pending_host = focused
        .as_deref()
        .is_none_or(|f| f == POP || within(f, &anchor));
    let target = if draft.wants_focus && on_pending_host {
        form.focus_target(draft.last_radio)
    } else if holder_went {
        Some(
            form.focus_target(draft.last_radio)
                .unwrap_or_else(|| POP.to_owned()),
        )
    } else {
        None
    };
    let Some(target) = target else {
        return;
    };
    if let Some(d) = state.window.chief.draft.as_mut() {
        d.wants_focus = target == POP;
        d.holder = Some(target.clone());
    }
    if focused.as_deref() != Some(target.as_str()) {
        state
            .window
            .focus_overlay(crate::focus::Overlay::ChiefSetup, target, true, tx);
    }
}

fn radio_group(key: &str) -> Option<Group> {
    Group::ALL
        .into_iter()
        .find(|g| key.starts_with(&g.prefix()))
}

fn on_popover_focus_within(state: &mut State, within: bool, tx: &mut Tx) {
    let anchor = super::row_key(state).unwrap_or_default();
    let inside_root = |f: &str, root: &str| f == root || f.starts_with(&format!("{root}."));
    if within {
        let focused = tx.focused().map(str::to_owned);
        if let Some(draft) = state.window.chief.draft.as_mut() {
            draft.held = true;
            draft.holder = focused.clone();
            if let Some(group) = focused.as_deref().and_then(radio_group) {
                draft.last_radio = Some(group);
                draft.wants_focus = false;
            } else if focused.as_deref() != Some(POP) {
                draft.last_radio = None;
                draft.wants_focus = false;
            }
        }
        return;
    }
    let focused = tx.focused().map(str::to_owned);
    let moved_elsewhere = focused
        .as_deref()
        .is_some_and(|f| !inside_root(f, POP) && (anchor.is_empty() || !inside_root(f, &anchor)));
    if moved_elsewhere && state.window.chief.draft.as_ref().is_some_and(|d| d.held) {
        super::dismiss(state, false, tx);
    }
}

fn on_group_focus_within(state: &mut State, group: Group, within: bool, tx: &mut Tx) {
    let Some(draft) = state.window.chief.draft.as_mut() else {
        return;
    };
    if within {
        draft.held = true;
        draft.last_radio = Some(group);
        draft.wants_focus = false;
        if let Some(focused) = tx.focused() {
            draft.holder = Some(focused.to_owned());
        }
    } else if tx.focused().is_some_and(|f| f != POP) && draft.last_radio == Some(group) {
        draft.last_radio = None;
        draft.wants_focus = false;
        draft.holder = tx.focused().map(str::to_owned);
    }
}

fn pick(state: &mut State, pick: &Pick, tx: &mut Tx) {
    let Some((view, draft)) = shown(state) else {
        return;
    };
    let route = match pick {
        Pick::Harness(id) => Route {
            harness: id.clone(),
            effort: "low".into(),
            ..Route::default()
        },
        Pick::Model(model) => {
            let rules = Rules {
                harnesses: chief_harnesses(state),
                require_available: true,
                tier: Some("deep"),
                ..Rules::default()
            };
            let value = form(state, draft, view.busy).value;
            crate::settings::route_view(state, &value, &rules).with_model(Some(model))
        }
        Pick::Effort(effort) => Route {
            effort: effort.clone(),
            ..form(state, draft, view.busy).value
        },
    };
    if let Some(d) = state.window.chief.draft.as_mut() {
        d.route = route;
    }
    if matches!(pick, Pick::Harness(_))
        && let Some((view, draft)) = shown(state)
    {
        let form = form(state, draft, view.busy);
        crate::settings::chief_poll(state, form.harness, tx);
    }
}

fn submit(state: &mut State, tx: &mut Tx) {
    let Some((view, draft)) = shown(state) else {
        return;
    };
    let form = form(state, draft, view.busy);
    if !form.can_save {
        return;
    }
    let return_focus = !draft.first_run
        && tx
            .focused()
            .is_some_and(|f| f == POP || f.starts_with(&format!("{POP}.")));
    let folder = form.folder.trim();
    let picked = (draft.first_run && folder != form.current_folder).then(|| folder.to_owned());
    super::set_up(state, form.value, picked, return_focus, tx);
}

fn recheck(state: &mut State, tx: &mut Tx) {
    let Some((view, draft)) = shown(state) else {
        return;
    };
    let harness = form(state, draft, view.busy).harness.map(|(h, _)| h);
    if let Some(d) = state.window.chief.draft.as_mut() {
        d.wants_focus = true;
    }
    let _ = state.daemon.send(&GetSettingsMessage::new());
    if let Some(harness) = harness {
        crate::settings::rediscover_models(state, &harness, tx);
    }
}

fn recheck_models(state: &mut State, tx: &mut Tx) {
    let Some((view, draft)) = shown(state) else {
        return;
    };
    let Some((harness, _)) = form(state, draft, view.busy).harness else {
        return;
    };
    if let Some(d) = state.window.chief.draft.as_mut() {
        d.wants_focus = true;
    }
    crate::settings::rediscover_models(state, &harness, tx);
}

pub(crate) fn set_aside(state: &mut State) -> Option<Box<Draft>> {
    state
        .window
        .leave_overlay(crate::focus::Overlay::ChiefSetup);
    state.window.chief.draft.take().map(Box::new)
}

pub(crate) fn notebook_chosen(
    state: &mut State,
    set_aside: Option<Box<Draft>>,
    folder: Option<String>,
    tx: &mut Tx,
) {
    if let Some(mut draft) = set_aside {
        draft.wants_focus = true;
        draft.held = false;
        state.window.chief.draft = Some(*draft);
        super::edit(state, tx);
    }
    if let (Some(folder), Some(draft)) = (folder, state.window.chief.draft.as_mut()) {
        draft.notebook_root = Some(folder);
    }
}

fn choose_folder(state: &mut State, tx: &mut Tx) {
    let Some((view, draft)) = shown(state) else {
        return;
    };
    let folder = form(state, draft, view.busy).folder;
    crate::folders::choose(
        state,
        crate::folders::FolderFor::ChiefNotebook { draft: None },
        (!folder.is_empty()).then_some(folder),
        tx,
    );
}

fn radios(group: Group, choices: &[Choice], busy: bool, t: &Tokens) -> El {
    let label = |c: &Choice| match &c.mark {
        Some(mark) => format!("{} · {mark}", c.label),
        None => c.label.clone(),
    };
    let press = |c: &Choice| {
        let p = c.pick.clone();
        move |state: &mut State, tx: &mut Tx| {
            if let Some(p) = &p {
                pick(state, p, tx);
            }
        }
    };
    let key = format!("{POP}.{}", group.id());
    let built: El = match group {
        Group::Harness | Group::Effort => Segmented::new(key, group.label())
            .disabled(busy)
            .options(choices.iter().map(|c| {
                Segment::new(c.key.clone(), c.label.clone())
                    .chosen(c.checked)
                    .on_press(press(c))
            }))
            .build(t)
            .into(),
        Group::Model => {
            let n = choices.len();
            attn_ui::system::choices(&key, group.label()).children(choices.iter().enumerate().map(
                |(i, c)| {
                    let choice = ChoiceRow::new(c.key.clone(), label(c))
                        .compact()
                        .chosen(c.checked)
                        .disabled(busy);
                    let item_key = c.key.clone();
                    El::from(choice.build((i, n), t, press(c))).on_focus_change(
                        move |state: &mut State, focused: bool, _: &mut Tx| {
                            if focused && let Some(draft) = state.window.chief.draft.as_mut() {
                                draft.held = true;
                                draft.last_radio = Some(Group::Model);
                                draft.wants_focus = false;
                                draft.holder = Some(item_key.clone());
                            }
                        },
                    )
                },
            ))
        }
    };
    built.on_focus_within_change(move |state: &mut State, within: bool, tx: &mut Tx| {
        on_group_focus_within(state, group, within, tx);
    })
}

fn field(key: &str, label: &'static str, control: El, t: &Tokens) -> Block {
    Field::new(format!("{POP}.{key}"), label)
        .control(control)
        .build(t)
}

fn link(key: &str, label: &'static str, t: &Tokens, press: fn(&mut State, &mut Tx)) -> El {
    Button::new(label)
        .look(Look::Quiet)
        .size(Size::Compact)
        .on_press(press)
        .build(t)
        .key(key.to_owned())
        .into()
}

fn alert(said: &str, t: &Tokens) -> Block {
    Notice::error(format!("{POP}.alert"), said.to_owned()).build(t)
}

fn open_agents_settings(state: &mut State, tx: &mut Tx) {
    crate::settings::open(state, crate::settings::Section::Agents, tx);
}

pub(crate) fn overlay(state: &State, t: &Tokens, layers: &mut Vec<El>) {
    let Some((view, draft)) = shown(state) else {
        return;
    };
    let Some(anchor) = super::row_key(state) else {
        return;
    };
    let form = form(state, draft, view.busy);
    let first_run = draft.first_run;
    let title = if first_run {
        format!("Set up {}", view.name)
    } else {
        format!("{}'s harness", view.name)
    };
    let k = attn_ui::kit(t);
    let mut popover = Popover::new(POP, title).aside(
        Button::new("esc")
            .look(Look::Quiet)
            .size(Size::Compact)
            .on_press(|state: &mut State, tx: &mut Tx| super::dismiss(state, true, tx))
            .build(t)
            .key(format!("{POP}.close"))
            .label("Close Chief setup"),
    );
    if form.checking {
        popover = popover
            .push(Status::new(format!("{POP}.checking"), "Checking harnesses…", true).build(t));
    } else if !form.shows_route() {
        popover = popover.push(
            Prose::lead(
                format!("{POP}.empty"),
                missing_chief_copy(&state.facts.harnesses),
            )
            .build(t),
        );
        popover = popover.push(
            Actions::new(format!("{POP}.empty-actions"))
                .push(link(RECHECK, "Check again", t, recheck))
                .push(link(
                    &format!("{POP}.settings"),
                    "Settings › Agents",
                    t,
                    open_agents_settings,
                ))
                .build(),
        );
    } else {
        if !form.harnesses.is_empty() {
            popover = popover.push(field(
                "harness-field",
                "Harness",
                radios(Group::Harness, &form.harnesses, view.busy, t),
                t,
            ));
        }
        match &form.model_error {
            Some(why) => {
                popover = popover.push(alert(why, t)).push(
                    Actions::new(format!("{POP}.models-actions"))
                        .push(link(RECHECK, "Check again", t, recheck_models))
                        .build(),
                );
            }
            None => {
                popover = popover.push(field(
                    "model-field",
                    "Model",
                    radios(Group::Model, &form.models, view.busy, t),
                    t,
                ));
            }
        }
        if form.models_loading {
            popover = popover.push(
                Status::new(format!("{POP}.models-checking"), "Checking models…", true).build(t),
            );
        }
        if !form.efforts.is_empty() {
            popover = popover.push(field(
                "effort-field",
                "Effort",
                radios(Group::Effort, &form.efforts, view.busy, t),
                t,
            ));
        }
        if first_run {
            let choose = Button::new("Choose…")
                .look(Look::Quiet)
                .size(Size::Compact)
                .disabled(view.busy)
                .on_press(choose_folder)
                .build(t)
                .key(format!("{POP}.folder.choose"))
                .label("Choose the Notebook folder");
            popover = popover.push(Block::custom(
                format!("{POP}.folder.block"),
                Inline::joined()
                    .key(format!("{POP}.folder-field"))
                    .w_full()
                    .child(words("Notebook", Type::Label, t.text_tertiary))
                    .child(
                        words(form.folder.clone(), Type::Mono, t.text_secondary)
                            .key(format!("{POP}.folder"))
                            .label(form.folder.clone())
                            .single_line()
                            .truncate_middle()
                            .grow(1.0)
                            .shrink()
                            .min_w(0.0),
                    )
                    .child(El::from(choose)),
            ));
        }
        if let Some(why) = super::setup_error(state) {
            popover = popover.push(alert(why, t));
        }
        let primary = match (view.phase, first_run, &view.session) {
            (Phase::Configuring, true, _) => "Starting…".to_owned(),
            (Phase::Configuring, false, _) => "Saving…".to_owned(),
            (_, true, _) => format!("Start {}", view.name),
            (_, false, Some(_)) => "Save for next session".to_owned(),
            (_, false, None) => "Save".to_owned(),
        };
        let can_save = form.can_save;
        let button = El::from(
            Button::new(primary.clone())
                .size(Size::Compact)
                .look(if can_save { Look::Primary } else { Look::Plain })
                .trailing(words("⏎", Type::Control, t.on_primary).a11y_hidden())
                .on_press(submit)
                .build(t)
                .key(PRIMARY)
                .label(primary),
        )
        .default_button()
        .a11y_value(if can_save { "ready" } else { "unavailable" });
        popover = popover.actions(
            Actions::new(format!("{POP}.actions"))
                .then_end()
                .push(button),
        );
    }
    let frame = Frame::panel(t);
    let surface = popover
        .build(t)
        .on_focus_within_change(on_popover_focus_within);
    let surface =
        attn_ui::system::hears_press_outside(surface, |state: &mut State, tx: &mut Tx| {
            let over_the_window = state.window.layer().is_some();
            super::dismiss(state, !over_the_window, tx)
        });
    let notch = el()
        .key(format!("{POP}.notch"))
        .size(NOTCH, NOTCH)
        .fill(frame.fill())
        .border_sides([0.0, 0.0, 1.0, 1.0], frame.edge())
        .rotate(std::f32::consts::FRAC_PI_4)
        .a11y_hidden();
    let beside_row = SIDEBAR_INSET + BESIDE_SIDEBAR;
    let (pop_anchor, notch_placement, notch_offset_y) =
        if crate::sidebar::actions::queue_flow(state) {
            (anchor.as_str(), Placement::Right, 0.0)
        } else {
            (
                crate::sidebar::crew::CLASSIC_ROW,
                Placement::RightStart,
                (Size::Compact.height() - NOTCH) / 2.0,
            )
        };
    layers.push(
        anchored(k, surface, pop_anchor, Placement::RightStart, beside_row).offset(0.0, -ABOVE_ROW),
    );
    layers.push(
        anchored(
            k,
            notch,
            pop_anchor,
            notch_placement,
            beside_row - NOTCH / 2.0,
        )
        .offset(0.0, notch_offset_y),
    );
}

const BESIDE_SIDEBAR: f32 = 10.0;
const ABOVE_ROW: f32 = 10.0;
const SIDEBAR_INSET: f32 = 8.0;
const NOTCH: f32 = 10.0;
