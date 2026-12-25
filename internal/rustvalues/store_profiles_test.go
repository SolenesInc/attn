package rustvalues

import (
	"fmt"
	"slices"
	"strings"
	"testing"
	"time"

	"github.com/victorarias/attn/internal/store"
	"github.com/victorarias/attn/internal/storeplay"
)

const (
	defaultProfile = "profile-00000000-0000-0000-0000-000000000000"
	// workRow is a, then b over the markdown tile w, then the browser tile web.
	workRow = `{"type":"split","split_id":"s-1","direction":"vertical","ratio":0.4,"ratio_locked":true,"children":[{"type":"pane","pane_id":"a"},{"type":"split","split_id":"s-2","direction":"vertical","ratio":0.5,"children":[
		{"type":"split","split_id":"s-3","direction":"horizontal","ratio":0.5,"children":[{"type":"pane","pane_id":"b"},{"type":"tile","tile_id":"w","tile_kind":"markdown","tile_params":"/srv/a <b>.md"}]},{"type":"tile","tile_id":"web","tile_kind":"browser","tile_params":"https://example.com"}]}]}`
)

// aWorkProfile has Home, a numbered desktop with four tiles, one with the pane c, one with a name and one with nothing.
var aWorkProfile = inHome(anOutpost,
	`INSERT INTO profiles (id, name, current_desktop_id, last_used_at, created_at) VALUES ('profile-work', 'Work', 'profile-work/desktop_1', '2024-01-01T00:00:00Z', '2025-01-01T00:00:00Z')`,
	`INSERT INTO desktops (id, profile_id, name, kind, order_key, tree_json, active_pane_id, revision, created_at, updated_at) VALUES
		('profile-work/home', 'profile-work', '', 'home', '9', '', '', 1, '', ''), ('profile-work/desktop_1', 'profile-work', '', 'desktop', 'i', '`+workRow+`', 'a', 3, '', ''),
		('profile-work/desktop_2', 'profile-work', 'Second', 'desktop', 'r', '{"type":"pane","pane_id":"c"}', 'c', 1, '', ''), ('named', 'profile-work', 'Named', 'desktop', 'v', '', '', 1, '', ''), ('empty', 'profile-work', '', 'desktop', 'x', '', '', 1, '', '')`,
	`INSERT INTO sessions (id, user_label, directory, agent, profile_id, host, closed_at) VALUES
		('here', 'Here <1>', '/srv', 'claude', '`+defaultProfile+`', '00000000-0000-0000-0000-000000000000', ''), ('one', 'One', '/srv', 'claude', 'profile-work', '00000000-0000-0000-0000-000000000000', ''),
		('two', '', '/srv/two', 'codex', 'profile-work', '00000000-0000-0000-0000-000000000000', ''), ('three', 'Three', '/srv', 'claude', 'profile-work', 'box', ''),
		('loose', '', '/', 'claude', 'profile-work', '00000000-0000-0000-0000-000000000000', ''), ('shell', '', '/srv', 'shell', 'profile-work', '00000000-0000-0000-0000-000000000000', ''),
		('gone', 'Gone', '/srv', 'claude', 'profile-work', '00000000-0000-0000-0000-000000000000', '2025-01-02T00:00:00Z'), ('nowhere', '', '/srv', 'claude', '', '00000000-0000-0000-0000-000000000000', '')`,
	`INSERT INTO session_runtime (session_id, harness_title) VALUES ('two', 'A title')`,
	`INSERT INTO terminal_bindings (terminal_id, session_id) VALUES ('t-one', 'one'), ('t-two', 'two'), ('t-three', 'three'), ('t-loose', 'loose')`,
	`INSERT INTO desktop_panes (pane_id, desktop_id, kind, session_id, runtime_id, title, status, created_at, updated_at) VALUES ('a', 'profile-work/desktop_1', 'agent', 'one', 't-one', 'One', 'ready', '2025-01-01T00:00:00Z', ''),
		('b', 'profile-work/desktop_1', 'agent', 'two', 't-two', 'Two', 'ready', '2025-01-02T00:00:00Z', ''), ('c', 'profile-work/desktop_2', 'agent', 'three', 't-three', 'Three', 'ready', '2025-01-03T00:00:00Z', '')`,
)

const (
	desktop1 = "profile-work/desktop_1"
	desktop2 = "profile-work/desktop_2"
	workHome = "profile-work/home"
)

func aCollection(id int, namespace, collection, text string, documents ...string) []storeplay.Seed {
	table := fmt.Sprintf("doc_%d", id)
	seeds := []string{
		fmt.Sprintf(`INSERT INTO document_collections (id, namespace, collection, fields_json, text_json, updated_at) VALUES (%d, '%s', '%s', '[]', '%s', '')`, id, namespace, collection, text),
		`CREATE TABLE ` + table + ` (id TEXT NOT NULL PRIMARY KEY, body TEXT NOT NULL, rev INTEGER NOT NULL DEFAULT 1, created_at TEXT NOT NULL, updated_at TEXT NOT NULL) WITHOUT ROWID`,
	}
	for n := 0; n < len(documents); n += 2 {
		seeds = append(seeds, fmt.Sprintf(`INSERT INTO %s VALUES ('%s', '%s', 1, '2025-01-01T00:00:00Z', '2025-01-01T00:00:00Z')`, table, documents[n], documents[n+1]))
	}
	return inHome(seeds...)
}

func aDocument(table, namespace, collection, id, body string) (made, made) {
	fact := store.DocumentChangedFact(namespace, collection, id, false)
	return made{"schema": made{"namespace": namespace, "collection": collection, "table": table}, "id": id, "body": body},
		made{"name": fact.Name, "subject": fact.Subject, "payload": fact.Payload}
}

// launching has automations, crew members and the desktops where they start. Those of 8, bee and cee are missing.
var launching = slices.Concat(aWorkProfile, inHome(
	`INSERT INTO automation_definitions (id, name, enabled, revision, spec_json, created_at, updated_at, deleted_at, profile_id) VALUES (7, 'Nightly', 1, 1, '{}', '', '', '', 'profile-work'), (8, 'Weekly', 1, 1, '{}', '', '', '', 'profile-work'),
		(9, 'To a member', 1, 1, '{"member":"ada"}', '', '', '', 'profile-work'), (10, 'Deleted', 1, 1, '{}', '', '', '2025-01-01T00:00:00Z', 'profile-work'), (11, 'New', 1, 1, '{}', '', '', '', 'profile-work')`,
	`INSERT INTO crew_members (member_key, profile_id, name, retired_at) VALUES ('ada', 'profile-work', 'Ada', ''), ('bee', 'profile-work', 'Bee', ''), ('cee', 'profile-work', 'Cee', ''), ('dee', 'profile-work', 'Dee', '2025-01-01T00:00:00Z'), ('eve', '`+defaultProfile+`', 'Eve', '')`,
	`INSERT INTO launch_desktops VALUES ('automation', '7', 'named', 1), ('automation', '8', 'missing', 1), ('crew', 'ada', '`+desktop2+`', 0), ('crew', 'bee', 'missing', 0), ('crew', 'cee', 'profile-work/desktop_5', 1), ('crew', 'eve', 'missing-too', 1)`,
), aCollection(6, "core/crew", "members", "[]", "ada", `{"name":"Ada"}`, "bee", `{"name":"Bee"}`))

// everythingOf is a row in each table that has rows of a profile, for "old", which can be deleted, and "kept".
func everythingOf() []storeplay.Seed {
	statements := []string{
		`INSERT INTO profiles (id, name, current_desktop_id, last_used_at, created_at, chief_session_id) VALUES ('profile-$p', '$p', 'profile-$p/desktop_1', '', '', 's-$p')`,
		`INSERT INTO desktops (id, profile_id, kind, order_key, created_at, updated_at) VALUES ('profile-$p/home', 'profile-$p', 'home', '9', '', ''), ('profile-$p/desktop_1', 'profile-$p', 'desktop', 'i', '', '')`,
		`INSERT INTO sessions (id, user_label, directory, profile_id, host, closed_at) VALUES ('s-$p', '', '', 'profile-$p', '00000000-0000-0000-0000-000000000000', '2025-01-01T00:00:00Z')`,
		`INSERT INTO crew_members (member_key, profile_id, name, latest_session, retired_at) VALUES ('m-$p', 'profile-$p', 'M', 's-$p', ''), ('r-$p', 'profile-$p', 'R', '', '2025-01-01T00:00:00Z')`,
		`INSERT INTO automation_definitions (id, name, enabled, revision, spec_json, created_at, updated_at, deleted_at, profile_id) VALUES ($n, 'A', 1, 1, '{}', '', '', '2025-01-01T00:00:00Z', 'profile-$p')`,
		`INSERT INTO launch_desktops VALUES ('crew', 'm-$p', 'elsewhere-$p', 1), ('automation', '$n', 'elsewhere-$p', 1), ('crew', 'x-$p', 'profile-$p/desktop_1', 1)`,
		`INSERT INTO desktop_panes (pane_id, desktop_id, kind, session_id, created_at, updated_at) VALUES ('p-$p', 'profile-$p/desktop_1', 'agent', 's-$p', '', '')`,
		`INSERT INTO approval_rules VALUES ('$p', 'profile-$p', 'Bash', 'ls', 'always', '', '')`,
		`INSERT INTO artifacts VALUES ('$p', 'profile-$p', 'seed-$p', NULL, 'a', 1, NULL)`,
		`INSERT INTO artifact_versions VALUES ('$p', 1, '', 1, '', 1, '', 1)`,
		`INSERT INTO attachments (attachment_id, profile_id, owner_kind, owner_id, name, state) VALUES ('$p', 'profile-$p', 'ask', 'x', 'a', 'ready')`,
		`INSERT INTO attndoc_sidecar (profile_id, doc_key, updated_at) VALUES ('profile-$p', 'd', '')`,
		`INSERT INTO attndoc_sidecar_ops (profile_id, doc_key, rev, op_id, client_id, ops, created_at) VALUES ('profile-$p', 'd', 1, 'o', 'c', '[]', '')`,
		`INSERT INTO automation_occurrences (id, definition_id, provider, occurrence_key, observed_at, payload_json, created_at) VALUES ('o-$p', $n, 'schedule', 'k', '', '{}', '')`,
		`INSERT INTO automation_runs (id, definition_id, occurrence_id, definition_revision, snapshot_json, state, ticket_id, session_id, created_at, updated_at, profile_id) VALUES ('run-$p', $n, 'o-$p', 1, '{}', 'done', '', '', '', '', 'profile-$p')`,
		`INSERT INTO automation_continuity_bindings (id, definition_id, continuity_key, ticket_id, session_id, created_at, updated_at, profile_id) VALUES ('$p', $n, 'k', '', '', '', '', '')`,
		`INSERT INTO automation_definition_versions (definition_id, revision, spec_json, saved_at) VALUES ($n, 1, '{}', '')`,
		`INSERT INTO automation_guard_checks (definition_id, guard, checked_at, outcome) VALUES ($n, 'g', '', 'run')`,
		`INSERT INTO automation_provider_cursors VALUES ($n, 'github', 's', '')`,
		`INSERT INTO automation_review_request_edges (definition_id, subject_key, host, last_observed_at, updated_at) VALUES ($n, 's', 'h', '', '')`,
		`INSERT INTO bots (id, profile_id, name, folder, session_id, created_at) VALUES ('bot-$p', 'profile-$p', 'B', '/$p', 'b-$p', '')`,
		`INSERT INTO bot_versions (bot_id, what, version, title, text, saved_at) VALUES ('bot-$p', 'instructions', 1, '', '', '')`,
		`INSERT INTO command_usage VALUES ('profile-$p', 'c', 1.5, '')`,
		`INSERT INTO drafts (profile_id, kind, id, generation, content, updated_at) VALUES ('profile-$p', 'chat', 'x-$p', 1, '{}', '')`,
		`INSERT INTO file_activity (path, source, last_at, host, profile_id) VALUES ('/a', 'opened', '', 'box', 'profile-$p')`,
		`INSERT INTO model_calls (id, profile_id, at, sender, purpose, harness, model, took_ms, model_ms, tokens_in, tokens_out, cost_usd, outcome) VALUES ($n, 'profile-$p', '', '', '', '', '', 1, 1, 1, 1, 0.5, 'ok')`,
		`INSERT INTO module_command_runs (profile_id, run_id, module, command, program, caller, started_at) VALUES ('profile-$p', 'r', '', '', '', '', '')`,
		`INSERT INTO notice_runs (id, profile_id, ended_at, session_id) VALUES ($n, 'profile-$p', '', '')`,
		`INSERT INTO notifications (id, kind, created_at, profile_id) VALUES ('$p', 'k', '', 'profile-$p')`,
		`INSERT INTO clients (id, profile_id, kind, name, token_hash, created_at) VALUES ('$p', 'profile-$p', 'sender', 'S', '$p', '')`,
		`INSERT INTO phone_pairings (device_id, profile_id, device_sign_pub, device_noise_pub, name, created_at, last_seen_at) VALUES ('$p', 'profile-$p', x'01', x'02', 'P', '', '')`,
		`INSERT INTO phone_push_bells (profile_id, device_id, session_id, level) VALUES ('profile-$p', 'd', 's', 'all')`,
		`INSERT INTO profile_settings VALUES ('profile-$p', 'k', 'v')`,
		`INSERT INTO quick_captures (profile_id, id, inbox_item_id, submission, mailbox_kind, body, created_at) VALUES ('profile-$p', 'q', 'i-$p', 'sub-$p', 'member', '', '')`,
		`INSERT INTO recent_locations (profile_id, host, path, last_seen) VALUES ('profile-$p', 'box', '/a', '')`,
		`INSERT INTO seed_waits (seed_id, profile_id, tender, note, deadline, set_at, set_by) VALUES ('seed-$p', 'profile-$p', '', '', 1, '', '')`,
		`INSERT INTO sent_phone_pushes (id, profile_id, session_id, phone_id, sent_at_ms) VALUES ('$p', 'profile-$p', '', '', 1)`,
		`INSERT INTO terminal_views VALUES ('v-$p', 'l', 'profile-$p', '')`,
		`INSERT INTO update_requests (id, state, created_at, profile_id) VALUES ('$p', 'done', '', 'profile-$p')`,
		`INSERT INTO vents (id, profile_id, session_id, turn, text, context, created_at) VALUES ('$p', 'profile-$p', 's-$p', '', '', '', '')`,
		`INSERT INTO asks (id, session_id, address, subject, markdown, base_dir, created_at, host) VALUES ('ask-$p', 's-$p', '', '', '', '', '', 'box'), ('ask2-$p', 'other', 'member:m-$p', '', '', '', '', 'box')`,
		`INSERT INTO ask_references VALUES ('ask-$p', 0, 1, 'file', '', 'box', '/a', 1)`,
		`INSERT INTO ask_amendments VALUES ('ask-$p', 1, '', '')`,
		`INSERT INTO ask_command_runs (ask_id, command, run, session_id, host, state, started_at) VALUES ('ask-$p', 1, 1, 'x', 'box', 'done', ''), ('another-$p', 1, 1, 's-$p', 'box', 'done', '')`,
		`INSERT INTO inbox_items (id, address, kind, created_at) VALUES ('$p', 'session:s-$p', 'k', ''), ('2-$p', 'seed:seed-$p', 'k', '')`,
		`INSERT INTO inbox_delivery VALUES ('profile:profile-$p', '')`,
		`INSERT INTO inbox_doorbells (session_id) VALUES ('s-$p')`,
		`INSERT INTO peer_messages (id, sender, body, created_at) VALUES ('$p', 'session:s-$p', '', '')`,
		`INSERT INTO pull_request_watches (address, session_id, pr_id, mode, created_at) VALUES ('session:s-$p', 'x', 'pr', 'all', ''), ('x-$p', 's-$p', 'pr', 'all', '')`,
		`INSERT INTO garden_seed_watches VALUES ('member:m-$p', 'x', ''), ('x-$p', 'seed-$p', '')`,
		`INSERT INTO garden_seed_artifact_observations VALUES ('seed-$p', '', $n, '')`,
		`INSERT INTO garden_seed_event_sources VALUES ('seed', 'seed-$p', 'e', 1$n), ('automation_run', 'run-$p', 'e', 2$n)`,
		`INSERT INTO session_exit_screens (session_id, exited_at) VALUES ('s-$p', '')`,
		`INSERT INTO session_focus VALUES ('s-$p', '')`,
		`INSERT INTO session_launches VALUES ('s-$p', '{}', '[]', '', '')`,
		`INSERT INTO session_pull_requests (session_id, pr_id, repository, number, url, created_at) VALUES ('s-$p', 'pr', '', 1, '', '')`,
		`INSERT INTO session_routings VALUES ('s-$p', '{}')`,
		`INSERT INTO session_teardown_tombstones (session_id, requested_at) VALUES ('s-$p', '')`,
		`INSERT INTO terminal_bindings (terminal_id, session_id) VALUES ('t-$p', 's-$p')`,
		`INSERT INTO kept_conversation_pins VALUES ('claude', 'r-$p', 's-$p', '')`,
		`INSERT INTO code_nav_setups VALUES ('box', '/$p', 'go', 's-$p')`,
		`INSERT INTO terminal_open_commands (terminal_id, opener_session_id, command, created_at) VALUES ('o-$p', 's-$p', '', '')`,
		`INSERT INTO held_phone_pushes (fact, subject, kind) VALUES ('f', 's-$p', 'k'), ('g', 'profile-$p', 'k')`,
		`INSERT INTO jobs (id, kind, state, unique_key, payload, scheduled_at, created_at, updated_at) VALUES ('title-$p', 'session_title', 'done', 's-$p', '{}', '', '', ''), ('activity-$p', 'session_activity', 'done', '', '{"session_id":"s-$p"}', '', '', ''),
			('keep-$p', 'conversation_keep', 'done', 'profile-$p', '{}', '', '', ''), ('other-$p', 'other', 'done', 's-$p', '{}', '', '', '')`,
		`INSERT INTO tasks (id, kind, subject, state, next_attempt_at, created_at, updated_at) VALUES ('$p', 'k', 's-$p', 'done', '', '', '')`,
		`INSERT INTO delegation_operations (request_id, operation_id, request_json, state, progress, session_id, created_at, updated_at, profile_id) VALUES ('1-$p', '1-$p', '{"profile_id":"profile-$p"}', 'done', '', '', '', '', ''), ('2-$p', '2-$p', '{"source_session_id":"s-$p"}', 'accepted', '', '', '', '', ''),
			('3-$p', '3-$p', '{}', 'done', '', 's-$p', '', '', ''), ('4-$p', '4-$p', '{}', 'done', '', '', '', '', 'profile-$p')`,
	}
	var seeds []string
	for n, name := range []string{"old", "kept"} {
		for _, statement := range statements {
			seeds = append(seeds, strings.NewReplacer("$p", name, "$n", fmt.Sprint(n+1)).Replace(statement))
		}
	}
	both := func(id, body string) []string {
		return []string{strings.ReplaceAll(id, "$p", "old"), strings.ReplaceAll(body, "$p", "old"), strings.ReplaceAll(id, "$p", "kept"), strings.ReplaceAll(body, "$p", "kept")}
	}
	return slices.Concat(inHome(anOutpost), inHome(seeds...),
		aCollection(1, "core/garden", "seeds", `["title"]`, both("seed-$p", `{"profile_id":"profile-$p","status":"harvested"}`)...), inHome(`CREATE TABLE doc_1_text (id TEXT)`, `INSERT INTO doc_1_text VALUES ('seed-old'), ('seed-kept')`),
		aCollection(2, "core/garden", "seed_bodies", "[]", both("seed-$p", "{}")...), aCollection(3, "core/garden", "notes", "[]", both("n-$p", `{"seed":"seed-$p"}`)...), aCollection(4, "core/garden", "body-versions", "[]", both("v-$p", `{"seed":"seed-$p"}`)...),
		aCollection(5, "core/garden", "dispatches", "[]", append(both("d-$p", `{"crown":"seed-$p"}`), both("e-$p", `{"session_id":"s-$p"}`)...)...), aCollection(6, "core/crew", "members", "[]", append(both("m-$p", "{}"), both("x-$p", `{"profile_id":"profile-$p"}`)...)...),
		aCollection(7, "module/x", "things", "[]", both("t-$p", `{"profile_id":"profile-$p"}`)...), aCollection(8, "module/x", "others", "[]", "o", "{}"))
}

func TestTheStoresProfilesAreAsRustsTestsSay(t *testing.T) {
	do := storeplay.Do
	fact := func(name, subject string) made { return made{"name": name, "subject": subject} }
	copiedWork := func(id string) made { return copiedSession(id, 1, made{"profile_id": "profile-work"}) }
	launch := func(more made) made {
		request := made{"session_id": "loose", "kind": "", "status": "ready", "direction": "vertical"}
		for name, value := range more {
			request[name] = value
		}
		return request
	}
	matchesScenes(t, "profiles",
		aScene(t, "profiles", aWorkProfile,
			do("ListProfiles", true), do("CreateProfile", " Play ", "profile.created"), do("CreateProfile", "work"), do("CreateProfile", " "), do("CreateProfile", strings.Repeat("x", 100)), do("ListProfiles", false),
			do("LiveProfile", "profile-work"), do("LiveProfile", "nobody"), do("GetProfile", "profile-work"), do("GetProfile", "nobody"), do("MostRecentlyUsedProfile"), do("SelectProfile", defaultProfile), do("SelectProfile", "nobody"), do("MostRecentlyUsedProfile"),
			do("RenameProfile", "profile-work", " Job ", 1, fact("profile.renamed", "profile-work"), fact("again", "x")), do("RenameProfile", "profile-work", "Job", 1), do("RenameProfile", "profile-work", "default", 2), do("RenameProfile", "profile-work", "JOB", 2), do("RenameProfile", "nobody", "x", 1), do("RenameProfile", "profile-work", "", 3),
			do("ProfileSessionIDs", "profile-work"), do("ProfileSessionIDs", "nobody"), do("ProfileChiefs"), do("SetCurrentDesktop", "profile-work", desktop2), do("SetCurrentDesktop", defaultProfile, desktop2), do("SetCurrentDesktop", "nobody", desktop2), do("SetCurrentDesktop", "profile-work", "nothing"),
			do("SetCurrentDesktop", "profile-work", workHome), do("ListHomeDesktop", true), do("SetCurrentDesktop", "profile-work", workHome), do("CreateProfile", "At home"), do("Rows", "home.profiles")),
		aScene(t, "names that are not UTF-8", slices.Concat(launching, inHome(`UPDATE profiles SET name = CAST(x'57ff6b' AS TEXT) WHERE id = 'profile-work'`, `UPDATE desktops SET name = CAST(x'4eff' AS TEXT) WHERE id = 'named'`,
			`UPDATE desktop_panes SET title = CAST(x'61e282' AS TEXT), error = CAST(x'ff62' AS TEXT) WHERE pane_id = 'a'`, `UPDATE automation_definitions SET name = CAST(x'41ff' AS TEXT)`, `INSERT INTO profile_settings (profile_id, key, value) VALUES ('profile-work', 'k', CAST(x'76ff' AS TEXT))`)),
			do("GetProfile", "profile-work"), do("ListProfiles", true), do("ProfileArrangement", "profile-work"), do("GetDesktop", "named"), do("RenameDesktop", desktop2, "Later"), do("RemoveLeaf", desktop1, "w"), do("GetDesktop", desktop1), do("LaunchDesktopItem", "automation", "7"), do("LaunchDesktopItems", "profile-work"), do("ProfileSetting", "profile-work", "k")),
		aScene(t, "no profile", inHome("DELETE FROM profiles"), do("MostRecentlyUsedProfile"), do("ListProfiles", true), do("ProfileChiefs"), do("ProfileArrangement", defaultProfile)),
		aScene(t, "settings of a profile", aWorkProfile,
			do("ProfileSetting", "profile-work", "k"), do("SetProfileSetting", "profile-work", "k", "v <1>", fact("setting.changed", "k")), do("ProfileSetting", "profile-work", "k"), do("SetProfileSettings", "profile-work", []made{{"key": "k", "value": ""}, {"key": "l", "value": "1"}, {"key": "l", "value": "2"}}, fact("a", "k"), fact("b", "l")),
			do("ProfileSetting", "profile-work", "k"), do("ProfileSetting", "profile-work", "l"), do("SetProfileSetting", "nobody", "k", "v", fact("a", "k")), do("SetProfileSettings", "profile-work", []made{})),
		aScene(t, "desktops", aWorkProfile,
			do("ProfileArrangement", "profile-work"), do("ProfileArrangement", "nobody"), do("ListHomeDesktop", true), do("ProfileArrangement", "profile-work"), do("ListHomeDesktop", false),
			do("CreateDesktop", "profile-work", " Third ", 0, false), do("CreateDesktop", "profile-work", "", 0, true), do("CreateDesktop", "profile-work", "Ninth", 9, false), do("CreateDesktop", "profile-work", "", 9, false), do("CreateDesktop", "profile-work", "", 10, false), do("CreateDesktop", "profile-work", "", -1, true), do("CreateDesktop", "nobody", "", 0, true),
			do("GetDesktop", desktop1), do("GetDesktop", "nothing"), do("RenameDesktop", desktop1, " First "), do("RenameDesktop", desktop1, "First"), do("RenameDesktop", workHome, "x"), do("RenameDesktop", "nothing", "x"),
			do("ReorderDesktop", "named", "", desktop1), do("ReorderDesktop", "named", desktop1, desktop2), do("ReorderDesktop", "named", "named", ""), do("ReorderDesktop", "named", "nothing", ""), do("ReorderDesktop", "named", "", defaultProfile+"/home"), do("ReorderDesktop", "named", desktop2, desktop1),
			do("CloseDesktop", "named", 9), do("CloseDesktop", workHome, 1), do("CloseDesktop", "nothing", 1), do("CloseDesktop", defaultProfile+"/desktop_1", 1), do("SetCurrentDesktop", "profile-work", desktop2), do("CloseDesktop", desktop2, 1), do("CloseDesktop", desktop1, 5), do("ProfileArrangement", "profile-work"),
			do("SetDesktopNarrowestCols", "named", 60), do("SetDesktopNarrowestCols", "named", -1), do("SetDesktopNarrowestCols", "nothing", 1), do("SetDesktopNarrowestCols", workHome, 40), do("ListHomeDesktop", true), do("ProfileArrangement", "profile-work"), do("SetDesktopNarrowestCols", "named", 0)),
		aScene(t, "the order of desktops", aWorkProfile,
			do("SetDesktopOrder", "profile-work", []string{"empty", desktop2, "named", desktop1}), do("ProfileArrangement", "profile-work"), do("SetDesktopOrder", "profile-work", []string{desktop1}), do("SetDesktopOrder", "profile-work", []string{desktop1, desktop1, desktop2, "named"}), do("SetDesktopOrder", "nobody", []string{}),
			do("ListHomeDesktop", true), do("SetDesktopOrder", "profile-work", []string{desktop1, workHome, desktop2, "named", "empty"})),
		aScene(t, "Home", aWorkProfile,
			do("HomeDesktop", "profile-work"), do("HomeDesktop", "nobody"), do("ResetHomeDesktop", "profile-work"), do("ListHomeDesktop", true), do("ResetHomeDesktop", "nobody"), do("SetDesktopOrder", "profile-work", []string{desktop1, workHome, desktop2, "named", "empty"}),
			do("PlaceLaunchedSession", launch(made{"desktop_id": workHome})), do("ResetHomeDesktop", "profile-work"), do("ResetHomeDesktop", "profile-work"), do("ListHomeDesktop", false), do("ShowLeaf", workHome, "x"), do("LaunchDesktop", "profile-work", workHome), do("PlaceLaunchedSession", launch(made{"session_id": "shell", "desktop_id": workHome, "kind": "chat"}))),
		aScene(t, "showing", aWorkProfile,
			do("SetActivePane", desktop1, "b"), do("SetActivePane", desktop1, "c"), do("SetActivePane", "nothing", "c"), do("ShowLeaf", " "+desktop1+" ", " w "), do("ShowLeaf", "", "w"), do("ShowLeaf", desktop1, "nothing"), do("ShowLeaf", "nothing", "w"),
			do("PopOutLeaf", desktop1, "web", made{"x": 1, "y": 2.5, "width": 300, "height": 200}), do("SetCurrentDesktop", "profile-work", desktop2), do("ShowLeaf", desktop1, "web"), do("ShowSession", " one "), do("ShowSession", "three"), do("ShowSession", "loose"), do("ShowSession", "shell"),
			do("ShowSession", ""), do("ShowSession", "nobody"), do("ShowSession", "gone"), do("ShowSession", "nowhere"), do("GetDesktop", desktop1), do("Rows", "home.profiles")),
		aScene(t, "a session beside who asked for it", slices.Concat(aWorkProfile, inHome(
			`INSERT INTO asks (id, session_id, address, subject, markdown, base_dir, created_at, host) VALUES ('ask', 'three', '', '', '', '', '', 'box'), ('ask-2', 'shell', '', '', '', '', '', 'box')`,
			`UPDATE terminal_bindings SET ask_id = 'ask' WHERE terminal_id = 't-loose'`, `INSERT INTO terminal_bindings (terminal_id, session_id, ask_id) VALUES ('t-shell', 'shell', 'ask-2')`)),
			do("OnTerminalBindings", nil), do("ShowSession", "loose"), do("ShowSession", "shell")),
		aScene(t, "tiles", aWorkProfile,
			do("SetDesktopWantedWidth", desktop1, "w", 80, 200), do("SetDesktopWantedWidth", desktop1, "a", 0, 0), do("SetDesktopWantedWidth", desktop1, "x", 80, 200), do("SetDesktopWantedWidth", desktop1, "a", -1, 200), do("SetDesktopWantedWidth", "nothing", "a", 1, 200),
			do("SetDesktopAccordion", desktop1, "b", true), do("SetDesktopAccordion", desktop1, "a", true), do("SetDesktopAccordion", desktop1, "a", false), do("SetDesktopAccordion", desktop1, "x", true), do("PopOutLeaf", desktop1, "x", made{"width": 1, "height": 1}), do("PopOutLeaf", desktop1, "a", made{"width": 0.5}), do("PopOutLeaf", desktop1, "a", made{"x": -10, "width": 640, "height": 480.25}),
			do("BringBackLeaf", desktop1, "a"), do("BringBackLeaf", desktop1, "a"), do("BringBackLeaf", desktop1, "x"), do("SetDesktopSplitRatio", desktop1, "s-3", 0.25), do("SetDesktopSplitRatio", desktop1, "s-3", 7), do("SetDesktopSplitRatio", desktop1, "x", 0.25),
			do("MoveLeafInStack", desktop1, "b", true), do("MoveLeafInStack", desktop1, "b", true), do("MoveLeafInStack", desktop1, "b", false), do("MoveLeafInStack", desktop1, "a", false),
			do("RemoveLeaf", desktop1, "w"), do("RemoveLeaf", desktop1, "x"), do("RemoveLeaf", desktop1, "b"), do("SessionPlacement", "two"), do("SessionPlacement", "one"), do("TileProfileID", " a "), do("TileProfileID", "x"), do("TileProfileID", " "),
			do("RemoveTerminalTile", "t-one"), do("RemoveTerminalTile", "t-loose"), do("RemoveTerminalTile", "t-one"), do("RemoveTerminalTile", "")),
		aScene(t, "an arrangement as a caller edits it", aWorkProfile,
			do("EditDesktopArrangement", desktop1, made{"tree": made{"type": "pane", "pane_id": "a"}, "active_pane_id": "a", "name": "ignored", "panes": []made{{"pane_id": "a", "kind": "agent", "session_id": "one", "runtime_id": "t-new"}}}),
			do("EditDesktopArrangement", desktop1, made{"tree": made{"type": "pane", "pane_id": "a"}}), do("EditDesktopArrangement", desktop1, made{"tree": made{"type": "pane", "pane_id": " "}}),
			do("EditDesktopArrangement", desktop1, made{"tree": made{"type": "split", "split_id": "s", "direction": "vertical", "ratio": 1.5, "children": []made{{"type": "pane", "pane_id": "a"}, {"type": "pane", "pane_id": "b"}}}}),
			do("EditDesktopArrangement", desktop1, made{"tree": made{"type": "pane", "pane_id": "n"}, "panes": []made{{"pane_id": "n", "kind": "agent", "session_id": "nobody"}}}), do("EditDesktopArrangement", desktop1, made{"tree": made{"type": "pane", "pane_id": "n"}, "panes": []made{{"pane_id": "n", "kind": "agent", "session_id": "gone"}}}),
			do("EditDesktopArrangement", desktop1, made{"tree": made{"type": "pane", "pane_id": "n"}, "panes": []made{{"pane_id": "n", "kind": "agent", "session_id": "here"}}}), do("EditDesktopArrangement", desktop1, made{"tree": made{"type": "pane", "pane_id": "c"}, "panes": []made{{"pane_id": "c", "kind": "agent", "session_id": "loose"}}}),
			do("EditDesktopArrangement", desktop1, made{"tree": made{"type": "pane", "pane_id": "n"}, "panes": []made{{"pane_id": "n", "kind": "agent", "session_id": "three"}}}), do("EditDesktopArrangement", desktop1, made{"tree": made{"type": "split", "split_id": "s", "direction": "vertical", "ratio": 0.5, "children": []made{{"type": "pane", "pane_id": "a"}, {"type": "pane", "pane_id": "n"}}},
				"panes": []made{{"pane_id": "a", "kind": "agent", "session_id": "one"}, {"pane_id": "n", "kind": "agent", "session_id": "one"}}}), do("EditDesktopArrangement", desktop1, made{}), do("EditDesktopArrangement", "nothing", made{}), do("GetDesktop", desktop1)),
		aScene(t, "launches", aWorkProfile,
			do("LaunchDesktop", "profile-work", ""), do("LaunchDesktop", "profile-work", desktop2), do("LaunchDesktop", "profile-work", workHome), do("LaunchDesktop", "profile-work", "nothing"), do("LaunchDesktop", "profile-work", defaultProfile+"/desktop_1"), do("LaunchDesktop", "nobody", ""),
			do("PlaceLaunchedSession", launch(made{"desktop_id": desktop1, "anchor_pane_id": "b", "direction": "horizontal", "new_pane_share": 0.3, "title": " T ", "focus": true, "runtime_id": "t-new"})), do("PlaceLaunchedSession", launch(nil)), do("PlaceLaunchedSession", launch(made{"adds_terminal": true, "runtime_id": "t-second"})),
			do("PlaceLaunchedSession", launch(made{"session_id": "shell", "kind": "chat", "desktop_id": "nothing", "anchor_pane_id": "x", "focus": true})), do("RemoveLeaf", desktop2, "c"), do("PlaceLaunchedSession", launch(made{"session_id": "three", "desktop_id": "profile-work/desktop_7"})), do("PlaceLaunchedSession", launch(made{"session_id": "here", "desktop_id": desktop1})),
			do("PlaceLaunchedSession", launch(made{"session_id": "gone"})), do("PlaceLaunchedSession", launch(made{"session_id": "nobody"})), do("PlaceLaunchedSession", launch(made{"session_id": "nowhere"})), do("SessionPlacement", "loose"), do("SessionPlacement", "nobody"), do("ProfileArrangement", "profile-work")),
		aScene(t, "moves of tiles", aWorkProfile,
			do("ProfileArrangementSeq", "profile-work"), do("MoveLeaf", made{"source_desktop_id": desktop1, "target_desktop_id": desktop1, "leaf_id": "a", "anchor_id": "w", "direction": "horizontal", "before": true, "leaf_share": 0.25, "activate": true}), do("MoveLeaf", made{"source_desktop_id": desktop1, "target_desktop_id": desktop1, "leaf_id": "x", "anchor_id": "w", "direction": "vertical"}),
			do("MoveLeaf", made{"source_desktop_id": desktop1, "target_desktop_id": desktop1, "leaf_id": "a", "anchor_id": "x", "direction": "vertical"}), do("MoveLeaf", made{"source_desktop_id": desktop1, "target_desktop_id": desktop1, "leaf_id": "a", "anchor_id": "a", "direction": "vertical"}), do("MoveLeaf", made{"source_desktop_id": desktop1, "target_desktop_id": desktop2, "leaf_id": "w", "anchor_id": "c", "direction": "horizontal", "activate": true}),
			do("ProfileArrangementSeq", "profile-work"), do("ArrangementCursor.MovesSince", 0, 1), do("ArrangementCursor.MovesSince", 1, 0), do("ArrangementCursor.MovesSince", 0, 0), do("MoveLeaf", made{"source_desktop_id": desktop1, "target_shortcut_slot": 5, "leaf_id": "b", "use_active_anchor": true}), do("MoveLeaf", made{"source_desktop_id": desktop1, "leaf_id": "web"}),
			do("ProfileArrangementSeq", "profile-work"), do("ArrangementCursor.MovesSince", 0, 1), do("ArrangementCursor.MovesSince", 0, 2), do("ProfileArrangementSeq", defaultProfile), do("ArrangementCursor.MovesSince", 0, 1),
			do("MoveLeaf", made{"source_desktop_id": desktop1, "target_desktop_id": desktop2, "target_shortcut_slot": 2, "leaf_id": "a"}), do("MoveLeaf", made{"source_desktop_id": desktop1, "target_shortcut_slot": 12, "leaf_id": "a"}), do("MoveLeaf", made{"source_desktop_id": "nothing", "leaf_id": "a"}), do("MoveLeaf", made{"source_desktop_id": desktop1, "target_desktop_id": "nothing", "leaf_id": "a"}),
			do("MoveLeaf", made{"source_desktop_id": desktop1, "target_desktop_id": defaultProfile + "/desktop_1", "leaf_id": "a"}), do("MoveLeaf", made{"source_desktop_id": desktop1, "target_desktop_id": desktop1, "leaf_id": "a", "use_active_anchor": true}), do("MoveLeaf", made{"source_desktop_id": desktop1, "target_desktop_id": desktop1, "leaf_id": "x", "use_active_anchor": true}),
			do("MoveLeaf", made{"source_desktop_id": desktop1, "target_desktop_id": desktop2, "leaf_id": "x"}), do("MoveLeaf", made{"source_desktop_id": desktop1, "target_desktop_id": desktop2, "leaf_id": "a", "anchor_id": "x"}), do("Reopen"), do("ArrangementCursor.MovesSince", 0, 0)),
		aScene(t, "moves of a tile with those it dispatched", aWorkProfile,
			do("ProfileArrangementSeq", "profile-work"), do("MoveLeafGroup", made{"source_desktop_id": desktop1, "target_desktop_id": desktop2, "leaf_id": "a", "anchor_id": "c", "direction": "vertical"}, made{"two": "one", "three": "two"}), do("ProfileArrangementSeq", "profile-work"), do("ArrangementCursor.MovesSince", 0, 1), do("GetDesktop", desktop1), do("GetDesktop", desktop2)),
		aScene(t, "a move of a whole column", aWorkProfile, do("MoveLeafGroup", made{"source_desktop_id": desktop1, "target_desktop_id": desktop2, "leaf_id": "w", "anchor_id": "c", "whole_column": true, "direction": "vertical", "before": true}, made{"one": "two"}), do("GetDesktop", desktop2)),
		aScene(t, "moves of a terminal", aWorkProfile,
			do("MoveTerminalToDesktop", "t-one", "one", desktop1, ""), do("MoveTerminalToDesktop", "t-one", "one", desktop2, ""), do("MoveTerminalToDesktop", "t-two", "two", "profile-work/desktop_4", ""), do("MoveTerminalToDesktop", "t-loose", "loose", "profile-work/desktop_6", " Loose "), do("MoveTerminalToDesktop", "", "one", desktop1, ""),
			do("MoveTerminalToDesktop", "t-one", "gone", desktop1, ""), do("MoveTerminalToDesktop", "t-one", "nobody", desktop1, ""), do("MoveTerminalToDesktop", "t-one", "one", "nothing", ""), do("MoveTerminalToDesktop", "t-one", "one", defaultProfile+"/desktop_1", "")),
		aScene(t, "the profile and the names of a session", aWorkProfile,
			do("SessionProfileID", "one"), do("SessionProfileID", "nobody"), do("SessionLabels", "two"), do("SessionLabels", "nobody"), do("ApplyCopy", "home-1", []made{copiedWork("copy")}), do("SessionProfileID", "copy"), do("SessionLabels", "copy"), do("ProfileSessionIDs", "profile-work"), do("ShowSession", "copy")),
		aScene(t, "names of sessions", nil,
			do("DefaultSessionLabel", "/srv/app/", "s-1"), do("DefaultSessionLabel", "/", "s-1"), do("DefaultSessionLabel", "", "s-1"), do("DefaultSessionLabel", ".", "s-1"), do("DefaultSessionLabel", "/srv/é 日本", "s-1"),
			do("SessionLabelIsPlaceholder", " app ", "/srv/app", "x"), do("SessionLabelIsPlaceholder", "s-1a2b3c", "/srv/app", "x"), do("SessionLabelIsPlaceholder", "deploy", "/srv/app", "x"), do("SessionLabelIsPlaceholder", "abc123", "/srv/app", "x"), do("SessionLabelIsPlaceholder", "0a1b2c3d4e", "/srv/app", "x"), do("SessionLabelIsPlaceholder", "ABC-123", "/srv/app", "x"),
			do("SessionLabelIsPlaceholder", "0a1b2c3d-0a1b-4c3d", "/srv/app", "x"), do("SessionLabelIsPlaceholder", "A name", "/srv/app", "x"), do("SessionLabelIsPlaceholder", "", "/srv/app", "x"), do("SessionLabelIsPlaceholder", strings.Repeat("é", 46), "/srv/"+strings.Repeat("é", 46)+"-_ x", "x"), do("SessionLabelIsPlaceholder", strings.Repeat("a", 48), "/srv/"+strings.Repeat("a", 60), "x"), do("SessionLabelIsPlaceholder", "x", "/", "x")),
		aScene(t, "where automations and crew start", launching,
			do("LaunchDesktopItems", "profile-work"), do("LaunchDesktopItems", "nobody"), do("LaunchDesktopLabel", desktop1), do("LaunchDesktopLabel", "named"), do("LaunchDesktopLabel", "empty"), do("LaunchDesktopLabel", "nothing"),
			do("LaunchDesktopItem", "automation", "7"), do("LaunchDesktopItem", "automation", "10"), do("LaunchDesktopItem", "automation", "11"), do("LaunchDesktopItem", "crew", "bee"), do("LaunchDesktopItem", "crew", "nobody"), do("LaunchDesktopItem", "other", "x"), do("LaunchDesktopChoices", "crew", "ada"), do("LaunchDesktopChoices", "crew", "nobody"), do("ListHomeDesktop", true), do("LaunchDesktopChoices", "automation", "11"),
			do("SetLaunchDesktop", "automation", "7", made{"desktop_id": desktop2}, fact("automation.changed", "7")), do("SetLaunchDesktop", "automation", "7", made{"own": true}), do("SetLaunchDesktop", "automation", "9", made{"desktop_id": desktop2}), do("SetLaunchDesktop", "automation", "11", made{"desktop_name": " Fresh "}), do("SetLaunchDesktop", "crew", "ada", made{"desktop_name": "Third", "desktop_id": "profile-work/desktop_3"}),
			do("SetLaunchDesktop", "crew", "ada", made{"desktop_id": ""}), do("SetLaunchDesktop", "crew", "ada", made{"desktop_id": "nothing"}), do("SetLaunchDesktop", "crew", "ada", made{"desktop_id": defaultProfile + "/desktop_1"}), do("SetLaunchDesktop", "crew", "nobody", made{"own": true}), do("SetLaunchDesktop", "crew", "bee", made{"desktop_id": "missing"}), do("SetLaunchDesktop", "other", "x", made{}),
			do("RenameDesktop", "profile-work/desktop_3", "Ada's"), do("CloseDesktop", desktop2, 1), do("ProfileArrangement", "profile-work")),
		aScene(t, "sessions in the background", launching,
			do("PlaceBackgroundSession", "loose", "chat", "", "automation", "7", false), do("PlaceBackgroundSession", "shell", "agent", "t-shell", "automation", "8", false), do("ProfileArrangement", "profile-work"), do("Rows", "home.launch_desktops"), do("RemoveTerminalTile", "t-shell"), do("RemoveEmptyDesktops", 0), do("PlaceBackgroundSession", "shell", "agent", "t-shell", "crew", "cee", false),
			do("RemoveTerminalTile", "t-shell"), do("PlaceBackgroundSession", "shell", "agent", "t-shell", "crew", "cee", true), do("RemoveTerminalTile", "t-shell"), do("PlaceBackgroundSession", "shell", "agent", "t-shell", "", "", true), do("RemoveTerminalTile", "t-shell"), do("PlaceBackgroundSession", "shell", "agent", "t-shell", "crew", "nobody", false), do("RemoveTerminalTile", "t-shell"),
			do("RemoveLeaf", desktop2, "c"), do("PlaceBackgroundSession", "three", "agent", "", "crew", "bee", false), do("PlaceBackgroundSession", "here", "agent", "", "crew", "bee", true), do("PlaceBackgroundSession", "gone", "agent", "", "", "", true), do("PlaceBackgroundSession", "nobody", "agent", "", "", "", true), do("Rows", "home.doc_6"), do("RenameDesktop", desktop2, "")),
		aScene(t, "a home where every crew member starts on Home", slices.Concat(launching, inHome(`UPDATE launch_desktops SET desktop_id = 'profile-work/home'`, `UPDATE sessions SET last_desktop_id = 'profile-work/home'`)),
			do("PlaceBackgroundSession", "loose", "agent", "", "crew", "bee", false), do("PlaceBackgroundSession", "shell", "chat", "", "crew", "bee", true), do("SetLaunchDesktop", "crew", "cee", made{"desktop_id": workHome})),
		aScene(t, "settings of crew members", launching, crewSettings(fact)...),
		aScene(t, "seeds and the profiles that own them", slices.Concat(launching, aCollection(1, "core/garden", "seeds", "[]", "s-here", `{"id":"s-here","profile_id":"`+defaultProfile+`","status":"growing"}`, "s-work", `{"id":"s-work","profile_id":"profile-work","status":"growing","tender":"member:eve"}`),
			inHome(`INSERT INTO profiles (id, name, created_at, deleted_at) VALUES ('profile-gone', 'Gone', '', '2025-01-01T00:00:00Z')`, `INSERT INTO crew_members (member_key, profile_id, name) VALUES ('s-work', 'profile-work', 'S')`)), seedWrites()...),
		aScene(t, "empty desktops", launching,
			do("OnEmptyDesktop", nil), do("RemoveEmptyDesktops", int64(time.Hour)), do("RemoveEmptyDesktops", int64(time.Hour)), do("RemoveLeaf", desktop2, "c"), do("RenameDesktop", desktop2, ""), do("SetLaunchDesktop", "crew", "ada", made{"desktop_id": desktop1}), do("RemoveEmptyDesktops", 0), do("RemoveEmptyDesktops", 0), do("ProfileArrangement", "profile-work")),
		aScene(t, "terminals", slices.Concat(aWorkProfile, inHome(`INSERT INTO asks (id, session_id, address, subject, markdown, base_dir, created_at, host, answered_at, put_away) VALUES ('open', 'one', '', '', '', '', '', 'box', '', 0), ('answered', 'one', '', '', '', '', '', 'box', '2025-01-01T00:00:00Z', 0), ('away', 'one', '', '', '', '', '', 'box', '', 1)`)),
			do("OnTerminalBindings", nil), do("PlaceInAsk", "one", "t-1", "open"), do("PlaceInAsk", "one", "t-one", "open"), do("PlaceInAsk", "one", "t-1", "answered"), do("PlaceInAsk", "one", "t-1", "away"), do("PlaceInAsk", "one", "t-1", "nothing"), do("PlaceInAsk", "nobody", "t-9", "open"), do("PlaceInMoveCheck", "one", "t-2", "check"), do("PlaceInMoveCheck", "three", "t-3", "check-2"), do("PlaceInMoveCheck", "nobody", "t-9", "check"),
			do("PlaceInChatSignIn", "two", "t-3", made{"agent": "claude"}), do("PlaceInChatSignIn", "two", "t-4", made{"agent": "codex"}), do("PlaceInMoveCheck", "three", "t-5", "check-3"), do("PlaceInChatSignIn", "nobody", "t-9", made{"agent": "codex"}), do("TerminalsOfMoveChecks", "box"), do("TerminalsOfMoveChecks", "x"), do("TerminalsOfAllMoveChecks"), do("TerminalsOfClosedAsks"), do("Rows", "home.terminal_bindings")),
		aScene(t, "terminals of asks that closed", slices.Concat(aWorkProfile, inHome(`UPDATE terminal_bindings SET ask_id = 'nothing' WHERE session_id = 'one'`)), do("TerminalsOfClosedAsks")),
		aScene(t, "recipients in the garden", slices.Concat(aWorkProfile, inHome(
			`INSERT INTO delegation_operations (request_id, operation_id, request_json, state, progress, session_id, created_at, updated_at) VALUES ('1', '1', '{"profile_id":"profile-x"}', 'accepted', '', 'one', '', ''), ('2', '2', '{"profile_id":"profile-x"}', 'preparing', '', 'early', '', ''), ('3', '3', '{}', 'accepted', '', 'early-2', '', ''), ('4', '4', '{"profile_id":"profile-x"}', 'done', '', 'late', '', '')`)),
			do("GardenSessionProfileIDs", []string{"one", "gone", "early", "early-2", "late", "nobody"}), do("GardenSessionProfileIDs", []string{})),
		aScene(t, "the end of the migration", launching, do("FinishPendingProfileMigration"), do("Rows", "home.profile_migration"), do("FinishPendingProfileMigration")),
		aScene(t, "a migration that waits for places", slices.Concat(launching, inHome(`UPDATE profile_migration SET phase = 'placement_required', imported_groups = '{"profile_id":"profile-work","groups":[{"id":"g-1","title":"One","directory":"/srv","desktop_id":"`+desktop1+`","leaf_ids":["a","b"]},{"id":"g-2","title":"Two","directory":"/srv","desktop_id":"`+desktop2+`","leaf_ids":["c"]},{"id":"g-3","title":"Three","directory":"/srv","desktop_id":"`+desktop1+`","leaf_ids":["web"]}]}',
			draft = '{"desktops":[{"key":"k-1","desktop_id":"`+desktop2+`","tree":{"direction":"vertical","ratio":0.6,"children":[{"group":"g-1"},{"group":"g-2"}]}},{"key":"k-2","shortcut_slot":6,"tree":{"group":"g-3"}}]}'`)),
			do("DeleteProfile", "profile-work", 1, 0), do("RemoveEmptyDesktops", 0), do("FinishPendingProfileMigration"), do("Rows", "home.profile_migration")),
		aScene(t, "a migration that cannot be read", inHome(`UPDATE profile_migration SET phase = 'placement_required', imported_groups = 'x'`, `INSERT INTO profiles (id, name, created_at) VALUES ('profile-work', 'Work', '')`), do("FinishPendingProfileMigration"), do("DeleteProfile", "profile-work", 1, 0)),
		aScene(t, "two delegates of one agent that move together", aWorkProfile, do("PlaceLaunchedSession", launch(made{"desktop_id": desktop1})),
			do("MoveLeafGroup", made{"source_desktop_id": desktop1, "target_desktop_id": desktop2, "leaf_id": "a", "anchor_id": "c", "direction": "vertical"}, made{"two": "one", "loose": "one"}), do("GetDesktop", desktop2)),
		aScene(t, "a session whose older terminal is popped out", aWorkProfile, do("PlaceLaunchedSession", launch(made{"session_id": "one", "desktop_id": desktop2, "adds_terminal": true, "runtime_id": "t-second"})),
			do("PopOutLeaf", desktop1, "a", made{"width": 3, "height": 2}), do("ShowSession", "one")),
		aScene(t, "a desktop made after the first is closed", aWorkProfile, do("ListHomeDesktop", true), do("CloseDesktop", desktop1, 3), do("CreateDesktop", "profile-work", "", 1, false), do("ProfileArrangement", "profile-work")),
		aScene(t, "a migration that nothing records", inHome(`DELETE FROM profile_migration`), do("FinishPendingProfileMigration")),
		aScene(t, "a deleted profile", everythingOf(),
			do("ProfileChiefs"), do("DeleteProfile", "profile-old", 2, 0), do("DeleteProfile", "profile-old", 1, 3), do("DeleteProfile", "nobody", 1, 0), do("DeleteProfile", "profile-old", 1, 0, made{"ask_closed": "ask.closed", "phones_changed": "phones.changed", "profile_deleted": "profile.deleted"}), do("LiveProfile", "profile-old"), do("GetProfile", "profile-old"), do("CreateDesktop", "profile-old", "", 0, true), do("SetProfileSetting", "profile-old", "k", "v"),
			do("ListProfiles", false), do("DeleteProfile", defaultProfile, 1, 0), do("DeleteProfile", "profile-kept", 1, 0)),
		aScene(t, "a profile that holds something", slices.Concat(launching, aCollection(1, "core/garden", "seeds", "[]", "s-1", `{"profile_id":"profile-work","status":"growing"}`, "s-2", `{"profile_id":"profile-work","status":"composted"}`), inHome(`INSERT INTO delegation_operations (request_id, operation_id, request_json, state, progress, session_id, created_at, updated_at) VALUES ('1', '1', '{"profile_id":"profile-work"}', 'accepted', '', '', '', '')`)),
			do("DeleteProfile", "profile-work", 1, 2)),
		aScene(t, "rows that cannot be read", slices.Concat(aWorkProfile, inHome(`UPDATE desktops SET tree_json = 'x' WHERE id = 'named'`, `UPDATE desktops SET focus_history = 'x' WHERE id = 'empty'`, `UPDATE desktops SET tree_json = '{"type":"split","split_id":"s","direction":"x"}' WHERE id = 'profile-work/desktop_2'`, `UPDATE sessions SET profile_id = 'profile-x' WHERE id = 'one'`)),
			do("GetDesktop", "named"), do("GetDesktop", "empty"), do("ProfileArrangement", "profile-work"), do("GetDesktop", desktop2), do("RemoveTerminalTile", "t-three"), do("ShowSession", "one"), do("RemoveLeaf", desktop1, "w"), do("MoveLeaf", made{"source_desktop_id": desktop1, "target_desktop_id": desktop2, "leaf_id": "a"})),
	)
}

func crewSettings(fact func(name, subject string) made) []storeplay.Call {
	do, at := storeplay.Do, "2025-02-01T00:00:00Z"
	write := func(id, body string, expected any, setting made, extra ...any) storeplay.Call {
		write, changed := aDocument("doc_6", "core/crew", "members", id, body)
		write["expected"] = expected
		return do("CommitCrewSettings", append([]any{write, changed, at, setting}, extra...)...)
	}
	return []storeplay.Call{
		write("ada", `{"name":"Ada <1>"}`, 1, made{"own": true}, fact("crew.updated", "ada"), fact("again", "ada")), write("ada", `{"name":"Late"}`, 1, made{"own": true}), write("bee", `{"name":"Bee"}`, nil, made{"desktop_name": "Bee's"}), write("cee", `{"name":"Cee"}`, 0, made{"desktop_id": desktop1}),
		write("nobody", "{}", nil, made{"own": true}), write("ada", "[1", nil, made{"own": true}), write("ada", "{}", nil, made{"desktop_id": "nothing"}), do("Rows", "home.doc_6"), do("Rows", "home.launch_desktops"),
		do("Home.Fence"), write("bee", "{}", nil, made{"own": true}), do("Lift"), write("bee", "{}", nil, made{"own": true}),
	}
}

func seedWrites() []storeplay.Call {
	seed := func(id, body string) storeplay.Call {
		write, changed := aDocument("doc_1", "core/garden", "seeds", id, body)
		return storeplay.Do("CommitCrewSettings", write, changed, "2025-02-01T00:00:00Z", made{"own": true})
	}
	work := func(more string) string {
		return `{"id":"s-work","profile_id":"profile-work","status":"growing"` + more + `}`
	}
	return []storeplay.Call{
		seed("s-work", "x"), seed("s-work", `{"id":"s-work"}`), seed("s-new", `{"id":"s-new","profile_id":"nobody"}`), seed("s-new", `{"id":"s-new","profile_id":"profile-gone"}`), seed("s-here", `{"id":"s-here","profile_id":"profile-work"}`),
		seed("s-work", work(`,"tender":"member:eve"`)), seed("s-work", work(`,"tender":"session:here"`)), seed("s-work", work(`,"tender":"session:nowhere"`)), seed("s-work", work(`,"tender":"session:nobody"`)), seed("s-work", work(`,"tender":"member:eve"`)), seed("s-work", work(`,"tender":"member:ada"`)), seed("s-work", work(`,"tender":"member:eve"`)),
		seed("s-work", work(`,"edges":[{"type":"blocks","to":"nothing"},{"type":"blocks","to":"s-here"}]`)), seed("s-work", work(`,"tender":"session:one","edges":[{"type":"blocks","to":"nothing"}]`)), storeplay.Do("Rows", "home.doc_1"),
	}
}
