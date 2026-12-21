package store

import (
	"encoding/json"
	"path/filepath"
	"testing"
	"time"

	"github.com/victorarias/attn/internal/docstore"
	"github.com/victorarias/attn/internal/garden"
	"github.com/victorarias/attn/internal/garden/events"
)

func TestSeedFileRenameMigrationKeepsOldNotesCheckEvidenceAndEventsReadable(t *testing.T) {
	const beforeRename = 1796682782768354 - 1
	path := filepath.Join(t.TempDir(), "seed-file-rename.db")
	old, err := newStoreAtVersion(path, beforeRename)
	if err != nil {
		t.Fatal(err)
	}
	profile, _ := mustCreateProfile(t, old, "Work")
	now := time.Now()
	put := func(schema docstore.CollectionSchema, id, body string) {
		t.Helper()
		if _, err := old.DefineDocumentCollection(schema, now); err != nil {
			t.Fatal(err)
		}
		declared, _, err := old.DocumentCollection(schema.Namespace, schema.Collection)
		if err != nil {
			t.Fatal(err)
		}
		if _, err := old.PutDocument(*declared, id, []byte(body), now, nil); err != nil {
			t.Fatal(err)
		}
	}
	put(garden.SeedsSchema(), "s-proven", `{"id":"s-proven","profile_id":"`+profile.ID+`","title":"Proven","status":"growing","step_slug":"proven","edges":[],"vars":[],
		"checks":[{"id":"C1","text":"Retries pass"}],
		"check_results":{"C1":{"report":{"summary":"Retries pass","evidence":[{"artifact":"retry.log","size":12,"modified_at":"2026-12-01T10:00:00Z"},{"url":"https://example.com/run/1"}],"at":"2026-12-01T10:00:00Z"}}}}`)
	put(garden.SeedsSchema(), "s-plain", `{"id":"s-plain","profile_id":"`+profile.ID+`","title":"Plain","status":"planted","step_slug":"plain","edges":[],"vars":[]}`)
	put(garden.NotesSchema(), "n-attach", `{"id":"n-attach","seed":"s-proven","kind":"attach","body":"attached plan.md","artifact":{"kind":"markdown_file","path":"plan.md","repository":"attn"}}`)
	put(garden.NotesSchema(), "n-plain", `{"id":"n-plain","seed":"s-proven","kind":"note","body":"artifact"}`)
	for _, query := range []string{
		`INSERT INTO bus_events(seq, name, subject, created_at) VALUES (41, 'garden.seed.artifact.changed', 's-proven', '2026-12-01T10:00:00Z'), (42, 'garden.seed.note.added', 's-proven', '2026-12-01T10:00:01Z')`,
		`INSERT INTO garden_seed_event_sources(source_kind, source_id, event_name, event_seq) VALUES ('artifact_transfer', 'tr-1', 'garden.seed.artifact.changed', 41)`,
	} {
		if _, err := old.home.db.Exec(query); err != nil {
			t.Fatal(err)
		}
	}
	if err := old.Close(); err != nil {
		t.Fatal(err)
	}

	upgraded, err := NewWithDB(path)
	if err != nil {
		t.Fatal(err)
	}
	defer upgraded.Close()
	read := func(collection, id string) ([]byte, int64) {
		t.Helper()
		schema, _, err := upgraded.DocumentCollection(garden.Namespace, collection)
		if err != nil {
			t.Fatal(err)
		}
		doc, found, err := upgraded.GetDocument(*schema, id)
		if err != nil || !found {
			t.Fatalf("%s %s: found=%v %v", collection, id, found, err)
		}
		return doc.Body, doc.Rev
	}

	body, rev := read(garden.CollectionSeeds, "s-proven")
	seed, err := garden.Decode(body)
	if err != nil {
		t.Fatal(err)
	}
	evidence := seed.CheckResults["C1"].Report.Evidence
	if len(evidence) != 2 || evidence[0].File != "retry.log" || evidence[0].Size != 12 || evidence[1].URL != "https://example.com/run/1" || rev != 2 {
		t.Errorf("the report on s-proven cites %+v at rev %d, want retry.log (12 bytes) then the run URL, at rev 2", evidence, rev)
	}
	if _, rev := read(garden.CollectionSeeds, "s-plain"); rev != 1 {
		t.Errorf("s-plain, which cites nothing, moved to rev %d, want 1", rev)
	}

	body, rev = read(garden.CollectionNotes, "n-attach")
	var note garden.Note
	if err := json.Unmarshal(body, &note); err != nil {
		t.Fatal(err)
	}
	if note.Document == nil || note.Document.Path != "plan.md" || note.Document.Repository != "attn" || rev != 2 {
		t.Errorf("the attach note carries %+v at rev %d, want plan.md in attn at rev 2", note.Document, rev)
	}
	if body, rev := read(garden.CollectionNotes, "n-plain"); rev != 1 || !json.Valid(body) {
		t.Errorf("the plain note moved to rev %d, want 1", rev)
	}

	var changed, noted, sourced string
	if err := upgraded.home.db.QueryRow(`SELECT (SELECT name FROM bus_events WHERE seq = 41), (SELECT name FROM bus_events WHERE seq = 42), (SELECT event_name FROM garden_seed_event_sources WHERE source_id = 'tr-1')`).Scan(&changed, &noted, &sourced); err != nil {
		t.Fatal(err)
	}
	if changed != events.NameFileChanged || sourced != events.NameFileChanged || noted != events.NameNoteAdded {
		t.Errorf("stored events read %q and %q with source %q, want %q, %q and source %q", changed, noted, sourced, events.NameFileChanged, events.NameNoteAdded, events.NameFileChanged)
	}
}
