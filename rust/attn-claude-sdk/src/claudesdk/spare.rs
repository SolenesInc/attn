use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;

use super::opt::{
    Null, Obj, Raw, Record, is_false, is_zero, parse, present, present_raw, to_raw, zero,
};
use super::*;

/// The SDK's ClaimOptions: the per-session half of Options that a claim binds a prewarmed spare to. cwd is absolute;
/// the driver resolves a relative one against its own folder, as the SDK does.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ClaimOptions {
    #[serde(deserialize_with = "zero")]
    pub cwd: String,
    #[serde(deserialize_with = "present")]
    pub env: Option<Record<String>>,
    #[serde(deserialize_with = "present")]
    pub additional_directories: Option<Vec<String>>,
    #[serde(deserialize_with = "present")]
    pub model: Option<String>,
    #[serde(deserialize_with = "present")]
    pub permission_mode: Option<String>,
    pub max_thinking_tokens: Null<i64>,
    #[serde(deserialize_with = "present_raw")]
    pub settings: Option<Raw>,
    #[serde(deserialize_with = "present")]
    pub append_system_prompt: Option<String>,
    #[serde(deserialize_with = "present")]
    pub title: Option<String>,
    #[serde(deserialize_with = "present")]
    pub agents: Option<Record<Raw>>,
}

/// SpareProcess.claim(): it binds the parked spare to the session ClaimOptions names. The prompt follows as Send and
/// EndInput events.
#[derive(Debug, Clone, Default)]
pub struct Claim {
    pub at: i64,
    pub options: ClaimOptions,
}

/// The reference of the Resolve that settles SpareProcess.claimed: its value is a Claimed, or an Error::Claim or, when
/// the query ends with the claim under way, the error of a call left waiting.
pub const CLAIMED_REF: &str = "claimed";

/// What SpareProcess.claimed resolves with.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Claimed {
    #[serde(deserialize_with = "zero")]
    pub cwd: String,
    #[serde(deserialize_with = "zero")]
    pub session_id: String,
    #[serde(deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    pub parked_ms: Option<Float>,
    #[serde(deserialize_with = "zero")]
    pub sdk_mcp_settled: bool,
}

/// The settings keys sdk.d.ts 0.3.353 says a claim refuses (ClaimOptions.settings).
const CLAIM_HOOK_KEYS: [&str; 5] = [
    "hooks",
    "disableAllHooks",
    "allowManagedHooksOnly",
    "allowedHttpHookUrls",
    "httpHookAllowedEnvVars",
];

/// Refuses ClaimOptions that claim() throws on before it sends anything.
pub fn check_claim(o: &ClaimOptions) -> Result<(), Error> {
    let Some(settings) = &o.settings else {
        return Ok(());
    };
    let keys = Obj::lossy(settings.get());
    match CLAIM_HOOK_KEYS.iter().find(|key| keys.raw(key).is_some()) {
        Some(key) => Err(Error::ClaimHookSettings {
            key: key.to_string(),
        }),
        None => Ok(()),
    }
}

/// prepare for prewarm(): startup()'s launch with --await-claim after every other flag.
pub async fn prepare_prewarm(mut o: Options, host_env: &[String]) -> Result<Launch, Error> {
    o.await_claim = true;
    prepare_launch(o, host_env, true).await
}

pub(super) fn argv_await_claim(o: &Options) -> Vec<String> {
    if !o.await_claim {
        return Vec::new();
    }
    vec!["--await-claim".to_string()]
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct ClaimSessionRequest {
    pub cwd: String,
    pub include_initialize: bool,
    pub sdk_mcp_servers: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub append_system_prompt: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub permission_mode: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub env: Option<Record<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub additional_directories: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub agents: Option<Record<Raw>>,
}

impl OutboundRequest for ClaimSessionRequest {
    const SUBTYPE: &'static str = "claim_session";
}

const CLAIM_REFS: &str = "claim/";
const CLAIM_SETTINGS_REF: &str = "claim/settings";
const CLAIM_SESSION_REF: &str = "claim/session";
const CLAIM_MODEL_REF: &str = "claim/model";
const CLAIM_THINKING_REF: &str = "claim/thinking";

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct SpareState {
    #[serde(deserialize_with = "zero", skip_serializing_if = "is_false")]
    pub parked: bool,
    #[serde(deserialize_with = "zero", skip_serializing_if = "is_false")]
    pub claimed: bool,
    #[serde(deserialize_with = "zero_list", skip_serializing_if = "Vec::is_empty")]
    pub waits: Vec<String>,
    #[serde(deserialize_with = "zero_list", skip_serializing_if = "Vec::is_empty")]
    pub holds: Vec<String>,
    #[serde(
        deserialize_with = "present_raw",
        skip_serializing_if = "Option::is_none"
    )]
    pub result: Option<Raw>,
    #[serde(skip_serializing_if = "is_zero")]
    pub refusal: Option<ClaimError>,
    #[serde(deserialize_with = "zero", skip_serializing_if = "is_false")]
    pub settled: bool,
}

impl SpareState {
    pub(super) fn holds_prompt(&self) -> bool {
        !self.holds.is_empty()
    }

    pub(super) fn is_zero(&self) -> bool {
        !self.parked
            && !self.claimed
            && self.waits.is_empty()
            && self.holds.is_empty()
            && self.result.is_none()
            && self.refusal.is_none()
            && !self.settled
    }

    /// Keeps the first refusal, but an overlay's over a model's or a thinking budget's.
    fn refuse_option(&mut self, reference: &str, error: &Error) {
        let reason = match reference {
            CLAIM_SETTINGS_REF => "settings_not_applied",
            _ if self.refusal.is_none() => "option_not_applied",
            _ => return,
        };
        self.refusal = Some(ClaimError {
            reason: reason.to_string(),
            message: error.to_string(),
            ..ClaimError::default()
        });
    }
}

impl State {
    /// Writes the overlay ahead of claim_session, then the model and thinking budget behind it
    /// (lifecycle/spare-claim-settings, spare-claim-model, spare-claim-max-thinking-tokens).
    pub(super) fn claim(&mut self, o: ClaimOptions, to: &mut dyn Effects) {
        let spare = &mut self.d.lifecycle.spare;
        if !spare.parked || spare.claimed || self.d.lifecycle.closing {
            return;
        }
        spare.claimed = true;
        self.touch();
        if let Some(settings) = o.settings {
            let spare = &mut self.d.lifecycle.spare;
            spare.waits.push(CLAIM_SETTINGS_REF.into());
            spare
                .holds
                .extend([CLAIM_SETTINGS_REF.into(), CLAIM_SESSION_REF.into()]);
            self.call(
                CLAIM_SETTINGS_REF.into(),
                ApplyFlagSettingsRequest {
                    settings: Some(settings),
                }
                .into(),
                to,
            );
        }
        self.d.lifecycle.spare.waits.push(CLAIM_SESSION_REF.into());
        let claim = ClaimSessionRequest {
            cwd: o.cwd,
            include_initialize: true,
            sdk_mcp_servers: self.d.mcp.sdk_servers.clone(),
            append_system_prompt: o.append_system_prompt,
            permission_mode: o.permission_mode,
            env: o.env,
            additional_directories: o.additional_directories,
            title: o.title,
            agents: o.agents,
        };
        self.call(CLAIM_SESSION_REF.into(), claim.into(), to);
        if let Some(model) = o.model {
            self.d.lifecycle.spare.waits.push(CLAIM_MODEL_REF.into());
            self.call(
                CLAIM_MODEL_REF.into(),
                SetModelRequest { model: Some(model) }.into(),
                to,
            );
        }
        if !o.max_thinking_tokens.is_absent() {
            self.d.lifecycle.spare.waits.push(CLAIM_THINKING_REF.into());
            self.call(
                CLAIM_THINKING_REF.into(),
                SetMaxThinkingTokensRequest {
                    max_thinking_tokens: o.max_thinking_tokens,
                    ..Default::default()
                }
                .into(),
                to,
            );
        }
    }

    /// Takes the CLI's answer to one of a claim's requests. A refused claim_session rejects claimed at once, whatever
    /// else the CLI has not answered, and ends stdin with the prompt it held unwritten. A refused option waits for the
    /// other answers. After a refused overlay the SDK closes the query, and after a refused model or thinking budget the
    /// session runs on.
    pub(super) fn claim_answered(&mut self, resolve: Resolve, to: &mut dyn Effects) {
        if self.d.lifecycle.spare.settled {
            return;
        }
        let reference = resolve.reference.as_str();
        self.touch();
        if reference == CLAIM_SESSION_REF
            && let Err(Error::Control { message, .. }) = &resolve.result
        {
            self.d.lifecycle.spare.holds.clear();
            self.d.held.clear();
            let reason = message
                .split_once(':')
                .map_or(message.as_str(), |(reason, _)| reason);
            let refusal = ClaimError {
                reason: reason.to_string(),
                message: message.clone(),
                refused: true,
                claim: None,
            };
            self.reject_claim(Error::Claim(refusal), to);
            self.close_input(to);
            return;
        }
        self.d.lifecycle.spare.waits.retain(|r| r != reference);
        if reference == CLAIM_SESSION_REF
            && let Ok(value) = &resolve.result
        {
            let answer = value.as_deref().map(RawValue::get).unwrap_or_default();
            self.d.lifecycle.spare.result = Some(claimed_result(answer));
            if let Some(initialize) = Obj::read(answer).and_then(|a| a.raw("initialize").cloned()) {
                self.d.control.answer = Some(initialize);
            }
        }
        match &resolve.result {
            Err(error) => self.d.lifecycle.spare.refuse_option(reference, error),
            Ok(_) => {
                if self.d.lifecycle.spare.holds.iter().any(|r| r == reference) {
                    self.d.lifecycle.spare.holds.retain(|r| r != reference);
                    if !self.d.lifecycle.spare.holds_prompt() {
                        for line in std::mem::take(&mut self.d.held) {
                            self.write(to, line.get());
                        }
                        self.may_close_input(to);
                    }
                }
            }
        }
        if !self.d.lifecycle.spare.waits.is_empty() {
            return;
        }
        self.settle_claim(to);
        if self.d.lifecycle.spare.holds_prompt() {
            self.close_calls(to);
            self.refuse(None, false, Vec::new(), to);
        }
    }

    /// Settles a claim whose session the CLI bound.
    fn settle_claim(&mut self, to: &mut dyn Effects) {
        let spare = &mut self.d.lifecycle.spare;
        if let Some(refusal) = &mut spare.refusal {
            refusal.claim = spare.result.clone();
            let error = Error::Claim(refusal.clone());
            self.reject_claim(error, to);
            return;
        }
        spare.settled = true;
        let result = spare.result.clone();
        self.touch();
        to.resolve(Resolve {
            reference: CLAIMED_REF.to_string(),
            result: Ok(result),
        });
    }

    fn reject_claim(&mut self, error: Error, to: &mut dyn Effects) {
        self.d.lifecycle.spare.settled = true;
        self.touch();
        to.resolve(Resolve {
            reference: CLAIMED_REF.to_string(),
            result: Err(error),
        });
    }

    /// Rejects claimed with spare_closed when close() comes before a claim (lifecycle/spare-close-unclaimed).
    pub(super) fn spare_closed(&mut self, to: &mut dyn Effects) {
        let spare = &self.d.lifecycle.spare;
        if spare.parked && !spare.claimed && !spare.settled {
            self.reject_claim(unbound("spare_closed"), to);
        }
    }

    /// Settles a claim the query's end left open: spare_exited before a claim (lifecycle/spare-killed-before-claim,
    /// spare-terminated-before-claim, spare-scalar-line-before-claim), and the error a waiting call would get while
    /// claim_session has no answer (lifecycle/spare-claim-open-at-exit, spare-claim-open-at-clean-exit,
    /// spare-claim-open-at-abort, spare-claim-open-at-close, spare-scalar-line-during-claim,
    /// spare-claim-settings-refused-at-exit). Once the CLI bound the session, an option without an answer counts as
    /// refused (lifecycle/spare-claim-model-open-at-exit).
    pub(super) fn spare_ended(&mut self, error: Error, to: &mut dyn Effects) {
        if !self.d.lifecycle.spare.parked {
            return;
        }
        self.d.calls.retain(|c| !is_claim_ref(&c.reference));
        let spare = &mut self.d.lifecycle.spare;
        if spare.settled {
        } else if !spare.claimed {
            self.reject_claim(unbound("spare_exited"), to);
        } else if spare.result.is_none() {
            self.reject_claim(error, to);
        } else {
            for reference in spare.waits.clone() {
                spare.refuse_option(&reference, &error);
            }
            self.settle_claim(to);
        }
    }
}

pub(super) fn is_claim_ref(reference: &str) -> bool {
    reference.starts_with(CLAIM_REFS)
}

fn unbound(reason: &str) -> Error {
    Error::Claim(ClaimError {
        reason: reason.to_string(),
        ..ClaimError::default()
    })
}

fn claimed_result(answer: &str) -> Raw {
    #[derive(Default, Deserialize)]
    #[serde(default)]
    struct Answered {
        #[serde(deserialize_with = "super::opt::lenient")]
        cwd: String,
        #[serde(deserialize_with = "super::opt::lenient")]
        session_id: String,
        #[serde(deserialize_with = "super::opt::present_lenient")]
        parked_ms: Option<Float>,
        #[serde(deserialize_with = "super::opt::lenient")]
        sdk_mcp_settled: bool,
    }
    let a = parse::<Answered>(answer).unwrap_or_default();
    to_raw(&Claimed {
        cwd: a.cwd,
        session_id: a.session_id,
        parked_ms: a.parked_ms,
        sdk_mcp_settled: a.sdk_mcp_settled,
    })
}
