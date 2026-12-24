package enginecompare_test

import (
	"fmt"
	"maps"

	"github.com/victorarias/attn/internal/storeplay"
)

const asksOld = "'2025-01-01T00:00:00.000000000Z'"

func asksSeeds() []storeplay.Seed {
	home := func(statement string) storeplay.Seed { return storeplay.Seed{File: "home", SQL: statement} }
	table := func(name string) string {
		return "CREATE TABLE " + name + " (id TEXT NOT NULL PRIMARY KEY, body TEXT NOT NULL, rev INTEGER NOT NULL DEFAULT 1, created_at TEXT NOT NULL, updated_at TEXT NOT NULL) WITHOUT ROWID"
	}
	return []storeplay.Seed{
		home("INSERT INTO document_collections (id, namespace, collection, fields_json, text_json, updated_at) VALUES (101, 'test/asks', 'notes', '[]', '[]', " + asksOld + ")"),
		home(table("doc_101")), home(table("doc_102")),
		home("INSERT INTO doc_102 (id, body, created_at, updated_at) SELECT column1, '{\"status\":\"' || column2 || '\"}', " + asksOld + ", " + asksOld + " FROM (VALUES ('s-open', 'planted'), ('s-growing', 'growing'), ('s-parked', 'parked'), ('s-done', 'harvested'))"),
		home(`INSERT INTO bots (id, profile_id, name, folder, session_id, created_at) VALUES ('bot', 'profile-work', 'AskBot', '/srv/bot', 'there', '2025-01-01T00:00:00Z')`),
		home("INSERT INTO ask_command_runs (ask_id, command, run, session_id, host, state, started_at) SELECT 'a-' || a.value, c.value, r.value, 'here', 'box', 'running', '2025-06-01T00:00:00.000000000Z' FROM json_each('[1,2,3,4,5,6]') a, json_each('[0,1]') c, json_each('[1,2]') r"),
	}
}

func (p picker) askID() string { return p.one("a-1", "a-2", "a-3", "a-4", "a-5", "a-6") }

func (p picker) address() string {
	return p.one("session:here", "session:here", "session:there", "session:here2", "seed:s-open", "seed:s-open", "seed:s-growing", "seed:s-done", "member:amy")
}

func (p picker) addresses() []any { return p.some(4, func() any { return p.address() }) }

func (p picker) mostlyEveryAddress() []any {
	if p.Intn(4) == 0 {
		return p.addresses()
	}
	return []any{"session:here", "session:there", "session:here2", "seed:s-open", "seed:s-growing", "seed:s-done", "member:amy"}
}

func (p picker) asker() string {
	return p.one("here", "here", "here2", "there", "there2", "gone", "nobody")
}

func (p picker) references() []any {
	return p.some(3, func() any {
		return map[string]any{"kind": p.one("file", "url"), "text": p.text(), "host": p.one("box", "machine-1", "box", "machine-1", "box", ""), "path": p.text(), "line": p.Intn(9)}
	})
}

func (p picker) askOfAsks() map[string]any {
	ask := map[string]any{"ID": p.askID(), "SessionID": p.asker(), "To": p.address(), "Subject": p.text(), "Markdown": p.text(), "BaseDir": "/srv", "Host": p.one("box", "box", "machine-1", ""), "Cwd": p.text(), "CreatedAt": p.at(), "References": p.references()}
	if p.Intn(4) == 0 {
		ask["Re"] = map[string]any{"ask_id": p.one("a-1", ""), "subject": p.text(), "answer": p.text(), "answered_at": p.moment()}
	}
	return ask
}

func (p picker) inboxID() string {
	if p.Intn(8) == 0 {
		return p.peerID()
	}
	return fmt.Sprintf("i-%d", p.Intn(60))
}

func (p picker) noticeOfAsks() any {
	if p.Intn(3) > 0 {
		return nil
	}
	return map[string]any{"about": p.session(), "checkpoint": p.text(), "kind": p.one("stalled", "looping"), "verdict_at": p.moment()}
}

func (p picker) inboxItemOfAsks() map[string]any {
	kind := p.one("maintenance_prompt", "garden_seed", "garden_seed", "ask_answer", "automation", "quick_capture")
	item := map[string]any{"ID": p.inboxID(), "To": p.address(), "Kind": kind, "Text": p.text(), "Hint": p.text(), "Source": p.one("s-1", "s-2", "s-3"), "Key": p.one("", "", "", "k-1", "k-2", "s-1"), "Notice": p.noticeOfAsks()}
	if kind == "garden_seed" {
		item["Hint"] = p.one("note_added", "tended", "harvested", "withered", "parked", "unblocked", "")
	}
	return item
}

func (p picker) maybeItem() any {
	if p.Intn(3) == 0 {
		return nil
	}
	return p.inboxItemOfAsks()
}

func (p picker) inboxIDs() []any { return p.some(4, func() any { return p.inboxID() }) }

func (p picker) stampOfAsks() string { return p.at()[:19] + ".000000000Z" }

func (p picker) askReply() map[string]any {
	answers := p.some(3, func() any {
		answer := map[string]any{"key": p.one("q", "r"), "picked": p.some(2, func() any { return p.text() })}
		if p.flip() {
			answer["text"], answer["other"] = p.text(), p.text()
		}
		if p.flip() {
			answer["attachments"] = []any{}
		}
		return answer
	})
	reply := map[string]any{"answered_at": p.at(), "answers": answers}
	if p.flip() {
		reply["note"] = p.text()
	}
	if p.Intn(4) == 0 {
		reply["dismissed"] = true
	}
	return reply
}

func (p picker) askNote() (writeOfAsks, fact map[string]any) {
	id, remove := p.one("n-1", "n-2", "n-3", "n-4"), p.Intn(8) == 0
	writeOfAsks = map[string]any{"schema": map[string]any{"namespace": "test/asks", "collection": "notes", "table": "doc_101"}, "id": id, "expected": p.expectedRev()}
	payload := `{"namespace":"test/asks","collection":"notes","id":"` + id + `"`
	if remove {
		writeOfAsks["delete"] = true
		payload += `,"deleted":true`
	} else {
		writeOfAsks["body"] = p.one(`{}`, `{"text":"a <b> & é"}`)
	}
	return writeOfAsks, map[string]any{"name": "document.changed", "subject": "test/asks/notes/" + id, "payload": payload + "}"}
}

func (p picker) expectedRev() any {
	if p.Intn(3) > 0 {
		return nil
	}
	return p.Intn(4)
}

func (p picker) commandRun() map[string]any {
	run := map[string]any{"AskID": p.askID(), "Command": p.Intn(2), "Run": 1 + p.Intn(2), "SessionID": p.session(), "Host": p.one("box", "machine-1"), "State": p.one("ended", "refused", "not_ended", "running"), "Why": p.text()}
	if started := p.moment(); started != "" {
		run["StartedAt"] = started
	}
	if p.flip() {
		run["ExitCode"], run["DurationMs"] = p.Intn(3), p.Intn(5000)
	}
	return run
}

func (p picker) peerMessage() map[string]any {
	created := p.at()
	if p.Intn(20) == 0 {
		created = "yesterday"
	}
	return map[string]any{"ID": p.peerID(), "Sender": p.one("session:here", "session:there", "session:there", "member:amy", ""), "Body": p.text(), "CreatedAt": created, "Turn": p.one("", "", "steered", "new_turn"), "AsUser": p.Intn(4) == 0}
}

func (p picker) peerID() string { return fmt.Sprintf("p-%d", p.Intn(30)) }

func (p picker) draftProfile() string {
	return p.one("profile-00000000-0000-0000-0000-000000000000", "profile-work", "profile-work", " profile-work ", "nobody", "")
}

func (p picker) draftOwner() map[string]any {
	kind := p.one("chat", "ask", "annotations", "quick_capture", "other <kind>")
	id := p.one("here", "here2", "there", "gone", "nobody")
	switch kind {
	case "ask":
		id = p.askID()
	case "quick_capture":
		id = p.one("profile-00000000-0000-0000-0000-000000000000", "profile-work", "nobody")
	}
	return map[string]any{"kind": kind, "id": id}
}

func (p picker) draft() map[string]any {
	owner := p.draftOwner()
	draft := map[string]any{"owner": owner, "generation": p.Intn(30)}
	list := func(of ...any) []any { return p.some(len(of), func() any { return of[p.Intn(len(of))] }) }
	switch owner["kind"] {
	case "chat":
		draft["chat"] = map[string]any{"text": p.text(), "markdown": p.text(), "blocks": list(map[string]any{"kind": "heading", "level": 1, "line": 0}), "files": list(map[string]any{"id": "f", "name": p.text()}),
			"marks": list(map[string]any{"kind": "link", "start": 1, "end": 2, "value": p.text()}), "pictures": list(map[string]any{"number": 1, "picture": map[string]any{"id": "p", "media_type": "image/png", "width": 2, "height": 3}})}
		draft["files"] = list(map[string]any{"ready": true, "attachment": map[string]any{"id": "f", "name": "f", "bytes": 1, "media_type": "text/plain"}})
	case "ask":
		draft["ask"] = map[string]any{"note": p.text(), "attachments": list("f-1"), "answers": list(map[string]any{"key": "q", "picked": list("x"), "attachments": list("f-2")})}
	case "annotations":
		draft["annotations"] = map[string]any{"note": p.text(), "marks": list(map[string]any{"id": "m", "message_key": "k", "quote": p.text(), "comment": p.text(), "start": 1, "end": 2, "emoji": "x"})}
	case "quick_capture":
		draft["quick_capture"] = map[string]any{"capture_id": "c", "text": p.text(), "attachments": list("f-1")}
	}
	return draft
}

func (p picker) markdownFile() map[string]any {
	return map[string]any{"Host": p.one("box", "box", "machine-1", ""), "Path": p.one("/srv/a.md", "/srv/b <x>.md")}
}

func (p picker) mark() any {
	mark := map[string]any{"id": p.one("m-1", "m-2", "q-1"), "type": p.one("comment", "question", "edit"), "text": p.one("", "why <b>", "so"), "created_at": p.Intn(3)}
	if p.flip() {
		mark["edit_was"], mark["edit_now"], mark["edit_after_head"] = p.one("", "a"), p.one("", "b"), p.Intn(2)
	}
	if p.Intn(3) == 0 {
		mark["quick_label_id"], mark["answer"] = p.one("", "l"), p.one("", "yes")
	}
	if p.Intn(4) == 0 {
		mark["anchor"] = map[string]any{"block_id": "b", "content_hash": "h", "start": 1, "end": p.Intn(4), "start_line": 3, "end_line": 4, "exact": p.text(), "prefix": "", "suffix": "", "file_start_line": 0}
	}
	return mark
}

func (p picker) marks() []any { return p.some(3, p.mark) }

func init() {
	madeUpStoreSeeds = append(madeUpStoreSeeds, asksSeeds()...)
	seldom["ForgetRepliesBefore"] = true
	maps.Copy(madeUpCalls, map[string]func(p picker) []any{
		"AddAsk":       func(p picker) []any { return append([]any{p.askOfAsks(), p.moment()}, p.facts()...) },
		"Asks":         nothing,
		"HasAsks":      nothing,
		"HasAsksTo":    func(p picker) []any { return []any{p.address()} },
		"AsksTo":       func(p picker) []any { return []any{p.address()} },
		"OpenAsks":     nothing,
		"OpenAsksTo":   func(p picker) []any { return []any{p.address()} },
		"OpenAsksFrom": func(p picker) []any { return []any{p.asker()} },
		"AmendAsk": func(p picker) []any {
			amendment := map[string]any{"Markdown": p.text(), "AmendedAt": p.at(), "References": p.references()}
			return append([]any{p.askID(), amendment}, p.facts()...)
		},
		"GetOpenAsk": func(p picker) []any { return []any{p.askID()} },
		"GetAsk":     func(p picker) []any { return []any{p.askID()} },
		"CloseAsk":   func(p picker) []any { return append([]any{p.askID()}, p.facts()...) },
		"ReplyToAsk": func(p picker) []any {
			return append([]any{p.draftProfile(), p.askID(), p.askReply(), p.maybeItem(), p.at()}, p.facts()...)
		},
		"ReplyToAskWithNote": func(p picker) []any {
			writeOfAsks, fact := p.askNote()
			return append([]any{p.draftProfile(), p.askID(), p.askReply(), p.maybeItem(), writeOfAsks, fact, p.some(2, func() any { return p.event() }), p.at()}, p.some(2, func() any { return p.event() })...)
		},
		"AsksWithDefaultDue":  func(p picker) []any { return []any{p.at()} },
		"FireAskDefault":      func(p picker) []any { return []any{p.askID(), p.inboxItemOfAsks(), p.at()} },
		"ForgetRepliesBefore": func(p picker) []any { return []any{p.at(), p.one("ask.closed", "")} },
		"CloseAsks": func(p picker) []any {
			return []any{p.some(2, func() any { return p.askID() }), p.one("ask.closed", "")}
		},

		"StartAskCommandRun": func(p picker) []any { return []any{p.commandRun()} },
		"EndAskCommandRun": func(p picker) []any {
			return append([]any{p.commandRun(), p.maybeItem(), p.at()}, p.facts()...)
		},
		"EndRunningAskCommandRuns": func(p picker) []any { return []any{p.moment(), p.text()} },
		"AskCommandRuns":           func(p picker) []any { return []any{p.askID()} },

		"InboxItem":             func(p picker) []any { return []any{p.inboxID()} },
		"UnreadInboxDeliveries": func(p picker) []any { return p.addresses() },
		"ReadInbox":             func(p picker) []any { return []any{p.addresses(), p.asker(), p.Intn(5) - 1, p.at()} },
		"ReadGardenSeedInboxItems": func(p picker) []any {
			return []any{p.address(), p.asker(), p.one("s-1", "k-1", "k-2"), p.at()}
		},
		"PutInbox":    func(p picker) []any { return []any{p.inboxItemOfAsks(), p.at()} },
		"PutNewInbox": func(p picker) []any { return []any{p.inboxItemOfAsks(), p.at()} },
		"PutInboxWithNote": func(p picker) []any {
			writeOfAsks, fact := p.askNote()
			return []any{p.inboxItemOfAsks(), writeOfAsks, fact, p.some(2, func() any { return p.event() }), p.at()}
		},
		"WithdrawInbox": func(p picker) []any {
			return []any{p.address(), p.one("maintenance_prompt", "garden_seed", "automation"), p.one("", "k-1", "k-2", "s-1")}
		},
		"InboxAttempt":   func(p picker) []any { return []any{p.address()} },
		"SessionInbox":   func(p picker) []any { return []any{p.asker(), p.addresses()} },
		"EndInboxWake":   func(p picker) []any { return []any{p.address()} },
		"StampInboxWake": func(p picker) []any { return []any{p.address(), p.asker(), p.at()} },
		"ForgetDoorbell": func(p picker) []any { return []any{p.asker()} },
		"PendingDoorbellInput": func(p picker) []any {
			return []any{p.asker()}
		},
		"SavePendingDoorbellInput":  func(p picker) []any { return []any{p.asker(), p.text()} },
		"ClearPendingDoorbellInput": func(p picker) []any { return []any{p.asker()} },
		"RingSession": func(p picker) []any {
			opened := p.one("", p.address())
			return []any{p.asker(), p.addresses(), opened, p.inboxIDs(), p.flip(), p.flip(), p.at()}
		},
		"ReturnInboxRing": func(p picker) []any {
			return []any{p.asker(), p.addresses(), p.inboxIDs(), p.flip(), p.stampOfAsks()}
		},
		"UnreadInboxAddresses":      nothing,
		"PendingSeedInboxAddresses": nothing,
		"ReadInboxItem": func(p picker) []any {
			return []any{p.inboxID(), p.asker(), p.mostlyEveryAddress(), p.at()}
		},

		"PeerMessageRecord": func(p picker) []any { return []any{p.peerID()} },
		"ReadPeerMessage": func(p picker) []any {
			return []any{p.peerID(), p.asker(), p.addresses(), p.at()}
		},
		"PeerMessageGuardCounts": func(p picker) []any {
			return []any{p.one("session:here", "session:there", "member:amy"), p.address(), p.text(), p.at(), p.at()}
		},
		"PutPeerMessage": func(p picker) []any { return []any{p.peerMessage(), p.address()} },
		"DropPeerTurn":   func(p picker) []any { return []any{p.some(3, func() any { return p.peerID() }), p.text()} },
		"DeliverPeerAs": func(p picker) []any {
			return []any{p.some(3, func() any { return p.peerID() }), p.one("", "steered", "new_turn")}
		},
		"PlaceHeldRing": func(p picker) []any {
			var takenAs any
			if p.flip() {
				takenAs = p.one("", "steered", "new_turn")
			}
			return []any{p.addresses(), p.some(3, func() any { return p.peerID() }), p.stampOfAsks(), takenAs}
		},

		"ForProfile.Drafts": func(p picker) []any { return []any{p.draftProfile()} },
		"ForProfile.Draft":  func(p picker) []any { return []any{p.draftProfile(), p.draftOwner()} },
		"ForProfile.SaveDraft": func(p picker) []any {
			return []any{p.draftProfile(), p.draft(), p.at()}
		},

		"GetMarkdownAnnotationDraft": func(p picker) []any { return []any{p.markdownFile()} },
		"ChangeMarkdownAnnotations": func(p picker) []any {
			return []any{p.markdownFile(), p.marks(), p.some(2, func() any { return p.one("m-1", "m-2", "q-1") }), p.at()}
		},
		"SpendMarkdownAnnotations": func(p picker) []any { return []any{p.markdownFile(), p.marks(), p.at()} },
		"AnswerMarkdownQuestion": func(p picker) []any {
			return []any{p.markdownFile(), p.one("m-1", "q-1"), p.one("", "yes <b>"), p.at()}
		},
	})
}
