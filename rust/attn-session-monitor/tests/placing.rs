//! What an await inside a placement lets happen, where Go holds a lock instead.
#![allow(clippy::disallowed_methods)]

use std::future::poll_fn;
use std::sync::Arc;
use std::task::Poll;
use std::time::Duration;

use attn_harness::harness::Voice;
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

#[tokio::test(flavor = "multi_thread")]
async fn a_text_waits_while_the_user_types_unless_it_may_go_over_what_they_type() {
    let Session { world, monitor, .. } = session(Policy::default()).await;
    let now = clock::process().now();
    *world.typed_at.lock() = Some(now - QUIET_WINDOW + Duration::from_secs(1));
    let typing = place(&monitor, mail("mail")).await.unwrap();
    assert_eq!(typing.stage, Stage::Deferred);
    assert!(matches!(typing.err, Some(InputError::UserTyping(Some(_)))));
    assert!(world.typed.lock().is_empty(), "attn typed over the user");

    let mut answer = mail("answer");
    answer.allow_user_composer = true;
    assert_eq!(place(&monitor, answer).await.unwrap().stage, Stage::Placed);
    *world.typed_at.lock() = Some(now - QUIET_WINDOW);
    let quiet = place(&monitor, mail("mail")).await.unwrap();
    assert_eq!(quiet.stage, Stage::Placed);
    assert_eq!(*world.typed.lock(), ["answer", "\r", "mail", "\r"]);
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

#[tokio::test(flavor = "multi_thread")]
async fn a_delivery_types_nothing_once_its_run_has_ended() {
    let Session { world, monitor, .. } = session(Policy::default()).await;
    monitor.begin_run("plugin", "first", "").await;
    monitor.set_terminals("", vec!["terminal".into(), "other".into()]);
    let live = Gate::new();
    *world.live.lock() = Some(live.clone());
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
        .apply_state(Change::new("working", Cause::LiveSignal))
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
