use attn_foundation::command::{CODE_USAGE, HandlerError, Refusal, as_refusal};
use attn_protocol::CallerPath;

/// What a command asks of the machine that its caller is on.
#[derive(Default)]
pub struct CallerAsk {
    pub paths: Vec<CallerPath>,
    pub evidence: Vec<String>,
    pub commit: String,
}

/// A path that must lead to something.
pub fn caller_file(argument: &str, value: &str) -> CallerPath {
    CallerPath {
        arg: argument.to_owned(),
        value: value.to_owned(),
        destination: None,
    }
}

/// A path that the command writes to.
pub fn caller_destination(argument: &str, value: &str) -> CallerPath {
    CallerPath {
        destination: Some(true),
        ..caller_file(argument, value)
    }
}

pub fn refuse_caller_problems(problems: &[String]) -> Result<(), Refusal> {
    let message = match problems {
        [] => return Ok(()),
        [problem] => problem.clone(),
        problems => {
            let lines: Vec<String> = problems
                .iter()
                .map(|problem| format!("  - {problem}"))
                .collect();
            format!(
                "{} problems; fix each and run the same command again:\n{}",
                problems.len(),
                lines.join("\n")
            )
        }
    };
    Err(Refusal {
        code: CODE_USAGE.into(),
        message,
        fix: "Fix what the message names and try again.".into(),
        arguments: true,
    })
}

/// Adds to a failure that a path of the caller led to nothing, which may be why.
pub fn explain<T>(absent: &[String], result: Result<T, HandlerError>) -> Result<T, HandlerError> {
    result.map_err(|err| {
        if absent.is_empty() {
            return err;
        }
        let mut explained = as_refusal(&*err);
        for path in absent {
            explained.message = format!("{}\n{path}", explained.message);
        }
        explained.into()
    })
}
