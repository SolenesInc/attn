use attn_client::Desktop;
use attn_client::Facts;
use attn_protocol::{
    DesktopCloseTileMessage, DesktopCreateMessage, DesktopMoveLeafMessage,
    DesktopRemoveLeafMessage, DesktopResetHomeMessage, DesktopSetCurrentMessage,
    DesktopSetOrderMessage, DesktopShowLeafMessage, ProfileActionResultMessage, ProfileID,
    SessionPlacement, SpawnSessionMessage,
};
use rune::Tx;

use super::layout::{self, Column, Direction, LeafKind, Node, Toward, View};
use super::{Visit, arrival, leaf_ids};
use crate::State;
use crate::action::Action;
use crate::requests::Refused;
use crate::sidebar::model;

pub(crate) fn run(state: &mut State, action: &Action, tx: &mut Tx) -> bool {
    use Action::*;
    match action {
        GoToDesktop { desktop } => set_current(state, desktop, Refused::Quiet, tx),
        ShowSessionUsage { session } => {
            super::header_pop::pin(state, session, super::header_pop::What::Usage, tx)
        }
        ShowDelegationChain { session } => {
            super::header_pop::pin(state, session, super::header_pop::What::Chain, tx)
        }
        ShowPullRequests { session } => {
            super::header_pop::pin(state, session, super::header_pop::What::Details, tx)
        }
        SessionDetails => {
            if !crate::callouts::toggle_keyboard(state, tx) {
                super::header_pop::take_keyboard(state, tx);
            }
        }
        ShowSessionSeeds { session } => {
            super::header_pop::pin(state, session, super::header_pop::What::Seed, tx)
        }
        OpenTile { desktop, tile } => show_leaf(state, desktop, tile, tx),
        OpenForkOriginal { session } => super::fork_offer::open(state, session, tx),
        DismissForkOffer { session } => super::fork_offer::dismiss(state, session),
        ClearDraggedWidths { desktop } => super::shelf::clear_dragged_widths(state, desktop, tx),
        UseDefaultTileWidth { desktop } => super::shelf::use_default_width(state, desktop, tx),
        MoveWithDelegates { desktop } => move_with_delegates(state, desktop, tx),
        MoveInStack { down } => super::arrange::move_in_stack(state, *down, tx),
        ResizeTile { step } => super::divider::resize(state, *step, tx),
        Restack { to } => super::arrange::restack(state, *to, tx),
        AccordionStack {} => super::accordion::toggle(state, tx),
        SortDesktops { profile } => sort(state, profile, tx),
        PutHomeBack { profile } => put_home_back(state, profile, tx),
        CloseDesktop { desktop } => super::close::request(state, desktop, tx),
        SetDesktopOrder { profile, desktops } => {
            set_order(state, profile, desktops.clone(), |_, _| {}, tx)
        }
        DesktopSelect1 | DesktopSelect2 | DesktopSelect3 | DesktopSelect4 | DesktopSelect5
        | DesktopSelect6 | DesktopSelect7 | DesktopSelect8 | DesktopSelect9 => {
            select_slot(state, slot_of(action), tx)
        }
        DesktopSend1 | DesktopSend2 | DesktopSend3 | DesktopSend4 | DesktopSend5 | DesktopSend6
        | DesktopSend7 | DesktopSend8 | DesktopSend9 => {
            send_to_slot(state, slot_of(action), true, tx)
        }
        DesktopSendStay1 | DesktopSendStay2 | DesktopSendStay3 | DesktopSendStay4
        | DesktopSendStay5 | DesktopSendStay6 | DesktopSendStay7 | DesktopSendStay8
        | DesktopSendStay9 => send_to_slot(state, slot_of(action), false, tx),
        SessionPrev => step_desktop(state, -1, tx),
        SessionNext => step_desktop(state, 1, tx),
        TerminalFocusLeft => {
            focus_toward(state, Toward::Left, tx);
        }
        TerminalFocusRight => {
            focus_toward(state, Toward::Right, tx);
        }
        TerminalFocusUp => {
            focus_toward(state, Toward::Up, tx);
        }
        TerminalFocusDown => {
            focus_toward(state, Toward::Down, tx);
        }
        TerminalSplitVertical => split(state, Direction::Vertical, tx),
        TerminalSplitHorizontal => split(state, Direction::Horizontal, tx),
        TerminalToggleZoom => toggle_view(state, false, tx),
        TerminalToggleMaximize => toggle_view(state, true, tx),
        SessionClose | TerminalClose => close(state, tx),
        SessionHistoryBack => walk_history(state, -1, tx),
        SessionHistoryForward => walk_history(state, 1, tx),
        ShelfCarryLeft => super::shelf::carry(state, -1, tx),
        ShelfCarryRight => super::shelf::carry(state, 1, tx),
        ShelfSendToShelf => super::shelf::send_to_shelf(state, tx),
        ShelfEqualizeStack => super::divider::equalize_stack(state, tx),
        ShelfFewerTiles => super::shelf::step_width(state, true, tx),
        ShelfMoreTiles => super::shelf::step_width(state, false, tx),
        DesktopOverview => super::overview::toggle(state, tx),
        ArrangeToggle => super::arrange::toggle(state, tx),
        SessionOrchestrator => show_dispatcher(state, tx),
        TerminalOpen => focus_active(state, tx),
        TilePopOut => super::windows::toggle(state, tx),
        TerminalFind => {
            find(state, tx);
        }
        MarkdownSendAnnotations => {
            if !crate::review::open_send(state, tx) {
                crate::markdown::sending::send_key(state, tx);
            }
            return true;
        }
        TerminalSendAnnotations => {
            crate::annotations::draft::send_key(state, tx);
            return true;
        }
        _ => return false,
    }
    if goes_to_a_desktop(action) {
        crate::shell::show_desktop(state, tx);
    }
    true
}

fn show_dispatcher(state: &mut State, tx: &mut Tx) {
    let facts = &state.facts;
    let Some(shown) = state.window.on_screen(facts) else {
        return;
    };
    let dispatcher = facts
        .sessions
        .iter()
        .find(|s| s.id == shown)
        .and_then(|s| s.dispatcher_session_id.as_ref())
        .filter(|d| facts.sessions.iter().any(|s| &s.id == *d))
        .cloned();
    if let Some(dispatcher) = dispatcher {
        crate::sidebar::open_agent(state, &dispatcher, tx);
    }
}

fn focus_active(state: &mut State, tx: &mut Tx) {
    if state.window.view != crate::shell::View::Desktop {
        return;
    }
    let Some(desktop) = state.facts.current_desktop() else {
        return;
    };
    let leaf = state.window.desk.acting_leaf(desktop);
    let desktop = desktop.id.clone();
    give_keyboard(state, &desktop, &leaf, tx);
}

fn sort(state: &mut State, profile: &str, tx: &mut Tx) {
    let desktops: Vec<Desktop> = state
        .facts
        .desktops
        .iter()
        .filter(|d| d.profile_id.as_str() == profile)
        .cloned()
        .collect();
    let previous: Vec<String> = model::ordered_desktops(&desktops)
        .into_iter()
        .map(|d| d.id.clone())
        .collect();
    let undo = Action::SetDesktopOrder {
        profile: profile.to_owned(),
        desktops: previous,
    };
    set_order(
        state,
        profile,
        model::sorted_desktop_ids(&desktops),
        move |state, tx| {
            state
                .window
                .notify_offering("Desktops sorted".into(), "Undo", undo, tx)
        },
        tx,
    );
}

fn put_home_back(state: &mut State, profile: &str, tx: &mut Tx) {
    let profile_id = profile.to_owned();
    state.act(
        |request_id| DesktopResetHomeMessage {
            request_id,
            profile_id: attn_protocol::ProfileRef::new(profile_id),
            ..DesktopResetHomeMessage::new()
        },
        Refused::Bare,
        |_, _, _| {},
        tx,
    );
}

fn set_order(
    state: &mut State,
    profile: &str,
    desktop_ids: Vec<String>,
    done: impl FnOnce(&mut State, &mut Tx) + 'static,
    tx: &mut Tx,
) {
    let profile_id = profile.to_owned();
    state.act(
        |request_id| DesktopSetOrderMessage {
            request_id,
            profile_id: attn_protocol::ProfileRef::new(profile_id),
            desktop_ids,
            ..DesktopSetOrderMessage::new()
        },
        Refused::Bare,
        move |state, _, tx| done(state, tx),
        tx,
    );
}

pub(crate) fn find(state: &mut State, tx: &mut Tx) -> bool {
    let Some(id) = state.window.keyboard_terminal(&state.facts) else {
        return crate::markdown::open_find(state, tx);
    };
    state.terminals.open_find(&id, tx);
    true
}

fn goes_to_a_desktop(action: &Action) -> bool {
    use Action::*;
    matches!(
        action,
        GoToDesktop { .. }
            | OpenTile { .. }
            | DesktopSelect1
            | DesktopSelect2
            | DesktopSelect3
            | DesktopSelect4
            | DesktopSelect5
            | DesktopSelect6
            | DesktopSelect7
            | DesktopSelect8
            | DesktopSelect9
            | DesktopSend1
            | DesktopSend2
            | DesktopSend3
            | DesktopSend4
            | DesktopSend5
            | DesktopSend6
            | DesktopSend7
            | DesktopSend8
            | DesktopSend9
            | SessionPrev
            | SessionNext
            | SessionHistoryBack
            | SessionHistoryForward
    )
}

pub(crate) fn goes_to_another(state: &State) -> bool {
    let facts = &state.facts;
    let Some(current) = facts.current_desktop() else {
        return false;
    };
    state
        .requests
        .waits_for(|command| match command["cmd"].as_str() {
            Some("desktop_create" | "desktop_move_leaf") => true,
            Some("desktop_set_current" | "desktop_show_leaf") => {
                command["desktop_id"] != current.id.as_str()
            }
            Some("desktop_show_session") => !(current.panes.iter())
                .any(|pane| command["session_id"] == pane.session_id.as_str()),
            _ => false,
        })
}

fn slot_of(action: &Action) -> u32 {
    let id = action.id();
    id[id.len() - 1..]
        .parse()
        .expect("a desktop action's id ends in its slot")
}

fn profile(state: &State) -> Option<String> {
    let selected = &state.facts.profiles.selected;
    (!selected.is_empty()).then(|| selected.clone())
}

fn slot_desktop_id(profile: &str, slot: u32) -> String {
    format!("{profile}/desktop_{slot}")
}

fn set_current(state: &mut State, desktop: &str, refused: Refused, tx: &mut Tx) {
    let Some(profile_id) = profile(state) else {
        return;
    };
    let active = state
        .facts
        .desktops
        .iter()
        .find(|d| d.id == desktop)
        .map(|d| d.active_pane_id.clone());
    if state.facts.connection != attn_client::Connection::Connected
        && let Some(leaf) = &active
    {
        give_keyboard(state, desktop, leaf, tx);
        show_here(state, desktop, leaf, tx);
        return;
    }
    state.window.desk.awaited = None;
    if let Some(leaf) = &active {
        give_keyboard(state, desktop, leaf, tx);
    }
    let desktop_id = desktop.to_owned();
    let going = desktop.to_owned();
    state.ask(
        |request_id| DesktopSetCurrentMessage {
            request_id,
            profile_id: attn_protocol::ProfileRef::new(profile_id),
            desktop_id,
            ..DesktopSetCurrentMessage::new()
        },
        move |state: &mut State, answer, tx: &mut Tx| {
            if let Err(reason) = answer.outcome() {
                refused_switch(state, &going, refused, reason, tx);
            }
        },
        tx,
    );
}

fn refused_switch(state: &mut State, going: &str, refused: Refused, reason: String, tx: &mut Tx) {
    let text = if take_back_ahead(state, going, tx) {
        Some(lost_while_switching(&reason))
    } else {
        refused.say(reason)
    };
    if let Some(text) = text {
        state.window.notify(text, tx);
    }
}

pub(crate) fn take_back_ahead(state: &mut State, going: &str, tx: &mut Tx) -> bool {
    let ahead = state.window.keyboard_ahead(&state.facts)
        && state
            .window
            .keyboard
            .as_ref()
            .is_some_and(|h| h.desktop == going);
    let Some(shown) = state.facts.current_desktop().filter(|_| ahead) else {
        return false;
    };
    let (desktop, leaf) = (shown.id.clone(), shown.active_pane_id.clone());
    move_keyboard(state, &desktop, &leaf, tx)
}

pub(crate) fn lost_while_switching(reason: &str) -> String {
    format!("Input typed while switching could not be delivered: {reason}")
}

fn select_slot(state: &mut State, slot: u32, tx: &mut Tx) {
    let Some(profile_id) = profile(state) else {
        return;
    };
    let facts = &state.facts;
    let Some(target) = facts
        .desktops
        .iter()
        .find(|d| d.shortcut_slot == Some(slot as i64))
    else {
        let creating = state.requests.waits_for(|command| {
            command["cmd"] == "desktop_create" && command["shortcut_slot"] == slot
        });
        if !creating {
            state.act(
                |request_id| DesktopCreateMessage {
                    request_id,
                    profile_id: attn_protocol::ProfileRef::new(profile_id),
                    shortcut_slot: Some(slot as i64),
                    ..DesktopCreateMessage::new()
                },
                Refused::Bare,
                |_, _, _| {},
                tx,
            );
        }
        return;
    };
    let current = facts.current_desktop().map(|d| d.id.as_str());
    let previous = state.window.desk.previous_desktop.as_deref();
    let to = match previous {
        Some(previous) if current == Some(&target.id) => previous.to_owned(),
        _ => target.id.clone(),
    };
    set_current(state, &to, Refused::Bare, tx);
}

fn send_to_slot(state: &mut State, slot: u32, follow: bool, tx: &mut Tx) {
    let Some(profile_id) = profile(state) else {
        return;
    };
    let Some((source, leaf)) = state.window.acting(&state.facts) else {
        return;
    };
    if source.shortcut_slot == Some(slot as i64) {
        return;
    }
    let source_desktop_id = source.id.clone();
    let target = slot_desktop_id(&profile_id, slot);
    state.act(
        |request_id| DesktopMoveLeafMessage {
            request_id,
            source_desktop_id,
            target_shortcut_slot: Some(slot as i64),
            leaf_id: leaf,
            ..DesktopMoveLeafMessage::new()
        },
        Refused::Bare,
        move |state, _, tx| {
            if follow {
                set_current(state, &target, Refused::Bare, tx);
            }
        },
        tx,
    );
}

fn ordered_desktops(state: &State) -> Vec<&Desktop> {
    let mut desktops: Vec<&Desktop> = state.facts.desktops.iter().collect();
    desktops.sort_by(|a, b| a.order_key.cmp(&b.order_key));
    desktops
}

pub(crate) fn move_to_desktop(
    state: &mut State,
    source: &str,
    target: Option<String>,
    leaf: &str,
    tx: &mut Tx,
) {
    if target.as_deref() == Some(source) {
        return;
    }
    if let Some(desktop) = &target {
        crate::sidebar::open_desktop(state, desktop, tx);
    }
    let (from, landing, moved) = (source.to_owned(), target.clone(), leaf.to_owned());
    state.ask(
        |request_id| DesktopMoveLeafMessage {
            request_id,
            source_desktop_id: source.to_owned(),
            target_desktop_id: target,
            leaf_id: leaf.to_owned(),
            ..DesktopMoveLeafMessage::new()
        },
        move |state: &mut State, answer, tx: &mut Tx| {
            finish_move_to_desktop(state, answer, &from, landing, moved, tx);
        },
        tx,
    );
}

pub(super) fn finish_move_to_desktop(
    state: &mut State,
    answer: crate::requests::Answer,
    from: &str,
    landing: Option<String>,
    moved: String,
    tx: &mut Tx,
) {
    let new = landing.is_none();
    match answer.outcome() {
        Ok(reply) => {
            let parsed = reply.parse::<ProfileActionResultMessage>();
            let final_leaf = parsed
                .as_ref()
                .and_then(|r| r.pane_id.clone())
                .filter(|id| !id.is_empty())
                .unwrap_or(moved);
            match landing {
                Some(desktop) => {
                    give_keyboard(state, &desktop, &final_leaf, tx);
                }
                None => {
                    let made = parsed.and_then(|r| r.desktops?.into_iter().find(|d| d.id != from));
                    if let Some(desktop) = made {
                        crate::sidebar::open_desktop(state, &desktop.id, tx);
                        give_keyboard(state, &desktop.id, &final_leaf, tx);
                    }
                }
            }
        }
        Err(error) => {
            let what = if new {
                "Could not move that tile to a new desktop"
            } else {
                "Could not move that tile"
            };
            state.window.notify(format!("{what}: {error}"), tx);
        }
    }
}

fn move_with_delegates(state: &mut State, desktop: &str, tx: &mut Tx) {
    let Some((source, leaf)) = state.window.acting(&state.facts) else {
        return;
    };
    if source.id == desktop {
        return;
    }
    let source_desktop_id = source.id.clone();
    let target_desktop_id = Some(desktop.to_owned());
    state.act(
        |request_id| DesktopMoveLeafMessage {
            request_id,
            source_desktop_id,
            target_desktop_id,
            leaf_id: leaf,
            with_delegates: Some(true),
            ..DesktopMoveLeafMessage::new()
        },
        Refused::Prefixed("Could not move that tile"),
        |_, _, _| {},
        tx,
    );
}

fn step_desktop(state: &mut State, step: i32, tx: &mut Tx) {
    let desktops = ordered_desktops(state);
    let Some(current) = state.facts.current_desktop() else {
        return;
    };
    let n = desktops.len() as i32;
    let Some(at) = desktops.iter().position(|d| d.id == current.id) else {
        return;
    };
    let to = desktops[((at as i32 + step + n) % n) as usize].id.clone();
    set_current(state, &to, Refused::Bare, tx);
}

pub(crate) fn show_unseen(state: &mut State, tx: &mut Tx) -> bool {
    let Some(desktop) = state.facts.current_desktop().map(|d| d.id.clone()) else {
        return false;
    };
    let Some(leaf) = state.window.desk.row(&desktop).unseen.first().cloned() else {
        return false;
    };
    crate::shell::show_desktop(state, tx);
    state.window.follow_next_turn = false;
    show_leaf(state, &desktop, &leaf, tx);
    true
}

pub(crate) fn show_leaf(state: &mut State, desktop: &str, leaf: &str, tx: &mut Tx) {
    show_leaf_as(state, desktop, leaf, true, tx);
}

pub(crate) struct Docked {
    pub(crate) desktop: String,
    pub(crate) anchor: Option<String>,
    pub(crate) tile: String,
    pub(crate) kind: &'static str,
    pub(crate) params: String,
    pub(crate) refused: &'static str,
}

pub(crate) fn show_or_dock(state: &mut State, shown: Option<String>, docked: Docked, tx: &mut Tx) {
    let Docked {
        desktop,
        anchor,
        tile,
        kind,
        params,
        refused,
    } = docked;
    if let Some(shown) = shown {
        crate::shell::show_desktop(state, tx);
        show_leaf(state, &desktop, &shown, tx);
        return;
    }
    let goes_to = (desktop.clone(), tile.clone());
    state.act(
        move |request_id| attn_protocol::DesktopDockTileMessage {
            request_id,
            desktop_id: desktop,
            anchor_id: anchor,
            tile_id: tile,
            tile_kind: kind.into(),
            tile_params: Some(params),
            edge: attn_protocol::LayoutDockEdge::Right,
            ..attn_protocol::DesktopDockTileMessage::new()
        },
        Refused::Prefixed(refused),
        move |state, _, tx| {
            let (desktop, tile) = goes_to;
            crate::shell::show_desktop(state, tx);
            show_leaf(state, &desktop, &tile, tx);
        },
        tx,
    );
}

fn show_leaf_as(state: &mut State, desktop: &str, leaf: &str, announced: bool, tx: &mut Tx) {
    give_keyboard(state, desktop, leaf, tx);
    show_leaf_only(state, desktop, leaf, announced, tx);
}

pub(crate) fn reveal_leaf(
    state: &mut State,
    desktop: &str,
    leaf: &str,
    keyboard: bool,
    tx: &mut Tx,
) {
    crate::shell::show_desktop(state, tx);
    if keyboard {
        give_keyboard(state, desktop, leaf, tx);
    }
    show_leaf_only(state, desktop, leaf, true, tx);
    if keyboard {
        arrival::hand_keyboard(state);
    }
}

fn show_leaf_only(state: &mut State, desktop: &str, leaf: &str, announced: bool, tx: &mut Tx) {
    if state.window.desk.pick(desktop, leaf) {
        tx.instant();
    }
    if show_here(state, desktop, leaf, tx) {
        return;
    }
    let awaited = arrival::Shown::Leaf {
        desktop: desktop.to_owned(),
        leaf: leaf.to_owned(),
    };
    arrival::expect(state, awaited.clone(), announced, tx);
    let (desktop_id, leaf_id, going) = (desktop.to_owned(), leaf.to_owned(), desktop.to_owned());
    state.ask(
        |request_id| DesktopShowLeafMessage {
            request_id,
            desktop_id,
            leaf_id,
            ..DesktopShowLeafMessage::new()
        },
        move |state: &mut State, answer, tx: &mut Tx| {
            if let Err(reason) = answer.outcome() {
                let text = if take_back_ahead(state, &going, tx) {
                    lost_while_switching(&reason)
                } else {
                    format!("Could not show that tile: {reason}")
                };
                state.window.notify(text, tx);
                arrival::forget(state, &awaited);
            }
        },
        tx,
    );
}

pub(crate) fn activate(state: &mut State, desktop: &str, leaf: &str, tx: &mut Tx) {
    activate_as(state, desktop, leaf, true, tx);
}

pub(crate) fn activate_started(state: &mut State, desktop: &str, leaf: &str, tx: &mut Tx) {
    activate_as(state, desktop, leaf, false, tx);
}

fn activate_as(state: &mut State, desktop: &str, leaf: &str, announced: bool, tx: &mut Tx) {
    give_keyboard(state, desktop, leaf, tx);
    if !is_active(state, desktop, leaf) {
        show_leaf_only(state, desktop, leaf, announced, tx);
    }
}

pub(crate) fn activate_pressed(state: &mut State, desktop: &str, leaf: &str, tx: &mut Tx) {
    let switched = state
        .window
        .keyboard
        .as_ref()
        .is_none_or(|holder| holder.desktop != desktop || holder.pane != leaf);
    if !tx.focus_within(&format!("tile.{leaf}")) {
        tx.blur();
    }
    if switched {
        crate::chat::stop_reading(state);
    }
    super::header_pop::pressed_a_tile(state);
    hold_keyboard(state, desktop, leaf);
    crate::focus::enter_tile_pressed(state, leaf, tx);
    crate::asks::tile::pressed(state, leaf);
    crate::focus::sync_tile_keyboard(state, tx);
    crate::notebook::finder_takes_keyboard(state, leaf, tx);
    if !is_active(state, desktop, leaf) {
        show_leaf_only(state, desktop, leaf, true, tx);
    }
}

pub(crate) fn show_here(state: &mut State, desktop: &str, leaf: &str, tx: &mut Tx) -> bool {
    if state.facts.connection == attn_client::Connection::Connected {
        return false;
    }
    if state.window.tile.is_some() {
        return true;
    }
    let away = state.window.away.get_or_insert_with(Default::default);
    away.current = desktop.to_owned();
    away.active.insert(desktop.to_owned(), leaf.to_owned());
    keep_away_active(state);
    let facts = state.facts.clone();
    state.window.follow(&facts);
    super::settle(state, tx);
    crate::follow_terminals(state, tx);
    crate::focus::sync_tile_keyboard(state, tx);
    let keyboard = state.window.keyboard_terminal(&state.facts);
    state.terminals.focus(keyboard);
    true
}

pub(crate) fn keep_away_active(state: &mut State) {
    if state.window.tile.is_some() {
        return;
    }
    if state.facts.connection == attn_client::Connection::Connected {
        if state.window.away.take().is_some()
            && let Some(desktop) = state.facts.current_desktop()
        {
            let (desktop, leaf) = (desktop.id.clone(), desktop.active_pane_id.clone());
            hold_keyboard(state, &desktop, &leaf);
        }
        return;
    }
    let Some(away) = state.window.away.clone() else {
        return;
    };
    let facts = std::sync::Arc::make_mut(&mut state.facts);
    let mut changed: Option<Vec<attn_client::Desktop>> = None;
    for (at, desktop) in facts.desktops.iter().enumerate() {
        let Some(leaf) = away.active.get(&desktop.id) else {
            continue;
        };
        if leaf.is_empty()
            || desktop.active_pane_id == *leaf
            || !desktop.leaves().iter().any(|l| l.id == *leaf)
        {
            continue;
        }
        changed.get_or_insert_with(|| (*facts.desktops).clone())[at] =
            attn_client::Desktop::from(attn_protocol::Desktop {
                active_pane_id: leaf.clone(),
                ..(**desktop).clone()
            });
    }
    if let Some(desktops) = changed {
        facts.desktops = std::sync::Arc::new(desktops);
    }
    let desktop = away.current;
    if !facts.desktops.iter().any(|d| d.id == desktop) {
        return;
    }
    let selected = facts.profiles.selected.clone();
    if facts
        .profiles
        .all
        .iter()
        .any(|p| p.id.as_str() == selected && p.current_desktop_id != desktop)
    {
        let mut profiles = (*facts.profiles).clone();
        for profile in profiles
            .all
            .iter_mut()
            .filter(|p| p.id.as_str() == selected)
        {
            profile.current_desktop_id.clone_from(&desktop);
        }
        facts.profiles = std::sync::Arc::new(profiles);
    }
}

fn is_active(state: &State, desktop: &str, leaf: &str) -> bool {
    state
        .facts
        .current_desktop()
        .is_some_and(|d| d.id == desktop && d.active_pane_id == leaf)
}

pub(crate) fn give_keyboard(state: &mut State, desktop: &str, leaf: &str, tx: &mut Tx) {
    if move_keyboard(state, desktop, leaf, tx) {
        let text = lost_while_switching("the keyboard moved on before its desktop showed");
        state.window.notify(text, tx);
    }
}

fn move_keyboard(state: &mut State, desktop: &str, leaf: &str, tx: &mut Tx) -> bool {
    let ahead = state.window.ahead_terminal(&state.facts);
    tx.blur();
    crate::chat::stop_reading(state);
    state.window.hold_keyboard(desktop, leaf);
    let lost = drop_left_behind(state, ahead);
    crate::follow_terminals(state, tx);
    crate::focus::sync_tile_keyboard(state, tx);
    crate::notebook::finder_takes_keyboard(state, leaf, tx);
    lost
}

pub(crate) fn drop_left_behind(state: &mut State, ahead: Option<String>) -> bool {
    ahead.is_some_and(|terminal| {
        state.window.keyboard_terminal(&state.facts).as_deref() != Some(terminal.as_str())
            && state.terminals.discard_held(&terminal)
    })
}

fn hold_keyboard(state: &mut State, desktop: &str, leaf: &str) {
    state.window.hold_keyboard(desktop, leaf);
    let keyboard = state.window.keyboard_terminal(&state.facts);
    state.terminals.focus(keyboard);
}

pub(crate) fn focus_toward(state: &mut State, toward: Toward, tx: &mut Tx) -> Option<String> {
    if super::overview::open(state).is_some() {
        return super::overview::step(state, toward, tx);
    }
    let edge = match toward {
        Toward::Left | Toward::Up => -1,
        Toward::Right | Toward::Down => 1,
    };
    let desktop = state.facts.current_desktop()?.id.clone();
    let next = tile_toward(state, toward);
    match &next {
        Some(leaf) => show_leaf(state, &desktop, leaf, tx),
        None => leave_pane(state, toward, edge, tx),
    }
    next
}

pub(super) fn tile_toward(state: &State, toward: Toward) -> Option<String> {
    let desktop = state.facts.current_desktop()?;
    let desk = &state.window.desk;
    let (_, plan) = desk.plan(&state.facts, desktop)?;
    let active = desk.acting_leaf(desktop);
    let row_state = desk.row(&desktop.id);
    let vertical = matches!(toward, Toward::Up | Toward::Down);
    let zoomed_column = (vertical && row_state.view == View::Zoomed)
        .then(|| plan.screen.iter().find(|c| c.holds(&active)))
        .flatten()
        .map(|c| Column {
            node: c.node.zoomed_toward(&active),
            ..c.clone()
        });
    let row: Vec<_> = match row_state.view {
        View::Focused(_) => Vec::new(),
        _ => plan
            .before
            .iter()
            .chain(&plan.screen)
            .chain(&plan.after)
            .filter(|c| {
                c.holds(&active) || !c.leaf_ids.iter().any(|id| row_state.held.contains(id))
            })
            .map(|c| match &zoomed_column {
                Some(zoomed) if c.holds(&active) => zoomed,
                _ => c,
            })
            .collect(),
    };
    layout::step(&row, &active, toward, &row_state.focus_order)
}

fn leave_pane(state: &mut State, toward: Toward, edge: i32, tx: &mut Tx) {
    let vertical = matches!(toward, Toward::Up | Toward::Down);
    if vertical && crate::sidebar::queue_flow(state) {
        crate::sidebar::step(state, edge as isize, tx);
    } else {
        step_desktop(state, edge, tx);
    }
}

fn split(state: &mut State, direction: Direction, tx: &mut Tx) {
    let Some((desktop, leaf)) = state.window.acting(&state.facts) else {
        return;
    };
    let desktop = desktop.id.clone();
    split_at(state, &desktop, &leaf, direction, tx);
}

pub(super) fn split_at(
    state: &mut State,
    desktop: &str,
    leaf: &str,
    direction: Direction,
    tx: &mut Tx,
) {
    let session = state
        .facts
        .desktops
        .iter()
        .find(|d| d.id == desktop)
        .and_then(|d| super::view::pane_of(d, leaf))
        .map(|p| p.session_id.clone());
    if let Some(why) = session.and_then(|s| crate::outpost::unreachable(state, &s)) {
        state.window.notify(why, tx);
        return;
    }
    let Some(desktop) = state.facts.desktops.iter().find(|d| d.id == desktop) else {
        return;
    };
    let Some(pane) = super::view::pane_of(desktop, leaf) else {
        return;
    };
    let Some(base) = state
        .facts
        .sessions
        .iter()
        .find(|s| s.id.as_str() == pane.session_id)
    else {
        return;
    };
    let Some(profile_id) = profile(state) else {
        return;
    };
    let id = uuid::Uuid::new_v4().to_string();
    let spawn = SpawnSessionMessage {
        id: attn_protocol::SessionID::new(&id),
        cwd: base.directory.as_unverified_str().to_owned(),
        host: base.host.clone().filter(|h| !h.is_empty()),
        placement: Some(SessionPlacement {
            desktop_id: Some(desktop.id.clone()),
            direction: Some(match direction {
                Direction::Vertical => attn_protocol::LayoutSplitDirection::Vertical,
                Direction::Horizontal => attn_protocol::LayoutSplitDirection::Horizontal,
            }),
            anchor_pane_id: Some(pane.pane_id.clone()),
            ask_id: None,
            ask_command: None,
            move_check: None,
            chat_sign_in: None,
        }),
        agent: "shell".into(),
        cols: 80,
        rows: 24,
        spawned_from: Some(base.id.clone()),
        profile_id: ProfileID::new(profile_id),
        ..SpawnSessionMessage::new()
    };
    let started = arrival::Shown::Session(id.clone());
    arrival::expect(state, started.clone(), false, tx);
    let session = id.clone();
    state.ask_as(
        id.clone(),
        &spawn,
        move |state: &mut State, answer, tx: &mut Tx| {
            if let Err(reason) = answer.outcome() {
                arrival::forget(state, &started);
                if crate::launch_tile::launch_of(&state.facts, &session).is_none() {
                    state.window.notify(reason, tx);
                }
            }
        },
        tx,
    );
    state.window.desk.split = Some(id);
}

pub(super) fn focus_leaf(state: &mut State, desktop: &str, leaf: &str, tx: &mut Tx) {
    activate(state, desktop, leaf, tx);
    state.window.desk.row_mut(desktop).view = View::Focused(leaf.to_owned());
    super::arrange::follow(state);
    crate::sidebar::give_way_to_an_agent_alone(state, tx);
    tx.instant();
}

pub(super) fn return_to_row(state: &mut State, desktop: &str, tx: &mut Tx) {
    state.window.desk.row_mut(desktop).view = View::Normal;
    tx.instant();
}

fn toggle_view(state: &mut State, focus: bool, tx: &mut Tx) {
    let Some((desktop, active)) = state.window.acting(&state.facts) else {
        return;
    };
    let row = state.window.desk.row_mut(&desktop.id);
    let was_alone = matches!(row.view, View::Focused(_));
    row.view = match (&row.view, focus) {
        (View::Focused(_), true) | (View::Zoomed, false) => View::Normal,
        (_, true) => View::Focused(active),
        (_, false) => View::Zoomed,
    };
    if was_alone != matches!(row.view, View::Focused(_)) {
        super::arrange::follow(state);
        crate::sidebar::give_way_to_an_agent_alone(state, tx);
        tx.instant();
    }
}

pub(crate) fn escape(state: &mut State, tx: &mut Tx) -> bool {
    if super::peek::close(state, tx) {
        return true;
    }
    let Some(desktop) = state.facts.current_desktop() else {
        return false;
    };
    if state.window.desk.drag.take().is_some() {
        return true;
    }
    let row = state.window.desk.row_mut(&desktop.id);
    if !matches!(row.view, View::Focused(_)) {
        return false;
    }
    row.view = View::Normal;
    tx.instant();
    true
}

fn close(state: &mut State, tx: &mut Tx) {
    if !state.window.tiles_in_front() {
        return;
    }
    let Some(desktop) = state.facts.current_desktop() else {
        return;
    };
    let desktop_id = desktop.id.clone();
    let Some(tree) = desktop.tree() else {
        super::close::request(state, &desktop_id, tx);
        return;
    };
    let acting = crate::browser::address_tile(tx.focused())
        .map_or_else(|| state.window.desk.acting_leaf(desktop), str::to_owned);
    let Some(Node::Leaf(leaf)) = tree.find_leaf(&acting) else {
        return;
    };
    let (leaf_id, kind) = (leaf.id.clone(), leaf.kind.clone());
    let session = desktop
        .panes
        .iter()
        .find(|p| p.pane_id == leaf_id)
        .map(|p| p.session_id.clone());
    match kind {
        LeafKind::Tile { .. }
            if crate::browser::close_shown_tab(
                state,
                &attn_client::TileKey {
                    desktop: desktop_id.clone(),
                    tile: leaf_id.clone(),
                },
                tx,
            ) => {}
        LeafKind::Tile { .. } => remove_tile(state, desktop_id, leaf_id, tx),
        LeafKind::Pane => {
            if let Some(reason) = session
                .as_deref()
                .and_then(|id| state.facts.sessions.iter().find(|s| s.id.as_str() == id))
                .filter(|s| crate::sidebar::bots::runs_as_a_bot(&state.facts, s))
                .and_then(|s| crate::sidebar::session_menu::protected(&state.facts, s))
            {
                state.window.notify(reason, tx);
                return;
            }
            if session
                .as_deref()
                .is_some_and(|s| crate::outpost::refuse_unless_recoverable(state, s, tx))
            {
                return;
            }
            let advance = session
                .as_deref()
                .map(attn_protocol::SessionID::new)
                .and_then(|id| crate::sidebar::actions::CloseAdvance::from_screen(state, &id));
            let closing_on = desktop_id.clone();
            let shows_asked = state.window.shows_asked;
            state.act(
                |request_id| DesktopCloseTileMessage {
                    request_id,
                    desktop_id,
                    tile_id: leaf_id,
                    ..DesktopCloseTileMessage::new()
                },
                Refused::Prefixed(CLOSE_REFUSED),
                move |state, reply, tx| {
                    if let Some(advance) = advance
                        && state.window.tiles_in_front()
                        && state.window.shows_asked == shows_asked
                        && state
                            .facts
                            .current_desktop()
                            .is_some_and(|desktop| desktop.id == closing_on)
                        && state.window.desk.awaited.is_none()
                        && let Some(closed) = reply
                            .parse::<ProfileActionResultMessage>()
                            .and_then(|result| result.closed_session_id)
                    {
                        advance.after_tile_close(state, &closed, tx);
                    }
                },
                tx,
            );
        }
    }
}

const CLOSE_REFUSED: &str = "Could not close that tile";

pub(crate) fn remove_tile(state: &mut State, desktop_id: String, leaf_id: String, tx: &mut Tx) {
    let page = attn_client::TileKey {
        desktop: desktop_id.clone(),
        tile: leaf_id.clone(),
    };
    let closed = crate::browser::closed::tile(state, &page);
    state.act(
        |request_id| DesktopRemoveLeafMessage {
            request_id,
            desktop_id,
            leaf_id,
            ..DesktopRemoveLeafMessage::new()
        },
        Refused::Prefixed(CLOSE_REFUSED),
        move |state, _, _| crate::browser::closed::remember(state, closed),
        tx,
    );
}

fn walk_history(state: &mut State, step: i32, tx: &mut Tx) {
    let facts = &state.facts;
    let history = &mut state.window.desk.history;
    let mut kept: Vec<Visit> = Vec::new();
    let mut shown = 0;
    for (i, mut visit) in history.entries.drain(..).enumerate() {
        if follow_visit(facts, &mut visit) && kept.last() != Some(&visit) {
            kept.push(visit);
        }
        if i == history.at {
            shown = kept.len().saturating_sub(1);
        }
    }
    history.entries = kept;
    history.at = shown;
    let len = history.entries.len();
    let Some(at) = shown
        .checked_add_signed(step as isize)
        .filter(|at| *at < len)
    else {
        return;
    };
    history.at = at;
    let Visit { desktop, leaf } = history.entries[at].clone();
    show_leaf(state, &desktop, &leaf, tx);
}

fn follow_visit(facts: &Facts, visit: &mut Visit) -> bool {
    let holds = |d: &&Desktop| leaf_ids(d).contains(&visit.leaf);
    if facts
        .desktops
        .iter()
        .find(|d| d.id == visit.desktop)
        .is_some_and(|d| holds(&d))
    {
        return true;
    }
    let mut holders = facts.desktops.iter().filter(holds);
    match (holders.next(), holders.next()) {
        (Some(desktop), None) => {
            visit.desktop = desktop.id.clone();
            true
        }
        _ => false,
    }
}
