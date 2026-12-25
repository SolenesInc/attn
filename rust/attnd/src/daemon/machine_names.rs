//! The names by which the user calls this machine and the outposts of this home.

use attn_foundation::command::{HandlerError, refuse};
use attn_foundation::machinename::{self, HOME_NAME, Machine, NameError};
use attn_protocol::go_values::{REFUSAL_INVALID_INPUT, REFUSAL_NOT_FOUND};
use attn_rt::golang::quote;
use attn_rt::golang::text::{equal_fold, to_lower};
use attn_store::Machine as MachineRow;

use super::{Daemon, machine_path};
use crate::delegation::delegation_routing::reserved_routing_name;

pub fn refuse_machine_name(err: &NameError) -> HandlerError {
    let code = match err {
        NameError::Unknown { .. } => REFUSAL_NOT_FOUND,
        NameError::Shared { .. } => REFUSAL_INVALID_INPUT,
    };
    refuse(code, err.to_string()).into()
}

impl Daemon {
    /// This machine first, then the outposts.
    pub async fn machine_names(&self) -> Result<Vec<Machine>, HandlerError> {
        let own = self.store.self_machine().await?;
        let named = |row: MachineRow, home| Machine {
            id: row.id,
            name: row.name,
            home,
        };
        let outposts = self.store.list_outposts().await?;
        let outposts = outposts.into_iter().map(|row| named(row, false));
        Ok(std::iter::once(named(own, true)).chain(outposts).collect())
    }

    pub async fn name_of_this_machine(&self) -> String {
        let own = self.store.self_machine().await.map(|own| own.name);
        let name = own.unwrap_or_else(|err| {
            self.logf(&format!("read this machine's name: {err}"));
            String::new()
        });
        if name.is_empty() {
            HOME_NAME.into()
        } else {
            name
        }
    }

    pub async fn read_machine(&self, text: &str) -> Result<machine_path::Machine, HandlerError> {
        let machines = self.machine_names().await?;
        let named = machinename::read(text, &machines).map_err(|err| refuse_machine_name(&err))?;
        Ok(self.machine_for(&named.id))
    }

    /// The machine and the path on it that a text such as `studio:~/notes` names. None for a text that names none.
    pub async fn read_machine_path(
        &self,
        text: &str,
    ) -> Result<Option<(machine_path::Machine, String)>, HandlerError> {
        let machines = self.machine_names().await?;
        let named =
            machinename::read_path(text, &machines).map_err(|err| refuse_machine_name(&err))?;
        Ok(named.map(|named| (self.machine_for(&named.machine.id), named.rest)))
    }

    pub async fn refuse_machine_name_taken(&self, name: &str) -> Result<(), HandlerError> {
        let trimmed = name.trim();
        let taken = |why: String| Err(refuse(REFUSAL_INVALID_INPUT, why).into());
        if equal_fold(trimmed, HOME_NAME) {
            return taken(format!(
                "machine name {} is reserved for the home",
                quote(name)
            ));
        }
        if reserved_routing_name(name) {
            let name = quote(name);
            return taken(format!(
                "machine name {name} is reserved for delegation routing"
            ));
        }
        let machines = self.machine_names().await?;
        if let Some(group) = self.machine_groups().await?.get(&to_lower(trimmed)) {
            return taken(format!("{} names a group of machines", quote(&group.text)));
        }
        match machines
            .iter()
            .find(|machine| equal_fold(&machine.name, trimmed))
        {
            Some(Machine { id, name, .. }) => {
                taken(format!("machine {id} already has the name {}", quote(name)))
            }
            None => Ok(()),
        }
    }

    /// The row of an outpost. None for a machine that this home does not have.
    pub async fn machine_by_id(&self, id: &str) -> Result<Option<MachineRow>, HandlerError> {
        let rows = self.store.list_outposts().await?;
        Ok(rows.into_iter().find(|row| row.id == id))
    }
}
