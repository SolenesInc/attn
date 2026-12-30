use serde::{Deserialize, Deserializer, Serialize};

use super::render_text;

/// Go writes null for a list that has nothing.
fn list<'de, D: Deserializer<'de>>(from: D) -> Result<Vec<String>, D::Error> {
    Ok(Option::deserialize(from)?.unwrap_or_default())
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct Launch {
    pub self_report_pull_requests: bool,
    pub garden: bool,
    pub garden_beds: String,
    pub asks: bool,
    pub vent: bool,
    pub tool_vents: bool,
    /// The features that were on when the session launched, by their setting keys.
    #[serde(deserialize_with = "list")]
    pub settings: Vec<String>,
    pub chat: bool,
    pub crew: String,
    pub bot: LaunchBot,
    /// A bot started the session, itself or through others.
    pub bot_worker: bool,
    pub agent_tools: bool,
    pub intent_map: String,
    pub claude_code_peer_tools: bool,
    pub profile_instructions: LaunchProfileInstructions,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct LaunchProfileInstructions {
    pub text: String,
    /// The text is only the start of what the user wrote.
    pub cut: bool,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct LaunchBot {
    #[serde(rename = "ID")]
    pub id: String,
    pub name: String,
    pub folder: String,
    pub instructions: String,
    /// One line for each skill, empty for none.
    pub skills: String,
    pub cleared: bool,
    pub in_bot_chat: bool,
}

impl Launch {
    pub(super) fn on(&self, setting: &str) -> bool {
        self.settings.iter().any(|on| on == setting)
    }

    pub fn instructions(&self) -> String {
        let flag = |on| if on { "true" } else { "false" };
        let shell_hints = &self.shell_hints();
        let values = [
            (
                "self_report_pull_requests",
                flag(self.self_report_pull_requests),
            ),
            ("garden_available", flag(self.garden)),
            ("asks_enabled", flag(self.asks)),
            ("vent_enabled", flag(self.vent)),
            ("tool_vents_enabled", flag(self.tool_vents)),
            ("modules_enabled", flag(self.on("modules_enabled"))),
            ("artifacts_enabled", flag(self.on("artifacts_enabled"))),
            ("chat_session", flag(self.chat)),
            ("bot_instructions_cleared", flag(self.bot.cleared)),
            ("bot_chat", flag(self.bot.in_bot_chat)),
            ("bot_worker", flag(self.bot_worker)),
            ("agent_tools", flag(self.agent_tools)),
            ("claude_code_peer_tools", flag(self.claude_code_peer_tools)),
            ("garden_beds", &self.garden_beds),
            ("shell_hints", shell_hints),
            ("crew_priming", &self.crew),
            ("bot_name", &self.bot.name),
            ("bot_id", &self.bot.id),
            ("bot_folder", &self.bot.folder),
            ("bot_instructions", &self.bot.instructions),
            ("bot_skills", &self.bot.skills),
            ("intent_map", &self.intent_map),
            ("profile_instructions", &self.profile_instructions.text),
            (
                "profile_instructions_cut",
                flag(self.profile_instructions.cut),
            ),
        ];
        render_text("session", "launch", &values)
    }
}
