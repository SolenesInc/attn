package daemon_test

import (
	"encoding/json"
	"fmt"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/command"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func tasksModuleFiles(t *testing.T) map[string]string {
	t.Helper()
	files := map[string]string{}
	for _, name := range []string{"module.toml", "tasks.luau"} {
		content, err := os.ReadFile(filepath.Join("..", "modules", "testdata", "tasks", name))
		if err != nil {
			t.Fatal(err)
		}
		files[name] = string(content)
	}
	return files
}

func TestModulesLetAScreenChangeItsModulesDataAsThePerson(t *testing.T) {
	requireModuleChecker(t)
	w := newWorld(t)
	app, cli := w.App(), w.Client()
	placeSessions(t, w, app, cli, "s1")
	setSetting(t, app, "modules_enabled", "true")
	folder := newModuleFolder(t, cli, "tasks")
	writeModuleFiles(t, folder, tasksModuleFiles(t))
	mark := len(app.Log())
	if applied := runModule[protocol.ModuleApplyResult](t, cli, "module apply", command.ModuleApplyArgs{Module: "tasks"}); !applied.Applied {
		t.Fatalf("apply = %+v, want the tasks module applied", applied)
	}
	profile := awaitModuleSource(app, mark, "tasks", 1).ProfileID
	change := func(path []string, value any) (protocol.ChangeModuleDataResultEvent, protocol.ModuleDataChangedEvent) {
		t.Helper()
		mark := len(app.Log())
		id := strings.Join(path, "/")
		app.Send(protocol.ChangeModuleDataMessage{Cmd: protocol.CmdChangeModuleData, ProfileID: profile, Module: "tasks", Path: path, Value: value, RequestID: &id})
		result := testworld.AwaitSince(app, mark, protocol.EventChangeModuleDataResult, func(m protocol.ChangeModuleDataResultEvent) bool {
			return protocol.Deref(m.RequestID) == id
		})
		if !result.Success {
			return result, protocol.ModuleDataChangedEvent{}
		}
		return result, testworld.AwaitSince(app, mark, protocol.EventModuleDataChanged, func(m protocol.ModuleDataChangedEvent) bool {
			return m.Module == "tasks" && len(m.Changes) == 1 && strings.Join(m.Changes[0].Path, "/") == id
		})
	}

	if done, heard := change([]string{"done", "water"}, map[string]any{"at": "2026-12-20T09:05:00Z"}); !done.Success || done.Result == nil || !done.Result.Changed || fmt.Sprint(heard.Changes[0].Value) != "map[at:2026-12-20T09:05:00Z]" {
		t.Fatalf("the person completing a task from a screen, where done's allow names only the person = %+v (%s), heard %+v; want it changed and sent", done, protocol.Deref(done.Error), heard)
	}
	if undone, heard := change([]string{"done", "water"}, nil); !undone.Success || undone.Result == nil || !undone.Result.Changed || heard.Changes[0].Value != nil {
		t.Fatalf("the person removing what a screen put = %+v (%s), heard %+v; want it removed and sent", undone, protocol.Deref(undone.Error), heard)
	}
	if refused, _ := change([]string{"later", "water"}, true); refused.Success || !strings.Contains(protocol.Deref(refused.Error), "declares no data") {
		t.Fatalf("a screen writing data its module does not declare = %+v, want refused naming it", refused)
	}

	shown := runModule[protocol.ModuleShowResult](t, cli, "module show", command.ModuleShowArgs{Module: "tasks"})
	if len(shown.Data) != 2 || shown.Data[0].Name != "done" || !shown.Data[0].Saved || !slices.Equal(shown.Data[0].Allow, []protocol.ModuleCaller{protocol.ModuleCallerPerson}) ||
		shown.Data[1].Name != "todo" || !shown.Data[1].Saved || !slices.Equal(shown.Data[1].Allow, []protocol.ModuleCaller{protocol.ModuleCallerPerson, protocol.ModuleCallerAgent}) {
		t.Fatalf("module show tasks data = %+v, want done(saved, person) and todo(saved, person+agent)", shown.Data)
	}

	for _, rawPath := range []string{`["todo","-100123"]`, `["todo","a.b/c"]`} {
		asPerson[protocol.ModuleDataChangeResult](t, cli, "module data put", command.ModuleDataPutArgs{
			Module: "tasks", Path: json.RawMessage(rawPath), Value: `{"title":"check"}`,
		})
		got := asPerson[protocol.ModuleDataResult](t, cli, "module data get", command.ModuleDataGetArgs{
			Module: "tasks", Path: json.RawMessage(rawPath),
		})
		if fmt.Sprint(got.Value) != "map[title:check]" {
			t.Fatalf("get %s = %v, want map[title:check]", rawPath, got.Value)
		}
		asPerson[protocol.ModuleDataChangeResult](t, cli, "module data remove", command.ModuleDataRemoveArgs{
			Module: "tasks", Path: json.RawMessage(rawPath),
		})
		after := asPerson[protocol.ModuleDataResult](t, cli, "module data get", command.ModuleDataGetArgs{
			Module: "tasks", Path: json.RawMessage(rawPath),
		})
		if after.Value != nil {
			t.Fatalf("get %s after remove = %v, want nil", rawPath, after.Value)
		}
	}

	for _, bad := range []string{`"todo/milk"`, `[]`, `["todo",""]`, `["todo",1]`} {
		if code, _ := refusedModule(t, cli, "module data get", command.ModuleDataGetArgs{Module: "tasks", Path: json.RawMessage(bad)}); code != "bad_path" {
			t.Errorf("module data get with bad path %s = %q, want bad_path", bad, code)
		}
		if code, _ := refusedModule(t, cli, "module data put", command.ModuleDataPutArgs{Module: "tasks", Path: json.RawMessage(bad), Value: `1`}); code != "bad_path" {
			t.Errorf("module data put with bad path %s = %q, want bad_path", bad, code)
		}
		if code, _ := refusedModule(t, cli, "module data remove", command.ModuleDataRemoveArgs{Module: "tasks", Path: json.RawMessage(bad)}); code != "bad_path" {
			t.Errorf("module data remove with bad path %s = %q, want bad_path", bad, code)
		}
	}
}

func TestModulesTellAnAppWhichDataItKeepsAndTheHomeHoldsNoneOfIt(t *testing.T) {
	requireModuleChecker(t)
	w := newWorld(t)
	app, cli := w.App(), w.Client()
	placeSessions(t, w, app, cli, "s1")
	setSetting(t, app, "phone_access_enabled", "true")
	setSetting(t, app, "modules_enabled", "true")
	files := tasksModuleFiles(t)
	files["module.toml"] += "\n[data.filter]\nin = \"window\"\n\n[data.folded]\nin = \"machine\"\n"
	writeModuleFiles(t, newModuleFolder(t, cli, "tasks"), files)
	mark := len(app.Log())
	runModule[protocol.ModuleApplyResult](t, cli, "module apply", command.ModuleApplyArgs{Module: "tasks"})
	applied := awaitModuleSource(app, mark, "tasks", 1)
	want := []protocol.ModuleLocalData{{Name: "filter", In: protocol.ModuleDataInWindow}, {Name: "folded", In: protocol.ModuleDataInMachine}}
	if !slices.Equal(applied.LocalData, want) {
		t.Fatalf("the applied module names the data the app keeps as %+v, want %+v", applied.LocalData, want)
	}

	for _, kept := range want {
		id, path := kept.Name, []string{kept.Name, "k"}
		written := testworld.Request(app, protocol.ChangeModuleDataMessage{Cmd: protocol.CmdChangeModuleData, ProfileID: applied.ProfileID, Module: "tasks", Path: path, Value: "v", RequestID: &id},
			protocol.EventChangeModuleDataResult, func(m protocol.ChangeModuleDataResultEvent) bool { return protocol.Deref(m.RequestID) == id })
		reason := fmt.Sprintf("keeps its data %q in the app (in = %q)", kept.Name, kept.In)
		if written.Success || !strings.Contains(protocol.Deref(written.Error), reason) {
			t.Errorf("a screen's write of %s to the home = %+v (%s), want it refused: %s", kept.Name, written, protocol.Deref(written.Error), reason)
		}
		raw, _ := json.Marshal(path)
		for name, args := range map[string]any{
			"module data get":    command.ModuleDataGetArgs{Module: "tasks", Path: raw},
			"module data put":    command.ModuleDataPutArgs{Module: "tasks", Path: raw, Value: "1"},
			"module data remove": command.ModuleDataRemoveArgs{Module: "tasks", Path: raw},
		} {
			if code, message := refusedModule(t, cli, name, args); code != "not_allowed" || !strings.Contains(message, reason) {
				t.Errorf("%s %s = %s %q, want not_allowed: %s", name, raw, code, message, reason)
			}
		}
	}
	shown := map[string]string{}
	for _, data := range runModule[protocol.ModuleShowResult](t, cli, "module show", command.ModuleShowArgs{Module: "tasks"}).Data {
		shown[data.Name] = string(protocol.Deref(data.In))
	}
	if fmt.Sprint(shown) != "map[done: filter:window folded:machine todo:]" {
		t.Errorf("module show says the data lives %v, want filter in the window, folded on the machine and the rest at the home", shown)
	}

	fresh := w.App()
	if loaded := awaitLoadedModule(fresh, 0, "tasks", 1); !slices.Equal(loaded.LocalData, want) {
		t.Errorf("an app connecting now is told %+v, want %+v", loaded.LocalData, want)
	}
	phone := connectPhone(t, w, "phone-a", applied.ProfileID)
	phone.welcomed()
	for _, module := range phone.moduleSources() {
		if module.Name == "tasks" && fmt.Sprint(module.LocalData) != fmt.Sprint(want) {
			t.Errorf("the phone is told %+v, want %+v", module.LocalData, want)
		}
	}
}

func TestModulesCannotTakeTheNameOfAttnsOwnData(t *testing.T) {
	w := newWorld(t)
	app, cli := w.App(), w.Client()
	placeSessions(t, w, app, cli, "s1")
	setSetting(t, app, "modules_enabled", "true")
	if code, message := refusedModule(t, cli, "module new", command.ModuleNewArgs{Module: "attn"}); code != "bad_name" || !strings.Contains(message, "attn's own data") {
		t.Fatalf("module new attn = %s %q, want bad_name saying screens read attn's own data there", code, message)
	}
}

func TestModulesKeepWhatAScreenWritesAfterTheHomeRestarts(t *testing.T) {
	requireModuleChecker(t)
	w := newWorld(t)
	app, cli := w.App(), w.Client()
	placeSessions(t, w, app, cli, "s1")
	setSetting(t, app, "modules_enabled", "true")
	folder := newModuleFolder(t, cli, "tasks")
	writeModuleFiles(t, folder, tasksModuleFiles(t))
	mark := len(app.Log())
	if applied := runModule[protocol.ModuleApplyResult](t, cli, "module apply", command.ModuleApplyArgs{Module: "tasks"}); !applied.Applied {
		t.Fatalf("apply = %+v, want the tasks module applied", applied)
	}
	profile := awaitModuleSource(app, mark, "tasks", 1).ProfileID
	kept := map[string]any{"title": "on my way", "refused": "program telegram of tasks, which runs command reply, is not running"}
	id := "kept-reply"
	written := testworld.Request(app, protocol.ChangeModuleDataMessage{Cmd: protocol.CmdChangeModuleData, ProfileID: profile, Module: "tasks", Path: []string{"todo", "reply"}, Value: kept, RequestID: &id},
		protocol.EventChangeModuleDataResult, func(m protocol.ChangeModuleDataResultEvent) bool { return protocol.Deref(m.RequestID) == id })
	if !written.Success {
		t.Fatalf("a screen keeping a refused reply in saved data = %+v (%s), want it written", written, protocol.Deref(written.Error))
	}

	w.restart()
	got := asPerson[protocol.ModuleDataResult](t, cli, "module data get", command.ModuleDataGetArgs{Module: "tasks", Path: json.RawMessage(`["todo","reply"]`)})
	if fmt.Sprint(got.Value) != fmt.Sprint(kept) {
		t.Fatalf("after the home restarted, module data get tasks [\"todo\",\"reply\"] = %v, want what the screen kept: %v", got.Value, kept)
	}
}
