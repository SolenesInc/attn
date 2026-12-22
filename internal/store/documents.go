package store

import (
	"context"
	"database/sql"
	"encoding/json"
	"fmt"
	"slices"
	"strings"
	"time"

	"github.com/victorarias/attn/internal/docstore"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/stepclock"
	"github.com/victorarias/attn/internal/who"
)

const documentColumns = `id, body, rev, created_at, updated_at`

func DocumentChangedFact(namespace, collection, id string, deleted bool) BusEvent {
	payload, _ := json.Marshal(struct {
		Namespace  string `json:"namespace"`
		Collection string `json:"collection"`
		ID         string `json:"id"`
		Deleted    bool   `json:"deleted,omitempty"`
	}{namespace, collection, id, deleted})
	return BusEvent{Name: "document.changed", Subject: docstore.Address(namespace, collection, id), Payload: string(payload)}
}

func (s *Store) DefineDocumentCollection(schema docstore.CollectionSchema, now time.Time, redeclaredFacts ...BusEvent) (bool, error) {
	if s.home.db == nil {
		return false, fmt.Errorf("store: no database")
	}
	if err := schema.Validate(); err != nil {
		return false, err
	}
	fields, err := json.Marshal(schema.Fields)
	if err != nil {
		return false, fmt.Errorf("store: encoding fields for %s/%s: %w", schema.Namespace, schema.Collection, err)
	}
	textFields, err := json.Marshal(schema.Text)
	if err != nil {
		return false, err
	}
	ts := now.UTC().Format(docstore.TimeFormat)

	s.mu.Lock()
	defer s.mu.Unlock()
	tx, err := s.home.db.Begin()
	if err != nil {
		return false, fmt.Errorf("store: defining %s/%s: %w", schema.Namespace, schema.Collection, err)
	}
	defer func() { _ = tx.Rollback() }()

	existing, table, found, err := readCollectionWithText(tx, schema.Namespace, schema.Collection)
	if err != nil {
		return false, err
	}
	defer func() { s.home.writes.documents.reset(table) }()

	redeclared := false
	if !found {
		res, err := tx.Exec(
			`INSERT INTO document_collections (namespace, collection, fields_json, text_json, updated_at) VALUES (?, ?, ?, ?, ?)`,
			schema.Namespace, schema.Collection, string(fields), string(textFields), ts)
		if err != nil {
			return false, fmt.Errorf("store: defining %s/%s: %w", schema.Namespace, schema.Collection, err)
		}
		id, err := res.LastInsertId()
		if err != nil {
			return false, fmt.Errorf("store: defining %s/%s: %w", schema.Namespace, schema.Collection, err)
		}
		table = docstore.TableName(id)
		if err := createCollectionTable(tx, table, schema.Fields); err != nil {
			return false, fmt.Errorf("store: creating storage for %s/%s: %w", schema.Namespace, schema.Collection, err)
		}
	} else if !slices.Equal(existing.Fields, schema.Fields) {
		redeclared = true
		if err := alterCollectionTable(tx, table, existing.Fields, schema.Fields); err != nil {
			return false, fmt.Errorf("store: redeclaring %s/%s: %w", schema.Namespace, schema.Collection, err)
		}
		if _, err := tx.Exec(
			`UPDATE document_collections SET fields_json = ?, updated_at = ? WHERE namespace = ? AND collection = ?`,
			string(fields), ts, schema.Namespace, schema.Collection); err != nil {
			return false, fmt.Errorf("store: redeclaring %s/%s: %w", schema.Namespace, schema.Collection, err)
		}
	}

	if !slices.Equal(existing.Text, schema.Text) || len(schema.Text) > 0 && !slices.Equal(existing.Fields, schema.Fields) {
		if found {
			redeclared = true
		}
		if len(existing.Text) > 0 {
			if _, err := tx.Exec(`DROP TABLE ` + table + `_text`); err != nil {
				return false, err
			}
		}
		if len(schema.Text) > 0 {
			if err := createTextIndex(tx, table, schema); err != nil {
				return false, err
			}
		}
		if _, err := tx.Exec(`UPDATE document_collections SET text_json = ?, updated_at = ? WHERE namespace = ? AND collection = ?`,
			string(textFields), ts, schema.Namespace, schema.Collection); err != nil {
			return false, err
		}
	}

	if redeclared && len(redeclaredFacts) > 0 {
		if _, err := appendBusEventsWith(tx, redeclaredFacts, now); err != nil {
			return false, fmt.Errorf("store: recording redeclaration of %s/%s: %w", schema.Namespace, schema.Collection, err)
		}
	}

	if err := tx.Commit(); err != nil {
		return false, fmt.Errorf("store: committing declaration of %s/%s: %w", schema.Namespace, schema.Collection, err)
	}
	return redeclared, nil
}

func (s *Store) DocumentCollection(namespace, collection string) (*docstore.CollectionSchema, bool, error) {
	if s.home.db == nil {
		return nil, false, fmt.Errorf("store: no database")
	}
	schema, table, found, err := readCollectionWithText(s.home.db, namespace, collection)
	if err != nil || !found {
		return nil, false, err
	}
	schema.Table = table
	return &schema, true, nil
}

func (s *Store) ListDocumentCollections() ([]docstore.CollectionSchema, error) {
	if s.home.db == nil {
		return nil, fmt.Errorf("store: no database")
	}
	rows, err := s.home.db.Query(
		`SELECT id, namespace, collection, fields_json, text_json FROM document_collections ORDER BY namespace, collection`)
	if err != nil {
		return nil, fmt.Errorf("store: listing document collections: %w", err)
	}
	defer rows.Close()
	var out []docstore.CollectionSchema
	for rows.Next() {
		var (
			id                 int64
			schema             docstore.CollectionSchema
			fields, textFields string
		)
		if err := rows.Scan(&id, &schema.Namespace, &schema.Collection, &fields, &textFields); err != nil {
			return nil, fmt.Errorf("store: scanning document collection: %w", err)
		}
		if err := json.Unmarshal([]byte(fields), &schema.Fields); err != nil {
			return nil, fmt.Errorf("store: decoding fields for %s/%s: %w", schema.Namespace, schema.Collection, err)
		}
		if err := json.Unmarshal([]byte(textFields), &schema.Text); err != nil {
			return nil, err
		}
		schema.Table = docstore.TableName(id)
		out = append(out, schema)
	}
	return out, rows.Err()
}

func (s *Store) DeleteDocumentCollection(namespace, collection string, removedFact ...func(int) BusEvent) (int, error) {
	if s.home.db == nil {
		return 0, fmt.Errorf("store: no database")
	}
	s.mu.Lock()
	defer s.mu.Unlock()
	tx, err := s.home.db.Begin()
	if err != nil {
		return 0, fmt.Errorf("store: deleting %s/%s: %w", namespace, collection, err)
	}
	defer func() { _ = tx.Rollback() }()

	schema, table, found, err := readCollectionWithText(tx, namespace, collection)
	if err != nil {
		return 0, err
	}
	if !found {
		return 0, nil
	}
	s.home.writes.documents.reset(table)

	var n int
	if err := tx.QueryRow(`SELECT COUNT(*) FROM ` + table).Scan(&n); err != nil {
		return 0, fmt.Errorf("store: counting %s/%s: %w", namespace, collection, err)
	}
	if len(schema.Text) > 0 {
		if _, err := tx.Exec(`DROP TABLE ` + table + `_text`); err != nil {
			return 0, err
		}
	}
	if _, err := tx.Exec(`DROP TABLE ` + table); err != nil {
		return 0, fmt.Errorf("store: dropping storage for %s/%s: %w", namespace, collection, err)
	}
	if _, err := tx.Exec(
		`DELETE FROM document_collections WHERE namespace = ? AND collection = ?`, namespace, collection); err != nil {
		return 0, fmt.Errorf("store: deleting declaration for %s/%s: %w", namespace, collection, err)
	}
	for _, build := range removedFact {
		if build == nil {
			continue
		}
		if _, err := appendBusEventWith(tx, build(n), stepclock.Process().Wall()); err != nil {
			return 0, fmt.Errorf("store: recording deletion of %s/%s: %w", namespace, collection, err)
		}
	}
	if err := tx.Commit(); err != nil {
		return 0, fmt.Errorf("store: committing deletion of %s/%s: %w", namespace, collection, err)
	}
	return n, nil
}

func (s *Store) PutDocument(schema docstore.CollectionSchema, id string, body []byte, now time.Time, expected *int64) (int64, error) {
	table, err := s.documentTable(schema)
	if err != nil {
		return 0, err
	}
	s.mu.Lock()
	defer s.mu.Unlock()
	tx, err := s.home.db.Begin()
	if err != nil {
		return 0, err
	}
	defer func() { _ = tx.Rollback() }()
	rev, err := putDocumentWith(tx, &s.home.writes.documents, schema, table, id, body, now, expected)
	if err != nil {
		return 0, err
	}
	return rev, tx.Commit()
}

func putDocumentWith(q execQuerier, written *documentWrites, schema docstore.CollectionSchema, table, id string, body []byte, now time.Time, expected *int64) (int64, error) {
	if written.fenced.Load() {
		return 0, ErrFenced
	}
	written.count(table, id)
	if err := checkSeedProfileWrite(q, schema, table, id, body); err != nil {
		return 0, err
	}
	ts := now.UTC().Format(docstore.TimeFormat)

	var (
		stmt string
		args []any
	)
	switch {
	case expected == nil:
		stmt = `INSERT INTO ` + table + ` (id, body, rev, created_at, updated_at)
		        VALUES (?, ?, ?, ?, ?)
		        ON CONFLICT(id) DO UPDATE SET
		          body=excluded.body,
		          rev=` + table + `.rev + 1,
		          updated_at=excluded.updated_at
		        RETURNING rev, created_at`
		args = []any{id, string(body), docstore.FirstRev, ts, ts}
	case *expected == docstore.ExpectAbsent:
		stmt = `INSERT INTO ` + table + ` (id, body, rev, created_at, updated_at)
		        VALUES (?, ?, ?, ?, ?)
		        ON CONFLICT(id) DO NOTHING
		        RETURNING rev, created_at`
		args = []any{id, string(body), docstore.FirstRev, ts, ts}
	default:
		stmt = `UPDATE ` + table + ` SET body = ?, rev = rev + 1, updated_at = ?
		        WHERE id = ? AND rev = ?
		        RETURNING rev, created_at`
		args = []any{string(body), ts, id, *expected}
	}

	var rev int64
	var createdAt string
	err := q.QueryRow(stmt, args...).Scan(&rev, &createdAt)
	if err == sql.ErrNoRows && expected != nil {
		return 0, documentConflictWith(q, schema, table, id, *expected)
	}
	if err != nil {
		return 0, fmt.Errorf("store: writing %s/%s/%s: %w", schema.Namespace, schema.Collection, id, err)
	}
	if len(schema.Text) > 0 {
		if err := putTextIndex(q, table, schema, id, body, createdAt, rev); err != nil {
			return 0, err
		}
	}
	return rev, nil
}

func (s *Store) GetDocument(schema docstore.CollectionSchema, id string) (*docstore.Document, bool, error) {
	table, err := s.documentTable(schema)
	if err != nil {
		return nil, false, err
	}
	return getDocumentWith(s.home.db, schema.Namespace, schema.Collection, table, id)
}

func getDocumentWith(q rowQuerier, namespace, collection, table, id string) (*docstore.Document, bool, error) {
	row := q.QueryRow(`SELECT `+documentColumns+` FROM `+table+` WHERE id = ?`, id)
	doc, err := scanDocument(row)
	if err == sql.ErrNoRows {
		return nil, false, nil
	}
	if err != nil {
		return nil, false, fmt.Errorf("store: reading %s/%s/%s: %w", namespace, collection, id, err)
	}
	return doc, true, nil
}

func (s *Store) DeleteDocument(schema docstore.CollectionSchema, id string, expected *int64) (bool, error) {
	table, err := s.documentTable(schema)
	if err != nil {
		return false, err
	}
	s.mu.Lock()
	defer s.mu.Unlock()
	tx, err := s.home.db.Begin()
	if err != nil {
		return false, err
	}
	defer func() { _ = tx.Rollback() }()
	found, err := deleteDocumentWith(tx, &s.home.writes.documents, schema, table, id, expected)
	if err != nil {
		return false, err
	}
	return found, tx.Commit()
}

func deleteDocumentWith(x execQuerier, written *documentWrites, schema docstore.CollectionSchema, table, id string, expected *int64) (bool, error) {
	if written.fenced.Load() {
		return false, ErrFenced
	}
	written.count(table, id)
	if expected != nil && *expected == docstore.ExpectAbsent {
		return false, fmt.Errorf("store: deleting %s/%s/%s: rev %d means the document must not exist, which a delete cannot expect; pass the revision you read, or none to delete unconditionally",
			schema.Namespace, schema.Collection, id, docstore.ExpectAbsent)
	}

	stmt := `DELETE FROM ` + table + ` WHERE id = ?`
	args := []any{id}
	if expected != nil {
		stmt += ` AND rev = ?`
		args = append(args, *expected)
	}
	res, err := x.Exec(stmt, args...)
	if err != nil {
		return false, fmt.Errorf("store: deleting %s/%s/%s: %w", schema.Namespace, schema.Collection, id, err)
	}
	n, err := res.RowsAffected()
	if err != nil {
		return false, err
	}
	if n == 0 && expected != nil {
		return false, documentConflictWith(x, schema, table, id, *expected)
	}
	if n > 0 && len(schema.Text) > 0 {
		if _, err := x.Exec(`DELETE FROM `+table+`_text WHERE id = ?`, id); err != nil {
			return false, err
		}
	}
	return n > 0, nil
}

func documentConflictWith(q rowQuerier, schema docstore.CollectionSchema, table, id string, expected int64) error {
	conflict := &docstore.ConflictError{
		Namespace: schema.Namespace, Collection: schema.Collection, ID: id, Expected: expected,
	}
	var rev int64
	switch err := q.QueryRow(`SELECT rev FROM `+table+` WHERE id = ?`, id).Scan(&rev); {
	case err == nil:
		conflict.Found = true
		conflict.Actual = rev
	case err != sql.ErrNoRows:
		return fmt.Errorf("store: %s/%s/%s was refused, and re-reading it to say why also failed: %w",
			schema.Namespace, schema.Collection, id, err)
	}
	return conflict
}

type DocumentWrite struct {
	Schema   docstore.CollectionSchema
	ID       string
	Body     []byte
	Delete   bool
	Expected *int64
}

type DocumentWriteResult struct {
	Rev     int64
	Seq     int64
	Changed bool
}

type DocumentCommit struct {
	Write DocumentWrite
	Fact  BusEvent
}

func (s *Store) CommitDocumentWrite(w DocumentWrite, fact BusEvent, now time.Time) (DocumentWriteResult, error) {
	results, _, err := s.commitDocumentWrites([]DocumentCommit{{Write: w, Fact: fact}}, nil, now, true, nil)
	if err != nil {
		return DocumentWriteResult{}, err
	}
	return results[0], nil
}

func (s *Store) CommitDocumentWrites(commits []DocumentCommit, now time.Time) ([]DocumentWriteResult, error) {
	results, _, err := s.commitDocumentWrites(commits, nil, now, false, nil)
	return results, err
}

func (s *Store) CommitDocumentWriteWithEvents(
	w DocumentWrite, fact BusEvent, events []BusEvent, now time.Time,
) (DocumentWriteResult, []int64, error) {
	results, eventSeqs, err := s.commitDocumentWrites(
		[]DocumentCommit{{Write: w, Fact: fact}}, events, now, true, nil,
	)
	if err != nil {
		return DocumentWriteResult{}, nil, err
	}
	return results[0], eventSeqs, nil
}

func (s *Store) CommitDocumentWritesWithEvents(
	commits []DocumentCommit, events []BusEvent, now time.Time,
) ([]DocumentWriteResult, []int64, error) {
	return s.commitDocumentWrites(commits, events, now, false, nil)
}

func (s *Store) CommitGardenDispatchWrites(commits []DocumentCommit, watch SeedWatch, now time.Time) ([]DocumentWriteResult, error) {
	results, _, err := s.commitDocumentWrites(commits, nil, now, false, subscribe([]SeedWatch{watch}, now))
	return results, err
}

func (s *Store) CommitGardenDispatchWritesWithEvents(
	commits []DocumentCommit, seedID string, tender who.Party, watches []SeedWatch, events []BusEvent, now time.Time,
) ([]DocumentWriteResult, []int64, error) {
	subscribeWatches := subscribe(watches, now)
	return s.commitDocumentWrites(commits, events, now, false, func(tx *sql.Tx) (bool, error) {
		if err := endSeedWait(tx, seedID, WaitEndingFor(tender, now)); err != nil {
			return false, err
		}
		return subscribeWatches(tx)
	})
}

func (s *Store) commitDocumentWrites(
	commits []DocumentCommit, events []BusEvent, now time.Time, single bool, alongside func(*sql.Tx) (bool, error),
) ([]DocumentWriteResult, []int64, error) {
	if len(commits) == 0 {
		return []DocumentWriteResult{}, nil, nil
	}
	tables := make([]string, len(commits))
	for i, commit := range commits {
		table, err := s.documentTable(commit.Write.Schema)
		if err != nil {
			return nil, nil, err
		}
		tables[i] = table
	}

	s.mu.Lock()
	defer s.mu.Unlock()

	tx, err := s.home.db.Begin()
	if err != nil {
		w := commits[0].Write
		return nil, nil, fmt.Errorf("store: writing %s/%s/%s: %w",
			w.Schema.Namespace, w.Schema.Collection, w.ID, err)
	}
	defer func() { _ = tx.Rollback() }()

	results, changed, err := commitDocumentWritesWith(tx, &s.home.writes.documents, commits, tables, now)
	if err != nil {
		return nil, nil, err
	}
	if alongside != nil {
		wrote, err := alongside(tx)
		if err != nil {
			return nil, nil, err
		}
		changed = changed || wrote
	}
	if !changed {
		return results, nil, nil
	}
	eventSeqs := make([]int64, len(events))
	for i, event := range events {
		seq, err := appendBusEventWith(tx, event, now)
		if err != nil {
			return nil, nil, fmt.Errorf("store: appending semantic event %s for %s: %w", event.Name, event.Subject, err)
		}
		eventSeqs[i] = seq
	}

	if err := tx.Commit(); err != nil {
		if single {
			w := commits[0].Write
			return nil, nil, fmt.Errorf("store: committing the write to %s/%s/%s: %w",
				w.Schema.Namespace, w.Schema.Collection, w.ID, err)
		}
		return nil, nil, fmt.Errorf("store: committing %d document writes: %w", len(commits), err)
	}
	return results, eventSeqs, nil
}

func commitDocumentWritesWith(tx *sql.Tx, written *documentWrites, commits []DocumentCommit, tables []string, now time.Time) ([]DocumentWriteResult, bool, error) {
	results := make([]DocumentWriteResult, len(commits))
	changed := false
	for i, commit := range commits {
		w := commit.Write
		out := &results[i]
		if w.Delete {
			existed, err := deleteDocumentWith(tx, written, w.Schema, tables[i], w.ID, w.Expected)
			if err != nil {
				return nil, false, err
			}
			out.Changed = existed
		} else {
			rev, err := putDocumentWith(tx, written, w.Schema, tables[i], w.ID, w.Body, now, w.Expected)
			if err != nil {
				return nil, false, err
			}
			out.Rev = rev
			out.Changed = true
		}

		if !out.Changed {
			continue
		}
		changed = true
		seq, err := appendBusEventWith(tx, commit.Fact, now)
		if err != nil {
			return nil, false, fmt.Errorf("store: announcing the write to %s/%s/%s: %w",
				w.Schema.Namespace, w.Schema.Collection, w.ID, err)
		}
		out.Seq = seq
	}
	return results, changed, nil
}

func (s *Store) queryDocuments(c docstore.Compiled) ([]docstore.Document, error) {
	if s.home.db == nil {
		return nil, fmt.Errorf("store: no database")
	}
	return queryDocumentsWith(s.home.db, c)
}

func queryDocumentsWith(q rowsQuerier, c docstore.Compiled) ([]docstore.Document, error) {
	if err := docstore.ValidateTableName(c.Table); err != nil {
		return nil, err
	}
	stmt := `SELECT ` + documentColumns + ` FROM ` + c.Table
	if c.Where != "" {
		stmt += ` WHERE ` + c.Where
	}
	stmt += ` ORDER BY ` + c.Order + ` LIMIT ?`

	rows, err := q.Query(stmt, append(append([]any{}, c.Args...), c.Limit)...)
	if err != nil {
		return nil, fmt.Errorf("store: querying documents: %w", err)
	}
	defer rows.Close()
	out := []docstore.Document{}
	for rows.Next() {
		doc, err := scanDocument(rows)
		if err != nil {
			return nil, fmt.Errorf("store: scanning document: %w", err)
		}
		out = append(out, *doc)
	}
	return out, rows.Err()
}

type QueryRead struct {
	Schema    docstore.CollectionSchema
	Documents []docstore.Document
	AsOfSeq   int64
}

func readAsOfSeq(q rowQuerier) (int64, error) {
	var seq int64
	if err := q.QueryRow(`SELECT ` + busHeadSQL).Scan(&seq); err != nil {
		return 0, fmt.Errorf("store: reading the log position of this answer: %w", err)
	}
	return seq, nil
}

type DocumentRead struct {
	Document *docstore.Document
	Found    bool
	AsOfSeq  int64
}

func (s *Store) ReadDocument(namespace, collection, id string) (DocumentRead, bool, error) {
	if s.home.db == nil {
		return DocumentRead{}, false, fmt.Errorf("store: no database")
	}
	tx, err := s.beginReadSnapshot()
	if err != nil {
		return DocumentRead{}, false, fmt.Errorf("store: reading %s/%s/%s: %w", namespace, collection, id, err)
	}
	defer tx.end()

	schema, table, found, err := readCollection(tx, namespace, collection)
	if err != nil || !found {
		return DocumentRead{}, false, err
	}
	doc, ok, err := getDocumentWith(tx, schema.Namespace, schema.Collection, table, id)
	if err != nil {
		return DocumentRead{}, false, err
	}
	asOf, err := readAsOfSeq(tx)
	if err != nil {
		return DocumentRead{}, false, err
	}
	return DocumentRead{Document: doc, Found: ok, AsOfSeq: asOf}, true, nil
}

type CountRead struct {
	Schema  docstore.CollectionSchema
	Count   int
	AsOfSeq int64
}

func (s *Store) CountQuery(q docstore.Query) (CountRead, bool, error) {
	if s.home.db == nil {
		return CountRead{}, false, fmt.Errorf("store: no database")
	}
	tx, err := s.beginReadSnapshot()
	if err != nil {
		return CountRead{}, false, fmt.Errorf("store: counting %s/%s: %w", q.Namespace, q.Collection, err)
	}
	defer tx.end()

	schema, table, found, err := readCollection(tx, q.Namespace, q.Collection)
	if err != nil || !found {
		return CountRead{}, false, err
	}
	var anchor *docstore.Document
	if q.After != "" {
		doc, ok, err := getDocumentWith(tx, schema.Namespace, schema.Collection, table, q.After)
		if err != nil {
			return CountRead{}, false, err
		}
		if ok {
			anchor = doc
		}
	}
	compiled, err := q.Compile(schema, anchor)
	if err != nil {
		return CountRead{}, false, err
	}
	if err := docstore.ValidateTableName(compiled.Table); err != nil {
		return CountRead{}, false, err
	}
	stmt := `SELECT COUNT(*) FROM ` + compiled.Table
	if compiled.Where != "" {
		stmt += ` WHERE ` + compiled.Where
	}
	var n int
	if err := tx.QueryRow(stmt, compiled.Args...).Scan(&n); err != nil {
		return CountRead{}, false, fmt.Errorf("store: counting %s/%s: %w", q.Namespace, q.Collection, err)
	}
	asOf, err := readAsOfSeq(tx)
	if err != nil {
		return CountRead{}, false, err
	}
	return CountRead{Schema: schema, Count: n, AsOfSeq: asOf}, true, nil
}

func (s *Store) ReadQuery(q docstore.Query) (QueryRead, bool, error) {
	if s.home.db == nil {
		return QueryRead{}, false, fmt.Errorf("store: no database")
	}
	tx, err := s.beginReadSnapshot()
	if err != nil {
		return QueryRead{}, false, fmt.Errorf("store: reading %s/%s: %w", q.Namespace, q.Collection, err)
	}
	defer tx.end()

	schema, table, found, err := readCollection(tx, q.Namespace, q.Collection)
	if err != nil || !found {
		return QueryRead{}, false, err
	}

	var anchor *docstore.Document
	if q.After != "" {
		doc, ok, err := getDocumentWith(tx, schema.Namespace, schema.Collection, table, q.After)
		if err != nil {
			return QueryRead{}, false, err
		}
		if ok {
			anchor = doc
		}
	}

	compiled, err := q.Compile(schema, anchor)
	if err != nil {
		return QueryRead{}, false, err
	}
	docs, err := queryDocumentsWith(tx, compiled)
	if err != nil {
		return QueryRead{}, false, err
	}
	asOf, err := readAsOfSeq(tx)
	if err != nil {
		return QueryRead{}, false, err
	}
	pausepoint.At(pausepoint.DocumentQueryReading)
	return QueryRead{Schema: schema, Documents: docs, AsOfSeq: asOf}, true, nil
}

func (s *Store) ReadAllDocuments(schema docstore.CollectionSchema) ([]docstore.Document, error) {
	table, err := s.documentTable(schema)
	if err != nil {
		return nil, err
	}
	tx, err := s.beginReadSnapshot()
	if err != nil {
		return nil, fmt.Errorf("store: reading %s/%s: %w", schema.Namespace, schema.Collection, err)
	}
	defer tx.end()
	rows, err := tx.Query(`SELECT ` + documentColumns + ` FROM ` + table)
	if err != nil {
		return nil, fmt.Errorf("store: reading %s/%s: %w", schema.Namespace, schema.Collection, err)
	}
	defer rows.Close()
	out := []docstore.Document{}
	for rows.Next() {
		doc, err := scanDocument(rows)
		if err != nil {
			return nil, fmt.Errorf("store: scanning a %s/%s document: %w", schema.Namespace, schema.Collection, err)
		}
		out = append(out, *doc)
	}
	return out, rows.Err()
}

type InlineSeedBody struct {
	ID   string
	Body string
}

func (s *Store) ReadInlineSeedBodies(schema docstore.CollectionSchema) ([]InlineSeedBody, error) {
	table, err := s.documentTable(schema)
	if err != nil {
		return nil, err
	}
	rows, err := s.home.db.Query(`SELECT id, json_extract(body, '$.body') FROM ` + table + ` WHERE json_type(body, '$.body') = 'text' AND json_extract(body, '$.body') <> ''`)
	if err != nil {
		return nil, fmt.Errorf("store: reading inline seed bodies: %w", err)
	}
	defer rows.Close()
	out := []InlineSeedBody{}
	for rows.Next() {
		var inline InlineSeedBody
		if err := rows.Scan(&inline.ID, &inline.Body); err != nil {
			return nil, fmt.Errorf("store: scanning an inline seed body: %w", err)
		}
		out = append(out, inline)
	}
	return out, rows.Err()
}

func (s *Store) ReadDocumentsByID(schema docstore.CollectionSchema, ids []string) (map[string]docstore.Document, error) {
	table, err := s.documentTable(schema)
	if err != nil {
		return nil, err
	}
	out := make(map[string]docstore.Document, len(ids))
	if len(ids) == 0 {
		return out, nil
	}
	args := make([]any, len(ids))
	for i, id := range ids {
		args[i] = id
	}
	rows, err := s.home.db.Query(`SELECT `+documentColumns+` FROM `+table+` WHERE id IN (`+strings.TrimSuffix(strings.Repeat("?,", len(ids)), ",")+`)`, args...)
	if err != nil {
		return nil, fmt.Errorf("store: reading %s/%s by id: %w", schema.Namespace, schema.Collection, err)
	}
	defer rows.Close()
	for rows.Next() {
		doc, err := scanDocument(rows)
		if err != nil {
			return nil, fmt.Errorf("store: scanning a %s/%s document: %w", schema.Namespace, schema.Collection, err)
		}
		out[doc.ID] = *doc
	}
	return out, rows.Err()
}

func (s *Store) CountDocuments(schema docstore.CollectionSchema) (int, error) {
	table, err := s.documentTable(schema)
	if err != nil {
		return 0, err
	}
	var n int
	if err := s.home.db.QueryRow(`SELECT COUNT(*) FROM ` + table).Scan(&n); err != nil {
		return 0, fmt.Errorf("store: counting %s/%s: %w", schema.Namespace, schema.Collection, err)
	}
	return n, nil
}

func (s *Store) QueryPlan(c docstore.Compiled) ([]string, error) {
	if s.home.db == nil {
		return nil, fmt.Errorf("store: no database")
	}
	if err := docstore.ValidateTableName(c.Table); err != nil {
		return nil, err
	}
	stmt := `SELECT ` + documentColumns + ` FROM ` + c.Table
	if c.Where != "" {
		stmt += ` WHERE ` + c.Where
	}
	stmt += ` ORDER BY ` + c.Order + ` LIMIT ?`

	rows, err := s.home.db.Query(`EXPLAIN QUERY PLAN `+stmt, append(append([]any{}, c.Args...), c.Limit)...)
	if err != nil {
		return nil, fmt.Errorf("store: explaining query: %w", err)
	}
	defer rows.Close()
	var out []string
	for rows.Next() {
		var id, parent, notUsed int
		var detail string
		if err := rows.Scan(&id, &parent, &notUsed, &detail); err != nil {
			return nil, fmt.Errorf("store: scanning query plan: %w", err)
		}
		out = append(out, detail)
	}
	return out, rows.Err()
}

func (s *Store) documentTable(schema docstore.CollectionSchema) (string, error) {
	if s.home.db == nil {
		return "", fmt.Errorf("store: no database")
	}
	if err := docstore.ValidateTableName(schema.Table); err != nil {
		return "", fmt.Errorf("store: %s/%s: %w", schema.Namespace, schema.Collection, err)
	}
	return schema.Table, nil
}

func createCollectionTable(tx *sql.Tx, table string, fields []docstore.FieldSpec) error {
	if err := docstore.ValidateTableName(table); err != nil {
		return err
	}
	var generatedColumns strings.Builder
	for _, f := range fields {
		generatedColumns.WriteString(", " + generatedColumnDefinition(f))
	}
	if _, err := tx.Exec(fmt.Sprintf(`CREATE TABLE %s (
    id         TEXT NOT NULL PRIMARY KEY,
    body       TEXT NOT NULL,
    rev        INTEGER NOT NULL DEFAULT %d,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
%s) WITHOUT ROWID`, table, docstore.FirstRev, generatedColumns.String())); err != nil {
		return err
	}
	columns := []string{docstore.FieldCreatedAt, docstore.FieldUpdatedAt}
	for _, f := range fields {
		columns = append(columns, docstore.FieldColumn(f.Name))
	}
	for _, col := range columns {
		if err := createFieldIndex(tx, table, col); err != nil {
			return err
		}
	}
	return nil
}

func alterCollectionTable(tx *sql.Tx, table string, before, after []docstore.FieldSpec) error {
	if err := docstore.ValidateTableName(table); err != nil {
		return err
	}
	old := make(map[string]docstore.FieldSpec, len(before))
	for _, f := range before {
		old[f.Name] = f
	}
	want := make(map[string]docstore.FieldSpec, len(after))
	for _, f := range after {
		want[f.Name] = f
	}

	for _, f := range before {
		next, kept := want[f.Name]
		if kept && next.Type == f.Type {
			continue
		}
		if err := dropFieldColumn(tx, table, f); err != nil {
			return err
		}
	}
	for _, f := range after {
		prev, existed := old[f.Name]
		if existed && prev.Type == f.Type {
			continue
		}
		if err := addFieldColumn(tx, table, f); err != nil {
			return err
		}
	}
	return nil
}

func addFieldColumn(tx *sql.Tx, table string, f docstore.FieldSpec) error {
	_, err := tx.Exec(fmt.Sprintf(`ALTER TABLE %s ADD COLUMN %s`, table, generatedColumnDefinition(f)))
	if err != nil {
		return err
	}
	return createFieldIndex(tx, table, docstore.FieldColumn(f.Name))
}

func generatedColumnDefinition(f docstore.FieldSpec) string {
	return fmt.Sprintf(`%s %s GENERATED ALWAYS AS (%s) VIRTUAL`,
		quoteIdent(docstore.FieldColumn(f.Name)), docstore.ColumnAffinity(f.Type), docstore.FieldExpression(f.Name))
}

func dropFieldColumn(tx *sql.Tx, table string, f docstore.FieldSpec) error {
	column := docstore.FieldColumn(f.Name)
	if _, err := tx.Exec(`DROP INDEX IF EXISTS ` + quoteIdent(fieldIndexName(table, column))); err != nil {
		return err
	}
	_, err := tx.Exec(fmt.Sprintf(`ALTER TABLE %s DROP COLUMN %s`, table, quoteIdent(column)))
	return err
}

func createFieldIndex(tx *sql.Tx, table, column string) error {
	_, err := tx.Exec(fmt.Sprintf(`CREATE INDEX %s ON %s (%s, id)`,
		quoteIdent(fieldIndexName(table, column)), table, quoteIdent(column)))
	return err
}

func fieldIndexName(table, column string) string {
	return table + "_" + column
}

func quoteIdent(name string) string {
	return `"` + strings.ReplaceAll(name, `"`, `""`) + `"`
}

type readSnapshot struct {
	conn *sql.Conn
}

func (s *Store) beginReadSnapshot() (*readSnapshot, error) {
	ctx := context.Background()
	conn, err := s.home.db.Conn(ctx)
	if err != nil {
		return nil, err
	}
	if _, err := conn.ExecContext(ctx, `BEGIN DEFERRED`); err != nil {
		_ = conn.Close()
		return nil, err
	}
	return &readSnapshot{conn: conn}, nil
}

func (r *readSnapshot) end() {
	_, _ = r.conn.ExecContext(context.Background(), `ROLLBACK`)
	_ = r.conn.Close()
}

func (r *readSnapshot) Query(query string, args ...any) (*sql.Rows, error) {
	return r.conn.QueryContext(context.Background(), query, args...)
}

func (r *readSnapshot) QueryRow(query string, args ...any) *sql.Row {
	return r.conn.QueryRowContext(context.Background(), query, args...)
}

type rowQuerier interface {
	QueryRow(query string, args ...any) *sql.Row
}

type rowsQuerier interface {
	Query(query string, args ...any) (*sql.Rows, error)
}

type execQuerier interface {
	execer
	rowQuerier
}

func readCollection(q rowQuerier, namespace, collection string) (docstore.CollectionSchema, string, bool, error) {
	schema := docstore.CollectionSchema{Namespace: namespace, Collection: collection}
	var (
		id     int64
		fields string
	)
	err := q.QueryRow(
		`SELECT id, fields_json FROM document_collections WHERE namespace = ? AND collection = ?`,
		namespace, collection).Scan(&id, &fields)
	switch {
	case err == sql.ErrNoRows:
		return schema, "", false, nil
	case err != nil:
		return schema, "", false, fmt.Errorf("store: reading %s/%s: %w", namespace, collection, err)
	}
	if err := json.Unmarshal([]byte(fields), &schema.Fields); err != nil {
		return schema, "", false, fmt.Errorf("store: decoding fields for %s/%s: %w", namespace, collection, err)
	}
	table := docstore.TableName(id)
	schema.Table = table
	return schema, table, true, nil
}

func readCollectionWithText(q rowQuerier, namespace, collection string) (docstore.CollectionSchema, string, bool, error) {
	schema, table, found, err := readCollection(q, namespace, collection)
	if err != nil || !found {
		return schema, table, found, err
	}
	var text string
	if err := q.QueryRow(`SELECT text_json FROM document_collections WHERE namespace = ? AND collection = ?`, namespace, collection).Scan(&text); err != nil {
		return schema, table, found, err
	}
	if err := json.Unmarshal([]byte(text), &schema.Text); err != nil {
		return schema, table, found, err
	}
	return schema, table, found, nil
}

func readCollectionTx(tx *sql.Tx, namespace, collection string) (docstore.CollectionSchema, string, bool, error) {
	return readCollection(tx, namespace, collection)
}

func scanDocument(sc rowScanner) (*docstore.Document, error) {
	var (
		doc                    docstore.Document
		body                   string
		createdStr, updatedStr string
	)
	if err := sc.Scan(&doc.ID, &body, &doc.Rev, &createdStr, &updatedStr); err != nil {
		return nil, err
	}
	doc.Body = json.RawMessage(body)
	doc.CreatedAt = parseStoreTime(createdStr)
	doc.UpdatedAt = parseStoreTime(updatedStr)
	return &doc, nil
}
