package enginecompare_test

import (
	"fmt"
	"maps"
	"strconv"

	"github.com/victorarias/attn/internal/storeplay"
)

func (p picker) definition() int { return p.Intn(6) }

func (p picker) claimed() int { return 1 + p.Intn(4) }

func (p picker) revision() int { return []int{1, 1, 1, 2, 3}[p.Intn(5)] }

func (p picker) requestOfAutomations() string { return "r" + strconv.Itoa(1+p.Intn(24)) }

func (p picker) made(prefix string) string { return prefix + strconv.Itoa(p.Intn(24)) }

func (p picker) continuity() string { return p.one("singleton", "singleton", "a#1", "a#2", "") }

func (p picker) seed() string { return p.one("s-1", "s-2", "s-3") }

func (p picker) subject() string { return p.one("a#1", "a#2", "a#3") }

func (p picker) reservation() map[string]any {
	n := strconv.Itoa(p.Intn(80))
	return map[string]any{"RunID": "run-" + n, "OccurrenceID": "occ-" + n, "SeedID": p.seed(), "SessionID": p.session()}
}

func (p picker) automationSpec() string {
	return p.one(
		`{"name":"Manual","prompt":"Look at <b> & é","trigger":{"type":"manual"}}`,
		`{"name":"Ada","member":"ada","prompt":"Read","trigger":{"type":"manual"}}`,
		`{"name":"Watch","bot":"bot-1","prompt":"Check","trigger":{"type":"scheduled","schedule":{"cron":"0 7 * * *","time_zone":"UTC"}}}`,
		`{"name":"Nightly","prompt":"Build","trigger":{"type":"scheduled","schedule":{"cron":"0 3 * * *","time_zone":"UTC"},"continuity":"singleton"}}`,
		`{"name":"Once","prompt":"Ship","trigger":{"type":"scheduled","schedule":{"at":"2025-06-01T09:00:00","time_zone":"UTC"}}}`,
		`{"name":"Review","prompt":"Review it","trigger":{"type":"github_review_requested","repositories":{"mode":"all_accessible"}}}`,
	)
}

func (p picker) launchOfAutomations() any {
	switch p.Intn(6) {
	case 0:
		return map[string]any{"Own": true}
	case 1:
		return map[string]any{"DesktopName": " Fresh "}
	case 2:
		return map[string]any{"DesktopID": p.desktop()}
	}
	return nil
}

func madeUpAutomations() []storeplay.Seed {
	const at = "2025-01-01T00:00:00Z"
	home := func(format string, args ...any) storeplay.Seed {
		return storeplay.Seed{File: "home", SQL: fmt.Sprintf(format, args...)}
	}
	seeds := []storeplay.Seed{}
	for id, spec := range []string{
		`{"name":"Manual","trigger":{"type":"manual"}}`,
		`{"name":"Nightly","trigger":{"type":"scheduled","schedule":{"cron":"0 3 * * *","time_zone":"UTC"},"continuity":"singleton"}}`,
		`{"name":"Review","trigger":{"type":"github_review_requested"}}`,
		`{"name":"Watch","bot":"bot-1","trigger":{"type":"manual"}}`,
		`{"name":"Gone","trigger":{"type":"manual"}}`,
	} {
		profile, deleted := "profile-work", ""
		if id == 0 {
			profile = "profile-00000000-0000-0000-0000-000000000000"
		}
		if id == 4 {
			deleted = at
		}
		seeds = append(seeds, home(`INSERT INTO automation_definitions (id, name, enabled, revision, spec_json, created_at, updated_at, deleted_at, profile_id) VALUES (%d, 'Seeded', 1, 1, '%s', '%s', '%s', '%s', '%s')`,
			id+1, spec, at, at, deleted, profile))
	}
	for n := range 16 {
		state := []string{"pending", "delivered", "failed", "cancelled"}[n/4]
		definition, session := n%4+1, []string{"here", "there", "gone", "nobody"}[(n+n/4)%4]
		provider, subject := []string{"manual", "schedule", "github", "manual"}[n%4], []string{"", "", "a#1", ""}[n%4]
		seeds = append(seeds,
			home(`INSERT INTO automation_occurrences VALUES ('occ-%d', %d, '%s', '%s:r%d', '%s', '%s', '{"head_sha":"aaa"}', '%s')`, n, definition, provider, provider, n/4+1, subject, at, at),
			home(`INSERT INTO automation_runs (id, definition_id, occurrence_id, definition_revision, snapshot_json, state, ticket_id, session_id, created_at, updated_at, seed_id, profile_id) VALUES ('run-%d', %d, 'occ-%d', 1, '{}', '%s', '', '%s', '2025-01-01T00:00:%02dZ', '%s', 's-%d', 'profile-work')`,
				n, definition, n, state, session, n, at, n%3+1))
	}
	return append(seeds,
		home(`INSERT INTO automation_continuity_bindings (id, definition_id, continuity_key, ticket_id, session_id, created_at, updated_at, seed_id, origin_run_id, profile_id) VALUES
			('bound-1', 2, 'singleton', '', 'there', '%[1]s', '%[1]s', 's-1', 'run-1', 'profile-work'), ('bound-2', 3, 'a#1', '', 'here', '%[1]s', '%[1]s', 's-3', 'run-2', 'profile-work')`, at),
		home(`INSERT INTO automation_review_request_edges (definition_id, subject_key, host, active, cycle, last_observed_at, updated_at, baseline_cycle) VALUES
			(3, 'a#1', 'github.com', 1, 2, '%[1]s', '%[1]s', 0), (3, 'a#2', 'github.com', 1, 1, '%[1]s', '%[1]s', 1), (3, 'a#3', 'github.com', 0, 1, '%[1]s', '%[1]s', 0)`, at),
		home(`INSERT INTO automation_guard_checks VALUES (2, 'test -f x', '%s', 'empty', '', 2, 'out', 'run-1')`, at),
		home(`INSERT INTO automation_provider_cursors VALUES (2, 'schedule', '*', '2025-01-01T00:00:00.000000000Z')`),
		home(`INSERT INTO automation_definition_versions VALUES (1, 1, '{"name":"Manual"}', 0, '%s')`, at),
	)
}

func init() {
	madeUpStoreSeeds = append(madeUpStoreSeeds, madeUpAutomations()...)
	definition := func(p picker) []any { return []any{p.definition()} }
	run := func(p picker) []any { return []any{p.made("run-")} }
	runAt := func(p picker) []any { return []any{p.made("run-"), p.at()} }
	definitionAt := func(p picker) []any { return []any{p.definition(), p.at()} }
	maps.Copy(madeUpCalls, map[string]func(p picker) []any{
		"UpsertAutomationDefinitionWithLaunch": func(p picker) []any {
			return []any{p.Intn(9), p.one("Named", "Other"), p.automationSpec(), p.one("profile-00000000-0000-0000-0000-000000000000", "profile-work"), p.at(), p.launchOfAutomations(), p.flip(), p.one("", "automation.changed")}
		},
		"SetAutomationEnabled": func(p picker) []any { return append([]any{p.definition(), p.flip(), p.at()}, p.facts()...) },
		"DeleteAutomationDefinition": func(p picker) []any {
			return append([]any{p.Intn(60), p.at()}, p.facts()...)
		},
		"GetAutomationDefinition":                     definition,
		"GetAutomationDefinitionIncludingDeleted":     definition,
		"ListAutomationDefinitions":                   nothing,
		"ListAutomationDefinitionIDsIncludingDeleted": nothing,
		"ForProfile.ListAutomationDefinitionsIncludingDeleted": func(p picker) []any {
			return []any{p.one("profile-00000000-0000-0000-0000-000000000000", "profile-work", " profile-work ", "nobody", "")}
		},
		"ListAutomationVersions":             definition,
		"ListExpiredAutomationDefinitionIDs": func(p picker) []any { return []any{p.at()} },
		"DeleteExpiredAutomationDefinition":  definitionAt,

		"AutomationReviewRequestHeadNeedsClaim": func(p picker) []any {
			return []any{p.definition(), p.subject(), p.Intn(4), p.one("", "aaa", " BBB ")}
		},
		"ReconcileAutomationReviewRequestHeads": func(p picker) []any {
			heads := p.some(3, func() any {
				return map[string]any{"SubjectKey": p.one("a#1", "a#2", "a#3", ""), "HeadSHA": p.one("AAA", " bbb", "")}
			})
			return []any{p.definition(), p.one("github.com", "github.com", "git.example.com"), heads, p.at()}
		},
		"ClaimGitHubReviewAutomationRun": func(p picker) []any {
			return []any{3, p.subject(), p.Intn(4), p.revision(), p.one(`{"head_sha":"aaa"}`, `{"head_sha":" BBB"}`, `{}`), "{}", p.at(), p.reservation()}
		},
		"ListWithdrawnGitHubReviewUndeliveredRuns": func(p picker) []any { return []any{p.definition(), p.one("github.com", "git.example.com")} },
		"DeactivateAutomationReviewRequestEdges":   definitionAt,
		"FenceAutomationProviderCursors":           definitionAt,

		"ClaimManualAutomationRun": func(p picker) []any {
			return []any{p.claimed(), p.requestOfAutomations(), p.one("", "sub"), `{"a":1}`, p.revision(), p.one("{}", `{"bot":"bot-1"}`), p.at(), p.reservation()}
		},
		"ClaimScheduledAutomationRun": func(p picker) []any {
			var check any
			if p.flip() {
				check = map[string]any{"Guard": p.one("test -f x", "test -f y"), "HandledOutput": p.text()}
			}
			return []any{p.claimed(), p.requestOfAutomations(), p.continuity(), p.revision(), "{}", p.one("{}", `{"bot":"bot-1"}`), p.at(), p.reservation(), check}
		},
		"GetAutomationScheduleCursor": definition,
		"SetAutomationScheduleCursor": definitionAt,

		"GetActiveAutomationContinuityBinding": func(p picker) []any { return []any{p.definition(), p.continuity()} },
		"OriginAutomationRunIDForSeed":         func(p picker) []any { return []any{p.definition(), p.seed()} },
		"ReleaseAutomationContinuityBinding": func(p picker) []any {
			return []any{p.definition(), p.continuity(), p.one("unresumable", "contract_rotated"), p.at()}
		},
		"ReleaseAutomationContinuityBindings": func(p picker) []any { return []any{p.definition(), "definition_deleted", p.at()} },
		"AutomationSessionAwaitsRotatedSeed": func(p picker) []any {
			return []any{p.definition(), p.seed(), p.session(), p.session()}
		},
		"AutomationSessionHasContinuityBinding": func(p picker) []any { return []any{p.session()} },

		"GetAutomationRun":                     run,
		"GetManualAutomationRun":               func(p picker) []any { return []any{p.claimed(), p.requestOfAutomations()} },
		"GetAutomationOccurrence":              func(p picker) []any { return []any{p.made("occ-")} },
		"ListAutomationRunsWithOccurrenceKeys": func(p picker) []any { return []any{p.definition(), p.Intn(5) - 1} },
		"LatestAutomationRunPerDefinition":     nothing,
		"ListPendingAutomationRuns":            nothing,
		"AutomationHasPendingRun":              definition,
		"ListTerminalAutomationRuns":           definition,
		"ListPrunableAutomationRuns":           func(p picker) []any { return []any{p.definition(), p.Intn(4) - 1, p.at()} },
		"DeleteAutomationRun":                  run,
		"SetAutomationRunLaunched":             runAt,
		"MarkAutomationRunDelivered":           runAt,
		"MarkAutomationRunDeliveredWithEvent": func(p picker) []any {
			event := map[string]any{"name": p.one("run.delivered", "run.delivered", "other"), "subject": p.one("x", "y")}
			return []any{p.made("run-"), p.one("{}", `{"path":"/srv"}`), event, p.at()}
		},
		"RecordAutomationRunRetryableFailure": func(p picker) []any { return []any{p.made("run-"), p.text(), p.at()} },
		"MarkAutomationRunFailed": func(p picker) []any {
			var fix any
			if p.flip() {
				fix = map[string]any{"Agent": "claude", "Directory": p.text()}
			}
			return []any{p.made("run-"), p.one("", "# Broke <x>\nmore", "\n\n**boom** `y`"), fix, p.flip(), p.at()}
		},
		"MarkAutomationRunCancelled": func(p picker) []any {
			return []any{p.made("run-"), p.one("review_withdrawn", "definition_disabled"), p.at()}
		},

		"GetAutomationProvenanceRecord":                 run,
		"ListLatestAutomationProvenanceRecords":         nothing,
		"GetLatestAutomationProvenanceRecordForSession": func(p picker) []any { return []any{p.session()} },
		"GetAutomationGuardCheck":                       definition,
		"RecordAutomationGuardSkip": func(p picker) []any {
			return []any{p.definition(), p.one("test -f x", "test -f y"), p.one("failed", "unchanged", "empty"), p.text(), p.at()}
		},

		"RoutineChats":            nothing,
		"RoutineChatOf":           definition,
		"RoutineChatOfSession":    func(p picker) []any { return []any{p.session()} },
		"ListRoutines":            func(p picker) []any { return []any{p.one("bot-1", "bot-9")} },
		"ListRoutineRuns":         func(p picker) []any { return []any{p.definition(), p.Intn(5) - 1} },
		"SetAutomationRunSession": func(p picker) []any { return []any{p.made("run-"), p.session(), p.at()} },
		"SetAutomationRunOutcome": func(p picker) []any {
			return append([]any{p.made("run-"), p.one("done", "failed", ""), p.text(), p.moment(), p.at()}, p.facts()...)
		},
	})
}
