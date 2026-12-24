use attn_protocol::go_values::{
    BINARY_FRAME_CHAT_ROWS, BINARY_FRAME_COURIER, BINARY_FRAME_KITTY_IMAGE, BINARY_FRAME_PTY_OUTPUT,
};

pub const FRAME_PTY_OUTPUT: u8 = BINARY_FRAME_PTY_OUTPUT as u8;
pub const FRAME_KITTY_IMAGE: u8 = BINARY_FRAME_KITTY_IMAGE as u8;
pub const FRAME_COURIER: u8 = BINARY_FRAME_COURIER as u8;
pub const FRAME_CHAT_ROWS: u8 = BINARY_FRAME_CHAT_ROWS as u8;
pub const FRAME_PART: u8 = 5;
pub const FRAME_FILE_CHUNK: u8 = 6;

pub const HOME_GATEWAY_PARTS_API: i64 = 29;

/// The longest id a frame carries: its length is one byte.
pub const MAX_FRAME_ID: usize = 255;

const PTY_HEADER: usize = 1 + 1 + 4;
const KITTY_HEADER: usize = 1 + 1 + 4 + 8 + 4 + 4 + 1;
const COURIER_HEADER: usize = 1 + 1 + 4 + 1;
const COURIER_FRESH: u8 = 1;

const KITTY_FORMATS: [&str; 4] = ["rgb", "rgba", "gray_alpha", "gray"];

pub fn kitty_image_format_name(code: u8) -> Option<&'static str> {
    KITTY_FORMATS.get(usize::from(code)).copied()
}

pub fn kitty_image_format_names() -> &'static [&'static str] {
    &KITTY_FORMATS
}

pub fn pty_output_frame_header_bytes(terminal_id: &str) -> usize {
    PTY_HEADER + terminal_id.len()
}

/// A frame that starts with its type and an id, with room for what follows.
fn started(frame_type: u8, id: &str, more: usize) -> Vec<u8> {
    let mut frame = Vec::with_capacity(2 + id.len() + more);
    frame.push(frame_type);
    frame.push(u8::try_from(id.len()).expect("the caller checked the id's length"));
    frame.extend(id.as_bytes());
    frame
}

fn check_id(what: &str, id: &str) -> Result<(), String> {
    if id.is_empty() || id.len() > MAX_FRAME_ID {
        return Err(format!(
            "{what} id length {} out of range [1,{MAX_FRAME_ID}]",
            id.len()
        ));
    }
    Ok(())
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

fn number<const N: usize>(frame: &[u8], at: usize) -> [u8; N] {
    let bytes = &frame[at..at + N];
    bytes.try_into().expect("the slice has the array's length")
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KittyImageFrame<'a> {
    pub terminal_id: String,
    pub image_id: u32,
    pub generation: u64,
    pub width: u32,
    pub height: u32,
    pub format: u8,
    pub pixels: &'a [u8],
}

impl<'a> KittyImageFrame<'a> {
    pub fn encode(&self) -> Result<Vec<u8>, String> {
        check_id("terminal", &self.terminal_id)?;
        check_format(self.format)?;
        if self.pixels.is_empty() {
            return Err(format!(
                "kitty image {} carries no pixels for its {}x{} header",
                self.image_id, self.width, self.height
            ));
        }
        let more = KITTY_HEADER + self.pixels.len();
        let mut frame = started(FRAME_KITTY_IMAGE, &self.terminal_id, more);
        frame.extend(self.image_id.to_be_bytes());
        frame.extend(self.generation.to_be_bytes());
        frame.extend(self.width.to_be_bytes());
        frame.extend(self.height.to_be_bytes());
        frame.push(self.format);
        frame.extend(self.pixels);
        Ok(frame)
    }

    pub fn decode(frame: &'a [u8]) -> Result<KittyImageFrame<'a>, String> {
        let id = decoded_id(frame, FRAME_KITTY_IMAGE, KITTY_HEADER, KITTY_HEADER + 1)?;
        let at = 2 + id.len();
        let format = frame[at + 20];
        check_format(format)?;
        Ok(KittyImageFrame {
            terminal_id: text(id),
            image_id: u32::from_be_bytes(number(frame, at)),
            generation: u64::from_be_bytes(number(frame, at + 4)),
            width: u32::from_be_bytes(number(frame, at + 12)),
            height: u32::from_be_bytes(number(frame, at + 16)),
            format,
            pixels: &frame[at + 21..],
        })
    }
}

fn check_format(code: u8) -> Result<(), String> {
    match kitty_image_format_name(code) {
        Some(_) => Ok(()),
        None => Err(format!("unknown kitty image format code {code}")),
    }
}

/// The id of a terminal's frame, which holds at least `least` bytes besides the id.
fn decoded_id(frame: &[u8], frame_type: u8, header: usize, least: usize) -> Result<&[u8], String> {
    if frame.len() < header + 1 {
        return Err(format!("frame too short: {} bytes", frame.len()));
    }
    if frame[0] != frame_type {
        return Err(format!("unknown binary frame type 0x{:02x}", frame[0]));
    }
    let length = usize::from(frame[1]);
    if length == 0 || frame.len() < least + length {
        return Err(format!(
            "frame too short for id length {length}: {} bytes",
            frame.len()
        ));
    }
    Ok(&frame[2..2 + length])
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PtyOutputFrame<'a> {
    pub terminal_id: String,
    pub seq: u32,
    pub data: &'a [u8],
}

pub fn encode_pty_output_frame(
    terminal_id: &str,
    seq: u32,
    data: &[u8],
) -> Result<Vec<u8>, String> {
    check_id("terminal", terminal_id)?;
    let mut frame = started(FRAME_PTY_OUTPUT, terminal_id, 4 + data.len());
    frame.extend(seq.to_be_bytes());
    frame.extend(data);
    Ok(frame)
}

pub fn decode_pty_output_frame(frame: &[u8]) -> Result<PtyOutputFrame<'_>, String> {
    let id = decoded_id(frame, FRAME_PTY_OUTPUT, PTY_HEADER, PTY_HEADER)?;
    let at = 2 + id.len();
    Ok(PtyOutputFrame {
        terminal_id: text(id),
        seq: u32::from_be_bytes(number(frame, at)),
        data: &frame[at + 4..],
    })
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CourierFrame<'a> {
    pub courier: String,
    pub n: u32,
    pub fresh: bool,
    pub load: &'a [u8],
}

impl<'a> CourierFrame<'a> {
    pub fn encode(&self) -> Result<Vec<u8>, String> {
        check_id("courier", &self.courier)?;
        let mut frame = started(FRAME_COURIER, &self.courier, 5 + self.load.len());
        frame.extend(self.n.to_be_bytes());
        frame.push(if self.fresh { COURIER_FRESH } else { 0 });
        frame.extend(self.load);
        Ok(frame)
    }

    pub fn decode(frame: &'a [u8]) -> Result<CourierFrame<'a>, String> {
        if frame.len() < COURIER_HEADER + 1 || frame[0] != FRAME_COURIER {
            return Err(format!("not a courier frame: {} bytes", frame.len()));
        }
        let length = usize::from(frame[1]);
        if length == 0 || frame.len() < COURIER_HEADER + length {
            return Err(format!(
                "courier frame too short for id length {length}: {} bytes",
                frame.len()
            ));
        }
        let at = 2 + length;
        Ok(CourierFrame {
            courier: text(&frame[2..at]),
            n: u32::from_be_bytes(number(frame, at)),
            fresh: frame[at + 4] & COURIER_FRESH != 0,
            load: &frame[at + 5..],
        })
    }
}

/// A frame that answers a request: a chunk of a file, or a page of a chat's rows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RequestFrame<'a> {
    pub request_id: String,
    pub body: &'a [u8],
}

impl<'a> RequestFrame<'a> {
    pub fn encode(&self, frame_type: u8) -> Result<Vec<u8>, String> {
        if self.request_id.len() > MAX_FRAME_ID {
            return Err(format!(
                "request id length {} past {MAX_FRAME_ID}",
                self.request_id.len()
            ));
        }
        let mut frame = started(frame_type, &self.request_id, self.body.len());
        frame.extend(self.body);
        Ok(frame)
    }

    pub fn decode(frame_type: u8, frame: &'a [u8]) -> Result<RequestFrame<'a>, String> {
        let end = frame.get(1).map_or(2, |length| 2 + usize::from(*length));
        if frame.len() < end || frame[0] != frame_type {
            return Err(format!(
                "not a frame of type {frame_type:#04x}: {} bytes",
                frame.len()
            ));
        }
        Ok(RequestFrame {
            request_id: text(&frame[2..end]),
            body: &frame[end..],
        })
    }
}
