use serde::{Deserialize, Deserializer, Serialize, Serializer};

use super::opt::{Raw, parse, present, to_raw, zero};
use super::{OUTPUT_FORMAT_JSON_SCHEMA, Options, optional};

#[derive(Debug, Clone, Default, PartialEq)]
pub struct SystemPrompt {
    pub prompt_type: String,
    pub prompt: Option<Vec<String>>,
    pub preset: String,
    pub append: Option<String>,
    pub exclude_dynamic_sections: Option<bool>,
    pub snapshot: Option<bool>,
}

pub const SYSTEM_PROMPT_CUSTOM: &str = "custom";
pub const SYSTEM_PROMPT_PRESET: &str = "preset";

pub const SYSTEM_PROMPT_DYNAMIC_BOUNDARY: &str = "__SYSTEM_PROMPT_DYNAMIC_BOUNDARY__";

#[derive(Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct SystemPromptObject {
    #[serde(rename = "type", deserialize_with = "zero")]
    prompt_type: String,
    #[serde(skip_deserializing, skip_serializing_if = "Vec::is_empty")]
    prompt: Vec<String>,
    #[serde(deserialize_with = "zero", skip_serializing_if = "String::is_empty")]
    preset: String,
    #[serde(deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    append: Option<String>,
    #[serde(deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    exclude_dynamic_sections: Option<bool>,
    #[serde(deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    snapshot: Option<bool>,
}

impl Serialize for SystemPrompt {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        if self.prompt_type.is_empty() {
            return self.prompt.serialize(s);
        }
        SystemPromptObject {
            prompt_type: self.prompt_type.clone(),
            prompt: self.prompt.clone().unwrap_or_default(),
            preset: self.preset.clone(),
            append: self.append.clone(),
            exclude_dynamic_sections: self.exclude_dynamic_sections,
            snapshot: self.snapshot,
        }
        .serialize(s)
    }
}

impl<'de> Deserialize<'de> for SystemPrompt {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let raw = Raw::deserialize(d)?;
        let text = raw.get();
        if !text.starts_with('{') {
            return Ok(SystemPrompt {
                prompt: Some(prompt_blocks(text).map_err(serde::de::Error::custom)?),
                ..SystemPrompt::default()
            });
        }
        let object: SystemPromptObject = parse(text).map_err(serde::de::Error::custom)?;
        let prompt = super::opt::Obj::lossy(text)
            .raw("prompt")
            .map(|prompt| prompt_blocks(prompt.get()))
            .transpose()
            .map_err(serde::de::Error::custom)?;
        Ok(SystemPrompt {
            prompt_type: object.prompt_type,
            prompt,
            preset: object.preset,
            append: object.append,
            exclude_dynamic_sections: object.exclude_dynamic_sections,
            snapshot: object.snapshot,
        })
    }
}

/// One block for a string, and a list of blocks as it is.
fn prompt_blocks(text: &str) -> Result<Vec<String>, serde_json::Error> {
    if let Ok(one) = parse::<Option<String>>(text) {
        return Ok(vec![one.unwrap_or_default()]);
    }
    let blocks = parse::<Vec<Option<String>>>(text)?;
    Ok(blocks.into_iter().map(Option::unwrap_or_default).collect())
}

fn system_prompt_preset(o: &Options) -> Option<&SystemPrompt> {
    o.system_prompt
        .as_ref()
        .filter(|p| p.prompt_type == SYSTEM_PROMPT_PRESET)
}

pub(super) fn init_append_system_prompt(o: &Options) -> Option<Raw> {
    optional(&system_prompt_preset(o)?.append)
}

pub(super) fn init_exclude_dynamic_sections(o: &Options) -> Option<Raw> {
    optional(&system_prompt_preset(o)?.exclude_dynamic_sections)
}

pub(super) fn init_forward_subagent_text(o: &Options) -> Option<Raw> {
    optional(&o.forward_subagent_text)
}

pub(super) fn init_json_schema(o: &Options) -> Option<Raw> {
    o.output_format
        .as_ref()
        .filter(|format| format.format_type == OUTPUT_FORMAT_JSON_SCHEMA)
        .and_then(|format| format.schema.clone())
}

pub(super) fn init_prompt_suggestions(o: &Options) -> Option<Raw> {
    optional(&o.prompt_suggestions)
}

pub(super) fn init_system_prompt(o: &Options) -> Option<Raw> {
    match &o.system_prompt {
        None => Some(to_raw(&[""])),
        Some(p) if p.prompt_type == SYSTEM_PROMPT_PRESET => None,
        Some(p) => Some(to_raw(&p.prompt)),
    }
}

pub(super) fn init_system_prompt_snapshot(o: &Options) -> Option<Raw> {
    let prompt = o
        .system_prompt
        .as_ref()
        .filter(|p| !p.prompt_type.is_empty())?;
    optional(&prompt.snapshot)
}

pub(super) fn init_tool_aliases(o: &Options) -> Option<Raw> {
    optional(&o.tool_aliases)
}
