package store

import (
	"path/filepath"
	"testing"

	"github.com/victorarias/attn/internal/protocol"
)

func TestModelCallUpgradeNamesEarlierCallsPairedSenderCalls(t *testing.T) {
	path := filepath.Join(t.TempDir(), "attn.db")
	s, err := newStoreAtVersion(path, 1795982644311951)
	if err != nil {
		t.Fatal(err)
	}
	profile, _, err := s.CreateProfile("Home")
	if err != nil {
		t.Fatal(err)
	}
	for _, call := range []struct {
		at, harness string
		cost        float64
	}{{"2026-11-20T10:00:00.000Z", "claude", 0.0042}, {"2026-11-20T11:00:00.000Z", "codex", 0}} {
		if _, err := s.home.db.Exec(`INSERT INTO model_calls(profile_id, at, sender, purpose, harness, model, took_ms, model_ms, tokens_in, tokens_out, cost_usd, outcome)
			VALUES (?, ?, 'Lens', 'refine', ?, 'm', 900, 0, 661, 12, ?, 'answered')`, profile.ID, call.at, call.harness, call.cost); err != nil {
			t.Fatal(err)
		}
	}
	if err := s.Close(); err != nil {
		t.Fatal(err)
	}

	s, err = NewWithDB(path)
	if err != nil {
		t.Fatal(err)
	}
	defer s.Close()
	calls, err := s.ModelCalls(profile.ID, ModelCallFilter{})
	if err != nil {
		t.Fatal(err)
	}
	var got []string
	for _, call := range calls {
		cost := "none"
		if call.CostUsd != nil {
			cost = "known"
		}
		got = append(got, call.Task+" by "+protocol.Deref(call.Sender)+" on "+string(call.Harness)+": "+string(call.UsdSource)+", cost "+cost)
	}
	want := []string{"paired-sender by Lens on codex: unpriced, cost none", "paired-sender by Lens on claude: reported, cost known"}
	if len(got) != len(want) || got[0] != want[0] || got[1] != want[1] {
		t.Fatalf("after the upgrade the model call log reads %q, want %q", got, want)
	}
}
