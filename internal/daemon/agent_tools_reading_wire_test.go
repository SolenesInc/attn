package daemon_test

import (
	"context"
	"encoding/json"
	"regexp"
	"slices"
	"strings"
	"testing"

	"github.com/modelcontextprotocol/go-sdk/mcp"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/script"
)

func TestTheSkillAndGuideToolsPrintTheMapReferencesAndPages(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	app := w.App()
	session := w.Spawn(app, fakeagent.Claude, w.Path("shop"))
	agent := agentToolsCaller{w: w, bearer: terminalCredential(t, w, app.Terminal(session))}

	for _, tc := range []struct {
		tool string
		args map[string]any
		want []string
	}{
		{"skill", map[string]any{}, []string{"## What attn can do", "skill({reference: \"<name>\"})"}},
		{"skill", map[string]any{"list": true}, []string{"garden\n", "delegation\n"}},
		{"skill", map[string]any{"reference": "garden"}, []string{"# The garden"}},
		{"skill", map[string]any{"reference": "garden.md"}, []string{"# The garden"}},
		{"guide", map[string]any{}, []string{"attn guide <topic>", "Tutorials", "getting-started", "using-sigma"}},
		{"guide", map[string]any{"topic": "queue"}, []string{"# Queue flow", "```text"}},
	} {
		result := agent.mustCall(t, tc.tool, tc.args)
		text := resultText(result)
		if result.IsError {
			t.Errorf("%s %v refused: %s", tc.tool, tc.args, text)
			continue
		}
		for _, want := range tc.want {
			if !strings.Contains(text, want) {
				t.Errorf("%s %v answered without %q:\n%s", tc.tool, tc.args, want, text)
			}
		}
	}

	for _, tc := range []struct {
		tool string
		args map[string]any
		want string
	}{
		{"skill", map[string]any{"reference": "workflow"}, "no_such_reference: no bundled reference \"workflow\"; bundled references: "},
		{"skill", map[string]any{"reference": "garden", "list": true}, "list_and_reference: list and reference are mutually exclusive; pass one\nFix: Pass reference or list, not both."},
		{"guide", map[string]any{"topic": "nope"}, "no_such_topic: no topic \"nope\"; topics: "},
	} {
		refused := agent.mustCall(t, tc.tool, tc.args)
		if text := resultText(refused); !refused.IsError || !strings.HasPrefix(text, tc.want) || !strings.Contains(text, "\nFix: ") {
			t.Errorf("%s %v answered %q, want a refusal starting %q with a fix", tc.tool, tc.args, text, tc.want)
		}
	}
}

func TestTheViewGuideGivesTheViewLanguageWhileViewsAreOn(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	app := w.App()
	session := w.Spawn(app, fakeagent.Claude, w.Path("shop"))
	agent := agentToolsCaller{w: w, bearer: terminalCredential(t, w, app.Terminal(session))}

	connected, err := agent.connect(t)
	if err != nil {
		t.Fatal(err)
	}
	listed, err := connected.ListTools(context.Background(), nil)
	if err != nil {
		t.Fatal(err)
	}
	if !slices.ContainsFunc(listed.Tools, func(tool *mcp.Tool) bool {
		return tool.Name == "attn_record" && strings.Contains(tool.Description, "\nview_guide({part?})")
	}) {
		t.Error("attn_record's description does not show view_guide's signature, so an agent reads its rules before it can read the guide")
	}

	if text, failed := agent.script(t, "attn_record", "return view_guide({})"); !failed || !strings.Contains(text, "views_enabled") {
		t.Errorf("view_guide with views off answered %s, want a refusal naming views_enabled", text)
	}

	setSetting(t, app, "views_enabled", "true")
	for script, wants := range map[string][]string{
		"return view_guide({})":               {"# Views", "| one-by-one |", "## Views on Home", "view_export({view: ", "view_edit({view: ", "view_guide({part: "},
		"return view_guide({part: \"list\"})": {"## list", "Slots:", "```markdown"},
	} {
		text, failed := agent.script(t, "attn_record", script)
		if failed {
			t.Errorf("%s refused: %s", script, text)
			continue
		}
		for _, want := range wants {
			if !strings.Contains(text, want) {
				t.Errorf("%s answered without %q:\n%s", script, want, text)
			}
		}
	}

	pages := "return [view_guide({part: \"script\"}), view_guide({part: \"data\"})]"
	if text, failed := agent.script(t, "attn_record", pages); failed || !strings.Contains(text, "#### Reference tiles") || !strings.Contains(text, "## data") || strings.Contains(text, "attn left out") || len([]rune(text)) > script.ResultText {
		t.Errorf("%s answered %d characters, want both pages whole within the %d attn's tools tell Claude Code they answer:\n%.300s", pages, len([]rune(text)), script.ResultText, text)
	}
	every := "const guide = view_guide({}); return [guide, ...[...guide.matchAll(/^\\| ([a-z-]+) \\| `/gm)].map(row => view_guide({part: row[1]}))]"
	if text, _ := agent.script(t, "attn_record", every); !strings.Contains(text, "attn left out ") || len([]rune(text)) > script.ResultText {
		t.Errorf("the whole guide in one call answered %d characters, want it cut to %d with attn's notice", len([]rune(text)), script.ResultText)
	}

	if text, failed := agent.script(t, "attn_record", "return view_guide({part: \"nope\"})"); !failed || !strings.Contains(text, "the view language has no part nope") || !strings.Contains(text, "Fix: Name a part") {
		t.Errorf("view_guide of an unknown part answered %s, want a refusal with a fix", text)
	}
}

func TestAttnsInstructionsSendAnAgentToAViewCommandOnlyWhileViewsAreOn(t *testing.T) {
	w := newWorld(t, fakeagent.Claude, fakeagent.Sigma)
	app := w.App()
	setSetting(t, app, "sigma_enabled", "true")
	agent := agentToolsCaller{w: w, bearer: terminalCredential(t, w, app.Terminal(w.Spawn(app, fakeagent.Claude, w.Path("shop"))))}

	text, failed := agent.script(t, "attn_record", "return search({family: \"view\", limit: 100}).items.map(item => item.name)")
	said, _ := scriptAnswer(t, text)
	var viewCommands []string
	if err := json.Unmarshal([]byte(said), &viewCommands); failed || err != nil || !slices.Contains(viewCommands, "view_guide") {
		t.Fatalf("search of the view family answered %s", text)
	}
	named := func(instructions string) []string {
		var names []string
		for _, name := range viewCommands {
			if regexp.MustCompile(`\b` + name + `\b`).MatchString(instructions) {
				names = append(names, name)
			}
		}
		return names
	}
	instructions := func() map[string]string {
		connected, err := agent.connect(t)
		if err != nil {
			t.Fatal(err)
		}
		sigma := w.Spawn(app, fakeagent.Sigma, w.Path("shop"))
		return map[string]string{
			"attn's MCP server": connected.InitializeResult().Instructions,
			"Sigma's start":     w.AppServer(fakeagent.Sigma).Started(sigma).Instructions,
		}
	}

	for reader, text := range instructions() {
		if names := named(text); len(names) > 0 {
			t.Errorf("with views off, the instructions of %s name %v:\n%s", reader, names, text)
		}
	}
	setSetting(t, app, "views_enabled", "true")
	for reader, text := range instructions() {
		if !slices.Contains(named(text), "view_guide") {
			t.Errorf("with views on, the instructions of %s do not name view_guide:\n%s", reader, text)
		}
	}
}
