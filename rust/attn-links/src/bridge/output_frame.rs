use attn_rt::{gojson, golang};
use attn_terminals::pty::{AttachBlock, KittyPlacement};
use attn_terminals::ptybackend::{AttachInfo, OutputEvent};
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use super::error::Error;
use super::lines::Lines;

const HEADER_BYTES: usize = 9;
const LENGTH_BYTES: usize = 4;
const AS_OUTPUT: u8 = 1;
const AS_JSON: u8 = 0;

/// The most an output event holds, with the header.
pub const MAX_OUTPUT_FRAME_BYTES: usize = 32 * 1024 + 16 * 1024 + HEADER_BYTES;

/// Go's []byte in JSON.
#[derive(Debug, Default)]
pub(super) struct Bytes(Vec<u8>);

impl Serialize for Bytes {
    fn serialize<S: Serializer>(&self, to: S) -> Result<S::Ok, S::Error> {
        if self.0.is_empty() {
            return to.serialize_none();
        }
        to.serialize_str(&STANDARD.encode(&self.0))
    }
}

impl<'de> Deserialize<'de> for Bytes {
    fn deserialize<D: Deserializer<'de>>(from: D) -> Result<Bytes, D::Error> {
        let text = String::deserialize(from)?;
        let bytes = STANDARD.decode(text).map_err(serde::de::Error::custom)?;
        Ok(Bytes(bytes))
    }
}

/// Structs that Go sends under the names of their fields, which carry no names for JSON of their own.
macro_rules! named_as_go {
    ($($wire:ident for $real:ty { $($field:ident: $kind:ty = $name:literal,)* })*) => {
        gojson::from_json! {$(
            #[derive(Serialize)]
            pub(super) struct $wire {
                $(#[serde(rename = $name)] $field: $kind,)*
            }
        )*}
        $(
            gojson::to_json!($wire);

            impl From<$real> for $wire {
                fn from(of: $real) -> $wire {
                    $wire { $($field: of.$field.into(),)* }
                }
            }

            impl From<$wire> for $real {
                fn from(of: $wire) -> $real {
                    Self { $($field: of.$field.into(),)* }
                }
            }
        )*
    };
}

named_as_go! {
    Block for AttachBlock {
        id: u64 = "ID",
        pending: bool = "Pending",
        prompt_row: i32 = "PromptRow",
        input_row: Option<i32> = "InputRow",
        input_col: Option<i32> = "InputCol",
        output_start_row: Option<i32> = "OutputStartRow",
        output_start_col: Option<i32> = "OutputStartCol",
        end_col: Option<i32> = "EndCol",
        end_inclusive: bool = "EndInclusive",
        end_row: Option<i32> = "EndRow",
        command: Option<String> = "Command",
        exit_code: Option<i32> = "ExitCode",
    }

    Placement for KittyPlacement {
        image_id: u32 = "ImageID",
        placement_id: u32 = "PlacementID",
        r#virtual: bool = "Virtual",
        z: i32 = "Z",
        pixel_width: u32 = "PixelWidth",
        pixel_height: u32 = "PixelHeight",
        grid_cols: u32 = "GridCols",
        grid_rows: u32 = "GridRows",
        viewport_col: i32 = "ViewportCol",
        viewport_row: i32 = "ViewportRow",
        viewport_visible: bool = "ViewportVisible",
        source_x: u32 = "SourceX",
        source_y: u32 = "SourceY",
        source_width: u32 = "SourceWidth",
        source_height: u32 = "SourceHeight",
        image_generation: u64 = "ImageGeneration",
    }
}

gojson::from_json! {
    #[derive(Serialize)]
    #[serde(rename_all = "PascalCase")]
    pub(super) struct Info {
        last_seq: u32,
        cols: u16,
        rows: u16,
        #[serde(rename = "PID")]
        pid: i32,
        running: bool,
        exit_code: Option<i32>,
        exit_signal: Option<String>,
        ghostty_snapshot: Bytes,
        ghostty_snapshot_format: String,
        #[serde(serialize_with = "null_when_empty")]
        ghostty_blocks: Vec<Block>,
        #[serde(serialize_with = "null_when_empty")]
        ghostty_placements: Vec<Placement>,
        ghostty_scrollback_truncated: bool,
    }

    #[derive(Serialize)]
    #[serde(rename_all = "PascalCase")]
    struct Event {
        kind: String,
        data: Bytes,
        seq: u32,
        reason: String,
        cols: u16,
        rows: u16,
        #[serde(rename = "XPixel")]
        xpixel: u16,
        #[serde(rename = "YPixel")]
        ypixel: u16,
        #[serde(serialize_with = "null_when_empty")]
        placements: Vec<Placement>,
    }
}
gojson::to_json!(Info, Event);

/// As Go writes a list that nobody made.
fn null_when_empty<T: Serialize, S: Serializer>(list: &[T], to: S) -> Result<S::Ok, S::Error> {
    if list.is_empty() {
        return to.serialize_none();
    }
    list.serialize(to)
}

fn all<A, B: From<A>>(of: Vec<A>) -> Vec<B> {
    of.into_iter().map(B::from).collect()
}

impl From<AttachInfo> for Info {
    fn from(of: AttachInfo) -> Info {
        Info {
            last_seq: of.last_seq,
            cols: of.cols,
            rows: of.rows,
            pid: of.pid,
            running: of.running,
            exit_code: of.exit_code,
            exit_signal: of.exit_signal,
            ghostty_snapshot: Bytes(of.ghostty_snapshot),
            ghostty_snapshot_format: of.ghostty_snapshot_format,
            ghostty_blocks: all(of.ghostty_blocks),
            ghostty_placements: all(of.ghostty_placements),
            ghostty_scrollback_truncated: of.ghostty_scrollback_truncated,
        }
    }
}

impl From<Info> for AttachInfo {
    fn from(of: Info) -> AttachInfo {
        AttachInfo {
            last_seq: of.last_seq,
            cols: of.cols,
            rows: of.rows,
            pid: of.pid,
            running: of.running,
            exit_code: of.exit_code,
            exit_signal: of.exit_signal,
            ghostty_snapshot: of.ghostty_snapshot.0,
            ghostty_snapshot_format: of.ghostty_snapshot_format,
            ghostty_blocks: all(of.ghostty_blocks),
            ghostty_placements: all(of.ghostty_placements),
            ghostty_scrollback_truncated: of.ghostty_scrollback_truncated,
        }
    }
}

fn frame(encoding: u8, head: &[u8], body: &[u8]) -> Vec<u8> {
    let length = u32::try_from(1 + head.len() + body.len()).unwrap_or(u32::MAX);
    let mut frame = length.to_be_bytes().to_vec();
    frame.push(encoding);
    frame.extend_from_slice(head);
    frame.extend_from_slice(body);
    frame
}

pub(super) fn encode_output_event(event: OutputEvent) -> Result<Vec<u8>, Error> {
    let mut said = Event {
        kind: event.kind().into(),
        seq: event.seq(),
        ..Event::default()
    };
    match event {
        OutputEvent::Output { data, seq } => {
            return Ok(frame(AS_OUTPUT, &seq.to_be_bytes(), &data));
        }
        OutputEvent::Desync { reason } => said.reason = reason,
        OutputEvent::Resize {
            cols,
            rows,
            xpixel,
            ypixel,
        } => {
            (said.cols, said.rows) = (cols, rows);
            (said.xpixel, said.ypixel) = (xpixel, ypixel);
        }
        OutputEvent::Placements { placements, .. } => said.placements = all(placements),
    }
    let said = golang::json(&said).map_err(|err| Error::new(err.to_string()))?;
    Ok(frame(AS_JSON, &[], said.as_bytes()))
}

/// The next event and the bytes that it took. No event for a kind that this build does not know.
pub(super) async fn read_output_event(
    from: &mut Lines,
) -> Result<(Option<OutputEvent>, usize), Error> {
    let length = u32::from_be_bytes(from.peek::<LENGTH_BYTES>().await?) as usize;
    if length < 1 {
        return Err(Error::new(format!(
            "bridge output frame length={length}, need at least 1"
        )));
    }
    let frame = from.exact(LENGTH_BYTES + length).await?;
    Ok((
        decode(frame[LENGTH_BYTES], &frame[LENGTH_BYTES + 1..])?,
        frame.len(),
    ))
}

pub(super) fn decode(encoding: u8, body: &[u8]) -> Result<Option<OutputEvent>, Error> {
    match encoding {
        AS_OUTPUT => {
            let Some((seq, data)) = body.split_first_chunk() else {
                return Err(Error::new(format!(
                    "bridge output sequence needs 4 bytes, received {}",
                    body.len()
                )));
            };
            let (seq, data) = (u32::from_be_bytes(*seq), data.to_vec());
            Ok(Some(OutputEvent::Output { data, seq }))
        }
        AS_JSON => {
            let said: Event = gojson::parse(body).map_err(|err| Error::new(err.to_string()))?;
            Ok(match said.kind.as_str() {
                "output" => Some(OutputEvent::Output {
                    data: said.data.0,
                    seq: said.seq,
                }),
                "desync" => Some(OutputEvent::Desync {
                    reason: said.reason,
                }),
                "resize" => Some(OutputEvent::Resize {
                    cols: said.cols,
                    rows: said.rows,
                    xpixel: said.xpixel,
                    ypixel: said.ypixel,
                }),
                "kitty_placements" => Some(OutputEvent::Placements {
                    seq: said.seq,
                    placements: all(said.placements),
                }),
                _ => None,
            })
        }
        other => Err(Error::new(format!(
            "unknown bridge output encoding {other}"
        ))),
    }
}
