//! What an await inside a placement lets happen, where Go holds a lock instead.
#![expect(
    clippy::disallowed_methods,
    reason = "test code exercises runtime and filesystem primitives directly"
)]
#![expect(clippy::unwrap_used, reason = "integration test helpers")]

use std::future::poll_fn;
use std::sync::Arc;
use std::task::Poll;

use attn_harness::harness::{Signals, TurnStarts, Voice};
use attn_rt::{CancelCtx, clock};
use attn_session_monitor::*;
use support::world::{Gate, HUB, Session, session};

mod support;

fn mail(key: &str) -> Delivery {
    Delivery::inbox_ring(key, key, Placement::WhenPromptReady, Voice::Attn)
}

fn place(monitor: &Arc<Monitor>, delivery: Delivery) -> tokio::task::JoinHandle<Attempt> {
    let monitor = monitor.clone();
    tokio::spawn(async move { monitor.place(&CancelCtx::background(), delivery).await })
}

async fn waits<T>(work: &mut (impl Future<Output = T> + Unpin)) -> bool {
    poll_fn(|cx| Poll::Ready(std::pin::Pin::new(&mut *work).poll(cx).is_pending())).await
}

#[tokio::test(flavor = "multi_thread")]
async fn the_user_types_only_after_the_enter_of_a_text_on_a_lane_that_was_reset() {
    let Session { world, monitor, .. } = session(Policy::default()).await;
    let (paste, enter) = (Gate::new(), Gate::new());
    *world.paste.lock() = Some(paste.clone());
    *world.enter.lock() = Some(enter.clone());
    let placing = place(&monitor, mail("mail"));
    paste.reached().await;
    monitor.reset_input().await;
    paste.open();
    enter.reached().await;

    let ctx = CancelCtx::background();
    let mut typing = Box::pin(monitor.write_input(&ctx, "terminal", b"x", "user"));
    assert!(waits(&mut typing).await, "the user typed into attn's text");
    enter.open();
    typing.await.unwrap();
    placing.await.unwrap();
    assert_eq!(*world.typed.lock(), ["mail", "\r", "x"]);
}

/// Two texts, the second on the lane that replaced the first's. The second is asked for before the first is pasted, or while
/// the first waits for its Enter.
async fn a_second_text_waits_for_the_enter_of_the_first(asked_before_the_paste: bool) {
    let Session { world, monitor, .. } = session(Policy::default()).await;
    let (paste, enter, live) = (Gate::new(), Gate::new(), Gate::new());
    *world.paste.lock() = Some(paste.clone());
    *world.enter.lock() = Some(enter.clone());
    let first = place(&monitor, mail("first"));
    paste.reached().await;
    monitor.reset_input().await;
    monitor.set_terminals(
        "",
        vec![
            attn_harness::harness::TerminalID::new("terminal"),
            attn_harness::harness::TerminalID::new("other"),
        ],
    );
    *world.live.lock() = Some(live.clone());

    let ctx = CancelCtx::background();
    let mut second = Box::pin(monitor.place(&ctx, mail("second")));
    if asked_before_the_paste {
        assert!(waits(&mut second).await);
        assert_eq!(
            live.waiting(),
            0,
            "a second placement began beside the first"
        );
    }
    paste.open();
    enter.reached().await;
    live.open();
    live.open();
    assert!(waits(&mut second).await);
    assert_eq!(paste.waiting(), 0, "a text pasted into the one before it");
    assert_eq!(*world.offered.lock(), ["first"]);

    paste.open();
    enter.open();
    enter.open();
    assert_eq!(second.await.stage, Stage::Placed);
    assert_eq!(first.await.unwrap().stage, Stage::Placed);
    assert_eq!(*world.typed.lock(), ["first", "\r", "second", "\r"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_text_on_a_fresh_lane_waits_for_the_enter_on_the_lane_before_it() {
    a_second_text_waits_for_the_enter_of_the_first(false).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_text_asked_for_on_a_fresh_lane_before_the_paste_waits_for_that_enter_too() {
    a_second_text_waits_for_the_enter_of_the_first(true).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_text_waits_while_the_user_types_unless_it_may_go_over_what_they_type() {
    let Session { world, monitor, .. } = session(Policy::default()).await;
    *world.typed_at.lock() = Some(clock::process().monotonic());
    let typing = place(&monitor, mail("mail")).await.unwrap();
    assert_eq!(typing.stage, Stage::Deferred);
    assert!(matches!(typing.err, Some(InputError::UserTyping(Some(_)))));
    assert!(world.typed.lock().is_empty(), "attn typed over the user");

    let mut answer = mail("answer");
    answer.allow_user_composer = true;
    assert_eq!(place(&monitor, answer).await.unwrap().stage, Stage::Placed);
    let hub = HUB.get().unwrap();
    hub.command("advance 30s", "advanced 30s");
    let quiet = place(&monitor, mail("mail")).await.unwrap();
    assert_eq!(quiet.stage, Stage::Placed);
    assert_eq!(*world.typed.lock(), ["answer", "\r", "mail", "\r"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_text_cannot_end_its_own_paste_or_press_a_key() {
    let Session { world, monitor, .. } = session(Policy::default()).await;
    let mut hostile = mail("mail");
    hostile.text = "one\x1b[201~\r\x03\ttwo\n\u{9b}201~three\x7f".into();
    let placed = place(&monitor, hostile).await.unwrap();
    assert_eq!(placed.stage, Stage::Placed);
    assert_eq!(*world.typed.lock(), ["one[201~\r\ttwo\n201~three", "\r"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_run_that_starts_before_the_enter_is_the_run_of_the_mail() {
    let quiet = Policy {
        quiet_notifications: true,
        ..Policy::default()
    };
    let Session { world, monitor, .. } = session(quiet).await;
    let enter = Gate::new();
    *world.enter.lock() = Some(enter.clone());
    let placing = place(&monitor, mail("mail"));
    enter.reached().await;
    monitor.observe_prompt_submitted(None).await;
    enter.open();
    assert_eq!(placing.await.unwrap().stage, Stage::Placed);
    assert!(monitor.snapshot().notification_run);
}

/// A session that asks which of its terminals is live, and the gate where it asks.
async fn session_of_two_terminals(policy: Policy) -> (Session, Arc<Gate>) {
    let session = session(policy).await;
    let terminals = vec![
        attn_harness::harness::TerminalID::new("terminal"),
        attn_harness::harness::TerminalID::new("other"),
    ];
    session.monitor.set_terminals("", terminals);
    let live = Gate::new();
    *session.world.live.lock() = Some(live.clone());
    (session, live)
}

#[tokio::test(flavor = "multi_thread")]
async fn a_delivery_is_not_offered_to_the_harness_once_its_run_has_ended() {
    let (Session { world, monitor, .. }, live) = session_of_two_terminals(Policy::default()).await;
    monitor.begin_run("plugin", "first", "").await;
    let mut delivery = mail("mail");
    delivery.expected_driver_run = "first".into();
    let placing = place(&monitor, delivery);
    live.reached().await;
    monitor.begin_run("plugin", "second", "").await;
    live.open();
    assert_eq!(placing.await.unwrap().stage, Stage::Failed);
    assert!(world.offered.lock().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_delivery_waits_for_a_question_asked_before_it_is_offered() {
    let (Session { world, monitor, .. }, live) = session_of_two_terminals(Policy::default()).await;
    let placing = place(&monitor, mail("mail"));
    live.reached().await;
    let asks = Change::new(
        attn_protocol::SessionState::PendingApproval,
        Cause::LiveSignal,
    );
    monitor.apply_state(asks).await;
    live.open();
    live.open();
    let attempt = placing.await.unwrap();
    assert_eq!(attempt.stage, Stage::Deferred);
    assert_eq!(attempt.err, Some(InputError::BlockedByApproval));
    assert!(world.offered.lock().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_delivery_types_nothing_into_a_harness_that_starts_again() {
    let reports_turns = Policy {
        signals: Signals {
            turn_starts: TurnStarts::Reported,
            ..Signals::default()
        },
        ..Policy::default()
    };
    let (Session { world, monitor, .. }, live) = session_of_two_terminals(reports_turns).await;
    let placing = place(&monitor, mail("mail"));
    live.reached().await;
    live.open();
    live.reached().await;
    monitor.harness_starting("claude").await;
    live.open();
    let attempt = placing.await.unwrap();
    assert_eq!(attempt.stage, Stage::Deferred);
    assert_eq!(attempt.err, Some(InputError::HarnessStarting));
    assert!(world.typed.lock().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_delivery_types_nothing_once_its_run_has_ended() {
    let (Session { world, monitor, .. }, live) = session_of_two_terminals(Policy::default()).await;
    monitor.begin_run("plugin", "first", "").await;
    let mut delivery = mail("mail");
    delivery.expected_driver_run = "first".into();
    let placing = place(&monitor, delivery);
    live.reached().await;
    live.open();
    live.reached().await;
    monitor.begin_run("plugin", "second", "").await;
    live.open();
    assert_eq!(placing.await.unwrap().stage, Stage::Failed);
    assert!(world.typed.lock().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_delivery_whose_steer_was_refused_keeps_the_lane_and_then_lets_the_monitor_go() {
    let Session {
        world,
        registry,
        monitor,
        ..
    } = session(Policy::default()).await;
    monitor
        .apply_state(Change::new(
            attn_protocol::SessionState::Working,
            Cause::LiveSignal,
        ))
        .await;
    let hub = HUB.get().unwrap();
    hub.command("fire run-overtime", "fired run-overtime");
    assert!(monitor.snapshot().overtime.began());
    *world.refuses_steers.lock() = true;
    let paste = Gate::new();
    *world.paste.lock() = Some(paste.clone());
    let boundary = |key| Delivery::inbox_ring(key, key, Placement::AtTurnBoundary, Voice::Attn);
    let first = place(&monitor, boundary("first"));
    paste.reached().await;
    let ctx = CancelCtx::background();
    let mut second = Box::pin(monitor.place(&ctx, boundary("second")));
    assert!(waits(&mut second).await);
    assert_eq!(paste.waiting(), 0, "two texts at once");
    paste.open();
    assert_eq!(first.await.unwrap().stage, Stage::Placed);
    *world.paste.lock() = None;
    assert_eq!(second.await.stage, Stage::Placed);
    assert_eq!(*world.typed.lock(), ["first", "\r", "second", "\r"]);

    monitor.forget().await;
    let kept = Arc::downgrade(&monitor);
    drop((monitor, registry));
    assert!(
        kept.upgrade().is_none(),
        "the refused steer kept the monitor"
    );
}
