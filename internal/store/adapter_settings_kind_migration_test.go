package store

import (
	"context"
	"database/sql"
	"maps"
	"path/filepath"
	"testing"
)

func TestAnUpgradedDatabaseKeepsEachHarnessSettingUnderItsTerminalKey(t *testing.T) {
	const version = 1797212088173880
	released := map[string]string{
		"claude_executable":                 "/opt/claude",
		"codex_executable":                  "/opt/codex",
		"snipe_executable":                  "/opt/snipe",
		"default_model_claude":              "opus",
		"default_model_codex":               "gpt-5",
		"default_model_snipe":               "snipe-large",
		"default_effort_claude":             "high",
		"default_effort_codex":              "medium",
		"default_effort_snipe":              "low",
		"default_context_window_cap_claude": "200000",
		"default_context_window_cap_codex":  "300000",
		"default_context_window_cap_snipe":  "400000",
	}
	renamed := map[string]string{
		"claude_terminal_executable":                 "/opt/claude",
		"codex_terminal_executable":                  "/opt/codex",
		"snipe_terminal_executable":                  "/opt/snipe",
		"default_terminal_model_claude":              "opus",
		"default_terminal_model_codex":               "gpt-5",
		"default_terminal_model_snipe":               "snipe-large",
		"default_terminal_effort_claude":             "high",
		"default_terminal_effort_codex":              "medium",
		"default_terminal_effort_snipe":              "low",
		"default_terminal_context_window_cap_claude": "200000",
		"default_terminal_context_window_cap_codex":  "300000",
		"default_terminal_context_window_cap_snipe":  "400000",
	}
	homeCopies := map[string]string{
		"default_model_claude":             "the home's sonnet",
		"default_effort_codex":             "the home's high",
		"default_context_window_cap_snipe": "150000",
	}
	path := filepath.Join(t.TempDir(), "outpost.home.db")
	db, err := OpenDBAtSchemaVersion(path, version-1)
	if err != nil {
		t.Fatal(err)
	}
	err = transactWritingCopies(context.Background(), db, func(tx *sql.Tx) error {
		for key, value := range released {
			if _, err := tx.Exec(`INSERT INTO settings(key,value) VALUES(?,?)`, key, value); err != nil {
				return err
			}
		}
		for key, value := range homeCopies {
			if _, err := tx.Exec(`INSERT INTO settings(key,value,copied_from) VALUES(?,?,'d-home')`, key, value); err != nil {
				return err
			}
		}
		_, err := tx.Exec(`INSERT INTO settings(key,value) VALUES('editor_executable','zed --wait'),('theme','light')`)
		return err
	})
	if err != nil {
		t.Fatal(err)
	}
	if err = db.Close(); err != nil {
		t.Fatal(err)
	}

	s, err := NewWithDB(path)
	if err != nil {
		t.Fatal(err)
	}
	own := s.GetAllSettings()
	copies := s.CopiedSettings("d-home")
	if err := s.Close(); err != nil {
		t.Fatal(err)
	}
	want := maps.Clone(renamed)
	want["editor_executable"] = "zed --wait"
	want["theme"] = "light"
	if !maps.Equal(own, want) {
		t.Errorf("this machine's settings after the upgrade:\n%v\nwant\n%v", own, want)
	}
	wantCopies := map[string]string{
		"default_terminal_model_claude":             "the home's sonnet",
		"default_terminal_effort_codex":             "the home's high",
		"default_terminal_context_window_cap_snipe": "150000",
	}
	if !maps.Equal(copies, wantCopies) {
		t.Errorf("the home's copied settings after the upgrade:\n%v\nwant\n%v", copies, wantCopies)
	}

	again, err := NewWithDB(path)
	if err != nil {
		t.Fatal(err)
	}
	defer again.Close()
	if reopened := again.GetAllSettings(); !maps.Equal(reopened, own) {
		t.Errorf("a second open changed this machine's settings:\n%v\nwant\n%v", reopened, own)
	}
	if reopened := again.CopiedSettings("d-home"); !maps.Equal(reopened, copies) {
		t.Errorf("a second open changed the home's copied settings:\n%v\nwant\n%v", reopened, copies)
	}
}

func TestAnUpgradeKeepsATerminalKeyAnOlderBuildAlreadyStored(t *testing.T) {
	const version = 1797212088173880
	path := filepath.Join(t.TempDir(), "home.db")
	db, err := OpenDBAtSchemaVersion(path, version-1)
	if err != nil {
		t.Fatal(err)
	}
	if _, err := db.Exec(`INSERT INTO settings(key,value) VALUES('claude_executable','/old/claude'),('claude_terminal_executable','/new/claude')`); err != nil {
		t.Fatal(err)
	}
	if err = db.Close(); err != nil {
		t.Fatal(err)
	}
	s, err := NewWithDB(path)
	if err != nil {
		t.Fatal(err)
	}
	defer s.Close()
	if got, want := s.GetAllSettings(), map[string]string{"claude_terminal_executable": "/new/claude"}; !maps.Equal(got, want) {
		t.Errorf("settings after the upgrade = %v, want %v", got, want)
	}
}
