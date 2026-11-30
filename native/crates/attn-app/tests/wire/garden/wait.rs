use attn_protocol::{
    SeedWaitCondition, SeedWaitEnd, SeedWaitView, SeedWatchedPullRequest, WakeCheck,
};
use attn_testkit::WALL_START_MS;

use super::*;

const DEADLINE_MS: i64 = WALL_START_MS + 30 * 60 * 1000;

fn watching(readiness: &str, state: &str) -> SeedWatchedPullRequest {
    SeedWatchedPullRequest {
        pr_id: "github.com:victorarias/attn#123".into(),
        url: "https://github.com/victorarias/attn/pull/123".into(),
        state: state.into(),
        readiness_state: readiness.into(),
    }
}

fn waiting(pull_request: SeedWatchedPullRequest, resume_blocked: Option<&str>) -> Seed {
    with(seed("s-stand1", "merge the readiness check"), |s| {
        s.status = "growing".into();
        s.claimed = true;
        s.tender = Some(PartyView {
            name: "Trellis".into(),
            r#ref: "member:trellis".into(),
            session_id: None,
        });
        s.wait = Some(SeedWaitView {
            note: "Merge once approved".into(),
            deadline: "2026-11-12T09:30:00Z".into(),
            conditions: vec![SeedWaitCondition {
                kind: "seed_closes".into(),
                target: "s-rollout".into(),
            }],
            pull_requests: vec![pull_request],
            resume_blocked: resume_blocked.map(str::to_owned),
            set_at: "2026-11-05T09:00:00Z".into(),
            set_by: ActorView {
                name: "the user".into(),
                r#ref: "user".into(),
            },
            wakes: "member".into(),
            ..SeedWaitView::default()
        });
    })
}

fn ended(seed: Seed) -> Seed {
    with(seed, |s| {
        if let Some(wait) = s.wait.as_mut() {
            wait.ended = Some(SeedWaitEnd {
                at: "2026-11-12T09:10:00Z".into(),
                cause: "condition".into(),
                ..SeedWaitEnd::default()
            });
            wait.pull_requests.clear();
            wait.resume_blocked = None;
        }
        s.rev += 1;
    })
}

fn growing() -> Seed {
    with(seed("s-grow11", "ship the other thing"), |s| {
        s.status = "growing".into()
    })
}

fn deadline() -> String {
    let at = rune::time::LocalTime::at(DEADLINE_MS);
    format!("until {}:{:02}", at.hour, at.minute)
}

fn words_in(world: &World, key: &str) -> Vec<String> {
    world
        .screen()
        .descendants(Target::key(key))
        .into_iter()
        .filter_map(|n| n.name)
        .collect()
}

fn card(world: &World, id: &str) -> Vec<String> {
    words_in(world, &format!("garden.board.card.{id}"))
}

fn row(world: &World, id: &str) -> Vec<String> {
    words_in(world, &format!("garden.row.{id}"))
}

fn marker(world: &World, id: &str) -> Option<(String, String)> {
    let node = world
        .screen()
        .find(Target::key(format!("garden.row.{id}.wait")))?;
    Some((node.name?, node.description.unwrap_or_default()))
}

fn open_board(seeds: Vec<Seed>) -> World {
    let mut world = open_garden_sized(daemon(seeds, Vec::new()), THREE_COLUMNS);
    world.gesture(|app| app.key(board()));
    click(&mut world, "board");
    world
}

fn says(words: &[String], what: &str) -> bool {
    words.iter().any(|w| w == what)
}

#[test]
fn marks_a_waiting_card_with_its_note_pull_request_seed_and_deadline_and_follows_the_watch() {
    let mut world = open_board(vec![waiting(watching("blocked", "open"), None), growing()]);
    let shown = card(&world, "s-stand1");
    for words in [
        "waiting",
        "#123 blocked",
        "s-rollout closes",
        "Merge once approved",
        &deadline(),
    ] {
        assert!(says(&shown, words), "{words} in {shown:?}");
    }
    assert!(!says(&card(&world, "s-grow11"), "waiting"));

    push(
        &mut world,
        vec![waiting(watching("ready", "open"), None), growing()],
    );
    let shown = card(&world, "s-stand1");
    assert!(
        says(&shown, "#123 ready") && !says(&shown, "#123 blocked"),
        "{shown:?}"
    );

    push(
        &mut world,
        vec![waiting(watching("", "merged"), None), growing()],
    );
    assert!(says(&card(&world, "s-stand1"), "#123 merged"));
    assert!(world.runtime_is_at_rest());
}

#[test]
fn a_card_drops_its_marker_when_the_wait_ends_and_says_why_a_resume_is_blocked_while_it_is() {
    let standing = waiting(watching("blocked", "open"), None);
    let mut world = open_board(vec![standing.clone()]);
    assert!(
        !card(&world, "s-stand1")
            .iter()
            .any(|w| w.starts_with("resume blocked"))
    );

    push(
        &mut world,
        vec![waiting(
            watching("blocked", "open"),
            Some("worktree removed"),
        )],
    );
    let blocked = world
        .screen()
        .descendants(Target::key("garden.board.card.s-stand1"))
        .into_iter()
        .find(|n| n.name.as_deref() == Some("resume blocked: worktree removed"))
        .expect("the card says why the resume is blocked");
    assert_eq!(blocked.description.as_deref(), Some("worktree removed"));

    push(&mut world, vec![standing.clone()]);
    assert!(
        !card(&world, "s-stand1")
            .iter()
            .any(|w| w.starts_with("resume blocked"))
    );

    push(&mut world, vec![ended(standing)]);
    let shown = card(&world, "s-stand1");
    for gone in [
        "waiting",
        "Merge once approved",
        "#123 blocked",
        "s-rollout closes",
    ] {
        assert!(!says(&shown, gone), "{gone} in {shown:?}");
    }
    assert!(world.runtime_is_at_rest());
}

#[test]
fn marks_a_waiting_row_with_its_note_pull_request_seed_deadline_and_blocked_resume_in_the_tooltip()
{
    let mut world = open_garden(vec![waiting(watching("blocked", "open"), None), growing()]);
    let (word, details) = marker(&world, "s-stand1").expect("the row is marked");
    assert_eq!(word, "waiting");
    for line in [
        "Merge once approved",
        "victorarias/attn#123 blocked",
        "s-rollout closes",
        &deadline(),
    ] {
        assert!(details.lines().any(|l| l == line), "{line} in {details:?}");
    }
    assert_eq!(marker(&world, "s-grow11"), None);
    assert!(says(&row(&world, "s-grow11"), "growing"));

    let blocked = waiting(watching("blocked", "open"), Some("worktree removed"));
    push(&mut world, vec![blocked.clone(), growing()]);
    let (word, details) = marker(&world, "s-stand1").expect("the row is marked");
    assert_eq!(word, "waiting · resume blocked");
    assert!(
        details
            .lines()
            .any(|l| l == "resume blocked: worktree removed")
    );

    push(&mut world, vec![ended(blocked), growing()]);
    assert_eq!(marker(&world, "s-stand1"), None);
    assert!(says(&row(&world, "s-stand1"), "growing"));
    assert!(world.runtime_is_at_rest());
}

#[test]
fn keeps_a_waiting_rows_dependency_blockers_beside_its_marker_until_the_blocker_closes() {
    let standing = waiting(watching("blocked", "open"), None);
    let blocker = with(seed("s-block1", "the prerequisite"), |s| {
        s.edges.push(edge("blocks", "s-stand1"))
    });
    let other = seed("s-other1", "waits its turn");
    let other_blocker = with(seed("s-block2", "the other prerequisite"), |s| {
        s.edges.push(edge("blocks", "s-other1"))
    });
    let quiet = with(standing.clone(), |s| {
        s.id = "s-stand2".into();
        s.title = "wait for the rollout".into();
    });
    let garden = |standing: Seed, blocker: Seed| {
        vec![
            blocker,
            standing,
            other_blocker.clone(),
            other.clone(),
            quiet.clone(),
        ]
    };
    let mut world = open_garden(garden(standing.clone(), blocker.clone()));
    assert!(says(&row(&world, "s-stand1"), "blocked by 1"));
    assert!(marker(&world, "s-stand2").is_some());
    assert!(!says(&row(&world, "s-stand2"), "blocked by 1"));
    assert!(says(&row(&world, "s-other1"), "blocked by 1"));
    assert_eq!(marker(&world, "s-other1"), None);

    let resume_blocked = waiting(watching("blocked", "open"), Some("worktree removed"));
    push(&mut world, garden(resume_blocked.clone(), blocker.clone()));
    assert_eq!(
        marker(&world, "s-stand1").map(|(word, _)| word).as_deref(),
        Some("waiting · resume blocked")
    );
    assert!(says(&row(&world, "s-stand1"), "blocked by 1"));

    push(
        &mut world,
        garden(resume_blocked, closed(blocker, "harvested")),
    );
    assert!(marker(&world, "s-stand1").is_some());
    assert!(!says(&row(&world, "s-stand1"), "blocked by 1"));
    assert!(world.runtime_is_at_rest());
}

#[test]
fn keeps_only_waiting_seeds_under_the_waiting_lens_and_lets_one_go_when_its_wait_ends() {
    let standing = waiting(watching("blocked", "open"), None);
    let ready = with(seed("s-wait11", "not started yet"), |s| s.ready = true);
    let mut world = open_garden(vec![standing.clone(), growing(), ready.clone()]);
    assert!(
        rows(&world)
            .iter()
            .any(|r| r.starts_with("ship the other thing"))
    );

    type_query(&mut world, "is:waiting");
    let listed = rows(&world);
    assert!(
        listed
            .iter()
            .any(|r| r.starts_with("merge the readiness check")),
        "{listed:?}"
    );
    assert!(!listed.iter().any(|r| r.starts_with("ship the other thing")));
    assert!(!listed.iter().any(|r| r.starts_with("not started yet")));

    push(&mut world, vec![ended(standing), growing(), ready]);
    assert!(
        !rows(&world)
            .iter()
            .any(|r| r.starts_with("merge the readiness check"))
    );
    assert!(world.runtime_is_at_rest());
}

fn at_risk(seed: Seed) -> Seed {
    with(seed, |s| {
        if let Some(wait) = s.wait.as_mut() {
            wait.check = Some(WakeCheck {
                state: "at_risk".into(),
                reason: Some("the original directory no longer exists".into()),
            });
        }
        s.rev += 1;
    })
}

#[test]
fn marks_a_waiting_card_and_row_whose_wake_is_at_risk_with_the_reason_until_it_clears() {
    let standing = waiting(watching("blocked", "open"), None);
    let mut world = open_board(vec![at_risk(standing.clone())]);
    let risk = world
        .screen()
        .descendants(Target::key("garden.board.card.s-stand1"))
        .into_iter()
        .find(|n| {
            n.name.as_deref() == Some("wake at risk: the original directory no longer exists")
        })
        .expect("the card says why the wake is at risk");
    assert_eq!(
        risk.description.as_deref(),
        Some("the original directory no longer exists")
    );
    assert!(says(&card(&world, "s-stand1"), &deadline()));
    push(&mut world, vec![standing.clone()]);
    assert!(
        !card(&world, "s-stand1")
            .iter()
            .any(|w| w.starts_with("wake at risk"))
    );

    let world = open_garden(vec![at_risk(standing)]);
    let (word, details) = marker(&world, "s-stand1").expect("the row is marked");
    assert_eq!(word, "waiting · wake at risk");
    for line in [
        "wake at risk: the original directory no longer exists",
        &deadline(),
    ] {
        assert!(details.lines().any(|l| l == line), "{line} in {details:?}");
    }
    assert!(world.runtime_is_at_rest());
}

fn click_key(world: &mut World, key: &str) {
    world.gesture(|app| app.click(Target::key(key)));
    world.settle();
}

#[test]
fn a_waiting_row_in_the_drawer_offers_wake_now_and_confirmed_cancel_wait() {
    let standing = waiting(watching("blocked", "open"), None);
    let mut world = open_garden(vec![standing.clone(), growing()]);

    assert!(
        world
            .screen()
            .find(Target::key("garden.wait.wake.s-stand1"))
            .is_some()
    );
    assert!(
        world
            .screen()
            .find(Target::key("garden.wait.cancel.s-stand1"))
            .is_some()
    );
    assert!(
        world
            .screen()
            .find(Target::key("garden.wait.wake.s-grow11"))
            .is_none()
    );

    click_key(&mut world, "garden.wait.wake.s-stand1");
    let sent = world.daemon.sent_of("seed_wait_end");
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0]["seed_id"], "s-stand1");
    assert_eq!(sent[0]["action"], "wake_now");

    click_key(&mut world, "garden.wait.cancel.s-stand1");
    assert!(
        world
            .screen()
            .find(
                Target::role("dialog")
                    .name("Cancel the wait on s-stand1? Nothing wakes Trellis then.")
            )
            .is_some(),
        "Cancel wait asks before canceling:\n{}",
        world.screen()
    );
    assert_eq!(world.daemon.sent_of("seed_wait_end").len(), 1);

    click_key(&mut world, "garden.wait.cancel.keep");
    assert!(world.screen().find(Target::role("dialog")).is_none());
    assert_eq!(world.daemon.sent_of("seed_wait_end").len(), 1);

    click_key(&mut world, "garden.wait.cancel.s-stand1");
    click_key(&mut world, "garden.wait.cancel.yes");
    let sent = world.daemon.sent_of("seed_wait_end");
    assert_eq!(sent.len(), 2);
    assert_eq!(sent[1]["seed_id"], "s-stand1");
    assert_eq!(sent[1]["action"], "cancel");
    assert!(world.runtime_is_at_rest());
}

#[test]
fn a_waiting_board_card_and_opened_seed_offer_controls_and_omit_wake_now_when_resume_is_blocked() {
    let standing = waiting(watching("blocked", "open"), None);
    let mut world = open_board(vec![at_risk(standing.clone())]);

    assert!(
        world
            .screen()
            .find(Target::key("garden.board.wait.wake.s-stand1"))
            .is_some()
    );
    assert!(
        world
            .screen()
            .find(Target::key("garden.board.wait.cancel.s-stand1"))
            .is_some()
    );

    click_key(&mut world, "garden.board.wait.wake.s-stand1");
    let sent = world.daemon.sent_of("seed_wait_end");
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0]["seed_id"], "s-stand1");
    assert_eq!(sent[0]["action"], "wake_now");

    let blocked = waiting(watching("blocked", "open"), Some("worktree removed"));
    push(&mut world, vec![blocked]);
    assert!(
        world
            .screen()
            .find(Target::key("garden.board.wait.wake.s-stand1"))
            .is_none(),
        "resume_blocked hides Wake now on the board"
    );
    assert!(
        world
            .screen()
            .find(Target::key("garden.board.wait.cancel.s-stand1"))
            .is_some()
    );

    click_key(&mut world, "garden.board.wait.cancel.s-stand1");
    click_key(&mut world, "garden.wait.cancel.yes");
    let sent = world.daemon.sent_of("seed_wait_end");
    assert_eq!(sent.len(), 2);
    assert_eq!(sent[1]["seed_id"], "s-stand1");
    assert_eq!(sent[1]["action"], "cancel");

    let mut drawer = open_garden(vec![standing.clone()]);
    click_key(&mut drawer, "garden.row.s-stand1");
    assert!(
        drawer
            .screen()
            .find(Target::key("garden.head.wait.wake.s-stand1"))
            .is_some()
    );
    click_key(&mut drawer, "garden.head.wait.wake.s-stand1");
    let sent = drawer.daemon.sent_of("seed_wait_end");
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0]["seed_id"], "s-stand1");
    assert_eq!(sent[0]["action"], "wake_now");
    assert!(drawer.runtime_is_at_rest());
    assert!(world.runtime_is_at_rest());
}
