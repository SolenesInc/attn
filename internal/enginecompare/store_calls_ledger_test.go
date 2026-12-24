package enginecompare_test

import (
	"maps"

	"github.com/victorarias/attn/internal/storeplay"
)

// going is a session that closes, opens and goes: none that another call arranges on a desktop. AddChecked brings some back.
func (p picker) going() string {
	return p.one("l-1", "l-2", "l-3", "l-4", "l-5", "l-6", "l-7", "l-8", "l-9", "nobody", "copy1", "copy2", "copy3")
}

func (p picker) ledgerSession() string { return p.one(p.going(), p.going(), p.session()) }

func (p picker) pullRequest() string { return p.one("x#1", "x#2", "x#3", "x#4", "reads", "nothing") }

func (p picker) actor() string {
	return p.one("", "user", "attn", "supervisor", "session:here", "member:ada")
}

func (p picker) status() map[string]any {
	return map[string]any{"Title": p.text(), "Draft": p.flip(), "State": p.one("open", "open", "open", "merged", "closed"), "CIStatus": p.one("", "success"), "ReviewStatus": p.text(), "MergeableState": p.text(), "HeadSHA": p.one("", "abc"), "HeadBranch": p.text()}
}

func (p picker) ledgerQuery() any {
	query := map[string]any{"Scope": p.one("live", "closed", "all", "all", ""), "Limit": p.limit(), "Facets": p.flip()}
	if p.flip() {
		query["Before"] = p.ledgerSession()
	}
	if p.Intn(3) == 0 {
		query["ProfileID"] = p.one("profile-work", " profile-gone ", defaultProfile)
	}
	if p.Intn(4) == 0 {
		query["Repository"] = p.one("app", "tool", p.text())
	}
	if p.Intn(4) == 0 {
		query["Since"] = p.at()
	}
	if p.Intn(4) == 0 {
		query["Until"] = p.at()
	}
	return query
}

func (p picker) limit() int {
	limits := []int{0, 1, 2, 3, 5, 1000, 1001}
	return limits[p.Intn(len(limits))]
}

func init() {
	seldom["Remove"] = true
	onGoing := func(p picker) []any { return []any{p.going()} }
	ofSession := func(p picker) []any { return []any{p.ledgerSession()} }
	pullRequestAt := func(p picker) []any { return []any{p.pullRequest(), p.at()} }
	newStatus := func(p picker) []any { return []any{p.pullRequest(), p.status(), p.at()} }
	maps.Copy(madeUpCalls, map[string]func(p picker) []any{
		"CloseSession": func(p picker) []any {
			closed := map[string]any{"By": p.actor(), "Reason": p.one(" done ", "", p.text()), "FallbackLabel": p.text(), "BotRemoved": p.one("", "bot.removed")}
			out := []any{p.going(), closed, p.at()}
			if p.flip() {
				out = append(out, "ask.closed")
			}
			return out
		},
		"ReopenSession": onGoing,
		"Remove": func(p picker) []any {
			out := []any{p.going()}
			if p.flip() {
				out = append(out, "ask.closed")
			}
			return out
		},
		"SessionClosed":      ofSession,
		"SessionLedgerEntry": ofSession,
		"ClosedSessionsNamed": func(p picker) []any {
			return []any{p.one("l-", "copy", "g", "l-1", ""), p.one("", "profile-work"), p.Intn(4)}
		},
		"SessionLedger":        func(p picker) []any { return []any{p.ledgerQuery()} },
		"SessionDirectoryUses": nothing,
		"SessionClaims":        nothing,
		"RecordSessionPullRequest": func(p picker) []any {
			record := map[string]any{"SessionID": p.ledgerSession(), "PRID": p.pullRequest(), "Repository": p.text(), "Number": p.Intn(9), "URL": p.text()}
			return append([]any{record, p.at()}, p.facts()...)
		},
		"ListSessionPullRequests": ofSession,
		"SessionPullRequestsOf":   func(p picker) []any { return []any{p.some(4, func() any { return p.ledgerSession() })} },
		"OpenSessionPullRequests": nothing,
		"OpenSessionPullRequestsReferencedBy": func(p picker) []any {
			return []any{notes(0), p.one("title", "title", "title", "n", "nothing")}
		},
		"SessionPullRequestByID":                  func(p picker) []any { return []any{p.pullRequest()} },
		"UpdateSessionPullRequestStatus":          newStatus,
		"UpdateUnwatchedSessionPullRequestStatus": newStatus,
		"MarkSessionPullRequestChecked":           pullRequestAt,
		"TouchSessionPullRequestActivity":         pullRequestAt,
		"ForgetSessionPullRequest": func(p picker) []any {
			return []any{p.ledgerSession(), p.one("session:l-1", "session:l-2", "member:ada", "seed:s-1", "session:here"), p.pullRequest()}
		},
	})
	for _, statement := range []string{
		`INSERT INTO sessions (id, user_label, directory, agent, profile_id, host, created_at, resume_session_id) SELECT 'l-' || value, CASE value % 3 WHEN 0 THEN 'L ' || value ELSE '' END, '/srv/l' || value % 4, CASE value % 4 WHEN 0 THEN 'shell' ELSE 'claude' END, CASE value % 5 WHEN 0 THEN 'profile-gone' ELSE 'profile-work' END, 'box', '2025-01-01T00:00:0' || value % 3 || 'Z', CASE WHEN value < 6 THEN 'l-c' ELSE '' END FROM json_each('[1,2,3,4,5,6,7,8,9]')`,
		`UPDATE sessions SET member_key = 'ada' WHERE id IN ('l-6', 'l-7')`,
		`INSERT INTO session_runtime (session_id, live, repository, turn_opened_at, turn_snoozed_until, session_cost_json) VALUES ('l-1', 1, 'app', '2025-01-01T00:00:00.000000000Z', '2999-01-01T00:00:00.000000000Z', '{"sources":{"main":{"observations":{"m-1":{"observation_id":"m-1","model":"a","usage":{"input_tokens":3}}}}}}'), ('l-2', 1, 'tool', '', '', ''), ('l-3', 0, 'app', '', '', '')`,
		`INSERT INTO asks (id, session_id, address, subject, markdown, base_dir, created_at, host, answered_at) SELECT 'l-ask-' || value, 'l-1', 'session:l-' || value, '', '', '', '', 'box', '' FROM json_each('[1,2,3]')`,
		`INSERT INTO bots (id, profile_id, name, folder, session_id, created_at) VALUES ('l-bot', 'profile-work', 'Bot', '/srv', 'l-3', '')`,
		`INSERT INTO pull_request_watches (address, session_id, pr_id, mode, created_at) VALUES ('session:l-1', 'l-1', 'x#1', 'merge', ''), ('member:ada', 'l-2', 'x#1', 'merge', ''), ('session:l-2', 'l-2', 'x#2', 'merge', ''), ('seed:s-1', 'nobody', 'x#3', 'merge', ''), ('session:nobody', 'nobody', 'x#4', 'merge', '')`,
	} {
		madeUpStoreSeeds = append(madeUpStoreSeeds, storeplay.Seed{File: "home", SQL: statement})
	}
}
