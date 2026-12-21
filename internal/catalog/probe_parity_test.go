package catalog

import (
	"os"
	"path/filepath"
	"regexp"
	"strings"
	"testing"
)

// Pre-existing mapped families without a dedicated agent-bench probe or task as of 2026-12-21.
// New mapped families must add a probe in scripts/agent-bench/instance/probes.ts rather than
// joining this ratchet; remove a family here once a probe covers it.
var unprobedMapFamilies = map[string]string{
	"artifact":   "pre-existing before probe-parity ratchet",
	"doc":        "pre-existing before probe-parity ratchet",
	"handoff":    "pre-existing before probe-parity ratchet",
	"home":       "pre-existing before probe-parity ratchet",
	"machine":    "pre-existing before probe-parity ratchet",
	"nav":        "pre-existing before probe-parity ratchet",
	"onboarding": "pre-existing before probe-parity ratchet",
	"pr":         "pre-existing before probe-parity ratchet",
	"presence":   "pre-existing before probe-parity ratchet",
	"state":      "pre-existing before probe-parity ratchet",
	"vent":       "pre-existing before probe-parity ratchet",
}

var (
	singleCommandDecl  = regexp.MustCompile(`\bcommand:\s*"([^"]+)"`)
	listCommandDecl    = regexp.MustCompile(`\bcommand:\s*\[([^\]]+)\]`)
	singleCommandCheck = regexp.MustCompile(`\b(?:isCommand|reached)\([^,]+,\s*"([^"]+)"`)
	listCommandCheck   = regexp.MustCompile(`\b(?:isCommand|reached)\([^,]+,\s*\[([^\]]+)\]`)
	quotedString       = regexp.MustCompile(`"([^"]+)"`)
	reviewCheckCall    = regexp.MustCompile(`w\.attn\(\["review",\s*"check"`)
)

func TestEveryMappedFamilyHasABenchProbe(t *testing.T) {
	cat, err := Builtin()
	if err != nil {
		t.Fatal(err)
	}
	probed := readAgentBenchCommands(t)
	mapped := map[string]bool{}
	for _, top := range cat.TopLevel() {
		m := top.Map()
		if m == nil {
			continue
		}
		mapped[top.Name] = true
		covered := false
		for _, row := range m.Rows {
			for _, tool := range row.Tools {
				cliName := strings.ReplaceAll(tool, "_", " ")
				if probed[cliName] || probed[tool] {
					covered = true
					break
				}
			}
			if covered {
				break
			}
		}
		_, exempted := unprobedMapFamilies[top.Name]
		if !covered && !exempted {
			t.Errorf("mapped family %q (%s) has no capability probe in scripts/agent-bench/instance/probes.ts; add a probe so intent-map discovery is verifiable", top.Name, top.File())
		}
		if covered && exempted {
			t.Errorf("mapped family %q is now covered by scripts/agent-bench; remove it from unprobedMapFamilies to tighten the ratchet", top.Name)
		}
	}
	for family := range unprobedMapFamilies {
		if !mapped[family] {
			t.Errorf("unprobedMapFamilies entry %q is no longer a mapped top-level family; remove it", family)
		}
	}
}

func readAgentBenchCommands(t *testing.T) map[string]bool {
	t.Helper()
	commands := map[string]bool{}
	files := []string{
		filepath.Join("..", "..", "scripts", "agent-bench", "instance", "probes.ts"),
		filepath.Join("..", "..", "scripts", "agent-bench", "instance", "tasks.ts"),
		filepath.Join("..", "..", "scripts", "agent-bench", "instance", "views.ts"),
	}
	for _, path := range files {
		data, err := os.ReadFile(path)
		if err != nil {
			t.Fatal(err)
		}
		text := string(data)
		for _, re := range []*regexp.Regexp{singleCommandDecl, singleCommandCheck} {
			for _, m := range re.FindAllStringSubmatch(text, -1) {
				commands[m[1]] = true
			}
		}
		for _, re := range []*regexp.Regexp{listCommandDecl, listCommandCheck} {
			for _, m := range re.FindAllStringSubmatch(text, -1) {
				for _, q := range quotedString.FindAllStringSubmatch(m[1], -1) {
					commands[q[1]] = true
				}
			}
		}
		if reviewCheckCall.MatchString(text) {
			commands["review check"] = true
		}
	}
	if len(commands) == 0 {
		t.Fatal("extracted no agent-bench probe or task commands")
	}
	return commands
}
