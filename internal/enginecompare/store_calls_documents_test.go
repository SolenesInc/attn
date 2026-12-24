package enginecompare_test

import (
	"fmt"
	"maps"

	"github.com/victorarias/attn/internal/storeplay"
)

// madeUpTables hold the documents of the calls. The declaration of the first never changes, because Go's callers give the
// one they have just read. The second is declared again and again, and is only read.
var madeUpTables = []struct {
	namespace, name string
	text            bool
}{{"test/space", "notes", true}, {"test/space", "changing", false}}

func notes(table int) map[string]any {
	of := madeUpTables[table]
	out := map[string]any{"namespace": of.namespace, "collection": of.name, "table": fmt.Sprintf("doc_%d", table+1), "fields": []any{field("title", "string"), field("n", "number")}}
	if of.text {
		out["text"] = []string{"title"}
	}
	return out
}

func field(name, kind string) map[string]any { return map[string]any{"name": name, "type": kind} }

func documentSeeds() []storeplay.Seed {
	home := func(statement string) storeplay.Seed { return storeplay.Seed{File: "home", SQL: statement} }
	var seeds []storeplay.Seed
	for n, of := range madeUpTables {
		table, text := fmt.Sprintf("doc_%d", n+1), "null"
		if of.text {
			text = `["title"]`
			seeds = append(seeds, home("CREATE VIRTUAL TABLE "+table+`_text USING fts4(id, "f_title", created_at, fields_json, notindexed=id, notindexed=created_at, notindexed=fields_json, tokenize=porter)`))
		}
		seeds = append(seeds, home(fmt.Sprintf(`INSERT INTO document_collections (id, namespace, collection, fields_json, text_json, updated_at) VALUES (%d, '%s', '%s', '[{"name":"title","type":"string"},{"name":"n","type":"number"}]', '%s', '2025-01-01T00:00:00.000000000Z')`, n+1, of.namespace, of.name, text)),
			home("CREATE TABLE "+table+` (id TEXT NOT NULL PRIMARY KEY, body TEXT NOT NULL, rev INTEGER NOT NULL DEFAULT 1, created_at TEXT NOT NULL, updated_at TEXT NOT NULL,
				"f_title" TEXT GENERATED ALWAYS AS (json_extract(body, '$.title')) VIRTUAL, "f_n" NUMERIC GENERATED ALWAYS AS (json_extract(body, '$.n')) VIRTUAL) WITHOUT ROWID`))
		for _, column := range []string{"created_at", "updated_at", "f_title", "f_n"} {
			seeds = append(seeds, home(fmt.Sprintf(`CREATE INDEX "%s_%s" ON %s ("%s", id)`, table, column, table, column)))
		}
	}
	return append(seeds,
		home(`INSERT INTO doc_2 (id, body, created_at, updated_at) VALUES ('a', '{"title":"Reading <b> & é","n":1.50,"body":"inline"}', '2025-01-01T00:00:00.000000000Z', '2025-01-02T00:00:00.000000000Z'), ('b', '{"body":"","n":2}', '2025-01-01T00:00:00.000000000Z', '2025-01-01T00:00:00.000000000Z')`),
		home("WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 40) INSERT INTO seed_waits (seed_id, profile_id, tender, note, deadline, set_at, set_by, resume_blocked_reason) SELECT 's-' || i, 'profile-work', CASE i % 3 WHEN 0 THEN 'session:one' WHEN 1 THEN 'session:two' ELSE 'member:amy' END, 'n', i, '2025-01-01T00:00:00Z', 'user', 'blocked' FROM n"),
		home("WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 40) INSERT INTO inbox_items (id, address, kind, coalesce_key, created_at, notified_at, read_at) SELECT 'wake-' || i, 'seed:s-' || i, 'maintenance_prompt', CASE i % 7 WHEN 0 THEN 'other' ELSE 'wait-deadline' END, '', 'x', CASE i % 5 WHEN 0 THEN 'x' ELSE '' END FROM n"))
}

func (p picker) document() string { return p.one("a", "b", "c", "d") }

func (p picker) expected() any {
	if p.Intn(3) > 0 {
		return nil
	}
	return p.Intn(6)
}

func (p picker) body() string {
	return p.one(`{}`, `{"title":"Reading A <b> & é","n":1.50}`, `{"title":"reads","n":2,"body":"inline <b>"}`, `{ "title" : "words\/ words" }`, `{"title":null,"n":"text","body":""}`)
}

func (p picker) write(remove bool) (write, fact map[string]any) {
	id := p.document()
	write = map[string]any{"schema": notes(0), "id": id, "expected": p.expected()}
	payload := `{"namespace":"test/space","collection":"notes","id":"` + id + `"`
	if remove {
		write["delete"] = true
		payload += `,"deleted":true`
	} else {
		write["body"] = p.body()
	}
	return write, map[string]any{"name": "document.changed", "subject": "test/space/notes/" + id, "payload": payload + "}"}
}

func (p picker) commits() []any {
	return p.some(3, func() any {
		write, fact := p.write(p.Intn(3) == 0)
		return map[string]any{"write": write, "fact": fact}
	})
}

func (p picker) events() []any { return p.some(2, func() any { return p.event() }) }

func (p picker) watch() any {
	return map[string]any{"watcher": p.party(), "seed_id": p.one("s-1", "s-2", "s-3", "")}
}

func (p picker) party() string { return p.one("session:one", "session:two", "member:amy", "") }

func (p picker) collectionName() string { return p.one("notes", "changing", "extra", "nothing") }

func collectionFact(name, collection, more string) map[string]any {
	return map[string]any{"name": "document.collection." + name, "subject": "test/space/" + collection, "payload": `{"namespace":"test/space","collection":"` + collection + `"` + more + "}"}
}

func (p picker) declaration() map[string]any {
	fields := p.some(1, func() any { return field("n", p.one("number", "string", "bool")) })
	if p.flip() {
		fields = append(fields, field("title", "string"))
	}
	if p.Intn(20) == 0 {
		fields = []any{field(p.one("created_at", "a b", "twice"), p.one("date", "string")), field("twice", "string")}
	}
	out := map[string]any{"namespace": "test/space", "collection": p.one("changing", "extra")}
	if len(fields) > 0 {
		out["fields"] = fields
	}
	if p.flip() {
		out["text"] = []string{p.one("title", "body")}
	}
	return out
}

func (p picker) words() []any {
	return p.some(2, func() any { return p.one("read", "words", "a", "é", "nowhere") })
}

func (p picker) query() any {
	out := map[string]any{"namespace": "test/space", "collection": p.collectionName(), "limit": p.Intn(4)}
	if p.flip() {
		out["filters"] = p.some(2, func() any {
			value := []any{1.5, 2, "text", "reads", "2025-01-01T00:00:00Z", nil}[p.Intn(6)]
			return map[string]any{"field": p.one("n", "title", "created_at"), "op": p.one("eq", "lt", "lte", "gt", "gte"), "value": value}
		})
	}
	if p.flip() {
		out["sort"] = map[string]any{"field": p.one("n", "title", "updated_at", "body"), "desc": p.flip()}
	}
	if p.flip() {
		out["after"] = p.document()
	}
	return out
}

func (p picker) live() string { return p.one("/dir/a", "/dir/b", "/dir", "/dirt", "/x <y>/é") }

func (p picker) rev() int { return p.Intn(12) + 497*p.Intn(3) }

func (p picker) together() any { return map[string]any{"active": p.flip(), "by": p.text()} }

func (p picker) entry() any {
	out := map[string]any{"kind": p.one("edit", "collab")}
	if p.flip() {
		out["op"] = map[string]any{"id": p.one("o-1", "o-2", "o-3", "")}
	}
	if p.flip() {
		out["collab"] = p.together()
	}
	return out
}

func (p picker) written() any {
	out := map[string]any{"text": p.text()}
	if p.flip() {
		out["collab"] = p.together()
	}
	return out
}

func (p picker) note() []any { return []any{p.one("p-1", "p-2"), p.one("a.md", "é/b.md")} }

func (p picker) state() any {
	if p.Intn(4) == 0 {
		return nil
	}
	return map[string]any{"t": p.text()}
}

func init() {
	madeUpStoreSeeds = append(madeUpStoreSeeds, documentSeeds()...)
	maps.Copy(madeUpCalls, map[string]func(p picker) []any{
		"DefineDocumentCollection": func(p picker) []any {
			declared := p.declaration()
			return []any{declared, "2027-01-01T00:00:00.5Z", collectionFact("redeclared", declared["collection"].(string), "")}
		},
		"DocumentCollection":      func(p picker) []any { return []any{"test/space", p.collectionName()} },
		"ListDocumentCollections": nothing,
		"DeleteDocumentCollection": func(p picker) []any {
			return []any{"test/space", "extra", collectionFact("removed", "extra", `,"documents":0`)}
		},
		"ReadDocument":         func(p picker) []any { return []any{"test/space", p.collectionName(), p.document()} },
		"GetDocument":          func(p picker) []any { return []any{notes(p.Intn(2)), p.document()} },
		"ReadAllDocuments":     func(p picker) []any { return []any{notes(p.Intn(2))} },
		"CountDocuments":       func(p picker) []any { return []any{notes(p.Intn(2))} },
		"ReadInlineSeedBodies": func(p picker) []any { return []any{notes(p.Intn(2))} },
		"ReadQuery":            func(p picker) []any { return []any{p.query()} },
		"CountQuery":           func(p picker) []any { return []any{p.query()} },
		"ReadDocumentsByID": func(p picker) []any {
			return []any{notes(p.Intn(2)), p.some(3, func() any { return p.document() })}
		},
		"MatchText": func(p picker) []any { return []any{notes(0), p.words(), p.one("", "title", "n")} },
		"TextSpans": func(p picker) []any {
			return []any{notes(0), p.some(3, func() any { return p.document() }), p.words()}
		},
		"CommitDocumentWrite": func(p picker) []any {
			write, fact := p.write(p.Intn(3) == 0)
			return []any{write, fact, p.at()}
		},
		"CommitDocumentWriteWithEvents": func(p picker) []any {
			write, fact := p.write(p.Intn(3) == 0)
			return []any{write, fact, p.events(), p.at()}
		},
		"CommitDocumentWritesWithEvents": func(p picker) []any { return []any{p.commits(), p.events(), p.at()} },
		"CommitGardenDispatchWrites":     func(p picker) []any { return []any{p.commits(), p.watch(), p.at()} },
		"CommitGardenDispatchWritesWithEvents": func(p picker) []any {
			return []any{p.commits(), fmt.Sprintf("s-%d", 1+p.Intn(42)), p.party(), p.some(2, p.watch), p.events(), p.at()}
		},
		"HasLiveDoc":         func(p picker) []any { return []any{p.live()} },
		"LiveDoc":            func(p picker) []any { return []any{p.live()} },
		"LiveDocCollab":      func(p picker) []any { return []any{p.live()} },
		"ListCollabLiveDocs": nothing,
		"AppendLiveDocOp": func(p picker) []any {
			return []any{p.live(), map[string]any{"rev": p.rev(), "entry": p.entry()}, p.written()}
		},
		"WriteLiveDoc":        func(p picker) []any { return []any{p.live(), p.rev(), p.written(), map[string]any{}} },
		"FindLiveDocOpByID":   func(p picker) []any { return []any{p.live(), p.one("o-1", "o-2", "o-3", "o-9", "")} },
		"LiveDocOpsSince":     func(p picker) []any { return []any{p.live(), p.rev()} },
		"SetLiveDocReconcile": func(p picker) []any { return []any{p.live(), p.written()} },
		"MaxLiveDocOpRev":     func(p picker) []any { return []any{p.live()} },
		"CloseLiveDocKeepOps": func(p picker) []any { return []any{p.live()} },
		"DeleteLiveDoc":       func(p picker) []any { return []any{p.live()} },
		"MoveLiveDoc":         func(p picker) []any { return []any{p.live(), p.live()} },
		"LiveDocPathsAt": func(p picker) []any {
			return []any{p.some(3, func() any { return p.one(p.live(), "/", "/x <y>") })}
		},
		"AttnDocSidecar":     func(p picker) []any { return p.note() },
		"SaveAttnDocSidecar": func(p picker) []any { return append(p.note(), p.rev(), p.state()) },
		"AppendAttnDocSidecarOp": func(p picker) []any {
			op := map[string]any{"rev": p.rev(), "op_id": p.one("o-1", "o-2"), "client_id": "c", "ops": []any{p.text()}, "author": p.state(), "created_at": p.moment()}
			return append(p.note(), op, p.state())
		},
		"AttnDocSidecarOpsSince":   func(p picker) []any { return append(p.note(), p.rev()) },
		"FindAttnDocSidecarOpByID": func(p picker) []any { return append(p.note(), p.one("o-1", "o-2", "o-9")) },
		"DeleteAttnDocSidecar":     func(p picker) []any { return p.note() },
	})
}
