package daemon_test

import (
	"bytes"
	"encoding/json"
	"fmt"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"testing"

	"github.com/google/uuid"
	"github.com/victorarias/attn/internal/client"
	"github.com/victorarias/attn/internal/command"
	"github.com/victorarias/attn/internal/modules"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/surface"
	"github.com/victorarias/attn/internal/testworld"
)

// boardProgram prints the frame file a "frame" call names, then answers the call, and puts each
// other line attn sends it, a hello's answer or a refused op, into its data as heard/<n>.
const boardProgram = `#!/bin/sh
n=0
while IFS= read -r line; do
  case "$line" in
    '{"call"'*)
      id=$(printf '%s\n' "$line" | sed 's/.*"call":"\([^"]*\)".*/\1/')
      frame=$(printf '%s\n' "$line" | sed 's/.*"frame":"\([^"]*\)".*/\1/')
      cat "frames/$frame"
      printf '{"put":["played"],"value":"%s"}\n' "$id"
      printf '{"done":"%s","outcome":"ok"}\n' "$id" ;;
    *)
      n=$((n+1))
      printf '{"put":["heard","%s"],"value":%s}\n' "$n" "$line" ;;
  esac
done
`

const boardManifest = `name  = "board"
title = "Board"

[screen.ops]
surface = "ops"
place   = "tile"

[screen.whole]
surface = "whole"
place   = "tile"

[data.ops]
[data.whole]
[data.heard]
[data.played]

[program.board]
run   = ["./board"]
start = "always"

[command.frame]
effect  = "record"
by      = ["person"]
program = "board"
`

// newBoardModule applies a module whose program plays the frames given, each one line under its
// name, and starts the program.
func newBoardModule(t *testing.T, app *testworld.Peer, cli *client.Client, frames map[string]string) {
	t.Helper()
	folder := newModuleFolder(t, cli, "board")
	if err := os.Remove(filepath.Join(folder, "board.luau")); err != nil {
		t.Fatal(err)
	}
	files := map[string]string{"module.toml": boardManifest, "board": boardProgram}
	for name, frame := range frames {
		var line bytes.Buffer
		if err := json.Compact(&line, []byte(frame)); err != nil {
			t.Fatalf("frame %s: %v", name, err)
		}
		files["frames/"+name] = line.String() + "\n"
	}
	if err := os.MkdirAll(filepath.Join(folder, "frames"), 0o755); err != nil {
		t.Fatal(err)
	}
	writeModuleFiles(t, folder, files)
	if err := os.Chmod(filepath.Join(folder, "board"), 0o755); err != nil {
		t.Fatal(err)
	}
	mark := len(app.Log())
	runModule[protocol.ModuleApplyResult](t, cli, "module apply", command.ModuleApplyArgs{Module: "board"})
	awaitModuleSource(app, mark, "board", 1)
	asPerson[protocol.ModuleProgramsResult](t, cli, "module start", command.ModuleStartArgs{Module: "board", Program: "board"})
}

// play runs the frame named and returns once the app holds it: the program puts the run's id
// into played after the frame, and the home sends a program's changes in the order it wrote them.
func play(t *testing.T, app *testworld.Peer, cli *client.Client, frame string) {
	t.Helper()
	mark, run := len(app.Log()), uuid.NewString()
	ran := asPerson[protocol.ModuleCommandRunResult](t, cli, "module run", command.ModuleRunArgs{Module: "board", Command: "frame", Args: fmt.Sprintf(`{"frame": %q}`, frame), Run: run})
	if ran.Outcome != protocol.ModuleCommandOutcomeOk {
		t.Fatalf("frame %s ran %+v, want ok", frame, ran)
	}
	testworld.AwaitSince(app, mark, protocol.EventModuleDataChanged, func(m protocol.ModuleDataChangedEvent) bool {
		return m.Module == "board" && len(m.Changes) == 1 && strings.Join(m.Changes[0].Path, "/") == "played" && m.Changes[0].Value == run
	})
}

// awaitHeard returns once the app holds the program's nth line heard from attn.
func awaitHeard(app *testworld.Peer, n int) {
	app.T.Helper()
	testworld.AwaitSince(app, 0, protocol.EventModuleDataChanged, func(m protocol.ModuleDataChangedEvent) bool {
		return m.Module == "board" && len(m.Changes) == 1 && strings.Join(m.Changes[0].Path, "/") == fmt.Sprintf("heard/%d", n)
	})
}

// dataEvents is each module_data_changed event of the board module the app received since mark.
func dataEvents(t *testing.T, app *testworld.Peer, mark int) []protocol.ModuleDataChangedEvent {
	t.Helper()
	var events []protocol.ModuleDataChangedEvent
	for _, raw := range app.Log()[mark:] {
		var event protocol.ModuleDataChangedEvent
		if json.Unmarshal(raw, &event) == nil && event.Event == protocol.EventModuleDataChanged && event.Module == "board" && event.Changes[0].Path[0] != "played" {
			events = append(events, event)
		}
	}
	return events
}

// held is the board module's data as the app holds it, from every change it received.
func held(t *testing.T, app *testworld.Peer) modules.Tree {
	t.Helper()
	tree := modules.Tree{}
	for _, event := range dataEvents(t, app, 0) {
		for _, change := range event.Changes {
			tree.Apply(modules.Change{Path: change.Path, Value: change.Value})
		}
	}
	return tree
}

// drawn is the surface under data as the app would draw it: each node under its parent, in
// order, with its kind and props.
func drawn(tree modules.Tree, data string) []string {
	nodes, _ := tree.Get([]string{data, "nodes"})
	s := surface.Load(nodes)
	var lines []string
	var walk func(parent, indent string)
	walk = func(parent, indent string) {
		for _, id := range s.Children(parent) {
			node, _ := s.Node(id)
			props, _ := json.Marshal(node.Props)
			lines = append(lines, fmt.Sprintf("%s%s %s %s", indent, id, node.Kind, props))
			walk(id, indent+"  ")
		}
	}
	walk(surface.Root, "")
	return lines
}

func programHeard(tree modules.Tree) []map[string]any {
	all, _ := tree.Get([]string{"heard"})
	byN, _ := all.(map[string]any)
	var out []map[string]any
	for n := 1; n <= len(byN); n++ {
		line, _ := byN[fmt.Sprint(n)].(map[string]any)
		out = append(out, line)
	}
	return out
}

func TestAProgramsOpsReachTheAppAsTheSameSurfaceAsOneSentWhole(t *testing.T) {
	w := newWorld(t)
	app, cli := w.App(), w.Client()
	placeSessions(t, w, app, cli, "s1")
	setSetting(t, app, "modules_enabled", "true")
	setSetting(t, app, "surfaces_enabled", "true")
	newBoardModule(t, app, cli, map[string]string{
		"build": `{"surface": "ops", "ops": [
			["add", "main", null, null, {"id": "main", "k": "row"}],
			["add", "todo", "main", null, {"id": "todo", "k": "col", "p": {"head": "Todo", "drop": "move"}, "c": [
				{"id": "c1", "k": "card", "p": {"drag": true}, "c": [{"id": "c1.t", "k": "text", "p": {"text": "Write the changelog"}}]},
				{"id": "c2", "k": "card", "p": {"drag": true}, "c": [{"id": "c2.t", "k": "text", "p": {"text": "Fix the flaky test"}}]}]}],
			["add", "doing", "main", null, {"id": "doing", "k": "col", "p": {"head": "Doing", "drop": "move"}}],
			["add", "c3", "todo", "c1", {"id": "c3", "k": "card", "c": [{"id": "c3.t", "k": "text", "p": {"text": "Audit"}}]}]]}`,
		"change": `{"surface": "ops", "ops": [
			["set", "c1.t", {"tone": "muted"}],
			["text", "c1.t", "append", " for 1.4"],
			["move", "c2", "doing", null],
			["add", "c2.due", "c2", null, {"id": "c2.due", "k": "date", "p": {"value": "2027-03-01", "tone": "error"}}],
			["set", "todo", {"drop": null}],
			["del", "c3"]]}`,
		"whole": `{"surface": "whole", "nodes": [
			{"id": "main", "k": "row", "c": [
				{"id": "todo", "k": "col", "p": {"head": "Todo"}, "c": [
					{"id": "c1", "k": "card", "p": {"drag": true}, "c": [{"id": "c1.t", "k": "text", "p": {"text": "Write the changelog for 1.4", "tone": "muted"}}]}]},
				{"id": "doing", "k": "col", "p": {"head": "Doing", "drop": "move"}, "c": [
					{"id": "c2", "k": "card", "p": {"drag": true}, "c": [
						{"id": "c2.t", "k": "text", "p": {"text": "Fix the flaky test"}},
						{"id": "c2.due", "k": "date", "p": {"value": "2027-03-01", "tone": "error"}}]}]}]}]}`,
	})

	play(t, app, cli, "build")
	if got := drawn(held(t, app), "ops"); len(got) < 5 || !slices.Equal(got[:5], []string{
		`main row null`,
		`  todo col {"drop":"move","head":"Todo"}`,
		`    c3 card null`,
		`      c3.t text {"text":"Audit"}`,
		`    c1 card {"drag":true}`,
	}) {
		t.Fatalf("after the first frame the app draws\n%s\nwant c3 added before c1 in Todo", strings.Join(got, "\n"))
	}
	play(t, app, cli, "change")
	play(t, app, cli, "whole")
	tree := held(t, app)
	ops, whole := drawn(tree, "ops"), drawn(tree, "whole")
	if !slices.Equal(ops, whole) {
		t.Fatalf("the surface built by ops draws\n%s\nand the surface sent whole draws\n%s", strings.Join(ops, "\n"), strings.Join(whole, "\n"))
	}
	if len(programHeard(tree)) != 0 {
		t.Fatalf("the program heard %v, want no refusal", programHeard(tree))
	}
	if code, message := refusedModule(t, cli, "module data put", command.ModuleDataPutArgs{Module: "board", Path: "ops/nodes/x", Value: `{"k": "gauge"}`}); code != "not_allowed" || !strings.Contains(message, "surface") {
		t.Fatalf("a plain put into a surface = %s %q, want not_allowed naming the surface", code, message)
	}
}

func TestAnOpWithAnUnknownKindIsRefusedWithItsIndexAndTheRestOfTheFrameApplies(t *testing.T) {
	w := newWorld(t)
	app, cli := w.App(), w.Client()
	placeSessions(t, w, app, cli, "s1")
	setSetting(t, app, "modules_enabled", "true")
	newBoardModule(t, app, cli, map[string]string{
		"hello": `{"hello": 1}`,
		"mixed": `{"surface": "ops", "ops": [
			["add", "a", null, null, {"id": "a", "k": "text", "p": {"text": "first"}}],
			["add", "g", null, null, {"id": "g", "k": "gauge"}],
			["add", "b", null, null, {"id": "b", "k": "text", "p": {"text": "third"}}]]}`,
	})
	play(t, app, cli, "hello")
	play(t, app, cli, "mixed")
	awaitHeard(app, 2)
	if said := programHeard(held(t, app)); len(said) != 2 || fmt.Sprint(said[0]["kinds"]) != "[]" || !strings.Contains(fmt.Sprint(said[1]["refused"]), "surfaces_enabled") {
		t.Fatalf("with surfaces off the program heard %v, want a hello with no kinds and its frame refused naming surfaces_enabled", said)
	}

	setSetting(t, app, "surfaces_enabled", "true")
	play(t, app, cli, "hello")
	play(t, app, cli, "mixed")
	awaitHeard(app, 4)
	tree := held(t, app)
	said := programHeard(tree)
	if len(said) != 4 || !slices.Contains(anyStrings(said[2]["kinds"]), "card") {
		t.Fatalf("with surfaces on the program heard %v, want a hello listing the kinds, then one refusal", said)
	}
	refused, _ := said[3]["refused"].(map[string]any)
	if refused["surface"] != "ops" || fmt.Sprint(refused["op"]) != "1" || !strings.Contains(fmt.Sprint(refused["reason"]), `"gauge" is not a kind attn draws`) || !strings.Contains(fmt.Sprint(refused["reason"]), "card") {
		t.Fatalf("the program heard %v, want op 1 of ops refused naming gauge and the kinds attn draws", said[3])
	}
	if got := drawn(tree, "ops"); !slices.Equal(got, []string{`a text {"text":"first"}`, `b text {"text":"third"}`}) {
		t.Fatalf("the app draws %v, want the two ops around the refused one", got)
	}
}

func anyStrings(v any) []string {
	list, _ := v.([]any)
	var out []string
	for _, item := range list {
		out = append(out, fmt.Sprint(item))
	}
	return out
}

func TestAFrameReachesTheAppAsOneEventAndOpsThatBreakTheTreeAreRefused(t *testing.T) {
	w := newWorld(t)
	app, cli := w.App(), w.Client()
	placeSessions(t, w, app, cli, "s1")
	setSetting(t, app, "modules_enabled", "true")
	setSetting(t, app, "surfaces_enabled", "true")
	newBoardModule(t, app, cli, map[string]string{
		"build": `{"surface": "ops", "ops": [
			["add", "todo", null, null, {"id": "todo", "k": "col", "c": [
				{"id": "c1", "k": "card", "c": [{"id": "c1.t", "k": "text", "p": {"text": "one"}}, {"id": "c1.due", "k": "date", "p": {"value": "2027-03-01"}}]},
				{"id": "c2", "k": "card", "c": [{"id": "c2.t", "k": "text", "p": {"text": "two"}}]}]}],
			["add", "doing", null, null, {"id": "doing", "k": "col"}]]}`,
		"move-and-delete": `{"surface": "ops", "ops": [["move", "c2", "doing", null], ["del", "c1"]]}`,
		"break": `{"surface": "ops", "ops": [
			["move", "doing", "c2", null],
			["add", "c2.t", "c2", null, {"id": "c2.t", "k": "text", "p": {"text": "other"}}],
			["add", "c2.t", "c2", null, {"id": "c2.t", "k": "text", "p": {"text": "two"}}],
			["add", "x/y", null, null, {"id": "x/y", "k": "text", "p": {"text": "slash"}}],
			["add", "z", "nowhere", null, {"id": "z", "k": "text", "p": {"text": "lost"}}]]}`,
	})
	play(t, app, cli, "build")

	mark := len(app.Log())
	play(t, app, cli, "move-and-delete")
	events := dataEvents(t, app, mark)
	if len(events) != 1 {
		t.Fatalf("one frame that moves a card and deletes another reached the app as %d events, want one", len(events))
	}
	var paths []string
	for _, change := range events[0].Changes {
		paths = append(paths, strings.Join(change.Path, "/"))
	}
	slices.Sort(paths)
	if want := []string{"ops/nodes/c1", "ops/nodes/c1.due", "ops/nodes/c1.t", "ops/nodes/c2/at", "ops/nodes/c2/parent"}; !slices.Equal(paths, want) {
		t.Fatalf("the frame's event changed %v, want %v: the move's parent and position and the deleted card's whole subtree", paths, want)
	}

	play(t, app, cli, "break")
	awaitHeard(app, 4)
	tree := held(t, app)
	var reasons []string
	for _, line := range programHeard(tree) {
		refused, _ := line["refused"].(map[string]any)
		reasons = append(reasons, fmt.Sprintf("%v: %v", refused["op"], refused["reason"]))
	}
	want := []string{
		"0: move doing: c2 is doing itself or under it",
		"1: add c2.t: node c2.t exists with other content",
		"3: add: node id \"x/y\" holds /",
		"4: add z: no node nowhere",
	}
	if !slices.Equal(reasons, want) {
		t.Fatalf("the program heard\n%s\nwant\n%s", strings.Join(reasons, "\n"), strings.Join(want, "\n"))
	}
	if got := drawn(tree, "ops"); !slices.Equal(got, []string{`todo col null`, `doing col null`, `  c2 card null`, `    c2.t text {"text":"two"}`}) {
		t.Fatalf("after the refused ops the app draws %v, want the tree as it was", got)
	}
}
