use std::time::Duration;

use attn_harness::chatlog::{Ending, Head, Still};
use attn_harness::harness::{CHAT_ANSWER_TIMER, CHAT_END_TIMER, CHAT_IDLE_TIMER, CHAT_WAKE_TIMER};

use super::{Chat, millis_of};

/// How long a chat's agent runs on with nothing to do before it stops. Receipt (2026-12-20): an idle Claude chat's Claude
/// Code 2.1.353 holds 145 MB and spends one 10 ms tick in 30 s, besides Claude Code's own cleanup sweep, 7 to 14 s of CPU
/// once 10 minutes after it starts, which no option turns off. Coming back takes about 0.49 s. On seed s-bp96d3, 77% of
/// 4,915 next prompts in 627 Claude Code sessions came within 15 minutes, each later minute adding under 0.5%.
const IDLE_AFTER: Duration = Duration::from_mins(15);

/// How long an agent gets to answer each request before its session is open. Receipt (2026-12-28): Codex ccf9be8cc4 opens a
/// session once the MCP servers that the user marked required have started. They start together, and each gets 30 s to
/// connect, 30 s to initialize and 30 s for each page of its tools, or the user's own startup_timeout_sec for each of these.
/// So a healthy open can take 90 s and more, and one with 3 minutes for each step still fits. attnx cafde11 waits up to 30 s
/// for all its servers. OpenCode f73a31f8dc and Pi 32ce1851c8 do not wait for the user's servers, but OpenCode starts the one
/// that attn gives it first, with 30 s to connect and 30 s to list. Without servers, OpenCode
/// 2.6.7, 24 of them started at once on oma, took up to 6.1 s, and codex-acp opened 26,000 tokens in 1.7 s. The start of one
/// process took 25 s in a landing gate under load.
const OPEN_TRIPWIRE: Duration = Duration::from_mins(10);

/// How long an agent with an open session gets to answer what needs no model: to set an option, or to stop a run. Receipt
/// (2026-12-28): OpenCode 2.6.7, 24 of them at once on oma, took up to 0.5 s for an option. In the recordings Agy took 3 ms
/// from a stop to the end of the run and Claude Code 2.5 ms to take an interrupt.
const ANSWER_TRIPWIRE: Duration = Duration::from_mins(2);

/// How long an agent gets to end once it was told to. Receipt (2026-12-28): the host kills an agent that does not end by
/// itself, Claude Code's 7 s after its input closed. OpenCode 2.6.7, 24 of them at once on oma, ended within 91 ms of that.
pub(super) const END_TRIPWIRE: Duration = Duration::from_mins(2);

/// When the chat acts though nothing new came, and the timer that waits for it.
#[derive(Clone, Copy)]
pub(super) struct Due {
    pub at: i64,
    pub timer: &'static str,
}

fn time_to_answer(still: &Still) -> Duration {
    match still.opens {
        true => OPEN_TRIPWIRE,
        false => ANSWER_TRIPWIRE,
    }
}

fn due(since: i64, limit: Duration, timer: &'static str) -> Option<Due> {
    let at = since + limit.as_millis() as i64;
    (since != 0).then_some(Due { at, timer })
}

impl Chat {
    /// The next time that the log gives, or the mapper when it asked for one.
    pub(super) fn next_due(&self, head: &Head, wake: i64) -> Option<Due> {
        let still = &head.still;
        let own = match head.ending {
            Some(ending) => due(ending.at, END_TRIPWIRE, CHAT_END_TIMER),
            None => {
                let answer = due(still.asked_at, time_to_answer(still), CHAT_ANSWER_TIMER);
                let rests = self.h.def().marks_background;
                let rest = due(still.idle_since, IDLE_AFTER, CHAT_IDLE_TIMER);
                earliest(answer, rest.filter(|_| rests))
            }
        };
        earliest(own, due(wake, Duration::ZERO, CHAT_WAKE_TIMER))
    }

    /// What the agent did not do in the time that it had.
    pub(super) fn overdue(&self, head: &Head) -> Option<String> {
        let name = &self.h.def().harness.display_name;
        let has_passed = |since, limit| {
            due(since, limit, "").is_some_and(|due| due.at <= millis_of(self.host().clock().wall()))
        };
        let minutes = |limit: Duration| limit.as_secs() / 60;
        if let Some(Ending { at, .. }) = head.ending {
            let limit = minutes(END_TRIPWIRE);
            let why = format!("{name} did not end within {limit} minutes of being told to.");
            return has_passed(at, END_TRIPWIRE).then_some(why);
        }
        let Still {
            asked, asked_at, ..
        } = &head.still;
        let time = time_to_answer(&head.still);
        let limit = minutes(time);
        let why = format!("{name} did not answer {asked} within {limit} minutes.");
        has_passed(*asked_at, time).then_some(why)
    }

    /// Whether an agent that has nothing to do has had nothing to do for long enough to end.
    pub(super) fn has_rested(&self, still: &Still) -> bool {
        let since = due(still.idle_since, IDLE_AFTER, "");
        let now = millis_of(self.host().clock().wall());
        self.h.def().marks_background && since.is_some_and(|due| due.at <= now)
    }
}

fn earliest(one: Option<Due>, other: Option<Due>) -> Option<Due> {
    one.into_iter().chain(other).min_by_key(|due| due.at)
}
