use std::sync::{Arc, LazyLock};
use std::time::Duration;

use attn_harness::Error;
use attn_rt::golang::parse_duration;
use attn_rt::{CancelCtx, pausepoint};
use attn_terminals::without_control_characters;

use crate::lane::{Attempt, Delivery, InputError, QUIET_WINDOW, Stage, TARGET_CHANGED};
use crate::pausepoints;
use crate::registry::Monitor;

const PASTE_START: &str = "\x1b[200~";
const PASTE_END: &str = "\x1b[201~";

pub const ENV_SUBMIT_DELAY: &str = "ATTN_SUBMIT_DELAY";
pub const ENV_INPUT_PLACEMENT_WINDOW: &str = "ATTN_INPUT_PLACEMENT_WINDOW";

static SUBMIT_DELAY: LazyLock<Duration> =
    LazyLock::new(|| duration_from_env(ENV_SUBMIT_DELAY, Duration::from_millis(150)));
static INPUT_PLACEMENT_WINDOW: LazyLock<Duration> =
    LazyLock::new(|| duration_from_env(ENV_INPUT_PLACEMENT_WINDOW, Duration::from_secs(5)));

fn duration_from_env(name: &str, shipped: Duration) -> Duration {
    let set = std::env::var(name).ok();
    set.and_then(|set| parse_duration(&set)).unwrap_or(shipped)
}

impl Monitor {
    pub async fn write_input(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        terminal: &str,
        data: &[u8],
        source: &str,
    ) -> Result<(), Error> {
        {
            let mut locked = self.await_submit(true).await;
            if locked.input.phase.is_empty() {
                locked.input.phase = locked.state.state.clone();
            }
            let typed = locked.note_user_input(terminal, source, data);
            if typed && data.iter().any(|byte| matches!(byte, b'\r' | b'\n')) {
                locked.run_steered();
                locked.input.user_submit = true;
                let now = locked.wall();
                locked.run_heard_user(now);
            }
        }
        self.registry.host.input(ctx, terminal, data).await
    }

    #[expect(
        clippy::disallowed_methods,
        reason = "it gives the program in a real terminal time to take the paste"
    )]
    pub(crate) async fn place_pty(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        delivery: &Delivery,
        lane: u64,
    ) -> Attempt {
        let host = &self.registry.host;
        let terminal = self.primary_terminal().await;
        {
            let mut locked = self.await_submit(false).await;
            if locked.awaiting_harness {
                return Attempt::deferred(InputError::HarnessStarting);
            }
            if locked.lane(lane).stopped {
                return Attempt::deferred(InputError::LaneClosed);
            }
            if !locked.delivery_target_matches(delivery) {
                return Attempt::failed(InputError::other(TARGET_CHANGED));
            }
            if !delivery.allow_user_composer {
                let remaining = locked.quiet_remaining(host.last_key(&terminal), QUIET_WINDOW);
                if !remaining.is_zero() {
                    return Attempt::deferred(InputError::UserTyping(Some(remaining)));
                }
            }
            locked.lane(lane).clear_unstarted_user_submit();
        }
        let text = without_control_characters(&delivery.text);
        let input = format!("{PASTE_START}{text}{PASTE_END}");
        pausepoint::at(pausepoints::SESSION_INPUT_PLACING).await;
        let window = *INPUT_PLACEMENT_WINDOW;
        let placed = host
            .place_input(ctx, &terminal, input.as_bytes(), window)
            .await;
        let steered = {
            let mut locked = self.lock();
            locked.set_submitting(lane);
            locked.lane(lane).run.is_some()
        };
        if let Err(err) = placed {
            let closed = host.input(ctx, &terminal, PASTE_END.as_bytes()).await;
            let text = match closed {
                Ok(()) => err.to_string(),
                Err(also) => format!("{err}\n{also}"),
            };
            return Attempt::failed(InputError::Other(text));
        }
        pausepoint::at(pausepoints::SESSION_INPUT_PASTE_GAP).await;
        tokio::time::sleep(*SUBMIT_DELAY).await;
        if let Err(err) = host.input(ctx, &terminal, b"\r").await {
            return Attempt::failed(InputError::Other(err.to_string()));
        }
        Attempt {
            stage: Stage::Placed,
            at: Some(host.clock().wall()),
            steered,
            ..Attempt::default()
        }
    }
}
