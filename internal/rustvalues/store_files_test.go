package rustvalues

import (
	"fmt"
	"slices"
	"testing"

	"github.com/victorarias/attn/internal/storeplay"
)

const nobodysProfile = "profile-00000000-0000-0000-0000-000000000000"

func inMachine(statements ...string) []storeplay.Seed {
	var seeds []storeplay.Seed
	for _, statement := range statements {
		seeds = append(seeds, storeplay.Seed{File: "machine", SQL: statement})
	}
	return seeds
}

func aPR(host, repo string, number string, more made) made {
	pr := made{"id": host + ":" + repo + "#" + number, "host": host, "repo": repo, "number": number[0] - '0', "title": "One <1>", "url": "https://" + host + "/" + repo, "author": "me", "role": "author", "state": "waiting", "reason": "ready"}
	for name, value := range more {
		pr[name] = value
	}
	return pr
}

// secondsAgo is a moment before the call that reads it, in the machine's zone, for what depends on how old a row is.
func secondsAgo(seconds int) string {
	return fmt.Sprintf("strftime('%%Y-%%m-%%dT%%H:%%M:%%S+05:30', 'now', '+330 minutes', '-%d seconds')", seconds)
}

func TestTheStoresFilesAreAsRustsTestsSay(t *testing.T) {
	do := storeplay.Do
	const here = "00000000-0000-0000-0000-000000000000"
	at := func(second string) string { return "2025-01-01T00:00:" + second + "Z" }
	fact := made{"name": "worktree.changed", "subject": "/w/one", "payload": "{}"}
	worktree := func(path string, more made) made {
		made := made{"path": path, "branch": "b", "main_repo": "/r", "created_at": "2025-01-01T05:30:00+05:30", "origin": "attn"}
		for name, value := range more {
			made[name] = value
		}
		return made
	}
	observed := made{"Branch": "seen", "HeadSHA": "abc", "Detached": true, "Dirty": true, "DirtyFiles": 2, "Stashes": 3, "Unpushed": 4, "MergedSignal": "tree", "Prunable": true}
	observedActive := made{"Branch": "seen", "LastActivityAt": "2025-01-01T08:00:00+05:30"}

	saved := func(generation, path, branch string) made {
		return made{"Generation": generation, "MainRepo": "/r", "Path": path, "Branch": branch, "Ref": "refs/attn/" + generation, "Owner": "profile-work",
			"Plugins": made{"Known": true, "Plugins": []string{"p<1>"}},
			"Setup":   []made{{"plugin": "p", "setup": made{"text": "a <b>"}, "rebuildable": []made{{"path": "node_modules", "from": "package.json", "sha256": "0"}, {"path": "x"}}}, {"plugin": "q", "setup": nil}, {"plugin": "none"}}}
	}
	activity := func(host, path, source, session, when string) made {
		return made{"ProfileID": "profile-work", "Host": host, "Path": path, "Source": source, "SessionID": session, "At": when}
	}

	prs := inHome(
		`INSERT INTO prs (id, repo, number, title, url, role, state, reason, host) VALUES ('github.com:o/no-reason#7', 'o/no-reason', 7, '', '', 'author', 'waiting', NULL, 'github.com')`,
		`INSERT INTO pr_interactions (pr_id, last_seen_sha, last_seen_comment_count, last_seen_ci_status) VALUES
			('github.com:o/a#1', 'old', 9, ''), ('github.com:o/a#2', NULL, NULL, NULL), ('github.com:o/a#3', 'sha', 1, 'pending'), ('github.com:o/a#4', 'sha', 1, 'pending'), ('github.com:o/a#5', '', 1, 'success')`)
	everyPR := []storeplay.Call{
		do("AddPR", aPR("github.com", "o/a", "1", made{"head_sha": "new", "comment_count": 9})), do("AddPR", aPR("github.com", "o/a", "2", made{"comment_count": 1})),
		do("AddPR", aPR("github.com", "o/a", "3", made{"head_sha": "sha", "comment_count": 1, "ci_status": "success"})), do("AddPR", aPR("github.com", "o/a", "4", made{"role": "reviewer", "head_sha": "sha", "ci_status": "failure"})),
		do("AddPR", aPR("git.example.com", "o/a", "5", made{"mergeable": true, "mergeable_state": "clean", "review_status": "approved", "head_branch": "b", "merge_queue_state": "queued", "merge_queue_position": 0, "heat_state": "hot", "last_heat_activity_at": "2025-01-01T00:00:00Z", "details_fetched": true, "details_fetched_at": "2025-01-01T00:00:00Z", "muted": true, "approved_by_me": true, "state": "working"})),
		do("AddPR", made{"id": "o/old#8", "host": "", "repo": "", "number": 0, "title": "t", "url": "u", "author": "", "role": "author", "state": "waiting", "reason": ""}),
		do("AddPR", made{"id": "", "host": "", "repo": "o/named", "number": 9, "title": "t", "url": "u", "author": "", "role": "author", "state": "waiting", "reason": ""}),
	}
	list := []storeplay.Call{do("ListPRs", ""), do("ListPRs", "working")}

	spec := `{"api_version":"1","name":"n","trigger":{"type":"manual"},"prompt":"p","launch":{"agent":"claude","executable":"~/bin/claude"},"location":{"type":"path","path":"~/notes/a","repository_sources":{"default":{"type":"path","path":"/notes"},"overrides":{"o/\"b\"":{"type":"path","path":"/elsewhere"},"o/a":{"type":"path","path":"/notes/x"},"o/none":{"type":"clone"}}}}}`
	paths := inHome(
		`INSERT INTO document_collections (id, namespace, collection, fields_json, updated_at) VALUES (900, 'core/crew', 'members', '[]', '')`,
		`CREATE TABLE doc_900 (id TEXT PRIMARY KEY, body TEXT NOT NULL, rev INTEGER NOT NULL, created_at TEXT NOT NULL, updated_at TEXT NOT NULL)`,
		`INSERT INTO doc_900 VALUES ('keel', '{"id":"keel","home_dir":"~/notes","cwd":"","agent":"claude","awareness_dirs":["/notes/a","","~"]}', 1, '', ''), ('alder', '{"id":"alder","cwd":"/srv"}', 1, '', '')`,
		`INSERT INTO crew_members (member_key, profile_id, name) VALUES ('keel', 'profile-work', 'Keel')`,
		`INSERT INTO automation_definitions (id, name, enabled, revision, spec_json, created_at, updated_at, deleted_at, profile_id) VALUES (3, 'three', 1, 1, '`+spec+`', '', '', '', 'profile-work'), (4, 'gone', 1, 1, 'not json', '', '', '2025-01-01T00:00:00Z', ''), (5, 'empty', 1, 1, '{}', '', '', '', '')`,
		`INSERT INTO automation_definition_versions (definition_id, revision, spec_json, saved_at) VALUES (3, 1, '`+spec+`', ''), (3, 2, '{}', '')`)

	remaps := []made{{"from": "/home/me/notes", "to": "/Users/me/notes", "profiles": []string{"profile-work", nobodysProfile}}, {"from": "/notes", "to": "/n"}}
	moved := func(more made) made {
		made := made{"Home": here, "Target": "box", "HomeTransport": "ssh", "HomeDial": "me@old", "HomeHostKey": "key", "HomeDaemonID": "daemon", "Remaps": remaps, "TargetStream": "-moved", "HomeDir": "/home/me"}
		for name, value := range more {
			made[name] = value
		}
		return made
	}
	build := func(moved made, snapshot, home, mirror, out string) storeplay.Call {
		return do("BuildMovedHome", moved, "{folder}/"+snapshot, home, mirror, "{folder}/"+out, "")
	}
	aged := func(id string, number int, state string, seconds int) string {
		return fmt.Sprintf(`INSERT INTO prs (id, repo, number, title, url, role, state, reason, details_fetched, details_fetched_at, heat_state, last_heat_activity_at) VALUES ('%s', 'r', %d, '', '', 'author', 's', '', 1, %s, '%s', %s)`, id, number, secondsAgo(seconds), state, secondsAgo(seconds))
	}
	checked := func(id, role string, approved int, status string) []storeplay.Seed {
		return inHome(
			fmt.Sprintf(`INSERT INTO prs (id, repo, number, title, url, role, state, reason, ci_status, approved_by_me) VALUES ('%s', 'r', %s, '', '', '%s', 's', '', '%s', %d)`, id, id[len(id)-1:], role, status, approved),
			fmt.Sprintf(`INSERT INTO pr_interactions (pr_id, last_seen_sha, last_seen_comment_count, last_seen_ci_status) VALUES ('%s', '', 0, 'pending')`, id))
	}
	used := func(path, source string, score, seconds int) string {
		return fmt.Sprintf(`INSERT INTO file_activity (path, source, session_id, last_at, count, host, use_score, profile_id) VALUES ('%s', '%s', NULL, %s, 1, 'box', %d, 'profile-work')`, path, source, secondsAgo(seconds), score)
	}

	moving := slices.Concat(paths, inHome(anOutpost, `INSERT INTO profiles (id, name, current_desktop_id, last_used_at, created_at) VALUES ('profile-work', 'Work', '', '', '')`,
		`INSERT INTO sessions (id, user_label, directory, agent, profile_id, host, closed_at) VALUES ('here', 'Here', '/srv', 'claude', 'profile-work', '`+here+`', ''), ('there', 'There', '/srv', 'claude', 'profile-work', 'box', ''), ('gone', 'Gone', '/srv', 'claude', 'profile-work', 'box', '2025-01-01T00:00:00Z')`,
		`INSERT INTO session_runtime (session_id, state) VALUES ('here', 'idle'), ('there', 'idle'), ('gone', 'idle')`,
		`INSERT INTO terminal_bindings (terminal_id, session_id) VALUES ('t-here', 'here'), ('t-there', 'there'), ('t-gone', 'gone')`,
		`INSERT INTO approval_rules VALUES ('rule', 'profile-work', 'Bash', 'ls', 'always', 'there', '2025-01-01T00:00:00Z')`,
		`INSERT INTO notebook_folders (id, folder_key, root_path, created_at) VALUES ('n-1', 'k-1', '/notes', ''), ('n-2', 'k-2', '/other', '')`,
		`INSERT INTO analytics_builds VALUES (1, 'b1'), (2, 'b2')`,
		`INSERT INTO analytics_outbox (stream, seq, at, record, build_id, sent_at) VALUES ('s', 1, '2025-01-01T00:00:00Z', '{"stream":"s"}', 1, NULL), ('s', 2, '2025-01-01T00:00:00Z', '{"stream":"s"}', 2, '2025-01-01T00:00:00Z'), ('s', 3, '2025-01-01T00:00:00Z', '{"stream":"s"}', NULL, NULL)`,
		`INSERT INTO secrets (key, value) VALUES ('theme', 'not so secret')`),
		[]storeplay.Seed{{File: "old", SQL: `CREATE TABLE schema_migrations (version INTEGER PRIMARY KEY); INSERT INTO schema_migrations VALUES (3)`}})
	rowsOf := func(file string, tables ...string) []storeplay.Call {
		var calls []storeplay.Call
		for _, table := range tables {
			calls = append(calls, do("Rows", file+"."+table))
		}
		return calls
	}
	ofAMovedHome := []string{"machines", "sessions", "session_runtime", "outpost_outbox", "analytics_builds", "analytics_outbox", "notebook_folders", "profile_settings", "settings", "secrets", "doc_900", "automation_definitions", "automation_definition_versions"}

	matchesScenes(t, "files",
		aScene(t, "worktrees", inMachine(
			`INSERT INTO worktrees (path, branch, main_repo, created_at, setup_plugins) VALUES ('/w/bad', 'b', '/r', 'not a time', 'not json'), ('/w/null', 'b', '/r', 'not a time', 'null')`,
			`CREATE TRIGGER refused BEFORE INSERT ON worktrees WHEN NEW.branch = 'refused' BEGIN SELECT RAISE(ABORT, 'refused'); END`,
			`CREATE TRIGGER stays BEFORE DELETE ON worktrees WHEN OLD.path = '/w/null' BEGIN SELECT RAISE(ABORT, 'stays'); END`),
			do("AddWorktree", worktree("/w/one", made{"Setup": made{"Known": true}}), fact), do("AddWorktree", worktree("/w/two", made{"origin": "git", "Setup": made{"Known": true, "Plugins": []string{"p <1>", "q"}}})),
			do("AddWorktree", worktree("/w/one", made{"branch": "later", "origin": "git"}), fact, fact), do("AddWorktree", worktree("/w/refused", made{"branch": "refused"}), fact), do("AddWorktree", made{"path": "/w/zero", "main_repo": "/q"}),
			do("GetWorktree", "/w/one"), do("GetWorktree", "/w/bad"), do("GetWorktree", "/w/null"), do("GetWorktree", "/w/zero"), do("GetWorktree", "/nothing"), do("ListWorktreesByRepo", "/r"), do("ListWorktreesByRepo", "/nothing"), do("ListWorktrees"),
			do("SetWorktreePin", "/w/one", true, at("01.5")), do("SetWorktreePin", "/w/two", true, at("02")), do("SetWorktreePin", "/nothing", true, at("01")), do("SetWorktreePin", "/w/one", false, at("03")),
			do("ApplyWorktreeInventory", "/w/one", "of-git", "sha", true, true), do("RecordWorktreeRefreshError", "/w/one", "it failed"), do("GetWorktree", "/w/one"),
			do("RecordWorktreeObservation", "/w/one", observed, at("04")), do("RecordWorktreeObservation", "/w/two", observedActive, at("05")),
			do("SetWorktreeSweep", "/w/one", "scheduled", "soon", at("06")), do("SetWorktreeSweep", "/w/two", "kept_dirty", "it is dirty", ""), do("ListWorktrees"),
			do("RemoveWorktree", "/w/one", fact), do("RemoveWorktree", "/w/one"), do("RemoveWorktree", "/w/null", fact), do("ListWorktreesByRepo", "/r")),
		aScene(t, "repositories of worktrees", nil,
			do("MonitorWorktreeRepository", "/r2"), do("MonitorWorktreeRepository", "/r"), do("MonitorWorktreeRepository", "/r"), do("MonitoredWorktreeRepositories"),
			do("AddWorktree", worktree("/w/one", nil)), do("AddWorktree", worktree("/w/two", nil)), do("SetWorktreePin", "/w/one", true, at("01")), do("ForgetWorktreeRepository", "/r"), do("MonitoredWorktreeRepositories"), do("ListWorktrees"),
			do("AddWorktree", worktree("/w/one", made{"origin": "git"})), do("GetWorktree", "/w/one"), do("ForgetWorktreeRepository", "/r"), do("AddWorktree", worktree("/w/one", nil)), do("GetWorktree", "/w/one"),
			do("SetWorktreePin", "/w/one", true, at("02")), do("ForgetWorktreeRepository", "/r"), do("DiscardForgottenWorktreePins", "/r"), do("AddWorktree", worktree("/w/one", made{"origin": "git"})), do("GetWorktree", "/w/one")),
		aScene(t, "a worktree that is added again", nil,
			do("AddWorktree", worktree("/w/one", made{"origin": "git", "Setup": made{"Known": true, "Plugins": []string{"p", "q"}}})), do("AddWorktree", worktree("/w/one", made{"origin": "git"})), do("GetWorktree", "/w/one"), do("Rows", "machine.worktrees"),
			do("SetWorktreePin", "/w/one", true, at("01")), do("ForgetWorktreeRepository", "/r"), do("AddWorktree", worktree("/w/one", made{"origin": "git"})), do("GetWorktree", "/w/one"),
			do("SetWorktreePin", "/w/one", false, at("02")), do("ForgetWorktreeRepository", "/r"), do("AddWorktree", worktree("/w/one", made{"origin": "git"})), do("GetWorktree", "/w/one")),
		aScene(t, "the log of the sweep, and branches", inHome(
			`INSERT INTO session_pull_requests (session_id, pr_id, repository, number, url, created_at, state, head_sha, head_branch) VALUES ('s', 'p-1', 'o/a', 1, 'u1', '', 'merged', 'sha', 'one'), ('s', 'p-2', 'o/a', 2, 'u2', '', 'open', '', 'two'), ('s', 'p-3', 'o/a', 3, 'u3', '', 'merged', '', '')`),
			do("AppendWorktreeSweepLog", made{"id": "e-1", "path": "/w", "main_repo": "/r", "action": "removed"}, at("01.25")), do("AppendWorktreeSweepLog", made{"path": "/w2", "main_repo": "/q", "branch": "b", "action": "kept_dirty", "reason": "why", "at": "2025-01-01T00:00:09Z"}, at("02")),
			do("AppendWorktreeSweepLog", made{"id": "e-3", "path": "/w", "main_repo": "/r", "action": "removed"}, at("03")), do("AppendWorktreeSweepLog", made{"id": "e-3", "path": "/w3", "main_repo": "/r", "action": "removed"}, at("04.123456789")),
			do("WorktreeSweepLog", "", 10), do("WorktreeSweepLog", "/r", 1), do("WorktreeSweepLog", "/r", 0), do("WorktreeSweepLog", "/nothing", 5), do("WorktreeSweepLog", "", -1),
			do("SetRepoIntegrationBranch", "/r", "main", "remote", at("01")), do("SetRepoIntegrationBranch", "/r", "trunk", "user", at("02")), do("RepoIntegrationBranch", "/r"), do("RepoIntegrationBranch", "/nothing"),
			do("RecordRepoMergedBranches", "/r", []made{{"branch": "one", "merged_at": "x", "number": 1, "url": "u", "head_sha": "s"}, {"branch": ""}, {"branch": "two"}}, at("01")), do("RecordRepoMergedBranches", "/r", []made{{"branch": "one", "number": 2}}, at("02")), do("RecordRepoMergedBranches", "/r", []made{}, at("03")),
			do("RepoMergedBranches", "/r"), do("RepoMergedBranches", "/nothing"), do("MergedSessionPullRequestBranches")),
		aScene(t, "rows that cannot be read", append(inHome(
			`INSERT INTO session_pull_requests (session_id, pr_id, repository, number, url, created_at, state, head_branch) VALUES ('s', 'p-1', 'o/a', 'many', 'u', '', 'merged', 'bad'), ('s', 'p-2', 'o/a', 2, 'u', '', 'merged', 'good')`,
			`INSERT INTO file_activity (path, source, last_at, count, host, profile_id) VALUES ('/bad', 'opened', '2025-01-01T00:00:00Z', 'many', 'box', 'profile-work'), ('/good', 'opened', '2025-01-01T00:00:00Z', 1, 'box', 'profile-work')`,
			`INSERT INTO recent_locations (profile_id, host, path, last_seen, use_count) VALUES ('profile-work', 'box', '/bad', '2025-01-01T00:00:00Z', 'many'), ('profile-work', 'box', '/usr', '2025-01-01T00:00:00Z', 1)`,
			`INSERT INTO prs (id, repo, number, title, url, role, state, reason, head_sha) VALUES ('h:r#1', 'r', 1, '', '', 'author', 's', '', 'new'), ('h:r#2', 'r', 2, '', '', 'author', 's', '', 'new'), ('h:r#3', 'r', 'many', '', '', 'author', 's', '', ''), ('h:quiet#4', 'quiet', 4, '', '', 'author', 's', '', '')`,
			`INSERT INTO pr_interactions (pr_id, last_seen_sha, last_seen_comment_count) VALUES ('h:r#1', 'old', 'many'), ('h:r#2', 'old', 0)`,
			`INSERT INTO repos (repo, muted, collapsed) VALUES (NULL, 1, 0), ('bad', 0, 'many'), ('quiet', 1, 0)`, `INSERT INTO authors (author, muted) VALUES ('bad', 'many'), ('good', 1)`),
			inMachine(`INSERT INTO worktree_sweep_log (id, path, main_repo, action, at) VALUES (NULL, '/bad', '/r', 'removed', '2025-01-01T00:00:01Z'), ('good', '/good', '/r', 'removed', '2025-01-01T00:00:02Z')`,
				`INSERT INTO repo_merged_branches (main_repo, branch, number, observed_at) VALUES ('/r', 'bad', 'many', ''), ('/r', 'good', 1, '')`)...),
			do("WorktreeSweepLog", "", 10), do("RepoMergedBranches", "/r"), do("MergedSessionPullRequestBranches"), do("GetRecentFiles", "profile-work"), do("GetRecentLocations", "profile-work", 10, false), do("ListPRs", ""), do("GetPRsNeedingDetailRefresh"), do("ListRepoStates"), do("GetRepoState", "bad"), do("ListAuthorStates")),
		aScene(t, "saved checkouts", nil,
			do("BeginSavingCheckout", saved("g1", "/w/one", "b1"), at("01.5")), do("BeginSavingCheckout", saved("g1", "/w/one", "b1"), at("01")), do("BeginSavingCheckout", saved("g2", "/w/one", "b1"), at("02")), do("BeginSavingCheckout", made{"Generation": "g3", "MainRepo": "/r", "Path": "/w/one", "Branch": "b3", "Ref": "r"}, at("03")),
			do("UnsettledSavedCheckouts"), do("RecordSavedCheckout", made{"Generation": "g1", "Commit": "c", "Head": "h", "GitDir": "/g", "Ignored": []string{"a <b>"}}, at("04")), do("RecordSavedCheckout", made{"Generation": "g2"}, at("04")),
			do("MoveSavedCheckout", "g3", "saving", "restoring", "why", at("05")), do("MoveSavedCheckout", "g3", "saving", "restoring", "", at("05")), do("NoteSavedCheckoutFailure", "g1", "it failed", at("06")), do("SetSavedCheckoutOwner", "g1", "profile-other", at("07")),
			do("SavedCheckouts", ""), do("SavedCheckouts", "/r"), do("SavedCheckouts", "/nothing"), do("SavedCheckoutsFor", "/r", "/nothing", "b1"), do("SavedCheckoutsFor", "/nothing", "/w/one", ""),
			do("MarkSavedCheckoutRemoved", "g2", at("08")), do("MarkSavedCheckoutRemoved", "g2", at("08")), do("MarkSavedCheckoutRemoved", "nothing", at("08")), do("UnsettledSavedCheckouts"), do("ForgetSavedCheckout", "g3"), do("ForgetSavedCheckout", "g3"), do("SavedCheckouts", "")),
		aScene(t, "saved checkouts that cannot be read", inMachine(
			`INSERT INTO saved_checkouts (generation, main_repo, path, branch, phase, ref, created_at, updated_at, ignored, setup, setup_plugins) VALUES
				('null', '/null', '', '', 'saved', '', '2025-01-01T00:00:00+01:00', '', 'null', 'null', 'null'), ('ignored', '/ignored', '', '', 'saved', '', '2025-01-01T00:00:00Z', '', 'x', '[]', NULL),
				('setup', '/setup', '', '', 'saved', '', '2025-01-01T00:00:00Z', '', '[]', 'x', NULL), ('plugins', '/plugins', '', '', 'saved', '', '2025-01-01T00:00:00Z', '', '[]', '[]', 'x')`),
			do("SavedCheckouts", "/null"), do("SavedCheckouts", "/ignored"), do("SavedCheckouts", "/setup"), do("SavedCheckouts", "/plugins")),
		aScene(t, "files in use", inHome(`INSERT INTO file_activity (path, source, session_id, last_at, count, host, use_score, profile_id) VALUES ('/bad', 'opened', NULL, 'not a time', 3, 'box', 2.5, 'profile-work')`),
			do("RecordFileActivity", activity(here, "/a", "opened", "s-1", at("01.9"))), do("RecordFileActivity", activity(here, "/a", "opened", "", "2025-01-03T00:00:01Z")), do("RecordFileActivity", activity(here, "/a", "opened", "s-2", "2025-01-02T12:34:56Z")),
			do("RecordFileActivity", activity(here, "/a", "edited", "s-3", "2025-01-03T00:00:01Z")), do("RecordFileActivity", activity("box", "/a", "edited", "s-3", "2099-01-03T00:00:01Z")), do("RecordFileActivity", activity("box", "/a", "opened", "s-4", "2099-01-03T00:00:01Z")),
			do("CatchUpFileActivity", activity("box", "/a", "opened", "s-5", "2099-01-03T00:00:01Z")), do("CatchUpFileActivity", activity("box", "/a", "opened", "s-6", "2099-01-03T07:13:31Z")), do("CatchUpFileActivity", activity("box", "/b", "opened", "s-6", "2099-01-03T00:00:01Z")),
			do("RecordFileActivity", activity("box", "/bad", "opened", "s-7", "2099-01-03T00:00:01Z")), do("RecordFileActivity", activity("box", "/far", "opened", "", "1999-01-01T00:00:00Z")), do("RecordFileActivity", activity("box", "/far", "opened", "", "2025-01-01T00:00:00Z")),
			do("RecordFileActivity", activity("", "/a", "opened", "", at("01"))), do("RecordFileActivity", activity("box", "", "opened", "", at("01"))), do("RecordFileActivity", activity("box", "/a", "", "", at("01"))), do("RecordFileActivity", made{"Host": "box", "Path": "/a", "Source": "opened", "At": at("01")}),
			do("GetRecentFiles", "profile-work"), do("GetRecentFiles", ""), do("GetRecentFiles", "nothing"),
			do("DeleteFileActivity", "profile-work", "box", "/b", "/far"), do("DeleteFileActivity", "profile-work", "box"), do("DeleteFileActivity", "", "box", "/a"), do("DeleteFileActivity", "nothing", "box", "/a"), do("GetRecentFiles", "profile-work")),
		aScene(t, "fresh and edited files", inHome(
			used("/fresh/once-now", "opened", 1, 0), used("/fresh/often", "opened", 200, 18000), used("/fresh/more-often", "opened", 500, 18000),
			used("/weight/opened-more", "opened", 70, 36000), used("/weight/edited", "edited", 100, 36000), used("/weight/opened-less", "opened", 50, 36000)),
			do("GetRecentFiles", "profile-work")),
		aScene(t, "recent locations", inHome(`INSERT INTO recent_locations (profile_id, host, path, last_seen, use_count, repo_root) VALUES
				('profile-work', 'box', '/usr', '2025-01-01T00:00:00Z', 30, '/r'), ('profile-other', 'box', '/usr', '2025-01-02T00:00:00Z', 2, NULL), ('profile-other', '`+here+`', '/', 'not a time', 9, '/old'),
				('profile-work', 'box', '/tie/b', '2025-01-01T00:00:00Z', 1, NULL), ('profile-work', 'box', '/tie/a', '2025-01-01T00:00:00Z', 1, NULL), ('profile-work', 'box', '/tie/c', '2025-01-02T00:00:00Z', 1, NULL)`),
			do("UpsertRecentLocation", "profile-work", "box", "/not/here", "/root"), do("UpsertRecentLocation", "profile-work", "box", "/not/here", ""), do("UpsertRecentLocation", "profile-work", here, "/usr", "/ignored"), do("UpsertRecentLocation", "", "box", "/usr", ""), do("UpsertRecentLocation", "profile-work", "", "/usr", ""),
			do("GetRecentLocations", "profile-work", 0, false), do("GetRecentLocations", "profile-work", 2, false), do("GetRecentLocations", "profile-work", -1, true), do("GetRecentLocations", "", 5, false), do("GetAllRecentLocations", 10, false), do("GetAllRecentLocations", 10, true)),
		aScene(t, "pull requests", prs, slices.Concat(everyPR, list, []storeplay.Call{
			do("GetPR", "github.com:o/a#1"), do("GetPR", "github.com:o/no-reason#7"), do("GetPR", "nothing"), do("GetPR", "github.com:o/old#8"),
			do("ToggleMutePR", "github.com:o/a#1"), do("ToggleMutePR", "nothing"), do("MarkPRVisited", "github.com:o/a#1"), do("MarkPRVisited", "nothing"), do("MarkPRApproved", "github.com:o/a#4"), do("MarkPRApproved", "nothing"), do("SetPRHot", "github.com:o/a#2")}, list, []storeplay.Call{
			do("ListPRsByRepo", "o/a"), do("ListPRsByRepoHost", "o/a", "git.example.com"), do("ListPRsByRepo", "nothing"), do("DecayHeatStates"), do("DecayHeatStates"), do("GetPR", "git.example.com:o/a#5")})...),
		aScene(t, "polls for pull requests", nil, slices.Concat(everyPR, []storeplay.Call{
			do("UpdatePRDetails", "github.com:o/a#1", true, "clean", "success", "approved", "next", "b"), do("UpdatePRDetails", "github.com:o/a#1", true, "clean", "success", "approved", "next", "b"), do("UpdatePRDetails", "github.com:o/a#2", nil, "", "", "", "", ""), do("UpdatePRDetails", "nothing", false, "", "", "", "", ""), do("GetPR", "github.com:o/a#1"),
			do("MarkPRApproved", "github.com:o/a#1"), do("ToggleMutePR", "github.com:o/a#3"),
			do("ReplacePRsOfHosts", made{"github.com": []made{aPR("github.com", "o/a", "1", nil), aPR("github.com", "o/a", "3", made{"title": "Another", "heat_state": "warm"}), aPR("", "o/a", "6", made{"id": "o/a#6"})}, "none.example.com": []made{}}),
			do("ReplacePRsOfHosts", made{"github.com": []made{aPR("github.com", "o/a", "1", nil), aPR("github.com", "o/a", "3", made{"title": "Another", "heat_state": "cold"}), aPR("github.com", "o/a", "6", nil)}}),
			do("ReplacePRsOfHosts", made{}), do("ListPRs", ""), do("ReplacePRsOfHosts", made{"git.example.com": []made{aPR("git.example.com", "o/a", "5", made{"mergeable": false, "ci_status": "failure"})}}), do("GetPR", "git.example.com:o/a#5"),
			do("ForgetPRsOfHostsOtherThan", made{"git.example.com": true, "github.com": false}), do("ForgetPRsOfHostsOtherThan", made{"git.example.com": true}), do("ListPRs", "")})...),
		aScene(t, "pull requests that are refused", inHome(
			`INSERT INTO prs (id, repo, number, title, url, role, state, reason, head_sha) VALUES ('p-heat', 'r', 1, '', '', 'author', 's', '', 'old'), ('p-stamp', 'r', 2, '', '', 'author', 's', '', ''), ('p-update', 'r', 3, '', '', 'author', 's', '', '')`,
			`CREATE TRIGGER no_heat BEFORE UPDATE OF heat_state ON prs WHEN NEW.id = 'p-heat' BEGIN SELECT RAISE(ABORT, 'no heat'); END`, `CREATE TRIGGER no_stamp BEFORE UPDATE OF details_fetched_at ON prs WHEN NEW.id = 'p-stamp' BEGIN SELECT RAISE(ABORT, 'no stamp'); END`,
			`CREATE TRIGGER no_update BEFORE UPDATE OF ci_status ON prs WHEN NEW.id = 'p-update' BEGIN SELECT RAISE(ABORT, 'no update'); END`, `CREATE TRIGGER no_insert BEFORE INSERT ON prs WHEN NEW.title = 'refused' BEGIN SELECT RAISE(ABORT, 'refused'); END`),
			do("UpdatePRDetails", "p-heat", nil, "", "", "", "new", ""), do("UpdatePRDetails", "p-stamp", nil, "", "", "", "new", ""), do("UpdatePRDetails", "p-update", nil, "", "", "", "new", ""), do("AddPR", aPR("h", "r", "1", made{"title": "refused"})),
			do("ReplacePRsOfHosts", made{"h": []made{aPR("h", "r", "1", nil), aPR("h", "r", "2", made{"title": "refused"})}}), do("ListPRs", "")),
		aScene(t, "pull requests to look at again", inHome(
			`INSERT INTO prs (id, repo, number, title, url, role, state, reason, muted, details_fetched, details_fetched_at, heat_state) VALUES ('h:r#1', 'r', 1, '', '', 'author', 's', '', 0, 0, '2099-01-01T00:00:00Z', 'cold'), ('h:r#2', 'r', 2, '', '', 'author', 's', '', 0, 1, '2099-01-01T00:00:00Z', 'hot'), ('h:r#3', 'r', 3, '', '', 'author', 's', '', 0, 1, NULL, 'warm'),
				('h:r#4', 'r', 4, '', '', 'author', 's', '', 0, 1, '2025-01-01T00:00:00Z', ''), ('h:r#5', 'r', 5, '', '', 'author', 's', '', 1, 0, NULL, 'hot'), ('h:muted#6', 'muted', 6, '', '', 'author', 's', '', 0, 0, NULL, 'hot'), ('h:r#7', 'r', 7, '', '', 'author', 's', '', 0, 1, 'not a time', 'hot')`),
			do("ToggleMuteRepo", "muted"), do("GetPRsNeedingDetailRefresh"), do("ToggleMuteRepo", "muted"), do("GetPRsNeedingDetailRefresh")),
		aScene(t, "how old the heat of pull requests is", inHome(
			aged("h:r#1", 1, "hot", 120), aged("h:r#2", 2, "hot", 240), aged("h:r#3", 3, "warm", 540), aged("h:r#4", 4, "warm", 660)),
			do("DecayHeatStates"), do("ListPRs", "")),
		aScene(t, "how old the details of pull requests are", inHome(
			aged("h:r#1", 1, "hot", 10), aged("h:r#2", 2, "hot", 50), aged("h:r#3", 3, "warm", 60), aged("h:r#4", 4, "warm", 180), aged("h:r#5", 5, "cold", 540), aged("h:r#6", 6, "cold", 660)),
			do("GetPRsNeedingDetailRefresh")),
		aScene(t, "checks that ended since a visit", slices.Concat(
			checked("h:r#1", "reviewer", 1, "success"), checked("h:r#2", "reviewer", 0, "success"), checked("h:r#3", "reviewer", 1, "failure"), checked("h:r#4", "author", 0, "failure"), checked("h:r#5", "reviewer", 1, "pending")),
			do("ListPRs", "")),
		aScene(t, "a pull request that is added learns its id and host", nil,
			do("Given.AddPR", made{"id": "o/old#8", "host": "", "repo": "", "number": 0, "title": "t", "url": "u", "author": "", "role": "author", "state": "waiting", "reason": ""}),
			do("Given.AddPR", made{"id": "", "host": "", "repo": "o/named", "number": 9, "title": "t", "url": "u", "author": "", "role": "author", "state": "waiting", "reason": ""})),
		aScene(t, "repositories and authors", nil,
			do("GetRepoState", "r"), do("ToggleMuteRepo", "r"), do("GetRepoState", "r"), do("SetRepoCollapsed", "r", true), do("SetRepoCollapsed", "q", true), do("ToggleMuteRepo", "r"), do("SetRepoCollapsed", "q", false), do("ListRepoStates"),
			do("ListAuthorStates"), do("ToggleMuteAuthor", "bot"), do("ToggleMuteAuthor", "me"), do("ToggleMuteAuthor", "me"), do("ListAuthorStates")),
		aScene(t, "terminals", inHome(
			`INSERT INTO sessions (id, user_label, directory, launch_intent, command_terminal, closed_at, host) VALUES ('runs', '', '', '{"command":{"outpost_id":"box"}}', 1, '', 'box'), ('ended', '', '', '{"command":{"outpost_id":"box"}}', 1, '', 'box'), ('closed', '', '', '{"command":{"outpost_id":"box"}}', 1, 'x', 'box'), ('other', '', '', '{"command":{"outpost_id":"other"}}', 1, '', 'box'), ('chat', '', '', '{"command":{"outpost_id":"box"}}', 0, '', 'box')`,
			`INSERT INTO session_exit_screens (session_id, exited_at) VALUES ('ended', '')`),
			do("UnfinishedOutpostTerminals", "box"), do("UnfinishedOutpostTerminals", "nothing"),
			do("SaveAdapterTerminal", "t-1", "s-1"), do("SaveAdapterTerminal", "t-1", "s-2"), do("SaveAdapterTerminal", "t-2", "s-1"), do("AdapterTerminalOwner", "t-1"), do("AdapterTerminalOwner", "nothing"), do("AdapterTerminals"), do("DeleteAdapterTerminal", "t-1"), do("DeleteAdapterTerminal", "t-1"), do("AdapterTerminals")),
		aScene(t, "a launch that is not JSON", inHome(`INSERT INTO sessions (id, user_label, directory, launch_intent, command_terminal, host) VALUES ('bad', '', '', '{', 1, 'box')`), do("UnfinishedOutpostTerminals", "box")),
		aScene(t, "paths of the home's machine", paths, do("HomeBoundPaths")),
		aScene(t, "no crew yet", nil, do("HomeBoundPaths")),
		aScene(t, "a crew member that cannot be read", slices.Concat(paths, inHome(`UPDATE doc_900 SET body = 'x' WHERE id = 'keel'`)), do("HomeBoundPaths")),
		aScene(t, "an automation that cannot be read", slices.Concat(paths, inHome(`UPDATE automation_definitions SET deleted_at = ''`)), do("HomeBoundPaths")),
		aScene(t, "paths after a move", nil,
			do("ExpandFromHome", "~", "/home/me"), do("ExpandFromHome", "~/a/../b", "/home/me"), do("ExpandFromHome", "~you/a", "/home/me"), do("ExpandFromHome", "~/a", ""),
			do("FollowNotebook", "/notes", remaps), do("FollowNotebook", "/notes/a/./b", remaps), do("FollowNotebook", "/notes2", remaps), do("FollowNotebook", "/notes/..a", remaps), do("FollowNotebook", "notes", remaps), do("FollowNotebook", "/home/me/notes/x", remaps), do("FollowNotebook", "/x", []made{})),
		aScene(t, "a home that moves", moving, slices.Concat([]storeplay.Call{
			do("ApplyCopy", "home-1", []made{copiedSession("there", 1, nil), copiedSession("unknown", 1, nil)}), do("SetTurn", "there", at("30"), ""), do("SetSettingChecked", "theme", "dark"), do("SetSettingChecked", "projects_directory", "/srv"),
			do("Snapshot", "{folder}/snapshot.db"), build(moved(nil), "snapshot.db", "{folder}/home.db", "{folder}/mirror.db", "moved.db")}, rowsOf("moved", ofAMovedHome...), []storeplay.Call{
			build(moved(made{"HomeTransport": "reverse", "HomeHostKey": "", "TargetStream": "", "Remaps": nil}), "snapshot.db", "{folder}/home.db", "", "again.db")}, rowsOf("again", ofAMovedHome...), []storeplay.Call{
			build(moved(nil), "snapshot.db", "{folder}/nothing.db", "{folder}/nothing.db", "alone.db")}, rowsOf("alone", ofAMovedHome...), []storeplay.Call{
			build(moved(made{"HomeTransport": "pigeon"}), "snapshot.db", "", "", "no.db"), build(moved(made{"Home": "another"}), "snapshot.db", "", "", "no.db"), build(moved(made{"Target": "another"}), "snapshot.db", "", "", "no.db"),
			build(moved(nil), "old.db", "", "", "no.db"), build(moved(nil), "snapshot.db", "", "", "nowhere/no.db"),
			do("BuildMovedOutpost", "{folder}/snapshot.db", "{folder}/outpost.db", "box", here), do("BuildMovedOutpost", "{folder}/snapshot.db", "{folder}/outpost.db", "box", "box")}, rowsOf("outpost", "mirror_meta", "sessions", "terminal_bindings", "session_runtime", "settings", "approval_rules"), []storeplay.Call{
			do("BuildMovedOutpost", "{folder}/old.db", "{folder}/outpost.db", "box", "box")})...),
		aScene(t, "a moving home with an automation that cannot be read", slices.Concat(moving, inHome(`UPDATE automation_definition_versions SET spec_json = 'x' WHERE revision = 2`)),
			do("Snapshot", "{folder}/snapshot.db"), build(moved(nil), "snapshot.db", "", "", "moved.db")),
	)
}
