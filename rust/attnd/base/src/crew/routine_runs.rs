use attn_asks::automation::Zone;
use attn_documents::bot;
use attn_harness::chatlog::{End, Failure, FailureKind, Outcome};
use attn_store::{AutomationDefinition, AutomationRun};

use crate::crew::filled;
use crate::crew::routine_cards::could_not_finish;

/// The answer of a run whose routine's own prompt, written before routine_report, still asks for it.
const OLD_NOTHING_TO_REPORT: &str = "NO_REPLY";

/// A run whose agent's turn ended.
pub struct EndedRun {
    pub run: AutomationRun,
    pub definition: AutomationDefinition,
    pub end: End,
    pub outcome: Outcome,
    pub report: String,
    pub words: String,
    pub never_began: bool,
}

impl EndedRun {
    pub fn line(&self, home: &Zone) -> String {
        if self.outcome == Outcome::ANSWERED {
            return bot::first_line(&self.report).text;
        }
        if self.outcome == Outcome::NO_REPLY {
            return match self.words == OLD_NOTHING_TO_REPORT {
                true => String::new(),
                false => bot::first_line(&self.words).text,
            };
        }
        if !could_not_finish(&self.outcome) {
            return String::new();
        }
        let message = bot::first_line(&self.end.why()).text;
        let reset = self.limit_reset(home);
        match (message.is_empty(), reset) {
            (true, Some(reset)) => reset,
            (false, Some(reset)) => format!("{message} · {reset}"),
            (true, None) => "The run failed".into(),
            (false, None) => message,
        }
    }

    fn limit_reset(&self, home: &Zone) -> Option<String> {
        let limited = |failure: &&Failure| failure.kind == FailureKind::RateLimited;
        let limit = self.end.failure.as_ref().filter(limited)?;
        let name = filled(&limit.limit).unwrap_or_else(|| "Usage limit".into());
        if limit.resets_at == 0 {
            return Some(format!("{name} reached"));
        }
        let resets = home.day_and_clock(limit.resets_at);
        Some(format!("{name} resets at {resets}"))
    }
}
