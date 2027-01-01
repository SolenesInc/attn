//! Chats with a stand-in for the agent program, compared with the values recorded for the same plays.
//!
//! With ATTN_PLAY_RECORD set, a test records new values instead of comparing.

#![expect(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    reason = "test code exercises runtime and filesystem primitives directly"
)]
#![expect(clippy::unwrap_used, reason = "integration test helpers")]

mod play;

use std::path::{Path, PathBuf};

use play::storm::Storm;
use play::{
    Stage, Step, accounts, attnx, background, closing, daemon, failed_start, given_up,
    harness_table, left, program, recorded, silent, stops, unkept,
};

#[tokio::test(flavor = "multi_thread")]
async fn daemon() {
    if let Ok(config) = std::env::var("ATTN_PLAY") {
        daemon::run(&config).await;
    }
}

#[test]
fn program() {
    if let Ok(root) = std::env::var("ATTN_PLAY_PROGRAM") {
        program::run(&root);
    }
}

fn records() -> bool {
    std::env::var_os("ATTN_PLAY_RECORD").is_some()
}

fn manifest_dir() -> PathBuf {
    PathBuf::from(
        std::env::var_os("CARGO_MANIFEST_DIR").unwrap_or_else(|| env!("CARGO_MANIFEST_DIR").into()),
    )
}

fn values(name: &str) -> PathBuf {
    let dir = manifest_dir().join("testdata/plays");
    dir.join(format!("{name}.json"))
}

fn stage(harness: &str, values: &Path, records: bool) -> Stage {
    if records {
        return Stage::new(harness, None);
    }
    let wants = std::fs::read_to_string(values).unwrap();
    Stage::new(harness, Some(serde_json::from_str(&wants).unwrap()))
}

/// Compares what happens in the play with the values, or records it as the values.
async fn agrees(harness: &str, name: &str, play: impl AsyncFn(&mut Stage)) {
    plays_out(harness, name, records(), play).await;
}

/// Plays until each id is as long as in nearly every play. When recording, the steps become the values.
async fn plays_out(harness: &str, name: &str, records: bool, play: impl AsyncFn(&mut Stage)) {
    let values = values(name);
    loop {
        let mut stage = stage(harness, &values, records);
        play(&mut stage).await;
        if stage.has_short_id {
            stage.end().await;
            continue;
        }
        if let Some(differences) = compared(stage.end().await, &values, records) {
            panic!("{differences}");
        }
        return;
    }
}

/// The interrupt of a person and the loop of the chat report at once, so in that step the reports keep their order only
/// within each kind.
fn is_same(got: &Step, want: &Step) -> bool {
    if !got.did.contains("\"interrupt\"") {
        return match got.said.iter().any(|said| said == "the daemon died") {
            true => beside_programs(got) == beside_programs(want),
            false => got == want,
        };
    }
    let by_kind = |step: &Step| {
        let mut step = step.clone();
        step.said
            .sort_by_key(|said| said.split(',').next().unwrap().to_string());
        step
    };
    by_kind(got) == by_kind(want)
}

/// A daemon that starts has a harness ask its program for its models and account while it takes up the chat, so what it
/// asks and what the chat reports keep their order only among themselves. So do the words that no agent read, which the
/// start gives back while the loop of the chat reports what its runs spent.
fn beside_programs(step: &Step) -> Step {
    let mut step = step.clone();
    step.said.sort_by_key(|said| {
        (
            said.starts_with("[\"run\""),
            said.starts_with("[\"unread\""),
        )
    });
    step
}

/// What differs from the values.
fn compared(steps: Vec<Step>, values: &Path, records: bool) -> Option<String> {
    if records {
        let text = serde_json::to_string_pretty(&steps).unwrap() + "\n";
        play::write(values, &text, 0o644);
        return None;
    }
    let wants: Vec<Step> = serde_json::from_str(&std::fs::read_to_string(values).unwrap()).unwrap();
    let differ: Vec<String> = steps
        .iter()
        .zip(&wants)
        .enumerate()
        .filter(|(_, (got, want))| !is_same(got, want))
        .map(|(n, (got, want))| format!("step {n}, {}\n{}", got.did, difference(got, want)))
        .collect();
    let count = differ.len() + steps.len().abs_diff(wants.len());
    let first = differ.iter().take(3).cloned().collect::<Vec<_>>();
    let name = values.display();
    let of = steps.len();
    (count > 0).then(|| format!("{name}: {count} of {of} steps differ\n{}", first.join("\n")))
}

/// The lines that only one of them has.
fn difference(got: &Step, want: &Step) -> String {
    let lines = |step: &Step| -> Vec<String> {
        let all = serde_json::to_value(step).unwrap();
        let mut lines = Vec::new();
        for (field, value) in all.as_object().unwrap() {
            let values = match value.as_array() {
                Some(all) if field != "at" => all.iter().map(ToString::to_string).collect(),
                _ => vec![value.to_string()],
            };
            for value in values {
                lines.extend(value.split(" | ").map(|part| format!("{field}: {part}")));
            }
        }
        lines
    };
    let (got, want) = (lines(got), lines(want));
    let only = |sign: &str, these: &[String], those: &[String]| {
        let only = these.iter().filter(|line| !those.contains(line));
        only.map(|line| format!("  {sign} {line}\n"))
            .collect::<String>()
    };
    let differs = only("Rust", &got, &want) + &only("Go  ", &want, &got);
    match differs.is_empty() {
        true => format!("  in another order or number: Rust {got:#?}\nGo {want:#?}"),
        false => differs,
    }
}

struct Play {
    harness: &'static str,
    recording: PathBuf,
    name: String,
}

impl Play {
    async fn runs(self, set: impl Fn(&mut Stage)) {
        self.plays_out(records(), set).await;
    }

    /// Compares with the values of another play, also when that one is recorded.
    async fn only_compares(self, set: impl Fn(&mut Stage)) {
        self.plays_out(false, set).await;
    }

    async fn plays_out(self, records: bool, set: impl Fn(&mut Stage)) {
        plays_out(self.harness, &self.name, records, async |stage| {
            set(stage);
            recorded::play(stage, &self.recording, None).await;
        })
        .await;
    }
}

macro_rules! plays {
    ($($test:ident $harness:literal $recording:expr;)*) => {
        plays! { |_: &mut super::Stage| {} => $($test $harness $recording;)* }
    };
    ($set:expr => $($test:ident $harness:literal $recording:expr;)*) => {$(
        mod $test {
            use super::{Play, recorded::*};

            fn play(how: &str) -> Play {
                let name = concat!($harness, "/", stringify!($test));
                Play {
                    harness: $harness,
                    recording: $recording,
                    name: format!("{name}{how}"),
                }
            }

            #[tokio::test(flavor = "multi_thread")]
            async fn as_recorded() {
                play("").runs($set).await;
            }

            #[tokio::test(flavor = "multi_thread")]
            async fn with_a_new_daemon_after_each_step() {
                let restarts = |stage: &mut super::Stage| {
                    ($set)(stage);
                    stage.restarts = true;
                };
                play("-restarts").runs(restarts).await;
            }
        }
    )*};
}

plays! {
    background_command "claude" claude("background-command");
    catch_up "claude" claude("catch-up");
    compaction "claude" claude("compaction");
    edit "claude" claude("edit");
    failed_tool "claude" claude("failed-tool");
    interrupt_during_tool "claude" claude("interrupt-during-tool");
    lost_session "claude" claude("lost-session");
    rate_limit "claude" claude("rate-limit");
    refusal_retry "claude" claude("refusal-retry");
    resume "claude" claude("resume");
    signed_out "claude" claude("signed-out");
    steer "claude" claude("steer");
    subagent "claude" claude("subagent");
    text "claude" claude("text");
    thinking "claude" claude("thinking");
    tool_call "claude" claude("tool-call");
    two_runs_one_batch "claude" claude("two-runs-one-batch");
    agy_session "agy" acp("agy");
    opencode_session "opencode" acp("opencode");
    pi_session "pi" acp("pi");
    codex_session "codex" acp("codex");
    idle_compaction "claude" claude("idle-compaction");
    limits "claude" claude("limits");
    startup_hooks "claude" claude("startup-hooks");
    task_progress "claude" claude("task-progress");
    asks "claude" claude("asks");
    later_build "claude" claude("later-build");
    codex_work "codex" acp("work");
    opencode_work "opencode" acp("work");
    pi_work "pi" acp("work");
    agy_work "agy" acp("work");
    switch "opencode" acp("switch");
}

/// In Go a call ends what it began when nobody waits for its answer any more. The values are those of the callers that wait.
macro_rules! callers_leave {
    ($($test:ident $harness:literal $recording:expr;)*) => {mod whose_callers_leave {$(
        #[tokio::test(flavor = "multi_thread")]
        async fn $test() {
            use super::recorded::*;

            let play = super::Play {
                harness: $harness,
                recording: $recording,
                name: concat!($harness, "/", stringify!($test)).into(),
            };
            play.only_compares(|stage| stage.callers_leave = true).await;
        }
    )*}};
}

callers_leave! {
    interrupt_during_tool "claude" claude("interrupt-during-tool");
    asks "claude" claude("asks");
    codex_work "codex" acp("work");
    pi_work "pi" acp("work");
    switch "opencode" acp("switch");
}

plays! {
    super::Stage::with_places =>
    branch "claude" claude("branch");
    branch_after_a_stop "claude" claude("branch-after-a-stop");
    stop_as_another_run_starts "claude" claude("stop-as-another-run-starts");
    branch_twice "claude" claude("branch-twice");
    branch_returns "claude" claude("branch-returns");
    branch_past_a_switch "codex" acp("branch-past-a-switch");
}

macro_rules! ends {
    ($how:ident: $($test:ident $point:literal in $($of:ident $harness:literal $recording:expr),*;)*) => {$(
        mod $test {
            use super::{Play, recorded::*};

            $(
                #[tokio::test(flavor = "multi_thread")]
                async fn $of() {
                    let play = Play {
                        harness: $harness,
                        recording: $recording,
                        name: concat!(stringify!($how), "/", $point, "-", stringify!($of)).into(),
                    };
                    play.runs(|stage| stage.$how($point)).await;
                }
            )*
        }
    )*};
}

ends! {
    dies_at:
    dies_before_a_batch_is_kept "chat-batch-committing" in
        pi "pi" acp("pi"),
        opencode "opencode" acp("opencode"),
        codex "codex" acp("codex");
    dies_after_a_batch_is_kept "chat-batch-committed" in
        pi "pi" acp("pi"),
        opencode "opencode" acp("opencode"),
        codex "codex" acp("codex");
    dies_before_a_batch_of_claude_is_kept "stream-json-batch-committing" in
        two_runs "claude" claude("two-runs-one-batch"),
        interrupted "claude" claude("interrupt-during-tool");
    dies_after_a_batch_of_claude_is_kept "stream-json-batch-committed" in
        two_runs "claude" claude("two-runs-one-batch"),
        interrupted "claude" claude("interrupt-during-tool");
    dies_after_the_program_got_a_line "chat-line-written" in
        two_runs "claude" claude("two-runs-one-batch"),
        interrupted "claude" claude("interrupt-during-tool"),
        agy "agy" acp("agy"),
        pi "pi" acp("pi");
    dies_after_the_end_of_a_run_was_told "chat-run-end-reported" in
        two_runs "claude" claude("two-runs-one-batch"),
        agy "agy" acp("agy"),
        pi "pi" acp("pi");
    dies_when_the_program_ended "chat-agent-ended" in
        two_runs "claude" claude("two-runs-one-batch"),
        interrupted "claude" claude("interrupt-during-tool");
    dies_when_the_end_of_the_program_was_handled "chat-agent-end-handled" in
        two_runs "claude" claude("two-runs-one-batch"),
        interrupted "claude" claude("interrupt-during-tool");
    dies_with_a_prompt_owed "acp-prompt-owed" in
        agy "agy" acp("agy"),
        pi "pi" acp("pi");
    dies_when_the_chat_shall_go_to_another "chat-switch-leaving" in
        opencode "opencode" acp("switch");
    dies_when_no_program_has_the_chat "chat-switch-parked" in
        opencode "opencode" acp("switch");
    dies_when_the_other_program_has_the_chat "chat-switch-held" in
        opencode "opencode" acp("switch");
}

ends! {
    stops_at:
    stops_before_a_batch_is_kept "chat-batch-committing" in
        agy "agy" acp("agy"),
        codex "codex" acp("codex"),
        opencode "opencode" acp("opencode"),
        pi "pi" acp("pi");
    stops_after_a_batch_is_kept "chat-batch-committed" in
        agy "agy" acp("agy");
    stops_before_a_batch_of_claude_is_kept "stream-json-batch-committing" in
        interrupted "claude" claude("interrupt-during-tool"),
        steered "claude" claude("steer"),
        two_runs "claude" claude("two-runs-one-batch");
    stops_after_a_batch_of_claude_is_kept "stream-json-batch-committed" in
        two_runs "claude" claude("two-runs-one-batch");
    stops_when_the_program_ended "chat-agent-ended" in
        two_runs "claude" claude("two-runs-one-batch");
    stops_with_a_prompt_owed "acp-prompt-owed" in
        pi "pi" acp("pi");
}

async fn attnx(name: &str, seed: u64, set: impl Fn(&mut Stage)) {
    agrees("attnx", &format!("attnx/{name}-{seed}"), async |stage| {
        set(stage);
        attnx::play(stage, seed, false).await;
    })
    .await;
}

macro_rules! attnx_sessions {
    ($($test:ident $seed:literal;)*) => {$(
        mod $test {
            use super::attnx;

            #[tokio::test(flavor = "multi_thread")]
            async fn plain() {
                attnx("plain", $seed, |_| {}).await;
            }

            #[tokio::test(flavor = "multi_thread")]
            async fn with_a_new_daemon_after_each_step() {
                attnx("restarts", $seed, |stage| stage.restarts = true).await;
            }

            #[tokio::test(flavor = "multi_thread")]
            async fn dies_before_a_batch_is_kept() {
                attnx("committing", $seed, |stage| stage.dies_at("chat-batch-committing")).await;
            }

            #[tokio::test(flavor = "multi_thread")]
            async fn dies_after_a_batch_is_kept() {
                attnx("committed", $seed, |stage| stage.dies_at("chat-batch-committed")).await;
            }

            #[tokio::test(flavor = "multi_thread")]
            async fn stops_before_a_batch_is_kept() {
                attnx("stops", $seed, |stage| stage.stops_at("chat-batch-committing")).await;
            }

            #[tokio::test(flavor = "multi_thread")]
            async fn dies_when_the_session_is_lost() {
                attnx("lost", $seed, |stage| stage.dies_at("attnx-session-lost")).await;
            }
        }
    )*};
}

attnx_sessions! {
    attnx_session_1 1;
    attnx_session_2 2;
    attnx_session_3 3;
    attnx_session_4 4;
}

async fn account(harness: &str, restarts: bool) {
    let kind = if restarts { "-restarts" } else { "" };
    agrees(
        harness,
        &format!("accounts/{harness}{kind}"),
        async |stage| {
            stage.restarts = restarts;
            accounts::play(stage).await;
        },
    )
    .await;
}

macro_rules! accounts {
    ($($harness:ident)*) => {mod accounts_of {$(
        mod $harness {
            #[tokio::test(flavor = "multi_thread")]
            async fn plain() {
                super::super::account(stringify!($harness), false).await;
            }

            #[tokio::test(flavor = "multi_thread")]
            async fn with_a_new_daemon_after_each_step() {
                super::super::account(stringify!($harness), true).await;
            }
        }
    )*}};
}

accounts! { claude codex agy opencode pi attnx }

macro_rules! stops_during_a_start {
    ($($harness:ident)*) => {mod stops_during_a_start_of {$(
        #[tokio::test(flavor = "multi_thread")]
        async fn $harness() {
            let harness = stringify!($harness);
            super::agrees(harness, &format!("stops/{harness}"), super::stops::play).await;
        }
    )*}};
}

stops_during_a_start! { claude pi attnx }

macro_rules! launches_during_a_close {
    ($($harness:ident)*) => {mod launches_during_a_close_of {$(
        #[tokio::test(flavor = "multi_thread")]
        async fn $harness() {
            let harness = stringify!($harness);
            super::agrees(harness, &format!("closing/{harness}"), super::closing::play).await;
        }
    )*}};
}

launches_during_a_close! { claude pi }

async fn bot_chat(harness: &str, recording: PathBuf) {
    agrees(harness, &format!("bot/{harness}"), async |stage| {
        stage.change_world(&serde_json::json!({"bot": "b-1"}));
        recorded::play(stage, &recording, None).await;
    })
    .await;
}

/// Recordings in which attn writes to the agent, so its notes hold the bot's words back.
#[tokio::test(flavor = "multi_thread")]
async fn bot_chat_of_claude() {
    bot_chat("claude", recorded::claude("asks")).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn bot_chat_of_pi() {
    bot_chat("pi", recorded::acp("work")).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_program_left_running_ends_when_the_launch_that_takes_its_chat_has_run_out_of_time() {
    let mut stage = Stage::new("claude", None);
    left::play(&mut stage).await;
    stage.end().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_program_whose_start_the_chat_log_did_not_keep_leaves_no_folder() {
    let mut stage = Stage::new("claude", None);
    unkept::play(&mut stage).await;
    stage.end().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_claude_that_is_signed_out_ends_its_run_with_that_kind_and_its_own_words() {
    let mut stage = Stage::new("claude", None);
    recorded::play(&mut stage, &recorded::claude("signed-out"), None).await;
    let end = stage.newest("end");
    assert_eq!(end["outcome"], "failed", "{end}");
    assert_eq!(end["failure"]["kind"], "signed_out", "{end}");
    assert_eq!(
        end["failure"]["details"],
        "Claude Code ended the run: Invalid API key · Fix external API key"
    );
    stage.end().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_claude_that_asks_the_model_again_shows_it_and_the_run_still_answers() {
    let mut stage = Stage::new("claude", None);
    recorded::play(&mut stage, &recorded::claude("rate-limit"), None).await;
    let notice = stage.newest("notice");
    assert_eq!(
        notice["text"],
        "Asking the model again, try 1 of 10: The agent reached a usage limit."
    );
    assert_eq!(notice["own_work"], true, "{notice}");
    assert_eq!(stage.newest("end")["outcome"], "answered");
    stage.end().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn attnx_shows_only_what_the_balance_paid_on_go_and_not_on_the_next_run() {
    let mut stage = Stage::new("attnx", None);
    let mut agent = attnx::opencode(&mut stage, "opencode-go").await;
    agent.paid("opencode-go", "go", 0.0);
    agent.paid("opencode-go", "balance", 0.04);
    let rows = agent.finish(&mut stage, "answered").await;
    let [_, answer, note, end] = rows.as_slice() else {
        panic!("{rows:?}")
    };
    assert_eq!(answer["_tag"], "assistant");
    assert_eq!(answer["text"], "The answer.");
    assert_eq!(note["_tag"], "notice");
    assert_eq!(note["event"], "info");
    assert_eq!(
        note["text"],
        "OpenCode paid this answer from your balance: $0.04. Go is at its limit, and Use balance is on in OpenCode Console."
    );
    assert_eq!(end["_tag"], "turn");
    agent.prompt(&mut stage, "second").await;
    agent.paid("opencode-go", "go", 0.0);
    let rows = agent.finish(&mut stage, "answered").await;
    let tags: Vec<_> = rows
        .iter()
        .map(|row| row["_tag"].as_str().unwrap())
        .collect();
    assert_eq!(
        tags,
        [
            "user",
            "assistant",
            "notice",
            "turn",
            "user",
            "assistant",
            "turn"
        ]
    );
    stage.end().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn attnx_counts_each_balance_payment_once_across_a_daemon_restart() {
    let mut stage = Stage::new("attnx", None);
    let mut agent = attnx::opencode(&mut stage, "opencode-go").await;
    agent.paid("opencode-go", "go", 0.0);
    agent.paid("opencode-go", "balance", 0.016);
    agent.says_text("Still working.");
    let rows = agent.rows(&mut stage).await;
    let [_, progress] = rows.as_slice() else {
        panic!("{rows:?}")
    };
    assert_eq!(progress["text"], "Still working.");
    stage.restart().await;
    agent.paid("opencode-go", "byok", 0.05);
    agent.paid("opencode-go", "balance", 0.026);
    let rows = agent.finish(&mut stage, "answered").await;
    let [_, _, _, note, end] = rows.as_slice() else {
        panic!("{rows:?}")
    };
    assert_eq!(note["event"], "info");
    assert!(note["text"].as_str().unwrap().contains("$0.04"), "{note}");
    assert_eq!(end["_tag"], "turn");
    stage.end().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn attnx_shows_a_small_balance_payment_even_when_the_run_fails_or_is_stopped() {
    let mut stage = Stage::new("attnx", None);
    let mut agent = attnx::opencode(&mut stage, "opencode-go").await;
    for (how, outcome) in [("modelError", "failed"), ("aborted", "interrupted")] {
        if how == "aborted" {
            agent.prompt(&mut stage, "second").await;
        }
        agent.paid("opencode-go", "balance", 0.003);
        let rows = agent.finish(&mut stage, how).await;
        let [.., note, end] = rows.as_slice() else {
            panic!("{rows:?}")
        };
        assert_eq!(note["event"], "info", "{rows:?}");
        assert!(note["text"].as_str().unwrap().contains("<$0.01"), "{note}");
        assert_eq!(end["outcome"], outcome);
    }
    stage.end().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn claude_failed_compact_keeps_context_full_standing() {
    let mut stage = Stage::new("claude", None);
    play::compaction_failed::claude(&mut stage).await;
    stage.end().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn claude_second_failed_compact_keeps_context_full_standing() {
    let mut stage = Stage::new("claude", None);
    play::compaction_failed::claude_second_failed_compact(&mut stage).await;
    stage.end().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn claude_failed_compact_with_api_retry_keeps_context_full_standing() {
    let mut stage = Stage::new("claude", None);
    play::compaction_failed::claude_api_retry_during_failed_compact(&mut stage).await;
    stage.end().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn claude_same_batch_compact_and_fail_keeps_waiting_input() {
    let mut stage = Stage::new("claude", None);
    play::compaction_failed::claude_same_batch_compact_and_fail(&mut stage).await;
    stage.end().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn claude_auto_compact_during_own_work_keeps_waiting_input() {
    let mut stage = Stage::new("claude", None);
    play::compaction_failed::claude_auto_compact_during_own_work(&mut stage).await;
    stage.end().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn claude_failed_compact_survives_daemon_restart() {
    let mut stage = Stage::new("claude", None);
    play::compaction_failed::claude_survives_restart(&mut stage).await;
    stage.end().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn claude_queued_compact_before_failure_waits_across_restart_and_take_first() {
    let mut stage = Stage::new("claude", None);
    play::compaction_failed::claude_queued_compact_before_failure_waits(&mut stage).await;
    stage.end().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn attnx_that_never_opens_for_a_compact_keeps_context_full_standing() {
    let mut stage = Stage::new("claude", None);
    play::compaction_failed::attnx_that_never_opens(&mut stage).await;
    stage.end().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn acp_that_never_opens_for_a_compact_keeps_context_full_standing() {
    let mut stage = Stage::new("claude", None);
    play::compaction_failed::acp_that_never_opens(&mut stage).await;
    stage.end().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn attnx_failed_compact_keeps_context_full_standing() {
    let mut stage = Stage::new("claude", None);
    play::compaction_failed::attnx(&mut stage).await;
    stage.end().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn acp_failed_compact_keeps_context_full_standing() {
    let mut stage = Stage::new("claude", None);
    play::compaction_failed::acp(&mut stage).await;
    stage.end().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn claude_failed_compact_with_own_fix_stands_as_newest_failure() {
    let mut stage = Stage::new("claude", None);
    play::compaction_failed::claude_signed_out(&mut stage).await;
    stage.end().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn attnx_failed_compact_with_own_fix_stands_as_newest_failure() {
    let mut stage = Stage::new("claude", None);
    play::compaction_failed::attnx_overloaded(&mut stage).await;
    stage.end().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn acp_failed_compact_with_own_fix_stands_as_newest_failure() {
    let mut stage = Stage::new("claude", None);
    play::compaction_failed::acp_not_started(&mut stage).await;
    stage.end().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn failed_compact_in_healthy_chat_shows_only_compaction_row() {
    let mut stage = Stage::new("claude", None);
    play::compaction_failed::healthy_chat_shows_only_compaction_row(&mut stage).await;
    stage.end().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn attnx_maps_unavailable_to_overloaded() {
    let mut stage = Stage::new("attnx", None);
    let mut agent = attnx::opencode(&mut stage, "opencode").await;
    agent.end_failed("unavailable", "503 upstream unavailable");
    let rows = agent.rows(&mut stage).await;
    let [_, end] = rows.as_slice() else {
        panic!("{rows:?}")
    };
    assert_eq!(end["outcome"], "failed", "{end}");
    assert_eq!(end["failure"]["kind"], "overloaded", "{end}");
    assert_eq!(
        end["failure"]["details"], "503 upstream unavailable",
        "{end}"
    );
    stage.end().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn attnx_does_not_claim_go_is_at_its_limit_for_a_pay_as_you_go_model() {
    let mut stage = Stage::new("attnx", None);
    let mut agent = attnx::opencode(&mut stage, "opencode").await;
    agent.paid("opencode", "balance", 0.04);
    let rows = agent.finish(&mut stage, "answered").await;
    let [_, answer, end] = rows.as_slice() else {
        panic!("{rows:?}")
    };
    assert_eq!(answer["text"], "The answer.");
    assert_eq!(end["_tag"], "turn");
    stage.end().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn attnx_background_commands_use_single_line_labels_and_suppress_mid_turn_notices() {
    let mut stage = Stage::new("attnx", None);
    background::attnx(&mut stage).await;
    stage.end().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn attnx_says_nothing_of_a_command_that_ends_in_a_run_that_a_restarted_daemon_goes_on_with() {
    let mut stage = Stage::new("attnx", None);
    background::attnx_restarted_mid_run(&mut stage).await;
    stage.end().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn attnx_notices_a_command_that_ends_after_input_is_sent_before_attnx_starts_its_run() {
    let mut stage = Stage::new("attnx", None);
    background::attnx_ended_before_run_starts(&mut stage).await;
    stage.end().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn attnx_skills_populate_update_deduplicate_clear_and_reset_on_switch() {
    let mut stage = Stage::new("attnx", None);
    let mut agent = attnx::opencode(&mut stage, "opencode-go").await;
    let command_notices = |stage: &Stage| -> i64 {
        (stage.db())
            .query_row(
                "SELECT count(*) FROM entry WHERE kind = 'notice' AND json_extract(data, '$.event') = 'commands'",
                [],
                |row| row.get(0),
            )
            .unwrap()
    };
    let skills_in = |timeline: &serde_json::Value| -> Vec<(String, String, String, String)> {
        timeline["state"]["commands"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|cmd| cmd["kind"] == "skill")
            .map(|cmd| {
                (
                    cmd["name"].as_str().unwrap().into(),
                    cmd["kind"].as_str().unwrap().into(),
                    cmd["description"].as_str().unwrap_or_default().into(),
                    cmd["hint"].as_str().unwrap_or_default().into(),
                )
            })
            .collect()
    };

    agent.say_skills(serde_json::json!([
        {"name": " /review ", "description": " Review a change "},
        {"name": "", "description": "empty"},
        {"name": " / ", "description": "slash only"},
        {"name": "deploy"},
    ]));
    let timeline = agent.timeline(&mut stage).await;
    assert_eq!(
        skills_in(&timeline),
        vec![
            (
                "review".into(),
                "skill".into(),
                "Review a change".into(),
                "".into()
            ),
            ("deploy".into(), "skill".into(), "".into(), "".into()),
        ],
        "{timeline}"
    );
    assert_eq!(command_notices(&stage), 1);

    agent.say_skills(serde_json::json!([
        {"name": "review", "description": "Review a change"},
        {"name": "deploy", "description": ""},
    ]));
    let timeline = agent.timeline(&mut stage).await;
    assert_eq!(
        skills_in(&timeline),
        vec![
            (
                "review".into(),
                "skill".into(),
                "Review a change".into(),
                "".into()
            ),
            ("deploy".into(), "skill".into(), "".into(), "".into()),
        ],
        "{timeline}"
    );
    assert_eq!(command_notices(&stage), 1);

    stage.restart().await;
    agent.say_skills(serde_json::json!([
        {"name": "review", "description": "Review a change"},
        {"name": "deploy"},
    ]));
    let timeline = agent.timeline(&mut stage).await;
    assert_eq!(skills_in(&timeline).len(), 2, "{timeline}");
    assert_eq!(command_notices(&stage), 1);

    agent.say_skills(serde_json::json!([
        {"name": "review", "description": "Review a change"},
        {"name": "ship", "description": "Ship a release"},
    ]));
    let timeline = agent.timeline(&mut stage).await;
    assert_eq!(
        skills_in(&timeline),
        vec![
            (
                "review".into(),
                "skill".into(),
                "Review a change".into(),
                "".into()
            ),
            (
                "ship".into(),
                "skill".into(),
                "Ship a release".into(),
                "".into()
            ),
        ],
        "{timeline}"
    );
    assert_eq!(command_notices(&stage), 2);

    agent.say_skills(serde_json::json!([]));
    let timeline = agent.timeline(&mut stage).await;
    assert_eq!(
        skills_in(&timeline),
        Vec::<(String, String, String, String)>::new(),
        "{timeline}"
    );
    assert_eq!(command_notices(&stage), 3);

    stage.restart().await;
    let timeline = agent.timeline(&mut stage).await;
    assert_eq!(
        skills_in(&timeline),
        Vec::<(String, String, String, String)>::new(),
        "{timeline}"
    );

    agent.say_skills(serde_json::json!([
        {"name": "review", "description": "Review a change"},
    ]));
    let timeline = agent.timeline(&mut stage).await;
    assert_eq!(skills_in(&timeline).len(), 1, "{timeline}");

    stage
        .order(serde_json::json!({
            "do": "leave",
            "to": {"harness": "claude", "model": "claude-opus-5-6"},
        }))
        .await;
    let timeline = agent.timeline(&mut stage).await;
    assert_eq!(
        skills_in(&timeline),
        Vec::<(String, String, String, String)>::new(),
        "{timeline}"
    );
    stage.end().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn claude_says_in_one_line_which_background_command_ended() {
    let mut stage = Stage::new("claude", None);
    background::claude_labels(&mut stage).await;
    stage.end().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_agent_that_fails_before_its_session_opens_is_not_given_the_model_of_the_one_before() {
    let mut stage = Stage::new("opencode", None);
    given_up::before_the_agent_of_another_model_opened_its_session(&mut stage).await;
    stage.end().await;
}

macro_rules! chats_that_give_up {
    ($($name:ident: $play:ident;)*) => {$(
        #[tokio::test(flavor = "multi_thread")]
        async fn $name() {
            let mut stage = Stage::new("attnx", None);
            given_up::$play(&mut stage).await;
            stage.end().await;
        }
    )*};
}

chats_that_give_up! {
    a_chat_continued_after_a_failed_run_sends_the_message_that_waited: on_a_journal_it_cannot_read_until_told_to_continue;
    a_chat_whose_step_always_fails_ends_its_run_as_failed: on_a_journal_it_cannot_read;
    a_chat_whose_log_refuses_a_batch_ends_its_run_as_failed: on_a_batch_that_the_log_refuses;
    a_chat_whose_log_cannot_be_written_waits_for_the_next_message: on_a_log_that_cannot_be_written;
    a_chat_whose_agent_cannot_be_ended_ends_its_run_on_the_next_message: on_an_agent_it_cannot_see_the_end_of;
    a_run_goes_on_after_more_daemons_than_the_restart_limit: on_daemons_that_stop_while_its_agent_works;
    an_agent_that_was_to_follow_another_starts_after_the_daemon_died: on_a_daemon_that_dies_before_it_ends_its_agent;
    an_agent_owed_a_stop_gets_it_right_after_the_first_step: on_a_daemon_that_owes_its_agent_a_stop;
    an_agent_owed_a_stop_gets_none_for_a_message_before_the_first_step: on_a_message_before_the_first_step;
    an_agent_owed_a_stop_gets_none_for_a_reload_before_the_first_step: on_a_reload_before_the_first_step;
    an_agent_owed_a_stop_gets_none_for_a_close_before_the_first_step: on_a_close_before_the_first_step;
    an_agent_owed_a_stop_gets_none_for_a_message_that_waited_before_the_first_step: on_a_message_that_waited_for_the_agent_after_the_one_owed_a_stop;
    a_chat_whose_agent_cannot_be_stopped_takes_the_next_message: on_a_host_that_refuses_to_stop_its_agent;
    a_chat_whose_ended_agent_cannot_be_stopped_goes_on_with_the_next: on_a_host_that_refuses_to_stop_an_agent_that_ended;
    a_chat_whose_agent_cannot_be_stopped_sends_what_waited_after_the_run: on_a_host_that_refuses_a_stop_before_the_run_ends;
    a_chat_whose_agent_cannot_be_stopped_sends_what_waited_as_the_run_ends: on_a_host_that_refuses_a_stop_as_the_run_ends;
    a_chat_whose_agent_cannot_be_stopped_keeps_what_waited_when_the_run_fails: on_a_host_that_refuses_a_stop_before_the_run_fails;
    a_chat_whose_agent_cannot_be_stopped_sends_what_waited_after_the_agent_exits: on_a_host_that_refuses_a_stop_before_the_agent_exits;
    a_chat_whose_agent_cannot_be_stopped_stays_at_work_while_its_run_goes_on: on_a_host_that_refuses_a_stop_beside_the_run;
    a_chat_whose_silent_agent_cannot_be_stopped_ends_its_run_with_nothing_waiting: on_a_host_that_refuses_a_stop_of_a_silent_agent;
    a_chat_whose_agent_cannot_be_stopped_still_stops_its_run: on_a_host_that_refuses_a_stop_before_the_person_stops;
    a_chat_whose_agent_never_can_be_stopped_gives_back_what_waited_once: on_a_host_that_refuses_a_stop_before_and_after_the_run;
    a_chat_whose_agent_never_can_be_stopped_gives_back_what_waited_once_after_a_restart: on_a_host_that_refuses_a_stop_before_and_after_the_run_and_a_restart;
    a_chat_whose_daemon_died_beside_a_waiting_message_sends_it_after_the_run: on_a_daemon_that_dies_as_a_message_waits_beside_a_run;
    a_chat_whose_agent_ended_unread_gives_back_its_prompt_and_what_waited: on_an_agent_that_ends_before_it_reads;
    a_chat_whose_agent_ended_unread_gives_back_its_prompt_and_what_waited_after_a_restart: on_an_agent_that_ends_before_it_reads_and_a_restart;
    a_chat_whose_agent_did_not_start_gives_back_each_message_that_waited: on_a_start_that_three_messages_wait_for;
    a_chat_whose_agent_did_not_start_gives_back_each_message_that_waited_after_a_restart: on_a_start_that_three_messages_wait_for_and_a_restart;
    a_chat_whose_agent_never_can_be_stopped_keeps_what_waited_when_the_run_fails: on_a_host_that_refuses_a_stop_before_and_after_the_run_fails;
    a_chat_whose_agent_cannot_be_stopped_as_it_compacts_sends_what_waited_after_it: on_a_host_that_refuses_a_stop_beside_a_compaction;
    a_chat_whose_agent_cannot_be_stopped_after_it_compacted_sends_what_waited_after_it: on_a_host_that_refuses_a_stop_after_a_compaction;
    a_chat_whose_run_fails_goes_on_before_the_message_that_was_to_interrupt_it: on_a_run_that_fails_before_a_message_interrupts_it;
    a_chat_that_is_compacted_after_its_run_fails_then_sends_what_waited: on_a_run_that_fails_and_a_compaction;
    a_chat_that_is_compacted_after_its_run_fails_then_sends_what_was_to_interrupt_it: on_a_run_that_fails_before_an_interrupt_and_a_compaction;
    a_chat_that_leaves_its_harness_after_its_run_fails_keeps_what_waits_after_a_restart: on_a_run_that_fails_and_a_switch_and_a_restart;
    a_chat_whose_agent_ended_unread_leaves_a_ring_to_the_inbox: on_an_agent_that_ends_before_it_reads_with_a_ring;
    a_chat_whose_agent_did_not_start_twice_gives_back_both_messages: on_two_starts_that_a_message_waits_for_each;
    a_chat_whose_agent_still_cannot_be_stopped_fails_the_next_message: on_a_host_that_goes_on_refusing_to_stop_its_agent;
    a_chat_whose_first_step_took_each_daemon_with_it_shows_its_run_as_failed: on_daemons_that_die_in_the_first_step_after_a_launch;
    a_chat_whose_step_took_each_daemon_with_it_shows_its_run_as_failed: on_daemons_that_die_in_a_step;
    a_chat_whose_daemon_died_before_it_told_of_the_end_shows_that_it_rests: on_a_daemon_that_dies_before_it_tells_of_the_end;
    a_chat_whose_left_step_fails_after_its_agent_ended_leaves_no_folder: on_a_step_that_a_daemon_left_of_an_agent_that_ended;
    a_chat_whose_step_fails_after_its_agent_ended_shows_its_run_as_failed: on_a_journal_whose_agent_has_ended;
    a_chat_whose_start_took_each_daemon_with_it_fails_the_message: on_daemons_that_die_as_they_start_its_agent;
    a_chat_whose_model_fails_keeps_the_message_that_waited: on_a_model_that_fails;
    a_chat_whose_daemon_died_before_it_told_of_the_failure_is_shown_as_failed: on_a_daemon_that_dies_before_it_tells_that_the_model_failed;
    a_chat_at_rest_that_was_never_shown_as_failed_is_after_a_restart: on_a_daemon_that_never_told_of_the_failure;
    a_chat_at_rest_that_went_on_is_not_shown_as_failed_after_a_restart: on_a_daemon_that_never_told_that_the_chat_went_on;
    a_chat_that_failed_stays_shown_as_failed_after_a_launch_that_starts_nothing: on_a_launch_that_no_connection_serves;
    a_chat_whose_log_cannot_be_written_goes_on_when_the_person_retries: on_a_log_that_cannot_be_written_until_the_person_retries;
    a_chat_whose_host_record_cannot_be_read_on_stop_fails_and_returns_words: on_a_host_record_it_cannot_read_on_stop;
    a_chat_whose_host_record_cannot_be_read_on_start_after_restart_fails_and_returns_words: on_a_host_record_it_cannot_read_on_start_after_restart;
}

macro_rules! failed_starts {
    ($($harness:ident)*) => {mod failed_starts_of {$(
        #[tokio::test(flavor = "multi_thread")]
        async fn $harness() {
            let (harness, play) = (stringify!($harness), super::failed_start::play);
            super::agrees(harness, &format!("failed_starts/{harness}"), play).await;
        }
    )*}};
}

failed_starts! { claude pi attnx }

#[tokio::test(flavor = "multi_thread")]
async fn stopping_state_survives_restart_and_shows_interrupted_on_stop_claude() {
    let mut stage = Stage::new("claude", None);
    play::stopping::claude_survives_restart_and_shows_interrupted(&mut stage).await;
    stage.end().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn stopping_state_hides_interrupted_when_run_ends_failed_claude() {
    let mut stage = Stage::new("claude", None);
    play::stopping::claude_hides_interrupted_when_failed(&mut stage).await;
    stage.end().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn stopping_state_survives_restart_and_shows_interrupted_on_stop_acp() {
    let mut stage = Stage::new("opencode", None);
    play::stopping::acp_survives_restart_and_shows_interrupted(&mut stage).await;
    stage.end().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn stopping_state_hides_interrupted_when_run_ends_failed_acp() {
    let mut stage = Stage::new("opencode", None);
    play::stopping::acp_hides_interrupted_when_failed(&mut stage).await;
    stage.end().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn stopping_state_survives_restart_and_shows_interrupted_on_stop_attnx() {
    let mut stage = Stage::new("attnx", None);
    play::stopping::attnx_survives_restart_and_shows_interrupted(&mut stage).await;
    stage.end().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn stopping_state_hides_interrupted_when_run_ends_failed_attnx() {
    let mut stage = Stage::new("attnx", None);
    play::stopping::attnx_hides_interrupted_when_failed(&mut stage).await;
    stage.end().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn stopping_state_two_stops_keeps_first_timestamp() {
    let mut stage = Stage::new("claude", None);
    play::stopping::two_stops_keep_first_timestamp(&mut stage).await;
    stage.end().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn stopping_state_stop_after_end_starts_no_stopping_on_next_run() {
    let mut stage = Stage::new("claude", None);
    play::stopping::stop_after_end_starts_no_stopping_on_next_run(&mut stage).await;
    stage.end().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn stopping_state_stop_withdrawing_idle_compact_starts_no_stopping() {
    let mut stage = Stage::new("claude", None);
    play::stopping::stop_withdrawing_idle_compact_starts_no_stopping(&mut stage).await;
    stage.end().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn stopping_state_peer_interrupt_uses_own_timestamp() {
    let mut stage = Stage::new("claude", None);
    play::stopping::peer_interrupt_uses_own_timestamp(&mut stage).await;
    stage.end().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn stopping_state_stopped_compact_keeps_stopping_when_agent_writes_before_exit() {
    let mut stage = Stage::new("claude", None);
    play::stopping::stopped_compact_keeps_stopping_when_agent_writes_before_exit(&mut stage).await;
    stage.end().await;
}

macro_rules! silent_agents {
    ($($harness:ident)*) => {mod a_silent_agent_is_given_up_in_a_chat_of {$(
        #[tokio::test(flavor = "multi_thread")]
        async fn $harness() {
            let mut stage = super::Stage::new(stringify!($harness), None);
            super::silent::play(&mut stage).await;
            stage.end().await;
        }
    )*}};
}

silent_agents! { claude pi attnx }

#[tokio::test(flavor = "multi_thread")]
async fn a_claude_that_does_not_change_its_model_is_given_up() {
    let mut stage = Stage::new("claude", None);
    silent::as_its_model_changes(&mut stage).await;
    stage.end().await;
}

/// Sessions in which chance picks what the person, the program and the clock do. They reach what no recording does.
macro_rules! random_sessions {
    ($($name:ident: $harness:literal $recording:literal $seed:literal;)*) => {$(
        #[tokio::test(flavor = "multi_thread")]
        async fn $name() {
            let values = format!("random/{}", stringify!($name));
            agrees($harness, &values, async |stage| {
                if $harness == "attnx" {
                    return attnx::play(stage, $seed, true).await;
                }
                let recording = match $harness {
                    "claude" => recorded::claude($recording),
                    _ => recorded::acp($recording),
                };
                recorded::play(stage, &recording, Some(Storm::new($seed))).await;
            })
            .await;
        }
    )*};
}

random_sessions! {
    opencode_3039: "opencode" "switch" 3040;
    claude_3069: "claude" "edit" 3070;
    claude_3091: "claude" "idle-compaction" 3092;
    claude_3099: "claude" "subagent" 3100;
    pi_3117: "pi" "work" 3118;
    claude_3138: "claude" "interrupt-during-tool" 3139;
    attnx_336: "attnx" "" 337;
    attnx_322: "attnx" "" 323;
    attnx_339: "attnx" "" 340;
    attnx_301: "attnx" "" 302;
    attnx_305: "attnx" "" 306;
    attnx_319: "attnx" "" 320;
}

#[tokio::test(flavor = "multi_thread")]
async fn in_doubt_claude_failed_run_ends_agent_and_returns_steer() {
    let mut stage = Stage::new("claude", None);
    play::in_doubt_steers::claude_failed_run_ends_agent_and_returns_steer(&mut stage).await;
    stage.end().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn in_doubt_claude_failed_run_with_background_keeps_agent_and_steer_waiting() {
    let mut stage = Stage::new("claude", None);
    play::in_doubt_steers::claude_failed_run_with_background_keeps_agent_and_steer_waiting(
        &mut stage,
    )
    .await;
    stage.end().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn in_doubt_claude_continue_and_new_words_while_dying_agent_ends() {
    let mut stage = Stage::new("claude", None);
    play::in_doubt_steers::claude_continue_and_new_words_while_dying_agent_ends(&mut stage).await;
    stage.end().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn in_doubt_claude_silent_after_failed_stop_keeps_standing_failure() {
    let mut stage = Stage::new("claude", None);
    play::in_doubt_steers::claude_silent_after_failed_stop_keeps_standing_failure(&mut stage).await;
    stage.end().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn in_doubt_acp_failed_run_ends_agent_and_returns_steer() {
    let mut stage = Stage::new("codex", None);
    play::in_doubt_steers::acp_failed_run_ends_agent_and_returns_steer(&mut stage).await;
    stage.end().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn in_doubt_acp_silent_after_failed_stop_keeps_standing_failure() {
    let mut stage = Stage::new("codex", None);
    play::in_doubt_steers::acp_silent_after_failed_stop_keeps_standing_failure(&mut stage).await;
    stage.end().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn in_doubt_attnx_failed_run_ends_agent_stops_on_next_open_before_new_words() {
    let mut stage = Stage::new("attnx", None);
    play::in_doubt_steers::attnx_failed_run_ends_agent_stops_on_next_open_before_new_words(
        &mut stage,
    )
    .await;
    stage.end().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn in_doubt_attnx_non_model_error_failure_with_steer_ends_agent() {
    let mut stage = Stage::new("attnx", None);
    play::in_doubt_steers::attnx_non_model_error_failure_with_steer_ends_agent(&mut stage).await;
    stage.end().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn in_doubt_attnx_failed_run_with_background_keeps_agent_and_steer_waiting() {
    let mut stage = Stage::new("attnx", None);
    play::in_doubt_steers::attnx_failed_run_with_background_keeps_agent_and_steer_waiting(
        &mut stage,
    )
    .await;
    stage.end().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn in_doubt_attnx_failed_run_with_background_returns_steer_when_unanswered() {
    let mut stage = Stage::new("attnx", None);
    play::in_doubt_steers::attnx_failed_run_with_background_returns_steer_when_unanswered(
        &mut stage, false,
    )
    .await;
    stage.end().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn in_doubt_attnx_failed_run_with_background_returns_steer_when_unanswered_after_restart() {
    let mut stage = Stage::new("attnx", None);
    play::in_doubt_steers::attnx_failed_run_with_background_returns_steer_when_unanswered(
        &mut stage, true,
    )
    .await;
    stage.end().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn in_doubt_attnx_failed_run_with_background_returns_steer_when_agent_exits() {
    let mut stage = Stage::new("attnx", None);
    play::in_doubt_steers::attnx_failed_run_with_background_returns_steer_when_agent_exits(
        &mut stage, false,
    )
    .await;
    stage.end().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn in_doubt_attnx_failed_run_with_background_returns_steer_when_agent_exits_after_restart() {
    let mut stage = Stage::new("attnx", None);
    play::in_doubt_steers::attnx_failed_run_with_background_returns_steer_when_agent_exits(
        &mut stage, true,
    )
    .await;
    stage.end().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn in_doubt_claude_failed_run_with_background_returns_steer_when_cancelled() {
    let mut stage = Stage::new("claude", None);
    play::in_doubt_steers::claude_failed_run_with_background_returns_steer_when_cancelled(
        &mut stage, false,
    )
    .await;
    stage.end().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn in_doubt_claude_failed_run_with_background_returns_steer_when_cancelled_after_restart() {
    let mut stage = Stage::new("claude", None);
    play::in_doubt_steers::claude_failed_run_with_background_returns_steer_when_cancelled(
        &mut stage, true,
    )
    .await;
    stage.end().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn in_doubt_claude_failed_run_with_background_returns_steer_when_agent_exits() {
    let mut stage = Stage::new("claude", None);
    play::in_doubt_steers::claude_failed_run_with_background_returns_steer_when_agent_exits(
        &mut stage, false,
    )
    .await;
    stage.end().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn in_doubt_claude_failed_run_with_background_returns_steer_when_agent_exits_after_restart() {
    let mut stage = Stage::new("claude", None);
    play::in_doubt_steers::claude_failed_run_with_background_returns_steer_when_agent_exits(
        &mut stage, true,
    )
    .await;
    stage.end().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn in_doubt_claude_failed_run_background_ends_first_keeps_steer_held_until_taken() {
    let mut stage = Stage::new("claude", None);
    play::in_doubt_steers::claude_failed_run_background_ends_first_keeps_steer_held_until_taken(
        &mut stage, false,
    )
    .await;
    stage.end().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn in_doubt_claude_failed_run_background_ends_first_keeps_steer_held_across_restart() {
    let mut stage = Stage::new("claude", None);
    play::in_doubt_steers::claude_failed_run_background_ends_first_keeps_steer_held_until_taken(
        &mut stage, true,
    )
    .await;
    stage.end().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn in_doubt_attnx_failed_run_background_ends_first_keeps_steer_held_until_taken() {
    let mut stage = Stage::new("attnx", None);
    play::in_doubt_steers::attnx_failed_run_background_ends_first_keeps_steer_held_until_taken(
        &mut stage, false,
    )
    .await;
    stage.end().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn in_doubt_attnx_failed_run_background_ends_first_keeps_steer_held_across_restart() {
    let mut stage = Stage::new("attnx", None);
    play::in_doubt_steers::attnx_failed_run_background_ends_first_keeps_steer_held_until_taken(
        &mut stage, true,
    )
    .await;
    stage.end().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn in_doubt_claude_failed_run_with_background_keeps_bot_steer_stored_when_cancelled() {
    let mut stage = Stage::new("claude", None);
    play::in_doubt_steers::claude_failed_run_with_background_keeps_bot_steer_stored_when_cancelled(
        &mut stage,
    )
    .await;
    stage.end().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn in_doubt_attnx_failed_run_with_background_keeps_bot_steer_stored_when_agent_exits() {
    let mut stage = Stage::new("attnx", None);
    play::in_doubt_steers::attnx_failed_run_with_background_keeps_bot_steer_stored_when_agent_exits(
        &mut stage,
    )
    .await;
    stage.end().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn in_doubt_attnx_new_message_while_steer_in_doubt_returns_steer_when_unanswered() {
    let mut stage = Stage::new("attnx", None);
    play::in_doubt_steers::attnx_new_message_while_steer_in_doubt_returns_steer_when_unanswered(
        &mut stage,
    )
    .await;
    stage.end().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn in_doubt_attnx_new_message_while_steer_in_doubt_returns_steer_when_agent_exits() {
    let mut stage = Stage::new("attnx", None);
    play::in_doubt_steers::attnx_new_message_while_steer_in_doubt_returns_steer_when_agent_exits(
        &mut stage,
    )
    .await;
    stage.end().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn in_doubt_claude_new_message_while_steer_in_doubt_returns_steer_when_cancelled() {
    let mut stage = Stage::new("claude", None);
    play::in_doubt_steers::claude_new_message_while_steer_in_doubt_returns_steer_when_cancelled(
        &mut stage,
    )
    .await;
    stage.end().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn in_doubt_claude_new_message_while_steer_in_doubt_returns_steer_when_agent_exits() {
    let mut stage = Stage::new("claude", None);
    play::in_doubt_steers::claude_new_message_while_steer_in_doubt_returns_steer_when_agent_exits(
        &mut stage,
    )
    .await;
    stage.end().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn in_doubt_attnx_dead_process_that_took_steer_starts_no_run_and_sends_followup() {
    let mut stage = Stage::new("attnx", None);
    play::in_doubt_steers::attnx_dead_process_that_took_steer_starts_no_run_and_sends_followup(
        &mut stage,
    )
    .await;
    stage.end().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn in_doubt_attnx_silent_after_failed_stop_stops_on_next_open() {
    let mut stage = Stage::new("attnx", None);
    play::in_doubt_steers::attnx_silent_after_failed_stop_stops_on_next_open(&mut stage).await;
    stage.end().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn in_doubt_attnx_stop_followed_by_exit_stops_on_next_open_without_replaying_steer() {
    let mut stage = Stage::new("attnx", None);
    play::in_doubt_steers::attnx_stop_followed_by_exit_stops_on_next_open_without_replaying_steer(
        &mut stage,
    )
    .await;
    stage.end().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn in_doubt_attnx_non_person_steer_stays_stored_and_resends_after_stop_on_open() {
    let mut stage = Stage::new("attnx", None);
    play::in_doubt_steers::attnx_non_person_steer_stays_stored_and_resends_after_stop_on_open(
        &mut stage,
    )
    .await;
    stage.end().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn in_doubt_claude_dying_agent_second_failure_spares_standing_failure_and_new_words() {
    let mut stage = Stage::new("claude", None);
    play::in_doubt_steers::claude_dying_agent_second_failure_spares_standing_failure_and_new_words(
        &mut stage,
    )
    .await;
    stage.end().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn in_doubt_claude_dying_agent_two_step_running_and_failure_spares_standing_failure() {
    let mut stage = Stage::new("claude", None);
    play::in_doubt_steers::claude_dying_agent_two_step_running_and_failure_spares_standing_failure(
        &mut stage,
    )
    .await;
    stage.end().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn in_doubt_claude_dying_agent_two_step_running_then_exit_spares_standing_failure() {
    let mut stage = Stage::new("claude", None);
    play::in_doubt_steers::claude_dying_agent_two_step_running_then_exit_spares_standing_failure(
        &mut stage,
    )
    .await;
    stage.end().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn in_doubt_claude_dying_agent_lifecycle_leaves_bot_steer_stored() {
    let mut stage = Stage::new("claude", None);
    play::in_doubt_steers::claude_dying_agent_lifecycle_leaves_bot_steer_stored(&mut stage).await;
    stage.end().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn in_doubt_acp_dying_agent_late_steering_injected_spares_standing_failure_and_bot_steer() {
    let mut stage = Stage::new("codex", None);
    play::in_doubt_steers::acp_dying_agent_late_steering_injected_spares_standing_failure_and_bot_steer(&mut stage).await;
    stage.end().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn in_doubt_attnx_dying_agent_second_failure_spares_standing_failure_and_new_words() {
    let mut stage = Stage::new("attnx", None);
    play::in_doubt_steers::attnx_dying_agent_second_failure_spares_standing_failure_and_new_words(
        &mut stage,
    )
    .await;
    stage.end().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn in_doubt_attnx_dying_agent_two_step_working_and_failure_spares_standing_failure() {
    let mut stage = Stage::new("attnx", None);
    play::in_doubt_steers::attnx_dying_agent_two_step_working_and_failure_spares_standing_failure(
        &mut stage,
    )
    .await;
    stage.end().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn in_doubt_attnx_dying_agent_taking_bot_steer_with_position_does_not_wedge_chat() {
    let mut stage = Stage::new("attnx", None);
    play::in_doubt_steers::attnx_dying_agent_taking_bot_steer_with_position_does_not_wedge_chat(
        &mut stage,
    )
    .await;
    stage.end().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn in_doubt_attnx_stop_between_crash_spawn_and_opened_stops_and_never_replays_steer() {
    let mut stage = Stage::new("attnx", None);
    play::in_doubt_steers::attnx_stop_between_crash_spawn_and_opened_stops_and_never_replays_steer(
        &mut stage,
    )
    .await;
    stage.end().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn in_doubt_attnx_non_person_steer_give_up_stops_on_open_before_new_submit() {
    let mut stage = Stage::new("attnx", None);
    play::in_doubt_steers::attnx_non_person_steer_give_up_stops_on_open_before_new_submit(
        &mut stage,
    )
    .await;
    stage.end().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn failed_go_back_returns_waiting_messages_behind_it() {
    let mut stage = Stage::new("codex", None);
    play::in_doubt_steers::failed_go_back_returns_waiting_messages_behind_it(&mut stage).await;
    stage.end().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn stop_soon_failure_returns_words_behind_go_back() {
    let mut stage = Stage::new("codex", None);
    play::in_doubt_steers::stop_soon_failure_returns_words_behind_go_back(&mut stage).await;
    stage.end().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn keep_and_serve_racing_failed_go_back_starts_no_empty_agent() {
    let mut stage = Stage::new("codex", None);
    play::in_doubt_steers::keep_and_serve_racing_failed_go_back_starts_no_empty_agent(&mut stage)
        .await;
    stage.end().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn come_to_rest_racing_failed_go_back_starts_no_empty_agent() {
    let mut stage = Stage::new("codex", None);
    play::in_doubt_steers::come_to_rest_racing_failed_go_back_starts_no_empty_agent(&mut stage)
        .await;
    stage.end().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn undoes_recovery_after_given_up_go_back_starts_no_empty_agent() {
    let mut stage = Stage::new("codex", None);
    play::in_doubt_steers::undoes_recovery_after_given_up_go_back_starts_no_empty_agent(&mut stage)
        .await;
    stage.end().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn late_press_claude_model_refusal_replaces_line_sets_pick_failure_and_clears() {
    let mut stage = Stage::new("claude", None);
    play::late_press::claude_late_model_refusal_replaces_line_sets_pick_failure_and_clears(
        &mut stage,
    )
    .await;
    stage.end().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn late_press_claude_model_pick_during_a_run_leaves_the_chat_idle_after_it() {
    let mut stage = Stage::new("claude", None);
    play::late_press::claude_model_pick_during_a_run_leaves_the_chat_idle_after_it(&mut stage)
        .await;
    stage.end().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn late_press_claude_two_step_mode_refusal_and_mid_turn_mode_bar() {
    let mut stage = Stage::new("claude", None);
    play::late_press::claude_two_step_mode_refusal_restores_once_and_mid_turn_mode_bar_survives_end(
        &mut stage,
    )
    .await;
    stage.end().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn late_press_claude_overlapping_model_mode_and_run_failure_independence() {
    let mut stage = Stage::new("claude", None);
    play::late_press::claude_overlapping_model_and_mode_and_run_failure_independence(&mut stage)
        .await;
    stage.end().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn late_press_acp_mode_ok_stale_refusal_and_two_step_model_effort() {
    let mut stage = Stage::new("opencode", None);
    play::late_press::acp_mode_ok_stale_refusal_unoffered_startup_and_submodel_after_hold(
        &mut stage,
    )
    .await;
    stage.end().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn late_press_codex_shared_agent_mode_refusal_reverts_to_current_not_stale_applied() {
    let mut stage = Stage::new("codex", None);
    play::late_press::codex_shared_agent_mode_refusal_reverts_to_current_not_stale_applied(
        &mut stage,
    )
    .await;
    stage.end().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn late_press_acp_idle_mode_pick_rpc_err_reverts() {
    let mut stage = Stage::new("codex", None);
    play::late_press::acp_idle_mode_pick_rpc_err_reverts(&mut stage).await;
    stage.end().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn late_press_codex_shared_agent_mode_refusal_during_held_reconcile() {
    let mut stage = Stage::new("codex", None);
    play::late_press::codex_shared_agent_mode_refusal_during_held_reconcile(&mut stage).await;
    stage.end().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn late_press_claude_mode_pick_older_confirm_newer_refusal_and_restart() {
    let mut stage = Stage::new("claude", None);
    play::late_press::claude_mode_pick_older_confirm_newer_refusal_and_restart(&mut stage).await;
    stage.end().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn late_press_attnx_mode_pick_survives_spawn_and_restart() {
    let mut stage = Stage::new("attnx", None);
    play::late_press::attnx_mode_pick_survives_spawn_and_restart(&mut stage).await;
    stage.end().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn late_press_claude_two_step_restore_first_step_refusal_stops_retrying() {
    let mut stage = Stage::new("claude", None);
    play::late_press::claude_two_step_restore_first_step_refusal_stops_retrying(&mut stage).await;
    stage.end().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn late_press_claude_mode_pick_conflict_retries_on_confirm_and_before_change() {
    let mut stage = Stage::new("claude", None);
    play::late_press::claude_mode_pick_conflict_retries_on_confirm_and_before_change(&mut stage)
        .await;
    stage.end().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn late_press_acp_older_confirm_then_unoffered_newer_mode_in_same_step() {
    let mut stage = Stage::new("opencode", None);
    play::late_press::acp_older_confirm_then_unoffered_newer_mode_in_same_step(&mut stage).await;
    stage.end().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn late_press_claude_closed_pick_restore_step1_confirm_races_new_pick() {
    let mut stage = Stage::new("claude", None);
    play::late_press::claude_closed_pick_restore_step1_confirm_races_new_pick(&mut stage).await;
    stage.end().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn late_press_acp_opencode_wider_mode_refusal_fails_start_and_recovers_on_yolo() {
    let mut stage = Stage::new("opencode", None);
    play::late_press::acp_opencode_wider_mode_refusal_fails_start_and_recovers_on_yolo(&mut stage)
        .await;
    stage.end().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn late_press_acp_codex_wider_mode_refusal_fails_start_and_recovers_on_auto() {
    let mut stage = Stage::new("codex", None);
    play::late_press::acp_codex_wider_mode_refusal_fails_start_and_recovers_on_auto(&mut stage)
        .await;
    stage.end().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn late_press_acp_opencode_unoffered_mode_at_start_fails_start() {
    let mut stage = Stage::new("opencode", None);
    play::late_press::acp_opencode_unoffered_mode_at_start_fails_start(&mut stage).await;
    stage.end().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn late_press_acp_mode_picked_twice_during_start_still_fails_wider_start() {
    let mut stage = Stage::new("opencode", None);
    play::late_press::acp_mode_picked_twice_during_start_still_fails_wider_start(&mut stage).await;
    stage.end().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn late_press_acp_beside_note_cannot_run_in_wider_mode() {
    let mut stage = Stage::new("opencode", None);
    play::late_press::acp_beside_note_cannot_run_in_wider_mode(&mut stage).await;
    stage.end().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn late_press_acp_agy_unknown_default_mode_starts_immediately() {
    let mut stage = Stage::new("agy", None);
    play::late_press::acp_agy_unknown_default_mode_starts_immediately(&mut stage).await;
    stage.end().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn late_press_acp_opencode_without_mode_option_starts_immediately() {
    let mut stage = Stage::new("opencode", None);
    play::late_press::acp_opencode_without_mode_option_starts_immediately(&mut stage).await;
    stage.end().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn late_press_acp_codex_narrower_mode_under_auto_starts_immediately() {
    let mut stage = Stage::new("codex", None);
    play::late_press::acp_codex_narrower_mode_under_auto_starts_immediately(&mut stage).await;
    stage.end().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn late_press_claude_closed_pick_wider_refusal_keeps_open_turn_and_steer() {
    let mut stage = Stage::new("claude", None);
    play::late_press::claude_closed_pick_wider_refusal_keeps_open_turn_and_steer(&mut stage).await;
    stage.end().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn late_press_acp_idle_narrower_pick_fails_wider_start_and_stays_narrower() {
    let mut stage = Stage::new("opencode", None);
    play::late_press::acp_idle_narrower_pick_fails_wider_start_and_stays_narrower(&mut stage).await;
    stage.end().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn late_press_acp_codex_idle_narrower_pick_fails_wider_start_and_stays_narrower() {
    let mut stage = Stage::new("codex", None);
    play::late_press::acp_codex_idle_narrower_pick_fails_wider_start_and_stays_narrower(&mut stage)
        .await;
    stage.end().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn late_press_acp_mid_start_narrower_pick_fails_wider_start_and_stays_narrower() {
    let mut stage = Stage::new("opencode", None);
    play::late_press::acp_mid_start_narrower_pick_fails_wider_start_and_stays_narrower(&mut stage)
        .await;
    stage.end().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn late_press_acp_codex_open_pick_to_yolo_fails_when_agent_starts_in_auto() {
    let mut stage = Stage::new("codex", None);
    play::late_press::acp_codex_open_pick_to_yolo_fails_when_agent_starts_in_auto(&mut stage).await;
    stage.end().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn standalone_say_after_failed_run_keeps_failure_and_allows_continue() {
    let mut stage = Stage::new("codex", None);
    play::given_up::standalone_say_after_failed_run_keeps_failure_and_allows_continue(&mut stage)
        .await;
    stage.end().await;
}

/// With ATTN_HARNESS_TABLE_WRITE set, it writes the table instead of comparing.
#[tokio::test]
async fn the_guide_shows_what_each_harness_can_do() {
    let page = manifest_dir().join("../../docs/guide/reference/harnesses.md");
    let guide = std::fs::read_to_string(&page).unwrap();
    let (before, rest) = guide.split_once(harness_table::BEGIN).unwrap();
    let (shown, after) = rest.split_once(harness_table::END).unwrap();
    let table = harness_table::table().await;
    if std::env::var_os("ATTN_HARNESS_TABLE_WRITE").is_some() {
        std::fs::write(
            &page,
            [
                before,
                harness_table::BEGIN,
                &table,
                harness_table::END,
                after,
            ]
            .concat(),
        )
        .unwrap();
        return;
    }
    assert_eq!(
        shown, table,
        "the guide's table is not the harnesses' own; `make harness-table` writes it"
    );
}
