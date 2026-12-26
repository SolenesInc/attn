package daemon_test

import (
	"encoding/json"
	"fmt"
	"os"
	"path/filepath"
	"strings"
	"testing"

	"github.com/google/uuid"
	"github.com/victorarias/attn/internal/command"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

const inksAdapter = `#!/bin/sh
while IFS= read -r line; do
  id=$(printf '%%s\n' "$line" | sed 's/.*"run":"\([^"]*\)".*/\1/')
  printf '%%s\n' "$line" >> %[1]q
  printf '{"run":"%%s","outcome":"ok"}\n' "$id"
done
`

const inksManifest = `name  = "inks"
title = "Inks"

[screen.board]
surface = "board"
place   = "tile"

[data.board]

[data.persons]

[data.agents]
allow = ["agent"]

[data.shared]
allow = ["person", "agent"]

[program.adapter]
run  = ["./adapter"]
when = "always"

[command.persons]
effect  = "act"
allow   = ["person"]
program = "adapter"

[command.agents]
effect  = "act"
allow   = ["agent"]
program = "adapter"

[command.look]
effect  = "read"
allow   = ["agent"]
program = "adapter"

[command.shared]
effect  = "act"
allow   = ["person", "agent"]
program = "adapter"
`

type inksWorld struct {
	*world
	t              *testing.T
	app            *testworld.Peer
	profile, calls string
}

func newInksWorld(t *testing.T) *inksWorld {
	t.Helper()
	w := newWorld(t)
	m := &inksWorld{world: w, t: t, app: w.TrustedApp(), calls: w.Path("inks-calls")}
	cli := w.Client()
	placeSessions(t, w, m.app, cli, "s1", "s2")
	setSetting(t, m.app, "modules_enabled", "true")
	setSetting(t, m.app, "tile_calls_enabled", "true")
	folder := newModuleFolder(t, cli, "inks")
	if err := os.Remove(filepath.Join(folder, "inks.luau")); err != nil {
		t.Fatal(err)
	}
	writeModuleFiles(t, folder, map[string]string{"module.toml": inksManifest, "adapter": fmt.Sprintf(inksAdapter, m.calls)})
	if err := os.Chmod(filepath.Join(folder, "adapter"), 0o755); err != nil {
		t.Fatal(err)
	}
	mark := len(m.app.Log())
	runFolder(t, cli, "inks")
	m.profile = awaitModuleSource(m.app, mark, "inks", 1).ProfileID
	asPerson[protocol.ModuleProgramsResult](t, cli, "module start", command.ModuleStartArgs{Module: "inks", Program: "adapter"})
	desktop, anchor := placedPane(t, w, "s1")
	if docked := dockOnDesktop(m.app, desktop, protocol.DesktopDockTileMessage{
		AnchorID: protocol.Ptr(anchor), Edge: protocol.LayoutDockEdgeRight, TileID: "tile-inks", TileKind: "module",
		TileParams: protocol.Ptr(`{"module":"inks","screen":"board"}`),
	}); !docked.Success {
		t.Fatalf("docking the screen: %s", protocol.Deref(docked.Error))
	}
	return m
}

// press sends an agent's press as name does, has the app take it or refuse it, and returns the id of its request.
func (m *inksWorld) press(name string, session protocol.SessionID, taken bool) string {
	m.t.Helper()
	args := any(command.SurfacePressArgs{Surface: "inks/board", Keys: []string{"Enter"}})
	if name == "tile press" {
		args = command.TilePressArgs{Tile: "tile-inks", Keys: []string{"Enter"}}
	}
	mark, done := len(m.app.Log()), make(chan error, 1)
	go func() { done <- m.Client().RunCommand(name, session, args, &map[string]any{}) }()
	request := testworld.AwaitSince[protocol.TileRequestMessage](m.app, mark, protocol.EventTileRequest, nil)
	reply := protocol.TileResultMessage{Cmd: protocol.CmdTileResult, RequestID: request.RequestID, Success: taken}
	if !taken {
		reply.Refused = protocol.Ptr(protocol.TileRefusalNotShown)
	}
	m.app.Send(reply)
	if err := <-done; (err == nil) != taken {
		m.t.Fatalf("%s by %q = %v, want it taken: %t", name, session, err, taken)
	}
	return request.RequestID
}

// run has app run the command for the press, or for the person when press is empty, and says why it was refused.
func (m *inksWorld) run(app *testworld.Peer, press, name string, unprompted bool) string {
	m.t.Helper()
	id := uuid.NewString()
	message := protocol.RunModuleCommandMessage{Cmd: protocol.CmdRunModuleCommand, ProfileID: app.SelectedProfile(), Module: "inks", Command: name, RunID: id, RequestID: &id, Unprompted: &unprompted}
	if press != "" {
		message.TileRequestID = &press
	}
	ran := testworld.Request(app, message, protocol.EventRunModuleCommandResult, func(e protocol.RunModuleCommandResultEvent) bool { return protocol.Deref(e.RequestID) == id })
	received := callsOf(m.t, m.calls, id)
	if (received == 1) != ran.Success {
		m.t.Fatalf("%s for the press %q: success %t, and the program received it %d times", name, press, ran.Success, received)
	}
	return protocol.Deref(ran.Error)
}

func (m *inksWorld) write(app *testworld.Peer, press, name string, value any) string {
	m.t.Helper()
	id := uuid.NewString()
	message := protocol.ChangeModuleDataMessage{Cmd: protocol.CmdChangeModuleData, ProfileID: app.SelectedProfile(), Module: "inks", Path: []string{name, "k"}, Value: value, RequestID: &id}
	if press != "" {
		message.TileRequestID = &press
	}
	return protocol.Deref(testworld.Request(app, message, protocol.EventChangeModuleDataResult, func(e protocol.ChangeModuleDataResultEvent) bool { return protocol.Deref(e.RequestID) == id }).Error)
}

func (m *inksWorld) kept(name string) any {
	m.t.Helper()
	return asPerson[protocol.ModuleDataResult](m.t, m.Client(), "module data get", command.ModuleDataGetArgs{Module: "inks", Path: json.RawMessage(fmt.Sprintf(`[%q,"k"]`, name))}).Value
}

func TestAnAgentsPressInAModulesScreenHasTheAgentsRightsAsItsDirectCommandsDo(t *testing.T) {
	m := newInksWorld(t)
	direct := func(name string, args any) string {
		if err := m.Client().RunCommand(name, "s1", args, &map[string]any{}); err != nil {
			_, message := docRefusal(err)
			return message
		}
		return ""
	}
	path := func(name string) json.RawMessage { return json.RawMessage(fmt.Sprintf(`[%q,"k"]`, name)) }
	surface, tile := m.press("surface press", "s1", true), m.press("tile press", "s2", true)

	for _, names := range []struct {
		name          string
		agent, person bool
	}{{"persons", false, true}, {"agents", true, false}, {"shared", true, true}} {
		name := names.name
		ways := map[string]struct {
			allowed          bool
			run, put, remove func() string
		}{
			"directly": {names.agent,
				func() string { return direct("module run", command.ModuleRunArgs{Module: "inks", Command: name}) },
				func() string {
					return direct("module data put", command.ModuleDataPutArgs{Module: "inks", Path: path(name), Value: "1"})
				},
				func() string {
					return direct("module data remove", command.ModuleDataRemoveArgs{Module: "inks", Path: path(name)})
				}},
		}
		for way, press := range map[string]string{"by surface press": surface, "by tile press": tile, "as the person": ""} {
			allowed := names.agent
			if press == "" {
				allowed = names.person
			}
			ways[way] = struct {
				allowed          bool
				run, put, remove func() string
			}{allowed,
				func() string { return m.run(m.app, press, name, false) },
				func() string { return m.write(m.app, press, name, 1) },
				func() string { return m.write(m.app, press, name, nil) }}
		}
		for way, by := range ways {
			if refused := by.run(); (refused == "") != by.allowed {
				t.Errorf("command %s %s: refusal %q, want it allowed: %t", name, way, refused, by.allowed)
			}
			if refused := by.put(); (refused == "") != by.allowed || (m.kept(name) != nil) != by.allowed {
				t.Errorf("putting %s %s: refusal %q and kept %v, want it allowed: %t", name, way, refused, m.kept(name), by.allowed)
			}
			writer := ""
			if !names.person {
				writer = surface
			}
			if refused := m.write(m.app, writer, name, 2); refused != "" {
				t.Fatal(refused)
			}
			if refused := by.remove(); (refused == "") != by.allowed || (m.kept(name) == nil) != by.allowed {
				t.Errorf("removing %s %s: refusal %q and kept %v, want it allowed: %t", name, way, refused, m.kept(name), by.allowed)
			}
			if refused := m.write(m.app, writer, name, nil); refused != "" {
				t.Fatal(refused)
			}
		}
	}

	if refused := m.run(m.app, surface, "look", true); refused != "" {
		t.Errorf("an agent's read after its press ended was refused: %s", refused)
	}
	if refused := m.run(m.app, surface, "agents", true); !strings.Contains(refused, "only from a press or key") {
		t.Errorf("an agent's act after its press ended = %q, want it refused as a person's is", refused)
	}
}

func TestAPressWhoseAgentTheHomeCannotNameGivesNobodysRights(t *testing.T) {
	m := newInksWorld(t)
	refuses := func(app *testworld.Peer, press, why string) {
		t.Helper()
		for _, name := range []string{"persons", "agents", "shared"} {
			if refused := m.run(app, press, name, false); refused == "" {
				t.Errorf("%s: command %s ran", why, name)
			}
			if refused := m.write(app, press, name, 1); refused == "" {
				t.Errorf("%s: %s was written", why, name)
			}
		}
	}
	press := m.press("surface press", "s1", true)
	refuses(m.app, "app-made-up", "a press that nobody sent")
	refuses(m.app, m.press("surface press", "s1", false), "a press that the app did not take")
	refuses(m.TrustedApp(), press, "a press that another app was given")

	nobodys := m.press("surface press", "", true)
	if refused := m.run(m.app, nobodys, "persons", false); refused == "" {
		t.Error("a press from no session ran what is the person's alone")
	}
	if refused := m.write(m.app, nobodys, "persons", 1); refused == "" {
		t.Error("a press from no session wrote what is the person's alone")
	}

	home, other := m.profile, createProfile(m.app, "Other").ID
	selectProfile(m.app, other)
	moved := uuid.NewString()
	ran := testworld.Request(m.app, protocol.RunModuleCommandMessage{Cmd: protocol.CmdRunModuleCommand, ProfileID: other, Module: "inks", Command: "agents", RunID: moved, RequestID: &moved, TileRequestID: &press},
		protocol.EventRunModuleCommandResult, func(e protocol.RunModuleCommandResultEvent) bool { return protocol.Deref(e.RequestID) == moved })
	if !strings.Contains(protocol.Deref(ran.Error), "another profile") {
		t.Errorf("a press sent in one profile and used in another = %q, want it refused for its profile", protocol.Deref(ran.Error))
	}

	m.app.Close()
	m.app = m.TrustedApp(home)
	refuses(m.app, press, "a press from before the app connected again")
}
