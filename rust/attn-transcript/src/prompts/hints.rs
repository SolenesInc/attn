#[rustfmt::skip]
mod generated;

use std::collections::BTreeSet;

use super::{Launch, render_text};
use generated::CATALOG_HINTS;

pub struct Hint {
    pub family: &'static str,
    pub setting: &'static str,
    pub shell: &'static str,
    pub tool: &'static str,
}

pub struct Hints {
    pub leads: &'static [Hint],
    pub rows: &'static [Hint],
}

type Spelling = fn(&Hint) -> &'static str;

const SHELL: Spelling = |hint| hint.shell;
const TOOL: Spelling = |hint| hint.tool;

impl Hints {
    fn always(&self, spelling: Spelling) -> String {
        self.render(spelling, |_| true, |hint| hint.setting.is_empty())
    }

    fn render(
        &self,
        spelling: Spelling,
        leads: impl Fn(&Hint) -> bool,
        shown: impl Fn(&Hint) -> bool,
    ) -> String {
        let texts = |hints: &mut dyn Iterator<Item = &Hint>, separator: &str| {
            let shown = hints.filter(|hint| shown(hint)).map(spelling);
            let shown: Vec<_> = shown.filter(|text| !text.is_empty()).collect();
            shown.join(separator)
        };
        let leads = texts(&mut self.leads.iter().filter(|hint| leads(hint)), " ");
        let rows = texts(&mut self.rows.iter(), "\n");
        format!("{leads}\n\n{rows}").trim().into()
    }

    fn for_launch(&self, launch: &Launch) -> String {
        self.render(
            SHELL,
            |lead| lead.family != "ask",
            |hint| match hint.family {
                _ if launch.agent_tools && !hint.tool.is_empty() => false,
                "ask" => launch.asks,
                "vent" => launch.vent,
                "chat" => launch.chat && (hint.setting.is_empty() || launch.on(hint.setting)),
                _ => hint.setting.is_empty() || launch.on(hint.setting),
            },
        )
    }
}

/// Every setting that a hint waits for.
pub fn hint_settings() -> Vec<&'static str> {
    let settings = CATALOG_HINTS.rows.iter().map(|hint| hint.setting);
    let settings: BTreeSet<_> = settings.filter(|setting| !setting.is_empty()).collect();
    settings.into_iter().collect()
}

impl Launch {
    pub fn shell_hints(&self) -> String {
        CATALOG_HINTS.for_launch(self)
    }
}

/// The map of what attn can do. The launch lines are those of the tools that only the reader's launch is offered.
pub fn attn_map(through_tools: bool, launch_lines: &[&str]) -> String {
    let (event, name, spelling) = match through_tools {
        true => ("attn-map-tools", "tool_hints", TOOL),
        false => ("attn-map", "shell_hints", SHELL),
    };
    let mut hints = CATALOG_HINTS.always(spelling);
    for line in launch_lines.iter().filter(|_| through_tools) {
        hints += &format!("\n{line}");
    }
    render_text("session", event, &[(name, &hints)])
}
