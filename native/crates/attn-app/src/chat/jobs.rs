//! The background jobs of a chat, listed over its composer: the commands it left running, the
//! subagents its harness runs, and its workers with a task in flight. Each has a stop, and an
//! idle chat stops them all at once.

use attn_client::Chat;
use attn_protocol::ChatJobStopMessage;
use attn_ui::Tokens;
use attn_ui::system::{Button, Look, Size, keys_hint};
use rune::{El, Tx};
use serde_json::Value;

use crate::State;
use crate::requests::Refused;

pub(super) const STOP_CHORD: &str = "mod+backspace";

/// A job as the chat's state lists it.
pub(super) struct Job {
    /// What stops it.
    pub(super) id: String,
    title: String,
    agent: bool,
    /// Who runs it, as the chat's server names them.
    by: Option<String>,
}

impl Job {
    /// Whether the chat's own `harness` runs it as an agent in a conversation of its own, as a
    /// worker with a task in flight: the stop of every job of the chat does not reach it.
    fn stands_apart(&self, harness: Option<&str>) -> bool {
        self.agent && harness.is_some() && self.by.as_deref() == harness
    }
}

/// The jobs the chat still runs, in the order its state lists them.
pub(super) fn of(chat: &Chat) -> Vec<Job> {
    let listed = chat.state().and_then(|state| state.get("jobs")?.as_array());
    let said = |job: &Value, field: &str| job.get(field).and_then(Value::as_str).map(str::to_owned);
    (listed.into_iter().flatten())
        .filter_map(|job| {
            Some(Job {
                id: said(job, "id")?,
                title: said(job, "title").unwrap_or_default(),
                agent: said(job, "kind").as_deref() == Some("agent"),
                by: said(job, "by"),
            })
        })
        .collect()
}

pub(super) fn list_key(pane: &str) -> String {
    format!("tile.{pane}.chat.jobs")
}

pub(super) fn line_key(pane: &str, job: &str) -> String {
    format!("tile.{pane}.chat.job.{job}")
}

/// Stops `job` of the chat of `session`, or with none every job its server stops at once, which
/// it does only while the chat is idle. A stop the server refuses says why in its words.
pub(super) fn stop(state: &mut State, session: &str, job: Option<&str>, tx: &mut Tx) {
    let (session, job) = (session.to_owned(), job.map(str::to_owned));
    let refused = match job {
        Some(_) => "Could not stop the job",
        None => "Could not stop the jobs",
    };
    state.act(
        |request_id| ChatJobStopMessage {
            request_id,
            session_id: session,
            job,
            ..ChatJobStopMessage::new()
        },
        Refused::Prefixed(refused),
        |_, _, _| {},
        tx,
    );
}

/// The jobs of the chat in tile `pane`, with the one the keyboard is on marked; nothing while
/// the chat runs none. A job names who runs it unless that is `harness`, the chat's own. An idle
/// chat stops them all at one press: those its server stops at once, and each that stands apart.
pub(super) fn card(
    (pane, session): (&str, &str),
    (chat, harness): (&Chat, Option<&str>),
    selected: Option<&str>,
    t: &Tokens,
) -> Option<El> {
    let jobs = of(chat);
    if jobs.is_empty() {
        return None;
    }
    let head = match jobs.len() {
        1 => "1 job in the background".to_owned(),
        many => format!("{many} jobs in the background"),
    };
    let press = |label: &'static str, key: String, stops: Vec<Option<String>>| {
        let session = session.to_owned();
        El::from(
            Button::new(label)
                .look(Look::Quiet)
                .size(Size::Small)
                .on_press_tx(move |state: &mut State, tx: &mut Tx| {
                    for job in &stops {
                        stop(state, &session, job.as_deref(), tx);
                    }
                })
                .build(t),
        )
        .key(key)
    };
    let keys = super::talk::chord(STOP_CHORD).keycaps_on(rune::KeyPlatform::current());
    let mut aside = vec![keys_hint(keys, "stop", t)];
    if super::talk::idle(chat) {
        let apart = (jobs.iter())
            .filter(|job| job.stands_apart(harness))
            .map(|job| Some(job.id.clone()));
        let every_job = std::iter::once(None).chain(apart).collect();
        aside.push(press(
            "Stop all",
            format!("{}.stop_all", list_key(pane)),
            every_job,
        ));
    }
    let lines = jobs
        .into_iter()
        .map(|job| {
            let key = line_key(pane, &job.id);
            let kind = match job.agent {
                true => &attn_ui::icon::AGENT,
                false => &attn_ui::icon::TERMINAL,
            };
            let stop = press("Stop", format!("{key}.stop"), vec![Some(job.id.clone())])
                .label(format!("Stop {}", job.title));
            let chosen = selected == Some(job.id.as_str());
            let by = job.by.filter(|by| Some(by.as_str()) != harness);
            attn_ui::blocks::job_line(kind, job.title.clone(), by, stop, chosen, t)
                .key(key)
                .role("listitem")
                .label(job.title)
        })
        .collect();
    Some(attn_ui::blocks::chat_jobs(
        list_key(pane),
        head,
        aside,
        lines,
        t,
    ))
}
