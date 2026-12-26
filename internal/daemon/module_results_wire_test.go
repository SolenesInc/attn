package daemon_test

import (
	"encoding/json"
	"fmt"
	"net/http"
	"os"
	"path/filepath"
	"strings"
	"testing"

	"github.com/google/uuid"
	"github.com/victorarias/attn/internal/client"
	"github.com/victorarias/attn/internal/command"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

// mailAdapter answers with how many calls it has had, so a call it hears again answers anew. The
// text "wrong" gets a result of another type than module.toml declares, and "bare" gets none.
const mailAdapter = `#!/bin/sh
while IFS= read -r line; do
  id=$(printf '%%s\n' "$line" | sed 's/.*"run":"\([^"]*\)".*/\1/')
  printf '%%s\n' "$line" >> %[1]q/calls
  n=$(wc -l < %[1]q/calls | tr -d ' ')
  result='{"id":"call-'$n'","count":'$n'}'
  case "$line" in
    *'"text":"wrong"'*) result='{"id":"call-'$n'","count":"many"}' ;;
    *'"command":"quote"'*) result='"<b>Rain & wind</b>"' ;;
    *'"text":"bare"'*) printf '{"run":"%%s","outcome":"ok"}\n' "$id"; continue ;;
  esac
  printf '{"run":"%%s","outcome":"ok","result":%%s}\n' "$id" "$result"
done
`

const mailManifest = `name  = "mail"
title = "Mail"

[screen.inbox]
surface = "inbox"
place   = "tile"

[data.inbox]

[program.adapter]
run  = ["./adapter"]
when = "always"

[command.unread]
effect  = "read"
allow   = ["person", "agent"]
program = "adapter"
args    = { "text?" = "string", "limit?" = "integer" }
result  = { id = "string", count = "integer" }

[command.note]
effect  = "record"
allow   = ["person", "agent"]
program = "adapter"
args    = { text = "string" }
result  = { id = "string", count = "integer" }

[command.send]
effect  = "act"
allow   = ["person", "agent"]
program = "adapter"
args    = { text = "string", "to?" = ["string"] }
result  = { id = "string", count = "integer" }

[command.archive]
effect  = "act"
allow   = ["person"]
program = "adapter"
`

type mailWorld struct {
	*world
	app           *testworld.Peer
	cli           *client.Client
	agent         agentToolsCaller
	folder, calls string
	profile       string
}

func newMailWorld(t *testing.T, manifest string) *mailWorld {
	t.Helper()
	w := newWorld(t, fakeagent.Claude)
	m := &mailWorld{world: w, app: w.App(), cli: w.Client()}
	placeSessions(t, w, m.app, m.cli, "s1")
	setSetting(t, m.app, "modules_enabled", "true")
	ctl := w.Path("mail-control")
	if err := os.MkdirAll(ctl, 0o755); err != nil {
		t.Fatal(err)
	}
	m.calls = filepath.Join(ctl, "calls")
	m.folder = newModuleFolder(t, m.cli, "mail")
	if err := os.Remove(filepath.Join(m.folder, "mail.luau")); err != nil {
		t.Fatal(err)
	}
	writeModuleFiles(t, m.folder, map[string]string{"module.toml": manifest, "adapter": fmt.Sprintf(mailAdapter, ctl)})
	if err := os.Chmod(filepath.Join(m.folder, "adapter"), 0o755); err != nil {
		t.Fatal(err)
	}
	mark := len(m.app.Log())
	runFolder(t, m.cli, "mail")
	m.profile = awaitModuleSource(m.app, mark, "mail", 1).ProfileID
	m.start(t)
	m.agent = agentToolsCaller{w: w, bearer: terminalCredential(t, w, m.app.Terminal(w.Spawn(m.app, fakeagent.Claude, w.Path("shop"))))}
	return m
}

func (m *mailWorld) start(t *testing.T) {
	t.Helper()
	asPerson[protocol.ModuleProgramsResult](t, m.cli, "module start", command.ModuleStartArgs{Module: "mail"})
}

func (m *mailWorld) awaitChanged(mark int) {
	m.app.T.Helper()
	testworld.AwaitSince(m.app, mark, protocol.EventModulePrograms, func(e protocol.ModuleProgramsEvent) bool {
		return e.Module == "mail" && len(e.Programs) == 1 && e.Programs[0].State == protocol.ModuleProgramStatusChanged
	})
}

func (m *mailWorld) fromScreen(run protocol.RunModuleCommandMessage) protocol.RunModuleCommandResultEvent {
	m.app.T.Helper()
	run.Cmd, run.ProfileID, run.Module, run.RequestID = protocol.CmdRunModuleCommand, m.profile, "mail", protocol.Ptr(uuid.NewString())
	if run.RunID == "" {
		run.RunID = uuid.NewString()
	}
	return testworld.Request(m.app, run, protocol.EventRunModuleCommandResult, func(e protocol.RunModuleCommandResultEvent) bool {
		return protocol.Deref(e.RequestID) == *run.RequestID
	})
}

// fromAgent runs the command in a script of the tool, and gives the run, or why the script failed.
func (m *mailWorld) fromAgent(t *testing.T, tool string, args command.ModuleRunArgs) (ran protocol.ModuleCommandRunResult, refused string) {
	t.Helper()
	args.Module = "mail"
	encoded, err := json.Marshal(args)
	if err != nil {
		t.Fatal(err)
	}
	text, failed := m.agent.script(t, tool, "return module_run("+string(encoded)+")")
	if failed {
		return ran, text
	}
	said, _ := scriptAnswer(t, text)
	if err := json.Unmarshal([]byte(said), &ran); err != nil {
		t.Fatalf("%s answered %q: %v", tool, text, err)
	}
	return ran, ""
}

func (m *mailWorld) heard(t *testing.T) []map[string]any {
	t.Helper()
	content, err := os.ReadFile(m.calls)
	if err != nil && !os.IsNotExist(err) {
		t.Fatal(err)
	}
	var calls []map[string]any
	for _, line := range strings.Split(strings.TrimSpace(string(content)), "\n") {
		if line == "" {
			continue
		}
		var call map[string]any
		if err := json.Unmarshal([]byte(line), &call); err != nil {
			t.Fatalf("the program heard %q: %v", line, err)
		}
		calls = append(calls, call)
	}
	return calls
}

func wantRun(t *testing.T, who string, ran *protocol.ModuleCommandRunResult, result string) {
	t.Helper()
	if ran == nil {
		t.Fatalf("%s got no run, want ok with %s", who, result)
	}
	if got := jsonOf(t, ran.Result); ran.Outcome != protocol.ModuleCommandOutcomeOk || got != result {
		t.Fatalf("%s got %s with result %s (%s), want ok with %s", who, ran.Outcome, got, protocol.Deref(ran.Reason), result)
	}
}

func TestAModuleCommandGivesItsResultToAnAgentAndAScreenAndRepeatsOnlyARead(t *testing.T) {
	m := newMailWorld(t, mailManifest)

	read, refused := m.fromAgent(t, "attn_record", command.ModuleRunArgs{Command: "unread", Run: "r-read"})
	if refused != "" {
		t.Fatalf("an agent's read was refused: %s", refused)
	}
	wantRun(t, "an agent's read", &read, `{"count":1,"id":"call-1"}`)
	again := m.fromScreen(protocol.RunModuleCommandMessage{Command: "unread", RunID: "r-read"})
	wantRun(t, "a screen's read under the same run id", again.Result, `{"count":2,"id":"call-2"}`)

	sent, refused := m.fromAgent(t, "attn_do", command.ModuleRunArgs{Command: "send", Args: `{"text": "hi", "to": ["Mika"]}`, Run: "r-send"})
	if refused != "" {
		t.Fatalf("an agent's send was refused: %s", refused)
	}
	wantRun(t, "an agent's send", &sent, `{"count":3,"id":"call-3"}`)
	noted := m.fromScreen(protocol.RunModuleCommandMessage{Command: "note", RunID: "r-note", Args: protocol.RecordUnknown{"text": "seen"}})
	wantRun(t, "a screen's note", noted.Result, `{"count":4,"id":"call-4"}`)

	repeat := func(when string) {
		t.Helper()
		sent := m.fromScreen(protocol.RunModuleCommandMessage{Command: "send", RunID: "r-send"})
		wantRun(t, "a repeated send "+when, sent.Result, `{"count":3,"id":"call-3"}`)
		noted := m.fromScreen(protocol.RunModuleCommandMessage{Command: "note", RunID: "r-note"})
		wantRun(t, "a repeated note "+when, noted.Result, `{"count":4,"id":"call-4"}`)
		if heard := len(m.heard(t)); heard != 4 {
			t.Fatalf("the program heard %d calls after the repeated runs %s, want the 4 before them", heard, when)
		}
	}
	repeat("at once")
	m.restart()
	m.app, m.cli = m.App(), m.Client()
	repeat("after a restart")
	awaitConnectedProgramStarted(m.app, "mail", "adapter")

	reused := m.fromScreen(protocol.RunModuleCommandMessage{Command: "send", RunID: "r-read", Args: protocol.RecordUnknown{"text": "hello"}})
	wantRun(t, "a send under the id of a read, which the home does not keep", reused.Result, `{"count":5,"id":"call-5"}`)

	undeclared := m.fromScreen(protocol.RunModuleCommandMessage{Command: "archive", Args: protocol.RecordUnknown{"any": 1}})
	wantRun(t, "a command that declares neither args nor result", undeclared.Result, "null")
}

func TestAModuleCommandRefusesArgumentsAndResultsOfAnotherType(t *testing.T) {
	m := newMailWorld(t, mailManifest)
	for _, tc := range []struct{ command, args, says string }{
		{"send", `{}`, "args.text is missing; it must be a string"},
		{"send", `{"text": 7}`, "args.text must be a string, not the number 7"},
		{"send", `{"text": "hi", "to": "Mika"}`, "args.to must be a list, not a string"},
		{"send", `{"text": "hi", "to": ["Mika", null]}`, "args.to[1] must be a string, not null"},
		{"send", `{"text": "hi", "cc": "Ana"}`, "args.cc is not declared; args takes text, to?"},
		{"unread", `{"limit": 2.5}`, "args.limit must be an integer, not the number 2.5"},
	} {
		if _, refused := m.fromAgent(t, "attn_do", command.ModuleRunArgs{Command: tc.command, Args: tc.args}); !strings.Contains(refused, tc.says) || !strings.Contains(refused, "bad_value") {
			t.Errorf("an agent's %s with %s = %q, want bad_value saying %q", tc.command, tc.args, refused, tc.says)
		}
		var args protocol.RecordUnknown
		if err := json.Unmarshal([]byte(tc.args), &args); err != nil {
			t.Fatal(err)
		}
		if ran := m.fromScreen(protocol.RunModuleCommandMessage{Command: tc.command, Args: args}); ran.Success || !strings.Contains(protocol.Deref(ran.Error), tc.says) {
			t.Errorf("a screen's %s with %s = %+v, want it refused saying %q", tc.command, tc.args, ran, tc.says)
		}
	}
	if heard := m.heard(t); len(heard) != 0 {
		t.Fatalf("the program heard %v, want none of the refused calls", heard)
	}

	for text, says := range map[string]string{
		"wrong": "result.count must be an integer, not a string",
		"bare":  "the answer has no result",
	} {
		for _, when := range []string{"first", "again"} {
			ran := m.fromScreen(protocol.RunModuleCommandMessage{Command: "send", RunID: "r-" + text, Args: protocol.RecordUnknown{"text": text}})
			if ran.Result == nil || ran.Result.Outcome != protocol.ModuleCommandOutcomeUnknown || ran.Result.Result != nil || !strings.Contains(protocol.Deref(ran.Result.Reason), says) {
				t.Errorf("a send answered with a %s result, %s: %+v, want unknown saying %q and no result", text, when, ran.Result, says)
			}
		}
	}
	if heard := m.heard(t); len(heard) != 2 {
		t.Fatalf("the program heard %d calls, want each of the two sends once", len(heard))
	}

	const luausEmptyList = `{"text": "hi", "to": {}}`
	var args protocol.RecordUnknown
	if err := json.Unmarshal([]byte(luausEmptyList), &args); err != nil {
		t.Fatal(err)
	}
	ran := m.fromScreen(protocol.RunModuleCommandMessage{Command: "send", Args: args})
	if heard := m.heard(t); !ran.Success || len(heard) != 3 || !strings.Contains(jsonOf(t, heard[2]), `"to":[]`) {
		t.Fatalf("a screen's send with %s = %+v, and the program heard %v, want it to hear an empty list", luausEmptyList, ran, heard)
	}
}

func TestAProgramHearsTheTileARunCameFromOnlyWhenItShowsItsModule(t *testing.T) {
	m := newMailWorld(t, mailManifest)
	_, anchor := placedPane(t, m.world, "s1")
	desktop := currentDesktop(t, m.world)
	for id, params := range map[string]string{
		"tile-mail":     `{"module":"mail","screen":"inbox","subject":{"chat":"12"}}`,
		"tile-sessions": `{"module":"sessions","screen":"sessions","subject":{"secret":"yes"}}`,
	} {
		if docked := dockOnDesktop(m.app, currentDesktop(t, m.world), protocol.DesktopDockTileMessage{
			AnchorID: protocol.Ptr(anchor), Edge: protocol.LayoutDockEdgeRight, TileID: id, TileKind: "module", TileParams: protocol.Ptr(params),
		}); !docked.Success {
			t.Fatalf("docking %s: %s", id, protocol.Deref(docked.Error))
		}
	}
	for _, id := range []string{"tile-mail", "tile-sessions", "tile-gone"} {
		ran := m.fromScreen(protocol.RunModuleCommandMessage{Command: "unread", Tile: &protocol.ModuleRunTile{DesktopID: desktop.ID, TileID: id}})
		if !ran.Success {
			t.Fatalf("a run from %s: %s", id, protocol.Deref(ran.Error))
		}
	}
	beside := &protocol.ModuleRunTile{DesktopID: "asks", TileID: "a-1-screen", Subject: map[string]any{"path": "/far/cities.csv"}}
	if ran := m.fromScreen(protocol.RunModuleCommandMessage{Command: "unread", Tile: beside}); !ran.Success {
		t.Fatalf("a run from a tab beside an ask: %s", protocol.Deref(ran.Error))
	}
	var tiles []string
	for _, call := range m.heard(t) {
		tiles = append(tiles, jsonOf(t, call["tile"]))
	}
	if got, want := strings.Join(tiles, " "), fmt.Sprintf(`{"id":"%s/tile-mail","subject":{"chat":"12"}} null null {"id":"asks/a-1-screen","subject":{"path":"/far/cities.csv"}}`, desktop.ID); got != want {
		t.Fatalf("the program heard the tiles %s, want %s", got, want)
	}
}

const compareCommand = `
[command.compare]
effect  = "record"
allow   = ["person", "agent"]
program = "adapter"
args    = { left = "file", "also?" = ["file"], "pair?" = { right = "file" } }
`

func TestACommandGetsTheFilesACallerNamesByTheirPath(t *testing.T) {
	m := newMailWorld(t, mailManifest+compareCommand)
	shop := m.Path("shop")
	for _, name := range []string{"a.mp4", "b.mp4"} {
		if err := os.WriteFile(filepath.Join(shop, name), []byte("take"), 0o644); err != nil {
			t.Fatal(err)
		}
	}
	at := func(name string) map[string]any { return map[string]any{"path": filepath.Join(shop, name)} }
	hears := func(who string, want map[string]any) {
		t.Helper()
		calls := m.heard(t)
		if got := jsonOf(t, calls[len(calls)-1]["args"]); got != jsonOf(t, want) {
			t.Errorf("for %s the program heard %s, want %s", who, got, jsonOf(t, want))
		}
	}

	if _, refused := m.fromAgent(t, "attn_do", command.ModuleRunArgs{Command: "compare", Args: `{"left": "a.mp4", "also": ["./b.mp4", "a.mp4"], "pair": {"right": "b.mp4"}}`}); refused != "" {
		t.Fatalf("an agent's files were refused: %s", refused)
	}
	hears("an agent", map[string]any{"left": at("a.mp4"), "also": []any{at("b.mp4"), at("a.mp4")}, "pair": map[string]any{"right": at("b.mp4")}})

	subject := protocol.RecordUnknown{"left": map[string]any{"path": filepath.Join(shop, "b.mp4"), "machine": homeMachineID(t, m.world)}}
	if ran := m.fromScreen(protocol.RunModuleCommandMessage{Command: "compare", Args: subject}); !ran.Success {
		t.Fatalf("a file that attn gave a screen was refused: %s", protocol.Deref(ran.Error))
	}
	hears("a screen that passes on its subject", map[string]any{"left": at("b.mp4")})

	before := len(m.heard(t))
	for _, tc := range []struct{ args, says string }{
		{`{"left": "gone.mp4"}`, "args.left: there is no file at " + filepath.Join(shop, "gone.mp4") + " on "},
		{`{"left": "a.mp4", "also": ["b.mp4", "gone.mp4"]}`, "args.also[1]: there is no file at "},
		{`{"left": 7}`, "args.left must be the path of a file, not the number 7"},
		{`{"left": {"name": "a.mp4"}}`, "args.left must be the path of a file, not a table"},
		{`{}`, "args.left is missing; it must be the path of a file"},
	} {
		if _, refused := m.fromAgent(t, "attn_do", command.ModuleRunArgs{Command: "compare", Args: tc.args}); !strings.Contains(refused, tc.says) || !strings.Contains(refused, "bad_value") {
			t.Errorf("compare with %s = %q, want bad_value saying %q", tc.args, refused, tc.says)
		}
	}
	if heard := len(m.heard(t)); heard != before {
		t.Fatalf("the program heard %d calls, want none of the refused ones after the first %d", heard, before)
	}
}

func homeMachineID(t *testing.T, w *world) string {
	t.Helper()
	response, err := http.Get("http://" + w.WSAddr + "/health")
	if err != nil {
		t.Fatal(err)
	}
	defer response.Body.Close()
	var health struct {
		MachineID string `json:"machine_id"`
	}
	if err := json.NewDecoder(response.Body).Decode(&health); err != nil || health.MachineID == "" {
		t.Fatalf("the home told no machine id (%v)", err)
	}
	return health.MachineID
}

func TestAModuleTileNamesTheMachineOfItsFileOnlyWhenThatIsNotTheHome(t *testing.T) {
	m := newMailWorld(t, mailManifest)
	_, anchor := placedPane(t, m.world, "s1")
	home := homeMachineID(t, m.world)
	desktop := currentDesktop(t, m.world)
	shown := map[string]string{
		"tile-far":  `{"machine":"box","path":"/srv/cities.csv"}`,
		"tile-home": `{"path":"/srv/cities.csv"}`,
	}
	for id, machine := range map[string]string{"tile-far": "box", "tile-home": home} {
		params := fmt.Sprintf(`{"module":"mail","screen":"inbox","subject":{"path":"/srv/cities.csv","machine":%q}}`, machine)
		if docked := dockOnDesktop(m.app, currentDesktop(t, m.world), protocol.DesktopDockTileMessage{
			AnchorID: protocol.Ptr(anchor), Edge: protocol.LayoutDockEdgeRight, TileID: id, TileKind: "module", TileParams: protocol.Ptr(params),
		}); !docked.Success {
			t.Fatalf("docking %s: %s", id, protocol.Deref(docked.Error))
		}
		want := fmt.Sprintf(`{"module":"mail","screen":"inbox","subject":%s}`, shown[id])
		if got := desktopTree(t, currentDesktop(t, m.world)).tiles()[id].TileParams; got != want {
			t.Errorf("the app is told that %s shows %s, want %s", id, got, want)
		}
		if ran := m.fromScreen(protocol.RunModuleCommandMessage{Command: "unread", Tile: &protocol.ModuleRunTile{DesktopID: desktop.ID, TileID: id}}); !ran.Success {
			t.Fatalf("a run from %s: %s", id, protocol.Deref(ran.Error))
		}
		calls := m.heard(t)
		if got, want := jsonOf(t, calls[len(calls)-1]["tile"]), fmt.Sprintf(`{"id":"%s/%s","subject":%s}`, desktop.ID, id, shown[id]); got != want {
			t.Errorf("the program heard %s, want %s", got, want)
		}
	}
}

func TestAnAgentReadsThroughAttnRecordAndAScreenReadsWithoutAPress(t *testing.T) {
	m := newMailWorld(t, mailManifest)
	for _, name := range []string{"send", "note"} {
		if _, refused := m.fromAgent(t, "attn_record", command.ModuleRunArgs{Command: name, Args: `{"text": "hi"}`}); !strings.Contains(refused, "attn_do") {
			t.Errorf("%s through attn_record = %q, want it refused naming attn_do", name, refused)
		}
		if ran := m.fromScreen(protocol.RunModuleCommandMessage{Command: name, Args: protocol.RecordUnknown{"text": "hi"}, Unprompted: protocol.Ptr(true)}); ran.Success || !strings.Contains(protocol.Deref(ran.Error), "press or key") {
			t.Errorf("a screen's %s without a press = %+v, want it refused naming the press", name, ran)
		}
	}
	if heard := m.heard(t); len(heard) != 0 {
		t.Fatalf("the program heard %v, want none of the refused calls", heard)
	}
	if text, failed := m.agent.script(t, "attn_record", `module_run({module: "mail", command: "unread"})`); failed || strings.Contains(text, "changed:") {
		t.Errorf("a read through attn_record answered %q, want it to run and list no change", text)
	}
	if ran := m.fromScreen(protocol.RunModuleCommandMessage{Command: "unread", Unprompted: protocol.Ptr(true)}); !ran.Success {
		t.Errorf("a screen's read without a press: %s", protocol.Deref(ran.Error))
	}
}

func TestAVersionThatLoosensACommandDoesNotRunItUntilThePersonStartsItsProgram(t *testing.T) {
	relabel := func(name, from, to string) func(string) string {
		return func(manifest string) string {
			head, rest, _ := strings.Cut(manifest, "[command."+name+"]")
			return head + "[command." + name + "]" + strings.Replace(rest, from, to, 1)
		}
	}
	readsNow := relabel("send", `"act"`, `"read"`)
	renamed := func(manifest string) string {
		return strings.Replace(readsNow(manifest), "[command.send]", "[command.peek]", 1)
	}
	for _, tc := range []struct {
		name, when, command string
		saved               bool
		loosen              func(string) string
	}{
		{"an act becomes a read by a push", "always", "send", false, readsNow},
		{"an act becomes a read by a folder save", "always", "send", true, readsNow},
		{"an act becomes a read in a program that starts on a call", "on-call", "send", true, readsNow},
		{"a caller is new", "always", "archive", true, relabel("archive", `["person"]`, `["person", "agent"]`)},
		{"an act becomes a read under a new name", "on-call", "peek", false, renamed},
	} {
		t.Run(tc.name, func(t *testing.T) {
			manifest := strings.Replace(mailManifest, `when = "always"`, fmt.Sprintf("when = %q", tc.when), 1)
			m := newMailWorld(t, manifest)
			m.closeWatchWindows()
			mark := len(m.app.Log())
			writeModuleFiles(t, m.folder, map[string]string{"module.toml": tc.loosen(manifest)})
			if !tc.saved {
				runFolder(t, m.cli, "mail")
			}
			m.awaitChanged(mark)

			run := command.ModuleRunArgs{Command: tc.command, Args: `{"text": "hi"}`}
			for _, tool := range []string{"attn_record", "attn_do"} {
				if _, refused := m.fromAgent(t, tool, run); refused == "" {
					t.Errorf("%s ran %s before the person started the program", tool, tc.command)
				}
			}
			if ran := m.fromScreen(protocol.RunModuleCommandMessage{Command: tc.command, Args: protocol.RecordUnknown{"text": "hi"}}); ran.Success {
				t.Errorf("a screen ran %s before the person started the program", tc.command)
			}
			if heard := m.heard(t); len(heard) != 0 {
				t.Fatalf("the program heard %v before the person started it, want nothing", heard)
			}

			m.start(t)
			if ran, refused := m.fromAgent(t, "attn_do", run); refused != "" || ran.Outcome != protocol.ModuleCommandOutcomeOk {
				t.Fatalf("%s once the person started the program = %+v %s, want ok", tc.command, ran, refused)
			}
		})
	}
}

func TestAProgramStartedBeforeAttnKeptItsCommandsRunsOnUntilAVersionLoosensOne(t *testing.T) {
	m := newMailWorld(t, mailManifest)
	saved := filepath.Join(filepath.Dir(m.folder), ".programs", "mail.json")
	content, err := os.ReadFile(saved)
	if err != nil {
		t.Fatal(err)
	}
	var starts map[string]struct{ Hash string }
	if err := json.Unmarshal(content, &starts); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(saved, fmt.Appendf(nil, "{\"adapter\": %q}", starts["adapter"].Hash), 0o600); err != nil {
		t.Fatal(err)
	}
	m.restart()
	m.app, m.cli = m.App(), m.Client()
	awaitConnectedProgramStarted(m.app, "mail", "adapter")
	if ran := m.fromScreen(protocol.RunModuleCommandMessage{Command: "send", Args: protocol.RecordUnknown{"text": "hi"}}); !ran.Success {
		t.Fatalf("a send to a program started before the update: %s", protocol.Deref(ran.Error))
	}

	m.closeWatchWindows()
	mark := len(m.app.Log())
	writeModuleFiles(t, m.folder, map[string]string{"module.toml": strings.Replace(mailManifest, `"act"`, `"read"`, 1)})
	m.awaitChanged(mark)
}
