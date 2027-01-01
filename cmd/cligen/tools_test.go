package main

import (
	"os"
	"path/filepath"
	"strings"
	"testing"
	"testing/fstest"

	"github.com/victorarias/attn/internal/catalog"
	"github.com/victorarias/attn/internal/prompts"
)

const oneToolCatalog = `groups:
  - name: seed
    usage: "<command>"
    summary: track work
    map:
      rows:
        - {need: Read a seed, tools: [seed_show]}
commands:
  - name: seed show
    summary: one seed
    runs: home
    grant: own
    effect: read
    tool: true
    doc: DOC
`

const oneServer = `server:
  name: attn
  description: attn's tools.
  intro: Reach for attn to track work.
  do: {title: Run commands, script: the script, text: Runs a script.}
  record: {title: Record, script: the script, text: Runs a script that records.}
  read: {title: Read, script: the script, text: Runs a script that reads.}
`

func TestTheGeneratorRefusesAToolDescriptionClaudeCodeWouldCut(t *testing.T) {
	c, err := catalog.Load(fstest.MapFS{
		catalog.TypesFile:  {Data: []byte("types: {}\n")},
		catalog.ServerFile: {Data: []byte(oneServer)},
		"seed.yaml":        {Data: []byte(strings.Replace(oneToolCatalog, "DOC", strings.Repeat("x", 4097), 1))},
	})
	if err != nil {
		t.Fatal(err)
	}
	err = writeTools(c, t.TempDir())
	if want := "the description of seed_show is 4097 characters, over the limit of 4096"; err == nil || !strings.Contains(err.Error(), want) {
		t.Fatalf("a 4,097-character description was generated with error %v, want %q", err, want)
	}
}

const twoNewFamilies = `groups:
  - name: harbor
    usage: "<command>"
    summary: ships
    map:
      rows:
        - {need: Bring a ship back, tools: [harbor_call_in], references: [harbors], guides: [ships], cli_extra: [harbor log], cli_note: Ships answer by radio.}
        - {need: Watch the tide, cli_extra: [harbor log]}
  - name: crane
    usage: "<command>"
    summary: cranes
    map:
      setting: artifacts_enabled
      rows:
        - {need: Lift a crate, tools: [crane_lift]}
commands:
  - {name: harbor call-in, summary: call a ship in, runs: home, grant: own, effect: read, doc: Calls a ship in.}
  - {name: harbor log, summary: read the log, offered: false, reason: It prints without end.}
  - {name: crane lift, summary: lift a crate, runs: home, grant: own, effect: read, doc: Lifts a crate.}
`

func TestANewFamilyReachesTheToolsTheShellAndTheHelpInOneGeneration(t *testing.T) {
	c, err := catalog.Load(fstest.MapFS{
		catalog.TypesFile:  {Data: []byte("types: {}\n")},
		catalog.ServerFile: {Data: []byte(oneServer)},
		"new.yaml":         {Data: []byte(twoNewFamilies)},
	})
	if err != nil {
		t.Fatal(err)
	}
	const (
		tool      = "- Bring a ship back: harbor_call_in (harbors, guide ships)"
		shell     = "- Bring a ship back: `attn harbor <call-in|log>` (harbors, guide ships). Ships answer by radio."
		shellOnly = "- Watch the tide: `attn harbor log`"
		gated     = "- Lift a crate: `attn crane lift`"
	)
	root := t.TempDir()
	for _, dir := range []string{"daemon", "prompts"} {
		if err := os.Mkdir(filepath.Join(root, dir), 0o755); err != nil {
			t.Fatal(err)
		}
	}
	generate := func() (server, goHints, help string) {
		if err := writeTools(c, root); err != nil {
			t.Fatal(err)
		}
		if err := writeHints(c, root); err != nil {
			t.Fatal(err)
		}
		help, err := (&generator{c: c}).rustTopLevel()
		if err != nil {
			t.Fatal(err)
		}
		read := func(parts ...string) string {
			data, err := os.ReadFile(filepath.Join(append([]string{root}, parts...)...))
			if err != nil {
				t.Fatal(err)
			}
			return string(data)
		}
		return read("daemon", "agent_tools_generated.json"), read("prompts", "hints_generated.go"), help
	}
	server, goHints, help := generate()
	if !strings.Contains(server, tool) || strings.Contains(server, "Watch the tide") {
		t.Errorf("the server's map does not hold the tool row alone:\n%s", server)
	}
	for _, want := range []string{tool, shell, shellOnly, gated} {
		if !strings.Contains(goHints, want) {
			t.Errorf("the Go hints lack %q:\n%s", want, goHints)
		}
	}
	if !strings.Contains(help, shell+`\n`+shellOnly) || strings.Contains(help, "Lift a crate") {
		t.Errorf("the offline help does not hold exactly the rows no setting gates:\n%s", help)
	}

	for _, tc := range []struct {
		name   string
		launch prompts.Launch
		want   string
	}{
		{"a shell launch", prompts.Launch{}, shell + "\n" + shellOnly},
		{"a shell launch with the setting on", prompts.Launch{Settings: []string{"artifacts_enabled"}}, gated + "\n" + shell + "\n" + shellOnly},
		{"a launch that carries attn's tools", prompts.Launch{AgentTools: true, Settings: []string{"artifacts_enabled"}}, shellOnly},
	} {
		if got := hintsOf(c).ForLaunch(tc.launch); got != tc.want {
			t.Errorf("%s lists\n%s\nwant\n%s", tc.name, got, tc.want)
		}
	}

	if againServer, againGo, againHelp := generate(); againServer != server || againGo != goHints || againHelp != help {
		t.Error("a second generation from the same catalog changed its output")
	}
}
