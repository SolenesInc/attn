pub mod start;
pub mod target;

use attn_protocol::{HomeMove, HomeMoveResultMessage};

/// What a command of the move answers, and whether the daemon exits once the caller has it.
pub struct Answer {
    pub home_move: HomeMove,
    pub exits: bool,
}

pub type Answered = Result<Answer, String>;

pub fn exit_for_move() {
    unsafe { libc::kill(libc::getpid(), libc::SIGTERM) };
}

/// What an app hears of a command of the move.
pub fn home_move_result(
    request_id: String,
    moved: Result<HomeMove, String>,
) -> HomeMoveResultMessage {
    let (home_move, error) = match moved {
        Ok(home_move) => (Some(home_move), None),
        Err(error) => (None, Some(error)),
    };
    HomeMoveResultMessage {
        request_id,
        success: error.is_none(),
        home_move,
        error,
        ..HomeMoveResultMessage::new()
    }
}
