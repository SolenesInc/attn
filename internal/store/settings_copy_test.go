package store

import (
	"context"
	"path/filepath"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/protocol"
)

func TestCopiedRowsRefuseEverySQLWriteOutsideTheCopyApplier(t *testing.T) {
	s, err := NewWithDB(filepath.Join(t.TempDir(), "copy.db"))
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
	for _, tc := range []struct{ table, key, query string }{
		{"sessions", "copied-session", `UPDATE sessions SET user_label='wrong' WHERE id='copied-session'`},
		{"sessions", "copied-session", `UPDATE sessions SET copied_from='' WHERE id='copied-session'`},
		{"sessions", "copied-session", `DELETE FROM sessions WHERE id='copied-session'`},
		{"sessions", "copied-session", `INSERT OR REPLACE INTO sessions(id,user_label,directory,host) VALUES('copied-session','wrong','/tmp','outpost')`},
		{"sessions", "new-copy", `INSERT INTO sessions(id,user_label,directory,copied_from,host) VALUES('new-copy','wrong','/tmp','home','outpost')`},
		{"terminal_bindings", "copied-terminal", `UPDATE terminal_bindings SET session_id='copied-session' WHERE terminal_id='copied-terminal'`},
		{"terminal_bindings", "copied-terminal", `DELETE FROM terminal_bindings WHERE terminal_id='copied-terminal'`},
		{"terminal_bindings", "copied-terminal", `INSERT OR REPLACE INTO terminal_bindings(terminal_id,session_id) VALUES('copied-terminal','copied-session')`},
		{"terminal_bindings", "new-terminal", `INSERT INTO terminal_bindings(terminal_id,session_id) VALUES('new-terminal','copied-session')`},
		{"settings", "theme", `UPDATE settings SET value='wrong' WHERE key='theme'`},
		{"settings", "theme", `UPDATE settings SET copied_from='' WHERE key='theme'`},
		{"settings", "theme", `DELETE FROM settings WHERE key='theme'`},
		{"settings", "theme", `INSERT OR REPLACE INTO settings(key,value) VALUES('theme','wrong')`},
		{"settings", "new-key", `INSERT INTO settings(key,value,copied_from) VALUES('new-key','wrong','home')`},
	} {
		t.Run(tc.query, func(t *testing.T) {
			_, err := s.db.Exec(tc.query)
			if err == nil || !strings.Contains(err.Error(), tc.table) || !strings.Contains(err.Error(), tc.key) {
				t.Fatalf("refusal must name table and row: %v", err)
			}
			t.Log(err)
		})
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
	if err := s.DropCopyNotFrom(""); err != nil {
		t.Fatal(err)
	}
	if s.Get("copied-session") != nil || s.CopiedSetting("theme", "home") != "" {
		t.Fatal("leave did not drop copied rows")
	}
	if err := s.SetSettingChecked("theme", "system"); err != nil {
		t.Fatalf("copy permission leaked or leave did not free settings: %v", err)
	}
}
