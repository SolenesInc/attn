use attn_terminals::ptybackend::{AttachInfo, OutputEvent};
use tokio::sync::mpsc;

use attnd_macros::methods;
use attnd_state::terminals::terminal_stream::TerminalStream;

pub type Shown = (AttachInfo, TerminalStream, mpsc::Receiver<OutputEvent>);

#[methods]
impl TerminalStream {
    /// The event has been passed on, so that another machine may send as much again.
    pub fn acknowledge(&self) {
        if let TerminalStream::Away(stream) = self {
            stream.acknowledge();
        }
    }

    pub async fn close(&self) {
        match self {
            TerminalStream::Here(stream) => stream.close().await,
            TerminalStream::Away(stream) => stream.close(),
        }
    }
}
