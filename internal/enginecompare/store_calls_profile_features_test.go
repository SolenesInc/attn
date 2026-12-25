package enginecompare_test

import (
	"fmt"
	"maps"

	"github.com/victorarias/attn/internal/storeplay"
)

func (p picker) featureProfile() string {
	return p.one(defaultProfile, defaultProfile, defaultProfile, "profile-work", "profile-work", "profile-work", " profile-work ", "nobody", "")
}

func (p picker) featurePhone() string {
	return p.one("phone-a", "phone-b", "phone-mine", "phone-mine", "nobody")
}

func (p picker) featureAsk() string {
	if p.flip() {
		return p.askID()
	}
	return fmt.Sprintf("fa-%d", p.Intn(40))
}

func (p picker) featureRule() string {
	if p.flip() {
		return p.one("rule", "nothing", "r-1", "r-2")
	}
	return fmt.Sprintf("fr-%d", p.Intn(40))
}

func (p picker) featureDelegation() string {
	if p.flip() {
		return p.one(p.delegationRequest(), p.operation())
	}
	return fmt.Sprintf("fd-%d", p.Intn(40))
}

func featureRows() []storeplay.Seed {
	const at = "2025-01-01T00:00:00.000000000Z"
	seeds := []storeplay.Seed{}
	home := func(format string, args ...any) {
		seeds = append(seeds, storeplay.Seed{File: "home", SQL: fmt.Sprintf(format, args...)})
	}
	for n := range 40 {
		profile, session := defaultProfile, "here"
		if n%2 == 1 {
			profile, session = "profile-work", "there"
		}
		home(`INSERT INTO asks (id, session_id, address, subject, markdown, base_dir, host, created_at) VALUES ('fa-%d', '%s', 'session:there', 's', 'm', '/srv', 'box', '%s')`, n, session, at)
		home(`INSERT INTO approval_rules VALUES ('fr-%d', '%s', 'Bash', 'ls %d', 'always', '%s', '%s')`, n, profile, n, session, at)
		home(`INSERT INTO delegation_operations (request_id, operation_id, request_json, state, progress, session_id, created_at, updated_at) VALUES ('fd-%d', 'fo-%d', '{}', 'completed', 'done', '%s', '%s', '%s')`, n, n, session, at, at)
	}
	home(`INSERT INTO phone_pairings (device_id, profile_id, device_sign_pub, device_noise_pub, name, created_at, last_seen_at) VALUES ('phone-mine', '%s', x'73', x'6e', 'mine', '%s', ''), ('phone-mine', 'profile-work', x'73', x'6e', 'shared', '%s', '')`, defaultProfile, at, at)
	home(`INSERT INTO seed_waits (seed_id, profile_id, tender, note, deadline, set_at, set_by, ended) VALUES ('fw-1', '%s', 'session:here', '', 0, '', '', '')`, defaultProfile)
	return seeds
}

func forProfile(args func(p picker) []any) func(p picker) []any {
	return func(p picker) []any { return append([]any{p.featureProfile()}, args(p)...) }
}

func init() {
	madeUpStoreSeeds = append(madeUpStoreSeeds, featureRows()...)

	definition := func(p picker) []any { return []any{p.definition()} }
	run := func(p picker) []any { return []any{p.made("run-")} }
	ask := func(p picker) []any { return []any{p.featureAsk()} }
	at2 := func(p picker) []any { return []any{p.moment()} }
	calls := map[string]func(p picker) []any{
		"GetAsk":       ask,
		"GetOpenAsk":   ask,
		"OpenAsksFrom": func(p picker) []any { return []any{p.asker()} },
		"ReplyToAsk": func(p picker) []any {
			return append([]any{p.featureAsk(), p.askReply(), p.maybeItem(), p.at()}, p.facts()...)
		},
		"ReplyToAskWithNote": func(p picker) []any {
			write, fact := p.askNote()
			return append([]any{p.featureAsk(), p.askReply(), p.maybeItem(), write, fact, p.some(2, func() any { return p.event() }), p.at()}, p.some(2, func() any { return p.event() })...)
		},
		"CloseAsk": func(p picker) []any { return append([]any{p.featureAsk()}, p.facts()...) },
		"AmendAsk": func(p picker) []any {
			return append([]any{p.featureAsk(), map[string]any{"Markdown": p.text(), "AmendedAt": p.at(), "References": p.references()}}, p.facts()...)
		},
		"OpenWaitsTendedBy": func(p picker) []any { return []any{p.one("session:here", "session:there", "member:mary")} },

		"ListAutomationDefinitions":               nothing,
		"GetAutomationDefinition":                 definition,
		"GetAutomationDefinitionIncludingDeleted": definition,
		"UpsertAutomationDefinitionWithLaunch": func(p picker) []any {
			return []any{p.Intn(9), p.one("Named", "Other"), p.automationSpec(), p.at(), p.launchOfAutomations(), p.flip(), p.one("", "automation.changed")}
		},
		"SetAutomationEnabled":                 func(p picker) []any { return append([]any{p.definition(), p.flip(), p.at()}, p.facts()...) },
		"ListAutomationRunsWithOccurrenceKeys": func(p picker) []any { return []any{p.definition(), p.Intn(5) - 1} },
		"GetAutomationRun":                     run,
		"GetAutomationProvenanceRecord":        run,
		"GetAutomationGuardCheck":              definition,
		"GetAutomationScheduleCursor":          definition,

		"CreateCrewMember":   func(p picker) []any { return []any{p.identity()} },
		"RecordCommandUsage": func(p picker) []any { return []any{p.one("a", "b", "c <1>", " ")} },
		"GetCommandUsage":    nothing,
		"ModelCalls": func(p picker) []any {
			filter := map[string]any{"Sender": p.one("", "", "module", "OTHER"), "Task": p.one("", "name"), "Limit": p.Intn(5) - 1}
			if p.flip() {
				filter["Since"] = p.one("2025-01-02T00:00:00Z", "2025-01-03T00:00:00.5009Z")
			}
			return []any{filter}
		},
		"TaskCosts":     func(p picker) []any { return []any{p.one("", "2025-01-02T00:00:00Z", "2025-01-03T00:00:00.5Z")} },
		"NoticeRunCost": func(p picker) []any { return []any{p.at()} },
		"AnalyticsRecords": func(p picker) []any {
			return []any{p.one("", "", "bus", "vent", "app"), p.Intn(3) * p.Intn(60), p.Intn(8)}
		},
		"DeclinePendingUpdateRequests": nothing,
		"ModuleCommandRun":             func(p picker) []any { return []any{p.one("run-1", "run-2", "run-3", "nothing")} },

		"PhonePairings":       nothing,
		"ActivePhonePairings": at2,
		"SetPhonePairingPushPrefs": func(p picker) []any {
			return append([]any{p.featurePhone(), p.pushLevel(), p.flip(), p.moment()}, p.facts()...)
		},
		"RemovePhonePairing": func(p picker) []any { return append([]any{p.featurePhone()}, p.facts()...) },
		"SetPhonePushBell": func(p picker) []any {
			bell := map[string]any{"ProfileID": p.profile(), "DeviceID": p.one("", p.featurePhone()), "SessionID": p.session(), "Level": p.pushLevel()}
			return []any{p.timed(bell, "Until")}
		},
		"ClearPhonePushBell":        func(p picker) []any { return []any{p.one("", p.featurePhone()), p.session()} },
		"LivePhonePushBells":        at2,
		"LiveSessionPhonePushBells": func(p picker) []any { return []any{p.session(), p.moment()} },
		"Clients":                   func(p picker) []any { return []any{p.clientKind()} },
		"AddClient": func(p picker) []any {
			client := map[string]any{"ID": p.sender(), "Name": p.senderName(), "Kind": p.one("sender", "mcp"), "CreatedAt": p.one("2025-01-01T00:00:00Z", "2025-01-02T00:00:00Z"), "ProfileID": p.profile()}
			return append([]any{client, p.token()}, p.facts()...)
		},
		"ClientNameTaken": func(p picker) []any { return []any{p.senderName()} },
		"RevokeClient": func(p picker) []any {
			return append([]any{p.one(p.sender(), p.senderName()), p.clientKind()}, p.facts()...)
		},
		"RevokeAllClients": func(p picker) []any { return append([]any{p.clientKind()}, p.facts()...) },
		"DeleteClient":     func(p picker) []any { return append([]any{p.sender()}, p.facts()...) },

		"Bots":   nothing,
		"SetBot": picker.botChange,
		"RevertBot": func(p picker) []any {
			return append([]any{p.botID(), p.one("instructions", "description"), p.Intn(4) * p.Intn(2), p.one("user", "")}, p.ventFacts("bot.changed")...)
		},
		"BotVersions": func(p picker) []any { return []any{p.botID()} },

		"ListNotifications":           nothing,
		"UnreadNotificationCount":     nothing,
		"UnreadCriticalNotifications": nothing,
		"MarkNotificationRead": func(p picker) []any {
			return []any{p.notificationID(), p.at(), p.notificationFact()}
		},
		"MarkAllNotificationsRead": func(p picker) []any { return []any{p.at(), p.notificationFact()} },
		"ApprovalRules":            nothing,
		"RevokeApprovalRule":       func(p picker) []any { return []any{p.featureRule()} },

		"Vent":                 func(p picker) []any { return []any{p.ventID()} },
		"DeleteDismissedVents": func(p picker) []any { return p.some(1, func() any { return "vent.changed" }) },
		"SetVentDismissed": func(p picker) []any {
			return append([]any{p.ventID(), p.flip(), p.at()}, p.ventFacts("vent.changed")...)
		},
		"SetVentKind": func(p picker) []any {
			return append([]any{p.ventID(), p.one("attn", "tools")}, p.ventFacts("vent.changed")...)
		},
		"SetVentPlanted": func(p picker) []any {
			return append([]any{p.ventID(), p.one("s-1", "s-2")}, p.ventFacts("vent.changed")...)
		},
		"ClearVentPlanted": func(p picker) []any {
			return append([]any{p.ventID(), p.one("s-1", "s-2")}, p.ventFacts("vent.changed")...)
		},

		"QuickCaptureReplay": func(p picker) []any { return []any{p.capture()} },
		"SaveQuickCapture":   func(p picker) []any { return []any{p.capture(), p.one("session:here", "seed:s-1"), p.at()} },
		"QuickCapture":       func(p picker) []any { return []any{p.one("c-1", "c-2", "c-3", "nothing")} },
		"QuickCaptures":      func(p picker) []any { return []any{p.Intn(5) - 1, p.one("", "", "c-1", "c-2", "c-3", "nothing")} },

		"Attachment":         func(p picker) []any { return []any{p.attachmentID()} },
		"SaveAttachment":     func(p picker) []any { return []any{p.stored()} },
		"GiveAttachment":     func(p picker) []any { return []any{p.attachmentID(), p.attachmentOwner()} },
		"AttachmentsOwnedBy": func(p picker) []any { return []any{p.attachmentOwner()} },
		"LiveArtifact":       func(p picker) []any { return []any{p.artifactOwner(), p.one("page", "board", "none")} },
		"LiveArtifacts":      nothing,
		"Artifact":           func(p picker) []any { return []any{p.artifactID()} },

		"DelegationOperation": func(p picker) []any { return []any{p.featureDelegation()} },
		"SetDelegationSessionRouting": func(p picker) []any {
			return []any{p.featureDelegation(), p.session(), p.text()}
		},
	}
	ofEach := map[string]func(p picker) []any{}
	for name, args := range calls {
		ofEach["ForProfile."+name] = forProfile(args)
	}
	maps.Copy(madeUpCalls, ofEach)
}
