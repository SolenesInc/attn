//! The list under a browser tile's address field while the person types in it.

use attn_client::TileKey;
use attn_ui::system::{self, IconSize, ListRow, Size, icon_button};
use attn_ui::{Tokens, icon};
use rune::{El, Key, KeyEvent, TextEdit, Tx};

use super::suggest::{Kind, Starred, Suggested, Suggestion, bare, suggest};
use super::{Entered, entered, favorites, visits};
use crate::State;
use crate::desktop::layout::LeafKind;

pub(super) struct Suggestions {
    page: TileKey,
    typed: String,
    rows: Vec<Suggestion>,
    /// The row Enter takes.
    at: Option<usize>,
    /// What the field holds while the rows are about it.
    field: String,
}

/// The visited pages, and the favorites and pinned tabs, of the selected profile.
fn starred(state: &State) -> Vec<Starred> {
    let selected = &state.facts.profiles.selected;
    let pinned = (state.facts.desktops.iter())
        .filter(|desktop| desktop.profile_id.as_str() == *selected)
        .flat_map(|desktop| desktop.leaves())
        .flat_map(|leaf| match &leaf.kind {
            LeafKind::Tile { kind, tabs, .. } if kind == super::KIND => tabs.clone(),
            _ => Vec::new(),
        })
        .filter(|tab| tab.pinned)
        .map(|tab| Starred {
            kind: Kind::Pinned,
            url: tab.url,
            title: tab.title,
            name: tab.name,
        });
    (favorites::all(state).into_iter())
        .map(|favorite| match favorite.title {
            Some(title) => (favorite.url, title, favorite.name),
            None => (favorite.url, favorite.name, String::new()),
        })
        .map(|(url, title, name)| Starred {
            kind: Kind::Favorite,
            url,
            title,
            name,
        })
        .chain(pinned)
        .collect()
}

fn find(state: &State, typed: &str) -> Suggested {
    let visited = visits::pages(state, &state.facts.profiles.selected);
    suggest(typed, &visited, &starred(state), visits::now(state))
}

fn field<'a>(state: &'a mut State, page: &TileKey) -> &'a mut TextEdit {
    state.browser.edit_address(&state.shared, page)
}

/// Follows what the person typed. The field fills in the rest of an address only behind one more
/// character typed at its end, so a paste, a deletion and an edit in the middle stay as they are.
pub(super) fn typed(state: &mut State, page: &TileKey) {
    let edit = field(state, page);
    if edit.preedit().is_some() {
        return;
    }
    let text = edit.text.clone();
    let at_end = edit.anchor == text.len() && edit.focus == text.len();
    let before = (state.browser.suggestions.as_ref())
        .filter(|open| open.page == *page)
        .map_or("", |open| open.typed.as_str());
    let grew =
        at_end && (text.strip_prefix(before)).is_some_and(|added| added.chars().count() == 1);
    let Suggested { rows, leads, rest } = find(state, &text);
    if rows.is_empty() {
        return close(state);
    }
    let fills = leads && (grew || rest.is_empty());
    let at = if fills {
        Some(0)
    } else {
        matches!(entered(&text), Entered::Search(_))
            .then(|| rows.iter().position(|row| row.kind == Kind::Search))
            .flatten()
    };
    let filled = if fills {
        format!("{text}{rest}")
    } else {
        text.clone()
    };
    if filled != text {
        let edit = field(state, page);
        edit.replace_text(&filled);
        edit.set_selection(text.len(), filled.len());
    }
    state.browser.suggestions = Some(Suggestions {
        page: page.clone(),
        typed: text,
        rows,
        at,
        field: filled,
    });
    super::place_again(state);
}

pub(super) fn close(state: &mut State) {
    if state.browser.suggestions.take().is_some() {
        super::place_again(state);
    }
}

/// The open list, while the field still holds what its rows are about.
fn open<'a>(state: &'a State, page: &TileKey) -> Option<&'a Suggestions> {
    let held = state.browser.typed_address(&state.shared, page);
    (state.browser.suggestions.as_ref())
        .filter(|open| open.page == *page && open.field.trim() == held)
}

/// The address Enter opens: the chosen row's.
pub(super) fn chosen(state: &State, page: &TileKey) -> Option<String> {
    let open = open(state, page)?;
    Some(open.rows[open.at?].url.clone())
}

pub(super) fn on_key(state: &mut State, page: &TileKey, ev: &KeyEvent) -> bool {
    if field(state, page).preedit().is_some() {
        return false;
    }
    let Some(open) = open(state, page) else {
        return false;
    };
    let (count, at) = (open.rows.len(), open.at);
    match ev.key {
        Key::Down => step(state, page, at.map_or(0, |at| (at + 1) % count)),
        Key::Up => step(
            state,
            page,
            at.map_or(count - 1, |at| (at + count - 1) % count),
        ),
        Key::Escape => {
            close(state);
            super::restore_address(state, page);
        }
        Key::Delete if ev.mods.shift => {
            let Some(at) = at.filter(|at| open.rows[*at].kind == Kind::Visited) else {
                return false;
            };
            remove(state, page, at);
        }
        _ => return false,
    }
    true
}

fn step(state: &mut State, page: &TileKey, to: usize) {
    let Some(open) = state.browser.suggestions.as_mut() else {
        return;
    };
    let row = &open.rows[to];
    let text = match row.kind {
        Kind::Search => open.typed.clone(),
        _ => row.url.clone(),
    };
    open.at = Some(to);
    open.field.clone_from(&text);
    field(state, page).replace_text(&text);
}

fn choose(state: &mut State, page: &TileKey, at: usize, tx: &mut Tx) {
    let Some(url) = open(state, page).and_then(|open| Some(open.rows.get(at)?.url.clone())) else {
        return;
    };
    close(state);
    super::navigate_to(state, page, &url, tx);
    tx.blur();
}

fn remove(state: &mut State, page: &TileKey, at: usize) {
    let Some((typed, url)) = open(state, page)
        .and_then(|open| Some((open.typed.clone(), open.rows.get(at)?.url.clone())))
    else {
        return;
    };
    let profile = state.facts.profiles.selected.clone();
    visits::remove(state, &profile, &url);
    let edit = field(state, page);
    edit.replace_text(&typed);
    self::typed(state, page);
}

fn list_key(page: &TileKey) -> String {
    format!("tile.{}.suggestions.{}", page.tile, page.desktop)
}

/// Lies over the top of the page. The web page is a view of its own that would cover the list, so
/// [`cut`] takes the list's part off what shows of the page, which neither moves nor resizes.
pub(super) fn list(state: &State, page: &TileKey, t: &Tokens) -> Option<El> {
    let open = open(state, page)?;
    let key = list_key(page);
    let rows = (open.rows.iter().enumerate())
        .map(|(at, suggestion)| row(&key, page, at, suggestion, open.at == Some(at), t));
    let list = ListRow::column()
        .key(key.clone())
        .role("listbox")
        .label("Suggestions")
        .fill(t.bg_panel)
        .border(1.0, t.border)
        .preserve_focus_on_press(true)
        .pin(Some(0.0), Some(0.0), Some(0.0), None)
        .on_drawn_layout_tx(|state: &mut State, [_, y, _, h], tx| {
            state.browser.suggestions_end = y + h;
            super::place_again(state);
            tx.live_only();
        })
        .children(rows);
    Some(list)
}

fn row(
    key: &str,
    page: &TileKey,
    at: usize,
    suggestion: &Suggestion,
    chosen: bool,
    t: &Tokens,
) -> El {
    let key = format!("{key}.{at}");
    let address = bare(&suggestion.url);
    let title = match suggestion.title.trim() {
        "" => address,
        title => title,
    };
    let (mark, said) = match suggestion.kind {
        Kind::Visited => (&icon::RECENT, title.to_owned()),
        Kind::Site => (&icon::BROWSER, title.to_owned()),
        Kind::Favorite => (&icon::STAR_SOLID, title.to_owned()),
        Kind::Pinned => (&icon::PIN, title.to_owned()),
        Kind::Search => (&icon::SEARCH, format!("Search Google for “{title}”")),
    };
    let what = match suggestion.kind {
        Kind::Visited | Kind::Site => address.to_owned(),
        Kind::Favorite => format!("Favorite, {address}"),
        Kind::Pinned => format!("Pinned tab, {address}"),
        Kind::Search => String::new(),
    };
    let ink = match suggestion.kind {
        Kind::Favorite | Kind::Pinned => t.accent,
        Kind::Visited | Kind::Site | Kind::Search => t.text_muted,
    };
    let pressed = page.clone();
    let row = ListRow::new(key.clone(), said.clone())
        .role("option")
        .unfocusable()
        .selected(chosen)
        .lead(system::icon(mark, IconSize::Regular, ink))
        .title(said)
        .description(what)
        .on_press(move |state: &mut State, tx: &mut Tx| choose(state, &pressed, at, tx));
    let row = if suggestion.kind != Kind::Search && title != address {
        row.detail(address.to_owned())
    } else {
        row
    };
    let row = if suggestion.kind == Kind::Visited {
        let page = page.clone();
        row.hover_controls([icon_button(
            format!("{key}.remove"),
            format!("Remove {address} from history"),
            attn_ui::glyph::TIMES,
            IconSize::Small,
        )
        .size(Size::Small)
        .on_press(move |state: &mut State, _: &mut Tx| remove(state, &page, at))])
    } else {
        row
    };
    row.build(t)
}

/// What shows of the page under the list.
pub(super) fn cut(state: &State, page: &TileKey, visible: &mut [f32; 4]) {
    if open(state, page).is_some() {
        let under = (state.browser.suggestions_end - visible[1]).clamp(0.0, visible[3]);
        visible[1] += under;
        visible[3] -= under;
    }
}
