use std::rc::Rc;
use std::sync::Arc;

use attn_client::TileKey;
use attn_protocol::{AttachmentOwner, QuickCaptureMailbox, QuickCaptureSendMessage};
use attn_tile::Outcome;
use rune::Tx;

use super::commands::{AGENT_MESSAGE, Args};
use crate::State;
use crate::quick_capture::{self, Failure};
use crate::requests::Answer;
use crate::uploads::{Chunked, Uploaded, discard_upload, read_png, upload};

const NO_PRESS: &str = "Only the person's own click or key sends a message to an agent: run agent.message in the handler of their press, such as onPress, onKey or onSubmit, before anything that waits";
const OUT_OF_VIEW: &str =
    "The person does not see this screen, so it cannot send a message to an agent";
const OTHER_PROFILE: &str = "The person went to another profile before the message was sent";
const NOT_CONNECTED: &str = "attn is not connected to its home, so nothing was sent";
const MAY_HAVE_ARRIVED: &str = "The home did not answer, so the message may have arrived";
const PICTURE_NAME: &str = "Picture of the screen.png";

struct Message {
    profile: String,
    agent: String,
    module: String,
    text: String,
}

pub(super) fn send(
    state: &mut State,
    tile: &TileKey,
    (pressed, seen): (bool, bool),
    args: &Args,
    outcome: Outcome,
    tx: &mut Tx,
) {
    if !pressed {
        return outcome.refused(NO_PRESS);
    }
    if !seen {
        return outcome.refused(OUT_OF_VIEW);
    }
    let pictured = args.flag("picture").unwrap_or_default();
    let message = match message(state, tile, args, pictured) {
        Ok(message) => message,
        Err(why) => return outcome.refused(why),
    };
    if !pictured {
        return submit(state, message, None, outcome, tx);
    }
    let shown = super::body_key(&tile.tile);
    crate::tile_agent::picture_of(
        state,
        shown,
        move |state, png, tx| match png {
            Ok(png) => attach(state, message, png.into(), outcome, tx),
            Err(why) => outcome.refused(format!("attn could not picture the screen: {why}")),
        },
        tx,
    );
}

fn message(state: &State, tile: &TileKey, args: &Args, pictured: bool) -> Result<Message, String> {
    let agent = args
        .text("id")
        .ok_or_else(|| format!("attn.run(\"{AGENT_MESSAGE}\") needs id, the agent's id"))?;
    let text = args.text("text").unwrap_or_default();
    if text.trim().is_empty() && !pictured {
        return Err(format!(
            "attn.run(\"{AGENT_MESSAGE}\") needs text, the message"
        ));
    }
    if pictured && super::params_at(state, tile).is_none() {
        return Err(
            "attn pictures only a screen in a tile: send the message without picture".into(),
        );
    }
    super::commands::reachable_agent(state, &agent)?;
    let (screen, _) = super::running_at(state, tile).ok_or("the screen's module is gone")?;
    let module = (state.facts.modules.get(&screen.module)).ok_or("the screen's module is gone")?;
    Ok(Message {
        profile: state.facts.profiles.selected.clone(),
        agent,
        module: module.title.clone(),
        text,
    })
}

fn attach(state: &mut State, message: Message, png: Arc<[u8]>, outcome: Outcome, tx: &mut Tx) {
    let capture = uuid::Uuid::new_v4().to_string();
    let picture = uuid::Uuid::new_v4().to_string();
    let profile = message.profile.clone();
    let sending = std::cell::Cell::new(Some((message, outcome)));
    let sent = Sent {
        capture: capture.clone(),
        picture: picture.clone(),
    };
    let file = Chunked {
        owner: AttachmentOwner {
            kind: "quick_capture".into(),
            id: capture,
        },
        id: picture,
        name: PICTURE_NAME.into(),
        size: png.len() as u64,
        wanted: Box::new(move |state: &mut State| state.facts.profiles.selected == profile),
        read: read_png(png),
        ended: Box::new(move |state, how, tx| {
            let Some((message, outcome)) = sending.take() else {
                return;
            };
            match how {
                Uploaded::Done => submit(state, message, Some(sent.clone()), outcome, tx),
                Uploaded::Unwanted => outcome.refused(OTHER_PROFILE),
                Uploaded::Failed(why) => outcome.refused(format!(
                    "The picture did not reach the home, so nothing was sent: {}",
                    String::from(why)
                )),
            }
        }),
    };
    upload(state, Rc::new(file), 0, tx);
}

#[derive(Clone)]
struct Sent {
    capture: String,
    picture: String,
}

fn submit(state: &mut State, message: Message, sent: Option<Sent>, outcome: Outcome, tx: &mut Tx) {
    let (capture, picture) = match sent {
        Some(Sent { capture, picture }) => (capture, Some(picture)),
        None => (uuid::Uuid::new_v4().to_string(), None),
    };
    let send = QuickCaptureSendMessage {
        profile_id: Some(message.profile),
        capture_id: capture,
        mailbox: QuickCaptureMailbox {
            kind: "session".into(),
            session_id: Some(message.agent),
            member_id: None,
        },
        content: message.text,
        attachment_ids: picture.iter().cloned().collect(),
        module: Some(message.module),
        ..QuickCaptureSendMessage::new()
    };
    state.ask(
        |request_id| QuickCaptureSendMessage {
            request_id: Some(request_id),
            ..send
        },
        move |state, answer, tx| {
            if matches!(answer, Answer::NotSent) {
                return outcome.refused(NOT_CONNECTED);
            }
            match quick_capture::result(answer) {
                Ok(_) => outcome.ok(),
                Err(Failure::Lost) => outcome.unknown(Some(MAY_HAVE_ARRIVED.into())),
                Err(Failure::Refused { error, .. }) => {
                    if let Some(picture) = picture {
                        discard_upload(state, &picture, tx);
                    }
                    outcome.refused(error);
                }
            }
        },
        tx,
    );
}
