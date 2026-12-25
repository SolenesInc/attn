package rustvalues

import (
	"slices"
	"testing"

	"github.com/victorarias/attn/internal/storeplay"
)

const (
	noProfile   = "  "
	anOldMoment = "2025-01-01T00:00:00.000000000Z"
)

func in(profile, name string, args ...any) storeplay.Call {
	return storeplay.Do("ForProfile."+name, append([]any{profile}, args...)...)
}

func inEach(name string, args ...any) []storeplay.Call {
	return []storeplay.Call{in(mine, name, args...), in(workOfActivity, name, args...), in(" profile-work ", name, args...)}
}

func calls(groups ...[]storeplay.Call) []storeplay.Call { return slices.Concat(groups...) }

func one(call ...storeplay.Call) []storeplay.Call { return call }

func featureSeeds(statements ...string) []storeplay.Seed {
	return inHome(append([]string{aWorkProfileOfActivity, twoSessions}, statements...)...)
}

func TestTheStoresProfileFeaturesAreAsRustsTestsSay(t *testing.T) {
	matchesScenes(t, "profile_features",
		profileAskScene(t), profileAskNoteScene(t), profileAutomationScene(t), endedAutomationScene(t), profileRecordScene(t), profilePhoneScene(t),
		profileBotScene(t), profileNoticeScene(t), profileVentScene(t), profileThingScene(t), profileDelegationScene(t), noProfileScene(t))
}

const closedSessions = `INSERT INTO sessions (id, user_label, directory, agent, profile_id, host, closed_at) VALUES
	('closed-here', 'Closed here', '/srv', 'claude', 'profile-00000000-0000-0000-0000-000000000000', '00000000-0000-0000-0000-000000000000', '2025-01-02T00:00:00Z'),
	('closed-there', 'Closed there', '/srv', 'claude', 'profile-work', '00000000-0000-0000-0000-000000000000', '2025-01-02T00:00:00Z'),
	('closed-loose', 'Closed loose', '/srv', 'claude', '', '00000000-0000-0000-0000-000000000000', '2025-01-02T00:00:00Z')`

func askRow(id, session, address, answeredAt string) string {
	return "INSERT INTO asks (id, session_id, address, subject, markdown, base_dir, host, created_at, answered_at, answers) VALUES ('" +
		id + "', '" + session + "', '" + address + "', 's &lt;" + id + "&gt;', 'm', '/srv', 'box', '" + anOldMoment + "', '" + answeredAt + "', '" + map[bool]string{true: "[]", false: ""}[answeredAt != ""] + "')"
}

func profileAsks() []string {
	return []string{
		"INSERT INTO crew_members (member_key, profile_id, name) VALUES ('ann', 'profile-work', 'Ann')",
		"INSERT INTO sessions (id, user_label, directory, agent, profile_id, host) VALUES ('loose', 'Loose', '/srv', 'claude', '', '00000000-0000-0000-0000-000000000000')",
		closedSessions,
		askRow("mine", "here", "session:there", ""), askRow("work", "there", "session:here", ""),
		askRow("to-work", "nobody", "session:there", ""), askRow("to-mine", "", "session:here", ""),
		askRow("to-ann", "nobody", "member:ann", ""), askRow("to-nobody", "nobody", "member:bob", ""),
		askRow("free", "nobody", "seed:s-1", ""), askRow("loose-to-work", "loose", "session:there", ""),
		askRow("answered", "there", "session:here", anOldMoment),
		askRow("closed-work", "closed-there", "session:here", ""), askRow("to-closed-work", "nobody", "session:closed-there", ""), askRow("closed-loose-to-work", "closed-loose", "session:closed-there", ""),
	}
}

func profileAskScene(t *testing.T) scene {
	do := storeplay.Do
	at := "2025-01-01T00:00:05Z"
	reply := made{"answered_at": at, "answers": []any{}, "note": "noted"}
	amendment := made{"Markdown": "again", "AmendedAt": at}
	asked := []storeplay.Call{}
	for _, id := range []string{"mine", "work", "to-work", "to-mine", "to-ann", "to-nobody", "free", "loose-to-work", "answered", "closed-work", "to-closed-work", "closed-loose-to-work", "nothing"} {
		asked = append(asked, inEach("GetAsk", id)...)
		asked = append(asked, inEach("GetOpenAsk", id)...)
	}
	for _, session := range []string{"here", "there", "nobody", "", " there ", "closed-there", "closed-loose"} {
		asked = append(asked, inEach("OpenAsksFrom", session)...)
	}
	fact := made{"name": "ask.changed", "subject": "x"}
	writes := one(
		in(mine, "AmendAsk", "work", amendment, fact), in(workOfActivity, "AmendAsk", "work", amendment, fact), in(mine, "AmendAsk", "answered", amendment), in(mine, "AmendAsk", "nothing", amendment),
		in(mine, "CloseAsk", "to-ann", fact), in(mine, "CloseAsk", "answered"), in(mine, "CloseAsk", "nothing"), in(workOfActivity, "CloseAsk", "to-ann", fact), in(workOfActivity, "CloseAsk", "to-ann"),
		in(workOfActivity, "ReplyToAsk", "mine", reply, nil, at, fact), in(mine, "ReplyToAsk", "mine", reply, nil, at, fact), in(mine, "ReplyToAsk", "mine", reply, nil, at, fact),
		in(mine, "ReplyToAsk", "work", reply, nil, at), in(workOfActivity, "ReplyToAsk", "work", reply, nil, at), in(mine, "ReplyToAsk", "nothing", reply, nil, at),
		do("GetAsk", "mine"), do("GetAsk", "work"), do("Rows", "home.bus_events"))
	return aScene(t, "asks of two profiles", featureSeeds(profileAsks()...), calls(asked, writes)...)
}

func profileAskNoteScene(t *testing.T) scene {
	do := storeplay.Do
	table := "CREATE TABLE doc_1 (id TEXT NOT NULL PRIMARY KEY, body TEXT NOT NULL, rev INTEGER NOT NULL DEFAULT 1, created_at TEXT NOT NULL, updated_at TEXT NOT NULL) WITHOUT ROWID"
	collection := "INSERT INTO document_collections (id, namespace, collection, fields_json, text_json, updated_at) VALUES (1, 'test/space', 'notes', '[]', '[]', '" + anOldMoment + "')"
	notes := made{"namespace": "test/space", "collection": "notes", "table": "doc_1"}
	note := func(id string) made { return made{"schema": notes, "id": id, "body": `{"text":"a"}`} }
	changed := func(id string) made {
		return made{"name": "document.changed", "subject": "test/space/notes/" + id, "payload": `{"namespace":"test/space","collection":"notes","id":"` + id + `"}`}
	}
	reply := made{"answered_at": "2025-01-01T00:00:30Z", "answers": []any{}}
	replying := func(profile, ask, id string) storeplay.Call {
		return in(profile, "ReplyToAskWithNote", ask, reply, nil, note(id), changed(id), []any{}, "2025-01-01T00:00:31Z")
	}
	return aScene(t, "a reply with a note, by the asker's profile and by another", featureSeeds(append(profileAsks(), table, collection)...),
		replying(mine, "work", "n-1"), replying(mine, "nothing", "n-2"), replying(workOfActivity, "work", "n-3"), replying(workOfActivity, "work", "n-4"),
		replying(noProfile, "mine", "n-5"), replying(mine, "mine", "n-6"), do("GetAsk", "work"), do("GetAsk", "mine"), do("Rows", "home.doc_1"), do("Rows", "home.bus_events"))
}

func profileAutomationScene(t *testing.T) scene {
	do := storeplay.Do
	day := func(n string) string { return "2025-02-" + n + "T10:00:00.25Z" }
	named := func(profile string, id int, name, spec, at string, launch any, restore bool, fact ...string) storeplay.Call {
		call := in(profile, "UpsertAutomationDefinitionWithLaunch", id, name, spec, at, launch, restore)
		for _, name := range fact {
			call.Args = append(call.Args, name)
		}
		return call
	}
	desktops := []string{
		"INSERT INTO desktops (id, profile_id, order_key, created_at, updated_at, kind) VALUES ('d-mine', '" + mine + "', 'b', '', '', 'desktop'), ('d-work', 'profile-work', 'b', '', '', 'desktop')",
	}
	read := []storeplay.Call{}
	for _, id := range []int{1, 2, 3, 9} {
		for _, name := range []string{"GetAutomationDefinition", "GetAutomationDefinitionIncludingDeleted", "GetAutomationGuardCheck", "GetAutomationScheduleCursor"} {
			read = append(read, inEach(name, id)...)
		}
		read = append(read, inEach("ListAutomationRunsWithOccurrenceKeys", id, 5)...)
	}
	for _, run := range []string{"run-1", "run-2", "run-3", "nothing"} {
		read = append(read, inEach("GetAutomationRun", run)...)
		read = append(read, inEach("GetAutomationProvenanceRecord", run)...)
	}
	seeds := featureSeeds(desktops...)
	made3 := one(
		named(mine, 0, "Manual", aManualSpec, day("01"), nil, false, "automation.changed"),
		named(workOfActivity, 0, "Nightly", aNightlySpec, day("02"), made{"Own": true}, false),
		named(workOfActivity, 0, "Once", anOnceSpec, day("03"), made{"DesktopID": "d-work"}, false),
		named(mine, 0, "Bot", aBotSpec, day("03"), made{"DesktopID": "d-work"}, false),
		named(mine, 0, "Bot", aBotSpec, day("03"), made{"DesktopID": "d-nothing"}, false))
	damage := one(do("SetAutomationScheduleCursor", 2, day("04")), do("RecordAutomationGuardSkip", 2, "test -f x", "empty", "", day("04")))
	writes := one(
		named(mine, 2, "Taken", aManualSpec, day("05"), nil, false), named(workOfActivity, 1, "Taken", aManualSpec, day("05"), made{"DesktopID": "d-work"}, false),
		named(mine, 1, "Kept", aManualSpec, day("06"), made{"DesktopID": "d-work"}, false), named(mine, 1, "Placed", aManualSpec, day("06"), made{"DesktopID": "d-mine"}, false),
		named(mine, 1, "Same desktop", aMemberSpec, day("07"), made{"DesktopID": "d-mine"}, false), named(mine, 1, "New desktop", aMemberSpec, day("07"), made{"DesktopName": "Fresh"}, false),
		named(mine, 9, "Nobody", aManualSpec, day("07"), nil, false),
		in(mine, "SetAutomationEnabled", 2, false, day("08"), made{"name": "automation.changed", "subject": "2"}), in(workOfActivity, "SetAutomationEnabled", 2, false, day("08"), made{"name": "automation.changed", "subject": "2"}),
		in(workOfActivity, "SetAutomationEnabled", 1, false, day("08")), in(mine, "SetAutomationEnabled", 9, false, day("08")),
		do("DeleteAutomationDefinition", 1, day("09")), in(workOfActivity, "SetAutomationEnabled", 1, true, day("10")),
		named(workOfActivity, 1, "Back", aManualSpec, day("11"), nil, true), named(mine, 1, "Back", aManualSpec, day("11"), nil, true))
	after := calls(inEach("ListAutomationDefinitions"), inEach("GetAutomationDefinition", 1), inEach("GetAutomationDefinitionIncludingDeleted", 1), inEach("ListAutomationRunsWithOccurrenceKeys", 1, 5))
	claims := one(
		do("ClaimManualAutomationRun", 1, "r1", "subject", `{"a":1}`, 1, "{}", day("04"), aRun("1")),
		do("ClaimManualAutomationRun", 2, "r2", "subject", `{}`, 1, "{}", day("04"), aRun("2")),
		do("ClaimManualAutomationRun", 3, "r3", "subject", `{}`, 1, "{}", day("04"), aRun("3")))
	return aScene(t, "automations of two profiles", seeds,
		calls(inEach("ListAutomationDefinitions"), made3, claims, damage, inEach("ListAutomationDefinitions"), read, writes, after,
			one(do("Rows", "home.automation_definitions"), do("Rows", "home.desktops"), do("Rows", "home.bus_events")))...)
}

func endedAutomationScene(t *testing.T) scene {
	do := storeplay.Do
	at := "2025-02-01T10:00:00Z"
	write := func(profile string, id int, launch any) storeplay.Call {
		return in(profile, "UpsertAutomationDefinitionWithLaunch", id, "Nightly", aNightlySpec, at, launch, false)
	}
	read := []storeplay.Call{}
	for _, name := range []string{"GetAutomationDefinition", "GetAutomationDefinitionIncludingDeleted", "GetAutomationGuardCheck", "GetAutomationScheduleCursor"} {
		read = append(read, inEach(name, 1)...)
	}
	return aScene(t, "an automation whose desktop is gone, and its end", featureSeeds("INSERT INTO launch_desktops VALUES ('automation', '1', 'missing', 1)"), calls(one(
		write(workOfActivity, 0, nil), write(mine, 1, made{"DesktopID": "missing"}), write(workOfActivity, 1, made{"DesktopID": "missing"}), write(workOfActivity, 1, made{"DesktopID": "nowhere"}),
		write(workOfActivity, 9, made{"DesktopID": "missing"}), write(workOfActivity, 9, made{"Own": true}), write(workOfActivity, 9, made{"DesktopName": "Fresh"}),
		do("SetAutomationScheduleCursor", 1, at), do("RecordAutomationGuardSkip", 1, "test -f x", "empty", "", at)), read,
		one(do("DeleteAutomationDefinition", 1, at)), read, inEach("SetAutomationEnabled", 1, false, at), one(do("Rows", "home.launch_desktops")))...)
}

func profileRecordScene(t *testing.T) scene {
	do := storeplay.Do
	early := "2025-01-01T00:00:00.000Z"
	call := func(task string, cost float64) made {
		return made{"at": early, "task": task, "harness": "claude", "model": "m", "took_ms": 1, "tokens_in": 1, "tokens_out": 1, "usd_source": "reported", "outcome": "answered", "cost_usd": cost}
	}
	run := made{"ended_at": "2025-01-01T00:00:00.001Z", "session_id": "here", "tokens_in": 3, "tokens_out": 4, "usd": 0.5}
	filter := made{"Sender": "", "Task": "", "Since": "", "Limit": 0}
	module := func(profile, id string) storeplay.Call {
		return do("StartModuleCommandRun", made{"ProfileID": profile, "RunID": id, "Module": "m", "Command": "c", "Program": "/bin/true", "Caller": "session:here", "StartedAt": anOldMoment})
	}
	request := func(id, profile string) storeplay.Call {
		return do("AddUpdateRequest", made{"ID": id, "ProfileID": profile}, "pending", "", anOldMoment)
	}
	member := func(key, profile, name string) made { return made{"Key": key, "ProfileID": profile, "Name": name} }
	seeds := featureSeeds(
		"INSERT INTO seed_waits (seed_id, profile_id, tender, note, deadline, set_at, set_by, ended) VALUES ('s-mine', '"+mine+"', 'session:here', '', 0, '', '', ''), ('s-work', 'profile-work', 'session:here', '', 0, '', '', ''), ('s-done', 'profile-work', 'session:here', '', 0, '', '', 'done')",
		"INSERT INTO vents (id, profile_id, session_id, turn, text, context, created_at, outbox_seq) VALUES ('v-mine', '"+mine+"', 'here', '1', 'x', '{}', '', 1), ('v-work', 'profile-work', 'there', '1', 'x', '{}', '', 2)",
		"INSERT INTO analytics_outbox (stream, seq, at, record) VALUES ('vent', 1, '"+anOldMoment+"', '{\"v\":1}'), ('vent', 2, '"+anOldMoment+"', '{\"v\":2}'), ('bus_mbox', 1, '"+anOldMoment+"', '{\"m\":1}')")
	written := one(
		in(mine, "RecordCommandUsage", "cmd-a"), in(workOfActivity, "RecordCommandUsage", "cmd-b"), in(workOfActivity, "RecordCommandUsage", "  "),
		do("AddModelCall", mine, "report-1", call("name", 1)), do("AddModelCall", workOfActivity, "report-2", call("sum", 2)),
		do("AddNoticeRun", "profile-work", "r1", run), do("AddNoticeRun", mine, "r2", run), do("AddNoticeRun", mine, "r3", run),
		module(mine, "run-1"), module(workOfActivity, "run-1"), module(workOfActivity, "run-2"),
		request("q-mine", mine), request("q-work", "profile-work"),
		in(mine, "CreateCrewMember", member("ann", "profile-work", "Ann")), in(workOfActivity, "CreateCrewMember", member("bob", mine, "Bob")),
		in(workOfActivity, "CreateCrewMember", member("ann", "profile-work", "Ann")), in(mine, "CreateCrewMember", member("cy", "", "")),
		do("Rows", "home.crew_members"), do("Rows", "home.command_usage"))
	read := calls(
		inEach("GetCommandUsage"), inEach("ModelCalls", filter), inEach("TaskCosts", ""), inEach("NoticeRunCost", anOldMoment),
		inEach("ModuleCommandRun", "run-1"), inEach("ModuleCommandRun", "run-2"), inEach("AnalyticsRecords", "", 0, 10), inEach("AnalyticsRecords", "vent", 0, 10), inEach("AnalyticsRecords", "bus_mbox", 0, 1), inEach("AnalyticsRecords", "vent", 2, 10),
		inEach("OpenWaitsTendedBy", "session:here"),
		one(do("CrewIdentities"), in(mine, "DeclinePendingUpdateRequests"), do("PendingUpdateRequests"), in(workOfActivity, "DeclinePendingUpdateRequests"), do("PendingUpdateRequests")))
	return aScene(t, "what a profile records, and its crew", seeds, calls(written, read)...)
}

func profilePhoneScene(t *testing.T) scene {
	do := storeplay.Do
	fact := made{"name": "phones.changed", "subject": ""}
	paired := func(phone, profile string) storeplay.Call {
		return do("AddPhonePairing", made{"PhoneID": phone, "ProfileID": profile, "PhoneSignPub": "sign-" + phone, "PhoneNoisePub": "noise-" + phone, "Name": phone, "CreatedAt": anOldMoment})
	}
	bell := func(profile, device, session string) made {
		return made{"ProfileID": profile, "DeviceID": device, "SessionID": session, "Level": "all"}
	}
	sender := func(id, profile, name string) made {
		return made{"ID": id, "Name": name, "Kind": "sender", "CreatedAt": anOldMoment, "ProfileID": profile}
	}
	now := "2025-02-01T00:00:00Z"
	listed := calls(inEach("PhonePairings"), inEach("ActivePhonePairings", now), inEach("LivePhonePushBells", now), inEach("LiveSessionPhonePushBells", "s-1", now),
		inEach("Clients", "sender"), inEach("ClientNameTaken", "one"), inEach("ClientNameTaken", "TWO"))
	written := one(
		paired("a", mine), paired("b", "profile-work"), paired("c", "profile-work"),
		in(mine, "SetPhonePairingPushPrefs", "b", "none", true, "", fact), in(workOfActivity, "SetPhonePairingPushPrefs", "b", "none", true, "", fact), in(mine, "SetPhonePairingPushPrefs", "a", "attention", false, "", fact),
		in(mine, "SetPhonePushBell", bell("profile-work", "a", "s-1")), in(workOfActivity, "SetPhonePushBell", bell(mine, "b", "s-1")), in(workOfActivity, "SetPhonePushBell", bell("", "", "s-1")),
		in(mine, "AddClient", sender("one", "profile-work", "One"), "h-1", fact), in(workOfActivity, "AddClient", sender("two", mine, "Two"), "h-2", fact), in(mine, "AddClient", sender("two", mine, "Three"), "h-3", fact))
	removed := one(
		in(mine, "ClearPhonePushBell", "b", "s-1"), in(workOfActivity, "ClearPhonePushBell", "b", "s-1"), in(mine, "ClearPhonePushBell", "a", "s-1"),
		in(mine, "RemovePhonePairing", "c", fact), in(workOfActivity, "RemovePhonePairing", "c", fact), in(workOfActivity, "RemovePhonePairing", "c", fact), in(mine, "RemovePhonePairing", "a", fact),
		in(mine, "RevokeClient", "two", "sender", fact), in(mine, "RevokeClient", "Two", "sender", fact), in(workOfActivity, "RevokeClient", "Two", "sender", fact), in(mine, "RevokeClient", "one", "sender", fact))
	return aScene(t, "phones, bells and senders of two profiles", featureSeeds(), calls(written, listed, removed, listed, one(do("Rows", "home.clients"), do("Rows", "home.bus_events")))...)
}

func profileBotScene(t *testing.T) scene {
	do := storeplay.Do
	seeds := featureSeeds(
		"INSERT INTO bots (id, profile_id, name, folder, session_id, created_at, instructions_version) VALUES ('b-mine', '"+mine+"', 'Scout', '/srv/m', 'here', '2025-01-01T00:00:00Z', 2), ('b-work', 'profile-work', 'Scout', '/srv/w', 'there', '2025-01-01T00:00:00Z', 2)",
		"INSERT INTO bot_versions (bot_id, what, version, title, text, saved_at) VALUES ('b-mine', 'instructions', 1, 't', 'old', '"+anOldMoment+"'), ('b-mine', 'instructions', 2, 't', 'new', '"+anOldMoment+"'), ('b-work', 'instructions', 1, 't', 'old', '"+anOldMoment+"'), ('b-work', 'instructions', 2, 't', 'new', '"+anOldMoment+"')")
	change := func(name string) made { return made{"Instructions": name, "By": "user"} }
	fact := made{"name": "bot.changed", "subject": "b"}
	read := calls(inEach("Bots"), inEach("BotVersions", "b-mine"), inEach("BotVersions", "b-work"), inEach("BotVersions", "nothing"))
	written := one(
		in(mine, "SetBot", "b-work", change("taken"), fact), in(workOfActivity, "SetBot", "b-work", change("given"), fact), in(mine, "SetBot", "nothing", change("x"), fact),
		in(mine, "RevertBot", "b-work", "instructions", 0, "user", fact), in(workOfActivity, "RevertBot", "b-mine", "instructions", 0, "user", fact),
		in(mine, "RevertBot", "b-mine", "instructions", 0, "user", fact), in(mine, "RevertBot", "nothing", "instructions", 0, "user", fact))
	return aScene(t, "bots of two profiles", seeds, calls(read, written, read, one(do("Rows", "home.bots"), do("Rows", "home.bus_events")))...)
}

func profileNoticeScene(t *testing.T) scene {
	do := storeplay.Do
	note := func(id, profile, severity, readAt string) string {
		return "INSERT INTO notifications (id, kind, severity, title, created_at, read_at, profile_id) VALUES ('" + id + "', 'k', '" + severity + "', 't-" + id + "', '" + anOldMoment + "', '" + readAt + "', '" + profile + "')"
	}
	seeds := featureSeeds(
		note("mine", mine, "critical", ""), note("mine-2", mine, "info", ""), note("work", "profile-work", "critical", ""), note("work-2", "profile-work", "info", ""), note("every", "", "info", ""),
		"INSERT INTO approval_rules VALUES ('r-mine', '"+mine+"', 'Bash', 'ls', 'always', 'here', '2025-01-01T00:00:00Z'), ('r-work', 'profile-work', 'Bash', 'ls', 'always', 'there', '2025-01-01T00:00:00Z')")
	read := calls(inEach("ListNotifications"), inEach("UnreadNotificationCount"), inEach("UnreadCriticalNotifications"), inEach("ApprovalRules"))
	now, fact := "2025-02-01T00:00:00Z", "notification.read"
	written := one(
		in(mine, "MarkNotificationRead", "work", now, fact), in(workOfActivity, "MarkNotificationRead", "work", now, fact), in(mine, "MarkNotificationRead", "every", now), in(mine, "MarkNotificationRead", "nothing", now),
		in(mine, "MarkAllNotificationsRead", now, fact), in(mine, "MarkAllNotificationsRead", now, fact),
		in(mine, "RevokeApprovalRule", "r-work"), in(workOfActivity, "RevokeApprovalRule", "r-work"), in(mine, "RevokeApprovalRule", "nothing"))
	return aScene(t, "notifications and approval rules of two profiles", seeds, calls(read, written, read, one(do("Rows", "home.notifications"), do("Rows", "home.approval_rules"), do("Rows", "home.bus_events")))...)
}

func ventRow(id, profile, dismissedAt string) string {
	return "INSERT INTO vents (id, profile_id, session_id, turn, text, context, created_at, dismissed_at) VALUES ('" + id + "', '" + profile + "', 'here', '" + id + "', 'x', '{}', '" + anOldMoment + "', " + dismissedAt + ")"
}

func captureMessage(id, content string) made {
	return made{"cmd": "quick_capture_send", "capture_id": id, "content": content, "mailbox": made{"kind": "crew_member", "member_id": "trellis"}, "attachment_ids": []string{}, "request_id": "r-1", "profile_id": mine}
}

func profileVentScene(t *testing.T) scene {
	do := storeplay.Do
	dismissed := "'" + anOldMoment + "'"
	seeds := featureSeeds(ventRow("mine", mine, "NULL"), ventRow("work", "profile-work", "NULL"), ventRow("every", "", "NULL"), ventRow("old-mine", mine, dismissed), ventRow("old-work", "profile-work", dismissed))
	fact := made{"name": "vent.changed", "subject": "v"}
	at := "2025-02-01T00:00:00Z"
	read := []storeplay.Call{}
	for _, id := range []string{"mine", "work", "every", "nothing"} {
		read = append(read, inEach("Vent", id)...)
	}
	written := []storeplay.Call{}
	for _, id := range []string{"work", "mine", "every", "nothing"} {
		for _, profile := range []string{mine, workOfActivity} {
			written = append(written, in(profile, "SetVentKind", id, "tools", fact), in(profile, "SetVentPlanted", id, "s-seed-"+profile, fact),
				in(profile, "ClearVentPlanted", id, "s-seed-"+profile, fact), in(profile, "SetVentDismissed", id, true, at, fact), in(profile, "SetVentDismissed", id, false, at, fact))
		}
	}
	deleted := one(in(mine, "DeleteDismissedVents", "vents.changed"), in(workOfActivity, "DeleteDismissedVents"), in(workOfActivity, "DeleteDismissedVents"), do("Rows", "home.vents"))
	captures := calls(
		one(in(mine, "QuickCaptureReplay", captureMessage("c-1", "mine")), in(mine, "SaveQuickCapture", captureMessage("c-1", "mine"), "session:here", anOldMoment),
			in(workOfActivity, "SaveQuickCapture", captureMessage("c-1", "work"), "session:there", anOldMoment), in(workOfActivity, "SaveQuickCapture", captureMessage("c-2", "work too"), "session:there", at)),
		inEach("QuickCaptureReplay", captureMessage("c-1", "mine")), inEach("QuickCapture", "c-1"), inEach("QuickCapture", "c-2"), inEach("QuickCaptures", 5, ""), inEach("QuickCaptures", 1, "c-2"))
	return aScene(t, "vents and quick captures of two profiles", seeds, calls(read, written, deleted, captures, one(do("Rows", "home.quick_captures"), do("Rows", "home.bus_events")))...)
}

func profileThingScene(t *testing.T) scene {
	do := storeplay.Do
	artifact := func(id, profile, name string) []string {
		return []string{
			"INSERT INTO artifacts (id, profile_id, owner_seed_id, name, created_at_ms) VALUES ('" + id + "', '" + profile + "', 's-1', '" + name + "', 1000)",
			"INSERT INTO artifact_versions VALUES ('" + id + "', 1, 'sha', 3, '[]', 0, 'here', 1000)",
		}
	}
	seeds := featureSeeds(slices.Concat(artifact("a-mine", mine, "page"), artifact("a-work", "profile-work", "page"), artifact("a-every", "", "board"), []string{
		"INSERT INTO attachments (attachment_id, profile_id, owner_kind, owner_id, name, state) VALUES ('t-mine', '" + mine + "', 'chat', 'here', 'n', 'ready'), ('t-work', 'profile-work', 'chat', 'there', 'n', 'ready')",
	})...)
	owner := func(kind, id string) made { return made{"kind": kind, "id": id} }
	saved := func(id, profile string) made {
		return made{"ProfileID": profile, "Owner": owner("chat", "here"), "Attachment": made{"id": id, "name": "n", "media_type": "image/png", "bytes": 3}, "State": "ready"}
	}
	seed := made{"SeedID": "s-1"}
	read := calls(
		inEach("Attachment", "t-mine"), inEach("Attachment", "t-work"), inEach("Attachment", "nothing"),
		inEach("AttachmentsOwnedBy", owner("chat", "here")), inEach("AttachmentsOwnedBy", owner("chat", "there")),
		inEach("Artifact", "a-mine"), inEach("Artifact", "a-work"), inEach("Artifact", "a-every"), inEach("Artifact", "nothing"),
		inEach("LiveArtifacts"), inEach("LiveArtifact", seed, "page"), inEach("LiveArtifact", seed, "board"))
	written := one(
		in(mine, "GiveAttachment", "t-work", owner("chat", "taken")), in(workOfActivity, "GiveAttachment", "t-work", owner("chat", "moved")), in(mine, "GiveAttachment", "nothing", owner("chat", "x")),
		in(mine, "GiveAttachment", "t-mine", owner("chat", "moved")),
		in(mine, "SaveAttachment", saved("new-mine", "profile-work")), in(workOfActivity, "SaveAttachment", saved("new-work", mine)), in(mine, "SaveAttachment", saved("t-work", mine)),
		do("Rows", "home.attachments"))
	return aScene(t, "attachments and artifacts of two profiles", seeds, calls(read, written, read)...)
}

func profileDelegationScene(t *testing.T) scene {
	do := storeplay.Do
	operation := func(id, request, session, chief string) string {
		return "INSERT INTO delegation_operations (request_id, operation_id, request_json, state, progress, session_id, chief_session_id, created_at, updated_at) VALUES ('" +
			id + "', 'op-" + id + "', '" + request + "', 'accepted', 'p', '" + session + "', '" + chief + "', '" + anOldMoment + "', '" + anOldMoment + "')"
	}
	seeds := featureSeeds(closedSessions,
		operation("of-closed", "{}", "closed-there", ""), operation("by-closed-chief", "{}", "closed-loose", "closed-there"),
		operation("named-work", `{"profile_id":" profile-work "}`, "here", ""),
		operation("named-mine", `{"profile_id":"`+mine+`"}`, "there", ""),
		operation("by-session", `{}`, "there", "here"),
		operation("by-chief", `{"profile_id":null}`, "nobody", "there"),
		operation("by-nobody", "", "nobody", "nobody-2"),
		operation("null", "null", "here", ""),
		operation("damaged", "not json", "there", ""),
		operation("retired", `{"profile_id":"profile-work","brief":"b"}`, "here", ""),
		operation("wrong-type", `{"profile_id":"profile-work","cwd":1}`, "here", ""),
		operation("unknown-kind", `{"profile_id":"profile-work","assignment":{"kind":"later"},"new_field":1}`, "here", ""))
	ids := []string{"named-work", "named-mine", "by-session", "by-chief", "by-nobody", "null", "damaged", "retired", "wrong-type", "unknown-kind", "of-closed", "by-closed-chief"}
	read := calls(inEach("DelegationOperation", "nothing"), inEach("DelegationOperation", "op-named-work"))
	written := []storeplay.Call{}
	for _, id := range ids {
		read = append(read, inEach("DelegationOperation", id)...)
	}
	for _, at := range [][2]string{{"named-work", "here"}, {"named-mine", "there"}, {"by-session", "there"}, {"by-chief", "nobody"}, {"of-closed", "closed-there"}} {
		written = append(written,
			in(mine, "SetDelegationSessionRouting", at[0], at[1], "routing of mine "+at[0]), do("Rows", "home.session_routings"),
			in(workOfActivity, "SetDelegationSessionRouting", at[0], at[1], "routing of work "+at[0]), do("Rows", "home.session_routings"))
	}
	written = append(written,
		in(mine, "SetDelegationSessionRouting", "named-mine", "here", "another session"), in(mine, "SetDelegationSessionRouting", "nothing", "here", "x"),
		in(mine, "SetDelegationSessionRouting", "named-mine", "there", ""), do("Rows", "home.session_routings"))
	return aScene(t, "delegations and the profile that asked for each", seeds, calls(read, written)...)
}

func noProfileScene(t *testing.T) scene {
	at := "2025-01-01T00:00:00Z"
	owner := made{"kind": "chat", "id": "here"}
	reply := made{"answered_at": at, "answers": []any{}}
	filter := made{"Sender": "", "Task": "", "Since": "", "Limit": 0}
	seed := made{"SeedID": "s-1"}
	no := func(name string, args ...any) storeplay.Call { return in(noProfile, name, args...) }
	return aScene(t, "without a profile", featureSeeds(profileAsks()...),
		no("GetAsk", "mine"), no("GetOpenAsk", "mine"), no("OpenAsksFrom", "here"), no("ReplyToAsk", "mine", reply, nil, at), no("CloseAsk", "mine"),
		no("AmendAsk", "mine", made{"Markdown": "x", "AmendedAt": at}), no("OpenWaitsTendedBy", "session:here"),
		no("ListAutomationDefinitions"), no("GetAutomationDefinition", 1), no("GetAutomationDefinitionIncludingDeleted", 1),
		no("UpsertAutomationDefinitionWithLaunch", 0, "n", aManualSpec, at, nil, false), no("SetAutomationEnabled", 1, true, at),
		no("ListAutomationRunsWithOccurrenceKeys", 1, 1), no("GetAutomationRun", "r"), no("GetAutomationProvenanceRecord", "r"), no("GetAutomationGuardCheck", 1), no("GetAutomationScheduleCursor", 1),
		no("CreateCrewMember", made{"Key": "k", "Name": "Kay"}), no("RecordCommandUsage", "c"), no("GetCommandUsage"), no("ModelCalls", filter), no("TaskCosts", ""), no("NoticeRunCost", at),
		no("AnalyticsRecords", "run", 0, 1), no("DeclinePendingUpdateRequests"), no("ModuleCommandRun", "r"),
		no("PhonePairings"), no("ActivePhonePairings", at), no("SetPhonePairingPushPrefs", "a", "all", false, ""), no("RemovePhonePairing", "a"),
		no("SetPhonePushBell", made{"ProfileID": mine, "SessionID": "s", "Level": "all"}), no("ClearPhonePushBell", "", "s"), no("LivePhonePushBells", at), no("LiveSessionPhonePushBells", "s", at),
		no("Clients", ""), no("AddClient", made{"ID": "i", "Name": "n", "Kind": "sender", "CreatedAt": at, "ProfileID": mine}, "h"), no("ClientNameTaken", "n"), no("RevokeClient", "n", ""), no("RevokeAllClients", ""), no("DeleteClient", "i"),
		no("Bots"), no("SetBot", "b", made{"By": "user"}), no("RevertBot", "b", "instructions", 0, "user"), no("BotVersions", "b"),
		no("ListNotifications"), no("UnreadNotificationCount"), no("UnreadCriticalNotifications"), no("MarkNotificationRead", "n", at), no("MarkAllNotificationsRead", at),
		no("ApprovalRules"), no("RevokeApprovalRule", "r"),
		no("Vent", "v"), no("DeleteDismissedVents"), no("SetVentDismissed", "v", true, at), no("SetVentKind", "v", "tools"), no("SetVentPlanted", "v", "s"), no("ClearVentPlanted", "v", "s"),
		no("QuickCaptureReplay", captureMessage("c", "x")), no("SaveQuickCapture", captureMessage("c", "x"), "session:here", at), no("QuickCapture", "c"), no("QuickCaptures", 1, ""),
		no("Attachment", "a"), no("SaveAttachment", made{"ProfileID": mine, "Owner": owner, "Attachment": made{"id": "a"}, "State": "ready"}), no("GiveAttachment", "a", owner), no("AttachmentsOwnedBy", owner),
		no("LiveArtifact", seed, "page"), no("LiveArtifacts"), no("Artifact", "a"),
		no("DelegationOperation", "d"), no("SetDelegationSessionRouting", "d", "s", "r"))
}
