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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Anchor {
    Waiting,
    Runs,
}

impl Anchor {
    fn key(self) -> &'static str {
        match self {
            Anchor::Waiting => PILL,
            Anchor::Runs => RUNS,
        }
    }

    fn peek(self) -> &'static str {
        match self {
            Anchor::Waiting => "queue-bar.peek",
            Anchor::Runs => "queue-bar.runs-peek",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Hover {
    at: Option<Anchor>,
    anchor: bool,
    peek: bool,
}

pub(crate) fn anchor_hovered(state: &mut State, anchor: Anchor, inside: bool) {
    let hover = &mut state.window.bar_peek;
    if inside {
        *hover = Hover {
            at: Some(anchor),
            anchor: true,
            peek: false,
        };
    } else if hover.at == Some(anchor) {
        hover.anchor = false;
    }
    sync_overlay(state);
}

pub(crate) fn dismiss(state: &mut State) {
    state.window.bar_peek = Hover::default();
    state.window.leave_overlay(crate::focus::Overlay::BarPeek);
}

pub(crate) fn on_hidden(hover: &mut Hover, focus: &mut crate::focus::FocusStack) {
    *hover = Hover::default();
    focus.leave_overlay(crate::focus::Overlay::BarPeek);
}

pub(crate) fn follow(state: &mut State) {
    if !is_open(state)
        && (state.window.bar_peek != Hover::default()
            || state
                .window
                .ephemeral
                .focus
                .has_overlay(crate::focus::Overlay::BarPeek))
    {
        dismiss(state);
    }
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

fn shown(state: &State) -> Option<Anchor> {
    let hover = state.window.bar_peek;
    let open = (hover.anchor || hover.peek)
        && state.window.layer().is_none()
        && state.window.sidebar_hidden
        && super::actions::queue_flow(state);
    hover.at.filter(|_| open)
}

pub(crate) fn is_open(state: &State) -> bool {
    shown(state).is_some()
}

pub(crate) fn view(state: &State, t: &Tokens) -> Option<El> {
    let anchor = shown(state)?;
    let (rows, foot) = match anchor {
        Anchor::Waiting => {
            let (rows, more) = crate::palette::peek_rows(state);
            let search = crate::palette::label_of(state, &crate::Action::UiActionMenu);
            let foot = (more > 0).then(|| match search {
                Some(keys) => format!("{more} more · {keys} to search"),
                None => format!("{more} more"),
            });
            (rows, foot)
        }
        Anchor::Runs => {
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
    let peek = anchor.peek();
    let rows = rows.iter().map(|r| peek_row(peek, r, t));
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
    let (align, label) = match anchor {
        Anchor::Waiting => (Align::Start, "Agents"),
        Anchor::Runs => (Align::End, "Automation runs"),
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
            .anchored_fit(anchor.key(), Side::Bottom, align, 0.0),
    )
}

fn peek_row(peek: &str, r: &Row, t: &Tokens) -> El {
    let key = format!("{peek}.{}", r.key);
    let face = crate::palette::row_face(r, key, crate::palette::Place::Peek, t);
    if !r.selectable() {
        return face;
    }
    let picked = r.key.clone();
    face.role("button")
        .on_press_tx(move |state: &mut State, tx: &mut Tx| {
            dismiss(state);
            crate::palette::open_peeked(state, &picked, tx);
        })
}
