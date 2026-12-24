use flate2::{Compress, Compression, Decompress, FlushCompress, FlushDecompress, Status};

const DEFLATE_LEVEL: u32 = 7;

// How much of a courier's own earlier loads a message refers back to. 32 KB packs the three recorded runs within 1.5% of 8 KB
// and costs up to twice the time a message (s-sww7cy, with Go's compressor).
const DEFLATE_WINDOW: usize = 8 << 10;

/// A deflate stream refers back at most this far into what it inflated.
const INFLATE_WINDOW: usize = 32 << 10;

const FINAL_BLOCK: [u8; 5] = [0x01, 0x00, 0x00, 0xff, 0xff];

/// A whole stream.
pub fn deflate(load: &[u8]) -> Vec<u8> {
    packed(&[], load, FlushCompress::Finish)
}

fn packed(window: &[u8], load: &[u8], flush: FlushCompress) -> Vec<u8> {
    let mut packer = Compress::new(Compression::new(DEFLATE_LEVEL), false);
    if !window.is_empty() {
        packer
            .set_dictionary(window)
            .unwrap_or_else(|err| panic!("deflate after {} bytes: {err}", window.len()));
    }
    let mut out = Vec::with_capacity(load.len() / 2 + 64);
    loop {
        let read = packer.total_in() as usize;
        let status = packer
            .compress_vec(&load[read..], &mut out, flush)
            .unwrap_or_else(|err| panic!("deflate {} bytes: {err}", load.len()));
        if status == Status::StreamEnd || out.len() < out.capacity() {
            return out;
        }
        out.reserve(out.capacity());
    }
}

fn keep_last(window: &mut Vec<u8>, load: &[u8], most: usize) {
    window.extend_from_slice(load);
    window.drain(..window.len().saturating_sub(most));
}

/// Packs each load after the ones before it, up to a boundary where a reader can stop.
#[derive(Default)]
pub struct Deflater {
    window: Vec<u8>,
}

impl Deflater {
    pub fn deflate(&mut self, load: &[u8], fresh: bool) -> Vec<u8> {
        if fresh {
            self.window.clear();
        }
        let deflated = packed(&self.window, load, FlushCompress::Sync);
        keep_last(&mut self.window, load, DEFLATE_WINDOW);
        deflated
    }
}

/// The other side of a courier's messages.
#[derive(Default)]
pub struct Inflater {
    window: Vec<u8>,
}

impl Inflater {
    pub fn inflate(&mut self, deflated: &[u8], fresh: bool) -> Result<Vec<u8>, String> {
        if fresh {
            self.window.clear();
        }
        let load = unpacked(&self.window, &[deflated, &FINAL_BLOCK].concat())?;
        keep_last(&mut self.window, &load, INFLATE_WINDOW);
        Ok(load)
    }
}

pub fn inflate(deflated: &[u8]) -> Result<Vec<u8>, String> {
    unpacked(&[], deflated)
}

fn unpacked(window: &[u8], deflated: &[u8]) -> Result<Vec<u8>, String> {
    let mut unpacker = Decompress::new(false);
    if !window.is_empty() {
        unpacker
            .set_dictionary(window)
            .map_err(|err| err.to_string())?;
    }
    let mut out = Vec::with_capacity(deflated.len() * 4 + 64);
    loop {
        let read = unpacker.total_in() as usize;
        let status = unpacker
            .decompress_vec(&deflated[read..], &mut out, FlushDecompress::None)
            .map_err(|err| err.to_string())?;
        if status == Status::StreamEnd {
            return Ok(out);
        }
        if out.len() < out.capacity() {
            return Err("unexpected EOF".into());
        }
        out.reserve(out.capacity());
    }
}
