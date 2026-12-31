use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use attn_protocol::{
    Ask, AskAnswerResultMessage, AutomationDefinitionSummary, AutomationDefinitionsResultMessage,
    AutomationState, AutomationStateRun, AutomationStatesMessage, AutomationVersion,
    AutomationVersionsMessage, AutomationsChangedMessage, InitialStateMessage, ModuleScreen,
    ModuleSourceEvent, Profile, ProfileID, Session, SessionStateChangedMessage,
};
use attn_testkit::tree::{pane, row};
use attn_testkit::{Daemon, Target, World, message};
use serde_json::{Value, json};

use super::asks::{ask, checked, question, sent_answers, update_asks};
use super::bots::{
    arrangement, bot, bot_desktop, bot_session, routine_chat, the_bots_module, with_bots,
};

const MORNING: &str = "Triage new mail and check your seeds for anything due.";

/// The home's automations, answering the app's reads as the daemon does.
#[derive(Clone, Default)]
struct Home(Arc<Mutex<BTreeMap<i64, Held>>>);

type Held = (AutomationState, Vec<AutomationVersion>);

impl Home {
    fn serve(&self, daemon: &Daemon) {
        let home = self.clone();
        daemon.on("automation_states_get", move |request| {
            let asked: Option<Vec<i64>> =
                serde_json::from_value(request["definition_ids"].clone()).unwrap();
            let held = home.0.lock().unwrap();
            message(AutomationStatesMessage {
                profile_id: ProfileID::new("work"),
                automations: (held.values())
                    .map(|(state, _)| state.clone())
                    .filter(|a| asked.as_ref().is_none_or(|ids| ids.contains(&a.id)))
                    .collect(),
                definition_ids: asked,
                ..AutomationStatesMessage::new()
            })
        });
        let home = self.clone();
        daemon.on("automation_versions_get", move |request| {
            let id = request["definition_id"].as_i64().unwrap();
            let held = home.0.lock().unwrap();
            message(AutomationVersionsMessage {
                definition_id: id,
                versions: held[&id].1.clone(),
                ..AutomationVersionsMessage::new()
            })
        });
    }

    fn put(&self, state: AutomationState) {
        let mut held = self.0.lock().unwrap();
        let versions = held.remove(&state.id).map(|(_, versions)| versions);
        held.insert(state.id, (state, versions.unwrap_or_default()));
    }

    /// Saves the automation as a new version, as every change of what it is does.
    fn save(&self, state: AutomationState) {
        self.put(state.clone());
        let mut held = self.0.lock().unwrap();
        held.get_mut(&state.id).unwrap().1.insert(
            0,
            AutomationVersion {
                revision: state.revision,
                name: state.name,
                when: state.when,
                prompt: state.prompt,
                removed: state.removed,
                saved_at: "2026-11-12T08:31:00Z".into(),
            },
        );
    }
}

fn routine(id: i64, name: &str, when: &str, cron: &str) -> AutomationState {
    AutomationState {
        id,
        name: name.into(),
        enabled: true,
        bot: Some("ledger".into()),
        when: when.into(),
        cron: Some(cron.into()),
        prompt: MORNING.into(),
        revision: 1,
        session: Some(attn_protocol::SessionID::new(format!("s-routine-{id}"))),
        ..AutomationState::default()
    }
}

fn ran(id: &str, at: &str, outcome: &str, line: &str) -> AutomationStateRun {
    AutomationStateRun {
        id: id.into(),
        at: at.into(),
        state: "delivered".into(),
        outcome: Some(outcome.into()),
        line: Some(line.to_owned()).filter(|line| !line.is_empty()),
        session: Some(attn_protocol::SessionID::new("s-routine-1")),
    }
}

fn morning() -> AutomationState {
    AutomationState {
        runs: vec![
            ran("r3", "2026-11-12T08:30:00+01:00", "answered", "1 needs you"),
            ran("r2", "2026-11-11T08:30:00+01:00", "no_reply", ""),
            ran(
                "r1",
                "2026-11-10T08:30:00+01:00",
                "failed",
                "The Gmail sign-in expired",
            ),
            ran(
                "r0",
                "2026-11-09T08:30:00+01:00",
                "no_reply",
                "Your inbox holds nothing new.",
            ),
        ],
        ..routine(1, "Morning check-in", "Weekdays at 08:30", "30 8 * * 1-5")
    }
}

fn page_tile() -> Value {
    json!({"type": "tile", "tile_id": "page-tile", "tile_kind": "module",
        "tile_params": json!({"module": "bots", "screen": "page", "subject": {"bot": "ledger"}}).to_string()})
}

fn start(home: &Home, cards: Value) -> World {
    let mut ledger = bot("ledger", "Ledger", "s-ledger");
    ledger.instructions = "Answer concisely.".into();
    ledger.instructions_version = 1;
    let initial = with_bots(
        InitialStateMessage {
            selected_profile_id: Some(ProfileID::new("work")),
            profiles: Some(vec![Profile {
                id: ProfileID::new("work"),
                name: "Work".into(),
                current_desktop_id: "work/desktop_1".into(),
                ..Profile::default()
            }]),
            desktops: Some(vec![bot_desktop("s-ledger", "Ledger", &[page_tile()], 1)]),
            sessions: Some(vec![
                bot_session("s-ledger", "ledger", "Ledger", "idle"),
                routine_chat("s-routine-1", 1, "Morning check-in", "idle"),
            ]),
            bots: Some(vec![ledger]),
            ..InitialStateMessage::new()
        },
        true,
    );
    let daemon = Daemon::scripted().state(initial);
    home.serve(&daemon);
    let mut world = World::start_sized(daemon, (1600.0, 1200.0));
    world.daemon.on(
        "bot_versions_get",
        |_| json!({"event": "bot_versions", "bot": "ledger", "versions": []}),
    );
    world.daemon.emit(the_bots_module());
    world.open_desktop();
    world.daemon.deliver(
        "wire-client/s-ledger",
        1,
        true,
        &json!([{"_tag": "timeline", "timeline": {"conversation": "c1", "rows": cards, "state": {"status": "idle"}}}]),
    );
    world.settle_until("the bot's page draws", |world| has(world, "tab.routines"));
    world
}

fn open_routines(home: &Home) -> World {
    let mut world = start(home, json!([]));
    click(&mut world, "tab.routines");
    world.settle_until("the routines are listed", |world| {
        has(world, "routines.body")
    });
    world
}

fn changed(world: &mut World, id: i64) {
    world.daemon.emit(AutomationsChangedMessage {
        definition_ids: vec![id],
        ..AutomationsChangedMessage::new()
    });
    world.settle();
}

fn answers(world: &World, command: &str, outcome: &'static str, reason: &'static str) {
    world.daemon.on(command, move |request| {
        json!({"event": "command_outcome", "request_id": request["request_id"], "outcome": outcome, "reason": reason})
    });
}

fn click(world: &mut World, key: &str) {
    world.gesture(|app| app.click(Target::key(key)));
    world.settle();
}

fn fill(world: &mut World, key: &str, text: &str) {
    world.gesture(|app| {
        app.click(Target::key(key));
        app.press("mod+a");
        app.press("backspace");
        app.type_text(text);
    });
    world.settle();
}

fn has(world: &World, key: &str) -> bool {
    world.screen().find(Target::key(key)).is_some()
}

fn says(world: &World, key: &str) -> Option<String> {
    let node = world.screen().find(Target::key(key))?;
    node.value.or(node.name)
}

/// The text in the field a module keyed `key`, or `None` when it draws no such field.
fn typed(world: &World, key: &str) -> Option<String> {
    let field = world.screen().find(Target::key(format!("{key}.input")))?;
    Some(field.value.unwrap_or_default())
}

fn words_in(world: &World, key: &str) -> Vec<String> {
    (world.screen().descendants(Target::key(key)).into_iter())
        .filter_map(|node| node.name.or(node.value))
        .collect()
}

/// What a routine's state mark is drawn in: its strongest colour, and whether it is filled.
fn ink(world: &mut World, key: &str) -> &'static str {
    let pixels = world.pixels_when(&format!("tile.page-tile:{key}"), |_| true);
    let (mut green, mut red, mut lit, mut blue) = (0, 0, 0, 0);
    for [r, g, b, a] in pixels.rgba().as_chunks::<4>().0 {
        let (r, g, b, a) = (i32::from(*r), i32::from(*g), i32::from(*b), i32::from(*a));
        if a < 128 {
            continue;
        }
        green += usize::from(g > r + 40 && g > b + 20);
        red += usize::from(r > g + 40 && r > b + 40);
        lit += usize::from(r > 70 && (r - g).abs() < 20);
        blue += usize::from(b > r + 40 && b > g - 20);
    }
    match (green, red, lit, blue) {
        (g, _, _, _) if g > 20 => "green",
        (_, r, _, _) if r > 3 => "red",
        (_, _, _, b) if b > 20 => "working",
        (_, _, l, _) if l > 5 => "grey",
        _ => "none",
    }
}

fn last(world: &World, command: &str) -> Value {
    let sent = world.daemon.sent_of(command);
    let sent = sent.last().unwrap_or_else(|| panic!("no {command} sent"));
    let mut sent = Value::clone(sent);
    sent.as_object_mut().unwrap().remove("request_id");
    sent.as_object_mut().unwrap().remove("cmd");
    sent
}

#[test]
fn the_routines_tab_lists_a_bots_routines_with_state_schedule_and_switch() {
    let home = Home::default();
    let mut world = open_routines(&home);
    assert_eq!(
        says(&world, "routines.none").as_deref(),
        Some("No routines yet.")
    );

    home.put(morning());
    home.put(AutomationState {
        runs: vec![ran("q1", "2026-11-11T18:00:00+01:00", "no_reply", "")],
        ..routine(2, "Evening journal", "Weekdays at 18:00", "0 18 * * 1-5")
    });
    home.put(AutomationState {
        enabled: false,
        runs: vec![ran(
            "f1",
            "2026-11-11T18:00:00+01:00",
            "cut_short",
            "The run was cut short",
        )],
        ..routine(3, "Domains", "Every day at 07:00", "0 7 * * *")
    });
    home.put(routine(
        4,
        "Friday review",
        "Fridays at 16:00",
        "0 16 * * 5",
    ));
    home.put(AutomationState {
        bot: Some("pike".into()),
        ..routine(5, "Of another bot", "", "")
    });
    home.put(AutomationState {
        bot: None,
        ..routine(6, "Of no bot", "", "")
    });
    home.put(AutomationState {
        removed: true,
        ..routine(7, "Removed", "", "")
    });
    world.daemon.emit(AutomationsChangedMessage {
        definition_ids: (1..=7).collect(),
        ..AutomationsChangedMessage::new()
    });
    world.settle_until("the routines draw", |world| has(world, "routine.1.when"));

    let listed: Vec<_> = (1..=7)
        .filter_map(|id| {
            Some((
                says(&world, &format!("routine.{id}.open"))?,
                says(&world, &format!("routine.{id}.when"))?,
                world
                    .screen()
                    .get(Target::role("switch").name(says(&world, &format!("routine.{id}.open"))?))
                    .is("checked"),
            ))
        })
        .collect();
    assert_eq!(
        listed,
        [
            ("Morning check-in".into(), "Weekdays at 08:30".into(), true),
            ("Evening journal".into(), "Weekdays at 18:00".into(), true),
            ("Domains".into(), "Every day at 07:00".into(), false),
            ("Friday review".into(), "Fridays at 16:00".into(), true),
        ]
    );
    let inks: Vec<_> = (1..=4)
        .map(|id| ink(&mut world, &format!("routine.{id}.mark")))
        .collect();
    assert_eq!(inks, ["green", "grey", "red", "none"]);

    answers(&world, "routine_set", "ok", "");
    world.gesture(|app| app.click(Target::role("switch").name("Evening journal")));
    world.settle();
    assert_eq!(
        last(&world, "routine_set"),
        json!({"routine": 2, "enabled": false})
    );
    home.put(AutomationState {
        enabled: false,
        ..routine(2, "Evening journal", "Weekdays at 18:00", "0 18 * * 1-5")
    });
    changed(&mut world, 2);
    world.settle_until("the switch shows off", |world| {
        !world
            .screen()
            .get(Target::role("switch").name("Evening journal"))
            .is("checked")
    });
}

#[test]
fn a_time_that_is_no_clock_time_never_becomes_a_schedule() {
    let home = Home::default();
    let mut world = open_routines(&home);
    answers(&world, "routine_new", "refused", "cron must be valid");
    click(&mut world, "routine.new");
    fill(&mut world, "routine.name", "Call the dentist");
    fill(&mut world, "routine.prompt", "Remind me.");
    for kind in ["days", "monthly"] {
        click(&mut world, &format!("routine.kind.{kind}"));
        fill(&mut world, "routine.time", "9");
        click(&mut world, "routine.save");
        world.settle_until("the form says why", |world| {
            has(world, "routine.form.refused")
        });
        let sent = last(&world, "routine_new");
        let fields = sent["cron"].as_str().unwrap().split_whitespace().count();
        assert_eq!(fields, 4, "{kind}: {sent}");
    }
}

#[test]
fn the_form_makes_a_routine_with_each_kind_of_when_and_keeps_its_fields_when_refused() {
    let home = Home::default();
    let mut world = open_routines(&home);
    type Choose = fn(&mut World);
    let kinds: [(&str, Choose, Value); 6] = [
        (
            "every",
            |world| {
                click(world, "routine.every");
                click(world, "routine.every.menu.0 */2 * * *");
            },
            json!({"cron": "0 */2 * * *"}),
        ),
        (
            "days",
            |world| {
                click(world, "routine.days.Tue");
                click(world, "routine.days.Sun");
                fill(world, "routine.time", "8:30");
            },
            json!({"cron": "30 8 * * 0,1,3-5"}),
        ),
        (
            "monthly",
            |world| {
                fill(world, "routine.day", "15");
                fill(world, "routine.time", "07:05");
            },
            json!({"cron": "5 7 15 * *"}),
        ),
        (
            "once",
            |world| {
                assert_eq!(typed(world, "routine.date").as_deref(), Some("Fri, Nov 13"));
                fill(world, "routine.date", "Sat 2 Jan");
                fill(world, "routine.time", "9:00");
            },
            json!({"at": "2027-01-02T09:00"}),
        ),
        (
            "once",
            |world| {
                fill(world, "routine.date", "Fri, Jan 7, 2028");
                fill(world, "routine.time", "9:00");
            },
            json!({"at": "2028-01-07T09:00"}),
        ),
        (
            "cron",
            |world| fill(world, "routine.cron", "0 9,17 * * *"),
            json!({"cron": "0 9,17 * * *"}),
        ),
    ];
    for (kind, choose, when) in kinds {
        click(&mut world, "routine.new");
        fill(&mut world, "routine.name", "Call the dentist");
        click(&mut world, &format!("routine.kind.{kind}"));
        choose(&mut world);
        fill(&mut world, "routine.prompt", "Remind me.");

        answers(
            &world,
            "routine_new",
            "refused",
            "the bot Ledger has the routine Call the dentist already",
        );
        click(&mut world, "routine.save");
        world.settle_until("the form says why", |world| {
            has(world, "routine.form.refused")
        });
        assert_eq!(
            says(&world, "routine.form.refused").as_deref(),
            Some("the bot Ledger has the routine Call the dentist already")
        );
        assert_eq!(
            typed(&world, "routine.name").as_deref(),
            Some("Call the dentist")
        );
        assert_eq!(
            typed(&world, "routine.prompt").as_deref(),
            Some("Remind me.")
        );

        answers(&world, "routine_new", "ok", "");
        click(&mut world, "routine.save");
        world.settle_until("the form closes", |world| !has(world, "routine.form"));
        let sent = last(&world, "routine_new");
        let mut want = json!({"bot": "ledger", "name": "Call the dentist", "prompt": "Remind me."});
        want.as_object_mut()
            .unwrap()
            .extend(when.as_object().unwrap().clone());
        assert_eq!(
            sent, want,
            "{kind}: with no time zone, it follows the home's clock"
        );
    }
}

#[test]
fn the_form_shows_a_named_time_zone_beside_each_kind_of_when_and_a_save_keeps_it() {
    let home = Home::default();
    home.put(morning());
    home.put(AutomationState {
        time_zone: Some("America/New_York".into()),
        ..routine(
            2,
            "Market",
            "Weekdays at 16:00, New York time",
            "0 16 * * 1-5",
        )
    });
    let mut world = open_routines(&home);
    click(&mut world, "routine.1.open");
    click(&mut world, "routine.edit");
    assert!(
        !has(&world, "routine.zone"),
        "a routine on the home's clock names no time zone"
    );
    click(&mut world, "routines.back");

    click(&mut world, "routine.2.open");
    assert_eq!(
        says(&world, "routine.shown.when").as_deref(),
        Some("Weekdays at 16:00, New York time")
    );
    click(&mut world, "routine.edit");
    for kind in ["every", "monthly", "once", "cron", "days"] {
        click(&mut world, &format!("routine.kind.{kind}"));
        assert_eq!(
            says(&world, "routine.zone").as_deref(),
            Some("New York time"),
            "{kind}"
        );
    }
    fill(&mut world, "routine.time", "15:30");
    answers(&world, "routine_set", "ok", "");
    click(&mut world, "routine.save");
    world.settle_until("the form closes", |world| !has(world, "routine.form"));
    assert_eq!(
        last(&world, "routine_set"),
        json!({"routine": 2, "revision": 1, "name": "Market", "cron": "30 15 * * 1-5", "prompt": MORNING}),
        "the save leaves the time zone alone"
    );
}

#[test]
fn an_edit_opens_as_the_routine_is_and_is_refused_once_the_routine_moved_on() {
    let home = Home::default();
    home.put(AutomationState {
        revision: 4,
        ..morning()
    });
    home.put(AutomationState {
        cron: None,
        at: Some("2026-12-19T09:00".into()),
        ..routine(
            2,
            "Call the dentist",
            "Once on Sat, Dec 19, 2026 at 09:00",
            "",
        )
    });
    home.put(routine(
        3,
        "Office hours",
        "Every 30 minutes, 08:00 to 17:59",
        "*/30 8-17 * * *",
    ));
    let mut world = open_routines(&home);
    let opened = |world: &mut World, id: i64| {
        click(world, &format!("routine.{id}.open"));
        click(world, "routine.edit");
        ([
            "routine.name",
            "routine.time",
            "routine.date",
            "routine.cron",
        ])
        .iter()
        .map(|key| typed(world, key).unwrap_or_default())
        .collect::<Vec<_>>()
    };
    assert_eq!(
        opened(&mut world, 2),
        ["Call the dentist", "09:00", "Sat, Dec 19", ""]
    );
    click(&mut world, "routines.back");
    assert_eq!(
        opened(&mut world, 3),
        ["Office hours", "", "", "*/30 8-17 * * *"]
    );
    click(&mut world, "routines.back");
    assert_eq!(opened(&mut world, 1), ["Morning check-in", "08:30", "", ""]);

    fill(&mut world, "routine.time", "9:15");
    home.put(AutomationState {
        revision: 5,
        name: "Renamed by the bot".into(),
        ..morning()
    });
    changed(&mut world, 1);
    answers(
        &world,
        "routine_set",
        "refused",
        "the routine changed since: it is at revision 5, not 4",
    );
    click(&mut world, "routine.save");
    world.settle_until("the form says why", |world| {
        has(world, "routine.form.refused")
    });
    assert_eq!(
        last(&world, "routine_set"),
        json!({"routine": 1, "revision": 4, "name": "Morning check-in", "cron": "15 9 * * 1-5", "prompt": MORNING}),
        "a save names the revision its form opened with, and leaves the time zone and missed runs alone"
    );
    assert_eq!(typed(&world, "routine.time").as_deref(), Some("9:15"));

    click(&mut world, "routine.cancel");
    assert_eq!(
        says(&world, "routine.shown.name").as_deref(),
        Some("Renamed by the bot")
    );
}

#[test]
fn a_routine_lists_the_times_it_skipped_and_the_run_that_still_works() {
    let skipped = |id: &str, at: &str, line: &str| AutomationStateRun {
        id: id.into(),
        at: at.into(),
        state: "skipped".into(),
        line: Some(line.into()),
        ..AutomationStateRun::default()
    };
    const ONCE: &str = "Skipped: the previous run hadn't finished";
    const TWICE: &str = "Skipped 2 times: the previous run hadn't finished";
    let works = AutomationStateRun {
        outcome: None,
        ..ran("r2", "2026-11-11T08:30:00+01:00", "", "")
    };
    let home = Home::default();
    home.put(AutomationState {
        runs: vec![
            skipped("r3", "2026-11-12T08:30:00+01:00", ONCE),
            works,
            skipped("r1", "2026-11-10T08:30:00+01:00", TWICE),
            ran("r0", "2026-11-06T08:30:00+01:00", "answered", "1 needs you"),
        ],
        ..morning()
    });
    let mut world = open_routines(&home);
    assert_eq!(
        ink(&mut world, "routine.1.mark"),
        "working",
        "the routine's mark is that of the run that works, not of the time it skipped"
    );
    click(&mut world, "routine.1.open");
    let runs: Vec<_> = (["r3", "r2", "r1", "r0"].iter())
        .map(|id| {
            (
                says(&world, &format!("run.{id}.line")).unwrap(),
                ink(&mut world, &format!("run.{id}.mark")),
            )
        })
        .collect();
    assert_eq!(
        runs,
        [
            (ONCE.into(), "grey"),
            ("Working".into(), "working"),
            (TWICE.into(), "grey"),
            ("1 needs you".into(), "green"),
        ]
    );
}

#[test]
fn one_routine_shows_its_runs_and_is_run_switched_and_removed() {
    let home = Home::default();
    home.put(morning());
    let mut world = open_routines(&home);
    click(&mut world, "routine.1.open");
    assert_eq!(
        says(&world, "routine.shown.when").as_deref(),
        Some("Weekdays at 08:30")
    );
    assert_eq!(
        says(&world, "routine.shown.prompt").as_deref(),
        Some(MORNING)
    );
    let runs: Vec<_> = (["r3", "r2", "r1", "r0"].iter())
        .map(|id| {
            let line = says(&world, &format!("run.{id}.at")).unwrap();
            (
                line,
                says(&world, &format!("run.{id}.line")).unwrap(),
                ink(&mut world, &format!("run.{id}.mark")),
            )
        })
        .collect();
    assert_eq!(
        runs,
        [
            ("Today 08:30".into(), "1 needs you".into(), "green"),
            (
                "Wed, Nov 11 08:30".into(),
                "Nothing to report".into(),
                "grey"
            ),
            (
                "Tue, Nov 10 08:30".into(),
                "The Gmail sign-in expired".into(),
                "red"
            ),
            (
                "Mon, Nov 9 08:30".into(),
                "Your inbox holds nothing new.".into(),
                "grey"
            ),
        ]
    );

    answers(
        &world,
        "routine_run",
        "refused",
        "the routine Morning check-in is working",
    );
    click(&mut world, "routine.run");
    world.settle_until("the page says why", |world| has(world, "routine.refused"));
    assert_eq!(last(&world, "routine_run"), json!({"routine": 1}));

    answers(&world, "routine_set", "ok", "");
    click(&mut world, "routine.shown.switch");
    assert_eq!(
        last(&world, "routine_set"),
        json!({"routine": 1, "enabled": false})
    );
    assert!(!has(&world, "routine.refused"));

    answers(&world, "routine_remove", "ok", "");
    click(&mut world, "routine.remove");
    assert_eq!(
        last(&world, "routine_remove"),
        json!({"routine": 1, "revision": 1})
    );
    home.save(AutomationState {
        removed: true,
        revision: 2,
        ..morning()
    });
    changed(&mut world, 1);
    world.settle_until("the list is empty", |world| has(world, "routines.none"));
}

fn shows_the_run_beside_the_bot_chat(world: &mut World) {
    assert_eq!(
        last(world, "desktop_show_session"),
        json!({"session_id": "s-routine-1", "beside_session_id": "s-ledger"})
    );
    let mut desktop = bot_desktop("s-ledger", "Ledger", &[page_tile()], 9);
    desktop.tree_json = row(vec![pane("p-bot"), pane("p-run"), page_tile()]).to_string();
    let mut run = desktop.panes[0].clone();
    run.pane_id = "p-run".into();
    run.session_id = attn_protocol::SessionID::new("s-routine-1");
    desktop.panes.push(run);
    desktop.active_pane_id = "p-run".into();
    world.daemon.emit(arrangement(desktop));
    world.settle_until("the routine chat shows", |world| has(world, "tile.p-run"));
    let left = |key: &str| world.screen().bounds(Target::key(key)).expect("a tile")[0];
    assert!(
        left("tile.p-bot") < left("tile.p-run"),
        "the run stands beside the bot chat"
    );
}

fn change(entry: i64, change: &str, version: i64, text: &str) -> Value {
    json!({"_tag": "card", "id": format!("card/c{entry}"), "entry": entry, "module": "bots", "screen": "change",
        "subject": {"bot": "ledger", "what": "routine", "routine": 1, "name": "Morning check-in",
                    "change": change, "version": version}, "text": text})
}

fn card(entry: i64) -> String {
    format!("tile.s-ledger/card/c{entry}.render")
}

fn offers(world: &World, entry: i64) -> Vec<String> {
    (world
        .screen()
        .descendants(Target::key(card(entry)))
        .into_iter())
    .filter(|node| node.role == "button")
    .filter_map(|node| node.name)
    .collect()
}

#[test]
fn a_routines_newest_change_reverts_and_a_removal_brings_it_back() {
    let home = Home::default();
    home.save(morning());
    let zoned = "Weekdays at 08:30, New York time · Skip missed runs";
    home.save(AutomationState {
        when: zoned.into(),
        revision: 2,
        ..morning()
    });
    let cards = [
        change(1, "made", 1, "Made the routine Morning check-in"),
        change(2, "changed", 2, "Changed the routine Morning check-in"),
    ];
    let mut world = start(&home, json!(cards));
    world.settle_until("the cards draw", |world| !offers(world, 2).is_empty());
    assert_eq!(
        offers(&world, 1),
        ["Open routine"],
        "an older change offers no Revert"
    );
    assert_eq!(offers(&world, 2), ["Revert", "Open routine"]);
    let lines = |world: &World, entry| {
        words_in(world, &card(entry))
            .iter()
            .flat_map(|t| t.lines().map(str::to_owned).collect::<Vec<_>>())
            .collect::<Vec<_>>()
    };
    for (entry, line) in [
        (1, "Made the routine Morning check-in"),
        (1, "+ Morning check-in · Weekdays at 08:30"),
        (2, "Changed the routine Morning check-in"),
        (2, "− Morning check-in · Weekdays at 08:30"),
        (
            2,
            "+ Morning check-in · Weekdays at 08:30, New York time · Skip missed runs",
        ),
    ] {
        assert!(
            lines(&world, entry).iter().any(|l| l == line),
            "{line:?} is not in {:?}",
            lines(&world, entry)
        );
    }

    world.gesture(|app| app.click(Target::role("button").name("Revert")));
    world.settle();
    assert_eq!(
        last(&world, "routine_revert"),
        json!({"routine": 1, "revision": 2})
    );
    answers(&world, "routine_revert", "ok", "");

    home.save(AutomationState {
        removed: true,
        revision: 3,
        ..morning()
    });
    let removed = change(3, "removed", 3, "Removed the routine Morning check-in");
    let mut rows = cards.to_vec();
    rows.push(removed);
    let mut world = start(&home, json!(rows));
    world.settle_until("the removal draws", |world| !offers(world, 3).is_empty());
    assert_eq!(offers(&world, 3), ["Revert"]);
    assert!(
        offers(&world, 1).is_empty() && offers(&world, 2).is_empty(),
        "a removed routine cannot be opened"
    );

    home.save(AutomationState {
        revision: 4,
        when: zoned.into(),
        ..morning()
    });
    rows.push(change(
        4,
        "restored",
        4,
        "Restored the routine Morning check-in",
    ));
    let mut world = start(&home, json!(rows));
    world.settle_until("the restoring card draws", |world| {
        !offers(world, 4).is_empty()
    });
    assert!(lines(&world, 4).contains(&"Restored the routine Morning check-in".to_owned()));
    assert_eq!(offers(&world, 4), ["Revert", "Open routine"]);
    assert!(offers(&world, 3).is_empty());

    world.gesture(|app| app.click(Target::role("button").name("Open routine")));
    world.settle_until("the page shows the routine", |world| {
        has(world, "routine.shown.name")
    });
}

#[test]
fn the_making_card_of_a_one_time_routine_whose_time_has_passed_has_no_buttons() {
    let home = Home::default();
    home.save(morning());
    let mut world = start(
        &home,
        json!([change(1, "made", 1, "Made the routine Morning check-in")]),
    );
    world.settle_until("the card draws", |world| offers(world, 1).len() == 2);
    home.save(AutomationState {
        removed: true,
        revision: 2,
        ..morning()
    });
    changed(&mut world, 1);
    world.settle_until("the buttons go", |world| offers(world, 1).is_empty());
    assert!(words_in(&world, &card(1)).contains(&"Made the routine Morning check-in".to_owned()));
}

const FIRST_CHOICE: &str = "question.ask/a-first.asks.q.q1.choice.0";

fn what_first() -> Ask {
    ask(
        "a-first",
        "s-ledger",
        "What first?",
        1,
        vec![question(
            "q1",
            "one",
            "What first?",
            &["List my subscriptions", "Find renewals"],
        )],
    )
}

fn asked(entry: i64) -> Value {
    json!({"_tag": "card", "id": format!("card/c{entry}"), "entry": entry, "module": "bots", "screen": "question",
        "subject": {"ask": "a-first"}, "text": "Asked you: What first?"})
}

#[test]
fn a_question_between_routine_cards_answers_with_one_press_and_leaves_them_their_buttons() {
    let home = Home::default();
    home.save(morning());
    let failed = json!({"_tag": "card", "id": "card/c3", "entry": 3, "module": "bots", "screen": "run",
        "subject": {"bot": "ledger", "routine": 1, "name": "Morning check-in", "run": "r1",
                    "at": "2026-11-12T08:30:00+01:00", "line": "The network is down", "session": "s-routine-1"},
        "text": "Morning check-in · 08:30 · The network is down"});
    let made = change(1, "made", 1, "Made the routine Morning check-in");
    let mut world = start(&home, json!([made, asked(2), failed]));
    world.daemon.on("ask_answer", |request| {
        message(AskAnswerResultMessage {
            request_id: request["request_id"].as_str().unwrap().into(),
            ask_id: request["ask_id"].as_str().unwrap().into(),
            success: true,
            ..AskAnswerResultMessage::new()
        })
    });
    update_asks(&mut world, vec![what_first()]);
    world.settle_until("the three cards draw", |world| {
        !offers(world, 1).is_empty() && has(world, FIRST_CHOICE) && has(world, "run.open")
    });

    click(&mut world, FIRST_CHOICE);
    assert_eq!(sent_answers(&world).len(), 1);
    assert!(checked(&world, FIRST_CHOICE));
    assert_eq!(offers(&world, 1), ["Revert", "Open routine"]);
    click(&mut world, "run.open");
    shows_the_run_beside_the_bot_chat(&mut world);
}

#[test]
fn a_message_whose_agent_did_not_start_shows_why_on_a_card_also_after_a_card_came_below_it() {
    let home = Home::default();
    home.save(morning());
    let said = json!({"_tag": "user", "id": "u1", "entry": 1, "author": {"id": "ana", "name": "Ana"},
        "text": "Which receipts came in?"});
    let failed = json!({"_tag": "end", "id": "end/u1", "entry": 2, "outcome": "failed", "at": 1794475860000_i64,
        "notStarted": true, "harness": "codex",
        "failure": super::chat_tile::failure("not_started", "The agent did not start.", "open /home/ana/agent-key: permission denied")});
    let made = change(3, "made", 1, "Made the routine Morning check-in");
    let mut world = start(&home, json!([said, failed, made]));
    world.daemon.emit(SessionStateChangedMessage {
        session: Session {
            failure: Some(attn_protocol::ChatFailureKind::NotStarted),
            ..bot_session("s-ledger", "ledger", "Ledger", "idle")
        },
        ..SessionStateChangedMessage::new()
    });
    world.settle_until("the card draws", |world| !offers(world, 3).is_empty());

    let failed = "tile.p-bot.chat.failed.end/u1";
    let named = |world: &World, part: &str| {
        let key = Target::key(format!("{failed}.{part}"));
        world.screen().get(key).name.unwrap_or_default()
    };
    assert_eq!(named(&world, "card"), "Agent did not start");
    click(&mut world, &format!("{failed}.details"));
    assert_eq!(
        named(&world, "error"),
        "open /home/ana/agent-key: permission denied"
    );

    click(&mut world, &format!("{failed}.dismiss"));
    assert_eq!(world.daemon.sent_of("chat_dismiss_failure").len(), 1);
}

#[test]
fn a_run_that_did_not_start_unfolds_its_error_and_run_now_by_press_and_by_key() {
    let home = Home::default();
    home.save(morning());
    let error = "start the agent:\nopen /home/ana/agent-key: permission denied";
    let unstarted = json!({"_tag": "card", "id": "card/run-not-started/r1", "entry": 1, "module": "bots", "screen": "run",
        "subject": {"bot": "ledger", "routine": 1, "name": "Morning check-in", "run": "r1",
                    "at": "2026-11-12T08:30:00+01:00", "not_started": true, "error": error},
        "text": "Morning check-in · 08:30 · did not start: start the agent:"});
    let mut world = start(&home, json!([unstarted]));
    world.settle_until("the run's line draws", |world| has(world, "run.fold"));
    let is = |world: &World, state: &str| world.screen().get(Target::key("run.fold")).is(state);
    assert_eq!(
        says(&world, "run.line").as_deref(),
        Some("Morning check-in · 08:30 · did not start")
    );
    assert_eq!(
        says(&world, "run.fold").as_deref(),
        Some("Morning check-in, 08:30, did not start")
    );
    assert!(is(&world, "collapsed") && !has(&world, "run.error") && !has(&world, "run.open"));

    let mut stops = Vec::new();
    while !is(&world, "focused") {
        world.gesture(|app| app.press("tab"));
        let stop = world.screen().focused().and_then(|node| node.key);
        assert!(
            !stops.contains(&stop),
            "Tab never reaches the line: {stops:?}"
        );
        stops.push(stop);
    }
    world.gesture(|app| app.press("space"));
    world.settle();
    assert!(is(&world, "expanded"));
    assert_eq!(says(&world, "run.error").as_deref(), Some(error));

    answers(
        &world,
        "routine_run",
        "refused",
        "the routine Morning check-in is working",
    );
    click(&mut world, "run.again");
    world.settle_until("the line says why", |world| has(world, "run.refused"));
    assert_eq!(last(&world, "routine_run"), json!({"routine": 1}));
    assert_eq!(
        says(&world, "run.refused").as_deref(),
        Some("the routine Morning check-in is working")
    );
    answers(&world, "routine_run", "ok", "");
    click(&mut world, "run.again");
    world.settle_until("the refusal goes", |world| !has(world, "run.refused"));
    assert_eq!(world.daemon.sent_of("routine_run").len(), 2);

    click(&mut world, "run.fold");
    assert!(is(&world, "collapsed") && !has(&world, "run.error") && !has(&world, "run.again"));
    click(&mut world, "run.fold");
    assert!(is(&world, "expanded") && has(&world, "run.again"));
}

#[test]
fn a_routines_chat_whose_agent_did_not_start_names_the_bot() {
    let home = Home::default();
    home.save(morning());
    let mut world = open_routines(&home);
    click(&mut world, "routine.1.open");
    click(&mut world, "run.r2.open");
    shows_the_run_beside_the_bot_chat(&mut world);
    let failed = json!({"_tag": "end", "id": "end/p1", "entry": 1, "outcome": "failed", "at": 1794475860000_i64,
        "notStarted": true, "harness": "codex",
        "failure": super::chat_tile::failure("not_started", "The agent did not start.", "permission denied")});
    world.daemon.deliver(
        "wire-client/s-routine-1",
        1,
        true,
        &json!([{"_tag": "timeline", "timeline": {"conversation": "c2", "rows": [failed], "state": {"status": "idle"}}}]),
    );
    let title = "tile.p-run.chat.failed.end/p1.fold";
    world.settle_until("the line draws", |world| has(world, title));
    assert_eq!(says(&world, title).as_deref(), Some("Agent did not start"));
}

#[test]
fn a_failed_runs_line_a_routines_message_and_a_row_of_runs_open_the_run_beside_the_bot_chat() {
    let failed = json!({"_tag": "card", "id": "card/c1", "entry": 1, "module": "bots", "screen": "run",
        "subject": {"bot": "ledger", "routine": 1, "name": "Morning check-in", "run": "r1",
                    "at": "2026-11-12T08:30:00+01:00", "line": "Claude's usage limit is reached until 14:00",
                    "session": "s-routine-1"},
        "text": "Morning check-in · 08:30 · Claude's usage limit is reached until 14:00"});
    let told = json!({"_tag": "attn", "id": "n1", "entry": 2, "at": 1794475860000_i64, "text": "The rent is paid.",
        "from": {"kind": "automation", "id": "1", "name": "Morning check-in", "session": "s-routine-1"}});
    let open_run = |keys: &[&str]| {
        let home = Home::default();
        home.save(morning());
        let mut world = start(&home, json!([failed, told]));
        world.settle_until("the run's line draws", |world| has(world, "run.open"));
        assert_eq!(
            says(&world, "run.line").as_deref(),
            Some("Morning check-in · 08:30  Claude's usage limit is reached until 14:00")
        );
        for key in keys {
            click(&mut world, key);
        }
        shows_the_run_beside_the_bot_chat(&mut world);
    };
    open_run(&["run.open"]);
    open_run(&["tile.p-bot.chat.source.n1"]);
    open_run(&["tab.routines", "routine.1.open", "run.r2.open"]);
}

#[test]
fn an_idle_page_and_chat_with_cards_draw_nothing() {
    let home = Home::default();
    home.save(morning());
    let mut world = start(
        &home,
        json!([change(1, "made", 1, "Made the routine Morning check-in")]),
    );
    click(&mut world, "tab.routines");
    click(&mut world, "routine.1.open");
    world.settle_until("the card draws", |world| offers(world, 1).len() == 2);
    world.advance(Duration::from_secs(6));
    world.settle();
    let (frames, sent) = (world.window_frames(), world.daemon.sent().len());
    assert!(
        world.runtime_rests_for(Duration::from_secs(3600)),
        "something waits to draw at {:?}, now {:?}",
        world.runtime().wake_deadline(),
        world.now()
    );
    assert_eq!(
        (world.window_frames(), world.daemon.sent().len()),
        (frames, sent)
    );
}

const READER: &str = r#"
local ui = require("@rune/ui")
local store = require("@attn/store")
local from_attn = store.of("attn")
return {
	render = function()
		local said = {}
		for id, a in from_attn.read.value("automations") or {} do
			table.insert(said, id .. " " .. a.name .. " " .. a.when .. " " .. #a.runs .. " " .. tostring(a.versions and #a.versions))
		end
		table.sort(said)
		return ui.text(table.concat(said, "; "), { key = "reader.said" })
	end,
}
"#;

#[test]
fn a_module_that_is_not_built_in_reads_every_automation_and_the_versions_its_subject_names() {
    let home = Home::default();
    home.save(morning());
    home.save(AutomationState {
        bot: None,
        ..routine(2, "PR reviewer", "When GitHub asks for a review", "")
    });
    let mut world = start(&home, json!([]));
    world.daemon.emit(ModuleSourceEvent {
        module: "reader".into(),
        title: "Reader".into(),
        profile_id: ProfileID::new("work"),
        version: 1,
        files: BTreeMap::from([("panel.luau".to_owned(), READER.to_owned())]),
        screens: vec![ModuleScreen {
            name: "panel".into(),
            place: attn_protocol::ModulePlace::Tile,
            script: Some("panel.luau".into()),
            ..ModuleScreen::default()
        }],
        ..ModuleSourceEvent::new()
    });
    let reader = json!({"type": "tile", "tile_id": "reader-tile", "tile_kind": "module",
        "tile_params": json!({"module": "reader", "screen": "panel", "subject": {"automation": 2}}).to_string()});
    world
        .daemon
        .emit(arrangement(bot_desktop("s-ledger", "Ledger", &[reader], 2)));
    world.settle_until("the module reads the automations", |world| {
        says(world, "tile.reader-tile.render").as_deref()
            == Some("1 Morning check-in Weekdays at 08:30 4 nil; 2 PR reviewer When GitHub asks for a review 0 1")
    });
}

#[test]
fn the_automations_panel_lists_no_routine() {
    let home = Home::default();
    let mut world = start(&home, json!([]));
    world.daemon.on("automation_definitions_get", |_| {
        message(AutomationDefinitionsResultMessage {
            success: true,
            definitions: Some(vec![
                AutomationDefinitionSummary {
                    id: 1,
                    name: "Morning check-in".into(),
                    bot: Some("ledger".into()),
                    ..AutomationDefinitionSummary::default()
                },
                AutomationDefinitionSummary {
                    id: 2,
                    name: "PR reviewer".into(),
                    ..AutomationDefinitionSummary::default()
                },
            ]),
            ..AutomationDefinitionsResultMessage::new()
        })
    });
    click(&mut world, "titlebar.automations");
    world.settle_until("the panel lists", |world| {
        !words_in(world, "automations.list").is_empty()
    });
    let listed = words_in(&world, "automations.list").join("\n");
    assert!(
        listed.contains("PR reviewer") && !listed.contains("Morning check-in"),
        "{listed}"
    );
}
