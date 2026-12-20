use attn_client::Facts;
use attn_protocol::{AskAnswer, AskAnswerMessage, DesktopShowSessionMessage, Session};
use attn_ui::Tokens;
use attn_ui::system::{Button, Look, Radius, Size, Type, raised, words};
use rune::{El, Tx, col, row};

use crate::State;
use crate::desktop::agent_card::Needs;
use crate::sidebar::model::AgentState;

pub(crate) const SETTING: &str = "spike_bot_worker_tiles";
const WORKER_POST: &str = "post/worker/";
const ROUTINE_POST: &str = "post/routine/";
const ASK_POST: &str = "post/wask/";
const STOP_POST: &str = "post/wstop/";
const DONE: &str = "\n\ndone · ";

pub(super) fn ask_of(row_id: &str) -> Option<(&str, &str)> {
    let rest = row_id.strip_prefix(ASK_POST)?;
    Some(rest.split_once('/').unwrap_or((rest, "")))
}

pub(super) fn stop_of(row_id: &str) -> Option<&str> {
    row_id.strip_prefix(STOP_POST)?.split('/').next()
}

pub(super) fn worker_of(row_id: &str) -> Option<&str> {
    row_id.strip_prefix(WORKER_POST)
}

pub(super) fn run_of(row_id: &str) -> Option<&str> {
    let rest = row_id.strip_prefix(ROUTINE_POST)?;
    let mut parts = rest.splitn(3, '/');
    let (_, _, session) = (parts.next()?, parts.next()?, parts.next()?);
    (!session.is_empty()).then_some(session)
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(super) struct Card {
    worker: String,
    bot: String,
    title: String,
    state: String,
    needs: Option<String>,
    activity: Option<(String, String)>,
    pulse: Option<(String, String)>,
    tile: Option<(String, String)>,
    closed: bool,
    done: Option<String>,
}

pub(super) fn card(facts: &Facts, bot: &str, worker: &str, said: &str, now_ms: i64) -> Card {
    let (said, done) = match said.split_once(DONE) {
        Some((said, line)) => (said, Some(line.to_owned())),
        None => (said, None),
    };
    let session = facts.sessions.iter().find(|s| s.id == worker);
    let Some(session) = session else {
        return Card {
            worker: worker.to_owned(),
            bot: bot.to_owned(),
            title: said
                .strip_prefix("Started a worker: ")
                .unwrap_or(said)
                .to_owned(),
            state: "closed".to_owned(),
            needs: None,
            activity: None,
            pulse: None,
            tile: None,
            closed: true,
            done,
        };
    };
    let tile = tile_of(facts, worker);
    Card {
        worker: worker.to_owned(),
        bot: bot.to_owned(),
        title: session
            .title
            .clone()
            .filter(|t| !t.is_empty())
            .unwrap_or_else(|| session.label.clone()),
        state: AgentState::parse(&session.state).spoken().to_owned(),
        needs: Needs::of(session, facts, now_ms).map(|n| n.said()),
        activity: session
            .activity
            .clone()
            .map(|line| (line, age(session.activity_at.as_deref(), now_ms))),
        pulse: pulse_of(facts, session, now_ms),
        tile,
        closed: false,
        done,
    }
}

fn tile_of(facts: &Facts, session: &str) -> Option<(String, String)> {
    facts.desktops.iter().find_map(|d| {
        d.panes
            .iter()
            .find(|p| p.session_id == session)
            .map(|p| (d.id.clone(), p.pane_id.clone()))
    })
}

fn pulse_of(facts: &Facts, session: &Session, now_ms: i64) -> Option<(String, String)> {
    let seed = session.seed_id.as_deref()?;
    let seed = facts
        .garden
        .of(&facts.profiles.selected)
        .iter()
        .find(|s| s.id == seed)?;
    let pulse = seed.pulse.clone().filter(|p| !p.is_empty())?;
    Some((pulse, age(seed.pulse_at.as_deref(), now_ms)))
}

fn age(at: Option<&str>, now_ms: i64) -> String {
    let Some(at) = at.and_then(crate::calendar::ms_of_rfc3339) else {
        return String::new();
    };
    let s = ((now_ms - at) / 1000).max(0);
    match s {
        0..60 => format!("{s}s ago"),
        60..3600 => format!("{}m ago", s / 60),
        _ => format!("{}h ago", s / 3600),
    }
}

pub(crate) fn workers_needing(facts: &Facts, bot: &str, now_ms: i64) -> Option<String> {
    let mut needs: Vec<Needs> = facts
        .sessions
        .iter()
        .filter(|s| {
            s.dispatcher_session_id.as_deref() == Some(bot) && tile_of(facts, &s.id).is_none()
        })
        .filter_map(|s| Needs::of(s, facts, now_ms))
        .collect();
    needs.sort_by_key(|n| !matches!(n, Needs::Approval));
    needs.first().map(|n| format!("worker {}", n.said()))
}

pub(crate) fn is_bot_worker(facts: &Facts, session: &Session) -> bool {
    attn_client::setting::on(&facts.settings, SETTING)
        && session.dispatcher_session_id.as_deref().is_some_and(|bot| {
            facts
                .sessions
                .iter()
                .any(|s| s.id == bot && s.crew_member.as_deref().is_some_and(|m| !m.is_empty()))
        })
}

pub(super) fn view(card: &Card, pane: &str, t: &Tokens) -> El {
    let key = |part: &str| format!("tile.{pane}.chat.worker.{}.{part}", card.worker);
    let state_ink = match (&card.needs, card.closed) {
        _ if card.done.is_some() => t.text_secondary,
        (Some(_), _) => t.state_waiting,
        (None, true) => t.text_tertiary,
        _ => t.text_secondary,
    };
    let said = match (&card.done, &card.needs) {
        (Some(_), _) => "done".to_owned(),
        (None, Some(needs)) => needs.clone(),
        (None, None) => card.state.clone(),
    };
    let head = row()
        .w_full()
        .items_center()
        .min_w(0.0)
        .gap(8.0)
        .child(
            words(card.title.clone(), Type::Name, t.text_primary)
                .key(key("title"))
                .single_line()
                .truncate()
                .shrink()
                .min_w(0.0),
        )
        .child(
            words(said, Type::Small, state_ink)
                .key(key("state"))
                .single_line(),
        )
        .child(button(card, pane, t));
    let line = |source: &str, said: &Option<(String, String)>| {
        let text = match said {
            Some((line, age)) => format!("{source} · {age} · {line}"),
            None => format!("{source} · none yet"),
        };
        words(text, Type::Small, t.text_tertiary)
            .key(key(source))
            .w_full()
            .wrap()
    };
    let body = col().w_full().gap(4.0).child(head);
    let body = match &card.done {
        Some(closing) => body.child(
            words(closing.clone(), Type::Small, t.text_tertiary)
                .key(key("closing"))
                .w_full()
                .wrap(),
        ),
        None => body
            .child(line("activity", &card.activity))
            .child(line("pulse", &card.pulse)),
    };
    raised(body.padding(12.0), Radius::Card, t)
        .w_full()
        .key(key("card"))
}

fn button(card: &Card, pane: &str, t: &Tokens) -> El {
    let key = format!("tile.{pane}.chat.worker.{}.toggle", card.worker);
    if card.closed {
        return rune::el();
    }
    match card.tile.clone() {
        Some((desktop, leaf)) => El::from(
            Button::new("Close")
                .look(Look::Quiet)
                .size(Size::Compact)
                .on_press_tx(move |state: &mut State, tx: &mut Tx| {
                    crate::desktop::remove_tile(state, desktop.clone(), leaf.clone(), tx)
                })
                .build(t),
        )
        .key(key)
        .label(format!("Close {}", card.title)),
        None => {
            let (worker, bot) = (card.worker.clone(), card.bot.clone());
            El::from(
                Button::new("Open")
                    .look(Look::Quiet)
                    .size(Size::Compact)
                    .on_press_tx(move |state: &mut State, tx: &mut Tx| {
                        open_beside(state, &worker, &bot, tx)
                    })
                    .build(t),
            )
            .key(key)
            .label(format!("Open {}", card.title))
        }
    }
}

pub(super) fn open_run(run: &str, bot: &str, pane: &str, t: &Tokens) -> El {
    let (run_id, bot_id) = (run.to_owned(), bot.to_owned());
    El::from(
        Button::new("Open run")
            .look(Look::Quiet)
            .size(Size::Compact)
            .on_press_tx(move |state: &mut State, tx: &mut Tx| {
                open_beside(state, &run_id, &bot_id, tx)
            })
            .build(t),
    )
    .key(format!("tile.{pane}.chat.run.{run}"))
    .label("Open run")
}

fn open_beside(state: &mut State, session: &str, bot: &str, tx: &mut Tx) {
    let (session_id, beside) = (session.to_owned(), bot.to_owned());
    state.ask(
        |request_id| DesktopShowSessionMessage {
            request_id,
            session_id,
            beside: Some(beside),
            ..DesktopShowSessionMessage::new()
        },
        |state: &mut State, answer, tx: &mut Tx| {
            if let Err(reason) = answer.outcome() {
                state.window.notify(format!("Could not open: {reason}"), tx);
            }
        },
        tx,
    );
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(super) struct AskCard {
    ask: String,
    worker: String,
    bot: String,
    prompt: String,
    key: String,
    choices: Vec<String>,
    picked: Option<String>,
}

pub(super) fn ask_card(
    facts: &Facts,
    bot: &str,
    ask_id: &str,
    worker: &str,
    said: &str,
) -> AskCard {
    let (said, picked_said) = match said.split_once("\n\npicked · ") {
        Some((said, picked)) => (said, Some(picked.to_owned())),
        None => (said, None),
    };
    let ask = facts.asks.iter().find(|a| a.id == ask_id);
    let questions: Vec<_> = ask
        .map(|a| a.parts.iter().filter_map(|p| p.question.clone()).collect())
        .unwrap_or_default();
    let first = (questions.len() == 1).then(|| questions[0].clone());
    let picked = ask.and_then(|a| a.reply.as_ref()).map(|reply| {
        reply
            .answers
            .iter()
            .flat_map(|a| {
                a.picked
                    .iter()
                    .cloned()
                    .chain(a.text.clone())
                    .chain(a.other.clone())
            })
            .collect::<Vec<_>>()
            .join(", ")
    });
    AskCard {
        ask: ask_id.to_owned(),
        worker: worker.to_owned(),
        bot: bot.to_owned(),
        prompt: first
            .as_ref()
            .map(|q| q.prompt.clone())
            .unwrap_or_else(|| said.to_owned()),
        key: first.as_ref().map(|q| q.key.clone()).unwrap_or_default(),
        choices: first
            .map(|q| q.choices.into_iter().map(|c| c.label).collect())
            .unwrap_or_default(),
        picked: picked_said.or(picked),
    }
}

pub(super) fn ask_view(card: &AskCard, pane: &str, t: &Tokens) -> El {
    let key = |part: &str| format!("tile.{pane}.chat.wask.{}.{part}", card.ask);
    let mut actions = row().w_full().gap(8.0).items_center();
    match &card.picked {
        Some(picked) => {
            actions = actions.child(
                words(
                    format!("You answered: {picked}"),
                    Type::Small,
                    t.text_secondary,
                )
                .key(key("picked")),
            );
        }
        None => {
            for (i, label) in card.choices.iter().enumerate() {
                let (ask, question, choice) = (card.ask.clone(), card.key.clone(), label.clone());
                actions = actions.child(
                    El::from(
                        Button::new(label.clone())
                            .look(if i == 0 { Look::Primary } else { Look::Plain })
                            .size(Size::Compact)
                            .on_press_tx(move |state: &mut State, tx: &mut Tx| {
                                answer(state, &ask, &question, &choice, tx)
                            })
                            .build(t),
                    )
                    .key(key(&format!("choice.{i}")))
                    .label(label.clone()),
                );
            }
        }
    }
    if !card.worker.is_empty() {
        actions = actions.child(open_worker(&card.worker, &card.bot, &key("open"), t));
    }
    let body = col()
        .w_full()
        .gap(8.0)
        .child(
            words(card.prompt.clone(), Type::Name, t.text_primary)
                .key(key("prompt"))
                .w_full()
                .wrap(),
        )
        .child(actions);
    raised(body.padding(12.0), Radius::Card, t)
        .w_full()
        .key(key("card"))
}

pub(super) fn stop_view(worker: &str, bot: &str, pane: &str, t: &Tokens) -> El {
    open_worker(
        worker,
        bot,
        &format!("tile.{pane}.chat.wstop.{worker}.open"),
        t,
    )
}

fn open_worker(worker: &str, bot: &str, key: &str, t: &Tokens) -> El {
    let (worker, bot) = (worker.to_owned(), bot.to_owned());
    El::from(
        Button::new("Open worker")
            .look(Look::Quiet)
            .size(Size::Compact)
            .on_press_tx(move |state: &mut State, tx: &mut Tx| {
                open_beside(state, &worker, &bot, tx)
            })
            .build(t),
    )
    .key(key.to_owned())
    .label("Open worker")
}

fn answer(state: &mut State, ask: &str, question: &str, choice: &str, tx: &mut Tx) {
    let (ask_id, key, picked) = (ask.to_owned(), question.to_owned(), choice.to_owned());
    state.ask(
        |request_id| AskAnswerMessage {
            request_id,
            ask_id,
            answers: vec![AskAnswer {
                key,
                picked: vec![picked],
                ..AskAnswer::default()
            }],
            ..AskAnswerMessage::new()
        },
        |state: &mut State, answer, tx: &mut Tx| {
            if let Err(reason) = answer.outcome() {
                state
                    .window
                    .notify(format!("Could not answer: {reason}"), tx);
            }
        },
        tx,
    );
}
