package rustvalues

import (
	"testing"

	"github.com/victorarias/attn/internal/storeplay"
)

func field(name, kind string) made { return made{"name": name, "type": kind} }

func declaration(namespace, collection, table string, text []string, fields ...made) made {
	return made{"namespace": namespace, "collection": collection, "table": table, "text": text, "fields": fields}
}

func changedFact(in made, id string, deleted bool) made {
	namespace, collection := in["namespace"].(string), in["collection"].(string)
	end := "}"
	if deleted {
		end = `,"deleted":true}`
	}
	return made{"name": "document.changed", "subject": namespace + "/" + collection + "/" + id,
		"payload": `{"namespace":"` + namespace + `","collection":"` + collection + `","id":"` + id + `"` + end}
}

func putting(in made, id, body string, expected any) made {
	return made{"write": made{"schema": in, "id": id, "body": body, "expected": expected}, "fact": changedFact(in, id, false)}
}

func deleting(in made, id string, expected any) made {
	return made{"write": made{"schema": in, "id": id, "delete": true, "expected": expected}, "fact": changedFact(in, id, true)}
}

func collectionFact(name, namespace, collection, more string) made {
	return made{"name": "document.collection." + name, "subject": namespace + "/" + collection, "payload": `{"namespace":"` + namespace + `","collection":"` + collection + `"` + more + "}"}
}

func TestTheStoresDocumentsAreAsRustsTestsSay(t *testing.T) {
	do := storeplay.Do
	const today = "2027-01-01T00:00:00.5Z"
	at := func(second string) string { return "2025-01-01T00:00:" + second + "Z" }
	fact := func(name, subject string) made {
		return made{"name": name, "subject": subject, "payload": "{}", "source": "test", "created_at": at("59")}
	}
	notes := declaration("test/space", "notes", "doc_1", []string{"title"}, field("title", "string"), field("n", "number"))
	plain := declaration("test/space", "notes", "doc_1", nil, field("title", "string"))
	more := declaration("test/space", "more", "", nil)
	define := func(schema made) storeplay.Call {
		return do("DefineDocumentCollection", schema, today, collectionFact("redeclared", schema["namespace"].(string), schema["collection"].(string), ""))
	}
	one := func(commit made, events ...made) storeplay.Call {
		return do("CommitDocumentWriteWithEvents", commit["write"], commit["fact"], append([]made{}, events...), at("02.5"))
	}
	all := func(commits []made, events ...made) storeplay.Call {
		return do("CommitDocumentWritesWithEvents", commits, append([]made{}, events...), at("03"))
	}
	ask := func(op string, more made) storeplay.Call {
		query := made{"namespace": "test/space", "collection": "notes"}
		for name, value := range more {
			query[name] = value
		}
		return do(op, query)
	}
	seeds := declaration("core/garden", "seeds", "doc_1", nil, field("status", "string"))
	waits := inHome(
		`INSERT INTO seed_waits (seed_id, profile_id, tender, note, deadline, set_at, set_by, ended, resume_blocked_reason) VALUES
			('s-old', 'p', 'session:old', 'n', 1, '2025-01-01T00:00:00Z', 'user', '', 'blocked'), ('s-same', 'p', 'session:new', 'n', 1, '2025-01-01T00:00:00Z', 'user', '', 'blocked'),
			('s-none', 'p', 'member:amy', 'n', 1, '2025-01-01T00:00:00Z', 'user', '', ''), ('s-ended', 'p', 'session:old', 'n', 1, '2025-01-01T00:00:00Z', 'user', '{"at":"2025-01-01T00:00:00Z","cause":"canceled"}', 'blocked')`,
		`INSERT INTO inbox_items (id, address, kind, coalesce_key, created_at, notified_at, read_at) VALUES
			('wake', 'seed:s-old', 'maintenance_prompt', 'wait-deadline', '', '', ''), ('read', 'seed:s-old', 'maintenance_prompt', 'wait-deadline', '', 'x', 'x'), ('other', 'seed:s-old', 'maintenance_prompt', 'other', '', '', ''),
			('same', 'seed:s-same', 'maintenance_prompt', 'wait-deadline', '', '', ''), ('ended', 'seed:s-ended', 'maintenance_prompt', 'wait-deadline', '', '', ''), ('none', 'seed:s-none', 'maintenance_prompt', 'wait-deadline', '', '', '')`)
	watch := func(watcher, seed string) made { return made{"watcher": watcher, "seed_id": seed} }
	dispatch := func(commit made, seed, tender string, watches []made, events ...made) storeplay.Call {
		return do("CommitGardenDispatchWritesWithEvents", []made{commit}, seed, tender, watches, append([]made{}, events...), at("04"))
	}
	matchesScenes(t, "documents",
		aScene(t, "documents and events that commit together", nil,
			do("DocumentCollection", "test/space", "notes"), do("ListDocumentCollections"), do("ReadDocument", "test/space", "notes", "a"), define(notes), define(notes), define(more), do("DocumentCollection", "test/space", "notes"), do("ListDocumentCollections"),
			one(putting(notes, "a", `{"title":"A <b> & é","n":1.50}`, nil), fact("a.one", "x"), fact("a.two", "y")), one(putting(notes, "a", `{"title":"again"}`, 0)), one(putting(notes, "a", `{"title":"again"}`, 7), fact("a.one", "x")), one(putting(notes, "b", `{}`, 1)),
			one(putting(notes, "a", `{"title":"again"}`, 1)), one(deleting(notes, "b", nil), fact("a.one", "x")), one(deleting(notes, "b", 0)), one(deleting(notes, "a", 1)), one(putting(notes, "c", `{"title":7}`, nil)),
			all([]made{}, fact("a.one", "x")), all([]made{putting(notes, "b", `{"title":"B"}`, 0), putting(notes, "c", `{"title":"C"}`, nil), deleting(notes, "a", 2)}, fact("a.one", "x")),
			all([]made{putting(notes, "d", `{}`, nil), putting(notes, "b", `{}`, 9)}, fact("a.one", "x")), all([]made{deleting(notes, "x", nil), deleting(notes, "y", nil)}, fact("a.one", "x")),
			do("CommitDocumentWrite", putting(notes, "d", `{"n":2}`, nil)["write"], changedFact(notes, "d", false), at("05")),
			do("ReadDocument", "test/space", "notes", "b"), do("ReadDocument", "test/space", "notes", "a"), do("ReadAllDocuments", notes), do("CountDocuments", notes), do("GetDocument", notes, "b"), do("GetDocument", notes, "a"),
			define(plain), do("ReadAllDocuments", notes),
			do("DeleteDocumentCollection", "test/space", "more", collectionFact("removed", "test/space", "more", `,"documents":0`)), do("DeleteDocumentCollection", "test/space", "more", collectionFact("removed", "test/space", "more", `,"documents":0`)), do("Reopen"), do("CountDocuments", notes),
			do("DeleteDocumentCollection", "test/space", "notes", collectionFact("removed", "test/space", "notes", `,"documents":3`)), do("DocumentCollection", "test/space", "notes")),
		aScene(t, "questions about documents", nil,
			define(notes), all([]made{putting(notes, "a", `{"title":"Reading <b> words & é","n":1.50}`, nil), putting(notes, "b", `{"title":"reads a word","n":2}`, nil), putting(notes, "c", `{"n":2}`, nil), putting(notes, "d", `{"title":null,"n":"x"}`, nil)}),
			ask("ReadQuery", nil), ask("CountQuery", nil), ask("ReadQuery", made{"sort": made{"field": "n", "desc": true}, "limit": 2}), ask("ReadQuery", made{"sort": made{"field": "n", "desc": true}, "limit": 2, "after": "b"}), ask("ReadQuery", made{"after": "gone"}), ask("CountQuery", made{"after": "b"}),
			ask("ReadQuery", made{"filters": []made{{"field": "n", "op": "gte", "value": 1.5}, {"field": "title", "op": "eq", "value": "reads a word"}}}), ask("CountQuery", made{"filters": []made{{"field": "n", "op": "gte", "value": 1.5}}}),
			ask("ReadQuery", made{"filters": []made{{"field": "nothing", "op": "eq", "value": 1}}}), ask("ReadQuery", made{"filters": []made{{"field": "n", "op": "like", "value": 1}}}), ask("CountQuery", made{"filters": []made{{"field": "n", "op": "eq", "value": "x"}}}), ask("ReadQuery", made{"limit": -1}), ask("ReadQuery", made{"limit": 5000}), ask("ReadQuery", made{"sort": made{"field": "nothing"}}),
			do("ReadQuery", made{"namespace": "test/space", "collection": "nothing"}), do("CountQuery", made{"namespace": "test/space", "collection": "nothing"}),
			do("ReadDocumentsByID", notes, []string{}), do("ReadDocumentsByID", notes, []string{"a", "c", "x"}),
			do("MatchText", notes, []string{"read", "word"}, ""), do("MatchText", notes, []string{"read"}, "title"), do("MatchText", notes, []string{}, ""), do("MatchText", notes, []string{"read"}, "n"), do("MatchText", notes, []string{"nowhere"}, ""),
			do("TextSpans", notes, []string{"a", "b", "c"}, []string{"read", "word"}), do("TextSpans", notes, []string{}, []string{"read"}), do("TextSpans", notes, []string{"a"}, []string{})),
		aScene(t, "documents that a migration stored as bytes", append(aCollection(1, "test/space", "notes", "[]", "a", `{"title":"words","n":1}`, "b", `{"title":"other","n":2}`), inHome(`UPDATE doc_1 SET body = CAST(body AS BLOB) WHERE id = 'a'`, `UPDATE doc_1 SET body = CAST(x'7b227469746c65223a2261ff62227d' AS TEXT) WHERE id = 'b'`)...),
			do("ReadAllDocuments", plain), define(plain), do("GetDocument", plain, "a"), do("GetDocument", plain, "b"), ask("ReadQuery", made{"filters": []made{{"field": "title", "op": "eq", "value": "words"}}}), define(notes), do("MatchText", notes, []string{"words"}, ""), do("TextSpans", notes, []string{"a"}, []string{"words"})),
		aScene(t, "documents of a fenced home", nil,
			define(notes), one(putting(notes, "a", `{}`, nil)), do("Home.Fence"), define(notes), define(plain), define(more), do("DeleteDocumentCollection", "test/space", "notes", collectionFact("removed", "test/space", "notes", `,"documents":1`)),
			one(putting(notes, "a", `{}`, nil), fact("a.one", "x")), one(deleting(notes, "a", 0)), all([]made{}), do("CommitGardenDispatchWrites", []made{putting(notes, "a", `{}`, nil)}, watch("session:new", "s-old"), at("01")), do("ReadAllDocuments", notes),
			do("Lift"), one(putting(notes, "a", `{}`, 1)), define(more)),
		aScene(t, "dispatches with their watches", waits, define(notes),
			do("CommitGardenDispatchWrites", []made{putting(notes, "d1", `{}`, 0)}, watch("session:new", "s-old"), at("01")), do("CommitGardenDispatchWrites", []made{putting(notes, "d1", `{}`, 0)}, watch("session:other", "s-old"), at("01")),
			do("CommitGardenDispatchWrites", []made{putting(notes, "d2", `{}`, 0)}, watch("", "s-old"), at("01")), do("CommitGardenDispatchWrites", []made{putting(notes, "d3", `{}`, 0)}, watch("session:new", ""), at("01")), do("CommitGardenDispatchWrites", []made{}, watch("session:new", "s-9"), at("01")),
			do("CommitGardenDispatchWrites", []made{deleting(notes, "d9", nil)}, watch("session:new", "s-old"), at("02")),
			dispatch(putting(notes, "d1", `{}`, 9), "s-old", "session:new", []made{watch("session:new", "s-1")}, fact("a.one", "x")), do("Rows", "home.seed_waits"),
			dispatch(putting(notes, "d1", `{}`, 1), "s-old", "session:new", []made{watch("session:new", "s-old"), watch("member:amy", "s-old"), watch("", "s-old")}, fact("a.one", "x"), fact("a.two", "x")),
			dispatch(putting(notes, "d1", `{}`, 2), "s-same", "session:new", []made{}), dispatch(putting(notes, "d1", `{}`, 3), "s-ended", "session:new", []made{}), dispatch(putting(notes, "d1", `{}`, 4), "s-unknown", "session:new", []made{}),
			dispatch(deleting(notes, "d9", nil), "s-none", "", []made{}, fact("a.one", "x")), do("Rows", "home.seed_waits"), dispatch(deleting(notes, "d9", nil), "s-none", "", []made{watch("session:new", "s-none")}, fact("a.one", "x"))),
		aScene(t, "seeds", inHome(`INSERT INTO profiles (id, name, current_desktop_id, last_used_at, created_at) VALUES ('profile-work', 'Work', '', '', '2025-01-01T00:00:00Z')`), define(seeds),
			one(putting(seeds, "s-1", `{"id":"s-1","title":"t","status":"planted"}`, nil), fact("a.one", "x")),
			one(putting(seeds, "s-1", `{"id":"s-1","profile_id":"profile-work","title":"t","status":"planted","body":"text <b> é"}`, nil)), one(putting(seeds, "s-2", `{"id":"s-2","profile_id":"profile-work","title":"t","status":"planted","body":""}`, nil)),
			one(putting(seeds, "s-3", `{"id":"s-3","profile_id":"profile-work","title":"t","status":"planted"}`, nil)), do("ReadInlineSeedBodies", seeds)))
}

func TestTheStoresLiveDocsAreAsRustsTestsSay(t *testing.T) {
	do := storeplay.Do
	entry := func(kind, id string, more made) made {
		out := made{"kind": kind}
		if id != "" {
			out["op"] = made{"id": id}
		}
		for name, value := range more {
			out[name] = value
		}
		return out
	}
	add := func(path string, rev int, entry any) storeplay.Call {
		return do("AppendLiveDocOp", path, made{"rev": rev, "entry": entry}, made{"last": rev})
	}
	collab := func(on bool) made { return made{"active": on, "by": "<amy> & é"} }
	op := func(rev int, id, author, created string) made {
		return made{"rev": rev, "op_id": id, "client_id": "c", "ops": `[{"a":1}]`, "author": author, "created_at": created}
	}
	matchesScenes(t, "live_docs",
		aScene(t, "a live document", inHome(`INSERT INTO live_docs VALUES ('/broken', 1, 'not json', '{}')`),
			do("HasLiveDoc", "/a"), do("LiveDoc", "/a"), do("LiveDocCollab", "/a"), do("MaxLiveDocOpRev", "/a"), do("LiveDocOpsSince", "/a", 0), do("LiveDocCollab", "/broken"), do("ListCollabLiveDocs"), do("DeleteLiveDoc", "/broken"), do("ListCollabLiveDocs"),
			do("WriteLiveDoc", "/a", 1, made{"text": "A <b> é"}, "null"), do("HasLiveDoc", "/a"), do("LiveDoc", "/a"), do("LiveDocCollab", "/a"),
			add("/a", 1, entry("edit", "o-1", nil)), add("/a", 2, entry("edit", "o-2", nil)), add("/a", 2, entry("edit", "o-2", nil)), add("/a", 3, entry("collab", "", made{"collab": collab(true)})), add("/a", 4, entry("collab", "", nil)),
			do("LiveDoc", "/a"), do("LiveDocCollab", "/a"), do("ListCollabLiveDocs"), do("LiveDocOpsSince", "/a", 0), do("LiveDocOpsSince", "/a", 3), do("MaxLiveDocOpRev", "/a"),
			do("FindLiveDocOpByID", "/a", "o-1"), do("FindLiveDocOpByID", "/a", "o-9"), do("FindLiveDocOpByID", "/a", ""), do("SetLiveDocReconcile", "/a", made{"why": "x"}), do("SetLiveDocReconcile", "/nothing", "{}"),
			do("WriteLiveDoc", "/a", 4, made{"text": "B", "collab": collab(true)}, "{}"), do("ListCollabLiveDocs"), do("LiveDocCollab", "/a"), do("WriteLiveDoc", "/a", 4, made{"collab": collab(false)}, "{}"), do("ListCollabLiveDocs"),
			do("CloseLiveDocKeepOps", "/a"), do("HasLiveDoc", "/a"), do("LiveDocOpsSince", "/a", 0), do("FindLiveDocOpByID", "/a", "o-2"), add("/a", 7, "not json"), do("FindLiveDocOpByID", "/a", "o-2"), do("CloseLiveDocKeepOps", "/a"), do("DeleteLiveDoc", "/a"), do("LiveDocOpsSince", "/a", 0)),
		aScene(t, "old operations go", inHome("WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 505) INSERT INTO live_doc_ops SELECT '/kept', i, json_object('op', json_object('id', CASE i % 100 WHEN 0 THEN '' ELSE 'o-' || i END)) FROM n"),
			do("WriteLiveDoc", "/a", 2, "{}", "{}"), add("/a", 1, "{}"), add("/a", 2, "{}"), add("/a", 3, "{}"), add("/a", 502, "{}"), do("LiveDocOpsSince", "/a", 0), add("/a", 503, "{}"), do("LiveDocOpsSince", "/a", 0),
			do("WriteLiveDoc", "/a", 503, "{}", "{}"), do("LiveDocOpsSince", "/a", 0), do("WriteLiveDoc", "/a", 504, "{}", "{}"), add("/a", 1003, "{}"), do("LiveDocOpsSince", "/a", 0),
			do("WriteLiveDoc", "/kept", 1, "{}", "{}"), do("CloseLiveDocKeepOps", "/kept"), do("MaxLiveDocOpRev", "/kept")),
		aScene(t, "live documents move", nil,
			do("WriteLiveDoc", "/dir/a", 1, "{}", "{}"), do("WriteLiveDoc", "/dir/b", 1, "{}", "{}"), do("WriteLiveDoc", "/dirt", 1, "{}", "{}"), add("/dir/a", 1, "{}"), add("/dir/b", 1, "{}"), add("/dir/b", 2, "{}"),
			do("LiveDocPathsAt", []string{}), do("LiveDocPathsAt", []string{"/dir"}), do("LiveDocPathsAt", []string{"/dir/a", "/dir", "/dirt", "/x <y>"}), do("MoveLiveDoc", "/dir/a", "/dir/b"), do("LiveDoc", "/dir/b"), do("HasLiveDoc", "/dir/a"), do("MoveLiveDoc", "/nothing", "/dirt"), do("LiveDocPathsAt", []string{"/dir", "/dirt"}),
			do("Home.Fence"), do("DeleteLiveDoc", "/dir/b"), add("/dir/b", 9, "{}"), do("LiveDoc", "/dir/b"), do("Lift"), do("DeleteLiveDoc", "/dir/b")),
		aScene(t, "notes and what attn keeps beside them", inHome("WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 4) INSERT INTO attndoc_sidecar_ops SELECT 'p', 'many', i, 'o-' || i, 'c', '[]', '{}', '' FROM n"),
			do("AttnDocSidecar", "p", "a"), do("SaveAttnDocSidecar", "p", "a", 1, ""), do("AttnDocSidecar", "p", "a"), do("SaveAttnDocSidecar", "p", "a", 2, made{"t": "<b>"}), do("AttnDocSidecar", "p", "a"), do("AttnDocSidecar", "q", "a"),
			do("AppendAttnDocSidecarOp", "p", "a", op(3, "o-3", "", ""), ""), do("AppendAttnDocSidecarOp", "p", "a", op(3, "o-3", "", ""), made{}), do("AppendAttnDocSidecarOp", "p", "a", op(4, "o-4", `{"n":"é"}`, "2025-01-01T00:00:00Z"), made{"n": 4}), do("AttnDocSidecar", "p", "a"),
			do("AttnDocSidecarOpsSince", "p", "a", 0), do("AttnDocSidecarOpsSince", "p", "a", 3), do("AttnDocSidecarOpsSince", "q", "a", 0), do("FindAttnDocSidecarOpByID", "p", "a", "o-3"), do("FindAttnDocSidecarOpByID", "p", "a", "o-9"),
			do("AppendAttnDocSidecarOp", "p", "many", op(502, "o-502", "", "x"), made{}), do("AttnDocSidecarOpsSince", "p", "many", 0), do("SaveAttnDocSidecar", "p", "b", 1, made{}), do("DeleteAttnDocSidecar", "p", "a"), do("DeleteAttnDocSidecar", "p", "a"), do("AttnDocSidecar", "p", "a"), do("AttnDocSidecarOpsSince", "p", "a", 0),
			do("Home.Fence"), do("SaveAttnDocSidecar", "p", "b", 9, made{}), do("AppendAttnDocSidecarOp", "p", "b", op(9, "o-9", "", ""), made{}), do("DeleteAttnDocSidecar", "p", "b")))
}
