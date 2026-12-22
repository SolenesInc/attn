package store

import (
	"database/sql"
	"encoding/json"
	"errors"
	"fmt"
	"path/filepath"
	"reflect"
	"slices"
	"strings"
	"testing"
	"time"

	"github.com/victorarias/attn/internal/crew"
	"github.com/victorarias/attn/internal/docstore"
	"github.com/victorarias/attn/internal/garden"
	"github.com/victorarias/attn/internal/layouttree"
	"github.com/victorarias/attn/internal/profiles"
	"github.com/victorarias/attn/internal/protocol"
)

func openProfileStore(t *testing.T) (*Store, func() *Store) {
	t.Helper()
	dbPath := filepath.Join(t.TempDir(), "attn.db")
	s, err := NewWithDB(dbPath)
	if err != nil {
		t.Fatalf("NewWithDB: %v", err)
	}
	current := s
	t.Cleanup(func() { current.Close() })
	restart := func() *Store {
		t.Helper()
		if err := current.Close(); err != nil {
			t.Fatalf("closing store before restart: %v", err)
		}
		reopened, err := NewWithDB(dbPath)
		if err != nil {
			t.Fatalf("reopening store: %v", err)
		}
		current = reopened
		return reopened
	}
	return s, restart
}

func addProfileSession(t *testing.T, s *Store, id, profileID string) {
	t.Helper()
	now := string(protocol.TimestampNow())
	if err := s.AddChecked(&protocol.Session{
		ID: protocol.SessionID(id), Label: id, Agent: "codex", Directory: "/tmp/project", ProfileID: profileID,
		State: protocol.SessionStateIdle, StateSince: now, StateUpdatedAt: now, LastSeen: now,
	}, id); err != nil {
		t.Fatalf("adding session %s: %v", id, err)
	}
}

func mustPlace(t *testing.T, s *Store, desktopID, sessionID string) (profiles.Desktop, string) {
	t.Helper()
	placed, paneID, err := s.PlaceSession(SessionPlacementRequest{
		DesktopID: desktopID, SessionID: protocol.SessionID(sessionID),
		Direction: layouttree.DirectionVertical, Title: sessionID,
	})
	if err != nil {
		t.Fatalf("PlaceSession(%s on %s): %v", sessionID, desktopID, err)
	}
	return placed, paneID
}

func wantCode(t *testing.T, err error, code profiles.Code) *profiles.Error {
	t.Helper()
	var profileErr *profiles.Error
	if !errors.As(err, &profileErr) {
		t.Fatalf("error = %v, want a profiles error with code %s", err, code)
	}
	if profileErr.Code != code {
		t.Fatalf("error code = %s (%s), want %s", profileErr.Code, profileErr.Message, code)
	}
	return profileErr
}

func TestCorruptArrangementsAreRefusedNotNormalized(t *testing.T) {
	s, _ := openProfileStore(t)
	profile, desktop := mustCreateProfile(t, s, "Main")
	addProfileSession(t, s, "agent-a", profile.ID)
	placed, paneA := mustPlace(t, s, desktop.ID, "agent-a")

	cases := []struct {
		name    string
		corrupt func(profiles.Desktop) profiles.Desktop
	}{
		{"leaf without a pane row", func(d profiles.Desktop) profiles.Desktop {
			d.Tree, _ = layouttree.Split(d.Tree, paneA, "pane-orphan", "split-1", layouttree.DirectionVertical, 0.5)
			return d
		}},
		{"pane row without a leaf", func(d profiles.Desktop) profiles.Desktop {
			d.Panes = append(d.Panes, profiles.Pane{PaneID: "pane-extra", Kind: profiles.PaneKindAgent, SessionID: "agent-a", Status: profiles.PaneStatusReady})
			return d
		}},
		{"ratio outside the open interval", func(d profiles.Desktop) profiles.Desktop {
			d.Tree = layouttree.Node{Type: "split", SplitID: "split-1", Direction: layouttree.DirectionVertical, Ratio: 1.5, Children: []layouttree.Node{d.Tree, {Type: "tile", TileID: "tile-1", TileKind: "markdown"}}}
			return d
		}},
		{"split with one child", func(d profiles.Desktop) profiles.Desktop {
			d.Tree = layouttree.Node{Type: "split", SplitID: "split-1", Direction: layouttree.DirectionVertical, Ratio: 0.5, Children: []layouttree.Node{d.Tree}}
			return d
		}},
	}
	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			_, err := s.EditDesktopArrangement(desktop.ID, func(d profiles.Desktop) (profiles.Desktop, error) {
				return tc.corrupt(d), nil
			})
			wantCode(t, err, profiles.CodeInvalid)
			got, _ := s.GetDesktop(desktop.ID)
			if !reflect.DeepEqual(got, placed) {
				t.Fatalf("a refused write changed the desktop:\n got: %+v\nwant: %+v", got, placed)
			}
		})
	}
}

func TestReAddingASessionNeverChangesItsProfile(t *testing.T) {
	s, _ := openProfileStore(t)
	home, _ := mustCreateProfile(t, s, "Home")
	work, _ := mustCreateProfile(t, s, "Work")
	addProfileSession(t, s, "agent", home.ID)

	session := s.Get("agent")
	session.ProfileID = work.ID
	if err := s.AddChecked(session, ""); err != nil {
		t.Fatal(err)
	}
	session.ProfileID = ""
	if err := s.AddChecked(session, ""); err != nil {
		t.Fatal(err)
	}
	if got := s.Get("agent").ProfileID; got != home.ID {
		t.Fatalf("profile after re-adds = %q, want %s: membership changes only through a move", got, home.ID)
	}
}

func TestDeletingAProfileRemovesItsViewsAndFollowedViewsExcludesSoftDeletedProfiles(t *testing.T) {
	s, restart := openProfileStore(t)
	home, _ := mustCreateProfile(t, s, "Home")
	side, _ := mustCreateProfile(t, s, "Side")

	now := time.Now().UTC()
	files := map[string][]byte{"view.md": []byte("# Lookout\n")}
	if err := s.KeepView(home.ID, "keep-home", "", ViewVersion{SavedAt: now}, files); err != nil {
		t.Fatal(err)
	}
	if err := s.SetViewFollows(home.ID, "keep-home", "/tmp/home-folder"); err != nil {
		t.Fatal(err)
	}
	if err := s.KeepView(side.ID, "lookout", "", ViewVersion{SavedAt: now}, files); err != nil {
		t.Fatal(err)
	}
	if err := s.SetViewFollows(side.ID, "lookout", "/tmp/side-folder"); err != nil {
		t.Fatal(err)
	}
	if err := s.SetViewFolder(side.ID, "lookout", "self", "/tmp/placed/lookout", 1); err != nil {
		t.Fatal(err)
	}
	viewPath := HostPath{Host: "self", Path: "/tmp/placed/lookout/view.md"}
	if err := s.SaveViewAnswer(side.ID, viewPath, protocol.ViewAnswer{Row: protocol.Ptr("r1"), Part: protocol.Ptr("p1"), Text: protocol.Ptr("yes")}); err != nil {
		t.Fatal(err)
	}
	if err := s.RecordViewSent(side.ID, viewPath, protocol.ViewSent{At: now.Format(time.RFC3339Nano), Responses: "[]", Told: true}); err != nil {
		t.Fatal(err)
	}
	if err := s.StartViewCommands(side.ID, viewPath.Path, "self", []StartedViewCommand{{Line: "echo ok", ScriptSHA256: "abc"}}, now); err != nil {
		t.Fatal(err)
	}

	if _, _, err := s.DeleteProfile(side.ID, side.Revision, 0); err != nil {
		t.Fatalf("DeleteProfile: %v", err)
	}
	s = restart()

	followed, err := s.FollowedViews()
	if err != nil {
		t.Fatal(err)
	}
	if len(followed) != 1 || followed[0].ProfileID != home.ID || followed[0].Name != "keep-home" {
		t.Fatalf("FollowedViews after delete + restart = %+v, want only home's keep-home", followed)
	}
	for _, table := range []string{"views", "view_versions", "view_files", "view_started", "view_drafts", "view_sends"} {
		var count int
		if err := s.home.db.QueryRow(`SELECT COUNT(*) FROM `+table+` WHERE profile_id = ?`, side.ID).Scan(&count); err != nil {
			t.Fatalf("count %s: %v", table, err)
		}
		if count != 0 {
			t.Errorf("%s still has %d rows for deleted profile %s", table, count, side.ID)
		}
	}

	if _, err := s.home.db.Exec(`INSERT INTO views (profile_id, name, version, machine_id, follows) VALUES (?, 'stale', 1, '', '/tmp/legacy-folder')`, side.ID); err != nil {
		t.Fatal(err)
	}
	followed, err = s.FollowedViews()
	if err != nil {
		t.Fatal(err)
	}
	if len(followed) != 1 || followed[0].ProfileID != home.ID {
		t.Fatalf("FollowedViews with stale row on soft-deleted profile = %+v, want only home's view", followed)
	}
}

func TestDeleteProfileLeavesZeroOrphanedRowsAcrossEveryProfileTable(t *testing.T) {
	s, _ := openProfileStore(t)
	home, homeDesk := mustCreateProfile(t, s, "Home")
	side, sideDesk := mustCreateProfile(t, s, "Side")
	selfID := s.MachineID()
	nowAt := time.Now().UTC()
	now := nowAt.Format(time.RFC3339)

	archivedProfileTables := map[string]string{
		"profiles":        "soft-deleted profile row keeps deleted_at and name for closed session ledger history",
		"sessions":        "closed sessions stay archived in the session ledger",
		"session_runtime": "closed session runtime stays joined by sessions_with_runtime for session ledger history",
		"crew_members":    "retired tombstones prevent startup notebook/crew reconciliation from adopting a deleted profile's crew folder into a surviving profile",
		"saved_checkouts": "git-ref-backed saved checkouts remain saved for deleted-only profiles and are reassigned by daemon when shared with surviving profiles",
	}

	globalTables := map[string]string{
		"analytics_builds":                "home-wide build metadata",
		"analytics_outbox":                "home-wide telemetry outbox",
		"analytics_sequences":             "home-wide telemetry sequence",
		"authors":                         "home-wide GitHub author state",
		"bus_consumers":                   "home-wide durable bus consumers",
		"bus_events":                      "home-wide durable event log",
		"delegation_preference_revisions": "home-wide delegation preferences",
		"document_collections":            "collection catalog (verified separately for views/<profile> drops)",
		"garden_seed_event_receipts":      "home-wide event receipts keyed by bus event seq",
		"github_hosts":                    "home-wide GitHub hosts",
		"kept_conversations":              "archive keyed by agent+resume_id (pins cleaned per profile)",
		"live_doc_ops":                    "file-path live doc ops",
		"live_docs":                       "file-path live docs",
		"machines":                        "home-wide enrolled machines",
		"markdown_annotation_drafts":      "file-path markdown annotation drafts",
		"notebook_folders":                "filesystem notebook folder keys",
		"outpost_outbox":                  "home-wide outpost replication outbox",
		"pr_interactions":                 "home-wide GitHub PR interaction state",
		"profile_migration":               "singleton migration ledger",
		"prs":                             "home-wide GitHub PR cache",
		"repos":                           "home-wide GitHub repo state",
		"repository_choices":              "home-wide repository pin/default clone choices",
		"review_comments":                 "file-path code review comments",
		"review_viewed_files":             "file-path code review viewed files",
		"reviewer_sessions":               "file-path code review sessions",
		"reviews":                         "file-path code reviews",
		"schema_migrations":               "SQLite schema migration ledger",
		"secrets":                         "home-wide encrypted secrets",
		"settings":                        "home-wide settings",
		"update_run_outposts":             "home-wide self-update outpost status",
		"update_runs":                     "home-wide self-update runs",
		"adapter_terminals":               "machine-wide PTY adapter terminal registry",
		"forgotten_worktree_pins":         "machine-wide forgotten worktree pins",
		"machine_identity":                "machine singleton identity",
		"machine_settings":                "machine-wide settings",
		"monitored_worktree_repositories": "machine-wide monitored git repositories",
		"repo_integration_branches":       "machine-wide repository integration branches",
		"repo_merged_branches":            "machine-wide repository merged branches",
		"supervised_parks":                "machine-wide supervisor park state",
		"worktree_sweep_log":              "machine-wide repository worktree sweep log",
		"worktrees":                       "machine-wide git worktree registry",
	}

	mustExecDB := func(db *sql.DB, query string, args ...any) {
		t.Helper()
		if _, err := db.Exec(query, args...); err != nil {
			t.Fatalf("exec %q: %v", query, err)
		}
	}
	mustExec := func(query string, args ...any) {
		t.Helper()
		mustExecDB(s.home.db, query, args...)
	}

	type profileFixture struct {
		profileID   string
		desktopID   string
		tag         string
		sessionID   string
		memberKey   string
		seedID      string
		askIDs      []string
		defID       int64
		occID       string
		runID       string
		artifactID  string
		viewNS      string
		viewCol     string
		viewDocID   string
		customDocID string
	}

	defineSchema := func(schema docstore.CollectionSchema) docstore.CollectionSchema {
		t.Helper()
		if _, err := s.DefineDocumentCollection(schema, nowAt); err != nil {
			t.Fatalf("DefineDocumentCollection(%s/%s): %v", schema.Namespace, schema.Collection, err)
		}
		stored, ok, err := s.DocumentCollection(schema.Namespace, schema.Collection)
		if err != nil || !ok {
			t.Fatalf("DocumentCollection(%s/%s): ok=%v err=%v", schema.Namespace, schema.Collection, ok, err)
		}
		return *stored
	}
	putDoc := func(schema docstore.CollectionSchema, id string, doc any) {
		t.Helper()
		raw, err := json.Marshal(doc)
		if err != nil {
			t.Fatal(err)
		}
		if _, err := s.PutDocument(schema, id, raw, nowAt, nil); err != nil {
			t.Fatalf("PutDocument(%s/%s, %s): %v", schema.Namespace, schema.Collection, id, err)
		}
	}

	seedsSchema := defineSchema(garden.SeedsSchema())
	seedBodiesSchema := defineSchema(garden.SeedBodiesSchema())
	notesSchema := defineSchema(garden.NotesSchema())
	bodyVersionsSchema := defineSchema(garden.BodyVersionsSchema())
	dispatchesSchema := defineSchema(garden.DispatchesSchema())
	bedsSchema := defineSchema(garden.BedsSchema())
	reviewRunsSchema := defineSchema(docstore.CollectionSchema{
		Namespace:  garden.Namespace,
		Collection: garden.CollectionReviewRuns,
		Fields:     []docstore.FieldSpec{{Name: "profile_id", Type: docstore.FieldString}},
	})
	crewMembersSchema := defineSchema(crew.MembersSchema())
	customPluginSchema := defineSchema(docstore.CollectionSchema{
		Namespace:  "custom/plugin",
		Collection: "items",
		Fields:     []docstore.FieldSpec{{Name: "profile_id", Type: docstore.FieldString}},
		Text:       []string{"title"},
	})

	seedBase := func(profileID, desktopID, tag string) profileFixture {
		t.Helper()
		f := profileFixture{
			profileID:   profileID,
			desktopID:   desktopID,
			tag:         tag,
			sessionID:   "sess-" + tag,
			memberKey:   "chief-" + tag,
			seedID:      "seed-" + tag,
			askIDs:      []string{"ask-sess-" + tag, "ask-member-" + tag, "ask-seed-" + tag},
			occID:       "occ-" + tag,
			runID:       "run-" + tag,
			artifactID:  "art-" + tag,
			viewNS:      "views/" + profileID,
			viewCol:     "board_items",
			viewDocID:   "vdoc-" + tag,
			customDocID: "cdoc-" + tag,
		}
		mustExec(`INSERT INTO sessions (id, user_label, agent, directory, profile_id, closed_at, close_reason, host) VALUES (?, ?, 'claude', ?, ?, ?, 'done', ?)`,
			f.sessionID, "Session "+tag, "/tmp/"+tag, profileID, now, selfID)
		mustExec(`INSERT INTO session_runtime (session_id, state, state_since, state_updated_at, last_seen, live, agent) VALUES (?, 'idle', ?, ?, ?, 0, 'claude')`,
			f.sessionID, now, now, now)
		mustExec(`INSERT INTO crew_members (member_key, profile_id, name, latest_session, retired_at) VALUES (?, ?, ?, ?, ?)`,
			f.memberKey, profileID, "Chief "+tag, f.sessionID, now)

		defRes, err := s.home.db.Exec(
			`INSERT INTO automation_definitions (name, enabled, revision, spec_json, created_at, updated_at, deleted_at, profile_id) VALUES (?, 0, 1, '{}', ?, ?, ?, ?)`,
			"deleted-def-"+tag, now, now, now, profileID,
		)
		if err != nil {
			t.Fatalf("insert automation_definitions (%s): %v", tag, err)
		}
		defID, err := defRes.LastInsertId()
		if err != nil {
			t.Fatalf("last insert id (%s): %v", tag, err)
		}
		f.defID = defID

		putDoc(seedsSchema, f.seedID, map[string]any{
			"id": f.seedID, "profile_id": profileID, "title": "Closed seed " + tag,
			"status": "harvested", "created_at": now, "updated_at": now,
		})
		putDoc(seedBodiesSchema, f.seedID, map[string]any{"body": "Body text for " + tag})
		putDoc(notesSchema, "note-"+tag, map[string]any{"id": "note-" + tag, "seed": f.seedID, "kind": "note", "body": "Note body " + tag})
		putDoc(bodyVersionsSchema, f.seedID+"-v1", map[string]any{"seed": f.seedID, "version": 1, "body": "v1 body " + tag})
		putDoc(dispatchesSchema, "disp-"+tag, map[string]any{"session_id": f.sessionID, "crown": f.seedID})
		putDoc(reviewRunsSchema, "rev-"+tag, map[string]any{"profile_id": profileID, "seed_id": f.seedID})
		putDoc(bedsSchema, "bed-"+tag, map[string]any{"id": "bed-" + tag, "profile_id": profileID, "name": "Bed " + tag, "slug": "bed-" + tag})
		putDoc(crewMembersSchema, f.memberKey, crew.Member{
			ID:        "m-" + tag,
			ProfileID: profileID,
			Name:      "Chief " + tag,
			Retired:   true,
			CWD:       "/tmp/" + tag,
			Agent:     "claude",
			Model:     "sonnet",
		})
		putDoc(customPluginSchema, f.customDocID, map[string]any{"profile_id": profileID, "title": "Plugin item " + tag})

		viewSchema := defineSchema(docstore.CollectionSchema{
			Namespace:  f.viewNS,
			Collection: f.viewCol,
			Text:       []string{"note"},
		})
		putDoc(viewSchema, f.viewDocID, map[string]any{"note": "View doc " + tag})

		return f
	}

	homeFix := seedBase(home.ID, homeDesk.ID, "home")
	sideFix := seedBase(side.ID, sideDesk.ID, "side")

	directSeeders := map[string]func(f profileFixture){
		"approval_rules": func(f profileFixture) {
			mustExec(`INSERT INTO approval_rules (id, profile_id, tool, pattern, scope, made_in, made_at) VALUES (?, ?, 'bash', 'ls', 'always', ?, ?)`, "rule-"+f.tag, f.profileID, f.sessionID, now)
		},
		"artifacts": func(f profileFixture) {
			mustExec(`INSERT INTO artifacts (id, profile_id, owner_session_id, name, created_at_ms) VALUES (?, ?, ?, ?, 100)`, f.artifactID, f.profileID, f.sessionID, "report-"+f.tag)
		},
		"attachments": func(f profileFixture) {
			mustExec(`INSERT INTO attachments (attachment_id, profile_id, owner_kind, owner_id, name, state) VALUES (?, ?, 'ask', ?, 'pic.png', 'ready')`, "att-"+f.tag, f.profileID, f.askIDs[0])
		},
		"attndoc_sidecar": func(f profileFixture) {
			mustExec(`INSERT INTO attndoc_sidecar (profile_id, doc_key, updated_at) VALUES (?, ?, ?)`, f.profileID, "doc-"+f.tag, now)
		},
		"attndoc_sidecar_ops": func(f profileFixture) {
			mustExec(`INSERT INTO attndoc_sidecar_ops (profile_id, doc_key, rev, op_id, client_id, ops, created_at) VALUES (?, ?, 1, ?, 'c1', '[]', ?)`, f.profileID, "doc-"+f.tag, "op-"+f.tag, now)
		},
		"automation_continuity_bindings": func(f profileFixture) {
			mustExec(`INSERT INTO automation_continuity_bindings (id, definition_id, continuity_key, ticket_id, session_id, created_at, updated_at, profile_id) VALUES (?, ?, 'ck', 'tk', ?, ?, ?, ?)`, "acb-"+f.tag, f.defID, f.sessionID, now, now, f.profileID)
		},
		"automation_definitions": func(profileFixture) {},
		"automation_runs": func(f profileFixture) {
			mustExec(`INSERT INTO automation_runs (id, definition_id, occurrence_id, definition_revision, snapshot_json, state, ticket_id, session_id, created_at, updated_at, profile_id) VALUES (?, ?, ?, 1, '{}', 'completed', 'tk', ?, ?, ?, ?)`, f.runID, f.defID, f.occID, f.sessionID, now, now, f.profileID)
		},
		"bots": func(f profileFixture) {
			mustExec(`INSERT INTO bots (id, profile_id, name, folder, session_id, created_at) VALUES (?, ?, ?, '/tmp/bot', ?, ?)`, "bot-"+f.tag, f.profileID, "Bot"+f.tag, "bot-sess-"+f.tag, now)
		},
		"command_usage": func(f profileFixture) {
			mustExec(`INSERT INTO command_usage (profile_id, command_id, score, last_used_at) VALUES (?, 'palette.open', 1.0, ?)`, f.profileID, now)
		},
		"delegation_operations": func(f profileFixture) {
			mustExec(`INSERT INTO delegation_operations (request_id, operation_id, request_json, state, progress, session_id, created_at, updated_at, profile_id) VALUES (?, ?, '{}', 'completed', 'done', ?, ?, ?, ?)`, "req-"+f.tag, "op-"+f.tag, f.sessionID, now, now, f.profileID)
			mustExec(`INSERT INTO delegation_operations (request_id, operation_id, request_json, state, progress, session_id, created_at, updated_at, profile_id) VALUES (?, ?, ?, 'failed', 'failed', '', ?, ?, '')`, "req-empty-profile-"+f.tag, "op-empty-profile-"+f.tag, fmt.Sprintf(`{"profile_id":%q}`, f.profileID), now, now)
			mustExec(`INSERT INTO delegation_operations (request_id, operation_id, request_json, state, progress, session_id, created_at, updated_at, profile_id) VALUES (?, ?, '{}', 'failed', 'failed', ?, ?, ?, '')`, "req-empty-sess-"+f.tag, "op-empty-sess-"+f.tag, f.sessionID, now, now)
		},
		"desktops": func(profileFixture) {},
		"file_activity": func(f profileFixture) {
			mustExec(`INSERT INTO file_activity (profile_id, host, path, source, last_at) VALUES (?, ?, ?, 'opened', ?)`, f.profileID, selfID, "/tmp/file-"+f.tag+".md", now)
		},
		"model_calls": func(f profileFixture) {
			mustExec(`INSERT INTO model_calls (profile_id, at, sender, purpose, harness, model, took_ms, model_ms, tokens_in, tokens_out, cost_usd, outcome) VALUES (?, ?, ?, 'test', 'claude', 'haiku', 10, 5, 1, 1, 0.0, 'answered')`, f.profileID, now, "sender-"+f.tag)
		},
		"module_command_runs": func(f profileFixture) {
			mustExec(`INSERT INTO module_command_runs (profile_id, run_id, module, command, program, caller, started_at) VALUES (?, ?, 'mod', 'cmd', 'prog', 'user', ?)`, f.profileID, "mrun-"+f.tag, now)
		},
		"notice_runs": func(f profileFixture) {
			mustExec(`INSERT INTO notice_runs (profile_id, ended_at, session_id) VALUES (?, ?, ?)`, f.profileID, now, f.sessionID)
		},
		"notifications": func(f profileFixture) {
			mustExec(`INSERT INTO notifications (id, kind, created_at, profile_id) VALUES (?, 'info', ?, ?)`, "notif-"+f.tag, now, f.profileID)
		},
		"paired_senders": func(f profileFixture) {
			mustExec(`INSERT INTO paired_senders (id, profile_id, name, token_hash, created_at) VALUES (?, ?, ?, ?, ?)`, "sender-"+f.tag, f.profileID, "App"+f.tag, "hash-"+f.tag, now)
		},
		"phone_pairings": func(f profileFixture) {
			mustExec(`INSERT INTO phone_pairings (device_id, profile_id, device_sign_pub, device_noise_pub, name, created_at, last_seen_at) VALUES (?, ?, X'01', X'02', 'Phone', ?, ?)`, "dev-"+f.tag, f.profileID, now, now)
		},
		"phone_push_bells": func(f profileFixture) {
			mustExec(`INSERT INTO phone_push_bells (profile_id, device_id, session_id, level) VALUES (?, '', ?, 'all')`, f.profileID, f.sessionID)
		},
		"profile_settings": func(f profileFixture) {
			mustExec(`INSERT INTO profile_settings (profile_id, key, value) VALUES (?, 'phone_push.roles', 'all')`, f.profileID)
		},
		"quick_captures": func(f profileFixture) {
			mustExec(`INSERT INTO quick_captures (profile_id, id, inbox_item_id, submission, mailbox_kind, body, created_at) VALUES (?, ?, ?, 'sub', 'chief', 'hi', ?)`, f.profileID, "qc-"+f.tag, "inbox-"+f.tag, now)
		},
		"recent_locations": func(f profileFixture) {
			mustExec(`INSERT INTO recent_locations (profile_id, host, path, last_seen) VALUES (?, ?, ?, ?)`, f.profileID, selfID, "/tmp/loc-"+f.tag, now)
		},
		"seed_waits": func(f profileFixture) {
			mustExec(`INSERT INTO seed_waits (seed_id, profile_id, tender, note, deadline, set_at, set_by) VALUES (?, ?, 'chief', 'wait', 9999999999, ?, 'user')`, f.seedID, f.profileID, now)
		},
		"sent_phone_pushes": func(f profileFixture) {
			mustExec(`INSERT INTO sent_phone_pushes (id, profile_id, session_id, phone_id, sent_at_ms) VALUES (?, ?, ?, ?, 100)`, "push-"+f.tag, f.profileID, f.sessionID, "dev-"+f.tag)
		},
		"terminal_views": func(f profileFixture) {
			mustExec(`INSERT INTO terminal_views (terminal_id, link, profile_id, created_at) VALUES (?, 'view', ?, ?)`, "term-"+f.tag, f.profileID, now)
		},
		"update_requests": func(f profileFixture) {
			mustExec(`INSERT INTO update_requests (id, state, created_at, profile_id) VALUES (?, 'pending', ?, ?)`, "upd-"+f.tag, now, f.profileID)
		},
		"vents": func(f profileFixture) {
			mustExec(`INSERT INTO vents (id, profile_id, session_id, turn, text, context, created_at) VALUES (?, ?, ?, '1:1', 'ouch', '{}', ?)`, "vent-"+f.tag, f.profileID, f.sessionID, now)
		},
		"view_drafts": func(f profileFixture) {
			mustExec(`INSERT INTO view_drafts (host, path, row, part, answer_json, profile_id) VALUES (?, ?, 'r1', 'p1', '{}', ?)`, selfID, "/tmp/view-"+f.tag+".md", f.profileID)
		},
		"view_files": func(f profileFixture) {
			mustExec(`INSERT INTO view_files (profile_id, name, version, file, content) VALUES (?, ?, 1, 'view.md', X'6869')`, f.profileID, "v-"+f.tag)
		},
		"view_sends": func(f profileFixture) {
			mustExec(`INSERT INTO view_sends (host, path, sent_at, responses, told, profile_id) VALUES (?, ?, ?, '[]', 1, ?)`, selfID, "/tmp/view-"+f.tag+".md", now, f.profileID)
		},
		"view_started": func(f profileFixture) {
			mustExec(`INSERT INTO view_started (profile_id, view, machine_id, line, script_sha256, started_at) VALUES (?, ?, ?, 'echo ok', 'abc', ?)`, f.profileID, "v-"+f.tag, selfID, now)
		},
		"view_versions": func(f profileFixture) {
			mustExec(`INSERT INTO view_versions (profile_id, name, version, saved_at) VALUES (?, ?, 1, ?)`, f.profileID, "v-"+f.tag, now)
		},
		"views": func(f profileFixture) {
			mustExec(`INSERT INTO views (profile_id, name, version, machine_id) VALUES (?, ?, 1, ?)`, f.profileID, "v-"+f.tag, selfID)
		},
	}

	type indirectSpec struct {
		seed  func(f profileFixture)
		count func(f profileFixture) int
	}
	countRows := func(query string, args ...any) int {
		t.Helper()
		var n int
		if err := s.home.db.QueryRow(query, args...).Scan(&n); err != nil {
			t.Fatalf("count %q: %v", query, err)
		}
		return n
	}

	indirectTables := map[string]indirectSpec{
		"artifact_versions": {
			seed: func(f profileFixture) {
				mustExec(`INSERT INTO artifact_versions (artifact_id, version, sha256, bytes, states, width, published_by, published_at_ms) VALUES (?, 1, 'deadbeef', 10, '[]', 80, 'sess', 100)`, f.artifactID)
			},
			count: func(f profileFixture) int {
				return countRows(`SELECT COUNT(*) FROM artifact_versions WHERE artifact_id = ?`, f.artifactID)
			},
		},
		"bot_versions": {
			seed: func(f profileFixture) {
				mustExec(`INSERT INTO bot_versions (bot_id, what, version, title, text, saved_at) VALUES (?, 'instructions', 1, 'Wrote instructions', 'Rhyme.', ?)`, "bot-"+f.tag, now)
			},
			count: func(f profileFixture) int {
				return countRows(`SELECT COUNT(*) FROM bot_versions WHERE bot_id = ?`, "bot-"+f.tag)
			},
		},
		"desktop_panes": {
			seed: func(f profileFixture) {
				mustExec(`INSERT INTO desktop_panes (desktop_id, pane_id, kind, session_id, runtime_id, title, created_at, updated_at) VALUES (?, ?, 'terminal', ?, ?, 'T', ?, ?)`, f.desktopID, "tile-"+f.tag, f.sessionID, "rt-"+f.tag, now, now)
			},
			count: func(f profileFixture) int {
				return countRows(`SELECT COUNT(*) FROM desktop_panes WHERE desktop_id = ?`, f.desktopID)
			},
		},
		"launch_desktops": {
			seed: func(f profileFixture) {
				mustExec(`INSERT INTO launch_desktops (kind, item_id, desktop_id, confirmed) VALUES ('crew', ?, ?, 1)`, f.memberKey, f.desktopID)
			},
			count: func(f profileFixture) int {
				return countRows(`SELECT COUNT(*) FROM launch_desktops WHERE item_id = ?`, f.memberKey)
			},
		},
		"asks": {
			seed: func(f profileFixture) {
				mustExec(`INSERT INTO asks (id, session_id, address, subject, markdown, base_dir, created_at, host) VALUES (?, ?, ?, 'Q1', 'M1', '/tmp', ?, ?)`, f.askIDs[0], f.sessionID, "session:"+f.sessionID, now, selfID)
				mustExec(`INSERT INTO asks (id, session_id, address, subject, markdown, base_dir, created_at, host) VALUES (?, '', ?, 'Q2', 'M2', '/tmp', ?, ?)`, f.askIDs[1], "member:"+f.memberKey, now, selfID)
				mustExec(`INSERT INTO asks (id, session_id, address, subject, markdown, base_dir, created_at, host) VALUES (?, '', ?, 'Q3', 'M3', '/tmp', ?, ?)`, f.askIDs[2], "seed:"+f.seedID, now, selfID)
			},
			count: func(f profileFixture) int {
				return countRows(`SELECT COUNT(*) FROM asks WHERE id IN (?, ?, ?)`, f.askIDs[0], f.askIDs[1], f.askIDs[2])
			},
		},
		"ask_amendments": {
			seed: func(f profileFixture) {
				mustExec(`INSERT INTO ask_amendments (ask_id, seq, markdown, amended_at) VALUES (?, 1, 'more', ?)`, f.askIDs[0], now)
			},
			count: func(f profileFixture) int {
				return countRows(`SELECT COUNT(*) FROM ask_amendments WHERE ask_id = ?`, f.askIDs[0])
			},
		},
		"ask_command_runs": {
			seed: func(f profileFixture) {
				mustExec(`INSERT INTO ask_command_runs (ask_id, command, run, session_id, host, state, started_at) VALUES (?, 0, 1, ?, ?, 'done', ?)`, f.askIDs[0], f.sessionID, selfID, now)
			},
			count: func(f profileFixture) int {
				return countRows(`SELECT COUNT(*) FROM ask_command_runs WHERE ask_id = ? OR session_id = ?`, f.askIDs[0], f.sessionID)
			},
		},
		"ask_drafts": {
			seed: func(f profileFixture) {
				mustExec(`INSERT INTO ask_drafts (ask_id, generation, draft, updated_at) VALUES (?, 1, '{}', ?)`, f.askIDs[0], now)
			},
			count: func(f profileFixture) int {
				return countRows(`SELECT COUNT(*) FROM ask_drafts WHERE ask_id = ?`, f.askIDs[0])
			},
		},
		"ask_references": {
			seed: func(f profileFixture) {
				mustExec(`INSERT INTO ask_references (ask_id, amendment, seq, kind, text, host, path, line) VALUES (?, 0, 1, 'file', 'ref', ?, '/tmp/a', 1)`, f.askIDs[0], selfID)
			},
			count: func(f profileFixture) int {
				return countRows(`SELECT COUNT(*) FROM ask_references WHERE ask_id = ?`, f.askIDs[0])
			},
		},
		"inbox_items": {
			seed: func(f profileFixture) {
				mustExec(`INSERT INTO inbox_items (id, address, kind, text, created_at) VALUES (?, ?, 'peer', 'hi', ?)`, "inb-s-"+f.tag, "session:"+f.sessionID, now)
				mustExec(`INSERT INTO inbox_items (id, address, kind, text, created_at) VALUES (?, ?, 'peer', 'hi', ?)`, "inb-m-"+f.tag, "member:"+f.memberKey, now)
				mustExec(`INSERT INTO inbox_items (id, address, kind, text, created_at) VALUES (?, ?, 'peer', 'hi', ?)`, "inb-seed-"+f.tag, "seed:"+f.seedID, now)
			},
			count: func(f profileFixture) int {
				return countRows(`SELECT COUNT(*) FROM inbox_items WHERE address IN (?, ?, ?)`, "session:"+f.sessionID, "member:"+f.memberKey, "seed:"+f.seedID)
			},
		},
		"inbox_delivery": {
			seed: func(f profileFixture) {
				mustExec(`INSERT INTO inbox_delivery (address, outstanding_at) VALUES (?, ?)`, "session:"+f.sessionID, now)
				mustExec(`INSERT INTO inbox_delivery (address, outstanding_at) VALUES (?, ?)`, "member:"+f.memberKey, now)
				mustExec(`INSERT INTO inbox_delivery (address, outstanding_at) VALUES (?, ?)`, "seed:"+f.seedID, now)
			},
			count: func(f profileFixture) int {
				return countRows(`SELECT COUNT(*) FROM inbox_delivery WHERE address IN (?, ?, ?)`, "session:"+f.sessionID, "member:"+f.memberKey, "seed:"+f.seedID)
			},
		},
		"inbox_doorbells": {
			seed: func(f profileFixture) {
				mustExec(`INSERT INTO inbox_doorbells (session_id, rung_at) VALUES (?, ?)`, f.sessionID, now)
			},
			count: func(f profileFixture) int {
				return countRows(`SELECT COUNT(*) FROM inbox_doorbells WHERE session_id = ?`, f.sessionID)
			},
		},
		"peer_messages": {
			seed: func(f profileFixture) {
				mustExec(`INSERT INTO peer_messages (id, sender, body, created_at) VALUES (?, ?, 'hello', ?)`, "pm-"+f.tag, "session:"+f.sessionID, now)
			},
			count: func(f profileFixture) int {
				return countRows(`SELECT COUNT(*) FROM peer_messages WHERE sender = ?`, "session:"+f.sessionID)
			},
		},
		"pull_request_watches": {
			seed: func(f profileFixture) {
				mustExec(`INSERT INTO pull_request_watches (address, session_id, pr_id, mode, created_at) VALUES (?, ?, ?, 'codex', ?)`, "session:"+f.sessionID, f.sessionID, "pr-"+f.tag, now)
			},
			count: func(f profileFixture) int {
				return countRows(`SELECT COUNT(*) FROM pull_request_watches WHERE session_id = ? OR address = ?`, f.sessionID, "session:"+f.sessionID)
			},
		},
		"garden_seed_watches": {
			seed: func(f profileFixture) {
				mustExec(`INSERT INTO garden_seed_watches (watcher, seed_id, created_at) VALUES (?, ?, ?)`, "session:"+f.sessionID, f.seedID, now)
			},
			count: func(f profileFixture) int {
				return countRows(`SELECT COUNT(*) FROM garden_seed_watches WHERE watcher = ? OR seed_id = ?`, "session:"+f.sessionID, f.seedID)
			},
		},
		"garden_seed_artifact_observations": {
			seed: func(f profileFixture) {
				seq := 1000
				if f.tag == "side" {
					seq = 2000
				}
				mustExec(`INSERT INTO garden_seed_artifact_observations (seed_id, checksum, event_seq, observed_at) VALUES (?, 'abc', ?, ?)`, f.seedID, seq, now)
			},
			count: func(f profileFixture) int {
				return countRows(`SELECT COUNT(*) FROM garden_seed_artifact_observations WHERE seed_id = ?`, f.seedID)
			},
		},
		"garden_seed_event_sources": {
			seed: func(f profileFixture) {
				seq1, seq2 := 3000, 3001
				if f.tag == "side" {
					seq1, seq2 = 4000, 4001
				}
				mustExec(`INSERT INTO garden_seed_event_sources (source_kind, source_id, event_name, event_seq) VALUES ('seed', ?, 'seed.changed', ?)`, f.seedID, seq1)
				mustExec(`INSERT INTO garden_seed_event_sources (source_kind, source_id, event_name, event_seq) VALUES ('automation_run', ?, 'run.changed', ?)`, f.runID, seq2)
			},
			count: func(f profileFixture) int {
				return countRows(`SELECT COUNT(*) FROM garden_seed_event_sources WHERE source_id IN (?, ?)`, f.seedID, f.runID)
			},
		},
		"automation_occurrences": {
			seed: func(f profileFixture) {
				mustExec(`INSERT INTO automation_occurrences (id, definition_id, provider, occurrence_key, observed_at, payload_json, created_at) VALUES (?, ?, 'scheduled', ?, ?, '{}', ?)`,
					f.occID, f.defID, "key-"+f.tag, now, now)
			},
			count: func(f profileFixture) int {
				return countRows(`SELECT COUNT(*) FROM automation_occurrences WHERE definition_id = ?`, f.defID)
			},
		},
		"automation_guard_checks": {
			seed: func(f profileFixture) {
				mustExec(`INSERT INTO automation_guard_checks (definition_id, guard, checked_at, outcome) VALUES (?, 'echo ok', ?, 'pass')`, f.defID, now)
			},
			count: func(f profileFixture) int {
				return countRows(`SELECT COUNT(*) FROM automation_guard_checks WHERE definition_id = ?`, f.defID)
			},
		},
		"automation_definition_versions": {
			seed: func(f profileFixture) {
				mustExec(`INSERT INTO automation_definition_versions (definition_id, revision, spec_json, saved_at) VALUES (?, 1, '{}', ?)`, f.defID, now)
			},
			count: func(f profileFixture) int {
				return countRows(`SELECT COUNT(*) FROM automation_definition_versions WHERE definition_id = ?`, f.defID)
			},
		},
		"automation_provider_cursors": {
			seed: func(f profileFixture) {
				mustExec(`INSERT INTO automation_provider_cursors (definition_id, provider, scope, observed_at) VALUES (?, 'scheduled', 'global', ?)`, f.defID, now)
			},
			count: func(f profileFixture) int {
				return countRows(`SELECT COUNT(*) FROM automation_provider_cursors WHERE definition_id = ?`, f.defID)
			},
		},
		"automation_review_request_edges": {
			seed: func(f profileFixture) {
				mustExec(`INSERT INTO automation_review_request_edges (definition_id, subject_key, host, active, cycle, last_observed_at, updated_at) VALUES (?, ?, 'github.com', 1, 1, ?, ?)`, f.defID, "pr-"+f.tag, now, now)
			},
			count: func(f profileFixture) int {
				return countRows(`SELECT COUNT(*) FROM automation_review_request_edges WHERE definition_id = ?`, f.defID)
			},
		},
		"session_annotation_drafts": {
			seed: func(f profileFixture) {
				mustExec(`INSERT INTO session_annotation_drafts (session_id, annotations_json, generation, updated_at) VALUES (?, '[]', 1, ?)`, f.sessionID, now)
			},
			count: func(f profileFixture) int {
				return countRows(`SELECT COUNT(*) FROM session_annotation_drafts WHERE session_id = ?`, f.sessionID)
			},
		},
		"session_exit_screens": {
			seed: func(f profileFixture) {
				mustExec(`INSERT INTO session_exit_screens (session_id, text, cols, rows, exit_code, exited_at) VALUES (?, 'bye', 80, 24, 0, ?)`, f.sessionID, now)
			},
			count: func(f profileFixture) int {
				return countRows(`SELECT COUNT(*) FROM session_exit_screens WHERE session_id = ?`, f.sessionID)
			},
		},
		"session_focus": {
			seed: func(f profileFixture) {
				mustExec(`INSERT INTO session_focus (session_id, focused_at) VALUES (?, ?)`, f.sessionID, now)
			},
			count: func(f profileFixture) int {
				return countRows(`SELECT COUNT(*) FROM session_focus WHERE session_id = ?`, f.sessionID)
			},
		},
		"session_launches": {
			seed: func(f profileFixture) {
				mustExec(`INSERT INTO session_launches (session_id, request, steps, created_at, updated_at) VALUES (?, '{}', '[]', ?, ?)`, f.sessionID, now, now)
			},
			count: func(f profileFixture) int {
				return countRows(`SELECT COUNT(*) FROM session_launches WHERE session_id = ?`, f.sessionID)
			},
		},
		"session_pull_requests": {
			seed: func(f profileFixture) {
				mustExec(`INSERT INTO session_pull_requests (session_id, pr_id, repository, number, url, created_at) VALUES (?, ?, 'acme/app', 1, 'https://github.com/acme/app/pull/1', ?)`, f.sessionID, "pr-"+f.tag, now)
			},
			count: func(f profileFixture) int {
				return countRows(`SELECT COUNT(*) FROM session_pull_requests WHERE session_id = ?`, f.sessionID)
			},
		},
		"session_routings": {
			seed: func(f profileFixture) {
				mustExec(`INSERT INTO session_routings (session_id, routing) VALUES (?, 'local')`, f.sessionID)
			},
			count: func(f profileFixture) int {
				return countRows(`SELECT COUNT(*) FROM session_routings WHERE session_id = ?`, f.sessionID)
			},
		},
		"session_teardown_tombstones": {
			seed: func(f profileFixture) {
				mustExec(`INSERT INTO session_teardown_tombstones (session_id, requested_at) VALUES (?, ?)`, f.sessionID, now)
			},
			count: func(f profileFixture) int {
				return countRows(`SELECT COUNT(*) FROM session_teardown_tombstones WHERE session_id = ?`, f.sessionID)
			},
		},
		"terminal_bindings": {
			seed: func(f profileFixture) {
				mustExec(`INSERT INTO terminal_bindings (terminal_id, session_id) VALUES (?, ?)`, "tb-"+f.tag, f.sessionID)
			},
			count: func(f profileFixture) int {
				return countRows(`SELECT COUNT(*) FROM terminal_bindings WHERE session_id = ?`, f.sessionID)
			},
		},
		"terminal_open_commands": {
			seed: func(f profileFixture) {
				mustExec(`INSERT INTO terminal_open_commands (terminal_id, opener_session_id, command, created_at) VALUES (?, ?, 'ls', ?)`, "toc-"+f.tag, f.sessionID, now)
			},
			count: func(f profileFixture) int {
				return countRows(`SELECT COUNT(*) FROM terminal_open_commands WHERE opener_session_id = ?`, f.sessionID)
			},
		},
		"code_nav_setups": {
			seed: func(f profileFixture) {
				mustExec(`INSERT INTO code_nav_setups (host, repository, language, session_id) VALUES (?, ?, 'go', ?)`, selfID, "/tmp/repo-"+f.tag, f.sessionID)
			},
			count: func(f profileFixture) int {
				return countRows(`SELECT COUNT(*) FROM code_nav_setups WHERE session_id = ?`, f.sessionID)
			},
		},
		"held_phone_pushes": {
			seed: func(f profileFixture) {
				mustExec(`INSERT INTO held_phone_pushes (fact, subject, kind) VALUES ('session.idle', ?, 'turn')`, f.sessionID)
			},
			count: func(f profileFixture) int {
				return countRows(`SELECT COUNT(*) FROM held_phone_pushes WHERE subject = ?`, f.sessionID)
			},
		},
		"kept_conversation_pins": {
			seed: func(f profileFixture) {
				mustExec(`INSERT INTO kept_conversation_pins (agent, resume_id, session_id, pinned_at) VALUES ('claude', ?, ?, ?)`, "res-"+f.tag, f.sessionID, now)
			},
			count: func(f profileFixture) int {
				return countRows(`SELECT COUNT(*) FROM kept_conversation_pins WHERE session_id = ?`, f.sessionID)
			},
		},
		"jobs": {
			seed: func(f profileFixture) {
				mustExec(`INSERT INTO jobs (id, kind, unique_key, payload, state, scheduled_at, created_at, updated_at) VALUES (?, 'session_title', ?, ?, 'dead', ?, ?, ?)`,
					"job-title-"+f.tag, "title-"+f.tag, fmt.Sprintf(`{"session_id":%q}`, f.sessionID), now, now, now)
				mustExec(`INSERT INTO jobs (id, kind, unique_key, payload, state, scheduled_at, created_at, updated_at) VALUES (?, 'session_activity', ?, '{}', 'dead', ?, ?, ?)`,
					"job-act-"+f.tag, f.sessionID, now, now, now)
				mustExec(`INSERT INTO jobs (id, kind, unique_key, payload, state, scheduled_at, created_at, updated_at) VALUES (?, 'conversation_keep', ?, '{}', 'done', ?, ?, ?)`,
					"job-keep-"+f.tag, f.profileID, now, now, now)
			},
			count: func(f profileFixture) int {
				return countRows(`SELECT COUNT(*) FROM jobs WHERE id IN (?, ?, ?)`, "job-title-"+f.tag, "job-act-"+f.tag, "job-keep-"+f.tag)
			},
		},
		"tasks": {
			seed: func(f profileFixture) {
				mustExec(`INSERT INTO tasks (id, kind, subject, state, next_attempt_at, created_at, updated_at) VALUES (?, 'session_title', ?, 'dead', ?, ?, ?)`,
					"task-"+f.tag, f.sessionID, now, now, now)
			},
			count: func(f profileFixture) int {
				return countRows(`SELECT COUNT(*) FROM tasks WHERE subject = ?`, f.sessionID)
			},
		},
	}

	type discoveredTable struct {
		db         *sql.DB
		dbLabel    string
		profileCol string
	}
	discovered := map[string]discoveredTable{}
	var dynamicDocTables []string
	for _, entry := range []struct {
		label string
		db    *sql.DB
	}{{"home.db", s.home.db}, {"machine.db", s.machine.db}} {
		if entry.db == nil {
			t.Fatalf("%s is nil", entry.label)
		}
		tableRows, err := entry.db.Query(`SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%' ORDER BY name`)
		if err != nil {
			t.Fatal(err)
		}
		var allTables []string
		for tableRows.Next() {
			var name string
			if err := tableRows.Scan(&name); err != nil {
				t.Fatal(err)
			}
			allTables = append(allTables, name)
		}
		tableRows.Close()

		for _, table := range allTables {
			if strings.HasPrefix(table, "doc_") {
				if !strings.HasSuffix(table, "_content") && !strings.HasSuffix(table, "_segdir") &&
					!strings.HasSuffix(table, "_segments") && !strings.HasSuffix(table, "_stat") &&
					!strings.HasSuffix(table, "_docsize") {
					dynamicDocTables = append(dynamicDocTables, table)
				}
				continue
			}
			profileCol := ""
			colRows, err := entry.db.Query(fmt.Sprintf(`PRAGMA table_info("%s")`, table))
			if err != nil {
				t.Fatalf("table_info(%s.%s): %v", entry.label, table, err)
			}
			for colRows.Next() {
				var (
					cid        int
					name       string
					colType    string
					notNull    int
					defaultVal any
					pk         int
				)
				if err := colRows.Scan(&cid, &name, &colType, &notNull, &defaultVal, &pk); err != nil {
					t.Fatal(err)
				}
				if name == "profile_id" || name == "owner_profile" {
					profileCol = name
				}
			}
			colRows.Close()
			discovered[table] = discoveredTable{db: entry.db, dbLabel: entry.label, profileCol: profileCol}
		}
	}

	var unclassified []string
	for table, info := range discovered {
		_, isDirect := directSeeders[table]
		_, isIndirect := indirectTables[table]
		_, isArchived := archivedProfileTables[table]
		_, isGlobal := globalTables[table]
		if info.profileCol != "" && !isDirect && !isArchived {
			unclassified = append(unclassified, fmt.Sprintf("%s.%s (has %s)", info.dbLabel, table, info.profileCol))
			continue
		}
		if !isDirect && !isIndirect && !isArchived && !isGlobal {
			unclassified = append(unclassified, fmt.Sprintf("%s.%s", info.dbLabel, table))
		}
	}
	if len(unclassified) > 0 {
		slices.Sort(unclassified)
		t.Fatalf("every table in home.db and machine.db must be classified for DeleteProfile cleanup, archival, or global scope; unclassified: %v", unclassified)
	}
	for table := range directSeeders {
		info, ok := discovered[table]
		if !ok || info.profileCol == "" {
			t.Errorf("stale table %s in directSeeders has no profile_id/owner_profile column in schema", table)
		}
	}
	for table := range indirectTables {
		if _, ok := discovered[table]; !ok {
			t.Errorf("stale table %s in indirectTables is missing from schema", table)
		}
	}

	indirectTables["automation_occurrences"].seed(homeFix)
	indirectTables["automation_occurrences"].seed(sideFix)

	directNames := make([]string, 0, len(directSeeders))
	for table := range directSeeders {
		directNames = append(directNames, table)
	}
	slices.Sort(directNames)
	for _, table := range directNames {
		directSeeders[table](homeFix)
		directSeeders[table](sideFix)
	}

	indirectNames := make([]string, 0, len(indirectTables))
	for table := range indirectTables {
		if table == "automation_occurrences" {
			continue
		}
		indirectNames = append(indirectNames, table)
	}
	slices.Sort(indirectNames)
	for _, table := range indirectNames {
		indirectTables[table].seed(homeFix)
		indirectTables[table].seed(sideFix)
	}

	if _, _, err := s.DeleteProfile(side.ID, side.Revision, 0); err != nil {
		t.Fatalf("DeleteProfile(side): %v", err)
	}

	for _, table := range directNames {
		info := discovered[table]
		var sideCount, homeCount int
		if err := info.db.QueryRow(fmt.Sprintf(`SELECT COUNT(*) FROM "%s" WHERE "%s" = ?`, table, info.profileCol), side.ID).Scan(&sideCount); err != nil {
			t.Fatalf("count %s.%s for deleted profile: %v", info.dbLabel, table, err)
		}
		if sideCount != 0 {
			t.Errorf("DeleteProfile left %d orphaned row(s) in %s.%s for deleted profile %s", sideCount, info.dbLabel, table, side.ID)
		}
		if err := info.db.QueryRow(fmt.Sprintf(`SELECT COUNT(*) FROM "%s" WHERE "%s" = ?`, table, info.profileCol), home.ID).Scan(&homeCount); err != nil {
			t.Fatalf("count %s.%s for surviving profile: %v", info.dbLabel, table, err)
		}
		if homeCount == 0 {
			t.Errorf("DeleteProfile removed surviving profile %s rows from %s.%s", home.ID, info.dbLabel, table)
		}
	}

	for _, table := range append([]string{"automation_occurrences"}, indirectNames...) {
		spec := indirectTables[table]
		if sideCount := spec.count(sideFix); sideCount != 0 {
			t.Errorf("DeleteProfile left %d orphaned row(s) in indirect table %s for deleted profile", sideCount, table)
		}
		if homeCount := spec.count(homeFix); homeCount == 0 {
			t.Errorf("DeleteProfile removed surviving profile rows from indirect table %s", table)
		}
	}

	if _, found, err := s.DocumentCollection(sideFix.viewNS, sideFix.viewCol); err != nil || found {
		t.Errorf("views/<side> collection survived DeleteProfile: found=%v err=%v", found, err)
	}
	if _, found, err := s.DocumentCollection(homeFix.viewNS, homeFix.viewCol); err != nil || !found {
		t.Errorf("views/<home> collection missing after DeleteProfile: found=%v err=%v", found, err)
	}
	var unretiredCrew int
	if err := s.home.db.QueryRow(`SELECT COUNT(*) FROM crew_members WHERE profile_id = ? AND (retired_at = '' OR latest_session != '')`, side.ID).Scan(&unretiredCrew); err != nil {
		t.Fatal(err)
	}
	if unretiredCrew != 0 {
		t.Errorf("DeleteProfile left %d non-retired or session-linked crew_members rows for deleted profile", unretiredCrew)
	}
	var orphanedDelegations int
	if err := s.home.db.QueryRow(`SELECT COUNT(*) FROM delegation_operations WHERE profile_id = ? OR session_id = ? OR json_extract(request_json, '$.profile_id') = ?`, side.ID, sideFix.sessionID, side.ID).Scan(&orphanedDelegations); err != nil {
		t.Fatal(err)
	}
	if orphanedDelegations != 0 {
		t.Errorf("DeleteProfile left %d orphaned delegation_operations rows (including empty-profile_id failures) for deleted profile", orphanedDelegations)
	}
	var homeDelegations int
	if err := s.home.db.QueryRow(`SELECT COUNT(*) FROM delegation_operations WHERE profile_id = ? OR session_id = ? OR json_extract(request_json, '$.profile_id') = ?`, home.ID, homeFix.sessionID, home.ID).Scan(&homeDelegations); err != nil {
		t.Fatal(err)
	}
	if homeDelegations != 3 {
		t.Errorf("DeleteProfile left %d delegation_operations rows for surviving profile, want 3", homeDelegations)
	}

	if len(dynamicDocTables) == 0 {
		t.Fatal("expected dynamic doc_* tables to exist in sqlite_master")
	}
	docRows, err := s.home.db.Query(`SELECT name FROM sqlite_master WHERE type = 'table' AND name GLOB 'doc_*' ORDER BY name`)
	if err != nil {
		t.Fatal(err)
	}
	var remainingDocTables []string
	for docRows.Next() {
		var name string
		if err := docRows.Scan(&name); err != nil {
			t.Fatal(err)
		}
		if strings.HasSuffix(name, "_content") || strings.HasSuffix(name, "_segdir") ||
			strings.HasSuffix(name, "_segments") || strings.HasSuffix(name, "_stat") ||
			strings.HasSuffix(name, "_docsize") {
			continue
		}
		remainingDocTables = append(remainingDocTables, name)
	}
	docRows.Close()

	sideNeedles := []string{side.ID, sideFix.seedID, sideFix.sessionID, sideFix.memberKey, sideFix.viewDocID, sideFix.customDocID}
	for _, table := range remainingDocTables {
		if strings.HasSuffix(table, "_text") {
			var sideHits int
			for _, needle := range []string{sideFix.seedID, "note-side", sideFix.customDocID, sideFix.viewDocID} {
				if err := s.home.db.QueryRow(fmt.Sprintf(`SELECT COUNT(*) FROM "%s" WHERE id = ?`, table), needle).Scan(&sideHits); err != nil {
					t.Fatalf("count %s for %s: %v", table, needle, err)
				}
				if sideHits != 0 {
					t.Errorf("DeleteProfile left %d orphaned FTS row(s) in %s for %s", sideHits, table, needle)
				}
			}
			var total int
			if err := s.home.db.QueryRow(fmt.Sprintf(`SELECT COUNT(*) FROM "%s"`, table)).Scan(&total); err != nil {
				t.Fatalf("count %s: %v", table, err)
			}
			if total == 0 {
				t.Errorf("DeleteProfile removed surviving profile FTS rows from %s", table)
			}
			continue
		}

		rows, err := s.home.db.Query(fmt.Sprintf(`SELECT id, body FROM "%s"`, table))
		if err != nil {
			t.Fatalf("scan %s: %v", table, err)
		}
		homeCount := 0
		for rows.Next() {
			var docID, body string
			if err := rows.Scan(&docID, &body); err != nil {
				rows.Close()
				t.Fatal(err)
			}
			for _, needle := range sideNeedles {
				if docID == needle || strings.Contains(body, needle) {
					t.Errorf("DeleteProfile left orphaned doc %q in %s referencing deleted profile token %q: %s", docID, table, needle, body)
				}
			}
			homeCount++
		}
		rows.Close()
		if homeCount == 0 {
			t.Errorf("DeleteProfile removed surviving profile rows from dynamic docstore table %s", table)
		}
	}
}
