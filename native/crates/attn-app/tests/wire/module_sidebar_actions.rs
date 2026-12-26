//! Every part and action of attn's own sidebar with the attention queue flow on, run once on attn's
//! sidebar and once on the Sessions module's screen that replaces it: the same request leaves the
//! app, or the same change shows, and what the home answers reaches the screen only once it does.

use attn_app::Action;
use attn_protocol::{
    AutomationProvenance, CrewMember, Desktop, InitialStateMessage, LaunchDesktopSetting,
    ModuleScreen, ModuleSourceEvent, NotificationsUpdatedMessage, OutpostInfo, PhonePairing,
    PhonesUpdatedMessage, ProfileArrangementChangedMessage, Session, SessionDelegationRole,
    SessionPullRequest, SessionPushBell, SessionStateChangedMessage, SessionUnregisteredMessage,
    SettingsUpdatedMessage, TilePoint, TileRequestMessage,
};
use std::collections::BTreeMap;

use attn_testkit::tree::row;
use attn_testkit::{Daemon, Target, VIEWPORT, World};
use rune::Key;
use serde_json::{Value, json};

use super::asks::{ask, prose};
use super::module_kept_data::{data_changed, every_module_of, keep_data};
use super::modules::the_sessions_module;
use super::queue::{
    ago, changes, crew, daemon_shows, one_desktop, plain, queue, slotted, snoozed, tending, turn,
};
use super::sidebar::{chord, desktop, pane, session, state};
use super::terminal_ids::slugged;

pub(super) const MODULE_SCREEN: &str = "sessions/sessions";
const REFUSED: &str = "the home refused it";

/// One action of attn's sidebar: the world it starts from, what leads up to it, the person's
/// press, what it changes, and the command whose outcome the home answers, if any.
struct Act {
    name: &'static str,
    world: fn() -> InitialStateMessage,
    prepare: fn(&mut World),
    press: fn(&mut World),
    seen: fn(&World) -> Value,
    home: Option<&'static str>,
}

pub(super) fn started(initial: InitialStateMessage, screen: &str) -> World {
    started_sized(initial, screen, VIEWPORT)
}

pub(super) fn started_sized(
    mut initial: InitialStateMessage,
    screen: &str,
    size: (f32, f32),
) -> World {
    let settings = initial.settings.get_or_insert_with(Default::default);
    settings.insert("modules_enabled".into(), "true".into());
    settings.insert("queue_mode_enabled".into(), "true".into());
    settings.insert("sidebar.screen".into(), screen.into());
    let world = World::start_sized(Daemon::scripted().state(initial), size);
    keep_data(&world, "sessions");
    world.daemon.emit(the_sessions_module());
    let mut world = world;
    let module = !screen.is_empty();
    world.settle_until("the sidebar draws its queue", |world| {
        has(world, "module.sidebar") == module && has(world, "sidebar.queue")
    });
    while !world.runtime_rests_for(std::time::Duration::from_secs(1)) {
        world.advance(std::time::Duration::from_millis(16));
    }
    world
}

pub(super) fn has(world: &World, key: &str) -> bool {
    world.screen().find(Target::key(key)).is_some()
}

fn name(world: &World, key: &str) -> Option<String> {
    world.screen().find(Target::key(key)).and_then(|n| n.name)
}

pub(super) fn click(world: &mut World, key: &str) {
    let key = key.to_owned();
    world.gesture(|app| app.click(Target::key(key)));
}

fn pick(world: &mut World, item: &str) {
    let item = item.to_owned();
    world.gesture(|app| app.click(Target::role("menu-item").name(item)));
}

fn actions_then(world: &mut World, row: &str, item: &str) {
    click(world, &format!("{row}.actions"));
    pick(world, item);
}

/// The `fields` of every `cmd` the app sent, in order, an instant written with or without
/// milliseconds alike.
pub(super) fn sent(world: &World, cmd: &str, fields: &[&str]) -> Value {
    (world.daemon.sent_of(cmd).iter())
        .map(|request| {
            (fields.iter())
                .map(|field| ((*field).to_owned(), instant(&request[*field])))
                .collect::<serde_json::Map<_, _>>()
        })
        .collect()
}

fn instant(value: &Value) -> Value {
    match value.as_str() {
        Some(at) if at.ends_with(".000Z") => json!(at.replace(".000Z", "Z")),
        _ => value.clone(),
    }
}

/// The queue's agent rows top to bottom, by name.
fn rows(world: &World) -> Value {
    (world
        .screen()
        .descendants(Target::key("sidebar.queue"))
        .into_iter())
    .filter(|node| node.role == "list-item")
    .filter_map(|node| node.name)
    .collect()
}

fn open_row(world: &mut World, id: &str) {
    let row = format!("Open {id}");
    world.gesture(|app| app.click(Target::role("list-item").name(row)));
}

/// The words a refusal the app made itself shows: attn's notice, or the screen's own line.
fn refusal(world: &World) -> Option<String> {
    name(world, "notice.text").or_else(|| name(world, "said"))
}

/// The outcome the screen shows of a command it ran.
fn outcome(world: &World) -> Option<String> {
    name(world, "said").or_else(|| name(world, "session.rename.refused"))
}

fn nothing(_: &mut World) {}

fn role(builtin: &str, name: &str) -> Option<SessionDelegationRole> {
    Some(SessionDelegationRole {
        builtin: Some(builtin.into()),
        name: name.into(),
        ..SessionDelegationRole::default()
    })
}

fn member(id: &str, name: &str) -> CrewMember {
    CrewMember {
        id: id.into(),
        name: name.into(),
        profile_id: "work".into(),
        revision: 1,
        resolved_agent: "claude".into(),
        ..CrewMember::default()
    }
}

fn chief(configured: bool) -> CrewMember {
    CrewMember {
        chief: Some(true),
        agent: configured.then(|| "claude".into()),
        model: configured.then(|| "opus".into()),
        effort: configured.then(|| "low".into()),
        ..member("chief-key", "Captain")
    }
}

fn the_queue_agents() -> [Session; 4] {
    [
        turn("a", 30),
        turn("b", 10),
        session("w1", "working"),
        snoozed("s1", 60),
    ]
}

fn the_queue() -> InitialStateMessage {
    queue(one_desktop(the_queue_agents().to_vec()))
}

fn with_roles() -> InitialStateMessage {
    queue(one_desktop(vec![
        turn("a", 30),
        Session {
            delegation_role: role("builder", "Builder"),
            ..turn("tb", 20)
        },
        Session {
            delegation_role: role("builder", "Builder"),
            ..session("b1", "working")
        },
        session("w1", "working"),
    ]))
}

fn with_seeds() -> InitialStateMessage {
    let mut initial = queue(one_desktop(vec![
        turn("a", 10),
        tending("w", "s-mzfdzj"),
        tending("x", "s-7k3f9m"),
    ]));
    initial.seeds = Some(vec![
        slugged("s-mzfdzj", "retry-uploads", &ago(60)),
        slugged("s-7k3f9m", "mermaid-grid", &ago(60)),
    ]);
    initial
}

fn with_a_muted_bell() -> InitialStateMessage {
    queue(one_desktop(vec![Session {
        push_bell: Some(SessionPushBell {
            level: "none".into(),
            until: None,
        }),
        ..turn("a", 30)
    }]))
}

fn with_crew() -> InitialStateMessage {
    InitialStateMessage {
        crew: Some(vec![member("scout", "Scout"), member("keel", "Keel")]),
        ..queue(one_desktop(vec![
            turn("a", 30),
            crew("sess-keel", "keel", false),
        ]))
    }
}

/// The queue with two asks of `a`, which owes a turn, the newer one first, and one of the crew
/// member Keel.
fn with_asks() -> InitialStateMessage {
    let mut initial = with_crew();
    initial.asks = Some(vec![
        ask(
            "a-newer",
            "a",
            "Which colour?",
            5,
            vec![prose("Red or blue.")],
        ),
        ask(
            "a-older",
            "a",
            "Which store?",
            50,
            vec![prose("Postgres or Redis.")],
        ),
        ask(
            "a-keel",
            "sess-keel",
            "Which port?",
            90,
            vec![prose("80 or 443.")],
        ),
    ]);
    initial
}

fn with_a_chief(configured: bool) -> InitialStateMessage {
    InitialStateMessage {
        crew: Some(vec![chief(configured)]),
        ..queue(one_desktop(vec![turn("a", 30)]))
    }
}

fn configured_chief() -> InitialStateMessage {
    with_a_chief(true)
}

fn unconfigured_chief() -> InitialStateMessage {
    with_a_chief(false)
}

fn run(run: &str) -> AutomationProvenance {
    AutomationProvenance {
        definition_id: 7,
        definition_name: "Review main".into(),
        run_id: run.into(),
        trigger_type: "manual".into(),
        ..AutomationProvenance::default()
    }
}

fn with_a_chain() -> InitialStateMessage {
    queue(one_desktop(vec![
        Session {
            delegation_role: role("orchestrator", "Orchestrator"),
            ..session("lead", "working")
        },
        Session {
            delegation_role: role("builder", "Builder"),
            dispatcher_session_id: Some("lead".into()),
            pull_requests: Some(vec![SessionPullRequest {
                repository: "github.com/victorarias/attn".into(),
                number: 71,
                url: "https://github.com/victorarias/attn/pull/71".into(),
                created_at: "2026-08-30T12:00:00Z".into(),
                state: "open".into(),
                ci_status: Some("failure".into()),
                ..SessionPullRequest::default()
            }]),
            activity: Some("Landed the fix; main is green".into()),
            state_since: ago(90),
            ..turn("tb", 20)
        },
        Session {
            dispatcher_session_id: Some("lead".into()),
            ..session("w2", "working")
        },
    ]))
}

const PEEK: &str = "queue-turn.tb.chain.popover";

fn texts(world: &World, key: &str) -> Vec<String> {
    if !has(world, key) {
        return Vec::new();
    }
    (world.screen().descendants(Target::key(key)).into_iter())
        .filter_map(|n| n.name)
        .collect()
}

fn with_runs() -> InitialStateMessage {
    let needing = Session {
        automations_queue: Some(true),
        automation: Some(run("r-review")),
        ..turn("auto-root", 30)
    };
    let finished = Session {
        automations_queue: Some(true),
        automation: Some(run("r-old")),
        state_since: ago(60),
        ..session("auto-done", "idle")
    };
    queue(state(
        vec![turn("a", 30), needing, finished],
        vec![
            slotted(desktop("d1", "a", "Work", vec![pane("d1", "p-a", "a")]), 1),
            desktop(
                "d-auto",
                "b",
                "Review main",
                vec![
                    pane("d-auto", "p-root", "auto-root"),
                    pane("d-auto", "p-done", "auto-done"),
                ],
            ),
        ],
    ))
}

fn unlisted_desktops() -> InitialStateMessage {
    let mut ephemeral = desktop("d4", "d", "Launch", vec![]);
    ephemeral.ephemeral = Some(true);
    let mut message = three_desktops();
    let desktops = message.desktops.get_or_insert_default();
    desktops.extend([ephemeral, desktop("d5", "e", "Chief", vec![])]);
    message.crew = Some(vec![CrewMember {
        launch_desktop: Some(LaunchDesktopSetting {
            desktop_id: Some("d5".into()),
            ..LaunchDesktopSetting::default()
        }),
        ..member("chief", "Chief")
    }]);
    message
}

fn three_desktops() -> InitialStateMessage {
    queue(state(
        vec![turn("a", 30), turn("b", 10), session("c", "working")],
        vec![
            slotted(desktop("d1", "a", "One", vec![pane("d1", "p0", "a")]), 1),
            slotted(desktop("d2", "b", "Two", vec![pane("d2", "p1", "b")]), 2),
            desktop("d3", "c", "Scratch", vec![pane("d3", "p2", "c")]),
        ],
    ))
}

fn a_phone(world: &mut World) {
    world.daemon.emit(PhonesUpdatedMessage {
        pairings: vec![PhonePairing {
            device_id: "phone-1".into(),
            name: "Pocket".into(),
            profile_id: "work".into(),
            connected: true,
            ..PhonePairing::default()
        }],
        ..PhonesUpdatedMessage::new()
    });
    world.settle();
}

fn snooze_menu(world: &mut World) {
    click(world, "queue-turn.a.snooze");
}

fn more_agents(world: &mut World) {
    click(world, "queue.agents-toggle");
}

const ACTS: &[Act] = &[
    Act {
        name: "a row opens its agent",
        world: the_queue,
        prepare: nothing,
        press: |w| open_row(w, "b"),
        seen: |w| sent(w, "desktop_show_session", &["session_id"]),
        home: None,
    },
    Act {
        name: "the mark of a row's asks opens the oldest",
        world: with_asks,
        prepare: nothing,
        press: |w| click(w, "queue-turn.a.ask"),
        seen: |w| {
            json!([
                name(w, "asks.ask"),
                sent(w, "desktop_show_session", &["session_id"])
            ])
        },
        home: None,
    },
    Act {
        name: "the mark of a crew member's asks opens the oldest",
        world: with_asks,
        prepare: nothing,
        press: |w| click(w, "sidebar.crew.keel.ask"),
        seen: |w| {
            json!([
                name(w, "asks.ask"),
                sent(w, "desktop_show_session", &["session_id"])
            ])
        },
        home: None,
    },
    Act {
        name: "the waiting head opens the oldest turn",
        world: the_queue,
        prepare: nothing,
        press: |w| click(w, "queue.waiting-head"),
        seen: |w| sent(w, "desktop_show_session", &["session_id"]),
        home: None,
    },
    Act {
        name: "a row's settle settles its turn",
        world: the_queue,
        prepare: nothing,
        press: |w| click(w, "queue-turn.a.settle"),
        seen: |w| sent(w, "settle_turn", &["session_id"]),
        home: Some("settle_turn"),
    },
    Act {
        name: "the snooze menu snoozes for an hour",
        world: the_queue,
        prepare: snooze_menu,
        press: |w| pick(w, "For an hour"),
        seen: |w| sent(w, "snooze_turn", &["session_id", "until"]),
        home: Some("snooze_turn"),
    },
    Act {
        name: "the snooze menu snoozes until tomorrow",
        world: the_queue,
        prepare: snooze_menu,
        press: |w| pick(w, "Until tomorrow"),
        seen: |w| sent(w, "snooze_turn", &["session_id", "until"]),
        home: Some("snooze_turn"),
    },
    Act {
        name: "the snooze menu turns to waiting",
        world: the_queue,
        prepare: snooze_menu,
        press: |w| pick(w, "Wait until…"),
        seen: |w| {
            json!(
                w.screen()
                    .all(Target::role("menu-item"))
                    .into_iter()
                    .filter_map(|n| n.name)
                    .collect::<Vec<_>>()
            )
        },
        home: None,
    },
    Act {
        name: "the wait menu waits for 2 hours",
        world: the_queue,
        prepare: |w| {
            snooze_menu(w);
            pick(w, "Wait until…");
        },
        press: |w| pick(w, "For 2 hours"),
        seen: |w| sent(w, "wait_session", &["session_id", "until"]),
        home: Some("wait_session"),
    },
    Act {
        name: "a snoozed row unsnoozes",
        world: the_queue,
        prepare: more_agents,
        press: |w| click(w, "queue-snoozed.s1.unsnooze"),
        seen: |w| sent(w, "wake_turn", &["session_id"]),
        home: Some("wake_turn"),
    },
    Act {
        name: "the actions menu marks priority",
        world: the_queue,
        prepare: nothing,
        press: |w| actions_then(w, "queue-turn.a", "Mark priority"),
        seen: |w| sent(w, "set_session_priority", &["session_id", "priority"]),
        home: Some("set_session_priority"),
    },
    Act {
        name: "the actions menu renames",
        world: the_queue,
        prepare: |w| actions_then(w, "queue-turn.a", "Rename session"),
        press: |w| {
            w.gesture(|app| app.type_text("store"));
            w.gesture(|app| app.press("enter"));
        },
        seen: |w| sent(w, "rename_session", &["session_id", "label"]),
        home: Some("rename_session"),
    },
    Act {
        name: "the actions menu moves to a desktop",
        world: the_queue,
        prepare: nothing,
        press: |w| actions_then(w, "queue-turn.a", "Move to desktop…"),
        seen: |w| json!(name(w, "palette.dialog")),
        home: None,
    },
    Act {
        name: "the actions menu sets phone notifications",
        world: the_queue,
        prepare: |w| {
            a_phone(w);
            actions_then(w, "queue-turn.a", "Phone notifications…");
        },
        press: |w| pick(w, "Attention only"),
        seen: |w| {
            sent(
                w,
                "session_push_bell_set",
                &["session_id", "level", "until"],
            )
        },
        home: Some("session_push_bell_set"),
    },
    Act {
        name: "the actions menu mutes phone notifications for an hour",
        world: the_queue,
        prepare: |w| {
            a_phone(w);
            actions_then(w, "queue-turn.a", "Phone notifications…");
        },
        press: |w| pick(w, "Mute 1h"),
        seen: |w| {
            sent(
                w,
                "session_push_bell_set",
                &["session_id", "level", "until"],
            )
        },
        home: Some("session_push_bell_set"),
    },
    Act {
        name: "the actions menu resets phone notifications",
        world: with_a_muted_bell,
        prepare: |w| {
            a_phone(w);
            actions_then(w, "queue-turn.a", "Phone notifications…");
        },
        press: |w| pick(w, "Reset"),
        seen: |w| sent(w, "session_push_bell_clear", &["session_id"]),
        home: Some("session_push_bell_clear"),
    },
    Act {
        name: "the actions menu reloads",
        world: the_queue,
        prepare: nothing,
        press: |w| actions_then(w, "queue-turn.a", "Reload session"),
        seen: |w| sent(w, "reload_session", &["id", "cols", "rows"]),
        home: Some("reload_session"),
    },
    Act {
        name: "the actions menu closes",
        world: the_queue,
        prepare: nothing,
        press: |w| actions_then(w, "queue-turn.b", "Close session"),
        seen: |w| sent(w, "unregister", &["id"]),
        home: Some("unregister"),
    },
    Act {
        name: "a crew member's close is refused by attn",
        world: with_crew,
        prepare: nothing,
        press: |w| actions_then(w, "sidebar.crew.keel", "Close session"),
        seen: |w| json!({"closes": sent(w, "unregister", &["id"]), "says": refusal(w)}),
        home: None,
    },
    Act {
        name: "the actions menu asks a crew member to close",
        world: with_crew,
        prepare: nothing,
        press: |w| {
            click(w, "sidebar.crew.keel.actions");
            click(w, "session.menu.ask-close");
        },
        seen: |w| sent(w, "crew_close", &["member"]),
        home: Some("crew_close"),
    },
    Act {
        name: "a crew member's menu names the member it asks to close",
        world: with_crew,
        prepare: nothing,
        press: |w| click(w, "sidebar.crew.keel.actions"),
        seen: |w| json!(name(w, "session.menu.ask-close")),
        home: None,
    },
    Act {
        name: "a crew member in session opens its agent",
        world: with_crew,
        prepare: nothing,
        press: |w| click(w, "sidebar.crew.keel"),
        seen: |w| sent(w, "desktop_show_session", &["session_id"]),
        home: None,
    },
    Act {
        name: "a crew member between sessions arms its start",
        world: with_crew,
        prepare: nothing,
        press: |w| click(w, "sidebar.crew.scout"),
        seen: |w| json!({"starts": sent(w, "crew_start", &["member"]), "says": name(w, "sidebar.crew.scout")}),
        home: None,
    },
    Act {
        name: "an armed crew member starts",
        world: with_crew,
        prepare: |w| click(w, "sidebar.crew.scout"),
        press: |w| click(w, "sidebar.crew.scout"),
        seen: |w| sent(w, "crew_start", &["member"]),
        home: Some("crew_start"),
    },
    Act {
        name: "a crew member's menu shows its details",
        world: with_crew,
        prepare: nothing,
        press: |w| actions_then(w, "sidebar.crew.scout", "Member details"),
        seen: |w| json!([has(w, "crew.page"), has(w, "crew.roster.scout")]),
        home: None,
    },
    Act {
        name: "the crew heading manages the crew",
        world: with_crew,
        prepare: nothing,
        press: |w| click(w, "sidebar.rule.crew.manage"),
        seen: |w| json!(has(w, "crew.page")),
        home: None,
    },
    Act {
        name: "the chief starts on one press",
        world: configured_chief,
        prepare: nothing,
        press: |w| w.gesture(|app| app.click(Target::role("list-item").name("Start Captain"))),
        seen: |w| sent(w, "crew_start", &["member"]),
        home: Some("crew_start"),
    },
    Act {
        name: "the chief's setup pill opens its setup",
        world: unconfigured_chief,
        prepare: nothing,
        press: |w| w.gesture(|app| app.click(Target::role("button").name("Set up Captain"))),
        seen: |w| json!(has(w, "chief-setup")),
        home: None,
    },
    Act {
        name: "the home row goes home",
        world: the_queue,
        prepare: |w| {
            open_row(w, "a");
            let agents = the_queue_agents();
            daemon_shows(w, &agents.iter().collect::<Vec<_>>(), "a");
        },
        press: |w| click(w, "sidebar.home"),
        seen: |w| json!(has(w, "home")),
        home: None,
    },
    Act {
        name: "the home row is current while home shows",
        world: the_queue,
        prepare: |w| {
            open_row(w, "a");
            let agents = the_queue_agents();
            daemon_shows(w, &agents.iter().collect::<Vec<_>>(), "a");
        },
        press: |w| click(w, "sidebar.home"),
        seen: |w| {
            let home = w.screen().get(Target::key("sidebar.home"));
            json!([home.value, home.is("selected")])
        },
        home: None,
    },
    Act {
        name: "the critical strip opens the notifications",
        world: the_queue,
        prepare: |w| {
            w.daemon.emit(NotificationsUpdatedMessage {
                unread_count: 1,
                unread_critical_count: 1,
                critical_title: Some("Plugin stopped".into()),
                ..NotificationsUpdatedMessage::new()
            });
            w.settle_until("the critical strip shows", |w| has(w, "sidebar.critical"));
        },
        press: |w| click(w, "sidebar.critical"),
        seen: |w| {
            json!([
                has(w, "notifications.panel"),
                w.daemon.sent_of("notification_list").len()
            ])
        },
        home: None,
    },
    Act {
        name: "a role chip narrows the queue",
        world: with_roles,
        prepare: nothing,
        press: |w| click(w, "queue.chip.builders"),
        seen: rows,
        home: None,
    },
    Act {
        name: "a role heading folds its agents",
        world: with_roles,
        prepare: more_agents,
        press: |w| click(w, "queue.role.builders"),
        seen: rows,
        home: None,
    },
    Act {
        name: "the agents toggle lists every agent",
        world: the_queue,
        prepare: nothing,
        press: more_agents,
        seen: rows,
        home: None,
    },
    Act {
        name: "typing filters the agents",
        world: with_roles,
        prepare: more_agents,
        press: |w| w.gesture(|app| app.type_text("w")),
        seen: rows,
        home: None,
    },
    Act {
        name: "typing a seed's id lists the agent that tends it",
        world: with_seeds,
        prepare: more_agents,
        press: |w| w.gesture(|app| app.type_text("S-MZF")),
        seen: rows,
        home: None,
    },
    Act {
        name: "typing a word of a seed's slug lists the agent that tends it",
        world: with_seeds,
        prepare: more_agents,
        press: |w| w.gesture(|app| app.type_text("Uploads")),
        seen: rows,
        home: None,
    },
    Act {
        name: "down from the filter and return opens the first agent it lists",
        world: with_roles,
        prepare: |w| {
            more_agents(w);
            w.gesture(|app| app.type_text("w"));
        },
        press: |w| {
            w.gesture(|app| app.key(plain(Key::Down)));
            w.gesture(|app| app.key(plain(Key::Enter)));
        },
        seen: |w| sent(w, "desktop_show_session", &["session_id"]),
        home: None,
    },
    Act {
        name: "the automations heading opens automations",
        world: with_runs,
        prepare: nothing,
        press: |w| click(w, "queue.runs.all"),
        seen: |w| {
            json!([
                has(w, "automations.sheet"),
                w.daemon.sent_of("automation_definitions_get").len()
            ])
        },
        home: None,
    },
    Act {
        name: "the needing pill opens the oldest run waiting",
        world: with_runs,
        prepare: nothing,
        press: |w| click(w, "queue.runs.needing"),
        seen: |w| sent(w, "desktop_show_session", &["session_id"]),
        home: None,
    },
    Act {
        name: "the finished toggle lists finished runs",
        world: with_runs,
        prepare: nothing,
        press: |w| click(w, "sidebar.automations.finished"),
        seen: rows,
        home: None,
    },
    Act {
        name: "a desktop chip goes to its desktop",
        world: three_desktops,
        prepare: nothing,
        press: |w| click(w, "queue.desktop.2"),
        seen: |w| sent(w, "desktop_set_current", &["desktop_id"]),
        home: None,
    },
    Act {
        name: "the extras chip opens the desktop overview",
        world: three_desktops,
        prepare: nothing,
        press: |w| click(w, "queue.desktop-extras"),
        seen: |w| json!(has(w, "overview")),
        home: None,
    },
    Act {
        name: "the overview action opens the desktop overview",
        world: three_desktops,
        prepare: nothing,
        press: |w| click(w, "queue.strip.overview"),
        seen: |w| json!(has(w, "overview")),
        home: None,
    },
    Act {
        name: "a working row snoozes",
        world: the_queue,
        prepare: |w| {
            more_agents(w);
            click(w, "queue-settled.w1.snooze");
        },
        press: |w| pick(w, "For 30 minutes"),
        seen: |w| sent(w, "snooze_turn", &["session_id", "until"]),
        home: Some("snooze_turn"),
    },
    Act {
        name: "a run's settle settles its turn",
        world: with_runs,
        prepare: nothing,
        press: |w| click(w, "queue-run.auto-root.settle"),
        seen: |w| sent(w, "settle_turn", &["session_id"]),
        home: Some("settle_turn"),
    },
    Act {
        name: "a crew member's session menu shows its details",
        world: with_crew,
        prepare: nothing,
        press: |w| actions_then(w, "sidebar.crew.keel", "Member details"),
        seen: |w| json!([has(w, "crew.page"), has(w, "crew.roster.keel")]),
        home: None,
    },
    Act {
        name: "the chief's menu changes its harness and model",
        world: configured_chief,
        prepare: nothing,
        press: |w| {
            w.gesture(|app| app.click(Target::role("button").name("Actions for Captain")));
            pick(w, "Harness and model…");
        },
        seen: |w| json!(has(w, "chief-setup")),
        home: None,
    },
    Act {
        name: "the chief's menu edits its charter",
        world: configured_chief,
        prepare: nothing,
        press: |w| {
            w.gesture(|app| app.click(Target::role("button").name("Actions for Captain")));
            pick(w, "Edit charter");
        },
        seen: |w| json!(has(w, "crew.page")),
        home: None,
    },
    Act {
        name: "the chief's menu starts it",
        world: configured_chief,
        prepare: nothing,
        press: |w| {
            w.gesture(|app| app.click(Target::role("button").name("Actions for Captain")));
            pick(w, "Start Captain");
        },
        seen: |w| sent(w, "crew_start", &["member"]),
        home: Some("crew_start"),
    },
    Act {
        name: "the chain chip holds the chain, whose arrows and return open the agent picked",
        world: with_a_chain,
        prepare: |w| click(w, "queue-turn.tb.chain"),
        press: |w| {
            w.gesture(|app| app.key(plain(Key::Up)));
            w.gesture(|app| app.key(plain(Key::Enter)));
        },
        seen: |w| sent(w, "desktop_show_session", &["session_id"]),
        home: None,
    },
    Act {
        name: "the chain chip shows the chain held for the keyboard",
        world: with_a_chain,
        prepare: nothing,
        press: |w| click(w, "queue-turn.tb.chain"),
        seen: |w| json!(texts(w, PEEK)),
        home: None,
    },
];

fn acted(act: &Act, screen: &str) -> (Value, Value) {
    let mut world = started((act.world)(), screen);
    (act.prepare)(&mut world);
    let before = (act.seen)(&world);
    (act.press)(&mut world);
    (before, (act.seen)(&world))
}

#[test]
fn every_action_of_attn_s_sidebar_sends_the_same_request_or_shows_the_same_change_from_the_sessions_screen()
 {
    let mut differences = Vec::new();
    for act in ACTS {
        let (before, native) = acted(act, "");
        assert_ne!(
            before, native,
            "{}: attn's sidebar changes nothing",
            act.name
        );
        let (_, module) = acted(act, MODULE_SCREEN);
        if module != native {
            differences.push(format!(
                "{}:\n  attn's sidebar: {native}\n  the screen:     {module}",
                act.name
            ));
        }
    }
    assert!(differences.is_empty(), "{}", differences.join("\n"));
}

fn held(world: &World) -> Value {
    json!({
        "rows": rows(world),
        "open": has(world, "queue.filter"),
        "typed": world.screen().find(Target::role("text-input")).and_then(|n| n.value),
        "chip": world.screen().find(Target::key("queue.chip.builders")).map(|n| (n.name, n.states, n.value)),
    })
}

fn sidebar_screen(world: &mut World, screen: &str) {
    world.daemon.emit(SettingsUpdatedMessage {
        settings: Some(BTreeMap::from([
            ("modules_enabled".to_owned(), "true".to_owned()),
            ("queue_mode_enabled".to_owned(), "true".to_owned()),
            ("sidebar.screen".to_owned(), screen.to_owned()),
        ])),
        ..SettingsUpdatedMessage::new()
    });
    world.settle_until("the sidebar shows the screen named", |world| {
        has(world, "module.sidebar") == !screen.is_empty() && has(world, "sidebar.queue")
    });
}

#[test]
fn the_sessions_screen_keeps_its_open_list_folds_role_choice_and_search_across_a_home_restart_and_a_switch()
 {
    let mut world = started(with_roles(), MODULE_SCREEN);
    let kept = keep_data(&world, "sessions");
    more_agents(&mut world);
    click(&mut world, "queue.role.builders");
    click(&mut world, "queue.chip.builders");
    world.gesture(|app| app.click(Target::role("text-input")));
    world.gesture(|app| app.type_text("b"));
    let before = held(&world);
    assert_eq!(before["open"], json!(true), "agent list is open: {before}");
    assert_eq!(
        before["typed"],
        json!("b"),
        "filter holds typed text: {before}"
    );
    assert_eq!(
        before["rows"],
        json!(["Open tb"]),
        "builders chip + fold + filter leaves only waiting builder tb: {before}"
    );
    assert_eq!(
        before["chip"][0],
        json!("Builders 2"),
        "builders chip is drawn: {before}"
    );

    world.reconnect();
    assert_eq!(
        held(&world),
        before,
        "the screen stays while the home has yet to send its modules"
    );
    let saved = kept.lock().unwrap().clone();
    let again = every_module_of("work", [(the_sessions_module(), saved)]);
    world.daemon.emit(again);
    world.settle();
    assert_eq!(
        held(&world),
        before,
        "the restarted home gives back what the screen held"
    );

    sidebar_screen(&mut world, "");
    sidebar_screen(&mut world, MODULE_SCREEN);
    assert_eq!(
        held(&world),
        before,
        "showing attn's own sidebar and back keeps it"
    );
}

#[test]
fn a_search_made_on_another_client_shows_in_the_field_and_the_list_and_typing_goes_on_from_it() {
    let mut world = started(with_roles(), MODULE_SCREEN);
    let there = |world: &mut World, path: [&str; 2], value: Option<Value>| {
        let path = path.map(str::to_owned).to_vec();
        world.daemon.emit(data_changed("sessions", path, value));
        world.settle();
    };
    there(&mut world, ["lists", "agents"], Some(json!(true)));
    let everyone = held(&world);
    there(&mut world, ["filter", "text"], Some(json!("b")));
    let searched = held(&world);
    assert_eq!(searched["typed"], json!("b"));
    assert_ne!(searched["rows"], everyone["rows"], "the list is filtered");

    world.gesture(|app| app.click(Target::role("text-input")));
    world.gesture(|app| app.key(plain(Key::End)));
    world.gesture(|app| app.type_text("1"));
    let typed = held(&world);
    assert_eq!(typed["typed"], json!("b1"));
    assert_eq!(typed["rows"], json!(["Open a", "Open tb", "Open b1"]));

    there(&mut world, ["filter", "text"], None);
    assert_eq!(held(&world), everyone, "cleared there, cleared here");
}

#[test]
fn letters_typed_before_the_home_answers_stay_in_the_field() {
    let mut world = started(with_roles(), MODULE_SCREEN);
    more_agents(&mut world);
    world.gesture(|app| app.click(Target::role("text-input")));
    world
        .daemon
        .on("change_module_data", |_| Vec::<Value>::new());
    world.gesture(|app| app.type_text("b"));
    world.gesture(|app| app.type_text("1"));
    let asked = world.daemon.sent_of("change_module_data");
    let asked = &asked[asked.len() - 2..];
    let answer = |world: &mut World, request: &Value| {
        world.daemon.emit(data_changed(
            "sessions",
            serde_json::from_value(request["path"].clone()).unwrap(),
            Some(request["value"].clone()),
        ));
        world
            .daemon
            .emit(json!({"event": "change_module_data_result",
            "request_id": request["request_id"], "success": true}));
        world.settle();
    };
    answer(&mut world, &asked[0]);
    assert_eq!(held(&world)["typed"], json!("b1"));
    answer(&mut world, &asked[1]);
    assert_eq!(held(&world)["typed"], json!("b1"));
    assert_eq!(
        held(&world)["rows"],
        json!(["Open a", "Open tb", "Open b1"])
    );
}

#[test]
fn opening_the_agent_list_of_the_sessions_screen_puts_the_keyboard_in_its_search() {
    let mut world = started(with_roles(), MODULE_SCREEN);
    more_agents(&mut world);
    world.gesture(|app| app.type_text("tb"));
    assert_eq!(held(&world)["typed"], json!("tb"));
}

#[test]
fn the_sessions_screen_counts_only_the_desktops_attn_s_sidebar_lists() {
    let extras = |screen| {
        name(
            &started(unlisted_desktops(), screen),
            "queue.desktop-extras",
        )
    };
    assert_eq!(extras(""), Some("1 more desktop without a shortcut".into()));
    assert_eq!(extras(MODULE_SCREEN), extras(""));
}

#[test]
fn the_sessions_screen_shows_what_the_home_answered_only_once_it_answered() {
    for act in ACTS {
        let Some(cmd) = act.home else { continue };
        let mut world = started((act.world)(), MODULE_SCREEN);
        (act.prepare)(&mut world);
        (act.press)(&mut world);
        let asked = world.daemon.sent_of(cmd);
        let asked = asked
            .last()
            .unwrap_or_else(|| panic!("{}: nothing asked {cmd}", act.name));
        assert_eq!(
            outcome(&world),
            None,
            "{}: the screen shows an outcome before the home answered",
            act.name
        );
        world.daemon.reply_to(
            asked,
            json!({"event": "command_outcome", "outcome": "refused", "reason": REFUSED}),
        );
        world.settle_until(&format!("{} shows the home's refusal", act.name), |w| {
            outcome(w).as_deref() == Some(REFUSED)
        });
    }
}

/// An agent in every state its row shows apart, the rows `EVERY` names once the agent list is open.
fn an_agent_in_every_state() -> InitialStateMessage {
    let mut initial = queue(one_desktop(vec![
        Session {
            priority: Some(true),
            delegation_role: role("builder", "Builder"),
            ..turn("a", 30)
        },
        Session {
            host: Some("studio".into()),
            ..turn("away", 10)
        },
        session("w1", "working"),
        session("l1", "launching"),
        Session {
            agent: "shell".into(),
            ..session("sh", "idle")
        },
        snoozed("s1", 60),
    ]));
    initial.outposts = Some(vec![OutpostInfo {
        id: "studio".into(),
        name: "studio".into(),
        state: "lost".into(),
        reach: "unreachable".into(),
        ..OutpostInfo::default()
    }]);
    initial.asks = Some(vec![ask("a-1", "a", "Which?", 5, vec![prose("One.")])]);
    initial
}

const EVERY: [&str; 6] = [
    "queue-turn.a",
    "queue-turn.away",
    "queue-settled.w1",
    "queue-settled.l1",
    "queue-settled.sh",
    "queue-snoozed.s1",
];

/// Each part an agent's row can show: what a screen reader hears of it, and the pixels of the
/// marks.
fn row_parts(world: &mut World) -> BTreeMap<String, Value> {
    let mut parts = BTreeMap::new();
    for row in EVERY {
        for part in [
            "settle", "snooze", "unsnooze", "actions", "ask", "chain", "priority", "settling",
            "state", "emoji", "slot",
        ] {
            let key = format!("{row}.{part}");
            let node = (world.screen().find(Target::key(&*key)))
                .map(|n| json!([n.role, n.name, n.value, n.states]));
            parts.insert(key, json!(node));
        }
        let mark = world.pixels_when(&format!("{row}.state"), |_| true);
        parts.insert(
            format!("{row}.state in pixels"),
            json!([mark.size(), mark.rgba()]),
        );
    }
    parts
}

#[test]
fn every_agent_s_row_shows_the_marks_and_buttons_of_attn_s_sidebar_with_harness_logos_on_and_off() {
    for logos in ["true", "false"] {
        let shown = |screen| {
            let mut initial = an_agent_in_every_state();
            let settings = initial.settings.get_or_insert_with(Default::default);
            settings.insert("sidebar_harness_logos_enabled".into(), logos.into());
            let settling = Session {
                auto_settle_fires_at: Some(ago(-60)),
                ..initial.sessions.as_ref().expect("sessions")[0].clone()
            };
            let mut world = started(initial, screen);
            more_agents(&mut world);
            changes(&mut world, settling);
            row_parts(&mut world)
        };
        let (native, module) = (shown(""), shown(MODULE_SCREEN));
        let differ: Vec<&String> = (native.keys())
            .filter(|key| native[*key] != module[*key])
            .collect();
        assert_eq!(differ, Vec::<&String>::new(), "logos {logos}");
        assert!(native["queue-turn.a.settling"].is_array(), "a settles");
    }
}

/// The agent the keyboard's cursor is on after each press of Down, from the filter through every
/// row of the open list and round to the first, and the pixels of its row.
fn walked(screen: &str) -> Vec<(Option<String>, Vec<u8>)> {
    let mut world = started(the_queue(), screen);
    more_agents(&mut world);
    (0..5)
        .map(|_| {
            world.gesture(|app| app.key(plain(Key::Down)));
            let row = (world.screen().active_option()).expect("the cursor is on a row");
            let drawn = world.pixels_when(&row.key.expect("a row has a key"), |_| true);
            (row.name, drawn.rgba().to_vec())
        })
        .collect()
}

#[test]
fn the_arrows_walk_the_sessions_screen_s_lists_as_one_like_attn_s_sidebar() {
    let (native, module) = (walked(""), walked(MODULE_SCREEN));
    let names = |rows: &[(Option<String>, Vec<u8>)]| -> Vec<Option<String>> {
        rows.iter().map(|(name, _)| name.clone()).collect()
    };
    assert_eq!(names(&module), names(&native));
    let alike: Vec<bool> = (native.iter().zip(&module)).map(|(n, m)| n == m).collect();
    assert_eq!(alike, [true; 5], "each row wears the cursor alike");
}

/// Whether the window wants another frame half a minute into the last minute before a turn
/// settles, and ten seconds past it.
fn moves_while_it_settles(screen: &str) -> [bool; 2] {
    let mut world = started(the_queue(), screen);
    let settling = Session {
        auto_settle_fires_at: Some(ago(-1)),
        ..turn("a", 30)
    };
    let rec = world.record(1.0, 70.0, |daemon, _| {
        daemon.emit(SessionStateChangedMessage {
            session: settling,
            ..SessionStateChangedMessage::new()
        });
    });
    [rec.awake[30], rec.awake[rec.awake.len() - 1]]
}

#[test]
fn a_turn_s_settling_line_moves_until_it_settles_in_the_sessions_screen_as_in_attn_s_sidebar() {
    assert_eq!(moves_while_it_settles(""), [true, false]);
    assert_eq!(moves_while_it_settles(MODULE_SCREEN), [true, false]);
}

/// How far the hover controls of the row `row` end before the mark of its asks, with the pointer
/// on the row.
fn room_before_the_ask_mark(screen: &str, initial: InitialStateMessage, row: &str) -> f32 {
    let mut world = started(initial, screen);
    rest_on(&mut world, Target::key(format!("{row}.state")));
    let drawn = |part: &str| {
        (world.screen().bounds(Target::key(format!("{row}.{part}"))))
            .unwrap_or_else(|| panic!("{row}.{part} is on screen"))
    };
    let [x, _, w, _] = drawn("settle");
    drawn("ask")[0] - (x + w)
}

#[test]
fn a_hovered_row_s_controls_stand_apart_from_its_ask_mark_in_both_sidebars() {
    for screen in ["", MODULE_SCREEN] {
        let room = room_before_the_ask_mark(screen, an_agent_in_every_state(), "queue-turn.a");
        assert_eq!(room, 4.0, "{screen:?}");
    }
}

fn rest_on(world: &mut World, target: Target) {
    let [x, y, w, h] = world
        .screen()
        .bounds(target.clone())
        .unwrap_or_else(|| panic!("{target:?} is on screen"));
    world.gesture(|app| app.move_to((x + w / 2.0, y + h / 2.0)));
}

/// What the chain's peek shows while the pointer rests on a row, where it stands beside the row,
/// whether it stays while the pointer crosses into it, and whether it is gone once the pointer
/// has been away from both a while.
fn peeked(screen: &str) -> Value {
    let mut world = started(with_a_chain(), screen);
    let row = Target::role("list-item").name("Open tb");
    rest_on(&mut world, row.clone());
    let [row_x, row_y, row_w, _] = world.screen().bounds(row).expect("the row is on screen");
    let name = world
        .screen()
        .bounds(Target::key(format!("{PEEK}.picked.name")));
    let beside = name.map(|[x, y, _, _]| [x - (row_x + row_w), y - row_y]);
    let shows = texts(&world, PEEK);
    rest_on(&mut world, Target::key(format!("{PEEK}.picked.name")));
    world.advance(std::time::Duration::from_secs(1));
    let stays = has(&world, PEEK);
    world.gesture(|app| app.move_to((900.0, 700.0)));
    let lingers = has(&world, PEEK);
    world.advance(std::time::Duration::from_millis(200));
    json!({"shows": shows, "beside": beside, "stays": stays, "lingers": lingers, "closes": !has(&world, PEEK)})
}

#[test]
fn resting_on_a_row_shows_the_chain_peek_of_attn_s_sidebar_from_the_sessions_screen() {
    let native = peeked("");
    assert!(
        native["shows"]
            .as_array()
            .is_some_and(|shown| !shown.is_empty()),
        "attn's sidebar shows the chain: {native}"
    );
    assert_eq!(peeked(MODULE_SCREEN), native);
}

#[test]
fn the_chain_peek_goes_as_the_asks_screen_opens_over_the_sessions_screen() {
    for screen in ["", MODULE_SCREEN] {
        let mut initial = with_a_chain();
        let settings = initial.settings.get_or_insert_with(BTreeMap::new);
        settings.insert("asks_enabled".into(), "true".into());
        initial.asks = Some(vec![ask("a-1", "tb", "Which?", 5, vec![prose("One.")])]);
        let mut world = started(initial, screen);
        rest_on(&mut world, Target::role("list-item").name("Open tb"));
        assert!(has(&world, PEEK), "{screen:?}");

        world.gesture(|app| app.key(chord(Action::DockAsks)));
        world.advance(std::time::Duration::from_secs(1));
        assert_eq!(name(&world, "asks.ask").as_deref(), Some("Which?"));
        let drawn = (world.runtime().elements().iter())
            .any(|e| (e.key.as_deref()).is_some_and(|key| key.ends_with(PEEK)));
        assert!(!drawn, "{screen:?}");
    }
}

/// Whether the chain peek of a row stands open, and the ask on screen, as the pointer rests on the
/// row and after it presses the mark of the row's asks.
fn asks_from_a_peeked_row(screen: &str) -> [(bool, Option<String>); 2] {
    let mut initial = with_a_chain();
    initial.asks = Some(vec![ask("a-1", "tb", "Which?", 5, vec![prose("One.")])]);
    let mut world = started(initial, screen);
    rest_on(&mut world, Target::key("queue-turn.tb.state"));
    let drawn = |w: &World| {
        (w.runtime().elements().iter()).any(|e| {
            (e.key.as_deref()).is_some_and(|key| key == PEEK || key.ends_with(&format!(":{PEEK}")))
        })
    };
    let seen = |w: &World| (drawn(w), name(w, "asks.ask"));
    let resting = seen(&world);
    click(&mut world, "queue-turn.tb.ask");
    world.advance(std::time::Duration::from_secs(1));
    [resting, seen(&world)]
}

#[test]
fn the_chain_peek_of_a_row_goes_as_the_mark_of_its_asks_opens_them() {
    let native = asks_from_a_peeked_row("");
    assert_eq!(native, [(true, None), (false, Some("Which?".into()))]);
    assert_eq!(asks_from_a_peeked_row(MODULE_SCREEN), native);
}

/// The end of each waiting row left to right, at rest and with the pointer on the row: what
/// shows there, by the last part of its key.
fn row_ends(world: &mut World) -> Value {
    let ends = |world: &World, id: &str| -> Vec<String> {
        let row = format!("queue-turn.{id}.");
        let mut shown: Vec<_> = (world.runtime().elements().into_iter())
            .filter(|e| e.opacity > 0.5)
            .filter_map(|e| {
                let part = e.key.as_deref()?.rsplit(':').next()?.strip_prefix(&row)?;
                ["ask", "age", "chain", "snooze", "actions", "settle"]
                    .contains(&part)
                    .then(|| (e.rect[0], part.to_owned()))
            })
            .collect();
        shown.sort_by(|a, b| a.0.total_cmp(&b.0));
        shown.into_iter().map(|(_, part)| part).collect()
    };
    (["tb", "a", "plain"].into_iter())
        .map(|id| {
            world.gesture(|app| app.move_to((900.0, 700.0)));
            world.advance(std::time::Duration::from_secs(1));
            let resting = ends(world, id);
            rest_on(world, Target::key(format!("queue-turn.{id}.state")));
            world.advance(std::time::Duration::from_secs(1));
            (id.to_owned(), json!([resting, ends(world, id)]))
        })
        .collect::<serde_json::Map<_, _>>()
        .into()
}

#[test]
fn a_row_with_asks_ends_with_their_mark_and_its_age_which_stay_beside_the_hover_controls() {
    for screen in ["", MODULE_SCREEN] {
        let mut initial = with_a_chain();
        let sessions = initial.sessions.take().expect("sessions");
        let mut initial = queue(one_desktop(
            [sessions, vec![turn("a", 30), turn("plain", 10)]].concat(),
        ));
        initial.asks = Some(vec![
            ask("a-newer", "tb", "Which colour?", 5, vec![prose("Red.")]),
            ask("a-older", "tb", "Which store?", 50, vec![prose("Redis.")]),
            ask("a-a", "a", "Which port?", 5, vec![prose("80.")]),
        ]);
        let mut world = started(initial, screen);
        assert_eq!(
            row_ends(&mut world),
            json!({
                "tb": [
                    ["ask", "age", "chain"],
                    ["snooze", "actions", "settle", "ask", "age", "chain"],
                ],
                "a": [["ask", "age"], ["snooze", "actions", "settle", "ask", "age"]],
                "plain": [["age"], ["snooze", "actions", "settle"]],
            }),
            "on {screen:?}"
        );
        click(&mut world, "queue-turn.tb.ask");
        assert_eq!(name(&world, "asks.ask").as_deref(), Some("Which store?"));
    }
}

/// The pinned chain of a waiting agent before and after the agent starts to work, which takes its
/// row out of the waiting list, and the agent Down and Return then open from the queue.
fn pinned_as_its_agent_starts_work(screen: &str) -> Value {
    let mut agents = with_a_chain().sessions.expect("sessions");
    agents.push(turn("other", 5));
    let mut world = started(queue(one_desktop(agents)), screen);
    click(&mut world, "queue-turn.tb.chain");
    let pinned = has(&world, PEEK);
    world.daemon.emit(SessionStateChangedMessage {
        session: Session {
            delegation_role: role("builder", "Builder"),
            dispatcher_session_id: Some("lead".into()),
            ..session("tb", "working")
        },
        ..SessionStateChangedMessage::new()
    });
    world.settle();
    let row_left = !has(&world, "queue-turn.tb");
    let stays = has(&world, PEEK);
    world.gesture(|app| app.key(plain(Key::Down)));
    world.gesture(|app| app.key(plain(Key::Enter)));
    let opens = sent(&world, "desktop_show_session", &["session_id"]);
    json!({"pinned": pinned, "row_left": row_left, "stays": stays, "opens": opens})
}

#[test]
fn a_pinned_chain_goes_as_its_agent_s_row_leaves_the_waiting_list() {
    let native = pinned_as_its_agent_starts_work("");
    assert_eq!(
        native,
        json!({"pinned": true, "row_left": true, "stays": false, "opens": [{"session_id": "other"}]}),
        "attn's sidebar closes the chain and gives the queue the keyboard back"
    );
    assert_eq!(pinned_as_its_agent_starts_work(MODULE_SCREEN), native);
}

#[test]
fn the_card_of_a_module_tiles_row_stays_while_the_row_is_drawn_on_its_desktop_and_in_its_own_window()
 {
    for popped_out in [false, true] {
        let mut initial = with_a_chain();
        let desktop = (initial.desktops.as_mut().and_then(|d| d.first_mut())).expect("one desktop");
        let beside: Value = serde_json::from_str(&desktop.tree_json).expect("a tree");
        let mut tile = json!({"type": "tile", "tile_id": "tile-sessions", "tile_kind": "module",
            "tile_params": json!({"module": "sessions", "screen": "sessions"}).to_string()});
        if popped_out {
            tile["window"] = json!({"x": 60.0, "y": 60.0, "width": 900.0, "height": 700.0});
        }
        desktop.tree_json = row([beside, tile]).to_string();
        let mut world = started_sized(initial, "", (4000.0, 900.0));
        open_row(&mut world, "tb");
        world.settle();
        let window = (world.tile_windows().first()).map(|window| window.key.clone());
        assert_eq!(window.is_some(), popped_out);
        let seen = |w: &World| match &window {
            Some(window) => w.tile_screen(window),
            None => w.screen(),
        };
        let its_row = |w: &World| {
            (seen(w)
                .all(Target::role("list-item").name("Open tb"))
                .into_iter())
            .filter_map(|node| node.key)
            .find(|key| key.contains("tile-sessions"))
        };
        let row = its_row(&world).expect("the tile draws the row");
        let [x, y, w, h] = seen(&world)
            .bounds(Target::key(row))
            .expect("the row is on screen");
        let at = (x + w / 2.0, y + h / 2.0);
        match &window {
            Some(window) => world.tile_gesture(window, |app| app.move_to(at)),
            None => world.gesture(|app| app.move_to(at)),
        }
        let open = |w: &World| seen(w).find(Target::key(PEEK)).is_some();
        world.advance(std::time::Duration::from_secs(5));
        assert!(open(&world), "popped out {popped_out}: the card stays");
        let sidebar = (world.screen().bounds(Target::key("sidebar"))).expect("the sidebar");
        let [left, top, wide, _] = (seen(&world))
            .bounds(Target::key(PEEK))
            .expect("the card is on screen");
        assert!(top >= y + h, "popped out {popped_out}: below its row");
        assert!(wide >= 300.0, "popped out {popped_out}: {wide} wide");
        assert!(
            popped_out || left >= sidebar[0] + sidebar[2],
            "the card stays off the sidebar"
        );
        world.daemon.emit(SessionUnregisteredMessage {
            session: session("tb", "idle"),
            ..SessionUnregisteredMessage::new()
        });
        world.settle();
        assert!(its_row(&world).is_none());
        assert!(
            !open(&world),
            "popped out {popped_out}: the card goes with the row"
        );
    }
}

#[test]
fn a_card_pinned_in_a_tiles_own_window_is_gone_when_the_window_holds_the_next_tile() {
    let mut initial = with_a_chain();
    let profile = (initial.profiles.as_ref().and_then(|p| p.first()))
        .expect("one profile")
        .clone();
    let desktop = (initial.desktops.as_mut().and_then(|d| d.first_mut())).expect("one desktop");
    let beside: Value = serde_json::from_str(&desktop.tree_json).expect("a tree");
    let tile = |id: &str| {
        json!({"type": "tile", "tile_id": id, "tile_kind": "module",
            "tile_params": json!({"module": "sessions", "screen": "sessions"}).to_string()})
    };
    let popped = |id: &str| {
        let mut tile = tile(id);
        tile["window"] = json!({"x": 60.0, "y": 60.0, "width": 900.0, "height": 700.0});
        tile
    };
    desktop.tree_json = row([beside.clone(), popped("tile-first")]).to_string();
    let desktop = desktop.clone();
    let mut world = started_sized(initial, "", (4000.0, 900.0));
    let window = world.tile_windows()[0].key.clone();
    let mark = (world.tile_screen(&window))
        .all(Target::role("button"))
        .into_iter()
        .filter_map(|node| node.key)
        .find(|key| key.ends_with("queue-turn.tb.chain"))
        .expect("the row's chain mark");
    world.tile_gesture(&window, |app| app.click(Target::key(mark)));
    world.settle();
    let card = |w: &World| {
        (w.tile_screen(&window))
            .find(Target::role("dialog").name("Delegation chain"))
            .is_some()
    };
    assert!(card(&world), "{}", world.tile_screen(&window));

    for (revision, tree) in [
        (3, row([beside.clone(), tile("tile-first")])),
        (4, row([beside, popped("tile-next")])),
    ] {
        world.daemon.emit(ProfileArrangementChangedMessage {
            profile: profile.clone(),
            desktops: vec![Desktop {
                tree_json: tree.to_string(),
                revision,
                ..desktop.clone()
            }],
            ..ProfileArrangementChangedMessage::new()
        });
        world.settle();
    }
    let windows = world.tile_windows();
    assert_eq!(windows[0].key, window, "the window is used again");
    assert!(windows[0].shown);
    assert!(!card(&world), "{}", world.tile_screen(&window));
}

#[test]
fn the_chain_peek_opens_beside_the_row_it_was_asked_for_when_the_sidebar_and_a_tile_show_the_sessions_screen()
 {
    let mut initial = with_a_chain();
    let desktop = (initial.desktops.as_mut().and_then(|d| d.first_mut())).expect("one desktop");
    let beside: Value = serde_json::from_str(&desktop.tree_json).expect("a tree");
    let tile = json!({"type": "tile", "tile_id": "tile-sessions", "tile_kind": "module",
        "tile_params": json!({"module": "sessions", "screen": "sessions"}).to_string()});
    desktop.tree_json = row([beside, tile]).to_string();
    let mut world = started_sized(initial, MODULE_SCREEN, (4000.0, 900.0));
    let named = Target::role("list-item").name("Open tb");
    world.gesture(|app| app.click(Target::role("list-item").name("Open tb")));
    world.settle();
    let rows = world.screen().all(named);
    assert_eq!(rows.len(), 2, "a row in the sidebar and one in the tile");
    for row in rows {
        let at = Target::key(row.key.expect("a row has a key"));
        let [x, y, w, h] = world.screen().bounds(at).expect("the row is on screen");
        world.gesture(|app| app.move_to((x + w / 2.0, y + h / 2.0)));
        world.advance(std::time::Duration::from_secs(1));
        assert_eq!(world.screen().all(Target::key(PEEK)).len(), 1);
    }
}

#[test]
fn the_card_of_a_row_lists_agents_of_one_level_by_name_and_takes_its_keys_in_both_sidebars() {
    let named = |id: &str, label: &str| Session {
        label: label.into(),
        dispatcher_session_id: Some("lead".into()),
        ..turn(id, 20)
    };
    let shown = |screen: &str| {
        let mut initial = queue(one_desktop(vec![
            named("w3", "cedar"),
            named("w1", "Birch"),
            Session {
                seed_id: Some("s-mzfdzj".into()),
                ..named("w2", "ash")
            },
            session("lead", "working"),
        ]));
        initial.seeds = Some(vec![slugged("s-mzfdzj", "retry-uploads", &ago(60))]);
        let mut world = started(initial, screen);
        click(&mut world, "queue-turn.w2.chain");
        let card = "queue-turn.w2.chain.popover";
        let agents: Vec<String> = (world.screen())
            .descendants(Target::key(format!("{card}.agents")))
            .into_iter()
            .filter(|node| node.role == "tree-item")
            .filter_map(|node| node.name?.split(" · ").next().map(str::to_owned))
            .collect();
        world.gesture(|app| app.press("s"));
        world.settle();
        (
            agents,
            has(&world, card),
            world.screen().to_string().contains("retry-uploads"),
        )
    };
    let native = shown("");
    assert_eq!(native.0, ["lead", "ash", "Birch", "cedar"]);
    assert_eq!(shown(MODULE_SCREEN), native);
}

#[test]
fn a_hovered_card_goes_as_a_menu_opens_over_it_in_both_sidebars() {
    for screen in ["", MODULE_SCREEN] {
        let mut world = started(with_a_chain(), screen);
        rest_on(&mut world, Target::key("queue-turn.tb.state"));
        assert!(has(&world, PEEK), "{screen:?}");
        click(&mut world, "queue-turn.tb.actions");
        assert!(
            world.screen().find(Target::role("menu-item")).is_some(),
            "{screen:?}: the row's menu opens"
        );
        assert!(!has(&world, PEEK), "{screen:?}: the card goes under it");
    }
}

#[test]
fn a_hovered_card_goes_as_its_row_leaves_from_under_a_still_pointer_in_both_sidebars() {
    for screen in ["", MODULE_SCREEN] {
        let mut world = started(with_a_chain(), screen);
        rest_on(&mut world, Target::key("queue-turn.tb.state"));
        assert!(has(&world, PEEK), "{screen:?}");
        world.daemon.emit(SessionStateChangedMessage {
            session: Session {
                dispatcher_session_id: Some("lead".into()),
                ..session("tb", "working")
            },
            ..SessionStateChangedMessage::new()
        });
        world.settle();
        assert!(!has(&world, "queue-turn.tb"), "{screen:?}: the row left");
        assert!(!has(&world, PEEK), "{screen:?}: the card goes with it");
    }
}

#[test]
fn a_hovered_card_goes_as_its_row_slides_from_under_a_still_pointer_in_both_sidebars() {
    for screen in ["", MODULE_SCREEN] {
        let mut world = started(with_a_chain(), screen);
        rest_on(&mut world, Target::key("queue-turn.tb.state"));
        assert!(has(&world, PEEK), "{screen:?}");
        let before = world.screen().bounds(Target::key("queue-turn.tb.state"));
        world.daemon.emit(SessionStateChangedMessage {
            session: Session {
                dispatcher_session_id: Some("lead".into()),
                ..turn("w2", 90)
            },
            ..SessionStateChangedMessage::new()
        });
        world.settle();
        world.advance(std::time::Duration::from_secs(1));
        assert_ne!(
            world.screen().bounds(Target::key("queue-turn.tb.state")),
            before,
            "{screen:?}: the row slides"
        );
        assert!(!has(&world, PEEK), "{screen:?}: the card goes");
    }
}

#[test]
fn choosing_a_role_and_all_again_leaves_no_card_open_in_both_sidebars() {
    for screen in ["", MODULE_SCREEN] {
        let mut agents = with_a_chain().sessions.expect("sessions");
        agents.extend((0..6).map(|n| session(&format!("more{n}"), "working")));
        let mut world = started(queue(one_desktop(agents)), screen);
        more_agents(&mut world);
        for chip in ["queue.chip.builders", "queue.chip.all"] {
            click(&mut world, chip);
            world.advance(std::time::Duration::from_secs(1));
            let card = (world.runtime().elements().iter())
                .filter_map(|e| e.key.clone())
                .find(|key| key.ends_with(".popover"));
            assert_eq!(card, None, "{screen:?}: after {chip}");
        }
    }
}

#[test]
fn a_pinned_card_goes_as_its_agent_closes_and_the_next_hover_opens_a_card_in_both_sidebars() {
    for screen in ["", MODULE_SCREEN] {
        let mut agents = with_a_chain().sessions.expect("sessions");
        agents.push(Session {
            dispatcher_session_id: Some("lead".into()),
            ..turn("other", 5)
        });
        let mut world = started(queue(one_desktop(agents)), screen);
        click(&mut world, "queue-turn.tb.chain");
        assert!(has(&world, PEEK), "{screen:?}");
        world.daemon.emit(SessionUnregisteredMessage {
            session: session("tb", "idle"),
            ..SessionUnregisteredMessage::new()
        });
        world.settle();
        assert!(
            !has(&world, PEEK),
            "{screen:?}: the card goes with its agent"
        );
        rest_on(&mut world, Target::key("queue-turn.other.state"));
        world.advance(std::time::Duration::from_secs(1));
        assert!(
            has(&world, "queue-turn.other.chain.popover"),
            "{screen:?}: the next hover opens a card"
        );
    }
}

#[test]
fn a_press_outside_a_pinned_card_gives_the_keyboard_back_as_escape_does_in_both_sidebars() {
    for screen in ["", MODULE_SCREEN] {
        let after = |leave: fn(&mut World)| {
            let mut world = started(with_a_chain(), screen);
            open_row(&mut world, "tb");
            click(&mut world, "queue-turn.tb.chain");
            assert!(has(&world, PEEK), "{screen:?}");
            leave(&mut world);
            assert!(!has(&world, PEEK), "{screen:?}");
            world.screen().focused().and_then(|node| node.key)
        };
        assert_eq!(
            after(|w| w.gesture(|app| app.click_at((900.0, 700.0)))),
            after(|w| w.gesture(|app| app.press("escape"))),
            "{screen:?}"
        );
    }
}

/// The part that holds the keyboard once Escape is pressed on the first control Tab reaches whose
/// key starts with `part`, and whether that is the control.
fn escape_on(initial: InitialStateMessage, screen: &str, part: &str) -> (String, bool) {
    let mut world = started(initial, screen);
    let focused = |w: &World| {
        let key = w.screen().focused().and_then(|node| node.key)?;
        key.rsplit(':').next().map(str::to_owned)
    };
    let mut walked = Vec::new();
    loop {
        world.gesture(|app| app.press("tab"));
        let at = focused(&world).unwrap_or_default();
        if at.starts_with(part) {
            world.gesture(|app| app.press("escape"));
            world.settle();
            let stays = focused(&world).as_ref() == Some(&at);
            return (at, stays);
        }
        assert!(
            walked.len() < 60,
            "{screen:?}: Tab reaches {part}: {walked:?}"
        );
        walked.push(at);
    }
}

#[test]
fn escape_on_a_crew_pill_and_a_desktop_chip_keeps_the_keyboard_there_in_both_sidebars() {
    for (initial, part) in [
        (with_crew as fn() -> InitialStateMessage, "sidebar.crew."),
        (three_desktops, "queue.desktop."),
    ] {
        let native = escape_on(initial(), "", part);
        assert!(native.1, "{native:?}");
        assert_eq!(escape_on(initial(), MODULE_SCREEN, part), native);
    }
}

/// Where the first item of the menu that `open` opens stands against the button that opened it.
fn menu_beside(
    initial: fn() -> InitialStateMessage,
    screen: &str,
    open: fn(&mut World),
    anchor: &str,
    item: &str,
) -> Value {
    let mut world = started(initial(), screen);
    open(&mut world);
    let [ax, ay, aw, ah] = world
        .screen()
        .bounds(Target::key(anchor))
        .expect("the menu's button is on screen");
    let shown = world.screen().bounds(Target::role("menu-item").name(item));
    json!(shown.map(|[x, y, w, _]| [x - ax, y - (ay + ah), x + w - (ax + aw)].map(f32::round)))
}

#[test]
fn the_sessions_screen_opens_its_member_and_phone_menus_where_attn_s_sidebar_does() {
    let member = |screen| {
        menu_beside(
            with_crew,
            screen,
            |w| click(w, "sidebar.crew.scout.actions"),
            "sidebar.crew.scout.actions",
            "Member details",
        )
    };
    let phones = |screen| {
        menu_beside(
            the_queue,
            screen,
            |w| {
                a_phone(w);
                actions_then(w, "queue-turn.a", "Phone notifications…");
            },
            "queue-turn.a.actions",
            "All",
        )
    };
    let native = json!({"member": member(""), "phones": phones("")});
    assert!(
        native["member"].is_array() && native["phones"].is_array(),
        "attn's sidebar opens both menus: {native}"
    );
    assert_eq!(
        json!({"member": member(MODULE_SCREEN), "phones": phones(MODULE_SCREEN)}),
        native
    );
}

fn typing_look(world: &World) -> Value {
    json!({
        "typed": world.screen().find(Target::role("text-input")).and_then(|n| n.value),
        "in_field": world.screen().focused().is_some_and(|n| n.role == "text-input"),
        "rows": rows(world),
    })
}

/// What the sidebar shows after each step of moving into the open agent list, typing on it a key
/// a frame, going back to the list and stepping back with Escape twice, and which agent Return
/// opens after Down twice from the filter.
fn typed_on_the_list(screen: &str) -> Value {
    let mut world = started(with_roles(), screen);
    more_agents(&mut world);
    let mut steps = Vec::new();
    world.gesture(|app| app.key(plain(Key::Down)));
    steps.push(typing_look(&world));
    world.gesture(|app| app.type_text("t"));
    steps.push(typing_look(&world));
    world.gesture(|app| app.type_text("b"));
    steps.push(typing_look(&world));
    world.gesture(|app| app.key(plain(Key::Down)));
    steps.push(typing_look(&world));
    world.gesture(|app| app.key(plain(Key::Escape)));
    steps.push(typing_look(&world));
    world.gesture(|app| app.key(plain(Key::Escape)));
    steps.push(typing_look(&world));
    more_agents(&mut world);
    world.gesture(|app| app.key(plain(Key::Down)));
    world.gesture(|app| app.key(plain(Key::Down)));
    world.gesture(|app| app.key(plain(Key::Enter)));
    json!({"steps": steps, "opens": sent(&world, "desktop_show_session", &["session_id"])})
}

#[test]
fn typing_on_the_sessions_screen_s_agent_list_filters_it_as_attn_s_sidebar_does() {
    let native = typed_on_the_list("");
    assert_eq!(
        native["steps"][2]["typed"],
        json!("tb"),
        "attn's sidebar moves typing into its filter: {native}"
    );
    assert_eq!(typed_on_the_list(MODULE_SCREEN), native);
}

#[test]
fn pressing_a_role_chip_takes_the_keyboard_out_of_the_filter_as_attn_s_sidebar_does() {
    let steps = |screen: &str| {
        let mut world = started(with_roles(), screen);
        more_agents(&mut world);
        let opened = typing_look(&world);
        click(&mut world, "queue.chip.builders");
        let chosen = typing_look(&world);
        world.gesture(|app| app.type_text("t"));
        json!([opened, chosen, typing_look(&world)])
    };
    let native = steps("");
    assert_eq!(
        [0, 1, 2].map(|at| native[at]["in_field"] == json!(true)),
        [true, false, true],
        "a chip takes the keyboard from the filter, and typing brings it back: {native}"
    );
    assert_eq!(native[2]["typed"], json!("t"));
    assert_eq!(steps(MODULE_SCREEN), native);
}

#[test]
fn bots_and_their_routines_stay_out_of_the_sessions_screen() {
    let mut initial = with_a_chain();
    let settings = initial.settings.get_or_insert_with(Default::default);
    settings.insert("bots_enabled".into(), "true".into());
    settings.insert("chat_agents_enabled".into(), "true".into());
    if let Some(sessions) = initial.sessions.as_mut() {
        for s in sessions.iter_mut() {
            if s.id == "tb" {
                s.seed_id = Some("s-1".into());
            }
        }
        let mut bot = session("b", "idle");
        bot.label = "Ledger".into();
        bot.kind = "chat".into();
        bot.bot = Some("ledger".into());
        bot.turn_owed = Some(true);
        let mut routine = session("r", "idle");
        routine.label = "Rent check".into();
        routine.kind = "chat".into();
        routine.routine = Some(7);
        routine.turn_owed = Some(true);
        sessions.extend([bot, routine]);
    }
    if let Some(desktop) = initial.desktops.as_mut().and_then(|d| d.first_mut()) {
        let did = desktop.id.clone();
        desktop.panes.push(pane(&did, "p-bot", "b"));
        desktop.panes.push(pane(&did, "p-routine", "r"));
    }
    let mut world = started(initial, MODULE_SCREEN);
    assert_eq!(
        rows(&world),
        json!(["Open tb"]),
        "bot chats and routine chats stay out of the Sessions screen"
    );
    let row = Target::role("list-item").name("Open tb");
    rest_on(&mut world, row);
    assert!(has(&world, PEEK), "the row opens attn's own agent card");
}

#[test]
fn removing_the_last_agent_of_a_chosen_role_shows_the_remaining_agents_instead_of_trapping_the_sidebar()
 {
    let mut world = started(with_roles(), MODULE_SCREEN);
    click(&mut world, "queue.chip.builders");
    assert_eq!(rows(&world), json!(["Open tb"]));

    for id in ["tb", "b1"] {
        world.daemon.emit(SessionUnregisteredMessage {
            session: session(id, "idle"),
            ..SessionUnregisteredMessage::new()
        });
    }
    world.settle_until(
        "the remaining session returns once no builders remain",
        |w| rows(w) == json!(["Open a"]),
    );
    more_agents(&mut world);
    assert_eq!(
        rows(&world),
        json!(["Open a", "Open w1"]),
        "stale persisted role filter does not hide remaining agents when chips disappear"
    );

    let settled = started(
        queue(one_desktop(vec![session("w1", "working")])),
        MODULE_SCREEN,
    );
    assert!(
        settled.runtime_is_at_rest(),
        "an idle Sessions sidebar with no active timers is at rest"
    );
}

/// What the field that holds the keyboard inside `drawing` reads.
fn typed_in(world: &World, drawing: &str) -> Option<String> {
    (world.screen().descendants(Target::key(drawing)).into_iter())
        .find(|node| node.is("focused"))
        .and_then(|node| node.value)
}

#[test]
fn the_agent_list_keys_open_the_list_with_the_keyboard_in_its_filter_and_close_it_again() {
    for screen in ["", MODULE_SCREEN] {
        let at = format!("on {screen:?}");
        let mut world = started(the_queue(), screen);
        let press = |world: &mut World| {
            world.gesture(|app| app.key(chord(Action::SidebarAgentList)));
        };
        open_row(&mut world, "b");

        press(&mut world);
        assert!(!has(&world, "palette.field"), "{at}: no palette opens");
        world.gesture(|app| app.type_text("w"));
        assert_eq!(
            typed_in(&world, "sidebar.queue").as_deref(),
            Some("w"),
            "{at}: typing filters the list"
        );

        press(&mut world);
        assert_eq!(
            typed_in(&world, "sidebar.queue"),
            None,
            "{at}: the list closes"
        );
        assert!(!has(&world, "queue.filter"), "{at}: the list closes");

        press(&mut world);
        assert_eq!(
            typed_in(&world, "sidebar.queue").as_deref(),
            Some(""),
            "{at}: the list opens again with an empty filter"
        );
    }
}

const TAKES_ACTIONS: &str = r#"
local attn = require("@attn/attn")
local ui = require("@rune/ui")
local heard = {}
return {
	action = function(id)
		table.insert(heard, id)
		attn.focus("mine.field")
		attn.run("session.settle", { id = "a" })
	end,
	render = function()
		return ui.col({ key = "mine" }, {
			ui.text("heard [" .. table.concat(heard, " ") .. "]"),
			ui.field({ key = "mine.field", label = "Mine" }),
			ui.button({ key = "mine.run", label = "All agents", onPress = function()
				attn.run("sidebar.agentList")
			end }),
		})
	end,
}
"#;

const TAKES_NONE: &str = r#"
local ui = require("@rune/ui")
return {
	render = function()
		return ui.text("takes no action", { key = "mine" })
	end,
}
"#;

/// A world whose sidebar draws `sidebar` and whose desktop holds a tile that draws `tile`.
fn with_screens(sidebar: &str, tile: &str) -> World {
    with_screens_and_tile_in(None, sidebar, tile)
}

/// `with_screens`, whose tile is popped out into a window with the bounds `window` when it names some.
fn with_screens_and_tile_in(window: Option<Value>, sidebar: &str, tile: &str) -> World {
    let mut initial = the_queue();
    initial
        .settings
        .get_or_insert_with(Default::default)
        .extend([
            ("modules_enabled".to_owned(), "true".to_owned()),
            ("sidebar.screen".to_owned(), "mine/side".to_owned()),
        ]);
    let desktop = &mut initial.desktops.as_mut().expect("desktops")[0];
    let mut shown = json!({
        "type": "tile",
        "tile_id": "tile-mine",
        "tile_kind": "module",
        "tile_params": json!({ "module": "mine", "screen": "panel" }).to_string(),
    });
    if let Some(window) = window {
        shown["window"] = window;
    }
    desktop.tree_json = row([attn_testkit::tree::pane("p0"), shown]).to_string();
    let mut world = World::start_sized(Daemon::scripted().state(initial), (1600.0, 900.0));
    let screen = |name: &str, place: &str| ModuleScreen {
        name: name.into(),
        place: place.into(),
        script: Some(format!("{name}.luau")),
        ..ModuleScreen::default()
    };
    world.daemon.emit(ModuleSourceEvent {
        module: "mine".into(),
        title: "Mine".into(),
        profile_id: "work".into(),
        version: 1,
        files: BTreeMap::from([
            ("side.luau".to_owned(), sidebar.to_owned()),
            ("panel.luau".to_owned(), tile.to_owned()),
        ]),
        screens: vec![screen("side", "sidebar"), screen("panel", "tile")],
        ..ModuleSourceEvent::new()
    });
    world.gesture(|app| app.key(chord(Action::DesktopSelect1)));
    world.settle_until("both screens draw", |world| {
        let window = world.tile_windows().into_iter().next();
        let tile = window.map_or(world.runtime(), |window| world.tile_runtime(&window.key));
        let draws = |runtime, key| {
            super::drawn_words_in(runtime, key).is_some_and(|words| !words.is_empty())
        };
        draws(world.runtime(), "module.sidebar") && draws(tile, "tile.tile-mine")
    });
    world
}

/// The actions the screen drawn at `drawing` says it heard.
fn heard(world: &World, drawing: &str) -> String {
    let words = super::drawn_words(world, drawing).unwrap_or_default();
    let (_, after) = words.split_once("heard [").expect("the screen draws");
    after.split_once(']').expect("the list ends").0.to_owned()
}

#[test]
fn a_sidebar_screen_that_exports_action_takes_the_agent_list_action_as_the_persons_act() {
    type Way = fn(&mut World);
    let ways: [(&str, Way); 2] = [
        ("its keys", |world| {
            world.gesture(|app| app.key(chord(Action::SidebarAgentList)));
        }),
        ("a press in another screen", |world| {
            world.gesture(|app| app.click(Target::role("button").name("All agents")));
        }),
    ];
    for (way, run) in ways {
        let mut world = with_screens(
            &TAKES_ACTIONS.replace("All agents", "Mine alone"),
            TAKES_ACTIONS,
        );
        run(&mut world);
        world.settle();
        assert_eq!(
            heard(&world, "module.sidebar"),
            "sidebar.agentList",
            "from {way}, the sidebar's screen hears the action once"
        );
        assert_eq!(
            heard(&world, "tile.tile-mine"),
            "",
            "from {way}, the screen in a tile hears nothing"
        );
        assert!(
            !has(&world, "palette.field"),
            "from {way}, no palette opens"
        );
        assert_eq!(
            sent(&world, "settle_turn", &["session_id"]),
            json!([{ "session_id": "a" }]),
            "from {way}, the call may run a command"
        );
        world.gesture(|app| app.type_text("hi"));
        assert_eq!(
            typed_in(&world, "module.sidebar").as_deref(),
            Some("hi"),
            "from {way}, the field the call focused has the keyboard"
        );
    }
}

#[test]
fn an_agents_press_that_reaches_the_sidebars_action_stays_the_agents() {
    an_agents_press_settles_nothing_and_the_persons_next_one_does(None);
}

#[test]
fn an_agents_press_in_a_popped_out_tile_that_reaches_the_sidebars_action_stays_the_agents() {
    an_agents_press_settles_nothing_and_the_persons_next_one_does(Some(
        json!({"x": 60.0, "y": 60.0, "width": 900.0, "height": 700.0}),
    ));
}

fn an_agents_press_settles_nothing_and_the_persons_next_one_does(window: Option<Value>) {
    let popped_out = window.is_some();
    let mut world = with_screens_and_tile_in(window, TAKES_ACTIONS, TAKES_ACTIONS);
    let window = (world.tile_windows().first()).map(|window| window.key.clone());
    assert_eq!(window.is_some(), popped_out);
    let screen = match &window {
        Some(window) => world.tile_screen(window),
        None => world.screen(),
    };
    let bounds = |key: &str| screen.bounds(Target::key(key)).expect(key);
    let [left, top, ..] = bounds("module.tile-mine.body");
    let [x, y, w, h] = bounds("tile.tile-mine:mine.run");
    let answer = world.agent_asks(TileRequestMessage {
        request_id: "agent".into(),
        action: "press".into(),
        desktop_id: "d1".into(),
        tile_id: "tile-mine".into(),
        at: Some(TilePoint {
            x: f64::from(x - left + w / 2.0),
            y: f64::from(y - top + h / 2.0),
        }),
        ..TileRequestMessage::new()
    });
    assert_eq!(answer.expect("the window answers")["success"], true);
    world.settle();
    assert_eq!(heard(&world, "module.sidebar"), "sidebar.agentList");
    assert_eq!(sent(&world, "settle_turn", &["session_id"]), json!([]));

    let all_agents = Target::key("tile.tile-mine:mine.run");
    match &window {
        Some(window) => world.tile_gesture(window, |app| app.click(all_agents)),
        None => world.gesture(|app| app.click(all_agents)),
    }
    world.settle();
    assert_eq!(
        sent(&world, "settle_turn", &["session_id"]),
        json!([{ "session_id": "a" }]),
        "the person's press right after it is theirs"
    );
}

#[test]
fn the_agent_list_keys_open_the_agents_palette_where_no_shown_sidebar_screen_takes_it() {
    let opens_the_palette = |world: &mut World, at: &str| {
        world.gesture(|app| app.key(chord(Action::SidebarAgentList)));
        assert!(has(world, "palette.row.agent:w1"), "{at}");
        world.gesture(|app| app.key(plain(Key::Escape)));
        assert!(!has(world, "palette.field"), "{at}");
    };

    let mut without = with_screens(TAKES_NONE, TAKES_ACTIONS);
    opens_the_palette(&mut without, "with an action in a tile's screen alone");
    assert_eq!(heard(&without, "tile.tile-mine"), "");

    let mut world = with_screens(TAKES_ACTIONS, TAKES_NONE);
    world.gesture(|app| app.key(chord(Action::SessionToggleSidebar)));
    opens_the_palette(&mut world, "with the sidebar hidden");
    world.gesture(|app| app.key(chord(Action::SessionToggleSidebar)));
    let flow = |world: &World, queue: bool| {
        world.daemon.emit(SettingsUpdatedMessage {
            settings: Some(BTreeMap::from([
                ("modules_enabled".to_owned(), "true".to_owned()),
                ("queue_mode_enabled".to_owned(), queue.to_string()),
                ("sidebar.screen".to_owned(), "mine/side".to_owned()),
            ])),
            ..SettingsUpdatedMessage::new()
        });
    };
    flow(&world, false);
    world.settle_until("the desktop flow shows attn's own sidebar", |world| {
        !has(world, "module.sidebar")
    });
    opens_the_palette(&mut world, "in the desktop flow");
    flow(&world, true);
    world.settle_until("the queue flow shows the screen again", |world| {
        has(world, "module.sidebar")
    });
    assert_eq!(
        heard(&world, "module.sidebar"),
        "",
        "the screen heard nothing while it did not fill the sidebar"
    );
}

#[test]
fn an_action_that_runs_its_own_id_is_an_error_and_not_a_loop() {
    let runs_itself = TAKES_ACTIONS.replace(
        r#"attn.run("session.settle", { id = "a" })"#,
        "attn.run(id)",
    );
    let mut world = with_screens(&runs_itself, TAKES_NONE);
    let wake_at_rest = world.runtime().wake_deadline();
    world.gesture(|app| app.key(chord(Action::SidebarAgentList)));
    world.settle();
    assert!(!world.runtime().animating);
    assert_eq!(world.runtime().wake_deadline(), wake_at_rest);
    assert_eq!(heard(&world, "module.sidebar"), "sidebar.agentList");
    assert!(
        texts(&world, "module.sidebar")
            .iter()
            .any(|text| text.contains("cannot run the id attn called it with")),
        "the screen's error shows above it"
    );
}
