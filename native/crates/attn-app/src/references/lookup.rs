use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;

use attn_client::{Connection, Facts};
use attn_protocol::session_id;
use attn_protocol::{ResolvedSession, ResolvedSlug, Seed, SessionLedgerEntry};
use attn_term::Sprite;

use super::Subject;
use super::words::{Word, id_at, scanned, words};
use crate::desktop::role_icon;

/// Far past the 1,711 short session ids a 220×70 screen holds. Past it, what the daemon was
/// asked is forgotten and an id still on screen is asked about again.
const ASKED_KEPT: usize = 20_000;
const SEED_LOOKUP_LIMIT: usize = attn_protocol::go_values::MAX_GARDEN_LOOKUP_IDS as usize;
const FIRST_SEED_REVISION: i64 = 1;

#[derive(Clone)]
struct Keyed {
    id: String,
    live: bool,
}

fn role_sprite(session: &attn_protocol::Session) -> Option<Sprite> {
    let role = session.delegation_role.as_ref()?;
    Some(role_icon::Mark::of(Some(role)).sprite())
}

#[derive(Clone, Default)]
struct Index {
    seeds: HashSet<String>,
    resolved_seeds: HashMap<String, Arc<Seed>>,
    resolved_slugs: HashMap<String, String>,
    live: HashMap<String, Option<Sprite>>,
    by_key: HashMap<u32, Vec<Keyed>>,
}

#[derive(Default)]
struct Wondered {
    unresolved: HashSet<String>,
    asked: HashSet<String>,
    unresolved_seeds: HashSet<String>,
    asked_seeds: HashSet<String>,
    unresolved_slugs: HashSet<String>,
    asked_slugs: HashSet<String>,
}

#[derive(Clone, Default)]
pub(crate) struct Known {
    revision: u64,
    index: Rc<Index>,
    wondered: Rc<RefCell<Wondered>>,
}

impl PartialEq for Known {
    fn eq(&self, other: &Known) -> bool {
        self.revision == other.revision
    }
}

impl Hash for Known {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.revision.hash(state);
    }
}

impl Index {
    fn named(&self, word: &Word<'_>) -> Option<Subject> {
        match word {
            Word::Seed(id) => (self.seeds.contains(*id) || self.resolved_seeds.contains_key(*id))
                .then(|| Subject::Seed((*id).to_owned())),
            Word::Slug(slug) => self
                .resolved_slugs
                .get(*slug)
                .map(|id| Subject::Seed(id.clone())),
            Word::Short(id) => self.session(id, |_| true),
            Word::Uuid(id) => self.session(id, |known| known == *id),
            Word::Hex(start) => self.session(start, |known| known.starts_with(start)),
        }
    }

    fn session(&self, reference: &str, fits: impl Fn(&str) -> bool) -> Option<Subject> {
        let known = self.by_key.get(&session_id::key_of(reference)?)?;
        let fitting = |live: bool| known.iter().filter(move |k| k.live == live);
        let mut live = fitting(true).filter(|k| fits(&k.id)).peekable();
        let mut closed = fitting(false).filter(|k| fits(&k.id));
        let one = match live.peek() {
            Some(_) => live.next().filter(|_| live.next().is_none()),
            None => closed.next().filter(|_| closed.next().is_none()),
        };
        one.map(|k| Subject::Session(k.id.clone()))
    }

    fn icon(&self, word: &Word<'_>, target: &Subject) -> Option<Sprite> {
        match (word, target) {
            (Word::Short(_), Subject::Session(id)) => *self.live.get(id)?,
            _ => None,
        }
    }

    fn key_sessions(&mut self, closed: &HashMap<String, SessionLedgerEntry>) {
        self.by_key.clear();
        let live = self.live.keys().map(|id| (id, true));
        let closed = closed.keys().filter(|id| !self.live.contains_key(*id));
        for (id, live) in live.chain(closed.map(|id| (id, false))) {
            let Some(key) = session_id::key_of(id) else {
                continue;
            };
            let id = id.clone();
            self.by_key.entry(key).or_default().push(Keyed { id, live });
        }
    }
}

/// What the home says a word names, once it has said it.
pub(crate) enum Answer<T> {
    Is(T),
    Missing,
    Awaited,
}

impl<T> Answer<T> {
    pub(crate) fn found(self) -> Option<T> {
        match self {
            Answer::Is(found) => Some(found),
            Answer::Missing | Answer::Awaited => None,
        }
    }

    pub(crate) fn map<U>(self, to: impl FnOnce(T) -> U) -> Answer<U> {
        match self {
            Answer::Is(found) => Answer::Is(to(found)),
            Answer::Missing => Answer::Missing,
            Answer::Awaited => Answer::Awaited,
        }
    }
}

impl Wondered {
    fn wonder<T>(&mut self, word: &Word<'_>) -> Answer<T> {
        let (id, asked, unresolved) = match word {
            Word::Hex(_) => return Answer::Missing,
            Word::Short(id) | Word::Uuid(id) => (id, &self.asked, &mut self.unresolved),
            Word::Seed(id) => (id, &self.asked_seeds, &mut self.unresolved_seeds),
            Word::Slug(slug) => (slug, &self.asked_slugs, &mut self.unresolved_slugs),
        };
        if asked.contains(*id) {
            return Answer::Missing;
        }
        unresolved.insert((*id).to_owned());
        Answer::Awaited
    }
}

impl Known {
    pub(crate) fn answer(&self, word: &Word<'_>) -> Answer<Subject> {
        match self.index.named(word) {
            Some(named) => Answer::Is(named),
            None => self.wondered.borrow_mut().wonder(word),
        }
    }

    /// Whether the thing a link names by its whole id is here.
    pub(crate) fn linked(&self, target: &Subject) -> Answer<Subject> {
        match (id_at(target.id().as_bytes()), target) {
            (Some(word @ Word::Seed(_)), Subject::Seed(id))
            | (Some(word @ Word::Uuid(_)), Subject::Session(id))
                if word.text() == id =>
            {
                self.answer(&word)
            }
            _ => Answer::Missing,
        }
    }

    pub(crate) fn word(&self, text: &str) -> Answer<Subject> {
        let mut answer = None;
        words(text.as_bytes(), |span, word| {
            if answer.is_none() && span.end - span.start == text.len() {
                answer = Some(self.answer(&word));
            }
            true
        });
        answer.unwrap_or(Answer::Missing)
    }

    pub(crate) fn seed(&self, id: &str) -> Answer<Arc<Seed>> {
        match (self.index.resolved_seeds.get(id), id_at(id.as_bytes())) {
            (Some(seed), _) => Answer::Is(seed.clone()),
            (None, Some(word @ Word::Seed(whole))) if whole == id => {
                self.wondered.borrow_mut().wonder(&word)
            }
            _ => Answer::Missing,
        }
    }

    pub(crate) fn closed(&self, id: &str) -> Answer<()> {
        let held = session_id::key_of(id).and_then(|key| self.index.by_key.get(&key));
        if held.is_some_and(|held| held.iter().any(|k| k.id == id)) {
            return Answer::Is(());
        }
        match id_at(id.as_bytes()) {
            Some(word @ Word::Uuid(whole)) if whole == id => {
                self.wondered.borrow_mut().wonder(&word)
            }
            _ => Answer::Missing,
        }
    }

    pub(crate) fn in_text(
        &self,
        text: &str,
        mut name: impl FnMut(&str) -> Option<Subject>,
    ) -> Vec<(Range<usize>, Subject)> {
        let bytes = text.as_bytes();
        let mut has_dash = false;
        let mut hex_run = 0usize;
        let mut has_hex8 = false;
        let mut plain_ascii = true;
        for &b in bytes {
            if b == b'-' {
                has_dash = true;
                hex_run = 0;
            } else if matches!(b, b'0'..=b'9' | b'a'..=b'f') {
                hex_run += 1;
                if hex_run >= 8 {
                    has_hex8 = true;
                }
            } else {
                hex_run = 0;
            }
            if !(b.is_ascii_graphic() || b == b' ' || b == b'\t') {
                plain_ascii = false;
            }
        }
        if !has_dash && !has_hex8 {
            return Vec::new();
        }
        let mut found = Vec::new();
        if plain_ascii {
            words(bytes, |span, word| {
                let target = name(word.text());
                let named = target.is_some();
                if let Some(target) = target {
                    found.push((span.start..span.end, target));
                }
                named
            });
            return found;
        }
        let (starts, cells): (Vec<usize>, Vec<u8>) = text
            .char_indices()
            .map(|(at, c)| (at, scanned(Some((c, c)))))
            .unzip();
        let byte = |cell: usize| starts.get(cell).copied().unwrap_or(text.len());
        words(&cells, |span, word| {
            let target = name(word.text());
            let named = target.is_some();
            if let Some(target) = target {
                found.push((byte(span.start)..byte(span.end), target));
            }
            named
        });
        found
    }

    pub(crate) fn icon(&self, word: &Word<'_>, target: &Subject) -> Option<Sprite> {
        self.index.icon(word, target)
    }

    fn change(&mut self) -> &mut Index {
        self.revision += 1;
        Rc::make_mut(&mut self.index)
    }
}

pub(crate) enum Route {
    Direct,
    ClosedWorker { session: String, seed: String },
    Awaited,
    Missing,
}

pub(crate) struct AskedSeeds {
    pub(crate) ids: Vec<String>,
    pub(crate) slugs: Vec<String>,
    revision: u64,
}

#[derive(Default)]
pub(crate) struct Lookup {
    profile: String,
    known: Known,
    closed: HashMap<String, SessionLedgerEntry>,
    seed_total: i64,
    garden_full_push: u64,
    seed_lookup_revision: u64,
    seen_closes: u64,
}

impl Lookup {
    fn index(&mut self) {
        self.known.change().key_sessions(&self.closed);
    }

    pub(crate) fn of_profile(&self, profile: &str) -> Lookup {
        Lookup {
            profile: profile.to_owned(),
            known: Known {
                revision: self.known.revision + 1,
                ..Known::default()
            },
            seed_lookup_revision: self.seed_lookup_revision + 1,
            ..Lookup::default()
        }
    }

    pub(crate) fn follow(&mut self, facts: &Facts) -> bool {
        let mut changed = false;
        if facts.connection != Connection::Connected {
            self.seed_lookup_revision += 1;
            let mut wondered = self.known.wondered.borrow_mut();
            wondered.asked.clear();
            wondered.asked_seeds.clear();
            wondered.unresolved_seeds.clear();
            wondered.asked_slugs.clear();
            wondered.unresolved_slugs.clear();
            drop(wondered);
            let index = &self.known.index;
            if !index.resolved_seeds.is_empty() || !index.resolved_slugs.is_empty() {
                let index = self.known.change();
                index.resolved_seeds.clear();
                index.resolved_slugs.clear();
                changed = true;
            }
        }
        let closes = &facts.closes;
        for entry in closes.since(self.seen_closes).unwrap_or(&closes.recent) {
            changed |= self.take_closed(entry.clone());
        }
        self.seen_closes = closes.seq;
        let of_profile =
            |s: &&attn_protocol::Session| s.profile_id.as_str() == facts.profiles.selected;
        let live = || facts.sessions.iter().filter(of_profile);
        let held = &self.known.index.live;
        let known = |s: &attn_protocol::Session| held.get(s.id.as_str()) == Some(&role_sprite(s));
        if live().count() != held.len() || !live().all(known) {
            let live = live()
                .map(|s| (s.id.as_str().to_owned(), role_sprite(s)))
                .collect();
            let index = self.known.change();
            let before = std::mem::replace(&mut index.live, live);
            let live = &index.live;
            self.closed
                .retain(|id, _| before.contains_key(id) || !live.contains_key(id));
            changed = true;
        }
        if changed {
            self.index();
        }
        changed
    }

    fn take_closed(&mut self, entry: SessionLedgerEntry) -> bool {
        let here = entry.profile_id.as_str() == self.profile;
        if here {
            self.closed.insert(entry.id.as_str().to_owned(), entry);
        }
        here
    }

    pub(crate) fn learn_sessions(
        &mut self,
        refs: Vec<String>,
        found: Vec<ResolvedSession>,
    ) -> bool {
        let mut wondered = self.known.wondered.borrow_mut();
        if wondered.asked.len() + refs.len() > ASKED_KEPT {
            wondered.asked.clear();
        }
        for reference in refs {
            wondered.unresolved.remove(&reference);
            wondered.asked.insert(reference);
        }
        drop(wondered);
        if found.is_empty() {
            return false;
        }
        for session in found {
            self.take_closed(session.closed);
        }
        self.index();
        true
    }

    pub(crate) fn learn_seeds(
        &mut self,
        asked: AskedSeeds,
        found: Vec<Seed>,
        resolved_slugs: Vec<ResolvedSlug>,
    ) -> bool {
        let AskedSeeds { ids, slugs, .. } = asked;
        {
            let mut wondered = self.known.wondered.borrow_mut();
            if wondered.asked_seeds.len() + ids.len() > ASKED_KEPT {
                wondered.asked_seeds.clear();
            }
            if wondered.asked_slugs.len() + slugs.len() > ASKED_KEPT {
                wondered.asked_slugs.clear();
            }
            for id in ids {
                wondered.unresolved_seeds.remove(&id);
                if !self.known.index.seeds.contains(&id) {
                    wondered.asked_seeds.insert(id);
                }
            }
            for slug in slugs {
                wondered.unresolved_slugs.remove(&slug);
                wondered.asked_slugs.insert(slug);
            }
        }
        let mut learned = !resolved_slugs.is_empty();
        if learned {
            let named = resolved_slugs.into_iter().map(|r| (r.slug, r.seed_id));
            self.known.change().resolved_slugs.extend(named);
        }
        for seed in found {
            if self.known.index.seeds.contains(&seed.id) {
                continue;
            }
            let id = seed.id.clone();
            self.known
                .change()
                .resolved_seeds
                .insert(id, Arc::new(seed));
            learned = true;
        }
        learned
    }

    pub(crate) fn know_seeds(&mut self, pushed: &[Arc<Seed>], total: i64, full_push: u64) -> bool {
        let known: HashSet<String> = pushed.iter().map(|seed| seed.id.clone()).collect();
        let index = &self.known.index;
        let fresh_snapshot = self.garden_full_push != full_push;
        if index.seeds == known && self.seed_total == total && !fresh_snapshot {
            return false;
        }
        let added: Vec<_> = pushed
            .iter()
            .filter(|seed| !index.seeds.contains(&seed.id))
            .collect();
        let visibly_planted = added
            .iter()
            .filter(|seed| seed.rev == FIRST_SEED_REVISION)
            .count() as i64;
        let may_replace_departed = visibly_planted < added.len() as i64
            && index.seeds.iter().any(|id| !known.contains(id));
        let refresh_slugs =
            fresh_snapshot || may_replace_departed || total != self.seed_total + visibly_planted;
        self.seed_total = total;
        self.garden_full_push = full_push;
        self.seed_lookup_revision += 1;

        let wondered = self.known.wondered.clone();
        let mut wondered = wondered.borrow_mut();
        for id in &known {
            wondered.asked_seeds.remove(id);
            wondered.unresolved_seeds.remove(id);
        }

        let index = self.known.change();
        index.seeds = known;
        index
            .resolved_seeds
            .retain(|id, _| !index.seeds.contains(id));
        if refresh_slugs {
            wondered.asked_slugs.clear();
            index.resolved_slugs.clear();
        } else {
            for seed in added {
                wondered.asked_slugs.remove(&seed.step_slug);
                index.resolved_slugs.remove(&seed.step_slug);
            }
            index.resolved_slugs.retain(|slug, id| {
                let known = index.seeds.contains(id) || index.resolved_seeds.contains_key(id);
                if !known {
                    wondered.asked_slugs.remove(slug);
                }
                known
            });
        }
        true
    }

    pub(crate) fn wonders_about_sessions(&self) -> bool {
        !self.known.wondered.borrow().unresolved.is_empty()
    }

    pub(crate) fn wonders_about_seeds(&self) -> bool {
        let wondered = self.known.wondered.borrow();
        !(wondered.unresolved_seeds.is_empty() && wondered.unresolved_slugs.is_empty())
    }

    pub(crate) fn take_wondered_sessions(&mut self) -> Vec<String> {
        take_sorted(&mut self.known.wondered.borrow_mut().unresolved, usize::MAX)
    }

    pub(crate) fn take_wondered_seeds(&mut self) -> AskedSeeds {
        let mut wondered = self.known.wondered.borrow_mut();
        let ids = take_sorted(&mut wondered.unresolved_seeds, SEED_LOOKUP_LIMIT);
        let slugs = if ids.is_empty() {
            take_sorted(&mut wondered.unresolved_slugs, SEED_LOOKUP_LIMIT)
        } else {
            Vec::new()
        };
        AskedSeeds {
            ids,
            slugs,
            revision: self.seed_lookup_revision,
        }
    }

    pub(crate) fn still_asks(&self, asked: &AskedSeeds) -> bool {
        asked.slugs.is_empty() || asked.revision == self.seed_lookup_revision
    }

    pub(crate) fn known(&self) -> &Known {
        &self.known
    }

    pub(crate) fn knows(&self, target: &Subject) -> bool {
        let index = &self.known.index;
        match target {
            Subject::Seed(id) => index.seeds.contains(id) || index.resolved_seeds.contains_key(id),
            Subject::Session(id) => index.live.contains_key(id) || self.closed.contains_key(id),
        }
    }

    pub(crate) fn resolved_seed(&self, id: &str) -> Option<&Arc<Seed>> {
        self.known.index.resolved_seeds.get(id)
    }

    pub(crate) fn resolve_seed(&self, id: &str) -> Option<&Seed> {
        let seed = self.resolved_seed(id);
        if seed.is_none() {
            let mut wondered = self.known.wondered.borrow_mut();
            wondered.wonder::<()>(&Word::Seed(id));
        }
        seed.map(Arc::as_ref)
    }

    pub(crate) fn closed_session(&self, id: &str) -> Option<&SessionLedgerEntry> {
        let live = self.known.index.live.contains_key(id);
        self.closed.get(id).filter(|_| !live)
    }

    pub(crate) fn route(&self, target: &Subject) -> Route {
        if !self.knows(target) {
            let awaited = match target {
                Subject::Seed(id) => matches!(self.known.seed(id), Answer::Awaited),
                Subject::Session(id) => matches!(self.known.closed(id), Answer::Awaited),
            };
            return if awaited {
                Route::Awaited
            } else {
                Route::Missing
            };
        }
        let Subject::Session(session) = target else {
            return Route::Direct;
        };
        match self
            .closed_session(session)
            .and_then(|s| s.worker_seed.clone())
        {
            Some(seed) => Route::ClosedWorker {
                session: session.clone(),
                seed,
            },
            None => Route::Direct,
        }
    }
}

fn take_sorted(wanted: &mut HashSet<String>, limit: usize) -> Vec<String> {
    let mut all: Vec<String> = wanted.drain().collect();
    all.sort();
    let rest = all.split_off(limit.min(all.len()));
    wanted.extend(rest);
    all
}
