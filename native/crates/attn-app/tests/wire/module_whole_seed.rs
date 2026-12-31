//! What a module's screen reads of one seed with `read.seed`.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use attn_protocol::{
    ActorView, GardenSeedsChangedMessage, ModuleScreen, ModuleSourceEvent, ProfileID, Seed,
    SeedAuthorization, SeedCheck, SeedCheckEvidence, SeedCheckReport, SeedCheckVerdict,
    SeedDocument, SeedDocumentGetResultMessage, SeedEdge, SeedFile, SeedLinkedDocument, SeedNote,
    SeedRelation,
};
use attn_testkit::tree::{pane, row};
use attn_testkit::{Daemon, Target, World};
use serde_json::{Value, json};

use super::module_screens::says;
use super::queue::one_desktop;
use super::sidebar::session;

const PAGE: &str = r#"
local ui = require("@rune/ui")
local store = require("@attn/store")
local read = store.of("attn").read
local id, notes = "s-gate", nil
local function each(items, say)
	local said = {}
	for _, item in items do
		table.insert(said, say(item))
	end
	return table.concat(said, "; ")
end
local function titled(seed)
	return seed.title
end
local function check(it)
	local report, verdict = it.report, it.verdict
	local told = if report then ` {report.by} {report.reported_at} @{report.commit} {report.summary} [{each(report.evidence, function(e)
		return `{e.file or e.url} {e.changed}`
	end)}]` else ""
	local judged = if verdict then ` {verdict.by} {verdict.decided_at} {verdict.reason}` else ""
	return `{it.id} {it.text} {it.state} {it.from_plot or "own"}{told}{judged}`
end
local function refused(reader, ...)
	local ok, why = pcall(reader.seed, ...)
	return if ok then "taken" else tostring(why)
end
return {
	render = function()
		local found = read.seed(id, if notes then { notes = notes } else nil)
		local parts = {
			ui.button({ key = "fewer", label = "Fewer", onPress = function() notes = 1 end }),
			ui.button({ key = "other", label = "Other", onPress = function() id = "s-gone" end }),
			ui.text(refused(store.read, "s-gate"), { key = "own" }),
			ui.text(refused(read), { key = "nameless" }),
			ui.text(refused(read, "s-gate", { notes = 1001 }), { key = "many" }),
			ui.text(refused(read, "s-gate", { first = 1 }), { key = "unknown" }),
		}
		local function line(key, said)
			table.insert(parts, ui.text(said, { key = key }))
		end
		if not found then
			line("state", "not yet")
			return ui.col({ grow = 1 }, parts)
		end
		line("state", found.error or "read")
		line("seed", if found.seed then `{found.seed.title} {found.seed.status}: {found.body}` else "no seed")
		line("people", `{found.planted_by} {found.tender}`)
		line("allowed", if found.authorization then `{found.authorization.text} {found.authorization.by} {found.authorization.set_at}` else "nothing")
		line("checks", each(found.checks, check))
		line("notes", each(found.notes, function(n) return `{n.id} {n.kind} {n.by} {n.body} {n.created_at}` end) .. ` of {found.notes_total}`)
		line("children", each(found.children, titled))
		line("parents", each(found.parents, titled))
		line("related", each(found.related, function(r) return `{r.relation} {r.seed.title}` end))
		line("references", each(found.references, function(r) return `{r.name} {r.path} {r.url}` end))
		line("files", each(found.files, function(f) return `{f.name} {f.path} {f.size}` end))
		return ui.col({ grow = 1 }, parts)
	end,
}
"#;

fn page_module() -> ModuleSourceEvent {
    ModuleSourceEvent {
        module: "page".into(),
        title: "page".into(),
        profile_id: ProfileID::new("work"),
        version: 1,
        files: BTreeMap::from([("panel.luau".to_owned(), PAGE.to_owned())]),
        screens: vec![ModuleScreen {
            name: "panel".into(),
            place: attn_protocol::ModulePlace::Tile,
            script: Some("panel.luau".into()),
            ..ModuleScreen::default()
        }],
        ..ModuleSourceEvent::new()
    }
}

/// A tile of a screen that reads one seed, and every document that the home was asked for and has yet to send.
struct Reading {
    world: World,
    asked: Arc<Mutex<Vec<Value>>>,
}

impl Reading {
    fn open() -> Reading {
        let mut state = one_desktop(vec![session("a1", "working")]);
        (state.settings.get_or_insert_default()).insert("modules_enabled".into(), "true".into());
        let desktop = &mut state.desktops.as_mut().expect("one desktop")[0];
        let tile = json!({"type": "tile", "tile_id": "t", "tile_kind": "module",
            "tile_params": json!({"module": "page", "screen": "panel"}).to_string()});
        desktop.tree_json = row(vec![pane("p0"), tile]).to_string();
        let daemon = Daemon::scripted().state(state);
        let asked: Arc<Mutex<Vec<Value>>> = Arc::default();
        let heard = asked.clone();
        daemon.on("seed_document_get", move |request| {
            heard
                .lock()
                .unwrap()
                .push(serde_json::to_value(request).unwrap());
            vec![]
        });
        let mut world = World::start_sized(daemon, (1600.0, 900.0));
        world.open_desktop();
        world.daemon.emit(page_module());
        world.settle();
        Reading { world, asked }
    }

    fn says(&self, key: &str) -> String {
        says(&self.world, key).unwrap_or_default()
    }

    fn press(&mut self, key: &str) {
        (self.world).input_at_rest(|app| app.click(Target::key(key)));
    }

    /// The one document that the screen waits for: the request, the seed and how many notes it asks for.
    fn takes(&self) -> (String, String, i64) {
        let mut asked = self.asked.lock().unwrap();
        assert_eq!(asked.len(), 1, "documents that wait: {asked:?}");
        let asked = asked.remove(0);
        let text = |name: &str| asked[name].as_str().unwrap().to_owned();
        let notes = asked["notes_limit"].as_i64().unwrap();
        (text("request_id"), text("seed_id"), notes)
    }

    fn asks_nothing(&self, when: &str) {
        assert_eq!(*self.asked.lock().unwrap(), Vec::<Value>::new(), "{when}");
    }

    fn answers(&mut self, request: &str, answer: Result<SeedDocument, &str>) {
        self.world.daemon.emit(SeedDocumentGetResultMessage {
            request_id: request.into(),
            success: answer.is_ok(),
            error: answer.as_ref().err().map(|why| (*why).into()),
            document: answer.ok(),
            ..SeedDocumentGetResultMessage::new()
        });
        self.world.settle();
    }

    fn something_happens_to(&mut self, touched: &str) {
        self.world.daemon.emit(GardenSeedsChangedMessage {
            profile_id: ProfileID::new("work"),
            order: vec!["s-far".into()],
            total: 1,
            touched: Some(vec![touched.into()]),
            ..GardenSeedsChangedMessage::new()
        });
        self.world.settle();
    }

    fn a_seed_changes(&mut self, seed: Seed) {
        self.world.daemon.emit(GardenSeedsChangedMessage {
            profile_id: ProfileID::new("work"),
            order: vec![seed.id.clone()],
            total: 1,
            seeds: vec![seed],
            ..GardenSeedsChangedMessage::new()
        });
        self.world.settle();
    }
}

fn seed(id: &str, title: &str) -> Seed {
    Seed {
        id: id.into(),
        title: title.into(),
        status: "growing".into(),
        ..Seed::default()
    }
}

fn user() -> ActorView {
    ActorView {
        name: "Vera".into(),
        r#ref: attn_protocol::ActorRef::new("user"),
    }
}

fn agent() -> ActorView {
    ActorView {
        name: "Mason".into(),
        r#ref: attn_protocol::ActorRef::new("session:gone"),
    }
}

fn relation(label: &str, id: &str) -> SeedRelation {
    SeedRelation {
        label: label.into(),
        seed_id: id.into(),
        ..SeedRelation::default()
    }
}

fn check(id: &str, text: &str, state: &str) -> SeedCheck {
    SeedCheck {
        id: id.into(),
        text: text.into(),
        state: state.into(),
        ..SeedCheck::default()
    }
}

fn gate() -> SeedDocument {
    let judged = SeedCheck {
        report: Some(SeedCheckReport {
            summary: "It swings".into(),
            by: agent(),
            at: "09:00".into(),
            commit: Some("abc".into()),
            evidence: vec![
                SeedCheckEvidence {
                    file: Some("swing.png".into()),
                    changed_since_report: Some(true),
                    ..SeedCheckEvidence::default()
                },
                SeedCheckEvidence {
                    url: Some("https://a.test".into()),
                    ..SeedCheckEvidence::default()
                },
            ],
            ..SeedCheckReport::default()
        }),
        verdict: Some(SeedCheckVerdict {
            confirmed: true,
            by: user(),
            at: "10:00".into(),
            reason: Some("Seen".into()),
        }),
        ..check("C1", "It opens", "confirmed")
    };
    let shared = SeedCheck {
        from: Some("s-yard".into()),
        ..check("C2", "It is dry", "open")
    };
    let removed = SeedCheck {
        removed: true,
        ..check("C3", "It is red", "open")
    };
    let note = |id: &str, body: &str| SeedNote {
        id: id.into(),
        kind: "note".into(),
        author: agent(),
        body: body.into(),
        created_at: "11:00".into(),
        ..SeedNote::default()
    };
    let linked = |path: &str, repository: Option<&str>| SeedLinkedDocument {
        path: Some(path.into()),
        repository: repository.map(Into::into),
        ..SeedLinkedDocument::default()
    };
    SeedDocument {
        seed: Seed {
            body: "Mend **it**".into(),
            planter: user(),
            tender: Some(attn_protocol::PartyView {
                name: "Mason".into(),
                r#ref: attn_protocol::PartyRef::new("session:gone"),
                ..Default::default()
            }),
            authorization: Some(SeedAuthorization {
                text: "Land it".into(),
                set_by: user(),
                set_at: "08:00".into(),
                ..SeedAuthorization::default()
            }),
            checks: Some(vec![judged, shared, removed]),
            ..seed("s-gate", "Gate")
        },
        ancestors: Some(vec![seed("s-farm", "Farm"), seed("s-yard", "Yard")]),
        children: vec![seed("s-hinge", "Hinge")],
        related: Some(vec![seed("s-post", "Post"), seed("s-path", "Path")]),
        relations: Some(vec![
            relation("part-of", "s-yard"),
            relation("blocks", "s-path"),
            relation("has-part", "s-hinge"),
            relation("blocked-by", "s-post"),
            relation("discovered", "s-post"),
        ]),
        notes: vec![note("n-2", "Oiled"), note("n-1", "Rusty")],
        notes_total: 7,
        folder: Some("/seeds/s-gate".into()),
        files: vec![SeedFile {
            filename: "swing.png".into(),
            size: 12,
            ..SeedFile::default()
        }],
        references: vec![
            linked("/docs/plan.md", None),
            linked("docs/in.md", Some("/repo")),
            linked("docs/named.md", Some("acme/shop")),
            SeedLinkedDocument {
                notebook_document_id: Some("journal".into()),
                ..SeedLinkedDocument::default()
            },
            SeedLinkedDocument {
                url: Some("https://b.test".into()),
                ..SeedLinkedDocument::default()
            },
        ],
    }
}

#[test]
fn a_screen_shows_one_whole_seed() {
    let mut reading = Reading::open();
    assert_eq!(reading.says("state"), "not yet");
    let (request, id, notes) = reading.takes();
    assert_eq!((&*id, notes), ("s-gate", 50));
    reading.answers(&request, Ok(gate()));
    for (key, want) in [
        ("state", "read"),
        ("seed", "Gate growing: Mend **it**"),
        ("people", "you Mason"),
        ("allowed", "Land it you 08:00"),
        (
            "checks",
            "C1 It opens confirmed own Mason 09:00 @abc It swings [swing.png true; https://a.test false] you 10:00 Seen; C2 It is dry open s-yard",
        ),
        (
            "notes",
            "n-2 note Mason Oiled 11:00; n-1 note Mason Rusty 11:00 of 7",
        ),
        ("children", "Hinge"),
        ("parents", "Farm; Yard"),
        ("related", "blocks Path; blocked-by Post; discovered Post"),
        (
            "references",
            "plan.md /docs/plan.md nil; in.md /repo/docs/in.md nil; named.md nil nil; journal nil nil; https://b.test nil https://b.test",
        ),
        ("files", "swing.png /seeds/s-gate/swing.png 12"),
    ] {
        assert_eq!(reading.says(key), want, "{key}");
    }
}

#[test]
fn a_screen_reads_its_seed_again_only_when_something_happens_to_a_seed_that_it_shows() {
    let mut reading = Reading::open();
    let (request, ..) = reading.takes();
    reading.answers(&request, Ok(gate()));
    reading.asks_nothing("once the seed is there");
    let far = || seed("s-far", "Far");
    reading.a_seed_changes(far());
    reading.something_happens_to("s-far");
    reading.asks_nothing("after a change to a seed that it does not show");

    for shown in ["s-gate", "s-hinge", "s-farm", "s-post"] {
        reading.something_happens_to(shown);
        let (request, ..) = reading.takes();
        reading.something_happens_to(shown);
        reading.asks_nothing("while it waits for an answer");
        reading.answers(&request, Ok(gate()));
        let (request, ..) = reading.takes();
        let mut oiled = gate();
        oiled.seed.body = format!("After {shown}");
        reading.answers(&request, Ok(oiled));
        assert_eq!(reading.says("seed"), format!("Gate growing: After {shown}"));
    }

    reading.a_seed_changes(Seed {
        edges: vec![SeedEdge {
            kind: "part-of".into(),
            to: "s-gate".into(),
        }],
        ..far()
    });
    let (_, id, _) = reading.takes();
    assert_eq!(id, "s-gate", "a seed that joins it is new in its answer");
}

#[test]
fn fewer_notes_keep_the_former_answer_and_another_seed_does_not() {
    let mut reading = Reading::open();
    let (request, ..) = reading.takes();
    reading.answers(&request, Ok(gate()));
    reading.press("fewer");
    assert_eq!(reading.says("children"), "Hinge");
    let (request, id, notes) = reading.takes();
    assert_eq!((&*id, notes), ("s-gate", 1));
    let mut short = gate();
    short.notes.truncate(1);
    reading.answers(&request, Ok(short));
    assert_eq!(reading.says("notes"), "n-2 note Mason Oiled 11:00 of 7");

    reading.press("other");
    assert_eq!(reading.says("state"), "not yet");
    let (request, id, _) = reading.takes();
    assert_eq!(id, "s-gone");
    reading.answers(&request, Err("no seed s-gone"));
    assert_eq!(reading.says("state"), "no seed s-gone");
    assert_eq!(reading.says("seed"), "no seed");
    for key in [
        "checks",
        "children",
        "parents",
        "related",
        "references",
        "files",
    ] {
        assert_eq!(reading.says(key), "", "{key}");
    }
    assert_eq!(reading.says("notes"), " of 0");
}

#[test]
fn a_dropped_connection_keeps_the_seed_on_screen_and_a_new_one_reads_it_again() {
    let mut reading = Reading::open();
    let (request, ..) = reading.takes();
    reading.answers(&request, Ok(gate()));
    reading.something_happens_to("s-gate");
    reading.takes();

    reading.world.daemon.refuse_connections(true);
    reading.world.daemon.disconnect();
    reading.world.settle();
    assert_eq!(reading.says("state"), "read");
    assert_eq!(reading.says("seed"), "Gate growing: Mend **it**");

    let before = reading.world.daemon.connections();
    reading.world.daemon.refuse_connections(false);
    reading.world.wait_for_reconnect(before);
    let (_, id, _) = reading.takes();
    assert_eq!(id, "s-gate");
}

#[test]
fn a_wrong_read_of_one_seed_says_what_is_wrong() {
    let reading = Reading::open();
    for (key, want) in [
        ("own", "Call store.of(\"attn\").read.seed"),
        ("nameless", "pass the seed's id first"),
        ("many", "notes must be from 0 to 1000, got 1001"),
        ("unknown", "unknown field \"first\". Use only notes"),
    ] {
        let said = reading.says(key);
        assert!(said.contains(want), "{key}: {said:?}");
    }
}
