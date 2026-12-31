use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use attn_client::{Connection, Facts};
use attn_protocol::{Draft, DraftKind, DraftSaveMessage, DraftSaveResultMessage};
use rune::{TextEdit, Tx};
use serde::Serialize;
use serde_json::{Value, json};

use crate::State;
use crate::draft_local::{LocalCopy, Place};
use crate::draft_sync::{DraftSync, Due, Meeting, PAUSE, Saved};
use crate::requests::Answer;

/// How one draft is kept: every change goes to this machine's disk, what is there goes to the
/// daemon, and it leaves the disk when the daemon has all of it.
#[derive(Default)]
pub(crate) struct Keeping {
    pub(crate) sync: DraftSync,
    pub(crate) profile: String,
    met: bool,
    /// Whether it was undecided since it last met the daemon's draft. Its words then stay beside
    /// theirs, also when the daemon had them: the user meant to send them.
    was_undecided: bool,
    read_at: Option<u64>,
    copy: LocalCopy,
    form: Value,
    on_disk: Option<LocalCopy>,
    transfers: HashSet<String>,
}

/// A window that keeps drafts: one of attn's own, or Quick Capture's panel.
pub(crate) trait Keeper: Sized + 'static {
    fn facts(&self) -> &Facts;

    /// The folder that holds the drafts the daemon has not confirmed.
    fn draft_copies(&self) -> Option<PathBuf>;

    fn ask<M: Serialize>(
        &mut self,
        build: impl FnOnce(String) -> M,
        then: impl FnOnce(&mut Self, Answer, &mut Tx) + 'static,
        tx: &mut Tx,
    );
}

impl Keeper for State {
    fn facts(&self) -> &Facts {
        &self.facts
    }

    fn draft_copies(&self) -> Option<PathBuf> {
        self.shared.draft_copies().map(Path::to_owned)
    }

    fn ask<M: Serialize>(
        &mut self,
        build: impl FnOnce(String) -> M,
        then: impl FnOnce(&mut State, Answer, &mut Tx) + 'static,
        tx: &mut Tx,
    ) {
        State::ask(self, build, then, tx);
    }
}

/// Something the user writes that is kept as a draft until it is sent. Its form is what the daemon
/// keeps, and is null while nothing is written.
pub(crate) trait Kept: Sized + 'static {
    /// The kind of its owner, which also names its content in a [`Draft`].
    const KIND: DraftKind;

    type Keeper: Keeper;

    fn find<'a>(keeper: &'a mut Self::Keeper, id: &str) -> Option<&'a mut Self>;

    /// The profile of the owner, while the owner takes a draft.
    fn profile<'a>(facts: &'a Facts, id: &str) -> Option<&'a str>;

    /// Brings back what an earlier run of the app left on this machine.
    fn restore(keeper: &mut Self::Keeper, id: &str, place: &Place, copy: LocalCopy);

    /// Whether what an earlier run left still has an owner to go to.
    fn restorable(facts: &Facts, id: &str) -> bool {
        Self::profile(facts, id).is_some()
    }

    fn keeping(&self) -> &Keeping;

    fn keeping_mut(&mut self) -> &mut Keeping;

    fn form(&self) -> Value;

    fn copy(&self, form: &Value) -> LocalCopy {
        LocalCopy::of(form)
    }

    /// Whether something it holds is still on its way to the daemon, beside its form.
    fn in_transit(&self) -> bool {
        false
    }

    /// Whether another window's or device's save may replace it now.
    fn follows(&self) -> bool {
        true
    }

    /// Whether it waits for an answer that decides whether its words were sent. Until then it does
    /// not meet the daemon's draft, which its form would replace.
    fn undecided(&self) -> bool {
        false
    }

    /// The bytes of what was pasted and has not reached the daemon.
    fn pasted(&self) -> Vec<(&str, &[u8])> {
        Vec::new()
    }

    fn adopt(&mut self, form: &Value);

    /// Takes the daemon's draft beside words written here, when both changed.
    fn join(&mut self, form: &Value);

    /// Whether this window has something of it that the daemon does not.
    fn holds_unsaved(&self) -> bool {
        self.keeping().holds_unsaved(self)
    }
}

pub(crate) struct Followed {
    pub(crate) changed: bool,
    pub(crate) due: Due,
    /// Whether the daemon is there for its profile, so files can go up.
    pub(crate) reached: bool,
    pub(crate) place: Place,
}

impl Keeping {
    pub(crate) fn holds_unsaved(&self, kept: &impl Kept) -> bool {
        self.on_disk.is_some() || kept.in_transit() || !self.sync.holds(&kept.form())
    }

    pub(crate) fn place(&self, root: &Path, kind: &DraftKind, id: &str) -> Option<Place> {
        Place::of(root, (&self.profile, kind.as_str(), id))
    }

    pub(crate) fn of(profile: &str) -> Keeping {
        Keeping {
            profile: profile.to_owned(),
            ..Keeping::default()
        }
    }

    pub(crate) fn unconfirmed(profile: &str, copy: LocalCopy) -> Keeping {
        Keeping {
            sync: DraftSync::unconfirmed(copy.base, copy.sent.clone()),
            on_disk: Some(copy),
            ..Keeping::of(profile)
        }
    }

    /// Whether a file on its way is one that nothing carried until now: a new one, or one that a
    /// lost connection or an earlier run of the app left. From here on it is carried.
    pub(crate) fn carry(&mut self, id: &str) -> bool {
        self.transfers.insert(id.to_owned())
    }

    pub(crate) fn carries(&self, id: &str) -> bool {
        self.transfers.contains(id)
    }

    pub(crate) fn transfer_ended(&mut self, id: &str) {
        self.transfers.remove(id);
    }

    /// Starts over in the window that takes the draft from the one that kept it.
    pub(crate) fn handed_over(&mut self, taker: &mut Keeping) {
        self.met = false;
        self.sync.on_disconnected();
        self.transfers.clear();
        self.read_at = None;
        self.on_disk = self.on_disk.take().or(taker.on_disk.take());
    }

    /// Removes the copy of a draft whose owner is gone.
    pub(crate) fn owner_gone(&mut self, root: Option<&Path>, kind: &DraftKind, id: &str) {
        let place = root.and_then(|root| self.place(root, kind, id));
        if self.on_disk.take().is_some()
            && let Some(place) = place
        {
            place.remove();
        }
    }

    /// Removes this window's copy, unless another window has written its own there since.
    fn leave_disk(&mut self, place: &Place) {
        if let Some(mine) = self.on_disk.take()
            && place.read().as_ref() == Some(&mine)
        {
            place.remove();
        }
    }
}

fn content(kind: &DraftKind, draft: Option<&Draft>) -> Value {
    (draft.and_then(|draft| serde_json::to_value(draft).ok()))
        .and_then(|mut draft| Some(draft.get_mut(kind.as_str())?.take()))
        .unwrap_or(Value::Null)
}

fn draft_of(kind: &DraftKind, id: &str, generation: i64, form: &Value) -> Option<Draft> {
    let key = kind.as_str();
    let mut draft = json!({"owner": {"kind": key, "id": id}, "generation": generation});
    if !form.is_null() {
        draft[key] = form.clone();
    }
    serde_json::from_value(draft)
        .inspect_err(|why| eprintln!("attn-app: a {kind} draft cannot be sent: {why}"))
        .ok()
}

/// Takes the daemon's draft when this one follows it. Answers whether this one changed.
pub(crate) fn take_daemons<K: Kept>(kept: &mut K, stored: Option<&Draft>) -> bool {
    let generation = stored.map_or(0, |draft| draft.generation);
    if kept.keeping().met {
        if generation <= kept.keeping().sync.generation() || !kept.follows() {
            return false;
        }
        let current = kept.form();
        if !(kept.keeping().sync).can_adopt_remote(generation, &current) {
            return false;
        }
        kept.adopt(&content(&K::KIND, stored));
    } else {
        let keeping = kept.keeping_mut();
        keeping.met = true;
        let was_undecided = std::mem::take(&mut keeping.was_undecided);
        let (theirs, current) = (content(&K::KIND, stored), kept.form());
        let follows = kept.follows() && !was_undecided;
        match (kept.keeping_mut().sync).meet((generation, &theirs), &current, follows) {
            Meeting::Ours => return false,
            Meeting::Theirs => kept.adopt(&theirs),
            Meeting::Both => {
                kept.join(&theirs);
                return true;
            }
        }
    }
    let adopted = kept.form();
    kept.keeping_mut().sync.set_synced(generation, adopted);
    true
}

/// Reads what is written now. `revision` rises when it changes, for a draft that costs much to read.
fn read<K: Kept>(kept: &mut K, revision: Option<u64>) {
    if revision.is_some() && kept.keeping().read_at == revision {
        return;
    }
    let form = kept.form();
    let copy = kept.copy(&form);
    let keeping = kept.keeping_mut();
    keeping.read_at = revision;
    keeping.form = form;
    keeping.copy = copy;
}

/// Brings the disk up to date: what the daemon has not confirmed is there, and nothing else.
fn keep<K: Kept>(kept: &mut K, place: &Place) {
    let in_transit = kept.in_transit();
    let keeping = kept.keeping_mut();
    if keeping.sync.holds(&keeping.form) && !in_transit {
        return keeping.leave_disk(place);
    }
    keeping.copy.base = keeping.sync.generation();
    if keeping.copy.sent.as_ref() != keeping.sync.sent_form() {
        keeping.copy.sent = keeping.sync.sent_form().cloned();
    }
    if keeping.on_disk.as_ref() == Some(&keeping.copy) {
        return;
    }
    let copy = keeping.copy.clone();
    match place.write(&copy, kept.pasted()) {
        Ok(()) => kept.keeping_mut().on_disk = Some(copy),
        Err(why) => eprintln!("attn-app: a {} draft was not written: {why}", K::KIND),
    }
}

/// Follows one draft: to the disk, and from there to the daemon. The caller saves it when it is
/// due.
pub(crate) fn follow<K: Kept>(
    kept: &mut K,
    id: &str,
    (facts, root): (&Facts, &Path),
    revision: Option<u64>,
    now: f64,
) -> Option<Followed> {
    if kept.keeping().profile.is_empty() {
        let profile = K::profile(facts, id)?;
        kept.keeping_mut().profile = profile.to_owned();
    }
    let place = kept.keeping().place(root, &K::KIND, id)?;
    let reached =
        facts.connection == Connection::Connected && facts.drafts.profile == kept.keeping().profile;
    let undecided = kept.undecided();
    kept.keeping_mut().was_undecided |= undecided;
    let meets = reached && !undecided;
    let mut changed = false;
    if meets {
        let stored = facts.drafts.get(&K::KIND, id).map(Arc::as_ref);
        changed = take_daemons(kept, stored);
        if changed {
            kept.keeping_mut().read_at = None;
        }
    } else if kept.keeping().met {
        let keeping = kept.keeping_mut();
        keeping.met = false;
        keeping.sync.on_disconnected();
    }
    read(kept, revision);
    keep(kept, &place);
    let mut due = Due::Nothing;
    if meets {
        let keeping = kept.keeping_mut();
        let form = keeping.form.clone();
        let pause = if form.is_null() { 0.0 } else { PAUSE };
        keeping.sync.note(form, now, pause);
        due = keeping.sync.due(now);
    }
    Some(Followed {
        changed,
        due,
        reached,
        place,
    })
}

/// Puts what is written now on this machine, for what cannot wait until the draft is next followed.
pub(crate) fn put_down<K: Kept>(kept: &mut K, id: &str, root: &Path) {
    if let Some(place) = kept.keeping().place(root, &K::KIND, id) {
        read(kept, None);
        keep(kept, &place);
    }
}

/// Sends the daemon what the disk has of a draft.
pub(crate) fn save<K: Kept>(keeper: &mut K::Keeper, id: &str, tx: &mut Tx) {
    let root = keeper.draft_copies();
    let Some(kept) = K::find(keeper, id) else {
        return;
    };
    let Some(place) = root.and_then(|root| kept.keeping().place(&root, &K::KIND, id)) else {
        return;
    };
    let keeping = kept.keeping_mut();
    let Some(sending) = keeping.sync.begin(keeping.form.clone()) else {
        return;
    };
    keep(kept, &place);
    let generation = sending.generation;
    let Some(draft) = draft_of(&K::KIND, id, generation, &sending.form) else {
        return;
    };
    let id = id.to_owned();
    keeper.ask(
        move |request_id| DraftSaveMessage {
            request_id,
            draft,
            ..DraftSaveMessage::new()
        },
        move |keeper, answer, tx| {
            let saved = match answer.parse::<DraftSaveResultMessage>() {
                None => Saved::Lost,
                Some(r) if r.stale == Some(true) && r.generation >= generation => {
                    Saved::Stale(r.generation)
                }
                Some(r) if r.success => Saved::Done(r.generation),
                Some(_) if owner_is_gone::<K>(keeper, &id) => Saved::OwnerGone,
                Some(r) => {
                    let why = r.error.unwrap_or_else(|| "the daemon refused it".into());
                    eprintln!("attn-app: a {} draft was not saved: {why}", K::KIND);
                    Saved::Refused(why)
                }
            };
            let Some(kept) = K::find(keeper, &id) else {
                return;
            };
            let keeping = kept.keeping_mut();
            let saved = match saved {
                Saved::Stale(_) if !keeping.met => Saved::Lost,
                saved => saved,
            };
            if keeping.sync.answered(sending, saved) && keeping.met {
                save::<K>(keeper, &id, tx);
            }
        },
        tx,
    );
}

fn owner_is_gone<K: Kept>(keeper: &mut K::Keeper, id: &str) -> bool {
    let facts = keeper.facts().clone();
    K::profile(&facts, id).is_none()
        && K::find(keeper, id).is_some_and(|kept| kept.keeping().profile == facts.drafts.profile)
}

/// Follows every draft of this window. Answers whether one changed.
pub(crate) fn poll(state: &mut State, now: f64, tx: &mut Tx) -> bool {
    let restored = read_copies(state);
    let chats = crate::chat::keep_drafts(state, now, tx);
    let asks = crate::asks::keep_drafts(state, now, tx);
    let annotations = crate::annotations::draft::keep_drafts(state, now, tx);
    restored | chats | asks | annotations
}

/// Hands back what an earlier run of the app left on this machine, once for each profile the main
/// window comes to.
fn read_copies(state: &mut State) -> bool {
    let shared = state.shared.clone();
    let Some(root) = (shared.draft_copies()).filter(|_| state.window.tile.is_none()) else {
        return false;
    };
    let profile = state.facts.drafts.profile.clone();
    if profile.is_empty() || state.window.draft_copies_read == profile {
        return false;
    }
    state.window.draft_copies_read.clone_from(&profile);
    restore_all::<crate::chat::Talk>(state, root, &profile)
        | restore_all::<crate::asks::Draft>(state, root, &profile)
        | restore_all::<crate::terminal::Written>(state, root, &profile)
}

fn restore_all<K: Kept<Keeper = State>>(state: &mut State, root: &Path, profile: &str) -> bool {
    let facts = state.facts.clone();
    let mut restored = false;
    for (id, place) in Place::all(root, profile, K::KIND.as_str()) {
        if K::find(state, &id).is_some_and(|kept| kept.holds_unsaved()) {
            continue;
        }
        if !K::restorable(&facts, &id) {
            place.remove();
        } else if let Some(copy) = place.read() {
            K::restore(state, &id, &place, copy);
            restored = true;
        }
    }
    restored
}

/// Saves the drafts that are due, and wakes for the next one.
pub(crate) fn save_due<K: Kept>(
    keeper: &mut K::Keeper,
    due: impl IntoIterator<Item = (String, Due)>,
    tx: &mut Tx,
) {
    for (id, due) in due {
        match due {
            Due::Now => save::<K>(keeper, &id, tx),
            Due::At(at) => tx.wake_at(at),
            Due::Nothing => {}
        }
    }
}

/// Puts `text` in a field, whose selection and history stay when it holds the same.
pub(crate) fn adopt_text(edit: &mut TextEdit, text: &str) {
    if edit.text != text {
        edit.replace_text(text);
    }
}

/// Two texts written apart, the daemon's first.
pub(crate) fn joined(theirs: &str, ours: &str) -> String {
    if theirs.contains(ours) {
        theirs.to_owned()
    } else if ours.contains(theirs) {
        ours.to_owned()
    } else {
        format!("{theirs}\n{ours}")
    }
}
