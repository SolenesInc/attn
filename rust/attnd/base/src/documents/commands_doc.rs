use attn_foundation::setting;
use attn_rt::golang::quote;
use attn_rt::golang::text::to_lower;

/// Which edits of an agent wait as suggestions.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AgentEditPolicy {
    SuggestAll,
    SuggestOnYours,
    ApplyAll,
}

impl AgentEditPolicy {
    pub fn parse(value: &str) -> Result<AgentEditPolicy, String> {
        match to_lower(value.trim()).as_str() {
            "" | "suggest_on_yours" => Ok(AgentEditPolicy::SuggestOnYours),
            "suggest_all" => Ok(AgentEditPolicy::SuggestAll),
            "apply_all" => Ok(AgentEditPolicy::ApplyAll),
            _ => Err(format!(
                "{} is suggest_all, suggest_on_yours or apply_all, not {}",
                setting::NOTEBOOK_AGENT_EDITS.key,
                quote(value)
            )),
        }
    }
}
