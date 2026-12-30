use std::collections::BTreeMap;
use std::pin::pin;
use std::sync::Arc;

use attn_rt::{BoxFuture, gojson, golang};
use parking_lot::Mutex;
use serde::Serialize;
use serde_json::value::RawValue;
use tokio::sync::{Notify, mpsc};

use super::conn::{Conn, write_line};
use super::error::{CallErrorCode, CallRejected, Error, Unanswerable};
use super::lines::Lines;
use super::transport::{Channel, NewChannel};

pub const INPUT_CHANNEL: &str = "input";

/// Hears what came of an input. It runs on the task that reads the answers, so it only hands on.
pub type Answered = Box<dyn FnOnce(Result<(), Error>) + Send>;

#[derive(Serialize)]
struct Asked {
    id: u64,
    request: Box<RawValue>,
}

gojson::from_json! {
    struct Input {
        id: u64,
        |
        request,
    }

    #[derive(Serialize)]
    struct Answer {
        id: u64,
        #[serde(skip_serializing_if = "String::is_empty")]
        error: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        error_code: Option<CallErrorCode>,
    }
}
gojson::to_json!(Answer);

/// Everything typed at the peer's terminals goes through one channel, so it arrives in the order it was sent.
#[derive(Default)]
pub(super) struct InputSender {
    state: Mutex<State>,
    wake: Notify,
}

#[derive(Default)]
struct State {
    last: u64,
    queued: Vec<Asked>,
    pending: BTreeMap<u64, Answered>,
    ended: bool,
}

struct FinishOnDrop(Conn);

impl Drop for FinishOnDrop {
    fn drop(&mut self) {
        self.0.cancel();
        if let Some(sender) = self.0.input().get() {
            sender.finish();
        }
    }
}

impl InputSender {
    fn finish(&self) {
        let pending = {
            let mut state = self.state.lock();
            state.ended = true;
            state.queued.clear();
            std::mem::take(&mut state.pending)
        };
        for answered in pending.into_values() {
            answered(Err(Error::unanswered()));
        }
    }

    async fn write_all(&self, channel: &Channel) -> Error {
        loop {
            self.wake.notified().await;
            let queued = std::mem::take(&mut self.state.lock().queued);
            for asked in queued {
                if let Err(err) = write_line(channel, &asked).await {
                    return err;
                }
            }
        }
    }

    async fn read_answers(&self, channel: Arc<Channel>) -> Error {
        let mut lines = Lines::new(channel);
        loop {
            let answer: Answer = match lines.next().await {
                Err(err) => return err,
                Ok(line) => match gojson::parse(&line) {
                    Err(err) => return Error::new(err.to_string()),
                    Ok(answer) => answer,
                },
            };
            let answered = self.state.lock().pending.remove(&answer.id);
            let Some(answered) = answered else { continue };
            answered(if answer.error.is_empty() && answer.error_code.is_none() {
                Ok(())
            } else {
                Err(Error::rejected(CallRejected {
                    kind: INPUT_CHANNEL.into(),
                    reason: answer.error,
                    code: None,
                    error_code: answer.error_code,
                    failure: None,
                }))
            });
        }
    }
}

impl Conn {
    /// Sends an input after those sent before, without waiting. `answered` hears once what came of it.
    pub fn send(&self, request: &impl Serialize, answered: Answered) {
        let request = golang::json(request).and_then(RawValue::from_string);
        let request = match request {
            Ok(request) => request,
            Err(err) => {
                let err = Error::new(err.to_string());
                return answered(Err(err.within("bridge input: encode request")));
            }
        };
        let mut first = false;
        let sender = self.input().get_or_init(|| {
            first = true;
            InputSender::default()
        });
        if first {
            let finish = FinishOnDrop(self.clone());
            self.life()
                .go("bridgeInput", async move { finish.0.send_input().await });
        }
        {
            let mut state = sender.state.lock();
            if state.ended {
                drop(state);
                return answered(Err(Error::unanswered()));
            }
            state.last += 1;
            let id = state.last;
            state.queued.push(Asked { id, request });
            state.pending.insert(id, answered);
        }
        sender.wake.notify_one();
    }

    async fn send_input(&self) {
        let Some(sender) = self.input().get() else {
            return;
        };
        let Ok((channel, _)) = self.open(self.ctx(), INPUT_CHANNEL, &[]).await else {
            return;
        };
        let channel = Arc::new(channel);
        let mut reading = pin!(sender.read_answers(channel.clone()));
        tokio::select! {
            _ = &mut reading => return,
            _ = sender.write_all(&channel) => {}
            _ = self.ctx().done() => {}
        }
        self.cancel();
        channel.close();
        reading.await;
    }
}

/// Answers one input, from wherever it is carried out.
pub struct InputAnswer {
    id: u64,
    answers: mpsc::UnboundedSender<Option<Answer>>,
}

impl InputAnswer {
    pub fn answer(self, done: Result<(), Unanswerable>) {
        let (error, error_code) = match done {
            Ok(()) => (String::new(), None),
            Err(Unanswerable {
                reason, error_code, ..
            }) => (reason, error_code),
        };
        let _ = self.answers.send(Some(Answer {
            id: self.id,
            error,
            error_code,
        }));
    }
}

/// Runs what the peer sends, in its order: the next input waits until `run` returns. Returns once the peer has left or sends
/// no more, and what was answered by then is on its way.
pub async fn serve_input(
    incoming: NewChannel,
    mut run: impl FnMut(gojson::Raw, InputAnswer) -> BoxFuture<()>,
) {
    let (channel, _) = incoming.accept();
    let channel = Arc::new(channel);
    let (answers, mut answered) = mpsc::unbounded_channel();
    let reads = async {
        let mut lines = Lines::new(channel.clone());
        while let Ok(line) = lines.next().await {
            let Ok(input) = gojson::parse::<Input>(&line) else {
                break;
            };
            let answers = answers.clone();
            run(
                input.request,
                InputAnswer {
                    id: input.id,
                    answers,
                },
            )
            .await;
        }
        let _ = answers.send(None);
    };
    let writes = async {
        while let Some(Some(answer)) = answered.recv().await {
            let _ = write_line(&channel, &answer).await;
        }
    };
    tokio::join!(reads, writes);
}
