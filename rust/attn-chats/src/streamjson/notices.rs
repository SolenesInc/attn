use attn_claude_sdk::claudesdk::{APIRetryMessage, Assistant, Message};
use attn_harness::chatlog::{self, Add, Change, Data, Notice, NoticeEvent, SlashCommand};
use attn_rt::gojson::from_json;

use super::effects::{Fx, read};
use super::ends::error_kind;
use super::mapper::config_of;
use super::state::Model;

const COMPACT_COMMAND: &str = "compact";
/// The level of a message that Claude Code shows in its transcript only.
const TRANSCRIPT_ONLY: &str = "info";

const KIND_COMMAND: &str = "command";
const KIND_SKILL: &str = "skill";

from_json! {
    pub(super) struct WireSlashCommand {
        name: String,
        description: String,
        #[serde(rename = "menuDescription")]
        menu_description: String,
        #[serde(rename = "argumentHint")]
        argument_hint: String,
        builtin: bool,
    }

    struct CommandsChanged {
        commands: Vec<WireSlashCommand>,
    }

    struct Replayed {
        local_command_run: CommandRun,
    }

    struct CommandRun {
        command: String,
    }
}

impl Fx<'_> {
    /// Takes over the model and the effort that the program says it starts with.
    pub(super) async fn init_model(&mut self, id: &str, effort: Option<&str>) {
        if id.is_empty() || self.s.switching.is_some() {
            return;
        }
        let effort = effort.filter(|effort| !effort.is_empty());
        let mut applied = self.st.applied.clone();
        let converged = applied.desired_gen == self.st.head.desired_gen;
        let first = applied.model.is_empty();
        let changed = if first {
            applied.model = id.into();
            if let Some(effort) = effort.filter(|_| applied.effort.is_empty()) {
                applied.effort = effort.into();
            }
            true
        } else {
            let config = config_of(&self.st.head.agent_config);
            let alias_of = config.aliases.get(&applied.model);
            let other_model = id != applied.model && alias_of.is_none_or(|resolved| resolved != id);
            if other_model {
                applied.model = id.into();
            }
            let other_effort = effort.filter(|effort| *effort != applied.effort);
            if let Some(effort) = other_effort {
                applied.effort = effort.into();
            }
            other_model || other_effort.is_some()
        };
        if !changed {
            return;
        }
        let now = Model {
            id: applied.model.clone(),
            effort: applied.effort.clone(),
        };
        self.s.model = now.clone();
        self.dirty = true;
        self.st.set_applied(applied);
        if !converged {
            return;
        }
        let desired = &self.st.desired;
        if !first {
            self.settle_model(&now.id, &now.effort, "").await;
        } else if desired.model.is_empty() {
            let effort = match desired.effort.is_empty() {
                true => now.effort,
                false => desired.effort.clone(),
            };
            self.settle_model(&now.id, &effort, "").await;
        }
    }

    pub(super) fn notice(&mut self, message: &Message) -> bool {
        let raw = message.raw.get();
        match &message.kind()[..] {
            "system/status" => self.compaction_status(raw),
            "system/compact_boundary" => self.compact_boundary(raw),
            "system/commands_changed" => {
                if let Some(changed) = read::<CommandsChanged>(raw) {
                    self.set_commands(changed.commands);
                }
            }
            "system/informational" => {
                let info = message.informational().ok();
                let shown =
                    info.filter(|info| info.level != TRANSCRIPT_ONLY && info.tool_use_id.is_none());
                if let Some(info) = shown {
                    self.note(Notice {
                        text: info.content,
                        own_work: info.prevent_continuation != Some(true),
                        ..Notice::default()
                    });
                }
            }
            "system/model_refusal_fallback" => {
                if let Some(fallback) = message.model_refusal_fallback() {
                    let model = chatlog::Model {
                        harness: self.m.chat.harness().id().clone(),
                        id: fallback.fallback_model,
                        ..chatlog::Model::default()
                    };
                    self.note(Notice {
                        text: fallback.content,
                        model: Some(model),
                        ..Notice::default()
                    });
                }
            }
            "system/api_retry" => {
                if let Some(retry) = message.api_retry() {
                    self.asks_again(&retry);
                }
            }
            _ => return false,
        }
        true
    }

    /// Says in one notice how often Claude Code has asked the model again since the model last replied.
    fn asks_again(&mut self, retry: &APIRetryMessage) {
        let why = error_kind(&retry.error, retry.error_status.get().copied()).sentence();
        let (attempt, most) = (retry.attempt, retry.max_retries);
        let data = Data::Notice(Notice {
            event: NoticeEvent::INFO,
            text: format!("Asking the model again, try {attempt} of {most}: {why}"),
            own_work: true,
            at: self.at(),
            ..Notice::default()
        });
        let shown = self.s.retry.clone();
        self.st.change(if shown.is_empty() {
            let id = self.line_id("retry");
            self.s.retry.clone_from(&id);
            self.dirty = true;
            Change::Add(Add { id, data })
        } else {
            Change::Set { id: shown, data }
        });
    }

    /// Keeps what the reply says of the run, which a subagent's reply does not.
    pub(super) fn model_replied(&mut self, reply: &Assistant) {
        if reply.parent_tool_use_id.is_some() {
            return;
        }
        self.dirty |= self.s.reply_error != reply.error || !self.s.retry.is_empty();
        self.s.reply_error.clone_from(&reply.error);
        self.s.retry.clear();
    }

    fn note(&mut self, said: Notice) {
        if said.text.is_empty() {
            return;
        }
        self.st.change(Change::Add(Add {
            id: self.line_id("n"),
            data: Data::Notice(Notice {
                event: NoticeEvent::INFO,
                at: self.at(),
                ..said
            }),
        }));
    }

    pub(super) fn set_commands(&mut self, commands: Vec<WireSlashCommand>) {
        let commands = commands.iter().filter_map(|command| {
            let name = command.name.trim();
            let name = name.strip_prefix('/').unwrap_or(name);
            if name.is_empty() || name.starts_with("__") {
                return None;
            }
            let description = match command.menu_description.trim() {
                "" => command.description.trim(),
                shown => shown,
            };
            let kind = match command.builtin {
                true => KIND_COMMAND,
                false => KIND_SKILL,
            };
            Some(SlashCommand {
                name: name.into(),
                kind: kind.into(),
                description: description.into(),
                hint: command.argument_hint.trim().into(),
            })
        });
        let commands = commands.collect();
        let id = match self.end() {
            0 => format!("cmds/{}/init/{}", self.m.agent, self.st.head.position),
            _ => self.line_id("cmds"),
        };
        let (harness, at) = (self.m.chat.harness().id(), self.at());
        let tail = &mut self.m.tail;
        tail.set_commands(self.st, id, harness, commands, at);
    }
}

/// Whether a replayed line is the output of /compact, which the compaction notice already shows.
pub(super) fn is_compact_output(raw: &str) -> bool {
    let replayed = read::<Replayed>(raw);
    replayed.is_some_and(|replayed| replayed.local_command_run.command == COMPACT_COMMAND)
}
