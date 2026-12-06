package store

import (
	"encoding/json"
	"fmt"
	"path/filepath"
	"testing"
)

func TestLegacyCostMigrationsKeepTheirStoredTierRules(t *testing.T) {
	cases := []struct {
		name, model, purpose, usage, want string
		fast                              bool
	}{
		{"threshold", "gpt-6-sol", "agent", `"input_tokens":272000`, "agent|gpt-6-sol", false},
		{"input", "gpt-6-sol", "agent", `"input_tokens":272001`, "agent|gpt-6-sol|long-context", false},
		{"alias and cache read", "codex-auto-review", "agent", `"cache_read_input_tokens":272001`, "agent|codex-auto-review|long-context", false},
		{"five minute cache", "gpt-5.5", "agent", `"cache_write_5m_input_tokens":272001`, "agent|gpt-5.5|long-context", false},
		{"one hour cache", "gpt-6-astra", "agent", `"cache_write_1h_input_tokens":272001`, "agent|gpt-6-astra|long-context", false},
		{"unclassified cache", "gpt-6-luna", "agent", `"unclassified_cache_write_tokens":272001`, "agent|gpt-6-luna|long-context", false},
		{"unknown model", "future-model", "agent", `"input_tokens":272001`, "agent|future-model", false},
		{"fast sol", "gpt-6.1-sol", "guardian", `"input_tokens":272001`, "guardian|gpt-6.1-sol|long-context|fast", true},
	}
	for _, c := range cases {
		t.Run(c.name, func(t *testing.T) {
			dbPath := filepath.Join(t.TempDir(), "attn.db")
			s, err := newStoreAtVersion(dbPath, 167)
			if err != nil {
				t.Fatal(err)
			}
			defer s.Close()
			if _, err := s.db.Exec(`INSERT INTO sessions (id, label, directory, state, state_since, state_updated_at, last_seen) VALUES ('fixture', 'fixture', '', 'idle', '', '', '')`); err != nil {
				t.Fatal(err)
			}
			raw := fmt.Sprintf(`{"initialized":true,"ledger":{"%s|%s":{%s}},"observations":{"request":{"observation_id":"request","model":%q,"purpose":%q,"fast_mode":%t,"usage":{%s}}}}`, c.purpose, c.model, c.usage, c.model, c.purpose, c.fast, c.usage)
			if _, err := s.db.Exec("UPDATE sessions SET session_cost_json = ? WHERE id = 'fixture'", raw); err != nil {
				t.Fatal(err)
			}
			if _, err := s.db.Exec("DELETE FROM schema_migrations WHERE version >= 152"); err != nil {
				t.Fatal(err)
			}
			if err := migrateDBThrough(s.db, dbPath, 167); err != nil {
				t.Fatal(err)
			}
			if err := s.db.QueryRow("SELECT session_cost_json FROM sessions WHERE id = 'fixture'").Scan(&raw); err != nil {
				t.Fatal(err)
			}
			var result struct {
				Ledger map[string]json.RawMessage `json:"ledger"`
			}
			if err := json.Unmarshal([]byte(raw), &result); err != nil {
				t.Fatal(err)
			}
			if len(result.Ledger) != 1 || result.Ledger[c.want] == nil {
				t.Fatalf("ledger = %s, want only %s", raw, c.want)
			}
		})
	}
}
