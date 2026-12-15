package acp

import (
	"encoding/json"
	"slices"
	"testing"

	acpconn "github.com/victorarias/attn/internal/acp"
	"github.com/victorarias/attn/internal/protocol"
)

func TestACatalogListsAStandInAsAnAliasOfTheModelItsDescriptionNames(t *testing.T) {
	type row struct{ value, name, description string }
	stand := func(description string) row { return row{"default", "Default (recommended)", description} }
	for _, tc := range []struct {
		name        string
		models      []row
		current     string
		effort      string
		wantAlias   string
		wantName    string
		wantDefault string
		wantEffort  string
	}{
		{"the description is the listed name without its version", []row{stand("Sonnet"), {"sonnet", "Sonnet 5.5", ""}, {"opus", "Opus 5.5", ""}}, "default", "default", "sonnet", "Default (recommended)", "sonnet", ""},
		{"the description is the listed name", []row{stand("Opus 4.7"), {"opus", "Opus 4.7", ""}}, "default", "high", "opus", "Default (recommended)", "opus", "high"},
		{"a context window keeps the version out of the name it is in", []row{stand("Opus (1M context)"), {"opus", "Opus 5.5", ""}, {"opus[1m]", "Opus 5.5 (1M context)", ""}}, "default", "default", "opus[1m]", "Default (recommended)", "opus[1m]", ""},
		{"a session on a listed model keeps it as its default", []row{stand("Sonnet"), {"sonnet", "Sonnet 5.5", ""}, {"haiku", "Haiku 5.5", ""}}, "haiku", "low", "sonnet", "Default (recommended)", "haiku", "low"},
		{"no listed model runs it", []row{stand("claude-sonnet-5-5"), {"opus", "Opus 5.5", ""}}, "default", "default", "", "claude-sonnet-5-5", "default", ""},
		{"two listed models have the name", []row{stand("Opus"), {"claude-opus-4-5", "Opus 4.5", ""}, {"opus", "Opus 5.5", ""}}, "default", "default", "", "Opus", "default", ""},
	} {
		t.Run(tc.name, func(t *testing.T) {
			var options []acpconn.ConfigOptionValue
			for _, m := range tc.models {
				options = append(options, acpconn.ConfigOptionValue{Value: m.value, Name: m.name, Description: m.description})
			}
			current := func(v string) json.RawMessage { b, _ := json.Marshal(v); return b }
			offered := config{
				{ID: "model", Category: acpconn.CategoryModel, CurrentValue: current(tc.current), Options: options},
				{ID: "effort", Category: acpconn.CategoryThoughtLevel, CurrentValue: current(tc.effort), Options: []acpconn.ConfigOptionValue{{Value: "default"}, {Value: "low"}, {Value: "high"}}},
			}
			efforts := map[string][]string{}
			for _, m := range tc.models {
				efforts[m.value] = []string{"low", "high"}
			}
			var defaults []string
			for _, m := range (&Harness{}).catalog(probed{config: offered, efforts: efforts}) {
				effort := ""
				if protocol.Deref(m.Default) {
					defaults, effort = append(defaults, m.ID), tc.wantEffort
				}
				if !slices.Equal(m.EffortLevels, []string{"low", "high"}) || protocol.Deref(m.DefaultEffort) != effort {
					t.Fatalf("%s offers %q at default effort %q, want low and high at %q", m.ID, m.EffortLevels, protocol.Deref(m.DefaultEffort), effort)
				}
				if m.ID == standIn && (protocol.Deref(m.AliasOf) != tc.wantAlias || m.Name != tc.wantName) {
					t.Fatalf("the stand-in is %q, an alias of %q, want %q, an alias of %q", m.Name, protocol.Deref(m.AliasOf), tc.wantName, tc.wantAlias)
				}
			}
			if !slices.Equal(defaults, []string{tc.wantDefault}) {
				t.Fatalf("the catalog marks %q as its default, want %q", defaults, tc.wantDefault)
			}
		})
	}
}
