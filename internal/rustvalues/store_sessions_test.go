package rustvalues

import (
	"maps"
	"slices"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/storeplay"
)

const (
	aSessionsProfiles = `INSERT INTO profiles (id, name, created_at, deleted_at) VALUES ('profile-work', 'Work', '2025-01-01T00:00:00Z', ''), ('profile-gone', 'Gone "1"', '2025-01-01T00:00:00Z', '2025-01-05T00:00:00Z')`
	sessionNever      = "0001-01-01T00:00:00Z"
)

var (
	sessionSeeds = inHome(anOutpost, aSessionsProfiles,
		`INSERT INTO sessions (id, user_label, directory, agent, kind, profile_id, host, created_at, transcript_path, resume_session_id, parent_session_id, succeeds, priority, context_window_cap, command_terminal, activity, activity_at, activity_cursor, launched_at) VALUES
			('here', '', '/srv/app <1>', 'claude', 'terminal', 'profile-00000000-0000-0000-0000-000000000000', '00000000-0000-0000-0000-000000000000', '2025-01-01T00:00:00Z', '/t/here', 'c-1', 'there', 'gone', 1, 1000, 1, 'Reading', '2025-01-03T00:00:00.000000000Z', 'cur', '2025-01-01T00:00:01.5Z'),
			('chat', 'A chat', '/srv', 'claude', 'chat', 'profile-work', '00000000-0000-0000-0000-000000000000', '2025-01-01T00:00:00Z', '', ' c-2 ', '', '', 0, 0, 0, 'Line without a moment', '', '', 'not a time'),
			('shell', '', '/srv', 'shell', 'terminal', 'profile-work', '00000000-0000-0000-0000-000000000000', '2025-01-01T00:00:00Z', '/t/shell', '', '', '', 0, 0, 0, '', '', '', ''),
			('there', 'There', '/srv', 'codex', 'terminal', 'profile-work', 'box', '2025-01-01T00:00:00Z', '', 'c-1', '', '', 0, 0, 0, '', '', '', ''),
			('rootless', '', '/', 'codex', 'terminal', '', 'box', '2025-01-01T00:00:00Z', '', '', '', '', 0, 0, 0, '', '', '', '')`,
		`INSERT INTO sessions (id, user_label, directory, agent, profile_id, host, closed_at, resume_session_id, transcript_path) VALUES
			('gone', 'Gone', '/srv/gone', 'claude', 'profile-work', 'box', '2025-01-02T00:00:00Z', 'c-1', '/t/gone'),
			('later', 'Later', '/srv/gone', 'claude', 'profile-work', 'box', '2025-01-03T00:00:00Z', 'c-1', '/t/later')`,
		`INSERT INTO session_runtime (session_id, state, state_since, state_updated_at, last_seen, branch, is_worktree, main_repo, repository, repository_origin, harness_title, last_model_request_at, agent_driver_plugin_name, agent_driver_run_id, agent_driver_report_seq, agent_driver_route, agent_metadata, agent_driver_transcript_path, turn_opened_at, turn_settled_at, turn_snoozed_until, turn_agent_at) VALUES
			('here', 'idle', '2025-01-02T00:00:00Z', '2025-01-02T00:00:01Z', '2025-01-02T00:00:02Z', 'main', 1, '/srv/main', 'app', 'git@x:app', 'A title', '2025-01-02T00:00:03Z', ' plugin ', ' run-1 ', 7, 'route', ' {"m":1} ', ' /d/here ', '2025-01-02T00:00:05.000000000Z', '2025-01-02T00:00:04.000000000Z', '2025-03-01T00:00:00.000000000Z', '2025-01-02T00:00:05.000000000Z'),
			('there', 'working', '', '', '', '', 0, '', '', 'git@x:there', '', '', 'other', 'run-2', 1, '', '', '/d/there', '', '', 'not a time', ''),
			('gone', 'idle', '', '', '', NULL, 0, NULL, '', 'git@x:gone', '', NULL, 'plugin', 'run-3', 1, '', 'closed', '/d/gone', '', '', '', '')`)
	sessionCopies = []made{
		copiedSession("copy", 1, made{"profile_id": "profile-work", "launch_intent": `{"model":"m"}`, "resume_session_id": "c-9", "transcript_path": "/t/copy", "launched_at": "2025-01-01T00:00:00Z"}),
		copiedSession("here", 1, made{"user_label": "A copy of here"}),
	}
	aLaunchIntent = made{"command": made{"argv": []string{"ssh", "<x>"}, "outpost_id": "box"}, "yolo_mode": true, "approval_route": "a later one", "executable": "/bin/claude", "model": "m <1>", "effort": "high", "asks": true, "agent_tools": true, "vent": true, "tool_vents": true, "experimental": []string{"x"},
		"unattended_launch": made{"driver": "claude", "model": "m", "effort": "high", "advisor": "a", "executable": "/bin/claude", "approval_product_mode": "auto", "approval_driver_mode": "auto", "directory_trust": "configured_directory", "recovery": "adopt_or_restart_fresh"}}
	aScreen = made{"Screen": made{"Text": "bye <1>\n", "Cols": 80, "Rows": 24, "ExitCode": 2, "ExitSignal": "SIGTERM"}, "At": sessionAt("09.25")}
)

func sessionAt(at string) string { return "2025-02-01T10:00:" + at + "Z" }

func sessionWith(given, more made) made {
	out := maps.Clone(given)
	maps.Copy(out, more)
	return out
}

func newSession(more made) made {
	return sessionWith(made{"id": "new", "directory": "/srv/new", "agent": "claude", "profile_id": "profile-work", "label": "not stored"}, more)
}

func aRuntime(more made) made {
	return sessionWith(made{"Live": true, "State": "working", "Since": sessionAt("01"), "Updated": sessionAt("02.5"), "HarnessTitle": "Title <2>", "PullRequests": "[1]", "ConversationNativeID": "n-1", "ConversationTranscriptPath": "/n/1", "ServerCompletion": 5, "Background": "bg", "NotificationStop": true, "JudgedThrough": sessionAt("03"), "LastSeen": sessionAt("04"), "LastModelRequestAt": sessionAt("05"),
		"Turn":   made{"OpenedAt": sessionAt("06"), "SettledAt": sessionAt("05"), "SnoozedUntil": sessionAt("50"), "AgentAt": sessionAt("06"), "RequestedAt": sessionAt("07"), "CaptureAt": sessionAt("08")},
		"Driver": made{"Route": "r", "PluginName": "plugin", "RunID": "run-9", "Seq": 9}, "DriverMetadata": "{}", "DriverTranscript": "/d/9",
		"Branch": made{"Branch": "topic", "IsWorktree": true, "MainRepo": "/srv/main", "Repository": "app", "Origin": "git@x:app"}}, more)
}

func aCost(tokens int, durable bool) made {
	return made{"Checkpoint": made{"initialized": true, "sources": made{"main": made{"root": true, "cursor": "c", "ledger": made{"agent|a": made{"input_tokens": tokens}}}}}, "Durable": durable}
}

func saveBundle(id string, saved made, facts ...made) storeplay.Call {
	return storeplay.Do("SaveSessionRuntimeBundle", id, saved, append([]made{}, facts...), sessionAt("30"), nil)
}

func launchStep(kind, state string) made {
	return made{"kind": kind, "label": "Step <" + kind + ">", "state": state}
}

func aKept(agent, id, released, deleted string) made {
	return made{"ResumeID": id, "Agent": agent, "SourcePath": "/t/" + id, "Bytes": 10, "StoredBytes": 5, "CopiedAt": sessionAt("01"), "ReleasedAt": released, "DeletedAt": deleted, "DeletedBy": ""}
}

func TestTheStoresSessionsAreAsRustsTestsSay(t *testing.T) {
	do, at := storeplay.Do, sessionAt
	fact := func(name string) made { return made{"name": name, "subject": "here", "payload": `{"n":1}`} }
	launch := made{"request": made{"cmd": "spawn", "text": "a <b>"}, "steps": []made{launchStep("repository", "done"), launchStep("worktree", "pending")}}
	also := func(statements ...string) []storeplay.Seed {
		return slices.Concat(sessionSeeds, inHome(statements...))
	}

	matchesScenes(t, "sessions",
		aScene(t, "reading sessions", also(`INSERT INTO sessions (id, user_label, directory, agent, profile_id, host) VALUES ('odd', CAST(x'61ff62' AS TEXT), '/srv', 'claude', 'profile-work', 'box')`),
			do("Get", "here"), do("Get", "chat"), do("Get", "shell"), do("Get", "there"), do("Get", "rootless"), do("Get", "gone"), do("Get", "nobody"), do("Get", "odd"),
			do("List", ""), do("List", "idle"), do("List", "nothing"), do("ListForProfile", "profile-work", ""), do("ListForProfile", "profile-work", "working"), do("ListForProfile", "", ""),
			do("SessionLabels", "here"), do("SessionLabels", "gone"), do("SessionLabels", "nobody"), do("SessionLabels", "odd"),
			do("StartedConversationDirectories", "profile-work"), do("StartedConversationDirectories", "nobody"), do("StartedRepositoryOrigins", "profile-work"), do("StartedRepositoryOrigins", ""),
			do("HasSessionInDirectory", "/srv"), do("HasSessionInDirectory", "/srv/app <1>"), do("HasSessionInDirectory", "/srv/gone"),
			do("ApplyCopy", "home-1", sessionCopies), do("Get", "copy"), do("Get", "here"), do("List", ""), do("ListForProfile", "profile-work", ""), do("SessionLabels", "copy"), do("HasSessionInDirectory", "/srv/app")),
		aScene(t, "a read after each kind of write", sessionSeeds,
			do("Get", "here"), do("GetAgentDriverRun", "here"), do("Get", "nobody"), do("GetAgentDriverRun", "nobody"), do("Get", "here"),
			do("SetTurn", "here", at("20"), at("10")), do("Get", "here"), do("SetSessionPriority", "here", false), do("Get", "here"), do("RecordSessionFocus", "here", at("01")), do("Get", "here"),
			do("AddChecked", newSession(made{"id": "nobody"}), "Somebody"), do("Get", "nobody"), do("GetAgentDriverRun", "nobody"),
			saveBundle("here", made{"Runtime": aRuntime(nil)}), do("Get", "here"), do("GetAgentDriverRun", "here"), saveBundle("gone", made{"Runtime": aRuntime(nil)}), do("Get", "gone"),
			do("Get", "copy"), do("GetAgentDriverRun", "copy"), do("ApplyCopy", "home-1", sessionCopies), do("Get", "copy"), do("Get", "here"), do("GetAgentDriverRun", "here"),
			do("SetTurn", "copy", at("20"), ""), do("Get", "copy"), saveBundle("copy", made{"Runtime": aRuntime(nil)}), do("Get", "copy"), do("GetAgentDriverRun", "copy"),
			do("ApplyCopy", "home-1", []made{copiedSession("copy", 2, made{"user_label": "Renamed"})}), do("Get", "copy"), do("ApplyCopy", "home-1", []made{copied("sessions", "copy", 3, nil)}), do("Get", "copy"), do("GetAgentDriverRun", "copy"),
			do("DropCopyNotFrom", ""), do("Get", "here"), do("Get", "copy"), do("GetAgentDriverRun", "here"), do("Reopen"), do("Get", "here"), do("GetAgentDriverRun", "here")),
		aScene(t, "a copy that is dropped after it was read", sessionSeeds,
			do("ApplyCopy", "home-1", sessionCopies), do("Get", "copy"), do("DropCopyNotFrom", "home-2"), do("Get", "copy")),
		aScene(t, "a cost saved twice before it is time to save again", sessionSeeds,
			saveBundle("here", made{"Cost": aCost(1, true)}), saveBundle("here", made{"Cost": aCost(2, false)}), saveBundle("here", made{"Cost": aCost(3, false)}), do("Rows", "home.session_runtime")),
		aScene(t, "default labels, and labels that nobody chose", nil,
			do("DefaultSessionLabel", "/srv/app", "s-1"), do("DefaultSessionLabel", "", "s-1"), do("DefaultSessionLabel", "/", "s-1"), do("DefaultSessionLabel", ".", "s-1"),
			do("SessionLabelIsPlaceholder", "app", "/srv/app", "x"), do("SessionLabelIsPlaceholder", "\tapp\n", "/srv/app", "x"), do("SessionLabelIsPlaceholder", "x", ".", "x"),
			do("SessionLabelIsPlaceholder", "s-abc12d", "/srv/app", "x"), do("SessionLabelIsPlaceholder", "abc12d", "/srv/app", "x"), do("SessionLabelIsPlaceholder", "abcdef", "/srv/app", "x"), do("SessionLabelIsPlaceholder", "s-abcdef", "/srv/app", "x"), do("SessionLabelIsPlaceholder", "abcdefa", "/srv/app", "x"),
			do("SessionLabelIsPlaceholder", "abc12", "/srv/app", "x"), do("SessionLabelIsPlaceholder", "A1-20", "/srv/app", "x"), do("SessionLabelIsPlaceholder", "ABC-", "/srv/app", "x"), do("SessionLabelIsPlaceholder", "0a1b2c3d-0a1b-4c3d-8e9f-0a1b2c3d4e5f", "/srv/app", "x"), do("SessionLabelIsPlaceholder", "0a1b2c3d-wxyz-4c3d", "/srv/app", "x"),
			do("SessionLabelIsPlaceholder", strings.Repeat("é", 48), "/srv/"+strings.Repeat("é", 48), "x"), do("SessionLabelIsPlaceholder", strings.Repeat("é", 47), "/srv/"+strings.Repeat("é", 48), "x"), do("SessionLabelIsPlaceholder", strings.Repeat("é", 49), "/srv/"+strings.Repeat("é", 49), "x"),
			do("SessionLabelIsPlaceholder", strings.Repeat("é", 48), "/srv/"+strings.Repeat("é", 49), "x"), do("SessionLabelIsPlaceholder", strings.Repeat("é", 44), "/srv/"+strings.Repeat("é", 44)+"._ \ttail", "x")),
		aScene(t, "texts that are not UTF-8", also(
			`INSERT INTO session_exit_screens (session_id, text, cols, rows, exit_code, exit_signal, exited_at) VALUES ('here', CAST(x'61ff62' AS TEXT), 80, 24, 0, '', '2025-01-01T00:00:00Z')`,
			`INSERT INTO kept_conversations (resume_id, agent, source_path, bytes, stored_bytes, copied_at, released_at, deleted_at, deleted_by) VALUES ('c-odd', 'claude', CAST(x'2f61ff62' AS TEXT), 1, 1, '', '', '', '')`),
			do("GetSessionExitScreen", "here"), do("KeptConversation", "claude", "c-odd"), do("KeptConversations")),
		aScene(t, "adding sessions", sessionSeeds,
			do("MarkSessionIntentionalClose", "closing", at("01")), do("AddCheckedUnlessTeardown", newSession(made{"id": "closing"}), ""), do("AddChecked", newSession(made{"id": "closing"}), "Closing"), do("AddChecked", newSession(made{"id": "gone"}), ""), do("AddCheckedUnlessTeardown", newSession(made{"id": "gone"}), ""),
			do("AddChecked", newSession(made{"profile_id": "profile-gone"}), ""), do("AddChecked", newSession(made{"profile_id": "no \"profile\""}), ""), do("AddChecked", newSession(made{"agent": "  "}), ""), do("Get", "new"),
			do("AddCheckedUnlessTeardown", newSession(made{"agent": " Claude\xc2\xa0", "kind": "chat", "priority": true, "command_terminal": true, "parent_session_id": "here", "host": "box"}), "Mine"), do("Get", "new"),
			do("AddChecked", newSession(made{"agent": "CODEX", "directory": "/other", "profile_id": "profile-gone", "host": "elsewhere"}), "Ignored"), do("Get", "new"),
			do("AddChecked", newSession(made{"id": "rootless", "profile_id": "profile-gone"}), ""), do("AddChecked", newSession(made{"id": "rootless", "profile_id": ""}), ""), do("AddChecked", newSession(made{"id": "rootless"}), ""), do("Get", "rootless")),
		aScene(t, "names and harnesses", also(`UPDATE sessions SET launch_intent = '{"executable":"/bin/claude","model":"m","vent":true,"unattended_launch":{"driver":"claude","advisor":"a","approval_product_mode":"auto"}}' WHERE id = 'chat'`,
			`INSERT INTO sessions (id, user_label, directory, agent, kind, host, launch_intent) VALUES ('broken', '', '/srv', 'claude', 'chat', 'box', 'x{'), ('empty', '', '/srv', 'claude', 'chat', 'box', ' ')`),
			do("UpdateSessionLabel", "here", "One <1>"), do("Get", "here"), do("UpdateSessionLabel", "here", "", fact("renamed")), do("UpdateSessionLabel", "gone", "Two"), do("UpdateSessionLabel", "gone", "Two", fact("renamed")), do("UpdateSessionLabel", "nobody", "Two", fact("renamed")), do("Get", "here"),
			do("SetSessionAgent", "nobody", made{"Agent": "codex"}), do("SetSessionAgent", "gone", made{"Agent": "codex"}), do("SetSessionAgent", "here", made{"Agent": "codex"}), do("SetSessionAgent", "chat", made{"Agent": "claude", "Model": "other"}, fact("switched")), do("SetSessionAgent", "broken", made{"Agent": "codex"}, fact("switched")), do("LaunchIntent", "broken"),
			do("SetSessionAgent", "chat", made{"Agent": "codex", "Model": "gpt", "Effort": "low", "AgentTools": true}, fact("switched")), do("LaunchIntent", "chat"), do("Get", "chat"), do("SetSessionAgent", "empty", made{"Agent": "codex"}, fact("switched")), do("LaunchIntent", "empty")),
		aScene(t, "launch intents", sessionSeeds,
			do("LaunchIntent", "here"), do("SetLaunchIntent", "here", aLaunchIntent), do("LaunchIntent", "here"), do("Get", "here"), do("SetLaunchIntent", "here", made{}), do("LaunchIntent", "here"), do("Get", "here"),
			do("SetLaunchIntent", "gone", aLaunchIntent), do("SetLaunchIntent", "nobody", aLaunchIntent), do("LaunchIntent", "nobody"), do("ApplyCopy", "home-1", sessionCopies), do("LaunchIntent", "copy")),
		aScene(t, "conversations", also(`INSERT INTO sessions (id, user_label, directory, agent, profile_id, host, resume_session_id, lifetime) VALUES
			('same-1', '', '/srv', 'claude', 'profile-work', 'box', 'c-5', 'terminal'), ('same-2', '', '/srv', 'claude', 'profile-work', 'other', 'c-5', 'terminal'), ('server-1', '', '/srv', 'codex', 'profile-work', 'box', 'c-6', 'server'), ('server-2', '', '/srv', 'codex', 'profile-work', 'other', 'c-6', 'terminal'), ('server-3', '', '/srv', 'codex', 'profile-work', 'box', 'c-6', 'terminal')`),
			do("ConversationsOpenInManySessions"), do("GetSessionConversation", " chat "), do("GetSessionConversation", "nobody"), do("GetResumeSessionID", "here"), do("GetSessionTranscriptPath", "here"),
			do("ConversationOwner", "gone", " c-1 "), do("ConversationOwner", "there", "c-1"), do("ConversationOwner", "here", "c-1"), do("ConversationOwner", "nobody", "c-1"),
			do("TransitionSessionConversation", "here", "", "/t"), do("TransitionSessionConversation", "here", "c-1", " "), do("TransitionSessionConversation", "nobody", "c-1", "/t"), do("TransitionSessionConversation", "here", " c-1 ", "/t/here"), do("TransitionSessionConversation", "here", "c-1", "/t/moved"), do("GetSessionActivity", "here"),
			do("TransitionSessionConversation", " here ", "c-7", "/t/7"), do("GetSessionActivity", "here"), do("TransitionSessionConversation", "gone", "c-8", "/t/8"), do("GetSessionConversation", "gone"),
			do("ClaimSessionConversation", "chat", "c-1", "/t"), do("ClaimSessionConversation", "here", "c-1", "/t"), do("ClaimSessionConversation", "chat", "c-4", "/t"), do("TransitionSessionResumeID", "chat", "c-4"), do("TransitionSessionResumeID", "chat", "c-3"), do("GetSessionConversation", "chat"), do("TransitionSessionResumeID", "shell", "c-3"),
			do("SetResumeSessionID", "here", " c-1 "), do("GetSessionConversation", "here"), do("SetResumeSessionID", "here", ""), do("SetResumeSessionID", "gone", "x"), do("SetResumeSessionID", "nobody", "x"),
			do("SessionLaunchedAt", "here"), do("SessionLaunchedAt", "chat"), do("SessionLaunchedAt", "nobody"), do("SetSessionLaunchedAt", "chat", at("01.5")), do("SessionLaunchedAt", "chat"), do("SetSessionLaunchedAt", "gone", at("01")),
			do("ApplyCopy", "home-1", sessionCopies), do("GetSessionConversation", "copy"), do("SessionLaunchedAt", "copy"), do("ConversationOwner", "copy", "c-1"), do("TransitionSessionConversation", "copy", "c-1", "/t")),
		aScene(t, "closing sessions", also(`INSERT INTO session_teardown_tombstones (session_id, requested_at, driver_plugin_name) VALUES ('nobody', '', 'named')`),
			do("SessionTeardownIntentIDs"), do("SessionCloseIntentional", "here"), do("SessionCloseIntentionalChecked", "nobody"), do("PrepareExistingSessionTeardown", "here", at("01")), do("PrepareExistingSessionTeardown", "nobody", at("01.5")),
			do("PrepareSessionTeardown", "here", "t-1", made{"PluginName": " p ", "RunID": " r-1 ", "Seq": 3, "Route": "x", "TerminalID": "ignored"}, at("02")), do("PrepareSessionTeardown", "here", "t-2", made{"PluginName": "q", "RunID": "r-2", "Seq": 4}, at("03")), do("PrepareExistingSessionTeardown", "here", at("04")),
			do("SessionCloseIntentional", "here"), do("SessionCloseIntentionalChecked", "here"), do("ClaimSessionTeardownDriverRun", "here", "r-2"), do("ClaimSessionTeardownDriverRun", "here", "r-1"), do("ClaimSessionTeardownDriverRun", "here", "r-1"), do("PrepareExistingSessionTeardown", "here", at("05")),
			do("MarkSessionIntentionalClose", "there", at("06")), do("PrepareExistingSessionTeardown", "there", at("07")), do("PrepareSessionTeardown", "big", "", made{"RunID": "r", "Seq": uint64(1) << 63}, at("08")), do("MarkSessionIntentionalClose", "chat", at("08")),
			do("SessionTeardownIntentIDs"), do("CancelSessionTeardown", "chat"), do("CancelSessionTeardown", "chat"), do("ClearSessionIntentionalClose", "there"), do("SessionTeardownIntentIDs")),
		aScene(t, "runs of drivers", sessionSeeds,
			do("GetAgentDriverRun", "here"), do("GetAgentDriverRun", "gone"), do("GetAgentMetadata", "here"), do("GetAgentMetadata", "gone"), do("GetAgentMetadata", "nobody"), do("GetAgentDriverTranscriptPath", "here"), do("GetAgentDriverTranscriptPath", "nobody"),
			do("ListAgentDriverRuns", " other "), do("ListAgentDriverRuns", " plugin "), do("ListAgentDriverRuns", " "), do("ListPluginDriverRuns"), do("ApplyCopy", "home-1", sessionCopies), saveBundle("copy", made{"Runtime": aRuntime(nil)}),
			do("ListAgentDriverRuns", "plugin"), do("ListPluginDriverRuns"), do("GetAgentMetadata", "copy"), do("GetAgentDriverTranscriptPath", "copy")),
		aScene(t, "small things of a session", sessionSeeds,
			do("SetSessionRouting", "here", "auto"), do("SetSessionRouting", "here", "a <b>"), do("SetSessionRouting", "there", "x"), do("SessionRoutings"), do("SetSessionRouting", "here", ""), do("SetSessionRouting", "nobody", ""), do("SessionRoutings"),
			do("SetSessionContextWindowCap", "here", -5), do("Get", "here"), do("SetSessionContextWindowCap", "here", 2000), do("Get", "here"), do("SetSessionContextWindowCap", "gone", 1), do("SetSessionContextWindowCap", "nobody", 1),
			do("SessionFocusTimes"), do("RecordSessionFocus", "here", at("01.5")), do("RecordSessionFocus", "here", "2025-02-01T12:00:00+02:00"), do("RecordSessionFocus", "nobody", at("02")), do("SessionFocusTimes")),
		aScene(t, "what a session is doing", sessionSeeds,
			do("GetSessionActivity", "here"), do("GetSessionActivity", "chat"), do("GetSessionActivity", "nobody"), do("UpdateSessionActivity", "here", "Writing <x>", at("01.5"), "c2"), do("GetSessionActivity", "here"), do("Get", "here"), do("UpdateSessionActivity", "here", "Line", "", "c3"), do("GetSessionActivity", "here"), do("Get", "here"),
			do("UpdateSessionActivity", "here", "", at("01"), "c4"), do("GetSessionActivity", "here"), do("UpdateSessionActivity", "gone", "x", at("01"), ""), do("UpdateSessionActivityForConversation", "here", " c-1 ", "Again", at("02"), "c5"), do("UpdateSessionActivityForConversation", "here", "c-2", "Not", at("02"), "c6"), do("GetSessionActivity", "here"),
			do("SetSessionActivityCursor", "here", "c7"), do("SetSessionActivityCursor", "gone", "c7"), do("SetSessionActivityCursorForConversation", "here", " c-1", "c8"), do("SetSessionActivityCursorForConversation", "here", "", "c9"), do("GetSessionActivity", "here"),
			do("ApplyCopy", "home-1", []made{copiedSession("copy", 1, made{"activity": "Copied", "activity_at": at("01"), "activity_cursor": "k"})}), do("GetSessionActivity", "copy"), do("UpdateSessionActivity", "copy", "x", at("01"), "")),
		aScene(t, "last screens", also(`INSERT INTO session_exit_screens (session_id, text, cols, rows, exit_code, exit_signal, exited_at) VALUES ('here', 'bye <1>', 80, 24, 1, '', '2025-02-01T10:00:00Z'), ('there', '', 0, 0, -1, 'SIGKILL', 'not a "time"')`),
			do("GetSessionExitScreen", "here"), do("GetSessionExitScreen", "nobody"), do("GetSessionExit", "here"), do("GetSessionExit", "there"), do("GetSessionExit", "nobody"),
			do("DeleteSessionExitScreenBefore", "nobody", at("01")), do("DeleteSessionExitScreenBefore", "there", at("01")), do("DeleteSessionExitScreenBefore", "here", at("00")), do("GetSessionExit", "here"), do("DeleteSessionExitScreenBefore", "here", at("00.1")), do("GetSessionExit", "here")),
		aScene(t, "kept conversations", also(`INSERT INTO kept_conversations (resume_id, agent, source_path, bytes, stored_bytes, copied_at) VALUES ('c-1', 'codex', '/t', 1, 1, 'not a time')`),
			do("KeptConversation", "codex", "c-1"), do("KeptConversation", "claude", "c-1"), do("PutKeptConversation", aKept("claude", "c-1", sessionNever, sessionNever)), do("PutKeptConversation", aKept("claude", "k-1", sessionNever, sessionNever)), do("PutKeptConversation", aKept("claude", "k-2", at("02"), sessionNever)), do("PutKeptConversation", aKept("claude", "k-2", at("03"), sessionNever)),
			do("ReleaseKeptConversation", "claude", "k-1", at("04")), do("ReleaseKeptConversation", "claude", "k-1", at("05")), do("RetainKeptConversation", "claude", "k-1"), do("RetainKeptConversation", "claude", "k-1"), do("RetainKeptConversation", "claude", "nobody"), do("KeptConversation", "claude", "k-1"),
			do("TombstoneKeptConversation", "claude", "k-2", at("06"), "attn"), do("TombstoneKeptConversation", "claude", "k-2", at("07"), "later"), do("ReleaseKeptConversation", "claude", "k-2", at("08")), do("KeptConversations"),
			do("PinConversation", "claude", "c-2", "chat", at("01")), do("PinConversation", "claude", " c-2 ", "chat", at("01")), do("PinConversation", "claude", " c-2 ", "here", at("02")), do("PinConversation", "claude", "k-1", "here", at("02")), do("ConversationPins"), do("UnpinConversation", "claude", "c-2"), do("UnpinConversation", "claude", "nobody"),
			do("ConversationSessions", ""), do("ConversationSessions", "c-1"), do("ConversationSessions", "shell"), do("ConversationSessions", "nobody"), do("ForgetKeptConversation", "claude", "k-1", at("09")), do("ForgetKeptConversation", "claude", "nobody", at("09")), do("ConversationPins"), do("KeptConversation", "claude", "k-1")),
		aScene(t, "launches", also(`INSERT INTO session_launches (session_id, request, steps, created_at, updated_at) VALUES ('there', '{}', 'null', '2025-01-02T00:00:00Z', ''), ('chat', '{}', '[null]', '2025-01-01T00:00:00Z', ''), ('gone', '{}', '[]', '2025-01-01T00:00:00Z', ''), ('shell', '{}', 'x', '2025-01-01T00:00:00Z', '')`),
			do("UnfinishedLaunches"), do("SessionLaunches"), do("SessionLaunch", "there"), do("SessionLaunch", "chat"), do("SessionLaunch", "shell"), do("SessionLaunch", "nobody"),
			do("AddWithLaunchUnlessTeardown", newSession(nil), "New", launch, fact("launched"), fact("again")), do("SessionLaunch", "new"), do("Get", "new"), do("AddWithLaunchUnlessTeardown", newSession(nil), "New", made{"request": 1, "steps": []made{}}), do("SessionLaunch", "new"), do("AddWithLaunchUnlessTeardown", newSession(nil), "New", launch), do("AddWithLaunchUnlessTeardown", newSession(made{"id": "gone"}), "", launch, fact("launched")),
			do("SetLaunchStep", "new", 1, made{"kind": "worktree", "label": "l", "state": "failed", "error": "no <space>", "started_at": at("01"), "finished_at": at("02")}, fact("step")), do("SessionLaunch", "new"), do("SetLaunchStep", "new", 2, launchStep("x", "done"), fact("step")), do("SetLaunchStep", "new", -1, launchStep("x", "done")), do("SetLaunchStep", "nobody", 0, launchStep("x", "done")), do("SetLaunchStep", "shell", 0, launchStep("x", "done")),
			do("SetLaunchRequest", "new", made{"b": 1, "a": "<x>"}), do("SetLaunchRequest", "nobody", made{}), do("SessionLaunch", "new"), do("RemoveSessionLaunch", "there"), do("RemoveSessionLaunch", "there"), do("RemoveSessionLaunch", "chat", fact("removed")), do("RemoveSessionLaunch", "chat", fact("removed")), do("UnfinishedLaunches")),
		aScene(t, "a saved runtime", sessionSeeds,
			do("SessionRuntimeRecords", "here"), do("SessionRuntimeRecords", "nobody"), do("HasSessionRuntime", "here"), do("HasSessionRuntime", "chat"),
			saveBundle("here", made{"Runtime": aRuntime(nil), "Cost": aCost(1, false), "ExitScreen": aScreen, "FileReports": "[2]"}, fact("a"), fact("b")), do("Get", "here"), do("SessionRuntimeRecords", "here"), do("GetSessionExitScreen", "here"), do("SessionCost", "here"), do("Rows", "home.session_runtime"),
			saveBundle("here", made{"Cost": aCost(2, false)}, fact("no runtime")), do("SessionCost", "here"), do("Rows", "home.session_runtime"), saveBundle("here", made{"Runtime": aRuntime(made{"LastSeen": sessionNever, "LastModelRequestAt": sessionNever, "Since": sessionNever, "Turn": made{}, "State": "idle"}), "Cost": aCost(3, false)}), do("Get", "here"), do("SessionCost", "here"), saveBundle("here", made{"Cost": aCost(4, true)}), do("SessionCost", "here"),
			saveBundle("here", made{}, fact("nothing")), saveBundle("nobody", made{"Cost": aCost(1, true)}), saveBundle("gone", made{"Cost": aCost(1, true)}), saveBundle("nobody", made{"Runtime": aRuntime(nil), "ExitScreen": aScreen}, fact("c")), saveBundle("gone", made{"Runtime": aRuntime(nil), "Cost": aCost(1, true)}, fact("c")),
			saveBundle("nobody", made{"FileReports": "x"}), saveBundle("chat", made{"FileReports": "x"}), saveBundle("nobody", made{"ExitScreen": aScreen}), saveBundle("chat", made{"ExitScreen": made{"Screen": made{"SessionID": "another"}, "At": at("01")}}),
			saveBundle("chat", made{"Runtime": aRuntime(made{"Driver": made{"Seq": uint64(1) << 63}})}, fact("d")), saveBundle("chat", made{"Runtime": aRuntime(made{"Driver": made{"Seq": uint64(1)<<63 - 1}})}, fact("e")), do("GetAgentDriverRun", "chat")),
		aScene(t, "a saved cost that cannot be read", also(`INSERT INTO session_runtime (session_id, session_cost_json) VALUES ('chat', 'x')`),
			saveBundle("chat", made{"Runtime": aRuntime(nil), "Cost": aCost(1, true)})),
		aScene(t, "a saved runtime of a copy", sessionSeeds,
			do("ApplyCopy", "home-1", sessionCopies), do("HasSessionRuntime", "copy"), do("Mirror.HasRuntime", "copy"), saveBundle("copy", made{"Runtime": aRuntime(nil), "Cost": aCost(1, false), "ExitScreen": aScreen, "FileReports": "[2]"}, fact("a")), do("Get", "copy"), do("SessionRuntimeRecords", "copy"), do("SessionCost", "copy"), do("HasSessionRuntime", "copy"),
			saveBundle("copy", made{"Cost": aCost(2, false)}), saveBundle("copy", made{"FileReports": "[3]"}), saveBundle("copy", made{"ExitScreen": aScreen}), do("SessionCost", "copy"), do("SessionRuntimeRecords", "copy"), do("GetSessionExit", "copy"),
			do("ApplyCopy", "home-1", []made{copiedSession("copy", 2, made{"closed_at": at("01")})}), saveBundle("copy", made{"Runtime": aRuntime(nil), "ExitScreen": aScreen}, fact("b"))),
		aScene(t, "records of a runtime", sessionSeeds,
			do("PendingSessionConversations"), do("SaveSessionPendingConversations", made{}), do("SaveSessionPendingConversations", made{"here": "[1]", "nobody": "[2]", "there": ""}), do("PendingSessionConversations"), do("SessionRuntimeRecords", "nobody"),
			do("MarkSessionRecoverable", "here", at("01.5")), do("MarkSessionRecoverable", "unknown", at("01")), do("Get", "here"), do("SessionRuntimeRecords", "here"),
			do("ApplyCopy", "home-1", sessionCopies), do("SaveSessionPendingConversations", made{"copy": "[3]", "chat": "[4]"}), do("PendingSessionConversations"), do("SessionRuntimeRecords", "copy"), do("MarkSessionRecoverable", "copy", at("01")), do("Get", "copy")),
		aScene(t, "writes to a fenced home", also(`INSERT INTO session_launches VALUES ('here', '{}', '[{"kind":"a"}]', '', '')`, `INSERT INTO session_teardown_tombstones (session_id, requested_at, driver_run_id) VALUES ('there', '', 'r')`,
			`INSERT INTO kept_conversations (resume_id, agent, source_path, bytes, stored_bytes, copied_at) VALUES ('c-1', 'codex', '/t', 1, 1, '')`, `INSERT INTO kept_conversation_pins VALUES ('codex', 'c-1', 'there', '')`, `INSERT INTO session_exit_screens (session_id, exited_at) VALUES ('here', '2025-01-01T00:00:00Z')`, `INSERT INTO session_routings VALUES ('here', 'auto')`),
			do("Home.Fence"), do("AddChecked", newSession(nil), ""), do("AddCheckedUnlessTeardown", newSession(nil), ""), do("AddWithLaunchUnlessTeardown", newSession(nil), "", launch), do("UpdateSessionLabel", "here", "x"), do("UpdateSessionLabel", "here", "x", fact("a")), do("SetSessionAgent", "chat", made{"Agent": "codex"}), do("SetResumeSessionID", "here", "x"), do("SetLaunchIntent", "here", made{}),
			do("MarkSessionIntentionalClose", "here", at("01")), do("PrepareSessionTeardown", "here", "t", made{}, at("01")), do("PrepareExistingSessionTeardown", "there", at("01")), do("ClaimSessionTeardownDriverRun", "there", "r"), do("CancelSessionTeardown", "there"), do("ClearSessionIntentionalClose", "there"), do("Get", "here"),
			do("SetSessionRouting", "here", "x"), do("SetSessionRouting", "here", ""), do("SetSessionContextWindowCap", "here", 1), do("RecordSessionFocus", "here", at("01")), do("DeleteSessionExitScreenBefore", "here", at("01")), do("UpdateSessionActivity", "here", "x", at("01"), ""), do("SetSessionActivityCursor", "here", "x"),
			do("PutKeptConversation", aKept("a", "b", sessionNever, sessionNever)), do("ReleaseKeptConversation", "codex", "c-1", at("01")), do("TombstoneKeptConversation", "codex", "c-1", at("01"), "x"), do("PinConversation", "codex", "c-1", "here", at("01")), do("UnpinConversation", "codex", "c-1"), do("ForgetKeptConversation", "codex", "c-1", at("01")),
			do("TransitionSessionConversation", "here", "x", "/t"), do("TransitionSessionResumeID", "here", "x"), do("ClaimSessionConversation", "here", "x", "/t"), do("SetSessionLaunchedAt", "here", at("01")), do("SetLaunchStep", "here", 0, launchStep("a", "done")), do("SetLaunchRequest", "here", made{}), do("RemoveSessionLaunch", "here"), do("RemoveSessionLaunch", "here", fact("a")),
			saveBundle("here", made{"Runtime": aRuntime(nil), "Cost": aCost(1, true)}, fact("a")), do("SessionCost", "here"), do("MarkSessionRecoverable", "here", at("01")), do("SaveSessionPendingConversations", made{"here": "x"}),
			do("ApplyCopy", "home-1", sessionCopies), saveBundle("copy", made{"Runtime": aRuntime(nil), "Cost": aCost(1, true), "ExitScreen": aScreen}, fact("a")), do("SessionCost", "copy"), do("SessionRuntimeRecords", "copy"), do("Lift"), do("Get", "here")))
}
