package rustvalues

import (
	"encoding/json"
	"fmt"
	"testing"

	"github.com/victorarias/attn/internal/storeplay"
)

const (
	aProfile          = "profile-00000000-0000-0000-0000-000000000000"
	thisMachineOfCrew = "00000000-0000-0000-0000-000000000000"
	aGoneOne          = `INSERT INTO profiles (id, name, created_at, deleted_at) VALUES ('profile-gone', 'Gone <1>', '2025-01-01T00:00:00Z', '2025-01-02T00:00:00Z')`
	aMoment           = "2025-01-01T00:00:01.5Z"
	aLater            = "2025-02-01T00:00:00Z"
)

func aSession(id, profile, directory string) string {
	return fmt.Sprintf(`INSERT INTO sessions (id, user_label, directory, agent, profile_id, host, resume_session_id, closed_at) VALUES ('%s', 'Label %s', '%s', 'claude', '%s', '%s', '', '')`, id, id, directory, profile, thisMachineOfCrew)
}

func aCrewFact(name, subject string) made {
	return made{"name": name, "subject": subject, "payload": `{"text":"a <b>"}`}
}

func TestTheStoresCrewGroupIsAsRustsTestsSay(t *testing.T) {
	scenesOfCrew := append(ventScenes(t), memberScenes(t)...)
	scenesOfCrew = append(scenesOfCrew, botScenes(t)...)
	scenesOfCrew = append(scenesOfCrew, adoptionScenes(t)...)
	scenesOfCrew = append(scenesOfCrew, artifactScenes(t)...)
	scenesOfCrew = append(scenesOfCrew, attachmentScenes(t)...)
	matchesScenes(t, "crew", scenesOfCrew...)
}

func ventScenes(t *testing.T) []scene {
	do := storeplay.Do
	separated := "L <&> " + string(rune(0x2028))
	plain := made{"build": made{"version": "1.0 <dev>", "commit": "c", "dirty": true, "protocol": "1", "os": "linux"}, "experimental": []string{}, "harness": "claude", "session_label": separated}
	full := made{"build": made{}, "experimental": []string{"x", "y<"}, "harness": "codex", "harness_version": "1.2", "model": "m", "model_requested": "r", "seed_id": "s-1", "session_label": "", "transcript": made{"path": "/t", "bytes": 12}}
	vent := func(id, profile, session, turn, kind, at string, context made) made {
		return made{"ID": id, "ProfileID": profile, "SessionID": session, "Kind": kind, "Turn": turn, "Text": "text <" + id + ">", "Context": context, "CreatedAt": at}
	}
	record := made{"stream": "vent", "seq": 0, "name": "vent <1>", "at": aMoment, "bytes": 12, "props": made{"text": "a <b>", "kind": "attn"}}
	build := made{"version": "1.0 <dev>", "commit": "c", "channel": "dev"}
	sent := `INSERT INTO vents (id, profile_id, session_id, turn, text, context, created_at, sent_at, kind) VALUES ('sent', 'profile-work', 's-9', 't', 'x', 'null', '2025-01-01T00:00:00.000000000Z', '2025-01-02T00:00:00.000000000Z', 'attn')`
	return []scene{
		aScene(t, "vents of two profiles", inHome(aWorkProfileOfActivity, sent),
			do("Vents", aProfile),
			do("AddVent", vent("v1", aProfile, "s-1", "t-1", "attn", aMoment, plain), aCrewFact("vent.changed", "v1")),
			do("AddVent", vent("v2", aProfile, "s-1", "t-1", "attn", aMoment, plain), aCrewFact("vent.changed", "v2")),
			do("AddVent", vent("v3", "profile-work", "s-2", "t-1", "attn", aLater, plain)),
			do("AddVent", vent("v4", aProfile, "s-1", "t-2", "tools", "2024-12-31T23:59:59.000000001Z", full)),
			do("AddVent", vent("v1", aProfile, "s-3", "t-1", "attn", aMoment, plain)),
			do("Vents", aProfile), do("Vents", "profile-work"), do("Vents", "nobody"), do("Vent", "v1"), do("Vent", "sent"), do("Vent", "nothing"),
			do("WithdrawVent", "s-2", "v1", aLater), do("WithdrawVent", "s-1", "v1", aLater, aCrewFact("vent.changed", "v1")), do("WithdrawVent", "s-1", "v1", aLater, aCrewFact("vent.changed", "v1")),
			do("AddVent", vent("v5", aProfile, "s-1", "t-1", "attn", aMoment, plain)),
			do("SetVentDismissed", "v3", true, aLater, aCrewFact("vent.changed", "v3")), do("SetVentDismissed", "v3", true, aLater, aCrewFact("vent.changed", "v3")), do("Vent", "v3"),
			do("SetVentDismissed", "v3", false, aLater, aCrewFact("vent.changed", "v3")), do("SetVentDismissed", "v3", false, aLater), do("SetVentDismissed", "nothing", true, aLater),
			do("SetVentKind", "nothing", "attn"), do("SetVentKind", "v4", "attn", aCrewFact("vent.changed", "v4")), do("SetVentKind", "v4", "attn", aCrewFact("vent.changed", "v4")),
			do("SetVentKind", "sent", "tools"), do("SetVentKind", "sent", "attn"),
			do("QueueVentRecord", "v4", record, build, aCrewFact("vent.changed", "v4")), do("QueueVentRecord", "v4", record, build), do("QueueVentRecord", "nothing", record, build),
			do("QueueVentRecord", "v1", record, build), do("QueueVentRecord", "sent", record, build), do("Vent", "v4"), do("Rows", "home.analytics_outbox"),
			do("UnqueueVentRecord", "v4", aCrewFact("vent.changed", "v4")), do("UnqueueVentRecord", "v4", aCrewFact("vent.changed", "v4")), do("UnqueueVentRecord", "nothing"), do("UnqueueVentRecord", "sent"),
			do("QueueVentRecord", "v4", record, build), do("SetVentKind", "v4", "tools", aCrewFact("vent.changed", "v4")), do("Rows", "home.analytics_outbox"), do("Vent", "v4"),
			do("SetVentPlanted", "v5", "s-seed", aCrewFact("vent.changed", "v5")), do("SetVentPlanted", "v5", "s-other", aCrewFact("vent.changed", "v5")), do("SetVentPlanted", "v1", "s-seed"), do("SetVentPlanted", "nothing", "s-seed"),
			do("ClearVentPlanted", "v5", "s-other", aCrewFact("vent.changed", "v5")), do("ClearVentPlanted", "v5", "s-seed", aCrewFact("vent.changed", "v5")), do("ClearVentPlanted", "v5", "s-seed")),
		aScene(t, "vents are pruned and deleted", inHome(aWorkProfileOfActivity),
			do("AddVent", vent("v1", aProfile, "s-1", "t-1", "attn", aMoment, plain)), do("AddVent", vent("v2", aProfile, "s-1", "t-2", "attn", aMoment, plain)),
			do("AddVent", vent("v3", "profile-work", "s-2", "t-1", "attn", aMoment, plain)), do("AddVent", vent("v4", aProfile, "s-1", "t-3", "attn", aMoment, plain)),
			do("WithdrawVent", "s-1", "v1", "2025-01-10T00:00:00Z"), do("SetVentDismissed", "v2", true, "2025-01-20T00:00:00Z"), do("SetVentDismissed", "v3", true, "2025-03-01T00:00:00Z"),
			do("PruneVents", "2025-01-05T00:00:00Z", "vent.changed"), do("PruneVents", "2025-02-01T00:00:00Z", "", "vent.changed"), do("Vents", aProfile),
			do("DeleteDismissedVents", aProfile, "vents.changed"), do("DeleteDismissedVents", "profile-work"), do("DeleteDismissedVents", "profile-work"), do("Vents", "profile-work")),
		aScene(t, "a vent whose context is not JSON", inHome(`INSERT INTO vents (id, profile_id, session_id, turn, text, context, created_at) VALUES ('bad', 'profile-work', 's-1', 't', 'x', 'nonsense', 'not a time')`),
			do("Vent", "bad"), do("Vents", "profile-work"), do("DeleteDismissedVents", "profile-work"), do("SetVentDismissed", "bad", true, aLater), do("DeleteDismissedVents", "profile-work"), do("SetVentKind", "bad", "tools")),
		aScene(t, "vents whose context lacks what this build writes", inHome("INSERT INTO vents (id, profile_id, session_id, turn, text, context, created_at) VALUES ('empty', 'profile-work', 's-1', 't-1', 'x', '{}', '2025-01-01T00:00:00Z'), ('older', 'profile-work', 's-1', 't-2', 'x', '{\"build\":{\"version\":null},\"experimental\":null,\"harness\":\"claude\",\"later\":1}', '2025-01-02T00:00:00Z')"),
			do("Vent", "empty"), do("Vents", "profile-work"), do("PruneVents", aLater), do("SetVentDismissed", "older", true, aMoment), do("PruneVents", aLater, "vent.changed")),
	}
}

func memberScenes(t *testing.T) []scene {
	do := storeplay.Do
	identity := func(key, profile, name string) made { return made{"Key": key, "ProfileID": profile, "Name": name} }
	retireFacts := made{"Updated": "crew.updated", "AskClosed": "ask.closed"}
	asked := func(id, address string) string {
		return fmt.Sprintf(`INSERT INTO asks (id, session_id, address, subject, markdown, base_dir, created_at, host) VALUES ('%s', 's-1', '%s', 'x', 'y', '/srv', '2025-01-01T00:00:00Z', '%s')`, id, address, thisMachineOfCrew)
	}
	watched := func(watcher, seed string) string {
		return fmt.Sprintf(`INSERT INTO garden_seed_watches VALUES ('%s', '%s', '2025-01-01T00:00:00Z')`, watcher, seed)
	}
	outpost := `INSERT INTO sessions (id, user_label, directory, agent, profile_id, host) VALUES ('s-box', 'Box', '/h/ann', 'codex', 'profile-work', 'box')`
	seeds := inHome(aWorkProfileOfActivity, aGoneOne, anOutpost, aSession("s-1", aProfile, "/h/ann"), aSession("s-2", "profile-work", "/h/ann/sub"), aSession("s-3", aProfile, "/h/anne"), outpost,
		asked("ask-1", "member:ann"), asked("ask-2", "member:ann"), asked("ask-3", "member:bob"), watched("member:ann", "s-a"), watched("member:ann", "s-b"), watched("member:bob", "s-a"))
	reviewed := inHome(aWorkProfileOfActivity, `UPDATE profile_migration SET launch_review_complete = 1`,
		`INSERT INTO desktops (id, profile_id, name, order_key, tree_json, created_at, updated_at, ephemeral) VALUES ('desktop-mine', 'profile-work', 'Old', 'm', '{}', '2025-01-01T00:00:00Z', '2025-01-01T00:00:00Z', 1)`,
		`INSERT INTO launch_desktops VALUES ('crew', 'cat', 'desktop-mine', 1)`, `INSERT INTO crew_members (member_key, profile_id, name) VALUES ('cat', 'profile-work', 'Cat')`)

	collection := []string{
		`INSERT INTO document_collections (id, namespace, collection, fields_json, updated_at) VALUES (1, 'core/crew', 'members', '[]', '2025-01-01T00:00:00Z')`,
		`CREATE TABLE doc_1 (id TEXT NOT NULL PRIMARY KEY, body TEXT NOT NULL, rev INTEGER NOT NULL DEFAULT 1, created_at TEXT NOT NULL, updated_at TEXT NOT NULL) WITHOUT ROWID`,
		`INSERT INTO doc_1 VALUES ('ann', '{"home_dir":"/h/ann"}', 1, '2025-01-01T00:00:00.000000000Z', '2025-01-01T00:00:00.000000000Z')`,
		`INSERT INTO crew_members (member_key, profile_id, name) VALUES ('ann', '` + aProfile + `', 'Ann'), ('bob', '` + aProfile + `', 'Bob')`,
	}
	homes := inHome(append(collection, aSession("s-1", aProfile, "/h/ann"), aSession("s-2", aProfile, "/h/ann/sub"))...)
	write := func(id, body string, expected any, gone bool) made {
		write := made{"schema": made{"namespace": "core/crew", "collection": "members", "table": "doc_1"}, "id": id, "body": body, "delete": gone}
		if expected != nil {
			write["expected"] = expected
		}
		payload, err := json.Marshal(struct {
			Namespace  string `json:"namespace"`
			Collection string `json:"collection"`
			ID         string `json:"id"`
			Deleted    bool   `json:"deleted,omitempty"`
		}{"core/crew", "members", id, gone})
		if err != nil {
			t.Fatal(err)
		}
		return made{"write": write, "fact": made{"name": "document.changed", "subject": "core/crew/members/" + id, "payload": string(payload)}}
	}
	move := func(from, to string, commits ...made) made {
		if commits == nil {
			commits = []made{}
		}
		return made{"documents": commits, "from": from, "to": to}
	}
	updated := aCrewFact("crew.updated", "ann")
	dated := made{"name": "crew.updated", "subject": "ann", "CreatedAt": "2024-05-05T00:00:00Z"}

	return []scene{
		aScene(t, "crew members of two profiles", seeds,
			do("CrewIdentities"), do("CrewProfile", "ann"), do("ProfileChiefMembers"),
			do("EnsureCrewMember", "ann", aProfile), do("EnsureCrewMember", "ann", "profile-work"),
			do("CreateCrewMember", identity("zed", aProfile, "Bob")), do("EnsureCrewMember", "bob", aProfile), do("EnsureCrewMember", "ann-x", "profile-work"), do("EnsureCrewMember", "chief", "profile-work"),
			do("EnsureCrewMember", "new", "nobody"), do("EnsureCrewMember", "new", "profile-gone"),
			do("CreateCrewMember", identity("k1", aProfile, "")), do("CreateCrewMember", identity("k2", aProfile, "Chief")), do("CreateCrewMember", identity("k3", aProfile, "1x")),
			do("CreateCrewMember", identity("k4", aProfile, "a2345678901234567890123456789012345678901")), do("CreateCrewMember", identity("k5", "nobody", "Kay")), do("CreateCrewMember", identity("k6", "profile-gone", "Kay")),
			do("CreateCrewMember", identity("k7", aProfile, "bOB")), do("CreateCrewMember", identity("zed", "profile-work", "Other")),
			do("CreateChiefMember", "profile-work", "chief-work"), do("CreateChiefMember", "profile-work", "chief-two"), do("CreateChiefMember", "nobody", "c"), do("CreateChiefMember", "profile-gone", "c"),
			do("ProfileChiefMembers"), do("StartChiefOnOwnDesktop", "chief-work"), do("CrewIdentities"), do("CrewProfile", "ann"), do("CrewProfile", "nobody"),
			do("RenameCrewMember", "ann", "Annie", updated), do("RenameCrewMember", "nobody", "x", updated), do("RenameCrewMember", "ann", "bob", updated), do("RenameCrewMember", "ann", "ANNIE"),
			do("RetireCrewMember", "ann", aMoment, retireFacts), do("RetireCrewMember", "ann", aLater, retireFacts), do("RetireCrewMember", "nobody", aLater), do("RetireCrewMember", "bob", aLater, made{"Updated": "", "AskClosed": ""}),
			do("CrewIdentities"),
			do("RestoreCrewMember", "ann", updated), do("RestoreCrewMember", "ann", updated), do("RestoreCrewMember", "nobody"),
			do("DeleteCrewMember", "zed"), do("DeleteCrewMember", "zed"), do("CrewIdentities")),
		aScene(t, "the sessions of a member", seeds,
			do("EnsureCrewMember", "ann", aProfile), do("EnsureCrewMember", "bob", aProfile),
			do("MemberLatestSession", "ann"), do("MemberLatestSession", "nobody"), do("SessionMemberKey", "s-1"), do("SessionMemberKey", "nothing"),
			do("RecordMemberSession", "ann", "s-1"), do("RecordMemberSession", "ann", "s-1"), do("RecordMemberSession", "bob", "s-1"), do("RecordMemberSession", "ann", "nothing"), do("RecordMemberSession", "nobody", "s-2"),
			do("MemberLatestSession", "ann"), do("SessionMemberKey", "s-1"), do("SessionMemberKey", "s-2"),
			do("HomeSessionsInDirectory", "/h/ann"), do("HomeSessionsInDirectory", "/h/ann/sub"), do("HomeSessionsInDirectory", "/h/a"), do("HomeSessionsInDirectory", "")),
		aScene(t, "crew members on desktops of their own", reviewed,
			do("EnsureCrewMember", "ann", "profile-work"), do("CreateCrewMember", identity("bob", "profile-work", "Bob")), do("CreateChiefMember", "profile-work", "chief-work"),
			do("StartChiefOnOwnDesktop", "chief-work"), do("RenameCrewMember", "cat", "Tom"), do("DeleteCrewMember", "bob"), do("Rows", "home.desktops")),
		aScene(t, "a home move writes its documents and sessions together", homes,
			do("MoveCrewHome", move("/h/ann", "/h/bee"), aMoment, updated),
			do("MoveCrewHome", move("/h/ann", "/h/bee", write("ann", `{"home_dir":"/h/bee"}`, 9, false)), aMoment, updated),
			do("MoveCrewHome", move("/h/ann", "/h/bee", write("ann", `{"home_dir":"/h/bee"}`, 1, false), write("new", "{}", nil, false)), aMoment, updated),
			do("HomeSessionsInDirectory", "/h/bee"),
			do("MoveCrewHome", move("/nowhere", "/h/c", write("nothing", "", nil, true)), aLater, updated),
			do("MoveCrewHome", move("/h/bee", "/h/c", write("nothing", "", nil, true)), aLater, updated),
			do("MoveCrewHome", move("/nowhere", "/h/d", write("new", "", 1, true)), aLater, updated, aCrewFact("crew.moved", "new"))),
		aScene(t, "a rename moves the home of its member", homes,
			do("RenameCrewMemberMovingHome", "ann", "bob", move("/h/ann", "/h/bee", write("ann", "{}", 1, false)), aMoment, updated),
			do("RenameCrewMemberMovingHome", "nobody", "x", move("/h/ann", "/h/bee"), aMoment),
			do("RenameCrewMemberMovingHome", "ann", "Bee", move("/h/ann", "/h/bee", write("ann", "{}", 9, false)), aMoment, updated),
			do("CrewIdentities"),
			do("RenameCrewMemberMovingHome", "ann", "Bee", move("/h/ann", "/h/bee", write("ann", `{"home_dir":"/h/bee"}`, 1, false)), aMoment, updated),
			do("CrewIdentities"), do("HomeSessionsInDirectory", "/h/bee")),
		aScene(t, "a home moves without documents, and an event keeps its own time only beside a rename", homes,
			do("RenameCrewMemberMovingHome", "ann", "Bee", move("/h/ann", "/h/bee"), aMoment, dated), do("HomeSessionsInDirectory", "/h/bee"),
			do("MoveCrewHome", move("/h/bee", "/h/c", write("new", "{}", 0, false)), aLater, dated), do("HomeSessionsInDirectory", "/h/c")),
		aScene(t, "a home that is moving keeps its crew, vents, artifacts, attachments and adopted sessions as they are", homes,
			do("Home.Fence"),
			do("MoveCrewHome", move("/h/ann", "/h/bee"), aMoment, updated), do("MoveCrewHome", move("/h/ann", "/h/bee", write("ann", "{}", 1, false)), aMoment, updated),
			do("RenameCrewMemberMovingHome", "ann", "Bee", move("/h/ann", "/h/bee"), aMoment, updated), do("RenameCrewMemberMovingHome", "ann", "Bee", move("/h/ann", "/h/bee", write("ann", "{}", 1, false)), aMoment, updated),
			do("RenameCrewMember", "ann", "Bee", updated), do("ProfileChiefMembers"),
			do("AddVent", made{"ID": "v1", "ProfileID": aProfile, "SessionID": "s-1", "Kind": "attn", "Turn": "t", "Text": "x", "Context": made{"build": made{}, "experimental": []string{}}, "CreatedAt": aMoment}),
			do("PublishArtifact", made{"NewID": "a1", "ProfileID": aProfile, "Owner": made{"SeedID": "s-1"}, "Name": "page", "SHA256": "sha", "By": "s-1", "At": aMoment}, nil, updated),
			do("SaveAttachment", made{"ProfileID": aProfile, "Owner": made{"kind": "chat", "id": "s-1"}, "Attachment": made{"id": "a"}, "State": "ready"}),
			do("CommitAdoption", made{"ID": "new", "Parent": "s-1", "Conversation": "c"}), do("RecordAdoptedTitle", "s-1", "Title"),
			do("Lift"), do("RenameCrewMember", "ann", "Bee", updated)),
	}
}

func botScenes(t *testing.T) []scene {
	do := storeplay.Do
	session := func(id, profile string) made {
		return made{"id": id, "agent": " Claude ", "directory": "/bots/" + id, "profile_id": profile}
	}
	aBot := func(id, profile, name string) made {
		return made{"ID": id, "ProfileID": profile, "Name": name, "Folder": "/bots/" + id}
	}
	change := func(by string, parts made) made {
		parts["By"] = by
		return parts
	}
	mention := made{"at": 2, "kind": "seed", "id": "s-<1>"}
	line := func(text string, mentions ...made) made { return made{"Text": text, "Mentions": mentions} }
	fact := aCrewFact("bot.changed", "b-1")
	seeds := inHome(aWorkProfileOfActivity, aGoneOne, `INSERT INTO session_teardown_tombstones (session_id, requested_at) VALUES ('closing', '2025-01-01T00:00:00Z')`,
		`INSERT INTO sessions (id, user_label, directory, agent, host, closed_at) VALUES ('closed', '', '/', 'claude', '`+thisMachineOfCrew+`', '2025-01-01T00:00:00Z')`)

	many := []storeplay.Call{do("AddBotChat", session("s-1", aProfile), aBot("b-1", aProfile, "Scout"))}
	for n := range 12 {
		many = append(many, do("SetBot", "b-1", change("bot", made{"Instructions": fmt.Sprintf("do %d", n)})))
	}
	many = append(many, do("BotVersions", "b-1"), do("RevertBot", "b-1", "instructions", 0, "user", fact), do("RevertBot", "b-1", "instructions", 12, "user"),
		do("RevertBot", "b-1", "instructions", 13, "", fact), do("BotVersions", "b-1"), do("Bots", aProfile))

	return []scene{
		aScene(t, "bot chats of two profiles", seeds,
			do("Bots", aProfile), do("AllBots"),
			do("AddBotChat", session("s-1", aProfile), aBot("b-1", aProfile, "Scout"), fact),
			do("AddBotChat", session("s-2", aProfile), aBot("b-2", aProfile, "sCOUT"), fact),
			do("AddBotChat", session("s-2", "profile-work"), aBot("b-2", "profile-work", "Scout")),
			do("AddBotChat", session("s-3", aProfile), aBot("b-3", aProfile, "alpha")),
			do("AddBotChat", session("closing", aProfile), aBot("b-4", aProfile, "A")),
			do("AddBotChat", session("closed", aProfile), aBot("b-5", aProfile, "B")),
			do("AddBotChat", session("s-6", "profile-gone"), aBot("b-6", "profile-gone", "C")),
			do("AddBotChat", made{"id": "s-7", "agent": " ", "directory": "/"}, aBot("b-7", aProfile, "D")),
			do("AddBotChat", session("s-1", aProfile), aBot("b-8", aProfile, "E")),
			do("Bots", aProfile), do("Bots", "profile-work"), do("Bots", "nobody"), do("AllBots"), do("BotOfSession", "s-2"), do("BotOfSession", "nothing")),
		aScene(t, "the texts of a bot and their versions", seeds,
			do("AddBotChat", session("s-1", aProfile), aBot("b-1", aProfile, "Scout")), do("AddBotChat", session("s-2", aProfile), aBot("b-2", aProfile, "Other")),
			do("SetBot", "nothing", change("user", made{"Name": "x"})), do("SetBot", "b-1", change("user", made{})), do("SetBot", "b-1", change("user", made{"Name": "Scout", "Instructions": "", "Description": ""})),
			do("RevertBot", "b-1", "instructions", 0, "user"), do("RevertBot", "nothing", "instructions", 0, "user"),
			do("SetBot", "b-1", change("user", made{"Instructions": "look <&>", "Description": "a scout"}), fact), do("SetBot", "b-1", change("user", made{"Instructions": "look <&>"}), fact),
			do("SetBot", "b-1", change("agent", made{"Instructions": " ", "Description": "another"}), fact), do("SetBot", "b-1", change("", made{"Instructions": "again"}), fact),
			do("SetBot", "b-1", change("user", made{"Name": "other"}), fact), do("SetBot", "b-1", change("user", made{"Name": "Ranger"}), fact),
			do("BotVersions", "b-1"), do("BotVersions", "nothing"),
			do("RevertBot", "b-1", "description", 1, "user"), do("RevertBot", "b-1", "description", 2, "user", fact), do("RevertBot", "b-1", "description", 3, "agent"),
			do("RevertBot", "b-1", "instructions", 0, "bot"), do("BotVersions", "b-1"), do("Bots", aProfile), do("Rows", "home.sessions")),
		aScene(t, "only the newest versions are kept", seeds, many...),
		aScene(t, "a version before the newest that is not kept", inHome(`INSERT INTO bots (id, profile_id, name, folder, session_id, created_at, instructions_version, description_version) VALUES ('b-1', 'profile-work', 'Scout', '/f', 's-1', '2025-01-01T00:00:00Z', 5, 1)`),
			do("RevertBot", "b-1", "instructions", 0, "user"), do("RevertBot", "b-1", "description", 0, "user"), do("Bots", "profile-work")),
		aScene(t, "the last line of a bot", seeds,
			do("AddBotChat", session("s-1", aProfile), aBot("b-1", aProfile, "Scout")),
			do("SetBotLastLine", "s-1", line("a <line>", mention, made{"at": 7, "kind": "bot", "id": "b-2"}), fact), do("SetBotLastLine", "s-1", line("a <line>", mention, made{"at": 7, "kind": "bot", "id": "b-2"}), fact),
			do("Bots", aProfile), do("SetBotLastLine", "s-1", line("a <line>"), fact), do("SetBotLastLine", "s-1", line("a <line>"), fact), do("SetBotLastLine", "nothing", line("x"), fact), do("BotOfSession", "s-1")),
		aScene(t, "a bot whose chat is closed, and a line whose names lack a part", inHome(
			"INSERT INTO sessions (id, user_label, directory, agent, host, closed_at) VALUES ('s-1', 'Scout', '/', 'claude', '"+thisMachineOfCrew+"', '2025-01-01T00:00:00Z')",
			"INSERT INTO bots (id, profile_id, name, folder, session_id, created_at, last_line, last_line_mentions) VALUES ('b-1', 'profile-work', 'Scout', '/f', 's-1', '2025-01-01T00:00:00Z', 'x', '[{\"id\":\"s-2\"},{\"at\":null,\"kind\":\"bot\",\"more\":1}]')"),
			do("Bots", "profile-work"), do("SetBot", "b-1", change("user", made{"Name": "Ranger"}), fact), do("Rows", "home.sessions"), do("SetBotLastLine", "s-1", line("x"), fact), do("BotOfSession", "s-1")),
		aScene(t, "a bot whose line names are not JSON", inHome(`INSERT INTO bots (id, profile_id, name, folder, session_id, created_at, last_line_mentions) VALUES ('b-1', 'profile-work', 'Scout', '/f', 's-1', '2025-01-01T00:00:00Z', 'nonsense')`,
			`INSERT INTO bots (id, profile_id, name, folder, session_id, created_at, last_line_mentions) VALUES ('b-2', 'profile-work', 'Two', '/g', 's-2', '2025-01-01T00:00:00Z', 'null')`),
			do("Bots", "profile-work"), do("BotOfSession", "s-1"), do("BotOfSession", "s-2"), do("SetBot", "b-1", change("user", made{"Name": "x"}))),
	}
}

func adoptionScenes(t *testing.T) []scene {
	do := storeplay.Do
	adopt := func(id, parent, conversation string, reopen bool) made {
		return made{"ID": id, "Parent": parent, "Conversation": conversation, "HarnessTitle": "  Title <" + id + ">  ", "Reopen": reopen}
	}
	held := func(id, profile, conversation, closedAt string) string {
		return fmt.Sprintf(`INSERT INTO sessions (id, user_label, directory, agent, profile_id, host, resume_session_id, closed_at, closed_by, close_reason) VALUES ('%s', 'L', '/srv', 'claude', '%s', '%s', '%s', '%s', 'x', 'y')`, id, profile, thisMachineOfCrew, conversation, closedAt)
	}
	seeds := inHome(aWorkProfileOfActivity, aGoneOne,
		held("parent", aProfile, "", ""), held("lost", "profile-gone", "", ""), held("loose", "", "", ""), held("shut", aProfile, "", "2025-01-01T00:00:00Z"),
		held("open", aProfile, "c-open", ""), held("elsewhere", "profile-work", "c-work", ""),
		held("old", aProfile, "c-old", "2025-01-01T00:00:00Z"), held("older", aProfile, "c-old", "2024-01-01T00:00:00Z"),
		held("torn", aProfile, "c-torn", "2025-01-01T00:00:00Z"), held("gone-old", "profile-gone", "c-gone", "2025-01-01T00:00:00Z"),
		`INSERT INTO session_teardown_tombstones (session_id, requested_at) VALUES ('torn', '2025-01-01T00:00:00Z')`,
		`INSERT INTO session_exit_screens (session_id, exited_at) VALUES ('old', '2025-01-01T00:00:00Z')`,
		`INSERT INTO session_runtime (session_id, harness_title) VALUES ('old', 'was')`,
		`UPDATE sessions SET context_window_cap = 7, launch_intent = 'i', priority = 1 WHERE id = 'parent'`)
	return []scene{
		aScene(t, "conversations of a server are adopted", seeds,
			do("CommitAdoption", adopt("", "parent", "c", false)), do("CommitAdoption", adopt("a", "", "c", false)), do("CommitAdoption", adopt("a", "parent", " \t ", false)),
			do("CommitAdoption", adopt("a", "shut", "c", false)), do("CommitAdoption", adopt("a", "nothing", "c", false)),
			do("CommitAdoption", adopt("a", "parent", " c-new ", false)), do("CommitAdoption", adopt("b", "parent", "c-new", false)),
			do("CommitAdoption", adopt("c", "parent", "c-open", false)), do("CommitAdoption", adopt("d", "parent", "c-work", false)),
			do("CommitAdoption", adopt("e", "parent", "c-old", false)), do("CommitAdoption", adopt("f", "parent", "c-old", true)), do("CommitAdoption", adopt("g", "parent", "c-old", true)),
			do("CommitAdoption", adopt("h", "parent", "c-torn", true)), do("CommitAdoption", adopt("i", "lost", "c-gone", true)), do("CommitAdoption", adopt("j", "lost", "c-fresh", false)),
			do("CommitAdoption", made{"ID": "k", "Parent": "loose", "Conversation": "c-loose", "HarnessTitle": "", "Reopen": false}),
			do("RecordAdoptedTitle", "a", "  Renamed  "), do("RecordAdoptedTitle", "a", "   "), do("RecordAdoptedTitle", "nothing", "x")),
	}
}

func artifactScenes(t *testing.T) []scene {
	do := storeplay.Do
	seed := made{"SeedID": "s-1", "SessionID": ""}
	session := made{"SeedID": "", "SessionID": "session-1"}
	publish := func(id, profile string, owner made, name, sha string, states []string, width int, at string) made {
		return made{"NewID": id, "ProfileID": profile, "Owner": owner, "Name": name, "SHA256": sha, "Bytes": 10, "States": states, "Width": width, "By": "session-1", "At": at}
	}
	fact := aCrewFact("artifact.changed", "a")
	return []scene{
		aScene(t, "artifacts and their versions", inHome(aWorkProfileOfActivity),
			do("LiveArtifacts", aProfile), do("Artifact", "a1"), do("LiveArtifact", aProfile, seed, "page"),
			do("PublishArtifact", publish("a1", aProfile, seed, "page", "sha-1", []string{"<open>", "done"}, 800, aMoment), nil, fact),
			do("PublishArtifact", publish("a2", aProfile, seed, "page", "sha-1", nil, 0, aLater), nil, fact),
			do("PublishArtifact", publish("a2", aProfile, seed, "page", "sha-2", nil, 0, aLater), nil, fact),
			do("PublishArtifact", publish("a2", aProfile, seed, "page", "sha-3", []string{}, 400, "2025-02-01T00:00:00.000999999Z"), nil, fact),
			do("PublishArtifact", publish("a2", aProfile, session, "page", "sha-1", nil, 0, aMoment), nil, fact),
			do("PublishArtifact", publish("a3", "profile-work", seed, "page", "sha-1", nil, 0, aMoment), nil, fact),
			do("PublishArtifact", publish("a4", aProfile, seed, "board", "sha-1", nil, 0, "1969-12-31T23:59:59.9995Z"), nil, fact),
			do("PublishArtifact", publish("a1", aProfile, seed, "taken", "sha-1", nil, 0, aMoment), nil, fact),
			do("PublishArtifact", publish("a5", aProfile, made{"SeedID": "s-1", "SessionID": "session-1"}, "both", "sha-1", nil, 0, aMoment), nil, fact),
			do("Artifact", "a1"), do("LiveArtifact", aProfile, seed, "page"), do("LiveArtifact", aProfile, session, "page"), do("LiveArtifact", "profile-work", session, "page"),
			do("LiveArtifacts", aProfile), do("LiveArtifacts", "profile-work"),
			do("WithdrawArtifact", "a1", "2025-03-01T00:00:00.123456789Z", fact), do("WithdrawArtifact", "a1", aLater, fact), do("WithdrawArtifact", "nothing", aLater, fact),
			do("Artifact", "a1"), do("LiveArtifact", aProfile, seed, "page"), do("LiveArtifacts", aProfile),
			do("PublishArtifact", publish("a6", aProfile, seed, "page", "sha-9", nil, 0, aLater), nil, fact)),
		aScene(t, "an artifact whose states are not JSON", inHome(`INSERT INTO artifacts (id, profile_id, owner_seed_id, name, created_at_ms) VALUES ('a', 'profile-work', 's-1', 'n', 1)`,
			`INSERT INTO artifact_versions VALUES ('a', 1, 'sha', 1, 'nonsense', 0, 'x', 1)`),
			do("Artifact", "a"), do("LiveArtifacts", "profile-work"), do("PublishArtifact", publish("b", "profile-work", seed, "n", "sha", nil, 0, aMoment), nil, fact), do("WithdrawArtifact", "a", aLater, fact)),
	}
}

func attachmentScenes(t *testing.T) []scene {
	do := storeplay.Do
	owner := func(kind, id string) made { return made{"kind": kind, "id": id} }
	saved := func(id, profile, kind, of, state string, bytes int) made {
		return made{"ProfileID": profile, "Owner": owner(kind, of), "Attachment": made{"id": id, "name": "n <" + id + ">", "media_type": "image/png", "bytes": bytes}, "State": state}
	}
	asked := func(id, answeredAt string) string {
		return fmt.Sprintf(`INSERT INTO asks (id, session_id, address, subject, markdown, base_dir, created_at, answered_at, host) VALUES ('%s', 's-1', 'user', 'x', 'y', '/srv', '2025-01-01T00:00:00Z', '%s', '%s')`, id, answeredAt, thisMachineOfCrew)
	}
	sent := func(id, state string, position int) string {
		return fmt.Sprintf(`INSERT INTO attachments VALUES ('%s', 'profile-work', 'chat', 'sent', '%s', 'text/plain', 3, '%s', %d)`, id, id, state, position)
	}
	seeds := inHome(aWorkProfileOfActivity, asked("open", ""), asked("done", "2025-01-02T00:00:00Z"), sent("z", "committed", 0), sent("y", "committed", 1), sent("x", "committed", 1), sent("w", "ready", 2), sent("v", "discarded", 3))
	return []scene{
		aScene(t, "attachments from staged to sent", seeds,
			do("Attachment", "a"), do("SaveAttachment", saved("a", aProfile, "chat", "c-1", "staged", 1)), do("SaveAttachment", saved("a", "profile-work", "module", "other", "ready", 2)), do("Attachment", "a"),
			do("SaveAttachment", saved("b", aProfile, "ask", "open", "ready", 1)), do("SaveAttachment", saved("c", aProfile, "ask", "done", "ready", 1)), do("SaveAttachment", saved("c", aProfile, "ask", "nothing", "ready", 1)),
			do("SaveAttachment", saved("a", aProfile, "ask", "done", "ready", 5)), do("SaveAttachment", saved("y", "profile-work", "chat", "sent", "ready", 9)), do("SaveAttachment", saved("v", "profile-work", "chat", "sent", "ready", 9)),
			do("AttachmentsIn", "ready", "staged"), do("AttachmentsIn", "committed", "committed"), do("AttachmentsIn", "nothing"), do("AttachmentsIn"),
			do("DiscardedAttachmentsOf", "chat", []string{"sent", "c-1", "sent"}), do("DiscardedAttachmentsOf", "ask", []string{"open"}), do("DiscardedAttachmentsOf", "chat", []string{}),
			do("AttachmentsOwnedBy", "profile-work", owner("chat", "sent")), do("AttachmentsOwnedBy", aProfile, owner("chat", "sent")), do("AttachmentsOwnedBy", aProfile, owner("ask", "open")),
			do("GiveAttachment", "a", owner("quick_capture", "q")), do("GiveAttachment", "b", owner("chat", "c-2")), do("GiveAttachment", "y", owner("chat", "c-2")), do("GiveAttachment", "nothing", owner("chat", "c-2")),
			do("Attachment", "a"), do("Attachment", "b"), do("Attachment", "y"),
			do("OwnedAttachments", "profile-work", owner("chat", "sent")), do("OwnedAttachments", aProfile, owner("chat", "sent")), do("OwnedAttachments", "profile-work", owner("ask", "sent")),
			do("ForgetAttachment", "b"), do("ForgetAttachment", "b"), do("Attachment", "b")),
	}
}
