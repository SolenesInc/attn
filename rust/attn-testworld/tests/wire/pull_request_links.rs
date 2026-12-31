use attn_protocol::{OutpostsUpdatedMessage, PullRequestResult, Session};
use attn_testworld::{App, CLAUDE, World};
use serde_json::json;

fn pull_numbers(session: &Session) -> Vec<i64> {
    let mut numbers: Vec<i64> = session
        .pull_requests
        .as_deref()
        .unwrap_or_default()
        .iter()
        .map(|pr| pr.number)
        .collect();
    numbers.sort_unstable();
    numbers
}

fn await_outpost_connected(app: &App, outpost_id: &str) {
    if app
        .initial
        .outposts
        .as_deref()
        .unwrap_or_default()
        .iter()
        .any(|o| o.id == outpost_id && o.state == attn_protocol::OutpostState::Connected)
    {
        return;
    }
    app.await_event("outposts_updated", |m: &OutpostsUpdatedMessage| {
        m.outposts
            .iter()
            .any(|o| o.id == outpost_id && o.state == attn_protocol::OutpostState::Connected)
    });
}

#[test]
fn a_non_live_session_keeps_recorded_pull_requests_and_a_forgotten_link_does_not_come_back() {
    let mut home = World::new(&[]);
    let mut outpost = World::new(&[CLAUDE]);
    let app = home.app();
    let paired = home.pair_outpost(&app, "studio", &outpost);

    let shop = outpost.path("shop");
    let spawned = home.try_spawn(&app, CLAUDE, &shop, |spawn| {
        spawn.host = Some(paired.id.clone());
    });
    assert!(spawned.success, "spawn claude: {:?}", spawned.error);
    let session = spawned.id;
    let agent = outpost.next_launched();
    app.type_line(session.as_str(), "open pull requests");
    agent.prompted();
    agent.reply("Ready. <!-- attn:state=waiting_input -->");
    app.await_session(session.as_str(), |s| s.turn_owed == Some(true));

    let pr1 = "https://github.com/acme/shop/pull/1";
    let pr2 = "https://github.com/acme/shop/pull/2";
    let _: PullRequestResult =
        home.client()
            .run_in(session.as_str(), "pr record", json!({"url": pr1}));
    app.await_session(session.as_str(), |s| pull_numbers(s) == vec![1]);

    home.restart_crashing_at("pull-request-link-committed-before-react");
    let app = home.app();
    await_outpost_connected(&app, &paired.id);
    home.client()
        .run_in_allowing_crash(session.as_str(), "pr record", json!({"url": pr2}));
    home.await_crash();

    home.start();
    let app = home.app();
    await_outpost_connected(&app, &paired.id);
    app.await_session(session.as_str(), |s| pull_numbers(s) == vec![1, 2]);

    let _: PullRequestResult =
        home.client()
            .run_in(session.as_str(), "pr forget", json!({"url": pr2}));
    app.await_session(session.as_str(), |s| pull_numbers(s) == vec![1]);

    paired.disconnect(&app, &mut outpost);
    home.restart();
    let app = home.app();
    let shown = app
        .initial
        .sessions
        .as_deref()
        .unwrap_or_default()
        .iter()
        .find(|s| s.id == session)
        .expect("non-live session listed after restart");
    assert_eq!(pull_numbers(shown), vec![1]);

    paired.reconnect(&app, &mut outpost);
    home.settle();
    outpost.settle();
    let listed = home
        .client()
        .query()
        .into_iter()
        .find(|s| s.id == session)
        .expect("session listed after outpost reconnect");
    assert_eq!(pull_numbers(&listed), vec![1]);
}
