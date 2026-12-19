package sdkparity_test

import (
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/sdkparity"
)

func TestClassifyRefusesEveryGap(t *testing.T) {
	m := sdkparity.Manifest{SDK: "0.3.353"}
	for _, id := range []string{"member:Options.model", "member:Options.resume", "member:Settings.a", "member:Settings.b", "wire.control_request:set_color"} {
		m.Rows = append(m.Rows, sdkparity.ManifestRow{ID: id})
	}
	m.Sort()
	complete := map[string]string{
		"spawn":    "member:Options.model planned\n",
		"sessions": "member:Options.resume planned\n",
		"settings": "member:Settings.* passthrough settings travel as JSON\n",
		"control":  "wire.control_request:set_color not-ported internal-only\n",
	}
	cases := []struct {
		name    string
		change  map[string]string
		problem string
	}{
		{"every row has one line", nil, ""},
		{"an exact line beats a glob", map[string]string{"spawn": "member:Options.model planned\nmember:Settings.a ported Settings.A\n"}, ""},
		{"a row has no line", map[string]string{"sessions": ""}, "member:Options.resume has no classification line"},
		{"a row is classified in two family files", map[string]string{"sessions": "member:Options.resume planned\nmember:Options.model planned\n"}, "member:Options.model is classified by 2 lines"},
		{"two globs claim a row", map[string]string{"spawn": "member:Options.model planned\nmember:Settings.* not-ported no\n"}, "member:Settings.a is classified by 2 lines"},
		{"a line names a row the manifest lacks", map[string]string{"spawn": "member:Options.model planned\nmember:Options.gone planned\n"}, "member:Options.gone is not a row"},
		{"a glob matches no row", map[string]string{"spawn": "member:Options.model planned\nmember:Gone.* planned\n"}, "member:Gone.* matches no row"},
		{"a status is unknown", map[string]string{"spawn": "member:Options.model maybe\n"}, "\"maybe\" is not a status"},
		{"a passthrough line has no reason", map[string]string{"settings": "member:Settings.* passthrough\n"}, "a passthrough line needs its reason"},
		{"a not-ported line has no reason", map[string]string{"control": "wire.control_request:set_color not-ported\n"}, "a not-ported line needs its reason"},
		{"a not-applicable line has no reason", map[string]string{"control": "wire.control_request:set_color not-applicable\n"}, "a not-applicable line needs its reason"},
		{"a ported line has no identifier", map[string]string{"spawn": "member:Options.model ported\n"}, "a ported line ends with the one Go identifier"},
		{"a ported line is a glob", map[string]string{"settings": "member:Settings.* ported Settings\n"}, "a ported line names one row, not a glob"},
		{"a planned line sits in a file of no family", map[string]string{"spawn": "", "spwan": "member:Options.model planned\n"}, "spwan is not a family"},
		{"a scenario line leaves a scenario planned", map[string]string{"spawn": "member:Options.model planned\nscenario:spawn/x planned s-1 the port lacks it\n"}, ""},
		{"a scenario line is not planned", map[string]string{"spawn": "member:Options.model planned\nscenario:spawn/x ported X\n"}, "a scenario line names one of its family's scenarios and leaves it planned"},
		{"a scenario line names another family's scenario", map[string]string{"spawn": "member:Options.model planned\nscenario:sessions/x planned\n"}, "a scenario line names one of its family's scenarios and leaves it planned"},
		{"a scenario is planned twice", map[string]string{"spawn": "member:Options.model planned\nscenario:spawn/x planned\nscenario:spawn/x planned\n"}, "spawn/x is planned twice"},
	}
	for _, c := range cases {
		t.Run(c.name, func(t *testing.T) {
			files := map[string][]byte{}
			for family, text := range complete {
				files[family] = []byte(text)
			}
			for family, text := range c.change {
				files[family] = []byte(text)
			}
			problems := sdkparity.Classify(m, files).Problems
			if c.problem == "" {
				if len(problems) > 0 {
					t.Fatalf("want no problem, got %q", problems)
				}
				return
			}
			for _, p := range problems {
				if strings.Contains(p, c.problem) {
					return
				}
			}
			t.Fatalf("want a problem containing %q, got %q", c.problem, problems)
		})
	}
}

func TestClassifyRefusesARowNoExactLineCanName(t *testing.T) {
	m := sdkparity.Manifest{SDK: "0.3.353", Rows: []sdkparity.ManifestRow{{ID: "enum:ApiKeySource=/login managed key"}}}
	files := map[string][]byte{"control": []byte("enum:ApiKeySource=* planned\n")}
	for _, p := range sdkparity.Classify(m, files).Problems {
		if strings.Contains(p, "holds whitespace") {
			return
		}
	}
	t.Fatal("a row id with a space classified cleanly, though a ported line could never name it")
}

// TestAPlannedScenarioIsNotInForce: a scenario line keeps its recorded scenario out of every tier until the port's fix
// deletes the line, though every row it exercises is ported.
func TestAPlannedScenarioIsNotInForce(t *testing.T) {
	m := sdkparity.Manifest{SDK: "0.3.353", Rows: []sdkparity.ManifestRow{{ID: "member:Options.model"}}}
	sc := sdkparity.Scenario{Name: "spawn/x", Queries: []sdkparity.QuerySpec{{Options: []byte(`{"model": "m"}`)}}}
	m.Rows = append(m.Rows, sdkparity.ManifestRow{ID: "member:Options.pathToClaudeCodeExecutable"})
	m.Sort()
	ported := "member:Options.model ported Model\nmember:Options.pathToClaudeCodeExecutable ported Path\n"
	for _, c := range []struct {
		lines   string
		inForce bool
	}{
		{ported, true},
		{ported + "scenario:spawn/x planned s-1 the port lacks it\n", false},
	} {
		got := sdkparity.Classify(m, map[string][]byte{"spawn": []byte(c.lines)}).InForce(m, sc, sdkparity.Recording{})
		if got != c.inForce {
			t.Errorf("with %q, in force is %v, want %v", c.lines, got, c.inForce)
		}
	}
}
