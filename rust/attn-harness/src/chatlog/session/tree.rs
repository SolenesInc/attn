//! The branches of a chat. Each is a conversation of the session, and one of them is live. A place is a message of the user that
//! began a run, with all that follows it up to the next such message, and it is known by the row of the message.

use std::collections::{BTreeMap, HashMap};
use std::rc::Rc;

use attnx_kernel::{ConversationId, ROOT_CONVERSATION, SessionError, Tx};
use serde::{Deserialize, Serialize};

use super::super::go_back::{
    AT_PLACE, BranchStart, CannotGoOn, GoBack, Leaving, NOT_IN_CHAT, STILL_GOING_BACK, SWITCHING,
    SessionRef, Side, TreePlace, WAITING, WORKING, Way,
};
use super::super::{
    Applied, Data, Input, InputState, Kind, Mark as JournalMark, NEWEST, RequestStatus, Result,
    TreeAt, applied_in_session, conflict,
};
use super::{Kept, Mark, Parked, Placed, Timeline};
use crate::harness;

/// What comes between two messages of the user, or begins one.
const TURNS: [Kind; 6] = [
    Kind::User,
    Kind::Attn,
    Kind::Assistant,
    Kind::Reasoning,
    Kind::Call,
    Kind::End,
];

/// How much of a message the tree tells: more than one line of the desktop's column of 700 points.
const SAID_CHARS: usize = 200;

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Tree {
    pub live: ConversationId,
    pub branches: BTreeMap<ConversationId, Branch>,
    /// The place that the chat last went to. Until it moves on from there, the checkout can hold the files of the branch before.
    pub went_to: Option<i64>,
}

impl Default for Tree {
    fn default() -> Self {
        Tree {
            live: ROOT_CONVERSATION,
            branches: BTreeMap::from([(ROOT_CONVERSATION, Branch::default())]),
            went_to: None,
        }
    }
}

#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Branch {
    /// None for one that begins with a first message.
    pub fork: Option<Fork>,
    /// None for the live one.
    pub left: Option<Left>,
}

#[derive(Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Fork {
    /// None at the start of the chat.
    pub from: Option<ConversationId>,
    pub place: i64,
    /// The last row that it shows of the branch that it was forked from.
    pub row: i64,
}

/// What a branch needs to go on. While it is live the head has that.
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Left {
    pub harness: harness::ID,
    pub session: String,
    config: String,
    applied: Applied,
    owed: Option<i64>,
    pub open_from: Option<SessionRef>,
    /// Where the harness put its turns while another branch goes on in their session.
    pub copy: Option<SessionRef>,
    /// The harness has its turns no more.
    pub is_gone: bool,
    others: BTreeMap<harness::ID, Parked>,
}

impl Left {
    fn runs_in(&self) -> &str {
        match &self.open_from {
            Some(from) if self.session.is_empty() => &from.session,
            _ => &self.session,
        }
    }

    fn holds(&self, session: &str) -> bool {
        !self.is_gone && self.copy.is_none() && self.runs_in() == session
    }

    fn keep(&mut self, kept: Option<SessionRef>) {
        self.is_gone = kept.is_none();
        self.copy = kept.filter(|kept| !kept.at.is_empty());
    }
}

impl Tree {
    /// Adds the live branch, which has no name yet.
    pub async fn grow(
        &mut self,
        tx: &mut Tx<'_>,
        timeline: &Timeline,
        fork: Fork,
    ) -> Result<(), SessionError> {
        let last = timeline.rows.get(&fork.row);
        let at = last.and_then(|last| last.shown_from);
        self.live = match fork.from.zip(at) {
            Some((from, at)) => tx.fork_conversation(from, at, None).await?,
            None if fork.from.is_none() => tx.create_conversation(None).await?,
            None => {
                let row = fork.row;
                return Err(SessionError::Rejected(format!("row {row} is no entry yet")));
            }
        };
        let grown = Branch {
            fork: Some(fork).filter(|fork| fork.from.is_some()),
            left: None,
        };
        self.branches.insert(self.live, grown);
        Ok(())
    }

    fn lefts(&self) -> impl Iterator<Item = (ConversationId, &Left)> {
        let branches = self.branches.iter();
        branches.filter_map(|(id, branch)| Some((*id, branch.left.as_ref()?)))
    }

    pub fn agent_sessions(&self) -> impl Iterator<Item = &String> {
        self.lefts().flat_map(|(_, left)| {
            let others = left.others.values().map(|parked| &parked.session);
            others.chain([&left.session])
        })
    }

    /// A harness that has the chat no more would find other turns in the session than those that it had.
    fn forget_parked(&mut self, session: &str) {
        for left in self
            .branches
            .values_mut()
            .flat_map(|branch| &mut branch.left)
        {
            left.others.retain(|_, parked| parked.session != session);
        }
    }

    /// The branch up to that row, for one of its own.
    fn line(&self, branch: ConversationId, until: i64) -> Line {
        let mut parts = vec![(branch, until)];
        let mut fork = self.branches.get(&branch).and_then(|branch| branch.fork);
        while let Some(Fork {
            from: Some(from),
            row,
            ..
        }) = fork
        {
            parts.push((from, row));
            fork = self.branches.get(&from).and_then(|branch| branch.fork);
        }
        Line(parts)
    }

    fn left_mut(&mut self, branch: ConversationId) -> Option<&mut Left> {
        self.branches.get_mut(&branch)?.left.as_mut()
    }
}

/// The rows that a branch shows: its own, and those of the ones that it was forked from up to there.
pub(super) struct Line(Vec<(ConversationId, i64)>);

impl Line {
    pub fn shows(&self, seq: i64, row: &Placed) -> bool {
        let mut parts = self.0.iter();
        parts.any(|(branch, until)| row.conversation == *branch && seq <= *until)
    }
}

/// What the tree tells of a message.
pub(super) struct Said {
    words: String,
    pictures: i64,
    at: i64,
}

impl Said {
    pub fn of(data: &Data) -> Option<Rc<Said>> {
        let Data::User(user) = data else {
            return None;
        };
        if data.is_taken_back() {
            return None;
        }
        Some(Rc::new(Said {
            words: words(data).chars().take(SAID_CHARS).collect(),
            pictures: user.pictures.len() as i64,
            at: user.at,
        }))
    }
}

/// The words of a user's message, as a person sees them.
fn words(data: &Data) -> &str {
    match data {
        Data::User(user) if user.shown.is_empty() => &user.text,
        Data::User(user) => &user.shown,
        _ => "",
    }
}

/// What a place holds on the branch that it was sent on.
#[derive(Default)]
struct Extent {
    last: i64,
    /// Its last row that is of a turn.
    turn: i64,
    lines: (i64, i64),
}

impl Extent {
    fn hold(&mut self, seq: i64, row: &Placed) {
        self.last = seq;
        if TURNS.contains(&row.kind) {
            self.turn = seq;
        }
        self.lines.0 += row.lines.0;
        self.lines.1 += row.lines.1;
    }
}

impl Timeline {
    pub fn begin_place(&mut self, place: i64, after: i64) {
        self.after.insert(place, after);
        self.next.entry(after).or_default().push(place);
    }

    pub fn forget_place(&mut self, place: i64) {
        let Some(after) = self.after.remove(&place) else {
            return;
        };
        if let Some(next) = self.next.get_mut(&after) {
            next.retain(|next| *next != place);
            if next.is_empty() {
                self.next.remove(&after);
            }
        }
    }

    /// Makes the message no place, until the change is undone.
    pub fn leave_place(&mut self, place: i64) {
        if let Some(after) = self.after.get(&place).copied() {
            self.forget_place(place);
            self.gone.push((place, after));
        }
    }

    /// Finds the places among rows that were read from the session.
    pub fn find_places(&mut self, tree: &Tree) {
        let forked = |branch: &Branch| branch.fork.map_or(0, |fork| fork.place);
        let branches = tree.branches.iter();
        let mut at: HashMap<_, _> = branches
            .map(|(id, branch)| (*id, (forked(branch), false)))
            .collect();
        let mut found = Vec::new();
        for (seq, row) in &self.rows {
            let (place, runs) = at.entry(row.conversation).or_default();
            if row.kind == Kind::User && !row.went_back() && !*runs {
                found.push((*seq, *place));
                *place = *seq;
            }
            match row.kind {
                Kind::End => *runs = false,
                kind => *runs |= super::super::RUN_KINDS.contains(&kind),
            }
        }
        for (place, after) in found {
            self.begin_place(place, after);
        }
    }

    fn last_place(&self, line: &Line) -> i64 {
        let mut places = self.after.keys().rev();
        let last = places.find(|place| line.shows(**place, &self.rows[*place]));
        last.copied().unwrap_or_default()
    }

    fn extent(&self, place: i64) -> Extent {
        let of = self.rows[&place].conversation;
        let mut extent = Extent::default();
        for (seq, row) in self.rows.range(place..) {
            if row.conversation != of {
                continue;
            }
            if *seq != place && self.after.contains_key(seq) {
                break;
            }
            extent.hold(*seq, row);
        }
        extent
    }

    fn extents(&self) -> BTreeMap<i64, Extent> {
        let mut extents = BTreeMap::<i64, Extent>::new();
        let mut at = HashMap::new();
        for (seq, row) in &self.rows {
            if self.after.contains_key(seq) {
                at.insert(row.conversation, *seq);
            }
            if let Some(place) = at.get(&row.conversation) {
                extents.entry(*place).or_default().hold(*seq, row);
            }
        }
        extents
    }

    /// The messages that follow the same place as that one, with it. None for a message that stands alone.
    pub fn versions(&self, place: i64) -> Vec<i64> {
        let after = self.after.get(&place);
        let versions = after.and_then(|after| self.next.get(after));
        let versions = versions.filter(|versions| versions.len() > 1);
        versions.cloned().unwrap_or_default()
    }
}

/// Where a message goes on from.
enum From {
    Live,
    Start,
    /// The end of a branch that was left.
    End(ConversationId),
    /// The middle of a branch.
    After {
        of: ConversationId,
        extent: Extent,
        mark: Box<Mark>,
        /// The branch whose copy has the turns up to there, when the session itself has them not.
        copy_of: Option<ConversationId>,
    },
}

/// What the chat's agent opens next.
#[derive(Default)]
struct Next {
    session: String,
    open_from: Option<SessionRef>,
    config: String,
    applied: Applied,
    owed: Option<i64>,
}

impl Kept {
    pub(super) fn live(&self) -> Line {
        let tree = &self.small.tree;
        tree.line(tree.live, NEWEST)
    }

    pub(super) fn line(&self, side: Side) -> Line {
        let Side::Aside(place) = side else {
            return self.live();
        };
        let Some(row) = self.timeline.rows.get(&place) else {
            let first = self.timeline.after.keys().next();
            let before = first.map_or(NEWEST, |first| first - 1);
            return self.small.tree.line(ROOT_CONVERSATION, before);
        };
        let until = self.timeline.extent(place).last;
        self.small.tree.line(row.conversation, until)
    }

    pub(super) fn live_place(&self) -> i64 {
        self.timeline.last_place(&self.live())
    }

    /// The latest place, when what the checkout holds now is of that place.
    pub(in super::super) fn place_of_files(&self) -> Option<i64> {
        Some(self.live_place()).filter(|place| self.small.tree.went_to != Some(*place))
    }

    pub(in super::super) fn tree_at(&self) -> TreeAt {
        let next = &self.timeline.next;
        let followed = next.keys().filter(|place| **place != 0).count();
        let place = self.live_place();
        let live_is_no_end = next.contains_key(&place);
        TreeAt {
            place,
            branches: (self.timeline.after.len() - followed) as i64 + i64::from(live_is_no_end),
        }
    }

    /// The side to read that place on. None when the chat has no such place.
    pub(in super::super) fn side_of(&self, place: i64) -> Option<Side> {
        if place == self.live_place() {
            return Some(Side::Live);
        }
        let is_there = place == 0 || self.timeline.after.contains_key(&place);
        is_there.then_some(Side::Aside(place))
    }

    fn harness(&self) -> &harness::ID {
        let head = &self.small.head;
        match head.harness.is_empty() {
            true => &head.desired.harness,
            false => &head.harness,
        }
    }

    pub(super) fn runs_in(&self) -> &str {
        let head = &self.small.head;
        match &head.open_from {
            Some(from) if head.agent_session.is_empty() => &from.session,
            _ => &head.agent_session,
        }
    }

    /// The branch that goes on in the session itself.
    fn owner(&self, session: &str) -> Option<ConversationId> {
        if self.runs_in() == session {
            return Some(self.small.tree.live);
        }
        let mut lefts = self.small.tree.lefts();
        let owner = lefts.find(|(_, left)| left.holds(session));
        owner.map(|(branch, _)| branch)
    }

    fn reaches(&self, branch: ConversationId, place: i64) -> bool {
        let line = self.small.tree.line(branch, NEWEST);
        line.shows(place, &self.timeline.rows[&place])
    }

    fn go_on_from(&self, place: i64) -> Result<From> {
        if place == self.live_place() {
            return Ok(From::Live);
        }
        if place == 0 {
            return Ok(From::Start);
        }
        if !self.timeline.after.contains_key(&place) {
            return Err(NOT_IN_CHAT.into());
        }
        self.go_on_after(place, || self.timeline.extent(place))
            .map_err(Into::into)
    }

    fn go_on_after(&self, place: i64, extent: impl FnOnce() -> Extent) -> Result<From, CannotGoOn> {
        let of = self.timeline.rows[&place].conversation;
        let ran = |by: &harness::ID| match by == self.harness() || by.is_empty() {
            true => Ok(()),
            false => Err(CannotGoOn::Ran(by.clone())),
        };
        let tree = &self.small.tree;
        if !self.timeline.next.contains_key(&place) {
            let left = tree.branches[&of].left.as_ref();
            let left = left.ok_or(CannotGoOn::Unmarked)?;
            ran(&left.harness)?;
            return match left.is_gone {
                true => Err(CannotGoOn::Gone(left.harness.clone())),
                false => Ok(From::End(of)),
            };
        }
        let extent = extent();
        let turn = &self.timeline.rows[&extent.turn];
        let mark = self.marks.now.get(&*turn.id);
        let mark = mark.filter(|_| turn.kind == Kind::End);
        let mark = mark.ok_or_else(|| {
            let left = tree.branches[&of].left.as_ref();
            let is_live = self.reaches(tree.live, place);
            match left.filter(|left| left.is_gone && !is_live) {
                Some(left) => CannotGoOn::Gone(left.harness.clone()),
                None => CannotGoOn::Unmarked,
            }
        })?;
        ran(&mark.harness)?;
        let session = &mark.place.session;
        let owner = self.owner(session);
        let is_in_session = owner.is_some_and(|owner| self.reaches(owner, place));
        let mut copies = tree.lefts().filter(|(branch, left)| {
            let copy = left.copy.as_ref();
            copy.is_some_and(|copy| copy.session == *session) && self.reaches(*branch, place)
        });
        let copy_of = match is_in_session {
            true => None,
            false => copies.next().map(|(branch, _)| branch),
        };
        Ok(From::After {
            of,
            extent,
            mark: Box::new(mark.clone()),
            copy_of,
        })
    }

    fn way_from(&self, from: &From) -> Way {
        let copy_of = |branch: &ConversationId| {
            let left = self.small.tree.branches[branch].left.as_ref();
            left.and_then(|left| left.copy.clone())
        };
        let mut way = match from {
            From::Live | From::Start => Way::default(),
            From::End(branch) => Way {
                restores: copy_of(branch),
                ..Way::default()
            },
            From::After {
                mark, copy_of: of, ..
            } => Way {
                restores: of.as_ref().and_then(copy_of),
                cuts: Some(mark.place.clone()),
                ..Way::default()
            },
        };
        let changes = way.restores.as_ref().or(way.cuts.as_ref());
        way.keeps = changes.map(|changes| changes.session.clone());
        way
    }

    /// What the harness has to do before the chat goes on from there.
    pub(in super::super) fn way(&self, place: i64) -> Result<Way> {
        Ok(self.way_from(&self.go_on_from(place)?))
    }

    /// Every place, the oldest first.
    pub(in super::super) fn tree(&self) -> Vec<TreePlace> {
        let live = self.live_place();
        let mut extents = self.timeline.extents();
        let places = self.timeline.after.iter();
        let places = places.map(|(place, after)| {
            let extent = extents.remove(place).unwrap_or_default();
            let lines = extent.lines;
            let said = self.timeline.rows[place].said.as_deref();
            TreePlace {
                entry: *place,
                after: *after,
                said: said.map(|said| said.words.clone()).unwrap_or_default(),
                pictures: said.map_or(0, |said| said.pictures),
                at: said.map_or(0, |said| said.at),
                added: lines.0,
                removed: lines.1,
                why_not: match *place == live {
                    true => None,
                    false => self.go_on_after(*place, || extent).err(),
                },
            }
        });
        places.collect()
    }

    /// The input that takes the chat to another place, until it has.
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

    pub(in super::super) fn may_go_back(&self, to: &GoBack) -> Result<()> {
        if self.is_going_back() {
            return Err(STILL_GOING_BACK.into());
        }
        if self.small.head.leaving_for.is_some() {
            return Err(SWITCHING.into());
        }
        if self.timeline.run_start(&self.live(), NEWEST).is_some() {
            return Err(WORKING.into());
        }
        let mut inputs = self.inputs.now.values();
        if inputs.any(|at| at.state == InputState::STORED) {
            return Err(WAITING.into());
        }
        match self.go_on_from(to.to)? {
            From::Live => Err(AT_PLACE.into()),
            _ => Ok(()),
        }
    }

    /// The live messages that the branch to that place does not have.
    pub(in super::super) async fn leaving(&self, place: i64) -> Result<Leaving> {
        self.may_go_back(&GoBack {
            to: place,
            ..GoBack::default()
        })?;
        let (live, stays) = (self.live(), self.line(Side::Aside(place)));
        let gone = self.timeline.after(&live, 0);
        let gone = gone.filter(|(seq, row)| {
            row.kind == Kind::User && !row.went_back() && !stays.shows(*seq, row)
        });
        let gone: Vec<_> = gone.collect();
        let first = match gone.first() {
            Some((_, row)) => words(&self.data_of(row).await?).into(),
            None => return Err(AT_PLACE.into()),
        };
        Ok(Leaving {
            messages: gone.len() as i64,
            first,
        })
    }

    /// How the branches began after whose first message no agent has said anything yet, the oldest first.
    pub(in super::super) async fn untold(&self) -> Result<Vec<BranchStart>> {
        let said = [Kind::Assistant, Kind::Reasoning, Kind::Call];
        let live = self.live();
        let rows = self.timeline.before(&live, NEWEST);
        let since = rows.take_while(|(_, row)| !said.contains(&row.kind));
        let mut untold = Vec::new();
        for (_, row) in since.filter(|(_, row)| row.kind == Kind::User) {
            if let Data::User(user) = self.data_of(row).await? {
                untold.extend(user.branch);
            }
        }
        untold.reverse();
        Ok(untold)
    }

    /// Notes that the harness has the turns of the branch in its session again, and kept them there.
    pub(super) fn keep_restored(&mut self, place: i64, kept: Option<SessionRef>) -> Result<()> {
        let branch = match self.go_on_from(place)? {
            From::End(branch) => Some(branch),
            From::After { copy_of, .. } => copy_of,
            From::Live | From::Start => None,
        };
        if let Some(branch) = branch
            && let Some(left) = Rc::make_mut(&mut self.small.tree).left_mut(branch)
        {
            left.keep(kept);
        }
        Ok(())
    }

    /// Lets no branch go on in the session. The live one opens a new session, which is told all of the chat.
    pub(super) fn lose(&mut self, session: &str) -> bool {
        let Some(owner) = self.owner(session) else {
            return false;
        };
        self.forget_marks(session);
        self.tree_mut().forget_parked(session);
        if let Some(left) = self.tree_mut().left_mut(owner) {
            left.keep(None);
            return true;
        }
        let head = &mut self.small.head;
        head.agent_session.clear();
        head.open_from = None;
        head.owed = Some(0);
        head.applied = Applied {
            harness: head.harness.clone(),
            ..Applied::default()
        };
        true
    }

    /// Makes the place that the input goes on from the live one, once. False when it was done before.
    pub(in super::super) async fn turn(&mut self, input: &str, harness: &str) -> Result<bool> {
        let going = self.going_back().await?.filter(|going| going.id == input);
        let Some(asked) = going.and_then(|going| going.go_back) else {
            return Ok(false);
        };
        let ready = asked.ready.clone().unwrap_or_default();
        if self.small.head.harness != harness {
            return Err(conflict(format!("{harness} does not hold the chat")));
        }
        let from = self.go_on_from(asked.to)?;
        let way = self.way_from(&from);
        let owner = way.keeps.as_ref().and_then(|session| self.owner(session));
        let was = self.leave();
        let left = owner.and_then(|owner| self.tree_mut().left_mut(owner));
        let has_owner = left.map(|left| left.keep(asked.kept.clone())).is_some();
        let is_whole = asked.kept.as_ref().is_some_and(|kept| kept.at.is_empty());
        if let Some(session) = way.keeps.as_ref().filter(|_| !is_whole) {
            self.tree_mut().forget_parked(session);
        }
        let next = match from {
            From::Live => return Err(AT_PLACE.into()),
            From::Start => {
                self.new_branch = Some(Fork::default());
                Next {
                    config: self.small.head.agent_config.clone(),
                    applied: Applied {
                        harness: harness.into(),
                        ..Applied::default()
                    },
                    ..Next::default()
                }
            }
            From::End(branch) => {
                let tree = self.tree_mut();
                tree.live = branch;
                let left = tree.branches.get_mut(&branch);
                let left = left.and_then(|branch| branch.left.take());
                let left = left.unwrap_or_default();
                self.small.parked = left.others;
                Next {
                    session: match ready.open {
                        Some(_) => String::new(),
                        None => left.session,
                    },
                    open_from: ready.open.or(left.open_from),
                    config: left.config,
                    applied: left.applied,
                    owed: left.owed,
                }
            }
            From::After {
                of, extent, mark, ..
            } => {
                if (asked.kept.is_none() || !(is_whole || has_owner))
                    && let Some(session) = &way.keeps
                {
                    self.forget_marks_past(session, of, extent.turn);
                }
                let has = match self.reaches(was, asked.to) {
                    true => was,
                    false => of,
                };
                self.take_parked(has, extent.last);
                self.new_branch = Some(Fork {
                    from: Some(of),
                    place: asked.to,
                    row: extent.last,
                });
                Next {
                    open_from: ready.open,
                    config: self.small.head.agent_config.clone(),
                    applied: mark.applied,
                    ..Next::default()
                }
            }
        };
        self.tree_mut().went_to = Some(asked.to);
        self.open(next);
        let start = BranchStart {
            after: asked.to,
            note: asked.note,
            files: ready.files,
            told_files: ready.told_files,
        };
        self.finish(input, start).await?;
        self.settle_request_id(&asked.request_id, RequestStatus::Done, None);
        Ok(true)
    }

    fn tree_mut(&mut self) -> &mut Tree {
        Rc::make_mut(&mut self.small.tree)
    }

    /// Keeps with the live branch what it needs to go on, and gives the branch. Every row of it gets its last form.
    fn leave(&mut self) -> ConversationId {
        self.leaves = true;
        let others = std::mem::take(&mut self.small.parked);
        let head = &self.small.head;
        let left = Left {
            harness: head.harness.clone(),
            session: head.agent_session.clone(),
            config: head.agent_config.clone(),
            applied: applied_in_session(head),
            owed: head.owed,
            open_from: head.open_from.clone(),
            others,
            ..Left::default()
        };
        let tree = self.tree_mut();
        let live = tree.live;
        tree.branches.entry(live).or_default().left = Some(left);
        live
    }

    /// Moves the sessions of other harnesses that know nothing after that row to the live branch.
    fn take_parked(&mut self, from: ConversationId, row: i64) {
        let Some(left) = self.tree_mut().left_mut(from) else {
            return;
        };
        let others = std::mem::take(&mut left.others);
        let (known, others) = others
            .into_iter()
            .partition(|(_, parked)| parked.seen <= row);
        left.others = others;
        self.small.parked = known;
    }

    /// A session that was cut for good does not know the mark that it was cut at, nor any after it.
    fn forget_marks_past(&mut self, session: &str, of: ConversationId, turn: i64) {
        let stays = self.small.tree.line(of, turn - 1);
        let marks = self.marks.now.iter();
        let gone = marks.filter(|(id, mark)| {
            let row = self.timeline.at(id);
            mark.place.session == session && !row.is_some_and(|(seq, row)| stays.shows(seq, row))
        });
        let gone: Vec<_> = gone.map(|(id, _)| id.clone()).collect();
        for id in gone {
            self.marks.set(&id, None);
        }
    }

    fn open(&mut self, next: Next) {
        let small = &mut self.small;
        small.outbox.clear();
        small.waits.clear();
        small.holds.clear();
        small.state = Some(String::new());
        let head = &mut small.head;
        head.position += 1;
        head.turned_at = head.position;
        head.agent_session = next.session;
        head.open_from = next.open_from;
        head.agent_config = next.config;
        head.applied = next.applied;
        head.owed = next.owed;
        head.journal = JournalMark::default();
        head.journal_ended.clear();
        head.background.clear();
        head.waits_after_failure = false;
        head.failed_after_input = 0;
    }

    /// The words go to the agent before all else that waits.
    async fn finish(&mut self, input: &str, start: BranchStart) -> Result<()> {
        let mut row = self.input(input).await?;
        let first = self.inputs.now.values().map(|input| input.seq).min();
        row.seq = first.unwrap_or_default() - 1;
        row.input.go_back = None;
        row.input.branch = Some(start).filter(BranchStart::says_something);
        self.set_input(row);
        Ok(())
    }
}
