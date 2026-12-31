use std::rc::Rc;

use attn_protocol::CrewMember;
use attn_ui::Tokens;
use attn_ui::blocks::{self, Armed, Arming, ChiefSetup, RestingDoes, RestingPill, SetupPill};
use attn_ui::system::{self, ListRow};
use rune::{El, Tx};
use rune_kit::{MenuItem, Placement};

use super::model::AgentRow;
use crate::State;
use crate::desktop::role_icon::MemberIcon;

const MENU: &str = "crew-member-menu";

struct Menu {
    member: String,
    under: String,
}

#[derive(Default)]
pub(crate) struct Rows {
    armed: Armed,
    menu: Option<Menu>,
}

impl Rows {
    pub(crate) fn armed(&self) -> Option<(String, Arming)> {
        (self.armed.held()).map(|(key, phase)| (key.to_owned(), phase))
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct Resting {
    pub(crate) key: String,
    pub(crate) member: String,
    pub(crate) name: String,
    pub(crate) phase: Option<Arming>,
    pub(crate) chief: bool,
    pub(crate) icon: MemberIcon,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct ActivePill {
    pub(crate) key: String,
    pub(crate) closing: bool,
    pub(crate) agent: AgentRow,
    pub(crate) icon: Option<MemberIcon>,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) enum DesktopEntry {
    ChiefSetup(crate::chief::View),
    Active(Box<ActivePill>),
    Resting(Resting),
}

impl DesktopEntry {
    pub(super) fn active_session(&self) -> Option<&str> {
        match self {
            Self::Active(pill) => Some(pill.agent.id.as_str()),
            _ => None,
        }
    }
}

fn resting_of(member: &CrewMember, is_chief: bool, armed: &Armed) -> Resting {
    let name = if member.name.is_empty() {
        crate::asks::crew_display_name(&member.id)
    } else {
        member.name.clone()
    };
    let key = match is_chief {
        true => crate::chief::SLOT.to_owned(),
        false => format!("{CLASSIC_ROW}.{}", member.id),
    };
    Resting {
        phase: armed.phase(&key),
        key,
        member: member.id.clone(),
        name,
        chief: is_chief,
        icon: MemberIcon::of(member),
    }
}

pub(crate) fn desktop_entries(state: &State) -> Vec<DesktopEntry> {
    let facts = &state.facts;
    let profile = &facts.profiles.selected;
    let on_screen = state.window.on_screen(facts);
    let armed = &state.window.crew_rows.armed;
    let session_by_id = |id: &attn_protocol::SessionID| {
        facts
            .sessions
            .iter()
            .find(|s| &s.id == id && s.profile_id.as_str() == profile)
    };
    let open_asks = crate::asks::OpenAsks::of(facts);
    let active_pill = |key: String,
                       name: Option<&str>,
                       icon: Option<MemberIcon>,
                       closing: bool,
                       session: &attn_protocol::Session| {
        let selected = on_screen.as_ref() == Some(&session.id);
        let mut agent = AgentRow::of(session, facts, selected).asking(&open_asks, session);
        if let Some(name) = name.filter(|n| !n.is_empty()) {
            agent.name = name.to_owned();
        }
        DesktopEntry::Active(Box::new(ActivePill {
            key,
            closing,
            agent,
            icon: icon.filter(|i| !i.is_default()),
        }))
    };

    let mut entries = Vec::new();
    let mut covered_sessions = std::collections::HashSet::new();
    let mut covered_members = std::collections::HashSet::new();
    let mut chief_covered = false;

    if let Some(chief) = crate::chief::view(state) {
        use crate::chief::Phase as ChiefPhase;
        chief_covered = true;
        covered_members.insert(chief.key.clone());
        let live = chief.session.as_ref().and_then(session_by_id);
        match (chief.phase, live) {
            (ChiefPhase::Unconfigured | ChiefPhase::Configuring | ChiefPhase::Starting, _) => {
                entries.push(DesktopEntry::ChiefSetup(chief));
            }
            (ChiefPhase::InSession | ChiefPhase::Closing, Some(session)) => {
                covered_sessions.insert(session.id.as_str());
                entries.push(active_pill(
                    format!("{CLASSIC_ROW}.{}", chief.key),
                    Some(&chief.name),
                    crate::chief::member(state).map(MemberIcon::of),
                    chief.phase == ChiefPhase::Closing,
                    session,
                ));
            }
            _ => {
                if let Some(member) = crate::chief::member(state) {
                    entries.push(DesktopEntry::Resting(resting_of(member, true, armed)));
                }
            }
        }
    }

    let mut members: Vec<&CrewMember> = crate::crew::members(state)
        .into_iter()
        .filter(|m| !covered_members.contains(&m.id))
        .collect();
    members.sort_by(|a, b| a.id.cmp(&b.id));
    for member in members {
        covered_members.insert(member.id.clone());
        let live = member
            .binding_session
            .as_ref()
            .filter(|s| !s.is_empty())
            .and_then(session_by_id)
            .or_else(|| {
                facts.sessions.iter().find(|s| {
                    s.profile_id.as_str() == profile
                        && s.crew_member.as_deref() == Some(member.id.as_str())
                })
            });
        match live {
            Some(session) => {
                covered_sessions.insert(session.id.as_str());
                let name = (!member.name.is_empty()).then_some(member.name.as_str());
                entries.push(active_pill(
                    format!("{CLASSIC_ROW}.{}", member.id),
                    name,
                    Some(MemberIcon::of(member)),
                    false,
                    session,
                ));
            }
            None => entries.push(DesktopEntry::Resting(resting_of(member, false, armed))),
        }
    }

    for session in facts.sessions.iter() {
        if session.profile_id.as_str() != profile || covered_sessions.contains(session.id.as_str())
        {
            continue;
        }
        if session.chief_of_staff == Some(true) && chief_covered {
            continue;
        }
        if session
            .crew_member
            .as_deref()
            .is_some_and(|m| covered_members.contains(m))
        {
            continue;
        }
        let is_crew = session.chief_of_staff == Some(true)
            || session
                .crew_member
                .as_deref()
                .is_some_and(|c| !c.is_empty());
        if !is_crew {
            continue;
        }
        covered_sessions.insert(session.id.as_str());
        let display = session
            .crew_member
            .as_deref()
            .filter(|c| !c.is_empty())
            .map(crate::asks::crew_display_name);
        entries.push(active_pill(
            format!("{CLASSIC_ROW}.session.{}", session.id),
            display.as_deref(),
            None,
            false,
            session,
        ));
    }

    entries
}

pub(crate) fn pill_bar(state: &State, entries: &[DesktopEntry], logos: bool, t: &Tokens) -> El {
    ListRow::pill_strip(CLASSIC_ROW)
        .role("list")
        .label("Crew")
        .children(entries.iter().map(|entry| match entry {
            DesktopEntry::ChiefSetup(chief) => chief_setup_pill(state, chief, logos, t),
            DesktopEntry::Active(pill) => active_pill_view(state, pill, logos, t),
            DesktopEntry::Resting(member) => resting_pill_view(state, member, t),
        }))
}

fn chief_setup_pill(state: &State, chief: &crate::chief::View, logos: bool, t: &Tokens) -> El {
    use crate::chief::Phase as ChiefPhase;
    SetupPill {
        key: crate::chief::SLOT,
        name: &chief.name,
        setup: match chief.phase {
            ChiefPhase::Unconfigured => ChiefSetup::Unconfigured,
            ChiefPhase::Configuring => ChiefSetup::Configuring,
            _ => ChiefSetup::Starting,
        },
        busy: chief.busy,
        logo: logos
            .then(|| crate::harness::logo::of(state, chief.agent.as_deref().unwrap_or_default())),
    }
    .build(crate::chief::edit, t)
}

fn active_pill_view(state: &State, pill: &ActivePill, logos: bool, t: &Tokens) -> El {
    let ActivePill {
        key, agent, icon, ..
    } = pill;
    let own = icon.as_ref().map(|icon| icon.glyph(&state.pictures));
    let lead = super::lead(state, key, agent, logos, own.as_ref());
    let (opened, asked) = (agent.id.clone(), agent.id.clone());
    let (id, name, under) = (
        agent.id.clone(),
        agent.name.clone(),
        format!("{key}.actions"),
    );
    blocks::ActivePill::new(key, &agent.name, lead)
        .current(agent.selected)
        .closing(pill.closing)
        .asks(agent.asks)
        .help(agent.hover())
        .on_ask(move |state: &mut State, tx: &mut Tx| crate::asks::show_oldest(state, &asked, tx))
        .on_actions(move |state: &mut State, tx: &mut Tx| {
            super::session_menu::open(state, &id, name.clone(), under.clone(), None, tx)
        })
        .build(t)
        .on_press(move |state: &mut State, tx: &mut Tx| super::open_agent(state, &opened, tx))
}

fn resting_pill_view(state: &State, m: &Resting, t: &Tokens) -> El {
    let (key, member) = (m.key.clone(), m.member.clone());
    let (armed_key, menu_of) = (m.key.clone(), m.member.clone());
    let under = format!("{key}.actions");
    RestingPill {
        key: &m.key,
        name: &m.name,
        chief: m.chief,
        arming: m.phase,
        mark: m.icon.glyph(&state.pictures),
    }
    .build(
        RestingDoes {
            press: Rc::new(move |state: &mut State, tx: &mut Tx| trigger(state, &key, &member, tx)),
            disarm: Rc::new(move |state: &mut State, _: &mut Tx| {
                state.window.crew_rows.armed.disarm_key(&armed_key)
            }),
            actions: Some(Rc::new(move |state: &mut State, tx: &mut Tx| {
                open_menu(state, &menu_of, &under, tx)
            })),
        },
        t,
    )
}

fn trigger(state: &mut State, key: &str, member: &str, tx: &mut Tx) {
    let chief = crate::chief::member(state).is_some_and(|c| c.id == member);
    if !state.window.crew_rows.armed.press(key, chief, tx) {
        return;
    }
    if chief {
        crate::chief::start(state, tx);
    } else {
        crate::crew::start(state, member, tx);
    }
}

pub(crate) fn disarm(state: &mut State) -> bool {
    state.window.crew_rows.armed.disarm()
}

pub(crate) fn poll(state: &mut State, now: f64, tx: &Tx) -> bool {
    state.window.crew_rows.armed.poll(now, tx.focused())
}

pub(crate) const CLASSIC_ROW: &str = "sidebar.crew";

fn open_menu(state: &mut State, member: &str, under: &str, tx: &mut Tx) {
    let ret = crate::focus::FocusReturn::from_tx(tx);
    state.window.crew_rows.menu = Some(Menu {
        member: member.to_owned(),
        under: under.to_owned(),
    });
    let chief = crate::chief::member(state).is_some_and(|c| c.id == member);
    state.window.open_overlay_focus(
        crate::focus::Overlay::CrewMenu,
        format!("{MENU}.{}", if chief { "route" } else { "details" }),
        true,
        ret,
        tx,
    );
}

pub(crate) fn details(state: &mut State, member: &str, opener: Option<String>, tx: &mut Tx) {
    crate::crew::open(state, Some(member.to_owned()), tx);
    if let Some(key) = opener {
        state.window.ephemeral.focus.set_layer_return(
            crate::shell::Layer::Crew,
            crate::focus::FocusReturn::Control { key, ring: true },
        );
    }
}

pub(crate) fn charter(state: &mut State, member: &str, opener: Option<String>, tx: &mut Tx) {
    crate::crew::open_on(
        state,
        Some(member.to_owned()),
        crate::crew::Tab::Charter,
        tx,
    );
    if let Some(key) = opener {
        state.window.ephemeral.focus.set_layer_return(
            crate::shell::Layer::Crew,
            crate::focus::FocusReturn::Control { key, ring: true },
        );
    }
}

pub(crate) fn menu_view(state: &State, t: &Tokens) -> Vec<El> {
    let Some(menu) = &state.window.crew_rows.menu else {
        return Vec::new();
    };
    let member = crate::crew::members(state)
        .into_iter()
        .find(|m| m.id == menu.member);
    let name = member
        .map(|m| m.name.clone())
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| crate::asks::crew_display_name(&menu.member));
    let desktop = member.and_then(|m| m.launch_desktop.as_ref()?.label.clone());
    let chief = crate::chief::view(state).filter(|c| c.key == menu.member);
    let id = menu.member.clone();
    let mut kit_menu = attn_ui::system::Menu::of_row(MENU, t)
        .anchor(menu.under.clone())
        .placement(Placement::BottomEnd)
        .min_width(200.0)
        .label(format!("Actions for {name}"))
        .open(true)
        .on_close_tx(|state: &mut State, tx: &mut Tx| {
            state.window.crew_rows.menu = None;
            state
                .window
                .pop_overlay(crate::focus::Overlay::CrewMenu, tx);
        });
    if let Some(desktop) = desktop {
        kit_menu = kit_menu.group_label(desktop);
    }
    let is_chief = chief.is_some();
    if is_chief {
        kit_menu = kit_menu.item(
            MenuItem::new("Harness and model…")
                .key(format!("{MENU}.route"))
                .on_select_tx(|state: &mut State, tx: &mut Tx| {
                    state.window.crew_rows.menu = None;
                    state.window.leave_overlay(crate::focus::Overlay::CrewMenu);
                    crate::chief::edit(state, tx);
                }),
        );
    }
    kit_menu = kit_menu.item(
        MenuItem::new(if is_chief {
            "Edit charter"
        } else {
            "Member details"
        })
        .key(format!("{MENU}.details"))
        .lead(system::menu_mark(&attn_ui::icon::CHIEF, t))
        .on_select_tx(move |state: &mut State, tx: &mut Tx| {
            let opener = state.window.crew_rows.menu.take().map(|m| m.under);
            state.window.leave_overlay(crate::focus::Overlay::CrewMenu);
            if is_chief {
                charter(state, &id, opener, tx);
            } else {
                details(state, &id, opener, tx);
            }
        }),
    );
    if let Some(chief) = chief.filter(|c| c.agent.is_some()) {
        kit_menu = kit_menu.item(
            MenuItem::new(format!("Start {}", chief.name))
                .key(format!("{MENU}.start"))
                .on_select_tx(|state: &mut State, tx: &mut Tx| {
                    state.window.crew_rows.menu = None;
                    state
                        .window
                        .pop_overlay(crate::focus::Overlay::CrewMenu, tx);
                    crate::chief::start(state, tx);
                }),
        );
    }
    let mut layer = Vec::new();
    kit_menu.build(&mut layer);
    layer
}
