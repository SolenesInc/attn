use std::collections::HashMap;

use flate2::{Compress, Compression, FlushCompress, Status};
use serde_json::Value;

const COURIER_FRAME: u8 = 0x03;
const CHAT_ROWS_FRAME: u8 = 0x04;

/// The owner's end of each courier, as `internal/courier` keeps it: one deflate stream per
/// courier from its last fresh message on, and each message as it went out, for a resume to send
/// again.
#[derive(Default)]
pub(crate) struct Owners(HashMap<String, Owner>);

struct Owner {
    stream: Compress,
    made: HashMap<i64, Vec<u8>>,
}

impl Owners {
    pub(crate) fn make(&mut self, courier: &str, n: i64, fresh: bool, load: &Value) -> Vec<u8> {
        let owner = self.0.entry(courier.into()).or_insert_with(|| Owner {
            stream: Compress::new(Compression::new(7), false),
            made: HashMap::new(),
        });
        if fresh {
            owner.stream.reset();
        }
        let deflated = deflate(
            &mut owner.stream,
            &serde_json::to_vec(load).unwrap(),
            FlushCompress::Sync,
        );
        let mut frame = framed(COURIER_FRAME, courier);
        frame.extend_from_slice(
            &u32::try_from(n)
                .expect("a courier number fits 32 bits")
                .to_be_bytes(),
        );
        frame.push(u8::from(fresh));
        frame.extend_from_slice(&deflated);
        owner.made.insert(n, frame.clone());
        frame
    }

    pub(crate) fn made(&self, courier: &str, n: i64) -> Vec<u8> {
        self.0
            .get(courier)
            .and_then(|owner| owner.made.get(&n))
            .unwrap_or_else(|| panic!("courier {courier} never made message {n}"))
            .clone()
    }
}

/// A `chat_rows` page as the daemon answers a read: deflated whole, in its own frame.
pub(crate) fn rows_frame(request: &Value, page: &Value) -> Vec<u8> {
    let mut frame = framed(
        CHAT_ROWS_FRAME,
        request["request_id"].as_str().unwrap_or_default(),
    );
    let mut stream = Compress::new(Compression::new(7), false);
    frame.extend_from_slice(&deflate(
        &mut stream,
        &serde_json::to_vec(page).unwrap(),
        FlushCompress::Finish,
    ));
    frame
}

fn framed(kind: u8, id: &str) -> Vec<u8> {
    let mut frame = vec![
        kind,
        u8::try_from(id.len()).expect("a frame id fits 255 bytes"),
    ];
    frame.extend_from_slice(id.as_bytes());
    frame
}

fn deflate(stream: &mut Compress, mut plain: &[u8], flush: FlushCompress) -> Vec<u8> {
    let mut out = Vec::with_capacity(plain.len() / 2 + 64);
    loop {
        if out.capacity() == out.len() {
            out.reserve(out.len().max(64));
        }
        let before = stream.total_in();
        let status = stream
            .compress_vec(plain, &mut out, flush)
            .expect("deflate takes any bytes");
        plain = &plain[usize::try_from(stream.total_in() - before).unwrap()..];
        let done = match flush {
            FlushCompress::Finish => status == Status::StreamEnd,
            _ => plain.is_empty() && out.len() < out.capacity(),
        };
        if done {
            return out;
        }
    }
}
