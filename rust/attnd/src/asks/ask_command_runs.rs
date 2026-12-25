use std::collections::HashMap;

use attn_asks::ask;
use attn_protocol::{Ask, AskCommand, AskCommandRun};
use attn_rt::files;

use super::reading::some_text;
use crate::daemon::Daemon;

impl Daemon {
    /// The ask with its command blocks, and the runs of each.
    pub async fn with_ask_commands(&self, wire: Ask) -> Ask {
        let (mut wire, commands) = files::run(move |_| {
            let commands = ask::commands(&wire);
            (wire, commands)
        })
        .await;
        if commands.is_empty() {
            return wire;
        }
        let runs = self.store.ask_command_runs(&wire.id).await;
        let runs = runs.unwrap_or_else(|err| {
            self.logf(&format!(
                "ask commands: reading the runs of ask {}: {err}",
                wire.id
            ));
            Vec::new()
        });
        let names = match runs.is_empty() {
            true => HashMap::new(),
            false => self.machine_names_by_host().await,
        };
        let shown = commands.into_iter().map(|command| {
            let index = command.index as i64;
            let runs = runs.iter().filter(|run| run.command == index);
            let runs = runs.map(|run| AskCommandRun {
                run: run.run,
                machine: names.get(&run.host).cloned().unwrap_or_default(),
                state: run.state.clone(),
                exit_code: run.exit_code,
                duration_ms: run.duration_ms,
                why: some_text(&run.why),
            });
            AskCommand {
                index,
                shell: some_text(&command.shell),
                file: some_text(&command.file),
                tail: command.tail.then_some(true),
                runs: Some(runs.collect::<Vec<_>>()).filter(|runs| !runs.is_empty()),
            }
        });
        wire.commands = Some(shown.collect());
        wire
    }
}
