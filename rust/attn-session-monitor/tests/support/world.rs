use std::collections::HashSet;
use std::sync::{Arc, OnceLock, Weak};
use std::time::Duration;

use attn_git::git::BranchInfo;
use attn_harness::Error;
use attn_harness::harness::*;
use attn_harness::harness::{Command, Conversation};
use attn_rt::{CancelCtx, Clock, Lifetime as Life, clock};
use attn_session_monitor::Host;
use attn_session_monitor::*;
use futures_util::future::BoxFuture;
use parking_lot::Mutex;
use tokio::sync::Semaphore;

use super::Hub;

pub static HUB: OnceLock<Hub> = OnceLock::new();

/// Where the test holds a call of the monitor's to its host.
pub struct Gate {
    reached: Semaphore,
    open: Semaphore,
}

impl Gate {
    pub fn new() -> Arc<Gate> {
        Arc::new(Gate {
            reached: Semaphore::new(0),
            open: Semaphore::new(0),
        })
    }

    async fn pass(&self) {
        self.reached.add_permits(1);
        self.open.acquire().await.unwrap().forget();
    }

    pub async fn reached(&self) {
        self.reached.acquire().await.unwrap().forget();
    }

    /// How many calls came to the gate that no test met yet.
    pub fn waiting(&self) -> usize {
        self.reached.available_permits()
    }

    pub fn open(&self) {
        self.open.add_permits(1);
    }
}

#[derive(Default)]
pub struct World {
    pub typed_at: Mutex<Option<Duration>>,
    pub typed: Mutex<Vec<String>>,
    /// The texts that the harness was asked to take over its conversation.
    pub offered: Mutex<Vec<String>>,
    pub paste: Mutex<Option<Arc<Gate>>>,
    pub enter: Mutex<Option<Arc<Gate>>>,
    pub live: Mutex<Option<Arc<Gate>>>,
    pub after_view: Mutex<Option<Arc<Gate>>>,
    pub refuses_steers: Mutex<bool>,
    pub refuses_views: Mutex<bool>,
    pub refuses_saves: Mutex<bool>,
    pub refuses_moves: Mutex<bool>,
    /// The saves that no view let go of yet, each with its session, epoch and revision.
    pub held: Mutex<Vec<(String, String, u64)>>,
    pub shown: Mutex<Vec<View>>,
}

pub struct Session {
    pub world: Arc<World>,
    pub life: Life,
    pub registry: Arc<Registry>,
    pub monitor: Arc<Monitor>,
}

struct TestHost {
    life: Life,
    clock: Clock,
    world: Arc<World>,
}

/// A session at its prompt, which a saver keeps.
pub async fn session(policy: Policy) -> Session {
    session_in("conversation", Vec::new(), policy).await
}

/// A session in the conversation, with the ones that the store kept for it until they get a session.
pub async fn session_in(
    conversation: &str,
    pending_conversations: Vec<SavedConversation>,
    policy: Policy,
) -> Session {
    HUB.get_or_init(Hub::start);
    let world = Arc::new(World::default());
    let life = Life::new();
    let host = Arc::new(TestHost {
        life: life.clone(),
        clock: clock::process(),
        world: world.clone(),
    });
    let registry = Registry::new(host, Some(world.clone()));
    let mut launch = Launch {
        known: true,
        agent: "claude".into(),
        pending_conversations,
        ..Launch::default()
    };
    launch.record.core.state = "idle".into();
    let start = Start {
        session: "session".into(),
        terminal: "terminal".into(),
        conversation: conversation.into(),
        linked: false,
        candidate: None,
        saved: None,
        fresh_cost: false,
        launch: Box::pin(async move { launch }),
        policy,
        on_start: None,
    };
    let monitor = registry.start(None, start).await;
    monitor.arm().await;
    Session {
        world,
        life,
        registry,
        monitor,
    }
}

struct TestHome(Arc<World>);

impl Home for TestHome {
    fn apply_view(&self, view: View) -> BoxFuture<'_, (bool, After)> {
        Box::pin(async move {
            let applies = !*self.0.refuses_views.lock();
            if applies {
                self.0.shown.lock().push(view);
            }
            let after: After =
                self.0.after_view.lock().take().map(|gate| {
                    Box::pin(async move { gate.pass().await }) as BoxFuture<'static, ()>
                });
            (applies, after)
        })
    }

    fn resolve_conversation(&self, _view: View) -> BoxFuture<'_, ConversationOutcome> {
        Box::pin(async { ConversationOutcome::default() })
    }
}

fn refused(refuses: &Mutex<bool>) -> Result<(), Error> {
    match *refuses.lock() {
        true => Err("disk full".into()),
        false => Ok(()),
    }
}

impl Saver for World {
    fn save_runtime<'a>(
        &'a self,
        session: &'a str,
        _saved: &'a View,
        view: &'a View,
        _cost: Option<CostSave>,
    ) -> BoxFuture<'a, Result<(), Error>> {
        Box::pin(async move {
            refused(&self.refuses_saves)?;
            let save = (
                session.into(),
                view.record.core.epoch.clone(),
                view.record.core.revision,
            );
            self.held.lock().push(save);
            Ok(())
        })
    }

    fn release_save(&self, session: &str, epoch: &str, revision: u64) -> After {
        self.held
            .lock()
            .retain(|(saved, kept, at)| saved != session || kept != epoch || *at > revision);
        None
    }

    fn move_pending<'a>(
        &'a self,
        _from: &'a str,
        _to: &'a str,
        _remaining: Vec<SavedConversation>,
        _moved: Vec<SavedConversation>,
    ) -> BoxFuture<'a, Result<(), Error>> {
        Box::pin(async { refused(&self.refuses_moves) })
    }
}

struct TestConversation(Arc<World>);

impl Conversation for TestConversation {
    fn deliver<'a>(&'a self, _ctx: &'a CancelCtx, input: Input) -> BoxFuture<'a, Custody> {
        let refuses = *self.0.refuses_steers.lock() && input.turn == TurnUse::Steer;
        self.0.offered.lock().push(input.text);
        Box::pin(async move {
            Custody {
                outcome: match refuses {
                    true => Outcome::Rejected,
                    false => Outcome::NotMine,
                },
                ..Custody::default()
            }
        })
    }

    fn compact<'a>(&'a self, ctx: &'a CancelCtx, input: Input) -> BoxFuture<'a, Custody> {
        self.deliver(ctx, input)
    }

    fn can_compact(&self) -> BoxFuture<'_, Result<(), Error>> {
        Box::pin(async { Ok(()) })
    }
}

/// A harness that offers nothing beyond a terminal.
struct TestAdapter;

impl Adapter for TestAdapter {
    fn facts(&self) -> AdapterFacts {
        AdapterFacts::default()
    }

    fn health<'a>(&'a self, _: &'a CancelCtx) -> BoxFuture<'a, Health> {
        unimplemented!()
    }

    fn models<'a>(
        &'a self,
        _: &'a CancelCtx,
        _: &'a str,
        _: bool,
    ) -> BoxFuture<'a, Result<Models, Error>> {
        unimplemented!()
    }

    fn plan(&self, _: &LaunchRequest) -> Result<Planned, Error> {
        unimplemented!()
    }

    fn launch<'a>(
        &'a self,
        _: &'a CancelCtx,
        _: LaunchRequest,
    ) -> BoxFuture<'a, Result<Command, Error>> {
        unimplemented!()
    }

    fn conversation(&self, _: &SessionFacts) -> Box<dyn Conversation> {
        unimplemented!()
    }

    fn end<'a>(&'a self, _: &'a CancelCtx, _: Ending) -> BoxFuture<'a, ()> {
        unimplemented!()
    }

    fn terminal<'a>(&'a self, _: &'a str, _: TerminalEvent) -> BoxFuture<'a, ()> {
        unimplemented!()
    }

    fn start<'a>(&'a self, _: &'a CancelCtx) -> BoxFuture<'a, Result<(), Error>> {
        unimplemented!()
    }

    fn recover<'a>(&'a self, _: &'a CancelCtx, _: RecoverPoint) -> BoxFuture<'a, ()> {
        unimplemented!()
    }

    fn setting_changed<'a>(&'a self, _: &'a str) -> BoxFuture<'a, ()> {
        unimplemented!()
    }

    fn released<'a>(&'a self, _: &'a str) -> BoxFuture<'a, ()> {
        unimplemented!()
    }

    fn stop(&self) -> BoxFuture<'_, ()> {
        unimplemented!()
    }

    fn conversations(&self) -> Arc<dyn ConversationStore> {
        unimplemented!()
    }
}

async fn through(gate: &Mutex<Option<Arc<Gate>>>) {
    let gate = gate.lock().clone();
    if let Some(gate) = gate {
        gate.pass().await;
    }
}

impl Host for TestHost {
    fn life(&self) -> &Life {
        &self.life
    }

    fn clock(&self) -> &Clock {
        &self.clock
    }

    fn log(&self, _line: String) {}

    fn debug(&self) -> bool {
        false
    }

    fn home_for(&self, _monitor: Weak<Monitor>) -> Arc<dyn Home> {
        Arc::new(TestHome(self.world.clone()))
    }

    fn classify<'a>(
        &'a self,
        _ctx: &'a CancelCtx,
        _request: ClassifyRequest,
    ) -> BoxFuture<'a, Result<String, Error>> {
        unimplemented!()
    }

    fn read_branch<'a>(
        &'a self,
        _ctx: &'a CancelCtx,
        _directory: &'a str,
    ) -> BoxFuture<'a, Result<BranchInfo, Error>> {
        unimplemented!()
    }

    fn read_screen<'a>(
        &'a self,
        _ctx: &'a CancelCtx,
        _terminal: &'a str,
    ) -> BoxFuture<'a, Result<String, Error>> {
        unimplemented!()
    }

    fn live_terminals<'a>(&'a self, _ctx: &'a CancelCtx) -> BoxFuture<'a, HashSet<TerminalID>> {
        Box::pin(async {
            through(&self.world.live).await;
            HashSet::new()
        })
    }

    fn view_owner(&self, _terminal: &str) -> String {
        String::new()
    }

    fn input<'a>(
        &'a self,
        _ctx: &'a CancelCtx,
        _terminal: &'a str,
        data: &'a [u8],
    ) -> BoxFuture<'a, Result<(), Error>> {
        Box::pin(async move {
            if data == b"\r" {
                through(&self.world.enter).await;
            }
            let typed = String::from_utf8(data.to_vec()).unwrap();
            self.world.typed.lock().push(typed);
            Ok(())
        })
    }

    fn place_input<'a>(
        &'a self,
        _ctx: &'a CancelCtx,
        _terminal: &'a str,
        data: &'a [u8],
        _within: Duration,
    ) -> BoxFuture<'a, Result<(), Error>> {
        Box::pin(async move {
            through(&self.world.paste).await;
            let pasted = String::from_utf8(data.to_vec()).unwrap();
            let pasted = pasted.trim_start_matches("\x1b[200~");
            let pasted = pasted.trim_end_matches("\x1b[201~");
            self.world.typed.lock().push(pasted.into());
            Ok(())
        })
    }

    fn conversation(&self, _facts: &SessionFacts) -> Box<dyn Conversation> {
        Box::new(TestConversation(self.world.clone()))
    }

    fn locate_transcript(&self, conversation: ConversationRef) -> BoxFuture<'_, String> {
        Box::pin(async move { conversation.path })
    }

    fn adapter(&self, _session: &str, _agent: &str) -> Arc<dyn Adapter> {
        Arc::new(TestAdapter)
    }

    fn note_key(&self, _terminal: &str, _at: Duration) {}

    fn last_key(&self, _terminal: &str) -> Option<Duration> {
        *self.world.typed_at.lock()
    }

    fn enqueue_title<'a>(
        &'a self,
        _monitor: &'a Arc<Monitor>,
        _conversation: &'a str,
        _source: &'a str,
    ) -> BoxFuture<'a, Result<(), TitleError>> {
        Box::pin(async { Ok(()) })
    }

    fn conversation_applied<'a>(
        &'a self,
        _monitor: &'a Arc<Monitor>,
        _outcome: ConversationOutcome,
    ) -> BoxFuture<'a, ()> {
        Box::pin(async {})
    }

    fn run_ended<'a>(&'a self, _monitor: &'a Arc<Monitor>, _run: Run) -> BoxFuture<'a, ()> {
        Box::pin(async {})
    }
}
