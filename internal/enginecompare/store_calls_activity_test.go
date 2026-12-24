package enginecompare_test

import (
	"encoding/hex"
	"maps"
	"time"

	"github.com/victorarias/attn/internal/analytics"
	"github.com/victorarias/attn/internal/inbox"
	"github.com/victorarias/attn/internal/storeplay"
)

const (
	madeUpDefaultProfile = "profile-00000000-0000-0000-0000-000000000000"
	firstWatch           = "2025-01-01T00:00:01Z"
	secondWatch          = "2025-01-01T00:00:02.5Z"
)

func (p picker) profileOfActivity() string {
	return p.one(madeUpDefaultProfile, "profile-work", "profile-work", "nobody")
}

func (p picker) someProfile() string {
	if p.Intn(8) == 0 {
		return "profile-gone"
	}
	return p.profileOfActivity()
}

func (p picker) secret() string { return p.one("abc", "def") }

func (p picker) generationOfActivity() string {
	if p.Intn(4) == 0 {
		return p.one("", "stale")
	}
	return analytics.HashSubject([]byte(hex.EncodeToString([]byte(p.secret()))), "generation/"+p.one("", "", "dark", p.text()))
}

func (p picker) build() map[string]any {
	version := p.one("1", "2")
	return map[string]any{"app_channel": "dev", "app_version": version, "arch": "arm64", "build_time": "then", "channel": p.text(), "commit": "c", "dirty": p.flip(), "fingerprint": "f", "os": "linux", "protocol": "1", "version": version}
}

func (p picker) record(seq int) map[string]any {
	record := map[string]any{"stream": p.one("bus", "app", "vent", "bus_mbox"), "seq": seq, "name": p.text(), "at": p.at()}
	if p.flip() {
		record["props"] = map[string]any{"b": p.text(), "a": p.Intn(5)}
		record["subject"], record["bytes"] = p.text(), p.Intn(3)
	}
	return record
}

func (p picker) modelCall() map[string]any {
	call := map[string]any{"at": p.one("2025-01-01T00:00:00.000Z", "2025-01-02T00:00:00.000Z", "2025-01-03T00:00:00.500Z"), "task": p.one("name", "sum"), "harness": "claude", "model": p.text(),
		"took_ms": p.Intn(1000), "tokens_in": p.Intn(100), "tokens_out": p.Intn(100), "usd_source": p.one("priced", "reported", "unpriced"), "outcome": p.one("answered", "failed", "limit", "stopped")}
	if p.flip() {
		call["cost_usd"] = float64(p.Intn(100)) / 7
	}
	if p.flip() {
		call["sender"], call["purpose"] = p.one("Module", "module", "other"), p.one("", "title")
	}
	if p.flip() {
		call["session_id"], call["model_ms"] = p.session(), p.Intn(3)
	}
	return call
}

func (p picker) capture() map[string]any {
	id := p.one("c-1", "c-2", "c-3", "c-4", "c-5")
	mailbox := map[string]any{"kind": "crew_member", "member_id": p.one("trellis", "")}
	if p.Intn(4) == 0 {
		mailbox = map[string]any{"kind": "session", "session_id": p.session()}
	}
	attachments := []string{}
	if p.Intn(3) == 0 {
		attachments = []string{p.one("att-1", "att-2", "att-3"), p.one("att-1", "att-2", "att-3")}[:1+p.Intn(2)]
	}
	content := p.one("one", "one", "two <&>")
	return map[string]any{"cmd": p.one("quick_capture_send", ""), "capture_id": id, "content": content, "mailbox": mailbox, "attachment_ids": attachments, "request_id": p.text()}
}

func (p picker) job() map[string]any {
	return map[string]any{"ID": p.jobID(), "Kind": p.jobKind(), "UniqueKey": p.one("", "", "a", "b"), "Priority": p.Intn(3), "Payload": p.one("", "  ", `{"a":"<b>"}`), "Result": p.one("", "[1]"),
		"State": p.one("queued", "running", "done", "failed", "dead"), "Attempts": p.Intn(3), "MaxAttempts": 3, "ScheduledAt": p.at(), "LastError": p.text(), "LastDiagnostic": p.text(),
		"Requeued": p.flip(), "CreatedAt": p.at(), "UpdatedAt": p.at()}
}

func (p picker) jobID() string   { return p.one("j-1", "j-2", "j-3", "j-4", "j-5", "j-6") }
func (p picker) jobKind() string { return p.one("index", "sync", "other") }

func (p picker) kinds() []any {
	return p.some(2, func() any { return p.jobKind() })
}

func (p picker) captureAddress() string {
	return p.one("session:here", "session:here", "session:there", "seed:s-1", "seed:s-2")
}

func (p picker) prOfActivity() string {
	return p.one("github.com/a/b#1", "github.com/a/b#1", "github.com/a/b#2", "github.com/a/b#3")
}

func (p picker) watchMode() (mode, reviewer string) {
	switch p.Intn(8) {
	case 0:
		return "formal-review", p.one("", "Bob", "bob ")
	case 1:
		return p.one("nope", "green"), p.one("bob", "")
	}
	return "green", ""
}

func (p picker) watchedAt() string { return p.one(firstWatch, firstWatch, firstWatch, secondWatch) }

func (p picker) watchStamp() string {
	at, err := time.Parse(time.RFC3339Nano, p.watchedAt())
	if err != nil {
		panic(err)
	}
	return at.Format("2006-01-02T15:04:05.000000000Z")
}

func (p picker) inboxItem(to, prOfActivity string) map[string]any {
	return map[string]any{"ID": p.one("i-1", "i-2", "i-3", "i-4", "i-5", "i-6", "i-7", "i-8"), "To": to, "Kind": inbox.Notice, "Text": p.text(), "Hint": p.text(), "Source": prOfActivity,
		"Key": p.one("", "pull-request-watch:"+prOfActivity, "pull-request-outage:"+prOfActivity)}
}

func (p picker) reconcile() map[string]any {
	to, prOfActivity := p.captureAddress(), p.prOfActivity()
	mode, reviewer := p.watchMode()
	evaluation := map[string]any{"state": p.one("ready", "waiting", "blocked"), "reason": p.one("", "checks"), "description": p.text()}
	if p.flip() {
		evaluation["settling_until"] = p.at()
	}
	items := p.some(2, func() any { return p.inboxItem(to, prOfActivity) })
	return map[string]any{
		"To": to, "SessionID": p.one("here", "there"), "PRID": prOfActivity, "CreatedAt": p.watchStamp(), "Mode": mode, "Reviewer": reviewer,
		"Cursor":     map[string]any{"initialized": p.flip(), "head_sha": p.one("", "abc"), "head_observed_at": p.at(), "seen_feedback_ids": p.some(2, func() any { return p.text() }), "thread_states": map[string]any{"b": true, "a": p.flip()}, "action_generation": p.Intn(3)},
		"Status":     map[string]any{"Title": p.one("", "t"), "Draft": p.flip(), "State": p.one("open", "merged"), "CIStatus": p.one("", "success"), "ReviewStatus": "", "MergeableState": "", "HeadSHA": p.one("", "abc"), "HeadBranch": "b"},
		"Evaluation": evaluation, "FeedbackError": p.one("", "", "no <feedback>"), "ClearAction": p.flip(), "Terminal": p.Intn(8) == 0, "MailboxItems": items, "At": p.at(),
	}
}

// aNumberedRule gives a kept rule the same id in both stores: a requeue copies rules in the order of their ids, which are random.
const aNumberedRule = `CREATE TRIGGER comparer_numbers_rules AFTER INSERT ON approval_rules WHEN NEW.id LIKE 'rule-%'
	BEGIN UPDATE approval_rules SET id = 'rule-' || printf('%06d', NEW.rowid) WHERE rowid = NEW.rowid; END`

func init() {
	madeUpStoreSeeds = append(madeUpStoreSeeds, storeplay.Seed{File: "home", SQL: aNumberedRule})
	setSetting := madeUpCalls["SetSettingChecked"]
	madeUpCalls["SetSettingChecked"] = func(p picker) []any {
		if p.Intn(4) == 0 {
			return []any{"analytics.subject_secret", hex.EncodeToString([]byte(p.secret()))}
		}
		return setSetting(p)
	}
	maps.Copy(madeUpCalls, map[string]func(p picker) []any{
		"ApprovalRules":        func(p picker) []any { return []any{p.profileOfActivity()} },
		"ApprovalRulesInScope": func(p picker) []any { return []any{p.profileOfActivity(), p.session()} },
		"KeepApprovalRules": func(p picker) []any {
			return []any{p.profileOfActivity(), p.session(), p.one("always", "session"), p.one("Bash", "Edit"), p.some(3, func() any { return p.text() }), p.at()}
		},
		"ApprovalRuleProfile": func(p picker) []any { return []any{p.one("rule", "nothing")} },
		"RevokeApprovalRule":  func(p picker) []any { return []any{p.profileOfActivity(), p.one("rule", "nothing")} },
		"RecordCodeNavSetup": func(p picker) []any {
			return []any{p.one("h", "i"), p.one("r", "s"), p.one("go", "rust"), p.session()}
		},
		"CodeNavSetups": func(p picker) []any { return []any{p.one("h", "i"), p.one("r", "s")} },

		"RepositoryChoices": nothing,
		"PinRepository":     func(p picker) []any { return []any{p.one("r", "s"), p.one("", "h", "i <1>")} },
		"SetRepositoryDefaultClone": func(p picker) []any {
			return []any{p.one("r", "s"), p.one("h", "i <1>"), p.one("", "/srv/a", "/srv/b")}
		},

		"StartModuleCommandRun": func(p picker) []any {
			return []any{map[string]any{"ProfileID": p.profileOfActivity(), "RunID": p.one("run-1", "run-2", "run-3", "run-4"), "Module": p.text(), "Command": "c", "Program": "p", "Caller": p.session(), "StartedAt": p.at()}}
		},
		"ModuleCommandRun": func(p picker) []any { return []any{p.profileOfActivity(), p.one("run-1", "run-2", "run-3", "nothing")} },
		"EndModuleCommandRun": func(p picker) []any {
			var result any
			if p.flip() {
				result = map[string]any{"z": p.text(), "a": []int{p.Intn(3)}}
			}
			return []any{p.profileOfActivity(), p.one("run-1", "run-2", "run-3", "nothing"), p.one("succeeded", "failed", "unknown"), p.text(), result, p.at()}
		},
		"EndRunningModuleCommandRuns": func(p picker) []any { return []any{p.at(), p.text()} },

		"AddModelCall": func(p picker) []any {
			return []any{p.someProfile(), p.one("", "", "rep-1", "rep-2", "rep-3"), p.modelCall()}
		},
		"ModelCalls": func(p picker) []any {
			filter := map[string]any{"Sender": p.one("", "", "module", "OTHER"), "Task": p.one("", "name"), "Limit": p.Intn(5) - 1}
			if p.flip() {
				filter["Since"] = p.one("2025-01-02T00:00:00Z", "2025-01-03T00:00:00.5009Z")
			}
			return []any{p.profileOfActivity(), filter}
		},
		"TaskCosts": func(p picker) []any {
			return []any{p.profileOfActivity(), p.one("", "2025-01-02T00:00:00Z", "2025-01-03T00:00:00.5Z")}
		},
		"PruneModelCalls": func(p picker) []any {
			return []any{p.one("2025-01-01T00:00:00Z", "2025-01-02T00:00:00Z", "2025-01-02T00:00:00Z")}
		},

		"RecordCommandUsage": func(p picker) []any { return []any{p.someProfile(), p.one("a", "b", "c <1>")} },
		"GetCommandUsage":    func(p picker) []any { return []any{p.someProfile()} },

		"QuickCaptureReplay": func(p picker) []any { return []any{p.profileOfActivity(), p.capture()} },
		"SaveQuickCapture": func(p picker) []any {
			return []any{p.profileOfActivity(), p.capture(), p.one("session:here", "seed:s-1"), p.at()}
		},
		"QuickCapture": func(p picker) []any { return []any{p.profileOfActivity(), p.one("c-1", "c-2", "c-3", "nothing")} },
		"QuickCaptures": func(p picker) []any {
			return []any{p.profileOfActivity(), p.Intn(5) - 1, p.one("", "", "c-1", "c-2", "c-3", "nothing")}
		},

		"UpsertJob":         func(p picker) []any { return []any{p.job()} },
		"GetJob":            func(p picker) []any { return []any{p.jobID()} },
		"GetJobByUniqueKey": func(p picker) []any { return []any{p.jobKind(), p.one("", "a", "b")} },
		"DeleteJob":         func(p picker) []any { return []any{p.jobID()} },
		"ListJobs":          nothing,
		"EligibleJobs": func(p picker) []any {
			return append([]any{p.at(), p.Intn(7) - 1}, p.kinds()...)
		},
		"NextScheduledJob":   func(p picker) []any { return p.kinds() },
		"RecoverRunningJobs": func(p picker) []any { return []any{p.at()} },
		"TrimDoneJobs":       func(p picker) []any { return []any{p.at()} },

		"AppendAnalyticsRecord": func(p picker) []any {
			return []any{p.record(p.Intn(60)), p.build(), p.secret(), p.one("", "", "home-1")}
		},
		"AppendAnalyticsStreamRecord": func(p picker) []any {
			return []any{p.record(0), p.build(), p.secret(), p.one("", "", "home-1")}
		},
		"UnsentAnalyticsRecords": func(p picker) []any { return []any{p.Intn(6), p.build(), p.one("", "", "home-1")} },
		"MarkAnalyticsSent": func(p picker) []any {
			return []any{p.some(6, func() any { return p.record(p.Intn(20)) }), p.at()}
		},
		"DeleteUnsentAnalyticsRecords": nothing,
		"ImportAnalyticsRecords": func(p picker) []any {
			records := p.some(3, func() any {
				record := p.record(p.Intn(60))
				return `{"stream":"` + record["stream"].(string) + `","seq":` + p.one("1", "2", "3", "40", "41") + `,"name":"n","at":"2025-01-01T00:00:00Z"}`
			})
			return []any{p.build(), records, p.generationOfActivity()}
		},
		"AnalyticsRecords": func(p picker) []any {
			return []any{p.profileOfActivity(), p.one("", "", "bus", "vent", "app"), p.Intn(3) * p.Intn(60), p.Intn(8)}
		},
		"PruneAnalyticsOutbox": func(p picker) []any { return []any{p.at(), p.at()} },
		"AnalyticsStatus":      nothing,
		"ClearAnalyticsOutbox": nothing,
		"CountDesktops":        nothing,

		"WatchPullRequest": func(p picker) []any {
			mode, reviewer := p.watchMode()
			prOfActivity := map[string]any{"SessionID": p.one("here", "there"), "PRID": p.prOfActivity(), "Repository": "a/b", "Number": p.Intn(3), "URL": p.text()}
			return []any{prOfActivity, p.captureAddress(), mode, reviewer, p.watchedAt()}
		},
		"StopPullRequestWatch": func(p picker) []any { return []any{p.captureAddress(), p.prOfActivity()} },
		"MovePullRequestWatch": func(p picker) []any { return []any{p.captureAddress(), p.captureAddress(), p.prOfActivity()} },
		"PullRequestWatches":   nothing,
		"PullRequestWatch":     func(p picker) []any { return []any{p.captureAddress(), p.prOfActivity()} },
		"PullRequestWatchesTo": func(p picker) []any { return []any{p.captureAddress()} },

		"PullRequestWatchesToWaitingSeeds": nothing,
		"WatchedSessionPullRequests":       nothing,
		"SessionPullRequestSessionIDs":     func(p picker) []any { return []any{p.prOfActivity()} },
		"ReconcilePullRequestWatch":        func(p picker) []any { return []any{p.reconcile()} },
		"RecordPullRequestWatchFailure": func(p picker) []any {
			to, prOfActivity := p.captureAddress(), p.prOfActivity()
			mode, reviewer := p.watchMode()
			var outage any
			if p.flip() {
				outage = p.inboxItem(to, prOfActivity)
			}
			return []any{to, p.one("here", "there"), prOfActivity, p.watchStamp(), mode, reviewer, p.one("down", "api <gone>"), outage, p.at()}
		},
	})
	madeUpStoreSeeds = append(madeUpStoreSeeds, activitySeeds()...)
}

func activitySeeds() []storeplay.Seed {
	daysAgo := func(days int) string {
		return time.Now().UTC().AddDate(0, 0, -days).Format(time.RFC3339Nano)
	}
	statements := []string{
		`INSERT INTO command_usage (profile_id, command_id, score, last_used_at) VALUES ('profile-work', 'a', 8, '` + daysAgo(14) + `'), ('profile-work', 'b', 8, '` + daysAgo(28) + `'),
			('profile-work', 'old', 8, '` + daysAgo(42) + `'), ('profile-00000000-0000-0000-0000-000000000000', 'ahead', 2.5, '2100-01-01T00:00:00Z')`,
		`INSERT INTO attachments (attachment_id, profile_id, owner_kind, owner_id, name, media_type, byte_count, state) VALUES
			('att-1', 'profile-work', 'quick_capture', 'c-1', 'a <1>', 'image/png', 10, 'ready'), ('att-2', 'profile-work', 'quick_capture', 'c-1', 'b', '', 5, 'ready'),
			('att-3', 'profile-work', 'quick_capture', 'c-2', 'late', '', 1, 'uploading')`,
		`INSERT INTO vents (id, profile_id, session_id, turn, text, context, created_at, outbox_seq) VALUES ('v-1', 'profile-work', 'there', 't1', 'ugh', '{"build":{"app_channel":"","app_version":"","arch":"","build_time":"","channel":"","commit":"","dirty":false,"fingerprint":"","os":"","protocol":"","version":""},"experimental":[],"harness":"codex","session_label":""}', '2025-01-01T00:00:00.000000000Z', 1),
			('v-2', 'profile-00000000-0000-0000-0000-000000000000', 'here', 't1', 'oh <no>', '{"build":{"app_channel":"","app_version":"","arch":"","build_time":"","channel":"","commit":"","dirty":false,"fingerprint":"","os":"","protocol":"","version":""},"experimental":["x"],"harness":"claude","session_label":"l"}', '2025-01-01T00:00:00.000000000Z', 2)`,
		`INSERT INTO analytics_outbox (stream, seq, at, record) VALUES ('vent', 1, '2025-01-01T00:00:00.000000000Z', '{}'), ('vent', 2, '2025-01-01T00:00:00.000000000Z', '{}')`,
		`INSERT INTO desktops (id, profile_id, order_key, created_at, updated_at, kind) VALUES ('d-1', 'profile-work', 'a', '', '', 'desktop'), ('d-2', 'profile-work', 'b', '', '', 'desktop'), ('d-3', 'profile-gone', 'a', '', '', 'desktop')`,
	}
	seeds := []storeplay.Seed{}
	for _, statement := range statements {
		seeds = append(seeds, storeplay.Seed{File: "home", SQL: statement})
	}
	return seeds
}
