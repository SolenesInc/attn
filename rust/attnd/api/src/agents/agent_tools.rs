use std::collections::HashMap;

use attn_foundation::command::{CODE_USAGE, Refusal};
use attn_modules::catalog::SearchArg;
use attn_network::json::Raw;
use serde::Deserialize;
use serde_json::value::RawValue;

use attnd_base::agents::agent_tools::{check_arguments, tool_catalog};
use attnd_macros::methods;
use attnd_state::agents::agent_tools::{AgentTool, OfferedTools, ToolDefinition};

#[methods]
impl ToolDefinition {
    fn search_args(&self) -> Vec<SearchArg> {
        #[derive(Default, Deserialize)]
        #[serde(default)]
        struct Items {
            r#type: String,
        }
        #[derive(Default, Deserialize)]
        #[serde(default)]
        struct Property {
            r#type: String,
            description: String,
            r#enum: Vec<String>,
            items: Items,
        }
        #[derive(Default, Deserialize)]
        #[serde(default)]
        struct Input {
            properties: HashMap<String, Property>,
            required: Vec<String>,
        }
        let mut input: Input = self.input_schema.read().unwrap_or_default();
        let command = tool_catalog().command(&self.command);
        let args = command.iter().flat_map(|command| &command.args);
        args.filter_map(|arg| {
            let taken = input.properties.remove(&arg.name)?;
            let type_name = match &taken.items.r#type[..] {
                "" => taken.r#type,
                items => format!("{} of {items}", taken.r#type),
            };
            Some(SearchArg {
                name: arg.name.clone(),
                type_name,
                required: input.required.contains(&arg.name),
                values: taken.r#enum,
                doc: taken.description,
            })
        })
        .collect()
    }

    fn full_rules(&self) -> String {
        format!("{}\n\n{}", self.rules(), self.description)
    }

    /// How the command is called, with a line for each argument.
    pub fn rules(&self) -> String {
        let mut rules = self.signature.clone();
        for arg in self.search_args() {
            rules += &format!("\n- {}: {}", arg.name, arg.type_name);
            if !arg.values.is_empty() {
                rules += &format!(", one of {}", arg.values.join(", "));
            }
            if !arg.doc.is_empty() {
                rules += &format!(". {}", arg.doc);
            }
        }
        rules
    }
}

#[methods]
impl OfferedTools {
    /// The rules of a command, or a line for each command of a family.
    pub fn rules(&self, name: &str) -> Option<String> {
        let name = name.replace([' ', '-'], "_");
        let name = name.strip_prefix("attn_").unwrap_or(&name);
        let family = format!("{name}_");
        let (mut parts, mut lines) = (Vec::new(), Vec::new());
        for offered_name in &self.names {
            let def = &self.tools[offered_name].def;
            if def.name == name {
                parts.push(def.full_rules());
            }
            if def.name.starts_with(&family) {
                lines.push(format!("{}: {}", def.signature, def.title));
            }
        }
        if !lines.is_empty() {
            parts.push(lines.join("\n"));
        }
        (!parts.is_empty()).then(|| parts.join("\n\n"))
    }
}

#[methods]
impl AgentTool {
    /// The part of a result that the command's receipt keeps.
    pub fn answer(&self, result: &RawValue) -> Box<RawValue> {
        if self.receipt.whole() {
            return result.to_owned();
        }
        let whole = serde_json::from_str(result.get()).unwrap_or_default();
        serde_json::value::to_raw_value(&self.receipt.of(whole)).unwrap_or_default()
    }

    /// A refusal of how the command was called, with the rules for calling it.
    pub fn with_rules(&self, refusal: Refusal) -> Refusal {
        if refusal.code != CODE_USAGE {
            return refusal;
        }
        Refusal {
            fix: format!("{}\n{}", refusal.fix, self.def.rules())
                .trim()
                .into(),
            ..refusal
        }
    }

    pub fn check(&self, args: &Raw) -> Result<(), Refusal> {
        match check_arguments(&self.def.name, args, &self.input) {
            Ok(_) => Ok(()),
            Err(refusal) => Err(self.with_rules(refusal)),
        }
    }
}
