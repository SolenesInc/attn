use attn_protocol::ProfileID;
use attn_testkit::{Target, World};

use super::*;

fn garden() -> Vec<Seed> {
    vec![
        plot("s-crown1", "ship the search", ""),
        with(part_of("s-crown1", "s-wire01", "wire the field"), |s| {
            s.body = "the input is a line of type, not a box".into()
        }),
        part_of("s-crown1", "s-rank01", "rank the answers"),
        closed(
            part_of("s-crown1", "s-done01", "draw the field"),
            "harvested",
        ),
        seed("s-else01", "unrelated field work"),
        closed(seed("s-drop01", "a dropped idea"), "withered"),
    ]
}

fn ask(world: &mut World, query: &str) {
    world.gesture(|app| {
        app.click(Target::key("garden.search.field"));
        app.press("mod+a");
        if query.is_empty() {
            app.press("backspace");
        } else {
            app.type_text(query);
        }
    });
}

fn field(world: &World) -> Option<String> {
    world.screen().get(Target::key("garden.search.field")).value
}

fn closed_lens(world: &World) -> Option<(String, bool)> {
    world.screen().find(Target::key("garden.closed")).map(|n| {
        (
            n.name.unwrap_or_default(),
            n.value.as_deref() == Some("pressed"),
        )
    })
}

#[test]
fn finds_a_changed_seed_by_its_new_text_and_a_seed_the_change_did_not_include_keeps_its_hit() {
    let mut world = open_garden(garden());
    ask(&mut world, "field");
    assert!(has_row(&world, "wire the field"));
    assert!(has_row(&world, "unrelated field work"));

    let changed: Vec<Seed> = garden()
        .into_iter()
        .map(|s| {
            if s.id == "s-wire01" {
                with(s, |s| {
                    s.title = "wire the quartz".into();
                    s.body = "a quartz line".into();
                    s.rev = 2;
                })
            } else {
                s
            }
        })
        .collect();
    let search_changed = changed.clone();
    world.daemon.on("garden_search", move |r: &Request| {
        search_reply(r, &search_changed, &[], &[])
    });
    push(&mut world, changed);

    assert!(!rows(&world).iter().any(|r| r.contains("wire the")));
    assert!(has_row(&world, "unrelated field work"));
    ask(&mut world, "quartz line");
    assert!(has_row(&world, "wire the quartz"));
    ask(&mut world, "line of type");
    assert!(!has_row(&world, "wire the quartz"));
    assert!(world.runtime_is_at_rest());
}

#[test]
fn toggles_the_closed_lens_by_writing_it_into_the_query_without_flattening_the_plots() {
    let mut world = open_garden(garden());
    assert_eq!(closed_lens(&world), Some(("1 closed".into(), false)));

    click(&mut world, "1 closed");
    assert_eq!(field(&world).as_deref(), Some("is:any"));
    assert!(has_row(&world, "a dropped idea"));
    assert!(!has_row(&world, "wire the field"));
    assert!(!has_row(&world, "draw the field"));
    assert_eq!(closed_lens(&world), Some(("hide 1 closed".into(), true)));

    click(&mut world, "hide 1 closed");
    assert!(!has_row(&world, "a dropped idea"));
    assert!(world.runtime_is_at_rest());
}

#[test]
fn searches_archived_log_entries_pages_results_and_opens_archived_hits_with_ancestor_trail() {
    let mut world = open_garden(vec![seed("s-open01", "current work")]);
    let archived_plot = closed(plot("s-aplt01", "Archived Plot", ""), "harvested");
    let archived_child_row = closed(
        part_of("s-aplt01", "s-akid01", "Archived log hit"),
        "harvested",
    );
    let archived_child_full = with(archived_child_row.clone(), |s| {
        s.body = "Full body loaded from daemon document.".into();
    });
    let mut page1_hits = vec![GardenSearchHit {
        seed: archived_child_row.clone(),
        r#where: "log".into(),
        id_hit: false,
        title_ranges: None,
        snippet: Some("Calibrated the hyperdrive coils.".into()),
        snippet_ranges: Some(vec![GardenSearchRange { start: 15, end: 25 }]),
        plot_title: Some("Archived Plot".into()),
    }];
    page1_hits.extend((0..29).map(|i| GardenSearchHit {
        seed: closed(
            seed(&format!("s-sh{i:04}"), &format!("Hyperdrive hit {i:02}")),
            "harvested",
        ),
        r#where: "title".into(),
        id_hit: false,
        title_ranges: None,
        snippet: None,
        snippet_ranges: None,
        plot_title: None,
    }));
    let second_hit = closed(seed("s-akid02", "Second archived hit"), "withered");
    let (h1, h2) = (page1_hits, second_hit.clone());
    world.daemon.on("garden_search", move |r: &Request| {
        let offset = r["offset"].as_i64().unwrap_or(0);
        let (hits, next_offset) = match offset {
            0 => (h1.clone(), Some(30)),
            30 => (
                vec![GardenSearchHit {
                    seed: h2.clone(),
                    r#where: "title".into(),
                    id_hit: false,
                    title_ranges: None,
                    snippet: None,
                    snippet_ranges: None,
                    plot_title: None,
                }],
                None,
            ),
            _ => (Vec::new(), None),
        };
        message(GardenSearchResultMessage {
            request_id: r["request_id"].as_str().unwrap().into(),
            success: true,
            hits,
            total: 31,
            next_offset,
            ..GardenSearchResultMessage::new()
        })
    });
    let (doc_plot, doc_child) = (archived_plot.clone(), archived_child_full.clone());
    world.daemon.on("seed_document_get", move |r: &Request| {
        if r["seed_id"] == "s-akid01" {
            return message(SeedDocumentGetResultMessage {
                request_id: r["request_id"].as_str().unwrap().into(),
                success: true,
                document: Some(SeedDocument {
                    seed: doc_child.clone(),
                    ancestors: Some(vec![doc_plot.clone()]),
                    ..SeedDocument::default()
                }),
                ..SeedDocumentGetResultMessage::new()
            });
        }
        document_reply(r, None)
    });

    ask(&mut world, "hyperdrive is:any");

    assert!(has_row(&world, "Archived log hit"));
    assert!(row_says(&world, "s-akid01", "in Archived Plot"));
    assert!(row_says(&world, "s-akid01", "in log"));
    assert!(row_says(
        &world,
        "s-akid01",
        "Calibrated the hyperdrive coils."
    ));
    assert!(
        world
            .screen()
            .find(Target::key("garden.search.more"))
            .is_some()
    );
    let searches = world.daemon.sent_of("garden_search");
    let final_first_page = searches.last().expect("garden_search sent");
    assert_eq!(final_first_page["terms"], serde_json::json!(["hyperdrive"]));
    assert_eq!(final_first_page["is"], serde_json::json!(["any"]));
    assert_eq!(final_first_page["offset"], 0);
    assert_eq!(final_first_page["limit"], 50);
    assert!(
        !searches.iter().any(|r| r["offset"] == 30),
        "page 2 must not eager-fetch before scrolling or clicking load-more"
    );
    assert!(world.comes_to_rest());

    bring_into_view(&mut world, &Target::key("garden.search.more"));
    let searches = world.daemon.sent_of("garden_search");
    let page2_reqs: Vec<_> = searches.iter().filter(|r| r["offset"] == 30).collect();
    assert_eq!(page2_reqs.len(), 1);
    assert_eq!(page2_reqs[0]["terms"], serde_json::json!(["hyperdrive"]));
    assert_eq!(page2_reqs[0]["is"], serde_json::json!(["any"]));
    assert_eq!(page2_reqs[0]["limit"], 50);
    assert!(
        world
            .screen()
            .find(Target::key("garden.search.more"))
            .is_none()
    );

    if let Some([x, y, w, h]) = world.screen().bounds(Target::key("garden.viewport")) {
        world.gesture(|app| {
            app.runtime
                .wheel_event(rune::WheelEvent::new(0.0, 20_000.0).at(x + w / 2.0, y + h / 2.0))
        });
    }
    open_row(&mut world, "Archived log hit");
    assert_eq!(heading(&world).as_deref(), Some("Archived log hit"));
    assert_eq!(trail(&world), ["Garden", "Archived Plot"]);
    assert!(
        world
            .screen()
            .descendants(Target::key("garden.related"))
            .iter()
            .any(|n| n.name.as_deref() == Some("Archived Plot")),
        "part-of relation must render from document.ancestors even when document.related is None"
    );
    assert!(
        world
            .screen()
            .descendants(Target::role("document").name("Plan"))
            .iter()
            .any(|n| n.name.as_deref() == Some("Full body loaded from daemon document."))
    );
    assert!(world.comes_to_rest());
}

#[test]
fn discards_out_of_order_search_replies_and_retries_failed_page_at_same_offset() {
    let mut world = open_garden(vec![seed("s-open01", "current work")]);
    world.daemon.answer_in_turn(
        "garden_search",
        [
            attn_testkit::Answer::Hold,
            attn_testkit::Answer::Hold,
            attn_testkit::Answer::Reply(message(GardenSearchResultMessage {
                success: false,
                error: Some("search page failed".into()),
                ..GardenSearchResultMessage::new()
            })),
            attn_testkit::Answer::Reply(message(GardenSearchResultMessage {
                success: true,
                hits: vec![GardenSearchHit {
                    seed: seed("s-ab0099", "AB recovered page 2"),
                    r#where: "title".into(),
                    id_hit: false,
                    title_ranges: None,
                    snippet: None,
                    snippet_ranges: None,
                    plot_title: None,
                }],
                total: 31,
                next_offset: None,
                ..GardenSearchResultMessage::new()
            })),
        ],
    );
    world.gesture(|app| {
        app.click(Target::key("garden.search.field"));
        app.type_text("a");
    });
    assert!(shows(&world, "Searching…"));
    world.gesture(|app| app.type_text("b"));

    let searches = world.daemon.sent_of("garden_search");
    assert_eq!(searches.len(), 2);
    assert_eq!(searches[0]["terms"], serde_json::json!(["a"]));
    assert_eq!(searches[1]["terms"], serde_json::json!(["ab"]));

    let first_page: Vec<GardenSearchHit> = (0..30)
        .map(|i| GardenSearchHit {
            seed: seed(&format!("s-ab{i:04}"), &format!("AB hit {i:02}")),
            r#where: "title".into(),
            id_hit: false,
            title_ranges: None,
            snippet: None,
            snippet_ranges: None,
            plot_title: None,
        })
        .collect();
    world.daemon.reply_to(
        &searches[1],
        message(GardenSearchResultMessage {
            request_id: searches[1]["request_id"].as_str().unwrap().into(),
            success: true,
            hits: first_page,
            total: 31,
            next_offset: Some(30),
            ..GardenSearchResultMessage::new()
        }),
    );
    world.daemon.reply_to(
        &searches[0],
        message(GardenSearchResultMessage {
            request_id: searches[0]["request_id"].as_str().unwrap().into(),
            success: true,
            hits: vec![GardenSearchHit {
                seed: seed("s-stale1", "Stale A hit"),
                r#where: "title".into(),
                id_hit: false,
                title_ranges: None,
                snippet: None,
                snippet_ranges: None,
                plot_title: None,
            }],
            total: 1,
            ..GardenSearchResultMessage::new()
        }),
    );
    world.settle();

    assert!(has_row(&world, "AB hit 00"));
    assert!(!has_row(&world, "Stale A hit"));
    assert!(world.comes_to_rest());

    bring_into_view(&mut world, &Target::key("garden.search.more"));
    assert!(
        world
            .screen()
            .find(Target::key("garden.search.more.retry"))
            .is_some()
    );
    assert!(world.comes_to_rest());

    bring_into_view(&mut world, &Target::key("garden.search.more.retry"));
    world.gesture(|app| app.click(Target::key("garden.search.more.retry")));
    let searches = world.daemon.sent_of("garden_search");
    assert_eq!(searches.len(), 4);
    assert_eq!(searches[2]["offset"], 30);
    assert_eq!(searches[3]["offset"], 30);
    assert!(
        world
            .screen()
            .find(Target::key("garden.search.more"))
            .is_none()
    );
    assert!(world.comes_to_rest());
}

#[test]
fn fullscreen_names_hidden_closed_children_and_keeps_the_closed_toggle_for_an_archived_hit() {
    let archived_plot = with(
        closed(plot("s-aplot1", "Batch plot 0", ""), "harvested"),
        |s| {
            s.plot_progress = Some(attn_protocol::SeedPlotProgress {
                done: 2,
                total: 2,
                ..attn_protocol::SeedPlotProgress::default()
            });
        },
    );
    let archived_child = closed(
        part_of("s-aplot1", "s-akid01", "Archived task 0000"),
        "harvested",
    );
    let archived_sibling = closed(
        part_of("s-aplot1", "s-akid02", "Archived task 0001"),
        "harvested",
    );
    let live = vec![seed("s-open01", "Open root")];
    let d = daemon(live, Vec::new()).rewriting(|m| {
        if m["event"] == "initial_state" {
            m["seeds_total"] = serde_json::json!(4);
            m["garden_closed_counts"] = serde_json::json!({
                "all": { "harvested": 1, "withered": 0 },
                "unassigned": { "harvested": 1, "withered": 0 },
                "automations": { "harvested": 0, "withered": 0 },
                "by_bed": [],
            });
        }
    });
    let search_hit = archived_child.clone();
    d.on("garden_search", move |r: &Request| {
        message(GardenSearchResultMessage {
            request_id: r["request_id"].as_str().unwrap().into(),
            success: true,
            hits: vec![GardenSearchHit {
                seed: search_hit.clone(),
                r#where: "log".into(),
                id_hit: false,
                title_ranges: None,
                snippet: Some("Archived log entry mentioning hyperdrive.".into()),
                snippet_ranges: None,
                plot_title: Some("Batch plot 0".into()),
            }],
            total: 1,
            ..GardenSearchResultMessage::new()
        })
    });
    let (doc_plot, doc_child) = (archived_plot.clone(), archived_child.clone());
    d.on("seed_document_get", move |r: &Request| {
        if r["seed_id"] == "s-akid01" {
            return message(SeedDocumentGetResultMessage {
                request_id: r["request_id"].as_str().unwrap().into(),
                success: true,
                document: Some(SeedDocument {
                    seed: doc_child.clone(),
                    ancestors: Some(vec![doc_plot.clone()]),
                    ..SeedDocument::default()
                }),
                ..SeedDocumentGetResultMessage::new()
            });
        }
        document_reply(r, (r["seed_id"] == "s-aplot1").then(|| doc_plot.clone()))
    });
    let (page_plot, page_child, page_sib) = (
        archived_plot.clone(),
        archived_child.clone(),
        archived_sibling.clone(),
    );
    d.on("garden_seeds_page", move |r: &Request| {
        let seeds = match r["plot_id"].as_str() {
            Some("s-aplot1") => vec![page_sib.clone(), page_child.clone()],
            None => vec![page_plot.clone()],
            _ => Vec::new(),
        };
        let total = seeds.len() as i64;
        message(attn_protocol::GardenSeedsPageResultMessage {
            request_id: r["request_id"].as_str().unwrap().into(),
            success: true,
            seeds,
            total,
            harvested: total,
            ..attn_protocol::GardenSeedsPageResultMessage::new()
        })
    });

    let mut world = open_garden_sized(d, TWO_COLUMNS);
    click(&mut world, "Expand the garden");
    ask(&mut world, "hyperdrive is:any");
    open_row(&mut world, "Archived task 0000");

    assert_eq!(heading(&world).as_deref(), Some("Archived task 0000"));
    assert_eq!(trail(&world), ["Garden", "Batch plot 0"]);

    click(&mut world, "Batch plot 0");
    assert_eq!(heading(&world).as_deref(), Some("Batch plot 0"));
    assert!(shows(
        &world,
        "Nothing open here. 2 closed seeds are behind the closed toggle above."
    ));
    assert_eq!(closed_lens(&world), Some(("3 closed".into(), false)));

    click(&mut world, "3 closed");
    assert_eq!(closed_lens(&world), Some(("hide 3 closed".into(), true)));
    assert!(has_row(&world, "Batch plot 0"));
    assert!(has_row(&world, "Archived task 0000"));
    assert!(has_row(&world, "Archived task 0001"));
    assert!(world.runtime_is_at_rest());
}

#[test]
fn fullscreen_closed_count_drops_a_replanted_archived_seed_before_its_pages_are_read_again() {
    let live = vec![
        with(tallied(plot("s-crown1", "Release", ""), 1, 0, 2), |s| {
            s.hidden_closed_children = Some(0);
        }),
        with(
            tallied(plot("s-mid111", "Packaging", "s-crown1"), 1, 0, 1),
            |s| s.hidden_closed_children = Some(1),
        ),
        part_of("s-mid111", "s-leaf11", "Sign the package"),
    ];
    let archived = closed(
        part_of("s-mid111", "s-done11", "Build the package"),
        "harvested",
    );
    let d = daemon(live.clone(), Vec::new()).rewriting(|m| {
        if m["event"] == "initial_state" {
            m["seeds_total"] = serde_json::json!(4);
        }
    });
    let mut history = live.clone();
    history.push(archived.clone());
    d.on("garden_seeds_page", move |r: &Request| {
        page_reply(r, &history)
    });

    let mut world = open_garden_sized(d, TWO_COLUMNS);
    click(&mut world, "Expand the garden");
    open_row(&mut world, "Release");
    open_row(&mut world, "Packaging");

    assert_eq!(closed_lens(&world), Some(("1 closed".into(), false)));
    world.gesture(|app| app.click(Target::key("garden.closed")));
    assert!(has_row(&world, "Build the package"));
    assert_eq!(heading(&world).as_deref(), Some("Packaging"));
    assert_eq!(closed_lens(&world), Some(("hide 1 closed".into(), true)));
    world.daemon.answer_in_turn(
        "garden_seeds_page",
        [
            attn_testkit::Answer::Hold,
            attn_testkit::Answer::Hold,
            attn_testkit::Answer::Hold,
        ],
    );
    let mut replanted = live;
    for plot in &mut replanted[..2] {
        let progress = plot.plot_progress.as_mut().unwrap();
        progress.done = 0;
        plot.hidden_closed_children = Some(0);
    }
    replanted.push(with(archived, |s| s.status = "planted".into()));
    push_change(&mut world, &replanted, replanted.clone());

    assert_eq!(closed_lens(&world), Some(("hide closed".into(), true)));
    assert_eq!(heading(&world).as_deref(), Some("Packaging"));
    world.gesture(|app| app.click(Target::key("garden.closed")));
    assert_eq!(closed_lens(&world), None);
    assert!(has_row(&world, "Build the package"));
    assert!(world.runtime_is_at_rest());
}

#[test]
fn profile_switch_clears_search_query_results_overlays_and_in_flight_requests() {
    let work_seed = seed("s-work01", "Work alpha ledger");
    let work_other = seed("s-work02", "Work quiet note");
    let side_beta = with(seed("s-side01", "Side beta recipe"), |s| {
        s.profile_id = ProfileID::new("side");
    });
    let side_gamma = with(seed("s-side02", "Side gamma notes"), |s| {
        s.profile_id = ProfileID::new("side");
    });
    let profiles = vec![
        Profile {
            id: ProfileID::new(PROFILE),
            name: "Work".into(),
            ..Profile::default()
        },
        Profile {
            id: ProfileID::new("side"),
            name: "Side".into(),
            ..Profile::default()
        },
    ];
    let d = Daemon::scripted().state(InitialStateMessage {
        selected_profile_id: Some(ProfileID::new(PROFILE)),
        profiles: Some(profiles.clone()),
        seeds_total: Some(2),
        seeds: Some(vec![work_seed.clone(), work_other.clone()]),
        ..initial(Vec::new(), Vec::new())
    });
    attach_garden_handlers(
        &d,
        vec![work_seed.clone(), work_other.clone()],
        Vec::new(),
        Vec::new(),
    );

    let mut world = open_garden_sized(d, TWO_COLUMNS);
    click(&mut world, "Expand the garden");

    ask(&mut world, "alpha");
    assert_eq!(field(&world).as_deref(), Some("alpha"));
    assert!(has_row(&world, "Work alpha ledger"));
    assert!(!has_row(&world, "Work quiet note"));

    let side_seeds = vec![side_beta.clone(), side_gamma.clone()];
    let side_search_seeds = side_seeds.clone();
    world.daemon.on("garden_search", move |r: &Request| {
        if r["terms"] == serde_json::json!(["alpha", "ledger"]) {
            Vec::new()
        } else {
            vec![search_reply(r, &side_search_seeds, &[], &[])]
        }
    });
    world
        .daemon
        .answer_in_turn("garden_bed_save", [attn_testkit::Answer::Hold]);
    ask(&mut world, "alpha ledger");
    let held_search = world
        .daemon
        .sent_of("garden_search")
        .last()
        .expect("in-flight garden_search")
        .clone();

    world.gesture(|app| app.click(Target::key("garden.beds.add")));
    assert!(
        world
            .screen()
            .find(Target::key("garden.bed-form"))
            .is_some()
    );
    world.gesture(|app| app.type_text("Work Bed"));
    world.gesture(|app| app.click(Target::key("garden.bed-form.save")));
    let held_bed_save = world
        .daemon
        .sent_of("garden_bed_save")
        .last()
        .expect("in-flight garden_bed_save")
        .clone();

    switch_profile(&mut world, "side", side_seeds);

    assert!(
        world
            .screen()
            .find(Target::key("garden.bed-form"))
            .is_none(),
        "Garden overlay must close on profile switch"
    );
    assert_eq!(
        field(&world).as_deref().unwrap_or(""),
        "",
        "Garden search query must clear on profile switch"
    );
    assert!(has_row(&world, "Side beta recipe"));
    assert!(has_row(&world, "Side gamma notes"));
    assert!(!has_row(&world, "Work alpha ledger"));

    let archived_work = closed(seed("s-work99", "Work archived secret"), "harvested");
    world.daemon.reply_to(
        &held_search,
        GardenSearchResultMessage {
            request_id: held_search["request_id"].as_str().unwrap().into(),
            success: true,
            hits: vec![
                GardenSearchHit {
                    seed: work_seed,
                    r#where: "title".into(),
                    id_hit: false,
                    title_ranges: None,
                    snippet: None,
                    snippet_ranges: None,
                    plot_title: None,
                },
                GardenSearchHit {
                    seed: archived_work,
                    r#where: "title".into(),
                    id_hit: false,
                    title_ranges: None,
                    snippet: None,
                    snippet_ranges: None,
                    plot_title: None,
                },
            ],
            total: 2,
            ..GardenSearchResultMessage::new()
        },
    );
    world.daemon.reply_to(
        &held_bed_save,
        attn_protocol::GardenBedSaveResultMessage {
            request_id: held_bed_save["request_id"].as_str().unwrap().into(),
            success: false,
            error: Some("stale work error".into()),
            ..attn_protocol::GardenBedSaveResultMessage::new()
        },
    );
    world.settle();

    assert_eq!(field(&world).as_deref().unwrap_or(""), "");
    assert!(has_row(&world, "Side beta recipe"));
    assert!(has_row(&world, "Side gamma notes"));
    assert!(!has_row(&world, "Work alpha ledger"));
    assert!(!has_row(&world, "Work archived secret"));
    assert!(!shows(&world, "stale work error"));
    assert!(
        world
            .screen()
            .find(Target::key("garden.bed-form"))
            .is_none()
    );

    ask(&mut world, "beta");
    assert_eq!(field(&world).as_deref(), Some("beta"));
    assert!(has_row(&world, "Side beta recipe"));
    assert!(!has_row(&world, "Side gamma notes"));
    assert!(world.runtime_is_at_rest());
}
