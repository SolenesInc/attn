use super::Subject;
use super::words::{Word, id_at};

const SEED: &str = "attn-seed:";
const SESSION: &str = "attn-session:";
const WRITTEN_SEED: &str = "attn://seed/";
const WRITTEN_SESSION: &str = "attn://session/";
/// The same destinations as a terminal program can write them, which link only to `http`.
const LOCAL_SEED: &str = "http://attn.localhost/#seed/";
const LOCAL_SESSION: &str = "http://attn.localhost/#session/";

pub(crate) fn href(target: &Subject) -> String {
    match target {
        Subject::Seed(id) => format!("{SEED}{id}"),
        Subject::Session(id) => format!("{SESSION}{id}"),
    }
}

/// Whether `href` is how attn itself links an id it found, which no text is written with.
pub(super) fn is_found(href: &str) -> bool {
    href.starts_with(SEED) || href.starts_with(SESSION)
}

pub(crate) fn subject(href: &str) -> Option<Subject> {
    let id = |prefix: &str| id_after(prefix, href);
    let seed = id(SEED).or_else(|| id(WRITTEN_SEED)).map(Subject::Seed);
    let session = || {
        let session = id(SESSION).or_else(|| id(WRITTEN_SESSION));
        session.map(Subject::Session)
    };
    seed.or_else(session).or_else(|| local(href))
}

fn local(href: &str) -> Option<Subject> {
    let whole = |prefix: &str| {
        let id = href.strip_prefix(prefix)?;
        id_at(id.as_bytes()).filter(|word| word.text() == id)
    };
    match (whole(LOCAL_SEED), whole(LOCAL_SESSION)) {
        (Some(Word::Seed(id)), _) => Some(Subject::Seed(id.to_owned())),
        (_, Some(Word::Uuid(id))) => Some(Subject::Session(id.to_owned())),
        _ => None,
    }
}

pub(crate) fn id_after(prefix: &str, href: &str) -> Option<String> {
    let id = href.strip_prefix(prefix)?;
    let whole = id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-');
    (whole && !id.is_empty()).then(|| id.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_link_names_a_seed_or_a_session_only_in_the_forms_attn_writes() {
        const FULL: &str = "3f9a2c4e-8b1d-4c6e-9a7f-2d5e8c1b4a6f";
        let seed = || Some(Subject::Seed("s-8yn82w".to_owned()));
        let session = || Some(Subject::Session(FULL.to_owned()));
        let cases = [
            ("attn://seed/s-8yn82w", seed()),
            (&format!("attn://session/{FULL}"), session()),
            ("http://attn.localhost/#seed/s-8yn82w", seed()),
            (&format!("http://attn.localhost/#session/{FULL}"), session()),
            ("http://attn.localhost/#seed/s-8yn82", None),
            ("http://attn.localhost/#seed/s-8yn82w/files", None),
            ("http://attn.localhost/#seed/s-8yn82w?tab=log", None),
            ("http://attn.localhost/#seed/s-8yn82w#log", None),
            ("http://attn.localhost/#seed/fix-login", None),
            ("http://attn.localhost/#seed/", None),
            ("http://attn.localhost/#session/ag-7yd2rk", None),
            ("http://attn.localhost/#session/3f9a2c4e", None),
            (&format!("http://attn.localhost/#session/{FULL}0"), None),
            (&format!("http://attn.localhost/#seed/{FULL}"), None),
            ("http://attn.localhost/#session/s-8yn82w", None),
            ("http://attn.localhost/#bot/b-4m2k8p", None),
            ("http://attn.localhost/#artifact/art-7k3f9m", None),
            ("http://attn.localhost/#L12", None),
            ("http://attn.localhost/", None),
            ("http://attn.localhost/seed/s-8yn82w", None),
            ("http://attn.localhost#seed/s-8yn82w", None),
            ("http://attn.localhost/x#seed/s-8yn82w", None),
            ("http://attn.localhost/?q=1#seed/s-8yn82w", None),
            ("http://attn.localhost:80/#seed/s-8yn82w", None),
            ("http://attn.localhost:4300/#seed/s-8yn82w", None),
            ("https://attn.localhost/#seed/s-8yn82w", None),
            ("http://localhost/#seed/s-8yn82w", None),
            ("http://attn.localhost.example.com/#seed/s-8yn82w", None),
            ("http://me@attn.localhost/#seed/s-8yn82w", None),
            ("http://example.com/#seed/s-8yn82w", None),
            ("attn://seed/s-8yn82w/files", None),
            ("attn://seed/s-8yn82w#c1", None),
            ("attn://seed/", None),
            ("attn://bot/b-4m2k8p", None),
            ("s-8yn82w", None),
        ];
        for (href, named) in cases {
            assert_eq!(subject(href), named, "{href}");
        }
    }
}
