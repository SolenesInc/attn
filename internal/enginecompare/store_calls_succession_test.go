package enginecompare_test

import (
	"maps"
	"strings"

	"github.com/victorarias/attn/internal/storeplay"
)

// successor is a session that only a succession opens, or one that is there.
func (p picker) successor() string {
	return p.one("new-1", "new-2", "new-3", "new-1", "new-2", "new-3", "here", "here2")
}

// succession keeps the terminals that the seeds gave the successor, as arrangedSeeds asks for, and closes only a session
// without such a one. No session of the box succeeds: its copy would carry the moment, whose length changes how many bytes
// OutboxBatch says that it has.
func (p picker) succession() []any {
	from, to := p.successor(), p.successor()
	live := map[string]any{"kept-" + to: true, "t-" + to: true, p.terminal(): p.flip()}
	sc := map[string]any{"from": from, "to": to, "label": p.text(), "conversation": map[string]any{"native_id": p.native(), "transcript_path": p.text()}, "live": live, "keep_from": !strings.HasPrefix(from, "new-") || p.flip(), "keep_to": p.flip(), "member": p.one("", "dee", "dee", "dee", "ada", "nobody")}
	if p.flip() {
		sc["agent_tools"] = p.flip()
	}
	if p.flip() {
		sc["close"] = map[string]any{"by": p.one("user", "session:here"), "reason": p.text(), "fallback_label": p.text(), "bot_removed": p.one("bot.removed", "")}
	}
	out := []any{sc, p.one(p.terminal(), p.terminal(), "t-there")}
	if p.flip() {
		out = append(out, map[string]any{"member_updated": p.one("crew.updated", ""), "member_bound": p.one("crew.bound", ""), "registered": p.one("session.registered", ""), "ask_closed": "ask.closed"})
	}
	return out
}

func (p picker) openCommand() string { return p.one("o-1", "o-2", "o-3", "o-4") }

func (p picker) notice() any {
	out := map[string]any{"id": p.one("n-1", "n-2", "n-3", "n-4", "n-5", "n-6"), "to": p.one("session:here", "member:ada", "session:here2"), "kind": "maintenance_prompt", "text": p.text(), "hint": p.text(), "source": p.openCommand(), "key": p.one("", "k-1", "k-2")}
	if p.flip() {
		out["notice"] = map[string]any{"kind": p.text()}
	}
	return out
}

// asOneOfTheLast gives a method of ProfileStore what the store's own is given. An op whose first argument is the profile
// loses it.
func asOneOfTheLast(op string, namesTheProfile bool) func(p picker) []any {
	return func(p picker) []any {
		args := madeUpCalls[op](p)
		if namesTheProfile {
			args = args[1:]
		}
		return append([]any{p.Intn(3)}, args...)
	}
}

func init() {
	madeUpStoreSeeds = append(madeUpStoreSeeds,
		storeplay.Seed{File: "home", SQL: `INSERT INTO crew_members (member_key, profile_id, name) VALUES ('dee', 'profile-work', 'Dee')`},
		storeplay.Seed{File: "home", SQL: `INSERT INTO doc_900 (id, body, rev, created_at, updated_at) VALUES ('dee', '{"id":"dee","binding_session":"here2"}', 1, '', '')`},
	)
	maps.Copy(seldom, map[string]bool{"Home.BackupNow": true, "ProfileStore.RemoveTile": true})
	ofSession := func(p picker) []any { return []any{p.one(p.session(), p.successor())} }
	view := func(p picker) string { return p.one("v-1", "v-2", "t-1", "t-2", "t-3") }
	holding := func(p picker) []any { return []any{p.ownProfile(), p.native()} }
	onHost := func(p picker) string { return p.one("box", "box", "00000000-0000-0000-0000-000000000000", "") }
	maps.Copy(madeUpCalls, map[string]func(p picker) []any{
		"CommitSuccession": picker.succession,
		"Home.BackupNow":   func(p picker) []any { return []any{p.one("{folder}/backups", "{folder}/home.db")} },
		"SaveTerminalView": func(p picker) []any {
			return []any{map[string]any{"terminal_id": view(p), "link": p.one("l-1", "l-2"), "profile_id": p.ownProfile()}}
		},
		"DeleteTerminalView":        func(p picker) []any { return []any{view(p)} },
		"TerminalViews":             func(p picker) []any { return []any{p.one("l-1", "l-2", "l-3")} },
		"SessionLifetime":           ofSession,
		"SetSessionLifetime":        func(p picker) []any { return append(ofSession(p), p.one("terminal", "server")) },
		"OpenSessionHoldingOutside": holding,
		"OpenSessionHolding":        holding,
		"OpenSessionHoldingOnHost":  func(p picker) []any { return []any{p.ownProfile(), onHost(p), p.native()} },
		"OpenSessionsHoldingOnHost": func(p picker) []any { return []any{onHost(p), p.native()} },
		"OpenSessionsHolding":       func(p picker) []any { return []any{p.native()} },
		"RecordTerminalOpenCommand": func(p picker) []any {
			return []any{map[string]any{"terminal": p.openCommand(), "opener": p.session(), "command": p.text()}, p.at()}
		},
		"TerminalOpenCommands": nothing,
		"MarkTerminalOpenCommandSubmitting": func(p picker) []any {
			return []any{p.openCommand(), p.session(), p.at()}
		},
		"ForgetTerminalOpenCommand":         func(p picker) []any { return []any{p.openCommand()} },
		"NoticeTerminalOpenCommandNotTyped": func(p picker) []any { return []any{p.openCommand(), p.notice(), p.at()} },
		"ForProfile": func(p picker) []any {
			return []any{p.one("profile-work", " profile-work ", "profile-work", "profile-work", defaultProfile, "profile-still", "nobody", " ")}
		},
		"ProfileStore.ProfileID":          func(p picker) []any { return []any{p.Intn(3)} },
		"ProfileStore.OwnsSession":        func(p picker) []any { return append([]any{p.Intn(3)}, ofSession(p)...) },
		"ProfileStore.GetSession":         func(p picker) []any { return append([]any{p.Intn(3)}, ofSession(p)...) },
		"ProfileStore.SessionLedger":      func(p picker) []any { return []any{p.Intn(3), p.ledgerQuery()} },
		"ProfileStore.SessionLedgerEntry": func(p picker) []any { return []any{p.Intn(3), p.ledgerSession()} },
		"ProfileStore.ClosedSessionsNamed": func(p picker) []any {
			return []any{p.Intn(3), madeUpCalls["ClosedSessionsNamed"](p)[0], p.limit()}
		},
		"ProfileStore.SetDesktopOrder": func(p picker) []any {
			return []any{p.Intn(3), []string{p.one("still-1", "still-2", p.desktop()), "still-3", p.one("still-1", "still-2")}}
		},
		// One path only: whether two calls are in one second would order the answers.
		"ProfileStore.UpsertRecentLocation": func(p picker) []any { return []any{p.Intn(3), p.one("box", "box", ""), "/seen", p.one("", "/r")} },
	})
	for op, of := range map[string]string{
		"OpenSessionHolding": "OpenSessionHolding", "OpenSessionHoldingOnHost": "OpenSessionHoldingOnHost", "OpenSessionHoldingOutside": "OpenSessionHoldingOutside",
		"ListSessions": "ListForProfile", "StartedConversationDirectories": "StartedConversationDirectories", "StartedRepositoryOrigins": "StartedRepositoryOrigins",
		"GetRecentFiles": "GetRecentFiles", "DeleteFileActivity": "DeleteFileActivity", "GetRecentLocations": "GetRecentLocations",
		"Arrangement": "ProfileArrangement", "ArrangementSeq": "ProfileArrangementSeq", "HomeDesktop": "HomeDesktop", "ResetHomeDesktop": "ResetHomeDesktop",
		"CreateDesktop": "CreateDesktop", "SetCurrentDesktop": "SetCurrentDesktop", "LaunchDesktopItems": "LaunchDesktopItems",
		"Setting": "ProfileSetting", "SetSetting": "SetProfileSetting", "SetSettings": "SetProfileSettings",
		"AttnDocSidecar": "AttnDocSidecar", "SaveAttnDocSidecar": "SaveAttnDocSidecar", "AppendAttnDocSidecarOp": "AppendAttnDocSidecarOp", "AttnDocSidecarOpsSince": "AttnDocSidecarOpsSince", "FindAttnDocSidecarOpByID": "FindAttnDocSidecarOpByID", "DeleteAttnDocSidecar": "DeleteAttnDocSidecar",
	} {
		madeUpCalls["ProfileStore."+op] = asOneOfTheLast(of, true)
	}
	for op, of := range map[string]string{
		"UpdateSessionLabel": "UpdateSessionLabel", "SetSessionPriority": "SetSessionPriority", "SetSessionContextWindowCap": "SetSessionContextWindowCap", "SetSessionRouting": "SetSessionRouting",
		"SessionFocusTimes": "SessionFocusTimes", "RecordSessionFocus": "RecordSessionFocus", "SessionPlacement": "SessionPlacement",
		"GetSessionExitScreen": "GetSessionExitScreen", "GetSessionExit": "GetSessionExit", "GetSessionActivity": "GetSessionActivity", "GetSessionConversation": "GetSessionConversation",
		"RecordFileActivity": "RecordFileActivity", "CatchUpFileActivity": "CatchUpFileActivity", "SavedCheckouts": "SavedCheckouts", "SavedCheckoutsFor": "SavedCheckoutsFor",
		"GetDesktop": "GetDesktop", "RenameDesktop": "RenameDesktop", "ReorderDesktop": "ReorderDesktop", "CloseDesktop": "CloseDesktop", "EditDesktopArrangement": "EditDesktopArrangement",
		"SetActiveTile": "SetActivePane", "ShowTile": "ShowLeaf", "ShowSession": "ShowSession", "RemoveTile": "RemoveLeaf",
		"SetDesktopWantedWidth": "SetDesktopWantedWidth", "SetDesktopAccordion": "SetDesktopAccordion", "SetDesktopNarrowestCols": "SetDesktopNarrowestCols", "SetDesktopSplitRatio": "SetDesktopSplitRatio",
		"PopOutTile": "PopOutLeaf", "BringBackTile": "BringBackLeaf", "MoveTileInStack": "MoveLeafInStack", "MoveTile": "MoveLeaf", "MoveTileGroup": "MoveLeafGroup",
		"LaunchDesktopItem": "LaunchDesktopItem", "LaunchDesktopChoices": "LaunchDesktopChoices", "SetLaunchDesktop": "SetLaunchDesktop",
	} {
		madeUpCalls["ProfileStore."+op] = asOneOfTheLast(of, false)
	}
}
