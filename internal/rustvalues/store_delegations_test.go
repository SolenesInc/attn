package rustvalues

import (
	"testing"

	"github.com/victorarias/attn/internal/docstore"
	"github.com/victorarias/attn/internal/store"
	"github.com/victorarias/attn/internal/storeplay"
)

const (
	theFirstProfile           = "profile-00000000-0000-0000-0000-000000000000"
	delegationGoneProfile     = `INSERT INTO profiles (id, name, created_at, deleted_at) VALUES ('profile-gone', 'Gone <1>', '2025-01-01T00:00:00Z', '2025-02-01T00:00:00Z')`
	delegationCollection      = `INSERT INTO document_collections (id, namespace, collection, fields_json, updated_at) VALUES (100, 'made', 'things', '[]', '2025-01-01T00:00:00Z')`
	delegationCollectionTable = `CREATE TABLE doc_100 (id TEXT NOT NULL PRIMARY KEY, body TEXT NOT NULL, rev INTEGER NOT NULL DEFAULT 1, created_at TEXT NOT NULL, updated_at TEXT NOT NULL) WITHOUT ROWID`
)

func TestTheStoresDelegationsAreAsRustsTestsSay(t *testing.T) {
	var scenesOfDelegations []scene
	scenesOfDelegations = append(scenesOfDelegations, delegationOperationScenes(t)...)
	scenesOfDelegations = append(scenesOfDelegations, delegationPreferenceScenes(t)...)
	scenesOfDelegations = append(scenesOfDelegations, delegationGardenScenes(t)...)
	scenesOfDelegations = append(scenesOfDelegations, delegationWaitScenes(t)...)
	scenesOfDelegations = append(scenesOfDelegations, delegationSmallTableScenes(t)...)
	matchesScenes(t, "delegations", scenesOfDelegations...)
}

func delegationClaim(request, operation, session, seed, body, preferences string, tender any) storeplay.Call {
	return storeplay.Do("ClaimDelegationOperationWithHandoverSnapshot", request, operation, session, "chief", seed, body, preferences, "base", "parent", made{"SeedRev": 3, "Tender": tender}, "2025-01-01T00:00:01.5Z")
}

func delegationOperationScenes(t *testing.T) []scene {
	do := storeplay.Do
	at := "2025-01-01T00:00:02Z"
	inWork := `{"profile_id":"profile-work","assignment":{"kind":"seed"},"note":"a <b> & c"}`
	resolved := `{"builtin":"builder","selection":{"harness":"claude","model":"m","effort":""},"role_name":" Builder <1> ","role_icon":"hammer","instructions":"go","revision":1}`
	preferences := made{"revision": 0, "enabled": true, "roles": []any{}, "workflow_skill_enabled": true, "fallback": made{"selection": made{"harness": "claude", "model": "", "effort": ""}, "instructions": ""}}
	result := made{"agent": "claude", "branch": "feature", "checkout": "worktree", "directory": "/srv/w", "effort": "high", "model": "m", "seed_id": "s-result", "session_id": "session-1", "worktree_created": true}
	states := func(id string) []storeplay.Call {
		return []storeplay.Call{do("DelegationSessionReserved", id), do("SessionDelegated", id)}
	}
	update := func(id, state, progress, profile, seed, worktree string, result, failure any) storeplay.Call {
		return do("UpdateDelegationOperation", id, state, progress, profile, seed, worktree, result, failure, at)
	}
	life := []storeplay.Call{
		delegationClaim("op-mine", "op-1", "session-1", "", inWork, "", ""),
		do("GetDelegationOperation", "request-1"),
		do("PendingDelegationOperations"),
		delegationClaim("request-1", "op-1", "session-1", "s-1", inWork, "", "session:before"),
		delegationClaim("request-1", "op-other", "session-9", "s-9", inWork, "", ""),
		delegationClaim("request-1", "op-other", "session-9", "s-9", `{}`, "", ""),
		delegationClaim("request-2", "op-2", "session-2", "s-1", `{"assignment":{"kind":"seed"}}`, "", ""),
		delegationClaim("request-2", "op-1", "session-2", "", `{}`, "", ""),
		delegationClaim("request-3", "op-3", "session-3", "", `{"profile_id":"nobody"}`, "", ""),
		delegationClaim("request-3", "op-3", "session-3", "", `{"profile_id":"profile-gone"}`, "", ""),
		delegationClaim("request-3", "op-3", "session-3", "s-3", `{"profile_id":null,"assignment":null}`, "", ""),
		delegationClaim("request-4", "op-4", "session-4", "s-4", `{"assignment":{"kind":""}}`, "", ""),
		delegationClaim("request-5", "op-5", "session-5", "", `null`, "", ""),
		do("GetDelegationOperation", "op-1"),
		do("GetDelegationOperation", "request-3"),
		do("GetDelegationOperation", "request-4"),
		do("GetDelegationOperation", "nothing"),
		do("RecordDelegationResolution", "request-1", "s-new", "/srv/app", "main", "abc", "note-1", at),
		do("RecordDelegationResolution", "op-1", "", "", "", "", "", at),
		do("RecordDelegationResolution", "nothing", "s", "d", "b", "c", "n", at),
		do("MarkDelegationWorktreeOwned", "request-1", "/srv/w <1>", "token", at),
		do("MarkDelegationWorktreeOwned", "nothing", "p", "t", at),
		do("GetDelegationOperation", "request-1"),
		do("PendingDelegationOperations"),
		update("request-1", "preparing", "working", "", "", "", nil, nil),
		do("GetDelegationOperation", "request-1"),
		update("request-1", "completed", "done", "profile-other", "", "/srv/w2", result, nil),
		do("GetDelegationOperation", "request-1"),
		update("request-3", "completed", "done", "", "s-kept", "", result, nil),
		update("request-2", "preparing", "nothing to change", "", "", "", nil, nil),
		delegationClaim("request-6", "op-6", "session-6", "s-1", `{"assignment":{"kind":"seed"}}`, "", ""),
		update("nothing", "failed", "x", "", "", "", nil, "x"),
		do("PendingDelegationOperations"),
	}
	life = append(life, states("session-1")...)
	life = append(life, states(" session-4 ")...)
	life = append(life, states("nobody")...)
	life = append(life, states("  ")...)

	failures := []storeplay.Call{delegationClaim("request", "op-1", "session-1", "", `{}`, "", "")}
	for _, said := range []string{
		"a retired implicit launch contract: worktree", "base ref is gone", "an active Attn session holds it", "worktree is dirty", "checkout failed",
		"branch mismatch", "local branch is behind", `branch "x" already exists`, `the file already exists`, "seed is closed", "handover refused",
		"another holder", "spawn failed", "no first turn", "the agent exited", "something else <&>", "",
	} {
		failures = append(failures, update("request", "failed", "failed", "", "", "", nil, said), do("GetDelegationOperation", "request"))
	}
	failures = append(failures, states("session-1")...)

	sessions := inHome(
		`INSERT INTO sessions (id, user_label, directory, host, closed_at) VALUES ('session-1', 'One', '/srv', 'm', ''), ('session-2', 'Two', '/srv', 'm', ''), ('session-3', 'Three', '/srv', 'm', ''), ('closed', 'Closed', '/srv', 'm', '2025-01-02T00:00:00Z')`)
	row := func(request, session, preferences, created string) string {
		return `INSERT INTO delegation_operations (request_id, operation_id, request_json, state, progress, session_id, resolved_preferences, created_at, updated_at) VALUES ('` +
			request + `', 'op-` + request + `', '{}', 'completed', 'done', '` + session + `', '` + preferences + `', '` + created + `', '` + created + `')`
	}
	roles := append(sessions, inHome(
		row("a", "session-1", resolved, "2025-01-01T00:00:01.000000000Z"),
		row("b", "session-2", resolved, "2025-01-01T00:00:01.000000000Z"),
		row("c", "session-2", `{"role_name":"  "}`, "2025-01-02T00:00:01.000000000Z"),
		row("d", "session-3", `{"role_name":"First"}`, "2025-01-01T00:00:01.000000000Z"),
		row("e", "session-3", `{"role_name":"Last","role_icon":""}`, "2025-01-02T00:00:01.000000000Z"),
		row("f", "closed", resolved, "2025-01-01T00:00:01.000000000Z"),
		row("g", "session-1", "", "2025-01-03T00:00:01.000000000Z"),
		row("h", "elsewhere", "not json", "2025-01-01T00:00:01.000000000Z"))...)

	ended := func(request, result, failure string) string {
		return `INSERT INTO delegation_operations (request_id, operation_id, request_json, state, progress, session_id, result_json, error, created_at, updated_at) VALUES ('` +
			request + `', 'op-` + request + `', '{}', 'failed', 'failed', 'session-1', '` + result + `', ` + failure + `, 'then', 'then')`
	}

	return []scene{
		aScene(t, "operations that an earlier daemon ended", inHome(
			ended("raw", "", `CAST(x'67697420ff2073616964' AS TEXT)`), ended("empty", `{}`, `''`),
			ended("partial", `{"session_id":"session-1","branch":null,"seed_id":"s-1","ticket_id":"t-1"}`, `''`), ended("damaged", `{"session_id":5}`, `''`)),
			do("GetDelegationOperation", "raw"), do("GetDelegationOperation", "empty"), do("GetDelegationOperation", "partial"), do("GetDelegationOperation", "damaged")),
		aScene(t, "the life of delegation operations", inHome(aWorkProfileOfActivity, delegationGoneProfile), life...),
		aScene(t, "what a failure is called", nil, failures...),
		aScene(t, "a claim with resolved preferences", nil,
			delegationClaim("request-1", "op-1", "session-1", "", `{}`, resolved, ""),
			do("SaveDelegationPreferences", preferences, made{"Origin": "settings"}),
			delegationClaim("request-1", "op-1", "session-1", "", `{}`, resolved, ""),
			delegationClaim("request-2", "op-2", "session-2", "", `{}`, `{"revision":7}`, ""),
			delegationClaim("request-3", "op-3", "session-3", "", `{}`, "null", ""),
			delegationClaim("request-1", "op-1", "session-1", "", `{}`, `{"revision":7}`, ""),
			do("SessionDelegationRole", "session-1"), do("SessionDelegationRoles")),
		aScene(t, "the roles of sessions", roles,
			do("SessionDelegationRoles"), do("SessionDelegationRole", "session-1"), do("SessionDelegationRole", "session-2"),
			do("SessionDelegationRole", "session-3"), do("SessionDelegationRole", "closed"), do("SessionDelegationRole", "nobody"), do("DelegationSessionReserved", "session-1"), do("SessionDelegated", "session-1")),
		aScene(t, "damaged operations", inHome(
			`INSERT INTO delegation_operations (request_id, operation_id, request_json, state, progress, session_id, handover_tender, created_at, updated_at) VALUES ('who', 'op-who', '{}', 'accepted', '', 's', 'nobody at all', 'then', 'then')`,
			`INSERT INTO delegation_operations (request_id, operation_id, request_json, state, progress, session_id, ticket_id, error, result_json, created_at, updated_at) VALUES ('null', 'op-null', 'not json', 'failed', '', 's', 'seed', 'broke', 'null', 'then', 'then')`),
			do("GetDelegationOperation", "who"), do("PendingDelegationOperations"), do("GetDelegationOperation", "null"),
			delegationClaim("who", "op-who", "s", "", `{}`, "", ""), delegationClaim("null", "op-null", "s", "", "not json", "", "")),
	}
}

func delegationPreferenceScenes(t *testing.T) []scene {
	do := storeplay.Do
	note := made{"Origin": "cli <a>", "Message": "why & how " + string(rune(0x2028))}
	selection := made{"harness": "claude", "model": "claude-a", "effort": "high"}
	config := func(revision int, instructions string) made {
		return made{
			"revision": revision, "enabled": true, "workflow_skill_enabled": true,
			"fallback": made{"selection": made{"harness": "codex", "model": "", "effort": "", "kind": "chat"}, "instructions": instructions},
			"roles": []any{
				made{"id": "builder", "builtin": "builder", "name": "", "icon": "", "description": "", "instructions": "", "enabled": true, "default_choice_id": "one",
					"choices": []any{made{"id": "one", "name": "One <1>", "when": "", "selection": selection}}},
				made{"id": "own", "name": "Own & <only>", "icon": "x", "description": "é 日本", "instructions": "line\nline \"quoted\"", "enabled": false, "default_choice_id": "two",
					"choices": []any{made{"id": "two", "name": "Two", "when": "always", "selection": selection}}},
			},
		}
	}
	save := func(revision int, instructions string) storeplay.Call {
		return do("SaveDelegationPreferences", config(revision, instructions), note)
	}
	broken := config(0, "x")
	broken["roles"] = []any{made{"id": "Bad id", "name": "x"}}
	stored := func(revision, parent, config string) string {
		return `INSERT INTO delegation_preference_revisions (revision, parent, config, created_at) VALUES (` + revision + `, ` + parent + `, '` + config + `', '2025-01-01T00:00:00Z')`
	}
	return []scene{
		aScene(t, "the history of the delegation preferences", nil,
			do("GetDelegationPreferences"), do("DelegationPreferencesHistory", 5), do("RollbackDelegationPreferences", nil, note), do("RollbackDelegationPreferences", 0, note),
			do("RollbackDelegationPreferences", 3, note), do("SaveDelegationPreferences", broken, note), save(1, "early"),
			save(0, "first"), save(0, "stale"), save(1, "second"), do("GetDelegationPreferences"), do("DelegationPreferencesHistory", 5), do("DelegationPreferencesHistory", 1), do("DelegationPreferencesHistory", 0),
			do("RollbackDelegationPreferences", nil, note), do("GetDelegationPreferences"), do("RollbackDelegationPreferences", 3, note), do("RollbackDelegationPreferences", 9, note),
			do("RollbackDelegationPreferences", 2, note), do("RollbackDelegationPreferences", 0, note), do("RollbackDelegationPreferences", nil, note), do("DelegationPreferencesHistory", 10), do("DelegationPreferencesHistory", 2), do("Reopen"), do("GetDelegationPreferences")),
		aScene(t, "stored preferences with gaps and damage", inHome(
			stored("2", "1", "null"), stored("4", "3", `{"enabled":true,"roles":null,"revision":99,"unknown":1,"fallback":null}`), stored("6", "NULL", `{"roles":[{"id":"Bad id"}]}`)),
			do("GetDelegationPreferences"), do("DelegationPreferencesHistory", 5), do("RollbackDelegationPreferences", nil, note), do("RollbackDelegationPreferences", 4, note), do("RollbackDelegationPreferences", 2, note)),
		aScene(t, "a history with a gap", inHome(stored("2", "1", `{"enabled":true}`), stored("4", "3", "null")),
			do("DelegationPreferencesHistory", 5), do("RollbackDelegationPreferences", nil, note), do("RollbackDelegationPreferences", 2, note), do("DelegationPreferencesHistory", 5)),
	}
}

func delegationGardenScenes(t *testing.T) []scene {
	do := storeplay.Do
	at := "2025-01-01T00:00:01.5Z"
	one, two, member, tended := "session:one", "session:two", "member:mary", "seed:s-9"
	handle := func(seq int, seed, event, text, bell string, to ...string) storeplay.Call {
		var deliveries []any
		for n, to := range to {
			deliveries = append(deliveries, made{"To": to, "ItemID": "item-" + seed + "-" + event + "-" + string(rune('a'+n))})
		}
		return do("HandleGardenSeedEvent", seq, seed, event, text, bell, deliveries, at)
	}
	reads := []storeplay.Call{
		do("PendingGardenSeedMailboxItems"), do("PendingGardenSeedBellNames"), do("UnreadGardenSeedMailboxItems", one), do("UnreadGardenSeedMailboxItems", tended), do("UnreadAuthorizations"),
	}
	events := []storeplay.Call{
		handle(0, "s-1", "note_added", "x", "note"), handle(-4, "", "", "", ""), handle(1, "", "note_added", "x", "note"), handle(1, "s-1", "", "x", "note"),
		handle(1, "s-1", "note_added", "x", "", one), do("HandleGardenSeedEvent", 1, "s-1", "note_added", "x", "note", []any{made{"To": one, "ItemID": ""}}, at),
		handle(1, "s-1", "note_added", "x", "note", one, two, one),
		handle(1, "s-1", "tended", "tended <1>", "tended", one, member, tended),
		handle(1, "s-1", "harvested", "again", "harvested", one),
		handle(2, "s-1", "note_added", "weaker", "note", one),
		handle(3, "s-1", "harvested", "stronger", "harvested", one, two),
		handle(4, "s-2", "note_added", "quiet", ""),
		handle(5, "s-2", "made_up", "unknown", "made", one),
		handle(6, "s-2", "note_added", "known", "note", one),
	}
	events = append(events, reads...)
	events = append(events, do("Rows", "home.inbox_items"))
	waiting := inHome(
		`INSERT INTO inbox_items (id, address, kind, coalesce_key, created_at) VALUES ('a', 'session:one', 'authorization', 'key <1>', 'then'), ('b', 'member:mary', 'authorization', '', 'then'), ('c', 'session:one', 'peer_message', '', 'then')`,
		`INSERT INTO inbox_items (id, address, kind, source_id, coalesce_key, bell_name, created_at, notified_at, read_at) VALUES ('d', 'session:one', 'garden_seed', 's-read', 's-read', 'note', 'then', 'then', 'then')`)
	return []scene{
		aScene(t, "who watches a seed", nil,
			do("GardenSeedWatching", one, "s-1"), do("SetGardenSeedWatch", one, "s-1", true, at), do("SetGardenSeedWatch", one, "s-1", true, at), do("GardenSeedWatching", one, "s-1"),
			do("SetGardenSeedWatch", member, "s-1", true, at), do("SetGardenSeedWatch", one, "s-2", true, at), do("GardenSeedWatches", "s-1", "s-2", "s-none"), do("GardenSeedWatches"),
			do("GardenSeedsWatchedBy", one), do("GardenSeedsWatchedBy", two), do("SetGardenSeedWatch", one, "s-1", false, at), do("SetGardenSeedWatch", one, "s-1", false, at), do("GardenSeedWatches", "s-1")),
		aScene(t, "a damaged watcher", inHome(`INSERT INTO garden_seed_watches VALUES ('who <1>', 's-1', 'then')`),
			do("GardenSeedWatches", "s-2"), do("GardenSeedWatches", "s-1"), do("GardenSeedWatching", one, "s-1")),
		aScene(t, "seed events in the mailboxes", nil, events...),
		aScene(t, "what is unread", waiting, reads...),
		aScene(t, "damaged addresses", inHome(`INSERT INTO inbox_items (id, address, kind, created_at) VALUES ('a', 'user', 'authorization', 'then'), ('b', 'nowhere', 'garden_seed', 'then')`), reads...),
	}
}

func delegationWaitScenes(t *testing.T) []scene {
	do := storeplay.Do
	now := "2025-03-01T00:00:00.25Z"
	setAt := "2025-02-01T10:00:00.5Z"
	wait := func(seed, profile, tender, deadline, conditions, ended string) string {
		return `INSERT INTO seed_waits (seed_id, profile_id, tender, note, deadline, conditions, set_at, set_by, ended) VALUES ('` + seed + `', '` + profile + `', '` + tender +
			`', 'note <1>', ` + deadline + `, '` + conditions + `', '2025-02-01T10:00:00.5Z', 'user', '` + ended + `')`
	}
	closes := `[{"kind":"seed_closes","target":"s-closed"},{"kind":"pull_request","target":"pr-1"}]`
	ended := func(at string) string {
		return `{"at":"` + at + `","cause":"message","detail":"d","woke":"session:one"}`
	}
	waits := inHome(
		wait("s-1", "profile-work", "session:one", "1740787200", closes, ""),
		wait("s-2", theFirstProfile, "member:mary", "1740787201", "[]", ""),
		wait("s-3", "profile-work", "session:one", "-62135596800", "null", ended("2025-02-10T00:00:00Z")),
		wait("s-4", "profile-work", "session:one", "-5", closes, ended("2025-02-20T00:00:00.000000001+01:00")),
		wait("s-5", "profile-work", "", "0", "[]", "null"),
		"UPDATE seed_waits SET resume_blocked_reason = 'left over' WHERE seed_id = 's-4'")
	reads := []storeplay.Call{
		do("SeedWait", "s-1"), do("SeedWait", "s-3"), do("SeedWait", "s-5"), do("SeedWait", "nothing"),
		do("SeedWaits", "2025-02-19T23:00:00Z"), do("SeedWaits", "2025-02-19T23:00:00.1Z"), do("SeedWaits", ""), do("SeedWaits", "2025-03-01T00:00:00Z"),
		do("AnyOpenSeedWait"), do("BlockSeedWaitResume", "s-1", "no <way>"), do("BlockSeedWaitResume", "s-1", "no <way>"), do("BlockSeedWaitResume", "s-3", "ended"), do("BlockSeedWaitResume", "nothing", "x"),
		do("SeedWait", "s-1"), do("UnblockSeedWaitResume", "s-1"), do("UnblockSeedWaitResume", "s-1"), do("UnblockSeedWaitResume", "s-4"), do("SeedWait", "s-4"),
		do("DueSeedWaits", now), do("DueSeedWaits", "2025-02-28T23:59:59.999Z"), do("DueSeedWaits", "1969-12-31T23:59:59.5Z"), do("DueSeedWaits", "1969-12-31T23:59:54.5Z"),
		do("WaitsNaming", "s-closed"), do("WaitsNaming", "pr-1"), do("WaitsNaming", "nothing"),
		do("OpenWaitsTendedBy", "profile-work", "session:one"), do("OpenWaitsTendedBy", theFirstProfile, "member:mary"), do("OpenWaitsTendedBy", "profile-work", "session:two"),
	}
	item := func(id, to, key string) made {
		return made{"ID": id, "To": to, "Kind": "maintenance_prompt", "Text": "wake <up>", "Hint": "hint", "Source": "s-1", "Key": key}
	}
	wake := func(id, key, set string, replace bool, existing string) storeplay.Call {
		return do("PostWaitWake", item(id, "seed:s-1", key), "s-1", set, now, replace, existing)
	}
	mail := inHome(
		`INSERT INTO inbox_items (id, address, kind, coalesce_key, created_at, attempts, attempted_at) VALUES ('tried', 'seed:s-1', 'peer_message', '', 'then', 3, 'then')`,
		`INSERT INTO inbox_items (id, address, kind, created_at, notified_at, read_at) VALUES ('read', 'seed:s-1', 'peer_message', 'then', 'then', 'then')`,
		`INSERT INTO inbox_delivery VALUES ('seed:s-1', 'then'), ('seed:s-2', 'then')`)
	posted := []storeplay.Call{
		wake("w1", "wait-deadline", "2025-02-01T10:00:00Z", false, ""), do("PostWaitWake", item("w1", "seed:s-9", ""), "s-9", setAt, now, false, ""), wake("w3", "wait-deadline", setAt, false, "read"), wake("w1", "wait-deadline", setAt, false, "tried"),
		wake("w1", "wait-deadline", setAt, false, ""), wake("w1", "wait-deadline", setAt, false, ""), wake("w2", "wait-deadline", setAt, false, "nothing"),
		wake("read", "", setAt, true, ""), wake("tried", "", setAt, true, ""), wake("new", "wait-deadline", setAt, true, ""), wake("read", "", setAt, false, ""),
		do("Rows", "home.inbox_delivery"),
		do("InboxItemsByID", []string{"w2", "new", "tried", "nothing", "new"}), do("InboxItemsByID", []string{}), do("InboxItemsByID", []string{"nothing"}),
	}
	absent, one, seven := docstore.ExpectAbsent, int64(1), int64(7)
	commit := func(id, body string, deleted bool, expected *int64) made {
		var bytes []int
		for _, b := range []byte(body) {
			bytes = append(bytes, int(b))
		}
		return made{
			"Write": made{"Schema": made{"namespace": "made", "collection": "things"}, "ID": id, "Body": bytes, "Delete": deleted, "Expected": expected},
			"Fact":  store.DocumentChangedFact("made", "things", id, deleted),
		}
	}
	write := func(id, body string, expected *int64) made { return commit(id, body, false, expected) }
	remove := func(id string) made { return commit(id, "", true, nil) }
	change := func(effects made, commits ...made) storeplay.Call {
		events := []any{made{"name": "seed.changed", "subject": "s-1", "payload": `{"a":"<b>"}`, "source": "garden", "CreatedAt": "2024-01-01T00:00:00Z"}}
		return do("CommitSeedChange", commits, events, effects, now)
	}
	newWait := made{"ProfileID": "profile-work", "Tender": "session:two", "note": "again <&> " + string(rune(0x2028)), "deadline": "2025-04-01T00:00:00.9Z", "set_at": setAt, "set_by": "session:two",
		"conditions": []any{made{"kind": "seed_closes", "target": "s-<2>"}}}
	nobodyWaits := made{"ProfileID": "profile-work", "Tender": "", "note": "x", "deadline": setAt, "set_at": setAt, "set_by": "user"}
	unset := made{"ProfileID": "profile-work", "Tender": "session:two", "note": "x", "deadline": setAt, "set_at": setAt, "set_by": "", "conditions": nil}
	ending := func(unless any) made {
		return made{"End": made{"at": now, "cause": "new_tender"}, "UnlessTender": unless}
	}
	wakeKey := made{"To": "seed:s-1", "Kind": "maintenance_prompt", "Key": "wait-deadline"}
	changes := []storeplay.Call{
		change(made{"SeedID": "s-1", "Post": item("unwritten", "session:one", "")}),
		change(made{"SeedID": "s-1", "Wait": newWait}, write("a", `{"n":1}`, &absent)),
		change(made{"SeedID": "s-1", "Post": item("refused", "session:one", "")}, write("a", `{"n":2}`, &absent)),
		change(made{"SeedID": "s-1", "Post": item("refused", "session:one", "")}, write("b", `{}`, nil), write("a", `{}`, &seven)),
		change(made{"SeedID": "s-1", "Post": item("refused", "session:one", "")}, write("missing", `{}`, &one)),
		change(made{"SeedID": "s-1", "Post": item("posted", "session:one", "k"), "Withdraw": wakeKey, "End": ending("session:two")}, write("a", `{"n":3}`, &one), write("b", `{"n":4}`, nil)),
		do("SeedWait", "s-1"),
		change(made{"SeedID": "s-1", "Post": item("replaced", "session:one", "k"), "End": ending("session:one")}, remove("b")),
		do("SeedWait", "s-1"),
		change(made{"SeedID": "s-1", "End": ending(nil)}, remove("b")),
		change(made{"SeedID": "s-1", "Wait": nobodyWaits}, write("c", `{}`, nil)),
		change(made{"SeedID": "s-1", "Wait": unset}, write("c", `{}`, nil)),
		change(made{"SeedID": "s-1", "Wait": newWait, "End": ending(nil)}, write("c", `{}`, nil)),
		do("SeedWait", "s-1"), do("Rows", "home.doc_100"),
	}
	seedWrite := func(id, body string) made {
		commit := write(id, body, nil)
		commit["Write"].(made)["Schema"] = made{"namespace": "core/garden", "collection": "seeds"}
		commit["Fact"] = store.DocumentChangedFact("core/garden", "seeds", id, false)
		return commit
	}
	seedCollection := inHome(aWorkProfileOfActivity,
		`INSERT INTO document_collections (id, namespace, collection, fields_json, updated_at) VALUES (1, 'core/garden', 'seeds', '[]', '2025-01-01T00:00:00Z')`,
		`CREATE TABLE doc_1 (id TEXT NOT NULL PRIMARY KEY, body TEXT NOT NULL, rev INTEGER NOT NULL DEFAULT 1, created_at TEXT NOT NULL, updated_at TEXT NOT NULL) WITHOUT ROWID`)
	damaged := inHome(
		wait("tender", "p", "nobody at all", "1", "[]", ""),
		`INSERT INTO seed_waits (seed_id, profile_id, tender, note, deadline, set_at, set_by) VALUES ('setter', 'p', 'session:one', 'n', 1, '2025-02-01T10:00:00Z', 'seed:s-1')`)
	return []scene{
		aScene(t, "the waits of seeds", waits, reads...),
		aScene(t, "a mailbox text that is not text", inHome(`INSERT INTO inbox_items (id, address, kind, text, created_at) VALUES ('bytes', 'session:here', 'seed_update', CAST(x'61ff62' AS TEXT), '2025-01-01T00:00:00.000000000Z')`),
			do("InboxItemsByID", []string{"bytes"})),
		aScene(t, "damaged waits", damaged, do("SeedWait", "tender"), do("SeedWait", "setter"), do("SeedWaits", ""), do("AnyOpenSeedWait")),
		aScene(t, "the wake of a wait", append(mail, inHome(wait("s-1", "profile-work", "session:one", "1740787200", "[]", ""))...), posted...),
		aScene(t, "a change of a seed", append(inHome(delegationCollection, delegationCollectionTable), mail...), changes...),
		aScene(t, "a change of a seed keeps the seed in its profile", seedCollection,
			change(made{"SeedID": "s-1", "Wait": newWait}, seedWrite("s-1", `{"title":"no profile"}`)),
			change(made{"SeedID": "s-1", "Wait": newWait}, seedWrite("s-1", `{"profile_id":"nobody"}`)),
			change(made{"SeedID": "s-1", "Wait": newWait}, seedWrite("s-1", `{"profile_id":"profile-work"}`)),
			change(made{"SeedID": "s-1", "End": ending(nil)}, seedWrite("s-1", `{"profile_id":"`+theFirstProfile+`"}`)),
			do("SeedWait", "s-1"), do("Rows", "home.doc_1")),
	}
}

func delegationSmallTableScenes(t *testing.T) []scene {
	do := storeplay.Do
	at := "2025-01-01T00:00:00.0017Z"
	task := func(id, state, when string) string {
		return `INSERT INTO tasks (id, kind, subject, state, attempts, next_attempt_at, last_error, meta_json, requeued, created_at, updated_at) VALUES ('` + id + `', 'kind', 'subject <1>', '` + state +
			`', 2, '` + when + `', 'error', '{}', 1, '2025-01-01T00:00:00+02:00', 'not a time')`
	}
	run := func(session string, in, out, usd any) made {
		return made{"ended_at": "2025-01-01T00:00:00.001Z", "session_id": session, "tokens_in": in, "tokens_out": out, "usd": usd}
	}
	return []scene{
		aScene(t, "the records of the retired task runner", inHome(task("a", "queued", "2025-01-01T00:00:00.5Z"), task("b", "done", ""), task("c", "", "")),
			do("MigrateLegacyTasks", nil), do("MigrateLegacyTasks", nil), do("Rows", "home.tasks")),
		aScene(t, "no legacy tasks", nil, do("MigrateLegacyTasks", nil)),
		aScene(t, "notice runs and their cost", inHome(aWorkProfileOfActivity, delegationGoneProfile),
			do("NoticeRunCost", "profile-work", at), do("AddNoticeRun", "profile-work", "r1", run("s-1", 10, 20, 0.5)), do("AddNoticeRun", "profile-work", "r1", run("s-2", 1, 1, 1)),
			do("AddNoticeRun", "profile-work", "", run("s-1", 1, 2, 0.25)), do("AddNoticeRun", "profile-work", "", run("s-2", nil, nil, 2)),
			do("AddNoticeRun", "profile-gone", "r2", run("s-1", 1, 1, 1)), do("AddNoticeRun", "nobody", "r3", run("s-1", 1, 1, 1)), do("AddNoticeRun", theFirstProfile, "r4", run("s-9", 3, nil, nil)),
			do("NoticeRunCost", "profile-work", at), do("NoticeRunCost", theFirstProfile, at), do("NoticeRunCost", "profile-work", "2025-01-01T00:00:00.002Z"), do("NoticeRunCost", "nobody", ""),
			do("PruneNoticeRuns", at), do("PruneNoticeRuns", "2025-01-01T00:00:00.002Z"), do("PruneNoticeRuns", "2025-06-01T00:00:00Z"), do("NoticeRunCost", "profile-work", at)),
		aScene(t, "the keys of notebook folders", inHome(`INSERT INTO notebook_folders VALUES ('kept', 'key', '/srv/kept', 'then', 'Kept <1>')`),
			do("NotebookFolderKeys", []string{}, nil), do("NotebookFolderKeys", []string{"/srv/kept", "/srv/kept"}, nil), do("NotebookFolderKeys", []string{"/srv/one", "/srv/kept", "/srv/one"}, nil),
			do("NotebookFolderKeys", []string{"/srv/kept", "/srv/two"}, nil), do("NotebookFolderKeys", []string{"/srv/two"}, nil),
			do("NotebookFolderKeys", []string{"/srv/two", "/srv/kept"}, made{"ID": "fresh", "Key": "fresh key", "CopyName": "Fresh & <new>"}), do("NotebookFolderKeys", []string{"/srv/two"}, nil), do("Rows", "home.notebook_folders")),
	}
}
