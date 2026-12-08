mod help_generated;
mod table_generated;

use super::{Run, Stop, print_stdout};
use crate::client::Reply;
use crate::command::{self, Command, Family, Parsed};
use attn_protocol::{
    ArtifactListResult, ArtifactPublishResult, ArtifactShowResult, ArtifactSummary,
    ArtifactWithdrawResult,
};
use std::fmt::Write as _;

struct Artifact;

pub fn run(run: &mut Run<'_>, args: &[String]) -> Result<(), Stop> {
    if args.first().is_some_and(|verb| !verb.starts_with('-')) {
        super::warn_if_stale(run.paths);
    }
    command::run_group(run, &Artifact, args)
}

fn summary_line(artifact: &ArtifactSummary) -> String {
    let states = if artifact.states.is_empty() {
        String::new()
    } else {
        format!(" states {}", artifact.states.join(","))
    };
    format!(
        "{}  {}  version {}, {} bytes ({} kept){}",
        artifact.name,
        artifact.address,
        artifact.version,
        artifact.bytes,
        artifact.kept_bytes,
        states
    )
}

impl Family for Artifact {
    fn group(&self) -> &'static str {
        "artifact"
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
        let label = format!("artifact {}", cmd.name);
        let fail = |run: &mut Run<'_>, error| run.fail_send(&label, &error);
        let text = match cmd.name {
            "publish" => {
                let published: ArtifactPublishResult = result.whole().map_err(|e| fail(run, e))?;
                let mut text = summary_line(&published.artifact);
                let _ = write!(text, "\nlook at it on this machine: {}", published.url);
                if published.unchanged {
                    text.push_str("\nunchanged: the same bytes as the latest version");
                }
                for warning in &published.warnings {
                    let _ = write!(text, "\nwarning: {warning}");
                }
                text
            }
            "list" => {
                let listed: ArtifactListResult = result.whole().map_err(|e| fail(run, e))?;
                if listed.artifacts.is_empty() {
                    "no artifacts".to_string()
                } else {
                    listed
                        .artifacts
                        .iter()
                        .map(summary_line)
                        .collect::<Vec<_>>()
                        .join("\n")
                }
            }
            "show" => {
                let shown: ArtifactShowResult = result.whole().map_err(|e| fail(run, e))?;
                let mut text = summary_line(&shown.artifact);
                for version in &shown.versions {
                    let _ = write!(
                        text,
                        "\n  version {}: {} bytes, published {}",
                        version.version, version.bytes, version.published_at
                    );
                }
                text
            }
            _ => {
                let withdrawn: ArtifactWithdrawResult = result.whole().map_err(|e| fail(run, e))?;
                format!(
                    "withdrew {} and its {} versions",
                    withdrawn.artifact.name, withdrawn.artifact.version
                )
            }
        };
        print_stdout(&(text + "\n"));
        Ok(())
    }
}
