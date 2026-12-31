//! What attn tells an agent as it starts, and the number by which it knows whether that is still the same.

use attn_documents::bot::Bot;
use attn_foundation::setting;
use attn_foundation::setting::Setting;
use attn_garden::crew::Member;
use attn_harness::Error;
use attn_transcript::prompts::{Launch, LaunchBot, LaunchProfileInstructions, hint_settings};
use sha2::{Digest, Sha256};

use crate::prelude::*;
use attnd_base::sessions::launch_context::LaunchContext;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;

#[derive(Default)]
pub struct InstructionSnapshot {
    asks: bool,
    vent: bool,
    tool_vents: bool,
    settings: Vec<String>,
    garden_beds: String,
    profile_instructions: LaunchProfileInstructions,
    member: Option<Member>,
    crew_notebook_root: Option<String>,
    crew_charter: String,
    bot: Option<(Bot, String, String)>,
    bot_worker: bool,
}

fn cleared(bot: &Bot) -> bool {
    bot.instructions_version > 0 && bot.instructions.trim().is_empty()
}

impl InstructionSnapshot {
    pub fn version(&self) -> i64 {
        let mut fields: Vec<(String, String)> = Vec::new();
        let mut field = |key: &str, value: &str| fields.push((key.into(), value.into()));
        let flag = |on: bool| if on { "true" } else { "false" };
        let on = |setting: &Setting| flag(self.settings.contains(&setting.key.to_string()));
        field("asks", flag(self.asks));
        field("vent", flag(self.vent));
        field("tool_vents", flag(self.tool_vents));
        let named = [
            ("modules", &setting::MODULES_ENABLED),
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
        if !self.profile_instructions.text.is_empty() {
            field("profile.instructions", &self.profile_instructions.text);
            field(
                "profile.instructions.cut",
                flag(self.profile_instructions.cut),
            );
        }
        if let Some(member) = &self.member {
            field("crew.id", &member.id);
            field("crew.name", &member.name);
            field("crew.home", &member.home);
            field("crew.cwd", member.cwd.trimmed().as_unverified_str());
            for (at, dir) in member.awareness_dirs.iter().enumerate() {
                field(&format!("crew.awareness.{at}"), dir);
            }
            field("crew.chief", flag(member.chief));
            if member.chief {
                if let Some(root) = &self.crew_notebook_root {
                    field("crew.notebook_root", root);
                }
                if let Some(first_day) = &member.first_day {
                    field("crew.previous_chief", first_day.previous_chief.as_str());
                }
                if let Some(onboarding) = member.pending_onboarding() {
                    field("crew.onboarding", onboarding.as_str());
                }
            }
            field("crew.charter", &self.crew_charter);
        }
        if let Some((bot, folder, skills)) = &self.bot {
            field("bot.id", &bot.id);
            field("bot.name", &bot.name);
            field("bot.folder", folder);
            let version = bot.instructions_version.to_string();
            field("bot.instructions_version", &version);
            field("bot.instructions", &bot.instructions);
            field("bot.cleared", flag(cleared(bot)));
            field("bot.skills", skills);
        }
        if self.bot_worker {
            field("bot_worker", "true");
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

#[methods]
impl Daemon {
    async fn base_instructions(&self, session: &str) -> InstructionSnapshot {
        let vents = self.launch_vent_intent(session).await;
        let mut snapshot = InstructionSnapshot {
            settings: self.hint_settings_on(),
            asks: self.launched_with_asks(session).await,
            vent: vents.vent,
            tool_vents: vents.tool_vents,
            bot_worker: self.bot_of_worker(session).await.is_some(),
            ..InstructionSnapshot::default()
        };
        let profile = self.store.session_profile_id(session).await;
        if let Some(profile) = profile.ok().filter(|profile| !profile.is_empty()) {
            let beds = self.beds_in_profile(profile.as_str()).await;
            let beds = beds.map(|beds| beds.beds.clone()).unwrap_or_default();
            let names: Vec<_> = beds.iter().map(|bed| &*bed.name).collect();
            snapshot.garden_beds = names.join(", ");
            snapshot.profile_instructions = self.profile_instructions(profile.as_str()).await;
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
    ) -> Result<LaunchContext, Error> {
        let mut snapshot = self.base_instructions(session).await;
        let (_, kind, _) = self.store.session_lifetime(session).await;
        let mut launch = Launch {
            garden: true,
            asks: snapshot.asks,
            vent: snapshot.vent,
            tool_vents: snapshot.tool_vents,
            settings: snapshot.settings.clone(),
            self_report_pull_requests,
            garden_beds: snapshot.garden_beds.clone(),
            profile_instructions: snapshot.profile_instructions.clone(),
            chat: kind == attn_protocol::SessionKind::Chat,
            bot_worker: snapshot.bot_worker,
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
            let skills = self.bot_skill_list(&bot).await;
            launch.bot = LaunchBot {
                id: bot.id.clone(),
                name: bot.name.clone(),
                folder: folder.clone(),
                instructions: bot.instructions.clone(),
                skills: skills.clone(),
                cleared: cleared(&bot),
                in_bot_chat: self.bot_of_session(session).await.is_some(),
            };
            snapshot.bot = Some((bot, folder, skills));
        }
        Ok(LaunchContext {
            launch,
            awareness_dirs,
            attn_remembers: self.attn_remembers_for(session).await,
            version: snapshot.version(),
        })
    }

    pub async fn instructions_version(&self, session: &str) -> i64 {
        let mut snapshot = self.base_instructions(session).await;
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
            let skills = self.bot_skill_list(&bot).await;
            snapshot.bot = Some((bot, folder, skills));
        }
        snapshot.version()
    }
}
