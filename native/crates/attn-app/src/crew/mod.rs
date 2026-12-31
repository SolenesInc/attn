pub(crate) mod autosave;
pub(crate) mod charter;
pub(crate) mod handoffs;
pub(crate) mod launch;
mod seeds;
mod view;

use attn_protocol::{
    CrewApplyMessage, CrewApplyResultMessage, CrewCloseMessage, CrewMember, CrewRenameMessage,
    CrewSetMessage, CrewStartMessage, CrewStartResultMessage, OpenSeedMessage,
    OpenSeedResultMessage,
};
use rune::{FileDialogOptions, TextEdit, Tx};

use crate::files::place::From;
use crate::requests::Refused;
use crate::shell::Layer;
use crate::{Action, State};

pub(crate) use seeds::SeedFilter;
pub(crate) use view::{overlays, page};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Tab {
    #[default]
    Launch,
    Charter,
    Handoffs,
    Seeds,
}

impl Tab {
    pub(crate) const ALL: [Tab; 4] = [Tab::Launch, Tab::Charter, Tab::Handoffs, Tab::Seeds];

    pub(crate) fn id(self) -> &'static str {
        match self {
            Tab::Launch => "launch",
            Tab::Charter => "charter",
            Tab::Handoffs => "handoffs",
            Tab::Seeds => "seeds",
        }
    }

    pub(crate) fn label(self) -> &'static str {
        match self {
            Tab::Launch => "Launch settings",
            Tab::Charter => "Charter",
            Tab::Handoffs => "Handoffs",
            Tab::Seeds => "Seeds",
        }
    }
}

#[derive(Clone, Default)]
pub(crate) struct Place {
    pub(crate) member: Option<String>,
    pub(crate) tab: Tab,
    pub(crate) roster_filter: TextEdit,
    pub(crate) seed_filter: SeedFilter,
    pub(crate) seed_query: TextEdit,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Nav {
    Member(String),
    Tab(Tab),
    Seed(String),
    Close,
}

pub(crate) struct Rename {
    pub(crate) member: String,
    pub(crate) edit: TextEdit,
    pub(crate) saving: bool,
    pub(crate) error: Option<String>,
}

#[derive(Default)]
pub(crate) struct IconEdit {
    pub(crate) member: String,
    pub(crate) emoji: TextEdit,
    pub(crate) error: Option<String>,
}

pub(crate) struct Applied {
    pub(crate) member: String,
    pub(crate) text: String,
    pub(crate) failed: bool,
}

pub(crate) struct Back {
    pub(crate) desktop: String,
    pub(crate) tile: String,
    place: Place,
    arrived: bool,
}

#[derive(Default)]
pub(crate) struct Panel {
    pub(crate) place: Place,
    pub(crate) pending: Option<Nav>,
    pub(crate) rename: Option<Rename>,
    pub(crate) icon: IconEdit,
    pub(crate) applying: Option<String>,
    pub(crate) applied: Option<Applied>,
    pub(crate) launches: launch::LaunchEdits,
    pub(crate) charters: charter::Charters,
    pub(crate) handoffs: handoffs::Histories,
    pub(crate) planted: seeds::PlantedPages,
    pub(crate) back: Option<Back>,
    pub(crate) width: Option<f32>,
}

pub(crate) fn member_ref(key: &str) -> String {
    format!("member:{key}")
}

pub(crate) fn is_open(state: &State) -> bool {
    state.window.layer() == Some(Layer::Crew)
}

pub(crate) fn members(state: &State) -> Vec<&CrewMember> {
    let profile = &state.facts.profiles.selected;
    state
        .facts
        .crew
        .iter()
        .filter(|m| m.profile_id.as_str() == profile && !m.retired)
        .collect()
}

pub(crate) fn selected(state: &State) -> Option<&CrewMember> {
    let members = members(state);
    let chosen = state.window.crew.place.member.as_deref();
    members
        .iter()
        .find(|m| Some(m.id.as_str()) == chosen)
        .or_else(|| members.first())
        .copied()
}

pub(crate) fn open(state: &mut State, member: Option<String>, tx: &mut Tx) {
    open_on(state, member, Tab::Launch, tx);
}

pub(crate) fn open_on(state: &mut State, member: Option<String>, tab: Tab, tx: &mut Tx) {
    if state.window.tile.is_some() {
        return crate::desktop::open_main_then(state, move |state, tx| {
            open_on(state, member, tab, tx);
        });
    }
    state.window.crew.place = Place {
        member,
        tab,
        ..Place::default()
    };
    show(state, tx);
}

fn show(state: &mut State, tx: &mut Tx) {
    let panel = &mut state.window.crew;
    panel.pending = None;
    panel.rename = None;
    panel.applied = None;
    state.window.open_layer(Layer::Crew);
    launch::follow(state);
    entered(state, tx);
}

fn entered(state: &mut State, tx: &mut Tx) {
    let Some(member) = selected(state).map(|m| m.id.clone()) else {
        return;
    };
    match state.window.crew.place.tab {
        Tab::Charter if !state.window.crew.charters.edits.writing(&member) => {
            charter::load(state, &member, tx)
        }
        Tab::Handoffs => handoffs::load(state, &member, false, tx),
        Tab::Seeds => seeds::sync(state, tx),
        Tab::Charter | Tab::Launch => {}
    }
}

pub(crate) fn navigate(state: &mut State, nav: Nav, tx: &mut Tx) {
    let member = selected(state).map(|m| m.id.clone());
    if state.window.crew.place.tab == Tab::Charter
        && let Some(member) = member
        && charter::unsettled(state, &member)
    {
        state.window.crew.pending = Some(nav);
        charter::flush(state, &member, tx);
        return;
    }
    state.window.crew.pending = None;
    go(state, nav, tx);
}

pub(crate) fn settled(state: &mut State, tx: &mut Tx) {
    let Some(member) = selected(state).map(|m| m.id.clone()) else {
        return;
    };
    if state.window.crew.charters.edits.writing(&member) {
        return;
    }
    let Some(nav) = state.window.crew.pending.take() else {
        return;
    };
    let saved = state
        .window
        .crew
        .charters
        .edits
        .get(&member)
        .is_some_and(|e| e.phase == autosave::Phase::Saved);
    if saved {
        go(state, nav, tx);
    }
}

fn go(state: &mut State, nav: Nav, tx: &mut Tx) {
    match nav {
        Nav::Member(id) => {
            state.window.crew.place.member = Some(id);
            state.window.crew.place.seed_query = TextEdit::default();
            state.window.crew.rename = None;
            entered(state, tx);
        }
        Nav::Tab(tab) => {
            state.window.crew.place.tab = tab;
            entered(state, tx);
        }
        Nav::Seed(seed) => open_seed(state, &seed, &From::Desktop, tx),
        Nav::Close => close_now(state, tx),
    }
}

pub(crate) fn close(state: &mut State, tx: &mut Tx) {
    navigate(state, Nav::Close, tx);
}

fn close_now(state: &mut State, tx: &mut Tx) {
    if !is_open(state) {
        return;
    }
    crate::settings::close_route_picker(state, tx);
    state.window.crew.rename = None;
    state.window.crew.planted.clear();
    crate::focus::close_layer(state, Layer::Crew, tx);
}

pub(crate) fn start(state: &mut State, member: &str, tx: &mut Tx) {
    let name = crate::asks::crew_display_name(member);
    let command_member = member_ref(member);
    state.ask(
        |request_id| CrewStartMessage {
            member: command_member,
            request_id: Some(request_id),
            ..CrewStartMessage::new()
        },
        move |state, answer, tx| {
            let result = answer.parse::<CrewStartResultMessage>();
            match result {
                Some(CrewStartResultMessage {
                    success: true,
                    session_id: Some(session),
                    show_error,
                    ..
                }) => {
                    if let Some(why) = show_error.filter(|e| !e.is_empty()) {
                        state.window.notify(
                            format!("The member's session started, but showing it failed: {why}"),
                            tx,
                        );
                    }
                    close_now(state, tx);
                    crate::dispatch(state, Action::OpenAgent { session }, tx);
                }
                other => {
                    let why = other
                        .and_then(|r| r.error)
                        .filter(|e| !e.is_empty())
                        .unwrap_or_else(|| format!("Failed to start {name}"));
                    state.window.notify(why, tx);
                }
            }
        },
        tx,
    );
}

pub(crate) fn ask_to_close(state: &mut State, member: &str, tx: &mut Tx) {
    let command_member = member_ref(member);
    state.act(
        |request_id| CrewCloseMessage {
            member: command_member,
            request_id: Some(request_id),
            ..CrewCloseMessage::new()
        },
        Refused::Bare,
        |_, _, _| {},
        tx,
    );
}

pub(crate) fn apply(state: &mut State, member: &str, tx: &mut Tx) {
    let panel = &mut state.window.crew;
    panel.applying = Some(member.to_owned());
    panel.applied = None;
    let member = member.to_owned();
    let command_member = member_ref(&member);
    state.ask(
        |request_id| CrewApplyMessage {
            member: command_member,
            request_id: Some(request_id),
            ..CrewApplyMessage::new()
        },
        move |state, answer, _| {
            let parsed = answer.parse::<CrewApplyResultMessage>();
            let (text, failed) = match parsed {
                Some(CrewApplyResultMessage {
                    success: true,
                    result: Some(result),
                    ..
                }) => (format!("{}.", result.detail), false),
                other => (
                    other
                        .and_then(|r| r.error)
                        .filter(|e| !e.is_empty())
                        .unwrap_or_else(|| match answer {
                            crate::requests::Answer::Reply(_) => {
                                "Applying the settings failed".into()
                            }
                            _ => "not connected to the daemon".into(),
                        }),
                    true,
                ),
            };
            let panel = &mut state.window.crew;
            panel.applying = None;
            panel.applied = Some(Applied {
                member,
                text,
                failed,
            });
        },
        tx,
    );
}

pub(crate) fn begin_rename(state: &mut State, member: &str, tx: &mut Tx) {
    let Some(name) = members(state)
        .iter()
        .find(|m| m.id == member)
        .map(|m| m.name.clone())
    else {
        return;
    };
    let mut edit = TextEdit::new(name.clone());
    edit.set_selection(0, name.len());
    state.window.crew.rename = Some(Rename {
        member: member.to_owned(),
        edit,
        saving: false,
        error: None,
    });
    tx.focus_and_reveal(view::RENAME_FIELD, true);
}

pub(crate) fn cancel_rename(state: &mut State, tx: &mut Tx) {
    if state.window.crew.rename.take().is_some() {
        tx.focus_and_reveal(view::RENAME, false);
    }
}

pub(crate) fn submit_rename(state: &mut State, tx: &mut Tx) {
    let Some(rename) = &mut state.window.crew.rename else {
        return;
    };
    if rename.saving {
        return;
    }
    let name = rename.edit.text.trim().to_owned();
    let member = rename.member.clone();
    let unchanged = members(state)
        .iter()
        .any(|m| m.id == member && m.name == name);
    if unchanged {
        cancel_rename(state, tx);
        return;
    }
    let Some(rename) = &mut state.window.crew.rename else {
        return;
    };
    rename.saving = true;
    let command_member = member_ref(&member);
    state.ask(
        |request_id| CrewRenameMessage {
            member: command_member,
            name,
            request_id: Some(request_id),
            ..CrewRenameMessage::new()
        },
        move |state, answer, tx| {
            let outcome = answer.outcome();
            let Some(rename) = state
                .window
                .crew
                .rename
                .as_mut()
                .filter(|r| r.member == member && r.saving)
            else {
                return;
            };
            match outcome {
                Ok(_) => cancel_rename(state, tx),
                Err(why) => {
                    rename.saving = false;
                    rename.error = Some(why);
                }
            }
        },
        tx,
    );
}

pub(crate) enum NewIcon {
    Named(String),
    Drawing(String),
}

pub(crate) fn choose_svg(_: &mut State, member: &str, tx: &mut Tx) {
    let member = member.to_owned();
    let options = FileDialogOptions {
        title: "Choose an SVG icon".into(),
        ..FileDialogOptions::default()
    };
    tx.open_file(options, move |state: &mut State, chosen, tx| {
        let read = match chosen {
            Ok(Some(path)) => read_drawing(&path),
            Ok(None) => return,
            Err(why) => Err(format!("Cannot choose a file: {why}")),
        };
        match read {
            Ok(svg) => set_icon(state, &member, NewIcon::Drawing(svg), tx),
            Err(why) => {
                state.window.crew.icon = IconEdit {
                    member,
                    error: Some(why),
                    ..IconEdit::default()
                }
            }
        }
    });
}

const MAX_DRAWING_BYTES: u64 = attn_protocol::go_values::MAX_ICON_SVG_BYTES as u64;

fn read_drawing(path: &std::path::Path) -> Result<String, String> {
    let cannot = |why: std::io::Error| format!("Cannot read {}: {why}", path.display());
    let size = std::fs::metadata(path).map_err(cannot)?.len();
    if size > MAX_DRAWING_BYTES {
        return Err(format!(
            "{} is {} KiB; an icon's SVG takes at most {} KiB",
            path.display(),
            size.div_ceil(1024),
            MAX_DRAWING_BYTES / 1024,
        ));
    }
    std::fs::read_to_string(path).map_err(cannot)
}

pub(crate) fn set_icon(state: &mut State, member: &str, icon: NewIcon, tx: &mut Tx) {
    let edit = &mut state.window.crew.icon;
    if edit.member != member {
        *edit = IconEdit {
            member: member.to_owned(),
            ..IconEdit::default()
        };
    }
    edit.error = None;
    let command_member = member_ref(member);
    let member = member.to_owned();
    state.ask(
        |request_id| {
            let (icon, icon_svg) = match icon {
                NewIcon::Named(icon) => (Some(icon), None),
                NewIcon::Drawing(svg) => (None, Some(svg)),
            };
            CrewSetMessage {
                member: command_member,
                icon,
                icon_svg,
                request_id: Some(request_id),
                ..CrewSetMessage::new()
            }
        },
        move |state, answer, _| {
            let edit = &mut state.window.crew.icon;
            if edit.member != member {
                return;
            }
            match answer.outcome() {
                Ok(_) => edit.emoji = TextEdit::default(),
                Err(why) => edit.error = Some(why),
            }
        },
        tx,
    );
}

fn open_seed(state: &mut State, seed: &str, _: &From, tx: &mut Tx) {
    let session = selected(state).and_then(|m| m.binding_session.clone());
    let standalone = session.is_none().then_some(true);
    let place = state.window.crew.place.clone();
    state.act(
        |request_id| OpenSeedMessage {
            seed_id: seed.to_owned(),
            session_id: session,
            standalone,
            request_id: Some(request_id),
            ..OpenSeedMessage::new()
        },
        Refused::Prefixed("Could not open the seed"),
        move |state, reply, tx| {
            let Some(OpenSeedResultMessage {
                desktop_id: Some(desktop),
                tile_id: Some(tile),
                ..
            }) = reply.parse::<OpenSeedResultMessage>()
            else {
                return;
            };
            state.window.crew.back = Some(Back {
                desktop: desktop.clone(),
                tile: tile.clone(),
                place,
                arrived: false,
            });
            close_now(state, tx);
            crate::desktop::reveal_leaf(state, &desktop, &tile, true, tx);
        },
        tx,
    );
}

pub(crate) fn go_back(state: &mut State, tx: &mut Tx) {
    let Some(back) = state.window.crew.back.take() else {
        return;
    };
    state.window.crew.place = back.place;
    show(state, tx);
}

pub(crate) fn back_tile(state: &State) -> Option<(&str, &str)> {
    state
        .window
        .crew
        .back
        .as_ref()
        .map(|b| (b.desktop.as_str(), b.tile.as_str()))
}

pub(crate) fn follow(state: &mut State, tx: &mut Tx) {
    launch::follow(state);
    seeds::sync(state, tx);
    let Some(back) = &mut state.window.crew.back else {
        return;
    };
    let shown = state
        .facts
        .desktops
        .iter()
        .any(|d| d.id == back.desktop && d.tree().is_some_and(|t| t.has_leaf(&back.tile)));
    if shown {
        back.arrived = true;
    } else if back.arrived {
        state.window.crew.back = None;
    }
}

pub(crate) fn reconnected(state: &mut State, tx: &mut Tx) {
    launch::reconnected(state, tx);
    charter::reconnected(state, tx);
    if is_open(state) {
        entered(state, tx);
    }
}

pub(crate) fn poll(state: &mut State, now: f64, tx: &mut Tx) -> bool {
    let listed = is_open(state) && crate::settings::crew_poll(state, tx);
    let rows = crate::sidebar::crew::poll(state, now, tx);
    charter::poll(state, now, tx) | listed | rows
}
