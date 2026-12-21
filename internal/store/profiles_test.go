package store

import (
	"errors"
	"fmt"
	"path/filepath"
	"reflect"
	"slices"
	"testing"
	"time"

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
		if err := s.db.QueryRow(`SELECT COUNT(*) FROM `+table+` WHERE profile_id = ?`, side.ID).Scan(&count); err != nil {
			t.Fatalf("count %s: %v", table, err)
		}
		if count != 0 {
			t.Errorf("%s still has %d rows for deleted profile %s", table, count, side.ID)
		}
	}

	if _, err := s.db.Exec(`INSERT INTO views (profile_id, name, version, machine_id, follows) VALUES (?, 'stale', 1, '', '/tmp/legacy-folder')`, side.ID); err != nil {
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
	home, _ := mustCreateProfile(t, s, "Home")
	side, _ := mustCreateProfile(t, s, "Side")
	selfID := s.MachineID()
	now := time.Now().UTC().Format(time.RFC3339)

	archivedProfileTables := map[string]string{
		"automation_definitions": "soft-deleted definitions stay as historical FK parents",
		"crew_members":           "chief row is retired for historical identity lookups",
		"saved_checkouts":        "saved checkouts stay preserved while their git ref exists",
		"sessions":               "closed sessions stay archived in the session ledger",
	}

	mustExec := func(query string, args ...any) {
		t.Helper()
		if _, err := s.db.Exec(query, args...); err != nil {
			t.Fatalf("exec %q: %v", query, err)
		}
	}

	seedProfileData := func(profileID, tag string) (artifactID string) {
		t.Helper()
		defRes, err := s.db.Exec(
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
		occID := "occ-" + tag
		mustExec(`INSERT INTO automation_occurrences (id, definition_id, provider, occurrence_key, observed_at, payload_json, created_at) VALUES (?, ?, 'scheduled', ?, ?, '{}', ?)`,
			occID, defID, "key-"+tag, now, now)

		artifactID = "art-" + tag
		return artifactID
	}

	seedRows := map[string]func(profileID, tag string){
		"approval_rules": func(profileID, tag string) {
			mustExec(`INSERT INTO approval_rules (id, profile_id, tool, pattern, scope, made_in, made_at) VALUES (?, ?, 'bash', 'ls', 'always', 's1', ?)`, "rule-"+tag, profileID, now)
		},
		"artifacts": func(profileID, tag string) {
			id := "art-" + tag
			mustExec(`INSERT INTO artifacts (id, profile_id, owner_session_id, name, created_at_ms) VALUES (?, ?, ?, ?, 100)`, id, profileID, "sess-"+tag, "report-"+tag)
			mustExec(`INSERT INTO artifact_versions (artifact_id, version, sha256, bytes, states, width, published_by, published_at_ms) VALUES (?, 1, 'deadbeef', 10, '[]', 80, 'sess', 100)`, id)
		},
		"attachments": func(profileID, tag string) {
			mustExec(`INSERT INTO attachments (attachment_id, profile_id, owner_kind, owner_id, name, state) VALUES (?, ?, 'ask', 'ask-1', 'pic.png', 'ready')`, "att-"+tag, profileID)
		},
		"attndoc_conversion_lru": func(profileID, tag string) {
			mustExec(`INSERT INTO attndoc_conversion_lru (profile_id, canonical_path, exported_md_sha256, size_bytes, updated_at, doc_json, exported_md) VALUES (?, ?, 'abc', 10, ?, '{}', '# hi')`, profileID, "/tmp/doc-"+tag+".md", now)
		},
		"attndoc_linked_copies": func(profileID, tag string) {
			mustExec(`INSERT INTO attndoc_linked_copies (profile_id, notebook_path, source_machine_path, base_sha256, base_content, slices_json, updated_at) VALUES (?, ?, ?, 'abc', 'hi', '[]', ?)`, profileID, "notes/"+tag+".attndoc", "/tmp/src-"+tag+".md", now)
		},
		"attndoc_sidecar": func(profileID, tag string) {
			mustExec(`INSERT INTO attndoc_sidecar (profile_id, doc_key, updated_at) VALUES (?, ?, ?)`, profileID, "doc-"+tag, now)
		},
		"attndoc_sidecar_ops": func(profileID, tag string) {
			mustExec(`INSERT INTO attndoc_sidecar_ops (profile_id, doc_key, rev, op_id, client_id, ops, created_at) VALUES (?, ?, 1, ?, 'c1', '[]', ?)`, profileID, "doc-"+tag, "op-"+tag, now)
		},
		"automation_continuity_bindings": func(profileID, tag string) {
			var defID int64
			if err := s.db.QueryRow(`SELECT id FROM automation_definitions WHERE profile_id = ? LIMIT 1`, profileID).Scan(&defID); err != nil {
				t.Fatalf("find definition (%s): %v", tag, err)
			}
			mustExec(`INSERT INTO automation_continuity_bindings (id, definition_id, continuity_key, ticket_id, session_id, created_at, updated_at, profile_id) VALUES (?, ?, 'ck', 'tk', 's1', ?, ?, ?)`, "acb-"+tag, defID, now, now, profileID)
		},
		"automation_runs": func(profileID, tag string) {
			var defID int64
			if err := s.db.QueryRow(`SELECT id FROM automation_definitions WHERE profile_id = ? LIMIT 1`, profileID).Scan(&defID); err != nil {
				t.Fatalf("find definition (%s): %v", tag, err)
			}
			mustExec(`INSERT INTO automation_runs (id, definition_id, occurrence_id, definition_revision, snapshot_json, state, ticket_id, session_id, created_at, updated_at, profile_id) VALUES (?, ?, ?, 1, '{}', 'completed', 'tk', 's1', ?, ?, ?)`, "run-"+tag, defID, "occ-"+tag, now, now, profileID)
		},
		"bots": func(profileID, tag string) {
			mustExec(`INSERT INTO bots (id, profile_id, name, folder, session_id, created_at) VALUES (?, ?, ?, '/tmp/bot', ?, ?)`, "bot-"+tag, profileID, "Bot"+tag, "bot-sess-"+tag, now)
		},
		"command_usage": func(profileID, tag string) {
			mustExec(`INSERT INTO command_usage (profile_id, command_id, score, last_used_at) VALUES (?, 'palette.open', 1.0, ?)`, profileID, now)
		},
		"delegation_operations": func(profileID, tag string) {
			mustExec(`INSERT INTO delegation_operations (request_id, operation_id, request_json, state, progress, session_id, created_at, updated_at, profile_id) VALUES (?, ?, '{}', 'completed', 'done', 's1', ?, ?, ?)`, "req-"+tag, "op-"+tag, now, now, profileID)
		},
		"desktops": func(_, _ string) {},
		"file_activity": func(profileID, tag string) {
			mustExec(`INSERT INTO file_activity (profile_id, host, path, source, last_at) VALUES (?, ?, ?, 'opened', ?)`, profileID, selfID, "/tmp/file-"+tag+".md", now)
		},
		"model_calls": func(profileID, tag string) {
			mustExec(`INSERT INTO model_calls (profile_id, at, sender, purpose, harness, model, took_ms, model_ms, tokens_in, tokens_out, cost_usd, outcome) VALUES (?, ?, ?, 'test', 'claude', 'haiku', 10, 5, 1, 1, 0.0, 'answered')`, profileID, now, "sender-"+tag)
		},
		"module_command_runs": func(profileID, tag string) {
			mustExec(`INSERT INTO module_command_runs (profile_id, run_id, module, command, program, caller, started_at) VALUES (?, ?, 'mod', 'cmd', 'prog', 'user', ?)`, profileID, "mrun-"+tag, now)
		},
		"notice_runs": func(profileID, tag string) {
			mustExec(`INSERT INTO notice_runs (profile_id, ended_at, session_id) VALUES (?, ?, ?)`, profileID, now, "sess-"+tag)
		},
		"notifications": func(profileID, tag string) {
			mustExec(`INSERT INTO notifications (id, kind, created_at, profile_id) VALUES (?, 'info', ?, ?)`, "notif-"+tag, now, profileID)
		},
		"paired_senders": func(profileID, tag string) {
			mustExec(`INSERT INTO paired_senders (id, profile_id, name, token_hash, created_at) VALUES (?, ?, ?, ?, ?)`, "sender-"+tag, profileID, "App"+tag, "hash-"+tag, now)
		},
		"phone_pairings": func(profileID, tag string) {
			mustExec(`INSERT INTO phone_pairings (device_id, profile_id, device_sign_pub, device_noise_pub, name, created_at, last_seen_at) VALUES (?, ?, X'01', X'02', 'Phone', ?, ?)`, "dev-"+tag, profileID, now, now)
		},
		"phone_push_bells": func(profileID, tag string) {
			mustExec(`INSERT INTO phone_push_bells (profile_id, device_id, session_id, level) VALUES (?, '', ?, 'all')`, profileID, "sess-"+tag)
		},
		"profile_settings": func(profileID, tag string) {
			mustExec(`INSERT INTO profile_settings (profile_id, key, value) VALUES (?, 'phone_push.roles', 'all')`, profileID)
		},
		"quick_captures": func(profileID, tag string) {
			mustExec(`INSERT INTO quick_captures (profile_id, id, inbox_item_id, submission, mailbox_kind, body, created_at) VALUES (?, ?, ?, 'sub', 'chief', 'hi', ?)`, profileID, "qc-"+tag, "inbox-"+tag, now)
		},
		"recent_locations": func(profileID, tag string) {
			mustExec(`INSERT INTO recent_locations (profile_id, host, path, last_seen) VALUES (?, ?, ?, ?)`, profileID, selfID, "/tmp/loc-"+tag, now)
		},
		"seed_waits": func(profileID, tag string) {
			mustExec(`INSERT INTO seed_waits (seed_id, profile_id, tender, note, deadline, set_at, set_by) VALUES (?, ?, 'chief', 'wait', 9999999999, ?, 'user')`, "seed-"+tag, profileID, now)
		},
		"sent_phone_pushes": func(profileID, tag string) {
			mustExec(`INSERT INTO sent_phone_pushes (id, profile_id, session_id, phone_id, sent_at_ms) VALUES (?, ?, ?, ?, 100)`, "push-"+tag, profileID, "sess-"+tag, "dev-"+tag)
		},
		"terminal_views": func(profileID, tag string) {
			mustExec(`INSERT INTO terminal_views (terminal_id, link, profile_id, created_at) VALUES (?, 'view', ?, ?)`, "term-"+tag, profileID, now)
		},
		"update_requests": func(profileID, tag string) {
			mustExec(`INSERT INTO update_requests (id, state, created_at, profile_id) VALUES (?, 'pending', ?, ?)`, "upd-"+tag, now, profileID)
		},
		"vents": func(profileID, tag string) {
			mustExec(`INSERT INTO vents (id, profile_id, session_id, turn, text, context, created_at) VALUES (?, ?, ?, '1:1', 'ouch', '{}', ?)`, "vent-"+tag, profileID, "sess-"+tag, now)
		},
		"view_drafts": func(profileID, tag string) {
			mustExec(`INSERT INTO view_drafts (host, path, row, part, answer_json, profile_id) VALUES (?, ?, 'r1', 'p1', '{}', ?)`, selfID, "/tmp/view-"+tag+".md", profileID)
		},
		"view_files": func(profileID, tag string) {
			mustExec(`INSERT INTO view_files (profile_id, name, version, file, content) VALUES (?, ?, 1, 'view.md', X'6869')`, profileID, "v-"+tag)
		},
		"view_sends": func(profileID, tag string) {
			mustExec(`INSERT INTO view_sends (host, path, sent_at, responses, told, profile_id) VALUES (?, ?, ?, '[]', 1, ?)`, selfID, "/tmp/view-"+tag+".md", now, profileID)
		},
		"view_started": func(profileID, tag string) {
			mustExec(`INSERT INTO view_started (profile_id, view, machine_id, line, script_sha256, started_at) VALUES (?, ?, ?, 'echo ok', 'abc', ?)`, profileID, "v-"+tag, selfID, now)
		},
		"view_versions": func(profileID, tag string) {
			mustExec(`INSERT INTO view_versions (profile_id, name, version, saved_at) VALUES (?, ?, 1, ?)`, profileID, "v-"+tag, now)
		},
		"views": func(profileID, tag string) {
			mustExec(`INSERT INTO views (profile_id, name, version, machine_id) VALUES (?, ?, 1, ?)`, profileID, "v-"+tag, selfID)
		},
	}

	discovered := map[string]string{}
	tableRows, err := s.db.Query(`SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%' ORDER BY name`)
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
		colRows, err := s.db.Query(fmt.Sprintf(`PRAGMA table_info("%s")`, table))
		if err != nil {
			t.Fatalf("table_info(%s): %v", table, err)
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
				discovered[table] = name
			}
		}
		colRows.Close()
	}

	var uncovered []string
	for table := range discovered {
		_, cleaned := seedRows[table]
		_, archived := archivedProfileTables[table]
		if !cleaned && !archived {
			uncovered = append(uncovered, table)
		}
		if cleaned && archived {
			t.Errorf("table %s listed in both cleaned and archived sets", table)
		}
	}
	if len(uncovered) > 0 {
		slices.Sort(uncovered)
		t.Fatalf("schema tables with profile_id/owner_profile are missing from DeleteProfile cleanup or archival allowlist: %v", uncovered)
	}
	for table := range seedRows {
		if _, ok := discovered[table]; !ok {
			t.Errorf("stale table %s in seedRows has no profile_id/owner_profile column in schema", table)
		}
	}
	for table := range archivedProfileTables {
		if _, ok := discovered[table]; !ok {
			t.Errorf("stale table %s in archivedProfileTables has no profile_id/owner_profile column in schema", table)
		}
	}

	homeArtifact := seedProfileData(home.ID, "home")
	sideArtifact := seedProfileData(side.ID, "side")
	tablesToSeed := make([]string, 0, len(seedRows))
	for table := range seedRows {
		tablesToSeed = append(tablesToSeed, table)
	}
	slices.Sort(tablesToSeed)
	for _, table := range tablesToSeed {
		seedRows[table](home.ID, "home")
		seedRows[table](side.ID, "side")
	}

	if _, _, err := s.DeleteProfile(side.ID, side.Revision, 0); err != nil {
		t.Fatalf("DeleteProfile(side): %v", err)
	}

	for _, table := range tablesToSeed {
		col := discovered[table]
		var sideCount, homeCount int
		if err := s.db.QueryRow(fmt.Sprintf(`SELECT COUNT(*) FROM "%s" WHERE "%s" = ?`, table, col), side.ID).Scan(&sideCount); err != nil {
			t.Fatalf("count %s for deleted profile: %v", table, err)
		}
		if sideCount != 0 {
			t.Errorf("DeleteProfile left %d orphaned row(s) in %s for deleted profile %s", sideCount, table, side.ID)
		}
		if err := s.db.QueryRow(fmt.Sprintf(`SELECT COUNT(*) FROM "%s" WHERE "%s" = ?`, table, col), home.ID).Scan(&homeCount); err != nil {
			t.Fatalf("count %s for surviving profile: %v", table, err)
		}
		if homeCount == 0 {
			t.Errorf("DeleteProfile removed surviving profile %s rows from %s", home.ID, table)
		}
	}

	var sideVersions, homeVersions int
	if err := s.db.QueryRow(`SELECT COUNT(*) FROM artifact_versions WHERE artifact_id = ?`, sideArtifact).Scan(&sideVersions); err != nil {
		t.Fatal(err)
	}
	if sideVersions != 0 {
		t.Errorf("DeleteProfile left %d orphaned artifact_versions rows for deleted profile", sideVersions)
	}
	if err := s.db.QueryRow(`SELECT COUNT(*) FROM artifact_versions WHERE artifact_id = ?`, homeArtifact).Scan(&homeVersions); err != nil {
		t.Fatal(err)
	}
	if homeVersions == 0 {
		t.Errorf("DeleteProfile removed surviving profile artifact_versions rows")
	}
}
