//! attn's commands that a card runs at the home, as the person: each is the message that the desktop app sends for it.

use std::sync::Arc;
use std::time::SystemTime;

use attn_foundation::command::HandlerError;
use attn_foundation::setting::{
    MODULES_ENABLED, QUEUE_CREW_ENABLED, QUEUE_MODE_ENABLED, WHATS_NEW_DISMISSED,
};
use attn_links::homegateway::*;
use attn_modules::modules::RESERVED_NAME;
use attn_protocol::go_values::CLIENT_KIND_NATIVE_APP;
use attn_protocol::*;
use attn_rt::golang::text::to_lower;
use attn_rt::golang::{parse_rfc3339, rfc3339_nano};
use serde::Serialize;
use serde_json::Value;
use uuid::Uuid;

use crate::home_gateway_cards::ended;
use crate::module_facts::{ModuleFacts, open_wait};
use crate::prelude::*;
use crate::whatsnew;
use attnd_api::phones::home_gateway_card_commands::CardCall;
use attnd_base::asks::reading::some_text;
use attnd_base::conversations::commands_session::session_snooze_instant;
use attnd_base::modules::module_source::is_shipped;
use attnd_base::phones::home_gateway_card_commands::Said;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::websocket::{Outbound, WsClient};
use attnd_state::phones::home_gateway::PhoneConn;
use attnd_state::phones::home_gateway_cards::CardResult;

const SERVED: [&str; 41] = [
    "pr.refresh",
    "pr.open",
    "pr.approve",
    "pr.merge",
    "pr.mute",
    "pr.muteAuthor",
    "pr.muteRepo",
    "seed.wakeNow",
    "seed.cancelWait",
    "seed.resumeHere",
    "whatsNew.dismiss",
    "chat.model",
    "session.settle",
    "session.snooze",
    "session.unsnooze",
    "session.priority",
    "session.rename",
    "session.reload",
    "session.close",
    "session.cancelCountdown",
    "session.wait",
    "session.phoneNotifications",
    "crew.start",
    "crew.close",
    "bot.new",
    "bot.set",
    "bot.revert",
    "bot.remove",
    "memory.set",
    "memory.keep",
    "memory.remove",
    "memory.revert",
    "skill.new",
    "skill.set",
    "skill.remove",
    "skill.revert",
    "routine.new",
    "routine.set",
    "routine.remove",
    "routine.run",
    "routine.revert",
];

/// attn asks the person before these for its own modules too.
const ALWAYS_CONFIRMED: [&str; 3] = ["pr.merge", "seed.cancelWait", "bot.remove"];

const UNANSWERED: [&str; 4] = ["pr.open", "pr.mute", "pr.muteAuthor", "pr.muteRepo"];

/// The answer of the home to a command.
#[derive(Default)]
pub struct Answer(pub Value);

impl Answer {
    fn read(out: Outbound) -> Answer {
        match out {
            Outbound::Text(text) => Answer(serde_json::from_str(&text).unwrap_or_default()),
            Outbound::Binary(_) => Answer::default(),
        }
    }

    fn text(&self, field: &str) -> &str {
        self.0[field].as_str().unwrap_or_default()
    }

    pub fn answers(&self, cmd: &str, request: &str) -> bool {
        self.text("request_id") == request
            || match self.text("event") {
                "command_error" => self.text("cmd") == cmd,
                event => ["pr_action_result", "refresh_prs_result"].contains(&event),
            }
    }

    pub fn accepted(self) -> Said<Answer> {
        let failed = match self.text("outcome") {
            "" => self.0["success"] == false,
            outcome => outcome == HOME_GATEWAY_ACTION_OUTCOME_REFUSED,
        };
        if !failed {
            return Ok(self);
        }
        let why = ["reason", "error"].map(|field| self.text(field));
        let why = why.into_iter().find(|why| !why.is_empty());
        Err(why.unwrap_or("attn refused it").into())
    }
}

fn said(message: &impl Serialize) -> Said<String> {
    Ok(serde_json::to_string(message)?)
}

fn approve_prompt(pr: &PR) -> HomeGatewayCardConfirm {
    let target = match pr.title.trim() {
        "" => format!("the pull request in {}", pr.repo),
        title => format!("“{title}” in {}", pr.repo),
    };
    let place = match &to_lower(pr.host.trim())[..] {
        "" | "github.com" => "GitHub".into(),
        host => format!("GitHub ({host})"),
    };
    HomeGatewayCardConfirm {
        title: format!("Approve PR #{}?", pr.number),
        lead: format!("This will approve {target}. Your approval will show on {place}."),
        yes: "Approve".into(),
    }
}

#[methods]
impl CardCall {
    fn given(&self, name: &str) -> Option<String> {
        self.args.get(name)?.as_str().map(Into::into)
    }

    fn flag(&self, name: &str) -> Option<bool> {
        self.args.get(name)?.as_bool()
    }

    fn opens_a_menu(&self, pass: &str) -> HandlerError {
        let call = self.call();
        format!("{call} without {pass} opens a menu of the desktop app; on the phone, pass {pass}")
            .into()
    }

    fn request(&self) -> Option<String> {
        Some(self.request.clone())
    }

    async fn pull_request(&self) -> Said<PR> {
        let id = self.needs("id", "the pull request's id")?;
        let pr = self.d.store.pr(&id).await;
        pr.ok_or_else(|| format!("no pull request {id}").into())
    }

    /// The seed that the card names and who waits on it.
    async fn waiting_seed(&self) -> Said<(String, String)> {
        let id = self.needs("id", "the seed's id")?;
        let sessions = self.d.sessions_shown_in(&self.profile, false).await;
        let facts = ModuleFacts {
            harnesses: self.d.harness_names(),
            sessions: self.d.sessions_for_broadcast(sessions).await,
            seeds: self.d.card_seeds(&self.profile, &[]).await.0,
            ..ModuleFacts::default()
        };
        match facts.seed(&id).filter(|seed| open_wait(seed).is_some()) {
            Some(seed) => Ok((id, facts.waiter_name(seed))),
            None => Err(format!("{id} is not a growing seed that waits").into()),
        }
    }

    async fn end_wait(&self, action: SeedWaitEndAction) -> Said<String> {
        said(&SeedWaitEndMessage {
            seed_id: self.waiting_seed().await?.0,
            action,
            request_id: self.request.clone(),
            ..SeedWaitEndMessage::new()
        })
    }

    fn until(&self) -> Said<Option<SystemTime>> {
        match self.text("until") {
            "" => Ok(None),
            asked => {
                let at = session_snooze_instant(asked, self.d.clock.now());
                at.map(Some)
            }
        }
    }

    fn is_snoozed(&self, session: &Session) -> bool {
        let until = session.turn_snoozed_until.as_deref().unwrap_or_default();
        parse_rfc3339(until).is_some_and(|until| until > self.d.clock.now())
    }

    /// Whether the session can be settled, and whether it can be snoozed.
    fn queue_actions(&self, session: &Session) -> (bool, bool) {
        if self.is_snoozed(session) {
            return (false, false);
        }
        let automations = session.automations_queue == Some(true);
        let member = session.crew_member.as_deref().unwrap_or_default();
        let queued = self.d.on(&QUEUE_MODE_ENABLED)
            && session.command_terminal != Some(true)
            && !automations
            && !(session.bot.is_some() && self.d.bots_on())
            && (member.is_empty() || self.d.on(&QUEUE_CREW_ENABLED));
        let finished = session.attention.as_ref();
        let finished = finished.is_some_and(|attention| attention.verdict == "finished");
        let owes = session.turn_owed == Some(true) || finished;
        (owes && (queued || automations), queued)
    }

    async fn member(&self) -> Said<String> {
        let id = self.needs("member", "the crew member's id")?;
        let crew = self.d.crew_for_profile(&self.profile).await;
        match crew.iter().any(|member| member.id == id) {
            true => Ok(format!("member:{id}")),
            false => Err(format!("no crew member {id} in this profile").into()),
        }
    }

    fn routine(&self) -> Said<i64> {
        self.whole("routine").ok_or_else(|| {
            let call = self.call();
            format!("{call} needs routine, the routine's id in automations").into()
        })
    }

    fn fact(&self) -> Said<i64> {
        self.whole("fact").ok_or_else(|| {
            let call = self.call();
            format!("{call} needs fact, the number of the fact").into()
        })
    }

    fn bot(&self) -> Said<String> {
        self.needs("bot", "the bot's id or name")
    }

    async fn message(&self) -> Said<String> {
        let name = &self.name[..];
        match name.split_once('.').map_or(name, |(of, _)| of) {
            "pr" => self.pull_request_message().await,
            "session" | "chat" => self.session_message().await,
            "bot" | "memory" | "skill" | "routine" => self.bot_message(),
            _ => self.other_message().await,
        }
    }

    async fn pull_request_message(&self) -> Said<String> {
        match &self.name[..] {
            "pr.open" => said(&PRVisitedMessage {
                id: self.pull_request().await?.id,
                ..PRVisitedMessage::new()
            }),
            "pr.approve" => said(&ApprovePRMessage {
                id: self.pull_request().await?.id,
                ..ApprovePRMessage::new()
            }),
            "pr.merge" => said(&MergePRMessage {
                id: self.pull_request().await?.id,
                method: "squash".into(),
                ..MergePRMessage::new()
            }),
            "pr.mute" => said(&MutePRMessage {
                id: self.pull_request().await?.id,
                ..MutePRMessage::new()
            }),
            "pr.muteAuthor" => said(&MuteAuthorMessage {
                author: self.needs("author", "the GitHub login")?,
                ..MuteAuthorMessage::new()
            }),
            "pr.muteRepo" => said(&MuteRepoMessage {
                repo: self.needs("repo", "owner/name")?,
                ..MuteRepoMessage::new()
            }),
            _ => said(&RefreshPRsMessage::new()),
        }
    }

    async fn session_message(&self) -> Said<String> {
        let session = self.agent().await?;
        let name = self.d.harness_names().display_name(&session);
        let session_id = session.id.clone();
        let request_id = self.request();
        match &self.name[..] {
            "chat.model" => {
                if session.kind != attn_protocol::SessionKind::Chat {
                    return Err(format!("{name} is not a chat").into());
                }
                let (harness, effort) = (self.text("harness"), self.text("effort"));
                let model = self.text("model");
                if [harness, effort, model]
                    .iter()
                    .all(|asked| asked.is_empty())
                {
                    return Err(self.opens_a_menu("harness, model or effort"));
                }
                said(&ChatModelMessage {
                    session_id,
                    request_id: self.request.clone(),
                    harness: some_text(harness),
                    model: model.into(),
                    effort: some_text(effort),
                    ..ChatModelMessage::new()
                })
            }
            "session.settle" => {
                if !self.queue_actions(&session).0 {
                    return Err(format!("{name} owes no turn to settle").into());
                }
                said(&SettleTurnMessage {
                    session_id,
                    request_id,
                    ..SettleTurnMessage::new()
                })
            }
            "session.snooze" => {
                if !self.queue_actions(&session).1 {
                    return Err(format!("snoozing {name} needs the attention queue flow, and an agent that is not snoozed").into());
                }
                let until = self.until()?;
                said(&SnoozeTurnMessage {
                    session_id,
                    until: rfc3339_nano(until.ok_or_else(|| self.opens_a_menu("until"))?),
                    request_id,
                    ..SnoozeTurnMessage::new()
                })
            }
            "session.unsnooze" => {
                if !self.is_snoozed(&session) {
                    return Err(format!("{name} is not snoozed").into());
                }
                said(&WakeTurnMessage {
                    session_id,
                    request_id,
                    ..WakeTurnMessage::new()
                })
            }
            "session.priority" => said(&SetSessionPriorityMessage {
                session_id,
                priority: self.flag("on").unwrap_or(session.priority != Some(true)),
                request_id,
                ..SetSessionPriorityMessage::new()
            }),
            "session.rename" => said(&RenameSessionMessage {
                session_id,
                label: self
                    .given("name")
                    .ok_or_else(|| self.opens_a_menu("name"))?,
                request_id,
                ..RenameSessionMessage::new()
            }),
            "session.reload" => said(&ReloadSessionMessage {
                id: session_id,
                cols: 80,
                rows: 24,
                request_id,
                ..ReloadSessionMessage::new()
            }),
            "session.close" => {
                let member = session.crew_member.as_deref().unwrap_or_default();
                if !member.is_empty() {
                    let named = session.crew_member_name.as_deref();
                    let member = named.filter(|name| !name.is_empty()).unwrap_or(member);
                    return Err(format!(
                        "{member} is protected — ask {member} to close to end its session"
                    )
                    .into());
                }
                said(&UnregisterMessage {
                    id: session_id,
                    request_id,
                    ..UnregisterMessage::new()
                })
            }
            "session.cancelCountdown" => said(&CancelCountdownMessage {
                session_id,
                request_id,
                ..CancelCountdownMessage::new()
            }),
            "session.wait" => {
                self.needs("until", &format!("when {name} is next looked at"))?;
                said(&WaitSessionMessage {
                    session_id,
                    until: self.until()?.map(rfc3339_nano).unwrap_or_default(),
                    request_id,
                    ..WaitSessionMessage::new()
                })
            }
            _ => self.bell_message(session_id),
        }
    }

    fn bell_message(&self, session_id: SessionID) -> Said<String> {
        let until = self.until()?.map(rfc3339_nano);
        let request_id = self.request.clone();
        match self.text("level") {
            "default" => said(&SessionPushBellClearMessage {
                session_id,
                request_id,
                ..SessionPushBellClearMessage::new()
            }),
            level if attn_protocol::PhonePushLevel::parse_known(level).is_some() => {
                said(&SessionPushBellSetMessage {
                    session_id,
                    level: attn_protocol::PhonePushLevel::parse_known(level).unwrap(),
                    until,
                    request_id,
                    ..SessionPushBellSetMessage::new()
                })
            }
            _ => Err("level is all, attention, none or default".into()),
        }
    }

    fn bot_message(&self) -> Said<String> {
        let request_id = self.request.clone();
        match &self.name[..] {
            "bot.new" => match self.text("name") {
                "" => Err(self.opens_a_menu("name")),
                name => said(&BotNewMessage {
                    name: name.into(),
                    request_id,
                    ..BotNewMessage::new()
                }),
            },
            "bot.set" => {
                let bot = self.bot()?;
                let texts = ["name", "description", "instructions"].map(|text| self.given(text));
                if texts.iter().all(Option::is_none) {
                    return Err("pass at least one of name, description or instructions".into());
                }
                let [name, description, instructions] = texts;
                said(&BotSetMessage {
                    bot,
                    name,
                    description,
                    instructions,
                    request_id,
                    ..BotSetMessage::new()
                })
            }
            "bot.revert" => said(&BotRevertMessage {
                bot: self.bot()?,
                what: BotText::from_wire(self.needs("what", "instructions or description")?),
                version: self.whole("version"),
                request_id,
                ..BotRevertMessage::new()
            }),
            "memory.set" => said(&BotMemorySetMessage {
                bot: self.bot()?,
                fact: self.whole("fact"),
                version: self.whole("version"),
                text: self.needs("text", "what the bot is to remember")?,
                request_id,
                ..BotMemorySetMessage::new()
            }),
            "memory.keep" => said(&BotMemoryKeepMessage {
                bot: self.bot()?,
                fact: self.fact()?,
                version: self.whole("version"),
                request_id,
                ..BotMemoryKeepMessage::new()
            }),
            "memory.remove" => said(&BotMemoryRemoveMessage {
                bot: self.bot()?,
                fact: self.fact()?,
                version: self.whole("version"),
                request_id,
                ..BotMemoryRemoveMessage::new()
            }),
            "memory.revert" => said(&BotMemoryRevertMessage {
                bot: self.bot()?,
                fact: self.fact()?,
                version: self.whole("version"),
                request_id,
                ..BotMemoryRevertMessage::new()
            }),
            "skill.new" => said(&BotSkillNewMessage {
                bot: self.bot()?,
                title: self.needs("title", "the skill's name")?,
                description: self.needs("description", "when to use the skill")?,
                steps: self.text("steps").into(),
                request_id,
                ..BotSkillNewMessage::new()
            }),
            "skill.set" => said(&BotSkillSetMessage {
                bot: self.bot()?,
                skill: self.needs("skill", "the skill's folder name")?,
                version: self.whole("version"),
                title: self.given("title"),
                description: self.given("description"),
                steps: self.given("steps"),
                file: self.given("file").map(|path| BotSkillFileText {
                    path,
                    text: self.text("text").into(),
                }),
                request_id,
                ..BotSkillSetMessage::new()
            }),
            "skill.remove" => said(&BotSkillRemoveMessage {
                bot: self.bot()?,
                skill: self.needs("skill", "the skill's folder name")?,
                version: self.whole("version"),
                file: self.given("file"),
                request_id,
                ..BotSkillRemoveMessage::new()
            }),
            "skill.revert" => said(&BotSkillRevertMessage {
                bot: self.bot()?,
                skill: self.needs("skill", "the skill's folder name")?,
                version: self.whole("version"),
                request_id,
                ..BotSkillRevertMessage::new()
            }),
            "bot.remove" => said(&BotRemoveMessage {
                bot: self.text("bot").into(),
                request_id,
                ..BotRemoveMessage::new()
            }),
            "routine.new" => {
                let texts = ["bot", "name", "prompt"].map(|text| self.text(text).to_string());
                if texts.iter().any(String::is_empty) {
                    let call = self.call();
                    return Err(
                        format!("{call} needs bot, the bot's id or name, name and prompt").into(),
                    );
                }
                let [bot, name, prompt] = texts;
                said(&RoutineNewMessage {
                    bot,
                    name,
                    prompt,
                    cron: self.given("cron"),
                    at: self.given("at"),
                    time_zone: self.given("time_zone"),
                    catch_up: self.given("catch_up").map(RoutineCatchUp::from_wire),
                    request_id,
                    ..RoutineNewMessage::new()
                })
            }
            "routine.set" => said(&RoutineSetMessage {
                routine: self.routine()?,
                revision: self.whole("revision"),
                name: self.given("name"),
                prompt: self.given("prompt"),
                enabled: self.flag("enabled"),
                cron: self.given("cron"),
                at: self.given("at"),
                time_zone: self.given("time_zone"),
                catch_up: self.given("catch_up").map(RoutineCatchUp::from_wire),
                request_id,
                ..RoutineSetMessage::new()
            }),
            "routine.remove" => said(&RoutineRemoveMessage {
                routine: self.routine()?,
                revision: self.whole("revision"),
                request_id,
                ..RoutineRemoveMessage::new()
            }),
            "routine.run" => said(&RoutineRunMessage {
                routine: self.routine()?,
                request_id,
                ..RoutineRunMessage::new()
            }),
            _ => said(&RoutineRevertMessage {
                routine: self.routine()?,
                revision: self.whole("revision"),
                request_id,
                ..RoutineRevertMessage::new()
            }),
        }
    }

    async fn other_message(&self) -> Said<String> {
        match &self.name[..] {
            "seed.wakeNow" => self.end_wait(SeedWaitEndAction::WakeNow).await,
            "seed.cancelWait" => self.end_wait(SeedWaitEndAction::Cancel).await,
            "seed.resumeHere" => said(&SeedResumeMessage {
                seed_id: self.waiting_seed().await?.0,
                request_id: self.request(),
                ..SeedResumeMessage::new()
            }),
            "crew.start" => said(&CrewStartMessage {
                member: self.member().await?,
                request_id: self.request(),
                no_focus: Some(true),
                ..CrewStartMessage::new()
            }),
            "crew.close" => said(&CrewCloseMessage {
                member: self.member().await?,
                request_id: self.request(),
                ..CrewCloseMessage::new()
            }),
            _ => said(&SetSettingMessage {
                key: WHATS_NEW_DISMISSED.key.to_string(),
                value: whatsnew::RELEASE.into(),
                request_id: self.request(),
                ..SetSettingMessage::new()
            }),
        }
    }

    /// What attn asks the person first, or None for a command that it runs without asking.
    async fn confirm(&self) -> Said<Option<HomeGatewayCardConfirm>> {
        Ok(Some(match &self.name[..] {
            "pr.approve" => approve_prompt(&self.pull_request().await?),
            "pr.merge" => HomeGatewayCardConfirm {
                title: format!("Merge PR #{}?", self.pull_request().await?.number),
                lead: "This will merge the pull request and delete the branch.".into(),
                yes: "Merge".into(),
            },
            "seed.cancelWait" => {
                let (seed, tender) = self.waiting_seed().await?;
                HomeGatewayCardConfirm {
                    title: "Cancel wait".into(),
                    lead: format!("Cancel the wait on {seed}? Nothing wakes {tender} then."),
                    yes: "Cancel wait".into(),
                }
            }
            "bot.remove" => {
                let bot = self.d.bot_named(&self.profile, &self.bot()?).await?;
                HomeGatewayCardConfirm {
                    title: format!("Remove {}?", bot.name),
                    lead: format!(
                        "Removes {} and closes its chat. Its folder ({}) stays in your Notebook.",
                        bot.name, bot.folder
                    ),
                    yes: "Remove bot".into(),
                }
            }
            _ => return Ok(None),
        }))
    }

    async fn opens(&self, answer: &Answer) -> Option<HomeGatewayCardOpens> {
        let (session, url) = match &self.name[..] {
            "pr.open" => {
                let pr = self.pull_request().await;
                (None, Some(pr.map(|pr| pr.url).unwrap_or_default()))
            }
            "crew.start" => (some_text(answer.text("session_id")), None),
            "bot.new" => {
                let bot = self.d.bot_named(&self.profile, self.text("name")).await;
                (bot.ok().and_then(|bot| some_text(&bot.session_id)), None)
            }
            _ => return None,
        };
        Some(HomeGatewayCardOpens { session, url })
    }
}

#[methods]
impl Daemon {
    pub async fn run_card_command(
        self: &Arc<Self>,
        conn: &PhoneConn,
        run: HomeGatewayModuleRun,
    ) -> Said<CardResult> {
        if !self.on(&MODULES_ENABLED) {
            return Err(MODULES_ENABLED.refusal().into());
        }
        let profile = &conn.phone.profile_id;
        let source = self.running_module(profile, &run.module).await?;
        let call = CardCall {
            d: self.clone(),
            profile: profile.clone(),
            request: format!("card-{}", Uuid::new_v4()),
            name: run.command,
            args: run.args,
        };
        let name = &call.name[..];
        if !SERVED.contains(&name) {
            let call = call.call();
            return Err(format!(
                "{call} acts on the desktop app's window, so the phone does not run it"
            )
            .into());
        }
        let is_asked = ALWAYS_CONFIRMED.contains(&name) || !is_shipped(&source);
        if is_asked
            && run.confirmed != Some(true)
            && let Some(confirm) = call.confirm().await?
        {
            return Ok(CardResult {
                confirm: Some(confirm),
                ..CardResult::new()
            });
        }
        let message = call.message().await?;
        let is_answered = !UNANSWERED.contains(&name);
        let answer = self
            .as_the_person(conn, &message, &call.request, is_answered)
            .await?;
        conn.cards.changes.note_changed(RESERVED_NAME);
        Ok(CardResult {
            opens: call.opens(&answer).await,
            ..ended(Ok(()))
        })
    }

    /// Sends the home one message as an app of the phone's profile does, and waits for the message that answers it:
    /// attn's commands have the same checks for a card on the phone and on the desktop.
    async fn as_the_person(
        self: &Arc<Self>,
        conn: &PhoneConn,
        message: &str,
        request: &str,
        is_answered: bool,
    ) -> Said<Answer> {
        let profile = &conn.phone.profile_id;
        let (client, mut outbox) =
            WsClient::standing_in(self.life.ctx(), CLIENT_KIND_NATIVE_APP, profile);
        let commands = &self.features.commands;
        let cmd = commands.receive_app(self, &client, message).await;
        if !is_answered && client.queue.is_empty() {
            return Ok(Answer::default());
        }
        loop {
            let out = tokio::select! {
                out = outbox.recv() => out,
                () = conn.card_results.closed() => None,
            };
            let Some(out) = out else {
                return Err("the phone left before attn answered".into());
            };
            let answer = Answer::read(out);
            if !is_answered || answer.answers(&cmd, request) {
                return answer.accepted();
            }
        }
    }
}
