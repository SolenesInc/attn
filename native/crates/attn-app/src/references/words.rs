use attn_term::links::Span;

const ID_BODY: &[u8] = attn_protocol::go_values::ID_ALPHABET.as_bytes();
const ID_BODY_LEN: usize = attn_protocol::go_values::ID_BODY_LEN as usize;
pub(crate) const SEED: &[u8] = b"s-";
pub(crate) const SESSION: &[u8] = attn_protocol::go_values::SESSION_SHORT_ID_PREFIX.as_bytes();
const HEX: &[u8] = b"xxxxxxxx";
const UUID: &[u8] = b"xxxxxxxx-xxxx-xxxx-xxxx-xxxxxxxxxxxx";

pub(crate) type Ends = Option<(char, char)>;

/// A cell holding more than one character: whether the first and the last belong to a word.
const CLUSTER_STARTS_AS_WORD: u8 = 1;
const CLUSTER_ENDS_AS_WORD: u8 = 2;

pub(crate) fn scanned(ends: Ends) -> u8 {
    let is_word = |c: char| c.is_ascii_alphanumeric() || c == '_';
    match ends {
        Some((first, last)) if first == last && first.is_ascii_graphic() => first as u8,
        Some((first, last)) => {
            let starts = u8::from(is_word(first)) * CLUSTER_STARTS_AS_WORD;
            starts | (u8::from(is_word(last)) * CLUSTER_ENDS_AS_WORD)
        }
        None => 0,
    }
}

fn in_word(cell: u8, cluster: u8) -> bool {
    match cell {
        0..=3 => cell & cluster != 0,
        cell => cell.is_ascii_alphanumeric() || cell == b'_',
    }
}

pub(crate) enum Word<'a> {
    Seed(&'a str),
    Short(&'a str),
    Uuid(&'a str),
    Hex(&'a str),
    Slug(&'a str),
}

/// Hands `each` the words of a line's `cells` shaped like ids or slugs, and learns whether it
/// names one: no letter, digit or underscore right before or after, nor a dash before a slug,
/// as in `--ff-only`. A slug no seed has gives way to the ids inside it, as in `fix-s-26nm2z`.
pub(crate) fn words(cells: &[u8], mut each: impl FnMut(Span, Word<'_>) -> bool) {
    let bounded = |end: usize| {
        cells
            .get(end)
            .is_none_or(|after| !in_word(*after, CLUSTER_STARTS_AS_WORD))
    };
    let mut i = 0;
    let mut inside = false;
    while i < cells.len() {
        let after_dash = i > 0 && cells[i - 1] == b'-';
        let id = (!inside)
            .then(|| id_at(&cells[i..]))
            .flatten()
            .filter(|id| bounded(i + id.len()));
        let id_len = id.as_ref().map_or(0, Word::len);
        let slug = (!inside && !after_dash)
            .then(|| slug_at(&cells[i..]))
            .flatten()
            .filter(|slug| slug.len() > id_len && bounded(i + slug.len()))
            .filter(|slug| {
                each(
                    Span {
                        start: i,
                        end: i + slug.len(),
                    },
                    Word::Slug(slug),
                )
            });
        let len = match (slug, id) {
            (Some(slug), _) => slug.len(),
            (None, Some(id)) => {
                let len = id.len();
                each(
                    Span {
                        start: i,
                        end: i + len,
                    },
                    id,
                );
                len
            }
            (None, None) => 1,
        };
        i += len;
        inside = in_word(cells[i - 1], CLUSTER_ENDS_AS_WORD);
    }
}

pub(super) fn id_at(cells: &[u8]) -> Option<Word<'_>> {
    let body = |prefix: &[u8]| {
        let len = prefix.len() + ID_BODY_LEN;
        let id = cells.get(..len)?;
        let body = id.strip_prefix(prefix)?;
        let whole = body.iter().all(|c| ID_BODY.contains(c));
        whole.then(|| std::str::from_utf8(id).ok()).flatten()
    };
    let hex = |shape: &[u8]| {
        let id = cells.get(..shape.len())?;
        let fits = id.iter().zip(shape).all(|(c, shape)| match shape {
            b'-' => *c == b'-',
            _ => matches!(c, b'0'..=b'9' | b'a'..=b'f'),
        });
        fits.then(|| std::str::from_utf8(id).ok()).flatten()
    };
    match cells.first()? {
        b's' => body(SEED).map(Word::Seed),
        b'0'..=b'9' | b'a'..=b'f' => match (body(SESSION), hex(UUID), hex(HEX)) {
            (Some(id), ..) => Some(Word::Short(id)),
            (_, Some(id), _) => Some(Word::Uuid(id)),
            (.., Some(id)) => Some(Word::Hex(id)),
            _ => None,
        },
        _ => None,
    }
}

impl Word<'_> {
    pub(super) fn text(&self) -> &str {
        let (Word::Seed(w) | Word::Short(w) | Word::Uuid(w) | Word::Hex(w) | Word::Slug(w)) = self;
        w
    }

    fn len(&self) -> usize {
        self.text().len()
    }
}

fn slug_at(cells: &[u8]) -> Option<&str> {
    let in_slug = |c: &u8| matches!(c, b'a'..=b'z' | b'0'..=b'9' | b'-');
    let len = cells.iter().take_while(|c| in_slug(c)).count();
    let run = std::str::from_utf8(&cells[..len]).ok()?;
    let shaped = run.contains('-') && run.split('-').all(|word| !word.is_empty());
    shaped.then_some(run)
}
