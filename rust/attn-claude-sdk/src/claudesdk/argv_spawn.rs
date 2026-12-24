use serde::{Deserialize, Deserializer, Serialize, Serializer};

use super::opt::{Float, Obj, Raw, parse, present, present_raw, zero};
use super::{Error, Options, extra_args_settings, js_number, json_stringify};

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SpawnState {}

#[derive(Debug, Clone, PartialEq)]
pub enum ToolsOption {
    Names(Vec<String>),
    Preset(String),
}

pub const TOOLS_PRESET_CLAUDE_CODE: &str = "claude_code";

impl Default for ToolsOption {
    fn default() -> Self {
        ToolsOption::Preset(String::new())
    }
}

impl Serialize for ToolsOption {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        #[derive(Serialize)]
        struct Preset<'a> {
            #[serde(rename = "type")]
            option_type: &'a str,
            preset: &'a str,
        }
        match self {
            ToolsOption::Names(names) => names.serialize(s),
            ToolsOption::Preset(preset) => Preset {
                option_type: "preset",
                preset,
            }
            .serialize(s),
        }
    }
}

impl<'de> Deserialize<'de> for ToolsOption {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let raw = Raw::deserialize(d)?;
        if raw.get().starts_with('[') {
            return parse::<Vec<Option<String>>>(raw.get())
                .map(|names| {
                    ToolsOption::Names(names.into_iter().map(Option::unwrap_or_default).collect())
                })
                .map_err(serde::de::Error::custom);
        }
        match Obj::read(raw.get()).and_then(|o| o.checked::<String>("preset")) {
            Some(preset) => Ok(ToolsOption::Preset(preset)),
            None => Err(serde::de::Error::custom(
                "tools is a list of names or a preset",
            )),
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ThinkingConfig {
    #[serde(rename = "type", deserialize_with = "zero")]
    pub thinking_type: String,
    #[serde(deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    pub budget_tokens: Option<Float>,
    #[serde(deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    pub display: Option<String>,
}

pub const THINKING_ADAPTIVE: &str = "adaptive";
pub const THINKING_ENABLED: &str = "enabled";
pub const THINKING_DISABLED: &str = "disabled";

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct TaskBudget {
    #[serde(deserialize_with = "zero")]
    pub total: Float,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct OutputFormat {
    #[serde(rename = "type", deserialize_with = "zero")]
    pub format_type: String,
    #[serde(deserialize_with = "present_raw")]
    pub schema: Option<Raw>,
}

pub const OUTPUT_FORMAT_JSON_SCHEMA: &str = "json_schema";

pub const EFFORT_LOW: &str = "low";
pub const EFFORT_MEDIUM: &str = "medium";
pub const EFFORT_HIGH: &str = "high";
pub const EFFORT_XHIGH: &str = "xhigh";
pub const EFFORT_MAX: &str = "max";

pub const SDK_BETA_CONTEXT_1M: &str = "context-1m-2025-08-07";

fn flag(name: &str) -> Vec<String> {
    vec![name.to_string()]
}

fn flag_if(set: Option<bool>, name: &str) -> Vec<String> {
    if set.unwrap_or(false) {
        return flag(name);
    }
    Vec::new()
}

pub(super) fn argv_executable_args(o: &Options) -> Vec<String> {
    o.executable_args.clone().unwrap_or_default()
}

pub(super) fn argv_output_format(_o: &Options) -> Vec<String> {
    vec!["--output-format".to_string(), "stream-json".to_string()]
}

pub(super) fn argv_verbose(_o: &Options) -> Vec<String> {
    flag("--verbose")
}

pub(super) fn argv_input_format(_o: &Options) -> Vec<String> {
    vec!["--input-format".to_string(), "stream-json".to_string()]
}

pub(super) fn argv_thinking(o: &Options) -> Vec<String> {
    let Some(t) = &o.thinking else {
        if o.max_thinking_tokens == Some(Float(0.0)) {
            return flag(&format!("--thinking={THINKING_DISABLED}"));
        }
        return Vec::new();
    };
    match t.thinking_type.as_str() {
        THINKING_ADAPTIVE => flag(&format!("--thinking={THINKING_ADAPTIVE}")),
        THINKING_ENABLED if t.budget_tokens.is_none() => {
            flag(&format!("--thinking={THINKING_ADAPTIVE}"))
        }
        THINKING_DISABLED => flag(&format!("--thinking={THINKING_DISABLED}")),
        _ => Vec::new(),
    }
}

pub(super) fn argv_max_thinking_tokens(o: &Options) -> Vec<String> {
    let tokens = match &o.thinking {
        Some(t) => t
            .budget_tokens
            .filter(|_| t.thinking_type == THINKING_ENABLED),
        None => o.max_thinking_tokens.filter(|tokens| tokens.0 != 0.0),
    };
    tokens
        .iter()
        .map(|tokens| format!("--max-thinking-tokens={}", js_number(tokens.0)))
        .collect()
}

pub(super) fn argv_thinking_display(o: &Options) -> Vec<String> {
    let display = o
        .thinking
        .as_ref()
        .filter(|t| t.thinking_type != THINKING_DISABLED)
        .and_then(|t| t.display.as_ref());
    display
        .iter()
        .map(|display| format!("--thinking-display={display}"))
        .collect()
}

pub(super) fn argv_effort(o: &Options) -> Vec<String> {
    value_flag("--effort", o.effort.as_deref().unwrap_or_default())
}

pub(super) fn argv_max_turns(o: &Options) -> Vec<String> {
    o.max_turns
        .iter()
        .filter(|turns| turns.0 != 0.0)
        .map(|turns| format!("--max-turns={}", js_number(turns.0)))
        .collect()
}

pub(super) fn argv_max_budget_usd(o: &Options) -> Vec<String> {
    o.max_budget_usd
        .iter()
        .map(|budget| format!("--max-budget-usd={}", js_number(budget.0)))
        .collect()
}

pub(super) fn argv_task_budget(o: &Options) -> Vec<String> {
    o.task_budget
        .iter()
        .map(|budget| format!("--task-budget={}", js_number(budget.total.0)))
        .collect()
}

pub(super) fn argv_model(o: &Options) -> Vec<String> {
    value_flag("--model", o.model.as_deref().unwrap_or_default())
}

pub(super) fn argv_betas(o: &Options) -> Vec<String> {
    list_flag("--betas", o.betas.as_deref().unwrap_or_default())
}

pub(super) fn argv_debug(o: &Options) -> Vec<String> {
    flag_if(o.debug, "--debug")
}

pub(super) fn argv_json_schema(o: &Options) -> Vec<String> {
    o.output_format
        .iter()
        .filter(|format| format.format_type == OUTPUT_FORMAT_JSON_SCHEMA)
        .filter_map(|format| format.schema.as_ref())
        .map(|schema| format!("--json-schema={}", json_stringify(schema.get())))
        .collect()
}

pub(super) fn argv_debug_file(o: &Options) -> Vec<String> {
    value_flag("--debug-file", o.debug_file.as_deref().unwrap_or_default())
}

pub(super) fn argv_permission_prompt_tool(o: &Options) -> Vec<String> {
    if o.can_use_tool.is_some() {
        return flag("--permission-prompt-tool=stdio");
    }
    value_flag(
        "--permission-prompt-tool",
        o.permission_prompt_tool_name.as_deref().unwrap_or_default(),
    )
}

pub(super) fn argv_disallowed_tools(o: &Options) -> Vec<String> {
    list_flag(
        "--disallowedTools",
        o.disallowed_tools.as_deref().unwrap_or_default(),
    )
}

pub(super) fn argv_tools(o: &Options) -> Vec<String> {
    match &o.tools {
        Some(ToolsOption::Names(names)) => flag(&format!("--tools={}", names.join(","))),
        Some(ToolsOption::Preset(preset)) if preset == TOOLS_PRESET_CLAUDE_CODE => {
            flag("--tools=default")
        }
        _ => Vec::new(),
    }
}

pub(super) fn argv_permission_mode(o: &Options) -> Vec<String> {
    value_flag(
        "--permission-mode",
        o.permission_mode.as_deref().unwrap_or_default(),
    )
}

pub(super) fn argv_include_hook_events(o: &Options) -> Vec<String> {
    flag_if(o.include_hook_events, "--include-hook-events")
}

pub(super) fn argv_include_partial_messages(o: &Options) -> Vec<String> {
    flag_if(o.include_partial_messages, "--include-partial-messages")
}

pub(super) fn argv_add_dir(o: &Options) -> Vec<String> {
    o.additional_directories
        .iter()
        .flatten()
        .map(|dir| format!("--add-dir={dir}"))
        .collect()
}

pub(super) fn argv_project_config_root(o: &Options) -> Vec<String> {
    o.project_config_root
        .iter()
        .map(|root| format!("--project-config-root={root}"))
        .collect()
}

pub(super) fn argv_extra_args(o: &Options) -> Vec<String> {
    let mut args = Vec::new();
    let folded = extra_args_settings(o).is_some();
    for (key, value) in o.extra_args.iter().flat_map(|extra| extra.iter()) {
        if folded && key == "settings" {
            continue;
        }
        match value.get() {
            None => args.push(format!("--{key}")),
            Some(value) if value.starts_with('-') => args.push(format!("--{key}={value}")),
            Some(value) => args.extend([format!("--{key}"), value.clone()]),
        }
    }
    args
}

pub(super) fn refuse_spawn(o: &Options) -> Result<(), Error> {
    let fallback = o.fallback_model.as_deref().unwrap_or_default();
    if !fallback.is_empty() && fallback == o.model.as_deref().unwrap_or_default() {
        return Err(Error::Option {
            option: "fallbackModel".into(),
            reason: "equals model; pick another fallback or leave it unset".into(),
        });
    }
    refuse_unsendable(o)
}

/// JSON has no way to write a number that is not finite.
fn refuse_unsendable(o: &Options) -> Result<(), Error> {
    let numbers = [
        ("loadTimeoutMs", o.load_timeout_ms),
        (
            "thinking",
            o.thinking.as_ref().and_then(|t| t.budget_tokens),
        ),
        ("maxThinkingTokens", o.max_thinking_tokens),
        ("maxTurns", o.max_turns),
        ("maxBudgetUsd", o.max_budget_usd),
        ("taskBudget", o.task_budget.as_ref().map(|b| b.total)),
    ];
    let timeouts = o
        .hooks
        .iter()
        .flat_map(|events| events.iter())
        .flat_map(|(_, matchers)| matchers)
        .map(|matcher| ("hooks", matcher.timeout));
    for (option, number) in numbers.into_iter().chain(timeouts) {
        let Some(Float(number)) = number.filter(|n| !n.0.is_finite()) else {
            continue;
        };
        let value = if number.is_nan() {
            "NaN"
        } else if number > 0.0 {
            "+Inf"
        } else {
            "-Inf"
        };
        return Err(Error::Option {
            option: option.into(),
            reason: format!("cannot be sent to Claude Code: json: unsupported value: {value}"),
        });
    }
    Ok(())
}

pub(super) fn value_flag(name: &str, value: &str) -> Vec<String> {
    if value.is_empty() {
        return Vec::new();
    }
    vec![format!("{name}={value}")]
}

fn list_flag(name: &str, values: &[String]) -> Vec<String> {
    if values.is_empty() {
        return Vec::new();
    }
    vec![format!("{name}={}", values.join(","))]
}
