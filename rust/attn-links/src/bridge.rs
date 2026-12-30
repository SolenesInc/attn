//! One connection between a home and an outpost: who is on the other side, whether it still answers, and the channels that
//! carry calls, input, terminals, files and chats.

mod attach;
mod bulk;
mod channels;
mod conn;
mod courier;
mod dial;
mod error;
mod hello;
mod hostkey;
mod input;
mod lines;
mod output_credit;
mod output_frame;
mod output_path;
mod raw;
mod server;
mod transport;
#[cfg(test)]
mod value_tests;

pub use attach::{ATTACH_CHANNEL, AttachRequest, AttachStream, Attached, Opened};
pub use bulk::{BULK_CREDIT, BulkStream};
pub use channels::{Handler, Handlers, MAX_CALL_REQUEST, Route, answer, call_header};
pub use conn::{
    ANSWER_TIMER, ANSWER_WITHIN, AnswerDeadline, Conn, HEARTBEAT_INTERVAL, HEARTBEAT_TIMER,
    LOST_AFTER, LOST_TIMER, RECONNECT_INTERVAL, REFUSED_RETRY_INTERVAL, RETRY_TIMER, STALL_AFTER,
    STALL_TIMER, State, States,
};
pub use courier::{COURIER_CHANNEL, CourierHold, CourierRequest, CourierStream};
pub use dial::{DialConfig, NotDialed, Pin, Recognized, dial};
pub use error::{CallErrorCode, CallRejected, Error, Kind, Unanswerable};
pub use hello::{AfterSend, Build, Identity, MoveState, Refusal, version_of};
pub use hostkey::public_host_key;
pub use input::{INPUT_CHANNEL, serve_input};
pub use output_frame::MAX_OUTPUT_FRAME_BYTES;
pub use raw::{Raw, RawControl};
pub use server::{OnConn, Rollback, ServerConfig, serve, serve_conn};
pub use transport::{Channel, NewChannel, RejectReason, Request, Requests};
