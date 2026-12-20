mod choices;
mod reader;
mod site;

use choices::Command;

pub const SHELL: &str = "shell";
pub const FETCH: &str = "fetch";

pub struct Call {
    pub tool: String,
    pub command: String,
    pub url: String,
}

pub struct Rule {
    pub tool: String,
    pub pattern: String,
}

pub enum Verdict {
    Allowed {
        rule: usize,
    },
    Ask {
        commands: Vec<Vec<String>>,
        choices: Vec<Vec<u32>>,
        pick: usize,
    },
}

impl Verdict {
    fn ask_whole(command: Vec<String>) -> Self {
        Verdict::Ask {
            commands: vec![command],
            choices: vec![vec![0]],
            pick: 0,
        }
    }

    fn unreadable() -> Self {
        Verdict::Ask {
            commands: Vec::new(),
            choices: Vec::new(),
            pick: 0,
        }
    }
}

pub fn judge(call: &Call, rules: &[Rule]) -> Verdict {
    let rule_for = |matches: &dyn Fn(&str) -> bool| {
        rules
            .iter()
            .position(|rule| rule.tool == call.tool && matches(&rule.pattern))
    };
    match call.tool.as_str() {
        SHELL => judge_shell(&call.command, rule_for),
        FETCH => match site::site(&call.url) {
            None => Verdict::unreadable(),
            Some(site) => match rule_for(&|pattern| pattern == site) {
                Some(rule) => Verdict::Allowed { rule },
                None => Verdict::ask_whole(vec![site.to_string()]),
            },
        },
        _ => match rule_for(&str::is_empty) {
            Some(rule) => Verdict::Allowed { rule },
            None => Verdict::ask_whole(Vec::new()),
        },
    }
}

fn judge_shell(
    command: &str,
    rule_for: impl Fn(&dyn Fn(&str) -> bool) -> Option<usize>,
) -> Verdict {
    let Some(commands) = reader::read(command) else {
        return Verdict::unreadable();
    };
    let mut allowed_by = None;
    let mut uncovered: Vec<Command> = Vec::new();
    for words in commands {
        let command = Command::new(&words);
        match rule_for(&|pattern| command.matches(pattern)) {
            Some(rule) => {
                allowed_by.get_or_insert(rule);
            }
            None if !uncovered.iter().any(|seen| seen.words() == command.words()) => {
                uncovered.push(command)
            }
            None => {}
        }
    }
    match (uncovered.is_empty(), allowed_by) {
        (true, Some(rule)) => Verdict::Allowed { rule },
        _ => {
            let (choices, pick) = choices::for_commands(&uncovered);
            Verdict::Ask {
                commands: uncovered.iter().map(|c| c.words().to_vec()).collect(),
                choices,
                pick,
            }
        }
    }
}
