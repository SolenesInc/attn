use super::{Error, InboundRequest, Message, Raw, RunEnded, RunOpened};

/// What a step decides, one call at a time in the order the lines that caused them arrived.
pub trait Effects {
    fn write(&mut self, write: Write);
    fn yield_message(&mut self, yielded: Yield);
    fn ask(&mut self, ask: Ask);
    fn cancel(&mut self, cancel: Cancel);
    fn resolve(&mut self, resolve: Resolve);
    fn run_opened(&mut self, run: RunOpened);
    fn run_ended(&mut self, run: RunEnded);
    fn close_input(&mut self);
    fn refused(&mut self, refused: Refused);
    fn ended(&mut self, ended: Ended);
}

/// A line for the CLI's stdin, without its newline.
#[derive(Debug)]
pub struct Write {
    pub line: String,
}

#[derive(Debug)]
pub struct Yield {
    pub message: Message,
}

/// A request from the CLI that a caller's callback answers with an Answer event naming id.
#[derive(Debug)]
pub struct Ask {
    pub id: String,
    pub request: InboundRequest,
}

/// The CLI no longer waits for the answer to an open Ask.
#[derive(Debug)]
pub struct Cancel {
    pub id: String,
}

/// Answers the Call whose reference it names: the CLI's response, a refusal or, when unanswered says so, the end that
/// came before an answer.
#[derive(Debug)]
pub struct Resolve {
    pub reference: String,
    pub result: Result<Option<Raw>, Error>,
}

/// An event reached a State that cannot take it, such as one Begin never made.
#[derive(Debug)]
pub struct Refused {
    pub error: Error,
}

/// The query is over. The driver then stops a CLI that still runs, as close() does, or with no CLOSE_GRACE.
#[derive(Debug)]
pub struct Ended {
    pub error: Option<Error>,
    pub no_grace: bool,
}
