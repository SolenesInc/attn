use std::time::Duration;

use attn_protocol::go_values::DOC_MAX_LIMIT;
use attn_protocol::{
    AgentInboxBatchResult, CrewStartResult, GardenSearchMessage, GardenSearchResultMessage,
    GardenSeedsLookupMessage, GardenSeedsLookupResultMessage, SeedDocumentGetMessage,
    SeedDocumentGetResultMessage, SeedListResult, SeedPlantResult, SeedPlotResult, SeedReadyResult,
    SeedSearchResult, SeedShowResult, SeedTransitionResult, Session,
};
use attn_testworld::{App, CLAUDE, Client, World};
use serde_json::{Value, json};

const PAGE: i64 = 2;

#[test]
fn reading_on_after_a_seed_misses_none_and_repeats_none_while_seeds_open_and_close() {
    for words in ["", "letter"] {
        let mut w = World::new(&[]);
        let (app, cli) = (w.app(), w.client());
        let mut letters: Vec<String> = (["one", "two", "three", "four", "five"].iter())
            .map(|name| closed_letter(&w, &cli, name))
            .collect();
        letters.sort();

        let first = page(&app, words, None);
        assert_eq!(first.total, 5, "{words:?}");
        let had = ids(&first);
        closed_letter(&w, &cli, "started meanwhile");
        let last = had.last().unwrap();
        let _: Value = cli.run("seed replant", json!({"seed": last}));

        let mut read = had.clone();
        while let next = ids(&page(&app, words, read.last()))
            && !next.is_empty()
        {
            read.extend(next);
        }
        read.sort();
        if !words.is_empty() {
            read.dedup();
            read.retain(|id| letters.contains(id));
        }
        assert_eq!(
            read, letters,
            "{words:?}: the seeds that were closed at the first page"
        );

        let mut again: Vec<String> = Vec::new();
        while let next = page(&app, words, again.last())
            && !next.hits.is_empty()
        {
            assert_eq!(next.total, 5, "{words:?}: total counts every page");
            again.extend(ids(&next));
        }
        let in_one = search(&app, words, None, 200);
        assert_eq!(again, ids(&in_one), "{words:?}: the pages are the list");
        assert!(!again.contains(last), "{words:?}: an open seed is not read");
    }
}

#[test]
fn reading_on_after_a_seed_that_the_garden_lacks_is_refused_by_its_id() {
    let mut w = World::new(&[]);
    let (app, cli) = (w.app(), w.client());
    closed_letter(&w, &cli, "one");
    let refused = app.request(
        &asked("", Some(&"s-nosuch".to_owned()), PAGE),
        "garden_search_result",
        |_: &GardenSearchResultMessage| true,
    );
    assert!(!refused.success);
    assert_eq!(refused.error.as_deref(), Some("no seed \"s-nosuch\""));
}

fn closed_letter(w: &World, cli: &Client, name: &str) -> String {
    let planted: Value = cli.run("seed plant", json!({"title": format!("Letter {name}")}));
    let id = planted["id"].as_str().unwrap().to_owned();
    let _: Value = cli.run("seed harvest", json!({"seed": id, "reason": "sent"}));
    w.advance(Duration::from_secs(1));
    id
}

fn asked(words: &str, after: Option<&String>, limit: i64) -> GardenSearchMessage {
    GardenSearchMessage {
        request_id: format!("{words}|{after:?}|{limit}"),
        terms: Some(words.split_whitespace().map(str::to_owned).collect()),
        is: Some(vec!["closed".into()]),
        after: after.cloned(),
        limit: Some(limit),
        ..GardenSearchMessage::new()
    }
}

fn search(app: &App, words: &str, after: Option<&String>, limit: i64) -> GardenSearchResultMessage {
    let command = asked(words, after, limit);
    let found = app.request(
        &command,
        "garden_search_result",
        |found: &GardenSearchResultMessage| found.request_id == command.request_id,
    );
    assert!(found.success, "{:?}", found.error);
    found
}

fn page(app: &App, words: &str, after: Option<&String>) -> GardenSearchResultMessage {
    search(app, words, after, PAGE)
}

fn ids(found: &GardenSearchResultMessage) -> Vec<String> {
    found.hits.iter().map(|hit| hit.seed.id.clone()).collect()
}

#[test]
fn the_garden_is_read_whole_past_one_page_of_seeds_and_notes() {
    let mut w = World::new(&[]);
    let cli = w.client();
    for id in ["gone", "tender", "closer"] {
        cli.inject_session(Session {
            id: attn_protocol::SessionID::new(id),
            label: id.into(),
            directory: w.path(id).to_str().unwrap().into(),
            agent: "claude".into(),
            state: attn_protocol::SessionState::Launching,
            ..Session::default()
        });
    }
    let plant = |title: &str| -> String {
        let planted: SeedPlantResult = cli.run("seed plant", json!({"title": title}));
        planted.id
    };
    let link = |a: &str, relation: &str, b: &str| {
        let _: Value = cli.run("seed link", json!({"a": a, "relation": relation, "b": b}));
    };

    let archived = plant("Shipped legacy sidebar layout");
    let _: Value = cli.run_as(
        "closer",
        "seed harvest",
        json!({"seed": archived, "reason": "shipped last month"}),
    );
    let closed_ancestor = plant("Shipped ancestor plot");
    let _: Value = cli.run_as(
        "closer",
        "seed harvest",
        json!({"seed": closed_ancestor, "reason": "initial milestone shipped"}),
    );
    let open_follow_up = plant("Follow-up under closed ancestor");
    link(&open_follow_up, "part-of", &closed_ancestor);
    let abandoned = plant("work its tender walked away from");
    let _: Value = cli.run_as("gone", "seed tend", json!({"seed": abandoned}));
    cli.unregister("gone");

    let panel = plant("Garden panel renders a seed body as markdown");
    let _: Value = cli.run(
        "seed note",
        json!({"seed": panel, "text": "Waiting on the markdown renderer landing in next."}),
    );
    let _: Value = cli.run(
        "seed attach",
        json!({"seed": panel, "path": "plan.md", "repo": "shop"}),
    );
    let old_blocker = plant("lay the old pipe");
    let old_dependent = plant("run water through the old pipe");
    link(&old_blocker, "part-of", &panel);
    link(&old_dependent, "part-of", &panel);
    let _: Value = cli.run(
        "seed check add",
        json!({"seed": panel, "id": "C1", "statement": "The panel renders markdown.", "shared": true}),
    );
    let _: Value = cli.run_as("tender", "seed tend", json!({"seed": old_dependent}));
    w.advance(Duration::from_secs(60));
    for _ in 0..DOC_MAX_LIMIT {
        let _: Value = cli.run(
            "seed note",
            json!({"seed": panel, "text": "another day of work"}),
        );
    }
    let children: Vec<Value> = (0..DOC_MAX_LIMIT)
        .map(|i| json!({"title": format!("row {i}")}))
        .collect();
    let page: SeedPlotResult = cli.run(
        "seed plot",
        json!({"plot": {"title": "a page of seeds", "children": children}}),
    );
    link(&panel, "part-of", &page.crown.id);
    w.advance(Duration::from_secs(1));
    let new_blocked = plant("run water through the new pipe");
    let closing = plant("lay the new pipe");
    link(&old_blocker, "blocks", &new_blocked);
    link(&closing, "blocks", &new_blocked);
    link(&closing, "blocks", &old_dependent);
    let window_seeds = DOC_MAX_LIMIT as usize + 9;
    let total_seeds = DOC_MAX_LIMIT + 10;

    let result: SeedSearchResult = cli.run("seed search", json!({"query": "renderer landing"}));
    assert_eq!(result.matched, 1, "{result:?}");
    assert_eq!(result.hits.len(), 1, "{result:?}");
    assert_eq!(result.hits[0].seed.id, panel, "{result:?}");
    assert_eq!(result.hits[0].r#where, "log", "{result:?}");
    assert_eq!(result.searched, total_seeds, "{result:?}");

    let shown: SeedShowResult = cli.run("seed show", json!({"seed": panel}));
    assert_eq!(shown.references.len(), 1, "{:?}", shown.references);
    assert_eq!(shown.references[0].path.as_deref(), Some("plan.md"));
    assert!(
        shown
            .relations
            .iter()
            .any(|relation| relation.seed_id == old_dependent && relation.label == "has-part"),
        "the old plot's relations = {:?}, want its old child {old_dependent}",
        shown.relations
    );
    let progress = shown.seed.plot_progress.as_ref().expect("plot progress");
    assert_eq!(
        (progress.total, progress.ready, progress.growing),
        (2, 1, 1),
        "{progress:?}"
    );
    let blocker: SeedShowResult = cli.run("seed show", json!({"seed": old_blocker}));
    assert!(blocker.seed.ready, "{:?}", blocker.seed);
    let checks = blocker.seed.checks.as_deref().unwrap_or_default();
    assert_eq!(checks.len(), 1, "{checks:?}");
    assert_eq!(checks[0].id, "C1");

    let ready: SeedReadyResult = cli.run("seed ready", json!({"all": true}));
    let ready_ids: Vec<&str> = ready.seeds.iter().map(|seed| seed.id.as_str()).collect();
    assert!(ready_ids.contains(&old_blocker.as_str()));
    assert!(!ready_ids.contains(&new_blocked.as_str()));

    let stale: SeedListResult = cli.run("seed ls", json!({"stale": true, "window": "1m"}));
    let stale_ids: Vec<&str> = stale.seeds.iter().map(|seed| seed.id.as_str()).collect();
    assert!(stale_ids.contains(&abandoned.as_str()));
    assert!(!stale_ids.contains(&old_dependent.as_str()));

    let listed: SeedListResult = cli.run("seed ls", json!({}));
    assert_eq!(listed.seeds.len(), window_seeds);
    assert_eq!(listed.total, total_seeds);
    assert!(listed.seeds.iter().any(|seed| seed.id == panel));
    assert!(listed.seeds.iter().any(|seed| seed.id == closed_ancestor));
    assert!(!listed.seeds.iter().any(|seed| seed.id == archived));

    let app = w.app();
    let initial_seeds = app.initial.seeds.as_deref().unwrap_or_default();
    assert_eq!(initial_seeds.len(), window_seeds);
    assert_eq!(app.initial.seeds_total, Some(total_seeds));
    assert!(initial_seeds.iter().any(|seed| seed.id == panel));
    assert!(initial_seeds.iter().any(|seed| seed.id == closed_ancestor));
    assert!(!initial_seeds.iter().any(|seed| seed.id == archived));
    for seed in initial_seeds {
        if seed.id == new_blocked {
            assert!(
                !seed.ready,
                "the push marks the new dependent ready while its old blocker is still open"
            );
        }
        if seed.id == page.crown.id {
            let progress = seed.plot_progress.as_ref().expect("pushed plot progress");
            assert_eq!(
                (progress.total, progress.growing),
                (DOC_MAX_LIMIT + 3, 1),
                "{progress:?}"
            );
        }
    }

    let doc: SeedDocumentGetResultMessage = app.request(
        &SeedDocumentGetMessage {
            request_id: "old-plot".into(),
            seed_id: panel.clone(),
            ..SeedDocumentGetMessage::new()
        },
        "seed_document_get_result",
        |m: &SeedDocumentGetResultMessage| m.request_id == "old-plot",
    );
    assert!(doc.success, "{:?}", doc.error);
    assert_eq!(doc.document.as_ref().unwrap().children.len(), 2);

    let archived_doc: SeedDocumentGetResultMessage = app.request(
        &SeedDocumentGetMessage {
            request_id: "old-closed".into(),
            seed_id: archived.clone(),
            ..SeedDocumentGetMessage::new()
        },
        "seed_document_get_result",
        |m: &SeedDocumentGetResultMessage| m.request_id == "old-closed",
    );
    assert!(archived_doc.success, "{:?}", archived_doc.error);
    assert_eq!(archived_doc.document.as_ref().unwrap().seed.id, archived);

    let old_slug = cli
        .run::<SeedShowResult>("seed show", json!({"seed": archived}))
        .seed
        .step_slug;
    let by_id: GardenSeedsLookupResultMessage = app.request(
        &GardenSeedsLookupMessage {
            request_id: "lookup-id".into(),
            ids: vec![archived.clone()],
            ..GardenSeedsLookupMessage::new()
        },
        "garden_seeds_lookup_result",
        |m: &GardenSeedsLookupResultMessage| m.request_id == "lookup-id",
    );
    assert!(by_id.success, "{:?}", by_id.error);
    assert_eq!(
        by_id
            .seeds
            .iter()
            .map(|s| s.id.as_str())
            .collect::<Vec<_>>(),
        vec![archived.as_str()]
    );
    let by_slug: GardenSeedsLookupResultMessage = app.request(
        &GardenSeedsLookupMessage {
            request_id: "lookup-slug".into(),
            slugs: Some(vec![old_slug]),
            ..GardenSeedsLookupMessage::new()
        },
        "garden_seeds_lookup_result",
        |m: &GardenSeedsLookupResultMessage| m.request_id == "lookup-slug",
    );
    assert!(by_slug.success, "{:?}", by_slug.error);
    assert_eq!(
        by_slug
            .seeds
            .iter()
            .map(|s| s.id.as_str())
            .collect::<Vec<_>>(),
        vec![archived.as_str()]
    );

    let moved: SeedTransitionResult = cli.run_as(
        "closer",
        "seed harvest",
        json!({"seed": closing, "reason": "laid"}),
    );
    let unblocked: Vec<&str> = moved
        .unblocked
        .iter()
        .flatten()
        .map(|seed| seed.id.as_str())
        .collect();
    assert_eq!(unblocked, vec![old_dependent.as_str()]);

    let ready_after: SeedReadyResult = cli.run("seed ready", json!({"all": true}));
    assert!(
        !ready_after.seeds.iter().any(|seed| seed.id == new_blocked),
        "the new dependent became ready while its old blocker is still open"
    );
    let later = w.app();
    assert!(
        !later
            .initial
            .seeds
            .iter()
            .flatten()
            .any(|seed| seed.id == new_blocked && seed.ready),
        "the push marks the new dependent ready while its old blocker is still open"
    );

    w.advance(Duration::ZERO);
    let inbox: AgentInboxBatchResult = cli.run_as("tender", "agent inbox", json!({}));
    assert_eq!(inbox.items.len(), 1, "{:?}", inbox.items);
    assert_eq!(inbox.items[0].hint.as_deref(), Some("unblocked"));
    assert!(
        inbox.items[0]
            .content
            .contains(&format!("{old_dependent} moved: unblocked")),
        "{}",
        inbox.items[0].content
    );
}

#[test]
fn garden_search_filters_by_bed_plot_and_tender_ids_or_none() {
    let mut w = World::new(&[CLAUDE]);
    let (app, cli) = (w.app(), w.client());
    for id in ["live-s", "lapsed-s"] {
        cli.inject_session(Session {
            id: attn_protocol::SessionID::new(id),
            label: id.into(),
            agent: CLAUDE.into(),
            directory: w.path(id).to_string_lossy().into_owned().into(),
            state: attn_protocol::SessionState::Idle,
            ..Session::default()
        });
    }
    let _: Value = cli.run("crew create", json!({"name": "Keel", "agent": CLAUDE}));
    let started: CrewStartResult = cli.run("crew start", json!({"member": "Keel"}));
    let keel_session = started.session_id;
    w.launched(keel_session.as_str()).prompted();

    let bed_a: Value = cli.run("seed bed add", json!({"name": "Bed Alpha"}));
    let bed_a_id = bed_a["bed"]["id"].as_str().unwrap().to_owned();
    let bed_b: Value = cli.run("seed bed add", json!({"name": "Bed Beta"}));
    let bed_b_id = bed_b["bed"]["id"].as_str().unwrap().to_owned();

    let plant = |args: Value| -> String { cli.run::<SeedPlantResult>("seed plant", args).id };
    let crown = plant(json!({"title": "Crown plot", "bed": bed_a_id}));
    let child = plant(json!({"title": "Child subplot", "part_of": crown}));
    let grandchild = plant(json!({"title": "Grandchild task", "part_of": child}));
    let beta_seed = plant(json!({"title": "Beta seed", "bed": bed_b_id}));
    let free_seed = plant(json!({"title": "Free seed"}));
    let closed_seed = plant(json!({"title": "Closed seed", "bed": bed_a_id}));

    let _: Value = cli.run_as("live-s", "seed tend", json!({"seed": child}));
    let _: Value = cli.run_as(
        keel_session.as_str(),
        "seed tend",
        json!({"seed": grandchild}),
    );
    let _: Value = cli.run_as("lapsed-s", "seed tend", json!({"seed": beta_seed}));
    cli.unregister("lapsed-s");
    let _: Value = cli.run(
        "seed harvest",
        json!({"seed": closed_seed, "reason": "done"}),
    );

    let query = |name: &str, mut msg: GardenSearchMessage| -> Vec<String> {
        msg.request_id = name.into();
        msg.is = Some(vec!["any".into()]);
        msg.limit = Some(50);
        let found: GardenSearchResultMessage = app.request(
            &msg,
            "garden_search_result",
            |m: &GardenSearchResultMessage| m.request_id == name,
        );
        assert!(found.success, "{name}: {:?}", found.error);
        let mut got = ids(&found);
        got.sort();
        got
    };
    let sorted = |list: &[&str]| -> Vec<String> {
        let mut out: Vec<String> = list.iter().map(|s| (*s).to_owned()).collect();
        out.sort();
        out
    };

    assert_eq!(
        query(
            "bed-a",
            GardenSearchMessage {
                bed_id: Some(bed_a_id.clone()),
                ..GardenSearchMessage::new()
            }
        ),
        sorted(&[&crown, &child, &grandchild, &closed_seed]),
        "bed_id matches root and descendants in that bed"
    );
    assert_eq!(
        query(
            "no-bed",
            GardenSearchMessage {
                no_bed: Some(true),
                ..GardenSearchMessage::new()
            }
        ),
        sorted(&[&free_seed]),
        "no_bed matches seeds without a bed"
    );
    assert_eq!(
        query(
            "plot-crown",
            GardenSearchMessage {
                plot_id: Some(crown.clone()),
                ..GardenSearchMessage::new()
            }
        ),
        sorted(&[&child, &grandchild]),
        "plot_id matches everything below crown, without crown itself"
    );
    assert_eq!(
        query(
            "no-plot",
            GardenSearchMessage {
                no_plot: Some(true),
                ..GardenSearchMessage::new()
            }
        ),
        sorted(&[&crown, &beta_seed, &free_seed, &closed_seed]),
        "no_plot matches top-level seeds only"
    );
    assert_eq!(
        query(
            "tender-session",
            GardenSearchMessage {
                tender_id: Some("live-s".into()),
                ..GardenSearchMessage::new()
            }
        ),
        sorted(&[&child]),
        "tender_id matches exact session id"
    );
    assert_eq!(
        query(
            "tender-crew",
            GardenSearchMessage {
                tender_id: Some("keel".into()),
                ..GardenSearchMessage::new()
            }
        ),
        sorted(&[&grandchild]),
        "tender_id matches crew member id"
    );
    assert_eq!(
        query(
            "tender-crew-session",
            GardenSearchMessage {
                tender_id: Some(keel_session.as_str().into()),
                ..GardenSearchMessage::new()
            }
        ),
        sorted(&[&grandchild]),
        "tender_id matches bound live session id of a crew member"
    );
    assert_eq!(
        query(
            "tender-lapsed",
            GardenSearchMessage {
                tender_id: Some("lapsed-s".into()),
                ..GardenSearchMessage::new()
            }
        ),
        sorted(&[&beta_seed]),
        "tender_id still matches a lapsed tender"
    );
    assert_eq!(
        query(
            "no-tender",
            GardenSearchMessage {
                no_tender: Some(true),
                ..GardenSearchMessage::new()
            }
        ),
        sorted(&[&crown, &free_seed, &closed_seed]),
        "no_tender matches unclaimed and closed seeds, not a lapsed claim"
    );
    assert_eq!(
        query(
            "combined",
            GardenSearchMessage {
                bed_id: Some(bed_a_id),
                plot_id: Some(crown),
                tender_id: Some("keel".into()),
                ..GardenSearchMessage::new()
            }
        ),
        sorted(&[&grandchild]),
        "filters add up"
    );
}
