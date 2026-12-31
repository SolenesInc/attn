//! The images that programs draw in a terminal, for the app.

use std::sync::Arc;

use attn_protocol::{GetKittyImageMessage, KittyImageResultMessage};
use attn_rt::receive::{From, Holds, Recovery, Refusal, Rules, within_profile};
use attn_rt::{CancelCtx, pausepoint};
use attn_terminals::pty::{KittyImage, KittyImageFormat};
use base64::Engine;
use base64::prelude::BASE64_STANDARD;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::prelude::*;
use attnd_base::pausepoints;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;
use attnd_state::daemon::websocket::{Outbound, WsClient};

const BINARY_FRAME_TYPE_KITTY_IMAGE: u8 = 2;

const FORMAT_NAMES: [&str; 4] = ["rgb", "rgba", "gray_alpha", "gray"];

/// An image as one machine gives it to another, in the names that Go's struct has.
#[derive(Default, Serialize, Deserialize)]
#[serde(default, rename_all = "PascalCase")]
pub struct KittyImagePart {
    #[serde(rename = "ID")]
    id: u32,
    width: u32,
    height: u32,
    format: u8,
    generation: u64,
    #[serde(serialize_with = "as_base64", deserialize_with = "from_base64")]
    data: Vec<u8>,
}

fn as_base64<S: Serializer>(data: &[u8], to: S) -> Result<S::Ok, S::Error> {
    to.serialize_str(&BASE64_STANDARD.encode(data))
}

fn from_base64<'de, D: Deserializer<'de>>(from: D) -> Result<Vec<u8>, D::Error> {
    let text = Option::<String>::deserialize(from)?.unwrap_or_default();
    BASE64_STANDARD
        .decode(text)
        .map_err(serde::de::Error::custom)
}

impl std::convert::From<KittyImage> for KittyImagePart {
    fn from(image: KittyImage) -> KittyImagePart {
        KittyImagePart {
            id: image.id,
            width: image.width,
            height: image.height,
            format: match image.format {
                KittyImageFormat::Rgb => 0,
                KittyImageFormat::Rgba => 1,
                KittyImageFormat::GrayAlpha => 2,
                KittyImageFormat::Gray => 3,
            },
            generation: image.generation,
            data: image.data,
        }
    }
}

pub fn register(f: &mut Features) {
    f.commands.app(
        Daemon::get_kitty_image,
        Holds,
        within_profile(|d: &Daemon, profile, m: &GetKittyImageMessage| {
            Box::pin(d.require_terminal_in_profile(profile, m.id.as_str()))
        }),
        Recovery::Served,
        Rules {
            refuses: Some(Daemon::refuse_kitty_image),
            ..Rules::default()
        },
    );
}

fn kitty_image_frame(terminal: &str, image: &KittyImagePart) -> Result<Vec<u8>, String> {
    if terminal.is_empty() || terminal.len() > 255 {
        return Err(format!(
            "terminal id length {} out of range [1,255]",
            terminal.len()
        ));
    }
    if image.data.is_empty() {
        return Err(format!(
            "kitty image {} carries no pixels for its {}x{} header",
            image.id, image.width, image.height
        ));
    }
    let mut frame = Vec::with_capacity(23 + terminal.len() + image.data.len());
    frame.extend([BINARY_FRAME_TYPE_KITTY_IMAGE, terminal.len() as u8]);
    frame.extend(terminal.as_bytes());
    frame.extend(image.id.to_be_bytes());
    frame.extend(image.generation.to_be_bytes());
    frame.extend(image.width.to_be_bytes());
    frame.extend(image.height.to_be_bytes());
    frame.push(image.format);
    frame.extend(&image.data);
    Ok(frame)
}

#[methods]
impl Daemon {
    async fn get_kitty_image(self: Arc<Self>, from: From<Self>, m: GetKittyImageMessage) {
        let (d, client, terminal) = (self.clone(), from.client.clone(), m.id.clone());
        let show = async move {
            pausepoint::at(pausepoints::KITTY_IMAGE_REQUESTED).await;
            let (terminal, asked) = (m.id.clone(), m.image_id);
            let shown = match d.call(&CancelCtx::background(), m).await {
                Ok(image) => d.show_kitty_image(&client, terminal.as_str(), image).await,
                Err(err) => Err(err.to_string()),
            };
            if let Err(why) = shown {
                d.send_kitty_image_failure(&client, terminal.as_str(), asked, &why);
            }
        };
        self.in_terminal_order(&from.client, terminal.as_str(), show)
            .await;
    }

    fn refuse_kitty_image(
        &self,
        client: &Arc<WsClient>,
        m: &GetKittyImageMessage,
        refusal: &Refusal,
    ) {
        self.send_kitty_image_failure(client, m.id.as_str(), m.image_id, refusal.reason());
    }

    fn send_kitty_image_failure(
        &self,
        client: &Arc<WsClient>,
        terminal: &str,
        image: i64,
        why: &str,
    ) {
        let failure = KittyImageResultMessage {
            event: "kitty_image_result".into(),
            id: attn_protocol::TerminalID::new(terminal),
            image_id: image,
            error: Some(format!("kitty image {image}: {why}")),
            ..KittyImageResultMessage::default()
        };
        self.send_to_client(client, &failure);
    }

    async fn show_kitty_image(
        &self,
        client: &Arc<WsClient>,
        terminal: &str,
        image: KittyImagePart,
    ) -> Result<(), String> {
        let Some(format) = FORMAT_NAMES.get(usize::from(image.format)) else {
            return Err(format!("unknown pixel format {}", image.format));
        };
        let binary = client.has_capability("binary_pty_output");
        self.logf(&format!(
            "kitty image: id={terminal} image={} generation={} {}x{} format={} bytes={} binary={binary}",
            image.id, image.generation, image.width, image.height, image.format, image.data.len()
        ));
        if binary {
            let frame = kitty_image_frame(terminal, &image)?;
            let bytes = frame.len();
            if !self.send_stream(client, Outbound::Binary(frame)).await {
                self.logf(&format!(
                    "kitty image send failed: id={terminal} image={} bytes={bytes}",
                    image.id
                ));
            }
            return Ok(());
        }
        let result = KittyImageResultMessage {
            event: "kitty_image_result".into(),
            id: attn_protocol::TerminalID::new(terminal),
            image_id: image.id.into(),
            success: true,
            generation: Some(image.generation as i64),
            width: Some(image.width.into()),
            height: Some(image.height.into()),
            format: Some((*format).into()),
            data_b64: Some(BASE64_STANDARD.encode(&image.data)),
            ..KittyImageResultMessage::default()
        };
        self.send_to_client(client, &result);
        Ok(())
    }
}
