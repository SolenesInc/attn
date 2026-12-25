package rustvalues

import (
	"testing"

	"github.com/victorarias/attn/internal/storeplay"
)

func TestTheStoresAsksAreAsRustsTestsSay(t *testing.T) {
	do := storeplay.Do
	const (
		mine = "profile-00000000-0000-0000-0000-000000000000"
		work = "profile-work"
		old  = "'2025-01-01T00:00:00.000000000Z'"
	)
	at := func(second string) string { return "2025-01-01T00:00:" + second + "Z" }
	list := func(of ...any) []any { return append([]any{}, of...) }

	sessions := `INSERT INTO sessions (id, user_label, directory, agent, profile_id, host, closed_at) VALUES
		('here', 'Here', '/srv', 'claude', '` + mine + `', 'machine-1', ''),
		('there', 'There', '/srv', 'codex', 'profile-work', 'box', ''),
		('gone', 'Gone', '/srv', 'claude', '` + mine + `', 'box', '2025-01-02T00:00:00Z')`
	table := func(name string) string {
		return "CREATE TABLE " + name + " (id TEXT NOT NULL PRIMARY KEY, body TEXT NOT NULL, rev INTEGER NOT NULL DEFAULT 1, created_at TEXT NOT NULL, updated_at TEXT NOT NULL) WITHOUT ROWID"
	}
	garden := []string{aWorkProfileOfActivity, sessions,
		"INSERT INTO document_collections (id, namespace, collection, fields_json, text_json, updated_at) VALUES (1, 'test/space', 'notes', '[]', '[]', " + old + "), (2, 'core/garden', 'seeds', '[]', '[]', " + old + ")",
		table("doc_1"), table("doc_2"),
		"INSERT INTO doc_2 (id, body, created_at, updated_at) SELECT column1, '{\"status\":\"' || column2 || '\"}', " + old + ", " + old + " FROM (VALUES ('s-open', 'planted'), ('s-growing', 'growing'), ('s-parked', 'parked'), ('s-done', 'harvested'))",
		`INSERT INTO bots (id, profile_id, name, folder, session_id, created_at) VALUES ('bot', 'profile-work', 'Bot', '/srv/bot', 'there', '2025-01-01T00:00:00Z')`,
	}
	with := func(more ...string) []storeplay.Seed {
		return inHome(append(append([]string{}, garden...), more...)...)
	}

	fact := func(name, subject string) made {
		return made{"name": name, "subject": subject, "payload": `{"text":"a <b>"}`}
	}
	reference := func(text, host string, line int) made {
		return made{"kind": "file", "text": text, "host": host, "path": "/srv/a <b>.go", "line": line}
	}
	asking := func(id, session, to, created string, more made) made {
		out := made{"ID": id, "SessionID": session, "To": to, "Subject": "About " + id, "Markdown": "**" + id + "** <b> & é", "BaseDir": "/srv", "Host": "machine-1", "Cwd": "/srv/app", "CreatedAt": at(created)}
		for name, value := range more {
			out[name] = value
		}
		return out
	}
	add := func(ask made, due string) storeplay.Call {
		return do("AddAsk", ask, due, fact("ask.added", ask["ID"].(string)))
	}
	item := func(id, to, kind string, more made) made {
		out := made{"ID": id, "To": to, "Kind": kind, "Text": "Text of " + id + " <b>", "Hint": "", "Source": "source-" + id, "Key": ""}
		for name, value := range more {
			out[name] = value
		}
		return out
	}
	reply := func(second string, more made) made {
		out := made{"answered_at": at(second), "answers": list()}
		for name, value := range more {
			out[name] = value
		}
		return out
	}
	full := reply("30", made{"note": "noted <b>", "answers": list(
		made{"key": "q", "picked": list("a<b", "c"), "attachments": list()},
		made{"key": "r", "picked": list(), "text": "x", "other": "o", "condition": "if"})})

	matchesScenes(t, "asks",
		aScene(t, "asks are added, listed, amended and closed", with(),
			do("HasAsks"), do("Asks"), do("OpenAsks"),
			add(asking("a-1", "here", "session:there", "05", nil), ""),
			add(asking("a-2", "there", "session:here", "02", made{
				"Re":         made{"ask_id": "a-0", "subject": "Before", "answer": "yes <b>", "answered_at": at("01")},
				"References": list(reference("one", "machine-1", 3), reference("two", "box", 0))}), at("40")),
			add(asking("a-bad", "here", "session:there", "06", made{"References": list(reference("fine", "box", 1), reference("no <host>", "", 2))}), ""),
			add(asking("a-1", "here", "session:there", "05", nil), ""),
			add(asking("a-open", "here", "seed:s-open", "07", made{"Re": made{"ask_id": "a-1"}}), ""),
			add(asking("a-growing", "here", "seed:s-growing", "08", nil), ""),
			add(asking("a-parked", "there", "seed:s-parked", "09", nil), ""),
			add(asking("a-done", "here", "seed:s-done", "10", nil), ""),
			add(asking("a-none", "here", "seed:s-none", "10", nil), ""),
			add(asking("a-gone", "gone", "session:here", "10", nil), ""),
			add(asking("a-nobody", "nobody", "seed:s-open", "10", nil), ""),
			do("HasAsks"), do("HasAsksTo", "session:there"), do("HasAsksTo", "seed:s-done"), do("Asks"),
			do("AsksTo", "session:here"), do("AsksTo", "seed:s-done"), do("OpenAsks"), do("OpenAsksTo", "seed:s-open"),
			do("OpenAsksFrom", "here"), do("OpenAsksFrom", "nobody"), do("HasOpenAskFrom", "here"), do("HasOpenAskFrom", "nobody"), do("GetAsk", "a-2"), do("GetOpenAsk", "a-open"), do("GetAsk", "nothing"), do("GetOpenAsk", "nothing"),
			do("AmendAsk", "a-2", made{"Markdown": "again <b>", "AmendedAt": at("11.5"), "References": list(reference("three", "box", 9))}, fact("ask.amended", "a-2")),
			do("AmendAsk", "a-2", made{"Markdown": "", "AmendedAt": at("12")}),
			do("AmendAsk", "a-2", made{"Markdown": "bad", "AmendedAt": at("13"), "References": list(reference("no host", "", 1))}),
			do("AmendAsk", "nothing", made{"Markdown": "x", "AmendedAt": at("13")}),
			do("GetAsk", "a-2"),
			do("CloseAsk", "a-2", fact("ask.closed", "a-2")), do("CloseAsk", "a-2", fact("ask.closed", "a-2")),
			do("Reopen"), do("Asks")),
		aScene(t, "replies, defaults and forgetting", with(),
			add(asking("a-1", "here", "session:there", "01", nil), ""),
			add(asking("a-2", "there", "session:here", "02", nil), ""),
			add(asking("a-3", "here", "seed:s-open", "03", nil), at("10")),
			add(asking("a-4", "there", "seed:s-open", "04", nil), at("20")),
			do("AsksWithDefaultDue", at("05")), do("AsksWithDefaultDue", at("15")), do("AsksWithDefaultDue", at("20")),
			do("FireAskDefault", "a-3", item("d-3", "session:here", "maintenance_prompt", nil), at("05")),
			do("FireAskDefault", "a-3", item("d-3", "session:here", "maintenance_prompt", nil), at("15")),
			do("FireAskDefault", "a-3", item("d-3", "session:here", "maintenance_prompt", nil), at("16")),
			do("FireAskDefault", "a-4", item("d-3", "session:here", "maintenance_prompt", nil), at("25")),
			do("FireAskDefault", "nothing", item("d-9", "session:here", "maintenance_prompt", nil), at("15")),
			do("ForProfile.SaveDraft", mine, made{"owner": made{"kind": "ask", "id": "a-1"}, "generation": 1, "ask": made{"answers": list()}}, at("21")),
			do("ReplyToAsk", mine, "a-1", full, item("answer-1", "session:here", "ask_answer", nil), at("30"), fact("ask.answered", "a-1")),
			do("ReplyToAsk", mine, "a-1", full, item("answer-2", "session:here", "ask_answer", nil), at("31"), fact("ask.answered", "a-1")),
			do("ReplyToAsk", mine, "nothing", full, nil, at("31")),
			do("ReplyToAsk", work, "a-2", reply("32", made{"dismissed": true}), nil, at("32")),
			do("ReplyToAsk", mine, "a-3", reply("33", made{"note": ""}), item("answer-1", "session:here", "ask_answer", nil), at("33")),
			do("Rows", "home.drafts"), do("GetAsk", "a-1"), do("GetAsk", "a-2"), do("GetAsk", "a-3"), do("GetOpenAsk", "a-1"),
			do("AmendAsk", "a-1", made{"Markdown": "late", "AmendedAt": at("34")}), do("CloseAsk", "a-1"),
			do("Asks"), do("OpenAsks"), do("OpenAsksFrom", "here"), do("AsksTo", "session:here"),
			do("ForgetRepliesBefore", at("00"), "ask.closed"), do("ForgetRepliesBefore", at("59"), "ask.closed"), do("ForgetRepliesBefore", at("59"), "ask.closed"),
			do("Asks"), do("HasAsks"), do("HasAsksTo", "session:here"), do("GetAsk", "a-2"), do("AsksTo", "session:here"),
			do("CloseAsks", list(), "ask.closed"), do("CloseAsks", list("a-4", "nothing"), "ask.closed"), do("CloseAsks", list("a-2"), ""), do("Asks")),
		aScene(t, "damaged asks", with(
			"INSERT INTO asks (id, session_id, address, subject, markdown, base_dir, host, created_at) VALUES ('address', 'here', 'nowhere', 's', 'm', '/', 'box', '1')",
			"INSERT INTO asks (id, session_id, address, subject, markdown, base_dir, host, created_at, answered_at, answers) VALUES ('answers', 'here', 'session:x', 's', 'm', '/', 'box', '2', 'then', 'not json')",
			"INSERT INTO asks (id, session_id, address, subject, markdown, base_dir, host, created_at, answered_at, answers) VALUES ('null', 'here', 'session:x', 's', 'm', '/', 'box', '3', 'then', 'null')",
			"INSERT INTO asks (id, session_id, address, subject, markdown, base_dir, host, created_at, answered_at, answers, dismissed) VALUES ('nulls', 'here', 'session:x', 's', 'm', '/', 'box', '4', 'then', '[null]', 1)",
			"INSERT INTO asks (id, session_id, address, subject, markdown, base_dir, host, created_at) VALUES ('amended', 'here', 'session:y', 's', 'm', '/', 'box', '5')",
			"INSERT INTO ask_amendments VALUES ('amended', 1, 'm', 'yesterday')"),
			do("GetAsk", "address"), do("GetAsk", "answers"), do("GetAsk", "null"), do("GetAsk", "nulls"), do("GetAsk", "amended"),
			do("Asks"), do("OpenAsks"), do("AsksTo", "session:x"), do("OpenAsksTo", "session:y"), do("HasAsks")),
		commandRunScene(t, with),
		inboxScene(t, with, item),
		inboxRingScene(t, with, item),
		damagedInboxScene(t, with),
		peerScene(t, with, item),
		noteScene(t, with, asking, item, reply),
		draftScene(t, with),
		markdownScene(t),
		aScene(t, "writes under a fence", with(),
			add(asking("a-1", "here", "session:there", "01", nil), ""),
			do("StartAskCommandRun", made{"AskID": "a-1", "Command": 0, "SessionID": "here", "Host": "box", "StartedAt": at("01")}),
			do("Home.Fence"),
			add(asking("a-2", "here", "session:there", "02", nil), ""),
			do("StartAskCommandRun", made{"AskID": "a-1", "Command": 0, "SessionID": "here", "Host": "box", "StartedAt": at("02")}),
			do("EndRunningAskCommandRuns", at("59"), "restarted"), do("CloseAsk", "a-1"),
			do("PutInbox", item("i-1", "session:here", "maintenance_prompt", nil), at("03")),
			do("SavePendingDoorbellInput", "here", "typed"),
			do("Lift"),
			do("StartAskCommandRun", made{"AskID": "a-1", "Command": 0, "SessionID": "here", "Host": "box", "StartedAt": at("04")}),
			do("Asks"), do("AskCommandRuns", "a-1")),
	)
}

type seeded func(more ...string) []storeplay.Seed

type anItem func(id, to, kind string, more made) made

func second(of string) string { return "2025-01-01T00:00:" + of + "Z" }

func commandRunScene(t *testing.T, with seeded) scene {
	do := storeplay.Do
	run := func(ask string, command int, more made) made {
		out := made{"AskID": ask, "Command": command, "SessionID": "here", "Host": "box <1>"}
		for name, value := range more {
			out[name] = value
		}
		return out
	}
	started := made{"StartedAt": second("01.5")}
	ended := func(command, number int, state string, more made) made {
		out := run("a-1", command, made{"Run": number, "State": state})
		for name, value := range more {
			out[name] = value
		}
		return out
	}
	notice := func(id string) made {
		return made{"ID": id, "To": "session:here", "Kind": "maintenance_prompt", "Text": "ended", "Key": "run", "Notice": made{"about": "here", "checkpoint": "c", "kind": "stalled", "verdict_at": second("02")}}
	}
	return aScene(t, "command runs", with(
		"INSERT INTO asks (id, session_id, address, subject, markdown, base_dir, host, created_at) VALUES ('a-1', 'here', 'session:there', 's', 'm', '/', 'box', '1'), ('damaged', 'here', 'session:there', 's', 'm', '/', 'box', '2')",
		"INSERT INTO asks (id, session_id, address, subject, markdown, base_dir, host, created_at, answered_at) VALUES ('answered', 'here', 'session:there', 's', 'm', '/', 'box', '3', 'then')",
		"INSERT INTO ask_command_runs (ask_id, command, run, session_id, host, state, started_at) VALUES ('damaged', 0, 1, 'here', 'box', 'running', 'yesterday')",
		"INSERT INTO ask_command_runs (ask_id, command, run, session_id, host, state, started_at, why) VALUES ('answered', 0, 1, 'here', 'box', 'refused', '2025-01-01T00:00:00.000000000Z', CAST(x'61ff62' AS TEXT))"),
		do("StartAskCommandRun", run("a-1", 0, started)), do("StartAskCommandRun", run("a-1", 0, started)), do("StartAskCommandRun", run("a-1", 1, nil)),
		do("StartAskCommandRun", run("a-1", 2, started)),
		do("StartAskCommandRun", run("answered", 0, started)), do("StartAskCommandRun", run("nothing", 0, started)),
		do("EndAskCommandRun", ended(0, 1, "ended", made{"ExitCode": 0, "DurationMs": 1200}), notice("n-1"), second("03"), made{"name": "ask.command", "subject": "a-1"}),
		do("EndAskCommandRun", ended(0, 1, "ended", made{"ExitCode": 1}), notice("n-2"), second("04")),
		do("EndAskCommandRun", ended(0, 2, "refused", made{"Why": "no <b>"}), notice("n-1"), second("05"), made{"name": "ask.command", "subject": "a-1"}),
		do("EndAskCommandRun", ended(0, 2, "refused", made{"Why": "no <b>"}), nil, second("06")),
		do("EndAskCommandRun", ended(5, 1, "ended", nil), nil, second("06")),
		do("AskCommandRuns", "a-1"), do("AskCommandRuns", "damaged"), do("AskCommandRuns", "answered"), do("AskCommandRuns", "nothing"),
		do("EndRunningAskCommandRuns", "", "restarted"), do("AskCommandRuns", "a-1"),
		do("EndRunningAskCommandRuns", second("59"), "restarted <b>"), do("AskCommandRuns", "a-1"), do("AskCommandRuns", "damaged"),
		do("CloseAsk", "a-1"), do("AskCommandRuns", "a-1"))
}

func inboxScene(t *testing.T, with seeded, item anItem) scene {
	do := storeplay.Do
	to := []any{"session:here", "seed:s-open", "seed:s-growing"}
	update := func(id, seed, hint string, more made) made {
		out := item(id, "session:here", "garden_seed", made{"Source": seed, "Hint": hint, "Key": id})
		for name, value := range more {
			out[name] = value
		}
		return out
	}
	return aScene(t, "the inbox", with(),
		do("InboxItem", "i-1"), do("UnreadInboxDeliveries", to...), do("ReadInbox", to, "here", 0, second("01")),
		do("PutInbox", item("i-1", "session:here", "maintenance_prompt", made{"Key": "k", "Notice": made{"about": "here <b>", "checkpoint": "c", "kind": "stalled", "verdict_at": second("00")}}), second("01")),
		do("PutInbox", item("i-1", "session:here", "maintenance_prompt", nil), second("02")),
		do("PutNewInbox", item("i-1", "session:here", "maintenance_prompt", nil), second("02")),
		do("PutNewInbox", item("i-2", "session:here", "maintenance_prompt", made{"Key": "k"}), second("03")),
		do("InboxItem", "i-1"), do("InboxItem", "i-2"),
		do("PutInbox", update("u-1", "s-1", "tended", nil), second("04")),
		do("PutInbox", update("u-2", "s-2", "harvested", nil), second("05")),
		do("PutInbox", update("u-3", "s-1", "harvested", made{"To": "seed:s-open"}), second("06")),
		do("PutInbox", update("u-4", "s-1", "note_added", nil), second("07")),
		do("PutInbox", item("v-1", "session:here", "ask_answer", nil), second("08")),
		do("PutInbox", item("i-3", "session:here", "maintenance_prompt", nil), second("09")),
		do("PutInbox", item("i-4", "seed:s-growing", "automation", nil), second("10")),
		do("PutInbox", item("o-1", "session:there", "maintenance_prompt", nil), second("11")),
		do("UnreadInboxDeliveries", to...), do("UnreadInboxDeliveries"), do("UnreadInboxAddresses"), do("PendingSeedInboxAddresses"),
		do("InboxAttempt", "session:here"), do("SessionInbox", "here", to), do("SessionInbox", "nobody", []any{}),
		do("ReadInbox", to, "here", 2, second("20")),
		do("ReadInbox", to, "here", 1, second("21")),
		do("ReadInbox", to, "here", -1, second("22")),
		do("ReadInbox", to, "here", 100, second("23")),
		do("UnreadInboxDeliveries", to...),
		do("PutInbox", update("u-5", "s-3", "tended", made{"Key": "s-3"}), second("24")),
		do("ReadGardenSeedInboxItems", "session:here", "here", "s-3", second("25")),
		do("ReadGardenSeedInboxItems", "session:here", "here", "s-3", second("26")),
		do("ReadInboxItem", "v-1", "here", to, second("27")),
		do("ReadInboxItem", "v-1", "there", to, second("28")),
		do("ReadInboxItem", "o-1", "here", to, second("29")),
		do("ReadInboxItem", "nothing", "here", to, second("29")),
		do("PutInbox", item("i-5", "session:here", "maintenance_prompt", made{"Key": "w"}), second("30")),
		do("WithdrawInbox", "session:here", "automation", "w"), do("InboxItem", "i-5"),
		do("WithdrawInbox", "session:here", "maintenance_prompt", "w"), do("WithdrawInbox", "session:here", "maintenance_prompt", "w"), do("InboxItem", "i-5"),
		do("InboxItem", "v-1"))
}

func inboxRingScene(t *testing.T, with seeded, item anItem) scene {
	do := storeplay.Do
	to := []any{"session:here", "seed:s-open"}
	return aScene(t, "wakes, doorbells and rings", with(),
		do("StampInboxWake", "seed:s-open", "here", second("01")), do("InboxAttempt", "seed:s-open"),
		do("PutInbox", item("i-1", "seed:s-open", "maintenance_prompt", nil), second("02")),
		do("PutInbox", item("i-2", "session:here", "ask_answer", nil), second("03")),
		do("StampInboxWake", "seed:s-open", "here", second("04")), do("InboxAttempt", "seed:s-open"), do("PendingSeedInboxAddresses"), do("SessionInbox", "here", to),
		do("StampInboxWake", "seed:s-open", "here", second("05")), do("StampInboxWake", "seed:s-open", "here", second("06")), do("StampInboxWake", "seed:s-open", "here", second("07")),
		do("InboxAttempt", "seed:s-open"), do("EndInboxWake", "seed:s-open"), do("EndInboxWake", "seed:s-open"), do("InboxAttempt", "seed:s-open"),
		do("PendingDoorbellInput", "here"), do("SavePendingDoorbellInput", "here", "typed <b>"), do("PendingDoorbellInput", "here"),
		do("SavePendingDoorbellInput", "there", "other"), do("ClearPendingDoorbellInput", "there"), do("ClearPendingDoorbellInput", "there"), do("Rows", "home.inbox_doorbells"),
		do("PutInbox", item("i-3", "session:here", "maintenance_prompt", nil), second("08")),
		do("RingSession", "here", to, "session:here", []any{"i-2", "o-1"}, true, true, second("10")),
		do("Rows", "home.inbox_items"), do("Rows", "home.inbox_doorbells"), do("SessionInbox", "here", to),
		do("ReturnInboxRing", "here", to, []any{"i-2"}, true, "2025-01-01T00:00:10.000000000Z"),
		do("Rows", "home.inbox_items"), do("Rows", "home.inbox_doorbells"),
		do("RingSession", "here", to, "", []any{}, false, false, second("11")),
		do("RingSession", "here", to, "", nil, false, true, second("12")),
		do("ReturnInboxRing", "here", to, nil, false, "2025-01-01T00:00:12.000000000Z"),
		do("SessionInbox", "here", to),
		do("RingSession", "here", to, "seed:s-open", []any{"i-1", "i-2", "i-3"}, false, true, second("13")),
		do("SessionInbox", "here", to), do("Rows", "home.inbox_delivery"), do("Rows", "home.inbox_doorbells"),
		do("ForgetDoorbell", "here"), do("ForgetDoorbell", "nobody"), do("UnreadInboxAddresses"))
}

func damagedInboxScene(t *testing.T, with seeded) scene {
	do := storeplay.Do
	row := func(id, address, kind, source, notice string) string {
		return "INSERT INTO inbox_items (id, address, kind, source_id, created_at, notice) VALUES ('" + id + "', '" + address + "', '" + kind + "', '" + source + "', '" + id + "', '" + notice + "')"
	}
	return aScene(t, "a damaged inbox", with(
		row("notice", "session:a", "maintenance_prompt", "", "not json"),
		row("null", "session:n", "maintenance_prompt", "", "null"),
		row("lost", "session:b", "peer_message", "none", ""),
		row("address", "nowhere", "maintenance_prompt", "", ""),
		row("sender", "session:c", "peer_message", "p-sender", ""),
		row("nobody", "session:d", "peer_message", "p-nobody", ""),
		row("bytes", "session:e", "maintenance_prompt", "", ""),
		"UPDATE inbox_items SET text = CAST(x'61ff62' AS TEXT) WHERE id = 'bytes'",
		"INSERT INTO peer_messages (id, sender, body, created_at) VALUES ('p-sender', 'x', 'b', 'c'), ('p-nobody', '', 'b', 'c')"),
		do("InboxItem", "address"), do("InboxItem", "notice"),
		do("UnreadInboxDeliveries", "session:a"), do("UnreadInboxDeliveries", "session:n"), do("UnreadInboxDeliveries", "session:b"),
		do("UnreadInboxDeliveries", "session:c"), do("UnreadInboxDeliveries", "session:d"),
		do("ReadInbox", []any{"session:a"}, "here", 1, second("01")),
		do("SessionInbox", "here", []any{"session:a", "session:b"}),
		do("UnreadInboxAddresses"), do("PendingSeedInboxAddresses"),
		do("ReadInboxItem", "address", "here", []any{"session:a"}, second("02")),
		do("PeerMessageRecord", "p-sender"), do("PeerMessageRecord", "p-nobody"), do("PeerMessageRecord", "none"),
		do("ReadPeerMessage", "p-sender", "here", []any{"session:c"}, second("03")),
		do("InboxItem", "bytes"), do("UnreadInboxDeliveries", "session:e"), do("ReadInbox", []any{"session:e"}, "here", 1, second("04")))
}

func peerScene(t *testing.T, with seeded, item anItem) scene {
	do := storeplay.Do
	message := func(id, sender, body, created string, more made) made {
		out := made{"ID": id, "Sender": sender, "Body": body, "CreatedAt": created}
		for name, value := range more {
			out[name] = value
		}
		return out
	}
	here := []any{"session:here"}
	counts := func(body, dedupe, rate string) storeplay.Call {
		return do("PeerMessageGuardCounts", "session:there", "session:here", body, dedupe, rate)
	}
	return aScene(t, "peer messages", with(),
		counts("hello", second("00"), second("00")),
		do("PutPeerMessage", message("p-1", "session:there", "hello <b>", second("01.5"), made{"Turn": "expects_reply"}), "session:here"),
		do("PutPeerMessage", message("p-2", "member:amy", "hello", second("02"), made{"AsUser": true}), "session:here"),
		do("PutPeerMessage", message("p-3", "session:there", "again", "2025-01-01T01:00:03+01:00", nil), "session:here"),
		do("PutPeerMessage", message("p-1", "session:there", "hello", second("04"), nil), "session:here"),
		do("PutPeerMessage", message("p-4", "session:there", "x", "yesterday", nil), "session:here"),
		do("PutPeerMessage", message("p-5", "", "nobody", second("05"), nil), "session:here"),
		do("PutPeerMessage", message("p-6", "client:c-1", "from outside", second("06"), nil), "session:here"),
		do("PeerMessageRecord", "p-6"),
		counts("hello <b>", second("00"), second("00")), counts("hello <b>", second("02"), second("03")), counts("nothing", second("00"), second("59")),
		do("PeerMessageRecord", "p-1"), do("PeerMessageRecord", "p-2"), do("PeerMessageRecord", "p-3"), do("PeerMessageRecord", "nothing"),
		do("UnreadInboxDeliveries", here...), do("SessionInbox", "here", here), do("ReadInbox", here, "here", 0, second("06")),
		do("ReadPeerMessage", "p-1", "here", here, second("07")), do("ReadPeerMessage", "p-2", "here", here, second("07")),
		do("ReadPeerMessage", "p-1", "there", []any{"session:there"}, second("07")), do("ReadPeerMessage", "nothing", "here", here, second("07")),
		do("RingSession", "here", here, "", []any{"p-1", "p-2"}, true, true, second("10")),
		do("PeerMessageRecord", "p-1"),
		do("DeliverPeerAs", []any{"p-1", "p-2", "nothing"}, "steered"), do("DeliverPeerAs", nil, "steered"),
		do("PeerMessageRecord", "p-1"),
		do("DropPeerTurn", []any{"p-1"}, "lapsed <b>"), do("DropPeerTurn", []any{}, "lapsed"),
		do("PeerMessageRecord", "p-1"),
		do("PlaceHeldRing", here, []any{"p-1"}, "2025-01-01T00:00:11.000000000Z", "steered"),
		do("PeerMessageRecord", "p-1"),
		do("PlaceHeldRing", here, []any{"p-1"}, "2025-01-01T00:00:10.000000000Z", "new_turn"),
		do("PlaceHeldRing", here, []any{"p-2"}, "2025-01-01T00:00:10.000000000Z", nil),
		do("PeerMessageRecord", "p-1"), do("PeerMessageRecord", "p-2"),
		do("RingSession", "here", here, "", []any{}, false, true, second("12")),
		do("ReadPeerMessage", "p-3", "here", here, second("13")), do("ReadPeerMessage", "p-3", "here", here, second("14")),
		counts("again", second("00"), second("00")))
}

func noteScene(t *testing.T, with seeded, asking func(id, session, to, created string, more made) made, item anItem, reply func(second string, more made) made) scene {
	do := storeplay.Do
	const mine = "profile-00000000-0000-0000-0000-000000000000"
	notes := made{"namespace": "test/space", "collection": "notes", "table": "doc_1"}
	write := func(id string, expected any) made {
		return made{"schema": notes, "id": id, "body": `{"text":"a <b>"}`, "expected": expected}
	}
	changed := func(id string, deleted bool) made {
		end := "}"
		if deleted {
			end = `,"deleted":true}`
		}
		return made{"name": "document.changed", "subject": "test/space/notes/" + id, "payload": `{"namespace":"test/space","collection":"notes","id":"` + id + `"` + end}
	}
	semantic := made{"name": "seed.noted", "subject": "s-open", "payload": "{}", "source": "test", "CreatedAt": second("59")}
	replying := func(ask, note string, answer any, expected any) storeplay.Call {
		return do("ReplyToAskWithNote", mine, ask, reply("30", made{"note": "n"}), answer, write(note, expected), changed(note, false), []any{semantic, semantic}, second("31"), made{"name": "ask.answered", "subject": ask, "CreatedAt": second("58")})
	}
	putting := func(id string, note made, fact made) storeplay.Call {
		return do("PutInboxWithNote", item(id, "seed:s-open", "garden_seed", nil), note, fact, []any{semantic}, second("32"))
	}
	added := func(id string) storeplay.Call {
		return do("AddAsk", asking(id, "here", "seed:s-open", "01", nil), "")
	}
	return aScene(t, "replies and items that a note of the seed carries", with(),
		added("a-1"), added("a-2"),
		replying("a-1", "n-1", item("answer-1", "session:here", "ask_answer", nil), nil),
		replying("a-1", "n-2", nil, nil),
		replying("nothing", "n-2", nil, nil),
		replying("a-2", "n-1", nil, 0),
		replying("a-2", "n-1", nil, 7),
		replying("a-2", "n-2", item("answer-1", "session:here", "ask_answer", nil), 0),
		do("GetAsk", "a-1"), do("GetAsk", "a-2"), do("Rows", "home.doc_1"),
		putting("i-1", write("n-3", nil), changed("n-3", false)),
		putting("i-1", write("n-4", nil), changed("n-4", false)),
		putting("i-2", write("n-3", 0), changed("n-3", false)),
		putting("i-2", write("n-3", 1), changed("n-3", false)),
		putting("i-3", made{"schema": notes, "id": "nothing", "delete": true}, changed("nothing", true)),
		putting("i-4", made{"schema": notes, "id": "n-3", "delete": true, "expected": 2}, changed("n-3", true)),
		do("Home.Fence"),
		putting("i-5", write("n-5", nil), changed("n-5", false)),
		replying("a-2", "n-6", nil, nil),
		do("Lift"),
		do("UnreadInboxDeliveries", "session:here", "seed:s-open"))
}

func draftScene(t *testing.T, with seeded) scene {
	do := storeplay.Do
	const (
		mine = "profile-00000000-0000-0000-0000-000000000000"
		work = "profile-work"
	)
	list := func(of ...any) []any { return append([]any{}, of...) }
	draft := func(kind, id string, generation int, more made) made {
		out := made{"owner": made{"kind": kind, "id": id}, "generation": generation}
		for name, value := range more {
			out[name] = value
		}
		return out
	}
	save := func(profile string, draft made) storeplay.Call {
		return do("ForProfile.SaveDraft", profile, draft, second("05"))
	}
	owner := func(kind, id string) made { return made{"kind": kind, "id": id} }
	chat := made{"chat": made{"text": "hello <b> & é", "markdown": "", "blocks": list(), "files": list(), "marks": list(), "pictures": list()},
		"files": list(made{"ready": true, "attachment": made{"id": "f", "name": "f", "bytes": 1, "media_type": "text/plain"}})}
	fuller := made{"chat": made{"text": "", "blocks": list(made{"kind": "heading", "level": 2, "line": 0}), "files": list(made{"id": "f", "name": "n", "size": 3}),
		"marks": list(made{"kind": "bold", "start": 0, "end": 2}), "pictures": list(made{"number": 1, "picture": made{"id": "p", "media_type": "image/png", "width": 2, "height": 3}})}}
	return aScene(t, "drafts of two profiles", with(
		"INSERT INTO asks (id, session_id, address, subject, markdown, base_dir, host, created_at) VALUES ('open', 'here', 'session:there', 's', 'm', '/', 'box', '1')",
		"INSERT INTO asks (id, session_id, address, subject, markdown, base_dir, host, created_at, answered_at) VALUES ('answered', 'here', 'session:there', 's', 'm', '/', 'box', '2', 'then')",
		"INSERT INTO drafts VALUES ('profile-work', 'annotations', 'damaged', 1, 'not json', '2025-01-01T00:00:00.000000000Z'), ('profile-work', 'annotations', 'empty', 1, 'null', '2025-01-01T00:00:00.000000000Z'), ('profile-work', 'chat', 'bare', 1, '{}', '2025-01-01T00:00:00.000000000Z')"),
		do("ForProfile.Drafts", ""), do("ForProfile.Drafts", "  "), do("ForProfile.Draft", "", owner("chat", "there")), save("", draft("chat", "there", 1, nil)),
		do("ForProfile.Drafts", mine), do("ForProfile.Draft", mine, owner("chat", "here")),
		save(work, draft("chat", "there", 1, chat)), do("ForProfile.Draft", work, owner("chat", "there")),
		save(work, draft("chat", "there", 1, nil)), save(work, draft("chat", "there", 0, nil)),
		save(" profile-work ", draft("chat", "there", 2, fuller)), do("ForProfile.Draft", work, owner("chat", "there")),
		save(mine, draft("chat", "there", 3, nil)), save(mine, draft("chat", "gone", 1, nil)), save(mine, draft("chat", "nobody", 1, nil)),
		save(mine, draft("annotations", "gone", 1, made{"annotations": made{"marks": list(made{"id": "m", "message_key": "k", "quote": "q <b>", "comment": "c", "start": 1, "end": 2})}})),
		save(work, draft("annotations", "gone", 2, nil)),
		save(mine, draft("quick_capture", mine, 1, made{"quick_capture": made{"capture_id": "c", "text": "t", "attachments": list()}})),
		save(mine, draft("quick_capture", work, 1, nil)),
		save(mine, draft("ask", "open", 1, made{"ask": made{"note": "", "attachments": list(), "answers": list(made{"key": "q", "picked": list(), "attachments": list()})}})),
		save(mine, draft("ask", "answered", 1, nil)), save(mine, draft("ask", "nothing", 1, nil)),
		save(mine, draft("a <kind>", "x", 1, nil)),
		do("ForProfile.Drafts", mine), do("ForProfile.Drafts", work),
		do("ForProfile.Draft", work, owner("chat", "here")), do("ForProfile.Draft", work, owner("annotations", "damaged")),
		do("ForProfile.Draft", work, owner("annotations", "empty")), do("ForProfile.Draft", work, owner("chat", "bare")))
}

func markdownScene(t *testing.T) scene {
	do := storeplay.Do
	list := func(of ...any) []any { return append([]any{}, of...) }
	file := made{"Host": "box", "Path": "/srv/a <b>.md"}
	mark := func(id, kind, text string, more made) made {
		out := made{"id": id, "type": kind, "text": text, "created_at": 7}
		for name, value := range more {
			out[name] = value
		}
		return out
	}
	anchor := made{"block_id": "b", "content_hash": "h", "start": 1, "end": 2, "start_line": 3, "end_line": 4, "exact": "e <x>", "prefix": "p", "suffix": "s", "file": "f", "file_start_line": 0}
	one := mark("m-1", "comment", "one <b> & é", made{"anchor": anchor})
	edit := mark("m-2", "edit", "", made{"edit_was": "a", "edit_now": "b", "edit_after_head": 0, "edit_before_head": 2, "quick_label_id": "l", "quick_label_text": "L", "quick_label_tip": "T"})
	question := mark("q-1", "question", "why?", nil)
	change := func(upserts []any, removed []any, at string) storeplay.Call {
		return do("ChangeMarkdownAnnotations", file, upserts, removed, second(at))
	}
	spend := func(sent []any, at string) storeplay.Call {
		return do("SpendMarkdownAnnotations", file, sent, second(at))
	}
	answer := func(id, text, at string) storeplay.Call {
		return do("AnswerMarkdownQuestion", file, id, text, second(at))
	}
	damaged := made{"Host": "box", "Path": "/damaged"}
	forgotten := made{"Host": "box", "Path": "/forgotten"}
	return aScene(t, "markdown annotations", inHome(
		"INSERT INTO markdown_annotation_drafts (host, path, annotations_json, generation, tombstone_generation, updated_at) VALUES ('box', '/damaged', 'not json', 1, 0, 'then'), ('box', '/forgotten', '[null]', 2, 9, 'then')"),
		do("GetMarkdownAnnotationDraft", file),
		change(list(), list(), "01"), spend(list(one), "01"), answer("q-1", "yes", "01"),
		change(list(one, edit, question), list(), "02"), change(list(one), list(), "03"), change(nil, nil, "03"),
		do("GetMarkdownAnnotationDraft", file),
		answer("m-1", "no", "04"), answer("nothing", "no", "04"), answer("q-1", "because <b>", "05"), answer("q-1", "because <b>", "06"),
		change(list(mark("q-1", "question", "why so?", made{"answer": "forged"})), list(), "07"),
		change(list(mark("m-1", "comment", "one changed", nil)), list("m-2", "nothing"), "08"),
		spend(list(one, question), "09"),
		spend(list(mark("m-1", "comment", "one changed", made{"created_at": 99, "edit_now": ""})), "10"),
		spend(list(mark("q-1", "question", "why so?", nil), mark("q-1", "question", "why so?", made{"answer": "because <b>"})), "11"),
		do("GetMarkdownAnnotationDraft", file),
		do("GetMarkdownAnnotationDraft", damaged), do("ChangeMarkdownAnnotations", damaged, list(one), nil, second("12")), answer("q-1", "x", "12"),
		do("GetMarkdownAnnotationDraft", forgotten), do("ChangeMarkdownAnnotations", forgotten, list(one), nil, second("13")), do("GetMarkdownAnnotationDraft", forgotten),
		do("ChangeMarkdownAnnotations", made{"Host": "", "Path": "/x"}, list(one), nil, second("14")))
}
