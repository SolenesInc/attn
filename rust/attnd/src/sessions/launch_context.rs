//! What attn tells an agent as it starts, and the number by which it knows whether that is still the same.

use attn_documents::bot::Bot;
use attn_foundation::setting::{self, Setting};
use attn_garden::crew::Member;
use attn_harness::Error;
use attn_harness::harness::Kind;
use attn_transcript::prompts::{Launch, LaunchBot, hint_settings};
use sha2::{Digest, Sha256};

use crate::daemon::Daemon;

#[derive(Default)]
struct InstructionSnapshot {
    garden_v2: bool,
    asks: bool,
    vent: bool,
    tool_vents: bool,
    settings: Vec<String>,
    garden_beds: String,
    member: Option<Member>,
    crew_notebook_root: Option<String>,
    crew_charter: String,
    bot: Option<(Bot, String)>,
    bot_chat_shows: String,
}

pub struct LaunchContext {
    pub launch: Launch,
    pub awareness_dirs: Vec<String>,
    pub version: i64,
}

fn cleared(bot: &Bot) -> bool {
    bot.instructions_version > 0 && bot.instructions.trim().is_empty()
}

impl InstructionSnapshot {
    fn version(&self) -> i64 {
        let mut fields: Vec<(String, String)> = Vec::new();
        let mut field = |key: &str, value: &str| fields.push((key.into(), value.into()));
        let flag = |on: bool| if on { "true" } else { "false" };
        let on = |setting: &Setting| flag(self.settings.contains(&setting.key.to_string()));
        field("garden_v2", flag(self.garden_v2));
        field("asks", flag(self.asks));
        field("vent", flag(self.vent));
        field("tool_vents", flag(self.tool_vents));
        let named = [
            ("modules", &setting::MODULES_ENABLED),
            ("surfaces", &setting::SURFACES_ENABLED),
            ("artifacts", &setting::ARTIFACTS_ENABLED),
        ];
        for (name, setting) in named {
            field(name, on(setting));
        }
        for key in &self.settings {
            if !named.iter().any(|(_, setting)| setting.key == *key) {
                field(key, "true");
            }
        }
        if !self.garden_beds.is_empty() {
            field("garden_beds", &self.garden_beds);
        }
        if let Some(member) = &self.member {
            field("crew.id", &member.id);
            field("crew.name", &member.name);
            field("crew.home", &member.home);
            field("crew.cwd", member.cwd.trim());
            for (at, dir) in member.awareness_dirs.iter().enumerate() {
                field(&format!("crew.awareness.{at}"), dir);
            }
            field("crew.chief", flag(member.chief));
            if member.chief {
                if let Some(root) = &self.crew_notebook_root {
                    field("crew.notebook_root", root);
                }
                if let Some(first_day) = &member.first_day {
                    field("crew.previous_chief", &first_day.previous_chief);
                }
                if let Some(onboarding) = member.pending_onboarding() {
                    field("crew.onboarding", onboarding);
                }
            }
            field("crew.charter", &self.crew_charter);
        }
        if let Some((bot, folder)) = &self.bot {
            field("bot.id", &bot.id);
            field("bot.name", &bot.name);
            field("bot.folder", folder);
            let version = bot.instructions_version.to_string();
            field("bot.instructions_version", &version);
            field("bot.instructions", &bot.instructions);
            field("bot.cleared", flag(cleared(bot)));
        }
        if !self.bot_chat_shows.is_empty() {
            field("bot_chat_shows", &self.bot_chat_shows);
        }
        let mut hash = Sha256::new();
        for (key, value) in fields {
            hash.update(format!("{key}={}:{value}\n", value.len()));
        }
        let sum = hash.finalize();
        let first = u32::from_be_bytes([sum[4], sum[5], sum[6], sum[7]]);
        i64::from(first & 0x7fff_ffff).max(1)
    }
}

/// Whether what the agents are told changes with the setting.
pub fn is_instruction_setting(key: &str) -> bool {
    let settings = [
        &setting::GARDEN_V2_ENABLED,
        &setting::ASKS_ENABLED,
        &setting::ANALYTICS_ENABLED,
        &setting::ANALYTICS_TOOL_VENTS,
        &setting::NOTEBOOK_ROOT,
        &setting::BOT_CHAT_SHOWS,
    ];
    settings.iter().any(|setting| setting.key == key) || hint_settings().contains(&key)
}

impl Daemon {
    async fn base_instructions(&self, session: &str) -> InstructionSnapshot {
        let vents = self.launch_vent_intent(session).await;
        let mut snapshot = InstructionSnapshot {
            garden_v2: self.on(&setting::GARDEN_V2_ENABLED),
            settings: self.hint_settings_on(),
            asks: self.launched_with_asks(session).await,
            vent: vents.vent,
            tool_vents: vents.tool_vents,
            ..InstructionSnapshot::default()
        };
        if snapshot.garden_v2 {
            let profile = self.store.session_profile_id(session).await;
            if let Some(profile) = profile.ok().filter(|profile| !profile.is_empty()) {
                let beds = self.beds_in_profile(&profile).await;
                let beds = beds.map(|beds| beds.beds.clone()).unwrap_or_default();
                let names: Vec<_> = beds.iter().map(|bed| &*bed.name).collect();
                snapshot.garden_beds = names.join(", ");
            }
        }
        snapshot
    }

    fn hint_settings_on(&self) -> Vec<String> {
        let on = |key: &&str| setting::lookup(key).is_some_and(|setting| self.on(setting));
        let settings = hint_settings().into_iter().filter(on);
        settings.map(String::from).collect()
    }

    pub async fn prepare_launch_context(
        &self,
        session: &str,
        self_report_pull_requests: bool,
        agent_tools: bool,
        shows: &str,
    ) -> Result<LaunchContext, Error> {
        let mut snapshot = self.base_instructions(session).await;
        snapshot.bot_chat_shows = shows.into();
        let (_, kind, _) = self.store.session_lifetime(session).await;
        let mut launch = Launch {
            garden: true,
            garden_v2: snapshot.garden_v2,
            asks: snapshot.asks,
            vent: snapshot.vent,
            tool_vents: snapshot.tool_vents,
            settings: snapshot.settings.clone(),
            self_report_pull_requests,
            garden_beds: snapshot.garden_beds.clone(),
            chat: kind == Kind::Chat.as_str(),
            ..Launch::default()
        };
        let primed = self.crew_prime_for_session(session, agent_tools).await;
        let primed = primed.inspect_err(|err| {
            self.logf(&format!(
                "crew: refusing launch priming for session {session}: {err}"
            ));
        })?;
        let mut awareness_dirs = Vec::new();
        if let Some(primed) = primed {
            awareness_dirs = primed.member.awareness_dirs.clone();
            snapshot.crew_charter = primed.charter;
            snapshot.crew_notebook_root = primed.member.chief.then_some(primed.notebook_root);
            snapshot.member = Some(primed.member);
            launch.crew = primed.block;
        }
        if let Some(bot) = self.bot_running(session).await {
            let folder = self.bot_folder(&bot).await;
            launch.bot = LaunchBot {
                id: bot.id.clone(),
                name: bot.name.clone(),
                folder: folder.clone(),
                instructions: bot.instructions.clone(),
                cleared: cleared(&bot),
                in_bot_chat: self.bot_of_session(session).await.is_some(),
                shows: shows.into(),
            };
            snapshot.bot = Some((bot, folder));
        }
        Ok(LaunchContext {
            launch,
            awareness_dirs,
            version: snapshot.version(),
        })
    }

    /// The value of bot_chat_shows for a bot's own chat, and empty for every other session.
    pub async fn bot_chat_shows(&self, session: &str) -> String {
        match self.bot_of_session(session).await {
            Some(_) => self.setting(&setting::BOT_CHAT_SHOWS),
            None => String::new(),
        }
    }

    pub async fn instructions_version(&self, session: &str, shows: &str) -> i64 {
        let mut snapshot = self.base_instructions(session).await;
        snapshot.bot_chat_shows = shows.into();
        snapshot.member = self.crew_member_for_session(session).await;
        if let Some(member) = &snapshot.member {
            snapshot.crew_charter = self.crew_charter_text(member).await;
            if member.chief {
                let root = self.notebook_root(&member.profile_id).await;
                snapshot.crew_notebook_root = root.ok();
            }
        }
        if let Some(bot) = self.bot_running(session).await {
            let folder = self.bot_folder(&bot).await;
            snapshot.bot = Some((bot, folder));
        }
        snapshot.version()
    }
}
