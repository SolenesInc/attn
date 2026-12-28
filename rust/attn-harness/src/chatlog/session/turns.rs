use super::super::go_back::{
    GoBack, Leaving, NOT_IN_CHAT, NOT_KEPT, REPLACED_CHARS, Ready, STILL_GOING_BACK, SWITCHING,
    SessionMark, Turned, UNMARKED, WENT_BACK_ENTRY, withdrawn_words,
};
use super::super::{
    Add, Applied, Data, Input, InputState, Kind, Mark as JournalMark, MovedFiles, NEWEST, Notice,
    NoticeEvent, Point, Result, WentBack, applied_in_session, conflict, text_or_empty,
};
use super::{Aside, Kept, LIVE, Mark, Parked, Placed, SessionRef};
use crate::harness;

/// What comes between two messages of the user, or begins one.
const BEFORE_A_POINT: [Kind; 6] = [
    Kind::User,
    Kind::Attn,
    Kind::Assistant,
    Kind::Reasoning,
    Kind::Call,
    Kind::End,
];

/// The words of a user's message, as a person sees them.
fn words(data: &Data) -> &str {
    match data {
        Data::User(user) if user.shown.is_empty() => &user.text,
        Data::User(user) => &user.shown,
        _ => "",
    }
}

fn went_back(data: Data) -> WentBack {
    match data {
        Data::Notice(notice) => notice.went_back.unwrap_or_default(),
        _ => WentBack::default(),
    }
}

/// What the chat's agent opens next.
struct Next {
    parked: Parked,
    open_from: Option<SessionRef>,
    owed: Option<i64>,
}

impl Kept {
    /// What comes right before a live message of the user. A message inside a run has no mark, because the run would stay
    /// open. What the bot sent with no run open has none either, and stands between two runs, so it is passed over.
    pub(super) fn point(&self, seq: i64, placed: &Placed) -> Point {
        if placed.kind != Kind::User || placed.aside != LIVE {
            return Point::Unmarked;
        }
        let mut before = self.timeline.before(LIVE, seq);
        let before = before.find(|(_, row)| {
            BEFORE_A_POINT.contains(&row.kind)
                && !row.id.starts_with(super::super::entry::SENT_ALONE)
        });
        match before {
            None => Point::First,
            Some((_, row)) if row.kind == Kind::End => match self.marks.now.get(&*row.id) {
                Some(mark) if !mark.harness.is_empty() => Point::Marked(mark.harness.clone()),
                _ => Point::Unmarked,
            },
            Some(_) => Point::Unmarked,
        }
    }

    /// For the entry of a go-back, how the first of the user's messages that stand aside begins.
    pub(super) async fn replaced(&self, seq: i64, placed: &Placed) -> Result<String> {
        if placed.kind != Kind::Notice || !placed.id.starts_with(WENT_BACK_ENTRY) {
            return Ok(String::new());
        }
        let mut gone = self.timeline.after(seq, seq);
        let Some((_, gone)) = gone.find(|(_, row)| row.kind == Kind::User) else {
            return Ok(String::new());
        };
        let gone = self.data_of(gone).await?;
        Ok(words(&gone).chars().take(REPLACED_CHARS).collect())
    }

    /// The input that takes the chat back, until it has.
    pub(in super::super) async fn going_back(&self) -> Result<Option<Input>> {
        let going =
            |_: &str, at: &super::InputPlace| at.goes_back && at.state == InputState::STORED;
        let going = self.inputs_where(going).await?.into_iter().next();
        Ok(going.map(|row| row.input))
    }

    pub(super) fn is_going_back(&self) -> bool {
        let mut inputs = self.inputs.now.values();
        inputs.any(|at| at.goes_back && at.state == InputState::STORED)
    }

    pub(super) fn may_go_back(&self, to: &GoBack) -> Result<()> {
        let head = &self.small.head;
        if self.is_going_back() {
            return Err(STILL_GOING_BACK.into());
        }
        if head.leaving_for.is_some() {
            return Err(SWITCHING.into());
        }
        if to.swap {
            self.require_go_back(to.to)?;
            let held = self.held_before(to.to, &head.harness);
            return held.map(drop).ok_or_else(|| NOT_KEPT.into());
        }
        match self.point_at(to.to)? {
            Point::First => Ok(()),
            Point::Marked(harness) if harness == head.harness => Ok(()),
            _ => Err(UNMARKED.into()),
        }
    }

    fn live(&self, seq: i64) -> Option<&Placed> {
        let row = self.timeline.rows.get(&seq);
        row.filter(|row| row.aside == LIVE)
    }

    fn point_at(&self, seq: i64) -> Result<Point> {
        let message = self.live(seq).filter(|row| row.kind == Kind::User);
        let message = message.ok_or(NOT_IN_CHAT)?;
        Ok(self.point(seq, message))
    }

    fn require_go_back(&self, seq: i64) -> Result<&Placed> {
        let went = self.live(seq);
        let went = went.filter(|row| row.id.starts_with(WENT_BACK_ENTRY));
        went.ok_or_else(|| NOT_KEPT.into())
    }

    /// The session that ran the chat when those turns left, if this harness did and still has them.
    fn held_before(&self, go_back: i64, harness: &str) -> Option<&Aside> {
        let mut asides = self.small.asides.iter();
        asides.find(|aside| aside.held_chat && aside.go_back == go_back && aside.harness == harness)
    }

    fn mark_id_before(&self, point: i64) -> Option<String> {
        let mut rows = self.timeline.before(LIVE, point);
        let marked = rows.find(|(_, row)| self.marks.now.contains_key(&*row.id));
        marked.map(|(_, row)| row.id.to_string())
    }

    fn newest_mark_before(&self, point: i64) -> Result<&Mark> {
        let id = self.mark_id_before(point);
        let mark = id.and_then(|id| self.marks.now.get(&id));
        mark.ok_or_else(|| UNMARKED.into())
    }

    fn user_messages_after(&self, seq: i64) -> i64 {
        let rows = self.timeline.after(LIVE, seq);
        rows.filter(|(_, row)| row.kind == Kind::User).count() as i64
    }

    pub(in super::super) fn has_go_back(&self, seq: i64) -> bool {
        let row = self.timeline.rows.get(&seq);
        row.is_some_and(|row| row.id.starts_with(WENT_BACK_ENTRY))
    }

    pub(in super::super) async fn leaving(&self, point: i64) -> Result<Leaving> {
        self.may_go_back(&GoBack {
            to: point,
            ..GoBack::default()
        })?;
        let first = self.data_of(&self.timeline.rows[&point]).await?;
        Ok(Leaving {
            messages: self.user_messages_after(point - 1),
            first: words(&first).into(),
        })
    }

    pub(in super::super) async fn point_input(&self, point: i64) -> Result<String> {
        if let Point::Unmarked = self.point_at(point)? {
            return Err(UNMARKED.into());
        }
        match self.data_of(&self.timeline.rows[&point]).await? {
            Data::User(user) => Ok(user.input),
            _ => Ok(String::new()),
        }
    }

    /// The go-backs after which no agent has said anything yet, oldest first.
    pub(in super::super) async fn untold(&self) -> Result<Vec<WentBack>> {
        let said = [Kind::Assistant, Kind::Reasoning, Kind::Call];
        let rows = self.timeline.before(LIVE, NEWEST);
        let since = rows.take_while(|(_, row)| !said.contains(&row.kind));
        let mut untold = Vec::new();
        for (_, row) in since.filter(|(_, row)| row.id.starts_with(WENT_BACK_ENTRY)) {
            untold.push(went_back(self.data_of(row).await?));
        }
        untold.reverse();
        Ok(untold)
    }

    pub(in super::super) async fn moved_files(&self, go_back: i64) -> Result<Option<MovedFiles>> {
        let went = self.data_of(self.require_go_back(go_back)?).await?;
        Ok(went_back(went).files)
    }

    pub(in super::super) fn mark_before(&self, point: i64) -> Result<Option<SessionMark>> {
        match self.point_at(point)? {
            Point::First => Ok(None),
            Point::Unmarked => Err(UNMARKED.into()),
            Point::Marked(_) => {
                let mark = self.newest_mark_before(point)?;
                Ok(Some(SessionMark {
                    place: mark.place.clone(),
                    applied: text_or_empty(&mark.applied)?,
                }))
            }
        }
    }

    pub(in super::super) fn kept_turns(
        &self,
        go_back: i64,
        harness: &str,
    ) -> Result<Option<SessionRef>> {
        let held = self.held_before(go_back, harness).ok_or(NOT_KEPT)?;
        Ok(held.open_from.clone())
    }

    /// Does what the input's go-back asks, once, and gives nothing when it was done before.
    pub(in super::super) async fn turn(
        &mut self,
        input: &str,
        harness: &str,
        ready: Ready,
        at: i64,
    ) -> Result<(Option<Turned>, bool)> {
        let going = self.going_back().await?.filter(|going| going.id == input);
        let Some(input) = going else {
            return Ok((None, false));
        };
        let Some(asked) = input.go_back.clone() else {
            return Ok((None, false));
        };
        if self.small.head.harness != harness {
            return Err(conflict(format!("{harness} does not hold the chat")));
        }
        let go_back = match asked.swap {
            true => {
                self.require_go_back(asked.to)?;
                asked.to
            }
            false => {
                self.point_at(asked.to)?;
                self.make_room_before(asked.to)
            }
        };
        let left = self.small.head.journal.clone();
        let withdrawn = self.withdraw_before(&input).await?;
        let turns = self.user_messages_after(go_back);
        let (note, note_aside) = match asked.swap {
            true => {
                let shown = went_back(self.data_of(&self.timeline.rows[&go_back]).await?);
                (shown.note_aside, shown.note)
            }
            false => (asked.note.clone(), String::new()),
        };
        // A chat that has had no session yet has lost nothing, so its side can always return.
        let head = &self.small.head;
        let keeps =
            asked.kept.is_some() || (head.agent_session.is_empty() && head.open_from.is_none());
        let kept_by = match keeps {
            true => head.harness.clone(),
            false => harness::ID::default(),
        };
        let next = match asked.swap {
            true => None,
            false => Some(self.next_after(go_back, ready.open.clone())?),
        };
        if !asked.swap && !keeps {
            // A session that was cut at a mark for good does not know the mark any more.
            if let Some(spent) = self.mark_id_before(go_back) {
                self.marks.set(&spent, None);
            }
        }
        let returns = self.exchange_sessions(go_back, &asked, keeps);
        self.exchange_entries(go_back);
        let shown = Data::Notice(Notice {
            event: NoticeEvent::WENT_BACK,
            author: Some(input.author.clone()),
            request_id: asked.request_id.clone(),
            withdrawn: withdrawn
                .iter()
                .filter(|input| input.compact.is_empty())
                .map(withdrawn_words)
                .collect(),
            went_back: Some(WentBack {
                turns,
                note,
                note_aside,
                kept_by,
                files: ready.files,
                told_files: ready.told_files,
            }),
            at,
            ..Notice::default()
        });
        match asked.swap {
            true => {
                let id = self.timeline.rows[&go_back].id.to_string();
                self.set(id, shown);
            }
            false => self.add_at(
                go_back,
                Add {
                    id: [WENT_BACK_ENTRY, &input.id].concat(),
                    data: shown,
                },
            )?,
        }
        let next = match (next, returns) {
            (Some(next), _) => next,
            (None, Some(held)) => self.next_of(held, ready.open),
            (None, None) => return Err(NOT_KEPT.into()),
        };
        self.open(next);
        self.finish(&input.id, asked.swap).await?;
        Ok((Some(Turned { left, withdrawn }), true))
    }

    /// Makes room for an entry right before the point and gives its number. The point and all after it get new numbers in the
    /// same order, so that an old number never names another entry.
    fn make_room_before(&mut self, point: i64) -> i64 {
        let room = self.timeline.last_seq() + 1;
        let by = room + 1 - point;
        let moved = |at: i64| if at >= point { at + by } else { at };
        let rows = self.timeline.rows.iter();
        let rows = rows.filter(|(seq, row)| **seq >= point || row.aside >= point);
        let rows: Vec<_> = rows.map(|(seq, row)| (*seq, row.clone())).collect();
        for (seq, row) in rows {
            let aside = moved(row.aside);
            self.timeline.put(moved(seq), Placed { aside, ..row });
        }
        for parked in self.small.parked.values_mut() {
            parked.seen = moved(parked.seen);
        }
        for aside in &mut self.small.asides {
            aside.go_back = moved(aside.go_back);
            aside.parked.seen = moved(aside.parked.seen);
        }
        let head = &mut self.small.head;
        head.owed = head.owed.map(moved);
        room
    }

    /// Takes back what the person has waiting from before the go-back. What attn has waiting stays.
    async fn withdraw_before(&mut self, going: &Input) -> Result<Vec<Input>> {
        let until = self.inputs.now[&going.id].seq;
        let waits = self.inputs_where(|_, at| {
            at.state == InputState::STORED && !at.goes_back && at.seq < until
        });
        let mut withdrawn = Vec::new();
        for mut row in waits.await? {
            if row.input.from.is_some() || row.input.ring.is_some() {
                continue;
            }
            withdrawn.push(row.input.clone());
            row.input.state = InputState::WITHDRAWN;
            self.set_input(row);
        }
        Ok(withdrawn)
    }

    fn next_after(&self, go_back: i64, open: Option<SessionRef>) -> Result<Next> {
        let head = &self.small.head;
        let applied = match open {
            Some(_) => self.newest_mark_before(go_back)?.applied.clone(),
            None => Applied {
                harness: head.harness.clone(),
                ..Applied::default()
            },
        };
        Ok(Next {
            parked: Parked {
                config: head.agent_config.clone(),
                applied,
                ..Parked::default()
            },
            open_from: open,
            owed: None,
        })
    }

    /// What comes back to the harness that held the chat goes on where it was. It is told only what the chat has said since.
    fn next_of(&self, held: Aside, open: Option<SessionRef>) -> Next {
        let told = [Kind::User, Kind::Attn, Kind::Assistant, Kind::Call];
        let seen = held.parked.seen;
        let mut since = self.timeline.after(LIVE, seen);
        let missed = since.any(|(_, row)| told.contains(&row.kind));
        let mut next = Next {
            parked: held.parked,
            open_from: held.open_from,
            owed: missed.then_some(seen),
        };
        if open.is_some() {
            next.parked.session.clear();
            next.open_from = open;
        }
        next
    }

    /// Sets aside every session that has seen what leaves, and takes back those of the side that returns, each for the one
    /// its harness has now. Gives the one that held the chat then.
    fn exchange_sessions(&mut self, go_back: i64, asked: &GoBack, keeps: bool) -> Option<Aside> {
        let last = self.timeline.last_seq();
        let small = &mut self.small;
        let asides = std::mem::take(&mut small.asides);
        let (returning, stay): (Vec<_>, Vec<_>) = asides
            .into_iter()
            .partition(|aside| aside.go_back == go_back);
        small.asides = stay;
        let parked = std::mem::take(&mut small.parked);
        for (harness, parked) in parked {
            let returns = returning.iter().any(|aside| aside.harness == harness);
            if parked.seen <= go_back && !returns {
                small.parked.insert(harness, parked);
                continue;
            }
            small.asides.push(Aside {
                go_back,
                harness,
                parked,
                ..Aside::default()
            });
        }
        if keeps {
            let head = &small.head;
            let elsewhere = asked.kept.clone().filter(|kept| !kept.at.is_empty());
            small.asides.push(Aside {
                go_back,
                harness: head.harness.clone(),
                parked: Parked {
                    session: head.agent_session.clone(),
                    config: head.agent_config.clone(),
                    seen: head.owed.unwrap_or(last),
                    applied: applied_in_session(head),
                },
                open_from: elsewhere.or_else(|| head.open_from.clone()),
                held_chat: true,
            });
        }
        let mut held = None;
        for aside in returning {
            match aside.held_chat {
                true => held = Some(aside),
                false => {
                    small.parked.insert(aside.harness, aside.parked);
                }
            }
        }
        held
    }

    fn exchange_entries(&mut self, go_back: i64) {
        let rows = self.timeline.rows.iter();
        let rows = rows
            .filter(|(seq, row)| row.aside == go_back || (row.aside == LIVE && **seq > go_back));
        let rows: Vec<_> = rows.map(|(seq, row)| (*seq, row.clone())).collect();
        for (seq, row) in rows {
            let aside = match row.aside {
                LIVE => go_back,
                _ => LIVE,
            };
            self.timeline.put(seq, Placed { aside, ..row });
        }
    }

    fn open(&mut self, next: Next) {
        let small = &mut self.small;
        small.outbox.clear();
        small.waits.clear();
        small.holds.clear();
        small.state.clear();
        let head = &mut small.head;
        head.position += 1;
        head.turned_at = head.position;
        head.agent_session = next.parked.session;
        head.open_from = next.open_from;
        head.agent_config = next.parked.config;
        head.applied = next.parked.applied;
        head.owed = next.owed;
        head.journal = JournalMark::default();
        head.journal_ended.clear();
        head.background.clear();
    }

    /// The words that replace the point go to the agent before all else that waits. A swap has none.
    async fn finish(&mut self, input: &str, is_swap: bool) -> Result<()> {
        let mut row = self.input(input).await?;
        match is_swap {
            true => row.input.state = InputState::SENT,
            false => {
                let first = self.inputs.now.values().map(|input| input.seq).min();
                row.seq = first.unwrap_or_default() - 1;
                row.input.go_back = None;
            }
        }
        self.set_input(row);
        Ok(())
    }
}
