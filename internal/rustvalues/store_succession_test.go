package rustvalues

import (
	"slices"
	"testing"

	"github.com/victorarias/attn/internal/storeplay"
)

const (
	// The last one that a scene asks for is 0.
	asWork  = 0
	asOther = 1
	asBlank = 2
	aNative = "native-1"
	hereID  = "00000000-0000-0000-0000-000000000000"
)

var (
	// aDay is the work profile, whose session one is ada's day on the terminal t-one.
	aDay = slices.Concat(aWorkProfile, inHome(
		`UPDATE sessions SET resume_session_id = 'native-0', transcript_path = '/t/0', launch_intent = '{"model":"m","agent_tools":true}', command_terminal = 1, priority = 1, context_window_cap = 9000, launched_at = '2025-01-01T00:00:00Z', lifetime = 'server', member_key = 'ada' WHERE id = 'one'`,
		`UPDATE sessions SET member_key = 'bee' WHERE id = 'shell'`,
		`INSERT INTO crew_members (member_key, profile_id, name, latest_session) VALUES ('ada', 'profile-work', 'Ada', 'one'), ('bee', 'profile-work', 'Bee', 'two')`,
		`INSERT INTO terminal_views (terminal_id, link, profile_id, created_at) VALUES ('t-view', 'link', 'profile-work', '')`,
		`INSERT INTO session_exit_screens (session_id, text, exited_at) VALUES ('two', 'bye', '2025-01-01T00:00:00Z'), ('gone', 'bye', '2025-01-01T00:00:00Z')`,
		`INSERT INTO session_teardown_tombstones (session_id, requested_at) VALUES ('two', ''), ('gone', '')`,
	), aCollection(6, "core/crew", "members", "[]", "ada", `{"id":"ada","binding_session":"one","cwd":"/srv <1>"}`, "bee", `{"id":"bee","binding_session":"two"}`, "bad", "x"))

	successionFacts = made{"member_updated": "crew.updated", "member_bound": "crew.bound", "registered": "session.registered", "ask_closed": "ask.closed"}
)

func succeed(terminal string, sc made, facts ...any) storeplay.Call {
	return storeplay.Do("CommitSuccession", append([]any{sc, terminal}, facts...)...)
}

func movesOn(from, to string, more made) made {
	return sessionWith(made{"from": from, "to": to, "conversation": made{"native_id": aNative, "transcript_path": "/t/1"}, "live": made{"t-one": true, "t-loose": false}}, more)
}

func keepsBoth(from, to string, more made) made {
	return movesOn(from, to, sessionWith(made{"keep_from": true}, more))
}

// eachAsks makes the calls as a profile without an id, as the one that owns nothing of them, and as work, with an id that
// nothing has.
func eachAsks(calls func(id string) []storeplay.Call, id string) []storeplay.Call {
	var out []storeplay.Call
	as := func(who int, calls []storeplay.Call) {
		for _, call := range calls {
			out = append(out, storeplay.Do("ProfileStore."+call.Op, append([]any{who}, call.Args...)...))
		}
	}
	as(asBlank, calls(id))
	as(asOther, calls(id))
	as(asWork, calls("nothing"))
	as(asOther, calls("nothing"))
	return out
}

func asProfiles(calls ...storeplay.Call) []storeplay.Call {
	do := storeplay.Do
	return slices.Concat([]storeplay.Call{do("ForProfile", " "), do("ForProfile", defaultProfile), do("ForProfile", " profile-work ")}, calls)
}

func work(op string, args ...any) storeplay.Call {
	return storeplay.Do("ProfileStore."+op, append([]any{asWork}, args...)...)
}

func ofASession(id string) []storeplay.Call {
	do := storeplay.Do
	return []storeplay.Call{
		do("OwnsSession", id), do("GetSession", id), do("SessionPlacement", id), do("GetSessionExitScreen", id), do("GetSessionExit", id), do("GetSessionActivity", id), do("GetSessionConversation", id),
		do("UpdateSessionLabel", id, "Named <1>", made{"name": "session.renamed", "subject": id}), do("SetSessionPriority", id, true), do("SetSessionContextWindowCap", id, 1000), do("SetSessionRouting", id, "{}"), do("RecordSessionFocus", id, "2025-02-01T00:00:00Z"), do("ShowSession", id),
	}
}

func ofADesktop(id string) []storeplay.Call {
	do, own := storeplay.Do, defaultProfile+"/desktop_1"
	return []storeplay.Call{
		do("GetDesktop", id), do("RenameDesktop", id, "Renamed"), do("ReorderDesktop", id, "", ""), do("ReorderDesktop", own, id, ""), do("ReorderDesktop", own, "", id), do("SetDesktopOrder", []string{own, id}), do("CloseDesktop", id, 1), do("SetCurrentDesktop", id),
		do("SetActiveTile", id, "b"), do("ShowTile", id, "w"), do("EditDesktopArrangement", id, made{}), do("RemoveTile", id, "w"), do("SetDesktopWantedWidth", id, "a", 100, 200), do("SetDesktopAccordion", id, "w", true), do("SetDesktopNarrowestCols", id, 90),
		do("PopOutTile", id, "a", made{"x": 1, "width": 100, "height": 200}), do("BringBackTile", id, "a"), do("SetDesktopSplitRatio", id, "s-1", 0.3), do("MoveTileInStack", id, "w", false),
		do("MoveTile", made{"source_desktop_id": id, "target_desktop_id": own, "leaf_id": "w"}), do("MoveTile", made{"source_desktop_id": own, "target_desktop_id": id, "leaf_id": "w"}),
		do("MoveTileGroup", made{"source_desktop_id": id, "target_desktop_id": own, "leaf_id": "a"}, made{"two": "one"}), do("MoveTileGroup", made{"source_desktop_id": own, "target_desktop_id": id, "leaf_id": "a"}, made{}),
	}
}

func ofAMember(id string) []storeplay.Call {
	do := storeplay.Do
	return []storeplay.Call{do("LaunchDesktopItem", "crew", id), do("LaunchDesktopChoices", "crew", id), do("SetLaunchDesktop", "crew", id, made{"own": true})}
}

// withoutAnID are the calls that name nothing which another profile could own.
func withoutAnID(who int) []storeplay.Call {
	var out []storeplay.Call
	do := func(op string, args ...any) {
		out = append(out, storeplay.Do("ProfileStore."+op, append([]any{who}, args...)...))
	}
	at := "2025-02-01T00:00:00Z"
	do("ProfileID")
	do("ListSessions", "")
	do("ListSessions", "working")
	do("SessionFocusTimes")
	do("StartedConversationDirectories")
	do("StartedRepositoryOrigins")
	do("OpenSessionHolding", aNative)
	do("OpenSessionHoldingOnHost", "box", aNative)
	do("OpenSessionHoldingOutside", aNative)
	do("SetDesktopOrder", []string{})
	do("SetActiveTile", "", "")
	do("ShowSession", "")
	do("ShowTile", "", "")
	do("LaunchDesktopItems")
	do("RecordFileActivity", made{"ProfileID": "profile-x", "Host": "box", "Path": "/a", "Source": "opened", "At": at})
	do("CatchUpFileActivity", made{"ProfileID": "profile-x", "Host": "box", "Path": "/b", "Source": "edited", "At": at})
	do("GetRecentFiles")
	do("DeleteFileActivity", "box", "/a", "/c")
	do("GetRecentFiles")
	do("UpsertRecentLocation", "box", "/not/here", "/root")
	do("GetRecentLocations", 5, false)
	do("SetSetting", "k", "v <1>", made{"name": "setting.changed", "subject": "k"})
	do("SetSettings", []made{{"key": "l", "value": "w"}, {"key": "k", "value": ""}})
	do("Setting", "k")
	do("Setting", "l")
	do("SaveAttnDocSidecar", "doc", 1, made{"t": "<b>"})
	do("AppendAttnDocSidecarOp", "doc", made{"rev": 2, "op_id": "o-2", "client_id": "c", "ops": "[]", "author": "{}", "created_at": at}, made{"n": 2})
	do("AttnDocSidecar", "doc")
	do("AttnDocSidecar", "nothing")
	do("AttnDocSidecarOpsSince", "doc", 0)
	do("FindAttnDocSidecarOpByID", "doc", "o-2")
	do("FindAttnDocSidecarOpByID", "doc", "nothing")
	do("SavedCheckouts", "/repo")
	do("SavedCheckoutsFor", "/repo", "/repo--a", "topic")
	return out
}

func afterwards(who int) []storeplay.Call {
	do := storeplay.Do
	return []storeplay.Call{
		do("ProfileStore.AttnDocSidecar", who, "doc"), do("ProfileStore.DeleteAttnDocSidecar", who, "doc"), do("ProfileStore.AttnDocSidecar", who, "doc"), do("ProfileStore.CreateDesktop", who, "Made", 0, true),
		do("ProfileStore.Arrangement", who), do("ProfileStore.ArrangementSeq", who), do("ProfileStore.HomeDesktop", who), do("ProfileStore.ResetHomeDesktop", who), do("ListHomeDesktop", true), do("ProfileStore.ResetHomeDesktop", who),
	}
}

func TestTheStoresSuccessionsAreAsRustsTestsSay(t *testing.T) {
	do := storeplay.Do
	at := func(second string) string { return "2025-02-01T10:00:" + second + "Z" }
	copies := []made{
		copiedSession("copy", 1, made{"profile_id": "profile-work", "resume_session_id": aNative, "lifetime": "server", "kind": "chat"}), copiedSession("one", 1, made{"profile_id": "profile-x", "resume_session_id": aNative}),
		copiedSession("closed", 1, made{"profile_id": "profile-work", "resume_session_id": "native-9", "closed_at": "2025-01-02T00:00:00Z"}), copiedSession("other", 1, made{"profile_id": "profile-x", "resume_session_id": "native-2", "host": "bay"}),
	}
	notice := func(id, key string, more made) made {
		return sessionWith(made{"id": id, "to": "session:one", "kind": "maintenance_prompt", "text": "Not typed <1>", "hint": "h", "source": "s", "key": key}, more)
	}
	saved := func(generation, owner string) storeplay.Call {
		return do("BeginSavingCheckout", made{"Generation": generation, "MainRepo": "/repo", "Path": "/repo--a", "Branch": "topic", "Ref": "r", "Owner": owner}, at("04"))
	}
	profiled := slices.Concat(aDay, inHome(
		`UPDATE sessions SET resume_session_id = 'native-1', activity = 'Reading', activity_at = '2025-01-03T00:00:00.000000000Z', activity_cursor = 'c' WHERE id IN ('one', 'here', 'three')`,
		`INSERT INTO session_runtime (session_id, repository_origin, state) VALUES ('one', 'git@x:one', 'working'), ('here', 'git@x:here', 'idle')`,
		`INSERT INTO session_exit_screens (session_id, text, cols, rows, exit_code, exit_signal, exited_at) VALUES ('one', 'bye <1>', 80, 24, 2, 'SIGTERM', '2025-01-01T00:00:00Z')`,
		`INSERT INTO session_focus VALUES ('one', '2025-01-01T00:00:00Z'), ('here', '2025-01-02T00:00:00Z'), ('gone', '2025-01-03T00:00:00Z')`,
		`INSERT INTO crew_members (member_key, profile_id, name) VALUES ('eve', '`+defaultProfile+`', 'Eve')`,
		`INSERT INTO launch_desktops VALUES ('crew', 'ada', '`+desktop2+`', 1), ('crew', 'bee', 'missing', 1)`,
	))
	matchesScenes(t, "succession",
		aScene(t, "a terminal that moves on to a new session", aDay,
			succeed("t-one", keepsBoth("one", "next", made{"label": "Next <1>", "member": "ada", "agent_tools": false}), successionFacts), do("Get", "next"), do("SessionLifetime", "next"), do("ProfileArrangement", "profile-work"), do("Rows", "home.doc_6"),
			succeed("t-one", keepsBoth("next", "third", made{"member": "ada"}), made{"member_bound": "crew.bound"}), succeed("t-new", keepsBoth("third", "fourth", nil)), do("Rows", "home.terminal_bindings"), do("SessionPlacement", "third"), do("SessionPlacement", "fourth")),
		aScene(t, "a successor that is there", aDay,
			do("OnTerminalBindings", nil), do("OnEmptyDesktop", nil), do("ProfileArrangementSeq", "profile-work"), succeed("t-one", keepsBoth("one", "two", nil), successionFacts), do("Get", "two"), do("SessionLifetime", "two"), do("ProfileArrangementSeq", "profile-work"),
			succeed("t-three", keepsBoth("three", "gone", made{"agent_tools": true}), successionFacts), do("Get", "gone"), succeed("t-loose", keepsBoth("loose", "three", made{"keep_to": true})), do("Get", "three"), do("SessionLifetime", "three"), do("ProfileArrangement", "profile-work")),
		aScene(t, "a successor that keeps a terminal of its own", aDay, succeed("t-one", keepsBoth("one", "three", made{"live": made{"t-one": true, "t-three": true}, "keep_to": true})), do("ProfileArrangement", "profile-work")),
		aScene(t, "where a successor's conversation runs", aDay,
			succeed("t-view", keepsBoth("loose", "seen", nil)), do("SessionLifetime", "seen"), do("SetSessionLifetime", "three", "server"), succeed("t-x", keepsBoth("three", "far", nil)), do("SessionLifetime", "far"), succeed("t-y", keepsBoth("one", "near", nil)), do("SessionLifetime", "near")),
		aScene(t, "a crew member's day", aDay,
			succeed("t-one", keepsBoth("one", "next", made{"member": "bee"}), successionFacts), succeed("t-one", keepsBoth("one", "next", made{"member": "nobody"}), successionFacts), succeed("t-one", keepsBoth("one", "later", made{"member": "bad"}), successionFacts),
			succeed("t-one", keepsBoth("one", "shell", made{"member": "ada"}), successionFacts), succeed("t-one", keepsBoth("one", "next", made{"member": "ada", "keep_to": true}), successionFacts), succeed("t-one", keepsBoth("one", "next", made{"member": "ada", "keep_to": true}), successionFacts)),
		aScene(t, "a home without crew members", aWorkProfile, succeed("t-one", keepsBoth("one", "next", made{"member": "ada"}), successionFacts)),
		aScene(t, "successions that are refused", slices.Concat(aDay, inHome(`UPDATE sessions SET launch_intent = 'x' WHERE id = 'loose'`)),
			succeed("", keepsBoth("one", "next", nil)), succeed("t-one", keepsBoth("gone", "next", nil)), succeed("t-one", keepsBoth("nobody", "next", nil)), succeed("t-loose", keepsBoth("loose", "next", made{"agent_tools": true})), do("Home.Fence"), succeed("t-one", keepsBoth("one", "next", nil)), do("Lift"), do("Get", "next")),
		aScene(t, "a dead tile that no tree has", slices.Concat(aDay, inHome(`INSERT INTO desktop_panes (pane_id, desktop_id, kind, session_id, runtime_id, status, created_at, updated_at) VALUES ('stray', 'named', 'agent', 'shell', 't-stray', 'ready', '', '')`)),
			succeed("t-one", keepsBoth("one", "shell", nil)), succeed("t-stray", keepsBoth("one", "next", nil))),
		aScene(t, "a session that closes as its terminal moves on", slices.Concat(aDay, inHome(
			`INSERT INTO asks (id, session_id, address, subject, markdown, base_dir, created_at, host) VALUES ('ask-1', 'one', 'session:one', '', '', '', '', 'box'), ('ask-2', 'two', 'session:two', '', '', '', '', 'box')`,
			`INSERT INTO session_runtime (session_id, live, turn_opened_at) VALUES ('one', 1, '2025-01-01T00:00:00Z')`)),
			do("ApplySessionCostSnapshot", "one", aCost(5, false)["Checkpoint"], false), succeed("t-one", movesOn("one", "next", made{"member": "ada", "close": made{"reason": " cleared; its terminal moved on ", "fallback_label": "x"}}), successionFacts), do("Get", "one"), do("SessionCost", "one"), do("SessionPlacement", "next"),
			do("ApplySessionCostSnapshot", "next", made{"initialized": true, "sources": made{"main": made{"root": true, "initialized": true, "observations": made{"m-1": made{"observation_id": "m-1", "model": "a", "usage": made{"input_tokens": 3}}}}}}, true),
			succeed("t-one", movesOn("one", "again", nil)), succeed("t-one", movesOn("next", "two", made{"close": made{"by": "session:three", "reason": "resumed", "bot_removed": "bot.removed"}})), do("SessionCostCheckpoint", "next"), do("ProfileArrangement", "profile-work")),
		aScene(t, "views and lifetimes", slices.Concat(aDay, inHome(`UPDATE sessions SET resume_session_id = 'native-1' WHERE id IN ('here', 'three', 'gone')`, `UPDATE sessions SET lifetime = 'server' WHERE id = 'three'`)),
			do("SaveTerminalView", made{"terminal_id": "t-1", "link": "link <1>", "profile_id": "profile-work"}), do("SaveTerminalView", made{"terminal_id": "t-2", "link": "other", "profile_id": "profile-work"}), do("SaveTerminalView", made{"terminal_id": "t-2", "link": "link <1>", "profile_id": "p"}), do("TerminalViews", "link <1>"), do("TerminalViews", "nothing"),
			do("DeleteTerminalView", "t-1"), do("DeleteTerminalView", "nothing"), do("TerminalViews", "link <1>"), do("Home.Fence"), do("SaveTerminalView", made{"terminal_id": "t-3", "link": "l", "profile_id": "p"}), do("DeleteTerminalView", "t-2"), do("SetSessionLifetime", "one", "terminal"), do("Lift"),
			do("SessionLifetime", "one"), do("SessionLifetime", "nobody"), do("SetSessionLifetime", "one", "terminal"), do("SetSessionLifetime", "nobody", "server"), do("SessionLifetime", "one"),
			do("OpenSessionHolding", "profile-work", aNative), do("OpenSessionHolding", "profile-work", ""), do("OpenSessionHolding", "profile-x", aNative), do("OpenSessionHoldingOutside", "profile-work", aNative), do("OpenSessionHoldingOutside", "profile-work", ""), do("OpenSessionHoldingOnHost", "profile-work", "box", aNative), do("OpenSessionHoldingOnHost", "profile-work", hereID, aNative), do("OpenSessionHoldingOnHost", "profile-work", "box", ""),
			do("OpenSessionsHolding", aNative), do("OpenSessionsHolding", ""), do("OpenSessionsHoldingOnHost", "box", aNative), do("OpenSessionsHoldingOnHost", "box", ""), do("ApplyCopy", "home-1", copies),
			do("SessionLifetime", "copy"), do("SetSessionLifetime", "copy", "terminal"), do("SessionLifetime", "copy"), do("OpenSessionsHolding", aNative), do("OpenSessionsHoldingOnHost", "box", aNative), do("OpenSessionHolding", "profile-x", "native-2"), do("OpenSessionHoldingOutside", "profile-work", "native-2"), do("OpenSessionHoldingOnHost", "profile-x", "bay", "native-2"), do("OpenSessionHolding", "profile-work", "native-9")),
		aScene(t, "views saved within one second", slices.Concat(aWorkProfile, inHome(`INSERT INTO terminal_views (terminal_id, link, profile_id, created_at) VALUES ('t-4', 'link', 'profile-work', '2025-01-01T00:00:00Z'), ('t-3', 'link', 'profile-work', '2025-01-01T00:00:00.12345Z'), ('t-1', 'link', 'profile-work', '2025-01-01T00:00:00.123456Z'), ('t-2', 'link', 'profile-work', '2025-01-01T00:00:00.2Z')`)),
			do("TerminalViews", "link")),
		aScene(t, "commands for terminals that open", slices.Concat(aDay, inHome(`INSERT INTO inbox_items (id, address, kind, coalesce_key, notified_at, read_at, created_at) VALUES ('read', 'session:one', 'maintenance_prompt', 'k', '2025-01-01T00:00:00Z', '2025-01-01T00:00:00Z', ''), ('unread', 'session:one', 'maintenance_prompt', 'k', '', '', ''), ('elsewhere', 'session:two', 'maintenance_prompt', 'k', '', '', '')`)),
			do("RecordTerminalOpenCommand", made{"terminal": "t-2", "opener": "one", "command": "ls <1>"}, at("02.5")), do("RecordTerminalOpenCommand", made{"terminal": "t-1", "opener": "one", "command": "pwd"}, at("02.5")), do("RecordTerminalOpenCommand", made{"terminal": "t-3", "opener": "two", "command": "id"}, at("01")), do("RecordTerminalOpenCommand", made{"terminal": "t-3", "opener": "two", "command": "again"}, at("03")),
			do("TerminalOpenCommands"), do("MarkTerminalOpenCommandSubmitting", "t-1", "one", at("04")), do("MarkTerminalOpenCommandSubmitting", "t-1", "gone", at("04")), do("MarkTerminalOpenCommandSubmitting", "t-1", "nobody", at("04")), do("MarkTerminalOpenCommandSubmitting", "nothing", "one", at("04")), do("TerminalOpenCommands"),
			do("ForgetTerminalOpenCommand", "t-1"), do("ForgetTerminalOpenCommand", "nothing"), do("NoticeTerminalOpenCommandNotTyped", "t-2", notice("n-1", "k", made{"notice": made{"kind": "x"}}), at("05")), do("NoticeTerminalOpenCommandNotTyped", "nothing", notice("n-1", "k", made{"text": "Another"}), at("06")),
			do("NoticeTerminalOpenCommandNotTyped", "t-3", notice("n-2", "", made{"to": "member:ada"}), at("07")), do("TerminalOpenCommands"), do("Rows", "home.inbox_items"),
			do("Home.Fence"), do("RecordTerminalOpenCommand", made{"terminal": "t-4", "opener": "one", "command": ""}, at("08")), do("MarkTerminalOpenCommandSubmitting", "t-1", "one", at("08")), do("ForgetTerminalOpenCommand", "t-1"), do("NoticeTerminalOpenCommandNotTyped", "t-1", notice("n-3", "", nil), at("08"))),
		aScene(t, "backups", nil, do("Home.BackupNow", "{folder}/deep/backups"), do("Home.BackupNow", "{folder}/deep/backups"), do("Home.BackupNow", "{folder}/home.db"), do("Home.BackupNow", "{folder}/home.db/backups")),
		aScene(t, "another profile's session", profiled, asProfiles(eachAsks(ofASession, "one")...)...),
		aScene(t, "a profile's own sessions", profiled, asProfiles(
			work("OwnsSession", "one"), work("OwnsSession", " one "), work("OwnsSession", ""), work("OwnsSession", "gone"), work("OwnsSession", "nowhere"), work("GetSession", "one"), work("GetSession", "gone"), work("GetSession", " one "), work("SessionPlacement", "one"), work("SessionPlacement", ""), work("SessionPlacement", "gone"), work("SessionPlacement", "nowhere"),
			work("GetSessionExitScreen", "one"), work("GetSessionExit", "one"), work("GetSessionActivity", "one"), work("GetSessionConversation", "one"), work("UpdateSessionLabel", "one", " Named <1> ", made{"name": "session.renamed", "subject": "one"}), work("UpdateSessionLabel", "", "x"), work("UpdateSessionLabel", " one ", "x"), work("SetSessionPriority", "one", false), work("SetSessionPriority", " one ", true),
			work("SetSessionContextWindowCap", "one", 1000), work("SetSessionRouting", "one", "{}"), work("SetSessionRouting", " one ", "{}"), work("RecordSessionFocus", "one", at("01")), work("SessionFocusTimes"), work("ShowSession", "one"), work("ShowSession", "loose"), work("ShowSession", "gone"), work("ShowSession", "nowhere"),
			do("ApplyCopy", "home-1", copies), work("OwnsSession", "copy"), work("GetSession", "copy"), work("GetSessionConversation", "copy"), work("ListSessions", ""), do("ProfileStore.OwnsSession", asOther, "copy"), do("ProfileStore.SessionPlacement", asOther, "copy"), do("ProfileStore.OwnsSession", asOther, "other"), do("ProfileStore.OwnsSession", 3, "one"), do("Reopen"), work("ProfileID"))...),
		aScene(t, "the open and closed sessions of a profile", profiled, asProfiles(do("CloseSession", "one", made{"Reason": "done"}, at("05")), do("CloseSession", "other", made{"Reason": "done"}, at("06")),
			do("ProfileStore.SessionLedger", asBlank, made{"Scope": "all", "ProfileID": "profile-work", "Facets": true}), do("ProfileStore.SessionLedgerEntry", asBlank, "one"), do("ProfileStore.SessionLedgerEntry", asBlank, "loose"), do("ProfileStore.ClosedSessionsNamed", asBlank, "one", 5), do("ProfileStore.SessionLedger", asOther, made{"Scope": "all", "ProfileID": "profile-work", "Facets": true}), do("ProfileStore.SessionLedgerEntry", asOther, "one"), do("ProfileStore.SessionLedgerEntry", asOther, "loose"), do("ProfileStore.ClosedSessionsNamed", asOther, "one", 5), do("ProfileStore.SessionLedger", asWork, made{"Scope": "all", "ProfileID": "profile-work", "Facets": true}), do("ProfileStore.SessionLedgerEntry", asWork, "one"), do("ProfileStore.SessionLedgerEntry", asWork, "loose"), do("ProfileStore.ClosedSessionsNamed", asWork, "one", 5))...),
		aScene(t, "another profile's desktop", profiled, asProfiles(eachAsks(ofADesktop, desktop1)...)...),
		aScene(t, "another profile's tile", profiled, asProfiles(do("ProfileStore.ShowTile", asOther, defaultProfile+"/desktop_1", "a"), do("ProfileStore.ShowTile", asOther, defaultProfile+"/desktop_1", " a "), do("ProfileStore.ShowTile", asOther, defaultProfile+"/desktop_1", "nothing"), do("ProfileStore.ShowTile", asBlank, "", "a"), work("ShowTile", desktop1, "nothing"), work("ShowTile", desktop2, "a"))...),
		aScene(t, "a profile's own desktops", profiled, asProfiles(
			work("GetDesktop", desktop1), work("GetDesktop", " "+desktop1+" "), work("GetDesktop", ""), work("RenameDesktop", desktop2, "Renamed"), work("RenameDesktop", "", "x"), work("ReorderDesktop", desktop1, desktop2, ""), work("SetDesktopOrder", []string{desktop1, desktop2, "named", "empty"}), work("CloseDesktop", "empty", 1), work("CloseDesktop", "empty", 2), work("SetCurrentDesktop", desktop2), work("SetActiveTile", desktop1, "b"), work("ShowTile", desktop1, "a"),
			work("SetDesktopWantedWidth", desktop1, "a", 100, 200), work("SetDesktopAccordion", desktop1, "w", true), work("SetDesktopNarrowestCols", desktop1, 90), work("PopOutTile", desktop1, "a", made{"x": 1, "y": 2, "width": 100, "height": 200}), work("BringBackTile", desktop1, "a"), work("SetDesktopSplitRatio", desktop1, "s-1", 0.3), work("MoveTileInStack", desktop1, "w", false),
			work("MoveTile", made{"source_desktop_id": desktop1, "target_desktop_id": "named", "leaf_id": "web"}), work("MoveTileGroup", made{"source_desktop_id": desktop1, "target_desktop_id": "named", "leaf_id": "a"}, made{"two": "one"}), work("RemoveTile", desktop1, "w"), work("EditDesktopArrangement", desktop1, made{}), work("Arrangement"))...),
		aScene(t, "where another profile's member starts", profiled, asProfiles(append(eachAsks(ofAMember, "ada"),
			do("ProfileStore.SetLaunchDesktop", asOther, "crew", "eve", made{"desktop_id": desktop1}), do("ProfileStore.SetLaunchDesktop", asOther, "crew", "eve", made{"desktop_id": "nothing"}), do("ProfileStore.SetLaunchDesktop", asOther, "crew", "eve", made{"desktop_id": desktop1, "own": true}), do("ProfileStore.SetLaunchDesktop", asOther, "crew", "eve", made{"desktop_id": desktop1, "desktop_name": "x"}),
			work("LaunchDesktopItem", "crew", "ada"), work("LaunchDesktopChoices", "crew", "ada"), work("LaunchDesktopItem", "other", "x"), work("SetLaunchDesktop", "crew", "ada", made{"desktop_id": " " + desktop1 + " "}), work("SetLaunchDesktop", "crew", "ada", made{"desktop_id": desktop1}, made{"name": "crew.updated", "subject": "ada"}), work("SetLaunchDesktop", "crew", "bee", made{"desktop_id": "missing"}), work("SetLaunchDesktop", "crew", "bee", made{"desktop_id": ""}))...)...),
		aScene(t, "what each profile keeps", profiled, slices.Concat([]storeplay.Call{saved("g-1", ""), saved("g-2", "profile-work"), saved("g-3", defaultProfile)}, asProfiles(slices.Concat(withoutAnID(asBlank), withoutAnID(asOther), withoutAnID(asWork), afterwards(asBlank), afterwards(asOther), afterwards(asWork), []storeplay.Call{do("Home.Fence"), work("SetSetting", "k", "x"), work("RecordSessionFocus", "one", at("09"))})...))...),
	)
}
