package store

import (
	"path/filepath"
	"testing"

	"github.com/victorarias/attn/internal/protocol"
)

func TestViewAnswersMigrationScopesExistingRowsByProfileAndIsolatesProfiles(t *testing.T) {
	path := filepath.Join(t.TempDir(), "view-answers.db")
	db, err := OpenDBAtSchemaVersion(path, 1795997136682221)
	if err != nil {
		t.Fatal(err)
	}
	if _, err := db.Exec(`INSERT INTO profiles (id, name, current_desktop_id, last_used_at, revision, created_at, deleted_at) VALUES
		('p1', 'One', '', '2026-11-30T10:00:00Z', 1, '2026-11-30T09:00:00Z', ''),
		('p2', 'Two', '', '2026-11-30T09:00:00Z', 1, '2026-11-30T09:00:00Z', '')`); err != nil {
		t.Fatal(err)
	}
	if _, err := db.Exec(`INSERT INTO views (profile_id, name, version, machine_id, folder, folder_version) VALUES
		('p2', 'todo', 1, '', '/views/p2/todo', 1)`); err != nil {
		t.Fatal(err)
	}
	if _, err := db.Exec(`INSERT INTO view_drafts (host, path, row, part, answer_json) VALUES
		('home-1', '/views/p2/todo/view.md', '', 'note', '{"part":"note","text":"from p2"}'),
		('home-1', '/shared/view.md', '', 'note', '{"part":"note","text":"from p1"}')`); err != nil {
		t.Fatal(err)
	}
	if _, err := db.Exec(`INSERT INTO view_sends (host, path, sent_at, responses, told) VALUES
		('home-1', '/views/p2/todo/view.md', '2026-11-30T10:01:00Z', '/views/p2/todo/view.responses.json', 1)`); err != nil {
		t.Fatal(err)
	}
	if _, err := db.Exec(`INSERT INTO attachments (attachment_id, profile_id, owner_kind, owner_id, name, media_type, byte_count, state, position) VALUES
		('att-1', 'p1', 'view', 'home-1:/shared/view.md', 'shot.png', 'image/png', 10, 'ready', 0)`); err != nil {
		t.Fatal(err)
	}
	if err := db.Close(); err != nil {
		t.Fatal(err)
	}

	s, err := NewWithDB(path)
	if err != nil {
		t.Fatal(err)
	}
	defer s.Close()

	p2Answers, err := s.ViewAnswers("p2", HostPath{Host: "home-1", Path: "/views/p2/todo/view.md"})
	if err != nil {
		t.Fatal(err)
	}
	if len(p2Answers.Drafts) != 1 || protocol.Deref(p2Answers.Drafts[0].Text) != "from p2" || p2Answers.Sent == nil {
		t.Fatalf("p2 kept-view answers after migration = %+v", p2Answers)
	}

	p1Shared, err := s.ViewAnswers("p1", HostPath{Host: "home-1", Path: "/shared/view.md"})
	if err != nil {
		t.Fatal(err)
	}
	if len(p1Shared.Drafts) != 1 || protocol.Deref(p1Shared.Drafts[0].Text) != "from p1" {
		t.Fatalf("p1 shared-view answers after migration = %+v", p1Shared)
	}
	p2Shared, err := s.ViewAnswers("p2", HostPath{Host: "home-1", Path: "/shared/view.md"})
	if err != nil {
		t.Fatal(err)
	}
	if len(p2Shared.Drafts) != 0 {
		t.Fatalf("p2 leaked p1 drafts on shared path: %+v", p2Shared.Drafts)
	}

	att, err := s.Attachment("att-1")
	if err != nil || att == nil {
		t.Fatalf("attachment att-1: %v, %v", att, err)
	}
	if att.Owner.ID != "p1:home-1:/shared/view.md" {
		t.Fatalf("migrated attachment owner_id = %q, want p1:home-1:/shared/view.md", att.Owner.ID)
	}

	shared := HostPath{Host: "home-1", Path: "/shared/view.md"}
	if err := s.SaveViewAnswer("p2", shared, protocol.ViewAnswer{Part: protocol.Ptr("note"), Text: protocol.Ptr("p2 own draft")}); err != nil {
		t.Fatal(err)
	}
	p1After, err := s.ViewAnswers("p1", shared)
	if err != nil {
		t.Fatal(err)
	}
	if len(p1After.Drafts) != 1 || protocol.Deref(p1After.Drafts[0].Text) != "from p1" {
		t.Fatalf("p2 saving on shared path overwrote p1: %+v", p1After)
	}
}
