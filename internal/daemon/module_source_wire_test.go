package daemon_test

import (
	"encoding/json"
	"os"
	"path/filepath"
	"reflect"
	"slices"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/client"
	"github.com/victorarias/attn/internal/command"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

const notesManifest = "name  = \"notes\"\ntitle = \"Notes\"\n\n[data.notes]\nsaved = true\n"

func runModule[T any](t *testing.T, cli *client.Client, name string, args any) T {
	t.Helper()
	var out T
	if err := cli.RunCommand(name, "s1", args, &out); err != nil {
		t.Fatalf("%s: %v", name, err)
	}
	return out
}

func refusedModule(t *testing.T, cli *client.Client, name string, args any) (code, message string) {
	t.Helper()
	var out map[string]any
	err := cli.RunCommand(name, "s1", args, &out)
	if err == nil {
		t.Fatalf("%s was not refused: %v", name, out)
	}
	return docRefusal(err)
}

func listedModule(t *testing.T, cli *client.Client, name string) (protocol.ModuleListing, bool) {
	t.Helper()
	for _, m := range runModule[protocol.ModuleListResult](t, cli, "module ls", command.ModuleLsArgs{}).Modules {
		if m.Name == name {
			return m, true
		}
	}
	return protocol.ModuleListing{}, false
}

// writeModuleFiles saves each file as an editor does, whole in one step.
func writeModuleFiles(t *testing.T, folder string, files map[string]string) {
	t.Helper()
	for name, content := range files {
		path := filepath.Join(folder, name)
		if err := os.MkdirAll(filepath.Dir(path), 0o755); err != nil {
			t.Fatal(err)
		}
		saved := filepath.Join(t.TempDir(), filepath.Base(name))
		if err := os.WriteFile(saved, []byte(content), 0o644); err != nil {
			t.Fatal(err)
		}
		if info, err := os.Stat(path); err == nil {
			if err := os.Chmod(saved, info.Mode().Perm()); err != nil {
				t.Fatal(err)
			}
		}
		if err := os.Rename(saved, path); err != nil {
			t.Fatal(err)
		}
	}
}

func awaitModuleSource(app *testworld.Peer, mark int, module string, version int) protocol.ModuleSourceEvent {
	app.T.Helper()
	return testworld.AwaitSince(app, mark, protocol.EventModuleSource, func(m protocol.ModuleSourceEvent) bool {
		return m.Module == module && m.Version == version
	})
}

// awaitEveryModule returns the modules an app is sent in one step: as it connects, as its profile changes and as
// modules turn on or off.
func awaitEveryModule(app *testworld.Peer, mark int) []protocol.ModuleLoaded {
	app.T.Helper()
	return testworld.AwaitSince(app, mark, protocol.EventModuleSources, func(protocol.ModuleSourcesEvent) bool { return true }).Modules
}

func awaitLoadedModule(app *testworld.Peer, mark int, module string, version int) protocol.ModuleLoaded {
	app.T.Helper()
	return loadedModule(app.T, awaitEveryModule(app, mark), module, version)
}

func loadedModule(t testing.TB, modules []protocol.ModuleLoaded, module string, version int) protocol.ModuleLoaded {
	t.Helper()
	for _, loaded := range modules {
		if loaded.Module == module && loaded.Version == version {
			return loaded
		}
	}
	t.Fatalf("the app was sent %d modules, want %s at version %d among them", len(modules), module, version)
	return protocol.ModuleLoaded{}
}

// newModuleFolder gives a folder with the starting module that the home has not taken yet, as one
// copied in by hand, so the first command that names it makes version 1.
func newModuleFolder(t *testing.T, cli *client.Client, name string) string {
	t.Helper()
	made := runModule[protocol.ModuleResult](t, cli, "module new", command.ModuleNewArgs{Module: name})
	folder := protocol.Deref(made.Module.Folder)
	files := readModuleFiles(t, folder)
	runModule[protocol.ModuleRemoveResult](t, cli, "module remove", command.ModuleRemoveArgs{Module: name})
	writeModuleFiles(t, folder, files)
	return folder
}

func readModuleFiles(t *testing.T, folder string) map[string]string {
	t.Helper()
	entries, err := os.ReadDir(folder)
	if err != nil {
		t.Fatal(err)
	}
	files := map[string]string{}
	for _, entry := range entries {
		content, err := os.ReadFile(filepath.Join(folder, entry.Name()))
		if err != nil {
			t.Fatal(err)
		}
		files[entry.Name()] = string(content)
	}
	return files
}

func TestModuleCommandsAreRefusedWhileModulesAreOff(t *testing.T) {
	inBubble(t, func(t *testing.T, w *world) {
		app, cli := w.App(), w.Client()
		placeSessions(t, w, app, cli, "s1")
		for name, args := range map[string]any{
			"module guide":    command.ModuleGuideArgs{},
			"module ls":       command.ModuleLsArgs{},
			"module new":      command.ModuleNewArgs{Module: "notes"},
			"module apply":    command.ModuleApplyArgs{Module: "sessions"},
			"module programs": command.ModuleProgramsArgs{},
			"module run":      command.ModuleRunArgs{Module: "notes", Command: "go"},
			"module data get": command.ModuleDataGetArgs{Module: "notes", Path: json.RawMessage(`["cards"]`)},
		} {
			if _, message := refusedModule(t, cli, name, args); !strings.Contains(message, "modules_enabled") {
				t.Errorf("%s with modules off: %q, want a refusal naming modules_enabled", name, message)
			}
		}
		mark := len(app.Log())
		setSetting(t, app, "modules_enabled", "true")
		awaitLoadedModule(app, mark, "sessions", 0)

		mark = len(app.Log())
		setSetting(t, app, "modules_enabled", "false")
		if left := awaitEveryModule(app, mark); len(left) != 0 {
			t.Fatalf("turning modules off left the app %d modules, want none", len(left))
		}
	})
}

func TestTheModuleGuideTeachesScreensAndTheTypesOfWhatTheyRead(t *testing.T) {
	inBubble(t, func(t *testing.T, w *world) {
		app, cli := w.App(), w.Client()
		placeSessions(t, w, app, cli, "s1")
		setSetting(t, app, "modules_enabled", "true")
		guide := runModule[string](t, cli, "module guide", command.ModuleGuideArgs{})
		for _, want := range []string{"attn module apply", "attn module guide luau", "attn module guide programs", "attn module guide types", "attn module guide surface", "## module.toml"} {
			if !strings.Contains(guide, want) {
				t.Errorf("the module guide lacks %q", want)
			}
		}
		luau := runModule[string](t, cli, "module guide", command.ModuleGuideArgs{Part: "luau"})
		for _, want := range []string{"store.list(...parts, { order, row?, head? })", "## Draw with @rune/ui\n", "## When it goes wrong"} {
			if !strings.Contains(luau, want) {
				t.Errorf("the module luau guide lacks %q", want)
			}
		}
		programs := runModule[string](t, cli, "module guide", command.ModuleGuideArgs{Part: "programs"})
		for _, want := range []string{"ATTN_MODULE_FILES", `{"put":`, `{"run":`} {
			if !strings.Contains(programs, want) {
				t.Errorf("the module programs guide lacks %q", want)
			}
		}
		types := runModule[string](t, cli, "module guide", command.ModuleGuideArgs{Part: "types"})
		for _, want := range []string{"export type Session = {", "\tseed_id: string?,", "\tturn_owed: boolean?,", "export type Seed = {", "export type Bed = {", "export type Desktop = {"} {
			if !strings.Contains(types, want) {
				t.Errorf("the module guide's types lack %q", want)
			}
		}
		setSetting(t, app, "surfaces_enabled", "true")
		surfaceGuide := runModule[string](t, cli, "module guide", command.ModuleGuideArgs{Part: "surface"})
		for name, text := range map[string]string{"overview": guide, "luau": luau, "programs": programs, "surface": surfaceGuide} {
			toAgents := toolWords(t, text)
			for _, unwanted := range []string{"attn module", "module_start("} {
				if strings.Contains(toAgents, unwanted) {
					t.Errorf("the module %s guide an agent reads through its tools holds %q", name, unwanted)
				}
			}
		}
		if code, _ := refusedModule(t, cli, "module guide", command.ModuleGuideArgs{Part: "colors"}); code != "not_found" {
			t.Errorf("an unknown part was refused with %q, want not_found", code)
		}
	})
}

func TestAnAppliedModuleReachesTheAppAndUndoRunsTheVersionBefore(t *testing.T) {
	inBubble(t, func(t *testing.T, w *world) {
		app, cli := w.App(), w.Client()
		placeSessions(t, w, app, cli, "s1")
		setSetting(t, app, "modules_enabled", "true")
		folder := newModuleFolder(t, cli, "notes")
		if err := os.Remove(filepath.Join(folder, "notes.luau")); err != nil {
			t.Fatal(err)
		}
		writeModuleFiles(t, folder, map[string]string{"module.toml": notesManifest})

		mark := len(app.Log())
		first := runModule[protocol.ModuleApplyResult](t, cli, "module apply", command.ModuleApplyArgs{Module: "notes"})
		if !first.Applied || first.Module.Running != 1 {
			t.Fatalf("first apply = %+v, want version 1 applied", first)
		}
		if got := awaitModuleSource(app, mark, "notes", 1).Files["module.toml"]; got != notesManifest {
			t.Fatalf("the app received module.toml %q, want %q", got, notesManifest)
		}

		if err := os.Chmod(filepath.Join(folder, "module.toml"), 0o600); err != nil {
			t.Fatal(err)
		}
		if listed, _ := listedModule(t, cli, "notes"); listed.Changed {
			t.Fatal("module ls shows changes not applied after only a file's permissions changed")
		}
		again := runModule[protocol.ModuleApplyResult](t, cli, "module apply", command.ModuleApplyArgs{Module: "notes"})
		if again.Applied || again.Module.Running != 1 || len(again.Module.Versions) != 1 {
			t.Fatalf("applying the unchanged folder = %+v, want version 1 still and no new version", again)
		}

		changed := strings.Replace(notesManifest, "Notes", "Notebook", 1)
		writeModuleFiles(t, folder, map[string]string{"module.toml": changed})
		mark = len(app.Log())
		second := runModule[protocol.ModuleApplyResult](t, cli, "module apply", command.ModuleApplyArgs{Module: "notes"})
		if !second.Applied || second.Module.Running != 2 || protocol.Deref(second.Module.Title) != "Notebook" {
			t.Fatalf("second apply = %+v, want version 2 titled Notebook", second)
		}
		awaitModuleSource(app, mark, "notes", 2)

		mark = len(app.Log())
		undone := runModule[protocol.ModuleUndoResult](t, cli, "module undo", command.ModuleUndoArgs{Module: "notes"})
		if !undone.Ran || undone.Module.Running != 1 || undone.Module.Changed || readModuleFiles(t, folder)["module.toml"] != notesManifest {
			t.Fatalf("undo = %+v, want version 1 running and its files in the folder", undone)
		}
		if got := awaitModuleSource(app, mark, "notes", 1).Files["module.toml"]; got != notesManifest {
			t.Fatalf("after undo the app received module.toml %q, want version 1's", got)
		}

		mark = len(app.Log())
		writeModuleFiles(t, folder, map[string]string{"module.toml": changed})
		redone := runModule[protocol.ModuleApplyResult](t, cli, "module apply", command.ModuleApplyArgs{Module: "notes"})
		if !redone.Applied || redone.Module.Running != 2 || len(redone.Module.Versions) != 2 {
			t.Fatalf("applying version 2's files again = %+v, want version 2 running again and no version 3", redone)
		}
		awaitModuleSource(app, mark, "notes", 2)

		writeModuleFiles(t, folder, map[string]string{"module.toml": changed + "\n[screen.board]\nplace = \"window\"\n"})
		code, message := refusedModule(t, cli, "module apply", command.ModuleApplyArgs{Module: "notes"})
		if code != "bad_manifest" || !strings.Contains(message, "screen.board: script or surface is required") || !strings.Contains(message, "place \"window\" is not") {
			t.Fatalf("a broken manifest was refused with %s %q, want bad_manifest naming the screen's problems", code, message)
		}
		if listed, _ := listedModule(t, cli, "notes"); listed.Running != 2 || len(listed.Versions) != 2 || !listed.Changed {
			t.Fatalf("after the refused apply module ls shows %+v, want version 2 still running", listed)
		}

		fresh := w.App()
		sent := awaitEveryModule(fresh, 0)
		if got := loadedModule(t, sent, "notes", 2).Files["module.toml"]; got != changed {
			t.Fatalf("an app connecting now received module.toml %q, want version 2's", got)
		}
		loadedModule(t, sent, "sessions", 0)

		home := fresh.SelectedProfile()
		side := createProfile(app, "Side")
		inProfile := func(profileID string) []protocol.ModuleLoaded {
			mark := len(fresh.Log())
			selectProfile(fresh, profileID)
			return testworld.AwaitSince(fresh, mark, protocol.EventModuleSources, func(m protocol.ModuleSourcesEvent) bool {
				return m.ProfileID == profileID
			}).Modules
		}
		there := inProfile(side.ID)
		loadedModule(t, there, "sessions", 0)
		if slices.ContainsFunc(there, func(m protocol.ModuleLoaded) bool { return m.Module == "notes" }) {
			t.Fatal("an app that changed profile was sent notes, a module of the profile it left")
		}
		loadedModule(t, inProfile(home), "notes", 2)

		mark = len(app.Log())
		runModule[protocol.ModuleRemoveResult](t, cli, "module remove", command.ModuleRemoveArgs{Module: "notes"})
		testworld.AwaitSince(app, mark, protocol.EventModuleRemoved, func(m protocol.ModuleRemovedEvent) bool { return m.Module == "notes" })
		if _, ok := listedModule(t, cli, "notes"); ok {
			t.Fatal("module ls still lists notes after it was removed")
		}
		if _, err := os.Stat(folder); !os.IsNotExist(err) {
			t.Fatalf("the removed module's folder is still there: %v", err)
		}
	})
}

func TestTheAppIsOfferedTheTitledCommandsAPersonRunsWithoutArguments(t *testing.T) {
	inBubble(t, func(t *testing.T, w *world) {
		app, cli := w.App(), w.Client()
		placeSessions(t, w, app, cli, "s1")
		setSetting(t, app, "modules_enabled", "true")
		folder := newModuleFolder(t, cli, "notes")
		if err := os.Remove(filepath.Join(folder, "notes.luau")); err != nil {
			t.Fatal(err)
		}
		manifest := notesManifest + "\n[program.desk]\nrun = [\"./desk\"]\nwhen = \"on-call\"\n"
		for name, declared := range map[string]string{
			"refresh":   "title = \"Refresh the notes\"\nallow = [\"person\"]\nprogram = \"desk\"\n",
			"tidy":      "title = \"Tidy the notes\"\nallow = [\"person\", \"agent\"]\nprogram = \"desk\"\nargs = { \"limit?\" = \"integer\" }\n",
			"rename":    "title = \"Rename a note\"\nallow = [\"person\"]\nprogram = \"desk\"\nargs = { to = \"string\" }\n",
			"untitled":  "allow = [\"person\"]\nprogram = \"desk\"\n",
			"agents":    "title = \"Agents only\"\nallow = [\"agent\"]\nprogram = \"desk\"\n",
			"unhandled": "title = \"No program runs it\"\nallow = [\"person\"]\n",
		} {
			manifest += "\n[command." + name + "]\neffect = \"read\"\n" + declared
		}
		writeModuleFiles(t, folder, map[string]string{"module.toml": manifest})
		mark := len(app.Log())
		runModule[protocol.ModuleApplyResult](t, cli, "module apply", command.ModuleApplyArgs{Module: "notes"})
		want := []protocol.ModulePersonCommand{{Name: "refresh", Title: "Refresh the notes"}, {Name: "tidy", Title: "Tidy the notes"}}
		if got := awaitModuleSource(app, mark, "notes", 1).Commands; !reflect.DeepEqual(got, want) {
			t.Errorf("the applied module offers the app %+v, want %+v", got, want)
		}
		fresh := w.App()
		if got := awaitLoadedModule(fresh, 0, "notes", 1).Commands; !reflect.DeepEqual(got, want) {
			t.Errorf("an app that connects is offered %+v, want %+v", got, want)
		}
	})
}

func TestModuleKeysStayInTheirProfile(t *testing.T) {
	w := newWorld(t)
	app := w.App()
	const here, there = `{"desk/refresh":{"key":"r","meta":true}}`, `{"desk/refresh":{"key":"y","meta":true}}`
	home := protocol.Deref(app.Initial.SelectedProfileID)
	setSetting(t, app, "module.keys", here)
	other := createProfile(app, "Other").ID
	keysAfterSelecting := func(profile string) any {
		mark := len(app.Log())
		selectProfile(app, profile)
		return testworld.AwaitSince(app, mark, protocol.EventSettingsUpdated, func(m protocol.SettingsUpdatedMessage) bool {
			return protocol.Deref(m.ProfileID) == profile
		}).Settings["module.keys"]
	}
	if got := keysAfterSelecting(other); got != "" {
		t.Fatalf("a new profile starts with module.keys %v, want none", got)
	}
	setSetting(t, app, "module.keys", there)
	if got := keysAfterSelecting(home); got != here {
		t.Fatalf("back in the first profile module.keys = %v, want %s", got, here)
	}
	if got := keysAfterSelecting(other); got != there {
		t.Fatalf("the other profile's module.keys = %v, want %s", got, there)
	}
}

func TestModulesRunTheBuiltInAgainWhenItsFirstVersionIsUndone(t *testing.T) {
	requireModuleChecker(t)
	inBubble(t, func(t *testing.T, w *world) {
		app, cli := w.App(), w.Client()
		placeSessions(t, w, app, cli, "s1")
		mark := len(app.Log())
		setSetting(t, app, "modules_enabled", "true")
		shippedEvent := awaitLoadedModule(app, mark, "sessions", 0)
		if !protocol.Deref(shippedEvent.BuiltIn) {
			t.Fatalf("shipped built-in sessions source = %+v, want built_in=true", shippedEvent)
		}
		wantPlaces := []protocol.ModuleLocalData{
			{Name: "filter", In: protocol.ModuleDataInWindow},
			{Name: "lists", In: protocol.ModuleDataInWindow},
			{Name: "peek", In: protocol.ModuleDataInWindow},
			{Name: "view", In: protocol.ModuleDataInMachine},
		}
		if !reflect.DeepEqual(shippedEvent.LocalData, wantPlaces) {
			t.Fatalf("shipped sessions keeps %+v in the app, want %+v", shippedEvent.LocalData, wantPlaces)
		}
		shipped := shippedEvent.Files
		folder := protocol.Deref(runModule[protocol.ModuleResult](t, cli, "module edit", command.ModuleEditArgs{Module: "sessions"}).Module.Folder)
		edited := strings.Replace(shipped["sessions.luau"].(string), "Nothing owed", "All clear", 1)
		writeModuleFiles(t, folder, map[string]string{"sessions.luau": edited})
		mark = len(app.Log())
		runModule[protocol.ModuleApplyResult](t, cli, "module apply", command.ModuleApplyArgs{Module: "sessions"})
		if applied := awaitModuleSource(app, mark, "sessions", 1); protocol.Deref(applied.BuiltIn) {
			t.Fatalf("edited built-in sessions source = %+v, want built_in=false", applied)
		}

		mark = len(app.Log())
		undone := runModule[protocol.ModuleUndoResult](t, cli, "module undo", command.ModuleUndoArgs{Module: "sessions"})
		if undone.Module.Running != 0 || undone.Module.Changed || readModuleFiles(t, folder)["sessions.luau"] != shipped["sessions.luau"] {
			t.Fatalf("module undo = %+v, want the built-in running and the shipped files in the folder", undone.Module)
		}
		undoneEvent := awaitModuleSource(app, mark, "sessions", 0)
		if !protocol.Deref(undoneEvent.BuiltIn) || undoneEvent.Files["sessions.luau"] != shipped["sessions.luau"] {
			t.Fatal("after undo the app received a sessions source other than the shipped built-in")
		}
		if code, _ := refusedModule(t, cli, "module undo", command.ModuleUndoArgs{Module: "sessions"}); code != "nothing_to_undo" {
			t.Errorf("a second undo = %s, want nothing_to_undo", code)
		}

		mark = len(app.Log())
		again := runModule[protocol.ModuleUndoResult](t, cli, "module undo", command.ModuleUndoArgs{Module: "sessions", To: protocol.Ptr(int64(1))})
		if !again.Ran || again.Module.Running != 1 || len(again.Module.Versions) != 1 || readModuleFiles(t, folder)["sessions.luau"] != edited {
			t.Fatalf("undo to version 1 = %+v, want version 1 running again and the edits in the folder", again)
		}
		awaitModuleSource(app, mark, "sessions", 1)
	})
}

func TestABuiltInModuleCannotBeRemovedAndAnOwnModuleCannotBeRestored(t *testing.T) {
	inBubble(t, func(t *testing.T, w *world) {
		app, cli := w.App(), w.Client()
		placeSessions(t, w, app, cli, "s1")
		setSetting(t, app, "modules_enabled", "true")
		newModuleFolder(t, cli, "notes")
		if code, message := refusedModule(t, cli, "module remove", command.ModuleRemoveArgs{Module: "sessions"}); code != "built_in" || !strings.Contains(message, "restore") {
			t.Errorf("module remove sessions = %s %q, want built_in naming restore", code, message)
		}
		if code, _ := refusedModule(t, cli, "module restore", command.ModuleRestoreArgs{Module: "notes"}); code != "not_built_in" {
			t.Errorf("module restore notes = %s, want not_built_in", code)
		}
		if code, _ := refusedModule(t, cli, "module undo", command.ModuleUndoArgs{Module: "notes"}); code != "nothing_to_undo" {
			t.Errorf("module undo of a module never applied = %s, want nothing_to_undo", code)
		}
		if code, _ := refusedModule(t, cli, "module new", command.ModuleNewArgs{Module: "sessions"}); code != "exists" {
			t.Errorf("module new sessions = %s, want exists", code)
		}
	})
}

func TestAHomeWithoutTheScriptCheckerAppliesNothing(t *testing.T) {
	t.Setenv("ATTN_MODULE_CHECK_BIN", filepath.Join(t.TempDir(), "no-checker-here"))
	inBubble(t, func(t *testing.T, w *world) {
		app, cli := w.App(), w.Client()
		placeSessions(t, w, app, cli, "s1")
		setSetting(t, app, "modules_enabled", "true")
		newModuleFolder(t, cli, "board")
		code, message := refusedModule(t, cli, "module apply", command.ModuleApplyArgs{Module: "board"})
		if code != "no_checker" || !strings.Contains(message, "the running version stays") {
			t.Fatalf("apply without the checker = %s %q, want no_checker saying the running version stays", code, message)
		}
		if listed, _ := listedModule(t, cli, "board"); listed.Running != 0 || len(listed.Versions) != 0 {
			t.Fatalf("after the refused apply module ls shows %+v, want nothing applied", listed)
		}
	})
}

func TestModulesThatAreBuiltInPassTheCheckTheirFoldersGetWhenAPersonEditsThem(t *testing.T) {
	requireModuleChecker(t)
	inBubble(t, func(t *testing.T, w *world) {
		app, cli := w.App(), w.Client()
		placeSessions(t, w, app, cli, "s1")
		for _, feature := range []string{"modules_enabled", "surfaces_enabled", "chat_agents_enabled", "bots_enabled"} {
			setSetting(t, app, feature, "true")
		}
		listed := runModule[protocol.ModuleListResult](t, cli, "module ls", command.ModuleLsArgs{}).Modules
		if _, ok := listedModule(t, cli, "bots"); !ok {
			t.Fatalf("module ls lists %+v, want bots among them", listed)
		}
		for _, module := range listed {
			edited := runModule[protocol.ModuleResult](t, cli, "module edit", command.ModuleEditArgs{Module: module.Name}).Module
			manifest := filepath.Join(protocol.Deref(edited.Folder), "module.toml")
			content, err := os.ReadFile(manifest)
			if err != nil {
				t.Fatal(err)
			}
			if err := os.WriteFile(manifest, append(content, "\n# edited\n"...), 0o644); err != nil {
				t.Fatal(err)
			}
			checked := runModule[protocol.ModuleApplyResult](t, cli, "module apply", command.ModuleApplyArgs{Module: module.Name})
			if len(checked.Module.Problems) != 0 {
				t.Errorf("the built-in module %s has problems: %+v", module.Name, checked.Module.Problems)
			}
		}
	})
}

func requireModuleChecker(t *testing.T) {
	t.Helper()
	if os.Getenv("ATTN_MODULE_CHECK_BIN") != "" {
		return
	}
	if os.Getenv("CI") != "" {
		t.Skip("CI's App acceptance build runs the module checker tests, with ATTN_MODULE_CHECK_BIN")
	}
	t.Fatal("ATTN_MODULE_CHECK_BIN is unset: run module tests through scripts/test-go.sh, which provides attn-module-check")
}

const changedModuleScript = "local ui = require(\"@rune/ui\")\n\nreturn {\n\trender = function()\n\t\treturn ui.text(\"version two\")\n\tend,\n}\n"

func TestModulesCheckEveryScriptBeforeTheAppReceivesIt(t *testing.T) {
	requireModuleChecker(t)
	inBubble(t, func(t *testing.T, w *world) {
		app, cli := w.App(), w.Client()
		placeSessions(t, w, app, cli, "s1")
		setSetting(t, app, "modules_enabled", "true")
		folder := newModuleFolder(t, cli, "board")

		mark := len(app.Log())
		runModule[protocol.ModuleApplyResult](t, cli, "module apply", command.ModuleApplyArgs{Module: "board"})
		first := awaitModuleSource(app, mark, "board", 1).Files["board.luau"]
		if !strings.Contains(first.(string), "render") {
			t.Fatalf("the app received board.luau %q, want the starting screen", first)
		}

		writeModuleFiles(t, folder, map[string]string{"board.luau": changedModuleScript})
		mark = len(app.Log())
		runModule[protocol.ModuleApplyResult](t, cli, "module apply", command.ModuleApplyArgs{Module: "board"})
		if got := awaitModuleSource(app, mark, "board", 2).Files["board.luau"]; got != changedModuleScript {
			t.Fatalf("the app received board.luau %q, want the changed script", got)
		}

		for _, broken := range []struct{ script, reason string }{
			{"local x = = 1\nreturn {}\n", "board.luau:1: Expected identifier"},
			{"local missing = nil\nreturn { render = function() end, value = missing.field }\n", "board.luau:2: attempt to index nil"},
			{"return { draw = function() end }\n", "returns no render function"},
			{"local tile = require(\"@attn/tile\")\nreturn { render = function() end }\n", "@attn/tile is for views: a module screen reads its size with attn.size() and changes something later with task.delay"},
			{"local kept = require(\"@attn/kept\")\nreturn { render = function() end }\n", "@attn/kept"},
		} {
			writeModuleFiles(t, folder, map[string]string{"board.luau": broken.script})
			code, message := refusedModule(t, cli, "module apply", command.ModuleApplyArgs{Module: "board"})
			if code != "bad_script" || !strings.Contains(message, broken.reason) {
				t.Errorf("applying %q = %s %q, want bad_script naming %q", broken.script, code, message, broken.reason)
			}
			if listed, _ := listedModule(t, cli, "board"); listed.Running != 2 || len(listed.Versions) != 2 {
				t.Fatalf("after the refused apply module ls shows %+v, want version 2 still running", listed)
			}
		}

		mark = len(app.Log())
		runModule[protocol.ModuleUndoResult](t, cli, "module undo", command.ModuleUndoArgs{Module: "board"})
		if got := awaitModuleSource(app, mark, "board", 1).Files["board.luau"]; got != first {
			t.Fatalf("after undo the app received board.luau %q, want version 1's", got)
		}

		edited := runModule[protocol.ModuleResult](t, cli, "module edit", command.ModuleEditArgs{Module: "sessions"})
		sessions := protocol.Deref(edited.Module.Folder)
		unchanged := runModule[protocol.ModuleApplyResult](t, cli, "module apply", command.ModuleApplyArgs{Module: "sessions"})
		if unchanged.Applied || unchanged.Module.Running != 0 {
			t.Fatalf("applying an unedited copy of sessions = %+v, want the built-in still running", unchanged)
		}
		shipped, err := os.ReadFile(filepath.Join(sessions, "sessions.luau"))
		if err != nil {
			t.Fatal(err)
		}
		writeModuleFiles(t, sessions, map[string]string{"sessions.luau": string(shipped) + "-- edited\n"})
		mark = len(app.Log())
		runModule[protocol.ModuleApplyResult](t, cli, "module apply", command.ModuleApplyArgs{Module: "sessions"})
		awaitModuleSource(app, mark, "sessions", 1)

		mark = len(app.Log())
		restored := runModule[protocol.ModuleUndoResult](t, cli, "module restore", command.ModuleRestoreArgs{Module: "sessions"})
		if restored.Module.Running != 0 || restored.Module.Changed || !reflect.DeepEqual(readModuleFiles(t, sessions)["sessions.luau"], string(shipped)) {
			t.Fatalf("restore = %+v, want the built-in running and its folder holding the shipped files", restored.Module)
		}
		builtIn := awaitModuleSource(app, mark, "sessions", 0)
		if got := builtIn.Files["sessions.luau"]; got != string(shipped) {
			t.Fatal("after restore the app did not receive sessions.luau as it ships")
		}
		want := []protocol.ModuleScreen{
			{Name: "bar", Script: protocol.Ptr("bar.luau"), Place: protocol.ModulePlaceTitleBar, At: protocol.Ptr(protocol.ModuleAtMiddle)},
			{Name: "home", Script: protocol.Ptr("home.luau"), Place: protocol.ModulePlaceTile},
			{Name: "sessions", Script: protocol.Ptr("sessions.luau"), Place: protocol.ModulePlaceSidebar},
		}
		if !reflect.DeepEqual(builtIn.Screens, want) {
			t.Fatalf("the app received the screens %+v, want %+v so it draws them without reading module.toml", builtIn.Screens, want)
		}
	})
}

func TestModuleNamesStayInTheProfileAndOneBrokenModuleSpoilsNoOther(t *testing.T) {
	t.Setenv("ATTN_MODULE_CHECK_BIN", filepath.Join(t.TempDir(), "no-checker-here"))
	inBubble(t, func(t *testing.T, w *world) {
		app, cli := w.App(), w.Client()
		placeSessions(t, w, app, cli, "s1")
		setSetting(t, app, "modules_enabled", "true")
		keep := newModuleFolder(t, cli, "keep")
		for _, name := range []string{"..", "../keep", "keep/../keep"} {
			if code, _ := refusedModule(t, cli, "module remove", command.ModuleRemoveArgs{Module: name}); code != "not_found" {
				t.Errorf("module remove %q = %s, want not_found", name, code)
			}
		}
		if _, err := os.Stat(keep); err != nil {
			t.Fatalf("a module outside the named path is gone: %v", err)
		}

		gone := newModuleFolder(t, cli, "gone")
		refusedModule(t, cli, "module apply", command.ModuleApplyArgs{Module: "gone"})
		if err := os.RemoveAll(gone); err != nil {
			t.Fatal(err)
		}
		if err := os.Symlink("/etc/hostname", filepath.Join(keep, "link")); err != nil {
			t.Fatal(err)
		}

		if code, message := refusedModule(t, cli, "module apply", command.ModuleApplyArgs{Module: "keep"}); code != "bad_folder" || !strings.HasPrefix(message, "link: ") {
			t.Errorf("applying a folder with a link = %s %q, want bad_folder naming link", code, message)
		}
		listed, ok := listedModule(t, cli, "keep")
		if !ok || !listed.Changed || len(listed.Problems) != 1 || protocol.Deref(listed.Problems[0].File) != "link" {
			t.Fatalf("module ls with a link in keep's folder shows %+v, want keep listed with the link as its problem", listed)
		}
		if _, ok := listedModule(t, cli, "gone"); ok {
			t.Fatal("module ls lists gone, whose folder was deleted before any version applied")
		}
		fresh := w.App()
		awaitLoadedModule(fresh, 0, "sessions", 0)
	})
}

func TestAModuleScreenOpensInATileAndTheSidebarOnlyWhileModulesAreOn(t *testing.T) {
	inBubble(t, func(t *testing.T, w *world) {
		app, cli := w.App(), w.Client()
		placeSessions(t, w, app, cli, "s1")
		_, anchor := placedPane(t, w, "s1")
		dock := func(params string) protocol.ProfileActionResultMessage {
			return dockOnDesktop(app, currentDesktop(t, w), protocol.DesktopDockTileMessage{
				AnchorID: protocol.Ptr(anchor), Edge: protocol.LayoutDockEdgeRight, TileID: "tile-sessions", TileKind: "module", TileParams: protocol.Ptr(params),
			})
		}
		screen := `{"module":"sessions","screen":"sessions"}`
		if refused := dock(screen); refused.Success || !strings.Contains(protocol.Deref(refused.Error), "modules_enabled") {
			t.Fatalf("a module tile with modules off: %+v, want a refusal naming modules_enabled", refused)
		}

		setSetting(t, app, "modules_enabled", "true")
		if refused := dock(`{"module":"sessions"}`); refused.Success || !strings.Contains(protocol.Deref(refused.Error), "<module>/<screen>") {
			t.Fatalf("a module tile with no screen: %+v, want a refusal naming <module>/<screen>", refused)
		}
		if docked := dock(screen); !docked.Success {
			t.Fatalf("docking the sessions screen: %s", protocol.Deref(docked.Error))
		}
		if got := desktopTree(t, currentDesktop(t, w)).tiles()["tile-sessions"]; got.TileKind != "module" || got.TileParams != screen {
			t.Fatalf("the docked tile is %s %q, want module %q", got.TileKind, got.TileParams, screen)
		}

		if refused := trySetSetting(app, "sidebar.screen", "sessions"); protocol.Deref(refused.Success) || !strings.Contains(protocol.Deref(refused.Error), "<module>/<screen>") {
			t.Fatalf("sidebar.screen = sessions: %+v, want a refusal naming <module>/<screen>", refused)
		}
		sidebar := func(value string) string {
			mark := len(app.Log())
			setSetting(t, app, "sidebar.screen", value)
			return testworld.AwaitSince(app, mark, protocol.EventSettingsUpdated, func(m protocol.SettingsUpdatedMessage) bool {
				return protocol.Deref(m.ChangedKey) == "sidebar.screen"
			}).Settings["sidebar.screen"].(string)
		}
		if got := sidebar("sessions/sessions"); got != "sessions/sessions" {
			t.Fatalf("after setting sidebar.screen the app sees %q, want sessions/sessions", got)
		}
		if got := sidebar(""); got != "" {
			t.Fatalf("after clearing sidebar.screen the app sees %q, want attn's own sidebar back", got)
		}
	})
}

func TestAModuleTileKeepsItsSubjectAndRefusesAnotherOrAnOversizedOne(t *testing.T) {
	inBubble(t, func(t *testing.T, w *world) {
		app, cli := w.App(), w.Client()
		placeSessions(t, w, app, cli, "s1")
		_, anchor := placedPane(t, w, "s1")
		setSetting(t, app, "modules_enabled", "true")
		dock := func(tileID, params string) protocol.ProfileActionResultMessage {
			return dockOnDesktop(app, currentDesktop(t, w), protocol.DesktopDockTileMessage{
				AnchorID: protocol.Ptr(anchor), Edge: protocol.LayoutDockEdgeRight, TileID: tileID, TileKind: "module", TileParams: protocol.Ptr(params),
			})
		}

		canonical := `{"module":"sessions","screen":"sessions","subject":{"item":"a","kind":"page"}}`
		if docked := dock("tile-page", `{"module":"sessions","screen":"sessions","subject":{"kind":"page","item":"a"}}`); !docked.Success {
			t.Fatalf("docking a module screen with a subject: %s", protocol.Deref(docked.Error))
		}
		if got := desktopTree(t, currentDesktop(t, w)).tiles()["tile-page"]; got.TileKind != "module" || got.TileParams != canonical {
			t.Fatalf("the docked tile is %s %q, want module %q", got.TileKind, got.TileParams, canonical)
		}

		if redocked := dock("tile-page", `{"module":"sessions","screen":"sessions","subject":{ "item" : "a", "kind" : "page" }}`); !redocked.Success {
			t.Fatalf("re-docking the same module tile with the same subject: %s", protocol.Deref(redocked.Error))
		}
		if got := desktopTree(t, currentDesktop(t, w)).tiles()["tile-page"]; got.TileParams != canonical {
			t.Fatalf("after re-docking the tile params are %q, want %q", got.TileParams, canonical)
		}

		if changed := dock("tile-page", `{"module":"sessions","screen":"sessions","subject":{"item":"b","kind":"page"}}`); changed.Success || !strings.Contains(protocol.Deref(changed.Error), "keeps its screen") {
			t.Fatalf("changing a docked module tile's subject: %+v, want a refusal that it keeps its screen", changed)
		}

		oversized := `{"module":"sessions","screen":"sessions","subject":{"body":"` + strings.Repeat("x", 5000) + `"}}`
		if refused := dock("tile-huge", oversized); refused.Success || !strings.Contains(protocol.Deref(refused.Error), "4096") {
			t.Fatalf("docking a module tile with an oversized subject: %+v, want a refusal naming the 4096-byte limit", refused)
		}
	})
}

func TestSurfaceBuiltInModulesAppearOnlyWhileSurfacesAreOn(t *testing.T) {
	inBubble(t, func(t *testing.T, w *world) {
		app, cli := w.App(), w.Client()
		placeSessions(t, w, app, cli, "s1")
		mark := len(app.Log())
		setSetting(t, app, "modules_enabled", "true")
		awaitLoadedModule(app, mark, "sessions", 0)
		if _, ok := listedModule(t, cli, "about"); ok {
			t.Fatal("about is listed while surfaces_enabled is off")
		}
		if _, ok := listedModule(t, cli, "pull-requests"); ok {
			t.Fatal("pull-requests is listed while surfaces_enabled is off")
		}
		for _, name := range []string{"about", "pull-requests"} {
			for _, check := range []struct {
				cmd  string
				args any
			}{
				{"module show", command.ModuleShowArgs{Module: name}},
				{"module edit", command.ModuleEditArgs{Module: name}},
				{"module new", command.ModuleNewArgs{Module: name}},
			} {
				if _, message := refusedModule(t, cli, check.cmd, check.args); !strings.Contains(message, "surfaces_enabled") {
					t.Fatalf("%s %s while surfaces_enabled is off = %q, want refusal naming surfaces_enabled", check.cmd, name, message)
				}
			}
		}

		mark = len(app.Log())
		setSetting(t, app, "surfaces_enabled", "true")
		about := awaitModuleSource(app, mark, "about", 0)
		if !protocol.Deref(about.BuiltIn) || about.Title != "attn" || len(about.Screens) != 1 || about.Screens[0].Name != "attn" {
			t.Fatalf("about source = %+v, want built_in title attn with screen attn", about)
		}
		prs := awaitModuleSource(app, mark, "pull-requests", 0)
		if !protocol.Deref(prs.BuiltIn) || prs.Title != "Pull requests" || len(prs.Screens) != 1 || prs.Screens[0].Name != "pull-requests" {
			t.Fatalf("pull-requests source = %+v, want built_in title Pull requests with screen pull-requests", prs)
		}
		if _, ok := listedModule(t, cli, "about"); !ok {
			t.Fatal("about is not listed while surfaces_enabled is on")
		}
		if _, ok := listedModule(t, cli, "pull-requests"); !ok {
			t.Fatal("pull-requests is not listed while surfaces_enabled is on")
		}

		reqID := "about-logo"
		pic := testworld.Request(app, protocol.ModulePictureReadMessage{
			Cmd: protocol.CmdModulePictureRead, ProfileID: about.ProfileID, Module: "about", Path: "logo.png", RequestID: &reqID,
		}, protocol.EventModulePictureReadResult, func(m protocol.ModulePictureReadResultEvent) bool {
			return protocol.Deref(m.RequestID) == reqID
		})
		if !pic.Success || !strings.HasPrefix(protocol.Deref(pic.DataUri), "data:image/png;base64,") {
			t.Fatalf("about logo.png read = %+v, want PNG data URI", pic)
		}

		setSetting(t, app, "whats_new.dismissed", "2026-12")
		if got := w.App().Initial.Settings["whats_new.dismissed"]; got != "2026-12" {
			t.Fatalf("whats_new.dismissed = %v, want 2026-12", got)
		}

		mark = len(app.Log())
		setSetting(t, app, "surfaces_enabled", "false")
		testworld.AwaitSince(app, mark, protocol.EventModuleRemoved, func(m protocol.ModuleRemovedEvent) bool {
			return m.Module == "about"
		})
		testworld.AwaitSince(app, mark, protocol.EventModuleRemoved, func(m protocol.ModuleRemovedEvent) bool {
			return m.Module == "pull-requests"
		})
		if _, ok := listedModule(t, cli, "about"); ok {
			t.Fatal("about is still listed after surfaces_enabled turned off")
		}
		if _, ok := listedModule(t, cli, "pull-requests"); ok {
			t.Fatal("pull-requests is still listed after surfaces_enabled turned off")
		}
	})
}

func TestHomeShowsModuleScreensWhileModulesAreOnAndViewsWhileTheyAreOff(t *testing.T) {
	inBubble(t, func(t *testing.T, w *world) {
		app, cli := w.App(), w.Client()
		placeSessions(t, w, app, cli, "s1")
		profileID := protocol.Deref(w.App().Initial.SelectedProfileID)
		homeOf := func() *protocol.Desktop {
			for _, d := range w.App().Initial.Desktops {
				if d.Kind == protocol.DesktopKindHome {
					found := d
					return &found
				}
			}
			return nil
		}

		setSetting(t, app, "modules_enabled", "true")
		if homeOf() != nil {
			t.Fatal("Home desktop is listed while surfaces_enabled is off")
		}

		setSetting(t, app, "surfaces_enabled", "true")
		home := homeOf()
		if home == nil {
			t.Fatal("Home desktop is not listed while modules_enabled and surfaces_enabled are on")
		}
		tiles := desktopTree(t, *home).tiles()
		for _, want := range []string{
			"tile-module-about-attn",
			"tile-module-sessions-home",
			"tile-module-pull-requests-pull-requests",
		} {
			if tiles[want].TileKind != "module" {
				t.Fatalf("Home tile %s = %+v, want tile_kind module (all tiles: %+v)", want, tiles[want], tiles)
			}
		}
		if len(tiles) != 3 {
			t.Fatalf("Home tiles with modules_enabled on = %+v, want only the three module tiles", tiles)
		}

		resetReq := "reset-home-modules"
		reset := testworld.Request(app, protocol.DesktopResetHomeMessage{
			Cmd: protocol.CmdDesktopResetHome, ProfileID: profileID, RequestID: resetReq,
		}, protocol.EventProfileActionResult, func(m protocol.ProfileActionResultMessage) bool {
			return m.RequestID == resetReq
		})
		if !reset.Success {
			t.Fatalf("reset Home desktop: %s", protocol.Deref(reset.Error))
		}
		tiles = desktopTree(t, *homeOf()).tiles()
		if tiles["tile-module-pull-requests-pull-requests"].TileKind != "module" || tiles["tile-module-sessions-home"].TileKind != "module" || len(tiles) != 3 {
			t.Fatalf("after ResetHomeDesktop, tiles = %+v, want the three module tiles", tiles)
		}

		setSetting(t, app, "modules_enabled", "false")
		tiles = desktopTree(t, *homeOf()).tiles()
		for _, want := range []string{"tile-view-attn", "tile-view-sessions", "tile-view-pull-requests"} {
			if tiles[want].TileKind != "markdown" {
				t.Fatalf("with modules_enabled off, Home tile %s = %+v, want markdown view tile", want, tiles[want])
			}
		}

		setSetting(t, app, "modules_enabled", "true")
		tiles = desktopTree(t, *homeOf()).tiles()
		if tiles["tile-module-about-attn"].TileKind != "module" {
			t.Fatalf("with modules_enabled on again, tiles = %+v, want built-in module tiles", tiles)
		}
		for _, view := range []string{"sessions", "pull-requests"} {
			if _, message := refusedModule(t, cli, "view show", command.ViewShowArgs{View: view}); !strings.Contains(message, "modules_enabled") {
				t.Fatalf("view show %s on Home while it shows modules = %q, want a refusal naming modules_enabled", view, message)
			}
		}

		setSetting(t, app, "surfaces_enabled", "false")
		if homeOf() != nil {
			t.Fatal("Home desktop is still listed after surfaces_enabled turned off")
		}
		for _, d := range w.App().Initial.Desktops {
			for id := range desktopTree(t, d).tiles() {
				if strings.HasPrefix(id, "tile-module-") {
					t.Fatalf("ordinary desktop %s received built-in Home tile %s after hiding Home", d.ID, id)
				}
			}
		}
	})
}

func listedHome(t *testing.T, w *world) protocol.Desktop {
	t.Helper()
	desktops := w.App().Initial.Desktops
	at := slices.IndexFunc(desktops, func(d protocol.Desktop) bool { return d.Kind == protocol.DesktopKindHome })
	if at < 0 {
		t.Fatal("Home desktop is not listed while surfaces_enabled is on")
	}
	return desktops[at]
}

func TestAScreenThePersonAddedToHomeKeepsItsPlaceWhenHomeTurnsToModules(t *testing.T) {
	inBubble(t, func(t *testing.T, w *world) {
		app, cli := w.App(), w.Client()
		placeSessions(t, w, app, cli, "s1")
		setSetting(t, app, "surfaces_enabled", "true")
		setSetting(t, app, "modules_enabled", "true")
		ordinary := currentDesktop(t, w)
		const pullRequests = "tile-module-pull-requests-pull-requests"
		docked := dockOnDesktop(app, ordinary, protocol.DesktopDockTileMessage{
			TileID: pullRequests, TileKind: "module",
			TileParams: protocol.Ptr(`{"module":"pull-requests","screen":"pull-requests"}`), Edge: protocol.LayoutDockEdgeRight,
		})
		if !docked.Success {
			t.Fatalf("dock the Pull requests module: %s", protocol.Deref(docked.Error))
		}

		setSetting(t, app, "modules_enabled", "false")
		const move = "pull-requests-to-home"
		moved := desktopRequest(app, protocol.DesktopMoveLeafMessage{
			Cmd: protocol.CmdDesktopMoveLeaf, SourceDesktopID: ordinary.ID, TargetDesktopID: protocol.Ptr(listedHome(t, w).ID), RequestID: move,
			LeafID: pullRequests, AnchorID: protocol.Ptr("tile-view-sessions"), Edge: protocol.Ptr(protocol.LayoutDockEdgeTop),
		}, move)
		if !moved.Success {
			t.Fatalf("move the Pull requests module onto Home: %s", protocol.Deref(moved.Error))
		}

		setSetting(t, app, "modules_enabled", "true")
		want := []string{"tile-module-about-attn", pullRequests, "tile-module-sessions-home"}
		if shown := desktopTree(t, listedHome(t, w)).leafIDs(); !slices.Equal(shown, want) {
			t.Fatalf("Home shows %v in order, want %v", shown, want)
		}
	})
}

func TestASessionsModuleThePersonAddedToHomeStaysTheirsWhenModulesTurnOffAndOn(t *testing.T) {
	inBubble(t, func(t *testing.T, w *world) {
		app, cli := w.App(), w.Client()
		placeSessions(t, w, app, cli, "s1")
		setSetting(t, app, "surfaces_enabled", "true")
		setSetting(t, app, "modules_enabled", "true")
		const sessions = "tile-module-sessions-sessions"
		docked := dockOnDesktop(app, listedHome(t, w), protocol.DesktopDockTileMessage{
			TileID: sessions, TileKind: "module",
			TileParams: protocol.Ptr(`{"module":"sessions","screen":"sessions"}`), Edge: protocol.LayoutDockEdgeRight,
		})
		if !docked.Success {
			t.Fatalf("dock the Sessions module on Home: %s", protocol.Deref(docked.Error))
		}
		for _, turn := range []struct{ modules, own string }{{"false", "tile-view-sessions"}, {"true", "tile-module-sessions-home"}} {
			setSetting(t, app, "modules_enabled", turn.modules)
			tiles := desktopTree(t, listedHome(t, w)).tiles()
			if tiles[sessions].TileKind != "module" || tiles[turn.own].TileID != turn.own || len(tiles) != 4 {
				t.Fatalf("Home tiles with modules_enabled %s = %+v, want the person's Sessions sidebar screen and Home's own %s", turn.modules, tiles, turn.own)
			}
		}
	})
}

func TestAGatedBuiltInModuleShowsOnlyWhileItsFeatureIsOn(t *testing.T) {
	inBubble(t, func(t *testing.T, w *world) {
		app, cli := w.App(), w.Client()
		placeSessions(t, w, app, cli, "s1")
		setSetting(t, app, "modules_enabled", "true")

		if _, ok := listedModule(t, cli, "bots"); ok {
			t.Fatal("module ls lists bots while bots_enabled is off")
		}
		for _, check := range []struct {
			cmd  string
			args any
		}{
			{"module show", command.ModuleShowArgs{Module: "bots"}},
			{"module edit", command.ModuleEditArgs{Module: "bots"}},
			{"module new", command.ModuleNewArgs{Module: "bots"}},
		} {
			if _, message := refusedModule(t, cli, check.cmd, check.args); !strings.Contains(message, "bots_enabled") {
				t.Fatalf("%s bots while bots_enabled is off = %q, want refusal naming bots_enabled", check.cmd, message)
			}
		}

		setSetting(t, app, "bots_enabled", "true")
		if _, ok := listedModule(t, cli, "bots"); ok {
			t.Fatal("module ls lists bots while chat_agents_enabled is still off")
		}
		if _, message := refusedModule(t, cli, "module show", command.ModuleShowArgs{Module: "bots"}); !strings.Contains(message, "chat_agents_enabled") {
			t.Fatalf("module show bots while chat_agents_enabled is off = %q, want refusal naming chat_agents_enabled", message)
		}

		mark := len(app.Log())
		setSetting(t, app, "chat_agents_enabled", "true")
		awaitModuleSource(app, mark, "bots", 0)
		if _, ok := listedModule(t, cli, "bots"); !ok {
			t.Fatal("module ls lacks bots after bots_enabled and chat_agents_enabled turned on")
		}
		edited := runModule[protocol.ModuleResult](t, cli, "module edit", command.ModuleEditArgs{Module: "bots"})
		folder := protocol.Deref(edited.Module.Folder)
		if folder == "" {
			t.Fatal("module edit bots returned no folder")
		}

		mark = len(app.Log())
		setSetting(t, app, "bots_enabled", "false")
		testworld.AwaitSince(app, mark, protocol.EventModuleRemoved, func(m protocol.ModuleRemovedEvent) bool {
			return m.Module == "bots"
		})
		if _, ok := listedModule(t, cli, "bots"); ok {
			t.Fatal("module ls still lists bots after bots_enabled turned off")
		}
		if _, err := os.Stat(folder); err != nil {
			t.Fatalf("turning bots_enabled off removed the profile's bots folder: %v", err)
		}

		mark = len(app.Log())
		setSetting(t, app, "bots_enabled", "true")
		awaitModuleSource(app, mark, "bots", 0)
		if listed, ok := listedModule(t, cli, "bots"); !ok || protocol.Deref(listed.Folder) != folder {
			t.Fatalf("after turning bots_enabled back on, module ls shows %+v, want folder %q kept", listed, folder)
		}
	})
}

// changeStoredFile changes a file in the versions of the module of folder, wherever the home stores it.
func changeStoredFile(t *testing.T, folder, from, to string) {
	t.Helper()
	changed := 0
	err := filepath.WalkDir(filepath.Join(filepath.Dir(folder), ".versions", filepath.Base(folder)), func(path string, entry os.DirEntry, err error) error {
		if err != nil || entry.IsDir() {
			return err
		}
		content, err := os.ReadFile(path)
		if err != nil || string(content) != from {
			return err
		}
		changed++
		return os.WriteFile(path, []byte(to), 0o600)
	})
	if err != nil || changed != 1 {
		t.Fatalf("changed %d stored files (%v), want one", changed, err)
	}
}

func TestABrokenRunningModuleFailsAloneAndRecoversWithSavedData(t *testing.T) {
	w := newWorld(t)
	app, cli := w.App(), w.Client()
	setSetting(t, app, "phone_access_enabled", "true")
	placeSessions(t, w, app, cli, "s1")
	setSetting(t, app, "modules_enabled", "true")
	profile := app.SelectedProfile()

	newFeedModule(t, w, cli)
	notesFolder := newModuleFolder(t, cli, "notes")
	if err := os.Remove(filepath.Join(notesFolder, "notes.luau")); err != nil {
		t.Fatal(err)
	}
	writeModuleFiles(t, notesFolder, map[string]string{"module.toml": notesManifest})
	runModule[protocol.ModuleApplyResult](t, cli, "module apply", command.ModuleApplyArgs{Module: "notes"})
	asPerson[protocol.ModuleDataChangeResult](t, cli, "module data put", command.ModuleDataPutArgs{
		Module: "notes", Path: json.RawMessage(`["notes","k1"]`), Value: `"kept value"`,
	})

	brokenManifest := strings.Replace(notesManifest, "saved = true", "keep = true", 1)
	changeStoredFile(t, notesFolder, notesManifest, brokenManifest)
	if err := os.WriteFile(filepath.Join(notesFolder, "module.toml"), []byte(brokenManifest), 0o644); err != nil {
		t.Fatal(err)
	}

	w.restart()
	app, cli = w.App(), w.Client()
	placeSessions(t, w, app, cli, "s1")

	sent := awaitEveryModule(app, 0)
	loadedModule(t, sent, "sessions", 0)
	loadedModule(t, sent, "feed", 1)
	phone := connectPhone(t, w, "phone-broken", profile)
	phone.welcomed()
	phoneMods := phone.moduleSources()
	var phoneNames []string
	for _, m := range phoneMods {
		phoneNames = append(phoneNames, m.Name)
	}
	if !strings.Contains(strings.Join(phoneNames, ","), "sessions") || !strings.Contains(strings.Join(phoneNames, ","), "feed") {
		t.Fatalf("phone received modules %v, want sessions and feed despite broken notes", phoneNames)
	}
	if strings.Contains(strings.Join(phoneNames, ","), "notes") {
		t.Fatalf("phone received broken module notes in %v", phoneNames)
	}

	progs := asPerson[protocol.ModuleProgramsResult](t, cli, "module programs", command.ModuleProgramsArgs{}).Programs
	if len(progs) != 1 || progs[0].Module != "feed" {
		t.Fatalf("module programs = %+v, want feed's program alone", progs)
	}

	listed, ok := listedModule(t, cli, "notes")
	if !ok || !slices.ContainsFunc(listed.Problems, func(p protocol.ModuleProblem) bool { return strings.Contains(p.Text, "keep") }) {
		t.Fatalf("module ls notes = %+v (ok=%v), want problem naming keep", listed, ok)
	}
	if code, msg := refusedModule(t, cli, "module show", command.ModuleShowArgs{Module: "notes"}); code != "bad_manifest" || !strings.Contains(msg, "keep") {
		t.Fatalf("module show notes = %s %q, want bad_manifest naming keep", code, msg)
	}
	if code, msg := refusedModule(t, cli, "module programs", command.ModuleProgramsArgs{Module: "notes"}); code != "bad_manifest" || !strings.Contains(msg, "keep") {
		t.Fatalf("module programs notes = %s %q, want bad_manifest naming keep", code, msg)
	}

	secondManifest := strings.Replace(notesManifest, `"Notes"`, `"Notes 2"`, 1)
	writeModuleFiles(t, notesFolder, map[string]string{"module.toml": secondManifest})
	mark := len(app.Log())
	applied := runModule[protocol.ModuleApplyResult](t, cli, "module apply", command.ModuleApplyArgs{Module: "notes"})
	if !applied.Applied || applied.Module.Running != 2 || len(applied.Module.Problems) > 0 {
		t.Fatalf("recovery apply = %+v, want version 2 running with no problem", applied)
	}
	awaitModuleSource(app, mark, "notes", 2)
	got := asPerson[protocol.ModuleDataResult](t, cli, "module data get", command.ModuleDataGetArgs{
		Module: "notes", Path: json.RawMessage(`["notes","k1"]`),
	})
	if got.Value != "kept value" {
		t.Fatalf("saved data after recovery = %v, want %q", got.Value, "kept value")
	}

	thirdManifest := strings.Replace(notesManifest, `title = "Notes"`, `title = "Notes 3"`, 1)
	writeModuleFiles(t, notesFolder, map[string]string{"module.toml": thirdManifest})
	applied = runModule[protocol.ModuleApplyResult](t, cli, "module apply", command.ModuleApplyArgs{Module: "notes"})
	if applied.Module.Running != 3 {
		t.Fatalf("version 3 apply = %+v", applied)
	}
	changeStoredFile(t, notesFolder, thirdManifest, brokenManifest)
	w.restart()
	app, cli = w.App(), w.Client()
	placeSessions(t, w, app, cli, "s1")
	if listed, ok := listedModule(t, cli, "notes"); !ok || !slices.ContainsFunc(listed.Problems, func(p protocol.ModuleProblem) bool { return strings.Contains(p.Text, "keep") }) {
		t.Fatalf("module ls notes after v3 corruption = %+v (ok=%v)", listed, ok)
	}
	undone := runModule[protocol.ModuleUndoResult](t, cli, "module undo", command.ModuleUndoArgs{Module: "notes"})
	if undone.Module.Running != 2 || len(undone.Module.Problems) > 0 {
		t.Fatalf("module undo = %+v, want running=2 with no problem", undone)
	}
	got = asPerson[protocol.ModuleDataResult](t, cli, "module data get", command.ModuleDataGetArgs{
		Module: "notes", Path: json.RawMessage(`["notes","k1"]`),
	})
	if got.Value != "kept value" {
		t.Fatalf("saved data after undo = %v, want %q", got.Value, "kept value")
	}

	changeStoredFile(t, notesFolder, secondManifest, brokenManifest)
	writeModuleFiles(t, notesFolder, map[string]string{
		"module.toml": strings.Replace(notesManifest, `title = "Notes"`, `title = "Notes 4"`, 1),
	})
	mark = len(app.Log())
	applied = runModule[protocol.ModuleApplyResult](t, cli, "module apply", command.ModuleApplyArgs{Module: "notes"})
	if applied.Module.Running != 4 {
		t.Fatalf("version 4 apply = %+v", applied)
	}
	awaitModuleSource(app, mark, "notes", 4)
	mark = len(app.Log())
	undoneBroken := runModule[protocol.ModuleUndoResult](t, cli, "module undo", command.ModuleUndoArgs{Module: "notes"})
	if undoneBroken.Module.Running != 2 || !slices.ContainsFunc(undoneBroken.Module.Problems, func(p protocol.ModuleProblem) bool { return strings.Contains(p.Text, "keep") }) {
		t.Fatalf("undo to broken v2 = %+v, want running=2 with problem naming keep", undoneBroken)
	}
	testworld.AwaitSince(app, mark, protocol.EventModuleRemoved, func(m protocol.ModuleRemovedEvent) bool {
		return m.Module == "notes"
	})

	runModule[protocol.ModuleRemoveResult](t, cli, "module remove", command.ModuleRemoveArgs{Module: "notes"})
	if _, ok := listedModule(t, cli, "notes"); ok {
		t.Fatalf("notes still listed after remove")
	}
}

func TestModuleApplyIgnoresDotfilesExceptLuaurc(t *testing.T) {
	w := newWorld(t)
	app, cli := w.App(), w.Client()
	placeSessions(t, w, app, cli, "s1")
	setSetting(t, app, "modules_enabled", "true")
	newFeedModule(t, w, cli)
	folder := protocol.Deref(runModule[protocol.ModuleResult](t, cli, "module edit", command.ModuleEditArgs{Module: "feed"}).Module.Folder)

	mark := len(app.Log())
	asPerson[protocol.ModuleProgramsResult](t, cli, "module start", command.ModuleStartArgs{Module: "feed", Program: "adapter"})
	pid := awaitAdapterPID(app, mark)

	writeModuleFiles(t, folder, map[string]string{
		".DS_Store":        "finder junk",
		".draft.luau":      "return {}",
		".git/HEAD":        "ref: refs/heads/main\n",
		".git/hidden.luau": "return {}",
		"sub/.hidden":      "ignore me",
	})
	if listed, _ := listedModule(t, cli, "feed"); listed.Changed {
		t.Fatal("module ls reports changed after writing dotfiles (.DS_Store, .draft.luau, .git/HEAD, .git/hidden.luau, sub/.hidden)")
	}
	again := runModule[protocol.ModuleApplyResult](t, cli, "module apply", command.ModuleApplyArgs{Module: "feed"})
	if again.Applied || again.Module.Running != 1 {
		t.Fatalf("module apply after writing dotfiles = %+v, want no new version", again)
	}
	if prog := feedProgram(t, cli); prog.State != protocol.ModuleProgramStateRunning || protocol.Deref(prog.Pid) != pid {
		t.Fatalf("after dotfiles apply, program = %+v, want still running as pid %d", prog, pid)
	}

	writeModuleFiles(t, folder, map[string]string{".luaurc": `{"languageMode":"strict"}`})
	mark = len(app.Log())
	applied := runModule[protocol.ModuleApplyResult](t, cli, "module apply", command.ModuleApplyArgs{Module: "feed"})
	if !applied.Applied || applied.Module.Running != 2 {
		t.Fatalf("module apply with .luaurc = %+v, want version 2 applied", applied)
	}
	src := awaitModuleSource(app, mark, "feed", 2)
	if _, has := src.Files[".luaurc"]; !has {
		t.Fatalf("applied files %v lack .luaurc", src.Files)
	}
	for _, hidden := range []string{".draft.luau", ".git/hidden.luau"} {
		if _, has := src.Files[hidden]; has {
			t.Fatalf("applied files unexpectedly contain dotfile %s", hidden)
		}
	}
}
