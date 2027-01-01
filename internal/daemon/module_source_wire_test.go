package daemon_test

import (
	"encoding/json"
	"os"
	"path/filepath"
	"strings"
	"sync"
	"testing"
	"time"

	"github.com/victorarias/attn/internal/client"
	"github.com/victorarias/attn/internal/command"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func newModulesWorld(t *testing.T) (*world, *testworld.Peer, *client.Client) {
	t.Helper()
	w := newWorld(t)
	app, cli := w.App(), w.Client()
	placeSessions(t, w, app, cli, "s1")
	return w, app, cli
}

func shownModule(t *testing.T, cli *client.Client, name string) protocol.ModuleListing {
	t.Helper()
	return runModule[protocol.ModuleShowResult](t, cli, "module show", command.ModuleShowArgs{Module: name}).Module
}

func awaitPass(t *testing.T, passes <-chan struct{}) {
	t.Helper()
	select {
	case <-passes:
	case <-time.After(fakeagent.HangGuard):
		t.Fatalf("no process passed the awaited pause point within %s", fakeagent.HangGuard)
	}
}

func jsonOf(t *testing.T, value any) string {
	t.Helper()
	content, err := json.Marshal(value)
	if err != nil {
		t.Fatal(err)
	}
	return string(content)
}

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
		mode := os.FileMode(0o644)
		if strings.HasPrefix(content, "#!") {
			mode = 0o755
		} else if info, err := os.Stat(path); err == nil {
			mode = info.Mode().Perm()
		}
		saved := filepath.Join(t.TempDir(), filepath.Base(name))
		if err := fakeagent.WriteExecutable(saved, []byte(content), mode); err != nil {
			t.Fatal(err)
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

var (
	moduleFoldersMu     sync.Mutex
	moduleFoldersByTest = map[string]map[string]string{}
)

func trackModuleFolder(t *testing.T, name, folder string) {
	t.Helper()
	moduleFoldersMu.Lock()
	defer moduleFoldersMu.Unlock()
	byName := moduleFoldersByTest[t.Name()]
	if byName == nil {
		byName = map[string]string{}
		moduleFoldersByTest[t.Name()] = byName
		testName := t.Name()
		t.Cleanup(func() {
			moduleFoldersMu.Lock()
			delete(moduleFoldersByTest, testName)
			moduleFoldersMu.Unlock()
		})
	}
	byName[name] = folder
}

func newModuleFolder(t *testing.T, cli *client.Client, name string) string {
	t.Helper()
	dir := filepath.Join(t.TempDir(), name)
	made := runModule[protocol.ModuleNewResult](t, cli, "module new", command.ModuleNewArgs{Module: name, To: dir})
	trackModuleFolder(t, name, made.Folder)
	return made.Folder
}

func forkModule(t *testing.T, cli *client.Client, name, to string) string {
	t.Helper()
	forked := runModule[protocol.ModuleForkResult](t, cli, "module fork", command.ModuleForkArgs{Module: name, To: to})
	if forked.Folder != to {
		t.Fatalf("module fork %s wrote %s, want %s", name, forked.Folder, to)
	}
	return forked.Folder
}

func installModule(t *testing.T, cli *client.Client, source string) protocol.ModuleInstallResult {
	t.Helper()
	return runModule[protocol.ModuleInstallResult](t, cli, "module install", command.ModuleInstallArgs{Source: source})
}

func moduleFolder(t *testing.T, cli *client.Client, name string) string {
	t.Helper()
	moduleFoldersMu.Lock()
	folder := moduleFoldersByTest[t.Name()][name]
	moduleFoldersMu.Unlock()
	if folder != "" {
		return folder
	}
	dir := filepath.Join(t.TempDir(), name)
	folder = forkModule(t, cli, name, dir)
	trackModuleFolder(t, name, folder)
	return folder
}

func runFolder(t *testing.T, cli *client.Client, name string) protocol.ModuleListing {
	t.Helper()
	installModule(t, cli, moduleFolder(t, cli, name))
	return shownModule(t, cli, name)
}

func refusedFolder(t *testing.T, cli *client.Client, name string) (code, message string) {
	t.Helper()
	return refusedModule(t, cli, "module install", command.ModuleInstallArgs{Source: moduleFolder(t, cli, name)})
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
			return string(protocol.Deref(m.ProfileID)) == profile
		}).Settings["module.keys"]
	}
	if got := keysAfterSelecting(string(other)); got != "" {
		t.Fatalf("a new profile starts with module.keys %v, want none", got)
	}
	setSetting(t, app, "module.keys", there)
	if got := keysAfterSelecting(string(home)); got != here {
		t.Fatalf("back in the first profile module.keys = %v, want %s", got, here)
	}
	if got := keysAfterSelecting(string(other)); got != there {
		t.Fatalf("the other profile's module.keys = %v, want %s", got, there)
	}
}

func TestAHomeWithoutTheScriptCheckerAppliesNothing(t *testing.T) {
	t.Setenv("ATTN_MODULE_CHECK_BIN", filepath.Join(t.TempDir(), "no-checker-here"))
	inWorld(t, func(t *testing.T, w *world) {
		app, cli := w.App(), w.Client()
		placeSessions(t, w, app, cli, "s1")
		newModuleFolder(t, cli, "board")
		code, message := refusedFolder(t, cli, "board")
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
	inWorld(t, func(t *testing.T, w *world) {
		app, cli := w.App(), w.Client()
		placeSessions(t, w, app, cli, "s1")
		for _, feature := range []string{"chat_agents_enabled", "bots_enabled"} {
			setSetting(t, app, feature, "true")
		}
		listed := runModule[protocol.ModuleListResult](t, cli, "module ls", command.ModuleLsArgs{}).Modules
		if _, ok := listedModule(t, cli, "bots"); !ok {
			t.Fatalf("module ls lists %+v, want bots among them", listed)
		}
		for _, module := range listed {
			manifest := filepath.Join(moduleFolder(t, cli, module.Name), "module.toml")
			content, err := os.ReadFile(manifest)
			if err != nil {
				t.Fatal(err)
			}
			if err := os.WriteFile(manifest, append(content, "\n# edited\n"...), 0o644); err != nil {
				t.Fatal(err)
			}
			if checked := runFolder(t, cli, module.Name); len(checked.Problems) != 0 {
				t.Errorf("the built-in module %s has problems: %+v", module.Name, checked.Problems)
			}
		}
	})
}

func runsWithTheModuleChecker(t testing.TB) bool {
	return strings.HasPrefix(t.Name(), "TestModules")
}

func requireModuleChecker(t *testing.T) {
	t.Helper()
	if !runsWithTheModuleChecker(t) {
		t.Fatal("CI runs only the tests named TestModules... with attn-module-check: start this test's name so")
	}
	if os.Getenv("ATTN_MODULE_CHECK_BIN") != "" {
		return
	}
	if os.Getenv("CI") != "" {
		t.Skip("CI's App acceptance build runs the module checker tests, with ATTN_MODULE_CHECK_BIN")
	}
	t.Fatal("ATTN_MODULE_CHECK_BIN is unset: run module tests through scripts/test-go.sh, which provides attn-module-check")
}

func TestAModuleTileKeepsItsSubjectAndRefusesAnotherOrAnOversizedOne(t *testing.T) {
	inWorld(t, func(t *testing.T, w *world) {
		app, cli := w.App(), w.Client()
		placeSessions(t, w, app, cli, "s1")
		_, anchor := placedPane(t, w, "s1")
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
