//! The commands that read out what attn carries for an agent: its skill, the rules of a command, and its guide.

use std::future::ready;

use attn_foundation::command::{
    CODE_LIST_AND_REFERENCE, CODE_NO_SUCH_COMMAND, CODE_NO_SUCH_REFERENCE, CODE_NO_SUCH_TOPIC,
    GuideArgs, Handler, HandlerError, SkillArgs, Then, refuse, typed, usage,
};
use attn_rt::golang::{quote, tolerant_text};
use attn_transcript::attnskill::{skill_file, skill_reference_names};
use attn_transcript::prompts::attn_map;

/// attn's guide. The error of a topic names the topics there are.
#[derive(Clone, Copy)]
pub struct Guide {
    pub index: fn() -> String,
    pub topic: fn(&str) -> Result<String, String>,
}

pub fn handlers(
    command_rules: impl Fn(&str) -> Option<String> + Send + Sync + 'static,
    guide: Guide,
) -> [(&'static str, Handler); 2] {
    let skill =
        typed(move |_, caller, args| ready(run_skill(&args, &command_rules, caller.through_tools)));
    let guide = typed(move |_, _, args| ready(run_guide(&args, guide)));
    [("skill", skill), ("guide", guide)]
}

fn run_skill(
    args: &SkillArgs,
    command_rules: impl Fn(&str) -> Option<String>,
    through_tools: bool,
) -> Result<Then, HandlerError> {
    let (reference, name) = (args.reference.trim(), args.command.trim());
    if !name.is_empty() {
        if args.list || !reference.is_empty() {
            return Err(usage("pass one of {reference}, {list} and {command}").into());
        }
        let Some(rules) = command_rules(name) else {
            let unknown = format!("{name} is not a command or a family of commands");
            return Err(refuse(CODE_NO_SUCH_COMMAND, unknown).into());
        };
        return Then::answer(&rules);
    }
    if args.list && !reference.is_empty() {
        let both = "{list} and {reference} are mutually exclusive; pass one";
        return Err(refuse(CODE_LIST_AND_REFERENCE, both).into());
    }
    if args.list {
        return Then::answer(&(skill_reference_names().join("\n") + "\n"));
    }
    if reference.is_empty() {
        return Then::teach(attn_map(through_tools) + "\n");
    }
    let file = reference.strip_suffix(".md").unwrap_or(reference);
    let Some(content) = skill_file(&format!("references/{file}.md")) else {
        let missing = format!(
            "no bundled reference {}; bundled references: {}",
            quote(reference),
            skill_reference_names().join(", ")
        );
        return Err(refuse(CODE_NO_SUCH_REFERENCE, missing).into());
    };
    Then::teach(tolerant_text(content))
}

fn run_guide(args: &GuideArgs, guide: Guide) -> Result<Then, HandlerError> {
    if args.topic.is_empty() {
        return Then::answer(&(guide.index)());
    }
    match (guide.topic)(&args.topic) {
        Ok(page) => Then::answer(&page),
        Err(missing) => Err(refuse(CODE_NO_SUCH_TOPIC, missing).into()),
    }
}
