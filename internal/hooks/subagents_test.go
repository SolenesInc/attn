package hooks_test

import (
	"encoding/json"
	"fmt"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/hooks"
)

func TestASubagentGetsAMapOfAnySizeInWholeRowsThatClaudePassesOnUncut(t *testing.T) {
	const opening = "Use attn's tools.\n\n"
	const notes = "\n\nCall `ask` for a decision."
	odd := []string{"- Keep $HOME, ${HOME}, $(id), `id`, %s and \\n as they are: shell_ls", "- Keep ${CLAUDE_PROJECT_DIR}, ${CLAUDE_PLUGIN_ROOT} and ${CLAUDE_PLUGIN_DATA} too: plugin_ls", "- Quote 'one' and \"two\" <three> & four: quote_run", "- 日本語の表と café を読む 🧭: table_read"}
	mapOf := func(units int) string {
		rows := strings.Join(odd, "\n")
		for i := 0; len(opening+rows+notes) < units; i++ {
			rows += fmt.Sprintf("\n- Read entry %d 🧭: entry_%d", i, i)
		}
		return opening + rows + notes
	}
	for _, tc := range []struct {
		name, launchMap string
		outputs         int
	}{
		{"10,000 units in one output", strings.Repeat("🧭", 4_999) + "\nx", 1},
		{"10,001 units in two outputs", strings.Repeat("🧭", 4_999) + "\nxy", 2},
		{"today's size", mapOf(4_000), 1},
		{"many outputs", mapOf(60_000), 6},
	} {
		t.Run(tc.name, func(t *testing.T) {
			settings, err := json.Marshal(hooks.SettingsConfig{Hooks: hooks.ForSubagents(tc.launchMap)})
			if err != nil {
				t.Fatal(err)
			}
			got := fakeagent.ClaudeSubagentContext(t, string(settings), "Plan")
			if strings.Join(got, "") != tc.launchMap || len(got) != tc.outputs {
				t.Fatalf("the subagent got %d outputs, %q, want %d that make up %q", len(got), got, tc.outputs, tc.launchMap)
			}
			for _, output := range got[:len(got)-1] {
				if !strings.HasSuffix(output, "\n") {
					t.Errorf("an output ends inside a row: %q", output[max(0, len(output)-80):])
				}
			}
		})
	}
}
