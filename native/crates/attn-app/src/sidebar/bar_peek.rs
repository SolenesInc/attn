use attn_client::TileKey;
use attn_tile::{PartAt, PartCall};
use attn_ui::system::{ListRow, Type};
use attn_ui::{Frame, Tokens};
use rune::{Align, El, Side, Tx, col};
use rune_kit::ScrollBar;

use crate::State;
use crate::palette::Row;

pub(crate) const PILL: &str = "queue-bar.pill";
pub(crate) const RUNS: &str = "queue-bar.runs";
const WIDTH: f32 = 600.0;
/// The room between the anchor and the peek, a bridge inside the peek's hover region so the
/// pointer crosses it without closing the peek.
const GAP: f32 = 6.0;

/// attn's list under a part of the title bar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Peek {
    Waiting,
    Runs,
}

impl Peek {
    fn key(self) -> &'static str {
        match self {
            Peek::Waiting => "queue-bar.peek",
            Peek::Runs => "queue-bar.runs-peek",
        }
    }

    /// What a press of its part does in attn's own bar.
    pub(crate) fn press(self, state: &mut State, tx: &mut Tx) {
        dismiss(state);
        match self {
            Peek::Waiting => {
                crate::dispatch(state, crate::Action::UiActionMenu, tx);
            }
            Peek::Runs => crate::automations::runs::open_oldest(state, tx),
        }
    }
}

/// The part a list opens under: one of attn's own bar, or one of a module's screen.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Anchor {
    peek: Peek,
    screen: Option<(TileKey, PartAt)>,
}

impl Anchor {
    pub(crate) fn own(peek: Peek) -> Anchor {
        Anchor { peek, screen: None }
    }

    pub(crate) fn on_screen(peek: Peek, place: &TileKey, at: &PartAt) -> Anchor {
        Anchor {
            peek,
            screen: Some((place.clone(), at.clone())),
        }
    }

    fn key(&self, state: &State) -> String {
        match (&self.screen, self.peek) {
            (Some((place, at)), _) => state.scripts.part_drawn_as(place, at.key.clone()),
            (None, Peek::Waiting) => PILL.to_owned(),
            (None, Peek::Runs) => RUNS.to_owned(),
        }
    }

    fn is_drawn(&self, state: &State) -> bool {
        match &self.screen {
            Some((place, at)) => crate::module::draws_part(state, place, at),
            None => state.window.sidebar_hidden && super::actions::queue_flow(state),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Hover {
    at: Option<Anchor>,
    anchor: bool,
    peek: bool,
}

pub(crate) fn hovered(state: &mut State, anchor: Anchor, inside: bool) {
    let hover = &mut state.window.bar_peek;
    if inside {
        *hover = Hover {
            at: Some(anchor),
            anchor: true,
            peek: false,
        };
    } else if hover.at.as_ref() == Some(&anchor) {
        hover.anchor = false;
    }
    sync_overlay(state);
}

/// Carries out what the person did on a part of a module's screen. A list opens only from the title
/// bar, which it hangs below.
pub(crate) fn on_module_part(
    state: &mut State,
    peek: Peek,
    place: &TileKey,
    at: &PartAt,
    call: PartCall,
    tx: &mut Tx,
) {
    let anchor = Anchor::on_screen(peek, place, at);
    match call {
        PartCall::Over | PartCall::Left if crate::module::in_title_bar(place) => {
            hovered(state, anchor, call == PartCall::Over);
        }
        PartCall::Over | PartCall::Left => {}
        PartCall::Pressed => peek.press(state, tx),
        PartCall::PressedForScript if state.window.bar_peek.at == Some(anchor) => dismiss(state),
        PartCall::PressedForScript => {}
    }
}

pub(crate) fn dismiss(state: &mut State) {
    state.window.bar_peek = Hover::default();
    state.window.leave_overlay(crate::focus::Overlay::BarPeek);
}

pub(crate) fn on_hidden(hover: &mut Hover, focus: &mut crate::focus::FocusStack) {
    *hover = Hover::default();
    focus.leave_overlay(crate::focus::Overlay::BarPeek);
}

/// Closes the list once its part is not drawn, or a layer or a module's popover opened. Whether it
/// closed one.
pub(crate) fn follow(state: &mut State) -> bool {
    let hover = &state.window.bar_peek;
    let held = hover.anchor || hover.peek;
    let gone = held && !is_open(state);
    if gone {
        dismiss(state);
    }
    gone
}

fn sync_overlay(state: &mut State) {
    if is_open(state) {
        state.window.push_overlay(
            crate::focus::Overlay::BarPeek,
            crate::focus::FocusReturn::None,
        );
    } else {
        state.window.leave_overlay(crate::focus::Overlay::BarPeek);
    }
}

fn shown(state: &State) -> Option<&Anchor> {
    let hover = &state.window.bar_peek;
    let at = (hover.at.as_ref()).filter(|_| hover.anchor || hover.peek)?;
    (state.window.layer().is_none() && !crate::module::has_popover(state) && at.is_drawn(state))
        .then_some(at)
}

pub(crate) fn is_open(state: &State) -> bool {
    shown(state).is_some()
}

pub(crate) fn view(state: &State, t: &Tokens) -> Option<El> {
    let anchor = shown(state)?;
    let (rows, foot) = match anchor.peek {
        Peek::Waiting => {
            let (rows, more) = crate::palette::peek_rows(state);
            let search = crate::palette::label_of(state, &crate::Action::UiActionMenu);
            let foot = (more > 0).then(|| match search {
                Some(keys) => format!("{more} more · {keys} to search"),
                None => format!("{more} more"),
            });
            (rows, foot)
        }
        Peek::Runs => {
            let rows = crate::palette::run_rows(state);
            let walks = rows.iter().any(|r| match &r.look {
                crate::palette::Look::Agent { tag, .. } => tag.is_some(),
                _ => false,
            });
            let next = crate::palette::label_of(state, &crate::Action::SessionNextRun);
            let foot = match (walks, next) {
                (true, Some(keys)) => {
                    format!("These stay out of the queue · {keys} opens the oldest one waiting")
                }
                (true, None) => "These stay out of the queue".to_owned(),
                (false, _) => "These stay out of the queue · nothing here needs you".to_owned(),
            };
            (rows, Some(foot))
        }
    };
    let peek = anchor.peek.key();
    let rows = rows.iter().map(|r| peek_row(state, peek, r, t));
    let foot = foot.map(|said| {
        ListRow::note(
            format!("{peek}.more"),
            said,
            Type::Small,
            t.text_tertiary,
            None,
            t,
        )
    });
    let rows = col()
        .key(format!("{peek}.rows"))
        .w_full()
        .shrink()
        .min_h(0.0)
        .scroll(rune::ScrollSpec {
            stick_bottom: false,
        })
        .children(rows)
        .scroll_bar_styled(attn_ui::scroll_bar(t));
    let panel = Frame::panel(t).draw_clipped(
        ListRow::column()
            .key(format!("{peek}.panel"))
            .w(WIDTH)
            .shrink()
            .min_h(0.0)
            .child(rows)
            .children(foot),
    );
    let (align, label) = match anchor.peek {
        Peek::Waiting => (Align::Start, "Agents"),
        Peek::Runs => (Align::End, "Automation runs"),
    };
    Some(
        col()
            .key(peek)
            .role("group")
            .label(label)
            .shrink()
            .min_h(0.0)
            .child(rune::el().h(GAP))
            .child(panel)
            .on_hover_change(|state: &mut State, inside, _: &mut Tx| {
                state.window.bar_peek.peek = inside;
                sync_overlay(state);
            })
            .anchored_fit(anchor.key(state), Side::Bottom, align, 0.0),
    )
}

fn peek_row(state: &State, peek: &str, r: &Row, t: &Tokens) -> El {
    let key = format!("{peek}.{}", r.key);
    let face = crate::palette::row_face(state, r, key, crate::palette::Place::Peek, t);
    if !r.selectable() {
        return face;
    }
    let picked = r.key.clone();
    face.role("button")
        .on_press(move |state: &mut State, tx: &mut Tx| {
            dismiss(state);
            crate::palette::open_peeked(state, &picked, tx);
        })
}
