use attn_rt::golang::tolerant_text;

use super::TYPE_JOURNAL;
use super::frontmatter::{self, Frontmatter};

/// A note, whose text can hold bytes that are not UTF-8.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Document {
    pub frontmatter: Option<Frontmatter>,
    pub body: Vec<u8>,
    raw_frontmatter: Vec<u8>,
}

const FENCE: &[u8] = b"---";

impl Document {
    pub fn parse(raw: &[u8]) -> Result<Document, String> {
        let Some((written, body)) = split(raw) else {
            return Ok(Document::without_frontmatter(raw));
        };
        let text = std::str::from_utf8(written);
        let frontmatter = if text.is_ok_and(|text| text.trim().is_empty()) {
            Frontmatter::new()
        } else {
            text.map_err(|err| err.to_string())
                .and_then(frontmatter::decode)
                .map_err(|err| format!("parse frontmatter: {err}"))?
        };
        Ok(Document {
            frontmatter: Some(frontmatter),
            body: body.to_vec(),
            raw_frontmatter: written.to_vec(),
        })
    }

    /// A note whose front matter cannot be read is all body.
    pub fn parse_permissive(raw: &[u8]) -> Document {
        Document::parse(raw).unwrap_or_else(|_| Document::without_frontmatter(raw))
    }

    fn without_frontmatter(raw: &[u8]) -> Document {
        Document {
            body: raw.to_vec(),
            ..Document::default()
        }
    }

    pub(super) fn new_journal(date: &str) -> Document {
        let kind = ("type".to_owned(), Some(TYPE_JOURNAL.to_owned()));
        Document {
            frontmatter: Some(Frontmatter::from([kind])),
            body: format!("# {date}\n").into_bytes(),
            raw_frontmatter: format!("type: {TYPE_JOURNAL}\n").into_bytes(),
        }
    }

    pub fn bytes(&self) -> Vec<u8> {
        if self.raw_frontmatter.is_empty() {
            return self.body.clone();
        }
        [
            FENCE,
            b"\n",
            &self.raw_frontmatter,
            FENCE,
            b"\n",
            &self.body,
        ]
        .concat()
    }

    fn text(&self, field: &str) -> &str {
        let fields = self.frontmatter.as_ref();
        fields
            .and_then(|fields| fields.get(field)?.as_deref())
            .unwrap_or_default()
    }

    pub fn kind(&self) -> &str {
        match self.text("type") {
            "" => self.text("kind"),
            kind => kind,
        }
    }

    pub fn title(&self) -> String {
        first_heading(&tolerant_text(&self.body))
    }

    pub fn summary(&self) -> &str {
        self.text("summary")
    }

    pub fn updated(&self) -> &str {
        self.text("updated")
    }
}

fn split(raw: &[u8]) -> Option<(&[u8], &[u8])> {
    let mut lines = raw.split_inclusive(|&b| b == b'\n');
    let is_fence = |line: &[u8]| {
        let line = line.strip_suffix(b"\n").unwrap_or(line);
        let end = line
            .iter()
            .rposition(|&b| b != b'\r')
            .map_or(0, |at| at + 1);
        &line[..end] == FENCE
    };
    let first = lines.next().filter(|line| line.ends_with(b"\n"))?;
    if !is_fence(first) {
        return None;
    }
    let mut at = first.len();
    for line in lines {
        if is_fence(line) {
            return Some((&raw[first.len()..at], &raw[at + line.len()..]));
        }
        at += line.len();
    }
    None
}

const BLANKS: [char; 2] = [' ', '\t'];

fn first_heading(body: &str) -> String {
    let mut fence = None;
    for line in body.split('\n') {
        let unindented = line.trim_start_matches(BLANKS);
        let marker = ['`', '~']
            .into_iter()
            .find(|&marker| unindented.starts_with(&marker.to_string().repeat(3)));
        if marker.is_some() {
            if fence.is_none() {
                fence = marker;
            } else if fence == marker {
                fence = None;
            }
        } else if fence.is_none()
            && let Some(title) = heading(line)
        {
            return title.trim().to_owned();
        }
    }
    String::new()
}

fn heading(line: &str) -> Option<&str> {
    let unindented = line.trim_start_matches(' ');
    let after = unindented.strip_prefix('#')?;
    if line.len() - unindented.len() > 3 || !after.starts_with(BLANKS) {
        return None;
    }
    let title = after.trim_matches(BLANKS);
    let without_closer = title.trim_end_matches('#');
    if without_closer.len() < title.len() && without_closer.ends_with(BLANKS) {
        return Some(without_closer);
    }
    Some(title)
}
