use attn_protocol::{
    SessionClosedMessage, SessionReopenMessage, SessionReopenResultMessage, UnregisterMessage,
};
use attn_testworld::{App, CLAUDE, CODEX, Client, World};
use serde_json::{Value, json};

use crate::bot_branches::a_bot_and_its_routine;

const WORKERS: [(&str, &str); 2] = [(CLAUDE, "terminal"), (CODEX, "chat")];

/// What an agent reads before its work: attn's instructions, and the opening that hands it the task.
struct Read {
    instructions: String,
    opening: String,
}

macro_rules! text {
    ($name:literal) => {
        include_str!(concat!("../../../../internal/prompts/content/", $name))
    };
}

/// The rules on asking, on other agents and on starting agents that all agents share but bots and their workers, each up
/// to the first word that attn fills in.
fn shared_rules() -> [&'static str; 6] {
    [
        text!("agents/ask/rules.md"),
        text!("agents/ask/visuals.md"),
        text!("agents/ask/visuals-chat.md"),
        text!("agents/chat/presentation.md"),
        text!("agents/agent-trust.md"),
        text!("agents/delegation-boundary.md"),
    ]
    .map(|text| text.split("{{").next().unwrap().trim())
}

fn workers_own_rules(cli: &Client) -> String {
    let shown: Value = cli.run("bot show", json!({"bot": "Ledger"}));
    let folder = shown["folder"].as_str().unwrap();
    let rules = text!("bot-workers/worker.md").replace("{{bot}}", "Ledger");
    rules.replace("{{folder}}", folder).trim_end().to_owned()
}

fn starts(
    w: &World,
    cli: &Client,
    from: &str,
    (harness, kind): (&str, &str),
    task: &str,
) -> (String, Read) {
    let started = cli.delegate(from, harness, kind, &w.path("shop"), task);
    let read = match kind {
        "chat" => Read {
            instructions: w.next_chat_instructions(),
            opening: w.await_chat_prompt(&started.seed_id),
        },
        _ => {
            let run = w.next_launched();
            let read = Read {
                instructions: run.instructions(),
                opening: run.prompted(),
            };
            run.reply("Done. <!-- attn:state=idle -->");
            read
        }
    };
    (started.session_id.to_string(), read)
}

fn assert_only_own_rules(instructions: &str, of: &str) {
    for shared in shared_rules() {
        assert!(
            !instructions.contains(shared),
            "{of} reads {shared:?} in\n{instructions}"
        );
    }
}

#[test]
fn every_worker_of_a_bot_reads_its_own_rules_and_none_that_other_agents_share() {
    let mut w = World::new(&[CLAUDE, CODEX]);
    let (app, cli) = (w.app(), w.client());
    let [bot, routine] = a_bot_and_its_routine(&w, &app, &cli);
    for _ in [&bot, &routine] {
        w.next_chat_instructions();
    }
    let own = workers_own_rules(&cli);
    for worker in WORKERS {
        let check = |from: &str, by: &str| {
            let task = format!("Migrate the table of {by}");
            let (session, read) = starts(&w, &cli, from, worker, &task);
            let of = format!("a {worker:?} that {by} started");
            assert!(
                read.opening.contains(&own),
                "{of} opens with\n{}",
                read.opening
            );
            assert_only_own_rules(&read.instructions, &of);
            assert_only_own_rules(&read.opening, &of);
            session
        };
        let first = check(&bot, "the bot");
        check(&routine, "the routine");
        check(&first, "a worker");
    }
}

#[test]
fn an_agent_that_is_no_bots_worker_reads_the_shared_rules_in_full() {
    let mut w = World::new(&[CLAUDE, CODEX]);
    let (app, cli) = (w.app(), w.client());
    let [_, _] = a_bot_and_its_routine(&w, &app, &cli);
    let [of_bot, of_routine] = [(); 2].map(|()| w.next_chat_instructions());
    let [ask, visuals, visuals_chat, presentation, trust, boundary] = shared_rules();
    for instructions in [of_bot, of_routine] {
        assert!(!instructions.contains(trust), "a bot reads\n{instructions}");
        assert!(
            !instructions.contains(presentation),
            "a bot reads chat presentation\n{instructions}"
        );
    }

    let lead = w.spawn(&app, CLAUDE, &w.path("lead"), |_| {});
    let run = w.launched(&lead);
    app.await_session(&lead, |s| s.state == attn_protocol::SessionState::Idle);
    let mut read = vec![("terminal", run.instructions())];
    for agent in WORKERS {
        let (_, started) = starts(&w, &cli, &lead, agent, "Port the client");
        read.push((agent.1, started.instructions));
    }
    for (kind, instructions) in read {
        let expected: &[&str] = match kind {
            "chat" => &[ask, visuals_chat, presentation, trust, boundary],
            _ => &[ask, visuals, trust, boundary],
        };
        for shared in expected {
            assert!(
                instructions.contains(shared),
                "a {kind} agent omits {shared:?} in\n{instructions}"
            );
        }
    }
}

#[test]
fn a_bots_chat_its_routine_and_other_agents_each_read_their_own_rules_for_asks_and_seeds() {
    let mut w = World::new(&[CLAUDE, CODEX]);
    let (app, cli) = (w.app(), w.client());
    let [_, _] = a_bot_and_its_routine(&w, &app, &cli);
    let [of_bot, of_routine] = [(); 2].map(|()| w.next_chat_instructions());
    w.codex_chat(&app);
    let of_chat = w.next_chat_instructions();
    let terminal = w.spawn(&app, CLAUDE, &w.path("shop"), |_| {});
    let of_terminal = w.launched(&terminal).instructions();

    let [ask, visuals, visuals_chat, presentation, _, _] = shared_rules();
    let garden = text!("agents/garden.md").split("{{").next().unwrap().trim();
    let links = text!("everyone/link-rule.md").trim();
    let slugs = text!("agents/garden/mention-terminal.md").trim();
    let chat_card = text!("bot-chats/bot-ask-card.md").trim();
    let routine_card = text!("bot-routines/ask-card.md").trim();
    let chat_seeds = text!("bot-chats/bot-seeds-agents-bots.md").replace("{{link_rule}}", links);
    let chat_seeds = chat_seeds.trim();

    let texts = [
        ask,
        visuals,
        visuals_chat,
        presentation,
        garden,
        links,
        slugs,
        chat_card,
        routine_card,
        chat_seeds,
    ];
    for (who, read, own) in [
        ("a bot's chat", of_bot, vec![chat_card, chat_seeds, links]),
        ("a routine", of_routine, vec![routine_card, garden, links]),
        (
            "a chat of no bot",
            of_chat,
            vec![ask, visuals_chat, presentation, garden, links],
        ),
        ("a terminal", of_terminal, vec![ask, visuals, garden, slugs]),
    ] {
        for text in texts {
            let times = usize::from(own.contains(&text));
            assert_eq!(
                read.matches(text).count(),
                times,
                "{who} reads {text:?} in\n{read}"
            );
        }
    }
}

pub(crate) fn closes(app: &App, session: &str) {
    app.send(&UnregisterMessage {
        id: attn_protocol::SessionID::new(session),
        ..UnregisterMessage::new()
    });
    app.await_event("session_closed", |closed: &SessionClosedMessage| {
        closed.session_ledger_entry.id.as_str() == session
    });
}

pub(crate) fn reopens(app: &App, session: &str) {
    let reopen = SessionReopenMessage {
        request_id: Some(format!("reopen-{session}")),
        session_id: attn_protocol::SessionID::new(session),
        ..SessionReopenMessage::new()
    };
    let reopened: SessionReopenResultMessage = app.request(
        &reopen,
        "session_reopen_result",
        |result: &SessionReopenResultMessage| {
            Some(&result.request_id) == reopen.request_id.as_ref()
        },
    );
    assert!(reopened.success, "{:?}", reopened.error);
}

#[test]
fn a_bots_worker_that_reloads_or_comes_back_after_its_close_still_reads_only_its_own_rules() {
    let mut w = World::new(&[CLAUDE, CODEX]);
    let (app, cli) = (w.app(), w.client());
    let [bot, _] = a_bot_and_its_routine(&w, &app, &cli);
    for _ in 0..2 {
        w.next_chat_instructions();
    }
    for worker in WORKERS {
        let (session, _) = starts(&w, &cli, &bot, worker, "Migrate the first table");
        app.await_session(&session, |s| s.state == attn_protocol::SessionState::Idle);
        let reads_again = |words: &str| match worker.1 {
            "chat" => {
                app.say_to_chat(&session, words);
                w.next_chat_instructions()
            }
            _ => w.next_launched().instructions(),
        };
        let _: Value = cli.run_as(&bot, "agent reload", json!({"targets": [session]}));
        assert_only_own_rules(
            &reads_again("after the reload"),
            &format!("a reloaded {worker:?}"),
        );
        app.await_session(&session, |s| s.state == attn_protocol::SessionState::Idle);
        closes(&app, &session);
        reopens(&app, &session);
        assert_only_own_rules(
            &reads_again("after the close"),
            &format!("a reopened {worker:?}"),
        );
    }
}
