use attn_protocol::{ChatSlashCommand, ChatSlashCommandKind};

pub const COMPACT: &str = "compact";
pub const EFFORT: &str = "effort";
pub const MODEL: &str = "model";

const BUILTIN_NAMES: [&str; 3] = [COMPACT, EFFORT, MODEL];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BuiltinChatCommand<'a> {
    Compact,
    Effort(Option<&'a str>),
    Model(Option<&'a str>),
}

impl BuiltinChatCommand<'_> {
    pub fn name(&self) -> &'static str {
        match self {
            BuiltinChatCommand::Compact => COMPACT,
            BuiltinChatCommand::Effort(_) => EFFORT,
            BuiltinChatCommand::Model(_) => MODEL,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InvalidBuiltinChatCommand {
    Effort,
    Model,
}

impl InvalidBuiltinChatCommand {
    pub fn name(&self) -> &'static str {
        match self {
            InvalidBuiltinChatCommand::Effort => EFFORT,
            InvalidBuiltinChatCommand::Model => MODEL,
        }
    }

    pub fn usage(&self) -> &'static str {
        match self {
            InvalidBuiltinChatCommand::Effort => "Invalid /effort usage. Use /effort <level>.",
            InvalidBuiltinChatCommand::Model => "Invalid /model usage. Use /model <id>.",
        }
    }
}

pub fn is_builtin_command(name: &str) -> bool {
    BUILTIN_NAMES.contains(&name)
}

pub fn changes_the_model(name: &str) -> bool {
    [EFFORT, MODEL].contains(&name)
}

pub fn parse_builtin_chat_command(
    text: &str,
) -> Result<Option<BuiltinChatCommand<'_>>, InvalidBuiltinChatCommand> {
    let trimmed = text.trim();
    let Some(without_slash) = trimmed.strip_prefix('/') else {
        return Ok(None);
    };
    let (name, rest) = match without_slash.find(char::is_whitespace) {
        Some(at) => (&without_slash[..at], &without_slash[at..]),
        None => (without_slash, ""),
    };
    match name {
        COMPACT => match rest.is_empty() {
            true => Ok(Some(BuiltinChatCommand::Compact)),
            false => Ok(None),
        },
        EFFORT => parse_single_arg(rest, InvalidBuiltinChatCommand::Effort)
            .map(|arg| Some(BuiltinChatCommand::Effort(arg))),
        MODEL => parse_single_arg(rest, InvalidBuiltinChatCommand::Model)
            .map(|arg| Some(BuiltinChatCommand::Model(arg))),
        _ => Ok(None),
    }
}

fn parse_single_arg(
    rest: &str,
    invalid: InvalidBuiltinChatCommand,
) -> Result<Option<&str>, InvalidBuiltinChatCommand> {
    if rest.is_empty() {
        return Ok(None);
    }
    if rest.contains(['\n', '\r']) {
        return Err(invalid);
    }
    let arg = rest.trim();
    let mut words = arg.split_whitespace();
    let first = words.next();
    match (first, words.next()) {
        (Some(word), None) => Ok(Some(word)),
        _ => Err(invalid),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EffortAvailability<'a> {
    Unavailable,
    Unknown,
    Levels(&'a [String]),
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum ModelEfforts {
    Unavailable,
    #[default]
    Unknown,
    Levels(Vec<String>),
}

impl ModelEfforts {
    pub fn from_catalog(effort_support: &str, effort_levels: &[String]) -> ModelEfforts {
        if effort_support == "unsupported" {
            ModelEfforts::Unavailable
        } else if !effort_levels.is_empty() {
            ModelEfforts::Levels(effort_levels.to_vec())
        } else {
            ModelEfforts::Unknown
        }
    }

    pub fn as_availability(&self) -> EffortAvailability<'_> {
        match self {
            ModelEfforts::Unavailable => EffortAvailability::Unavailable,
            ModelEfforts::Unknown => EffortAvailability::Unknown,
            ModelEfforts::Levels(levels) => EffortAvailability::Levels(levels),
        }
    }
}

pub fn normalize_effort(asked: &str, levels: &[String]) -> Option<String> {
    let asked = asked.trim();
    levels
        .iter()
        .find(|level| level.eq_ignore_ascii_case(asked))
        .cloned()
}

pub fn builtin_chat_commands(
    can_model: bool,
    efforts: EffortAvailability<'_>,
) -> Vec<ChatSlashCommand> {
    let mut commands = Vec::with_capacity(3);
    commands.push(ChatSlashCommand {
        name: COMPACT.into(),
        kind: Some(ChatSlashCommandKind::Command),
        description: Some("Compact the conversation context".into()),
        hint: None,
    });
    match efforts {
        EffortAvailability::Unavailable => {}
        EffortAvailability::Unknown => commands.push(ChatSlashCommand {
            name: EFFORT.into(),
            kind: Some(ChatSlashCommandKind::Command),
            description: Some("Change reasoning effort".into()),
            hint: Some("[level]".into()),
        }),
        EffortAvailability::Levels(levels) => {
            let hint = match levels.is_empty() {
                true => "[level]".into(),
                false => format!("[{}]", levels.join("|")),
            };
            commands.push(ChatSlashCommand {
                name: EFFORT.into(),
                kind: Some(ChatSlashCommandKind::Command),
                description: Some("Change reasoning effort".into()),
                hint: Some(hint),
            });
        }
    }
    if can_model {
        commands.push(ChatSlashCommand {
            name: MODEL.into(),
            kind: Some(ChatSlashCommandKind::Command),
            description: Some("Switch model".into()),
            hint: Some("[id]".into()),
        });
    }
    commands
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_builtin_chat_commands_and_refuses_invalid_usage() {
        let cases = [
            ("/compact", Ok(Some(BuiltinChatCommand::Compact))),
            ("  /compact \n", Ok(Some(BuiltinChatCommand::Compact))),
            ("/compact focus on tests", Ok(None)),
            ("/compact\nfocus on tests", Ok(None)),
            ("/compactor", Ok(None)),
            ("/effort", Ok(Some(BuiltinChatCommand::Effort(None)))),
            ("  /effort  ", Ok(Some(BuiltinChatCommand::Effort(None)))),
            (
                "/effort high",
                Ok(Some(BuiltinChatCommand::Effort(Some("high")))),
            ),
            (
                " /effort   XHIGH ",
                Ok(Some(BuiltinChatCommand::Effort(Some("XHIGH")))),
            ),
            ("/effort high extra", Err(InvalidBuiltinChatCommand::Effort)),
            ("/effort\nhigh", Err(InvalidBuiltinChatCommand::Effort)),
            ("/effort high\nmore", Err(InvalidBuiltinChatCommand::Effort)),
            ("/effort\r\nhigh", Err(InvalidBuiltinChatCommand::Effort)),
            ("/effortless", Ok(None)),
            ("please run /effort high", Ok(None)),
            ("/model", Ok(Some(BuiltinChatCommand::Model(None)))),
            (" /model ", Ok(Some(BuiltinChatCommand::Model(None)))),
            (
                "/model claude-opus-fake",
                Ok(Some(BuiltinChatCommand::Model(Some("claude-opus-fake")))),
            ),
            (
                "/model openai/gpt-6.1-terra",
                Ok(Some(BuiltinChatCommand::Model(Some(
                    "openai/gpt-6.1-terra",
                )))),
            ),
            (
                "/model claude-fable-fake[1m]",
                Ok(Some(BuiltinChatCommand::Model(Some(
                    "claude-fable-fake[1m]",
                )))),
            ),
            ("/model a b", Err(InvalidBuiltinChatCommand::Model)),
            ("/model\nopus", Err(InvalidBuiltinChatCommand::Model)),
            ("/model opus\nmore", Err(InvalidBuiltinChatCommand::Model)),
            ("/models", Ok(None)),
            ("", Ok(None)),
            ("   ", Ok(None)),
            ("hello world", Ok(None)),
        ];
        for (input, want) in cases {
            assert_eq!(parse_builtin_chat_command(input), want, "input={input:?}");
        }
    }

    #[test]
    fn builds_builtin_chat_commands_for_each_capability_shape() {
        let levels: Vec<String> = ["low", "medium", "high", "xhigh"]
            .into_iter()
            .map(String::from)
            .collect();

        let with_levels = builtin_chat_commands(true, EffortAvailability::Levels(&levels));
        let names: Vec<_> = with_levels.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(names, ["compact", "effort", "model"]);
        assert_eq!(with_levels[0].hint, None);
        assert_eq!(
            with_levels[1].hint.as_deref(),
            Some("[low|medium|high|xhigh]")
        );
        assert_eq!(with_levels[2].hint.as_deref(), Some("[id]"));
        assert!(
            with_levels
                .iter()
                .all(|c| c.kind == Some(ChatSlashCommandKind::Command))
        );

        let unknown = builtin_chat_commands(true, EffortAvailability::Unknown);
        assert_eq!(unknown[1].hint.as_deref(), Some("[level]"));

        let empty_levels = builtin_chat_commands(true, EffortAvailability::Levels(&[]));
        assert_eq!(empty_levels[1].hint.as_deref(), Some("[level]"));

        let no_effort = builtin_chat_commands(true, EffortAvailability::Unavailable);
        let names: Vec<_> = no_effort.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(names, ["compact", "model"]);

        let compact_only = builtin_chat_commands(false, EffortAvailability::Unavailable);
        let names: Vec<_> = compact_only.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(names, ["compact"]);
    }

    #[test]
    fn normalizes_effort_levels_case_insensitively() {
        let levels: Vec<String> = ["low", "medium", "high", "xhigh"]
            .into_iter()
            .map(String::from)
            .collect();
        assert_eq!(normalize_effort("HIGH", &levels).as_deref(), Some("high"));
        assert_eq!(
            normalize_effort(" XHigh ", &levels).as_deref(),
            Some("xhigh")
        );
        assert_eq!(normalize_effort("ultra", &levels), None);
    }
}
