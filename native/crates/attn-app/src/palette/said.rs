use std::rc::Rc;

use attn_protocol::SessionID;
use attn_ui::Tokens;
use attn_ui::blocks::{Passage, Stack};
use attn_ui::system::{ListRow, Type, words};
use rune::{El, Tx, col};

use super::{Face, Look, Pick, Row, face, is_open};
use crate::said::{self, Conversation, Wanted};
use crate::{Action, State};

/// How many conversations stand under the agents.
const SHOWN: i64 = 3;

const CONVERSATION: &str = "said:";

const ALL: &str = "said-all";

const GROUP: &str = "palette.said";

fn wanted(state: &State) -> Option<Wanted> {
    let search = &state.window.search;
    let lists_agents = is_open(state)
        && search.snoozing.is_none()
        && search.moving.is_none()
        && search.routing.is_none()
        && search.asking.is_none()
        && face(&search.query.text) == Face::Agents;
    (lists_agents && said::is_on(state))
        .then(|| crate::ledger::wanted_for(&search.query.text, state.wall_ms(), SHOWN))?
}

/// Searches for the words in the field while the palette lists agents, and for nothing otherwise, which also drops what Sessions found before.
pub(crate) fn poll(state: &mut State, now: f64, tx: &mut Tx) -> bool {
    let open = is_open(state);
    let was_open = std::mem::replace(&mut state.window.search.was_open, open);
    if !open && (!was_open || crate::ledger::is_open(state)) {
        return false;
    }
    said::want(state, wanted(state), tx);
    said::poll(state, now, |_, _| {}, tx)
}

/// The best conversations, and after them the row that takes the search to Sessions.
pub(super) fn rows(state: &State) -> Vec<Row> {
    let Some(wanted) = wanted(state) else {
        return Vec::new();
    };
    let typed = state.window.search.query.text.trim();
    let search = &state.window.profile.said;
    let open = |conversation: Option<SessionID>| {
        Some(Pick::Open(Action::SearchSessions {
            query: typed.to_owned(),
            conversation,
        }))
    };
    let conversation = |of: &Rc<Conversation>| Row {
        key: format!("{CONVERSATION}{}", of.session.id),
        label: crate::ledger::title(&state.facts, &of.session),
        look: Look::Conversation(Rc::clone(of)),
        pick: open(Some(of.session.id.clone())),
    };
    let total = search.found().filter(|_| search.has_answered(&wanted));
    let total = total.and_then(|found| found.result.as_ref().ok());
    let total = total.map_or(0, |result| result.total);
    let all = Row {
        key: ALL.into(),
        label: match total > SHOWN {
            true => format!("See all {total} conversations"),
            false => format!("Search conversations for “{typed}”"),
        },
        look: Look::AllConversations,
        pick: open(None),
    };
    let conversations = search.conversations().iter().map(conversation);
    conversations.chain([all]).collect()
}

/// The parts of an agent's `name` that the words in the field found.
pub(super) fn in_name(state: &State, name: &str) -> Vec<std::ops::Range<usize>> {
    let typed = state.window.search.query.text.trim();
    match said::is_on(state) && said::is_searchable(typed) {
        true => said::found_in_name(name, typed),
        false => Vec::new(),
    }
}

/// Whether the row keyed `key` comes and goes with what Sessions finds.
pub(super) fn comes_and_goes(key: &str) -> bool {
    key.starts_with(CONVERSATION) || key == ALL
}

/// The row to highlight when the keyboard chose none, or chose a conversation that a newer answer dropped: never a conversation, as they come and go while the user types.
pub(super) fn resting(held: Option<&str>, rows: &[Row]) -> Option<usize> {
    let dropped = held.is_some_and(|key| key.starts_with(CONVERSATION));
    rows.iter().position(|row| match row.look {
        Look::Conversation(_) => false,
        Look::AllConversations => true,
        _ => row.selectable() && !dropped,
    })
}

/// The conversations under their heading, in the room of as many as it can show and a note over them, so that an answer moves nothing below them.
pub(super) fn group(state: &State, mut options: Vec<El>, first: bool, t: &Tokens) -> El {
    let search = &state.window.profile.said;
    let all = options.pop();
    let room = col()
        .key("palette.said.room")
        .w_full()
        .min_h(
            SHOWN as f32 * ListRow::height_with_body(Passage::tallest())
                + ListRow::note_height(Type::Small),
        )
        .children(said::told(search, GROUP, t))
        .children(options);
    let status = said::status(search, GROUP, t);
    Stack::tight()
        .key("palette.said.group")
        .w_full()
        .child(said::heading(GROUP, status, first, t))
        .child(room)
        .children(all)
}

pub(super) fn all_row(row: ListRow, label: &str, t: &Tokens) -> ListRow {
    row.title(label.to_owned())
        .aside(words("in Sessions", Type::Small, t.text_tertiary).single_line())
}
