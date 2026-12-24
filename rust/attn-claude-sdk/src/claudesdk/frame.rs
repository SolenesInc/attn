use super::opt::{Obj, Raw, raw};

/// One frame the CLI wrote. raw is the line as the CLI wrote it, with invalid UTF-8 replaced the way the WHATWG
/// decoder replaces it, so a frame or field the port does not know reaches the caller unchanged.
#[derive(Debug, Clone)]
pub struct Message {
    pub raw: Raw,
    pub frame_type: String,
    pub subtype: String,
}

impl Message {
    pub fn kind(&self) -> String {
        if self.subtype.is_empty() {
            return self.frame_type.clone();
        }
        format!("{}/{}", self.frame_type, self.subtype)
    }
}

pub(crate) enum Frame {
    Skipped,
    Scalar,
    Message(Message),
}

/// Reads one stdout line the way the SDK's JSON.parse does: a line that is not JSON is skipped, a JSON value that is not
/// an object or an array fails the query, and anything else is a message.
pub(crate) fn read_frame(line: &[u8]) -> Frame {
    let Some(value) = raw(decode_utf8(line)) else {
        return Frame::Skipped;
    };
    let text = value.get();
    let object = text.starts_with('{');
    if !object && !text.starts_with('[') {
        return Frame::Scalar;
    }
    let head = if object {
        Obj::lossy(text)
    } else {
        Obj::lossy("{}")
    };
    let (frame_type, subtype) = (head.text("type"), head.text("subtype"));
    Frame::Message(Message {
        raw: value,
        frame_type,
        subtype,
    })
}

/// Replaces each maximal subpart of an invalid UTF-8 sequence with one U+FFFD, as the WHATWG decoder and so the SDK do.
pub fn decode_utf8(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}
