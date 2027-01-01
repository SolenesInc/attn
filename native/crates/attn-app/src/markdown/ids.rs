use crate::reads::Reads as _;
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use attn_client::{Facts, TileKey};
use attn_protocol::{SessionShowMessage, SessionShowResultMessage};
use attn_ui::Tokens;
use attn_ui::blocks::{AgentState, MarkIn, MentionMark};
use rune::{El, LinkPaint, ShownLink, Span, Tx};
use rune_kit::{Markdown, TextLink};

use crate::State;
use crate::desktop::header_pop::{self, Place};
use crate::files::place::{self, From, Thing};
use crate::requests::Answer as Answered;

use crate::references::{self, Answer, Known, Mark, Route, Subject, href, subject};

pub(crate) const HREF: &str = "attn";
const WRITTEN_BOT: &str = "attn://bot/";

/// Far past the 1,711 ids a screen of terminal text holds. Past it, every text is drawn once more
/// and only what those texts name is kept.
const NAMED_KEPT: usize = 20_000;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Mention {
    Subject(Subject),
    Bot(String),
}

impl Mention {
    pub(crate) fn id(&self) -> &str {
        match self {
            Mention::Subject(Subject::Seed(id) | Subject::Session(id)) | Mention::Bot(id) => id,
        }
    }
}

pub(crate) fn mention(href: &str) -> Option<Mention> {
    references::subject(href)
        .map(Mention::Subject)
        .or_else(|| references::id_after(WRITTEN_BOT, href).map(Mention::Bot))
}

pub(crate) fn is_mention(href: &str) -> bool {
    mention(href).is_some()
}

pub(crate) enum Drawn {
    Ordinary,
    Marked(MentionMark),
    Gone,
}

/// What the texts on screen name, and the state of each thing they name. Two are equal while every
/// text would draw the same.
#[derive(Clone, Default)]
pub(crate) struct Ids {
    named: Rc<Named>,
    revision: u64,
    only_links: bool,
}

static NEXT_IDS: AtomicU64 = AtomicU64::new(1);

impl PartialEq for Ids {
    fn eq(&self, other: &Ids) -> bool {
        (self.named.id, self.revision, self.only_links)
            == (other.named.id, other.revision, other.only_links)
    }
}

impl Hash for Ids {
    fn hash<H: Hasher>(&self, state: &mut H) {
        (self.named.id, self.revision, self.only_links).hash(state);
    }
}

struct Named {
    id: u64,
    sources: RefCell<Sources>,
    words: RefCell<HashMap<String, Option<Subject>>>,
    marks: RefCell<HashMap<Mention, Option<MentionMark>>>,
    awaits: Cell<bool>,
    shown: Cell<bool>,
}

impl Default for Named {
    fn default() -> Self {
        Self {
            id: NEXT_IDS.fetch_add(1, Ordering::Relaxed),
            sources: RefCell::default(),
            words: RefCell::default(),
            marks: RefCell::default(),
            awaits: Cell::default(),
            shown: Cell::default(),
        }
    }
}

#[derive(Clone, Default)]
struct Sources {
    known: Known,
    facts: Arc<Facts>,
}

impl Sources {
    fn now(state: &State) -> Sources {
        Sources {
            known: state.terminals.references().known().clone(),
            facts: state.facts.clone(),
        }
    }

    fn profile(&self) -> &str {
        &self.facts.profiles.selected
    }

    fn same_seeds(&self, other: &Sources) -> bool {
        self.known == other.known && Arc::ptr_eq(&self.facts.garden, &other.facts.garden)
    }

    fn same(&self, other: &Sources) -> bool {
        let (ours, theirs) = (&self.facts, &other.facts);
        self.same_seeds(other)
            && Arc::ptr_eq(&ours.sessions, &theirs.sessions)
            && Arc::ptr_eq(&ours.bots, &theirs.bots)
            && Arc::ptr_eq(&ours.asks, &theirs.asks)
            && Arc::ptr_eq(&ours.automations, &theirs.automations)
            && Arc::ptr_eq(&ours.outposts, &theirs.outposts)
            && ours.machine == theirs.machine
    }

    fn mark(&self, mention: &Mention) -> Answer<MentionMark> {
        match mention {
            Mention::Subject(Subject::Seed(id)) => {
                match self.facts.garden.seed_of(self.profile(), id) {
                    Some(seed) => Answer::Is(MentionMark::Seed(seed.status.clone())),
                    None => {
                        (self.known.seed(id)).map(|seed| MentionMark::Seed(seed.status.clone()))
                    }
                }
            }
            Mention::Subject(Subject::Session(id)) => match self.live(id) {
                Some(live) => Answer::Is(live),
                None => self.known.closed(id).map(|()| MentionMark::Closed),
            },
            Mention::Bot(id) => match self.facts.bots.iter().find(|bot| bot.id == *id) {
                Some(bot) => Answer::Is(
                    (self.live(bot.session_id.as_str()))
                        .unwrap_or(MentionMark::Live(AgentState::Idle)),
                ),
                None => Answer::Missing,
            },
        }
    }

    fn live(&self, id: &str) -> Option<MentionMark> {
        let mut sessions = self.facts.sessions.iter();
        let session =
            sessions.find(|s| s.id.as_str() == id && s.profile_id.as_str() == self.profile())?;
        let state = crate::sidebar::bots::shown_state(&self.facts, session);
        Some(match crate::outpost::offline(session, &self.facts) {
            true => MentionMark::Offline(state),
            false => MentionMark::Live(state),
        })
    }
}

fn asked_again<K: Eq + Hash, T: PartialEq>(
    kept: &HashMap<K, Option<T>>,
    ask: impl Fn(&K) -> Answer<T>,
) -> (bool, bool) {
    let (mut moved, mut awaits) = (false, false);
    for (key, was) in kept {
        match ask(key) {
            Answer::Is(now) => moved |= was.as_ref() != Some(&now),
            Answer::Missing => moved |= was.is_some(),
            Answer::Awaited => awaits |= was.is_some(),
        }
    }
    (moved, awaits)
}

impl Named {
    fn take(&self, now: Sources) -> bool {
        let before = self.sources.replace(now);
        let now = self.sources.borrow();
        if before.profile() != now.profile() {
            self.forget(|_| false, |_| false);
            return true;
        }
        if before.same(&now) && !self.awaits.get() {
            return false;
        }
        let all_seeds = !before.same_seeds(&now) || self.awaits.get();
        let (words_moved, words_await) = match all_seeds {
            true => asked_again(&self.words.borrow(), |word| now.known.word(word)),
            false => (false, false),
        };
        let (marks_moved, marks_await) = {
            let marks = self.marks.borrow();
            asked_again(&marks, |mention| match (mention, &marks[mention]) {
                (Mention::Subject(Subject::Seed(_)), Some(was)) if !all_seeds => {
                    Answer::Is(was.clone())
                }
                (Mention::Subject(Subject::Seed(_)), None) if !all_seeds => Answer::Missing,
                _ => now.mark(mention),
            })
        };
        self.awaits.set(words_await || marks_await);
        let full = self.words.borrow().len() + self.marks.borrow().len() > NAMED_KEPT;
        if !(words_moved || marks_moved || full) {
            return false;
        }
        self.forget(
            |word| matches!(now.known.word(word), Answer::Awaited),
            |mention| matches!(now.mark(mention), Answer::Awaited),
        );
        true
    }

    fn forget(&self, keep_word: impl Fn(&str) -> bool, keep_mark: impl Fn(&Mention) -> bool) {
        (self.words.borrow_mut()).retain(|word, was| was.is_some() && keep_word(word));
        (self.marks.borrow_mut()).retain(|mention, was| was.is_some() && keep_mark(mention));
    }
}

impl Ids {
    fn follow(&mut self, now: Sources) -> bool {
        let moved = self.named.take(now);
        self.revision += u64::from(moved);
        moved
    }

    pub(crate) fn only_links(&self) -> Ids {
        Ids {
            only_links: true,
            ..self.clone()
        }
    }

    pub(crate) fn in_text(&self, run: &str) -> Vec<(Range<usize>, Subject)> {
        if self.only_links {
            return Vec::new();
        }
        let known = self.named.sources.borrow().known.clone();
        known.in_text(run, |word| {
            let mut words = self.named.words.borrow_mut();
            if let Some(named) = words.get(word) {
                return named.clone();
            }
            let named = known.word(word).found();
            words.insert(word.to_owned(), named.clone());
            named
        })
    }

    pub(crate) fn show(&self) {
        self.named.shown.set(true);
    }

    /// Whether a screen has drawn one of them in its words.
    pub(crate) fn are_shown(&self) -> bool {
        self.named.shown.get()
    }

    /// Whether the thing that an address names by its whole id is here.
    pub(crate) fn knows(&self, target: &Subject) -> bool {
        let named = self.in_text(target.id()).into_iter();
        named.map(|(_, named)| named).eq([target.clone()])
    }

    /// Whether `words` are the slug of the seed `id`, in a form that links where it stands alone.
    pub(crate) fn is_slug_of(&self, words: &str, id: &str) -> bool {
        let sources = self.named.sources.borrow();
        let is_it = |slug: &str| slug == words && slug.contains('-');
        match sources.facts.garden.seed_of(sources.profile(), id) {
            Some(seed) => is_it(&seed.step_slug),
            None => (sources.known.seed(id).found()).is_some_and(|seed| is_it(&seed.step_slug)),
        }
    }

    pub(crate) fn mark(&self, mention: &Mention) -> Option<MentionMark> {
        let mut marks = self.named.marks.borrow_mut();
        if let Some(mark) = marks.get(mention) {
            return mark.clone();
        }
        let mark = self.named.sources.borrow().mark(mention).found();
        marks.insert(mention.clone(), mark.clone());
        mark
    }

    pub(crate) fn drawn(&self, href: &str) -> Drawn {
        match mention(href).map(|mention| self.mark(&mention)) {
            None => Drawn::Ordinary,
            Some(None) => Drawn::Gone,
            Some(Some(mark)) => Drawn::Marked(mark),
        }
    }
}

pub(crate) fn links(ids: &Ids, run: &str) -> Vec<(Range<usize>, String)> {
    let found = ids.in_text(run).into_iter();
    found.map(|(at, target)| (at, href(&target))).collect()
}

/// The address of what the whole of `code` names.
pub(crate) fn whole(ids: &Ids, code: &str) -> Option<String> {
    let whole = |(at, href): (Range<usize>, String)| (at == (0..code.len())).then_some(href);
    links(ids, code).into_iter().find_map(whole)
}

fn in_prose(found: Vec<(Range<usize>, String)>) -> Vec<TextLink> {
    let links = found.into_iter();
    links.map(|(at, href)| TextLink::new(at, href)).collect()
}

pub(crate) fn marked(markdown: Markdown, ids: &Ids, t: &Tokens) -> Markdown {
    let (prose, code, marks, known, t) = (ids.clone(), ids.clone(), ids.clone(), ids.clone(), *t);
    markdown
        .text_links(ids.clone(), move |run| in_prose(links(&prose, run)))
        .code_link(t.text_primary, move |text| whole(&code, text))
        .link_mark(move |href| match marks.drawn(href) {
            Drawn::Marked(mark) => Some(mark.icon(MarkIn::Reading, &t)),
            Drawn::Ordinary | Drawn::Gone => None,
        })
        .link_targets(move |href| !matches!(known.drawn(href), Drawn::Gone))
}

pub(crate) fn unmarked(markdown: Markdown, ids: &Ids) -> Markdown {
    let named = ids.clone();
    markdown.text_links(ids.clone(), move |run| in_prose(links(&named, run)))
}

pub(crate) fn span(span: Span, t: &Tokens) -> Span {
    span.color(t.text_primary).underline(t.border_focus)
}

pub(crate) fn look(ids: &Ids, href: &str, t: &Tokens) -> Option<(Span, LinkPaint)> {
    matches!(ids.drawn(href), Drawn::Marked(_)).then(|| look_of(t))
}

pub(crate) fn look_of(t: &Tokens) -> (Span, LinkPaint) {
    (
        span(Span::new(0, 0), t),
        LinkPaint::new()
            .color(t.text_primary)
            .underline(t.text_primary),
    )
}

pub(crate) fn follow(state: &mut State) {
    let now = Sources::now(state);
    let mut moved = state.readings.ids.follow(now.clone());
    for ids in state.readings.screens.get_mut().values_mut() {
        moved |= ids.follow(now.clone());
    }
    if moved {
        state.readings.revision += 1;
    }
}

/// What the words of the module's screen or surface drawn at `at` name.
pub(crate) fn of_screen(state: &State, at: &TileKey) -> Ids {
    let mut screens = state.readings.screens.borrow_mut();
    if let Some(ids) = screens.get(at) {
        return ids.clone();
    }
    let ids = Ids::default();
    (ids.named.sources).replace(Sources::now(state));
    screens.insert(at.clone(), ids.clone());
    ids
}

pub(crate) fn keep_screens(state: &mut State, kept: &HashSet<TileKey>) {
    (state.readings.screens.get_mut()).retain(|at, _| kept.contains(at));
}

/// A mention that opens once the home has said what it names.
pub(crate) struct Opening {
    href: String,
    words: Option<[f32; 4]>,
    from: From,
}

#[derive(Default)]
pub(crate) struct Pointed {
    inside: bool,
    links: Vec<ShownLink>,
}

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Cards {
    All,
    Sessions,
}

impl Cards {
    fn shown_for(self, target: &Subject) -> bool {
        self == Cards::All || matches!(target, Subject::Session(_))
    }
}

pub(crate) fn pointed(reading: El, cards: Cards) -> El {
    reading
        .on_pointer_move_local(move |state: &mut State, p, tx: &mut Tx| {
            let at = (!p.pressing).then_some([p.window_x, p.window_y]);
            if state.window.ephemeral.words.inside {
                if !point(state, at, cards, tx) {
                    tx.live_only();
                }
                return;
            }
            state.window.ephemeral.words.inside = true;
            tx.shown_links(HREF, move |state: &mut State, links, tx| {
                state.window.ephemeral.words.links = links;
                point(state, at, cards, tx);
            });
        })
        .on_hover_change(move |state: &mut State, inside, tx: &mut Tx| {
            if !inside {
                state.window.ephemeral.words = Pointed::default();
                point(state, None, cards, tx);
            }
            tx.live_only();
        })
}

fn point(state: &mut State, at: Option<[f32; 2]>, cards: Cards, tx: &mut Tx) -> bool {
    let links = state.window.ephemeral.words.links.iter();
    let mark = at.and_then(|at| {
        links
            .filter_map(|link| mark_under(link, at))
            .find(|mark| cards.shown_for(&mark.target))
    });
    header_pop::point_at_words(state, mark, tx)
}

fn mark_under(link: &ShownLink, [x, y]: [f32; 2]) -> Option<Mark> {
    let holds = |[left, top, w, h]: &&[f32; 4]| {
        (*left..left + w).contains(&x) && (*top..top + h).contains(&y)
    };
    let line = *link.lines.iter().find(holds)?;
    Some(mark(subject(&link.id)?, line))
}

fn mark(target: Subject, line: [f32; 4]) -> Mark {
    Mark {
        target,
        at: line.map(f32::to_bits),
    }
}

/// Opens what a press on `href` names. A seed or a closed agent that no text has asked the home
/// about is asked about first, and opens with the answer.
pub(crate) fn open(state: &mut State, href: &str, mention: Mention, from: From, tx: &mut Tx) {
    open_from(state, href, mention, None, from, tx);
}

/// [`open`] for a reference to `target`, written as `href`, that the window draws at `words`.
pub(crate) fn open_at(
    state: &mut State,
    href: &str,
    target: Subject,
    words: [f32; 4],
    from: From,
    tx: &mut Tx,
) {
    let mention = Mention::Subject(target);
    open_from(state, href, mention, Some(words), from, tx);
}

fn open_from(
    state: &mut State,
    href: &str,
    mention: Mention,
    words: Option<[f32; 4]>,
    from: From,
    tx: &mut Tx,
) {
    state.readings.opening = None;
    state.readings.checking = None;
    if from.is_out_of_sight(state) {
        return;
    }
    let target = match mention {
        Mention::Subject(Subject::Seed(id)) if from.in_ask() => {
            return place::show(state, Thing::Seed(id), from, tx);
        }
        Mention::Subject(target) => target,
        Mention::Bot(id) => match session_of_bot(state, &id) {
            Some(session) if from.in_ask() => Subject::Session(session),
            Some(session) => {
                return crate::desktop::agent_card::select(
                    state,
                    &attn_protocol::SessionID::new(session),
                    tx,
                );
            }
            None => return cannot_find(state, href, tx),
        },
    };
    match state.terminals.references().route(&target) {
        Route::Missing => cannot_find(state, href, tx),
        Route::Awaited => {
            state.readings.opening = Some(Opening {
                href: href.to_owned(),
                words,
                from,
            });
            crate::terminal::ask_about_unresolved(state, tx);
        }
        Route::ClosedWorker { session, seed } => {
            open_worker_or_seed(state, href, (session, seed), words, from, tx);
        }
        Route::Direct => open_card(state, href, target, words, from, tx),
    }
}

/// Opens the seed of a closed worker whose conversation is deleted, and the worker's card when it is there or when the
/// home does not tell.
fn open_worker_or_seed(
    state: &mut State,
    href: &str,
    (session, seed): (String, String),
    words: Option<[f32; 4]>,
    from: From,
    tx: &mut Tx,
) {
    let request = state.next_request_id();
    let press = request.clone();
    state.readings.checking = Some(request.clone());
    let href = href.to_owned();
    let profile = state.facts.profiles.selected.clone();
    let asked = SessionShowMessage {
        request_id: Some(request.clone()),
        session_id: attn_protocol::SessionID::new(&session),
        ..SessionShowMessage::new()
    };
    let answered = move |state: &mut State, answer: Answered, tx: &mut Tx| {
        let is_latest = state.readings.checking.take_if(|at| *at == press).is_some();
        if !is_latest || state.facts.profiles.selected != profile {
            return;
        }
        let reopen = (answer.parse::<SessionShowResultMessage>()).and_then(|shown| shown.reopen);
        if reopen.is_some_and(|reopen| reopen.conversation_gone == Some(true)) {
            let seed = Subject::Seed(seed);
            return open_from(
                state,
                &references::href(&seed),
                Mention::Subject(seed),
                words,
                from,
                tx,
            );
        }
        open_card(state, &href, Subject::Session(session), words, from, tx);
    };
    state.ask_as(request, &asked, answered, tx);
}

fn open_card(
    state: &mut State,
    href: &str,
    target: Subject,
    words: Option<[f32; 4]>,
    from: From,
    tx: &mut Tx,
) {
    if from.is_out_of_sight(state) {
        return;
    }
    if let Some(words) = words {
        let mark = mark(target, words);
        return header_pop::open_mark(state, Place::words(state), mark, from, tx);
    }
    tx.shown_links(href, move |state: &mut State, links, tx| {
        let pressed = links.iter().find(|link| link.hovered);
        let pressed = pressed.or_else(|| links.iter().find(|link| link.focused));
        let line = pressed
            .or(links.first())
            .and_then(|link| link.lines.first());
        let mark = mark(target, line.copied().unwrap_or_default());
        header_pop::open_mark(state, Place::words(state), mark, from, tx);
    });
}

fn cannot_find(state: &mut State, href: &str, tx: &mut Tx) {
    let said = format!("attn cannot find {}", href.trim());
    state.window.notify(said, tx);
}

pub(crate) fn answered(state: &mut State, told: bool, tx: &mut Tx) {
    follow(state);
    let Some(Opening { href, words, from }) = state.readings.opening.take() else {
        return;
    };
    match mention(&href) {
        Some(mention) if told => open_from(state, &href, mention, words, from, tx),
        _ => cannot_find(state, &href, tx),
    }
}

pub(crate) fn session_of_bot(state: &State, id: &str) -> Option<String> {
    let bot = state.facts.bots.iter().find(|bot| bot.id == id)?;
    Some(bot.session_id.as_str().to_owned())
}

pub(crate) fn followed(state: &State) -> bool {
    let window = &state.window;
    window.ephemeral.words.inside || window.ephemeral.hints.on() || header_pop::hovers_words(state)
}

pub(crate) fn drawn(state: &mut State, links: Vec<ShownLink>) -> bool {
    let shown = |mark: &Mark| {
        let at = mark.at.map(f32::from_bits);
        let mut same = links
            .iter()
            .filter(|link| subject(&link.id).as_ref() == Some(&mark.target));
        same.any(|link| link.lines.contains(&at))
    };
    let let_go = header_pop::words_drawn(state, shown);
    if state.window.ephemeral.words.inside {
        state.window.ephemeral.words.links = links;
    }
    let_go
}
