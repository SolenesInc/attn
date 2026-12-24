package enginecompare_test

import (
	"maps"

	"github.com/victorarias/attn/internal/store"
	"github.com/victorarias/attn/internal/storeplay"
)

func (p picker) delegationRequest() string {
	return p.one("q-1", "q-2", "q-3", "q-4", "q-5", "o-1", "op-q", "nothing")
}

func (p picker) operation() string { return p.one("o-1", "o-2", "o-3", "o-4", "o-5", "o-6") }

func (p picker) plot() string { return p.one("", "s-1", "s-2", "s-3", "sw-1") }

func (p picker) waiting() string { return p.one("sw-1", "sw-2", "sw-3", "sw-4", "sw-none") }

func (p picker) watcher() string {
	if p.Intn(4) == 0 {
		return "member:mary"
	}
	return "session:" + p.session()
}

func (p picker) recipient() string {
	return p.one("session:here", "session:there", "member:mary", "seed:s-1", "seed:sw-1")
}

func (p picker) setAt() string {
	return p.one("2025-01-01T00:00:00Z", "2025-01-01T00:00:01.5Z", p.at())
}

func (p picker) requestJSON() string {
	return p.one(`{}`, `{}`, `{"profile_id":"profile-work","assignment":{"kind":"seed"}}`, `{"assignment":{"kind":"seed"},"note":"a <b> & é"}`,
		`{"profile_id":"profile-00000000-0000-0000-0000-000000000000"}`, `{"profile_id":"nobody"}`, `{"assignment":{"kind":""}}`, `null`)
}

func (p picker) delegationResult() any {
	if p.Intn(2) == 0 {
		return nil
	}
	return map[string]any{"agent": p.one("claude", "codex"), "branch": p.one("", "feature"), "checkout": "worktree", "directory": p.one("", "/srv/w"), "effort": p.text(),
		"model": p.text(), "seed_id": p.plot(), "session_id": p.session(), "worktree_created": p.flip()}
}

func (p picker) failure() any {
	if p.Intn(2) == 0 {
		return nil
	}
	return p.one("", "base ref is gone", "worktree is dirty", `branch "x" already exists`, "seed is closed", "another holder", "spawn failed", "no first turn", "something <&> else")
}

func (p picker) role() map[string]any {
	choice := map[string]any{"id": "one", "name": p.one("One", "", "é <1>"), "when": p.text(), "selection": map[string]any{"harness": p.one("claude", "codex", ""), "model": p.text(), "effort": p.one("", "high")}}
	return map[string]any{"id": p.one("builder", "own", "Bad id"), "builtin": p.one("", "builder"), "name": p.one("", "Own & <only>"), "icon": p.one("", "x"), "description": p.text(),
		"instructions": p.text(), "enabled": p.flip(), "default_choice_id": p.one("one", "one", "two"), "choices": []any{choice}}
}

func (p picker) delegationPreferences() map[string]any {
	roles := []any{}
	if p.Intn(3) == 0 {
		roles = append(roles, p.role())
	}
	return map[string]any{"revision": p.Intn(4), "enabled": p.flip(), "workflow_skill_enabled": p.flip(), "roles": roles,
		"fallback": map[string]any{"selection": map[string]any{"harness": p.one("claude", "codex"), "model": p.text(), "effort": ""}, "instructions": p.text()}}
}

func (p picker) preferencesNote() map[string]any {
	return map[string]any{"Origin": p.one("", "cli", "settings <1>"), "Message": p.text()}
}

func (p picker) mail(id string) map[string]any {
	return map[string]any{"ID": id, "To": p.recipient(), "Kind": p.one("maintenance_prompt", "peer_message", "garden_seed"), "Text": p.text(), "Hint": p.one("", "note_added"),
		"Source": p.plot(), "Key": p.one("", "wait-deadline", "k")}
}

func (p picker) seedWait() map[string]any {
	conditions := p.some(2, func() any {
		return map[string]any{"kind": p.one("seed_closes", "pull_request"), "target": p.plot()}
	})
	return map[string]any{"ProfileID": p.profile(), "Tender": p.one("session:here", "session:there", "member:mary", "session:here", ""), "note": p.text(), "deadline": p.at(),
		"conditions": conditions, "set_at": p.setAt(), "set_by": p.one("user", "session:here", "member:mary", "user", "")}
}

func (p picker) documentCommit() any {
	id, deleted := p.one("a", "b", "c", "d"), p.Intn(4) == 0
	var expected any
	if p.Intn(3) == 0 {
		expected = p.Intn(6)
	}
	body := []int{}
	for _, b := range []byte(p.one(`{}`, `{"n":1}`, `{"title":"a <b> & é"}`)) {
		body = append(body, int(b))
	}
	return map[string]any{"Write": map[string]any{"Schema": map[string]any{"namespace": "made", "collection": "things"}, "ID": id, "Body": body, "Delete": deleted, "Expected": expected},
		"Fact": store.DocumentChangedFact("made", "things", id, deleted)}
}

func (p picker) effects() map[string]any {
	effects := map[string]any{"SeedID": p.waiting()}
	if p.Intn(3) == 0 {
		effects["Post"] = p.mail(p.one("dc-1", "dc-2", "dc-3", "dc-4", "dc-5"))
	}
	if p.Intn(4) == 0 {
		effects["Withdraw"] = map[string]any{"To": p.recipient(), "Kind": p.one("maintenance_prompt", "peer_message"), "Key": p.one("wait-deadline", "k", "")}
	}
	if p.Intn(3) == 0 {
		effects["Wait"] = p.seedWait()
	}
	if p.Intn(3) == 0 {
		var unless any
		if p.flip() {
			unless = p.one("session:here", "member:mary")
		}
		effects["End"] = map[string]any{"End": map[string]any{"at": p.at(), "cause": p.one("new_tender", "canceled"), "detail": p.text()}, "UnlessTender": unless}
	}
	return effects
}

func delegationSeeds() []storeplay.Seed {
	home := func(statement string) storeplay.Seed { return storeplay.Seed{File: "home", SQL: statement} }
	return []storeplay.Seed{
		home(`INSERT INTO document_collections (id, namespace, collection, fields_json, updated_at) VALUES (100, 'made', 'things', '[]', '2025-01-01T00:00:00Z')`),
		home(`CREATE TABLE doc_100 (id TEXT NOT NULL PRIMARY KEY, body TEXT NOT NULL, rev INTEGER NOT NULL DEFAULT 1, created_at TEXT NOT NULL, updated_at TEXT NOT NULL) WITHOUT ROWID`),
		home(`INSERT INTO seed_waits (seed_id, profile_id, tender, note, deadline, conditions, set_at, set_by, ended) VALUES
			('sw-1', 'profile-work', 'session:here', 'n <1>', 1735689650, '[{"kind":"seed_closes","target":"s-1"}]', '2025-01-01T00:00:00Z', 'user', ''),
			('sw-2', 'profile-00000000-0000-0000-0000-000000000000', 'member:mary', 'n', 1735689700, 'null', '2025-01-01T00:00:01.5Z', 'session:here', ''),
			('sw-3', 'profile-work', 'session:there', 'n', -5, '[]', '2025-01-01T00:00:00Z', 'user', '{"at":"2025-01-01T00:00:30Z","cause":"canceled"}')`),
		home(`INSERT INTO tasks (id, kind, subject, state, attempts, next_attempt_at, last_error, meta_json, requeued, created_at, updated_at) VALUES
			('lt-1', 'kind', 'subject <1>', 'queued', 2, '2025-01-01T00:00:00.5Z', 'error', '{}', 1, '2025-01-01T00:00:00+02:00', 'not a time'),
			('lt-2', 'kind', 's', 'done', 0, '', '', '', 0, '', ''), ('lt-3', 'other', '', 'running', 0, '', '', '', 0, '', '')`),
		home(`INSERT INTO delegation_operations (request_id, operation_id, request_json, state, progress, session_id, resolved_preferences, created_at, updated_at) VALUES
			('q-role', 'op-q-role', '{}', 'completed', 'done', 'here', '{"role_name":" Builder <1> ","role_icon":"hammer","builtin":"builder"}', '2025-01-01T00:00:00.000000000Z', ''),
			('q-own', 'op-q-own', '{}', 'completed', 'done', 'here2', '{"role_name":"Own"}', '2025-01-01T00:00:00.000000000Z', '')`),
		home(`INSERT INTO inbox_items (id, address, kind, coalesce_key, created_at) VALUES ('d-auth', 'session:here', 'authorization', 'key <1>', '2025-01-01T00:00:00.000000000Z')`),
		home(`INSERT INTO inbox_delivery (address, outstanding_at) VALUES ('seed:sw-1', 'then'), ('session:here', 'then')`),
	}
}

func init() {
	madeUpStoreSeeds = append(madeUpStoreSeeds, delegationSeeds()...)
	maps.Copy(madeUpCalls, map[string]func(p picker) []any{
		"ClaimDelegationOperationWithHandoverSnapshot": func(p picker) []any {
			preferences := p.one("", "", "", `{"revision":0}`, `{"revision":1,"role_name":"Builder <1>","role_icon":"hammer","builtin":"builder"}`, `{"revision":2,"role_name":"Own"}`, `{"revision":3}`)
			handover := map[string]any{"SeedRev": p.Intn(5), "Tender": p.one("", "session:here", "member:mary")}
			return []any{p.delegationRequest(), p.operation(), p.session(), p.session(), p.plot(), p.requestJSON(), preferences, p.text(), p.plot(), handover, p.at()}
		},
		"GetDelegationOperation": func(p picker) []any { return []any{p.one(p.delegationRequest(), p.operation())} },
		"SessionDelegationRoles": nothing,
		"SessionDelegationRole":  func(p picker) []any { return []any{p.session()} },
		"RecordDelegationResolution": func(p picker) []any {
			return []any{p.one(p.delegationRequest(), p.operation()), p.plot(), p.one("", "/srv/app"), p.one("", "main"), p.text(), p.text(), p.at()}
		},
		"MarkDelegationWorktreeOwned": func(p picker) []any {
			return []any{p.one(p.delegationRequest(), p.operation()), p.one("", "/srv/w <1>"), p.text(), p.at()}
		},
		"UpdateDelegationOperation": func(p picker) []any {
			return []any{p.one(p.delegationRequest(), p.operation()), p.one("accepted", "preparing", "completed", "failed"), p.text(), p.one("", "profile-work"), p.plot(), p.one("", "/srv/w2"),
				p.delegationResult(), p.failure(), p.at()}
		},
		"PendingDelegationOperations": nothing,
		"DelegationSessionReserved":   func(p picker) []any { return []any{p.one(p.session(), " here ", "")} },
		"SessionDelegated":            func(p picker) []any { return []any{p.one(p.session(), " here ", "")} },
		"GetDelegationPreferences":    nothing,
		"SaveDelegationPreferences":   func(p picker) []any { return []any{p.delegationPreferences(), p.preferencesNote()} },
		"RollbackDelegationPreferences": func(p picker) []any {
			var target any
			if p.flip() {
				target = p.Intn(8)
			}
			return []any{target, p.preferencesNote()}
		},
		"DelegationPreferencesHistory": func(p picker) []any { return []any{p.Intn(5)} },
		"SetGardenSeedWatch":           func(p picker) []any { return []any{p.watcher(), p.plot(), p.flip(), p.at()} },
		"GardenSeedWatching":           func(p picker) []any { return []any{p.watcher(), p.plot()} },
		"GardenSeedWatches":            func(p picker) []any { return p.some(3, func() any { return p.plot() }) },
		"GardenSeedsWatchedBy":         func(p picker) []any { return []any{p.watcher()} },
		"HandleGardenSeedEvent": func(p picker) []any {
			deliveries := p.some(3, func() any {
				return map[string]any{"To": p.recipient(), "ItemID": p.one("g-1", "g-2", "g-3", "g-4", "g-5", "g-6", "g-7", "g-8", "g-9", "")}
			})
			return []any{p.Intn(300) - 2, p.plot(), p.one("", "note_added", "tended", "harvested", "made_up"), p.text(), p.one("", "note", "harvested"), deliveries, p.at()}
		},
		"UnreadGardenSeedMailboxItems":  func(p picker) []any { return []any{p.recipient()} },
		"PendingGardenSeedMailboxItems": nothing,
		"UnreadAuthorizations":          nothing,
		"PendingGardenSeedBellNames":    nothing,
		"SeedWait":                      func(p picker) []any { return []any{p.waiting()} },
		"SeedWaits":                     func(p picker) []any { return []any{p.moment()} },
		"AnyOpenSeedWait":               nothing,
		"BlockSeedWaitResume":           func(p picker) []any { return []any{p.waiting(), p.text()} },
		"UnblockSeedWaitResume":         func(p picker) []any { return []any{p.waiting()} },
		"DueSeedWaits":                  func(p picker) []any { return []any{p.at()} },
		"PostWaitWake": func(p picker) []any {
			return []any{p.mail(p.one("dw-1", "dw-2", "dw-3", "d-auth")), p.waiting(), p.setAt(), p.at(), p.flip(), p.one("", "dw-1", "d-auth", "nothing")}
		},
		"WaitsNaming":       func(p picker) []any { return []any{p.plot()} },
		"OpenWaitsTendedBy": func(p picker) []any { return []any{p.profile(), p.one("session:here", "session:there", "member:mary")} },
		"InboxItemsByID": func(p picker) []any {
			return []any{p.some(4, func() any { return p.one("dw-1", "dw-2", "dc-1", "dc-2", "g-1", "g-2", "d-auth", "nothing") })}
		},
		"CommitSeedChange":   func(p picker) []any { return []any{p.some(3, p.documentCommit), p.plainEvents(), p.effects(), p.at()} },
		"MigrateLegacyTasks": func(picker) []any { return []any{nil} },
		"AddNoticeRun": func(p picker) []any {
			run := map[string]any{"ended_at": p.one("2025-01-01T00:00:00.000Z", "2025-01-01T00:00:40.001Z", "2025-01-01T00:01:20.500Z"), "session_id": p.session(), "tokens_in": p.Intn(100), "tokens_out": p.Intn(100), "usd": float64(p.Intn(100)) / 64}
			for _, name := range []string{"tokens_in", "tokens_out", "usd"} {
				if p.Intn(5) == 0 {
					run[name] = nil
				}
			}
			return []any{p.one(p.profile(), "nobody"), p.one("", "r-1", "r-2", "r-3"), run}
		},
		"NoticeRunCost":   func(p picker) []any { return []any{p.profile(), p.at()} },
		"PruneNoticeRuns": func(p picker) []any { return []any{p.at()} },
		"NotebookFolderKeys": func(p picker) []any {
			roots := p.some(3, func() any { return p.one("/srv/one", "/srv/two", "/srv/three", "/srv/é <4>") })
			var key any
			if p.Intn(4) > 0 {
				id := p.one("", "n-1", "n-2", "n-3", "n-4", "n-5", "n-6")
				key = map[string]any{"ID": id, "Key": "key " + id, "CopyName": p.text()}
			}
			return []any{roots, key}
		},
	})
}
