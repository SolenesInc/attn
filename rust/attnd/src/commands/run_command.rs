use attn_asks::reading;
use attn_foundation::command::{Caller, Layer, response};
use attn_protocol::RunCommandMessage;
use attn_rt::{CancelCtx, gojson, golang};

use super::analytics::exit;
use super::output::try_write_stdout;
use super::{block_on, errprintln, stdin_error, stdout_error};
use crate::client::read_object;

/// Answers one command that needs no daemon: the frame comes on stdin and the reply goes to stdout.
pub fn run(_: &[String]) {
    let handlers = reading::handlers(|_| None).into_iter().collect();
    let layer = Layer::without_daemon(handlers).unwrap_or_else(|err| {
        errprintln!("{err}");
        exit(1);
    });
    let read = read_object(&mut std::io::stdin())
        .map_err(|err| stdin_error(&err))
        .and_then(|frame| {
            gojson::parse::<RunCommandMessage>(&frame).map_err(|err| err.to_string())
        });
    let message = read.unwrap_or_else(|err| {
        errprintln!("_run-command: read the run_command frame from stdin: {err}");
        exit(2);
    });
    let background = CancelCtx::background();
    let args = message.args.map_or_else(String::new, |args| {
        golang::json(&args).unwrap_or_else(|err| panic!("write the arguments again: {err}"))
    });
    let answer = block_on(layer.run(background, Caller::default(), &message.command, &args));
    let written = golang::json(&response(answer.map(|then| then.result)))
        .map_err(|err| err.to_string())
        .and_then(|reply| {
            try_write_stdout((reply + "\n").as_bytes()).map_err(|err| stdout_error(&err))
        });
    if let Err(err) = written {
        errprintln!("_run-command: write the reply: {err}");
        exit(1);
    }
}
