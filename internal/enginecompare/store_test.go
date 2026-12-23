package enginecompare_test

import (
	"bufio"
	"bytes"
	"database/sql"
	"encoding/json"
	"errors"
	"fmt"
	"os"
	"os/exec"
	"path/filepath"
	"sort"
	"strings"
	"testing"
	"time"

	"github.com/victorarias/attn/internal/docstore"
	"github.com/victorarias/attn/internal/store"
)

// request is one call of a store, as the example answer_store reads it.
type request struct {
	Op         string               `json:"op"`
	Namespace  string               `json:"namespace,omitempty"`
	Collection string               `json:"collection,omitempty"`
	Fields     []docstore.FieldSpec `json:"fields,omitempty"`
	Text       []string             `json:"text,omitempty"`
	ID         string               `json:"id,omitempty"`
	IDs        []string             `json:"ids,omitempty"`
	Words      []string             `json:"words,omitempty"`
	Key        string               `json:"key,omitempty"`
	Query      asked                `json:"query"`
	Writes     []write              `json:"writes,omitempty"`
	Now        string               `json:"now,omitempty"`
	Cursor     int64                `json:"cursor,omitempty"`
	Through    int64                `json:"through,omitempty"`
	Limit      int                  `json:"limit,omitempty"`
	Name       string               `json:"name,omitempty"`
	Subjects   []string             `json:"subjects,omitempty"`
	Cutoffs    []string             `json:"cutoffs,omitempty"`
	Names      []string             `json:"names,omitempty"`
	Enabled    bool                 `json:"enabled,omitempty"`
}

// write without a body deletes.
type write struct {
	ID       string  `json:"id"`
	Body     *string `json:"body,omitempty"`
	Expected *int64  `json:"expected,omitempty"`
}

type goStore struct{ *store.Store }

func stamp(at time.Time) any {
	if at.IsZero() {
		return nil
	}
	return at.UTC().Format(docstore.TimeFormat)
}

func told(d docstore.Document) any {
	return map[string]any{"id": d.ID, "body": string(d.Body), "rev": d.Rev,
		"created_at": d.CreatedAt.UTC().Format(docstore.TimeFormat), "updated_at": d.UpdatedAt.UTC().Format(docstore.TimeFormat)}
}

func toldAll(documents []docstore.Document) []any {
	out := []any{}
	for _, d := range documents {
		out = append(out, told(d))
	}
	return out
}

func toldEvents(events []store.BusEvent) []any {
	out := []any{}
	for _, e := range events {
		out = append(out, []any{e.Seq, e.Name, e.Subject, e.Payload, e.Source, stamp(e.CreatedAt)})
	}
	return out
}

func toldConsumer(c store.BusConsumer) any {
	return []any{c.Name, c.Cursor, c.Filter, c.Enabled, stamp(c.UpdatedAt)}
}

func fact(name, subject string, payload any) store.BusEvent {
	raw, err := json.Marshal(payload)
	if err != nil {
		panic(err)
	}
	return store.BusEvent{Name: name, Subject: subject, Payload: string(raw)}
}

func undeclared(r request) error {
	return &docstore.UndeclaredCollectionError{Namespace: r.Namespace, Collection: r.Collection}
}

func (s goStore) documents(r request) (any, error) {
	schema := docstore.CollectionSchema{Namespace: r.Namespace, Collection: r.Collection, Fields: r.Fields, Text: r.Text}
	declared := func() (docstore.CollectionSchema, error) {
		found, ok, err := s.DocumentCollection(r.Namespace, r.Collection)
		if err == nil && !ok {
			err = undeclared(r)
		}
		if err != nil {
			return docstore.CollectionSchema{}, err
		}
		return *found, nil
	}
	target := docstore.Target(r.Namespace, r.Collection)
	switch r.Op {
	case "define":
		return s.DefineDocumentCollection(schema, time.Now(), fact("document.collection.redeclared", target, struct {
			Namespace  string `json:"namespace"`
			Collection string `json:"collection"`
		}{r.Namespace, r.Collection}))
	case "undefine":
		return s.DeleteDocumentCollection(r.Namespace, r.Collection, func(documents int) store.BusEvent {
			return fact("document.collection.removed", target, struct {
				Namespace  string `json:"namespace"`
				Collection string `json:"collection"`
				Documents  int    `json:"documents"`
			}{r.Namespace, r.Collection, documents})
		})
	case "collections":
		listed, err := s.ListDocumentCollections()
		out := []any{}
		for _, c := range listed {
			out = append(out, []any{c.Namespace, c.Collection, append([]docstore.FieldSpec{}, c.Fields...), append([]string{}, c.Text...)})
		}
		return out, err
	case "commit":
		schema, err := declared()
		if err != nil {
			return nil, err
		}
		var commits []store.DocumentCommit
		for _, w := range r.Writes {
			commit := store.DocumentWrite{Schema: schema, ID: w.ID, Delete: w.Body == nil, Expected: w.Expected}
			if w.Body != nil {
				commit.Body = []byte(*w.Body)
			}
			commits = append(commits, store.DocumentCommit{Write: commit, Fact: store.DocumentChangedFact(r.Namespace, r.Collection, w.ID, w.Body == nil)})
		}
		results, err := s.CommitDocumentWrites(commits, at(r.Now))
		out := []any{}
		for _, result := range results {
			out = append(out, []any{result.Rev, result.Seq, result.Changed})
		}
		return out, err
	case "all":
		schema, err := declared()
		if err != nil {
			return nil, err
		}
		documents, err := s.ReadAllDocuments(schema)
		sort.Slice(documents, func(i, j int) bool { return documents[i].ID < documents[j].ID })
		return toldAll(documents), err
	case "count":
		schema, err := declared()
		if err != nil {
			return nil, err
		}
		return s.CountDocuments(schema)
	case "by_id":
		schema, err := declared()
		if err != nil {
			return nil, err
		}
		found, err := s.ReadDocumentsByID(schema, r.IDs)
		out := map[string]any{}
		for id, d := range found {
			out[id] = told(d)
		}
		return out, err
	case "read":
		read, ok, err := s.ReadDocument(r.Namespace, r.Collection, r.ID)
		if err == nil && !ok {
			err = undeclared(r)
		}
		if err != nil {
			return nil, err
		}
		if read.Document == nil {
			return []any{nil, read.AsOfSeq}, nil
		}
		return []any{told(*read.Document), read.AsOfSeq}, nil
	case "query", "count_query":
		query, err := r.Query.query(r.Namespace, r.Collection)
		if err != nil {
			return nil, err
		}
		if r.Op == "count_query" {
			read, ok, err := s.CountQuery(query)
			if err == nil && !ok {
				err = undeclared(r)
			}
			return []any{read.Count, read.AsOfSeq}, err
		}
		read, ok, err := s.ReadQuery(query)
		if err == nil && !ok {
			err = undeclared(r)
		}
		return []any{toldAll(read.Documents), read.AsOfSeq}, err
	case "match":
		found, err := s.MatchText(schema, r.Words, r.Key)
		sort.Slice(found, func(i, j int) bool { return found[i].ID < found[j].ID })
		out := []any{}
		for _, m := range found {
			out = append(out, []any{m.ID, m.Key, stamp(m.CreatedAt), m.Score, m.Carries})
		}
		return out, err
	case "spans":
		quotes, err := s.TextSpans(schema, r.IDs, r.Words)
		out := map[string]any{}
		for id, q := range quotes {
			spans := [][][2]int{}
			for _, field := range q.Spans {
				spans = append(spans, append([][2]int{}, field...))
			}
			out[id] = []any{q.Text, spans}
		}
		return out, err
	}
	return nil, fmt.Errorf("no request is called %q", r.Op)
}

func (s goStore) log(r request) (any, error) {
	switch r.Op {
	case "since":
		events, err := s.BusEventsSince(r.Cursor, r.Limit)
		return toldEvents(events), err
	case "named_between":
		events, err := s.BusEventsNamedBetween(r.Cursor, r.Through, r.Name, r.Limit)
		return toldEvents(events), err
	case "about":
		events, err := s.BusEventsAbout(r.Name, r.Subjects, r.Cursor, r.Through)
		return toldEvents(events), err
	case "newest_at":
		newest, err := s.NewestBusEventAt()
		return stamp(newest), err
	case "time_at":
		found, _, err := s.BusEventTimeAt(r.Cursor)
		return stamp(found), err
	case "bounds":
		earliest, head, err := s.BusBounds()
		return []any{earliest, head}, err
	case "pending_bytes":
		return s.BusPendingBytes(r.Cursor)
	case "producers":
		var cutoffs []time.Time
		for _, cutoff := range r.Cutoffs {
			cutoffs = append(cutoffs, at(cutoff))
		}
		producers, err := s.BusProducers(cutoffs)
		out := []any{}
		for _, p := range producers {
			out = append(out, []any{p.Name, p.Events, p.Bytes, p.Subjects, p.Recent})
		}
		return out, err
	case "consumers":
		consumers, err := s.ListBusConsumers()
		out := []any{}
		for _, c := range consumers {
			out = append(out, toldConsumer(c))
		}
		return out, err
	case "consumer":
		c, ok, err := s.GetBusConsumer(r.Name)
		if !ok {
			return nil, err
		}
		return toldConsumer(c), err
	case "set_cursor":
		return s.SetBusConsumerCursor(r.Name, r.Cursor, at(r.Now))
	case "set_enabled":
		return s.SetBusConsumerEnabled(r.Name, r.Enabled, at(r.Now))
	case "trim":
		return s.TrimBusEvents(at(r.Now))
	case "compact":
		return s.CompactBusEvents(r.Names, r.Cursor)
	}
	return nil, fmt.Errorf("no request is called %q", r.Op)
}

func (s goStore) answer(t *testing.T, r request) any {
	t.Helper()
	ask := s.documents
	if r.Namespace == "" && r.Op != "collections" {
		ask = s.log
	}
	answer, err := ask(r)
	if err != nil {
		kind := "other"
		switch {
		case docstore.IsConflict(err):
			kind = "conflict"
		case docstore.IsUndeclaredCollection(err):
			kind = "undeclared"
		case docstore.IsInvalidQuery(err):
			kind = "invalid"
		}
		answer = map[string]any{"kind": kind, "error": err.Error()}
	}
	raw, err := json.Marshal(answer)
	if err != nil {
		t.Fatal(err)
	}
	return decoded(string(raw))
}

// asking answers each request from Go's store and keeps it for Rust's.
type asking struct {
	t        *testing.T
	store    goStore
	requests []request
	answers  []any
}

func (a *asking) ask(r request) any {
	a.t.Helper()
	answer := a.store.answer(a.t, r)
	a.requests = append(a.requests, r)
	a.answers = append(a.answers, answer)
	return answer
}

func (a *asking) readLog(s source) {
	first, head := s.events[0].seq, s.newest().seq
	const page = 5000
	for cursor := int64(0); cursor < head; {
		events := a.ask(request{Op: "since", Cursor: cursor, Limit: page}).([]any)
		if len(events) == 0 {
			break
		}
		last, err := events[len(events)-1].([]any)[0].(json.Number).Int64()
		if err != nil {
			a.t.Fatal(err)
		}
		cursor = last
	}
	names, subjects := map[string]bool{}, map[string][]string{}
	for _, e := range s.events {
		names[e.name] = true
		if len(subjects[e.name]) < 30 {
			subjects[e.name] = append(subjects[e.name], e.subject)
		}
	}
	middle := first + (head-first)/2
	for _, name := range sortedKeys(names) {
		a.ask(request{Op: "named_between", Name: name, Cursor: 0, Through: head, Limit: 200})
		a.ask(request{Op: "named_between", Name: strings.SplitN(name, ".", 2)[0] + ".*", Cursor: middle, Through: head, Limit: 200})
		a.ask(request{Op: "about", Name: name, Subjects: subjects[name], Cursor: 0, Through: middle})
		a.ask(request{Op: "about", Name: name, Subjects: append(subjects[name], "nobody"), Cursor: middle, Through: head})
	}
	a.ask(request{Op: "about", Name: "setting.changed", Through: head})
	a.ask(request{Op: "newest_at"})
	a.ask(request{Op: "bounds"})
	a.ask(request{Op: "consumers"})
	for step := int64(0); step <= 40; step++ {
		cursor := first - 1 + (head+1-first)*step/40
		a.ask(request{Op: "time_at", Cursor: cursor})
		a.ask(request{Op: "pending_bytes", Cursor: cursor})
	}
	a.ask(request{Op: "time_at", Cursor: head + 1})
	newest := at(s.newest().created)
	a.ask(request{Op: "producers"})
	a.ask(request{Op: "producers", Cutoffs: []string{stampOf(newest.Add(-time.Hour)), stampOf(newest.Add(-24 * time.Hour)), stampOf(newest.Add(-7 * 24 * time.Hour))}})
}

func stampOf(at time.Time) string { return at.UTC().Format(docstore.TimeFormat) }

func (a *asking) readCollection(c collection) {
	on := func(op string) request { return request{Op: op, Namespace: c.namespace, Collection: c.name} }
	a.ask(on("all"))
	a.ask(on("count"))
	var ids []string
	const single, together = 1000, 50
	for n, d := range c.documents {
		ids = append(ids, d.id)
		if n < single {
			read := on("read")
			read.ID = d.id
			a.ask(read)
		}
	}
	for _, id := range []string{"no-such-document", "not an id", ""} {
		read := on("read")
		read.ID = id
		a.ask(read)
	}
	for from := 0; from < len(ids); from += together {
		read := on("by_id")
		read.IDs = append([]string{"no-such-document"}, ids[from:min(from+together, len(ids))]...)
		a.ask(read)
	}
	a.ask(on("by_id"))
	for _, query := range singlePages(c) {
		for _, op := range []string{"query", "count_query"} {
			r := on(op)
			r.Query = query
			a.ask(r)
		}
	}
	const pages = 25
	for _, sort := range sorts(c) {
		query := asked{Sort: sort, Limit: 1 + len(c.documents)/(pages-4)}
		for range pages {
			r := on("query")
			r.Query = query
			page, ok := a.ask(r).([]any)
			if !ok {
				break
			}
			documents := page[0].([]any)
			if len(documents) == 0 {
				break
			}
			query.After = documents[len(documents)-1].(map[string]any)["id"].(string)
		}
	}
	a.search(c, on)
}

func (a *asking) search(c collection, on func(string) request) {
	match := on("match")
	match.Words = []string{"open"}
	a.ask(match)
	if len(c.text) == 0 {
		return
	}
	a.ask(on("match"))
	key := ""
	for _, field := range c.fields {
		if field.Type == docstore.FieldString {
			key = field.Name
		}
		match.Key = field.Name
		a.ask(match)
	}
	match.Key = "no_such_field"
	a.ask(match)
	for n := 0; n < len(c.documents); n += 1 + len(c.documents)/60 {
		var body map[string]json.RawMessage
		if json.Unmarshal([]byte(c.documents[n].body), &body) != nil {
			continue
		}
		var text string
		_ = json.Unmarshal(body[c.text[0]], &text)
		found := docstore.Words(text)
		for from := 0; from < len(found) && from < 12; from += 3 {
			words := found[from:min(from+1+from/3, len(found))]
			match := on("match")
			match.Words, match.Key = words, key
			a.ask(match)
			match.Key = ""
			hits, ok := a.ask(match).([]any)
			if !ok {
				continue
			}
			spans := on("spans")
			spans.Words = words
			for _, hit := range hits[:min(len(hits), 20)] {
				spans.IDs = append(spans.IDs, hit.([]any)[0].(string))
			}
			a.ask(spans)
		}
	}
}

// writeCollection writes the documents again under a made-up name: first all of them, then changes, refusals and removals.
func (a *asking) writeCollection(n int, c collection, now time.Time) {
	namespace, name := "compare/written", fmt.Sprintf("c%d", n)
	tick := func() string {
		now = now.Add(time.Second + time.Nanosecond)
		return stampOf(now)
	}
	on := func(op string) request { return request{Op: op, Namespace: namespace, Collection: name} }
	commit := func(writes ...write) {
		r := on("commit")
		r.Writes, r.Now = writes, tick()
		a.ask(r)
	}
	define := func(fields []docstore.FieldSpec, text []string) {
		r := on("define")
		r.Fields, r.Text = fields, text
		a.ask(r)
	}
	expected := func(rev int64) *int64 { return &rev }
	commit(write{ID: "too-early", Body: &c.documents[0].body})
	define(c.fields, c.text)
	define(c.fields, c.text)
	const together = 10
	for from := 0; from < len(c.documents); from += together {
		var writes []write
		for _, d := range c.documents[from:min(from+together, len(c.documents))] {
			writes = append(writes, write{ID: d.id, Body: &d.body})
		}
		commit(writes...)
	}
	some := c.documents[:min(len(c.documents), 60)]
	for n, d := range some {
		other := some[len(some)-1-n]
		switch n % 6 {
		case 0:
			commit(write{ID: d.id, Body: &other.body, Expected: expected(1)})
		case 1:
			commit(write{ID: d.id, Body: &other.body, Expected: expected(7)})
		case 2:
			commit(write{ID: d.id, Body: &other.body, Expected: expected(0)})
		case 3:
			commit(write{ID: d.id})
			commit(write{ID: d.id})
			commit(write{ID: d.id, Body: &d.body, Expected: expected(1)})
			commit(write{ID: d.id, Body: &d.body, Expected: expected(0)})
		case 4:
			commit(write{ID: d.id, Expected: expected(5)})
			commit(write{ID: d.id, Expected: expected(1)})
		case 5:
			commit(write{ID: d.id, Body: &d.body}, write{ID: other.id, Body: &d.body, Expected: expected(99)})
		}
	}
	a.ask(on("all"))
	a.search(c, on)
	if len(c.fields) > 0 {
		define(c.fields[1:], c.text)
		a.ask(on("all"))
		define(append(c.fields[1:len(c.fields):len(c.fields)], docstore.FieldSpec{Name: "extra", Type: docstore.FieldNumber}), nil)
		a.search(c, on)
		define(c.fields, c.text)
		a.search(c, on)
		define([]docstore.FieldSpec{{Name: "twice", Type: "string"}, {Name: "twice", Type: "string"}}, nil)
		define([]docstore.FieldSpec{{Name: "created_at", Type: "string"}}, nil)
		define([]docstore.FieldSpec{{Name: "date", Type: "date"}}, nil)
	}
	if n%2 == 0 {
		a.ask(on("undefine"))
		a.ask(on("undefine"))
	}
}

func (a *asking) moveLog(s source) {
	first, head := s.events[0].seq, s.newest().seq
	now := s.newest().created
	middle := s.events[len(s.events)/2]
	name := sortedKeys(durableConsumers)[0]
	a.ask(request{Op: "trim", Now: s.events[0].created})
	a.ask(request{Op: "set_cursor", Name: name, Cursor: first + (head-first)/4, Now: now})
	a.ask(request{Op: "trim", Now: middle.created})
	a.ask(request{Op: "bounds"})
	a.ask(request{Op: "set_enabled", Name: name, Enabled: false, Now: now})
	a.ask(request{Op: "set_cursor", Name: name, Cursor: head, Now: now})
	a.ask(request{Op: "set_enabled", Name: "nobody", Enabled: true, Now: now})
	a.ask(request{Op: "consumer", Name: name})
	a.ask(request{Op: "consumer", Name: "nobody"})
	a.ask(request{Op: "trim", Now: middle.created})
	a.ask(request{Op: "bounds"})
	a.ask(request{Op: "compact", Names: []string{"worktree.state.changed", "setting.changed"}, Cursor: head - 1000})
	a.ask(request{Op: "compact", Names: []string{"document.changed"}, Cursor: head + 1000})
	a.ask(request{Op: "compact", Cursor: head})
	a.ask(request{Op: "producers"})
	a.ask(request{Op: "consumers"})
}

func freshHome(t *testing.T, dir string, s source) string {
	t.Helper()
	path := filepath.Join(dir, "home.db")
	if err := os.MkdirAll(dir, 0o700); err != nil {
		t.Fatal(err)
	}
	made, err := store.NewWithDB(path)
	if err != nil {
		t.Fatal(err)
	}
	if err := made.Close(); err != nil {
		t.Fatal(err)
	}
	db := open(t, path)
	loadEvents(t, db, s)
	execute(t, db, "PRAGMA wal_checkpoint(TRUNCATE)")
	if err := db.Close(); err != nil {
		t.Fatal(err)
	}
	return path
}

// loadDocuments puts each document in its table as it stood, under its real name. No daemon ever runs on this database.
func loadDocuments(t *testing.T, path string, s source) {
	t.Helper()
	made, err := store.NewWithDB(path)
	if err != nil {
		t.Fatal(err)
	}
	for _, c := range s.collections {
		if _, err := made.DefineDocumentCollection(docstore.CollectionSchema{Namespace: c.namespace, Collection: c.name, Fields: c.fields}, time.Now()); err != nil {
			t.Fatal(err)
		}
	}
	listed, err := made.ListDocumentCollections()
	if err != nil {
		t.Fatal(err)
	}
	if err := made.Close(); err != nil {
		t.Fatal(err)
	}
	tables := map[string]string{}
	for _, c := range listed {
		tables[docstore.Target(c.Namespace, c.Collection)] = c.Table
	}
	db := open(t, path)
	defer db.Close()
	tx, err := db.Begin()
	if err != nil {
		t.Fatal(err)
	}
	for _, c := range s.collections {
		for _, d := range c.documents {
			execute(t, tx, "INSERT INTO "+tables[docstore.Target(c.namespace, c.name)]+" (id, body, rev, created_at, updated_at) VALUES (?, ?, ?, ?, ?)",
				d.id, d.body, d.rev, d.created, d.updated)
		}
	}
	if err := tx.Commit(); err != nil {
		t.Fatal(err)
	}
	execute(t, db, "PRAGMA wal_checkpoint(TRUNCATE)")
}

// contents are the rows of the document store and the event log, or only those of the namespaces that start with under.
func contents(t *testing.T, path, under string) map[string][]any {
	t.Helper()
	db := open(t, "file:"+path+"?mode=ro")
	defer db.Close()
	row := func(r *sql.Rows, out *[]any) error {
		columns, err := r.Columns()
		if err != nil {
			return err
		}
		*out = make([]any, len(columns))
		into := make([]any, len(columns))
		for n := range *out {
			into[n] = &(*out)[n]
		}
		if err := r.Scan(into...); err != nil {
			return err
		}
		for n, value := range *out {
			switch value := value.(type) {
			case []byte:
				(*out)[n] = string(value)
			case int64:
				(*out)[n] = json.Number(fmt.Sprint(value))
			case float64:
				(*out)[n] = fmt.Sprint(value)
			}
		}
		return nil
	}
	out := map[string][]any{}
	keep := func(table, query string, args ...any) {
		for _, found := range rows(t, db, row, query, args...) {
			out[table] = append(out[table], found)
		}
	}
	if under == "" {
		// A declaration is stamped with each engine's own clock.
		keep("events", "SELECT seq, name, subject, payload, source, CASE WHEN name LIKE 'document.collection.%' THEN '' ELSE created_at END FROM bus_events ORDER BY seq")
		keep("consumers", "SELECT name, cursor, filter, enabled, updated_at FROM bus_consumers ORDER BY name")
		keep("schema", "SELECT name, sql FROM sqlite_master WHERE name GLOB 'doc*' OR name GLOB '*document*' OR name GLOB 'bus_*' ORDER BY name")
	} else {
		// zz-last is the one document that only Rust takes.
		keep("events", "SELECT name, subject, payload, source FROM bus_events WHERE subject LIKE ? || '%' AND subject NOT LIKE '%/zz-last' ORDER BY seq", under)
	}
	keep("collections", "SELECT namespace, collection, fields_json, text_json FROM document_collections WHERE namespace LIKE ? || '%' ORDER BY namespace, collection", under)
	type declared struct{ target, table, text string }
	for _, c := range rows(t, db, func(r *sql.Rows, c *declared) error { return r.Scan(&c.target, &c.table, &c.text) },
		"SELECT namespace || '/' || collection, 'doc_' || id, text_json FROM document_collections WHERE namespace LIKE ? || '%' ORDER BY namespace, collection", under) {
		if under == "" {
			keep("documents", "SELECT ?, * FROM "+c.table+" ORDER BY id", c.target)
		} else {
			keep("documents", "SELECT ?, id, body, rev, created_at = updated_at FROM "+c.table+" WHERE id <> 'zz-last' ORDER BY id", c.target)
		}
		if strings.HasPrefix(c.text, "[") && c.text != "[]" {
			keep("text rows", "SELECT ?, * FROM "+c.table+"_text ORDER BY id", c.target)
		}
	}
	return out
}

func (r *report) compareContents(goPath, rustPath, under string) {
	r.t.Helper()
	left, right := contents(r.t, goPath, under), contents(r.t, rustPath, under)
	for _, table := range []string{"events", "consumers", "collections", "documents", "text rows", "schema"} {
		if len(left[table]) != len(right[table]) {
			r.compare("rows of "+table, nil, left[table], right[table])
			continue
		}
		for n := range left[table] {
			r.compare("row of "+table, n, left[table][n], right[table][n])
		}
	}
}

func TestBothStoresAnswerAlike(t *testing.T) {
	work, answerStore := setting(t, "ATTN_COMPARE_DIR"), setting(t, "ATTN_COMPARE_ANSWER_STORE")
	s := readSource(t)
	dir, err := os.MkdirTemp(work, "stores-")
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = os.RemoveAll(dir) })
	goPath, rustPath := freshHome(t, filepath.Join(dir, "go"), s), filepath.Join(dir, "rust", "home.db")
	loadDocuments(t, goPath, s)
	loaded, err := os.ReadFile(goPath)
	if err != nil {
		t.Fatal(err)
	}
	if err := errors.Join(os.Mkdir(filepath.Dir(rustPath), 0o700), os.WriteFile(rustPath, loaded, 0o600)); err != nil {
		t.Fatal(err)
	}

	opened, err := store.NewWithDB(goPath)
	if err != nil {
		t.Fatal(err)
	}
	a := &asking{t: t, store: goStore{opened}}
	a.readLog(s)
	for _, c := range s.collections {
		a.ask(request{Op: "define", Namespace: c.namespace, Collection: c.name, Fields: c.fields, Text: c.text})
	}
	a.ask(request{Op: "collections"})
	for _, c := range s.collections {
		a.readCollection(c)
	}
	for n, c := range s.collections {
		a.writeCollection(n, c, at(s.newest().created))
	}
	a.ask(request{Op: "collections"})
	a.moveLog(s)
	if err := opened.Close(); err != nil {
		t.Fatal(err)
	}

	var requests bytes.Buffer
	encoder := json.NewEncoder(&requests)
	for _, r := range a.requests {
		if err := encoder.Encode(r); err != nil {
			t.Fatal(err)
		}
	}
	asked, answered := filepath.Join(dir, "requests.jsonl"), filepath.Join(dir, "answers.jsonl")
	if err := os.WriteFile(asked, requests.Bytes(), 0o600); err != nil {
		t.Fatal(err)
	}
	if out, err := exec.Command(answerStore, rustPath, asked, answered).CombinedOutput(); err != nil {
		t.Fatalf("answer_store: %v: %s", err, out)
	}
	file, err := os.Open(answered)
	if err != nil {
		t.Fatal(err)
	}
	defer file.Close()
	report := newReport(t, work)
	lines := bufio.NewReader(file)
	for n, r := range a.requests {
		line, err := lines.ReadString('\n')
		if err != nil {
			t.Fatalf("Rust answered %d of %d requests: %v", n, len(a.requests), err)
		}
		report.compare(r.Op, r, a.answers[n], decoded(line))
	}
	report.compareContents(goPath, rustPath, "")
	report.finish()
}
