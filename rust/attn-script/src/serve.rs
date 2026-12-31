use std::cell::RefCell;
use std::io::{BufRead, BufReader, Read, Write};
use std::rc::Rc;
use std::sync::mpsc;
use std::thread;

use crate::engine::execute_on_this_thread;
use crate::script::{Job, Message, decode_line, encode_line};

const STACK: usize = 8 << 20; // The 8 MB that Go's threads have for C. A script may use 512 KB of it.

/// The child's side of [`crate::run`]. The caller ends the process when it returns: a script may still run.
pub fn serve(
    input: impl Read + Send + 'static,
    output: impl Write + Send + 'static,
) -> Result<(), String> {
    let mut input = BufReader::new(input);
    let first = read_message(&mut input).map_err(|err| format!("read the job: {err}"))?;
    let job = first.job.ok_or("the first message is not a job")?;
    let (answers, answered) = mpsc::channel();
    let (ended, end) = mpsc::channel();

    let closed = ended.clone();
    #[expect(
        clippy::disallowed_methods,
        reason = "script child process runs outside the daemon runtime"
    )]
    let reader = thread::Builder::new().spawn(move || {
        let why = loop {
            match read_message(&mut input).map(|message| message.answer) {
                Ok(Some(answer)) => {
                    let _ = answers.send(answer);
                }
                Ok(None) => break "a message after the job is not an answer".to_string(),
                Err(err) => break err,
            }
        };
        let why = format!("the pipe closed before the script ended: {why}");
        let _ = closed.send(Err(why));
    });
    #[expect(
        clippy::disallowed_methods,
        reason = "script child process runs outside the daemon runtime"
    )]
    let script = thread::Builder::new().stack_size(STACK).spawn(move || {
        let _ = ended.send(run_script(job, output, answered));
    });
    reader
        .and(script)
        .map_err(|err| format!("start a thread: {err}"))?;
    end.recv().map_err(|err| err.to_string())?
}

fn run_script(
    job: Job,
    output: impl Write + 'static,
    answered: mpsc::Receiver<crate::Answer>,
) -> Result<(), String> {
    let output = Rc::new(RefCell::new(output));
    let calls = output.clone();
    let done = execute_on_this_thread(job, move |line| {
        let mut calls = calls.borrow_mut();
        let _ = calls.write_all(line).and_then(|()| calls.flush());
        answered.recv().unwrap_or_else(|_| wait_for_the_end())
    });
    let done = Message {
        done: Some(done),
        ..Message::default()
    };
    let mut output = output.borrow_mut();
    let sent = output.write_all(&encode_line(&done));
    sent.and_then(|()| output.flush())
        .map_err(|err| err.to_string())
}

fn wait_for_the_end() -> ! {
    loop {
        thread::park();
    }
}

fn read_message(input: &mut impl BufRead) -> Result<Message, String> {
    let mut line = Vec::new();
    match input.read_until(b'\n', &mut line) {
        Ok(0) => Err("EOF".into()),
        Ok(_) => decode_line(&line).map_err(|err| err.to_string()),
        Err(err) => Err(err.to_string()),
    }
}
