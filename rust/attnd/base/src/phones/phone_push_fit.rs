use attn_rt::golang;
use serde::Serialize;

#[derive(Clone, Default, Serialize)]
pub struct PushAskChoice {
    pub label: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub description: String,
}

#[derive(Clone, Default, Serialize)]
pub struct PushAsk {
    #[serde(skip_serializing_if = "String::is_empty")]
    pub question_key: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub question_kind: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub prompt: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub choices: Vec<PushAskChoice>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub recommended: String,
    pub question_count: usize,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub inline_reply: bool,
}

#[derive(Clone, Default, Serialize)]
pub struct PushApproval {
    pub call: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub patterns: Vec<String>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub partial: bool,
}

#[derive(Clone, Default, Serialize)]
pub struct PushNote {
    pub v: i64,
    #[serde(rename = "type")]
    pub kind_of_push: &'static str,
    pub id: String,
    pub time: i64,
    pub home_id: String,
    pub home_name: String,
    pub profile_id: String,
    pub profile_name: String,
    pub session_id: String,
    pub title: String,
    pub kind: String,
    pub text: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub ask_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ask: Option<PushAsk>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub approval: Option<PushApproval>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub chat_reply: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub inline_reply: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub truncated: bool,
}

impl PushNote {
    pub fn encoded(&self) -> Result<Vec<u8>, String> {
        let written = golang::json(self).map_err(|err| err.to_string())?;
        Ok(written.into_bytes())
    }

    pub fn size(&self) -> usize {
        self.encoded().map_or(usize::MAX, |encoded| encoded.len())
    }
}
