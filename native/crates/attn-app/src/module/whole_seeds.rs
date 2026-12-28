//! What a module's screen reads of one seed with `read.seed`.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::path::Path;

use attn_client::{Facts, Garden, TileKey};
use attn_protocol::{
    ActorView, SeedCheck, SeedDocument, SeedDocumentGetMessage, SeedDocumentGetResultMessage,
    SeedLinkedDocument,
};
use attn_tile::{Data, SeedAsk};
use rune::Tx;

use super::app_data::wait_of;
use super::found_seeds::fields_of;
use crate::State;
use crate::garden::model::{SessionNames, author, session_names, tender_of};
use crate::requests::Answer;

/// What the app knows of an ask that a screen made with `read.seed`.
#[derive(Default)]
struct Asked {
    /// The request that waits for its answer.
    request: Option<String>,
    /// The whole garden and the change to it that the app last looked at for this ask.
    garden_at: Option<(u64, u64)>,
    /// The seeds that the answer holds.
    shows: BTreeSet<String>,
    found: Option<Data>,
}

#[derive(Default)]
pub(super) struct WholeSeeds {
    asked: BTreeMap<SeedAsk, Asked>,
    pub(super) moved: bool,
}

impl WholeSeeds {
    /// Each answer, by the key of its ask.
    pub(super) fn slice(&self) -> BTreeMap<String, Data> {
        (self.asked.iter())
            .filter_map(|(ask, asked)| Some((ask.key(), asked.found.clone()?)))
            .collect()
    }

    /// Lets each ask be made again on a new connection.
    pub(super) fn reconnected(&mut self) {
        for asked in self.asked.values_mut() {
            asked.request = None;
            asked.garden_at = None;
        }
    }
}

impl Asked {
    /// Whether the garden changed for this ask since the last look at it.
    fn look_at(&mut self, id: &str, garden: &Garden) -> bool {
        let now = (garden.full_push, garden.revision);
        let Some((whole, change)) = self.garden_at.replace(now) else {
            return true;
        };
        if (whole, change) == now {
            return false;
        }
        let holds_or_joins = |touched: &str| {
            touched == id
                || self.shows.contains(touched)
                || (garden.seeds.iter())
                    .find(|seed| seed.id == touched)
                    .is_none_or(|seed| seed.edges.iter().any(|edge| edge.to == id))
        };
        let mut since = garden.touched.iter().filter(|(_, at)| **at > change);
        garden.full_push != whole || since.any(|(touched, _)| holds_or_joins(touched))
    }
}

/// Asks the home for each seed that the screens in `seen` read, once for each ask and again once something
/// happened to that seed or one that its answer holds. An ask waits for its answer before it is made again.
pub(crate) fn ask_whole_seeds(state: &mut State, seen: &HashSet<TileKey>, tx: &mut Tx) {
    let wanted = state.scripts.whole_seeds_wanted();
    if wanted.is_empty() && state.modules.whole_seeds.asked.is_empty() {
        return;
    }
    let mut keep = BTreeSet::new();
    let mut looked_at = BTreeSet::new();
    for (screen, wanted) in wanted {
        if seen.contains(&screen) {
            looked_at.extend(wanted.asked.iter().cloned());
        }
        keep.extend(wanted.asked);
        keep.extend(wanted.given);
    }
    let known = &mut state.modules.whole_seeds;
    let before = known.asked.len();
    known.asked.retain(|ask, _| keep.contains(ask));
    known.moved |= known.asked.len() != before;
    for ask in looked_at {
        let garden = &state.facts.garden;
        let asked = state.modules.whole_seeds.asked.entry(ask.clone());
        let asked = asked.or_default();
        if asked.request.is_some() || !asked.look_at(&ask.id, garden) {
            continue;
        }
        let request = state.next_request_id();
        if let Some(asked) = state.modules.whole_seeds.asked.get_mut(&ask) {
            asked.request = Some(request.clone());
        }
        let command = SeedDocumentGetMessage {
            request_id: request.clone(),
            seed_id: ask.id.clone(),
            notes_limit: Some(ask.notes),
            ..SeedDocumentGetMessage::new()
        };
        state.ask_as(
            request.clone(),
            &command,
            move |state, answer, _| answered(state, &ask, &request, answer),
            tx,
        );
    }
}

fn answered(state: &mut State, ask: &SeedAsk, request: &str, answer: Answer) {
    let known = &mut state.modules.whole_seeds;
    let asked = known.asked.get_mut(ask);
    let Some(asked) = asked.filter(|asked| asked.request.as_deref() == Some(request)) else {
        return;
    };
    asked.request = None;
    known.moved = true;
    let reply = answer.parse::<SeedDocumentGetResultMessage>();
    if reply.is_none() && asked.found.is_some() {
        return;
    }
    let refused = reply.as_ref().and_then(|reply| reply.error.clone());
    let document = (reply.filter(|reply| reply.success)).and_then(|reply| reply.document);
    asked.shows = document.as_ref().map(seeds_in).unwrap_or_default();
    asked.found = Some(match document {
        Some(document) => found(&state.facts, &document),
        None => not_found(&refused.unwrap_or_else(|| "Could not read the seed".to_owned())),
    });
}

fn seeds_in(document: &SeedDocument) -> BTreeSet<String> {
    let above = document.ancestors.iter().flatten();
    let joined = document.related.iter().flatten();
    (document.children.iter().chain(above).chain(joined))
        .map(|seed| seed.id.clone())
        .collect()
}

fn map<const N: usize>(fields: [(&str, Option<Data>); N]) -> Data {
    let fields = fields.into_iter();
    Data::Map(
        fields
            .filter_map(|(name, value)| Some((name.to_owned(), value?)))
            .collect(),
    )
}

fn list(items: impl Iterator<Item = Data>) -> Option<Data> {
    Some(Data::List(items.collect()))
}

fn text(said: &str) -> Option<Data> {
    Some(Data::from(said))
}

fn not_found(why: &str) -> Data {
    let empty = || Some(Data::List(Vec::new()));
    map([
        ("checks", empty()),
        ("notes", empty()),
        ("notes_total", Some(Data::Integer(0))),
        ("children", empty()),
        ("parents", empty()),
        ("related", empty()),
        ("references", empty()),
        ("files", empty()),
        ("error", text(why)),
    ])
}

fn found(facts: &Facts, document: &SeedDocument) -> Data {
    let seed = &document.seed;
    let names = &session_names(&facts.sessions, &facts.harnesses);
    let by = |who: &ActorView| text(&author(who, names));
    let checks = seed.checks.iter().flatten().filter(|check| !check.removed);
    let notes = document.notes.iter().map(|note| {
        map([
            ("id", text(&note.id)),
            ("kind", text(&note.kind)),
            ("by", by(&note.author)),
            ("body", text(&note.body)),
            ("created_at", text(&note.created_at)),
        ])
    });
    let whole = |seed| Data::Map(fields_of(seed));
    let relations = document.relations.iter().flatten();
    let links = relations.filter(|relation| !["part-of", "has-part"].contains(&&*relation.label));
    let related = links.filter_map(|relation| {
        let mut joined = document.related.iter().flatten();
        let other = joined.find(|other| other.id == relation.seed_id)?;
        Some(map([
            ("relation", text(&relation.label)),
            ("seed", Some(whole(other))),
        ]))
    });
    let folder = Path::new(document.folder.as_deref().unwrap_or_default());
    let files = document.files.iter().map(|file| {
        map([
            ("name", text(&file.filename)),
            ("path", text(&folder.join(&file.filename).to_string_lossy())),
            ("size", Some(Data::Integer(file.size))),
        ])
    });
    let allowed = (seed.authorization.as_ref()).filter(|allowed| !allowed.text.is_empty());
    map([
        ("seed", Some(whole(seed))),
        ("body", text(&seed.body)),
        ("planted_by", by(&seed.planter)),
        (
            "tender",
            (seed.tender.as_ref()).and_then(|_| text(&tender_of(seed, names))),
        ),
        (
            "authorization",
            allowed.map(|allowed| {
                map([
                    ("text", text(&allowed.text)),
                    ("by", by(&allowed.set_by)),
                    ("set_at", text(&allowed.set_at)),
                ])
            }),
        ),
        ("wait", wait_of(facts, seed)),
        ("checks", list(checks.map(|check| check_of(check, names)))),
        ("notes", list(notes)),
        ("notes_total", Some(Data::Integer(document.notes_total))),
        ("children", list(document.children.iter().map(whole))),
        (
            "parents",
            list(document.ancestors.iter().flatten().map(whole)),
        ),
        ("related", list(related)),
        (
            "references",
            list(document.references.iter().map(reference_of)),
        ),
        ("files", list(files)),
    ])
}

fn check_of(check: &SeedCheck, names: &SessionNames) -> Data {
    let report = check.report.as_ref().map(|report| {
        let evidence = report.evidence.iter().map(|cited| {
            map([
                ("file", cited.file.as_deref().and_then(text)),
                ("url", cited.url.as_deref().and_then(text)),
                (
                    "changed",
                    Some(Data::Bool(cited.changed_since_report == Some(true))),
                ),
            ])
        });
        map([
            ("summary", text(&report.summary)),
            ("by", text(&author(&report.by, names))),
            ("reported_at", text(&report.at)),
            ("commit", report.commit.as_deref().and_then(text)),
            ("evidence", list(evidence)),
        ])
    });
    let verdict = check.verdict.as_ref().map(|verdict| {
        map([
            ("by", text(&author(&verdict.by, names))),
            ("decided_at", text(&verdict.at)),
            ("reason", verdict.reason.as_deref().and_then(text)),
        ])
    });
    map([
        ("id", text(&check.id)),
        ("text", text(&check.text)),
        ("state", text(&check.state)),
        ("from_plot", check.from.as_deref().and_then(text)),
        ("report", report),
        ("verdict", verdict),
    ])
}

fn reference_of(reference: &SeedLinkedDocument) -> Data {
    let path = reference.path.as_deref();
    let name = path
        .map(|path| path.rsplit('/').next().unwrap_or(path))
        .or(reference.notebook_document_id.as_deref())
        .or(reference.url.as_deref());
    map([
        ("name", text(name.unwrap_or_default())),
        ("path", path_at_home(reference).as_deref().and_then(text)),
        ("url", reference.url.as_deref().and_then(text)),
    ])
}

/// Where a linked file is on the home; none for one whose repository is only named.
fn path_at_home(reference: &SeedLinkedDocument) -> Option<String> {
    let path = Path::new(reference.path.as_deref()?);
    let repository = Path::new(reference.repository.as_deref().unwrap_or_default());
    let whole = repository.join(path);
    whole
        .is_absolute()
        .then(|| whole.to_string_lossy().into_owned())
}
