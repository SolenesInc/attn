#![expect(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    reason = "test code exercises runtime and filesystem primitives directly"
)]
#![expect(clippy::unwrap_used, reason = "integration test helpers")]

#[expect(
    dead_code,
    reason = "shared test world includes helpers used by other integration tests"
)]
mod world;

use attn_machine::courier::{
    Channel, Couriers, GRACE, GRACE_TIMER, Inflater, Load, MESSAGES_AHEAD, Message, SEND_AHEAD,
    Screen, Source,
};
use attn_rt::{CancelCtx, Lifetime};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{Mutex, mpsc};
use world::{StepClock, soon, step_clock};

/// What a screen got: a message, or the reason of the end.
type Got = Result<Message, String>;

struct Chat {
    couriers: Couriers,
    life: Lifetime,
}

/// The test's side of a source.
struct Feed {
    loads: mpsc::UnboundedSender<Result<Load, String>>,
    /// Ends when the courier gives the source up.
    asked: CancelCtx,
}

impl Feed {
    fn load(&self, text: &str, fresh: bool) {
        let bytes = text.into();
        self.loads.send(Ok(Load { bytes, fresh })).unwrap();
    }
}

impl Chat {
    fn new(clock: &StepClock) -> Chat {
        let life = Lifetime::new();
        let couriers = Couriers::new(life.clone(), clock.clock());
        Chat { couriers, life }
    }

    /// None for the feed when the courier went on with the source that it had.
    async fn carry(
        &self,
        resume: Option<i64>,
    ) -> (Channel, mpsc::UnboundedReceiver<Got>, Option<Feed>) {
        let (told, got) = mpsc::unbounded_channel();
        let ended = told.clone();
        let screen = Screen {
            send: Box::new(move |message| drop(told.send(Ok(message)))),
            end: Box::new(move |reason| drop(ended.send(Err(reason.into())))),
            lost: Box::new(|_| {}),
        };
        let mut feed = None;
        let opened = &mut feed;
        let open = |asked: CancelCtx| {
            let (loads, given) = mpsc::unbounded_channel();
            *opened = Some(Feed { loads, asked });
            let given = Arc::new(Mutex::new(given));
            let source: Source = Box::new(move |ctx| {
                let given = given.clone();
                Box::pin(async move {
                    let next = ctx.wait(async { given.lock().await.recv().await }).await;
                    next.map_or_else(|ended| Err(ended.to_string()), Option::unwrap)
                })
            });
            std::future::ready(Ok(source))
        };
        let channel = self.couriers.carry("chat", resume, screen, open).await;
        (channel.unwrap(), got, feed)
    }

    async fn stop(self) {
        self.life.end();
        soon("the couriers", self.life.wait(|_| {})).await;
    }
}

async fn next(got: &mut mpsc::UnboundedReceiver<Got>) -> Got {
    soon("the courier", got.recv()).await.unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_screen_reads_back_every_load_in_order() {
    let clock = step_clock().await;
    let chat = Chat::new(&clock);
    let (_channel, mut got, feed) = chat.carry(None).await;
    let feed = feed.unwrap();
    let mut noise = 1_u64;
    let mut noise = |bytes: usize| -> String {
        let mut next = || {
            noise = noise
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1);
            char::from(b' ' + (noise >> 58) as u8)
        };
        (0..bytes).map(|_| next()).collect()
    };
    let loads = [
        ("timeline of a chat ".repeat(1000), true),
        ("timeline of a chat, changed".into(), false),
        (String::new(), false),
        (noise(SEND_AHEAD), false),
        ("again a timeline of a chat".into(), true),
        (noise(100), false),
        (noise(9 << 10), false),
        ("the timeline of a chat".into(), false),
    ];
    let mut inflater = Inflater::default();
    for (n, (load, fresh)) in (1..).zip(&loads) {
        feed.load(load, *fresh);
        let message = next(&mut got).await.unwrap();
        assert_eq!((message.n, message.fresh), (n, *fresh));
        let read = inflater.inflate(&message.deflated, *fresh).unwrap();
        assert_eq!(read, load.as_bytes(), "load {n}");
        _channel.ack(n);
    }
    chat.stop().await;
}

/// On paused time a sleep ends once every task waits, so when the courier has sent all that it will.
#[tokio::test(start_paused = true)]
async fn a_screen_that_acknowledges_nothing_gets_so_many_messages_and_no_more() {
    let clock = step_clock().await;
    let chat = Chat::new(&clock);
    let (channel, mut got, feed) = chat.carry(None).await;
    let feed = feed.unwrap();
    for n in 0..=MESSAGES_AHEAD {
        feed.load(&format!("load {n}"), false);
    }
    for _ in 0..MESSAGES_AHEAD {
        next(&mut got).await.unwrap();
    }
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert!(got.try_recv().is_err(), "sent past the limit");
    channel.ack(1);
    assert_eq!(next(&mut got).await.unwrap().n, MESSAGES_AHEAD as i64 + 1);
    chat.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_screen_that_comes_back_goes_on_and_a_courier_nobody_comes_back_to_ends() {
    let mut clock = step_clock().await;
    let chat = Chat::new(&clock);
    let (channel, mut got, feed) = chat.carry(None).await;
    let feed = feed.unwrap();
    for (load, fresh) in [("one", true), ("two", false), ("three", false)] {
        feed.load(load, fresh);
        next(&mut got).await.unwrap();
    }
    channel.ack(1);
    channel.leave();
    assert_eq!(clock.armed(GRACE_TIMER).await, "2m0s");
    clock.advance(GRACE - Duration::from_secs(1)).await;

    let (back, mut got, opened) = chat.carry(Some(2)).await;
    assert!(opened.is_none(), "it opened another source");
    assert_eq!(next(&mut got).await.unwrap().n, 3);
    channel.close();
    drop(channel);
    feed.load("four", false);
    assert_eq!(next(&mut got).await.unwrap().n, 4);
    clock.advance(GRACE).await;
    feed.load("five", false);
    assert_eq!(next(&mut got).await.unwrap().n, 5);

    drop(back);
    clock.armed(GRACE_TIMER).await;
    clock.advance(GRACE).await;
    soon("the source to be given up", feed.asked.done()).await;
    let (_new, _, opened) = chat.carry(Some(5)).await;
    assert!(opened.is_some(), "it went on with a courier that ended");
    chat.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_new_screen_that_kept_nothing_gets_a_courier_of_its_own() {
    let clock = step_clock().await;
    let chat = Chat::new(&clock);
    let (old, mut old_got, feed) = chat.carry(None).await;
    let feed = feed.unwrap();
    feed.load("one", true);
    next(&mut old_got).await.unwrap();
    for resume in [None, Some(7)] {
        let (_new, mut got, opened) = chat.carry(resume).await;
        opened.unwrap().load("first", true);
        assert_eq!(next(&mut got).await.unwrap().n, 1);
    }
    soon("the old source", feed.asked.done()).await;
    old.leave();
    assert!(old_got.try_recv().is_err(), "the old screen got more");
    chat.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_source_that_fails_tells_its_screen_why() {
    let clock = step_clock().await;
    let chat = Chat::new(&clock);
    let (_channel, mut got, feed) = chat.carry(None).await;
    let feed = feed.unwrap();
    feed.load("one", true);
    feed.loads.send(Err("the chat is gone".into())).unwrap();
    next(&mut got).await.unwrap();
    assert_eq!(next(&mut got).await, Err("the chat is gone".into()));
    let (_new, _, opened) = chat.carry(Some(1)).await;
    assert!(opened.is_some());
    chat.stop().await;
}
