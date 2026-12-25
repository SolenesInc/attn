use attn_foundation::setting;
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
    pub garden_v2: bool,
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
    pub agent_tools: bool,
    pub intent_map: String,
    pub claude_code_peer_tools: bool,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct LaunchBot {
    #[serde(rename = "ID")]
    pub id: String,
    pub name: String,
    pub folder: String,
    pub instructions: String,
    pub cleared: bool,
    pub in_bot_chat: bool,
    /// The value of bot_chat_shows that the agent of a bot's own chat starts with.
    pub shows: String,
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
            ("garden_v2_enabled", flag(self.garden_v2)),
            ("asks_enabled", flag(self.asks)),
            ("vent_enabled", flag(self.vent)),
            ("tool_vents_enabled", flag(self.tool_vents)),
            ("modules_enabled", flag(self.on("modules_enabled"))),
            ("surfaces_enabled", flag(self.on("surfaces_enabled"))),
            ("artifacts_enabled", flag(self.on("artifacts_enabled"))),
            ("chat_session", flag(self.chat)),
            ("bot_instructions_cleared", flag(self.bot.cleared)),
            ("bot_chat", flag(self.bot.in_bot_chat)),
            (
                "bot_chat_shows_last",
                flag(self.bot.shows == setting::BOT_CHAT_SHOWS_LAST),
            ),
            (
                "bot_chat_shows_sent",
                flag(self.bot.shows == setting::BOT_CHAT_SHOWS_SENT),
            ),
            ("agent_tools", flag(self.agent_tools)),
            ("claude_code_peer_tools", flag(self.claude_code_peer_tools)),
            ("garden_beds", &self.garden_beds),
            ("shell_hints", shell_hints),
            ("crew_priming", &self.crew),
            ("bot_name", &self.bot.name),
            ("bot_id", &self.bot.id),
            ("bot_folder", &self.bot.folder),
            ("bot_instructions", &self.bot.instructions),
            ("intent_map", &self.intent_map),
        ];
        render_text("session", "launch", &values)
    }
}
