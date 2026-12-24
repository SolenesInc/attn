package store

import (
	"path/filepath"
	"reflect"
	"testing"
	"time"

	"github.com/victorarias/attn/internal/garden"
	"github.com/victorarias/attn/internal/protocol"
)

const beforeDraftsHoldAskAnswers = 1798072600544583 - 1

func TestAnUpgradeKeepsUnsentAskAnswersAndTerminalAnnotations(t *testing.T) {
	path := filepath.Join(t.TempDir(), "attn.db")
	older, err := newStoreAtVersion(path, beforeDraftsHoldAskAnswers)
	if err != nil {
		t.Fatal(err)
	}
	now := time.Now().UTC().Truncate(time.Second)
	work, _ := mustCreateProfile(t, older, "work")
	side, _ := mustCreateProfile(t, older, "side")
	if _, err := older.DefineDocumentCollection(garden.SeedsSchema(), now); err != nil {
		t.Fatal(err)
	}
	seeds, _, err := older.DocumentCollection(garden.Namespace, garden.CollectionSeeds)
	if err != nil {
		t.Fatal(err)
	}
	seed, err := garden.Seed{ID: "s-side", ProfileID: side.ID, Title: "On the side", Status: garden.StatusGrowing}.Encode()
	if err != nil {
		t.Fatal(err)
	}
	if _, err := older.PutDocument(*seeds, "s-side", seed, now, nil); err != nil {
		t.Fatal(err)
	}
	run := func(statement string, args ...any) {
		t.Helper()
		if _, err := older.home.db.Exec(statement, args...); err != nil {
			t.Fatalf("%s: %v", statement, err)
		}
	}
	self := older.MachineID()
	run(`INSERT INTO sessions (id, user_label, directory, host, profile_id, closed_at) VALUES ('open', 'o', '/shop', ?, ?, ''), ('closed', 'c', '/shop', ?, ?, 't')`, self, work.ID, self, work.ID)
	run(`INSERT INTO crew_members (member_key, profile_id, name) VALUES ('scout', ?, 'Scout')`, side.ID)
	for id, address := range map[string]string{"by-session": "session:open", "by-member": "member:scout", "by-seed": "seed:s-side", "unreadable": "session:open"} {
		run(`INSERT INTO asks (id, session_id, address, subject, markdown, base_dir, created_at, host) VALUES (?, 'open', ?, 'a', 'm', '/shop', 't', ?)`, id, address, self)
	}
	for id, written := range map[string]string{
		"by-session": `{"generation":4,"answers":[{"key":"q1","picked":["Postgres"],"condition":"only once staging has it","attachments":["f-1"]}],"note":"Half of what I mean","attachments":["f-2"]}`,
		"by-member":  `{"generation":1,"answers":[],"note":"To the scout"}`,
		"by-seed":    `{"generation":2,"answers":[],"note":"To the seed"}`,
		"unreadable": `{"generation":3`,
	} {
		run(`INSERT INTO ask_drafts (ask_id, generation, draft, updated_at) VALUES (?, 4, ?, 't')`, id, written)
	}
	const mark = `[{"id":"a1","message_key":"m1","start":4,"end":21,"quote":"cache keeps every","quick_label_id":"i-agree","comment":"Rows go after a minute"}]`
	run(`INSERT INTO session_annotation_drafts (session_id, annotations_json, note, generation, tombstone_generation, updated_at) VALUES ('open', ?, 'Look again', 7, 3, 't'), ('closed', ?, '', 1, 0, 't')`, mark, mark)
	run(`INSERT INTO sessions (id, user_label, directory, host, profile_id) VALUES ('sent', 's', '/shop', ?, ?)`, self, work.ID)
	run(`INSERT INTO session_annotation_drafts (session_id, annotations_json, note, generation, tombstone_generation, updated_at) VALUES ('sent', '[]', '', 2, 5, 't')`)
	if err := older.Close(); err != nil {
		t.Fatal(err)
	}

	s, err := NewWithDB(path)
	if err != nil {
		t.Fatal(err)
	}
	defer s.Close()
	ask := func(id string, answer protocol.AskDraft) protocol.Draft {
		return protocol.Draft{Owner: protocol.DraftOwner{Kind: protocol.DraftKindAsk, ID: id}, Generation: 4, Ask: &answer}
	}
	annotations := func(id string, generation int, note *string) protocol.Draft {
		return protocol.Draft{Owner: protocol.DraftOwner{Kind: protocol.DraftKindAnnotations, ID: id}, Generation: generation, Annotations: &protocol.AnnotationsDraft{Note: note, Marks: []protocol.SessionAnnotation{
			{ID: "a1", MessageKey: "m1", Start: 4, End: 21, Quote: "cache keeps every", QuickLabelID: protocol.Ptr("i-agree"), Comment: "Rows go after a minute"},
		}}}
	}
	for profile, want := range map[string][]protocol.Draft{
		work.ID: {
			annotations("closed", 1, nil),
			annotations("open", 7, protocol.Ptr("Look again")),
			ask("by-session", protocol.AskDraft{
				Answers:     []protocol.AskAnswer{{Key: "q1", Picked: []string{"Postgres"}, Condition: protocol.Ptr("only once staging has it"), Attachments: []string{"f-1"}}},
				Note:        protocol.Ptr("Half of what I mean"),
				Attachments: []string{"f-2"},
			}),
		},
		side.ID: {
			ask("by-member", protocol.AskDraft{Answers: []protocol.AskAnswer{}, Note: protocol.Ptr("To the scout")}),
			ask("by-seed", protocol.AskDraft{Answers: []protocol.AskAnswer{}, Note: protocol.Ptr("To the seed")}),
		},
	} {
		if got, err := s.ForProfile(profile).Drafts(); err != nil || !reflect.DeepEqual(got, want) {
			t.Errorf("profile %s upgraded to the drafts\n%+v, %v\nwant\n%+v", profile, got, err, want)
		}
	}
}
