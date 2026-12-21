package store

import (
	"context"
	"path/filepath"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/protocol"
)

func TestCopiedRowsLiveInMirrorDBAndRefuseHomeWrites(t *testing.T) {
	s, err := NewWithDB(filepath.Join(t.TempDir(), "home.db"))
	if err != nil {
		t.Fatal(err)
	}
	defer s.Close()
	rows := []protocol.CopyRow{
		{Table: protocol.CopyTableSessions, Key: "copied-session", Columns: protocol.RecordUnknown{"id": "copied-session", "user_label": "home", "directory": "/tmp", "host": "outpost"}},
		{Table: protocol.CopyTableTerminalBindings, Key: "copied-terminal", Columns: protocol.RecordUnknown{"terminal_id": "copied-terminal", "session_id": "copied-session"}},
		{Table: protocol.CopyTableSettings, Key: "theme", Columns: protocol.RecordUnknown{"key": "theme", "value": "dark"}},
	}
	if err := s.ApplyCopy(context.Background(), "home", rows); err != nil {
		t.Fatal(err)
	}
	for _, table := range []string{"sessions", "terminal_bindings", "settings"} {
		var count int
		if err := s.home.db.QueryRow(`SELECT COUNT(*) FROM ` + table).Scan(&count); err != nil {
			t.Fatal(err)
		}
		if count != 0 {
			t.Fatalf("home.db.%s holds %d rows after ApplyCopy, want 0 (copies belong in mirror.db)", table, count)
		}
	}
	if err := s.SetSettingChecked("theme", "wrong"); err == nil || !strings.Contains(err.Error(), "settings row theme") {
		t.Fatalf("public setting write: %v", err)
	}
	if got := s.Get("copied-session"); got == nil || got.Label != "home" || s.CopiedSetting("theme", "home") != "dark" {
		t.Fatalf("a refused write changed copied rows: %+v", got)
	}
	rows[0].Columns["user_label"] = "updated"
	rows[2].Columns["value"] = "light"
	if err := s.ApplyCopy(context.Background(), "home", rows); err != nil {
		t.Fatal(err)
	}
	if s.Get("copied-session").Label != "updated" || s.CopiedSetting("theme", "home") != "light" {
		t.Fatal("copy applier could not replace its rows")
	}
	s.Remove("copied-session")
	if s.Get("copied-session") == nil {
		t.Fatal("ordinary Remove deleted a copied session")
	}
	adopted, err := s.AdoptCopySource("home", "home-new")
	if err != nil || !adopted || s.CopiedSetting("theme", "home-new") != "light" {
		t.Fatalf("AdoptCopySource = %v, %v; theme=%q", adopted, err, s.CopiedSetting("theme", "home-new"))
	}
	if err := s.DropCopyNotFrom(""); err != nil {
		t.Fatal(err)
	}
	if s.Get("copied-session") != nil || s.CopiedSetting("theme", "home-new") != "" {
		t.Fatal("leave did not drop copied rows")
	}
	if err := s.SetSettingChecked("theme", "system"); err != nil {
		t.Fatalf("copy permission leaked or leave did not free settings: %v", err)
	}
	if err := s.RequeueOutpostCopy("outpost"); err != nil {
		t.Fatalf("RequeueOutpostCopy: %v", err)
	}
}
