package enginecompare_test

import (
	"maps"

	"github.com/victorarias/attn/internal/storeplay"
)

const noTime = "0001-01-01T00:00:00Z"

// timeOrNone is a time in a struct, where the text of none is the zero time.
func (p picker) timeOrNone() string {
	if at := p.moment(); at != "" {
		return at
	}
	return noTime
}

func (p picker) agent() string { return p.one("claude", "codex", " Claude ", "shell", "claude", "") }

func (p picker) profile() string { return p.one("profile-work", "profile-work", "profile-gone", "") }

func (p picker) native() string { return p.one("c-1", " c-1 ", "c-2", "c-3", "") }

func (p picker) run() string { return p.one("run-1", " run-2 ", "") }

func (p picker) seq() uint64 {
	if p.Intn(50) == 0 {
		return 1 << 63
	}
	return uint64(p.Intn(100))
}

func (p picker) driver() map[string]any {
	return map[string]any{"Route": p.text(), "TerminalID": "t", "PluginName": p.one("plugin", " other ", ""), "RunID": p.run(), "Seq": p.seq()}
}

func (p picker) newSession() map[string]any {
	return map[string]any{"id": p.session(), "label": "not stored", "directory": p.one("/srv", "/srv/app", "/"), "agent": p.agent(), "kind": p.one("", "chat", "terminal"), "profile_id": p.profile(), "host": p.one("", "box"),
		"parent_session_id": p.one("", "here"), "priority": p.flip(), "context_window_cap": p.Intn(3) * 1000, "command_terminal": p.flip()}
}

func (p picker) launchIntent() map[string]any {
	intent := map[string]any{"yolo_mode": p.flip(), "approval_route": p.one("", "auto"), "executable": p.text(), "model": p.text(), "effort": p.one("", "high"), "asks": p.flip(), "agent_tools": p.flip(), "vent": p.flip(), "tool_vents": p.flip()}
	if p.flip() {
		intent["command"] = map[string]any{"argv": []string{"ssh", p.text()}, "outpost_id": p.one("", "box")}
	}
	if p.flip() {
		intent["experimental"] = []string{p.text()}
	}
	if p.flip() {
		intent["unattended_launch"] = map[string]any{"driver": p.one("claude", "codex"), "model": p.text(), "advisor": p.text()}
	}
	return intent
}

func (p picker) launchStep() any {
	step := map[string]any{"kind": p.one("repository", "worktree"), "label": p.text(), "state": p.one("pending", "running", "done", "failed"), "error": p.text()}
	if p.flip() {
		step["started_at"] = p.at()
	}
	return step
}

func (p picker) runtime() map[string]any {
	return map[string]any{"Live": p.flip(), "State": p.one("idle", "working", "waiting_input"), "Since": p.timeOrNone(), "Updated": p.timeOrNone(), "LastModelRequestAt": p.timeOrNone(), "LastSeen": p.timeOrNone(), "JudgedThrough": p.timeOrNone(),
		"Turn":   map[string]any{"OpenedAt": p.timeOrNone(), "SettledAt": p.timeOrNone(), "SnoozedUntil": p.timeOrNone(), "AgentAt": p.timeOrNone(), "RequestedAt": p.timeOrNone(), "CaptureAt": p.timeOrNone()},
		"Driver": p.driver(), "DriverMetadata": p.text(), "DriverTranscript": p.text(), "HarnessTitle": p.text(), "PullRequests": p.text(), "ConversationNativeID": p.native(), "ConversationTranscriptPath": p.text(), "ServerCompletion": p.Intn(9), "Background": p.text(), "NotificationStop": p.flip(),
		"Branch": map[string]any{"Branch": p.text(), "IsWorktree": p.flip(), "MainRepo": p.one("", "/srv"), "Repository": p.text(), "Origin": p.one("", "git@x:a", "git@x:b")}}
}

func (p picker) runtimeBundle() map[string]any {
	bundle := map[string]any{}
	if p.Intn(4) > 0 {
		bundle["Runtime"] = p.runtime()
	}
	if p.flip() {
		bundle["Cost"] = map[string]any{"Checkpoint": p.checkpoint(), "Durable": p.flip()}
	}
	if p.Intn(4) == 0 {
		bundle["ExitScreen"] = map[string]any{"Screen": map[string]any{"SessionID": p.one("", "here"), "Text": p.text(), "Cols": p.Intn(90), "Rows": p.Intn(90), "ExitCode": p.Intn(3), "ExitSignal": p.one("", "SIGTERM")}, "At": p.at()}
	}
	if p.Intn(3) == 0 {
		bundle["FileReports"] = p.text()
	}
	return bundle
}

func (p picker) keptConversation() map[string]any {
	return map[string]any{"ResumeID": p.native(), "Agent": p.one("claude", "codex"), "SourcePath": p.text(), "Bytes": p.Intn(99), "StoredBytes": p.Intn(99), "CopiedAt": p.timeOrNone(), "ReleasedAt": p.timeOrNone(), "DeletedAt": p.timeOrNone(), "DeletedBy": p.text()}
}

func init() {
	ofSession := func(p picker) []any { return []any{p.session()} }
	ofProfile := func(p picker) []any { return []any{p.profile()} }
	sessionAt := func(p picker) []any { return []any{p.session(), p.at()} }
	sessionConversation := func(p picker) []any { return []any{p.session(), p.native(), p.one("/t/1", "/t/2", "")} }
	ofKept := func(p picker) []any { return []any{p.one("claude", "codex"), p.native()} }
	keptAt := func(p picker) []any { return append(ofKept(p), p.at()) }
	add := func(p picker) []any { return []any{p.newSession(), p.text()} }
	maps.Copy(madeUpCalls, map[string]func(p picker) []any{
		"AddChecked":               add,
		"AddCheckedUnlessTeardown": add,
		"AddWithLaunchUnlessTeardown": func(p picker) []any {
			launch := map[string]any{"request": map[string]any{"text": p.text()}, "steps": p.some(3, p.launchStep)}
			return append([]any{p.newSession(), p.text(), launch}, p.facts()...)
		},
		"Get":                            ofSession,
		"List":                           func(p picker) []any { return []any{p.one("", "idle", "working")} },
		"ListForProfile":                 func(p picker) []any { return []any{p.profile(), p.one("", "idle", "working")} },
		"SessionLabels":                  ofSession,
		"StartedConversationDirectories": ofProfile,
		"StartedRepositoryOrigins":       ofProfile,
		"HasSessionInDirectory":          func(p picker) []any { return []any{p.one("/srv", "/srv/app", "/nowhere")} },
		"UpdateSessionLabel":             func(p picker) []any { return append([]any{p.session(), p.text()}, p.facts()...) },
		"SetSessionAgent": func(p picker) []any {
			to := map[string]any{"Agent": p.one("claude", "codex"), "Model": p.text(), "Effort": p.text(), "AgentTools": p.flip()}
			return append([]any{p.session(), to}, p.facts()...)
		},
		"SetLaunchIntent":                         func(p picker) []any { return []any{p.session(), p.launchIntent()} },
		"LaunchIntent":                            ofSession,
		"SetSessionRouting":                       func(p picker) []any { return []any{p.session(), p.text()} },
		"SessionRoutings":                         nothing,
		"SetSessionContextWindowCap":              func(p picker) []any { return []any{p.session(), p.Intn(4) * 1000} },
		"RecordSessionFocus":                      sessionAt,
		"SessionFocusTimes":                       nothing,
		"GetAgentMetadata":                        ofSession,
		"GetAgentDriverTranscriptPath":            ofSession,
		"GetAgentDriverRun":                       ofSession,
		"ListAgentDriverRuns":                     func(p picker) []any { return []any{p.one("plugin", " other", "")} },
		"ListPluginDriverRuns":                    nothing,
		"MarkSessionIntentionalClose":             sessionAt,
		"SessionCloseIntentional":                 ofSession,
		"SessionCloseIntentionalChecked":          ofSession,
		"PrepareSessionTeardown":                  func(p picker) []any { return []any{p.session(), p.one("t-1", "t-2", ""), p.driver(), p.at()} },
		"PrepareExistingSessionTeardown":          sessionAt,
		"SessionTeardownIntentIDs":                nothing,
		"ClaimSessionTeardownDriverRun":           func(p picker) []any { return []any{p.session(), p.run()} },
		"CancelSessionTeardown":                   ofSession,
		"ClearSessionIntentionalClose":            ofSession,
		"GetSessionExitScreen":                    ofSession,
		"GetSessionExit":                          ofSession,
		"DeleteSessionExitScreenBefore":           sessionAt,
		"SetResumeSessionID":                      func(p picker) []any { return []any{p.session(), p.native()} },
		"GetResumeSessionID":                      ofSession,
		"GetSessionTranscriptPath":                ofSession,
		"TransitionSessionConversation":           sessionConversation,
		"ClaimSessionConversation":                sessionConversation,
		"TransitionSessionResumeID":               func(p picker) []any { return []any{p.session(), p.native()} },
		"GetSessionConversation":                  ofSession,
		"ConversationOwner":                       func(p picker) []any { return []any{p.session(), p.native()} },
		"SetSessionLaunchedAt":                    sessionAt,
		"SessionLaunchedAt":                       ofSession,
		"ConversationsOpenInManySessions":         nothing,
		"GetSessionActivity":                      ofSession,
		"UpdateSessionActivity":                   func(p picker) []any { return []any{p.session(), p.text(), p.moment(), p.text()} },
		"UpdateSessionActivityForConversation":    func(p picker) []any { return []any{p.session(), p.native(), p.text(), p.moment(), p.text()} },
		"SetSessionActivityCursor":                func(p picker) []any { return []any{p.session(), p.text()} },
		"SetSessionActivityCursorForConversation": func(p picker) []any { return []any{p.session(), p.native(), p.text()} },
		"KeptConversation":                        ofKept,
		"KeptConversations":                       nothing,
		"PutKeptConversation":                     func(p picker) []any { return []any{p.keptConversation()} },
		"ReleaseKeptConversation":                 keptAt,
		"RetainKeptConversation":                  ofKept,
		"TombstoneKeptConversation":               func(p picker) []any { return append(keptAt(p), p.text()) },
		"PinConversation":                         func(p picker) []any { return append(ofKept(p), p.session(), p.at()) },
		"UnpinConversation":                       ofKept,
		"ForgetKeptConversation":                  keptAt,
		"ConversationPins":                        nothing,
		"ConversationSessions":                    func(p picker) []any { return []any{p.one("", "c-1", "here", "gone")} },
		"SessionLaunch":                           ofSession,
		"SessionLaunches":                         nothing,
		"SetLaunchStep":                           func(p picker) []any { return append([]any{p.session(), p.Intn(4) - 1, p.launchStep()}, p.facts()...) },
		"SetLaunchRequest":                        func(p picker) []any { return []any{p.session(), map[string]any{"text": p.text()}} },
		"RemoveSessionLaunch":                     func(p picker) []any { return append([]any{p.session()}, p.facts()...) },
		"UnfinishedLaunches":                      nothing,
		"SaveSessionRuntimeBundle":                func(p picker) []any { return []any{p.session(), p.runtimeBundle(), p.plainEvents(), p.at(), nil} },
		"MarkSessionRecoverable":                  sessionAt,
		"SessionRuntimeRecords":                   ofSession,
		"HasSessionRuntime":                       ofSession,
		"SaveSessionPendingConversations":         func(p picker) []any { return []any{map[string]any{p.session(): p.text(), p.session(): p.text()}} },
		"PendingSessionConversations":             nothing,
	})
	madeUpStoreSeeds = append(madeUpStoreSeeds,
		storeplay.Seed{File: "home", SQL: `INSERT INTO profiles (id, name, created_at, deleted_at) VALUES ('profile-gone', 'Gone', '2025-01-01T00:00:00Z', '2025-01-02T00:00:00Z')`},
		storeplay.Seed{File: "home", SQL: `UPDATE sessions SET kind = 'chat', resume_session_id = 'c-1' WHERE id IN ('here2', 'there2', 'gone')`})
}
