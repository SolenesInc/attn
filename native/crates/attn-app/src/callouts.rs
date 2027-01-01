use crate::reads::Reads as _;
use attn_client::Reply;
use attn_protocol::{
    CalloutAnchor, CalloutAnchorsRequestMessage, CalloutResultMessage, CalloutShowRequestMessage,
    CalloutStep,
};
use attn_ui::blocks::{Inline, Stack, pointing_ring};
use attn_ui::system::{Type, keys_hint, words};
use attn_ui::{Frame, GlyphButton, Tokens, glyph};
use rune::{Align, Cx, El, ElementInfo, Key, KeyEvent, Mods, Side, Tx, col, el};
use rune_kit::{Button, ButtonVariant, ControlSize};

use crate::State;
use crate::action::Action;

const CARD: &str = "callout";
const CARD_WIDTH: f32 = 300.0;
const GAP: f32 = 14.0;

const FIXED: [CalloutAnchor; 9] = [
    CalloutAnchor::Sidebar,
    CalloutAnchor::Home,
    CalloutAnchor::Commands,
    CalloutAnchor::Garden,
    CalloutAnchor::Asks,
    CalloutAnchor::Desktops,
    CalloutAnchor::Queue,
    CalloutAnchor::Crew,
    CalloutAnchor::SettingsButton,
];

pub(crate) struct Callout {
    profile: String,
    from: String,
    steps: Vec<CalloutStep>,
    index: usize,
    hidden: bool,
    released: bool,
}

impl Callout {
    pub(crate) fn is_for_other_profile(&self, profile: &str) -> bool {
        self.profile != profile
    }

    fn tour(&self) -> bool {
        self.steps.len() > 1
    }

    fn step(&self) -> &CalloutStep {
        &self.steps[self.index]
    }

    fn last(&self) -> bool {
        self.index + 1 == self.steps.len()
    }
}

fn fixed_keys(state: &State, anchor: &CalloutAnchor) -> Vec<String> {
    let mut keys = Vec::new();
    if *anchor == CalloutAnchor::Home
        && let Some(home) = state.facts.home_desktop()
    {
        keys.push(format!("sidebar.desktop.{}", home.id));
    }
    if *anchor == CalloutAnchor::SettingsButton
        && let Some(desktop) = state.facts.current_desktop()
    {
        for leaf in desktop.leaves() {
            if crate::home::is_about_module(leaf) {
                keys.push(attn_tile::part_key(&leaf.id, "settings"));
            }
        }
    }
    keys.extend(static_keys(anchor).iter().map(|k| (*k).to_owned()));
    keys
}

fn static_keys(anchor: &CalloutAnchor) -> &'static [&'static str] {
    match anchor {
        CalloutAnchor::Sidebar => &["sidebar", "rail", "queue-bar"],
        CalloutAnchor::Home => &["sidebar.home", "rail.home"],
        CalloutAnchor::Commands => &["titlebar.commands"],
        CalloutAnchor::Garden => &["titlebar.garden"],
        CalloutAnchor::Asks => &["titlebar.asks"],
        CalloutAnchor::Desktops => &[
            "sidebar.desktops",
            "queue.desktops",
            "rail.desktops",
            "queue-bar.desktops",
        ],
        CalloutAnchor::Queue => &["sidebar.queue", "queue-bar.pill"],
        _ => &[],
    }
}

fn is_fixed(anchor: &CalloutAnchor) -> bool {
    !matches!(anchor, CalloutAnchor::Agent | CalloutAnchor::Desktop)
}

fn step_keys(state: &State, step: &CalloutStep) -> Vec<String> {
    match &step.anchor {
        CalloutAnchor::Agent => {
            let id = step.session_id.clone().unwrap_or_default();
            let mut keys: Vec<String> = crate::sidebar::queue_rows(state)
                .into_iter()
                .filter(|row| row.opens.holds(&id))
                .map(|row| row.key)
                .collect();
            keys.sort_by_key(|key| !key.ends_with(id.as_str()));
            for entry in crate::sidebar::crew::desktop_entries(state) {
                if let crate::sidebar::crew::DesktopEntry::Active(pill) = entry
                    && pill.agent.id == id
                {
                    keys.push(pill.key);
                }
            }
            keys.push(format!("sidebar.session.{id}"));
            keys
        }
        CalloutAnchor::Desktop => vec![format!(
            "sidebar.desktop.{}",
            step.desktop_id.clone().unwrap_or_default()
        )],
        fixed => fixed_keys(state, fixed),
    }
}

fn shows(info: &Option<ElementInfo>) -> bool {
    info.as_ref()
        .is_some_and(|e| !e.inert && e.opacity > 0.0 && e.visible[2] > 0.0 && e.visible[3] > 0.0)
}

pub(crate) fn receive(state: &mut State, reply: &Reply, tx: &mut Tx) -> bool {
    match reply.event.as_str() {
        "callout_anchors_request" => {
            if let Some(request) = reply.parse::<CalloutAnchorsRequestMessage>() {
                answer_anchors(state, request, tx);
            }
            true
        }
        "callout_show_request" => {
            if let Some(request) = reply.parse::<CalloutShowRequestMessage>() {
                answer_show(state, request, tx);
            }
            true
        }
        _ => false,
    }
}

fn result(
    request_id: String,
    on_screen: Vec<CalloutAnchor>,
    missing: Vec<CalloutAnchor>,
) -> CalloutResultMessage {
    CalloutResultMessage {
        request_id,
        on_screen,
        missing: (!missing.is_empty()).then_some(missing),
        ..CalloutResultMessage::new()
    }
}

fn send(state: &State, result: CalloutResultMessage) {
    let _ = state.daemon.send(&result);
}

fn showing(state: &State, profile: &str) -> bool {
    profile == state.facts.profiles.selected
}

fn on_screen(
    state: &State,
    tx: &mut Tx,
    then: impl FnOnce(&mut State, Vec<CalloutAnchor>, &mut Tx) + 'static,
) {
    let keys: Vec<(usize, String)> = FIXED
        .iter()
        .enumerate()
        .flat_map(|(i, anchor)| fixed_keys(state, anchor).into_iter().map(move |k| (i, k)))
        .collect();
    let (owners, keys): (Vec<usize>, Vec<String>) = keys.into_iter().unzip();
    tx.shown_elements(move |state: &mut State, all: &[ElementInfo], tx| {
        let mut shown = [false; FIXED.len()];
        for (owner, key) in owners.into_iter().zip(&keys) {
            let info = all
                .iter()
                .find(|e| !e.exiting && e.key.as_ref() == Some(key))
                .cloned();
            shown[owner] |= shows(&info);
        }
        let anchors = FIXED
            .iter()
            .zip(shown)
            .filter(|(_, shown)| *shown)
            .map(|(anchor, _)| anchor.clone())
            .collect();
        then(state, anchors, tx);
    });
}

fn answer_anchors(state: &mut State, request: CalloutAnchorsRequestMessage, tx: &mut Tx) {
    if !showing(state, request.profile_id.as_str()) {
        send(state, result(request.request_id, vec![], vec![]));
        return;
    }
    on_screen(state, tx, move |state, anchors, _| {
        send(state, result(request.request_id, anchors, vec![]));
    });
}

fn answer_show(state: &mut State, request: CalloutShowRequestMessage, tx: &mut Tx) {
    let mut anchors: Vec<CalloutAnchor> = Vec::new();
    for step in &request.steps {
        if !anchors.contains(&step.anchor) {
            anchors.push(step.anchor.clone());
        }
    }
    if !showing(state, request.profile_id.as_str())
        || crate::visibility::callout_blocked(state)
        || request.steps.is_empty()
    {
        send(state, result(request.request_id, vec![], anchors));
        return;
    }
    on_screen(state, tx, move |state, shown, tx| {
        let request_id = request.request_id.clone();
        let missing: Vec<CalloutAnchor> = anchors
            .into_iter()
            .filter(|a| is_fixed(a) && !shown.contains(a))
            .collect();
        if missing.is_empty() {
            show(state, request, tx);
        }
        send(state, result(request_id, shown, missing));
    });
}

fn keys_held_elsewhere(state: &State, tx: &Tx) -> bool {
    match tx.focused() {
        Some(focused) => focused != CARD,
        None => {
            state.window.tiles_in_front()
                && state.window.keyboard.is_some()
                && !crate::browser::page_has_keys(state, tx)
        }
    }
}

fn show(state: &mut State, request: CalloutShowRequestMessage, tx: &mut Tx) {
    let released = keys_held_elsewhere(state, tx);
    let callout = Callout {
        profile: request.profile_id.into_inner(),
        from: request.from,
        steps: request.steps,
        index: 0,
        hidden: false,
        released,
    };
    state.window.callout = Some(callout);
    let on_pop = if released {
        crate::focus::FocusReturn::None
    } else {
        crate::focus::FocusReturn::Blur
    };
    state
        .window
        .push_overlay(crate::focus::Overlay::Callout, on_pop);
    reveal(state, tx);
    if !released {
        take_keys(state, tx);
    }
}

fn reveal(state: &mut State, tx: &mut Tx) {
    let Some(callout) = &state.window.callout else {
        return;
    };
    let step = callout.step().clone();
    if !matches!(step.anchor, CalloutAnchor::Agent | CalloutAnchor::Desktop) {
        return;
    }
    if crate::sidebar::queue_flow(state) {
        if step.anchor == CalloutAnchor::Agent {
            if let Some(session) = step.session_id.as_ref()
                && crate::sidebar::queue_automations(state)
                    .finished
                    .iter()
                    .any(|r| &r.agent.id == session)
            {
                state.window.automations_finished_open = true;
            }
            let keys = step_keys(state, &step);
            let has_visible = keys.iter().any(|k| {
                k.starts_with("queue-") || k.starts_with(crate::sidebar::crew::CLASSIC_ROW)
            });
            if !has_visible {
                state.window.agent_list_open = true;
            }
        }
        if let Some(key) = step_keys(state, &step)
            .into_iter()
            .find(|k| k.starts_with("queue-") || k.starts_with(crate::sidebar::crew::CLASSIC_ROW))
        {
            tx.scroll_into_view_in("sidebar.scroll", key);
        }
    } else if let Some(key) = step_keys(state, &step)
        .into_iter()
        .find(|k| k.starts_with("sidebar."))
    {
        if step.anchor == CalloutAnchor::Agent
            && let Some(session) = step.session_id.as_ref()
            && crate::sidebar::automations(state)
                .finished
                .iter()
                .any(|r| &r.row.id == session)
        {
            state.window.automations_finished_open = true;
        }
        tx.scroll_into_view_in("sidebar.scroll", key);
    }
}

fn advance(state: &mut State, tx: &mut Tx) {
    let Some(callout) = &mut state.window.callout else {
        return;
    };
    if !callout.last() {
        callout.index += 1;
        reveal(state, tx);
        take_keys(state, tx);
        return;
    }
    let step = callout.step().clone();
    state.window.callout = None;
    if let Some(session) = step
        .session_id
        .filter(|_| step.anchor == CalloutAnchor::Agent)
    {
        state.window.leave_overlay(crate::focus::Overlay::Callout);
        crate::sidebar::open_agent(state, &session, tx);
    } else if let Some(desktop) = step
        .desktop_id
        .filter(|_| step.anchor == CalloutAnchor::Desktop)
    {
        state.window.leave_overlay(crate::focus::Overlay::Callout);
        crate::dispatch::run(state, Action::GoToDesktop { desktop }, tx);
    } else if state
        .window
        .pop_overlay(crate::focus::Overlay::Callout, tx)
        .is_none()
    {
        tx.blur();
    }
}

fn end(state: &mut State, tx: &mut Tx) {
    let Some(callout) = state.window.callout.take() else {
        return;
    };
    if callout.released {
        state.window.leave_overlay(crate::focus::Overlay::Callout);
    } else {
        state.window.pop_overlay(crate::focus::Overlay::Callout, tx);
    }
}

fn pressed_outside(state: &mut State, tx: &mut Tx) {
    let Some(callout) = &mut state.window.callout else {
        return;
    };
    if callout.tour() {
        callout.released = true;
        tx.blur();
    } else {
        end(state, tx);
    }
}

fn take_keys(state: &mut State, tx: &mut Tx) {
    if let Some(callout) = &mut state.window.callout {
        callout.released = false;
        state.window.open_overlay_focus(
            crate::focus::Overlay::Callout,
            CARD,
            false,
            crate::focus::FocusReturn::Blur,
            tx,
        );
    }
}

pub(crate) fn toggle_keyboard(state: &mut State, tx: &mut Tx) -> bool {
    let Some(callout) = state.window.callout.as_mut().filter(|c| !c.hidden) else {
        return false;
    };
    if callout.released {
        take_keys(state, tx);
    } else {
        callout.released = true;
        tx.blur();
    }
    true
}

fn on_key(state: &mut State, ev: &KeyEvent, tx: &mut Tx) -> bool {
    let released = state.window.callout.as_ref().is_none_or(|c| c.released);
    if released || ev.mods != Mods::default() {
        return false;
    }
    match ev.key {
        Key::Enter | Key::Right => advance(state, tx),
        Key::Escape => end(state, tx),
        _ => return false,
    }
    true
}

pub(crate) fn on_layer_opened(callout: &mut Option<Callout>, focus: &mut crate::focus::FocusStack) {
    let Some(active) = callout.as_mut() else {
        return;
    };
    focus.leave_overlay(crate::focus::Overlay::Callout);
    if active.tour() {
        active.hidden = true;
    } else {
        *callout = None;
    }
}

pub(crate) fn on_layers_cleared(state: &mut State, tx: &mut Tx) {
    let Some(callout) = state.window.callout.as_mut() else {
        return;
    };
    if !callout.hidden {
        return;
    }
    callout.hidden = false;
    let released = callout.released;
    if released {
        state.window.push_overlay(
            crate::focus::Overlay::Callout,
            crate::focus::FocusReturn::None,
        );
    } else {
        state.window.open_overlay_focus(
            crate::focus::Overlay::Callout,
            CARD,
            false,
            crate::focus::FocusReturn::Blur,
            tx,
        );
    }
}

pub(crate) fn follow_profile(state: &mut State) {
    let selected = &state.facts.profiles.selected;
    if state
        .window
        .callout
        .as_ref()
        .is_some_and(|c| c.profile != *selected)
    {
        state.window.callout = None;
        state.window.leave_overlay(crate::focus::Overlay::Callout);
    }
}

pub(crate) fn layers(state: &State, cx: &Cx<State>, t: &Tokens) -> Vec<El> {
    let Some(callout) = state.window.callout.as_ref().filter(|c| !c.hidden) else {
        return vec![];
    };
    let step = callout.step();
    let target = step_keys(state, step).into_iter().find_map(|key| {
        cx.window_layout(&key)
            .filter(|r| r[2] > 0.0 && r[3] > 0.0)
            .map(|r| (key, r))
    });
    let card = card(state, callout, target.is_none(), t);
    let Some((key, rect)) = target else {
        return vec![centered(card)];
    };
    let side = if key.starts_with("queue-bar") || key.starts_with("titlebar.") {
        Side::Bottom
    } else {
        Side::Right
    };
    vec![
        pointing_ring("callout.ring", rect, t),
        card.anchored(key, side, Align::Start, GAP),
    ]
}

fn centered(card: El) -> El {
    el().key("callout.center")
        .absolute(0.0, 0.0)
        .w_full()
        .h_full()
        .child(
            col()
                .w_full()
                .h_full()
                .items_center()
                .justify_center()
                .child(card),
        )
}

fn card(state: &State, callout: &Callout, unanchored: bool, t: &Tokens) -> El {
    let k = attn_ui::kit(t);
    let step = callout.step();
    let action = match (
        callout.last(),
        step.session_id.is_some() || step.desktop_id.is_some(),
    ) {
        (false, _) => "Next",
        (true, true) => "Go there",
        (true, false) => "Done",
    };
    let small = |s: String, color| words(s, Type::Small, color);
    let heading = Inline::joined()
        .w_full()
        .child(
            small(callout.from.clone(), t.text_secondary)
                .key("callout.from")
                .grow(1.0),
        )
        .child(
            small(
                format!("{} of {}", callout.index + 1, callout.steps.len()),
                t.text_secondary,
            )
            .key("callout.count"),
        )
        .child(
            GlyphButton::new(glyph::TIMES, "End callout")
                .help("End callout (Esc)")
                .on_press(end)
                .build(k)
                .key("callout.end"),
        );
    let missing = unanchored.then(|| {
        let label = step
            .label
            .clone()
            .unwrap_or_else(|| step.anchor.as_str().to_owned());
        small(format!("{label} isn't on screen"), t.text_secondary).key("callout.unanchored")
    });
    let (next, hint) = if callout.released {
        let take = state
            .keymap
            .binding(&Action::SessionDetails)
            .map(|keys| keys_hint(state.keymap.keycaps(keys), "use the keyboard", t));
        (action.to_owned(), take)
    } else {
        let end = small("esc end".into(), t.text_secondary).a11y_hidden();
        (format!("↵ {action}"), Some(end))
    };
    let actions = Inline::joined()
        .w_full()
        .child(
            Button::new(next)
                .variant(ButtonVariant::Ghost)
                .control_size(ControlSize::Small)
                .on_press(advance)
                .build(k)
                .key("callout.next"),
        )
        .child(el().grow(1.0))
        .children(hint);
    let body = Stack::tight()
        .key(CARD)
        .role("dialog")
        .label(format!("Callout from {}", callout.from))
        .focusable(true)
        .no_focus_ring()
        .on_key(on_key)
        .on_press(take_keys)
        .w_full()
        .child(heading)
        .children(missing)
        .child(
            words(step.text.clone(), Type::Body, t.text_primary)
                .key("callout.text")
                .wrap_anywhere(),
        )
        .child(actions);
    Frame::panel(t)
        .draw_holding(attn_ui::system::hears_press_outside(body, pressed_outside))
        .w(CARD_WIDTH)
        .border(1.0, t.accent)
}
