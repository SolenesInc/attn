use std::time::Duration;

use attn_ptyhost::conn::{Conn, Incoming, Outgoing};
use attn_ptyhost::ptyworker::METHOD_DETACH;
use attn_rt::{Lifetime, pausepoint};
use parking_lot::Mutex;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use super::link::{Frame, Nothing, next_frame, output_event};
use super::{Logf, OutputEvent};

const PUBLISH_WAIT: Duration = Duration::from_millis(250);
const DETACH_LIMIT: Duration = Duration::from_millis(250);
const EVENT_BUFFER: usize = 256;

/// One subscriber's view of a terminal. Dropping it hangs up.
pub struct Stream {
    session_id: String,
    detach_id: String,
    logf: Logf,
    to: Mutex<Option<Outgoing>>,
    done: CancellationToken,
    ended: CancellationToken,
}

impl Drop for Stream {
    fn drop(&mut self) {
        self.done.cancel();
    }
}

impl Stream {
    pub(super) fn start(
        tasks: &Lifetime,
        logf: Logf,
        conn: Conn,
        session_id: &str,
        detach_id: String,
        before: Vec<OutputEvent>,
    ) -> (Stream, mpsc::Receiver<OutputEvent>) {
        let (events, received) = mpsc::channel(EVENT_BUFFER);
        let Conn { from, to } = conn;
        let stream = Stream {
            session_id: session_id.into(),
            detach_id,
            logf: logf.clone(),
            to: Mutex::new(Some(to)),
            done: CancellationToken::new(),
            ended: CancellationToken::new(),
        };
        let reader = Reader {
            session_id: session_id.into(),
            logf,
            from,
            events,
            done: stream.done.clone(),
        };
        let (ended, stop) = (stream.ended.clone().drop_guard(), tasks.done().clone());
        tasks.go("ptyStream", async move {
            let _ended = ended;
            reader.read(before, &stop).await;
        });
        (stream, received)
    }

    pub async fn close(&self) {
        let to = self.to.lock().take();
        if let Some(mut to) = to {
            let session = &self.session_id;
            (self.logf)(format!("worker stream close requested: session={session}"));
            self.done.cancel();
            let detach = to.send(&self.detach_id, METHOD_DETACH, "", &Nothing {});
            #[expect(clippy::disallowed_methods, reason = "it limits a write to a socket")]
            let _ = tokio::time::timeout(DETACH_LIMIT, detach).await;
        }
        self.ended.cancelled().await;
    }
}

struct Reader {
    session_id: String,
    logf: Logf,
    from: Incoming,
    events: mpsc::Sender<OutputEvent>,
    done: CancellationToken,
}

impl Reader {
    fn log(&self, what: &str, more: &str) {
        let session = &self.session_id;
        (self.logf)(format!("worker stream {what}: session={session}{more}"));
    }

    async fn read(mut self, before: Vec<OutputEvent>, stop: &CancellationToken) {
        self.publish_all(before, stop).await;
        self.log("closed", "");
    }

    async fn publish_all(&mut self, before: Vec<OutputEvent>, stop: &CancellationToken) {
        for event in before {
            if !self.publish(event, stop).await {
                return;
            }
        }
        loop {
            let frame = tokio::select! {
                biased;
                () = self.done.cancelled() => return,
                () = stop.cancelled() => return,
                frame = next_frame(&mut self.from) => frame,
            };
            let event = match frame {
                Err(err) => return self.log("read loop exit", &format!(" err={err}")),
                Ok(Frame::Response(_)) => continue,
                Ok(Frame::Event(event)) => output_event(*event),
            };
            let Some(event) = event else { continue };
            if matches!(event, OutputEvent::Output { .. }) {
                pausepoint::at("pty-stream-read").await;
            }
            if !self.publish(event, stop).await {
                return;
            }
        }
    }

    #[expect(
        clippy::disallowed_methods,
        reason = "it reports a reader that holds up a real terminal, for the log"
    )]
    async fn publish(&self, event: OutputEvent, stop: &CancellationToken) -> bool {
        let what = format!(" kind={} seq={}", event.kind(), event.seq());
        let mut waited = false;
        loop {
            tokio::select! {
                biased;
                () = self.done.cancelled() => {
                    self.log("publish aborted after close", &what);
                    return false;
                }
                () = stop.cancelled() => return false,
                room = self.events.reserve() => {
                    let Ok(room) = room else { return false };
                    if waited {
                        self.log("publish resumed", &what);
                    }
                    room.send(event);
                    return true;
                }
                () = tokio::time::sleep(PUBLISH_WAIT), if !waited => {
                    self.log("publish blocked", &format!("{what} reason=backpressure"));
                    waited = true;
                }
            }
        }
    }
}
