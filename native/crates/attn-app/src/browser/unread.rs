//! What the pages of a browser tile's tabs say is unread in them, read from their titles alone.

use std::collections::BTreeMap;

use attn_client::TileKey;
use attn_client::layout::StoredTab;
use attn_ui::system::Unread;

use super::Tabs;
use crate::State;
use crate::app_store::AppStore;

/// Each loaded browser tile's tabs with something unread, by tab id.
pub(crate) type Marks = BTreeMap<TileKey, BTreeMap<String, Mark>>;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct Mark {
    unread: Unread,
    /// The page flashes it in its title by turns with its plain one, so a plain title does not
    /// say that it was read. It stays until the person goes to the tab; from then on, the next
    /// plain title takes it away.
    until_seen: bool,
}

/// Follows the titles of the tabs `page` holds now, before they take the place of its last ones.
pub(super) fn follow(state: &State, page: &TileKey, strip: Option<&Tabs>) {
    let mut shared = state.shared.browser.lock().unwrap();
    let was = shared.unread.remove(page).unwrap_or_default();
    let Some(strip) = strip else {
        return;
    };
    let shown = &strip.tabs[strip.shown].id;
    let came_to_it =
        (shared.tabs.get(page)).is_some_and(|before| before.tabs[before.shown].id != *shown);
    let marks = (strip.tabs.iter())
        .filter_map(|tab| {
            let before = was.get(&tab.id);
            let seen = came_to_it && tab.id == *shown;
            let mark = match title_says(&tab.title, &tab.url) {
                Some(says) => Mark {
                    until_seen: says.until_seen
                        && !seen
                        && before.is_none_or(|mark| mark.until_seen),
                    ..says
                },
                None => before.filter(|mark| mark.until_seen && !seen)?.clone(),
            };
            Some((tab.id.clone(), mark))
        })
        .collect();
    shared.unread.insert(page.clone(), marks);
}

/// The person is on the shown tab of `page`; true when that took a mark away.
pub(super) fn seen(state: &State, page: &TileKey) -> bool {
    {
        let mut shared = state.shared.browser.lock().unwrap();
        let Some(strip) = shared.tabs.get(page) else {
            return false;
        };
        let tab = &strip.tabs[strip.shown];
        let (id, flashes_now) = (tab.id.clone(), title_says(&tab.title, &tab.url).is_some());
        let Some(marks) = shared.unread.get_mut(page) else {
            return false;
        };
        let Some(mark) = marks.get_mut(&id).filter(|mark| mark.until_seen) else {
            return false;
        };
        if flashes_now {
            mark.until_seen = false;
            return false;
        }
        marks.remove(&id);
        shared.revision += 1;
    }
    (state.shared).wake_peers(state.window.tile.as_ref().map(|t| t.key()));
    true
}

pub(super) fn in_tab(state: &State, page: &TileKey, id: &str) -> Option<Unread> {
    let shared = state.shared.browser.lock().unwrap();
    Some(shared.unread.get(page)?.get(id)?.unread.clone())
}

pub(crate) fn marks(shared: &AppStore) -> Marks {
    shared.browser.lock().unwrap().unread.clone()
}

/// What is unread in a tab the daemon stores: what its page says now while the tile is loaded,
/// else what its last title said.
pub(crate) fn in_stored_tab(live: &Marks, page: &TileKey, tab: &StoredTab) -> Option<Unread> {
    match live.get(page) {
        Some(marks) => marks.get(&tab.id).cloned(),
        None => title_says(&tab.title, &tab.url),
    }
    .map(|mark| mark.unread)
}

fn title_says(title: &str, url: &str) -> Option<Mark> {
    let title = title.trim();
    let steady = leading_count(title)
        .or_else(|| slack(title))
        .or_else(|| gmail(title, url));
    let until_seen = steady.is_none();
    let unread = steady.or_else(|| telegram(title))?;
    Some(Mark { unread, until_seen })
}

/// `(3) Messages`, as most sites have it.
fn leading_count(title: &str) -> Option<Unread> {
    let (count, _) = title.strip_prefix('(')?.split_once(')')?;
    counted(count)
}

/// `* general (Channel) - Acme - 3 new items - Slack`. The star, or `!` for a mention, can stand
/// without a count.
fn slack(title: &str) -> Option<Unread> {
    let said = title.strip_suffix(" - Slack")?;
    let last = said.rsplit(" - ").next().unwrap_or(said);
    let count = last
        .strip_suffix(" new items")
        .or_else(|| last.strip_suffix(" new item"));
    let marked = said.starts_with("* ") || said.starts_with("! ");
    count
        .and_then(counted)
        .or_else(|| marked.then_some(Unread::Some))
}

/// `Inbox (3) - me@example.com - Gmail`, whose last part is a company's own name for some.
fn gmail(title: &str, url: &str) -> Option<Unread> {
    let mut parts = title.rsplitn(3, " - ");
    let (_, address, label) = (parts.next()?, parts.next()?, parts.next()?);
    if !address.contains('@') || address.contains(' ') || shows_one_mail(url) {
        return None;
    }
    counted(label.strip_suffix(')')?.rsplit_once(" (")?.1)
}

/// Whether Gmail shows a mail, whose subject takes the label's place in the title.
fn shows_one_mail(url: &str) -> bool {
    let last = url
        .split_once('#')
        .and_then(|(_, place)| place.rsplit_once('/'));
    last.is_some_and(|(_, id)| id.len() >= 30 && id.chars().all(|c| c.is_ascii_alphanumeric()))
}

/// `3 notifications`, which Telegram's web apps show every other second.
fn telegram(title: &str) -> Option<Unread> {
    let count = title
        .strip_suffix(" notifications")
        .or_else(|| title.strip_suffix(" notification"))?;
    counted(count)
}

fn counted(said: &str) -> Option<Unread> {
    let (number, more) = match said.strip_suffix('+') {
        Some(number) => (number, "+"),
        None => (said, ""),
    };
    let digits: String = number
        .chars()
        .filter(|c| !matches!(c, ',' | '.' | '\u{a0}' | '\u{202f}'))
        .collect();
    if !digits.starts_with(|first: char| ('1'..='9').contains(&first))
        || !digits.chars().all(|c| c.is_ascii_digit())
    {
        return None;
    }
    Some(Unread::Count(if digits.len() > 2 {
        "99+".to_owned()
    } else {
        format!("{digits}{more}")
    }))
}
