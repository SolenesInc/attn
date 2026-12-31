#![expect(
    clippy::disallowed_methods,
    reason = "a command that waits for the test needs a thread of its own"
)]

use std::thread;
use std::time::Duration;

use attn_protocol::go_values::STATE_WAITING_INPUT;
use attn_protocol::{
    AgentInboxBatchResult, AgentMsgResult, DelegateResult, NotificationListMessage,
    NotificationListResultMessage, SeedShowResult,
};
use attn_testworld::{App, Client, HarnessPlugin, World, register_sessions};
use serde_json::{Value, json};

const SNIPE: &str = "snipe";
const CONVERSATION: &str = "saved-conversation";
const WAIT_NOTE: &str = "On approval: merge the pull request.";
const MAIL: &str = "The pull request is approved.";
const FIRST_TURN_TIMER: &str = "delegation-first-turn";
const INSPECTION_LIMIT: Duration = Duration::from_secs(10);
const RETRY_DELAY: Duration = Duration::from_mins(5);

#[test]
fn a_tender_whose_storage_does_not_answer_is_resumed_for_its_mail_at_the_next_try_despite_session_events()
 {
    let mut w = World::with_fake_terminals();
    let app = w.app();
    let cli = w.client();
    register_sessions(&w, &cli, &["sender"]);
    let resumes = ["resume", "resume_availability"];
    let plugin = w.harness_plugin(
        SNIPE,
        &[&resumes[..], &["initial_prompt", "state_reporting"]].concat(),
    );
    let tender = delegated(&w, &cli, &plugin);
    let wait = json!({"seed": tender.seed_id, "next": WAIT_NOTE, "in": "6h"});
    let _: Value = cli.run_as(tender.session_id.as_str(), "seed wait", wait);
    w.settle();
    assert!(is_closed(&cli, &tender));

    plugin.stall_storage();
    let sent = thread::scope(|scope| {
        let mail = json!({"target": tender.seed_id, "text": MAIL});
        let sending = scope.spawn(|| cli.run_as::<AgentMsgResult>("sender", "agent msg", mail));
        plugin.await_stalled_inspection();
        register_sessions(&w, &cli, &["latecomer"]);
        w.advance(INSPECTION_LIMIT);
        sending.join().unwrap()
    });
    let timeout = "resume_availability_timeout";
    assert!(sent.detail.contains(timeout), "{sent:?}");
    plugin.mend_storage();
    register_sessions(&w, &cli, &["another latecomer"]);
    w.settle();
    assert!(!plugin.has_launched(), "a session event resumed the tender");
    assert!(is_closed(&cli, &tender));
    is_not_blocked(&app, &cli, &tender);

    w.advance(RETRY_DELAY);
    let resumed = plugin.launched();
    assert_eq!(resumed.method, "driver.resume");
    assert_eq!(resumed.resume_session_id, CONVERSATION);
    plugin.reports_state(&resumed, STATE_WAITING_INPUT);
    w.settle();
    let typed = w.typed(&resumed.session_id);
    let (submitted, _) = typed.rsplit_once('\r').expect("a submitted line");
    assert!(submitted.contains(WAIT_NOTE), "{typed:?}");
    let inbox: AgentInboxBatchResult =
        cli.run_as(tender.session_id.as_str(), "agent inbox", json!({}));
    let address = format!("seed:{}", tender.seed_id);
    let mail = inbox.items.iter().filter(|item| item.address == address);
    let mail: Vec<_> = mail.map(|item| &*item.content).collect();
    assert_eq!(mail, [MAIL]);
}

fn delegated(w: &World, cli: &Client, plugin: &HarnessPlugin) -> DelegateResult {
    let work = w.path("shop");
    let armings = w.clock_armings();
    thread::scope(|scope| {
        let delegating =
            scope.spawn(|| cli.delegate("sender", SNIPE, "terminal", &work, "Mend the gate"));
        let run = plugin.launched();
        w.fire_when_armed(FIRST_TURN_TIMER, armings);
        let delegated = delegating.join().unwrap();
        plugin.reports_conversation(&run, CONVERSATION);
        delegated
    })
}

fn is_closed(cli: &Client, tender: &DelegateResult) -> bool {
    cli.query().iter().all(|open| open.id != tender.session_id)
}

fn is_not_blocked(app: &App, cli: &Client, tender: &DelegateResult) {
    let shown: SeedShowResult = cli.run("seed show", json!({"seed": tender.seed_id}));
    let wait = shown.seed.wait.expect("an open wait");
    assert_eq!(wait.resume_blocked, None);
    let listed: NotificationListResultMessage = app.request(
        &NotificationListMessage::new(),
        "notification_list_result",
        |_| true,
    );
    let mut listed = listed.notifications.iter().flatten();
    let critical =
        listed.find(|told| told.severity == attn_protocol::NotificationSeverity::Critical);
    assert!(critical.is_none(), "{critical:?}");
}
