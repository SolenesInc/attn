use super::Subject;

const SEED: &str = "attn-seed:";
const SESSION: &str = "attn-session:";
const WRITTEN_SEED: &str = "attn://seed/";
const WRITTEN_SESSION: &str = "attn://session/";

pub(crate) fn href(target: &Subject) -> String {
    match target {
        Subject::Seed(id) => format!("{SEED}{id}"),
        Subject::Session(id) => format!("{SESSION}{id}"),
    }
}

pub(crate) fn subject(href: &str) -> Option<Subject> {
    let id = |prefix: &str| id_after(prefix, href);
    let seed = id(SEED).or_else(|| id(WRITTEN_SEED)).map(Subject::Seed);
    seed.or_else(|| {
        let session = id(SESSION).or_else(|| id(WRITTEN_SESSION));
        session.map(Subject::Session)
    })
}

pub(crate) fn id_after(prefix: &str, href: &str) -> Option<String> {
    let id = href.strip_prefix(prefix)?;
    let whole = id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-');
    (whole && !id.is_empty()).then(|| id.to_owned())
}
