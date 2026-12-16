use attn_protocol::{
    SavedWorktree, Session, Worktree, WorktreeListResult, WorktreeListResultEvent,
    WorktreeRecovery, WorktreeRemovalDecision, WorktreeRemovalPreview,
    WorktreeRemovalPreviewProgress, WorktreeRemovalPreviewProgressEvent,
    WorktreeRemovalPreviewResultEvent, WorktreeRepository, WorktreeStateChangedEvent,
    WorktreeSweepEntry, WorktreeSweepLogResult, WorktreeSweepLogResultEvent, WorktreeSweptEvent,
};
use attn_testkit::{Request, World, message};
use rune::Key;

use super::super::queue::ago;
use super::super::sidebar::{desktop, pane, state};
use super::{
    click, come_back, entry, focused, hang_up, has, heard, ledger_daemon, letter, name, open,
    plain, query_text, rows, selected, text_in, type_query,
};

const MAIN: &str = "/projects/attn";
const PATH: &str = "/projects/attn--feat-one";
const TWO: &str = "/projects/attn--feat-two";
const GONE: &str = "/projects/attn--feat-gone";
const THEIRS: &str = "/projects/attn--feat-theirs";

fn saved(path: &str, recovery: Option<WorktreeRecovery>) -> SavedWorktree {
    SavedWorktree {
        path: path.into(),
        branch: "feat/gone".into(),
        main_repo: MAIN.into(),
        phase: "saved".into(),
        saved_at: ago(30),
        recovery,
    }
}
fn worktree(path: &str, branch: &str) -> Worktree {
    Worktree {
        path: path.into(),
        branch: branch.into(),
        main_repo: MAIN.into(),
        observed_at: Some(ago(60)),
        sweep_status: Some("scheduled".into()),
        sweep_reason: Some("merged and clean; idle 3 of 14 days".into()),
        sweep_at: Some(ago(-10 * 24 * 60)),
        merged_signal: Some("ancestor".into()),
        ..Worktree::default()
    }
}

fn feat_one() -> Worktree {
    worktree(PATH, "feat/one")
}

fn integration() -> Vec<WorktreeRepository> {
    vec![WorktreeRepository {
        main_repo: MAIN.into(),
        integration_branch: Some("origin/next".into()),
        integration_source: Some("pull_requests".into()),
    }]
}

fn swept(id: &str, path: &str, action: &str, reason: &str, minutes_ago: i64) -> WorktreeSweepEntry {
    WorktreeSweepEntry {
        id: id.into(),
        path: path.into(),
        main_repo: MAIN.into(),
        branch: Some("feat/one".into()),
        action: action.into(),
        reason: Some(reason.into()),
        at: ago(minutes_ago),
    }
}

fn listed(
    request: &Request,
    worktrees: Vec<Worktree>,
    repositories: Vec<WorktreeRepository>,
) -> serde_json::Value {
    message(WorktreeListResultEvent {
        request_id: request["request_id"].as_str().map(str::to_owned),
        success: true,
        worktree_list_result: WorktreeListResult {
            worktrees,
            repositories,
            omitted: 0,
            saved: None,
        },
        ..WorktreeListResultEvent::new()
    })
}

fn serve(world: &World, worktrees: Vec<Worktree>, repositories: Vec<WorktreeRepository>) {
    world.daemon.on("worktree_list", move |r| {
        listed(r, worktrees.clone(), repositories.clone())
    });
}

fn serve_log(world: &World, entries: Vec<WorktreeSweepEntry>) {
    world.daemon.on("worktree_sweep_log", move |r| {
        message(WorktreeSweepLogResultEvent {
            request_id: r["request_id"].as_str().map(str::to_owned),
            success: true,
            worktree_sweep_log_result: WorktreeSweepLogResult {
                entries: entries.clone(),
                omitted: 0,
            },
            ..WorktreeSweepLogResultEvent::new()
        })
    });
}

fn answer(world: &World, cmd: &'static str, event: &'static str, extra: serde_json::Value) {
    world.daemon.on(cmd, move |r| {
        let mut reply = serde_json::json!({"event": event, "request_id": r["request_id"]});
        for (k, v) in extra.as_object().unwrap() {
            reply[k] = v.clone();
        }
        if reply["path"].is_null() {
            reply["path"] = r["path"].clone();
        }
        reply
    });
}

fn world_with(
    sessions: Vec<Session>,
    worktrees: Vec<Worktree>,
    repositories: Vec<WorktreeRepository>,
) -> World {
    let desktops = sessions
        .iter()
        .enumerate()
        .map(|(at, s)| {
            let id = format!("d{at}");
            let p = format!("p{at}");
            desktop(&id, &format!("a{at}"), "One", vec![pane(&id, &p, &s.id)])
        })
        .collect();
    let world = World::start(ledger_daemon(state(sessions, desktops), vec![]));
    serve(&world, worktrees, repositories);
    serve_log(&world, vec![]);
    world
}

fn start(worktrees: Vec<Worktree>) -> World {
    let mut world = world_with(vec![], worktrees, integration());
    open(&mut world);
    click(&mut world, "ledger.tab.worktrees");
    world
}

fn meta(world: &World, path: &str) -> String {
    name(world, &format!("ledger.row.{path}.meta"))
}

fn status(world: &World) -> String {
    text_in(world, "ledger.status")
}

fn sent(world: &World, cmd: &str) -> Vec<serde_json::Value> {
    world
        .daemon
        .sent_of(cmd)
        .into_iter()
        .map(|mut r| {
            let fields = r.as_object_mut().unwrap();
            fields.remove("request_id");
            fields.remove("cmd");
            r
        })
        .collect()
}

#[test]
fn asks_once_groups_worktrees_by_repository_and_merge_branch_and_says_what_the_sweep_decided() {
    let world = start(vec![feat_one(), worktree(TWO, "feat/two")]);

    assert_eq!(rows(&world), [PATH, TWO]);
    assert_eq!(name(&world, &format!("ledger.group.{MAIN}")), "attn");
    assert_eq!(
        name(&world, &format!("ledger.group.{MAIN}.meta")),
        "merges into origin/next"
    );
    assert_eq!(world.daemon.sent_of("worktree_list").len(), 1);
    assert!(status(&world).contains("2 worktrees"));

    assert!(meta(&world, PATH).contains("removing in 10d"));
    assert!(meta(&world, PATH).contains("merged · ancestor"));
    assert_eq!(
        name(&world, "ledger.inspector.sweep-reason"),
        "merged and clean; idle 3 of 14 days"
    );
}

#[test]
fn narrows_by_repo_and_words_and_says_how_many_the_query_hides() {
    let other = Worktree {
        main_repo: "/projects/other".into(),
        ..worktree("/projects/other--x", "x")
    };
    let mut world = world_with(
        vec![],
        vec![feat_one(), other],
        vec![
            WorktreeRepository {
                main_repo: MAIN.into(),
                ..WorktreeRepository::default()
            },
            WorktreeRepository {
                main_repo: "/projects/other".into(),
                ..WorktreeRepository::default()
            },
        ],
    );
    open(&mut world);
    click(&mut world, "ledger.tab.worktrees");

    type_query(&mut world, "repo:attn");
    assert_eq!(rows(&world), [PATH]);
    assert!(status(&world).contains("1 hidden by the query"));

    plain(&mut world, Key::Escape);
    type_query(&mut world, "nothing-like-this");
    assert_eq!(name(&world, "ledger.empty"), "Nothing matches the query.");
    assert_eq!(world.daemon.sent_of("worktree_list").len(), 1);
}

#[test]
fn follows_a_worktree_the_daemon_reports_changed_and_drops_one_it_reports_swept_then_reads_what_it_saved()
 {
    let mut world = start(vec![feat_one()]);

    world.daemon.emit(WorktreeStateChangedEvent {
        worktrees: vec![Worktree {
            dirty: Some(true),
            dirty_files: Some(4),
            sweep_status: Some("kept_dirty".into()),
            ..feat_one()
        }],
        ..WorktreeStateChangedEvent::new()
    });
    world.settle();
    assert!(meta(&world, PATH).contains("dirty 4"));

    serve_saved(&world, vec![], vec![saved(PATH, None)]);
    world.daemon.emit(WorktreeSweptEvent {
        sweep_entry: swept("entry-1", PATH, "removed", "merged", 0),
        ..WorktreeSweptEvent::new()
    });
    world.settle();
    assert_eq!(rows(&world), [format!("saved:{PATH}")]);
    assert_eq!(world.daemon.sent_of("worktree_list").len(), 2);
}

#[test]
fn a_change_pushed_while_the_list_is_closed_shows_when_it_opens_and_a_reconnect_reads_again() {
    let mut world = start(vec![feat_one()]);
    letter(&mut world, "[");
    world.daemon.emit(WorktreeStateChangedEvent {
        worktrees: vec![worktree(TWO, "feat/two")],
        ..WorktreeStateChangedEvent::new()
    });
    world.settle();
    serve(
        &world,
        vec![feat_one(), worktree(TWO, "feat/two")],
        integration(),
    );
    letter(&mut world, "]");
    assert_eq!(rows(&world), [PATH, TWO]);

    hang_up(&mut world);
    serve(&world, vec![feat_one()], integration());
    come_back(&mut world);
    assert_eq!(rows(&world), [PATH]);
    assert_eq!(world.daemon.sent_of("worktree_list").len(), 3);
}

#[test]
fn keeps_a_worktree_and_offers_the_way_back_out() {
    let mut world = start(vec![feat_one()]);
    world.daemon.on("worktree_keep", |r| {
        let keep = r["keep"] == true;
        serde_json::json!({
            "event": "worktree_keep_result",
            "request_id": r["request_id"],
            "success": true,
            "worktrees": [Worktree {
                pinned: Some(keep),
                sweep_status: Some(if keep { "pinned" } else { "scheduled" }.into()),
                ..feat_one()
            }],
        })
    });

    click(&mut world, &format!("ledger.row.{PATH}.verb"));
    assert!(meta(&world, PATH).contains("kept"));
    assert_eq!(name(&world, &format!("ledger.row.{PATH}.verb")), "Unpin");
    click(&mut world, &format!("ledger.row.{PATH}.verb"));

    assert_eq!(name(&world, &format!("ledger.row.{PATH}.verb")), "Keep");
    assert_eq!(
        sent(&world, "worktree_keep"),
        [
            serde_json::json!({"path": PATH, "keep": true}),
            serde_json::json!({"path": PATH, "keep": false}),
        ]
    );
}

#[test]
fn deletes_in_one_step_and_saves_unfinished_changes_only_from_the_preview_it_showed() {
    let mut world = start(vec![
        feat_one(),
        Worktree {
            dirty: Some(true),
            dirty_files: Some(1),
            sweep_status: Some("kept_dirty".into()),
            ..worktree(TWO, "feat/two")
        },
    ]);
    world.daemon.on("delete_worktree", |r| {
        let saved = r["save_changes"] == "tok-1";
        let mut reply = serde_json::json!({
            "event": "delete_worktree_result",
            "request_id": r["request_id"],
            "path": r["path"],
            "success": r["path"] == PATH || saved,
        });
        if r["path"] == TWO && !saved {
            reply["reason_kind"] = "dirty_worktree".into();
            reply["error"] = "kept it: it has unfinished changes in 1 file".into();
            reply["unsaved"] = serde_json::json!({
                "token": "tok-1",
                "files": [{"path": "wip.txt", "status": "??", "bytes": 4}],
                "omitted": 0,
                "bytes": 4,
            });
        }
        reply
    });

    assert_eq!(name(&world, "ledger.inspector.action.1"), "Delete");
    click(&mut world, "ledger.inspector.action.1");
    click(&mut world, &format!("ledger.row.{TWO}"));
    click(&mut world, "ledger.inspector.action.1");

    assert_eq!(
        name(&world, &format!("ledger.row.{TWO}.note")),
        "kept it: it has unfinished changes in 1 file"
    );
    let cost = name(&world, "ledger.inspector.unsaved.cost");
    assert!(
        cost.contains("this file") && cost.contains("local Git"),
        "{cost}"
    );
    assert!(text_in(&world, "ledger.inspector.unsaved").contains("wip.txt"));
    assert_eq!(
        name(&world, "ledger.inspector.action.1"),
        "Save changes and delete"
    );
    plain(&mut world, Key::Escape);
    assert_eq!(name(&world, "ledger.inspector.action.1"), "Delete");
    assert!(has(&world, "ledger.panel"));

    click(&mut world, "ledger.inspector.action.1");
    click(&mut world, "ledger.inspector.action.1");
    assert_eq!(
        sent(&world, "delete_worktree"),
        [
            serde_json::json!({"path": PATH}),
            serde_json::json!({"path": TWO}),
            serde_json::json!({"path": TWO}),
            serde_json::json!({"path": TWO, "save_changes": "tok-1"}),
        ]
    );
}

fn serve_saved(world: &World, worktrees: Vec<Worktree>, saved: Vec<SavedWorktree>) {
    world.daemon.on("worktree_list", move |r| {
        let mut reply = listed(r, worktrees.clone(), integration());
        reply["worktree_list_result"]["saved"] = serde_json::to_value(&saved).unwrap();
        reply
    });
}

fn start_saved(worktrees: Vec<Worktree>, saved: Vec<SavedWorktree>) -> World {
    let mut world = world_with(vec![], vec![], integration());
    serve_saved(&world, worktrees, saved);
    open(&mut world);
    click(&mut world, "ledger.tab.worktrees");
    world
}

#[test]
fn a_saved_worktree_restores_or_shows_the_checkout_holding_its_branch_and_hides_another_profiles_details()
 {
    let mut world = start_saved(
        vec![feat_one()],
        vec![
            saved(
                GONE,
                Some(WorktreeRecovery {
                    actions: vec!["restore".into(), "discard".into()],
                    occupied_by: Some(PATH.into()),
                    problem: Some(format!("branch feat/gone is checked out at {PATH}")),
                    ..WorktreeRecovery::default()
                }),
            ),
            saved(THEIRS, None),
        ],
    );
    answer(
        &world,
        "worktree_restore",
        "worktree_restore_result",
        serde_json::json!({"worktree_restore_result": {"path": GONE, "success": true}}),
    );
    let gone = format!("saved:{GONE}");
    let theirs = format!("saved:{THEIRS}");

    assert_eq!(
        rows(&world),
        [PATH.to_owned(), gone.clone(), theirs.clone()]
    );
    assert!(meta(&world, &gone).contains("saved"));
    assert!(meta(&world, &gone).contains("checked out at"));
    assert_eq!(name(&world, &format!("ledger.row.{gone}.verb")), "Restore");
    assert!(!has(&world, &format!("ledger.row.{theirs}.verb")));
    assert!(status(&world).contains("2 saved"));

    click(&mut world, &format!("ledger.row.{gone}.more"));
    assert_eq!(
        name(&world, &format!("ledger.row.{gone}.menu.2")),
        "Show attn--feat-one"
    );
    click(&mut world, &format!("ledger.row.{gone}.menu.2"));
    assert_eq!(selected(&world).as_deref(), Some(PATH));
    assert!(world.daemon.sent_of("worktree_restore").is_empty());

    let reads = world.daemon.sent_of("worktree_list").len();
    click(&mut world, &format!("ledger.row.{gone}.verb"));
    assert_eq!(
        sent(&world, "worktree_restore"),
        [serde_json::json!({"path": GONE})]
    );
    assert_eq!(world.daemon.sent_of("worktree_list").len(), reads + 1);

    click(&mut world, &format!("ledger.row.{theirs}"));
    assert!(
        text_in(&world, "ledger.inspector").contains("only a profile whose sessions worked here")
    );
}

#[test]
fn discards_a_save_only_for_the_loss_it_showed() {
    let mut world = start_saved(
        vec![],
        vec![saved(
            GONE,
            Some(WorktreeRecovery {
                actions: vec!["restore".into(), "discard".into()],
                ..WorktreeRecovery::default()
            }),
        )],
    );
    world.daemon.on("worktree_discard", |r| {
        let confirmed = r["confirm"] == "tok-2";
        let mut result = serde_json::json!({"path": r["path"], "success": confirmed});
        if !confirmed {
            result["reason_kind"] = "needs_consent".into();
            result["error"] = "discarding it loses what only its save holds".into();
            result["loss"] = serde_json::json!({
                "token": "tok-2",
                "commits": [{"commit": "abcdef1234567890", "subject": "only in the save"}],
                "commits_omitted": 0,
                "files": [],
                "files_omitted": 0,
                "bytes": 0,
            });
        }
        serde_json::json!({
            "event": "worktree_discard_result",
            "request_id": r["request_id"],
            "worktree_discard_result": result,
        })
    });
    let gone = format!("saved:{GONE}");

    assert_eq!(name(&world, "ledger.inspector.action.1"), "Discard…");
    click(&mut world, "ledger.inspector.action.1");
    let cost = name(&world, "ledger.inspector.loss.cost");
    assert!(
        cost.contains("1 commit") && cost.contains("branch"),
        "{cost}"
    );
    assert!(text_in(&world, "ledger.inspector.loss").contains("only in the save"));
    assert_eq!(
        name(&world, &format!("ledger.row.{gone}.note")),
        "discarding it loses what only its save holds"
    );

    let reads = world.daemon.sent_of("worktree_list").len();
    assert_eq!(
        name(&world, "ledger.inspector.action.1"),
        "Discard for good"
    );
    click(&mut world, "ledger.inspector.action.1");
    assert_eq!(
        sent(&world, "worktree_discard"),
        [
            serde_json::json!({"path": GONE}),
            serde_json::json!({"path": GONE, "confirm": "tok-2"}),
        ]
    );
    assert_eq!(world.daemon.sent_of("worktree_list").len(), reads + 1);
}

#[test]
fn previews_a_cleanup_in_the_background_with_its_progress_and_marks_what_it_would_remove() {
    let mut world = start(vec![feat_one(), worktree(TWO, "feat/two")]);

    click(&mut world, "ledger.preview");
    assert_eq!(name(&world, "ledger.preview"), "previewing…");
    let asked = world.daemon.sent_of("worktree_removal_preview");
    let request_id = asked[0]["request_id"].as_str().unwrap().to_owned();
    world.daemon.emit(WorktreeRemovalPreviewProgressEvent {
        request_id: Some(request_id.clone()),
        progress: WorktreeRemovalPreviewProgress {
            done: 0,
            total: 2,
            path: PATH.into(),
        },
        ..WorktreeRemovalPreviewProgressEvent::new()
    });
    world.settle();
    assert_eq!(
        name(&world, "ledger.preview"),
        "previewing · reading 1 of 2 · attn--feat-one"
    );
    letter(&mut world, "[");
    assert!(rows(&world).is_empty());
    letter(&mut world, "]");
    assert_eq!(
        name(&world, "ledger.preview"),
        "previewing · reading 1 of 2 · attn--feat-one"
    );
    click(&mut world, "ledger.preview");
    assert_eq!(world.daemon.sent_of("worktree_removal_preview").len(), 1);

    world.daemon.emit(WorktreeRemovalPreviewResultEvent {
        request_id: Some(request_id),
        success: true,
        worktree_removal_preview: Some(WorktreeRemovalPreview {
            decisions: vec![
                WorktreeRemovalDecision {
                    path: PATH.into(),
                    main_repo: MAIN.into(),
                    action: "idle".into(),
                    reasons: vec!["idle 20 days".into()],
                    reclaimable_bytes: Some(2048),
                    ..WorktreeRemovalDecision::default()
                },
                WorktreeRemovalDecision {
                    path: TWO.into(),
                    main_repo: MAIN.into(),
                    action: "keep".into(),
                    reasons: vec!["a live session works in it".into()],
                    ..WorktreeRemovalDecision::default()
                },
            ],
            ..WorktreeRemovalPreview::default()
        }),
        ..WorktreeRemovalPreviewResultEvent::new()
    });
    world.settle();

    assert_eq!(
        name(&world, "ledger.preview"),
        "preview cleanup · 1 would go"
    );
    assert!(meta(&world, PATH).contains("cleanup removes it: idle, frees 2.0 kB"));
    assert!(meta(&world, TWO).contains("cleanup keeps it"));
    click(&mut world, &format!("ledger.row.{TWO}"));
    assert!(text_in(&world, "ledger.inspector.cleanup").contains("a live session works in it"));
}

#[test]
fn says_the_daemons_words_on_the_row_when_it_refuses_to_keep_a_worktree() {
    let mut world = start(vec![feat_one()]);
    answer(
        &world,
        "worktree_keep",
        "worktree_keep_result",
        serde_json::json!({"success": false, "error": "no worktree at that path"}),
    );

    click(&mut world, &format!("ledger.row.{PATH}.verb"));
    assert_eq!(
        name(&world, &format!("ledger.row.{PATH}.note")),
        "no worktree at that path"
    );
}

#[test]
fn reads_the_sweep_log_only_when_removed_is_opened_and_says_who_removed_each_worktree() {
    let mut world = start(vec![feat_one()]);
    serve_log(
        &world,
        vec![
            swept(
                "entry-gone",
                "/projects/attn--feat-gone",
                "removed",
                "merged (ancestor) and clean, idle 19 days",
                120,
            ),
            swept(
                "entry-hand",
                "/projects/attn--feat-byhand",
                "deleted",
                "at your request",
                60,
            ),
        ],
    );
    assert!(world.daemon.sent_of("worktree_sweep_log").is_empty());

    click(&mut world, "ledger.scope.removed");

    assert_eq!(
        sent(&world, "worktree_sweep_log"),
        [serde_json::json!({"limit": 100})]
    );
    assert_eq!(rows(&world), ["entry-hand", "entry-gone"]);
    assert!(meta(&world, "entry-gone").contains("merged (ancestor) and clean, idle 19 days"));
    assert!(meta(&world, "entry-hand").contains("deleted  ·  at your request"));
    assert!(status(&world).contains("2 removed"));
}

#[test]
fn shows_a_sessions_worktree_and_a_worktrees_sessions_across_the_two_lists() {
    let in_worktree = super::closed(
        attn_protocol::SessionLedgerEntry {
            directory: TWO.into(),
            is_worktree: Some(true),
            ..entry("wt", "run wt", 10)
        },
        "user",
    );
    let elsewhere = super::closed(entry("plain", "run plain", 20), "user");
    let mut world = World::start(ledger_daemon(
        state(vec![], vec![]),
        vec![in_worktree, elsewhere],
    ));
    serve(
        &world,
        vec![feat_one(), worktree(TWO, "feat/two")],
        integration(),
    );
    serve_log(&world, vec![]);
    open(&mut world);
    click(&mut world, "ledger.scope.closed");
    click(&mut world, "ledger.row.plain");
    letter(&mut world, ".");
    assert!(!text_in(&world, "ledger.row.plain-menu").contains("Show worktree"));
    plain(&mut world, Key::Escape);
    click(&mut world, "ledger.row.wt");
    letter(&mut world, ".");
    assert_eq!(name(&world, "ledger.row.wt.menu.1"), "Show worktree");
    letter(&mut world, "2");

    assert!(has(&world, "ledger.refresh"));
    assert_eq!(selected(&world).as_deref(), Some(TWO));
    assert_eq!(heard(&world).as_deref(), Some(TWO));
    assert_eq!(focused(&world).as_deref(), Some("ledger.list"));

    letter(&mut world, "2");

    assert!(!has(&world, "ledger.refresh"));
    assert_eq!(query_text(&world), format!("dir:{TWO}"));
    assert_eq!(rows(&world), ["wt"]);
}
