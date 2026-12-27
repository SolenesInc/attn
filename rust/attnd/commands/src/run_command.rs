use attn_asks::reading;
use attn_foundation::command::{Caller, Layer, Reply};
use attn_protocol::RunCommandMessage;
use attn_rt::{CancelCtx, gojson, golang};

use crate::analytics::exit;
use crate::client::read_object;
use crate::{stdin_error, stdout_error};
use attnd_base::commands::block_on;
use attnd_base::commands::output::try_write_stdout;
use attnd_base::errprintln;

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
    let written = golang::json(&Reply::of(answer).0)
        .map_err(|err| err.to_string())
        .and_then(|reply| {
            try_write_stdout((reply + "\n").as_bytes()).map_err(|err| stdout_error(&err))
        });
    if let Err(err) = written {
        errprintln!("_run-command: write the reply: {err}");
        exit(1);
    }
}
