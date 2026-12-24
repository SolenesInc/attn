use serde::{Deserialize, Serialize};

use super::opt::zero_list;
use super::opt::{Obj, Raw, is_false, is_zero, marshal, parse, present_raw, zero};
use super::{
    BackgroundState, ContextState, ControlState, Error, ErrorsState, FramesState, HooksState,
    InitializeResult, InterruptState, KindsState, LifecycleState, McpState, PermissionsState,
    STATE_SCHEMA, SessionsState, SettingsState, SpawnState, Task, TurnsState,
};

/// Everything the contract core remembers about one CLI process. A caller keeps only the newest.
#[derive(Debug, Clone, Default)]
pub struct State {
    pub(super) d: StateData,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(super) struct StateData {
    #[serde(deserialize_with = "zero")]
    pub schema: i64,
    #[serde(deserialize_with = "zero")]
    pub rev: u64,
    #[serde(deserialize_with = "zero", skip_serializing_if = "is_false")]
    pub begun: bool,
    #[serde(deserialize_with = "zero", skip_serializing_if = "is_zero")]
    pub seed: u64,
    #[serde(deserialize_with = "zero", skip_serializing_if = "is_zero")]
    pub minted: u64,

    #[serde(deserialize_with = "zero", skip_serializing_if = "is_false")]
    pub startup: bool,
    #[serde(deserialize_with = "zero", skip_serializing_if = "is_false")]
    pub string_prompt: bool,
    #[serde(deserialize_with = "zero", skip_serializing_if = "is_false")]
    pub waits_for_idle: bool,
    #[serde(deserialize_with = "zero_list", skip_serializing_if = "Vec::is_empty")]
    pub calls: Vec<PendingCall>,
    #[serde(deserialize_with = "zero_list", skip_serializing_if = "Vec::is_empty")]
    pub asks: Vec<PendingAsk>,
    #[serde(deserialize_with = "zero_list", skip_serializing_if = "Vec::is_empty")]
    pub held: Vec<Raw>,
    #[serde(deserialize_with = "zero", skip_serializing_if = "is_false")]
    pub input_ended: bool,
    #[serde(deserialize_with = "zero", skip_serializing_if = "is_false")]
    pub input_closed: bool,
    #[serde(deserialize_with = "zero", skip_serializing_if = "is_false")]
    pub ended: bool,

    #[serde(skip_serializing_if = "is_zero")]
    pub spawn: SpawnState,
    #[serde(skip_serializing_if = "is_zero")]
    pub settings: SettingsState,
    #[serde(skip_serializing_if = "is_zero")]
    pub sessions: SessionsState,
    #[serde(skip_serializing_if = "is_zero")]
    pub turns: TurnsState,
    #[serde(skip_serializing_if = "FramesState::is_zero")]
    pub frames: FramesState,
    #[serde(skip_serializing_if = "is_zero")]
    pub kinds: KindsState,
    #[serde(skip_serializing_if = "is_zero")]
    pub context: ContextState,
    #[serde(skip_serializing_if = "is_zero")]
    pub permissions: PermissionsState,
    #[serde(skip_serializing_if = "is_zero")]
    pub hooks: HooksState,
    #[serde(skip_serializing_if = "ControlState::is_zero")]
    pub control: ControlState,
    #[serde(skip_serializing_if = "InterruptState::is_zero")]
    pub interrupt: InterruptState,
    #[serde(skip_serializing_if = "is_zero")]
    pub mcp: McpState,
    #[serde(skip_serializing_if = "is_zero")]
    pub background: BackgroundState,
    #[serde(skip_serializing_if = "is_zero")]
    pub errors: ErrorsState,
    #[serde(skip_serializing_if = "LifecycleState::is_zero")]
    pub lifecycle: LifecycleState,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(super) struct PendingCall {
    #[serde(deserialize_with = "zero")]
    pub id: String,
    #[serde(rename = "ref", deserialize_with = "zero")]
    pub reference: String,
    #[serde(deserialize_with = "zero", skip_serializing_if = "is_false")]
    pub redeliver: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(super) struct PendingAsk {
    #[serde(deserialize_with = "zero")]
    pub id: String,
    #[serde(
        deserialize_with = "present_raw",
        skip_serializing_if = "Option::is_none"
    )]
    pub request: Option<Raw>,
}

impl State {
    pub fn encode(&self) -> String {
        marshal(&self.d)
    }

    /// Refuses an unknown schema or field, so that an older build never drives an agent with state it would drop.
    pub fn decode(bytes: &[u8]) -> Result<State, Error> {
        let text = String::from_utf8_lossy(bytes);
        let refused = |schema: i64, reason: String| Error::State { schema, reason };
        let head = Obj::read(&text)
            .and_then(|o| o.checked::<i64>("schema"))
            .ok_or_else(|| refused(0, "the state does not read as JSON with a schema".into()))?;
        if head != STATE_SCHEMA {
            return Err(refused(
                head,
                format!("this build reads schema {STATE_SCHEMA}"),
            ));
        }
        let d = parse(&text).map_err(|e| refused(head, e.to_string()))?;
        Ok(State { d })
    }

    /// Changes whenever the state does, so a driver stores it only then.
    pub fn rev(&self) -> u64 {
        self.d.rev
    }

    /// The CLI answered initialize and the caller's prompts go out.
    pub fn ready(&self) -> bool {
        self.d.control.answered
    }

    pub fn run_open(&self) -> bool {
        self.d.frames.open
    }

    /// The time of the next deadline, zero when there is none; the driver steps a Tick at or after it.
    pub fn due(&self) -> i64 {
        [
            self.d.frames.due,
            self.d.lifecycle.startup.due,
            self.d.interrupt.due,
        ]
        .into_iter()
        .filter(|due| *due != 0)
        .min()
        .unwrap_or(0)
    }

    pub fn tasks(&self) -> Vec<Task> {
        self.d.background.tasks.clone()
    }

    pub fn init(&self) -> Option<InitializeResult> {
        self.d.control.answered.then(|| InitializeResult {
            raw: self.d.control.answer.clone(),
        })
    }

    pub(super) fn touch(&mut self) {
        self.d.rev += 1;
    }
}
