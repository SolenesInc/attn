use std::path::Path;

use attn_protocol::{
    FileAddress, FileBringMessage, FileBringProgressMessage, FileBringResultMessage,
};
use rune::Tx;

use super::on_machine;
use crate::State;
use crate::machine::Machines;
use crate::requests::Failure;

pub(crate) type Heard<S> = Box<dyn Fn(&mut S, u64, u64, &mut Tx)>;

pub(crate) fn bring(
    state: &mut State,
    address: FileAddress,
    host: String,
    heard: impl Fn(&mut State, u64, u64, &mut Tx) + 'static,
    then: impl FnOnce(&mut State, Result<String, Failure>, &mut Tx) + 'static,
    tx: &mut Tx,
) {
    let request_id = state.next_request_id();
    let message = FileBringMessage {
        request_id: request_id.clone(),
        address,
        host: Some(host),
        ..FileBringMessage::new()
    };
    let brings = &mut state.pictures.files.bringing;
    brings.insert(request_id.clone(), Box::new(heard));
    let asked = request_id.clone();
    state.ask_as(
        request_id,
        &message,
        move |state, answer, tx| {
            state.pictures.files.bringing.remove(&asked);
            let brought = answer.settled().and_then(|reply| {
                (reply.parse::<FileBringResultMessage>())
                    .and_then(|result| result.path)
                    .ok_or_else(|| Failure::Refused("the daemon sent no path".into()))
            });
            then(state, brought, tx);
        },
        tx,
    );
}

pub(crate) fn progressed(state: &mut State, reply: &attn_client::Reply, tx: &mut Tx) -> bool {
    if reply.event != "file_bring_progress" {
        return false;
    }
    let Some(progress) = reply.parse::<FileBringProgressMessage>() else {
        return true;
    };
    if let Some(heard) = state.pictures.files.bringing.remove(&progress.request_id) {
        let bytes = |count: i64| count.max(0) as u64;
        heard(state, bytes(progress.bytes), bytes(progress.total), tx);
        let brings = &mut state.pictures.files.bringing;
        brings.insert(progress.request_id, heard);
    }
    true
}

pub(crate) fn bring_from_here(
    state: &mut State,
    path: &Path,
    host: Option<&str>,
    heard: impl Fn(&mut State, u64, u64, &mut Tx) + 'static,
    then: impl FnOnce(&mut State, Result<String, Failure>, &mut Tx) + 'static,
    tx: &mut Tx,
) {
    let Some(named) = path.to_str().map(str::to_owned) else {
        let why = "its name is not valid text".to_owned();
        return then(state, Err(Failure::Refused(why)), tx);
    };
    let machines = Machines::of(&state.facts);
    if machines.on_app_machine(host) {
        return then(state, Ok(named), tx);
    }
    if path.is_dir() {
        let why = format!(
            "it is a folder, and attn brings only files to {}",
            machines.name(host)
        );
        return then(state, Err(Failure::Refused(why)), tx);
    }
    let address = on_machine(machines.app_host(), named);
    let host = host.unwrap_or_default().to_owned();
    bring(state, address, host, heard, then, tx);
}

pub(crate) fn percent(done: u64, total: u64) -> u64 {
    (done * 100).checked_div(total).unwrap_or(100)
}
