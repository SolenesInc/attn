use std::sync::Arc;
use std::time::{Duration, SystemTime};

use attn_garden::layouttree::TileWindow;
use attn_garden::profiles::{Desktop, Pane, Placement, Profile};
use attn_rt::docstore::{Change, Write};
use attn_store::{
    ArrangementCursor, DeleteProfileFacts, LaunchDesktopItem, LaunchDesktopSetting, LeafMove,
    LeafMoveRequest, ProfileSettingChange, ProfileStore, Result, SessionPlacementRequest, Store,
    StoreError, default_session_label, session_label_is_placeholder,
};
use parking_lot::Mutex;
use serde_json::{Value, json};

use super::{Given, binding, time, told};

/// What the calls of this group need besides the store.
#[derive(Default)]
pub struct Around {
    pub heard: Arc<Mutex<Vec<Value>>>,
    /// What `ProfileArrangementSeq` answered since the store opened.
    pub cursors: Vec<ArrangementCursor>,
    /// What `ForProfile` answered since then.
    pub stores: Vec<ProfileStore>,
}

impl Around {
    /// Whether changes were counted since the last cursor.
    pub(super) fn order(&mut self, cursor: ArrangementCursor) -> Value {
        let last = self.cursors.last().map_or(0, |last| last.seq);
        let later = cursor.seq > last;
        self.cursors.push(cursor);
        json!({"later": later})
    }
}

pub(super) fn profile(p: Profile) -> Value {
    json!({
        "id": p.id, "name": p.name, "current_desktop_id": p.current_desktop_id,
        "last_used_at": p.last_used_at, "revision": p.revision, "deleted_at": p.deleted_at,
        "chief_session_id": p.chief_session_id,
    })
}

fn pane(p: Pane) -> Value {
    json!({
        "pane_id": p.pane_id, "desktop_id": p.desktop_id, "kind": p.kind,
        "session_id": p.session_id, "runtime_id": p.runtime_id, "title": p.title,
        "status": p.status, "error": p.error,
    })
}

pub(super) fn desktop(d: Desktop) -> Value {
    json!({
        "id": d.id, "profile_id": d.profile_id, "name": d.name, "kind": d.kind,
        "shortcut_slot": d.shortcut_slot, "ephemeral": d.ephemeral, "order_key": d.order_key,
        "tree": d.tree, "narrowest_cols": d.narrowest_cols, "active_pane_id": d.active_pane_id,
        "focus_history": d.focus_history, "revision": d.revision,
        "panes": d.panes.into_iter().map(pane).collect::<Value>(),
    })
}

pub(super) fn desktops(all: Vec<Desktop>) -> Value {
    all.into_iter().map(desktop).collect()
}

pub(super) fn leaf_move(m: LeafMove) -> Value {
    json!({
        "source": desktop(m.source), "target": desktop(m.target),
        "final_leaf_id": m.final_leaf_id, "moved": m.moved,
    })
}

pub(super) fn placement(p: Option<Placement>) -> Value {
    let found = p.is_some();
    let p = p.unwrap_or_default();
    json!([{"profile_id": p.profile_id, "desktop_id": p.desktop_id, "pane_id": p.pane_id}, found])
}

pub(super) fn item(i: LaunchDesktopItem) -> Value {
    json!({
        "kind": i.kind, "id": i.id, "name": i.name, "profile_id": i.profile_id,
        "profile_name": i.profile_name, "desktop_id": i.desktop_id, "label": i.label,
        "confirmed": i.confirmed,
    })
}

/// The fields of a struct that a call is given.
pub(super) struct Fields(pub(super) Value);

impl Fields {
    pub(super) fn text(&self, name: &str) -> String {
        self.0[name].as_str().unwrap_or_default().into()
    }

    pub(super) fn flag(&self, name: &str) -> bool {
        self.0[name].as_bool().unwrap_or_default()
    }

    pub(super) fn number(&self, name: &str) -> i64 {
        self.0[name].as_i64().unwrap_or_default()
    }

    pub(super) fn float(&self, name: &str) -> f64 {
        self.0[name].as_f64().unwrap_or_default()
    }
}

pub(super) fn given_desktop(of: Fields) -> Desktop {
    let panes = of.0["panes"].as_array().cloned().unwrap_or_default();
    let pane = |of: Fields| Pane {
        pane_id: of.text("pane_id"),
        kind: of.text("kind"),
        session_id: attn_protocol::SessionID::new(of.text("session_id")),
        runtime_id: of.text("runtime_id"),
        title: of.text("title"),
        ..Pane::default()
    };
    Desktop {
        name: of.text("name"),
        tree: serde_json::from_value(of.0["tree"].clone()).unwrap_or_default(),
        active_pane_id: of.text("active_pane_id"),
        panes: panes.into_iter().map(Fields).map(pane).collect(),
        ..Desktop::default()
    }
}

pub(super) fn move_request(given: &mut Given<'_>) -> LeafMoveRequest {
    let of = Fields(given.take());
    LeafMoveRequest {
        source_desktop_id: of.text("source_desktop_id"),
        target_desktop_id: of.text("target_desktop_id"),
        target_shortcut_slot: of.number("target_shortcut_slot"),
        use_active_anchor: of.flag("use_active_anchor"),
        leaf_id: of.text("leaf_id"),
        anchor_id: of.text("anchor_id"),
        direction: of.text("direction"),
        before: of.flag("before"),
        leaf_share: of.float("leaf_share"),
        activate: of.flag("activate"),
        whole_column: of.flag("whole_column"),
    }
}

fn placement_request(given: &mut Given<'_>) -> SessionPlacementRequest {
    let of = Fields(given.take());
    SessionPlacementRequest {
        desktop_id: of.text("desktop_id"),
        session_id: of.text("session_id"),
        kind: of.text("kind"),
        runtime_id: of.text("runtime_id"),
        anchor_pane_id: of.text("anchor_pane_id"),
        direction: of.text("direction"),
        new_pane_share: of.float("new_pane_share"),
        title: of.text("title"),
        status: of.text("status"),
        focus: of.flag("focus"),
        adds_terminal: of.flag("adds_terminal"),
    }
}

pub(super) fn launch_setting(given: &mut Given<'_>) -> LaunchDesktopSetting {
    let of = Fields(given.take());
    LaunchDesktopSetting {
        desktop_id: of.text("desktop_id"),
        desktop_name: of.text("desktop_name"),
        own: of.flag("own"),
    }
}

fn document_write(given: &mut Given<'_>) -> Write {
    let of = Fields(given.take());
    Write {
        namespace: of.0["schema"]["namespace"].as_str().unwrap().into(),
        collection: of.0["schema"]["collection"].as_str().unwrap().into(),
        id: of.text("id"),
        change: Change::Put(of.text("body")),
        expected: of.0["expected"].as_i64(),
    }
}

pub(super) fn frame(given: &mut Given<'_>) -> TileWindow {
    let of = Fields(given.take());
    TileWindow {
        x: of.float("x"),
        y: of.float("y"),
        width: of.float("width"),
        height: of.float("height"),
    }
}

pub(super) fn setting_changes(given: &mut Given<'_>) -> Vec<ProfileSettingChange> {
    let changes: Vec<Value> = given.take();
    let change = |of: Fields| ProfileSettingChange {
        key: of.text("key"),
        value: of.text("value"),
    };
    changes.into_iter().map(Fields).map(change).collect()
}

fn deleted_facts(given: &mut Given<'_>) -> DeleteProfileFacts {
    let Some(of) = given.0.next().cloned().map(Fields) else {
        return DeleteProfileFacts::default();
    };
    DeleteProfileFacts {
        ask_closed: of.text("ask_closed"),
        phones_changed: of.text("phones_changed"),
        profile_deleted: of.text("profile_deleted"),
    }
}

pub async fn answer(
    store: &Store,
    op: &str,
    given: &mut Given<'_>,
    around: &mut Around,
) -> Option<Result<Value>> {
    if let Some(answer) = of_profiles(store, op, given, around).await {
        return Some(answer);
    }
    if let Some(answer) = of_desktops(store, op, given).await {
        return Some(answer);
    }
    if let Some(answer) = of_tiles(store, op, given).await {
        return Some(answer);
    }
    of_launches(store, op, given, around).await
}

fn cursor(around: &Around, back: usize) -> Result<&ArrangementCursor> {
    let newest_first = &mut around.cursors.iter().rev();
    newest_first
        .nth(back)
        .ok_or_else(|| StoreError::new("no such ArrangementCursor was answered"))
}

fn moves_since(given: &mut Given<'_>, around: &Around) -> Result<Value> {
    let (now, previous) = (given.take(), given.take());
    told(cursor(around, now)?.moves_since(cursor(around, previous)?))
}

async fn of_profiles(
    store: &Store,
    op: &str,
    given: &mut Given<'_>,
    around: &mut Around,
) -> Option<Result<Value>> {
    let answer = async {
        Ok(Some(match op {
            "CreateProfile" => {
                let name = given.text();
                let fact = given.0.next().and_then(Value::as_str).unwrap_or_default();
                let (made, on) = store.create_profile(&name, fact).await?;
                json!([profile(made), desktop(on)])
            }
            "LiveProfile" => profile(store.live_profile(&given.text()).await?),
            "GetProfile" => profile(store.get_profile(&given.text()).await?),
            "ListProfiles" => {
                let listed = store.list_profiles(given.take()).await?;
                listed.into_iter().map(profile).collect()
            }
            "MostRecentlyUsedProfile" => profile(store.most_recently_used_profile().await?),
            "RenameProfile" => {
                let (id, name, revision) = (given.text(), given.text(), given.take());
                let renamed = store.rename_profile(&id, &name, revision, given.facts());
                profile(renamed.await?)
            }
            "SelectProfile" => profile(store.select_profile(&given.text()).await?),
            "ProfileArrangement" => {
                let (of, on) = store
                    .across_profiles("play")
                    .profile_arrangement(&given.text())
                    .await?;
                json!([profile(of), desktops(on)])
            }
            "ProfileArrangementSeq" => {
                let (of, on, cursor) = store
                    .across_profiles("play")
                    .profile_arrangement_seq(&given.text())
                    .await?;
                json!([profile(of), desktops(on), around.order(cursor)])
            }
            "ArrangementCursor.MovesSince" => moves_since(given, around)?,
            "ProfileSessionIDs" => told(store.profile_session_ids(&given.text()).await?)?,
            "DeleteProfile" => {
                let (id, revision, members) = (given.text(), given.take(), given.take());
                let deleted = store.delete_profile(&id, revision, members, deleted_facts(given));
                let (deleted, asks) = deleted.await?;
                json!([profile(deleted), asks])
            }
            "ProfileChiefs" => told(store.profile_chiefs().await?)?,
            "ProfileSetting" => told(
                store
                    .across_profiles("play")
                    .profile_setting(&given.text(), &given.text())
                    .await,
            )?,
            "SetProfileSetting" => {
                let (id, key, value) = (given.text(), given.text(), given.text());
                let set = store.across_profiles("play").set_profile_setting(
                    &id,
                    &key,
                    &value,
                    given.facts(),
                );
                told(set.await?)?
            }
            "SetProfileSettings" => {
                let (id, changes) = (given.text(), setting_changes(given));
                let set =
                    store
                        .across_profiles("play")
                        .set_profile_settings(&id, changes, given.facts());
                told(set.await?)?
            }
            "FinishPendingProfileMigration" => {
                told(store.finish_pending_profile_migration().await?)?
            }
            "GardenSessionProfileIDs" => {
                told(store.garden_session_profile_ids(given.take()).await?)?
            }
            _ => return Ok(None),
        }))
    };
    answer.await.transpose()
}

async fn of_desktops(store: &Store, op: &str, given: &mut Given<'_>) -> Option<Result<Value>> {
    let answer = async {
        Ok(Some(match op {
            "CreateDesktop" => {
                let (id, name) = (given.text(), given.text());
                let made = store.across_profiles("play").create_desktop(
                    &id,
                    &name,
                    given.take(),
                    given.take(),
                );
                let (of, made) = made.await?;
                json!([profile(of), desktop(made)])
            }
            "GetDesktop" => desktop(
                store
                    .across_profiles("play")
                    .get_desktop(&given.text())
                    .await?,
            ),
            "RenameDesktop" => desktop(
                store
                    .across_profiles("play")
                    .rename_desktop(&given.text(), &given.text())
                    .await?,
            ),
            "ReorderDesktop" => {
                let (id, previous, next) = (given.text(), given.text(), given.text());
                desktop(
                    store
                        .across_profiles("play")
                        .reorder_desktop(&id, &previous, &next)
                        .await?,
                )
            }
            "SetDesktopOrder" => desktops(
                store
                    .across_profiles("play")
                    .set_desktop_order(&given.text(), given.take())
                    .await?,
            ),
            "CloseDesktop" => profile(
                store
                    .across_profiles("play")
                    .close_desktop(&given.text(), given.take())
                    .await?,
            ),
            "SetCurrentDesktop" => {
                let (id, on) = (given.text(), given.text());
                profile(
                    store
                        .across_profiles("play")
                        .set_current_desktop(&id, &on)
                        .await?,
                )
            }
            "SetActivePane" => {
                let (of, on) = store
                    .across_profiles("play")
                    .set_active_pane(&given.text(), &given.text())
                    .await?;
                json!([profile(of), desktop(on)])
            }
            "ShowLeaf" => {
                let (of, on, leaf) = store
                    .across_profiles("play")
                    .show_leaf(&given.text(), &given.text())
                    .await?;
                json!([profile(of), desktop(on), leaf])
            }
            "ShowSession" => {
                let (of, on, leaf) = store
                    .across_profiles("play")
                    .show_session(&given.text(), None)
                    .await?;
                json!([profile(of), desktop(on), leaf])
            }
            "SetDesktopNarrowestCols" => {
                let (id, cols) = (given.text(), given.take());
                desktop(
                    store
                        .across_profiles("play")
                        .set_desktop_narrowest_cols(&id, cols)
                        .await?,
                )
            }
            "ListHomeDesktop" => told(store.list_home_desktop(given.take()))?,
            "HomeDesktop" => desktop(
                store
                    .across_profiles("play")
                    .home_desktop(&given.text())
                    .await?,
            ),
            "ResetHomeDesktop" => desktops(
                store
                    .across_profiles("play")
                    .reset_home_desktop(&given.text())
                    .await?,
            ),
            "EditDesktopArrangement" => {
                let id = given.text();
                let edited = given_desktop(Fields(given.take()));
                let edit = move |_: Desktop| Ok::<_, StoreError>(edited);
                desktop(
                    store
                        .across_profiles("play")
                        .edit_desktop_arrangement(&id, edit)
                        .await?,
                )
            }
            _ => return Ok(None),
        }))
    };
    answer.await.transpose()
}

async fn of_tiles(store: &Store, op: &str, given: &mut Given<'_>) -> Option<Result<Value>> {
    let answer = async {
        Ok(Some(match op {
            "RemoveLeaf" => desktop(
                store
                    .across_profiles("play")
                    .remove_leaf(&given.text(), &given.text())
                    .await?,
            ),
            "SetDesktopWantedWidth" => {
                let (id, leaf) = (given.text(), given.text());
                let set = store.across_profiles("play").set_desktop_wanted_width(
                    &id,
                    &leaf,
                    given.take(),
                    given.take(),
                );
                desktop(set.await?)
            }
            "SetDesktopAccordion" => {
                let (id, leaf) = (given.text(), given.text());
                desktop(
                    store
                        .across_profiles("play")
                        .set_desktop_accordion(&id, &leaf, given.take())
                        .await?,
                )
            }
            "PopOutLeaf" => {
                let (id, leaf) = (given.text(), given.text());
                desktop(
                    store
                        .across_profiles("play")
                        .pop_out_leaf(&id, &leaf, frame(given))
                        .await?,
                )
            }
            "BringBackLeaf" => desktop(
                store
                    .across_profiles("play")
                    .bring_back_leaf(&given.text(), &given.text())
                    .await?,
            ),
            "SetDesktopSplitRatio" => {
                let (id, split) = (given.text(), given.text());
                let set = store.across_profiles("play").set_desktop_split_ratio(
                    &id,
                    &split,
                    given.take(),
                );
                desktop(set.await?)
            }
            "MoveLeafInStack" => {
                let (id, leaf) = (given.text(), given.text());
                desktop(
                    store
                        .across_profiles("play")
                        .move_leaf_in_stack(&id, &leaf, given.take())
                        .await?,
                )
            }
            "MoveLeaf" => leaf_move(
                store
                    .across_profiles("play")
                    .move_leaf(move_request(given))
                    .await?,
            ),
            "MoveLeafGroup" => {
                let request = move_request(given);
                leaf_move(
                    store
                        .across_profiles("play")
                        .move_leaf_group(request, given.take())
                        .await?,
                )
            }
            "MoveTerminalToDesktop" => {
                let (terminal, session) = (given.text(), given.text());
                let (target, title) = (given.text(), given.text());
                let done = store
                    .move_terminal_to_desktop(&terminal, &session, &target, &title)
                    .await?;
                json!({
                    "move": leaf_move(done.leaf_move), "placed": done.placed,
                    "created": done.created,
                })
            }
            "LaunchDesktop" => desktop(store.launch_desktop(&given.text(), &given.text()).await?),
            "PlaceLaunchedSession" => {
                let placed = store.place_launched_session(placement_request(given));
                let (on, pane) = placed.await?;
                json!([desktop(on), pane])
            }
            "TileProfileID" => told(store.tile_profile_id(&given.text()).await?)?,
            "SessionProfileID" => told(store.session_profile_id(&given.text()).await?)?,
            "SessionPlacement" => placement(
                store
                    .across_profiles("play")
                    .session_placement(&given.text())
                    .await?,
            ),
            "RemoveTerminalTile" => {
                let left = store.remove_terminal_tile(&given.text(), "").await?;
                let removed = left.is_some();
                json!([desktop(left.unwrap_or_default()), removed])
            }
            _ => return Ok(None),
        }))
    };
    answer.await.transpose()
}

async fn of_launches(
    store: &Store,
    op: &str,
    given: &mut Given<'_>,
    around: &Around,
) -> Option<Result<Value>> {
    let answer = async {
        Ok(Some(match op {
            "LaunchDesktopLabel" => told(store.launch_desktop_label(&given.text()).await?)?,
            "LaunchDesktopItem" => item(
                store
                    .across_profiles("play")
                    .launch_desktop_item(&given.text(), &given.text())
                    .await?,
            ),
            "LaunchDesktopItems" => {
                let items = store
                    .across_profiles("play")
                    .launch_desktop_items(&given.text())
                    .await?;
                items.into_iter().map(item).collect()
            }
            "LaunchDesktopChoices" => {
                let (kind, id) = (given.text(), given.text());
                let (of, on) = store
                    .across_profiles("play")
                    .launch_desktop_choices(&kind, &id)
                    .await?;
                json!([item(of), desktops(on)])
            }
            "SetLaunchDesktop" => {
                let (kind, id, setting) = (given.text(), given.text(), launch_setting(given));
                let set = store.across_profiles("play").set_launch_desktop(
                    &kind,
                    &id,
                    setting,
                    given.facts(),
                );
                told(set.await?)?
            }
            "PlaceBackgroundSession" => {
                let [session, pane, runtime, kind, id] = [(); 5].map(|()| given.text());
                let placed = store
                    .place_background_session(&session, &pane, &runtime, &kind, &id, given.take())
                    .await?;
                json!([desktop(placed.0), placed.1])
            }
            "CommitCrewSettings" => {
                let write = document_write(given);
                given.event();
                let (now, setting) = (given.time().expect("a time"), launch_setting(given));
                let written = store
                    .commit_crew_settings(write, now, setting, given.facts())
                    .await?;
                json!({"rev": written.rev, "seq": written.seq, "changed": written.changed})
            }
            "OnEmptyDesktop" => {
                given.hook();
                let heard = around.heard.clone();
                let hear = move |at: SystemTime| heard.lock().push(time(Some(at)));
                told(store.on_empty_desktop(hear))?
            }
            "RemoveEmptyDesktops" => {
                let grace = Duration::from_nanos(given.take());
                let (of, next) = store.remove_empty_desktops(grace).await?;
                json!([of, time(next)])
            }
            "PlaceInAsk" => {
                let (session, terminal, ask) = (given.text(), given.text(), given.text());
                told(store.place_in_ask(&session, &terminal, &ask).await?)?
            }
            "PlaceInMoveCheck" => {
                let (session, terminal, check) = (given.text(), given.text(), given.text());
                told(
                    store
                        .place_in_move_check(&session, &terminal, &check)
                        .await?,
                )?
            }
            "PlaceInChatSignIn" => {
                let (session, terminal) = (given.text(), given.text());
                let placed = store.place_in_chat_sign_in(&session, &terminal, given.take());
                told(placed.await?)?
            }
            "TerminalsOfMoveChecks" => {
                let held = store.terminals_of_move_checks(&given.text()).await?;
                held.into_iter().map(binding).collect()
            }
            "TerminalsOfAllMoveChecks" => {
                let held = store.terminals_of_all_move_checks().await?;
                held.into_iter().map(binding).collect()
            }
            "TerminalsOfClosedAsks" => {
                let held = store.terminals_of_closed_asks().await?;
                held.into_iter().map(binding).collect()
            }
            "DefaultSessionLabel" => told(default_session_label(&given.text(), &given.text()))?,
            "SessionLabelIsPlaceholder" => {
                let (label, directory, id) = (given.text(), given.text(), given.text());
                told(session_label_is_placeholder(&label, &directory, &id))?
            }
            "SessionLabels" => {
                let labels = store.session_labels(&given.text()).await;
                json!({"user_label": labels.user_label, "harness_title": labels.harness_title})
            }
            _ => return Ok(None),
        }))
    };
    answer.await.transpose()
}
