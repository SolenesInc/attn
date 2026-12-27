use crate::prelude::*;
use attnd_macros::methods;
use attnd_state::agents::agent_tools::OfferedTools;

pub const PATH: &str = "/v1/mcp";

pub const SKILL_TOOL: &str = "skill";

#[methods]
impl OfferedTools {
    fn command_map(&self) -> String {
        let mut names: Vec<&String> = self.names.iter().collect();
        names.sort();
        let lines = names.into_iter().map(|name| {
            let def = &self.tools[name].def;
            format!(
                "- {} ({}): {}\n",
                def.signature,
                def.effect().as_str(),
                def.title
            )
        });
        let heading = "Commands available to external clients (within your bound profile):\n";
        std::iter::once(heading.to_string()).chain(lines).collect()
    }
}
