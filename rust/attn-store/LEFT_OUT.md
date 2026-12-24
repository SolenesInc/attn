# What this crate leaves out of internal/store

Each thing that Go has and this crate has not, with what happens in its place. A file that is not named here and not in `rust/converted.toml` is not converted yet.

## All files

- A store without a database, which keeps its rows in maps. Every store here has a home.db and a machine.db. `:memory:` opens, and one thread then serves everything.
- What `cmd/attnd` never reaches: `New` and `newMapBackedStore` (`store.go`), which only Go's tests call, and `Store.queryDocuments` (`documents.go`).
- Go's tests one by one. `internal/rustvalues` prints what Go answers to `testdata/store*.json`, and `tests/values.rs` plays the same calls. `internal/enginecompare` sends both stores made-up ones.
- The words of Go's JSON reader. What stands before them is the same, and the words are serde's.
- The words of the database driver for a column that is null or of another kind than Go scans, and for a file that it cannot open. rusqlite's own stand there.
- The space at the start of a statement that a log line quotes.
- A method that `Store` and one of its parts both have. It is here once, where the daemon asks for it: the worktrees and the saved checkouts on `Store`, the adapters' terminals on `MachineStore`, and `BackupNow`, `Fence` and `Snapshot` on `HomeStore`.
- A write that takes no lock and runs beside a locked one. It takes no lock here either, and it waits for its turn on the writer's thread.

## adapter_terminals.go

- The words of Go's time parser after "parsing time … as …", and those of its database when a column does not fit its variable. What stands before them is the same.

## activity.go

- Nothing.

## bus.go

- The log and its consumers. They are `attn_rt::bus::log::EventLog`, over `Store::database` and with `trim_garden_receipts`. The comparer and the scenes of this crate play them too.
- `AdvanceBusConsumerCursor`, which only Go's tests call.
- `BusLogSize`, which only `attn bus trim` calls. That command stays Go's, and the method comes with it.
- A limit of 0 for `BusEventsSince`, which Go reads as 100. No caller gives it.
- The time of a single event given to `AppendBusEvents`. Go writes `now` for it, and the log here writes the event's own time. `sqlBusStore` hands on no such time.

## documents.go, documents_memo.go and document_text.go

- The documents themselves. They are `attn_rt::docstore`, over `Store::database`, and `Store::documents` hands them out. `documents.rs` holds only the writes that commit with rows of the store, and the bodies that seeds still carry.
- `DocumentChangedFact`. The write makes its own event. Every caller of Go's passes exactly that one.
- `getDocumentWith` and `commitDocumentWritesWith` under those names. A transaction of another file calls `docstore::document_in` and `Writing::commit`, and `Writing::reset` when it changed documents by a statement of its own.
- `PutDocument`, `DeleteDocument`, `QueryPlan` and `CommitDocumentWrites`, which only tests and the comparer call. `DocStore::commit` and `commit_all` do what they do.
- The `now` of `DefineDocumentCollection`. `DocStore::define` asks the store's clock.
- A schema that carries the name of its table. A collection is found by its name in the transaction that uses it, so one that was deleted in between is "not declared", where Go says that there is no such table.
- A `removedFact` hook for `DeleteDocumentCollection`. `DocStore::undefine` makes the event, and refuses a collection that nobody declared, where Go's store answers 0 and its daemon refuses before that.
- `ErrFenced` as a kind of `StoreError`. Nobody outside the store asks for it.
- The log of a slow query where Go's daemon writes it. `DocStore` logs it itself.
- A body that is not UTF-8. A body is a `String` here, so none is written, and a stored one is an error of the read.
- The last digit of a search score. Go computes a logarithm with its own code, and Rust with the system's.

## live_docs.go

- A text that is not UTF-8. A `LiveDoc` and its operations are `String`s, so none can be stored changed: who opens the file refuses it. A stored row that is not UTF-8 is an error of the read.
- A `collab` that is a number or a boolean. Go reads it as its text, and here it is an error of the read; both read a string or an array as text. Both writers put a struct there (`internal/daemon/livedoc.go`, `internal/livedoc/attribution.go`).

## attndoc.go

- State, operations and authors that are not UTF-8, as in `live_docs.go`.

## garden_nudges.go, inbox.go and seed_waits.go

- Everything but what a dispatch commits with its documents, and the notice of a command that was not typed: `subscribe`, `withdraw_inbox`, `put_inbox`, `end_seed_wait` and `WaitEnding::by_new_tender`, which is `WaitEndingFor`. The files are not converted.
- A watcher that is no session or member. A `Party` is one, so Go's refusal by its database driver has no place here.

## crew_members.go

- Not converted yet, but for `recordMemberSessionTx`, which `succession.go` needs.

## command_terminals.go

- Nothing.

## file_activity.go

- Nothing.

## home_move.go

- `ErrFenced` and `writesAFenceAllows`. The fence of `home_store.rs` has them.
- What `BuildMovedHome` does about secrets in the keychain, with `keychainOf` and `Logf`. `secrets.go` is not converted, so the caller hands `build_moved_home` what keeps them.
- The newest schema of this build and the opening of a new mirror.db. They are `attn-schema`'s, and the caller hands them over.
- Stopping a statement when the context ends. It is asked before the database opens, before the transaction and before the commit, and nothing is written when it has ended by then.

## home_paths.go

- Nothing.

## conversation.go

- `ConversationBoundToOtherSession`, which nothing in the daemon calls.

## backup.go

- The files themselves, which are `attn_schema::backup`. `HomeStore::backup_now` copies over a read-only connection of its own, and `close` waits for it.
- Taking a copy for whole when home.db was busy. Go does, and keeps a part of one. Here it is an error, and no file stays.
- The context of `BackupNow`. Go asks it only before it takes a connection, and here a copy that has begun ends also when its caller gave up.

## home_store.go

- What `Snapshot` does about secrets in the keychain. `secrets.go` is not converted, so the caller hands `snapshot` what carries them.
- A snapshot of a store in memory. It is refused, because the copy is made over a connection of its own.
- Errors of closing a connection. Every connection is dropped by its thread, and `close` answers with what the checkpoints say.
- `HomeStore.DeleteSetting`, which nothing calls. `Store::delete_setting` deletes.

## kept_conversations.go

- The empty time. The time of a release, deletion or pin is a `SystemTime` here, and a zero one is written as a time where Go writes `""`. No caller gives one: each gives the clock's time (`internal/daemon/conversation_ledger.go:261` and `:342`, `conversation_keep.go:435` and `:448`, `cmd/attnd/db.go:249`).

## machine_store.go

- Machine settings and the machine's identity in home.db, from before machine.db. `attn-schema` moves them when it opens the files.
- `ReloadSettings`. The settings in memory change with each write.

## machines.go

- Not converted yet, but for `TransportReverse` and `outpostWriteResult`, which `home_move.go` needs.

## mirror_store.go

- The wait of `Active`, `HomeID`, `HasSession`, `HasRuntime`, `CopiedSetting` and `CopiedSettings` for a copy that is being applied. They ask the memory without the store's lock, so between the commit in mirror.db and the end of that write they still answer as before it. The same holds for `Setting` and `AllSettings` of the home and of the machine beside a write of a setting.
- `legacyCopies`: copied settings in home.db's `copied_from` column, which the current schema has not.

## outpost_copy.go

- `transactWritingCopies`, for the migrations. `attn_rt::db::connect_writing_copies` is that.

## saved_checkouts.go

- The words for a `created_at` that holds no time. `parsing time "x"` is the same, and Go goes on with its layout.

## storage_split.go

- Not converted yet, but for `removeSQLiteFiles`, which `home_move.go` needs.

## session_context_cap.go, session_focus.go, session_labels.go, session_routings.go, session_rows.go

- Nothing.

## session_cost.go

- The whole file: how an older build kept a session's cost. Only the migrations read that, so it comes with `attn-schema`.

## session_exit_screens.go

- `SaveSessionExitScreen`, which nothing in the daemon calls. `Store::save_session_runtime_bundle` saves the screen.

## asks.go, bots.go and pull_request_watches.go

- Not converted yet, but for what goes with a session or with its pull request: `closeSessionAsks`, `removeSessionBotTx` and `clearUnreadPullRequestItems`.

## session_claims.go

- `Title`, which is empty in every claim of a store with a database.

## session_launches.go

- A launch without a list of steps, which Go writes as `null`. Here it is an empty list. No caller gives none.

## session_ledger.go

- The words of the database driver around a `closed_by` that names nobody. The reader's own words are the same.

## session_pull_requests.go

- An error at the end of the rows that `ForgetSessionPullRequest` deletes. Go does not look at it and goes on. Here the call fails and nothing is deleted.

## session_runtime.go

- `SaveSessionRuntime` and `SaveSessionRuntimeWithFacts`, which only Go's tests call, and `SaveSessionFileReports`, which nothing in the daemon calls. `Store::save_session_runtime_bundle` saves all of it.
- `now` as the time of a bundle without one. The one caller gives a time.

## store.go

The sessions are in `store_sessions.rs`, pull requests, repositories and authors in `pull_requests.rs`, recent locations in `recent_locations.rs`, and the rest that is converted in `store.rs`.

- The caller's own pull requests that `ReplacePRsOfHosts` completes from the stored ones. `replace_prs_of_hosts` does that too, and also when it fails.
- The goroutine that forgets the locations whose folder is gone. The write is queued before the answer and nobody waits for it, so `close` waits for it, where Go may lose it.
- `Add`, which only Go's tests call. `Store::add_checked` adds.
- `ClearLaunchIntent`, which nothing in the daemon calls.
- The session that a caller gives to be added changes in Go: it gets the agent and the kind that were saved. Here the answer is that session.
- A command without a list of arguments in a launch intent, which Go writes as `null`. Here it is an empty list. No caller gives none.
- `touchedAt`, from which `Remove` and `CloseSession` delete. Nothing in Go writes to it.

## succession.go

- `touchedAt` of the session that is left. Nothing in Go writes it.
- A desktop without an id for the terminal's tile, which Go reads as no tile. Every desktop has one.

## terminal_open_commands.go

- Nothing.

## terminal_views.go

- A stored lifetime that attn does not know. It reads as `terminal` here. Nothing writes one.

## timestamps.go

- `formatStoredTime`. `attn_rt::golang::rfc3339` is that. The Rust file holds how the store reads and writes a moment that may be missing.

## session_monitor_cost.go

- Nothing.

## profiles.go

- `OldestProfile`, `PlaceSession` and `RemoveSessionPlacement`, which only Go's tests call. What the last one does is `remove_session_placement`, for the closing of a session.
- What a method answers beside an error, such as `DeleteProfile`'s profile. Here it is an answer or an error.
- `SessionProfileID` asks the rows alone, and not the sessions in memory first.
- `DeleteProfile` goes on when a collection's `text_json` or `fields_json` is no JSON. Here the collection does not open, and the profile stays.

## home_desktop.go and desktop_narrowest_cols.go

- The questions whether `desktops` has the columns `kind` and `narrowest_cols`. The current schema has both, and they are read with the desktop's row.

## desktop_focus.go

- All of it. It is a step of a migration, which belongs to `attn-schema`.

## profile_settings.go

- `LiveProfileSettingValues`, which only Go's tests call.

## profile_store.go

- `ErrCrossProfile`, which nobody asks for, and the answers of a `ProfileStore` without a store.
- Not converted yet, each with the table that it needs. The builder of the features adds them in another `impl ProfileStore`, with the checks `valid`, `required`, `require_session`, `require_desktop` and `require_tile`:
  - `asks` and `ask_command_runs`: `GetAsk`, `GetOpenAsk`, `OpenAsksFrom`, `AskCommandRuns`, `ReplyToAsk`, `ReplyToAskWithNote`, `CloseAsk`, `AmendAsk`, with `askOwnerProfile` and `requireAsk`.
  - `seed_waits`: `OpenWaitsTendedBy`.
  - `automation_definitions`, `automation_runs` and the tables beside them: `ListAutomationDefinitions`, `GetAutomationDefinition`, `GetAutomationDefinitionIncludingDeleted`, `UpsertAutomationDefinition`, `UpsertAutomationDefinitionWithLaunch`, `SetAutomationEnabled`, `DeleteAutomationDefinition`, `ListAutomationRuns`, `ListAutomationRunsWithOccurrenceKeys`, `GetAutomationRun`, `GetAutomationProvenanceRecord`, `GetAutomationGuardCheck`, `GetAutomationScheduleCursor`.
  - `crew_members`: `CrewIdentities`, `EnsureCrewMember`, `CreateCrewMember`, `CreateChiefMember`.
  - `command_usage`: `RecordCommandUsage`, `GetCommandUsage`.
  - `model_calls`: `AddModelCall`, `ModelCalls`, `TaskCosts`.
  - `notice_runs`: `AddNoticeRun`, `NoticeRunCost`.
  - The analytics tables: `AnalyticsRecords`.
  - `update_requests`: `DeclinePendingUpdateRequests`.
  - `phone_pairings` and `phone_push_bells`: `PhonePairings`, `ActivePhonePairings`, `SetPhonePairingPushPrefs`, `RemovePhonePairing`, `SetPhonePushBell`, `ClearPhonePushBell`, `LivePhonePushBells`, `LiveSessionPhonePushBells`.
  - `bots` and `bot_versions`: `Bots`, `BotOfSession`, `SetBot`, `RevertBot`, `BotVersions`, with `ownsBot`.
  - `notifications`: `ListNotifications`, `GetNotification`, `UnreadNotificationCount`, `UnreadCriticalNotifications`, `MarkNotificationRead`, `MarkAllNotificationsRead`.
  - `paired_senders`: `PairedSenders`, `AddPairedSender`, `PairedSenderNameTaken`, `RemovePairedSender`.
  - `approval_rules`: `ApprovalRules`, `ApprovalRulesInScope`, `KeepApprovalRules`, `RevokeApprovalRule`.
  - `vents`: `Vents`, `Vent`, `DeleteDismissedVents`, `SetVentDismissed`, `SetVentKind`, `SetVentPlanted`, `ClearVentPlanted`.
  - `quick_captures`: `QuickCaptureReplay`, `SaveQuickCapture`, `QuickCapture`, `QuickCaptures`.
  - `attachments`: `Attachment`, `SaveAttachment`, `GiveAttachment`, `AttachmentsOwnedBy`, `OwnedAttachments`.
  - `artifacts`: `LiveArtifact`, `LiveArtifacts`, `Artifact`.
  - `module_command_runs`: `ModuleCommandRun`, `EndModuleCommandRun`.
  - `delegation_operations`: `DelegationOperation`, `SetDelegationSessionRouting`.

## profile_migration.go

- `ProfileMigration`, which only Go's tests call. `finish_pending_profile_migration` reads the same for itself.

## garden_profiles.go

- `migrateGardenProfiles`, a step of a migration, which belongs to `attn-schema`.
- The code of a refused profile when the refusal ends the write of a document. The write fails with its words.
- The words for a stored seed whose `profile_id` is null. The write fails in both, in the words of each database driver.

## launch_desktops.go

- `applyMigration167`, a step of a migration, which belongs to `attn-schema`.
- The question whether `desktops` has the columns `ephemeral` and `kind`, and with it `removableUnnamedDesktop`. The current schema has both.
- The `fact` of `CommitCrewSettings`. A write of a document tells `document.changed` by itself, which is the one that Go's caller gives.
- The words of Go's time parser for an `empty_since` that is no moment.

## session_labels.go

- Nothing.

## turn.go

- Nothing.

## worktree.go

- `WorktreeObservation.Error`, which the store never reads.
- The zone of `last_activity_at`. It is written in the machine's zone, where Go keeps the zone of the time it is given, a commit's own. It is the same moment.
- The moment between a worktree's write and its facts. Go writes the facts after it gave the machine's lock back, and here both are one job, so a caller that gives up loses no fact.
