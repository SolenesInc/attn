pub(crate) const OPEN: u8 = 1;
pub(crate) const ACCEPT: u8 = 2;
pub(crate) const REJECT: u8 = 3;
pub(crate) const DATA: u8 = 4;
pub(crate) const CONSUMED: u8 = 5;
pub(crate) const END_OF_INPUT: u8 = 6;
pub(crate) const CLOSE: u8 = 7;
pub(crate) const REQUEST: u8 = 8;
pub(crate) const REPLY: u8 = 9;

pub(crate) enum Frame<'a> {
    Open {
        id: u64,
        kind: &'a str,
        header: &'a [u8],
    },
    Accept {
        id: u64,
    },
    Reject {
        id: u64,
        reason: u8,
        message: &'a str,
    },
    Data {
        id: u64,
        data: &'a [u8],
    },
    Consumed {
        id: u64,
        n: u32,
    },
    EndOfInput {
        id: u64,
    },
    Close {
        id: u64,
    },
    Request {
        id: u64,
        name: &'a str,
        want_reply: bool,
        payload: &'a [u8],
    },
    Reply {
        id: u64,
        ok: bool,
    },
}

pub(crate) fn put(out: &mut Vec<u8>, tag: u8, id: u64, body: impl FnOnce(&mut Vec<u8>)) {
    let start = out.len();
    out.extend_from_slice(&[0; 4]);
    out.push(tag);
    out.extend_from_slice(&id.to_le_bytes());
    body(out);
    let len = (out.len() - start - 4) as u32;
    out[start..start + 4].copy_from_slice(&len.to_le_bytes());
}

pub(crate) fn put_bytes(out: &mut Vec<u8>, bytes: &[u8]) {
    out.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
    out.extend_from_slice(bytes);
}

pub(crate) enum Next<'a> {
    Frame(Frame<'a>, usize),
    Partial,
}

pub(crate) fn next(buf: &[u8], max: usize) -> Result<Next<'_>, String> {
    let Some(prefix) = buf.get(..4) else {
        return Ok(Next::Partial);
    };
    let len = u32::from_le_bytes(prefix.try_into().unwrap()) as usize;
    if len > max {
        return Err(format!(
            "a frame of {len} bytes, past the {max} a frame may hold"
        ));
    }
    let Some(body) = buf.get(4..4 + len) else {
        return Ok(Next::Partial);
    };
    let mut r = Cursor(body);
    let tag = r.u8()?;
    let id = r.u64()?;
    let frame = match tag {
        OPEN => Frame::Open {
            id,
            kind: r.str()?,
            header: r.bytes()?,
        },
        ACCEPT => Frame::Accept { id },
        REJECT => Frame::Reject {
            id,
            reason: r.u8()?,
            message: r.str()?,
        },
        DATA => Frame::Data {
            id,
            data: r.bytes()?,
        },
        CONSUMED => Frame::Consumed { id, n: r.u32()? },
        END_OF_INPUT => Frame::EndOfInput { id },
        CLOSE => Frame::Close { id },
        REQUEST => Frame::Request {
            id,
            name: r.str()?,
            want_reply: r.bool()?,
            payload: r.bytes()?,
        },
        REPLY => Frame::Reply { id, ok: r.bool()? },
        other => return Err(format!("a frame of unknown kind {other}")),
    };
    if !r.0.is_empty() {
        return Err(format!("{} bytes after a frame of kind {tag}", r.0.len()));
    }
    Ok(Next::Frame(frame, 4 + len))
}

struct Cursor<'a>(&'a [u8]);

impl<'a> Cursor<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], String> {
        if self.0.len() < n {
            return Err(format!(
                "a frame cut short: {n} bytes wanted, {} left",
                self.0.len()
            ));
        }
        let (head, rest) = self.0.split_at(n);
        self.0 = rest;
        Ok(head)
    }

    fn u8(&mut self) -> Result<u8, String> {
        Ok(self.take(1)?[0])
    }

    fn bool(&mut self) -> Result<bool, String> {
        match self.u8()? {
            0 => Ok(false),
            1 => Ok(true),
            other => Err(format!("a flag of {other}")),
        }
    }

    fn u32(&mut self) -> Result<u32, String> {
        Ok(u32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }

    fn u64(&mut self) -> Result<u64, String> {
        Ok(u64::from_le_bytes(self.take(8)?.try_into().unwrap()))
    }

    fn bytes(&mut self) -> Result<&'a [u8], String> {
        let n = self.u32()? as usize;
        self.take(n)
    }

    fn str(&mut self) -> Result<&'a str, String> {
        std::str::from_utf8(self.bytes()?).map_err(|_| "a name that is not UTF-8".to_string())
    }
}
