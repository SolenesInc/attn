mod help_generated;
mod store;
mod table_generated;

use super::{Run, Stop, USAGE_UNKNOWN_COMMAND, print_stdout};
use crate::client::Reply;
use crate::command::{self, Command, Family, Parsed};
use attn::go::quote::quote;
use attn_protocol::{
    DocCommentResult, DocEditResult, DocPatchResult, DocReadResult, DocReplyResult,
    DocThreadsResult,
};

struct Doc;

fn combined_help() -> String {
    format!("{}\n{}", help_generated::GROUP_HELP, store::help())
}

pub fn run(run: &mut Run<'_>, args: &[String]) -> Result<(), Stop> {
    let Some(verb) = args
        .first()
        .filter(|verb| !matches!(verb.as_str(), "-h" | "--help"))
    else {
        print_stdout(&combined_help());
        return Ok(());
    };
    match verb.as_str() {
        "read" | "edit" | "patch" | "comment" | "reply" | "threads" => {
            super::warn_if_stale(run.paths);
            command::run_group(run, &Doc, args)
        }
        "define" | "undefine" | "collections" | "put" | "get" | "delete" | "query" | "count" => {
            store::run(run, args)
        }
        other => {
            run.usage_error = Some(USAGE_UNKNOWN_COMMAND);
            eprint!(
                "doc: unknown command {}\n{}",
                quote(other.as_bytes()),
                combined_help()
            );
            Err(Stop(2))
        }
    }
}

impl Family for Doc {
    fn group(&self) -> &'static str {
        "doc"
    }

    fn flags(&self) -> &'static [&'static str] {
        table_generated::FLAGS
    }

    fn commands(&self) -> &'static [Command] {
        table_generated::COMMANDS
    }

    fn group_help(&self) -> &'static str {
        help_generated::GROUP_HELP
    }

    fn help(&self, verb: &str) -> &'static str {
        help_generated::help(verb)
    }

    fn usage(&self, verb: &str) -> &'static str {
        help_generated::usage(verb)
    }

    fn present(
        &self,
        run: &mut Run<'_>,
        cmd: &Command,
        _parsed: &Parsed,
        reply: &Reply,
    ) -> Result<(), Stop> {
        let result = command::result(reply);
        match cmd.name {
            "read" => {
                let read: DocReadResult = command::decode(run, self, cmd, &result)?;
                print_stdout(&read.content);
                if !read.content.ends_with('\n') && !read.content.is_empty() {
                    print_stdout("\n");
                }
            }
            "edit" => {
                let edited: DocEditResult = command::decode(run, self, cmd, &result)?;
                if edited.dry_run.unwrap_or(false) || edited.outcome == "dry_run" {
                    print_stdout(&format!("dry-run ok for {}\n", edited.path));
                    if let Some(preview) = edited.preview.as_deref() {
                        print_stdout(preview);
                    }
                } else if edited.outcome == "suggested" {
                    print_stdout(&format!(
                        "suggested in {}; the user accepts or dismisses it in the document\n",
                        edited.path
                    ));
                } else {
                    print_stdout(&format!("applied to {}\n", edited.path));
                }
            }
            "patch" => {
                let patched: DocPatchResult = command::decode(run, self, cmd, &result)?;
                if patched.dry_run.unwrap_or(false) {
                    print_stdout(&format!(
                        "dry-run ok for {} ({} ops)\n",
                        patched.path, patched.applied_ops
                    ));
                    if let Some(preview) = patched.preview.as_deref() {
                        print_stdout(preview);
                    }
                } else {
                    print_stdout(&format!(
                        "patched {} ({} ops)\n",
                        patched.path, patched.applied_ops
                    ));
                }
            }
            "comment" => {
                let commented: DocCommentResult = command::decode(run, self, cmd, &result)?;
                print_stdout(&format!(
                    "opened thread {} on {}\n",
                    commented.thread_id, commented.path
                ));
            }
            "reply" => {
                let replied: DocReplyResult = command::decode(run, self, cmd, &result)?;
                let suffix = if replied.resolved { " (resolved)" } else { "" };
                print_stdout(&format!(
                    "replied to thread {}{}\n",
                    replied.thread_id, suffix
                ));
            }
            "threads" => {
                let listed: DocThreadsResult = command::decode(run, self, cmd, &result)?;
                print_stdout(&format!(
                    "{} ({} threads, policy: {})\n",
                    listed.path,
                    listed.threads.len(),
                    listed.policy
                ));
                for thread in &listed.threads {
                    let status = if thread.resolved.unwrap_or(false) {
                        "resolved"
                    } else if thread.orphan.unwrap_or(false) {
                        "unanchored"
                    } else {
                        "open"
                    };
                    let quote = if thread.quote.is_empty() {
                        "overall note".to_owned()
                    } else {
                        format!("\"{}\"", thread.quote)
                    };
                    print_stdout(&format!(
                        "- {} [{} {}] {}\n",
                        thread.id, thread.kind, status, quote
                    ));
                    for msg in &thread.messages {
                        let who = msg
                            .author
                            .name
                            .as_deref()
                            .unwrap_or(msg.author.kind.as_str());
                        print_stdout(&format!("  {who}: {}\n", msg.text));
                    }
                }
            }
            _ => {}
        }
        Ok(())
    }
}
