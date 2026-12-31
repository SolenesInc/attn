use attn_harness::Error;
use attn_harness::chatlog::{Entry, Input, InputChange, InputState, Move};
use attn_harness::harness::{BotTold, Prompt, Reporter, TurnUse};
use attn_rt::CancelCtx;

use super::catchup::told_note;
use super::reconcile::reconcile;
use super::turn::cancel;
use super::{
    Activity, Convergence, Drift, ReconcilePlan, Step, Turn, catch_up, first_interrupt, has_work,
    only_idle_compact,
};

#[derive(Clone, Debug, Default)]
pub struct PumpOptions {
    pub ready: bool,
    pub active_turn: bool,
    pub can_send_while_open: bool,
    pub steers: bool,
    pub unanswered: Vec<String>,
    pub stop_on_switch: bool,
}

impl PumpOptions {
    fn waits_for(&self, input: &Input) -> bool {
        self.unanswered.contains(&input.id)
    }
}

/// How a mapper gives its agent what the chat holds for it, within one step.
pub trait Pumping: Send {
    fn turn(&mut self) -> (&mut Turn, &mut Step);

    fn cancel_holds(&mut self) -> impl Future<Output = ()> + Send;

    /// Whether the agent is told to stop its run now.
    fn send_cancel(&mut self) -> impl Future<Output = Result<bool, Error>> + Send;

    /// Hands the running turn a prompt, which carries the inputs of parts.
    fn steer(
        &mut self,
        stored: &mut Vec<Input>,
        prompt: Input,
        parts: Vec<Input>,
    ) -> impl Future<Output = Result<(), Error>> + Send;

    fn reconcile(
        &mut self,
        drift: Drift,
        has_input: bool,
        is_command: bool,
    ) -> impl Future<Output = Result<ReconcilePlan, Error>> + Send;

    fn send(
        &mut self,
        prompt: &Input,
        plan: &ReconcilePlan,
        preface: &str,
    ) -> impl Future<Output = Result<(), Error>> + Send;

    fn before_begin(&mut self, _prompt: &Input, _at: i64) {}

    fn on_input_entry(&mut self, _entry: Entry) {}

    fn after_send(&mut self, _prompt: &Input) {}
}

pub fn next_input(stored: &[Input]) -> Option<&Input> {
    first_interrupt(stored).or(stored.first())
}

/// The prompt that next goes to the agent in the input, with all else that attn has waiting when the input is attn's. The
/// prompt goes by the input's id, and with it come the inputs it carries.
pub fn together(stored: &[Input], input: &Input) -> (Input, Vec<Input>) {
    let (mut prompt, mut parts) = (input.clone(), vec![input.clone()]);
    if input.from.is_some() {
        let others = stored.iter().filter(|other| other.id != input.id);
        parts.extend(others.filter(|other| other.from.is_some()).cloned());
        let texts: Vec<&str> = parts.iter().map(|part| &part.text[..]).collect();
        prompt.text = texts.join("\n\n");
    }
    (prompt, parts)
}

/// Gives the agent the next of the chat's stored inputs when it can take one now, and takes that from the stored ones.
pub async fn pump(
    of: &mut impl Pumping,
    ctx: &CancelCtx,
    stored: &mut Vec<Input>,
    opts: PumpOptions,
) -> Result<(), Error> {
    if of.turn().1.holds_back() {
        stored.clear();
    }
    let unanswered = stored.iter().any(|input| opts.waits_for(input))
        || (!opts.unanswered.is_empty()
            && of
                .turn()
                .1
                .chat
                .log()
                .stored()
                .await?
                .iter()
                .any(|input| opts.waits_for(input)));
    if opts.active_turn {
        if cancel(of, stored).await? || of.turn().0.stopped {
            return Ok(());
        }
        if !opts.can_send_while_open || unanswered {
            return steer_stored(of, stored, &opts).await;
        }
    }
    let st = of.turn().1;
    if st.going_back {
        if !st.ending() {
            st.stop();
        }
        return Ok(());
    }
    if unanswered {
        return Ok(());
    }
    if opts.stop_on_switch && st.switching() {
        if !st.ending() {
            st.stop();
        }
        return Ok(());
    }
    if !opts.ready || st.ending() {
        return Ok(());
    }
    let input = next_input(stored).cloned();
    let is_compact = input
        .as_ref()
        .is_some_and(|input| !input.compact.is_empty());
    let text = input.as_ref().map_or("", |input| &input.text);
    let is_command = st.chat.names_command(text).await?;
    let plan = reconcile(of, input.is_some(), is_compact || is_command).await?;
    if matches!(
        plan.action,
        Convergence::Converging | Convergence::RestartWhenIdle
    ) {
        return Ok(());
    }
    let Some(input) = input else {
        return Ok(());
    };
    if of.turn().0.open && is_compact {
        return Ok(());
    }
    let (prompt, parts) = together(stored, &input);
    if opts.active_turn {
        return of.steer(stored, prompt, parts).await;
    }
    let st = of.turn().1;
    let chat = st.chat.clone();
    let mut preface = Vec::new();
    let owed = st.head.owed;
    if let Some(owed) = owed
        && !is_compact
    {
        let has_attn = chat.tools().await.attn.is_some();
        let told = catch_up(chat.log(), owed, has_attn).await?;
        if !told.is_empty() {
            preface.push(told);
        }
        st.set_caught_up();
    }
    if owed.is_none() && !is_compact {
        let notes = chat.log().untold_notes().await?;
        preface.extend(notes.iter().map(|note| told_note(note)));
    }
    if owed.is_none() && !is_compact && !is_command {
        preface.extend(chat.log().untold_files().await?);
    }
    if let Some(start) = prompt.branch.as_ref().filter(|_| !is_compact) {
        let note = Some(&start.note).filter(|note| !note.is_empty());
        preface.extend(note.map(|note| told_note(note)));
        let files = Some(&start.told_files).filter(|told| !told.is_empty() && !is_command);
        preface.extend(files.cloned());
    }
    let mut told = chat.log().bot_told(owed).await?;
    let instructed = plan.action == Convergence::InjectPrompt
        || st.applied.instructions_version == st.desired.instructions_version;
    if !is_compact && !is_command && instructed {
        told.instructions = prompt.bot_instructions.or(told.instructions);
        let sessions = chat.host().sessions();
        let (notes, now) = sessions.bot_notes(ctx, chat.id(), told).await;
        preface.extend(notes);
        told = now;
    }
    if prompt.from.is_none() && !is_compact && !of.turn().0.open {
        chat.keep_files_of_place(ctx).await;
    }
    of.send(&prompt, &plan, &preface.join("\n\n")).await?;
    let now = of.turn().1.now();
    of.before_begin(&prompt, now);
    for part in &parts {
        let (turn, st) = of.turn();
        if let Some(added) = turn.take(st, stored, part, &prompt.id, told, now).await {
            of.on_input_entry(added);
        }
    }
    of.after_send(&prompt);
    Ok(())
}

async fn steer_stored(
    of: &mut impl Pumping,
    stored: &mut Vec<Input>,
    opts: &PumpOptions,
) -> Result<(), Error> {
    let st = of.turn().1;
    if !opts.ready || !opts.steers || st.ending() || st.switching() {
        return Ok(());
    }
    for input in stored.clone() {
        if input.turn == TurnUse::Steer && !opts.waits_for(&input) {
            of.steer(stored, input.clone(), vec![input]).await?;
        }
    }
    Ok(())
}

impl Turn {
    /// Marks that the agent has the input, which the prompt that goes by that id carried, and what it has been told of its
    /// bot. Gives the entry of an input that shows.
    pub async fn take(
        &mut self,
        st: &mut Step,
        stored: &mut Vec<Input>,
        input: &Input,
        prompt: &str,
        told: BotTold,
        at: i64,
    ) -> Option<Entry> {
        let carried_by = if prompt == input.id { "" } else { prompt };
        st.input(InputChange::Move(Move {
            id: input.id.clone(),
            to: InputState::SENT,
            prompt: carried_by.into(),
            bot_told: told,
        }));
        stored.retain(|other| other.id != input.id);
        let added = self.begin(st, input, at);
        if input.compact.is_empty() {
            let host = st.chat.host();
            let reporter = Reporter::Session(attn_protocol::SessionID::new(st.chat.id()));
            let prompt = Prompt {
                text: input.text.clone(),
                live: true,
                titles: input.from.is_none(),
                ..Prompt::default()
            };
            let at = host.clock().wall();
            host.events().prompt(&reporter, at, prompt).await;
        }
        added
    }

    pub async fn report_activity(
        &mut self,
        st: &mut Step,
        running: bool,
        exited: bool,
        quiet_compact: bool,
        stored: &[Input],
    ) {
        let compacts_idle = self.compact == attn_harness::chatlog::CompactTrigger::IDLE;
        let idle_compact = compacts_idle || quiet_compact || only_idle_compact(stored);
        let working = (running && !compacts_idle) || ((!exited || st.ending()) && has_work(stored));
        let turned = self.take_turned();
        if working || turned || !idle_compact {
            st.report(Activity { working, turned });
        }
    }
}
