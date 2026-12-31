use attn_protocol::{
    ChangeModuleDataMessage, DesktopRenameMessage, RenameResultMessage, RenameSessionMessage,
    SessionID,
};
use attn_ui::Tokens;
use attn_ui::blocks::{Actions, Block, Popover, Refusal};
use attn_ui::system::{Button, FieldState, Look, Spot, TextInput, line_box};
use rune::{Cx, El, TextEdit, Tx};
use rune_kit::Placement;

use crate::State;
use crate::requests::Answer;

#[derive(Clone, PartialEq, Eq)]
pub enum Named {
    Session(SessionID),
    Desktop(String),
    Board(String),
}

impl Named {
    fn key(&self) -> &'static str {
        match self {
            Named::Session(_) => "session.rename",
            Named::Desktop(_) => "desktop.rename",
            Named::Board(_) => "board.rename",
        }
    }

    fn label(&self) -> &'static str {
        match self {
            Named::Session(_) => "Rename session",
            Named::Desktop(_) => "Rename desktop",
            Named::Board(_) => "Rename board",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Opener {
    Control(String),
    Tile(String),
    Screen(String),
}

impl Opener {
    fn key(&self) -> &str {
        match self {
            Opener::Control(key) | Opener::Tile(key) | Opener::Screen(key) => key,
        }
    }
}

pub struct Rename {
    pub named: Named,
    pub under: Opener,
    pub was: String,
    pub edit: TextEdit,
    pub default_name: Option<String>,
    pub refused: Option<String>,
    pub saving: bool,
}

pub(crate) fn session(state: &mut State, session: &SessionID, under: Opener, tx: &mut Tx) {
    let Some(label) = state
        .facts
        .sessions
        .iter()
        .find(|s| &s.id == session)
        .map(|s| s.label.clone())
    else {
        return;
    };
    open(
        state,
        Named::Session(session.clone()),
        under,
        label,
        None,
        tx,
    );
}

pub(crate) fn desktop(state: &mut State, desktop: &str, under: Opener, tx: &mut Tx) {
    let desktops = &state.facts.desktops;
    let Some(found) = desktops.iter().find(|d| d.id == desktop) else {
        return;
    };
    let default_name = format!("Desktop {}", super::model::desktop_number(found, desktops));
    let name = found.name.clone();
    open(
        state,
        Named::Desktop(desktop.to_owned()),
        under,
        name,
        Some(default_name),
        tx,
    );
}

pub(crate) fn board(state: &mut State, board: &str, under: Opener, tx: &mut Tx) {
    if let Some(name) = crate::notebook::boards::name(&state.facts, board) {
        open(state, Named::Board(board.to_owned()), under, name, None, tx);
    }
}

fn open(
    state: &mut State,
    named: Named,
    under: Opener,
    was: String,
    default_name: Option<String>,
    tx: &mut Tx,
) {
    let mut edit = TextEdit::new(was.clone());
    edit.anchor = 0;
    state.window.session_menu = None;
    state
        .window
        .leave_overlay(crate::focus::Overlay::SessionMenu);
    let ret = crate::focus::FocusReturn::Control {
        key: under.key().to_owned(),
        ring: false,
    };
    state.window.open_overlay_focus(
        crate::focus::Overlay::Rename,
        format!("{}.field", named.key()),
        true,
        ret,
        tx,
    );
    state.window.ephemeral.rename = Some(Rename {
        named,
        under,
        was,
        edit,
        default_name,
        refused: None,
        saving: false,
    });
}

pub(crate) fn follow(state: &mut State) {
    let gone = state
        .window
        .ephemeral
        .rename
        .as_ref()
        .is_some_and(|r| match &r.named {
            Named::Session(id) => !state.facts.sessions.iter().any(|s| &s.id == id),
            Named::Desktop(id) => !state.facts.desktops.iter().any(|d| &d.id == id),
            Named::Board(id) => {
                !crate::notebook::boards::is_offered(&state.facts)
                    || crate::notebook::boards::name(&state.facts, id).is_none()
            }
        });
    if gone {
        state.window.ephemeral.rename = None;
        state.window.leave_overlay(crate::focus::Overlay::Rename);
    }
}

fn submit(state: &mut State, tx: &mut Tx) {
    let Some(rename) = &mut state.window.ephemeral.rename else {
        return;
    };
    if rename.saving {
        return;
    }
    let name = rename.edit.text.trim().to_owned();
    if name == rename.was.trim() {
        state.window.ephemeral.rename = None;
        state.window.pop_overlay(crate::focus::Overlay::Rename, tx);
        return;
    }
    let named = rename.named.clone();
    match &named {
        Named::Session(id) => {
            let shell = state
                .facts
                .sessions
                .iter()
                .any(|s| &s.id == id && s.agent == "shell");
            if name.is_empty() && !shell {
                rename.refused = Some(
                    "An agent name cannot be empty; only shell terminals have automatic titles"
                        .into(),
                );
                return;
            }
            rename.saving = true;
            let command = RenameSessionMessage {
                session_id: id.clone(),
                label: name,
                ..RenameSessionMessage::new()
            };
            state.ask_as(
                id.as_str().to_owned(),
                &command,
                move |state, answer, tx| {
                    let result: Option<RenameResultMessage> = answer.parse();
                    let refused = match result {
                        Some(r) if r.success => None,
                        r => Some(
                            r.and_then(|r| r.error)
                                .filter(|e| !e.is_empty())
                                .unwrap_or_else(|| {
                                    "The daemon did not answer; the name was not saved".into()
                                }),
                        ),
                    };
                    settle(state, &named, refused, tx);
                },
                tx,
            );
        }
        Named::Desktop(id) => {
            rename.saving = true;
            let desktop_id = id.clone();
            state.ask(
                |request_id| DesktopRenameMessage {
                    request_id,
                    desktop_id,
                    name,
                    ..DesktopRenameMessage::new()
                },
                move |state, answer: Answer, tx| settle(state, &named, answer.outcome().err(), tx),
                tx,
            );
        }
        Named::Board(_) if name.is_empty() => {
            rename.refused = Some("A board needs a name".into());
        }
        Named::Board(id) => {
            rename.saving = true;
            let path = ["boards", id, "name"].map(str::to_owned).to_vec();
            let profile_id = state.facts.profiles.selected.clone();
            state.ask(
                |request_id| ChangeModuleDataMessage {
                    module: crate::notebook::boards::MODULE.into(),
                    path,
                    profile_id: attn_protocol::ProfileRef::new(profile_id),
                    request_id: Some(request_id),
                    value: Some(name.into()),
                    ..ChangeModuleDataMessage::new()
                },
                move |state, answer: Answer, tx| settle(state, &named, answer.outcome().err(), tx),
                tx,
            );
        }
    }
}

fn settle(state: &mut State, named: &Named, refused: Option<String>, tx: &mut Tx) {
    let Some(rename) = state
        .window
        .ephemeral
        .rename
        .as_mut()
        .filter(|r| &r.named == named && r.saving)
    else {
        return;
    };
    match refused {
        None => {
            state.window.ephemeral.rename = None;
            state.window.pop_overlay(crate::focus::Overlay::Rename, tx);
        }
        Some(why) => {
            rename.saving = false;
            rename.refused = Some(why);
        }
    }
}

pub(crate) fn view(state: &State, cx: &Cx<State>, t: &Tokens) -> Option<El> {
    let rename = state.window.ephemeral.rename.as_ref()?;
    let (spot, gap) = match rename.under.clone() {
        Opener::Control(key) => (Spot::Beside(key, Placement::BottomEnd), 4.0),
        Opener::Tile(key) => (Spot::Beside(key, Placement::BottomStart), 0.0),
        Opener::Screen(key) => (Spot::Over(key), 0.0),
    };
    let field = popover(rename, t).focus_return(rename.under.key().to_owned());
    Some(spot.mount(field, gap, t, cx))
}

fn popover(rename: &Rename, t: &Tokens) -> El {
    let key = rename.named.key();
    let label = rename.named.label();
    let field = TextInput::new(&rename.edit)
        .key(format!("{key}.field"))
        .label(label)
        .on_edit(|state: &mut State| {
            &mut state
                .window
                .ephemeral
                .rename
                .as_mut()
                .expect("the rename field shows only while renaming")
                .edit
        })
        .on_submit(submit);
    let field = match &rename.default_name {
        Some(default_name) => field.placeholder(default_name.clone()),
        None => field,
    };
    let field_state = match rename.refused {
        Some(_) => FieldState::Failed,
        None => FieldState::Ready,
    };
    let refused = rename.refused.as_deref().map(|why| {
        Block::custom(
            format!("{key}.why"),
            Refusal::new(format!("{key}.refused"), why.to_owned()).build(t),
        )
    });
    Popover::new(key, label)
        .push(Block::control(
            format!("{key}.name"),
            line_box(field, field_state, t),
        ))
        .push_all(refused)
        .actions(
            Actions::new(format!("{key}.actions"))
                .then_end()
                .push(
                    Button::new("Cancel")
                        .disabled(rename.saving)
                        .on_press(cancel)
                        .build(t)
                        .key(format!("{key}.cancel")),
                )
                .push(
                    Button::new("Save")
                        .look(Look::Primary)
                        .disabled(rename.saving)
                        .on_press(submit)
                        .build(t)
                        .key(format!("{key}.save")),
                ),
        )
        .build(t)
        .modal_tx(true, cancel)
}

fn cancel(state: &mut State, tx: &mut Tx) {
    state.window.ephemeral.rename = None;
    state.window.pop_overlay(crate::focus::Overlay::Rename, tx);
}
