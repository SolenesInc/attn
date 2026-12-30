use std::pin::pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use attn_machine::courier::{Channel as Carried, Message, Screen};
use attn_rt::{CancelCtx, gojson};
use parking_lot::Mutex;
use serde::Serialize;
use tokio::sync::mpsc;

use super::conn::{Conn, line, write_line};
use super::error::Error;
use super::lines::Lines;
use super::output_credit::Flow;
use super::transport::{Channel, NewChannel, RejectReason};

pub const COURIER_CHANNEL: &str = "courier";

gojson::from_json! {
    /// Which courier of the peer to carry, and the last message that its screen has applied.
    #[derive(Clone, PartialEq, Serialize)]
    #[serde(rename_all = "PascalCase")]
    pub struct CourierRequest {
        pub session: String,
        pub courier: String,
        pub resume: Option<i64>,
    }

    #[derive(Serialize)]
    struct Return {
        #[serde(skip_serializing_if = "is_zero")]
        credit: i64,
        #[serde(skip_serializing_if = "Option::is_none")]
        applied: Option<i64>,
        #[serde(skip_serializing_if = "std::ops::Not::not")]
        close: bool,
    }
}
gojson::to_json!(CourierRequest, Return);

#[expect(
    clippy::trivially_copy_pass_by_ref,
    reason = "serde skip_serializing_if passes a reference to the field"
)]
fn is_zero(n: &i64) -> bool {
    *n == 0
}

/// What the peer's screen says to the courier that serves it.
pub trait CourierHold: Send + Sync {
    fn ack(&self, applied: i64);
    /// The screen may come back.
    fn leave(&self);
    fn close(&self);
}

impl CourierHold for Carried {
    fn ack(&self, applied: i64) {
        Carried::ack(self, applied);
    }

    fn leave(&self) {
        Carried::leave(self);
    }

    fn close(&self) {
        Carried::close(self);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FrameKind {
    Message = 0,
    Fresh = 1,
    Ended = 2,
}

struct Frame {
    kind: u8,
    n: i64,
    body: Vec<u8>,
}

const FRAME_HEADER: usize = 4 + 1 + 8;

fn encode(kind: FrameKind, n: i64, body: &[u8]) -> Vec<u8> {
    let length = u32::try_from(FRAME_HEADER - 4 + body.len()).unwrap_or(u32::MAX);
    let mut frame = length.to_be_bytes().to_vec();
    frame.push(kind as u8);
    frame.extend_from_slice(&n.to_be_bytes());
    frame.extend_from_slice(body);
    frame
}

async fn read_frame(from: &mut Lines) -> Result<Frame, Error> {
    let head: [u8; FRAME_HEADER] = from.peek().await?;
    let [a, b, c, d, kind, n @ ..] = head;
    let size = u32::from_be_bytes([a, b, c, d]) as usize + 4;
    if size < FRAME_HEADER {
        return Err(Error::new(format!(
            "courier frame of {size} bytes is shorter than its header"
        )));
    }
    let mut frame = from.exact(size).await?;
    Ok(Frame {
        kind,
        n: i64::from_be_bytes(n),
        body: frame.split_off(FRAME_HEADER),
    })
}

/// What the screen here says, in its order.
enum Said {
    Return(Return),
    Leave,
}

/// A courier of the peer whose messages go to a screen here. Dropping it leaves.
pub struct CourierStream {
    returns: mpsc::UnboundedSender<Said>,
    left: Arc<AtomicBool>,
    closing: AtomicBool,
}

impl Drop for CourierStream {
    fn drop(&mut self) {
        if !self.closing.load(Ordering::Acquire) {
            self.leave();
        }
    }
}

impl CourierHold for CourierStream {
    fn ack(&self, applied: i64) {
        CourierStream::ack(self, applied);
    }

    fn leave(&self) {
        CourierStream::leave(self);
    }

    fn close(&self) {
        CourierStream::close(self);
    }
}

impl CourierStream {
    /// The screen has applied every message up to that one.
    pub fn ack(&self, applied: i64) {
        let _ = self.returns.send(Said::Return(Return {
            applied: Some(applied),
            ..Return::default()
        }));
    }

    /// The screen went away and may come back.
    pub fn leave(&self) {
        self.left.store(true, Ordering::Release);
        let _ = self.returns.send(Said::Leave);
    }

    /// Ends the courier at the peer, and then leaves.
    pub fn close(&self) {
        self.left.store(true, Ordering::Release);
        self.closing.store(true, Ordering::Release);
        let _ = self.returns.send(Said::Return(Return {
            close: true,
            ..Return::default()
        }));
    }
}

impl Conn {
    /// Has the peer carry a courier to `screen`. After the last message the screen hears why there are no more: an end, or
    /// that the bridge was lost, unless it left by itself.
    pub async fn courier(
        &self,
        ctx: &CancelCtx,
        request: &CourierRequest,
        screen: Screen,
    ) -> Result<CourierStream, Error> {
        let (channel, _) = self.open(ctx, COURIER_CHANNEL, &line(request)?).await?;
        let channel = Arc::new(channel);
        let (returns, returned) = mpsc::unbounded_channel();
        let stream = CourierStream {
            returns,
            left: Arc::default(),
            closing: AtomicBool::new(false),
        };
        let delivery = Delivery {
            channel,
            returned,
            left: stream.left.clone(),
            peer: self.peer().name.clone(),
        };
        self.life().go("bridgeCourier", delivery.run(screen));
        Ok(stream)
    }

    /// Carries a courier of this machine to the peer's screen until either side leaves.
    pub async fn serve_courier<H: CourierHold, F: Future<Output = Result<H, String>>>(
        &self,
        parent: &CancelCtx,
        incoming: NewChannel,
        carry: impl FnOnce(CourierRequest, Screen) -> F,
    ) -> Result<(), Error> {
        let (screen, frames) = outbox();
        let held = match gojson::parse(incoming.header()) {
            Err(err) => Err(err.to_string()),
            Ok(request) => carry(request, screen).await,
        };
        let hold = match held {
            Ok(hold) => hold,
            Err(why) => {
                incoming.reject(RejectReason::Prohibited, why.clone());
                return Err(Error::new(why));
            }
        };
        let (channel, _) = incoming.accept();
        let channel = Arc::new(channel);
        let flow = self.credit().terminal();
        let mut returns = pin!(take_returns(channel.clone(), &flow, &hold));
        let closed = tokio::select! {
            closed = &mut returns => Some(closed),
            _ = send_frames(&channel, &flow, frames) => None,
            _ = parent.done() => None,
        };
        channel.close();
        let closed = match closed {
            Some(closed) => closed,
            None => returns.await,
        };
        if !closed {
            hold.leave();
        }
        Ok(())
    }
}

struct Delivery {
    channel: Arc<Channel>,
    returned: mpsc::UnboundedReceiver<Said>,
    left: Arc<AtomicBool>,
    peer: String,
}

impl Delivery {
    async fn run(mut self, screen: Screen) {
        self.deliver(&screen).await;
        self.channel.close();
    }

    async fn deliver(&mut self, screen: &Screen) {
        let mut lines = Lines::new(self.channel.clone());
        loop {
            let frame = tokio::select! {
                biased;
                Some(said) = self.returned.recv() => {
                    let Said::Return(back) = said else { return };
                    let _ = write_line(&self.channel, &back).await;
                    if back.close {
                        return;
                    }
                    continue;
                }
                frame = read_frame(&mut lines) => frame,
            };
            let frame = match frame {
                Ok(frame) => frame,
                Err(_) => {
                    if !self.left.load(Ordering::Acquire) {
                        (screen.lost)(&format!("the bridge to {} closed", self.peer));
                    }
                    return;
                }
            };
            if frame.kind == FrameKind::Ended as u8 {
                (screen.end)(&String::from_utf8_lossy(&frame.body));
                return;
            }
            let credit = i64::try_from(FRAME_HEADER + frame.body.len()).unwrap_or(i64::MAX);
            (screen.send)(Message {
                n: frame.n,
                fresh: frame.kind == FrameKind::Fresh as u8,
                deflated: frame.body.into(),
            });
            let back = Return {
                credit,
                ..Return::default()
            };
            let _ = write_line(&self.channel, &back).await;
        }
    }
}

/// Whether the peer closed the courier for good.
async fn take_returns(channel: Arc<Channel>, flow: &Flow, hold: &impl CourierHold) -> bool {
    let mut lines = Lines::new(channel);
    while let Ok(line) = lines.next().await {
        let Ok(back) = gojson::parse::<Return>(&line) else {
            return false;
        };
        if back.close {
            hold.close();
            return true;
        }
        if let Some(applied) = back.applied {
            hold.ack(applied);
        } else if back.credit > 0 {
            flow.returned(back.credit);
        }
    }
    false
}

async fn send_frames(
    channel: &Channel,
    flow: &Flow,
    mut frames: mpsc::UnboundedReceiver<Vec<u8>>,
) -> Result<(), Error> {
    while let Some(frame) = frames.recv().await {
        flow.reserve(frame.len()).await?;
        flow.write(&frame, channel).await?;
    }
    Ok(())
}

/// A screen whose messages wait here until the bridge takes them. After the end it takes no more.
fn outbox() -> (Screen, mpsc::UnboundedReceiver<Vec<u8>>) {
    let (frames, waiting) = mpsc::unbounded_channel();
    let open = Arc::new(Mutex::new(Some(frames)));
    let ending = open.clone();
    let screen = Screen {
        send: Box::new(move |message| {
            let kind = if message.fresh {
                FrameKind::Fresh
            } else {
                FrameKind::Message
            };
            if let Some(frames) = &*open.lock() {
                let _ = frames.send(encode(kind, message.n, &message.deflated));
            }
        }),
        end: Box::new(move |reason| {
            if let Some(frames) = ending.lock().take() {
                let _ = frames.send(encode(FrameKind::Ended, 0, reason.as_bytes()));
            }
        }),
        lost: Box::new(|_| {}),
    };
    (screen, waiting)
}
