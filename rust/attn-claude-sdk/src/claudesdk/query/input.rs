use std::pin::Pin;

use attn_rt::Lifetime;
use tokio::sync::mpsc;

use super::Query;
use super::spawn_task;
use crate::claudesdk::*;

/// A stream of user messages. An error aborts the query, as an input stream that throws does.
pub trait PromptStream: Send {
    fn next(&mut self) -> Next<'_>;
}

/// The next messages of a stream, None at its end. They are the ones that are ready together: the query takes them with
/// no line of the CLI between them, as the SDK does in one turn of its event loop (turns/control-item-in-prompt-stream).
pub type Next<'a> =
    Pin<Box<dyn Future<Output = Option<Result<Vec<UserMessage>, String>>> + Send + 'a>>;

/// What a query sends the CLI: one string, or a stream of user messages.
pub enum Prompt {
    Text(String),
    Stream(Box<dyn PromptStream>),
}

struct Listed(Option<Vec<UserMessage>>);

impl PromptStream for Listed {
    fn next(&mut self) -> Next<'_> {
        Box::pin(std::future::ready(self.0.take().map(Ok)))
    }
}

impl Prompt {
    pub fn list(messages: Vec<UserMessage>) -> Prompt {
        Prompt::Stream(Box::new(Listed(Some(messages))))
    }

    /// A stream that ends when every sender is dropped.
    pub fn channel(buffer: usize) -> (mpsc::Sender<UserMessage>, Prompt) {
        let (send, receive) = mpsc::channel(buffer.max(1));
        (send, Prompt::Stream(Box::new(Received(receive))))
    }

    pub(super) fn drain(self, life: &Lifetime) {
        let Prompt::Stream(mut stream) = self else {
            return;
        };
        let stop = life.ctx().clone();
        spawn_task(life, "claude sdk prompt", async move {
            while let Ok(Some(_)) = stop.wait(stream.next()).await {}
        });
    }
}

struct Received(mpsc::Receiver<UserMessage>);

impl PromptStream for Received {
    fn next(&mut self) -> Next<'_> {
        Box::pin(async move {
            let mut ready = Vec::new();
            let most = self.0.max_capacity();
            (self.0.recv_many(&mut ready, most).await > 0).then_some(Ok(ready))
        })
    }
}

impl Query {
    /// Feeds p. The core has a string prompt before send returns, so ahead of any call its caller makes next
    /// (lifecycle/call-right-after-prompt, startup-call-right-after-prompt, spare-call-right-after-claim).
    pub(super) fn send(&self, p: Prompt) {
        self.send_after(None, p);
    }

    /// send, with first stepped before the prompt. No CLI line comes between first and a string prompt.
    pub(super) fn send_after(&self, first: Option<Event>, p: Prompt) {
        match p {
            Prompt::Text(text) => {
                let message = Event::Send {
                    at: self.now(),
                    message: UserMessage::string_prompt(&text),
                };
                let ended = Event::EndInput {
                    at: self.now(),
                    string_prompt: true,
                };
                self.step_together(first.into_iter().chain([message, ended]));
            }
            Prompt::Stream(stream) => {
                self.step_together(first);
                spawn_task(
                    &self.inner.life,
                    "claude sdk prompt",
                    self.clone().feed(stream),
                );
            }
        }
    }

    async fn feed(self, mut stream: Box<dyn PromptStream>) {
        let stop = self.inner.life.ctx().clone();
        loop {
            match stop.wait(stream.next()).await {
                Ok(Some(Ok(ready))) => {
                    self.step_together(ready.into_iter().map(|message| Event::Send {
                        at: self.now(),
                        message,
                    }));
                }
                Ok(Some(Err(_))) => return self.abort(),
                Ok(None) => break,
                Err(_) => return,
            }
        }
        self.step(Event::EndInput {
            at: self.now(),
            string_prompt: false,
        });
    }

    pub async fn stream_input(&self, p: Prompt) -> Result<(), Error> {
        let mut stream = match p {
            Prompt::Text(text) => Box::new(Listed(Some(vec![UserMessage::string_prompt(&text)]))),
            Prompt::Stream(stream) => stream,
        };
        while let Some(ready) = stream.next().await {
            for message in ready.map_err(Error::Other)? {
                if check_stream_item(&message)? {
                    self.step(Event::Send {
                        at: self.now(),
                        message,
                    });
                }
            }
        }
        self.call("streamInput", &[]).await?;
        Ok(())
    }
}
