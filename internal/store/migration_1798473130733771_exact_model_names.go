package store

import (
	"database/sql"
	"fmt"
)

func init() {
	registerMigration(migration{
		version: 1798473130733771,
		desc:    "exact model names",
		apply:   applyMigration1798473130733771,
	})
}

func applyMigration1798473130733771(tx *sql.Tx) error {
	const modelSettings = `(key IN ('model_calls.model', 'reviewer_model')
		OR (key = 'default_terminal_model_claude' AND value <> 'default')
		OR (key = 'new_chat_model' AND NOT EXISTS (
			SELECT 1 FROM settings WHERE key = 'new_chat_harness' AND value NOT IN ('', 'claude'))))`
	_, members, found, err := readCollection(tx, "core/crew", "members")
	if err != nil {
		return err
	}
	for _, name := range [][2]string{
		{"opus", "claude-opus-5-6"},
		{"opus[1m]", "claude-opus-5-6[1m]"},
		{"fable", "claude-fable-5-2"},
		{"fable[1m]", "claude-fable-5-2[1m]"},
		{"sonnet", "claude-sonnet-5-6"},
		{"sonnet[1m]", "claude-sonnet-5-6[1m]"},
		{"haiku", "claude-haiku-5-5"},
		{"haiku[1m]", "claude-haiku-5-5[1m]"},
		{"default", ""},
	} {
		moving, exact := name[0], name[1]
		for _, c := range [][2]string{{"delegation_preference_revisions", "config"}, {"settings", "value"}, {"profile_settings", "value"}} {
			for _, selection := range []string{`"harness":"claude",`, `"harness":"claude","kind":"chat",`, `"harness":"claude","kind":"terminal",`, `"agent":"claude",`} {
				old, now := fmt.Sprintf("%s\"model\":%q", selection, moving), fmt.Sprintf("%s\"model\":%q", selection, exact)
				if _, err := tx.Exec(fmt.Sprintf("UPDATE %[1]s SET %[2]s = replace(%[2]s, ?, ?) WHERE instr(%[2]s, ?)", c[0], c[1]), old, now, old); err != nil {
					return err
				}
			}
		}
		for _, field := range []string{"model", "advisor"} {
			old, now := fmt.Sprintf("%q:%q", field, moving), fmt.Sprintf("%q:%q", field, exact)
			if _, err := tx.Exec("UPDATE sessions SET launch_intent = replace(launch_intent, ?, ?) WHERE agent = 'claude' AND instr(launch_intent, ?)", old, now, old); err != nil {
				return err
			}
			for _, table := range []string{"automation_definitions", "automation_definition_versions"} {
				if _, err := tx.Exec("UPDATE "+table+` SET spec_json = replace(spec_json, ?, ?) WHERE instr(spec_json, '"driver":"claude"') AND instr(spec_json, ?)`, old, now, old); err != nil {
					return err
				}
			}
			if found && exact != "" {
				if _, err := tx.Exec("UPDATE "+members+` SET body = replace(body, ?, ?), rev = rev + 1 WHERE instr(body, '"agent":"claude"') AND instr(body, ?)`, old, now, old); err != nil {
					return err
				}
			}
		}
		for _, table := range []string{"settings", "profile_settings"} {
			if _, err := tx.Exec("UPDATE "+table+" SET value = ? WHERE value = ? AND "+modelSettings, exact, moving); err != nil {
				return err
			}
		}
	}
	return nil
}
