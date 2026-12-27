use attn_markdown::json::Value;
use attn_rt::golang::compact_json;
use serde_json::value::RawValue;

use attnd_macros::methods;
use attnd_state::modules::module_data::ModuleKey;

#[methods]
impl ModuleKey {
    pub fn new(profile: &str, module: &str) -> ModuleKey {
        ModuleKey {
            profile: profile.into(),
            module: module.into(),
        }
    }
}

pub fn raw(value: &Value) -> Option<Box<RawValue>> {
    RawValue::from_string(compact_json(&value.to_string())).ok()
}
