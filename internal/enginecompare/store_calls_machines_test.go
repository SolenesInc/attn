package enginecompare_test

import (
	"maps"

	attnsetting "github.com/victorarias/attn/internal/setting"
	"github.com/victorarias/attn/internal/storeplay"
)

func (p picker) outpost() string {
	return p.one("box", "box", "rev", "seeded", "seeded", "nobody", "", "00000000-0000-0000-0000-000000000000")
}

func (p picker) phone() string { return p.one("phone-a", "phone-a", "phone-b", "nobody") }

func (p picker) pushLevel() string { return p.one("all", "attention", "none", "none", "loud") }

func (p picker) sender() string { return p.one("sender-a", "sender-b", "sender-c") }

func (p picker) senderName() string { return p.one("Bee", "bee", "Ay <1>", "") }

func (p picker) clientKind() string { return p.one("", "sender", "mcp") }

func (p picker) token() string { return p.one("hash-a", "hash-b", "hash-c") }

func (p picker) secretKey() string {
	return p.one(attnsetting.BroutSecrets.Key, attnsetting.AttnxOpenAIKey.Key, "nothing")
}

func (p picker) runOfMachines() string { return p.one("run-1", "run-2", "run-3", "nobody") }

func (p picker) timed(out map[string]any, field string) map[string]any {
	if at := p.moment(); at != "" {
		out[field] = at
	}
	return out
}

func init() {
	maps.Copy(madeUpCalls, map[string]func(p picker) []any{
		"WireHost":     func(p picker) []any { return []any{p.outpost()} },
		"StoredHost":   func(p picker) []any { return []any{[]any{nil, "", "box"}[p.Intn(3)]} },
		"SelfMachine":  nothing,
		"ListOutposts": nothing,
		"AddOutpost": func(p picker) []any {
			return append([]any{p.text(), p.one("me@box", "")}, p.some(1, func() any { return nil })...)
		},
		"AddReverseMachine": func(p picker) []any {
			return append([]any{p.one("rev", "rev2", "box"), p.text(), p.one("hk", ""), p.one("d-1", "d-2", "d-3")}, p.facts()...)
		},
		"SetMachineGroups": func(p picker) []any {
			return append([]any{p.outpost(), p.some(3, func() any { return p.text() })}, p.facts()...)
		},
		"PinOutpost": func(p picker) []any {
			id := p.outpost()
			return append([]any{id, p.one("", id, "moved-1", "moved-2"), p.one("hk", "hk2"), p.one("d-1", "d-2", "d-3", "d-4")}, p.facts()...)
		},
		"SetOutpostIdentity": func(p picker) []any {
			return append([]any{p.outpost(), p.one("", "/home/a", "/home/b"), p.one("", "/srv/p")}, p.facts()...)
		},
		"SetOutpostProjectsDirectory": func(p picker) []any { return append([]any{p.outpost(), p.one("", "/srv/p")}, p.facts()...) },
		"SetOutpostPlatform":          func(p picker) []any { return []any{p.outpost(), p.one("linux/amd64", "")} },
		"ClearOutpostPins":            func(p picker) []any { return append([]any{p.outpost()}, p.facts()...) },
		"DeleteOutpost":               func(p picker) []any { return append([]any{p.outpost()}, p.facts()...) },

		"Clients": func(p picker) []any { return []any{p.profile(), p.clientKind()} },
		"AddClient": func(p picker) []any {
			client := map[string]any{"ID": p.sender(), "Name": p.senderName(), "Kind": p.one("sender", "mcp"), "CreatedAt": p.one("2025-01-01T00:00:00Z", "2025-01-02T00:00:00Z"), "ProfileID": p.profile()}
			return append([]any{client, p.token()}, p.facts()...)
		},
		"ClientNameTaken": func(p picker) []any { return []any{p.profile(), p.senderName()} },
		"UsePairedSender": func(p picker) []any { return []any{p.token(), p.moment()} },
		"RevokeClient": func(p picker) []any {
			return append([]any{p.profile(), p.one(p.sender(), p.senderName()), p.clientKind()}, p.facts()...)
		},
		"RevokeAllClients": func(p picker) []any { return append([]any{p.profile(), p.clientKind()}, p.facts()...) },
		"DeleteClient":     func(p picker) []any { return append([]any{p.profile(), p.sender()}, p.facts()...) },
		"UseClient":        func(p picker) []any { return []any{p.token(), p.one("sender", "mcp"), p.moment()} },
		"ClientName":       func(p picker) []any { return []any{p.sender()} },
		"ClientTokenLive":  func(p picker) []any { return []any{p.token(), p.one("sender", "mcp")} },
		"HasPairedSenders": nothing,

		"PhonePairings":                 nothing,
		"ActivePhonePairings":           func(p picker) []any { return []any{p.moment()} },
		"PhonePairingsForProfile":       func(p picker) []any { return []any{p.one(p.profile(), "")} },
		"ActivePhonePairingsForProfile": func(p picker) []any { return []any{p.one(p.profile(), ""), p.moment()} },
		"SetPhonePairingPushPrefs": func(p picker) []any {
			return append([]any{p.phone(), p.profile(), p.pushLevel(), p.flip(), p.moment()}, p.facts()...)
		},
		"AddPhonePairing": func(p picker) []any {
			return []any{p.timed(map[string]any{"PhoneID": p.phone(), "ProfileID": p.profile(), "PhoneSignPub": "sign", "PhoneNoisePub": "noise", "Name": p.text()}, "CreatedAt")}
		},
		"SetPhonePairingAPI": func(p picker) []any { return []any{p.phone(), p.profile(), p.Intn(9)} },
		"PhonePushKey": func(p picker) []any {
			return []any{p.phone(), p.profile(), map[string]any{"ID": p.one("id-1", "id-2"), "Key": p.one("key-1", "key-2")}}
		},
		"TouchPhonePairing":  func(p picker) []any { return append([]any{p.phone(), p.profile(), p.moment()}, p.facts()...) },
		"RemovePhonePairing": func(p picker) []any { return append([]any{p.phone(), p.profile()}, p.facts()...) },

		"SetPhonePushBell": func(p picker) []any {
			bell := map[string]any{"ProfileID": p.one(p.profile(), ""), "DeviceID": p.one("", p.phone()), "SessionID": p.session(), "Level": p.pushLevel()}
			return []any{p.timed(bell, "Until")}
		},
		"ClearPhonePushBell":        func(p picker) []any { return []any{p.profile(), p.one("", p.phone()), p.session()} },
		"LivePhonePushBells":        func(p picker) []any { return []any{p.profile(), p.moment()} },
		"LiveSessionPhonePushBells": func(p picker) []any { return []any{p.profile(), p.session(), p.moment()} },
		"LiveAllPhonesSessionBells": func(p picker) []any { return []any{p.moment()} },

		"RecordSentPhonePush": func(p picker) []any {
			return []any{map[string]any{"ID": p.one("s:here", "s:there", "a:ask", "s;no"), "ProfileID": p.profile(), "SessionID": p.session(), "PhoneID": p.phone(), "SentAtMs": p.Intn(2000), "InlineReply": p.flip()}}
		},
		"SentPhonePushesForID":   func(p picker) []any { return []any{p.one("s:here", "s:there", "a:ask", "nothing")} },
		"SentSessionPhonePushes": nothing,
		"DeleteSentPhonePush": func(p picker) []any {
			return []any{p.one("s:here", "s:there", "a:ask"), p.profile(), p.phone()}
		},
		"PruneSentPhonePushesBefore": func(p picker) []any { return []any{p.Intn(500)} },

		"HeldPhonePushes": nothing,
		"HoldPhonePush": func(p picker) []any {
			held := map[string]any{"Fact": p.one("state", "ask"), "Subject": p.session(), "Kind": p.text(), "Episode": p.text()}
			return []any{p.timed(p.timed(held, "TurnOpenedAt"), "StateSince")}
		},
		"ForgetHeldPhonePush":   func(p picker) []any { return []any{p.one("state", "ask"), p.session()} },
		"ForgetHeldPhonePushes": nothing,

		"Secret":           func(p picker) []any { return []any{p.secretKey()} },
		"SetSecret":        func(p picker) []any { return []any{p.secretKey(), p.text()} },
		"KeychainDaemonID": nothing,

		"CreateUpdateRun": func(p picker) []any {
			return []any{p.runOfMachines(), p.one("app", "source"), p.one("checking", "building"), p.text(), p.moment()}
		},
		"SetUpdateRunPhase":  func(p picker) []any { return []any{p.runOfMachines(), p.one("building", "done")} },
		"SetUpdateRunTarget": func(p picker) []any { return []any{p.runOfMachines(), p.text()} },
		"FinishUpdateRun":    func(p picker) []any { return []any{p.runOfMachines(), "done", p.one("ok", "failed"), p.moment()} },
		"LatestUpdateRun":    nothing,
		"SetUpdateRunOutpost": func(p picker) []any {
			return []any{p.runOfMachines(), map[string]any{"ID": p.outpost(), "Name": p.one("a", "b"), "Role": p.one("", "home", "app_machine", "outpost"), "State": p.one("staging", "done"), "Detail": p.text(), "Build": p.text(), "Reason": p.text(), "Action": p.text()}}
		},
		"AddUpdateRequest": func(p picker) []any {
			request := map[string]any{"ID": p.one("q-1", "q-2", "q-3", "q-4", "q-5", "q-6"), "ProfileID": p.profile(), "Requester": p.one("", "s-a", "s-b"), "Reason": p.text(), "NotificationID": p.text()}
			return []any{request, p.one("pending", "pending", "declined"), p.one("", p.runOfMachines()), p.moment()}
		},
		"PendingUpdateRequests":        nothing,
		"AttachPendingUpdateRequests":  func(p picker) []any { return []any{p.runOfMachines()} },
		"DeclinePendingUpdateRequests": func(p picker) []any { return []any{p.profile()} },
	})
	madeUpStoreSeeds = append(madeUpStoreSeeds, []storeplay.Seed{
		{File: "home", SQL: `INSERT INTO machines (id, name, transport, host_key, daemon_id, added_at, groups) VALUES ('seeded', 'Seeded <1>', 'reverse', 'hk', 'd-seeded', '2025-01-02T00:00:00Z', '["a"]')`},
		{File: "home", SQL: `INSERT INTO recent_locations (host, path, last_seen) VALUES ('box', '/a', '2025-01-01T00:00:00Z')`},
		{File: "home", SQL: `INSERT INTO clients (id, profile_id, kind, name, token_hash, created_at) VALUES ('sender-a', 'profile-work', 'sender', 'Ay <1>', 'hash-a', '2025-01-01T00:00:00Z')`},
		{File: "home", SQL: `INSERT INTO phone_pairings (device_id, profile_id, device_sign_pub, device_noise_pub, name, created_at, last_seen_at, push_paused, push_paused_until) VALUES ('phone-a', 'profile-work', X'41', X'42', 'n', '2025-01-01T00:00:00Z', 'x', 1, '2025-01-01T00:00:50Z')`},
		{File: "home", SQL: `INSERT INTO phone_push_bells VALUES ('profile-work', '', 'there', 'loud', 'soon')`},
		{File: "home", SQL: `INSERT INTO update_runs (id, install_kind, phase, created_at) VALUES ('run-1', 'app', 'p', '2025-01-01T00:00:00.000000000Z')`},
	}...)
}
