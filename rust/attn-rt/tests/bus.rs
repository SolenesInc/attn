#![expect(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    reason = "test code exercises runtime and filesystem primitives directly"
)]
#![expect(clippy::unwrap_used, reason = "integration test helpers")]

mod world;

use std::sync::Arc;
use std::time::{Duration, SystemTime};

use attn_rt::bus::{
    self, Bus, DEFAULT_RETENTION, Event, EventLog, Filter, Handled, Options, PreDrain, Status,
};
use attn_rt::snapshots::Snapshots;
use attn_rt::{Database, Lifetime};
use parking_lot::Mutex;
use tokio::sync::mpsc;
use tokio::sync::oneshot;
use world::{World, fire, settled, soon, still_clock};

const DAY: Duration = Duration::from_secs(24 * 60 * 60);

/// Serializes tests that fire the process-wide delivery timer or depend on it staying armed.
static DELIVERY_CLOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// One life of the log's process.
struct Life {
    db: Arc<Database>,
    bus: Arc<Bus>,
    said: tokio::sync::Mutex<mpsc::UnboundedReceiver<String>>,
}

impl Life {
    async fn begin(world: &World) -> Life {
        let db = world.open();
        let (say, said) = mpsc::unbounded_channel();
        let options = Options {
            log: EventLog::new(db.clone(), Box::new(|_| Ok(()))),
            logf: Arc::new(move |line| {
                let _ = say.send(line);
            }),
            clock: still_clock(),
            retention: DEFAULT_RETENTION,
            pin_alarm_age: Some(DAY),
            compactable: &["title.changed"],
            leaves_once_read: &["text.added"],
        };
        let bus = Bus::new(options).await;
        Life {
            db,
            bus,
            said: said.into(),
        }
    }

    async fn publish(&self, name: &str, subject: &str) {
        let events = vec![Event::new(name, subject)];
        self.bus.publish(events).await.unwrap();
    }

    /// What a store write does: the event commits with the write's own rows, and nobody has been told yet.
    async fn commit(&self, name: &str, subject: &str, at: SystemTime) {
        let events = [Event::new(name, subject)];
        self.db
            .write(move |tx| Ok::<_, attn_rt::db::DbError>(bus::log::append(tx, &events, at)?))
            .await
            .unwrap();
    }

    /// A consumer that sends the subject of each event it is handed.
    async fn consumer(&self, name: &str, pattern: &str) -> Handed {
        let (hand, handed) = mpsc::unbounded_channel();
        self.bus
            .register(name, [pattern].into(), move |_, event| {
                hand.send(event.subject).unwrap();
                async { Handled::Done }
            })
            .await
            .unwrap();
        Handed(handed)
    }

    /// Waits for the log to say it.
    async fn says(&self, what: &str) {
        let mut said = self.said.lock().await;
        let saying = async { while !said.recv().await.unwrap().contains(what) {} };
        soon(what, saying).await;
    }

    async fn status(&self) -> Status {
        self.bus.status().await.unwrap()
    }

    async fn stop(&self) {
        self.bus.stop().await;
        self.db.close().await;
    }
}

struct Handed(mpsc::UnboundedReceiver<String>);

impl Handed {
    async fn next(&mut self) -> String {
        soon("an event to be handed over", self.0.recv())
            .await
            .unwrap()
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn an_event_committed_but_not_announced_reaches_its_consumer_once_after_the_restart() {
    let world = World::new();
    let first = Life::begin(&world).await;
    let _registered = first.consumer("saver", "setting.*").await;
    first.bus.start().await.unwrap();
    first
        .commit("setting.changed", "theme", SystemTime::now())
        .await;
    first.stop().await;

    let second = Life::begin(&world).await;
    let mut handed = second.consumer("saver", "setting.*").await;
    second.bus.start().await.unwrap();
    assert_eq!(handed.next().await, "theme");
    second.publish("setting.changed", "font").await;
    assert_eq!(handed.next().await, "font");
    second.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn listeners_hear_every_event_in_log_order_before_its_writer_goes_on() {
    let world = World::new();
    let life = Arc::new(Life::begin(&world).await);
    let heard = Arc::new(Mutex::new(Vec::new()));
    let hearing = heard.clone();
    let _listening = life.bus.subscribe(Filter::all(), move |event| {
        hearing.lock().push((event.seq, event.subject.clone()));
        async {}
    });
    let writers = (0..8).map(|writer| {
        let (life, heard) = (life.clone(), heard.clone());
        tokio::spawn(async move {
            for n in 0..20 {
                let subject = format!("{writer}/{n}");
                if writer % 2 == 0 {
                    life.publish("note.added", &subject).await;
                } else {
                    life.commit("note.added", &subject, SystemTime::now()).await;
                    life.bus.announce().await;
                }
                assert!(heard.lock().iter().any(|(_, told)| *told == subject));
            }
        })
    });
    for writer in writers.collect::<Vec<_>>() {
        writer.await.unwrap();
    }
    let seqs: Vec<i64> = heard.lock().iter().map(|(seq, _)| *seq).collect();
    assert_eq!(seqs, (1..=160).collect::<Vec<_>>());
}

#[tokio::test(flavor = "multi_thread")]
async fn an_event_is_told_once_to_everyone_when_its_publisher_leaves_midway() {
    let world = World::new();
    let life = Life::begin(&world).await;
    let mut handed = life.consumer("saver", "note.*").await;
    life.bus.start().await.unwrap();
    let (tell, mut told) = mpsc::unbounded_channel();
    let _first = life.bus.subscribe(Filter::all(), move |event| {
        tell.send(event.subject.clone()).unwrap();
        async {}
    });
    let (slow, mut reached) = mpsc::unbounded_channel();
    let gate = Arc::new(tokio::sync::Semaphore::new(0));
    let opens = gate.clone();
    let _second = life.bus.subscribe(Filter::all(), move |_| {
        slow.send(()).unwrap();
        let gate = gate.clone();
        async move { drop(gate.acquire().await) }
    });
    tokio::select! {
        () = life.publish("note.added", "a") => panic!("it did not wait for the slow listener"),
        at = soon("the slow listener", reached.recv()) => at.unwrap(),
    }
    opens.add_permits(1);
    assert_eq!(handed.next().await, "a");
    life.publish("note.added", "b").await;
    assert_eq!(handed.next().await, "b");
    assert_eq!(told.recv().await.unwrap(), "a");
    assert_eq!(told.recv().await.unwrap(), "b");
    life.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_state_sent_in_the_order_of_the_bus_goes_out_though_the_publisher_that_led_to_it_leaves()
{
    let world = World::new();
    let life = Life::begin(&world).await;
    let sending = Lifetime::new();
    let snapshots = Arc::new(Snapshots::new(sending.clone()));
    let (say, mut said) = mpsc::unbounded_channel();
    let (slow, mut reached) = mpsc::unbounded_channel();
    let gate = Arc::new(tokio::sync::Semaphore::new(0));
    let (opens, states, bus) = (gate.clone(), snapshots.clone(), life.bus.clone());
    let _listening = life.bus.subscribe(Filter::all(), move |event| {
        slow.send(()).unwrap();
        let (gate, states) = (gate.clone(), states.clone());
        let (bus, say) = (bus.clone(), say.clone());
        async move {
            drop(gate.acquire().await);
            let state = move || async move {
                let send = async { say.send(event.subject.clone()).unwrap() };
                bus.in_order(send).await;
            };
            let asks = states.send("list", state);
            states.coalesce_unawaited(asks).await;
        }
    });
    tokio::select! {
        () = snapshots.coalesce(life.publish("note.added", "a")) => panic!("it did not wait for the slow listener"),
        at = soon("the slow listener", reached.recv()) => at.unwrap(),
    }
    opens.add_permits(1);
    assert_eq!(soon("the state", said.recv()).await.unwrap(), "a");
    snapshots.coalesce(life.publish("note.added", "b")).await;
    assert_eq!(soon("the next state", said.recv()).await.unwrap(), "b");
    sending.end();
    sending.wait(|_| {}).await;
    life.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_failing_consumer_shows_why_and_is_handed_the_same_event_again() {
    let _clock = DELIVERY_CLOCK.lock().await;
    let world = World::new();
    let life = Life::begin(&world).await;
    let (tried, mut tries) = mpsc::unbounded_channel();
    let refusals = Arc::new(Mutex::new(vec![Handled::Retry(
        "the disk is full".to_string(),
    )]));
    life.bus
        .register("saver", ["note.*"].into(), move |_, event| {
            tried.send(event.subject).unwrap();
            let refusal = refusals.lock().pop();
            async move { refusal.unwrap_or(Handled::Done) }
        })
        .await
        .unwrap();
    let mut other = life.consumer("other", "note.*").await;
    life.bus.start().await.unwrap();
    life.publish("note.added", "a").await;
    assert_eq!(soon("the first try", tries.recv()).await.unwrap(), "a");
    assert_eq!(other.next().await, "a");
    life.says("bus: consumer saver stalled at seq 1").await;
    let status = life.status().await;
    let saver = status.consumers.iter().find(|c| c.name == "saver").unwrap();
    assert_eq!(
        saver.stalled,
        "handling note.added (seq 1): the disk is full"
    );
    assert!(
        status.health.iter().any(|h| {
            h.level == bus::ERROR
                && h.kind == "consumer_stalled"
                && h.subject == "saver"
                && h.message.contains("the disk is full")
        }),
        "{:?}",
        status.health
    );
    life.publish("note.added", "b").await;
    assert_eq!(other.next().await, "b");
    fire("bus-deliver:saver");
    assert_eq!(soon("the second try", tries.recv()).await.unwrap(), "a");
    assert_eq!(soon("the next event", tries.recv()).await.unwrap(), "b");
    life.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_disabled_consumer_is_handed_nothing_and_catches_up_once_enabled() {
    let world = World::new();
    let life = Life::begin(&world).await;
    let mut handed = life.consumer("saver", "note.*").await;
    let mut other = life.consumer("other", "note.*").await;
    life.bus.start().await.unwrap();
    let log = life.bus.log();
    log.set_consumer_enabled("saver", false, SystemTime::now())
        .await
        .unwrap();
    life.publish("note.added", "a").await;
    assert_eq!(other.next().await, "a");
    settled().await;
    assert!(handed.0.is_empty());
    log.set_consumer_enabled("saver", true, SystemTime::now())
        .await
        .unwrap();
    life.bus.wake("saver").await;
    assert_eq!(handed.next().await, "a");
    life.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn trimming_waits_for_enabled_consumers_and_a_consumer_it_passed_goes_on_at_the_head() {
    let world = World::new();
    let first = Life::begin(&world).await;
    let _registered = first.consumer("saver", "note.*").await;
    first.bus.start().await.unwrap();
    first.stop().await;

    let second = Life::begin(&world).await;
    let old = SystemTime::now() - DEFAULT_RETENTION - DAY;
    second.commit("note.added", "old", old).await;
    second.commit("note.added", "new", SystemTime::now()).await;
    assert_eq!(second.bus.trim().await, (0, Ok(())));
    let pins = second.bus.pins().await.unwrap();
    assert_eq!(
        pins.iter().map(|pin| &pin.consumer[..]).collect::<Vec<_>>(),
        ["saver"]
    );
    let log = second.bus.log();
    log.set_consumer_enabled("saver", false, SystemTime::now())
        .await
        .unwrap();
    assert_eq!(second.bus.trim().await, (1, Ok(())));
    log.set_consumer_enabled("saver", true, SystemTime::now())
        .await
        .unwrap();
    second.stop().await;

    let third = Life::begin(&world).await;
    let mut handed = third.consumer("saver", "note.*").await;
    third.bus.start().await.unwrap();
    third
        .says("bus: consumer saver resumed at head 2; 1 event(s) were trimmed before its cursor 0")
        .await;
    third.publish("note.added", "newest").await;
    assert_eq!(handed.next().await, "newest");
    third.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_event_that_leaves_once_read_waits_for_every_enabled_consumer() {
    let world = World::new();
    let first = Life::begin(&world).await;
    let _registered = first.consumer("slow", "text.*").await;
    let mut quick = first.consumer("quick", "text.*").await;
    first.bus.start().await.unwrap();
    first.publish("text.added", "a").await;
    assert_eq!(quick.next().await, "a");
    first.stop().await;

    let second = Life::begin(&world).await;
    second.commit("text.added", "b", SystemTime::now()).await;
    second.commit("note.added", "c", SystemTime::now()).await;
    let log = second.bus.log();
    log.set_cursor("quick", 3, SystemTime::now()).await.unwrap();
    log.set_cursor("slow", 1, SystemTime::now()).await.unwrap();
    let left = async || {
        let events = log.since(0, 10).await.unwrap();
        events
            .into_iter()
            .map(|event| event.subject)
            .collect::<Vec<_>>()
    };
    assert_eq!(second.bus.trim().await, (1, Ok(())));
    assert_eq!(left().await, ["b", "c"]);
    log.set_consumer_enabled("slow", false, SystemTime::now())
        .await
        .unwrap();
    assert_eq!(second.bus.trim().await, (1, Ok(())));
    assert_eq!(left().await, ["c"]);
    second.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn compaction_keeps_the_newest_event_about_each_subject() {
    let world = World::new();
    let life = Life::begin(&world).await;
    for (name, subject) in [
        ("title.changed", "a"),
        ("title.changed", "b"),
        ("note.added", "a"),
        ("title.changed", "a"),
        ("note.added", "a"),
    ] {
        life.publish(name, subject).await;
    }
    assert_eq!(life.bus.trim().await, (1, Ok(())));
    let left = life.bus.log().since(0, 10).await.unwrap();
    let seqs: Vec<i64> = left.iter().map(|event| event.seq).collect();
    assert_eq!(seqs, [2, 3, 4, 5]);
    life.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_hold_keeps_an_event_and_all_after_it_until_it_is_released_and_announced() {
    let world = World::new();
    let life = Life::begin(&world).await;
    let mut handed = life.consumer("saver", "note.*").await;
    let heard = Arc::new(Mutex::new(Vec::new()));
    let hearing = heard.clone();
    let _listening = life.bus.subscribe(Filter::all(), move |event| {
        hearing.lock().push(event.subject.clone());
        async {}
    });
    life.bus.start().await.unwrap();
    let hold = life.bus.hold(2).unwrap();
    for subject in ["a", "b", "c"] {
        life.publish("note.added", subject).await;
    }
    assert_eq!(handed.next().await, "a");
    assert_eq!(*heard.lock(), ["a"]);
    assert!(handed.0.is_empty());
    assert!(hold.release());
    life.bus.announce().await;
    assert_eq!(*heard.lock(), ["a", "b", "c"]);
    assert_eq!(handed.next().await, "b");
    assert_eq!(handed.next().await, "c");
    life.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_dropped_cancelled_or_panicked_hold_unblocks_announce_and_release_after_stop_is_false() {
    let world = World::new();
    let life = Life::begin(&world).await;
    let mut handed = life.consumer("saver", "note.*").await;
    let heard = Arc::new(Mutex::new(Vec::new()));
    let hearing = heard.clone();
    let _listening = life.bus.subscribe(Filter::all(), move |event| {
        hearing.lock().push(event.subject.clone());
        async {}
    });
    life.bus.start().await.unwrap();
    assert!(life.bus.hold(0).is_none());

    let direct = life.bus.hold(2).unwrap();
    life.publish("note.added", "a").await;
    life.publish("note.added", "b").await;
    assert_eq!(handed.next().await, "a");
    assert_eq!(*heard.lock(), ["a"]);
    assert!(handed.0.is_empty());
    drop(direct);
    life.bus.announce().await;
    assert_eq!(*heard.lock(), ["a", "b"]);
    assert_eq!(handed.next().await, "b");

    let cancelled_hold = life.bus.hold(3).unwrap();
    let (holding, held) = oneshot::channel();
    let cancelled = tokio::spawn(async move {
        let _hold = cancelled_hold;
        holding.send(()).unwrap();
        std::future::pending::<()>().await;
    });
    soon("the task to own the bus hold", held).await.unwrap();
    life.publish("note.added", "c").await;
    life.bus.announce().await;
    assert_eq!(*heard.lock(), ["a", "b"]);
    assert!(handed.0.is_empty());
    cancelled.abort();
    assert!(cancelled.await.unwrap_err().is_cancelled());
    life.bus.announce().await;
    assert_eq!(*heard.lock(), ["a", "b", "c"]);
    assert_eq!(handed.next().await, "c");

    let panicked_hold = life.bus.hold(4).unwrap();
    life.publish("note.added", "d").await;
    life.bus.announce().await;
    assert_eq!(*heard.lock(), ["a", "b", "c"]);
    assert!(handed.0.is_empty());
    let panicked = tokio::spawn(async move {
        let _hold = panicked_hold;
        panic!("task holding bus panicked");
    })
    .await;
    assert!(panicked.unwrap_err().is_panic());
    life.bus.announce().await;
    assert_eq!(*heard.lock(), ["a", "b", "c", "d"]);
    assert_eq!(handed.next().await, "d");

    let explicit = life.bus.hold(5).unwrap();
    let across_stop = life.bus.hold(6).unwrap();
    let dropped_after_stop = life.bus.hold(7).unwrap();
    life.publish("note.added", "e").await;
    life.publish("note.added", "f").await;
    assert_eq!(*heard.lock(), ["a", "b", "c", "d"]);
    assert!(explicit.release());
    life.bus.announce().await;
    assert_eq!(*heard.lock(), ["a", "b", "c", "d", "e"]);
    assert_eq!(handed.next().await, "e");
    assert!(handed.0.is_empty());

    life.stop().await;
    assert!(!across_stop.release());
    drop(dropped_after_stop);
    assert!(life.bus.hold(8).is_none());
}

#[tokio::test(flavor = "multi_thread")]
async fn unregistering_waits_for_the_event_in_hand_and_forgets_the_place_in_the_log() {
    let world = World::new();
    let life = Life::begin(&world).await;
    let (entered, entering) = oneshot::channel();
    let (finish, finished) = oneshot::channel::<()>();
    let once = Arc::new(Mutex::new(Some((entered, finished))));
    life.bus
        .register("saver", ["note.*"].into(), move |_, _| {
            let first = once.lock().take();
            async move {
                if let Some((entered, finished)) = first {
                    entered.send(()).unwrap();
                    finished.await.unwrap();
                }
                Handled::Done
            }
        })
        .await
        .unwrap();
    life.bus.start().await.unwrap();
    life.publish("note.added", "a").await;
    soon("the handler to begin", entering).await.unwrap();
    let leaving = life.bus.unregister("saver");
    tokio::pin!(leaving);
    tokio::select! {
        biased;
        _ = &mut leaving => panic!("unregistered while its handler ran"),
        () = std::future::ready(()) => {}
    }
    let again = life
        .bus
        .register("saver", ["note.*"].into(), |_, _| async { Handled::Done })
        .await;
    assert_eq!(
        again.unwrap_err().to_string(),
        "bus: consumer saver is being unregistered; retry once it is gone"
    );
    finish.send(()).unwrap();
    soon("the unregistering", leaving).await.unwrap();
    assert!(life.status().await.consumers.is_empty());
    life.publish("note.added", "b").await;
    let mut handed = life.consumer("saver", "note.*").await;
    life.publish("note.added", "c").await;
    assert_eq!(handed.next().await, "c");
    life.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_consumer_that_refuses_a_gap_keeps_its_place_and_shows_why() {
    let _clock = DELIVERY_CLOCK.lock().await;
    let world = World::new();
    let first = Life::begin(&world).await;
    let _registered = first.consumer("bells", "note.*").await;
    first.bus.start().await.unwrap();
    first.stop().await;

    let second = Life::begin(&world).await;
    let old = SystemTime::now() - DEFAULT_RETENTION - DAY;
    second.commit("note.added", "old", old).await;
    second.commit("note.added", "new", SystemTime::now()).await;
    let log = second.bus.log();
    log.set_consumer_enabled("bells", false, SystemTime::now())
        .await
        .unwrap();
    assert_eq!(second.bus.trim().await, (1, Ok(())));
    log.set_consumer_enabled("bells", true, SystemTime::now())
        .await
        .unwrap();
    let (asked, mut asking) = mpsc::unbounded_channel();
    let refusing = move |_, _, gap: Option<bus::Gap>| {
        asked.send(gap).unwrap();
        async { PreDrain::Retry("history is missing".to_string()) }
    };
    let handler = |_, _| async { panic!("handed an event after a refused gap") };
    second
        .bus
        .register_with_pre_drain("bells", ["note.*"].into(), refusing, handler)
        .await
        .unwrap();
    second.bus.start().await.unwrap();
    let gap = soon("the question about the gap", asking.recv()).await;
    let gap = gap.unwrap().unwrap();
    assert_eq!(
        (gap.cursor, gap.earliest, gap.head, gap.missed),
        (0, 2, 2, 1)
    );
    second.stop().await;

    let third = Life::begin(&world).await;
    assert_eq!(third.status().await.consumers[0].cursor, 0);
    third.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_halted_consumer_stops_retrying_surfaces_in_status_and_resumes_on_wake() {
    let _clock = DELIVERY_CLOCK.lock().await;
    let world = World::new();
    let life = Life::begin(&world).await;
    let (tried, mut tries) = mpsc::unbounded_channel();
    let outcomes = Arc::new(Mutex::new(vec![Handled::Halt("bad payload".to_string())]));
    life.bus
        .register("saver", ["note.*"].into(), move |_, event| {
            tried.send(event.subject).unwrap();
            let outcome = outcomes.lock().pop();
            async move { outcome.unwrap_or(Handled::Done) }
        })
        .await
        .unwrap();
    let mut other = life.consumer("other", "note.*").await;
    life.bus.start().await.unwrap();
    life.publish("note.added", "a").await;
    assert_eq!(soon("the first try", tries.recv()).await.unwrap(), "a");
    assert_eq!(other.next().await, "a");
    life.says("bus: consumer saver halted at seq 1: handling note.added (seq 1): bad payload")
        .await;
    settled().await;

    let status = life.status().await;
    let saver = status.consumers.iter().find(|c| c.name == "saver").unwrap();
    assert_eq!(saver.halted, "handling note.added (seq 1): bad payload");
    assert!(saver.stalled.is_empty(), "stalled={:?}", saver.stalled);
    assert!(
        status.health.iter().any(|h| {
            h.level == bus::ERROR
                && h.kind == "consumer_halted"
                && h.subject == "saver"
                && h.message.contains("bad payload")
        }),
        "{:?}",
        status.health
    );

    fire("bus-deliver:saver");
    life.publish("note.added", "b").await;
    assert_eq!(other.next().await, "b");
    settled().await;
    assert!(
        tries.is_empty(),
        "a halted consumer must not retry on timer fire or new events"
    );

    life.bus.wake("saver").await;
    assert_eq!(
        soon("the resumed first event", tries.recv()).await.unwrap(),
        "a"
    );
    assert_eq!(
        soon("the resumed next event", tries.recv()).await.unwrap(),
        "b"
    );
    settled().await;

    let recovered = life.status().await;
    let saver = recovered
        .consumers
        .iter()
        .find(|c| c.name == "saver")
        .unwrap();
    assert!(saver.halted.is_empty(), "halted={:?}", saver.halted);
    assert!(saver.stalled.is_empty(), "stalled={:?}", saver.stalled);
    assert!(
        !recovered
            .health
            .iter()
            .any(|h| h.subject == "saver" && h.level == bus::ERROR),
        "{:?}",
        recovered.health
    );
    life.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn pre_drain_advance_to_head_logs_the_gap_and_delivers_later_events() {
    let world = World::new();
    let first = Life::begin(&world).await;
    let _registered = first.consumer("bells", "note.*").await;
    first.bus.start().await.unwrap();
    first.stop().await;

    let second = Life::begin(&world).await;
    let old = SystemTime::now() - DEFAULT_RETENTION - DAY;
    second.commit("note.added", "old", old).await;
    second.commit("note.added", "new", SystemTime::now()).await;
    let log = second.bus.log();
    log.set_consumer_enabled("bells", false, SystemTime::now())
        .await
        .unwrap();
    assert_eq!(second.bus.trim().await, (1, Ok(())));
    log.set_consumer_enabled("bells", true, SystemTime::now())
        .await
        .unwrap();
    let (asked, mut asking) = mpsc::unbounded_channel();
    let (hand, mut handed) = mpsc::unbounded_channel();
    let pre_drain = move |_, _, gap: Option<bus::Gap>| {
        asked.send(gap).unwrap();
        async { PreDrain::AdvanceToHead }
    };
    let handler = move |_, event: Event| {
        hand.send(event.subject).unwrap();
        async { Handled::Done }
    };
    second
        .bus
        .register_with_pre_drain("bells", ["note.*"].into(), pre_drain, handler)
        .await
        .unwrap();
    second.bus.start().await.unwrap();
    let gap = soon("the gap before draining", asking.recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        (gap.cursor, gap.earliest, gap.head, gap.missed),
        (0, 2, 2, 1)
    );
    second
        .says("bus: consumer bells resumed at head 2; 1 event(s) were trimmed before its cursor 0")
        .await;
    settled().await;
    let status = second.status().await;
    let bells = status.consumers.iter().find(|c| c.name == "bells").unwrap();
    assert_eq!(bells.cursor, 2);
    assert!(bells.stalled.is_empty());
    assert!(bells.halted.is_empty());

    second.publish("note.added", "newest").await;
    assert_eq!(
        soon("a no-gap pre-drain call", asking.recv())
            .await
            .unwrap(),
        None
    );
    assert_eq!(
        soon("the event after the gap", handed.recv())
            .await
            .unwrap(),
        "newest"
    );
    second.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn pre_drain_halt_stops_retrying_and_surfaces_in_status() {
    let _clock = DELIVERY_CLOCK.lock().await;
    let world = World::new();
    let first = Life::begin(&world).await;
    let _registered = first.consumer("bells", "note.*").await;
    first.bus.start().await.unwrap();
    first.stop().await;

    let second = Life::begin(&world).await;
    let old = SystemTime::now() - DEFAULT_RETENTION - DAY;
    second.commit("note.added", "old", old).await;
    second.commit("note.added", "new", SystemTime::now()).await;
    let log = second.bus.log();
    log.set_consumer_enabled("bells", false, SystemTime::now())
        .await
        .unwrap();
    assert_eq!(second.bus.trim().await, (1, Ok(())));
    log.set_consumer_enabled("bells", true, SystemTime::now())
        .await
        .unwrap();
    let (asked, mut asking) = mpsc::unbounded_channel();
    let (hand, mut handed) = mpsc::unbounded_channel();
    let decisions = Arc::new(Mutex::new(vec![PreDrain::Halt(
        "schema mismatch".to_string(),
    )]));
    let pre_drain = move |_, _, gap: Option<bus::Gap>| {
        asked.send(gap).unwrap();
        let decision = decisions.lock().pop();
        async move { decision.unwrap_or(PreDrain::AdvanceToHead) }
    };
    let handler = move |_, event: Event| {
        hand.send(event.subject).unwrap();
        async { Handled::Done }
    };
    second
        .bus
        .register_with_pre_drain("bells", ["note.*"].into(), pre_drain, handler)
        .await
        .unwrap();
    let mut other = second.consumer("other", "note.*").await;
    second.bus.start().await.unwrap();
    assert!(
        soon("the halted pre-drain check", asking.recv())
            .await
            .unwrap()
            .is_some()
    );
    second
        .says("bus: consumer bells halted at seq 1: before draining: schema mismatch")
        .await;
    settled().await;

    let status = second.status().await;
    let bells = status.consumers.iter().find(|c| c.name == "bells").unwrap();
    assert_eq!(bells.cursor, 0);
    assert_eq!(bells.halted, "before draining: schema mismatch");
    assert!(bells.stalled.is_empty());
    assert!(
        status.health.iter().any(|h| {
            h.level == bus::ERROR
                && h.kind == "consumer_halted"
                && h.subject == "bells"
                && h.message.contains("schema mismatch")
        }),
        "{:?}",
        status.health
    );

    fire("bus-deliver:bells");
    second.publish("note.added", "later").await;
    assert_eq!(other.next().await, "later");
    settled().await;
    assert!(asking.is_empty(), "a halted pre-drain must not retry");
    assert!(
        handed.is_empty(),
        "a halted consumer must not handle events"
    );

    second.bus.wake("bells").await;
    assert!(
        soon("the resumed pre-drain check", asking.recv())
            .await
            .unwrap()
            .is_some()
    );
    second
        .says("bus: consumer bells resumed at head 3; 1 event(s) were trimmed before its cursor 0")
        .await;
    settled().await;

    second.publish("note.added", "after-wake").await;
    assert_eq!(
        soon("the event after wake", handed.recv()).await.unwrap(),
        "after-wake"
    );
    second.stop().await;
}
