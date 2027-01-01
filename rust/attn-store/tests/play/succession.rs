use std::path::PathBuf;

use attn_foundation::who::{Actor, Address};
use attn_garden::inbox::Item;
use attn_harness::Named;
use attn_harness::harness::Lifetime;
use attn_store::{
    ProfileStore, Result, SessionClose, SessionConversation, Store, StoreError, Succession,
    SuccessionFacts, SuccessionOutcome, TerminalOpenCommand, TerminalView,
};
use serde_json::{Value, json};

use super::files::{given_activity, saved_checkout};
use super::ledger::{given_query, page};
use super::live_docs::{given_sidecar_op, raw, sidecar, sidecar_op};
use super::profiles::{
    Around, Fields, desktop, desktops, frame, given_desktop, item, launch_setting, leaf_move,
    move_request, placement, profile, setting_changes,
};
use super::sessions::{activity, conversation, exit_screen};
use super::{Given, told};

fn given_succession(of: Fields) -> Succession {
    let (native, close) = (&of.0["conversation"], Fields(of.0["close"].clone()));
    let native = Fields(native.clone());
    let live = of.0["live"].as_object().cloned().unwrap_or_default();
    let live = live.into_iter().filter(|(_, lives)| *lives == true);
    Succession {
        from: attn_protocol::SessionID::new(of.text("from")),
        to: attn_protocol::SessionID::new(of.text("to")),
        label: of.text("label"),
        conversation: SessionConversation {
            native_id: native.text("native_id"),
            transcript_path: native.text("transcript_path").into(),
        },
        close: SessionClose {
            by: close.0["by"].as_str().map(|by| Actor::parse(by).unwrap()),
            reason: close.text("reason"),
            fallback_label: close.text("fallback_label"),
            bot_removed: close.text("bot_removed"),
            ..SessionClose::default()
        },
        keep_from: of.flag("keep_from"),
        keep_to: of.flag("keep_to"),
        live: live
            .map(|(terminal, _)| attn_protocol::TerminalID::new(terminal))
            .collect(),
        member: of.text("member"),
        agent_tools: of.0["agent_tools"].as_bool(),
    }
}

fn given_facts(given: &mut Given<'_>) -> SuccessionFacts {
    let of = Fields(given.0.next().cloned().unwrap_or_default());
    SuccessionFacts {
        member_updated: of.text("member_updated"),
        member_bound: of.text("member_bound"),
        registered: of.text("registered"),
        ask_closed: of.text("ask_closed"),
        arranged: None,
    }
}

fn outcome(of: SuccessionOutcome) -> Value {
    let day = of.member_day;
    json!({
        "closed_asks": of.closed_asks,
        "member_day": {"rev": day.rev, "seq": day.seq, "changed": day.changed},
    })
}

fn given_view(of: Fields) -> TerminalView {
    TerminalView {
        terminal_id: attn_protocol::TerminalID::new(of.text("terminal_id")),
        link: of.text("link"),
        profile_id: of.text("profile_id"),
    }
}

fn view(of: TerminalView) -> Value {
    json!({"terminal_id": of.terminal_id, "link": of.link, "profile_id": of.profile_id})
}

fn given_command(of: Fields) -> TerminalOpenCommand {
    TerminalOpenCommand {
        terminal: attn_protocol::TerminalID::new(of.text("terminal")),
        opener: attn_protocol::SessionID::new(of.text("opener")),
        command: of.text("command"),
        submitting: false,
    }
}

fn command(of: TerminalOpenCommand) -> Value {
    json!({
        "terminal": of.terminal, "opener": of.opener, "command": of.command,
        "submitting": of.submitting,
    })
}

fn given_item(of: Fields) -> Item {
    Item {
        id: of.text("id"),
        to: Address::parse(&of.text("to")).unwrap(),
        kind: of.text("kind"),
        text: of.text("text"),
        hint: of.text("hint"),
        source: of.text("source"),
        key: of.text("key"),
        notice: serde_json::from_value(of.0["notice"].clone()).unwrap(),
    }
}

pub async fn answer(
    store: &Store,
    op: &str,
    given: &mut Given<'_>,
    around: &mut Around,
) -> Option<Result<Value>> {
    if op == "ForProfile" {
        around.stores.push(store.for_profile(&given.text()));
        return Some(Ok(json!({})));
    }
    if let Some(op) = op.strip_prefix("ProfileStore.") {
        let mut newest_first = around.stores.iter().rev();
        let Some(asked) = newest_first.nth(given.take()).cloned() else {
            given.0.by_ref().for_each(drop);
            let missing = "no such ProfileStore was answered";
            return Some(Err(StoreError::new(missing)));
        };
        return Some(of_profile(&asked, op, given, around).await);
    }
    of_terminals(store, op, given).await.transpose()
}

async fn of_terminals(store: &Store, op: &str, given: &mut Given<'_>) -> Result<Option<Value>> {
    Ok(Some(match op {
        "CommitSuccession" => {
            let (of, terminal) = (given_succession(Fields(given.take())), given.text());
            let done = store.commit_succession(of, &terminal, given_facts(given));
            outcome(done.await?)
        }
        "Home.BackupNow" => {
            let dir = PathBuf::from(given.text());
            told(store.home().backup_now(&dir).await?)?
        }
        "SaveTerminalView" => {
            let saved = store.save_terminal_view(given_view(Fields(given.take())));
            told(saved.await?)?
        }
        "DeleteTerminalView" => told(store.delete_terminal_view(&given.text()).await?)?,
        "TerminalViews" => {
            let views = store.terminal_views(&given.text()).await?;
            views.into_iter().map(view).collect()
        }
        "SessionLifetime" => told(store.session_lifetime(&given.text()).await)?,
        "SetSessionLifetime" => {
            let (id, lifetime) = (given.text(), given.text());
            let lifetime = Lifetime::read(&lifetime).expect("a lifetime");
            told(store.set_session_lifetime(&id, lifetime).await?)?
        }
        "OpenSessionHoldingOutside" => {
            let (id, native) = (given.text(), given.text());
            told(
                store
                    .across_profiles("play")
                    .open_session_holding_outside(&id, &native)
                    .await,
            )?
        }
        "OpenSessionHoldingOnHost" => {
            let [id, host, native] = [given.text(), given.text(), given.text()];
            let holding = store
                .across_profiles("play")
                .open_session_holding_on_host(&id, &host, &native);
            told(holding.await)?
        }
        "OpenSessionHolding" => {
            let (id, native) = (given.text(), given.text());
            told(
                store
                    .across_profiles("play")
                    .open_session_holding(&id, &native)
                    .await,
            )?
        }
        "OpenSessionsHoldingOnHost" => {
            let (host, native) = (given.text(), given.text());
            told(store.open_sessions_holding_on_host(&host, &native).await)?
        }
        "OpenSessionsHolding" => told(store.open_sessions_holding(&given.text()).await)?,
        "RecordTerminalOpenCommand" => {
            let (of, at) = (given_command(Fields(given.take())), given.time().unwrap());
            told(store.record_terminal_open_command(of, at).await?)?
        }
        "TerminalOpenCommands" => {
            let commands = store.terminal_open_commands().await?;
            commands.into_iter().map(command).collect()
        }
        "MarkTerminalOpenCommandSubmitting" => {
            let (terminal, session) = (given.text(), given.text());
            let at = given.time().unwrap();
            let marked = store.mark_terminal_open_command_submitting(&terminal, &session, at);
            told(marked.await?)?
        }
        "ForgetTerminalOpenCommand" => {
            told(store.forget_terminal_open_command(&given.text()).await?)?
        }
        "NoticeTerminalOpenCommandNotTyped" => {
            let (terminal, notice) = (given.text(), given_item(Fields(given.take())));
            let at = given.time().unwrap();
            let told_of = store.notice_terminal_open_command_not_typed(&terminal, notice, at);
            told(told_of.await?)?
        }
        _ => return Ok(None),
    }))
}

async fn of_profile(
    of: &ProfileStore,
    op: &str,
    given: &mut Given<'_>,
    around: &mut Around,
) -> Result<Value> {
    if let Some(answer) = of_sessions(of, op, given).await? {
        return Ok(answer);
    }
    if let Some(answer) = of_desktops(of, op, given, around).await? {
        return Ok(answer);
    }
    if let Some(answer) = of_tiles(of, op, given).await? {
        return Ok(answer);
    }
    let answer = of_records(of, op, given).await?;
    Ok(answer.unwrap_or_else(|| panic!("the crate's player has no call ProfileStore.{op}")))
}

async fn of_sessions(of: &ProfileStore, op: &str, given: &mut Given<'_>) -> Result<Option<Value>> {
    Ok(Some(match op {
        "ProfileID" => told(of.profile_id())?,
        "OwnsSession" => told(of.owns_session(&given.text()).await)?,
        "ListSessions" => told(of.sessions(&given.text()).await)?,
        "GetSession" => told(of.session(&given.text()).await)?,
        "SessionLedger" => page(of.session_ledger(given_query(&given.take())).await?),
        "SessionLedgerEntry" => told(of.session_ledger_entry(&given.text()).await)?,
        "ClosedSessionsNamed" => {
            let reference = given.text();
            told(of.closed_sessions_named(&reference, given.take()).await?)?
        }
        "UpdateSessionLabel" => {
            let (id, label) = (given.text(), given.text());
            told(of.update_session_label(&id, &label, given.facts()).await?)?
        }
        "SetSessionPriority" => {
            let id = given.text();
            told(of.set_session_priority(&id, given.take()).await)?
        }
        "SetSessionContextWindowCap" => {
            let id = given.text();
            told(
                of.set_session_context_window_cap(&id, given.take(), Vec::new())
                    .await,
            )?
        }
        "SetSessionRouting" => {
            let (id, routing) = (given.text(), given.text());
            told(of.set_session_routing(&id, &routing, Vec::new()).await?)?
        }
        "SessionFocusTimes" => told(of.session_focus_times().await?)?,
        "RecordSessionFocus" => {
            let (id, at) = (given.text(), given.time().unwrap());
            told(of.record_session_focus(&id, at).await?)?
        }
        "SessionPlacement" => placement(of.session_placement(&given.text()).await?),
        "GetSessionExitScreen" => {
            let screen = of.session_exit_screen(&given.text()).await;
            told(screen.map(exit_screen))?
        }
        "GetSessionExit" => told(of.session_exit(&given.text()).await)?,
        "GetSessionActivity" => activity(of.session_activity(&given.text()).await),
        "GetSessionConversation" => conversation(of.session_conversation(&given.text()).await),
        "StartedConversationDirectories" => told(of.started_conversation_directories().await)?,
        "StartedRepositoryOrigins" => told(of.started_repository_origins().await)?,
        "OpenSessionHolding" => told(of.open_session_holding(&given.text()).await)?,
        "OpenSessionHoldingOnHost" => {
            let (host, native) = (given.text(), given.text());
            told(of.open_session_holding_on_host(&host, &native).await)?
        }
        "OpenSessionHoldingOutside" => told(of.open_session_holding_outside(&given.text()).await)?,
        "ShowSession" => {
            let (on, shown, tile) = of.show_session(&given.text(), None).await?;
            json!([profile(on), desktop(shown), tile])
        }
        _ => return Ok(None),
    }))
}

async fn of_desktops(
    of: &ProfileStore,
    op: &str,
    given: &mut Given<'_>,
    around: &mut Around,
) -> Result<Option<Value>> {
    Ok(Some(match op {
        "Arrangement" => {
            let (on, all) = of.arrangement().await?;
            json!([profile(on), desktops(all)])
        }
        "ArrangementSeq" => {
            let (on, all, cursor) = of.arrangement_seq().await?;
            json!([profile(on), desktops(all), around.order(cursor)])
        }
        "HomeDesktop" => desktop(of.home_desktop().await?),
        "ResetHomeDesktop" => desktops(of.reset_home_desktop().await?),
        "CreateDesktop" => {
            let name = given.text();
            let made = of.create_desktop(&name, given.take(), given.take());
            let (on, made) = made.await?;
            json!([profile(on), desktop(made)])
        }
        "GetDesktop" => desktop(of.get_desktop(&given.text()).await?),
        "RenameDesktop" => desktop(of.rename_desktop(&given.text(), &given.text()).await?),
        "ReorderDesktop" => {
            let [id, previous, next] = [given.text(), given.text(), given.text()];
            desktop(of.reorder_desktop(&id, &previous, &next).await?)
        }
        "SetDesktopOrder" => desktops(of.set_desktop_order(given.take()).await?),
        "CloseDesktop" => profile(of.close_desktop(&given.text(), given.take()).await?),
        "SetCurrentDesktop" => profile(of.set_current_desktop(&given.text()).await?),
        "EditDesktopArrangement" => {
            let (id, edited) = (given.text(), given_desktop(Fields(given.take())));
            let edit = move |_| Ok::<_, StoreError>(edited);
            desktop(of.edit_desktop_arrangement(&id, edit).await?)
        }
        "SetDesktopNarrowestCols" => {
            let id = given.text();
            desktop(of.set_desktop_narrowest_cols(&id, given.take()).await?)
        }
        "LaunchDesktopItems" => {
            let items = of.launch_desktop_items().await?;
            items.into_iter().map(item).collect()
        }
        "LaunchDesktopItem" => {
            let (kind, id) = (given.text(), given.text());
            item(of.launch_desktop_item(&kind, &id).await?)
        }
        "LaunchDesktopChoices" => {
            let (kind, id) = (given.text(), given.text());
            let (one, all) = of.launch_desktop_choices(&kind, &id).await?;
            json!([item(one), desktops(all)])
        }
        "SetLaunchDesktop" => {
            let (kind, id, setting) = (given.text(), given.text(), launch_setting(given));
            let set = of.set_launch_desktop(&kind, &id, setting, given.facts());
            told(set.await?)?
        }
        _ => return Ok(None),
    }))
}

async fn of_tiles(of: &ProfileStore, op: &str, given: &mut Given<'_>) -> Result<Option<Value>> {
    if op == "MoveTile" {
        let moved = of
            .move_tile_group(move_request(given), Default::default())
            .await?;
        return Ok(Some(leaf_move(moved)));
    }
    if op == "MoveTileGroup" {
        let request = move_request(given);
        let moved = of.move_tile_group(request, given.take()).await?;
        return Ok(Some(leaf_move(moved)));
    }
    let named = matches!(
        op,
        "SetActiveTile"
            | "ShowTile"
            | "RemoveTile"
            | "SetDesktopWantedWidth"
            | "SetDesktopAccordion"
            | "PopOutTile"
            | "BringBackTile"
            | "SetDesktopSplitRatio"
            | "MoveTileInStack"
    );
    if !named {
        return Ok(None);
    }
    let (id, tile) = (given.text(), given.text());
    Ok(Some(match op {
        "SetActiveTile" => {
            let (on, shown) = of.set_active_tile(&id, &tile).await?;
            json!([profile(on), desktop(shown)])
        }
        "ShowTile" => {
            let (on, shown, tile) = of.show_tile(&id, &tile).await?;
            json!([profile(on), desktop(shown), tile])
        }
        "RemoveTile" => desktop(of.remove_tile(&id, &tile).await?),
        "SetDesktopWantedWidth" => {
            let set = of.set_desktop_wanted_width(&id, &tile, given.take(), given.take());
            desktop(set.await?)
        }
        "SetDesktopAccordion" => {
            let set = of.set_desktop_accordion(&id, &tile, given.take());
            desktop(set.await?)
        }
        "PopOutTile" => desktop(of.pop_out_tile(&id, &tile, frame(given)).await?),
        "BringBackTile" => desktop(of.bring_back_tile(&id, &tile).await?),
        "SetDesktopSplitRatio" => {
            let set = of.set_desktop_split_ratio(&id, &tile, given.take());
            desktop(set.await?)
        }
        _ => desktop(of.move_tile_in_stack(&id, &tile, given.take()).await?),
    }))
}

async fn of_records(of: &ProfileStore, op: &str, given: &mut Given<'_>) -> Result<Option<Value>> {
    Ok(Some(match op {
        "RecordFileActivity" => told(of.record_file_activity(given_activity(given)).await)?,
        "CatchUpFileActivity" => told(of.catch_up_file_activity(given_activity(given)).await)?,
        "GetRecentFiles" => told(of.recent_files().await)?,
        "DeleteFileActivity" => {
            let host = given.text();
            let paths = given.0.by_ref().map(|path| path.as_str().unwrap().into());
            let paths = paths.collect();
            told(of.delete_file_activity(&host, paths).await)?
        }
        "UpsertRecentLocation" => {
            let [host, path, root] = [given.text(), given.text(), given.text()];
            told(of.upsert_recent_location(&host, &path, &root).await)?
        }
        "GetRecentLocations" => {
            let limit = given.take::<i64>().max(0) as usize;
            told(of.recent_locations(limit, given.take()).await)?
        }
        "Setting" => told(of.setting(&given.text()).await)?,
        "SetSetting" => {
            let (key, value) = (given.text(), given.text());
            told(of.set_setting(&key, &value, given.facts()).await?)?
        }
        "SetSettings" => {
            let changes = setting_changes(given);
            told(of.set_settings(changes, given.facts()).await?)?
        }
        "AttnDocSidecar" => {
            let found = of.attndoc_sidecar(&given.text()).await?;
            let is_there = found.is_some();
            json!([sidecar(found), is_there])
        }
        "SaveAttnDocSidecar" => {
            let (doc, rev, state) = (given.text(), given.take(), raw(&given.take()));
            told(of.save_attndoc_sidecar(&doc, rev, &state).await?)?
        }
        "AppendAttnDocSidecarOp" => {
            let (doc, op) = (given.text(), given_sidecar_op(&given.take()));
            let state = raw(&given.take());
            told(of.append_attndoc_sidecar_op(&doc, op, &state).await?)?
        }
        "AttnDocSidecarOpsSince" => {
            let doc = given.text();
            let ops = of.attndoc_sidecar_ops_since(&doc, given.take()).await?;
            ops.into_iter().map(sidecar_op).collect()
        }
        "FindAttnDocSidecarOpByID" => {
            let (doc, id) = (given.text(), given.text());
            let found = of.find_attndoc_sidecar_op(&doc, &id).await?;
            let is_there = found.is_some();
            json!([sidecar_op(found.unwrap_or_default()), is_there])
        }
        "DeleteAttnDocSidecar" => told(of.delete_attndoc_sidecar(&given.text()).await?)?,
        "SavedCheckouts" => {
            let saved = of.saved_checkouts(&given.text()).await?;
            saved.into_iter().map(saved_checkout).collect()
        }
        "SavedCheckoutsFor" => {
            let [repo, path, branch] = [given.text(), given.text(), given.text()];
            let saved = of.saved_checkouts_for(&repo, &path, &branch).await?;
            saved.into_iter().map(saved_checkout).collect()
        }
        _ => return Ok(None),
    }))
}
