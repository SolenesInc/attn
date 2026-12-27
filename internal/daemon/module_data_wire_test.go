package daemon_test

import (
	"encoding/json"
	"fmt"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/client"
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
	runFolder(t, cli, "tasks")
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

	profile = createProfile(app, "Other").ID
	if refused, _ := change([]string{"done", "milk"}, true); refused.Success || protocol.Deref(refused.Error) == "" {
		t.Fatalf("a screen writing to a profile that its app does not show = %+v, want its request refused", refused)
	}
}

func TestModulesTellAnAppWhichDataItKeepsAndTheHomeHoldsNoneOfIt(t *testing.T) {
	requireModuleChecker(t)
	w := newWorld(t)
	app, cli := w.App(), w.Client()
	placeSessions(t, w, app, cli, "s1")
	setSetting(t, app, "modules_enabled", "true")
	files := tasksModuleFiles(t)
	files["module.toml"] += "\n[data.filter]\nin = \"window\"\n\n[data.folded]\nin = \"machine\"\n"
	writeModuleFiles(t, newModuleFolder(t, cli, "tasks"), files)
	mark := len(app.Log())
	runFolder(t, cli, "tasks")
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
	runFolder(t, cli, "tasks")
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

const journalManifest = "name  = \"journal\"\ntitle = \"Journal test\"\n\n[data.draft]\n\n[data.permanent]\nsaved = true\n"

var journalSavingDrafts = strings.Replace(journalManifest, "[data.draft]\n", "[data.draft]\nsaved = true\n", 1)

func pushFilesOfModule(t *testing.T, w *world, cli *client.Client, copyName string, files map[string]string) string {
	t.Helper()
	folder := w.Path("copies", copyName)
	writeModuleFiles(t, folder, files)
	pushModule(t, cli, folder)
	return folder
}

func putModuleValue(t *testing.T, cli *client.Client, module, name string, value any) bool {
	t.Helper()
	path, _ := json.Marshal([]string{name})
	encoded, _ := json.Marshal(value)
	return asPerson[protocol.ModuleDataChangeResult](t, cli, "module data put", command.ModuleDataPutArgs{Module: module, Path: path, Value: string(encoded)}).Changed
}

func wantModuleValue(t *testing.T, cli *client.Client, when, module, name string, want any) {
	t.Helper()
	path, _ := json.Marshal([]string{name})
	got := asPerson[protocol.ModuleDataResult](t, cli, "module data get", command.ModuleDataGetArgs{Module: module, Path: path})
	if fmt.Sprint(got.Value) != fmt.Sprint(want) {
		t.Fatalf("%s, %s of %s = %v, want %v", when, name, module, got.Value, want)
	}
}

// keepModuleFileFromBeingWritten puts a folder where the home saves a name of a module's data, as a full or
// read-only disk would refuse the write also when the test runs as root. The returned function puts back what was there.
func keepModuleFileFromBeingWritten(t *testing.T, cli *client.Client, module, name string) (allow func()) {
	t.Helper()
	path := filepath.Join(filepath.Dir(moduleFolder(t, cli, module)), ".data", module, name+".json")
	aside := filepath.Join(t.TempDir(), "aside")
	had := os.Rename(path, aside) == nil
	if err := os.MkdirAll(filepath.Join(path, "in-the-way"), 0o755); err != nil {
		t.Fatal(err)
	}
	return func() {
		t.Helper()
		if err := os.RemoveAll(path); err != nil {
			t.Fatal(err)
		}
		if had {
			if err := os.Rename(aside, path); err != nil {
				t.Fatal(err)
			}
		}
	}
}

func TestAModuleValueIsKeptWhenAVersionStartsSavingItsName(t *testing.T) {
	w := newWorld(t)
	w.closeWatchWindows()
	app, cli := w.App(), w.Client()
	placeSessions(t, w, app, cli, "s1")
	setSetting(t, app, "modules_enabled", "true")
	pushFilesOfModule(t, w, cli, "first", map[string]string{"module.toml": journalManifest})
	putModuleValue(t, cli, "journal", "permanent", 7)
	putModuleValue(t, cli, "journal", "draft", 11)

	second := w.Path("copies", "second")
	writeModuleFiles(t, second, map[string]string{"module.toml": journalSavingDrafts})
	allow := keepModuleFileFromBeingWritten(t, cli, "journal", "draft")
	code, message := refusedModule(t, cli, "module push", command.ModulePushArgs{Folder: second})
	if code != "not_saved" || !strings.HasPrefix(message, "Could not save \"draft\" in Journal test. ") || !strings.HasSuffix(message, ". The running version stays.") {
		t.Fatalf("a push of a version whose newly saved name cannot be written = %s %q, want not_saved naming draft and saying the running version stays", code, message)
	}
	if shown := shownModule(t, cli, "journal"); shown.Running != 1 {
		t.Fatalf("after the refused push version %d runs, want 1", shown.Running)
	}
	wantModuleValue(t, cli, "after the refused push", "journal", "draft", 11)
	wantModuleValue(t, cli, "after the refused push", "journal", "permanent", 7)

	folder := moduleFolder(t, cli, "journal")
	mark := len(app.Log())
	writeModuleFiles(t, folder, map[string]string{"module.toml": journalSavingDrafts})
	problem := awaitModuleFolder(app, mark, "journal", hasProblems).Problems[0].Text
	if !strings.HasPrefix(problem, "Could not save \"draft\" in Journal test. ") || !strings.HasSuffix(problem, ". The running version stays.") {
		t.Fatalf("the problem of a folder whose newly saved name cannot be written = %q, want it to name draft and say the running version stays", problem)
	}
	if shown := shownModule(t, cli, "journal"); shown.Running != 1 {
		t.Fatalf("after the folder's refused version %d runs, want 1", shown.Running)
	}
	mark = len(app.Log())
	writeModuleFiles(t, folder, map[string]string{"module.toml": journalManifest})
	awaitModuleFolder(app, mark, "journal", hasNoProblem)
	allow()

	if pushed := pushModule(t, cli, second); !pushed.Ran {
		t.Fatalf("the same push once the file can be written = %s, want it to run", jsonOf(t, pushed))
	}
	if putModuleValue(t, cli, "journal", "draft", 11) {
		t.Fatal("a put of the value that draft holds says that it changed")
	}
	w.restart()
	wantModuleValue(t, cli, "after a restart", "journal", "draft", 11)
	wantModuleValue(t, cli, "after a restart", "journal", "permanent", 7)

	placeSessions(t, w, w.App(), cli, "s1")
	asPerson[protocol.ModuleUndoResult](t, cli, "module undo", command.ModuleUndoArgs{Module: "journal"})
	putModuleValue(t, cli, "journal", "draft", 12)
	allow = keepModuleFileFromBeingWritten(t, cli, "journal", "draft")
	backToSecond := command.ModuleUndoArgs{Module: "journal", To: protocol.Ptr(int64(2))}
	if code, message := refusedModule(t, cli, "module undo", backToSecond); code != "not_saved" || !strings.HasSuffix(message, ". The running version stays.") {
		t.Fatalf("an undo to a version whose newly saved name cannot be written = %s %q, want not_saved saying the running version stays", code, message)
	}
	if shown := shownModule(t, cli, "journal"); shown.Running != 1 {
		t.Fatalf("after the refused undo version %d runs, want 1", shown.Running)
	}
	allow()
	asPerson[protocol.ModuleUndoResult](t, cli, "module undo", backToSecond)
	w.restart()
	wantModuleValue(t, cli, "after undos to a version that does not save draft, a put and back", "journal", "draft", 12)
}

func TestAModuleValueThatCannotBeSavedIsRefusedAndLeavesTheOneBefore(t *testing.T) {
	w := newWorld(t)
	app, cli := w.App(), w.Client()
	placeSessions(t, w, app, cli, "s1")
	setSetting(t, app, "modules_enabled", "true")
	mark := len(app.Log())
	pushFilesOfModule(t, w, cli, "journal", map[string]string{"module.toml": journalManifest})
	profile := awaitModuleSource(app, mark, "journal", 1).ProfileID
	path := json.RawMessage(`["permanent"]`)
	refused := func(what, holds, code, message string) {
		t.Helper()
		if code != "not_saved" || !strings.HasPrefix(message, "Could not save \"permanent\" in Journal test. ") || !strings.HasSuffix(message, ". "+holds) {
			t.Fatalf("%s that cannot be saved = %s %q, want not_saved naming permanent and saying %q", what, code, message, holds)
		}
	}
	asPersonRefused := func(name string, args any) (code, message string) {
		t.Helper()
		var out map[string]any
		return docRefusal(cli.RunCommand(name, "", args, &out))
	}

	allow := keepModuleFileFromBeingWritten(t, cli, "journal", "permanent")
	code, message := asPersonRefused("module data put", command.ModuleDataPutArgs{Module: "journal", Path: path, Value: "7"})
	refused("a first value", "It still has no value.", code, message)
	wantModuleValue(t, cli, "after a refused first value", "journal", "permanent", nil)
	allow()
	putModuleValue(t, cli, "journal", "permanent", 7)

	allow = keepModuleFileFromBeingWritten(t, cli, "journal", "permanent")
	code, message = asPersonRefused("module data put", command.ModuleDataPutArgs{Module: "journal", Path: path, Value: "8"})
	refused("a put", "The previous value is unchanged.", code, message)
	code, message = asPersonRefused("module data remove", command.ModuleDataRemoveArgs{Module: "journal", Path: path})
	refused("a removal", "The previous value is unchanged.", code, message)
	id := "press"
	pressed := testworld.Request(app, protocol.ChangeModuleDataMessage{Cmd: protocol.CmdChangeModuleData, ProfileID: profile, Module: "journal", Path: []string{"permanent"}, Value: 8, RequestID: &id},
		protocol.EventChangeModuleDataResult, func(m protocol.ChangeModuleDataResultEvent) bool { return protocol.Deref(m.RequestID) == id })
	if pressed.Success {
		t.Fatalf("a screen's write that cannot be saved = %+v, want it refused", pressed)
	}
	refused("a screen's write", "The previous value is unchanged.", "not_saved", protocol.Deref(pressed.Error))
	wantModuleValue(t, cli, "after refused writes", "journal", "permanent", 7)
	allow()

	w.restart()
	wantModuleValue(t, cli, "after refused writes and a restart", "journal", "permanent", 7)
	if !putModuleValue(t, cli, "journal", "permanent", 8) {
		t.Fatal("the put, sent again once the file can be written, changed nothing")
	}
	w.restart()
	wantModuleValue(t, cli, "after a saved put and a restart", "journal", "permanent", 8)
	asPerson[protocol.ModuleDataChangeResult](t, cli, "module data remove", command.ModuleDataRemoveArgs{Module: "journal", Path: path})
	w.restart()
	wantModuleValue(t, cli, "after a removal and a restart", "journal", "permanent", nil)
}

func TestAProgramsChangesToSeveralSavedNamesAreAllKeptOrNone(t *testing.T) {
	w := newWorld(t)
	app, cli := w.App(), w.Client()
	placeSessions(t, w, app, cli, "s1")
	setSetting(t, app, "modules_enabled", "true")
	folder := w.Path("copies", "ledger")
	writeModuleFiles(t, folder, map[string]string{
		"module.toml": "name  = \"ledger\"\ntitle = \"Ledger\"\n\n[data.a]\nsaved = true\n\n[data.b]\nsaved = true\n\n[data.c]\n\n[data.ran]\n\n[program.writer]\nrun  = [\"./writer\"]\nwhen = \"always\"\n",
		"writer":      "#!/bin/sh\nprintf '{\"changes\":[{\"put\":[\"c\"],\"value\":2},{\"put\":[\"a\"],\"value\":2},{\"remove\":[\"b\"]}]}\\n'\nprintf '{\"put\":[\"ran\"],\"value\":%s}\\n' $$\ncat >/dev/null\n",
	})
	if err := os.Chmod(filepath.Join(folder, "writer"), 0o755); err != nil {
		t.Fatal(err)
	}
	mark := len(app.Log())
	pushModule(t, cli, folder)
	awaitRan := func(mark int) {
		t.Helper()
		testworld.AwaitSince(app, mark, protocol.EventModuleDataChanged, func(m protocol.ModuleDataChangedEvent) bool {
			return m.Module == "ledger" && m.Changes[0].Path[0] == "ran"
		})
	}
	awaitRan(mark)
	asPerson[protocol.ModuleProgramsResult](t, cli, "module stop", command.ModuleStopArgs{Module: "ledger", Program: "writer"})
	for _, name := range []string{"a", "b", "c"} {
		putModuleValue(t, cli, "ledger", name, 1)
	}
	runWriter := func() (heard []protocol.ModuleDataChangedEvent) {
		t.Helper()
		mark := len(app.Log())
		asPerson[protocol.ModuleProgramsResult](t, cli, "module start", command.ModuleStartArgs{Module: "ledger", Program: "writer"})
		awaitRan(mark)
		for _, raw := range app.Log()[mark:] {
			var event protocol.ModuleDataChangedEvent
			if json.Unmarshal(raw, &event) == nil && event.Event == protocol.EventModuleDataChanged && event.Module == "ledger" && event.Changes[0].Path[0] != "ran" {
				heard = append(heard, event)
			}
		}
		asPerson[protocol.ModuleProgramsResult](t, cli, "module stop", command.ModuleStopArgs{Module: "ledger", Program: "writer"})
		return heard
	}

	allow := keepModuleFileFromBeingWritten(t, cli, "ledger", "b")
	if heard := runWriter(); len(heard) != 0 {
		t.Fatalf("the app heard %+v of changes that could not all be saved, want nothing", heard)
	}
	for _, name := range []string{"a", "b", "c"} {
		wantModuleValue(t, cli, "after changes that could not all be saved", "ledger", name, 1)
	}
	allow()
	w.restart()
	app = w.App()
	wantModuleValue(t, cli, "after that and a restart", "ledger", "a", 1)
	wantModuleValue(t, cli, "after that and a restart", "ledger", "b", 1)

	if heard := runWriter(); len(heard) != 1 || len(heard[0].Changes) != 3 {
		t.Fatalf("the app heard %+v of three changes in one line, want them in one event", heard)
	}
	w.restart()
	wantModuleValue(t, cli, "after saved changes and a restart", "ledger", "a", 2)
	wantModuleValue(t, cli, "after saved changes and a restart", "ledger", "b", nil)
}
