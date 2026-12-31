//! What the user asks of the Codex on each of their machines, and the offer of a newer one.

use std::sync::Arc;

use attn_foundation::machinename::{self, HOME_NAME, Machine};
use attn_foundation::protocol::RefusedError;
use attn_harness::harness::{
    Host, NoShellMarksError, Notification, NotificationAction, ShellExitError, ShellTile,
};
use attn_harness::{Error, RawJson};
use attn_protocol::go_values::REFUSAL_WRONG_STATE;
use attn_protocol::{
    CodexMachineAction, CodexMachineMessage, CodexMachineResult, CodexMachinesMessage,
    CodexStatusMessage, CodexStatusResult, InstallCodexUpdateMessage,
    InstallCodexUpdateResultMessage, ProfileID, Response, RestartSharedCodexMessage,
    RestartSharedCodexResultMessage,
};
use attn_rt::golang::{self, quote, tolerant_text};
use attn_rt::{CancelCtx, gojson};
use serde::Serialize;
use serde::de::DeserializeOwned;

use super::harness::CODEX_ID;
use super::shared::CodexShared;
use crate::release::{older, released};

const UPDATE_AVAILABLE: &str = "codex_update_available";
const INSTALL_UPDATE: &str = "install_codex_update";

fn failed(err: impl ToString) -> Response {
    Response {
        error: Some(err.to_string()),
        ..Response::default()
    }
}

fn answered(answer: Result<Response, Error>) -> Response {
    answer.unwrap_or_else(failed)
}

fn read<T: DeserializeOwned>(message: &RawJson) -> Result<T, Error> {
    Ok(gojson::parse(message.text().as_bytes())?)
}

fn written(message: &impl Serialize) -> Option<RawJson> {
    golang::json(message).ok().map(RawJson::new)
}

fn joined(errors: impl IntoIterator<Item = Error>) -> Option<Error> {
    let errors: Vec<String> = errors.into_iter().map(|err| err.to_string()).collect();
    (!errors.is_empty()).then(|| errors.join("\n").into())
}

/// The machines that a command names: one, all, or the home.
async fn targets(host: &dyn Host, machine: Option<&str>, all: bool) -> Result<Vec<Machine>, Error> {
    let machines = host.machines().await?;
    if all && machine.is_some() {
        return Err("choose one machine or all machines".into());
    }
    if all {
        return Ok(machines);
    }
    let named = machinename::read(machine.unwrap_or(HOME_NAME), &machines)?;
    Ok(vec![named])
}

async fn on_machine(
    host: &dyn Host,
    ctx: &CancelCtx,
    target: &Machine,
    (profile_id, profile_name): (&str, &str),
    action: CodexMachineAction,
) -> CodexMachineResult {
    let message = CodexMachineMessage {
        host: target.id.clone(),
        action,
        profile_id: ProfileID::new(profile_id),
        profile_name: profile_name.into(),
        ..CodexMachineMessage::default()
    };
    let reply = match serde_json::to_value(&message) {
        Ok(message) => host.call_machine(ctx, message).await,
        Err(err) => Err(err.into()),
    };
    let reply = answered(reply);
    CodexMachineResult {
        machine: target.name.clone(),
        output: reply.data,
        status: reply.codex_status_result,
        error: reply.error,
    }
}

impl CodexShared {
    pub(super) async fn answer_codex_machines(
        &self,
        ctx: &CancelCtx,
        message: &RawJson,
    ) -> Response {
        let answer = async {
            let message: CodexMachinesMessage = read(message)?;
            let caller = message.caller_session_id.unwrap_or_default();
            let named = message.profile.unwrap_or_default();
            let profile = self
                .host
                .profiles()
                .resolve(caller.as_str(), &named)
                .await?;
            let all = message.all.unwrap_or_default();
            let targets = targets(&*self.host, message.machine.as_deref(), all).await?;
            let mut results = Vec::with_capacity(targets.len());
            for target in &targets {
                let profile = (profile.id.as_str(), &profile.name[..]);
                let result = on_machine(&*self.host, ctx, target, profile, message.action.clone());
                results.push(result.await);
            }
            Ok(Response {
                ok: true,
                codex_machines: (!results.is_empty()).then_some(results),
                ..Response::default()
            })
        };
        answered(answer.await)
    }

    pub(super) async fn answer_codex_machine(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        message: &RawJson,
    ) -> Response {
        let (message, binary) = match read::<CodexMachineMessage>(message) {
            Ok(message) => (message, self.binary("").await),
            Err(err) => return failed(err),
        };
        let binary = match binary {
            Ok(binary) => binary,
            Err(err) => return failed(err),
        };
        let mut data = None;
        let done = match message.action {
            CodexMachineAction::Update => {
                let ran = self.host.run_binary(ctx, &binary, &["update"], &[]).await;
                data = Some(tolerant_text(&ran.output).into_owned());
                self.refresh_installed().await;
                ran.ended
            }
            CodexMachineAction::Status => {
                self.refresh_installed().await;
                Ok(())
            }
            CodexMachineAction::Restart | CodexMachineAction::RestartNow => {
                let now = message.action == CodexMachineAction::RestartNow;
                self.request_restart(message.profile_id.as_str(), now).await
            }
            CodexMachineAction::Unrecognized(action) => {
                Err(format!("unknown Codex action {}", quote(&action)).into())
            }
        };
        let status = CodexStatusResult {
            shared_codex: self.wire_state(message.profile_id.as_str()).await,
            profile_id: message.profile_id,
            profile_name: message.profile_name,
            executable: binary,
        };
        Response {
            ok: done.is_ok(),
            error: done.err().map(|err| err.to_string()),
            data,
            codex_status_result: Some(status),
            ..Response::default()
        }
    }

    pub(super) async fn answer_codex_status(self: &Arc<Self>, message: &RawJson) -> Response {
        let answer = async {
            let message: CodexStatusMessage = read(message)?;
            let caller = message.caller_session_id.unwrap_or_default();
            let named = message.profile.unwrap_or_default();
            let profile = self
                .host
                .profiles()
                .resolve(caller.as_str(), &named)
                .await?;
            if message.refresh.unwrap_or_default() {
                self.refresh_installed().await;
            }
            let status = CodexStatusResult {
                executable: self.binary("").await.unwrap_or_default(),
                shared_codex: self.wire_state(profile.id.as_str()).await,
                profile_id: profile.id,
                profile_name: profile.name,
            };
            Ok(Response {
                ok: true,
                codex_status_result: Some(status),
                ..Response::default()
            })
        };
        answered(answer.await)
    }

    pub(super) async fn answer_restart(self: &Arc<Self>, message: &RawJson) -> Response {
        let restarted = async {
            let message: RestartSharedCodexMessage = read(message)?;
            self.request_restart(message.profile_id.as_str(), message.now)
                .await
        };
        match restarted.await {
            Ok(()) => Response {
                ok: true,
                ..Response::default()
            },
            Err(err) => failed(err),
        }
    }

    pub(super) async fn restart_from_app(self: &Arc<Self>, message: &RawJson) -> Option<RawJson> {
        let RestartSharedCodexMessage {
            profile_id,
            request_id,
            now,
            ..
        } = read(message).ok()?;
        let restarted = self.request_restart(profile_id.as_str(), now).await;
        written(&RestartSharedCodexResultMessage {
            request_id,
            profile_id,
            success: restarted.is_ok(),
            error: restarted.err().map(|err| err.to_string()),
            ..RestartSharedCodexResultMessage::default()
        })
    }

    pub(super) async fn install_update_from_app(
        &self,
        profile: String,
        message: &RawJson,
    ) -> Option<RawJson> {
        let message: InstallCodexUpdateMessage = read(message).ok()?;
        let all = message.all.unwrap_or_default();
        let mut failures = Vec::new();
        match targets(&*self.host, message.machine.as_deref(), all).await {
            Ok(targets) => {
                for target in targets {
                    let desktop = &message.desktop_id;
                    let installed = self.install_update(&target, &profile, desktop).await;
                    if let Err(err) = installed {
                        failures.push(format!("{}: {err}", target.name).into());
                    }
                }
            }
            Err(err) => failures.push(err),
        }
        let failure = joined(failures);
        written(&InstallCodexUpdateResultMessage {
            request_id: message.request_id,
            success: failure.is_none(),
            error: failure.map(|err| err.to_string()),
            shared_codex: self.wire_state(&profile).await,
            profile_id: ProfileID::new(profile),
            ..InstallCodexUpdateResultMessage::default()
        })
    }

    async fn install_update(
        &self,
        target: &Machine,
        profile: &str,
        desktop: &str,
    ) -> Result<(), Error> {
        let (host, ctx) = (&*self.host, self.host.life().ctx());
        let status = on_machine(host, ctx, target, (profile, ""), CodexMachineAction::Status).await;
        if let Some(err) = status.error {
            return Err(err.into());
        }
        let executable = status.status.unwrap_or_default().executable;
        let command = format!("{} update", shell_quote(&executable));
        let label = match target.home {
            true => "Codex update".to_string(),
            false => format!("Codex update on {}", target.name),
        };
        let tile = ShellTile {
            host: &target.id,
            profile,
            desktop,
            label: &label,
        };
        let run = host.run_in_shell_tile(ctx, tile, &command).await;
        if run.ran {
            let after =
                on_machine(host, ctx, target, (profile, ""), CodexMachineAction::Status).await;
            if let Some(err) = after.error {
                let errors = run.ended.err().into_iter().chain([err.into()]);
                return joined(errors).map_or(Ok(()), Err);
            }
        }
        let Err(err) = run.ended else {
            return Ok(());
        };
        if let Some(NoShellMarksError { shell }) = attn_harness::cause(&*err) {
            let refusal = format!(
                "your shell {shell} gives attn no command marks, so attn can't run Codex's update and tell when it finishes; run {{attn codex update --machine {}}} instead",
                target.id
            );
            return Err(RefusedError::new(REFUSAL_WRONG_STATE, refusal).into());
        }
        if let Some(ShellExitError { code }) = attn_harness::cause(&*err) {
            return Err(format!("the update exited {code}; its output is in the tile").into());
        }
        Err(err)
    }

    /// Offers the latest Codex while an older one is installed, and takes back the offers that this settles.
    pub(super) async fn offer_update(&self) {
        let (installed, latest) = {
            let known = self.known.lock();
            (known.installed.clone(), known.latest.clone())
        };
        let offered = match older(&installed, &latest) {
            true => latest,
            false => String::new(),
        };
        let notifications = self.host.notifications();
        let existing = match notifications.list().await {
            Ok(existing) => existing,
            Err(err) => return self.logf(&format!("list notifications: {err}")),
        };
        for Notification {
            id,
            kind,
            source_id: version,
            ..
        } in existing
        {
            let has_it = released(&installed) && !older(&installed, &version);
            if kind != UPDATE_AVAILABLE || !(has_it || older(&version, &offered)) {
                continue;
            }
            if let Err(err) = notifications.resolve(&id).await {
                self.logf(&format!(
                    "resolve the Codex {version} update notification: {err}"
                ));
            }
        }
        if offered.is_empty() {
            return;
        }
        let impact = "Install runs codex update in a terminal tile. Shared Codex moves to it once your agents are idle.";
        let offer = Notification {
            id: format!("{UPDATE_AVAILABLE}:{offered}"),
            kind: UPDATE_AVAILABLE.into(),
            severity: "info".into(),
            title: format!("Codex {offered} is available"),
            body: impact.into(),
            trigger: format!(
                "The daily codex doctor check found a newer Codex than the installed {installed}."
            ),
            impact: impact.into(),
            actions: vec![NotificationAction {
                kind: INSTALL_UPDATE.into(),
                label: "Install".into(),
            }],
            source_kind: CODEX_ID.into(),
            source_id: offered.clone(),
        };
        if let Err(err) = notifications.ensure(offer).await {
            self.logf(&format!("notify about Codex {offered}: {err}"));
        }
    }
}

fn shell_quote(text: &str) -> String {
    let plain = |c: char| c.is_ascii_alphanumeric() || "-_./+@%".contains(c);
    match !text.is_empty() && text.chars().all(plain) {
        true => text.into(),
        false => format!("'{}'", text.replace('\'', "'\\''")),
    }
}
