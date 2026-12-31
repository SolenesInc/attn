/// A binary frame from the daemon, laid out as `internal/protocol/binaryframe.go` writes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Frame {
    PtyOutput {
        terminal: String,
        seq: u32,
        data: Vec<u8>,
    },
    KittyImage {
        terminal: String,
        image: u32,
        generation: u64,
        width: u32,
        height: u32,
        format: KittyFormat,
        pixels: Vec<u8>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KittyFormat {
    Rgb,
    Rgba,
    GrayAlpha,
    Gray,
}

const PTY_OUTPUT: u8 = attn_protocol::go_values::BINARY_FRAME_PTY_OUTPUT as u8;
const KITTY_IMAGE: u8 = attn_protocol::go_values::BINARY_FRAME_KITTY_IMAGE as u8;
const COURIER: u8 = attn_protocol::go_values::BINARY_FRAME_COURIER as u8;
const CHAT_ROWS: u8 = attn_protocol::go_values::BINARY_FRAME_CHAT_ROWS as u8;
const KITTY_FORMAT_RGB: u8 = attn_protocol::go_values::KITTY_IMAGE_FORMAT_RGB as u8;
const KITTY_FORMAT_RGBA: u8 = attn_protocol::go_values::KITTY_IMAGE_FORMAT_RGBA as u8;
const KITTY_FORMAT_GRAY_ALPHA: u8 = attn_protocol::go_values::KITTY_IMAGE_FORMAT_GRAY_ALPHA as u8;
const KITTY_FORMAT_GRAY: u8 = attn_protocol::go_values::KITTY_IMAGE_FORMAT_GRAY as u8;
const KITTY_FIELDS: usize = 4 + 8 + 4 + 4 + 1;

impl Frame {
    /// Why a frame cannot be read, so the caller can log what it dropped.
    pub fn decode(bytes: &[u8]) -> Result<Frame, String> {
        let (&kind, rest) = bytes.split_first().ok_or("an empty binary frame")?;
        let (&id_len, rest) = rest
            .split_first()
            .ok_or("a binary frame without a terminal id")?;
        let id_len = usize::from(id_len);
        if id_len == 0 || rest.len() < id_len {
            return Err(format!(
                "a binary frame of {} bytes whose terminal id needs {id_len}",
                bytes.len()
            ));
        }
        let terminal = String::from_utf8(rest[..id_len].to_vec())
            .map_err(|_| "a terminal id that is not UTF-8")?;
        let rest = &rest[id_len..];
        match kind {
            PTY_OUTPUT => {
                let (seq, data) = rest
                    .split_first_chunk::<4>()
                    .ok_or("a PTY frame without its sequence number")?;
                if data.is_empty() {
                    return Err("a PTY frame without output".into());
                }
                Ok(Frame::PtyOutput {
                    terminal,
                    seq: u32::from_be_bytes(*seq),
                    data: data.to_vec(),
                })
            }
            KITTY_IMAGE => {
                let (header, pixels) = rest
                    .split_first_chunk::<KITTY_FIELDS>()
                    .filter(|(_, pixels)| !pixels.is_empty())
                    .ok_or_else(|| {
                        format!(
                            "a kitty image frame of {} bytes, too short for its header and pixels",
                            bytes.len()
                        )
                    })?;
                let be32 = |at: usize| {
                    u32::from_be_bytes([header[at], header[at + 1], header[at + 2], header[at + 3]])
                };
                let format = match header[20] {
                    KITTY_FORMAT_RGB => KittyFormat::Rgb,
                    KITTY_FORMAT_RGBA => KittyFormat::Rgba,
                    KITTY_FORMAT_GRAY_ALPHA => KittyFormat::GrayAlpha,
                    KITTY_FORMAT_GRAY => KittyFormat::Gray,
                    code => return Err(format!("a kitty image with unknown pixel format {code}")),
                };
                Ok(Frame::KittyImage {
                    terminal,
                    image: be32(0),
                    generation: u64::from_be_bytes([
                        header[4], header[5], header[6], header[7], header[8], header[9],
                        header[10], header[11],
                    ]),
                    width: be32(12),
                    height: be32(16),
                    format,
                    pixels: pixels.to_vec(),
                })
            }
            other => Err(format!("a binary frame of unknown type 0x{other:02x}")),
        }
    }
}

/// A binary frame of a chat: a courier's message, or the answer to a read of the chat's rows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ChatFrame {
    Courier {
        courier: String,
        n: i64,
        fresh: bool,
        deflated: Vec<u8>,
    },
    Rows {
        request: String,
        deflated: Vec<u8>,
    },
}

impl ChatFrame {
    /// `None` for a frame of another kind.
    pub(crate) fn decode(bytes: &[u8]) -> Option<Result<ChatFrame, String>> {
        let (&kind, rest) = bytes.split_first()?;
        if kind != COURIER && kind != CHAT_ROWS {
            return None;
        }
        Some(Self::decode_chat(kind, rest))
    }

    fn decode_chat(kind: u8, rest: &[u8]) -> Result<ChatFrame, String> {
        let (&id_len, rest) = rest.split_first().ok_or("a chat frame without its id")?;
        let id_len = usize::from(id_len);
        if rest.len() < id_len {
            return Err(format!("a chat frame too short for its {id_len}-byte id"));
        }
        let (id, rest) = rest.split_at(id_len);
        let id = String::from_utf8(id.to_vec()).map_err(|_| "a chat frame id that is not UTF-8")?;
        if kind == CHAT_ROWS {
            return Ok(ChatFrame::Rows {
                request: id,
                deflated: rest.to_vec(),
            });
        }
        let (n, rest) = rest
            .split_first_chunk::<4>()
            .ok_or("a courier frame without its number")?;
        let (&flags, deflated) = rest
            .split_first()
            .ok_or("a courier frame without its flags")?;
        Ok(ChatFrame::Courier {
            courier: id,
            n: i64::from(u32::from_be_bytes(*n)),
            fresh: flags & 1 != 0,
            deflated: deflated.to_vec(),
        })
    }
}
