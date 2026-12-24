package enginecompare_test

import (
	"encoding/json"
	"maps"

	"github.com/victorarias/attn/internal/storeplay"
)

const (
	defaultProfileOfCrew = "profile-00000000-0000-0000-0000-000000000000"
	thisHost             = "00000000-0000-0000-0000-000000000000"
)

func (p picker) crewProfile() string {
	return p.one(defaultProfileOfCrew, defaultProfileOfCrew, "profile-work", "profile-work", "profile-gone", "nobody")
}

func (p picker) member() string {
	return p.one("ann", "ann", "bob", "cat", "dee", "chief-work", "nobody")
}
func (p picker) memberName() string {
	return p.one("Ann", "ann", "Bob", "Kay", "Zed", "Chief", "1x", "")
}
func (p picker) ventID() string     { return p.one("v1", "v2", "v3", "v4", "v5", "v6", "sent", "nothing") }
func (p picker) botID() string      { return p.one("b1", "b2", "b3", "seeded", "nothing") }
func (p picker) botName() string    { return p.one("Scout", "sCOUT", "Ranger", "alpha", "Seeded", "") }
func (p picker) botSession() string { return p.one("bot-1", "bot-2", "bot-3", "here", "gone", "copy1") }
func (p picker) botText() any {
	if p.Intn(3) == 0 {
		return nil
	}
	return p.one("", "look", "a <b> & c", "again")
}
func (p picker) artifactID() string { return p.one("art-1", "art-2", "art-3", "seeded", "nothing") }
func (p picker) artifactOwner() map[string]any {
	owner := p.Intn(5)
	out := map[string]any{"SeedID": "", "SessionID": ""}
	if owner < 2 || owner == 4 {
		out["SeedID"] = "s-1"
	}
	if owner >= 2 {
		out["SessionID"] = p.one("here", "there")
	}
	return out
}
func (p picker) attachmentID() string { return p.one("x", "y", "z", "w", "v", "n1", "n2", "nothing") }
func (p picker) attachmentOwner() map[string]any {
	return map[string]any{"kind": p.one("chat", "chat", "ask", "module", "quick_capture"), "id": p.one("sent", "c-1", "open", "done", "ask-crew")}
}
func (p picker) attachmentState() string {
	return p.one("staged", "ready", "ready", "committed", "discarded")
}

func (p picker) changed(name string) map[string]any {
	return map[string]any{"name": p.one(name, name, ""), "subject": p.one("x", "y"), "payload": p.text()}
}

func (p picker) ventFacts(name string) []any {
	return p.some(2, func() any { return p.changed(name) })
}

func (p picker) vent() []any {
	context := map[string]any{"build": map[string]any{"version": p.text(), "dirty": p.flip()}, "experimental": p.some(2, func() any { return p.text() }), "harness": p.one("claude", "codex"), "session_label": p.text()}
	if p.flip() {
		context["transcript"] = map[string]any{"path": "/t", "bytes": p.Intn(100)}
	}
	vent := map[string]any{"ID": p.ventID(), "ProfileID": p.crewProfile(), "SessionID": p.session(), "Kind": p.one("attn", "tools"), "Turn": p.one("t-1", "t-2", "t-3"), "Text": p.text(), "Context": context, "CreatedAt": p.at()}
	return append([]any{vent}, p.ventFacts("vent.changed")...)
}

func (p picker) recordOfCrew() []any {
	record := map[string]any{"stream": p.one("vent", "other"), "seq": 0, "props": map[string]any{"text": p.text()}, "name": p.one("vent", "a <b> "+string(rune(0x2028))), "at": p.at()}
	build := map[string]any{"version": p.text(), "commit": "c", "channel": p.one("dev", "")}
	return append([]any{p.ventID(), record, build}, p.ventFacts("vent.changed")...)
}

func (p picker) identity() map[string]any {
	return map[string]any{"Key": p.member(), "ProfileID": p.crewProfile(), "Name": p.memberName()}
}

func (p picker) retiring() []any {
	args := []any{p.member(), p.at()}
	if p.flip() {
		args = append(args, map[string]any{"Updated": p.one("crew.updated", ""), "AskClosed": p.one("ask.closed", "")})
	}
	return args
}

func (p picker) homeDirectory() string {
	return p.one("/h/ann", "/h/bee", "/h/ann/sub", "/srv/x")
}

func (p picker) homeMove() map[string]any {
	commits := p.some(2, func() any {
		id, gone := p.one("ann", "bob", "new"), p.Intn(4) == 0
		write := map[string]any{"schema": map[string]any{"namespace": "core/crew", "collection": "members", "table": "doc_900"}, "id": id, "body": p.one(`{"home_dir":"/h/bee"}`, `{}`), "delete": gone}
		if expected := p.Intn(5); expected < 3 {
			write["expected"] = expected
		}
		payload, err := json.Marshal(struct {
			Namespace  string `json:"namespace"`
			Collection string `json:"collection"`
			ID         string `json:"id"`
			Deleted    bool   `json:"deleted,omitempty"`
		}{"core/crew", "members", id, gone})
		if err != nil {
			panic(err)
		}
		return map[string]any{"write": write, "fact": map[string]any{"name": "document.changed", "subject": "core/crew/members/" + id, "payload": string(payload)}}
	})
	return map[string]any{"documents": commits, "from": p.homeDirectory(), "to": p.homeDirectory()}
}

func (p picker) adoption() map[string]any {
	return map[string]any{"ID": p.one("adopted-1", "adopted-2", "adopted-3", "here"), "Parent": p.one("here", "here2", "home-ann", "gone", "nobody"), "Conversation": p.one("c-1", "c-2", " c-3 ", "c-old", "c-torn", ""), "HarnessTitle": p.text(), "Reopen": p.flip()}
}

func (p picker) botChat() []any {
	session := map[string]any{"id": p.botSession(), "agent": p.one("claude", " Codex ", "claude", ""), "directory": "/bots", "profile_id": p.one(p.crewProfile(), "")}
	id := p.botID()
	chat := map[string]any{"ID": id, "ProfileID": p.crewProfile(), "Name": p.botName(), "Folder": "/bots/" + id}
	return append([]any{session, chat}, p.ventFacts("bot.changed")...)
}

func (p picker) botChange() []any {
	change := map[string]any{"By": p.one("user", "agent", "bot", "")}
	if p.Intn(3) == 0 {
		change["Name"] = p.botName()
	}
	if text := p.botText(); text != nil {
		change["Instructions"] = text
	}
	if text := p.botText(); text != nil {
		change["Description"] = text
	}
	return append([]any{p.botID(), change}, p.ventFacts("bot.changed")...)
}

func (p picker) botLine() []any {
	mentions := p.some(2, func() any {
		return map[string]any{"at": p.Intn(9), "kind": p.one("seed", "bot"), "id": p.text()}
	})
	line := map[string]any{"Text": p.text(), "Mentions": mentions}
	return append([]any{p.botSession(), line}, p.ventFacts("bot.changed")...)
}

func (p picker) publishing() []any {
	var states any
	if p.flip() {
		states = p.some(2, func() any { return p.text() })
	}
	publish := map[string]any{"NewID": p.artifactID(), "ProfileID": p.crewProfile(), "Owner": p.artifactOwner(), "Name": p.one("page", "board"), "SHA256": p.one("sha-1", "sha-2", "sha-3"), "Bytes": p.Intn(100), "States": states, "Width": p.Intn(2) * 400, "By": p.session(), "At": p.at()}
	return []any{publish, nil, p.changed("artifact.changed")}
}

func (p picker) stored() map[string]any {
	id := p.attachmentID()
	return map[string]any{"ProfileID": p.crewProfile(), "Owner": p.attachmentOwner(), "Attachment": map[string]any{"id": id, "name": p.text(), "media_type": p.one("image/png", "text/plain"), "bytes": p.Intn(100)}, "State": p.attachmentState()}
}

func init() {
	maps.Copy(madeUpCalls, map[string]func(p picker) []any{
		"AddVent": picker.vent,
		"WithdrawVent": func(p picker) []any {
			return append([]any{p.session(), p.ventID(), p.at()}, p.ventFacts("vent.changed")...)
		},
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
		"Vent":  func(p picker) []any { return []any{p.ventID()} },
		"Vents": func(p picker) []any { return []any{p.crewProfile()} },
		"PruneVents": func(p picker) []any {
			return append([]any{p.at()}, p.some(2, func() any { return p.one("vent.changed", "") })...)
		},
		"DeleteDismissedVents": func(p picker) []any {
			return append([]any{p.crewProfile()}, p.some(1, func() any { return "vent.changed" })...)
		},
		"QueueVentRecord": picker.recordOfCrew,
		"UnqueueVentRecord": func(p picker) []any {
			return append([]any{p.ventID()}, p.ventFacts("vent.changed")...)
		},

		"CrewIdentities": nothing,
		"CrewProfile":    func(p picker) []any { return []any{p.member()} },
		"EnsureCrewMember": func(p picker) []any {
			return []any{p.one("ann", "bob", "dee", "eve", "chief", "ann-x"), p.crewProfile()}
		},
		"CreateCrewMember":    func(p picker) []any { return []any{p.identity()} },
		"ProfileChiefMembers": nothing,
		"CreateChiefMember": func(p picker) []any {
			return []any{p.crewProfile(), p.one("chief-work", "chief-two", "ann")}
		},
		"StartChiefOnOwnDesktop": func(p picker) []any { return []any{p.member()} },
		"DeleteCrewMember":       func(p picker) []any { return []any{p.member()} },
		"RetireCrewMember":       picker.retiring,
		"RestoreCrewMember": func(p picker) []any {
			return append([]any{p.member()}, p.ventFacts("crew.updated")...)
		},
		"RenameCrewMember": func(p picker) []any {
			return append([]any{p.member(), p.memberName()}, p.ventFacts("crew.updated")...)
		},
		"HomeSessionsInDirectory": func(p picker) []any { return []any{p.one("/h/ann", "/h/bee", "/srv", "/h", "")} },
		"MoveCrewHome": func(p picker) []any {
			return append([]any{p.homeMove(), p.at()}, p.ventFacts("crew.updated")...)
		},
		"RenameCrewMemberMovingHome": func(p picker) []any {
			return append([]any{p.member(), p.memberName(), p.homeMove(), p.at()}, p.ventFacts("crew.updated")...)
		},
		"MemberLatestSession": func(p picker) []any { return []any{p.member()} },
		"RecordMemberSession": func(p picker) []any { return []any{p.member(), p.session()} },
		"SessionMemberKey":    func(p picker) []any { return []any{p.session()} },

		"CommitAdoption":     func(p picker) []any { return []any{p.adoption()} },
		"RecordAdoptedTitle": func(p picker) []any { return []any{p.session(), p.one("", "  ", " Title <1> ", p.text())} },

		"Bots":           func(p picker) []any { return []any{p.crewProfile()} },
		"AllBots":        nothing,
		"BotOfSession":   func(p picker) []any { return []any{p.botSession()} },
		"AddBotChat":     picker.botChat,
		"SetBot":         picker.botChange,
		"SetBotLastLine": picker.botLine,
		"BotVersions":    func(p picker) []any { return []any{p.botID()} },
		"RevertBot": func(p picker) []any {
			return append([]any{p.botID(), p.one("instructions", "description"), p.Intn(4) * p.Intn(2), p.one("user", "")}, p.ventFacts("bot.changed")...)
		},

		"Artifact": func(p picker) []any { return []any{p.artifactID()} },
		"LiveArtifact": func(p picker) []any {
			return []any{p.crewProfile(), p.artifactOwner(), p.one("page", "board", "none")}
		},
		"LiveArtifacts":   func(p picker) []any { return []any{p.crewProfile()} },
		"PublishArtifact": picker.publishing,
		"WithdrawArtifact": func(p picker) []any {
			return []any{p.artifactID(), p.at(), p.changed("artifact.changed")}
		},

		"Attachment":     func(p picker) []any { return []any{p.attachmentID()} },
		"SaveAttachment": func(p picker) []any { return []any{p.stored()} },
		"AttachmentsIn": func(p picker) []any {
			return p.some(3, func() any { return p.attachmentState() })
		},
		"DiscardedAttachmentsOf": func(p picker) []any {
			return []any{p.one("chat", "ask"), p.some(3, func() any { return p.one("sent", "c-1", "open") })}
		},
		"AttachmentsOwnedBy": func(p picker) []any { return []any{p.crewProfile(), p.attachmentOwner()} },
		"GiveAttachment":     func(p picker) []any { return []any{p.attachmentID(), p.attachmentOwner()} },
		"ForgetAttachment":   func(p picker) []any { return []any{p.attachmentID()} },
		"OwnedAttachments":   func(p picker) []any { return []any{p.crewProfile(), p.attachmentOwner()} },
	})

	sent := "'" + thisHost + "'"
	for _, statement := range []string{
		`INSERT INTO crew_members (member_key, profile_id, name) VALUES ('cat', 'profile-work', 'Cat'), ('ann', '` + defaultProfileOfCrew + `', 'Ann')`,
		`INSERT INTO garden_seed_watches VALUES ('member:ann', 's-1', '2025-01-01T00:00:00Z'), ('member:ann', 's-2', '2025-01-01T00:00:00Z'), ('member:cat', 's-1', '2025-01-01T00:00:00Z')`,
		`INSERT INTO asks (id, session_id, address, subject, markdown, base_dir, created_at, host) VALUES ('ask-crew', 'here', 'member:ann', 'x', 'y', '/srv', '2025-01-01T00:00:00Z', ` + sent + `), ('ask-cat', 'here', 'member:cat', 'x', 'y', '/srv', '2025-01-01T00:00:00Z', ` + sent + `), ('ask-session', 'here', 'session:there', 'x', 'y', '/srv', '2025-01-01T00:00:00Z', ` + sent + `)`,
		`INSERT INTO sessions (id, user_label, directory, agent, profile_id, host, resume_session_id, closed_at) VALUES
			('home-ann', 'Ann home', '/h/ann', 'claude', '` + defaultProfileOfCrew + `', ` + sent + `, '', ''),
			('home-sub', 'Ann sub', '/h/ann/sub', 'claude', 'profile-work', ` + sent + `, '', ''),
			('old', 'Old', '/srv', 'claude', '` + defaultProfileOfCrew + `', ` + sent + `, 'c-old', '2025-01-01T00:00:00Z'),
			('torn', 'Torn', '/srv', 'claude', '` + defaultProfileOfCrew + `', ` + sent + `, 'c-torn', '2025-01-01T00:00:00Z')`,
		`INSERT INTO session_teardown_tombstones (session_id, requested_at) VALUES ('torn', '2025-01-01T00:00:00Z'), ('bot-3', '2025-01-01T00:00:00Z')`,
		`INSERT INTO session_exit_screens (session_id, exited_at) VALUES ('old', '2025-01-01T00:00:00Z')`,
		`INSERT INTO vents (id, profile_id, session_id, turn, text, context, created_at, sent_at, kind) VALUES ('sent', 'profile-work', 'there', 't-1', 'x', 'null', '2025-01-01T00:00:00.000000000Z', '2025-01-02T00:00:00.000000000Z', 'attn')`,
		`INSERT INTO bots (id, profile_id, name, folder, session_id, created_at, instructions_version) VALUES ('seeded', 'profile-work', 'Seeded', '/f', 'here2', '2025-01-01T00:00:00Z', 3)`,
		`INSERT INTO bot_versions (bot_id, what, version, title, text, saved_at, made_by) VALUES ('seeded', 'instructions', 2, 'two', 'second', '2025-01-01T00:00:00Z', 'user'), ('seeded', 'instructions', 3, 'three', 'third', '2025-01-01T00:00:00Z', '')`,
		`INSERT INTO artifacts (id, profile_id, owner_seed_id, name, created_at_ms) VALUES ('seeded', 'profile-work', 's-1', 'page', 1700000000000)`,
		`INSERT INTO artifact_versions VALUES ('seeded', 1, 'sha-1', 1, 'null', 320, 'there', 1700000000001)`,
		`INSERT INTO attachments VALUES ('z', 'profile-work', 'chat', 'sent', 'z', 'text/plain', 3, 'committed', 0), ('y', 'profile-work', 'chat', 'sent', 'y', 'text/plain', 3, 'committed', 1), ('x', 'profile-work', 'chat', 'sent', 'x', 'text/plain', 3, 'committed', 1), ('w', '` + defaultProfileOfCrew + `', 'chat', 'c-1', 'w', 'text/plain', 3, 'ready', 2), ('v', '` + defaultProfileOfCrew + `', 'chat', 'c-1', 'v', 'text/plain', 3, 'discarded', 3)`,
	} {
		madeUpStoreSeeds = append(madeUpStoreSeeds, storeplay.Seed{File: "home", SQL: statement})
	}
}
