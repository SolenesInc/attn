// Package enginecompare_test compares the Go and the Rust engine of the document store and the event log on the same
// documents and events. It is run by hand, on an extract of a home database that extract.sh makes, and needs:
//
//	ATTN_COMPARE_SOURCE        the extract
//	ATTN_COMPARE_DIR           a private folder for the worlds and for the differences, which hold the user's texts
//	ATTN_COMPARE_ANSWER_STORE  the example answer_store of rust/attn-rt, built
//	ATTN_COMPARE_ATTN          attn, beside the Rust attnd
//
// ATTN_COMPARE_ANSWER_CALLS, the example answer_calls of rust/attn-store, is for the calls on the whole store, which are
// made up. They need ATTN_COMPARE_DIR and nothing else.
//
// ATTN_COMPARE_CLOUDLINK_HOME, the example cloudlink_home of rust/attn-network, is for the tests that speak to a Rust home
// as a phone. They need nothing else.
//
// A collection without documents gets made-up ones.
package enginecompare_test

import (
	"bufio"
	"cmp"
	"crypto/sha256"
	"database/sql"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"math"
	"os"
	"path/filepath"
	"regexp"
	"slices"
	"sort"
	"strings"
	"testing"
	"time"
	"unicode/utf8"

	_ "github.com/mattn/go-sqlite3"

	"github.com/victorarias/attn/internal/docstore"
	"github.com/victorarias/attn/internal/testworld"
)

func TestMain(m *testing.M) {
	os.Exit(testworld.Main(m, "ATTN_PTY_SKIP_STARTUP_PROBE=1"))
}

type collection struct {
	namespace, name string
	fields          []docstore.FieldSpec
	text            []string
	storedText      string
	documents       []document
	madeUp          bool
}

type document struct {
	id, body         string
	rev              int64
	created, updated string
}

type event struct {
	seq                                     int64
	name, subject, payload, source, created string
}

// size counts characters, as the status does.
func (e event) size() int64 {
	size := 0
	for _, text := range []string{e.name, e.subject, e.payload, e.source, e.created} {
		size += utf8.RuneCountInString(text)
	}
	return int64(size)
}

type source struct {
	collections []collection
	events      []event
}

func (s source) newest() event { return s.events[len(s.events)-1] }

// between are the events from one place in the log up to another, without the last.
func (s source) between(from, to int64) []event {
	place := func(seq int64) int {
		n, _ := slices.BinarySearchFunc(s.events, seq, func(e event, seq int64) int { return cmp.Compare(e.seq, seq) })
		return n
	}
	return s.events[place(from):max(place(from), place(to))]
}

func setting(t *testing.T, name string) string {
	t.Helper()
	value := os.Getenv(name)
	if value == "" {
		t.Skipf("%s is not set: see the package comment", name)
	}
	return value
}

func open(t *testing.T, dsn string) *sql.DB {
	t.Helper()
	db, err := sql.Open("sqlite3", dsn)
	if err != nil {
		t.Fatal(err)
	}
	db.SetMaxOpenConns(1)
	return db
}

func rows[T any](t *testing.T, db *sql.DB, scan func(*sql.Rows, *T) error, query string, args ...any) []T {
	t.Helper()
	found, err := db.Query(query, args...)
	if err != nil {
		t.Fatal(err)
	}
	defer found.Close()
	var out []T
	for found.Next() {
		var row T
		if err := scan(found, &row); err != nil {
			t.Fatal(err)
		}
		out = append(out, row)
	}
	if err := found.Err(); err != nil {
		t.Fatal(err)
	}
	return out
}

func execute(t *testing.T, db interface {
	Exec(string, ...any) (sql.Result, error)
}, query string, args ...any) {
	t.Helper()
	if _, err := db.Exec(query, args...); err != nil {
		t.Fatal(err)
	}
}

func readSource(t *testing.T) source {
	t.Helper()
	db := open(t, "file:"+setting(t, "ATTN_COMPARE_SOURCE")+"?mode=ro")
	defer db.Close()
	type declared struct {
		collection
		id           int64
		fields, text string
	}
	var out source
	for n, d := range rows(t, db, func(r *sql.Rows, d *declared) error {
		return r.Scan(&d.id, &d.namespace, &d.name, &d.fields, &d.text)
	}, "SELECT id, namespace, collection, fields_json, text_json FROM document_collections ORDER BY id") {
		c := d.collection
		if err := json.Unmarshal([]byte(d.fields), &c.fields); err != nil {
			t.Fatal(err)
		}
		if err := json.Unmarshal([]byte(d.text), &c.text); err != nil {
			t.Fatal(err)
		}
		c.documents = rows(t, db, func(r *sql.Rows, d *document) error {
			return r.Scan(&d.id, &d.body, &d.rev, &d.created, &d.updated)
		}, "SELECT id, body, rev, created_at, updated_at FROM documents WHERE collection_id = ? ORDER BY id", d.id)
		if c.storedText = d.text; len(c.text) == 0 {
			c.text = nil
		}
		if len(c.documents) == 0 {
			c.madeUp = true
			c.documents = makeUp(int64(n), c)
		}
		out.collections = append(out.collections, c)
	}
	out.events = rows(t, db, func(r *sql.Rows, e *event) error {
		return r.Scan(&e.seq, &e.name, &e.subject, &e.payload, &e.source, &e.created)
	}, "SELECT seq, name, subject, payload, source, created_at FROM bus_events ORDER BY seq")
	for _, c := range out.collections {
		size := 0
		for _, d := range c.documents {
			size += len(d.body)
		}
		t.Logf("source: %s/%s: %d documents, %d bytes, made up: %v", c.namespace, c.name, len(c.documents), size, c.madeUp)
	}
	t.Logf("source: %d real events", len(out.events))
	return out
}

// durableConsumers are all that Go registers. Each starts at the head, so that none takes a real event for news.
var durableConsumers = map[string]string{"garden-seed-bells": "garden.seed.*", "analytics-mirror": "*", "phone_push": ""}

func loadEvents(t *testing.T, db *sql.DB, s source) {
	t.Helper()
	tx, err := db.Begin()
	if err != nil {
		t.Fatal(err)
	}
	insert, err := tx.Prepare("INSERT INTO bus_events (seq, name, subject, payload, source, created_at) VALUES (?, ?, ?, ?, ?, ?)")
	if err != nil {
		t.Fatal(err)
	}
	for _, e := range s.events {
		if _, err := insert.Exec(e.seq, e.name, e.subject, e.payload, e.source, e.created); err != nil {
			t.Fatal(err)
		}
	}
	for name, filter := range durableConsumers {
		execute(t, tx, "INSERT INTO bus_consumers (name, cursor, filter, enabled, updated_at) VALUES (?, ?, ?, 1, ?)",
			name, s.newest().seq, filter, s.newest().created)
	}
	if err := tx.Commit(); err != nil {
		t.Fatal(err)
	}
}

// report counts what was compared, and writes each difference to a file in the private folder.
type report struct {
	t        *testing.T
	compared map[string]int
	differed map[string]int
	example  map[string]string
	file     *os.File
}

func newReport(t *testing.T, dir string) *report {
	t.Helper()
	file, err := os.OpenFile(filepath.Join(dir, t.Name()+".differences.jsonl"), os.O_CREATE|os.O_TRUNC|os.O_WRONLY, 0o600)
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { file.Close() })
	return &report{t: t, compared: map[string]int{}, differed: map[string]int{}, example: map[string]string{}, file: file}
}

// decoded reads an answer as it stands on the wire, with its numbers as they were written.
func decoded(raw string) any {
	var value any
	decoder := json.NewDecoder(strings.NewReader(raw))
	decoder.UseNumber()
	if err := decoder.Decode(&value); err != nil {
		return map[string]any{"not JSON": raw}
	}
	return value
}

// kept is a file with a line of JSON for each thing: the answers about a real home are too many to hold in memory.
type kept struct {
	t    *testing.T
	path string
	file *os.File
	out  *bufio.Writer
}

func keepIn(t *testing.T, path string) *kept {
	t.Helper()
	file, err := os.OpenFile(path, os.O_CREATE|os.O_EXCL|os.O_WRONLY, 0o600)
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { file.Close() })
	return &kept{t: t, path: path, file: file, out: bufio.NewWriter(file)}
}

func (k *kept) add(value any) string {
	k.t.Helper()
	line, err := json.Marshal(value)
	if err == nil {
		_, err = k.out.Write(append(line, '\n'))
	}
	if err != nil {
		k.t.Fatal(err)
	}
	return string(line)
}

func (k *kept) written() string {
	k.t.Helper()
	if err := errors.Join(k.out.Flush(), k.file.Close()); err != nil {
		k.t.Fatal(err)
	}
	return k.path
}

// linesOf gives the lines of a file one by one, and an empty one after the last.
func linesOf(t *testing.T, path string) func() string {
	t.Helper()
	file, err := os.Open(path)
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { file.Close() })
	lines := bufio.NewReader(file)
	return func() string {
		t.Helper()
		line, err := lines.ReadString('\n')
		if err != nil && !errors.Is(err, io.EOF) {
			t.Fatal(err)
		}
		return strings.TrimSuffix(line, "\n")
	}
}

func (r *report) compare(op string, request any, goAnswer, rustAnswer any) {
	r.compared[op]++
	where := difference("", goAnswer, rustAnswer)
	if where == "" {
		return
	}
	key := op + " " + where
	r.differed[key]++
	line, err := json.Marshal(map[string]any{"key": key, "request": request, "go": goAnswer, "rust": rustAnswer})
	if err != nil {
		r.t.Fatal(err)
	}
	if r.differed[key] == 1 {
		r.example[key] = fmt.Sprintf("%x", sha256.Sum256(line))[:12]
	}
	const kept = 20
	if r.differed[key] <= kept {
		if _, err := r.file.Write(append(line, '\n')); err != nil {
			r.t.Fatal(err)
		}
	}
}

// explained lists the differences that are meant, by the operation and the place they show at.
var explained = []struct {
	at  *regexp.Regexp
	why string
}{
	{regexp.MustCompile("^(match|MatchText) .*nearly"), "the last digit of a score: Go computes a logarithm with its own code, and Rust with the system's"},
	{regexp.MustCompile(`^match \.error`), "a document whose key is null fails the search in both, in the words of each database driver"},
	{regexp.MustCompile("^undefine : go json.Number, rust object"), "Go's store answers 0 for a collection nobody declared and its daemon refuses before that; in Rust the store refuses"},
	{regexp.MustCompile(`^row of text rows \[4\]`), "half of a surrogate pair stands in Rust's search copy of a field as U+FFFD, which is what Go makes of it when it reads the field; the document itself is stored as written in both"},
	{regexp.MustCompile("^a one-digit hour "), "Go reads the hour 1 as 01; Rust wants the two digits RFC 3339 asks for"},
	{regexp.MustCompile("^a list in place of an object "), "serde reads a list as the members of a struct in their order; Go refuses it, and no client sends one"},
	{regexp.MustCompile("^a null in place of a value .command_refusal"), "both refuse a run_command without a command: Go first looks for the caller, and Rust first says that it has not converted the command"},
	{regexp.MustCompile("^no command .error"), "both refuse a request that names no command, in the words of each parser"},
}

func (r *report) finish() {
	r.t.Helper()
	total := 0
	for _, op := range sortedKeys(r.compared) {
		r.t.Logf("compared %6d  %s", r.compared[op], op)
		total += r.compared[op]
	}
	r.t.Logf("compared %6d  in all", total)
	for _, key := range sortedKeys(r.differed) {
		why := ""
		for _, known := range explained {
			if known.at.MatchString(key) {
				why = known.why
			}
		}
		if why == "" {
			r.t.Errorf("DIFFERENT %d times, not explained: %s (first: %s)", r.differed[key], key, r.example[key])
		} else {
			r.t.Logf("different %d times: %s: %s", r.differed[key], key, why)
		}
	}
}

func sortedKeys[V any](m map[string]V) []string {
	keys := make([]string, 0, len(m))
	for key := range m {
		keys = append(keys, key)
	}
	sort.Strings(keys)
	return keys
}

func shape(v any) string {
	switch v := v.(type) {
	case nil:
		return "null"
	case string:
		return fmt.Sprintf("string(%d)", len(v))
	case []any:
		return fmt.Sprintf("list(%d)", len(v))
	case map[string]any:
		return "object"
	default:
		return fmt.Sprintf("%T", v)
	}
}

const nearly = ": two numbers, nearly the same"

// difference names the first place two values differ at, by its keys and by the kinds and sizes there, never by content.
// Two numbers that are nearly the same are named only when nothing else differs.
func difference(at string, a, b any) string {
	other := func() string { return fmt.Sprintf("%s: go %s, rust %s", at, shape(a), shape(b)) }
	small := ""
	switch a := a.(type) {
	case map[string]any:
		b, ok := b.(map[string]any)
		if !ok {
			return other()
		}
		keys := sortedKeys(a)
		for _, key := range sortedKeys(b) {
			if _, both := a[key]; !both {
				keys = append(keys, key)
			}
		}
		for _, key := range keys {
			left, inGo := a[key]
			right, inRust := b[key]
			if inGo != inRust {
				return fmt.Sprintf("%s.%.40s: in go %v, in rust %v", at, key, inGo, inRust)
			}
			if where := difference(fmt.Sprintf("%s.%.40s", at, key), left, right); strings.HasSuffix(where, nearly) {
				small = where
			} else if where != "" {
				return where
			}
		}
		return small
	case []any:
		b, ok := b.([]any)
		if !ok || len(a) != len(b) {
			return other()
		}
		for n := range a {
			if where := difference(fmt.Sprintf("%s[%d]", at, min(n, 9)), a[n], b[n]); strings.HasSuffix(where, nearly) {
				small = where
			} else if where != "" {
				return where
			}
		}
		return small
	case json.Number:
		b, ok := b.(json.Number)
		if !ok {
			return other()
		}
		if a == b {
			return ""
		}
		left, leftErr := a.Float64()
		right, rightErr := b.Float64()
		if strings.ContainsAny(string(a)+string(b), ".eE") && leftErr == nil && rightErr == nil && left == right {
			return ""
		}
		const digits = 1e-12
		if leftErr == nil && rightErr == nil && math.Abs(left-right) <= digits*math.Abs(left) {
			return at + nearly
		}
		return at + ": two numbers"
	default:
		if a == b {
			return ""
		}
		return other()
	}
}

// asked is what one query asks for, in the words both stores and both daemons share.
type asked struct {
	Filters []askedFilter `json:"filters,omitempty"`
	Sort    *askedSort    `json:"sort,omitempty"`
	Limit   int           `json:"limit,omitempty"`
	After   string        `json:"after,omitempty"`
}

type askedSort struct {
	Field string `json:"field"`
	Desc  bool   `json:"desc"`
}

type askedFilter struct {
	Field string          `json:"field"`
	Op    string          `json:"op"`
	Value json.RawMessage `json:"value"`
}

func (q asked) query(namespace, name string) (docstore.Query, error) {
	out := docstore.Query{Namespace: namespace, Collection: name, Limit: q.Limit, After: q.After}
	if q.Sort != nil {
		out.Sort = &docstore.Sort{Field: q.Sort.Field, Desc: q.Sort.Desc}
	}
	for _, f := range q.Filters {
		var value any
		if err := json.Unmarshal(f.Value, &value); err != nil {
			return out, err
		}
		out.Filters = append(out.Filters, docstore.Filter{Field: f.Field, Op: docstore.Op(f.Op), Value: value})
	}
	return out, nil
}

// numbersOf are all the numbers the documents carry in a field, as they are written there.
func numbersOf(c collection, field string) []string {
	found := map[string]bool{}
	for _, d := range c.documents {
		var body map[string]json.RawMessage
		if json.Unmarshal([]byte(d.body), &body) != nil {
			continue
		}
		var number float64
		if value := body[field]; json.Unmarshal(value, &number) == nil && string(value) != "null" {
			found[string(value)] = true
		}
	}
	return sortedKeys(found)
}

// singlePages asks for each field with each operator, by values its documents carry and by values that do not fit.
func singlePages(c collection) []asked {
	var out []asked
	ops := []string{"eq", "lt", "lte", "gt", "gte"}
	add := func(field, op, value string) {
		out = append(out, asked{Filters: []askedFilter{{Field: field, Op: op, Value: json.RawMessage(value)}}})
	}
	for _, field := range c.fields {
		values := []string{"null", `""`, `"x"`, "0", "-1.5", "12345678901234567890", "true", "false", `["a"]`, `{"a":1}`}
		seen := map[string]bool{}
		for n := 0; n < len(c.documents) && len(seen) < 6; n += 1 + len(c.documents)/40 {
			var body map[string]json.RawMessage
			if json.Unmarshal([]byte(c.documents[n].body), &body) != nil {
				continue
			}
			if value := string(body[field.Name]); value != "" && len(value) < 2000 && !seen[value] {
				seen[value] = true
				values = append(values, value)
			}
		}
		for _, value := range values {
			for _, op := range ops {
				add(field.Name, op, value)
			}
		}
		if field.Type == docstore.FieldNumber {
			for _, number := range numbersOf(c, field.Name) {
				add(field.Name, "eq", number)
				add(field.Name, "gte", number)
			}
		}
	}
	middle := c.documents[len(c.documents)/2]
	for _, field := range []string{docstore.FieldCreatedAt, docstore.FieldUpdatedAt} {
		stamps := []string{middle.created, middle.updated, "2026-12-23T12:00:00+02:00", "2026-12-23T12:00:00.5Z", "yesterday", "", "2026-02-30T00:00:00Z", "2026-12-23"}
		for _, stamp := range stamps {
			for _, op := range ops {
				add(field, op, fmt.Sprintf("%q", stamp))
			}
		}
		add(field, "gt", "5")
	}
	add("no_such_field", "eq", `"x"`)
	if len(c.fields) > 0 {
		add(c.fields[0].Name, "like", `"x"`)
		both := slices.Clone(out[len(out)/3].Filters)
		out = append(out, asked{Filters: append(both, out[len(out)/2].Filters...)})
	}
	for _, limit := range []int{-1, 1, 1000, 1001} {
		out = append(out, asked{Limit: limit})
	}
	return append(out,
		asked{After: "no-such-document"}, asked{After: "not an id"},
		asked{Sort: &askedSort{Field: "no_such_field"}}, asked{Sort: &askedSort{Field: "id"}})
}

// sorts are the orders a collection can be paged through.
func sorts(c collection) []*askedSort {
	out := []*askedSort{nil}
	names := []string{docstore.FieldCreatedAt, docstore.FieldUpdatedAt}
	for _, field := range c.fields {
		names = append(names, field.Name)
	}
	for _, name := range names {
		out = append(out, &askedSort{Field: name}, &askedSort{Field: name, Desc: true})
	}
	return out
}

// pageLimit pages through a small collection in about so many pages, and through a large one in pages as long as they may be.
func pageLimit(c collection, pages int) int {
	return min(1+len(c.documents)/pages, docstore.MaxLimit)
}

func at(stamp string) time.Time {
	parsed, err := time.Parse(time.RFC3339Nano, stamp)
	if err != nil {
		panic(err)
	}
	return parsed.UTC()
}
