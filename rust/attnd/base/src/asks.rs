pub mod answering;
pub mod ask_command_runs;
pub mod attachments;
pub mod drafts;
pub mod projections;
pub mod quick_captures;
pub mod reading;
pub mod seed_asks;

pub const ASK_GONE: &str = "this ask was already answered or withdrawn";

pub fn one_of(what: &str, value: &str, choices: &[&str]) -> Result<(), String> {
    match choices.contains(&value) {
        true => Ok(()),
        false => Err(format!(
            "invalid {what}: {value} (must be {})",
            choices.join(", ")
        )),
    }
}
