use std::collections::{HashMap, HashSet};
use std::fmt::Write;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use attn_foundation::protocol::{RefusedError, refusal_of};
use attn_foundation::who::{Actor, MemberKey, Party};
use attn_garden::garden::{self, *};
use attn_markdown::attndoc::marshal_canonical;
use attn_rt::docstore::{Schema, TextMatch};
use attn_rt::golang::{self, parse_rfc3339, quote};
use serde::Deserialize;

use super::*;

fn shared<'de, D: serde::Deserializer<'de>>(from: D) -> Result<Vec<Arc<Seed>>, D::Error> {
    let seeds: Option<Vec<Seed>> = Deserialize::deserialize(from)?;
    Ok(seeds
        .unwrap_or_default()
        .into_iter()
        .map(Arc::new)
        .collect())
}

pub fn now() -> SystemTime {
    parse_rfc3339("2026-12-24T09:30:15.25Z").unwrap()
}

pub fn seed_id(at: usize) -> String {
    format!("s-aaaaa{}", &"abcdefghjkmnpqrs"[at..=at])
}

fn refused(err: &RefusedError) -> String {
    let reason = refusal_of(err).unwrap_or("unclassified");
    format!("error: {reason}: {err}")
}

pub fn verdict(checked: Result<(), RefusedError>) -> String {
    checked.map_or_else(|err| refused(&err), |()| "fine".into())
}

fn kept(value: Result<impl AsRef<str>, RefusedError>) -> String {
    value.map_or_else(|err| refused(&err), |value| quote(value.as_ref()))
}

fn json(value: &impl serde::Serialize) -> String {
    golang::json(value).unwrap()
}

fn ids(seeds: &[Arc<Seed>]) -> String {
    list(seeds.iter().map(|seed| &seed.id))
}

fn edges(seed: &Seed) -> String {
    list(
        seed.edges
            .iter()
            .map(|edge| format!("{{{} {}}}", edge.kind, edge.to)),
    )
}

pub fn described(schema: &Schema) -> String {
    let fields = schema.fields.iter();
    let fields = fields.map(|field| {
        let kind = serde_json::to_value(field.r#type).unwrap();
        format!("{{{} {}}}", field.name, kind.as_str().unwrap())
    });
    format!(
        "{} {} {} {}",
        schema.namespace,
        schema.collection,
        list(fields),
        list(&schema.text)
    )
}

fn tally(tally: &CheckTally) -> String {
    format!(
        "{{{} {} {} {}}}",
        tally.total, tally.reported, tally.confirmed, tally.rejected
    )
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct PlotsAsked {
    #[serde(deserialize_with = "shared")]
    seeds: Vec<Arc<Seed>>,
    picked: Option<Vec<String>>,
    limit: usize,
}

fn plots(question: &str) -> String {
    let asked: PlotsAsked = read(question);
    let seeds = &asked.seeds[..];
    let picked: HashSet<String> = asked.picked.unwrap_or_default().into_iter().collect();
    let tree = PlotTree::new(seeds);
    let mut out = String::new();
    let mut line = |text: String| writeln!(out, "{text}").unwrap();
    let ready = garden::ready(seeds, |seed| picked.contains(&seed.id));
    line(format!("ready {}", ids(&ready)));
    line(format!("headers {}", ids(&plot_headers(seeds, &picked))));
    let live = live_window(seeds, &tree, &picked);
    line(format!(
        "window {} {}",
        ids(&window(seeds, asked.limit)),
        ids(&live)
    ));
    let moved = seeds.iter().enumerate().filter(|(at, _)| at % 3 != 0);
    let moved = moved.map(|(at, seed)| {
        let ago = Duration::from_secs(at as u64 * 40 * 60 * 60);
        (seed.id.clone(), now() - ago)
    });
    let moved: HashMap<String, SystemTime> = moved.collect();
    line(format!(
        "stale {}",
        ids(&stale(seeds, &moved, DEFAULT_STALE_WINDOW, now()))
    ));
    let held = held(seeds, &MemberKey::parse("trellis").unwrap());
    line(format!(
        "held {} {}",
        ids(&held),
        ids(&plots_of(seeds, &held))
    ));
    let ready: HashSet<String> = ready.iter().map(|seed| seed.id.clone()).collect();
    let nobody = Seed::default();
    for at in 0..=seeds.len() {
        let id = &seed_id(at);
        let seed = tree.seed(id).map_or(&nobody, |seed| seed);
        let parent = parent_of(seed);
        line(format!(
            "{id} {} {} {} {} {}",
            tree.seed(id).is_some(),
            parent.unwrap_or_default(),
            parent.is_some(),
            tree.is_hidden_closed(seed),
            quote(effective_bed_id(seed, &tree))
        ));
        let children: Vec<_> = tree.children(id).cloned().collect();
        let in_plot: Vec<_> = tree.in_plot(id).into_iter().cloned().collect();
        let open = open_children(seeds, id);
        let relations = relations(seeds, id);
        let relations = relations
            .iter()
            .map(|to| format!("{{{} {}}}", to.label, to.seed));
        line(format!(
            "{} {} {} {} {} {}",
            ids(&children),
            ids(&in_plot),
            ids(&open),
            ids(&unblocks(seeds, id)),
            list(blockers(seeds, id)),
            list(relations)
        ));
        let progress = tree.progress(id, &ready);
        line(format!(
            "{{{} {} {} {} {} {} {} {}}} {} {} {}",
            progress.total,
            progress.done,
            progress.withered,
            progress.growing,
            progress.parked,
            progress.ready,
            progress.blocked,
            tally(&progress.checks),
            tally(&tree.check_tally(id)),
            tally(&tree.effective_check_tally(id)),
            tree.next_check_id(id)
        ));
        for EffectiveCheck {
            check,
            from,
            result,
        } in tree.effective_checks(id)
        {
            let copied = tree.copied_evidence(id, &check.id);
            let copied: Vec<String> = copied
                .iter()
                .map(|(file, hash)| format!("{file}:{hash}"))
                .collect();
            let state = result.state().as_str();
            line(format!(
                "{} {from} {} {} {state} map[{}]",
                check.id,
                check.shared,
                check.removed,
                copied.join(" ")
            ));
        }
        for rollup in tree.shared_check_rollups(id) {
            let seeds = rollup.seeds.iter();
            let seeds = seeds.map(|entry| {
                format!(
                    "{{{} {} {}}}",
                    entry.seed_id,
                    entry.state.as_str(),
                    entry.has_report
                )
            });
            line(format!("shared {} {}", rollup.check.id, list(seeds)));
        }
        let check = |id: &str, text: &str| Check {
            id: id.into(),
            text: text.into(),
            ..Check::default()
        };
        let numbered =
            tree.number_checks(id, vec![check("", "a"), check("C3", "b"), check("", "c")]);
        let shown = numbered.iter();
        line(list(shown.map(|check| {
            format!(
                "{{{} {} {} {}}}",
                check.id, check.text, check.shared, check.removed
            )
        })));
        if let Err(err) = tree.refuse_used_check_ids(id, &numbered[1..2]) {
            line(refused(&err));
        }
        if let Err(err) = check_plot_close(seed, &open) {
            line(refused(&err));
            let cause = std::error::Error::source(&err);
            let open = cause.and_then(|cause| cause.downcast_ref::<OpenChildrenError>());
            line(open.is_some_and(|open| open.plot_id == *id).to_string());
        }
    }
    out
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct LinkAsked {
    #[serde(deserialize_with = "shared")]
    seeds: Vec<Arc<Seed>>,
    from: String,
    kind: String,
    to: String,
}

fn linking(question: &str) -> String {
    let LinkAsked {
        seeds,
        from,
        kind,
        to,
    } = read(question);
    let linked = match link(&seeds, &from, &kind, &to) {
        Ok(Some(seed)) => format!("true {} {}", seed.id, edges(&seed)),
        Ok(None) => {
            let from = seeds.iter().find(|seed| seed.id == from).unwrap();
            format!("false {} {}", from.id, edges(from))
        }
        Err(err) => refused(&err),
    };
    let unlinked = unlink(&seeds, &from, &kind, &to);
    let unlinked =
        unlinked.map_or_else(|err| refused(&err), |seed| seed.id.clone() + &edges(&seed));
    format!("{linked}\n{unlinked}")
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct MoveAsked {
    #[serde(deserialize_with = "shared")]
    seeds: Vec<Arc<Seed>>,
    #[serde(rename = "ID")]
    id: String,
    verb: String,
    check: String,
    text: String,
    shared: bool,
    cited: Option<Vec<String>>,
    copied: Option<BTreeMap<String, String>>,
    commit: String,
    by: Option<Actor>,
    has_file: bool,
}

fn check_move(question: &str) -> String {
    let asked: MoveAsked = read(question);
    let files = [
        CheckEvidence {
            file: "proof.txt".into(),
            size: 7,
            modified_at: "2026-12-24T09:00:00Z".into(),
            ..CheckEvidence::default()
        },
        CheckEvidence {
            file: "other.txt".into(),
            ..CheckEvidence::default()
        },
    ];
    let files = if asked.has_file { &files[..] } else { &[] };
    let change = CheckMove {
        verb: CheckVerb::parse(&asked.verb).unwrap(),
        check_id: asked.check,
        text: asked.text.clone(),
        shared: asked.shared,
        summary: asked.text,
        evidence: asked.cited.unwrap_or_default(),
        copied_hashes: asked.copied.unwrap_or_default(),
        commit: asked.commit,
        actor: asked.by,
    };
    match apply_check_move(
        &PlotTree::new(&asked.seeds),
        &asked.id,
        &change,
        files,
        now(),
    ) {
        Ok((seed, note)) => format!(
            "{}\n{}\n{}",
            json(&seed),
            json(&note),
            check_note_headline(&note.body)
        ),
        Err(err) => refused(&err),
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct TransitionAsked {
    seed: Seed,
    verb: String,
    actor: Option<Actor>,
    claimant: Option<Party>,
    reason: String,
    force: bool,
    claim: i64,
    oversees: bool,
    #[serde(deserialize_with = "shared")]
    open: Vec<Arc<Seed>>,
}

fn moved(question: &str) -> String {
    let asked: TransitionAsked = read(question);
    let ask = Ask {
        actor: asked.actor,
        claimant: asked.claimant,
        reason: asked.reason,
        force: asked.force,
        ..Ask::default()
    };
    let standing = Standing {
        claim: [Claim::Lapsed, Claim::Held, Claim::Unknown][asked.claim as usize],
        oversees: asked.oversees,
        tender_name: "the tender".into(),
    };
    let verb = Verb::parse(&asked.verb).unwrap();
    let open = asked.open;
    match transition(&asked.seed, verb, &ask, &standing, &open) {
        Ok(Outcome::Unchanged) => "unchanged".into(),
        Ok(Outcome::Moved {
            seed,
            by,
            displaced,
        }) => {
            let displaced = displaced.map_or(String::new(), |party| party.to_string());
            format!("{} {} {}", by.as_str(), quote(&displaced), json(&*seed))
        }
        Err(err) => refused(&err),
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct RowAsked {
    #[serde(rename = "ID")]
    id: String,
    hours: u64,
    score: Vec<f64>,
    has: Vec<Vec<bool>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct RankAsked {
    words: Vec<String>,
    titles: Option<Vec<RowAsked>>,
    bodies: Option<Vec<RowAsked>>,
    logs: Option<Vec<RowAsked>>,
    #[serde(deserialize_with = "shared")]
    seeds: Vec<Arc<Seed>>,
}

fn rows(asked: Option<Vec<RowAsked>>) -> Vec<TextMatch> {
    let asked = asked.unwrap_or_default().into_iter();
    let rows = asked.map(|row| TextMatch {
        key: row.id.clone(),
        id: row.id,
        created_at: now() - Duration::from_secs(row.hours * 60 * 60),
        score: row.score,
        carries: row.has,
    });
    rows.collect()
}

fn unix(at: SystemTime) -> String {
    match at.duration_since(SystemTime::UNIX_EPOCH) {
        Ok(since) => since.as_secs().to_string(),
        Err(before) => format!("-{}", before.duration().as_secs()),
    }
}

fn ranked(question: &str) -> String {
    let asked: RankAsked = read(question);
    let (titles, bodies) = (rows(asked.titles), rows(asked.bodies));
    let words = asked.words.len();
    let joined = join_seed_text(titles.clone(), bodies.clone(), words);
    let mut out = String::new();
    for row in &joined {
        let carries = list(row.carries.iter().map(list));
        writeln!(
            out,
            "{} {} {} {} {carries}",
            row.id,
            row.key,
            unix(row.created_at),
            list(&row.score)
        )
        .unwrap();
    }
    let mut logs = rows(asked.logs);
    for (at, row) in logs.iter_mut().enumerate() {
        row.id = format!("n-{at}");
        row.key = row.key.trim_start_matches("n-").into();
    }
    let found = rank(&asked.words, &joined, &logs, &asked.seeds);
    writeln!(out, "{} {}", found.matched, found.partial).unwrap();
    for hit in &found.hits {
        let collection = hit.place.schema().collection;
        let last_active = unix(hit.last_active);
        writeln!(
            out,
            "{} {} {collection} {} {last_active}",
            hit.seed.id,
            hit.place.as_str(),
            hit.quoted_id
        )
        .unwrap();
    }
    let swapped = join_seed_text(bodies, titles, words);
    for hit in similar(&[joined, swapped], &asked.seeds, &[seed_id(1)]) {
        writeln!(
            out,
            "similar {} {} {}",
            hit.seed.id,
            hit.title_index,
            unix(hit.last_active)
        )
        .unwrap();
    }
    out
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct SpansAsked {
    text: String,
    spans: Option<Vec<(usize, usize)>>,
    terms: Option<Vec<String>>,
}

fn spans(spans: &[(usize, usize)]) -> String {
    list(spans.iter().map(|(from, to)| format!("[{from} {to}]")))
}

fn snipped(question: &str) -> String {
    let asked: SpansAsked = read(question);
    let merged = merge_spans(asked.spans.unwrap_or_default());
    let (text, within) = snippet_with_spans(&asked.text, &merged);
    format!(
        "{}\n{}\n{} {}\n{}",
        spans(&merged),
        quote(&snippet(&asked.text, &merged)),
        quote(&text),
        spans(&within),
        spans(&text_ranges(&asked.text, &asked.terms.unwrap_or_default()))
    )
}

fn outlined(body: &str) -> String {
    let parts = outline(body);
    let parts = parts.iter().map(|part| {
        format!(
            "{} {} {}\n",
            quote(&part.heading),
            part.bytes,
            quoted(&part.ids)
        )
    });
    let parts: String = parts.collect();
    let asked = [
        "One",
        "two & three",
        "Three",
        "C1",
        "c2",
        "C3",
        "D4",
        "Ünï",
        "Setext",
        "none",
        "",
    ];
    let sections = asked.map(|name| format!("{name}: {}\n", kept(section(body, name))));
    parts + &sections.concat()
}

fn texts(text: &str) -> String {
    let words = search_words(text).map(quoted);
    let report = parse_report_text(text);
    let report =
        report.map(|report| format!("{} {}", quote(&report.summary), quote(&report.detail)));
    let lines = [
        quote(&step_slug(text)),
        quote(&bed_slug(text)),
        kept(validate_pulse(text)),
        kept(validate_bed_name(text)),
        kept(validate_bed_note(text)),
        kept(validate_bed_repo(text)),
        verdict(validate_body(text)),
        verdict(validate_body_edit(text)),
        verdict(validate_plant(text, "body")),
        verdict(validate_plant("title", text)),
        verdict(validate_note(text)),
        verdict(validate_reason(text, "s-aaaaaa")),
        quote(&trim_reason(text)),
        verdict(validate_check_id(text)),
        told(words),
        told(report),
        body_sha256(text),
        stamp("s-aaaaaa", text),
        move_entry_body("Parked", text),
        move_entry_body("", text),
    ];
    let lines = lines.map(|line| match line.len() > 2000 {
        true => format!("{} {}", line.len(), body_sha256(&line)),
        false => line,
    });
    lines.join("\n")
}

fn names(name: &str) -> String {
    [
        kept(parse_edge_kind(name)),
        kept(Verb::parse(name).map(Verb::as_str)),
        kept(CheckVerb::parse(name).map(CheckVerb::as_str)),
        kept(parse_entry_kind(name)),
        kept(parse_note_kind(name)),
        format!("{} {}", carries_document(name), closed(name)),
        verdict(validate_id(name)),
        verdict(validate_check_id(name)),
    ]
    .join("\n")
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct NodeAsked {
    #[serde(rename = "ID")]
    id: String,
    parent: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct WaitAsked {
    note: String,
    at: String,
    r#in: String,
    seed_closes: Option<Vec<String>>,
    pull_requests: Option<Vec<String>>,
}

fn beds(question: &str) -> String {
    let beds: Vec<serde_json::Value> = read(question);
    let beds = beds
        .iter()
        .map(|bed| Bed::decode(bed.to_string().as_bytes()).unwrap());
    let beds: Vec<Bed> = beds.collect();
    let mut out: String = beds.iter().map(|bed| told(bed.encode()) + "\n").collect();
    let mut found = |bed: Option<&Bed>| {
        let id = bed.map_or("", |bed| &bed.id);
        writeln!(out, "{id} {}", bed.is_some()).unwrap();
    };
    for reference in [
        "attn",
        "ATTN",
        "b-aaaaaa",
        "brout-co",
        "Brout & co",
        "",
        "none",
    ] {
        found(find_bed(&beds, reference));
    }
    for repo in ["/w/attn", "/home/u/land", "/x/o/attn", "", "attn"] {
        let here = |path: &RepoPath| path.machine == "m-1" && path.path == repo;
        found(match_bed_for_repo(&beds, repo, here));
    }
    out
}

fn stored_body(raw: &str) -> String {
    let raw = raw.as_bytes();
    let (text, again) = (decode_seed_body(raw), decode_seed_body_raw(raw));
    let (body, version) = (decode_seed_body_doc(raw), BodyVersion::decode(raw));
    let (Ok(text), Ok((again, doc)), Ok(body), Ok(version)) = (&text, &again, &body, &version)
    else {
        return format!(
            "{} {} {} {}",
            text.is_err(),
            again.is_err(),
            body.is_err(),
            version.is_err()
        );
    };
    [
        quote(text),
        quote(again),
        doc.clone().unwrap_or_default(),
        body.doc.is_some().to_string(),
        body.sha256(),
        body.stamp("s-aaaaaa"),
        verdict(validate_body_edit_doc(&body.resolve_doc())),
        version.id(),
        told(version.encode()),
        same_seed_body(body, version).to_string(),
        told(marshal_canonical(&body.resolve_doc())),
    ]
    .join("\n")
}

#[test]
fn the_garden_answers_as_gos() {
    let mut go = Go::read("garden.");
    go.agrees("garden.plots", plots);
    go.agrees("garden.link", linking);
    go.agrees("garden.check_move", check_move);
    go.agrees("garden.transition", moved);
    go.agrees("garden.rank", ranked);
    go.agrees("garden.snippet", snipped);
    go.agrees("garden.outline", outlined);
    go.agrees("garden.title_from_brief", title_from_brief);
    go.agrees("garden.texts", texts);
    go.agrees("garden.names", names);
    go.agrees("garden.link_entries", |kind| {
        let (from, to) = link_entry_bodies(kind, "s-aaaaaa", "s-aaaaab", true);
        let (lost, gone) = link_entry_bodies(kind, "s-aaaaaa", "s-aaaaab", false);
        [from, to, lost, gone].join("\n")
    });
    go.agrees("garden.tree", |question| {
        let nodes: Option<Vec<NodeAsked>> = read(question);
        let nodes = nodes.unwrap_or_default().into_iter();
        let nodes: Vec<TreeNode> = nodes
            .map(|node| TreeNode {
                id: node.id,
                parent: node.parent,
            })
            .collect();
        let rows = tree(&nodes);
        list(
            rows.iter()
                .map(|row| format!("{{{} {}}}", row.index, row.depth)),
        )
    });
    go.agrees("garden.linked_document", |question| {
        let document: LinkedDocument = read(question);
        let valid = validate_linked_document(&document);
        [
            document.label().to_string(),
            document.identity(),
            default_note_body("attach", &document),
            default_note_body("detach", &document),
            default_note_body("note", &document),
            valid.map_or_else(|err| refused(&err), |valid| json(&valid)),
        ]
        .join("\n")
    });
    go.agrees_by(
        "garden.current_documents",
        |question| json(&current_linked_documents(&read::<Vec<Note>>(question))),
        |here, go| here == go || (here, go) == ("[]", "null"),
    );
    go.agrees("garden.beds", beds);
    go.agrees("garden.stored_bed", |raw| {
        match Bed::decode(raw.as_bytes()) {
            Ok(bed) => told(bed.encode()),
            Err(_) => "error".into(),
        }
    });
    go.agrees("garden.plot_spec", |question| {
        verdict(validate_plot_spec(&read(question)))
    });
    go.agrees_by(
        "garden.wait",
        |question| {
            let asked: WaitAsked = read(question);
            let request = WaitRequest {
                note: asked.note,
                at: asked.at,
                within: asked.r#in,
                seed_closes: asked.seed_closes.unwrap_or_default(),
                pull_requests: asked.pull_requests.unwrap_or_default(),
            };
            let user = Actor::parse("user").unwrap();
            match parse_wait(&seed_id(0), &request, Some(user), now()) {
                Ok(wait) => format!(
                    "{} {} {}",
                    json(&wait),
                    quoted(wait.seeds_awaited()),
                    quoted(wait.pull_requests_awaited())
                ),
                Err(err) => refused(&err),
            }
        },
        but_for_null_lists,
    );
    go.agrees_by(
        "garden.stored_wait",
        |raw| json(&read::<Wait>(raw)) + &json(&read::<WaitEnd>(raw)),
        but_for_null_lists,
    );
    go.agrees("garden.harvest_condition", |question| {
        verdict(validate_harvest_condition(&read(question)))
    });
    go.agrees("garden.stored_seed", |raw| {
        let Ok(seed) = Seed::decode(raw.as_bytes()) else {
            return "error".into();
        };
        let other = Seed {
            id: "s-other".into(),
            status: "growing".into(),
            state_changed_at: "x".into(),
            ..Seed::default()
        };
        let restored = PriorClaim::of(&seed).restore(other);
        format!(
            "{}\n{}\n{}{}",
            told(seed.encode()),
            seed.authorization_words(),
            json(&PriorClaim::of(&seed)),
            json(&restored)
        )
    });
    go.agrees("garden.stored_records", |raw| {
        fn again<T: serde::Serialize, E>(record: Result<T, E>) -> String {
            record.map_or_else(|_| "error".into(), |record| json(&record))
        }
        let raw = raw.as_bytes();
        [
            again(Execution::decode(raw)),
            again(decode_dispatch(raw)),
            again(Note::decode(raw)),
        ]
        .join("\n")
    });
    go.agrees("garden.body", stored_body);
    go.agrees("garden.schemas", |_| {
        let schemas = [
            seeds_schema(),
            notes_schema(),
            dispatches_schema(),
            beds_schema(),
            body_versions_schema(),
            seed_bodies_schema(),
        ];
        schemas.each_ref().map(described).join("\n")
    });
    go.all_asked();
}

#[derive(Deserialize)]
struct SectionCase {
    body: String,
    #[serde(rename = "ref")]
    reference: String,
    text: String,
    error: String,
}

#[test]
fn a_section_is_the_one_that_gos_corpus_says() {
    let corpus = include_str!("../../../../internal/garden/testdata/section.jsonl");
    for case in corpus.lines().map(read::<SectionCase>) {
        let (text, error) = match section(&case.body, &case.reference) {
            Ok(text) => (text, String::new()),
            Err(err) => (String::new(), err.to_string()),
        };
        assert_eq!(
            (text, error),
            (case.text, case.error),
            "{} in {}",
            case.reference,
            case.body
        );
    }
}
