//! The commands that read out what attn carries for an agent: its skill, the rules of a command, and its guide.

use std::future::ready;

use attn_foundation::command::{
    CODE_LIST_AND_REFERENCE, CODE_NO_SUCH_COMMAND, CODE_NO_SUCH_REFERENCE, CODE_NO_SUCH_TOPIC,
    Caller, GuideArgs, Handler, HandlerError, SkillArgs, Then, refuse, typed_legacy, usage,
};
use attn_modules::guide;
use attn_rt::golang::{quote, tolerant_text};
use attn_transcript::attnskill::{skill_file, skill_reference_names};
use attn_transcript::prompts::attn_map;

pub fn handlers(
    command_rules: impl Fn(&str) -> Option<String> + Send + Sync + 'static,
) -> [(&'static str, Handler); 2] {
    let skill =
        typed_legacy(move |_, caller, args| ready(run_skill(&caller, &args, &command_rules)));
    let guide = typed_legacy(|_, _, args| ready(run_guide(&args)));
    [("skill", skill), ("guide", guide)]
}

pub fn run_skill(
    caller: &Caller,
    args: &SkillArgs,
    command_rules: impl Fn(&str) -> Option<String>,
) -> Result<Then, HandlerError> {
    let (reference, name) = (args.reference.trim(), args.command.trim());
    if !name.is_empty() {
        if args.list || !reference.is_empty() {
            return Err(usage("pass one of {reference}, {list} and {command}").into());
        }
        if let Some(tool) = caller.launch_tool(name) {
            return Then::answer(&tool.rules);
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
        let lines = caller.launch_tools.iter().map(|tool| &tool.map_line[..]);
        let lines: Vec<_> = lines.collect();
        return Then::teach(attn_map(caller.through_tools, &lines) + "\n");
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

pub fn run_guide(args: &GuideArgs) -> Result<Then, HandlerError> {
    if args.topic.is_empty() {
        return Then::answer(&guide::index());
    }
    match guide::topic(&args.topic) {
        Ok(page) => Then::answer(&page),
        Err(missing) => Err(refuse(CODE_NO_SUCH_TOPIC, missing).into()),
    }
}
