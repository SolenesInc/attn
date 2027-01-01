use std::cell::OnceCell;
use std::collections::{HashMap, HashSet};

use attn_client::Facts;
use attn_protocol::{
    ActorView, ClosedDispatcher, Seed, Session, SessionID, SessionLedgerEntry, WaitTender,
};
use attn_ui::Tokens;
use attn_ui::blocks::{Block, HeaderPiece, Inline, Popover, Prose, Stack, chain_mark};
use attn_ui::system::{
    DotShape, DotSize, IconSize, ListRow, Size, Tone, TreeLines, Type, dot, glyph, keys_hint, tag,
    words,
};
use rune::{Color, El, Key, KeyEvent, Tx, col};
use rune_kit::Placement;

use super::agent_card::{
    Card, Go, Link, doing, follow, go_button, go_to_seed, goes, held, name_of, role_ink, select,
    who,
};
use super::fit::{Level, Widths};
use super::header_pop::{self, Pop, What};
use super::role_icon::Mark;
use crate::State;
use crate::sidebar::model::{display_name, harness_label};

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Trigger {
    text: String,
    label: String,
    mark: Mark,
    leads: bool,
}

impl Trigger {
    pub(crate) fn label(&self) -> &str {
        &self.label
    }

    /// The mark as a script names it: `icon` and a name of attn's icons, or `letter` and it.
    pub(crate) fn marked(&self) -> (&'static str, String) {
        self.mark.named()
    }
}

fn dispatched_by_party(session: &Session) -> bool {
    session.dispatcher.as_ref().is_some_and(|d| {
        d.r#ref.as_str().starts_with("member:") || d.r#ref.as_str().starts_with("session:")
    })
}

fn waiting(facts: &Facts) -> impl Iterator<Item = (&Seed, &WaitTender)> {
    facts
        .garden
        .of(&facts.profiles.selected)
        .iter()
        .filter_map(|seed| {
            let wait = crate::garden::model::open_wait(seed)?;
            Some((seed.as_ref(), wait.tender.as_ref()?))
        })
}

fn closed_above(facts: &Facts) -> impl Iterator<Item = &ClosedDispatcher> {
    let above_live = facts
        .sessions
        .iter()
        .flat_map(|s| s.closed_dispatchers.iter().flatten());
    let above_dormant =
        waiting(facts).flat_map(|(_, tender)| tender.closed_dispatchers.iter().flatten());
    above_live.chain(above_dormant)
}

pub(crate) fn links(facts: &Facts) -> Vec<Link<'_>> {
    let mut seen: HashSet<&str> = facts.sessions.iter().map(|s| s.id.as_str()).collect();
    let dormant: Vec<Link<'_>> = waiting(facts)
        .filter(|(_, tender)| seen.insert(tender.session_id.as_str()))
        .map(|(seed, tender)| Link::Dormant(seed, tender))
        .collect();
    let closed: Vec<Link<'_>> = closed_above(facts)
        .filter(|above| seen.insert(above.entry.id.as_str()))
        .map(|above| Link::Closed(&above.entry, Some(above)))
        .collect();
    facts
        .sessions
        .iter()
        .map(Link::Live)
        .chain(dormant)
        .chain(closed)
        .collect()
}

pub(crate) fn closed_entry<'a>(id: &str, state: &'a State) -> Option<&'a SessionLedgerEntry> {
    if state.facts.sessions.iter().any(|s| s.id.as_str() == id) {
        return None;
    }
    state.terminals.references().closed_session(id).or_else(|| {
        closed_above(&state.facts)
            .map(|above| &above.entry)
            .find(|entry| entry.id.as_str() == id)
    })
}

/// Opens what is left of an agent that no longer runs: its entry in the ledger, or the seed it
/// waits on. Answers whether `id` is such an agent.
pub(crate) fn open_record(state: &mut State, id: &SessionID, tx: &mut Tx) -> bool {
    if state.facts.sessions.iter().any(|s| s.id == *id) {
        return false;
    }
    let seed = waiting(&state.facts).find(|(_, tender)| tender.session_id == *id);
    let go = match seed.map(|(seed, _)| seed.id.clone()) {
        Some(seed) => Go::Seed(seed),
        None if closed_entry(id.as_str(), state).is_some() => Go::Ledger(id.clone()),
        None => return false,
    };
    follow(state, &go, None, tx);
    true
}

fn dispatched(session: &Session) -> bool {
    session.delegation_role.is_some()
        || session.dispatcher_session_id.is_some()
        || dispatched_by_party(session)
}

fn dispatchers(facts: &Facts) -> impl Iterator<Item = &attn_protocol::SessionID> {
    let of_live = (facts.sessions.iter()).filter_map(|s| s.dispatcher_session_id.as_ref());
    let of_dormant = waiting(facts).filter_map(|(_, t)| t.dispatcher_session_id.as_ref());
    let of_closed = closed_above(facts).filter_map(|c| c.dispatcher_session_id.as_ref());
    of_live.chain(of_dormant).chain(of_closed)
}

pub(crate) fn shown(session: &Session, facts: &Facts) -> bool {
    dispatched(session) || dispatchers(facts).any(|id| *id == session.id)
}

pub(crate) struct Dispatchers<'a> {
    facts: &'a Facts,
    ids: OnceCell<HashSet<&'a attn_protocol::SessionID>>,
}

impl<'a> Dispatchers<'a> {
    pub(crate) fn of(facts: &'a Facts) -> Dispatchers<'a> {
        Dispatchers {
            facts,
            ids: OnceCell::new(),
        }
    }

    fn has(&self, id: &attn_protocol::SessionID) -> bool {
        (self.ids.get_or_init(|| dispatchers(self.facts).collect())).contains(id)
    }

    pub(crate) fn trigger(&self, session: &Session) -> Option<Trigger> {
        (dispatched(session) || self.has(&session.id)).then(|| trigger_of(session, self.facts))
    }
}

/// The triggers of those of `sessions` that have one, for one pass over the garden.
pub(crate) fn triggers<'a>(
    sessions: &[&'a Session],
    facts: &Facts,
) -> impl Iterator<Item = (&'a Session, Trigger)> {
    let dispatchers = Dispatchers::of(facts);
    (sessions.iter().copied())
        .filter_map(move |session| Some((session, dispatchers.trigger(session)?)))
}

fn trigger_of(session: &Session, facts: &Facts) -> Trigger {
    let role = session.delegation_role.as_ref().map(|r| r.name.clone());
    let chain = format!(
        "Show agent chain for {}",
        display_name(session, &facts.harnesses)
    );
    let role_of = session.delegation_role.as_ref();
    Trigger {
        label: match &role {
            Some(role) => format!("{role} · {chain}"),
            None => chain,
        },
        text: role.unwrap_or_else(|| "Agent chain".into()),
        mark: Mark::of(role_of),
        leads: role_of.and_then(|r| r.builtin.as_ref())
            == Some(&attn_protocol::BuiltinDelegationRole::Orchestrator),
    }
}

fn earlier_dispatcher_name(dispatcher: Option<&ActorView>) -> String {
    match dispatcher {
        Some(d) if d.r#ref.as_str().starts_with("member:") && !d.name.trim().is_empty() => {
            d.name.trim().to_owned()
        }
        _ => "Earlier session".into(),
    }
}

pub(crate) fn tree<'a>(id: &str, facts: &'a Facts) -> (Vec<(Link<'a>, usize)>, Option<String>) {
    let all = links(facts);
    let Some(current) = all.iter().copied().find(|l| l.id() == id) else {
        return (Vec::new(), None);
    };
    let by_id: HashMap<&str, Link<'a>> = all.iter().map(|l| (l.id(), *l)).collect();
    let mut delegates: HashMap<&str, Vec<Link<'a>>> = HashMap::new();
    for link in &all {
        if let Some(dispatcher) = link.dispatcher_id() {
            delegates.entry(dispatcher).or_default().push(*link);
        }
    }
    for level in delegates.values_mut() {
        level.sort_by_cached_key(|link| (name_of(*link, facts).to_lowercase(), link.id()));
    }
    let mut ancestors = HashSet::new();
    let mut root = current;
    while let Some(up) = root.dispatcher_id() {
        if ancestors.contains(up) {
            break;
        }
        ancestors.insert(root.id());
        let Some(parent) = by_id.get(up) else { break };
        root = *parent;
    }
    let missing_parent = root.dispatcher_id().filter(|up| !by_id.contains_key(up));
    let earlier = (missing_parent.is_some()
        || (root.dispatcher_id().is_none()
            && matches!(root, Link::Live(s) if dispatched_by_party(s))))
    .then(|| earlier_dispatcher_name(root.dispatcher()));
    let roots = missing_parent
        .and_then(|up| delegates.get(up).cloned())
        .unwrap_or_else(|| vec![root]);
    let mut pending: Vec<(Link<'a>, usize)> = roots.into_iter().rev().map(|l| (l, 0)).collect();
    let mut rows = Vec::new();
    let mut visited = HashSet::new();
    while let Some((link, depth)) = pending.pop() {
        if !visited.insert(link.id()) {
            continue;
        }
        rows.push((link, depth));
        for delegate in delegates.get(link.id()).into_iter().flatten().rev() {
            pending.push((*delegate, depth + 1));
        }
    }
    (rows, earlier)
}

fn shown_rows<'a>(session: &str, state: &'a State) -> (Vec<(Link<'a>, usize)>, Option<String>) {
    let live = state
        .facts
        .sessions
        .iter()
        .any(|s| s.id.as_str() == session);
    match state
        .terminals
        .references()
        .closed_session(session)
        .filter(|_| !live)
    {
        Some(entry) => (vec![(Link::Closed(entry, None), 0)], None),
        None => tree(session, &state.facts),
    }
}

pub(crate) fn current_row(session: &str, facts: &Facts) -> usize {
    tree(session, facts)
        .0
        .iter()
        .position(|(l, _)| l.id() == session)
        .unwrap_or(0)
}

pub(crate) fn agent_at(session: &str, i: usize, facts: &Facts) -> Option<String> {
    let (rows, _) = tree(session, facts);
    match rows.get(i.min(rows.len().checked_sub(1)?))?.0 {
        Link::Live(session) => Some(session.id.as_str().to_owned()),
        Link::Dormant(..) | Link::Closed(..) => None,
    }
}

fn ink(trigger: &Trigger, t: &Tokens) -> Color {
    if trigger.leads {
        t.accent
    } else {
        t.text_tertiary
    }
}

fn face(trigger: &Trigger, name_key: String, level: Level, ink: Color) -> HeaderPiece {
    let piece = HeaderPiece::new().mark(trigger.mark.glyph(), ink);
    if level == Level::Full {
        piece.words_keyed(name_key, trigger.text.clone(), ink, None)
    } else {
        piece
    }
}

pub(super) fn piece(leaf: &str, session: &str, trigger: &Trigger, level: Level, t: &Tokens) -> El {
    let pressed = (leaf.to_owned(), session.to_owned());
    let anchor = header_pop::anchor(leaf, What::Chain);
    let role = face(trigger, format!("{anchor}.name"), level, ink(trigger, t))
        .button(anchor, trigger.label.clone(), t)
        .on_press(move |state: &mut State, tx: &mut Tx| {
            header_pop::press(state, &pressed.0, &pressed.1, What::Chain, tx)
        })
        .keeps_press_from_within();
    header_pop::hovers(role, leaf, session, What::Chain)
}

pub(super) fn widths(trigger: &Trigger) -> Widths {
    let at = |level| face(trigger, String::new(), level, Color::TRANSPARENT).button_width();
    Widths {
        full: at(Level::Full),
        short: None,
        icon: Some(at(Level::Icon)),
    }
}

pub(crate) fn on_row(
    row: attn_ui::system::ListRow,
    key: &str,
    session: &str,
    trigger: &Trigger,
    t: &Tokens,
) -> attn_ui::system::ListRow {
    row.controls(
        [chip(key, session, trigger, t)],
        attn_ui::system::Reveal::Always,
    )
}

pub(crate) fn chip(row: &str, session: &str, trigger: &Trigger, t: &Tokens) -> El {
    let pressed = (header_pop::Host::Row(row.to_owned()), session.to_owned());
    chain_mark(
        header_pop::row_anchor(row),
        trigger.label.clone(),
        trigger.mark.glyph(),
        t,
    )
    .on_press(move |state: &mut State, tx: &mut Tx| {
        header_pop::press_on(state, pressed.0.clone(), &pressed.1, What::Chain, tx)
    })
}

pub(crate) fn row_hovers(row_el: El, row: &str, session: &str) -> El {
    header_pop::hovers_on(
        row_el,
        header_pop::Host::Row(row.to_owned()),
        session,
        What::Chain,
    )
}

/// How wide the open chain stands: a delegate four levels down keeps "attn--native-sidebar"
/// whole beside a "waiting for you" badge and its role.
const CHAIN_W: f32 = 400.0;

struct Agent<'a> {
    card: Card<'a>,
    depth: usize,
    folded: Option<String>,
    lines: TreeLines,
}

impl Agent<'_> {
    fn shown_name(&self) -> String {
        self.folded
            .clone()
            .unwrap_or_else(|| self.card.name.clone())
    }
}

fn folded(name: &str, dispatcher: &str) -> Option<String> {
    let rest = name.strip_prefix(dispatcher)?;
    (rest.chars().count() > 1 && rest.starts_with(['-', '_', '/'])).then(|| rest.to_owned())
}

fn agents<'a>(rows: &[(Link<'a>, usize)], facts: &'a Facts, now_ms: i64) -> Vec<Agent<'a>> {
    let cards: Vec<Card<'a>> = rows
        .iter()
        .map(|(link, _)| Card::of(*link, facts, now_ms))
        .collect();
    let depths: Vec<usize> = rows.iter().map(|(_, depth)| *depth).collect();
    let folds: Vec<Option<String>> = (0..rows.len())
        .map(|i| dispatcher_row(&depths, i).and_then(|up| folded(&cards[i].name, &cards[up].name)))
        .collect();
    cards
        .into_iter()
        .zip(folds)
        .enumerate()
        .map(|(i, (card, folded))| Agent {
            card,
            depth: depths[i],
            folded,
            lines: TreeLines::among(&depths, i),
        })
        .collect()
}

fn dispatcher_row(depths: &[usize], i: usize) -> Option<usize> {
    (0..i).rev().find(|up| depths[*up] < depths[i])
}

fn first_delegate_row(depths: &[usize], i: usize) -> Option<usize> {
    depths
        .get(i + 1)
        .filter(|d| **d == depths[i] + 1)
        .map(|_| i + 1)
}

pub(crate) fn popover(state: &State, pop: &Pop, t: &Tokens) -> Option<El> {
    let (rows, earlier) = shown_rows(&pop.session, state);
    let now_ms = state.window.now_ms;
    let agents = agents(&rows, &state.facts, now_ms);
    let picked = state
        .window
        .desk
        .header_pop
        .picked
        .min(agents.len().checked_sub(1)?);
    let surface_key = pop.surface();
    let lone = agents.len() == 1;
    let tree_el =
        (!lone).then(|| {
            col()
                .key(agents_key(pop))
                .role("tree")
                .label("Agents in agent chain")
                .w_full()
                .children(agents.iter().enumerate().map(|(i, agent)| {
                    agent_row(pop, i, agent, &state.facts, now_ms, i == picked, t)
                }))
        });
    let mut blocks = Vec::new();
    blocks.extend(earlier.map(|name| {
        Prose::hint(
            format!("{surface_key}.earlier"),
            format!("Started by {name}, which attn cannot show."),
        )
        .build(t)
    }));
    blocks.extend(tree_el.map(|tree| Block::custom(format!("{surface_key}.tree"), tree)));
    let need = agents.iter().filter(|a| a.card.needs.is_some()).count();
    let need = (need > 0).then(|| {
        words(format!("{need} need you"), Type::Small, t.state_waiting)
            .single_line()
            .key(format!("{surface_key}.needs"))
    });
    let enter = match opens(agents[picked].card.link, state) {
        Some(Pick::Go(Go::Resume { action, .. })) => {
            Some(super::agent_card::resume_said(&action).to_lowercase())
        }
        Some(Pick::Go(_) | Pick::Agent(_) | Pick::Seed(_)) => Some("open".to_owned()),
        None => None,
    };
    let moves = (!lone)
        .then(|| {
            let caps = crate::vim::hint_caps(&state.facts.settings, &["↑", "↓", "←", "→"]);
            keys_hint(caps, "move", t)
        })
        .into_iter()
        .chain(enter.map(|said| keys_hint(["↵"], said, t)));
    let surface = Popover::new(surface_key.clone(), "Agent chain")
        .sectioned()
        .holding(pop.pinned)
        .about(Block::custom(
            details_key(pop),
            details(pop, &agents, picked, state, t),
        ))
        .push_all(blocks);
    let surface = match header_pop::foot(state, pop, moves, need, t) {
        Some(foot) => surface.actions(foot),
        None => surface,
    };
    let surface = surface
        .build(t)
        .w(CHAIN_W)
        .active_descendant(row_key(pop, picked))
        .on_hover_change(|state: &mut State, inside, tx: &mut Tx| {
            header_pop::hover_popover(state, inside, tx)
        });
    let surface = if pop.pinned {
        surface
            .on_key(pinned_key)
            .modal_tx(true, |state: &mut State, tx: &mut Tx| {
                header_pop::close_pressed_outside(state, tx);
            })
            .modal_primary_repost(true)
            .modal_wheel_through(true)
    } else {
        surface
    };
    let (anchor, placement) = match &pop.host {
        header_pop::Host::Tile(_) => (pop.anchor(), Placement::BottomStart),
        header_pop::Host::Row(row) => (row.clone(), Placement::RightStart),
        header_pop::Host::Screen { place, at } => (
            state.scripts.part_drawn_as(place, at.key.clone()),
            crate::module::beside_a_row(place),
        ),
        header_pop::Host::Mark(_) => (pop.anchor(), Placement::BottomStart),
    };
    Some(rune_kit::popover::anchored(
        attn_ui::kit(t),
        surface,
        &anchor,
        placement,
        4.0,
    ))
}

fn agents_key(pop: &Pop) -> String {
    format!("{}.agents", pop.surface())
}

fn body_key(pop: &Pop) -> String {
    format!("{}.body", pop.surface())
}

fn row_key(pop: &Pop, i: usize) -> String {
    format!("{}.agent.{i}", pop.surface())
}

fn details_key(pop: &Pop) -> String {
    format!("{}.picked", pop.surface())
}

pub(crate) fn reveal(pop: &Pop, picked: usize, tx: &mut Tx) {
    tx.scroll_into_view_in(body_key(pop), row_key(pop, picked));
}

pub(crate) fn role_slot(role: Option<&attn_protocol::SessionDelegationRole>, t: &Tokens) -> El {
    match role {
        Some(role) => glyph(
            Mark::of(Some(role)).glyph(),
            IconSize::Small,
            role_ink(role, t),
        ),
        None => glyph(Mark::Chain.glyph(), IconSize::Small, Color::TRANSPARENT),
    }
}

fn row_name(key: &str, agent: &Agent<'_>, picked: bool, t: &Tokens) -> El {
    let (kind, ink) = match (picked, agent.card.link) {
        (true, _) => (Type::Name, t.text_primary),
        (false, Link::Live(_)) => (Type::Body, t.text_primary),
        (false, Link::Dormant(..) | Link::Closed(..)) => (Type::Body, t.text_secondary),
    };
    words(agent.shown_name(), kind, ink)
        .key(format!("{key}.title"))
        .single_line()
        .truncate_middle()
        .shrink()
}

fn agent_row(
    pop: &Pop,
    i: usize,
    agent: &Agent<'_>,
    facts: &Facts,
    now_ms: i64,
    picked: bool,
    t: &Tokens,
) -> El {
    let key = row_key(pop, i);
    let row = match agent.card.link {
        Link::Live(session) => {
            let kind = session
                .delegation_role
                .as_ref()
                .map(|r| r.name.clone())
                .unwrap_or_else(|| harness_label(&facts.harnesses, &session.agent));
            let current = session.id.as_str() == pop.session;
            let label = format!(
                "{} · {kind}{}",
                agent.card.name,
                if current { " · current" } else { "" }
            );
            let ink = crate::sidebar::model::agent_state(session).ink(t);
            let id = session.id.clone();
            let row = ListRow::new(key.clone(), label)
                .lead(dot(ink, DotShape::Filled, DotSize::Regular))
                .title_el(row_name(&key, agent, picked, t));
            let row = if current && !picked {
                row.aside(tag(format!("{key}.here"), "here", Tone::Accent, t))
            } else {
                row
            };
            let row = match &agent.card.needs {
                Some(needs) => row.aside(needs.badge(format!("{key}.needs"), t)),
                None => row,
            };
            row.aside(role_slot(session.delegation_role.as_ref(), t))
                .on_press(move |state: &mut State, tx: &mut Tx| select(state, &id, tx))
        }
        Link::Dormant(seed, _) => {
            let wait = crate::garden::model::wait_of(seed, now_ms);
            let waits = wait.as_ref().map(|s| s.waits()).filter(|w| !w.is_empty());
            let (word, ink) = match wait.as_ref() {
                Some(w) if !w.resume_blocked.is_empty() => ("resume blocked", t.warning),
                Some(w) if !w.at_risk.is_empty() => ("wake at risk", t.warning),
                _ => ("waiting", t.text_tertiary),
            };
            let kind = std::iter::once(word.to_owned())
                .chain(waits)
                .collect::<Vec<_>>()
                .join(" · ");
            let said = words(word, Type::Small, ink);
            let opens = (seed.id.clone(), pop.beside().map(str::to_owned));
            ListRow::new(key.clone(), format!("{} · {kind}", agent.card.name))
                .lead(dot(t.text_muted, DotShape::Hollow, DotSize::Regular))
                .title_el(row_name(&key, agent, picked, t))
                .aside(said.single_line())
                .aside(role_slot(None, t))
                .on_press(move |state: &mut State, tx: &mut Tx| {
                    go_to_seed(state, &opens.0, opens.1.as_deref(), tx)
                })
        }
        Link::Closed(entry, _) => {
            let role = agent.card.link.role();
            let kind = role
                .map(|r| r.name.clone())
                .unwrap_or_else(|| harness_label(&facts.harnesses, &entry.agent));
            let closed = match held(entry.closed_at.as_deref().unwrap_or_default(), now_ms) {
                Some(held) => format!("closed {held}"),
                None => "closed".to_owned(),
            };
            let mark = match role {
                Some(role) => glyph(
                    Mark::of(Some(role)).glyph(),
                    IconSize::Small,
                    t.text_tertiary,
                ),
                None => role_slot(None, t),
            };
            ListRow::new(
                key.clone(),
                format!("{} · {kind} · {closed}", agent.card.name),
            )
            .lead(dot(t.text_muted, DotShape::Hollow, DotSize::Regular))
            .title_el(row_name(&key, agent, picked, t))
            .aside(words(closed, Type::Small, t.text_tertiary).single_line())
            .aside(mark)
        }
    };
    row.role("treeitem")
        .unfocusable()
        .depth(agent.depth.min(u8::MAX as usize) as u8)
        .tree_lines(agent.lines.clone())
        .cursor(picked)
        .chosen(picked)
        .tint(picked.then_some(t.accent))
        .build(t)
        .level(agent.depth as u32 + 1)
        .focus_selected(picked)
        .on_pointer_move_local(move |state: &mut State, _, tx: &mut Tx| {
            let pop = &mut state.window.desk.header_pop;
            if pop.picked == i {
                tx.live_only();
            } else {
                pop.picked = i;
            }
        })
}

fn details(pop: &Pop, agents: &[Agent<'_>], picked: usize, state: &State, t: &Tokens) -> El {
    let key = details_key(pop);
    let facts = &state.facts;
    let agent = &agents[picked];
    let others = || agents.iter().enumerate().filter(move |(i, _)| *i != picked);
    let goes_of = |agent: &Agent<'_>| goes(agent.card.link, state);
    let buttons = goes_of(agent)
        .into_iter()
        .map(|go| {
            go_button(
                format!("{key}.{}", go.letter()),
                &go,
                agent.card.link,
                pop.pinned
                    .then(|| go.typed(crate::vim::enabled(&facts.settings)))
                    .flatten(),
                facts,
                pop.beside(),
                t,
            )
        })
        .collect::<Vec<_>>();
    let shown_doing = doing(&agent.card, state, t);
    let room_doing: Vec<El> = others()
        .filter_map(|(_, a)| doing(&a.card, state, t))
        .collect();
    let acts = shown_doing.is_some() || !room_doing.is_empty();
    let leads = agents.iter().any(|a| !goes_of(a).is_empty());
    let routes = crate::routing::shown(facts) && agents.iter().any(|a| delegates(a).is_some());
    Stack::loose()
        .w_full()
        .min_w(0.0)
        .child(Stack::steady(
            who(Some(&key), &agent.card, state, t),
            others().map(|(_, a)| who(None, &a.card, state, t)),
        ))
        .children(routes.then(|| {
            let line = |agent: &Agent<'_>| {
                delegates(agent).map_or_else(rune::el, |session| routing_line(session, facts, t))
            };
            Stack::steady(
                line(agent).key(format!("{key}.routing")),
                others().map(|(_, a)| line(a)),
            )
        }))
        .children(acts.then(|| {
            let shown = shown_doing.map(|d| d.key(format!("{key}.doing")));
            Stack::steady(shown.unwrap_or_else(rune::el), room_doing)
        }))
        .children(leads.then(|| {
            Inline::joined()
                .key(format!("{key}.goes"))
                .w_full()
                .h(Size::Compact.height())
                .children(buttons)
        }))
}

fn delegates<'a>(agent: &Agent<'a>) -> Option<&'a Session> {
    match agent.card.link {
        Link::Live(session) if session.agent != "shell" => Some(session),
        _ => None,
    }
}

fn routing_line(session: &Session, facts: &Facts, t: &Tokens) -> El {
    let (routing, source) = crate::routing::effective(session, facts);
    let source = source.said();
    Inline::joined()
        .w_full()
        .label(format!("Delegates to {routing}, {source}"))
        .child(words("Delegates to", Type::Small, t.text_secondary))
        .child(El::from(tag(
            format!("routing.{}", session.id),
            routing,
            Tone::Neutral,
            t,
        )))
        .child(words(source, Type::Small, t.text_tertiary).single_line())
}

struct Target {
    depth: usize,
    opens: Option<Pick>,
    goes: Vec<Go>,
}

fn opens(link: Link<'_>, state: &State) -> Option<Pick> {
    match link {
        Link::Live(session) => Some(Pick::Agent(session.id.clone())),
        Link::Dormant(seed, _) => Some(Pick::Seed(seed.id.clone())),
        Link::Closed(..) => goes(link, state)
            .into_iter()
            .find(|go| matches!(go, Go::Resume { .. }))
            .map(Pick::Go),
    }
}

fn pinned_key(state: &mut State, ev: &KeyEvent, tx: &mut Tx) -> bool {
    if header_pop::switch_key(state, ev, tx) {
        return true;
    }
    let Some(open) = state.window.desk.header_pop.open.as_ref() else {
        return false;
    };
    let beside = open.beside().map(str::to_owned);
    let targets: Vec<Target> = shown_rows(&open.session, state)
        .0
        .iter()
        .map(|(link, depth)| Target {
            depth: *depth,
            opens: opens(*link, state),
            goes: goes(*link, state),
        })
        .collect();
    let depths: Vec<usize> = targets.iter().map(|t| t.depth).collect();
    let pop = &mut state.window.desk.header_pop;
    let last = targets.len().saturating_sub(1);
    let at = pop.picked.min(last);
    let plain = ev.mods == rune::Mods::default();
    let vim = crate::vim::enabled(&state.facts.settings);
    match &crate::vim::list_key(&state.facts.settings, ev) {
        Key::Down => pop.picked = (at + 1).min(last),
        Key::Up => pop.picked = at.saturating_sub(1),
        Key::Home => pop.picked = 0,
        Key::End => pop.picked = last,
        Key::Left => pop.picked = dispatcher_row(&depths, at).unwrap_or(at),
        Key::Right => pop.picked = first_delegate_row(&depths, at).unwrap_or(at),
        Key::Enter => {
            match targets.get(at).and_then(|t| t.opens.clone()) {
                Some(Pick::Agent(id)) => select(state, &id, tx),
                Some(Pick::Seed(id)) => go_to_seed(state, &id, beside.as_deref(), tx),
                Some(Pick::Go(go)) => follow(state, &go, beside.as_deref(), tx),
                None => {}
            }
            return true;
        }
        Key::Text(c) if plain => {
            let Some(go) = targets
                .get(at)
                .and_then(|t| t.goes.iter().find(|g| g.typed(vim) == Some(c.as_str())))
                .cloned()
            else {
                return false;
            };
            follow(state, &go, beside.as_deref(), tx);
            return true;
        }
        _ => return false,
    }
    if let Some(open) = &state.window.desk.header_pop.open {
        reveal(open, state.window.desk.header_pop.picked, tx);
    }
    true
}

#[derive(Clone)]
enum Pick {
    Agent(attn_protocol::SessionID),
    Seed(String),
    Go(Go),
}
