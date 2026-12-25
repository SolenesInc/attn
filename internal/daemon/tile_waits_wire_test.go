package daemon_test

import (
	"bytes"
	"context"
	"encoding/json"
	"fmt"
	"io/fs"
	"net"
	"os"
	"path/filepath"
	"strconv"
	"strings"
	"syscall"
	"testing"
	"time"

	"github.com/google/uuid"
	"github.com/victorarias/attn/internal/client"
	"github.com/victorarias/attn/internal/command"
	"github.com/victorarias/attn/internal/daemon"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

// sayingAdapter writes each line of its pipe to attn, as a program that hears of a change outside attn would, and
// answers each call after an event about the tile the call names.
const sayingAdapter = `#!/bin/sh
exec 3<>%q
while IFS= read -r said <&3; do printf '%%s\n' "$said"; done &
while IFS= read -r line; do
  run=$(printf '%%s\n' "$line" | sed 's/.*"run":"\([^"]*\)".*/\1/')
  path=$(printf '%%s\n' "$line" | sed 's/.*"path":"\([^"]*\)".*/\1/')
  tile=$(printf '%%s\n' "$line" | sed 's/.*"tile":{"id":"\([^"]*\)".*/\1/')
  printf '{"event":"selected","value":{"path":"%%s"},"tile":"%%s"}\n{"run":"%%s","outcome":"ok","result":{"path":"%%s"}}\n' "$path" "$tile" "$run" "$path"
done
kill $!
`

const filesManifest = `name  = "files"
title = "Files"

[screen.list]
surface = "shown"
place   = "tile"

[data.shown]

[data.last]
saved = true

[program.fs]
run  = ["./fs"]
when = "always"

[command.select]
effect  = "record"
allow   = ["person", "agent"]
program = "fs"
args    = { path = "string" }
result  = { path = "string" }

[event.selected]
value = { path = "string" }

[event.refreshed]
`

type filesModule struct {
	person       *client.Client
	folder, pipe string
}

func (m filesModule) push(t *testing.T, manifest string) {
	t.Helper()
	writeModuleFiles(t, m.folder, map[string]string{"module.toml": manifest, "fs": fmt.Sprintf(sayingAdapter, m.pipe)})
	if err := os.Chmod(filepath.Join(m.folder, "fs"), 0o755); err != nil {
		t.Fatal(err)
	}
	asPerson[protocol.ModulePushResult](t, m.person, "module push", command.ModulePushArgs{Folder: m.folder})
}

func (m filesModule) say(t *testing.T, lines ...string) {
	t.Helper()
	if err := os.WriteFile(m.pipe, []byte(strings.Join(lines, "\n")+"\n"), 0o600); err != nil {
		t.Fatal(err)
	}
}

func startFilesModule(t *testing.T, person *client.Client, name string) filesModule {
	t.Helper()
	m := filesModule{person: person, folder: filepath.Join(t.TempDir(), name), pipe: filepath.Join(t.TempDir(), "say")}
	if err := syscall.Mkfifo(m.pipe, 0o600); err != nil {
		t.Fatal(err)
	}
	m.push(t, strings.Replace(filesManifest, `"files"`, strconv.Quote(name), 1))
	asPerson[protocol.ModuleProgramsResult](t, person, "module start", command.ModuleStartArgs{Module: name})
	return m
}

type filesWorld struct {
	*world
	filesModule
	app     *testworld.Peer
	desktop protocol.Desktop
}

func newFilesWorld(t *testing.T) *filesWorld {
	t.Helper()
	w := newWorld(t, fakeagent.Claude)
	f := &filesWorld{world: w, app: w.App()}
	placeSessions(t, w, f.app, w.Client(), "s1")
	for _, key := range []string{"modules_enabled", "tile_calls_enabled"} {
		setSetting(t, f.app, key, "true")
	}
	f.filesModule = startFilesModule(t, w.Client().WithGardenProfile(f.app.SelectedProfile(), ""), "files")
	f.desktop, _ = placedPane(t, w, "s1")
	f.dock(t, f.app, f.desktop)
	return f
}

func (f *filesWorld) dock(t *testing.T, app *testworld.Peer, desktop protocol.Desktop) {
	t.Helper()
	dockTile(t, app, desktop, "tile-files", "module", `{"module":"files","screen":"list"}`)
}

type tileHeard struct {
	value string
	err   error
}

// wait starts a wait and returns once the daemon holds it.
func (f *filesWorld) wait(t *testing.T, cli *client.Client, args command.TileWaitArgs) <-chan tileHeard {
	t.Helper()
	heard := make(chan tileHeard, 1)
	go func() {
		var value json.RawMessage
		err := cli.RunCommand("tile wait", "", args, &value)
		heard <- tileHeard{string(value), err}
	}()
	f.awaitTimer(daemon.TileWaitTimer)
	return heard
}

func (f *filesWorld) awaitNoWaitOpen(t *testing.T, after string) {
	t.Helper()
	ctx, cancel := context.WithTimeout(context.Background(), fakeagent.HangGuard)
	defer cancel()
	if !f.stack.Clock().AwaitDisarmed(ctx, daemon.TileWaitTimer) {
		t.Fatalf("a wait is still open after %s", after)
	}
}

func wantHeard(t *testing.T, who string, heard <-chan tileHeard, want string) {
	t.Helper()
	if got := <-heard; got.err != nil || got.value != want {
		t.Fatalf("%s heard %s, %v, want %s", who, got.value, got.err, want)
	}
}

func TestEveryCallerThatWaitsHearsATilesEventAndOneNobodyWaitsForLeavesNoTrace(t *testing.T) {
	f := newFilesWorld(t)
	agent := agentToolsCaller{w: f.world, bearer: terminalCredential(t, f.world, f.app.Terminal(f.Spawn(f.app, fakeagent.Claude, f.Path("shop"))))}
	selected := command.TileWaitArgs{Tile: "tile-files", Event: "selected"}

	person := f.wait(t, f.person, selected)
	scripted := make(chan string, 1)
	go func() {
		text, _ := agent.script(t, "attn_record", `return "heard " + JSON.stringify(tile_wait({tile: "tile-files", event: "selected"}))`)
		scripted <- text
	}()
	f.awaitTimer(daemon.TileWaitTimer)
	refreshed := f.wait(t, f.person, command.TileWaitArgs{Tile: "tile-files", Event: "refreshed"})
	f.say(t,
		`{"event":"renamed","value":{"path":"/x/undeclared.csv"}}`,
		`{"event":"selected","value":{"path":7}}`,
		`{"event":"selected"}`,
		`{"event":"refreshed","value":true}`,
		`{"event":"selected","value":{"path":"/x/gone.csv"},"tile":"desktop-gone/tile-files"}`,
		`{"event":"selected","value":{"path":"/x/a.csv"}}`,
		`{"event":"refreshed"}`,
	)
	wantHeard(t, "the person", person, `{"path":"/x/a.csv"}`)
	if text := <-scripted; !strings.Contains(text, `heard {"path":"/x/a.csv"}`) {
		t.Errorf("the agent's script answered %s, want the event's value", text)
	}
	wantHeard(t, "a wait for an event without a value", refreshed, `{}`)
	log, err := os.ReadFile(asPerson[protocol.ModuleProgramsResult](t, f.person, "module programs", command.ModuleProgramsArgs{Module: "files"}).Programs[0].Log)
	if err != nil {
		t.Fatal(err)
	}
	if complaints := strings.Count(string(log), "attn: "); complaints != 4 {
		t.Errorf("the program's log holds %d complaints, want one for each of the 4 bad lines and none for the event of a tile that is gone:\n%s", complaints, log)
	}
	for _, bad := range []string{"event renamed", "value.path must be a string", "value is missing", "declares no value"} {
		if !strings.Contains(string(log), bad) {
			t.Errorf("the program's log lacks %q:\n%s", bad, log)
		}
	}

	go func() {
		text, _ := agent.script(t, "attn_record", `return tile_wait({tile: "tile-files", event: "selected", timeout: 600})`)
		scripted <- text
	}()
	f.awaitTimer(daemon.TileWaitTimer)
	f.clock.Fire("agent-script-call")
	if text := <-scripted; !strings.Contains(text, "call_limit") {
		t.Errorf("a script past its limit answered %s, want call_limit", text)
	}
	f.awaitNoWaitOpen(t, "a script ran past its limit")

	mark := len(f.app.Log())
	f.say(t, `{"event":"selected","value":{"path":"/x/nobody-waits.csv"}}`, `{"put":["last","path"],"value":"/x/saved.csv"}`)
	testworld.AwaitSince(f.app, mark, protocol.EventModuleDataChanged, func(e protocol.ModuleDataChangedEvent) bool { return e.Module == "files" })
	asPerson[protocol.TileCallResult](t, f.person, "tile call", command.TileCallArgs{Tile: "tile-files", Method: "select", Args: json.RawMessage(`{"path":"/x/recorded.csv"}`)})
	late := f.wait(t, f.person, selected)
	f.advance(40 * time.Second)
	if got := <-late; codeOf(got.err) != "timeout" {
		t.Errorf("a wait that starts after the event answered %s, %v, want a timeout", got.value, got.err)
	}
	f.stop()
	if !writtenUnder(t, f.Dir, "/x/recorded.csv") {
		t.Error("the search does not find a recorded run's result, so it proves nothing about the event")
	}
	for _, path := range []string{"/x/nobody-waits.csv", "/x/a.csv"} {
		if writtenUnder(t, f.Dir, path) {
			t.Errorf("the event with %s was written to disk", path)
		}
	}
}

func codeOf(err error) string {
	code, _ := docRefusal(err)
	return code
}

func writtenUnder(t *testing.T, dir, text string) bool {
	t.Helper()
	found := false
	err := filepath.WalkDir(dir, func(path string, entry fs.DirEntry, err error) error {
		if err != nil || !entry.Type().IsRegular() {
			return err
		}
		content, err := os.ReadFile(path)
		found = found || bytes.Contains(content, []byte(text))
		return err
	})
	if err != nil {
		t.Fatal(err)
	}
	return found
}

func TestAnEventReachesOnlyTheTilesOfItsModuleInItsProfileAndOnlyTheOneItNames(t *testing.T) {
	f := newFilesWorld(t)
	second := createDesktop(f.app, f.app.SelectedProfile())
	f.dock(t, f.app, second)
	other := createProfile(f.app, "Other")
	theirApp := f.AppOn(other.ID)
	theirs := startFilesModule(t, f.Client().WithGardenProfile(other.ID, ""), "files")
	f.dock(t, theirApp, theirApp.Initial.Desktops[0])
	stranger := startFilesModule(t, f.person, "stranger")

	here := f.wait(t, f.person, command.TileWaitArgs{Tile: f.desktop.ID + "/tile-files", Event: "selected"})
	there := f.wait(t, f.person, command.TileWaitArgs{Tile: second.ID + "/tile-files", Event: "selected"})
	elsewhere := f.wait(t, theirs.person, command.TileWaitArgs{Tile: "tile-files", Event: "selected"})
	mark := len(f.app.Log())
	stranger.say(t, fmt.Sprintf(`{"event":"selected","value":{"path":"/x/stranger.csv"},"tile":%q}`, f.desktop.ID+"/tile-files"), `{"put":["last","path"],"value":"/x/stranger.csv"}`)
	testworld.AwaitSince(f.app, mark, protocol.EventModuleDataChanged, func(e protocol.ModuleDataChangedEvent) bool { return e.Module == "stranger" })
	asPerson[protocol.TileCallResult](t, f.person, "tile call", command.TileCallArgs{Tile: second.ID + "/tile-files", Method: "select", Args: json.RawMessage(`{"path":"/x/second.csv"}`)})
	wantHeard(t, "the tile the call named", there, `{"path":"/x/second.csv"}`)
	f.say(t, `{"event":"selected","value":{"path":"/x/every.csv"}}`)
	wantHeard(t, "the same screen on another desktop", here, `{"path":"/x/every.csv"}`)
	theirs.say(t, `{"event":"selected","value":{"path":"/x/theirs.csv"}}`)
	wantHeard(t, "the other profile", elsewhere, `{"path":"/x/theirs.csv"}`)
}

func TestAWaitForATilesEventEndsVisiblyWhenNoEventCanCome(t *testing.T) {
	f := newFilesWorld(t)
	selected := command.TileWaitArgs{Tile: "tile-files", Event: "selected", Timeout: protocol.Ptr(int64(600))}
	for _, tc := range []struct {
		name, want string
		end, undo  func()
	}{
		{"a program that stops", "not_running",
			func() {
				asPerson[protocol.ModuleProgramsResult](t, f.person, "module stop", command.ModuleStopArgs{Module: "files"})
			},
			func() {
				if code, _ := refusedAs(t, f.person, "tile wait", selected); code != "not_running" {
					t.Errorf("a wait that starts with no program started: %s, want not_running", code)
				}
				asPerson[protocol.ModuleProgramsResult](t, f.person, "module start", command.ModuleStartArgs{Module: "files"})
			}},
		{"a version without the event", "no_event",
			func() { f.push(t, strings.Replace(filesManifest, "[event.selected]", "[event.chosen]", 1)) },
			func() { f.push(t, filesManifest) }},
		{"the setting off", "tile_calls_enabled",
			func() { setSetting(t, f.app, "tile_calls_enabled", "false") },
			func() { setSetting(t, f.app, "tile_calls_enabled", "true") }},
		{"a tile that moves to another desktop", "moved to another desktop",
			func() {
				move := uuid.NewString()
				mustProfileRequest(f.app, protocol.DesktopMoveLeafMessage{
					Cmd: protocol.CmdDesktopMoveLeaf, RequestID: move, SourceDesktopID: f.desktop.ID, LeafID: "tile-files",
					TargetDesktopID: protocol.Ptr(createDesktop(f.app, f.app.SelectedProfile()).ID), Edge: protocol.Ptr(protocol.LayoutDockEdgeRight),
				}, move)
			}, func() {}},
	} {
		heard := f.wait(t, f.person, selected)
		tc.end()
		got := <-heard
		if code, message := docRefusal(got.err); !strings.Contains(code+" "+message, tc.want) {
			t.Errorf("%s: the wait answered %s, %v, want %s", tc.name, got.value, got.err, tc.want)
		}
		tc.undo()
	}

	timed := f.wait(t, f.person, command.TileWaitArgs{Tile: "tile-files", Event: "selected", Timeout: protocol.Ptr(int64(5))})
	f.advance(5 * time.Second)
	if got := <-timed; codeOf(got.err) != "timeout" {
		t.Errorf("a wait of 5 s answered %s, %v after 5 s, want a timeout", got.value, got.err)
	}

	conn, err := f.DialUnix()
	if err != nil {
		t.Fatal(err)
	}
	defer conn.Close()
	args, err := json.Marshal(selected)
	if err != nil {
		t.Fatal(err)
	}
	if err := json.NewEncoder(conn).Encode(protocol.RunCommandMessage{Cmd: protocol.CmdRunCommand, Command: "tile wait", Args: args}); err != nil {
		t.Fatal(err)
	}
	f.awaitTimer(daemon.TileWaitTimer)
	if err := conn.(*net.UnixConn).CloseWrite(); err != nil {
		t.Fatal(err)
	}
	var left protocol.Response
	if err := json.NewDecoder(conn).Decode(&left); err != nil || left.CommandRefusal == nil {
		t.Errorf("a wait whose caller hung up answered %+v, %v, want it ended", left, err)
	}
	f.awaitNoWaitOpen(t, "a caller hung up")

	restarted := f.wait(t, f.person, selected)
	f.stack.Stop()
	if got := <-restarted; got.err == nil {
		t.Errorf("a wait answered %s as attn stopped, want it to fail", got.value)
	}
	f.start()
	app := f.App()
	awaitConnectedProgramStarted(app, "files", "fs")
	app.Close()
	f.settle()

	closed := f.wait(t, f.person, selected)
	asPerson[protocol.TileCloseResult](t, f.person, "tile close", command.TileCloseArgs{Tile: "tile-files"})
	if got := <-closed; codeOf(got.err) != "tile_closed" {
		t.Errorf("with no app connected, a wait for a tile that closes answered %s, %v, want tile_closed", got.value, got.err)
	}
}

func refusedAs(t *testing.T, person *client.Client, name string, args any) (code, message string) {
	t.Helper()
	var out json.RawMessage
	err := person.RunCommand(name, "", args, &out)
	if err == nil {
		t.Fatalf("%s was not refused: %s", name, out)
	}
	return docRefusal(err)
}
