package rustvalues

import (
	"fmt"
	"slices"
	"testing"

	"github.com/victorarias/attn/internal/layouttree"
	"github.com/victorarias/attn/internal/setting"
	"github.com/victorarias/attn/internal/storeplay"
)

const (
	aLaterProfile = "profile-work"
	aPhoneWork    = `INSERT INTO profiles (id, name, current_desktop_id, last_used_at, created_at) VALUES ('profile-work', 'Work', '', '', '2025-01-01T00:00:00Z')`
)

func TestTheStoresMachinesAreAsRustsTestsSay(t *testing.T) {
	scenes := []scene{}
	scenes = append(scenes, outpostScenes(t)...)
	scenes = append(scenes, senderScenes(t)...)
	scenes = append(scenes, phoneScenes(t)...)
	scenes = append(scenes, secretScenes(t)...)
	scenes = append(scenes, updateScenes(t)...)
	matchesScenes(t, "machines", scenes...)
}

func outpostScenes(t *testing.T) []scene {
	do := storeplay.Do
	fact := made{"name": "outpost.changed", "subject": "box", "payload": `{"id":"box <1>"}`}
	outposts := inHome(anOutpost,
		`INSERT INTO machines (id, name, transport, host_key, daemon_id, home, platform, added_at, paired_at, projects_directory, groups)
			VALUES ('rev', 'Rev <&>', 'reverse', 'hk', 'd-rev', '/home/rev', 'linux/arm64', '2025-01-01T00:00:00Z', '2025-01-01T00:00:00Z', '/srv/p', '["a","b <c>",null]')`,
		`INSERT INTO machines (id, name, transport, added_at, groups) VALUES ('none', 'none', 'ssh', '2024-01-01T00:00:00Z', 'null')`,
		`INSERT INTO outpost_outbox (host, tbl, key) VALUES ('box', 'settings', 'theme'), ('rev', 'settings', 'theme')`,
		`INSERT INTO recent_locations (host, path, last_seen) VALUES ('box', '/a', '2025-01-01T00:00:00Z'), ('rev', '/a', '2025-01-01T00:00:00Z')`,
		`INSERT INTO file_activity (profile_id, host, path, source, last_at) VALUES ('profile-work', 'box', '/a', 'opened', '2025-01-01T00:00:00Z')`,
		`INSERT INTO markdown_annotation_drafts (host, path, annotations_json, generation, updated_at) VALUES ('box', '/a.md', '[]', 1, '2025-01-01T00:00:00Z')`,
		`INSERT INTO repository_choices (identity, host, pinned) VALUES ('r', 'box', 1), ('s', 'rev', 1)`)
	return []scene{
		aScene(t, "this machine and another", nil,
			do("MachineID"), do("WireHost", ""), do("WireHost", storeplayNobody), do("WireHost", "box"),
			do("StoredHost", nil), do("StoredHost", ""), do("StoredHost", "box"), do("SelfMachine"), do("ListOutposts")),
		aScene(t, "machine groups that are no list", inHome(anOutpost,
			`UPDATE machines SET groups = 'x' WHERE transport != 'self'`, `UPDATE machines SET groups = '[x' WHERE transport = 'self'`),
			do("ListOutposts"), do("SelfMachine")),
		aScene(t, "adding outposts", nil,
			do("AddOutpost", "one <1>", "me@one"), do("AddOutpost", "two", "me@two", nil), do("AddOutpost", "two", "", nil, nil),
			do("AddReverseMachine", "rev", "Rev", "hk", "d-1", fact), do("AddReverseMachine", "rev", "Again", "hk", "d-2"),
			do("AddReverseMachine", "other", "Other", "hk", "d-1", fact), do("Rows", "home.bus_events")),
		aScene(t, "changing outposts", outposts,
			do("ListOutposts"),
			do("SetMachineGroups", "box", []string{"gpu", "<x>&"}, fact), do("SetMachineGroups", "rev", []string{}), do("SetMachineGroups", storeplayNobody, []string{"self"}), do("SetMachineGroups", "nobody", []string{"a"}, fact),
			do("SetOutpostIdentity", "box", "/home/me", "/srv/q", fact), do("SetOutpostIdentity", "box", "/home/me", "/srv/q", fact), do("SetOutpostIdentity", "box", "", "/srv/q", fact),
			do("SetOutpostIdentity", "box", "", "", fact), do("SetOutpostIdentity", "nobody", "h", "p", fact), do("SetOutpostIdentity", storeplayNobody, "h", "p"),
			do("SetOutpostProjectsDirectory", "rev", "/srv/r", fact), do("SetOutpostProjectsDirectory", "nobody", "/srv/r", fact), do("SetOutpostProjectsDirectory", storeplayNobody, "/srv/r"),
			do("SetOutpostPlatform", "box", "linux/amd64"), do("SetOutpostPlatform", "nobody", "linux/amd64"), do("SetOutpostPlatform", storeplayNobody, "darwin"),
			do("ListOutposts"), do("SelfMachine"),
			do("ClearOutpostPins", "rev", fact), do("ClearOutpostPins", "nobody", fact), do("ClearOutpostPins", storeplayNobody),
			do("PinOutpost", "rev", "", "hk2", "d-new", fact), do("PinOutpost", "box", "box", "hk3", "d-box"), do("PinOutpost", "nobody", "", "h", "d", fact), do("PinOutpost", storeplayNobody, "", "h", "d"),
			do("PinOutpost", "box", "", "hk4", "d-new", fact), do("ListOutposts"),
			do("DeleteOutpost", "box", fact), do("DeleteOutpost", "box", fact), do("DeleteOutpost", storeplayNobody), do("ListOutposts")),
		aScene(t, "an outpost pinned under a new id takes its references along", append(outposts, inHome(
			`INSERT INTO recent_locations (profile_id, host, path, last_seen, use_count) VALUES ('profile-work', 'box', '/srv', '2025-01-01T00:00:00Z', 1)`)...),
			do("PinOutpost", "box", "moved", "hk", "d-moved", fact), do("ListOutposts"), do("PinOutpost", "box", "again", "hk", "d"),
			do("PinOutpost", "moved", "rev", "hk", "d")),
		aScene(t, "what is in memory follows an outpost pinned under a new id", slices.Concat(aWorkProfile, inHome(
			fmt.Sprintf(`UPDATE desktops SET tree_json = '{"type":"tile","tile_id":"%s","tile_kind":"markdown","tile_params":"{\"host\":\"box\",\"path\":\"/srv/a.md\"}"}' WHERE id = 'named'`, layouttree.MarkdownTileID("box", "/srv/a.md"))),
			aCollection(1, "core/garden", "dispatches", "[]", "d-1", `{"machine":"box"}`, "d-2", `{"machine":"other"}`),
			aCollection(2, "core/garden", "beds", "[]", "b-1", `{"repo_paths":[{"path":"/srv","machine":"box"},{"path":"/srv","machine":"other"}]}`)),
			do("SetSettingChecked", "new_session_yolo_box", "true"), do("ProfileArrangementSeq", "profile-work"), do("Get", "three"),
			do("PinOutpost", "box", "moved", "hk", "d-moved"),
			do("GetSetting", "new_session_yolo_box"), do("GetSetting", "new_session_yolo_moved"), do("ProfileArrangementSeq", "profile-work"), do("Get", "three")),
		aScene(t, "a fenced home keeps its machines", nil, do("Home.Fence"), do("AddOutpost", "one", "me@one"), do("ListOutposts"),
			do("AddClient", made{"ID": "p", "Name": "n", "Kind": "sender", "CreatedAt": "2025-01-01T00:00:00Z", "ProfileID": aDefaultProfile}, "h"), do("HasPairedSenders")),
		aScene(t, "a fenced home takes no write of machines, senders, phones or updates", append(outposts, inHome(
			`INSERT INTO clients (id, profile_id, kind, name, token_hash, created_at) VALUES ('a', 'profile-work', 'sender', 'Ay', 'h-a', '2025-01-01T00:00:00Z')`,
			`INSERT INTO phone_pairings (device_id, profile_id, device_sign_pub, device_noise_pub, name, created_at, last_seen_at, push_paused, push_paused_until) VALUES ('d', 'profile-work', X'41', X'42', 'n', '2025-01-01T00:00:00Z', '', 1, '2025-01-01T00:00:00Z')`,
			`INSERT INTO phone_push_bells VALUES ('profile-work', '', 's', 'none', '2025-01-01T00:00:00Z')`,
			`INSERT INTO update_runs (id, install_kind, phase, created_at) VALUES ('u', 'app', 'p', '2025-01-01T00:00:00.000000000Z')`)...),
			do("Home.Fence"),
			do("SetMachineGroups", "box", []string{"a"}), do("PinOutpost", "box", "", "hk", "d", fact), do("SetOutpostIdentity", "box", "/h", "/p", fact), do("SetOutpostIdentity", "rev", "", "/srv/p", fact),
			do("SetOutpostProjectsDirectory", "box", "/p"), do("SetOutpostPlatform", "box", "linux/amd64"), do("SetOutpostPlatform", "nobody", "linux/amd64"), do("ClearOutpostPins", "rev"), do("DeleteOutpost", "box", fact),
			do("AddReverseMachine", "r2", "R", "hk", "d-2", fact), do("ListOutposts"),
			do("UsePairedSender", "h-a", "2025-02-01T00:00:00Z"), do("RevokeClient", aLaterProfile, "a", "sender", fact), do("RevokeClient", aLaterProfile, "nobody", "sender", fact), do("Clients", aLaterProfile, "sender"),
			do("AddPhonePairing", made{"PhoneID": "e", "ProfileID": aLaterProfile, "PhoneSignPub": "s", "PhoneNoisePub": "n", "Name": "e"}), do("SetPhonePairingAPI", "d", aLaterProfile, 3),
			do("PhonePushKey", "d", aLaterProfile, made{"ID": "i", "Key": "k"}), do("SetPhonePairingPushPrefs", "d", aLaterProfile, "all", false, "", fact), do("TouchPhonePairing", "d", aLaterProfile, "2025-02-01T00:00:00Z", fact),
			do("ActivePhonePairings", "2025-02-01T00:00:00Z"), do("PhonePairings"), do("RemovePhonePairing", "d", aLaterProfile, fact),
			do("SetPhonePushBell", made{"ProfileID": aLaterProfile, "SessionID": "t", "Level": "all"}), do("ClearPhonePushBell", aLaterProfile, "", "s"), do("LivePhonePushBells", aLaterProfile, "2025-02-01T00:00:00Z"),
			do("RecordSentPhonePush", made{"ID": "s:x", "ProfileID": aLaterProfile, "PhoneID": "d"}), do("DeleteSentPhonePush", "s:x", aLaterProfile, "d"), do("PruneSentPhonePushesBefore", 5),
			do("HoldPhonePush", made{"Fact": "f", "Subject": "s"}), do("ForgetHeldPhonePush", "f", "s"), do("ForgetHeldPhonePushes"),
			do("CreateUpdateRun", "v", "app", "p", "", "2025-01-01T00:00:00Z"), do("SetUpdateRunPhase", "u", "q"), do("SetUpdateRunTarget", "u", "2"), do("FinishUpdateRun", "u", "done", "ok", "2025-01-01T00:00:00Z"),
			do("SetUpdateRunOutpost", "u", made{"ID": "box", "Name": "box", "State": "done"}), do("AddUpdateRequest", made{"ID": "q", "ProfileID": aLaterProfile}, "pending", "", "2025-01-01T00:00:00Z"),
			do("AttachPendingUpdateRequests", "u"), do("DeclinePendingUpdateRequests", aLaterProfile), do("LatestUpdateRun"), do("PendingUpdateRequests"),
			do("Lift"), do("SetOutpostPlatform", "box", "linux/amd64"), do("LivePhonePushBells", aLaterProfile, "2025-02-01T00:00:00Z"), do("ActivePhonePairings", "2025-02-01T00:00:00Z")),
		aScene(t, "machine groups that are not all names", inHome(anOutpost, `UPDATE machines SET groups = '["a", 1]' WHERE transport != 'self'`, `UPDATE machines SET groups = '{"a": 1}' WHERE transport = 'self'`),
			do("ListOutposts"), do("SelfMachine")),
	}
}

const storeplayNobody = "00000000-0000-0000-0000-000000000000"

func senderScenes(t *testing.T) []scene {
	do := storeplay.Do
	sender := func(id, profile, name, created string) made {
		return made{"ID": id, "Name": name, "Kind": "sender", "CreatedAt": created, "ProfileID": profile}
	}
	mcp := func(id, profile, name, created string) made {
		client := sender(id, profile, name, created)
		client["Kind"] = "mcp"
		return client
	}
	fact := made{"name": "senders.changed", "subject": ""}
	return []scene{
		aScene(t, "paired senders of two profiles", inHome(aPhoneWork),
			do("HasPairedSenders"), do("Clients", aDefaultProfile, "sender"),
			do("AddClient", sender("b", aDefaultProfile, "Bee <1>", "2025-01-02T00:00:00Z"), "h-b", fact),
			do("AddClient", sender("a", aDefaultProfile, "Ay", "2025-01-02T00:00:00Z"), "h-a", fact),
			do("AddClient", sender("c", aDefaultProfile, "ay", "2025-01-01T00:00:00Z"), "h-c", fact),
			do("AddClient", sender("c", aLaterProfile, "Ay", "2025-01-01T00:00:00Z"), "h-c", fact),
			do("AddClient", sender("d", aLaterProfile, "Dee \"q\"", "2025-01-01T00:00:00Z"), "h-a", fact),
			do("AddClient", sender("a", aLaterProfile, "Other", "2025-01-01T00:00:00Z"), "h-z", fact),
			do("AddClient", sender("e", aDefaultProfile, "Bee <1>", "2025-01-01T00:00:00Z"), "h-e"),
			do("HasPairedSenders"), do("Clients", aDefaultProfile, "sender"), do("Clients", aLaterProfile, "sender"), do("Clients", "nobody", "sender"),
			do("ClientNameTaken", aDefaultProfile, "AY"), do("ClientNameTaken", aDefaultProfile, "nobody"), do("ClientNameTaken", "nobody", "Ay"),
			do("UsePairedSender", "h-a", "2025-02-01T10:11:12.5Z"), do("UsePairedSender", "h-c", ""), do("UsePairedSender", "h-none", "2025-02-01T10:11:12Z"),
			do("Clients", aDefaultProfile, "sender"), do("Clients", aLaterProfile, "sender"),
			do("RevokeClient", aLaterProfile, "a", "sender", fact), do("RevokeClient", aDefaultProfile, "bee <1>", "sender", fact), do("RevokeClient", aDefaultProfile, "a", "sender", fact),
			do("RevokeClient", aDefaultProfile, "a", "sender", fact), do("RevokeClient", aLaterProfile, "Ay", "sender"), do("Clients", aDefaultProfile, "sender"), do("Rows", "home.bus_events")),
		aScene(t, "clients of two kinds", inHome(aPhoneWork),
			do("AddClient", sender("s", aDefaultProfile, "Send", "2025-01-01T00:00:00Z"), "h-s", fact),
			do("AddClient", mcp("m", aDefaultProfile, "Dots", "2025-01-02T00:00:00Z"), "h-m", fact),
			do("AddClient", mcp("n", aDefaultProfile, "send", "2025-01-02T00:00:00Z"), "h-n", fact),
			do("AddClient", mcp("o", aLaterProfile, "Dots", "2025-01-02T00:00:00Z"), "h-o", fact),
			do("Clients", aDefaultProfile, ""), do("Clients", aDefaultProfile, "mcp"), do("Clients", aDefaultProfile, "sender"), do("HasPairedSenders"),
			do("UsePairedSender", "h-m", "2025-02-01T00:00:00Z"), do("UseClient", "h-s", "mcp", "2025-02-01T00:00:00Z"), do("UseClient", "h-m", "mcp", "2025-02-01T00:00:00Z"),
			do("UseClient", "h-m", "mcp", "2025-02-01T00:00:59Z"), do("UseClient", "h-m", "mcp", "2025-02-01T00:01:00Z"), do("UseClient", "h-none", "mcp", "2025-02-01T00:00:00Z"),
			do("ClientTokenLive", "h-m", "mcp"), do("ClientTokenLive", "h-m", "sender"), do("ClientName", "m"), do("ClientName", "nobody"),
			do("RevokeClient", aDefaultProfile, "m", "sender", fact), do("RevokeClient", aLaterProfile, "m", "mcp", fact), do("RevokeClient", aDefaultProfile, "dots", "mcp", fact), do("RevokeClient", aDefaultProfile, "m", "", fact),
			do("ClientTokenLive", "h-m", "mcp"), do("UseClient", "h-m", "mcp", "2025-02-02T00:00:00Z"), do("ClientName", "m"), do("ClientNameTaken", aDefaultProfile, "Dots"),
			do("AddClient", mcp("p", aDefaultProfile, "Dots", "2025-01-03T00:00:00Z"), "h-m", fact),
			do("RevokeAllClients", aDefaultProfile, "mcp", fact), do("RevokeAllClients", aDefaultProfile, "mcp", fact), do("Clients", aDefaultProfile, ""), do("RevokeAllClients", aDefaultProfile, "", fact),
			do("DeleteClient", aDefaultProfile, "o", fact), do("DeleteClient", aLaterProfile, "o", fact), do("ClientName", "o"), do("HasPairedSenders"), do("Rows", "home.bus_events")),
	}
}

func phoneScenes(t *testing.T) []scene {
	do := storeplay.Do
	fact := made{"name": "phones.changed", "subject": "p"}
	paired := func(phone, profile, name, created string) made {
		out := made{"PhoneID": phone, "ProfileID": profile, "PhoneSignPub": "sign-" + phone, "PhoneNoisePub": "noise-" + phone, "Name": name}
		if created != "" {
			out["CreatedAt"] = created
		}
		return out
	}
	key := func(id string) made { return made{"ID": "id-" + id, "Key": "key-" + id} }
	bell := func(profile, device, session, level, until string) made {
		out := made{"ProfileID": profile, "DeviceID": device, "SessionID": session, "Level": level}
		if until != "" {
			out["Until"] = until
		}
		return out
	}
	sent := func(id, profile, session, phone string, at int, reply bool) made {
		return made{"ID": id, "ProfileID": profile, "SessionID": session, "PhoneID": phone, "SentAtMs": at, "InlineReply": reply}
	}
	held := func(fact, subject, episode, opened, since string) made {
		out := made{"Fact": fact, "Subject": subject, "Kind": "kind <1>", "Episode": episode}
		if opened != "" {
			out["TurnOpenedAt"] = opened
		}
		if since != "" {
			out["StateSince"] = since
		}
		return out
	}
	early, later, last := "2025-01-01T00:00:00Z", "2025-01-01T00:30:00.25Z", "2025-01-01T01:00:00Z"
	all, attention, none := "all", "attention", "none"
	return []scene{
		aScene(t, "phones of two profiles", inHome(aPhoneWork),
			do("PhonePairings"), do("AddPhonePairing", paired("b", aDefaultProfile, "iPad <1>", later)), do("AddPhonePairing", paired("a", aDefaultProfile, "iPhone", early)),
			do("AddPhonePairing", paired("a", aLaterProfile, "iPhone", early)), do("AddPhonePairing", paired("z", aLaterProfile, "no time", "")), do("AddPhonePairing", paired("x", "nobody", "n", early)),
			do("PhonePairings"), do("PhonePairingsForProfile", aDefaultProfile), do("PhonePairingsForProfile", aLaterProfile), do("PhonePairingsForProfile", ""), do("PhonePairingsForProfile", "nobody"),
			do("PhonePushKey", "a", aDefaultProfile, key("1")), do("PhonePushKey", "a", aDefaultProfile, key("2")), do("PhonePushKey", "nobody", aDefaultProfile, key("3")),
			do("SetPhonePairingAPI", "a", aDefaultProfile, 7), do("SetPhonePairingAPI", "nobody", aDefaultProfile, 7),
			do("SetPhonePairingPushPrefs", "a", aDefaultProfile, attention, true, later, fact), do("SetPhonePairingPushPrefs", "b", aDefaultProfile, none, true, "", fact),
			do("SetPhonePairingPushPrefs", "a", aLaterProfile, all, false, later, fact), do("SetPhonePairingPushPrefs", "nobody", aDefaultProfile, all, false, "", fact),
			do("SetPhonePairingPushPrefs", "a", aDefaultProfile, "loud <1>", false, "", fact),
			do("ActivePhonePairings", early), do("ActivePhonePairings", ""), do("ActivePhonePairingsForProfile", "", last), do("ActivePhonePairingsForProfile", aLaterProfile, last),
			do("PhonePairings"), do("ActivePhonePairingsForProfile", aDefaultProfile, later), do("PhonePairings"),
			do("SetPhonePairingPushPrefs", "a", aDefaultProfile, all, true, early), do("ActivePhonePairings", last), do("PhonePairings"),
			do("TouchPhonePairing", "a", aDefaultProfile, last, fact), do("TouchPhonePairing", "nobody", aDefaultProfile, later, fact), do("TouchPhonePairing", "b", aDefaultProfile, "", fact),
			do("AddPhonePairing", paired("a", aDefaultProfile, "iPhone again", last)), do("PhonePairingsForProfile", aDefaultProfile), do("Rows", "home.bus_events")),
		aScene(t, "damaged phones", inHome(aPhoneWork,
			`INSERT INTO phone_pairings (device_id, profile_id, device_sign_pub, device_noise_pub, name, created_at, last_seen_at, push_default, push_paused, push_paused_until, push_key_id)
				VALUES ('d', 'profile-work', X'41', X'42', 'n', 'x', '', 'loud', 1, 'soon', X'43'), ('e', 'profile-work', X'41', X'42', 'n', '2025-01-01T02:00:00+02:00', '2025-01-01T00:00:00Z', 'none', 0, 'soon', NULL)`),
			do("PhonePairings"), do("PhonePairingsForProfile", aLaterProfile), do("ActivePhonePairingsForProfile", aDefaultProfile, early), do("ActivePhonePairings", early), do("PhonePairings")),
		aScene(t, "bells", inHome(aPhoneWork),
			do("SetPhonePushBell", bell(aDefaultProfile, "", "s-1", attention, "")), do("SetPhonePushBell", bell(aDefaultProfile, "a", "s-1", none, later)),
			do("SetPhonePushBell", bell(aDefaultProfile, "b", "s-1", all, last)), do("SetPhonePushBell", bell(aDefaultProfile, "", "s-2", none, early)),
			do("SetPhonePushBell", bell(aLaterProfile, "a", "s-3", none, "")), do("SetPhonePushBell", bell(aLaterProfile, "", "s-3", attention, "")),
			do("SetPhonePushBell", bell(aLaterProfile, "", "s-1", all, "")),
			do("SetPhonePushBell", bell(aDefaultProfile, "", "s-1", "loud", "")), do("SetPhonePushBell", bell("", "", "s-1", all, "")), do("SetPhonePushBell", bell(aDefaultProfile, "", "", all, "")),
			do("LivePhonePushBells", aDefaultProfile, early), do("LivePhonePushBells", aDefaultProfile, later), do("LiveSessionPhonePushBells", aDefaultProfile, "s-1", last),
			do("LiveSessionPhonePushBells", aLaterProfile, "s-3", last), do("LivePhonePushBells", "nobody", early), do("LiveAllPhonesSessionBells", early),
			do("SetPhonePushBell", bell(aDefaultProfile, "", "s-1", none, later)), do("LiveAllPhonesSessionBells", last), do("LivePhonePushBells", aDefaultProfile, ""),
			do("ClearPhonePushBell", aLaterProfile, "a", "s-3"), do("ClearPhonePushBell", aLaterProfile, "a", "s-3"), do("ClearPhonePushBell", aDefaultProfile, "", "nobody")),
		aScene(t, "a damaged bell", inHome(`INSERT INTO phone_push_bells VALUES ('profile-work', '', 's', 'loud', 'soon'), ('profile-work', 'a', 's', 'loud', '')`),
			do("LiveSessionPhonePushBells", aLaterProfile, "s", early), do("Rows", "home.phone_push_bells")),
		aScene(t, "what was sent to phones", inHome(aPhoneWork),
			do("AddPhonePairing", paired("a", aDefaultProfile, "iPhone", early)), do("SetPhonePushBell", bell(aDefaultProfile, "a", "s-1", none, "")), do("SetPhonePushBell", bell(aLaterProfile, "a", "s-1", none, "")),
			do("RecordSentPhonePush", sent("s:one", aDefaultProfile, "one", "a", 1000, false)), do("RecordSentPhonePush", sent("s:one", aDefaultProfile, "one", "b", 1000, true)),
			do("RecordSentPhonePush", sent("a:ask", aDefaultProfile, "one", "a", 1500, false)), do("RecordSentPhonePush", sent("s:two", aLaterProfile, "two", "a", 2000, false)),
			do("RecordSentPhonePush", sent("s:stale", aDefaultProfile, "stale", "b", 500, false)), do("RecordSentPhonePush", sent("s;no", aDefaultProfile, "x", "b", 3000, false)),
			do("RecordSentPhonePush", sent("s:one", aDefaultProfile, "one <2>", "a", 1200, true)),
			do("SentPhonePushesForID", "s:one"), do("SentPhonePushesForID", "nobody"), do("SentSessionPhonePushes"),
			do("PruneSentPhonePushesBefore", 1000), do("SentSessionPhonePushes"),
			do("RemovePhonePairing", "a", aDefaultProfile, fact), do("RemovePhonePairing", "a", aDefaultProfile, fact), do("RemovePhonePairing", "b", aDefaultProfile),
			do("SentPhonePushesForID", "s:one"), do("SentPhonePushesForID", "s:two"),
			do("DeleteSentPhonePush", "s:one", aDefaultProfile, "b"), do("DeleteSentPhonePush", "s:one", aDefaultProfile, "b"), do("SentPhonePushesForID", "s:one")),
		aScene(t, "held pushes", nil,
			do("HeldPhonePushes"), do("HoldPhonePush", held("state", "s-1", "e-1", early, later)), do("HoldPhonePush", held("ask", "a-1", "", "", "")),
			do("HoldPhonePush", held("state", "s-2", "e-2", "2025-01-01T02:00:00.5+02:00", "")), do("HoldPhonePush", held("state", "s-1", "e-3", "", early)), do("HeldPhonePushes"),
			do("ForgetHeldPhonePush", "state", "s-2"), do("ForgetHeldPhonePush", "state", "s-2"), do("HeldPhonePushes"), do("ForgetHeldPhonePushes"), do("HeldPhonePushes")),
		aScene(t, "a damaged held push", inHome(`INSERT INTO held_phone_pushes VALUES ('f', 's', 'k', '', 'soon', '')`), do("HeldPhonePushes")),
	}
}

func secretScenes(t *testing.T) []scene {
	do := storeplay.Do
	key, other := setting.BroutSecrets.Key, setting.AttnxOpenAIKey.Key
	return []scene{
		aScene(t, "secrets without a keychain", inHome(`INSERT INTO outpost_outbox (host, tbl, key) VALUES ('box', 'settings', 'x')`, anOutpost),
			do("KeychainDaemonID"), do("Secret", key), do("SetSecret", key, ""), do("SetSecret", key, "s <1>&"), do("GetSetting", key), do("Secret", key),
			do("SetSecret", other, "o"), do("SetSecret", key, "again"), do("Secret", key), do("Secret", other), do("Secret", "nothing"),
			do("SetSecret", key, ""), do("Secret", key), do("GetSetting", key), do("Rows", "home.outpost_outbox")),
		aScene(t, "secrets while the home is fenced", nil,
			do("SetSecret", key, "kept"), do("Home.Fence"), do("SetSecret", key, "new"), do("SetSecret", key, ""), do("Secret", key), do("Lift"), do("SetSecret", key, "new"), do("Secret", key)),
		aScene(t, "secrets in a keychain that is not there", nil,
			do("SetSettingChecked", key, setting.SecretInKeychain), do("Secret", key), do("SetSecret", key, ""), do("SetSecret", key, "v"),
			do("GetSetting", key), do("SetSettingChecked", key, setting.SecretInDatabase), do("Secret", key)),
	}
}

func updateScenes(t *testing.T) []scene {
	do := storeplay.Do
	early, later := "2025-01-01T00:00:00Z", "2025-01-01T00:30:00.000000001Z"
	outpost := func(id, name, role, state string) made {
		return made{"ID": id, "Name": name, "Role": role, "State": state, "Detail": "d <" + id + ">", "Build": "b", "Reason": "r", "Action": "a"}
	}
	request := func(id, profile, requester string) made {
		return made{"ID": id, "ProfileID": profile, "Requester": requester, "Reason": "why <" + id + ">", "NotificationID": "n-" + id}
	}
	return []scene{
		aScene(t, "an update and who asked for it", nil,
			do("LatestUpdateRun"), do("PendingUpdateRequests"),
			do("AddUpdateRequest", request("r-2", aDefaultProfile, "s-b"), "pending", "", later), do("AddUpdateRequest", request("r-1", aDefaultProfile, "s-a"), "pending", "", early),
			do("AddUpdateRequest", request("r-3", aLaterProfile, "s-a"), "pending", "", early), do("AddUpdateRequest", request("r-4", aLaterProfile, ""), "pending", "", early),
			do("AddUpdateRequest", request("r-5", aLaterProfile, "s-c"), "declined", "", early), do("AddUpdateRequest", request("r-1", aDefaultProfile, "again"), "pending", "", early),
			do("PendingUpdateRequests"), do("DeclinePendingUpdateRequests", "nobody"), do("DeclinePendingUpdateRequests", aDefaultProfile), do("PendingUpdateRequests"),
			do("CreateUpdateRun", "u-1", "app", "checking", "/log <1>", early), do("CreateUpdateRun", "u-1", "app", "checking", "/log", early),
			do("LatestUpdateRun"), do("AttachPendingUpdateRequests", "u-1"), do("PendingUpdateRequests"),
			do("SetUpdateRunPhase", "u-1", "building"), do("SetUpdateRunPhase", "nobody", "building"), do("SetUpdateRunTarget", "u-1", "1.2.3"), do("SetUpdateRunTarget", "nobody", "1"),
			do("SetUpdateRunOutpost", "u-1", outpost("o-3", "c", "", "staging")), do("SetUpdateRunOutpost", "u-1", outpost("o-2", "b", "outpost", "staged")),
			do("SetUpdateRunOutpost", "u-1", outpost("o-1", "b", "outpost", "done")), do("SetUpdateRunOutpost", "u-1", outpost("app", "z", "app_machine", "staged")),
			do("SetUpdateRunOutpost", "u-1", outpost("home", "y", "home", "switching")), do("SetUpdateRunOutpost", "u-1", outpost("o-2", "a", "", "failed")),
			do("LatestUpdateRun"), do("FinishUpdateRun", "u-1", "done", "ok", later), do("FinishUpdateRun", "nobody", "done", "ok", later), do("LatestUpdateRun"),
			do("CreateUpdateRun", "u-0", "source", "checking", "", later), do("LatestUpdateRun"), do("CreateUpdateRun", "u-9", "source", "checking", "", later), do("LatestUpdateRun")),
		aScene(t, "a run with damaged times", inHome(`INSERT INTO update_runs (id, install_kind, phase, created_at, finished_at) VALUES ('u', 'app', 'p', '2025-01-01T00:00:00Z', 'soon')`),
			do("LatestUpdateRun")),
		aScene(t, "what another program said that is not text", inHome(
			`INSERT INTO update_runs (id, install_kind, phase, created_at) VALUES ('u', 'app', 'p', '2025-01-01T00:00:00Z')`,
			`INSERT INTO update_run_outposts (run_id, outpost_id, name, state, detail, reason) VALUES ('u', 'o', 'box', 'failed', CAST(x'737368ff' AS TEXT), CAST(x'67697420e280' AS TEXT))`),
			do("LatestUpdateRun")),
	}
}
