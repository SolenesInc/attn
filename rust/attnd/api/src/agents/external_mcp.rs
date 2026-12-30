use attn_foundation::command::{
    CODE_LIST_AND_REFERENCE, CODE_NO_SUCH_COMMAND, CODE_NO_SUCH_REFERENCE, Refusal, SkillArgs,
    Then, as_refusal, refuse, usage,
};
use attn_network::json::Raw;
use attn_rt::golang::quote;

use crate::prelude::*;
use attnd_base::agents::agent_tools::check_arguments;
use attnd_base::agents::external_mcp::SKILL_TOOL;
use attnd_macros::methods;
use attnd_state::agents::agent_tools::OfferedTools;

#[methods]
impl OfferedTools {
    /// What `skill` answers a client, which has no references to read.
    pub fn external_skill(&self, raw: &Raw) -> Result<Then, Refusal> {
        let args = check_arguments(SKILL_TOOL, raw, &self.tools[SKILL_TOOL].input)?;
        let args: SkillArgs = serde_json::from_value(args).unwrap_or_default();
        let (reference, name) = (args.reference.trim(), args.command.trim());
        let answer = if !name.is_empty() {
            if args.list || !reference.is_empty() {
                return Err(usage("pass one of {reference}, {list} and {command}"));
            }
            self.rules(name).ok_or_else(|| {
                let unknown = format!(
                    "{name} is not a command or a family of commands available to external clients"
                );
                refuse(CODE_NO_SUCH_COMMAND, unknown)
            })?
        } else if args.list && !reference.is_empty() {
            let both = "{list} and {reference} are mutually exclusive; pass one";
            return Err(refuse(CODE_LIST_AND_REFERENCE, both));
        } else if args.list {
            "no bundled references are available to external clients\n".into()
        } else if !reference.is_empty() {
            let missing = format!(
                "no bundled reference {} is available to external clients",
                quote(reference)
            );
            return Err(refuse(CODE_NO_SUCH_REFERENCE, missing));
        } else {
            self.command_map()
        };
        Then::answer::<attn_foundation::command::HandlerError>(&answer)
            .map_err(|err| as_refusal(&*err))
    }
}
