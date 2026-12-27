use std::collections::HashMap;
use std::sync::Arc;

use attn_asks::ask;
use attn_asks::ask::Place;
use attn_foundation::command::HandlerError;
use attn_foundation::config::user_home_dir;
use attn_foundation::machinename::HOME_NAME;
use attn_foundation::protocol::RefusedError;
use attn_protocol::go_values::{REFUSAL_INVALID_INPUT, REFUSAL_WRONG_STATE};
use attn_protocol::{AskReference, TerminalShellMessage, TerminalShellResult};
use attn_rt::CancelCtx;
use attn_rt::golang::filepath::join;

use crate::prelude::*;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;

fn where_in_ask(reference: &AskReference) -> String {
    match reference.line {
        0 => "the subject".into(),
        line => format!("line {line}"),
    }
}

fn same_files(one: &[AskReference], other: &[AskReference]) -> bool {
    one.len() == other.len()
        && one.iter().zip(other).all(|(one, other)| {
            let hosts = [one, other].map(|of| of.host.as_deref().unwrap_or_default());
            hosts[0] == hosts[1]
                && (&one.kind, &one.text, &one.path, one.line)
                    == (&other.kind, &other.text, &other.path, other.line)
        })
}

#[methods]
impl Daemon {
    /// The files that an ask names, each by its whole path. `written_in` is the folder of an amendment's writer, and
    /// `place` is where the ask was opened: a link that leads elsewhere from there is refused.
    pub(super) async fn ask_references(
        self: &Arc<Self>,
        subject: &str,
        markdown: &str,
        place: Place<'_>,
        written_in: &str,
        amended: &str,
    ) -> Result<Vec<AskReference>, HandlerError> {
        let machines = self.machine_names().await?;
        let mut references = ask::references(subject, &machines, place).map_err(|err| {
            RefusedError::new(
                REFUSAL_INVALID_INPUT,
                format!("the subject: {}", err.message),
            )
        })?;
        for reference in &mut references {
            reference.line = 0;
        }
        let in_markdown = ask::references(markdown, &machines, place)?;
        if written_in != place.base_dir {
            let there = Place {
                base_dir: written_in,
                ..place
            };
            if !same_files(&ask::references(markdown, &machines, there)?, &in_markdown) {
                let refusal = format!(
                    "the user's view resolves the ask's links against {}, where {amended} was opened; name each file the amendment links by its absolute path",
                    place.base_dir
                );
                return Err(RefusedError::new(REFUSAL_INVALID_INPUT, refusal).into());
            }
        }
        references.extend(in_markdown);
        let mut homes: HashMap<String, String> = HashMap::new();
        for reference in &mut references {
            let Some(below) = reference.path.strip_prefix('~') else {
                continue;
            };
            if !below.is_empty() && !below.starts_with('/') {
                continue;
            }
            let host = reference.host.clone().unwrap_or_default();
            if !homes.contains_key(&host) {
                let home = match self.machine_home(&host).await {
                    Ok(home) => home,
                    Err(err) => {
                        let refusal = format!(
                            "{} names {}, and {} did not say where ~ is there: {err}; name the file by its absolute path",
                            where_in_ask(reference),
                            reference.text,
                            self.outpost_name(&host).await
                        );
                        return Err(RefusedError::new(REFUSAL_WRONG_STATE, refusal).into());
                    }
                };
                homes.insert(host.clone(), home);
            }
            reference.path = join(&[&homes[&host], below]);
        }
        Ok(references)
    }

    pub(super) async fn machine_home(self: &Arc<Self>, host: &str) -> Result<String, HandlerError> {
        if host == self.store.machine_id() {
            return user_home_dir().ok_or_else(|| "$HOME is not defined".into());
        }
        let asked = TerminalShellMessage {
            host: host.into(),
            ..TerminalShellMessage::new()
        };
        let shell: TerminalShellResult = self.call(&CancelCtx::background(), asked).await?;
        match shell.home.is_empty() {
            true => Err("it has no home folder".into()),
            false => Ok(shell.home),
        }
    }

    /// The names of the machines by the host that the wire gives them. This one has the empty host.
    pub async fn machine_names_by_host(&self) -> HashMap<String, String> {
        let machines = self.machine_names().await.unwrap_or_else(|err| {
            self.logf(&format!("asks: reading machine names: {err}"));
            Vec::new()
        });
        let named = machines.into_iter().map(|machine| {
            let host = self.store.wire_host(&machine.id).unwrap_or_default();
            let name = match machine.name.is_empty() {
                true => HOME_NAME.into(),
                false => machine.name,
            };
            (host, name)
        });
        named.collect()
    }

    pub fn wire_references(&self, stored: &[AskReference]) -> Vec<AskReference> {
        let wired = stored.iter().map(|reference| AskReference {
            host: (self.store).wire_host(reference.host.as_deref().unwrap_or_default()),
            ..reference.clone()
        });
        wired.collect()
    }
}
