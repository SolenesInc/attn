package rustvalues

import (
	"encoding/json"
	"testing"

	"github.com/victorarias/attn/internal/analytics"
	"github.com/victorarias/attn/internal/inbox"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/storeplay"
)

const (
	aWorkProfileOfActivity = `INSERT INTO profiles (id, name, current_desktop_id, last_used_at, created_at) VALUES ('profile-work', 'Work', '', '', '2025-01-01T00:00:00Z')`
	mine                   = "profile-00000000-0000-0000-0000-000000000000"
	workOfActivity         = "profile-work"
	gonesProfile           = `INSERT INTO profiles (id, name, current_desktop_id, last_used_at, created_at, deleted_at) VALUES ('profile-gone', 'Old <1>', '', '', '2025-01-01T00:00:00Z', '2025-02-01T00:00:00Z')`
	twoSessions            = `INSERT INTO sessions (id, user_label, directory, agent, profile_id, host) VALUES ('here', 'Here', '/srv', 'claude', 'profile-00000000-0000-0000-0000-000000000000', '00000000-0000-0000-0000-000000000000'), ('there', 'There', '/srv', 'codex', 'profile-work', '00000000-0000-0000-0000-000000000000')`
	beforeOfActivity       = "2025-01-01T00:00:01.5Z"
	later                  = "2025-03-01T00:00:00.000000007Z"
)

func TestTheStoresActivityIsAsRustsTestsSay(t *testing.T) {
	do := storeplay.Do
	workRule := `INSERT INTO approval_rules VALUES ('other', 'profile-work', 'Bash', 'ls', 'always', 'there', '2025-01-01T00:00:00Z')`
	matchesScenes(t, "activity",
		aScene(t, "approval rules of two profiles", inHome(aWorkProfileOfActivity, workRule),
			do("ApprovalRules", mine), do("KeepApprovalRules", mine, "s-1", "always", "Bash", []string{"ls", "cat <x>", "ls"}, beforeOfActivity),
			do("KeepApprovalRules", workOfActivity, "s-1", "always", "Bash", []string{"ls"}, beforeOfActivity), do("KeepApprovalRules", workOfActivity, "s-2", "session", "Bash", []string{"ls"}, beforeOfActivity),
			do("ApprovalRules", workOfActivity), do("ApprovalRulesInScope", workOfActivity, "s-1"), do("ApprovalRulesInScope", workOfActivity, "s-2"),
			do("ApprovalRuleProfile", "other"), do("ApprovalRuleProfile", "nothing"), do("RevokeApprovalRule", mine, "other"),
			do("RevokeApprovalRule", workOfActivity, "other"), do("RevokeApprovalRule", workOfActivity, "other"), do("ApprovalRules", workOfActivity)),
		aScene(t, "code navigation setups", nil,
			do("CodeNavSetups", "h", "r"), do("RecordCodeNavSetup", "h", "r", "go", "s-1"), do("RecordCodeNavSetup", "h", "r", "go", "s-2"), do("RecordCodeNavSetup", "h", "r", "rust", "s-1"), do("CodeNavSetups", "h", "r")),
		repositoryScene(t), moduleCommandScene(t), modelCallScene(t), commandUsageScene(t), quickCaptureScene(t), jobScene(t), cutJobScene(t),
		analyticsScene(t), watchScene(t), watchReconcileScene(t), damagedWatchScene(t), bytesWatchScene(t))
}

func repositoryScene(t *testing.T) scene {
	do := storeplay.Do
	pinned := do("PinRepository", "r <1>", "box")
	return aScene(t, "where a person opens repositories", nil,
		do("RepositoryChoices"), pinned, pinned,
		do("SetRepositoryDefaultClone", "r <1>", "box", "/srv/é"), do("SetRepositoryDefaultClone", "r <1>", "other", "/srv/o"),
		do("PinRepository", "r <1>", "other"), do("RepositoryChoices"), do("PinRepository", "r <1>", ""), do("PinRepository", "s", ""), do("RepositoryChoices"),
		do("SetRepositoryDefaultClone", "r <1>", "box", ""), do("SetRepositoryDefaultClone", "r <1>", "other", ""), do("SetRepositoryDefaultClone", "s", "h", ""), do("RepositoryChoices"))
}

func moduleCommandScene(t *testing.T) scene {
	do := storeplay.Do
	run := func(profile, id, at string) storeplay.Call {
		return do("StartModuleCommandRun", made{"ProfileID": profile, "RunID": id, "Module": "m <1>", "Command": "c", "Program": "/bin/true", "Caller": "session:here", "StartedAt": at})
	}
	damaged := `INSERT INTO module_command_runs (profile_id, run_id, module, command, program, caller, started_at) VALUES ('profile-work', 'damaged', 'm', 'c', 'p', 'x', '2025-01-01T00:00:00Z')`
	return aScene(t, "runs of module commands", inHome(aWorkProfileOfActivity, damaged),
		do("ModuleCommandRun", mine, "run-1"), run(mine, "run-1", beforeOfActivity), run(mine, "run-1", later), run(workOfActivity, "run-1", beforeOfActivity), run(workOfActivity, "run-2", "2025-07-01T00:00:00Z"),
		do("ModuleCommandRun", mine, "run-1"), do("ModuleCommandRun", workOfActivity, "damaged"),
		do("EndModuleCommandRun", mine, "run-1", "succeeded", "", made{"text": "<b> & é"}, later), do("ModuleCommandRun", mine, "run-1"), do("ModuleCommandRun", workOfActivity, "run-1"),
		do("EndModuleCommandRun", mine, "run-1", "failed", "again", 1, later), do("EndModuleCommandRun", mine, "nothing", "failed", "why", nil, later),
		do("EndModuleCommandRun", workOfActivity, "run-2", "failed", "why", nil, later), do("ModuleCommandRun", workOfActivity, "run-2"),
		run(workOfActivity, "run-3", "2025-01-02T00:00:00Z"), run(workOfActivity, "run-4", "2025-07-02T00:00:00Z"),
		do("EndRunningModuleCommandRuns", "2025-06-01T00:00:00Z", "the daemon <restarted>"),
		do("ModuleCommandRun", workOfActivity, "run-1"), do("ModuleCommandRun", workOfActivity, "run-3"), do("ModuleCommandRun", workOfActivity, "run-4"))
}

func modelCallScene(t *testing.T) scene {
	do := storeplay.Do
	call := func(at, task, sender, source string, cost float64, more made) made {
		out := made{"at": at, "task": task, "harness": "claude", "model": "claude-<x>", "took_ms": 1200, "tokens_in": 10, "tokens_out": 3, "usd_source": source, "outcome": "answered", "cost_usd": cost}
		if sender != "" {
			out["sender"], out["purpose"] = sender, "title <it>"
		}
		for name, value := range more {
			out[name] = value
		}
		return out
	}
	first := call("2025-01-01T00:00:00.000Z", "name", "Module", "priced", 0.5, made{"session_id": "here", "model_ms": 900})
	filter := func(sender, task, since string, limit int) made {
		out := made{"Sender": sender, "Task": task, "Limit": limit}
		if since != "" {
			out["Since"] = since
		}
		return out
	}
	return aScene(t, "what the model was asked and what it cost", inHome(aWorkProfileOfActivity, gonesProfile),
		do("ModelCalls", mine, filter("", "", "", 0)), do("TaskCosts", mine, ""),
		do("AddModelCall", mine, "report-1", first), do("AddModelCall", mine, "report-1", first),
		do("AddModelCall", mine, "", call("2025-01-02T00:00:00.000Z", "name", "", "unpriced", 9, nil)),
		do("AddModelCall", mine, "", call("2025-01-02T00:00:00.000Z", "name", "", "reported", 0.25, nil)),
		do("AddModelCall", mine, "", call("2025-01-03T00:00:00.000Z", "sum", "module", "priced", 2, made{"model_ms": 0})),
		do("AddModelCall", workOfActivity, "report-2", first), do("AddModelCall", "profile-gone", "", first), do("AddModelCall", "nobody", "", first),
		do("ModelCalls", mine, filter("", "", "", 0)), do("ModelCalls", mine, filter("MODULE", "", "", 0)), do("ModelCalls", mine, filter("", "name", "", 2)),
		do("ModelCalls", mine, filter("", "", "2025-01-02T00:00:00.000999Z", -1)), do("ModelCalls", workOfActivity, filter("module", "sum", "", 5)),
		do("TaskCosts", mine, ""), do("TaskCosts", mine, "2025-01-03T00:00:00Z"), do("TaskCosts", "nobody", ""),
		do("PruneModelCalls", "2025-01-02T00:00:00Z"), do("PruneModelCalls", "2025-01-02T00:00:00Z"), do("ModelCalls", mine, filter("", "", "", 0)))
}

func commandUsageScene(t *testing.T) scene {
	do := storeplay.Do
	used := `INSERT INTO command_usage (profile_id, command_id, score, last_used_at) VALUES ('profile-work', 'b <1>', 3.5, '2100-01-01T00:00:00.5Z'), ('profile-work', 'a', 2, '1970-01-01T00:00:00Z'), ('profile-broken', 'a', 1, 'yesterday')`
	broken := `INSERT INTO profiles (id, name, current_desktop_id, last_used_at, created_at) VALUES ('profile-broken', 'Broken', '', '', '2025-01-01T00:00:00Z')`
	return aScene(t, "the commands a person used", inHome(aWorkProfileOfActivity, gonesProfile, broken, used),
		do("GetCommandUsage", mine), do("GetCommandUsage", workOfActivity), do("GetCommandUsage", "nobody"), do("GetCommandUsage", "profile-gone"),
		do("RecordCommandUsage", workOfActivity, "b <1>"), do("RecordCommandUsage", workOfActivity, "b <1>"), do("GetCommandUsage", workOfActivity),
		do("RecordCommandUsage", workOfActivity, "a"), do("RecordCommandUsage", mine, "new"),
		do("RecordCommandUsage", "nobody", "a"), do("RecordCommandUsage", "profile-gone", "a"))
}

func quickCaptureScene(t *testing.T) scene {
	do := storeplay.Do
	files := `INSERT INTO attachments (attachment_id, profile_id, owner_kind, owner_id, name, media_type, byte_count, state) VALUES
		('att-1', 'profile-00000000-0000-0000-0000-000000000000', 'quick_capture', 'c-1', 'a <1>.png', 'image/png', 10, 'ready'),
		('att-2', 'profile-00000000-0000-0000-0000-000000000000', 'quick_capture', 'c-1', 'b', '', 5, 'ready'),
		('att-3', 'profile-00000000-0000-0000-0000-000000000000', 'quick_capture', 'c-2', 'late "one"', '', 1, 'uploading')`
	read := `INSERT INTO inbox_items (id, address, kind, text, created_at, notified_at, read_at) VALUES ('i-read', 'session:here', 'quick_capture', 't', '2025-01-01T00:00:00Z', '2025-01-01T00:00:00Z', '2025-01-02T00:00:00Z')`
	readCapture := `INSERT INTO quick_captures (profile_id, id, inbox_item_id, submission, mailbox_kind, mailbox_member_id, mailbox_session_id, body, created_at) VALUES ('profile-00000000-0000-0000-0000-000000000000', 'c-read', 'i-read', '{}', 'crew_member', 'trellis', '', 'read one', '2024-12-31T00:00:00.000000000Z')`
	message := func(id, content, kind string, attachments ...string) made {
		mailbox := made{"kind": kind, "member_id": "trellis"}
		if kind == "session" {
			mailbox = made{"kind": kind, "session_id": "here"}
		}
		return made{"cmd": "quick_capture_send", "capture_id": id, "content": content, "mailbox": mailbox, "attachment_ids": append([]string{}, attachments...), "request_id": "r-1", "profile_id": mine}
	}
	first := message("c-1", "hello <&> é", "crew_member", "att-2", "att-1")
	save := func(profile string, msg made, at string) storeplay.Call {
		return do("SaveQuickCapture", profile, msg, "session:here", at)
	}
	return aScene(t, "quick captures of two profiles", inHome(aWorkProfileOfActivity, files, read, readCapture),
		do("QuickCaptureReplay", mine, first), save(mine, first, beforeOfActivity), do("QuickCaptureReplay", mine, first),
		do("QuickCaptureReplay", mine, message("c-1", "other", "crew_member")), save(mine, first, later), save(mine, message("c-1", "other", "crew_member"), later),
		save(mine, message("c-2", "late", "crew_member", "att-3"), later), save(mine, message("c-3", "not its own", "crew_member", "att-1"), later),
		save(mine, message("c-2", "second", "crew_member"), beforeOfActivity), save(mine, message("c-4", "to a session", "session"), later), save(workOfActivity, message("c-1", "of work", "crew_member"), later),
		do("QuickCapture", mine, "c-1"), do("QuickCapture", mine, "c-4"), do("QuickCapture", mine, "c-read"), do("QuickCapture", mine, "nothing"), do("QuickCapture", workOfActivity, "c-2"),
		do("QuickCaptures", mine, 10, ""), do("QuickCaptures", mine, 1, ""), do("QuickCaptures", mine, 1, "c-2"), do("QuickCaptures", mine, 1, "c-1"), do("QuickCaptures", mine, 1, "c-read"),
		do("QuickCaptures", mine, 10, "c-4"), do("QuickCaptures", mine, 0, ""), do("QuickCaptures", mine, -1, "nothing"), do("QuickCaptures", mine, 1, "no <such>"),
		do("QuickCaptures", workOfActivity, 1, ""), do("QuickCaptures", workOfActivity, 1, "c-2"), do("QuickCaptures", "nobody", 5, ""))
}

func jobScene(t *testing.T) scene {
	do := storeplay.Do
	job := func(id, kind, key, state string, priority int, at string) made {
		out := made{"ID": id, "Kind": kind, "UniqueKey": key, "Priority": priority, "Payload": `{"a":"<b>"}`, "State": state, "MaxAttempts": 3, "CreatedAt": beforeOfActivity}
		if at != "" {
			out["ScheduledAt"], out["UpdatedAt"] = at, at
		}
		return out
	}
	upsert := func(rec made) storeplay.Call { return do("UpsertJob", rec) }
	damaged := `INSERT INTO jobs (id, kind, unique_key, priority, payload, result, state, attempts, max_attempts, scheduled_at, last_error, last_diagnostic, requeued, created_at, updated_at) VALUES
		('damaged', 'old', '', 0, '', '  ', 'paused', 0, 0, 'soon', '', '', 2, 'once', '2025-01-01T00:00:00Z')`
	again := job("j-1", "index", "a", "failed", 2, later)
	again["Attempts"], again["LastError"], again["LastDiagnostic"], again["Requeued"], again["Result"] = 2, "no <disk>", "tail", true, "[1]"
	return aScene(t, "the job queue's rows", inHome(damaged),
		do("DeleteJob", "damaged"), do("ListJobs"), do("NextScheduledJob"), do("EligibleJobs", later, 10),
		upsert(job("j-1", "index", "a", "queued", 1, beforeOfActivity)), upsert(job("j-2", "sync", "a", "queued", 5, later)), upsert(job("j-3", "index", "", "running", 0, beforeOfActivity)),
		upsert(job("j-4", "index", "", "done", 0, beforeOfActivity)), upsert(job("j-5", "sync", "", "queued", 5, "2025-12-01T00:00:00Z")), upsert(job("j-6", "other", "", "queued", 0, "")),
		upsert(job("j-7", "index", "a", "queued", 0, beforeOfActivity)), upsert(again),
		do("GetJob", "j-1"), do("GetJob", "nothing"), do("GetJobByUniqueKey", "index", "a"), do("GetJobByUniqueKey", "index", ""), do("GetJobByUniqueKey", "index", "b"),
		do("EligibleJobs", "2025-06-01T00:00:00Z", 10), do("EligibleJobs", "2025-06-01T00:00:00Z", 1), do("EligibleJobs", "2025-06-01T00:00:00Z", 10, "index", "other"),
		do("EligibleJobs", "2025-06-01T00:00:00Z", 10, "nothing"), do("NextScheduledJob"), do("NextScheduledJob", "sync"), do("NextScheduledJob", "nothing"),
		do("RecoverRunningJobs", later), do("RecoverRunningJobs", later), do("GetJob", "j-3"), do("TrimDoneJobs", later), do("TrimDoneJobs", later),
		do("DeleteJob", "j-2"), do("DeleteJob", "nothing"), do("ListJobs"))
}

func cutJobScene(t *testing.T) scene {
	do := storeplay.Do
	cut := `INSERT INTO jobs (id, kind, unique_key, payload, state, max_attempts, scheduled_at, last_error, last_diagnostic, created_at, updated_at) VALUES
		('cut', 'title', 'a', '{}', 'failed', 3, '2025-01-01T00:00:00.000000000Z', CAST(x'6261ff64' AS TEXT), CAST(x'e280a6287472756e63617465642920a96c65' AS TEXT), '2025-01-01T00:00:00.000000000Z', '2025-01-01T00:00:00.000000000Z')`
	return aScene(t, "a job whose diagnostic was cut inside a character", inHome(cut),
		do("GetJob", "cut"), do("GetJobByUniqueKey", "title", "a"), do("ListJobs"), do("EligibleJobs", later, 10))
}

func analyticsScene(t *testing.T) scene {
	do := storeplay.Do
	const secret, hexSecret = "abc", "616263"
	context, err := json.Marshal(protocol.VentContext{Harness: "claude <1>", Experimental: []string{}})
	if err != nil {
		t.Fatal(err)
	}
	vent := func(id, profile string, seq string) string {
		return `INSERT INTO vents (id, profile_id, session_id, turn, text, context, created_at, outbox_seq) VALUES ('` + id + `', '` + profile + `', 'here', '` + id + `', 'ugh <1>', '` + string(context) + `', '2025-01-01T00:00:00.000000000Z', ` + seq + `)`
	}
	waiting := `INSERT INTO analytics_outbox (stream, seq, at, record) VALUES ('vent', 1, '2025-01-01T00:00:00.000000000Z', '{"v":1}'), ('vent', 2, '2025-01-01T00:00:00.000000000Z', '{"v":2}'), ('bus_mbox', 1, '2025-01-01T00:00:00.000000000Z', '{"m":1}')`
	desktops := `INSERT INTO desktops (id, profile_id, order_key, created_at, updated_at, kind) VALUES ('d-1', 'profile-work', 'a', '', '', 'desktop'), ('d-2', 'profile-work', 'b', '', '', 'home'), ('d-3', 'profile-gone', 'a', '', '', 'desktop')`
	build := func(version string) made {
		return made{"app_channel": "dev", "app_version": version, "arch": "arm64", "build_time": "now", "channel": "<dev>", "commit": "abc", "dirty": false, "fingerprint": "f", "os": "linux", "protocol": "1", "version": version}
	}
	record := func(stream string, seq int, at string, more made) made {
		out := made{"stream": stream, "seq": seq, "name": "seen <" + stream + ">", "at": at}
		for name, value := range more {
			out[name] = value
		}
		return out
	}
	keep := func(record made, build made, secret string) storeplay.Call {
		return do("AppendAnalyticsRecord", record, build, secret, "")
	}
	number := func(stream string, build made) storeplay.Call {
		return do("AppendAnalyticsStreamRecord", record(stream, 0, later, made{"bytes": 12, "props": made{"z": 1, "a": "<&>"}}), build, secret, "")
	}
	forwarded := []string{`{"stream":"cli","seq":9,"name":"n","at":"2025-02-01T00:00:00Z"}`, `{"stream":"cli","seq":9,"name":"again","at":"2025-02-01T00:00:00Z"}`}
	generation := analytics.HashSubject([]byte(hexSecret), "generation/")
	bus := record("bus", 1, beforeOfActivity, made{"subject": "s"})
	sent := []made{bus, record("vent", 1, beforeOfActivity, nil), record("vent", 7, beforeOfActivity, nil)}
	copy := copied("settings", "analytics.subject_secret", 1, made{"key": "analytics.subject_secret", "value": "646566"})
	return aScene(t, "the analytics outbox", inHome(anOutpost, aWorkProfileOfActivity, gonesProfile, vent("v-1", mine, "1"), vent("v-2", workOfActivity, "2"), waiting, desktops),
		do("DatabaseBytes"), do("CountDesktops"), do("UnsentAnalyticsRecords", 10, build("0"), ""),
		keep(bus, build("1"), secret), number("app", build("1")),
		do("SetSettingChecked", "analytics.subject_secret", hexSecret),
		keep(bus, build("1"), secret), keep(bus, build("2"), secret), keep(record("bus", 2, beforeOfActivity, nil), build("2"), "wrong"), number("app", build("1")), number("app", build("2")),
		do("UnsentAnalyticsRecords", 1, build("0"), ""), do("UnsentAnalyticsRecords", 10, build("0"), ""),
		do("AnalyticsRecords", mine, "", 0, 20), do("AnalyticsRecords", workOfActivity, "vent", 0, 20), do("AnalyticsRecords", mine, "bus", 0, 20), do("AnalyticsRecords", mine, "app", 6, 1), do("AnalyticsStatus"),
		do("MarkAnalyticsSent", sent, later), do("MarkAnalyticsSent", sent, later), do("MarkAnalyticsSent", []made{}, later), do("AnalyticsStatus"), do("UnsentAnalyticsRecords", 10, build("0"), ""),
		do("ImportAnalyticsRecords", build("3"), forwarded, "stale"), do("ImportAnalyticsRecords", build("3"), []string{"not a record"}, generation), do("ImportAnalyticsRecords", build("3"), forwarded, generation),
		do("PruneAnalyticsOutbox", "2025-06-01T00:00:00Z", "2025-02-15T00:00:00Z"), do("AnalyticsStatus"), do("Rows", "home.analytics_outbox"), do("Rows", "home.analytics_builds"),
		do("DeleteUnsentAnalyticsRecords"), do("Rows", "home.analytics_outbox"), do("ClearAnalyticsOutbox"), do("ClearAnalyticsOutbox"), do("AnalyticsStatus"),
		do("ApplyCopy", "box", []made{copy}), do("UnsentAnalyticsRecords", 1, build("0"), "box"), do("AppendAnalyticsStreamRecord", record("run", 0, later, nil), build("1"), "ZGVm", "box"), do("AnalyticsStatus"), do("ClearAnalyticsOutbox"), do("AnalyticsStatus"))
}

const (
	aPROfActivity = "github.com/a/b#1"
	otherPR       = "github.com/a/b#2"
	watched       = "2025-01-01T00:00:01.500000000Z"
	seedWait      = `INSERT INTO seed_waits (seed_id, profile_id, tender, note, deadline, set_at, set_by, ended) VALUES ('s-1', 'profile-work', 'session:there', '', 0, '', '', ''), ('s-2', 'profile-work', 'session:there', '', 0, '', '', 'done')`
)

func pullRequest(session, id string, number int) made {
	return made{"SessionID": session, "PRID": id, "Repository": "a/b", "Number": number, "URL": "https://github.com/a/b/pull/<1>"}
}

func watchScene(t *testing.T) scene {
	do := storeplay.Do
	watch := func(session, to, mode, reviewer, at string) storeplay.Call {
		return do("WatchPullRequest", pullRequest(session, aPROfActivity, 1), to, mode, reviewer, at)
	}
	return aScene(t, "watches on pull requests", inHome(aWorkProfileOfActivity, twoSessions, seedWait),
		do("PullRequestWatches"), do("PullRequestWatch", "session:here", aPROfActivity), do("WatchedSessionPullRequests"), do("SessionPullRequestSessionIDs", aPROfActivity),
		watch("here", "session:here", "green", "", beforeOfActivity), watch("here", "session:here", "green", "", later), watch("here", "session:here", "codex", "", later),
		watch("here", "session:here", "formal-review", " Bob ", beforeOfActivity), watch("here", "session:here", "formal-review", "bob", later),
		watch("here", "session:here", "green", "bob", later), watch("here", "session:here", "nope <1>", "", later),
		watch("there", "seed:s-1", "green", "", later), do("WatchPullRequest", pullRequest("there", otherPR, 2), "seed:s-2", "codex", "", beforeOfActivity),
		do("PullRequestWatches"), do("PullRequestWatch", "session:here", aPROfActivity), do("PullRequestWatch", "session:there", aPROfActivity),
		do("PullRequestWatchesTo", "session:here"), do("PullRequestWatchesTo", "seed:s-9"), do("PullRequestWatchesToWaitingSeeds"),
		do("WatchedSessionPullRequests"), do("SessionPullRequestSessionIDs", aPROfActivity),
		do("MovePullRequestWatch", "session:here", "seed:s-3", aPROfActivity), do("MovePullRequestWatch", "seed:s-3", "seed:s-1", aPROfActivity),
		do("MovePullRequestWatch", "seed:s-3", "seed:s-1", aPROfActivity), do("MovePullRequestWatch", "seed:s-9", "seed:s-4", aPROfActivity), do("PullRequestWatches"),
		do("StopPullRequestWatch", "seed:s-1", aPROfActivity), do("StopPullRequestWatch", "seed:s-1", aPROfActivity), do("PullRequestWatches"), do("WatchedSessionPullRequests"))
}

func watchReconcileScene(t *testing.T) scene {
	do := storeplay.Do
	item := func(id, to, key, text string) made {
		return made{"ID": id, "To": to, "Kind": inbox.Notice, "Text": text, "Hint": "h", "Source": aPROfActivity, "Key": key}
	}
	action := func(id, to string) made { return item(id, to, "pull-request-watch:"+aPROfActivity, "do <it>") }
	outage := item("out-1", "session:here", "pull-request-outage:"+aPROfActivity, "cannot look")
	update := func(more made) storeplay.Call {
		out := made{
			"To": "session:here", "SessionID": "here", "PRID": aPROfActivity, "CreatedAt": watched, "Mode": "formal-review", "Reviewer": "BOB",
			"Cursor":     made{"initialized": true, "head_sha": "abc", "head_observed_at": beforeOfActivity, "seen_feedback_ids": []string{"f<1>"}, "thread_states": made{"t": true}, "thread_generations": made{"t": 2}, "last_action": "act", "action_generation": 1},
			"Status":     made{"Title": "Fix <it>", "Draft": true, "State": "open", "CIStatus": "pending", "ReviewStatus": "none", "MergeableState": "clean", "HeadSHA": "abc", "HeadBranch": "fix"},
			"Evaluation": made{"state": "waiting", "reason": "checks", "description": "d", "settling_until": later},
			"At":         later,
		}
		for name, value := range more {
			out[name] = value
		}
		return do("ReconcilePullRequestWatch", out)
	}
	failure := func(mode, message string, item any) storeplay.Call {
		return do("RecordPullRequestWatchFailure", "session:here", "here", aPROfActivity, watched, mode, "bob", message, item, later)
	}
	return aScene(t, "looking at a watched pull request", inHome(twoSessions),
		do("WatchPullRequest", pullRequest("here", aPROfActivity, 1), "session:here", "formal-review", "Bob", beforeOfActivity),
		update(made{"MailboxItems": []made{action("i-1", "session:here")}}), update(nil),
		do("PullRequestWatch", "session:here", aPROfActivity), do("WatchedSessionPullRequests"),
		update(made{"FeedbackError": "no <feedback>"}), do("PullRequestWatch", "session:here", aPROfActivity),
		update(made{"Mode": "green"}), update(made{"Reviewer": "eve"}), update(made{"CreatedAt": beforeOfActivity}), update(made{"PRID": otherPR}),
		failure("formal-review", "api <down>", outage), failure("formal-review", "api <down>", outage), failure("formal-review", "api gone", nil),
		failure("green", "api <down>", outage), do("RecordPullRequestWatchFailure", "session:there", "here", aPROfActivity, watched, "formal-review", "bob", "x", nil, later),
		do("PullRequestWatch", "session:here", aPROfActivity), do("Rows", "home.inbox_items"),
		update(made{"FeedbackError": "still"}), do("Rows", "home.inbox_items"),
		update(made{"ClearAction": true, "MailboxItems": []made{action("i-2", "session:here")}}), do("Rows", "home.inbox_items"),
		do("MovePullRequestWatch", "session:here", "seed:s-1", aPROfActivity), do("Rows", "home.inbox_items"),
		do("WatchPullRequest", pullRequest("here", aPROfActivity, 1), "session:here", "formal-review", "bob", beforeOfActivity),
		update(made{"MailboxItems": []made{action("i-3", "session:here")}}),
		do("MovePullRequestWatch", "seed:s-1", "session:here", aPROfActivity), do("Rows", "home.inbox_items"),
		do("WatchPullRequest", pullRequest("here", aPROfActivity, 1), "session:here", "codex", "", later),
		update(made{"Mode": "codex", "Reviewer": "", "CreatedAt": later, "Terminal": true, "Evaluation": made{"state": "merged", "reason": "pull_request_merged"}}),
		do("PullRequestWatches"))
}

func damagedWatchScene(t *testing.T) scene {
	do := storeplay.Do
	damaged := `INSERT INTO pull_request_watches (address, session_id, pr_id, mode, reviewer, created_at, cursor_json) VALUES ('session:here', 'here', 'p', 'sometimes', '', '', 'null'), ('session:there', 'there', 'p', 'green', '', '', 'nope')`
	records := `INSERT INTO session_pull_requests (session_id, pr_id, repository, number, url, created_at) VALUES ('here', 'p', 'a/b', 1, 'u', ''), ('there', 'p', 'a/b', 1, 'u', '')`
	return aScene(t, "a watch that does not read", inHome(twoSessions, damaged, records),
		do("PullRequestWatch", "session:here", "p"), do("PullRequestWatch", "session:there", "p"), do("PullRequestWatches"), do("WatchedSessionPullRequests"), do("PullRequestWatchesTo", "session:there"),
		do("StopPullRequestWatch", "session:there", "p"), do("PullRequestWatches"))
}

func bytesWatchScene(t *testing.T) scene {
	do := storeplay.Do
	watch := `INSERT INTO pull_request_watches (address, session_id, pr_id, mode, reviewer, created_at, cursor_json, last_error, feedback_error) VALUES ('session:here', 'here', 'p', 'green', '', '', '{}', CAST(x'6768ff' AS TEXT), CAST(x'e28061' AS TEXT))`
	record := `INSERT INTO session_pull_requests (session_id, pr_id, repository, number, url, created_at, title, head_branch) VALUES ('here', 'p', 'a/b', 1, 'u', '', CAST(x'74ff' AS TEXT), CAST(x'62ff' AS TEXT))`
	return aScene(t, "a watch with words that are not text", inHome(twoSessions, watch, record),
		do("PullRequestWatches"), do("PullRequestWatch", "session:here", "p"), do("WatchedSessionPullRequests"), do("PullRequestWatchesTo", "session:here"))
}
