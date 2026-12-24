package rustvalues

import (
	"slices"
	"testing"

	"github.com/victorarias/attn/internal/sessionref"
	"github.com/victorarias/attn/internal/storeplay"
)

const (
	thisMachine = "00000000-0000-0000-0000-000000000000"
	aRef        = "0a1b2c3d-1111-4222-8333-444455556666"
	aNearRef    = "0a1b2c3e-1111-4222-8333-444455556666"
)

var (
	// ledgerSeeds hold sessions of equal times, of a member, of a command and of a shell, and rows of what goes with a session.
	ledgerSeeds = inHome(anOutpost, aSessionsProfiles,
		`INSERT INTO sessions (id, user_label, directory, agent, kind, profile_id, host, created_at, closed_at, closed_by, close_reason, resume_session_id, priority, member_key, command_terminal) VALUES
			('live-1', '', '/srv/app <1>', 'claude', 'terminal', 'profile-work', '`+thisMachine+`', '2025-01-05T00:00:00Z', '', '', '', 'c-1', 1, '', 0),
			('live-2', 'Two', '/srv', 'codex', 'chat', 'profile-work', 'box', '2025-01-05T00:00:00Z', '', '', '', '', 0, 'ada', 0),
			('shell', '', '/srv', 'shell', 'terminal', 'profile-work', '`+thisMachine+`', '2025-01-04T00:00:00Z', '', '', '', '', 0, '', 0),
			('nowhere', '', '/', 'claude', 'terminal', '', '`+thisMachine+`', '2025-01-03T00:00:00Z', '', '', '', '', 0, '', 0),
			('command', 'Hidden', '/srv', 'shell', 'terminal', 'profile-work', 'box', '2025-01-06T00:00:00Z', '', '', '', '', 0, '', 1),
			('closed-1', 'One', '/srv', 'claude', 'terminal', 'profile-work', 'box', '', '2025-01-05T00:00:00Z', 'session:live-1', 'done <1>', 'c-1', 0, '', 0),
			('closed-2', '', '/srv/two', 'claude', 'terminal', 'profile-gone', 'box', '', '2025-01-05T00:00:00.5Z', 'user', '', 'c-3', 0, '', 0),
			('closed-3', 'Three', '/srv', 'claude', 'terminal', 'profile-work', 'box', '', '2025-01-05T00:00:00Z', 'member:ada', 'handed off', '', 0, 'ada', 0),
			('closed-4', 'Four', '/srv', 'claude', 'terminal', 'profile-work', 'box', '', '2025-01-02T00:00:00Z', '', 'not told', '', 0, 'ada', 0),
			('closed-shell', 'Shell', '/srv', 'shell', 'terminal', 'profile-work', 'box', '', '2025-01-02T00:00:00Z', 'attn', '', '', 0, '', 0),
			('`+aRef+`', 'Named', '/srv', 'claude', 'terminal', 'profile-work', 'box', '', '2025-01-02T00:00:00Z', 'supervisor', '', '', 0, '', 0),
			('`+aNearRef+`', 'Near', '/srv', 'claude', 'terminal', 'profile-gone', 'box', '', '2025-01-02T00:00:00Z', 'attn', '', '', 0, '', 0)`,
		`INSERT INTO session_runtime (session_id, state, last_seen, branch, is_worktree, main_repo, repository, harness_title, turn_snoozed_until, live) VALUES
			('live-1', 'working', '2025-01-05T00:00:00Z', 'main', 1, '/srv/main', 'app', 'A title', '2999-03-01T00:00:00.500000000Z', 1), ('live-2', 'idle', '2025-01-05T00:00:00Z', '', 0, NULL, 'tool', '', '2025-03-01T00:00:00Z', 0),
			('closed-1', 'idle', '2025-01-01T00:00:00Z', NULL, 0, '', 'app', '', '2999-03-01T00:00:00Z', 1), ('closed-2', 'idle', '2025-01-01T00:00:00Z', 'x', 0, NULL, 'app', 'Titled', '', 0)`,
		`INSERT INTO crew_members (member_key, profile_id, name, latest_session) VALUES ('ada', 'profile-work', 'Ada', 'closed-3')`,
		`INSERT INTO kept_conversation_pins VALUES ('claude', 'c-3', 'closed-2', '2025-01-06T00:00:00Z')`)
	// ledgerCopies hold one that the home has too, and one at the moment of two of the home's.
	ledgerCopies = []made{
		copiedSession("copy-1", 1, made{"profile_id": "profile-work", "created_at": "2025-01-05T00:00:00Z", "member_key": "ada", "launch_intent": `{"model":"m"}`, "resume_session_id": "c-3"}),
		copiedSession("copy-2", 1, made{"profile_id": "profile-far", "closed_at": "2025-01-07T00:00:00Z", "closed_by": "session:far", "close_reason": "over"}),
		copiedSession("copy-3", 1, made{"profile_id": "", "closed_at": "2025-01-05T00:00:00Z", "member_key": "ada", "closed_by": "user"}),
		copiedSession("live-1", 1, made{"profile_id": "profile-work", "user_label": "A copy of live-1", "created_at": "2025-01-09T00:00:00Z"}),
	}
	// goingSeeds put rows of each kind beside sessions that close or go.
	goingSeeds = slices.Concat(aWorkProfile, inHome(
		`UPDATE sessions SET resume_session_id = ' c-1 ' WHERE id IN ('one', 'gone')`, `UPDATE sessions SET resume_session_id = 'c-2', host = 'box' WHERE id IN ('two', 'loose')`, `UPDATE sessions SET agent = 'codex' WHERE id = 'loose'`,
		`INSERT INTO session_runtime (session_id, live, turn_opened_at, turn_settled_at, session_cost_json) VALUES ('one', 1, '2025-01-01T00:00:00.000000000Z', '', '{"initialized":true,"sources":{"main":{"root":true,"initialized":true,"observations":{"m-1":{"observation_id":"m-1","model":"a","usage":{"input_tokens":3}}},"finalized":["m-0"]}}}'), ('loose', 1, '', '', 'x{'), ('gone', 1, '', '', '')`,
		`INSERT INTO asks (id, session_id, address, subject, markdown, base_dir, created_at, host, answered_at) VALUES ('to-one', 'here', 'session:one', '', '', '', '', 'box', ''), ('open', 'one', 'user', '', '', '', '', 'box', ''), ('answered', 'one', 'user', '', '', '', '', 'box', '2025-01-01T00:00:00Z'),
			('of-two', 'two', 'user', '', '', '', '', 'box', '2025-01-01T00:00:00Z'), ('to-two', 'here', 'session:two', '', '', '', '', 'box', '2025-01-01T00:00:00Z')`,
		`INSERT INTO bots (id, profile_id, name, folder, session_id, created_at) VALUES ('bot', 'profile-work', 'Bot', '/srv', 'one', ''), ('other-bot', 'profile-work', 'Other', '/srv', 'here', '')`,
		`INSERT INTO bot_versions (bot_id, what, version, title, text, saved_at) VALUES ('bot', 'instructions', 1, '', '', ''), ('other-bot', 'instructions', 1, '', '', '')`,
		`INSERT INTO approval_rules VALUES ('session-rule', 'profile-work', 'Bash', 'ls', 'session', 'one', ''), ('lasting-rule', 'profile-work', 'Bash', 'ls', 'always', 'one', ''), ('other-rule', 'profile-work', 'Bash', 'ls', 'session', 'two', '')`,
		`INSERT INTO phone_push_bells (profile_id, device_id, session_id, level) VALUES ('profile-work', 'phone', 'one', ''), ('profile-work', 'phone', 'two', '')`,
		`INSERT INTO inbox_doorbells (session_id) VALUES ('one'), ('two')`, `INSERT INTO session_focus VALUES ('one', ''), ('two', '')`, `INSERT INTO session_exit_screens (session_id, exited_at) VALUES ('one', ''), ('two', '')`, `INSERT INTO session_launches VALUES ('one', '{}', '[]', '', ''), ('two', '{}', '[]', '', '')`,
		`INSERT INTO session_pull_requests (session_id, pr_id, repository, number, url, created_at) VALUES ('one', 'x#1', 'x', 1, '', ''), ('one', 'x#2', 'x', 2, '', ''), ('one', 'x#3', 'x', 3, '', ''), ('two', 'x#1', 'x', 1, '', '')`,
		`INSERT INTO pull_request_watches (address, session_id, pr_id, mode, created_at) VALUES ('session:one', 'one', 'x#1', 'merge', ''), ('member:ada', 'one', 'x#2', 'merge', ''), ('session:two', 'one', 'x#3', 'merge', '')`))
	watchedSeeds = slices.Concat(ledgerSeeds, inHome(
		`INSERT INTO session_pull_requests (session_id, pr_id, repository, number, url, created_at, title, draft, state, ci_status, review_status, mergeable_state, head_sha, head_branch, status_fetched_at, last_activity_at, status_checked_at) VALUES
			('live-1', 'x#1', 'x', 1, 'https://x/1', '2025-01-01T00:00:00Z', 'A <title>', 1, 'open', 'success', 'approved', 'clean', 'abc', 'topic', '2025-01-02T00:00:00Z', '2025-01-02T00:00:00Z', '2025-01-02T00:00:00Z'),
			('live-2', 'x#1', 'x', 1, 'https://x/1', '2025-01-01T00:00:00Z', 'Newer', 0, 'open', '', '', '', '', '', '2025-01-02T00:00:00Z', '2025-01-03T00:00:00Z', ''),
			('live-1', 'x#2', 'x', 2, 'https://x/2', '2025-01-01T00:00:00Z', '', 0, 'merged', '', '', '', '', '', '', '', ''), ('live-1', 'x#3', 'x', 3, 'https://x/3', '2025-01-02T00:00:00Z', '', 0, 'closed', '', '', '', '', '', '', '', ''),
			('closed-1', 'x#4', 'x', 4, 'https://x/4', '2025-01-01T00:00:00Z', '', 0, 'open', '', '', '', '', '', '', '', ''), ('closed-1', 'x#5', 'x', 5, 'https://x/5', '2025-01-01T00:00:00Z', '', 0, 'open', '', '', '', '', '', '', '', ''),
			('nowhere', 'x#6', 'x', 6, 'https://x/6', '2025-01-01T00:00:00Z', '', 0, 'open', '', '', '', '', '', '', '', '')`,
		`INSERT INTO session_runtime (session_id, state) VALUES ('nowhere', 'recoverable')`,
		`INSERT INTO pull_request_watches (address, session_id, pr_id, mode, created_at) VALUES ('session:live-1', 'live-1', 'x#1', 'merge', ''), ('member:ada', 'live-2', 'x#1', 'merge', ''), ('member:ada', 'closed-1', 'x#4', 'merge', '')`,
		`INSERT INTO inbox_items (id, address, kind, source_id, created_at, notified_at, read_at) VALUES ('unread', 'member:ada', 'maintenance_prompt', 'x#1', '', '', ''), ('read', 'member:ada', 'maintenance_prompt', 'x#1', '', 'x', 'x'), ('of-another', 'session:live-1', 'maintenance_prompt', 'x#1', '', '', ''), ('of-none', 'member:ada', 'maintenance_prompt', 'x#9', '', '', ''), ('letter', 'member:ada', 'message', 'x#1', '', '', '')`))
)

func aPullRequest(session, id string) made {
	return made{"SessionID": session, "PRID": id, "Repository": "x <y>", "Number": 7, "URL": "https://x/7", "Title": "not stored", "State": "merged"}
}

func aStatus(state string) made {
	return made{"Title": "Now <" + state + ">", "Draft": true, "State": state, "CIStatus": "failure", "ReviewStatus": "changes_requested", "MergeableState": "dirty", "HeadSHA": "def", "HeadBranch": "é/topic"}
}

func TestTheStoresLedgerIsAsRustsTestsSay(t *testing.T) {
	do, at := storeplay.Do, sessionAt
	fact := func(name string) made { return made{"name": name, "subject": "live-1", "payload": `{"n":1}`} }
	ledger := func(query made) storeplay.Call { return do("SessionLedger", query) }
	also := func(seeds []storeplay.Seed, statements ...string) []storeplay.Seed {
		return slices.Concat(seeds, inHome(statements...))
	}
	runningCopy := saveBundle("copy-1", made{"Runtime": aRuntime(made{"LastSeen": "2025-01-05T00:00:00Z", "HarnessTitle": "Copied title"})})
	everywhere := []storeplay.Call{
		ledger(made{}), ledger(made{"Scope": "closed"}), ledger(made{"Scope": "all", "Facets": true}), ledger(made{"Scope": "a later one", "Limit": -1}), ledger(made{"Scope": "all", "Limit": 1000}), ledger(made{"Limit": 1001}),
		ledger(made{"Scope": "all", "Limit": 2}), ledger(made{"Scope": "all", "Limit": 2, "Before": "live-2"}), ledger(made{"Scope": "all", "Limit": 3, "Before": " live-1 ", "Facets": true}), ledger(made{"Scope": "all", "Limit": 3, "Before": "closed-3"}), ledger(made{"Scope": "all", "Limit": 3, "Before": "copy-1"}), ledger(made{"Scope": "closed", "Before": "command"}),
		ledger(made{"Before": "no \"body\""}), ledger(made{"Before": "closed-2", "ProfileID": "profile-work"}), ledger(made{"Before": "copy-2", "ProfileID": "profile-far", "Scope": "all"}),
		ledger(made{"Scope": "all", "ProfileID": " profile-work ", "Facets": true}), ledger(made{"Scope": "all", "ProfileID": "profile-far", "Facets": true}), ledger(made{"Scope": "all", "Repository": " app ", "Facets": true}), ledger(made{"Scope": "all", "Repository": "nothing", "Facets": true}),
		ledger(made{"Scope": "all", "Since": "2025-01-05T02:00:00+02:00", "Facets": true}), ledger(made{"Scope": "all", "Until": "2025-01-05T00:00:00Z", "Facets": true}), ledger(made{"Scope": "closed", "Since": "2025-01-02T00:00:00Z", "Until": "2025-01-05T00:00:00.5Z", "ProfileID": "profile-work", "Limit": 1, "Facets": true}),
		do("SessionDirectoryUses"), do("SessionClaims"),
	}
	for _, id := range []string{"live-1", "live-2", "shell", "nowhere", "command", "closed-1", "closed-2", "closed-3", "closed-4", "closed-shell", "copy-1", "copy-2", "nobody"} {
		everywhere = append(everywhere, do("SessionLedgerEntry", id), do("SessionClosed", id))
	}
	for _, ref := range []string{"closed", "closed-1", aRef, "0a1b2c3", "0a", sessionref.Short(aRef), "ag-nothing", "live", "copy-2", ""} {
		everywhere = append(everywhere, do("ClosedSessionsNamed", ref, "", 9))
	}
	everywhere = append(everywhere, do("ClosedSessionsNamed", "closed", "profile-work", 2), do("ClosedSessionsNamed", "0a", "profile-gone", 2), do("ClosedSessionsNamed", "closed", "", 0))
	close := func(id string, closed made, more ...any) storeplay.Call {
		return do("CloseSession", append([]any{id, closed, at("30.5")}, more...)...)
	}
	declared := func(id int, collection string, fields ...made) made {
		return declaration("test/space", collection, "doc_1", nil, fields...)
	}
	notes := declared(1, "notes", field("title", "string"), field("n", "number"))

	matchesScenes(t, "ledger",
		aScene(t, "the ledger of a home", ledgerSeeds, everywhere...),
		aScene(t, "the ledger of a home with copies", ledgerSeeds, slices.Concat([]storeplay.Call{do("ApplyCopy", "home-1", ledgerCopies), runningCopy}, everywhere)...),
		aScene(t, "the ledger of copies alone", inHome(anOutpost), slices.Concat([]storeplay.Call{ledger(made{"Facets": true}), do("SessionDirectoryUses"), do("SessionClaims"), do("ApplyCopy", "home-1", ledgerCopies), runningCopy}, everywhere)...),
		aScene(t, "a session that nobody can read who closed", also(ledgerSeeds, `UPDATE sessions SET closed_by = 'nonsense' WHERE id = 'closed-1'`),
			do("SessionLedgerEntry", "closed-1"), do("SessionLedgerEntry", "closed-2"), ledger(made{}), do("ClosedSessionsNamed", "closed-2", "", 9), do("SessionClosed", "closed-1")),
		aScene(t, "claims of sessions", also(ledgerSeeds, `UPDATE sessions SET launch_intent = '{"model":"m"}' WHERE id = 'live-1'`, `UPDATE sessions SET launch_intent = 'x{' WHERE id = 'live-2'`, `UPDATE sessions SET launch_intent = '{"model":1}' WHERE id = 'shell'`, `UPDATE sessions SET launch_intent = 'null' WHERE id = 'nowhere'`, `INSERT INTO session_launches VALUES ('live-1', '{}', '[]', '', '')`,
			`INSERT INTO delegation_operations (request_id, operation_id, request_json, state, progress, session_id, created_at, updated_at) VALUES ('1', '1', '', 'accepted', '', 'live-1', '', ''), ('2', '2', '', 'preparing', '', 'being-prepared', '', ''), ('3', '3', '', 'accepted', '', 'reserved', '', ''), ('4', '4', '', 'launched', '', 'not-reserved', '', ''), ('5', '5', '', 'accepted', '', '', '', ''), ('6', '6', '', 'accepted', '', 'copy-1', '', ''), ('7', '7', '', 'accepted', '', 'closed-1', '', '')`),
			do("SessionClaims"), do("ApplyCopy", "home-1", ledgerCopies), runningCopy, do("SessionClaims")),
		aScene(t, "closing sessions", goingSeeds, do("OnTerminalBindings", nil), do("OnEmptyDesktop", nil),
			do("ApplySessionCostSnapshot", "one", aCost(5, false)["Checkpoint"], false), close("one", made{"By": "session:here", "Reason": " done ", "FallbackLabel": "not a shell", "BotRemoved": "bot.removed"}, "ask.closed"), do("SessionLedgerEntry", "one"), do("SessionCost", "one"), do("SessionClosed", "one"), do("Get", "one"),
			close("one", made{"By": "attn"}, "ask.closed"), close("nobody", made{}), close("two", made{}), do("SessionLedgerEntry", "two"), close("three", made{"By": "member:ada", "Reason": "  "}), close("shell", made{"By": "supervisor", "FallbackLabel": "srv <1>"}), do("SessionLedgerEntry", "shell"), do("GetDesktop", desktop1), do("GetDesktop", desktop2)),
		aScene(t, "sessions that do not close", goingSeeds, close("loose", made{"By": "user"}, "ask.closed"), do("SessionClosed", "loose"), do("ApplyCopy", "home-1", ledgerCopies), runningCopy, close("copy-1", made{}), do("SessionClosed", "copy-1"), do("Home.Fence"), close("one", made{}), do("ReopenSession", "gone"), do("Remove", "one"), do("SessionClosed", "one"), do("Get", "one")),
		aScene(t, "a pane that stays when its session closes", also(goingSeeds, `UPDATE desktops SET tree_json = '{"type":"pane","pane_id":"other"}' WHERE id = 'profile-work/desktop_2'`), do("OnTerminalBindings", nil),
			close("three", made{}), do("SessionClosed", "three"), do("Remove", "three")),
		aScene(t, "an unsaved cost of a session that closes", goingSeeds, do("ApplySessionCostSnapshot", "two", aCost(1, true)["Checkpoint"], true), do("ApplySessionCostSnapshot", "two", aCost(2, false)["Checkpoint"], false), do("Rows", "home.session_runtime"), close("two", made{}), do("SessionCost", "two"),
			do("SessionCostCheckpoint", "one"), close("one", made{}), do("SessionCostCheckpoint", "one")),
		aScene(t, "when each directory was last used", also(ledgerSeeds, `UPDATE sessions SET activity_at = '2025-03-01T00:00:00.000000000Z' WHERE id = 'live-1'`),
			do("SessionDirectoryUses"), do("ApplyCopy", "home-1", []made{copiedSession("copy-1", 1, made{"profile_id": "profile-work", "directory": "/srv", "created_at": "2025-04-01T00:00:00Z"}), copiedSession("copy-2", 1, made{"profile_id": "profile-gone", "directory": "/srv/two", "created_at": "2024-01-01T00:00:00Z"})}), do("SessionDirectoryUses")),
		aScene(t, "reopening sessions", also(ledgerSeeds, `INSERT INTO sessions (id, user_label, directory, agent, profile_id, host, closed_at) VALUES ('of-none', '', '/', 'claude', '', 'box', 'x'), ('of-nobody', '', '/', 'claude', 'no "profile"', 'box', 'x')`),
			do("ReopenSession", "closed-1"), do("SessionLedgerEntry", "closed-1"), do("Get", "closed-1"), do("ReopenSession", "closed-1"), do("ReopenSession", "closed-2"), do("ReopenSession", "of-none"), do("ReopenSession", "of-nobody"), do("ReopenSession", "nobody"), do("ReopenSession", "live-1"),
			close("closed-1", made{"By": "user"}), do("ReopenSession", "closed-1"), do("SessionLedgerEntry", "closed-1")),
		aScene(t, "removing sessions", goingSeeds, do("OnTerminalBindings", nil), do("OnEmptyDesktop", nil), do("SessionCost", "one"), do("Remove", "one", "ask.closed"), do("Get", "one"), do("SessionCost", "one"), do("SessionLedgerEntry", "one"), do("Remove", "one", "ask.closed"), do("Remove", "two"), do("Remove", "three"), do("Remove", "gone"),
			do("ApplyCopy", "home-1", ledgerCopies), runningCopy, do("Remove", "copy-1", "ask.closed"), do("Get", "copy-1")),
		aScene(t, "pull requests of sessions", also(watchedSeeds,
			`INSERT INTO document_collections (id, namespace, collection, fields_json, text_json, updated_at) VALUES (1, 'test/space', 'notes', '[{"name":"title","type":"string"},{"name":"n","type":"number"}]', '[]', '')`,
			`CREATE TABLE doc_1 (id TEXT NOT NULL PRIMARY KEY, body TEXT NOT NULL, rev INTEGER NOT NULL DEFAULT 1, created_at TEXT NOT NULL, updated_at TEXT NOT NULL, "f_title" TEXT GENERATED ALWAYS AS (json_extract(body, '$.title')) VIRTUAL, "f_n" NUMERIC GENERATED ALWAYS AS (json_extract(body, '$.n')) VIRTUAL) WITHOUT ROWID`,
			`INSERT INTO doc_1 VALUES ('a', '{"title":"x#4"}', 1, '', ''), ('b', '{"title":"x#2"}', 1, '', '')`),
			do("ListSessionPullRequests", "live-1"), do("ListSessionPullRequests", "nobody"), do("SessionPullRequestsOf", []string{"live-1", "live-2", "nobody"}), do("SessionPullRequestsOf", []string{}), do("OpenSessionPullRequests"),
			do("OpenSessionPullRequestsReferencedBy", notes, "title"), do("OpenSessionPullRequestsReferencedBy", notes, "n"), do("OpenSessionPullRequestsReferencedBy", notes, "no \"field\""),
			do("SessionPullRequestByID", "x#1"), do("SessionPullRequestByID", "nothing"),
			do("RecordSessionPullRequest", aPullRequest("live-1", "x#7"), at("01.5")), do("RecordSessionPullRequest", aPullRequest("live-1", "x#7"), at("02")), do("RecordSessionPullRequest", aPullRequest("live-1", "x#8"), at("03"), fact("recorded"), fact("again")), do("RecordSessionPullRequest", aPullRequest("live-1", "x#8"), at("04"), fact("recorded")), do("ListSessionPullRequests", "live-1"),
			do("UpdateSessionPullRequestStatus", "x#7", aStatus("open"), at("05.25")), do("SessionPullRequestByID", "x#7"), do("UpdateSessionPullRequestStatus", "nothing", aStatus("open"), at("05")), do("UpdateSessionPullRequestStatus", "x#6", aStatus("merged"), at("05")),
			do("MarkSessionPullRequestChecked", "x#7", at("06")), do("MarkSessionPullRequestChecked", "nothing", at("06")), do("TouchSessionPullRequestActivity", "x#7", at("07.5")), do("SessionPullRequestByID", "x#7"),
			do("UpdateUnwatchedSessionPullRequestStatus", "x#1", aStatus("closed"), at("08")), do("UpdateUnwatchedSessionPullRequestStatus", "x#5", aStatus("closed"), at("08")), do("OpenSessionPullRequests")),
		aScene(t, "forgetting pull requests", watchedSeeds,
			do("ForgetSessionPullRequest", "nobody", "member:ada", "x#9"), do("Rows", "home.inbox_items"), do("ForgetSessionPullRequest", "live-1", "member:ada", "x#1"), do("ListSessionPullRequests", "live-1"), do("ForgetSessionPullRequest", "live-1", "session:live-1", "x#1"), do("ForgetSessionPullRequest", "live-1", "session:live-1", "x#1"),
			do("ForgetSessionPullRequest", "live-1", "session:live-1", "x#2"), do("ForgetSessionPullRequest", "live-1", "seed:s-1", "x#3"), do("ForgetSessionPullRequest", "nobody", "member:ada", "x#4"), do("OpenSessionPullRequests")),
		aScene(t, "pull requests of a fenced home", watchedSeeds, do("Home.Fence"),
			do("RecordSessionPullRequest", aPullRequest("live-1", "x#7"), at("01")), do("RecordSessionPullRequest", aPullRequest("live-1", "x#7"), at("01"), fact("recorded")), do("UpdateSessionPullRequestStatus", "x#1", aStatus("open"), at("01")), do("UpdateUnwatchedSessionPullRequestStatus", "x#5", aStatus("open"), at("01")),
			do("MarkSessionPullRequestChecked", "x#1", at("01")), do("TouchSessionPullRequestActivity", "x#1", at("01")), do("ForgetSessionPullRequest", "live-1", "session:live-1", "x#1"), do("OpenSessionPullRequests")))
}
