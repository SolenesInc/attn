use attn_links::bridge::AttachStream;
use attn_terminals::ptybackend::Stream;

/// What a client that shows a terminal holds of it. Dropping it hangs up.
pub enum TerminalStream {
    Here(Stream),
    Away(AttachStream),
}
