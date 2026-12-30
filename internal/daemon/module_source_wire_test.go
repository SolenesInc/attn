package daemon_test

import (
	"encoding/json"
	"os"
	"path/filepath"
	"slices"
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
	setSetting(t, app, "modules_enabled", "true")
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

func moduleFolder(t *testing.T, cli *client.Client, name string) string {
	t.Helper()
	moduleFoldersMu.Lock()
	folder := moduleFoldersByTest[t.Name()][name]
	moduleFoldersMu.Unlock()
	if folder != "" {
		return folder
	}
	dir := filepath.Join(t.TempDir(), name)
	folder = pullModule(t, cli, name, dir)
	trackModuleFolder(t, name, folder)
	return folder
}

func runFolder(t *testing.T, cli *client.Client, name string) protocol.ModuleListing {
	t.Helper()
	pushModule(t, cli, moduleFolder(t, cli, name))
	return shownModule(t, cli, name)
}

func refusedFolder(t *testing.T, cli *client.Client, name string) (code, message string) {
	t.Helper()
	return refusedModule(t, cli, "module push", command.ModulePushArgs{Folder: moduleFolder(t, cli, name)})
}

func TestModuleCommandsAreRefusedWhileModulesAreOff(t *testing.T) {
	inWorld(t, func(t *testing.T, w *world) {
		app, cli := w.App(), w.Client()
		placeSessions(t, w, app, cli, "s1")
		for name, args := range map[string]any{
			"module guide":    command.ModuleGuideArgs{},
			"module ls":       command.ModuleLsArgs{},
			"module new":      command.ModuleNewArgs{Module: "notes"},
			"module pull":     command.ModulePullArgs{Module: "sessions"},
			"module push":     command.ModulePushArgs{Folder: "sessions"},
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
	inWorld(t, func(t *testing.T, w *world) {
		app, cli := w.App(), w.Client()
		placeSessions(t, w, app, cli, "s1")
		setSetting(t, app, "modules_enabled", "true")
		guide := runModule[string](t, cli, "module guide", command.ModuleGuideArgs{})
		for _, want := range []string{"attn module pull", "attn module push", "attn module open", "attn module guide luau", "attn module guide programs", "attn module guide types", "attn module guide surface", "## module.toml"} {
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
		surfaceGuide := runModule[string](t, cli, "module guide", command.ModuleGuideArgs{Part: "surface"})
		for name, text := range map[string]string{"overview": guide, "luau": luau, "programs": programs, "surface": surfaceGuide} {
			toAgents := toolWords(t, text)
			if strings.Contains(toAgents, "attn module") {
				t.Errorf("the module %s guide an agent reads through its tools holds a command as the CLI takes it", name)
			}
		}
		if code, _ := refusedModule(t, cli, "module guide", command.ModuleGuideArgs{Part: "colors"}); code != "not_found" {
			t.Errorf("an unknown part was refused with %q, want not_found", code)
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

func TestAHomeWithoutTheScriptCheckerAppliesNothing(t *testing.T) {
	t.Setenv("ATTN_MODULE_CHECK_BIN", filepath.Join(t.TempDir(), "no-checker-here"))
	inWorld(t, func(t *testing.T, w *world) {
		app, cli := w.App(), w.Client()
		placeSessions(t, w, app, cli, "s1")
		setSetting(t, app, "modules_enabled", "true")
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
		for _, feature := range []string{"modules_enabled", "chat_agents_enabled", "bots_enabled"} {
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

func TestAModuleScreenOpensInATileAndTheSidebarOnlyWhileModulesAreOn(t *testing.T) {
	inWorld(t, func(t *testing.T, w *world) {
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

		other := createProfile(app, "Other")
		otherApp := w.App()
		selectProfile(otherApp, other.ID)
		for _, key := range []string{"sidebar.screen", "shelf.screen"} {
			if refused := trySetSetting(app, key, "sessions"); protocol.Deref(refused.Success) || !strings.Contains(protocol.Deref(refused.Error), "<module>/<screen>") {
				t.Fatalf("%s = sessions: %+v, want a refusal naming <module>/<screen>", key, refused)
			}
			picked := func(peer *testworld.Peer, value string) string {
				marks := map[*testworld.Peer]int{app: len(app.Log()), otherApp: len(otherApp.Log())}
				setSetting(t, peer, key, value)
				told := map[*testworld.Peer]string{}
				for each, mark := range marks {
					told[each] = testworld.AwaitSince(each, mark, protocol.EventSettingsUpdated, func(m protocol.SettingsUpdatedMessage) bool {
						return m.RequestID == nil && protocol.Deref(m.ChangedKey) == key
					}).Settings[key].(string)
				}
				return told[peer]
			}
			if got := picked(app, "sessions/sessions"); got != "sessions/sessions" {
				t.Fatalf("after setting %s the app sees %q, want sessions/sessions", key, got)
			}
			if got := picked(otherApp, "sessions/home"); got != "sessions/home" {
				t.Fatalf("after setting %s in another profile its app sees %q, want sessions/home", key, got)
			}
			if got := picked(otherApp, ""); got != "" {
				t.Fatalf("after clearing %s in the other profile its app sees %q, want attn's own back", key, got)
			}
			mark := len(app.Log())
			setSetting(t, app, "queue_mode_enabled", "true")
			kept := testworld.AwaitSince(app, mark, protocol.EventSettingsUpdated, func(m protocol.SettingsUpdatedMessage) bool {
				return protocol.Deref(m.ChangedKey) == "queue_mode_enabled"
			}).Settings[key]
			if kept != "sessions/sessions" {
				t.Fatalf("the first profile sees %s = %v, want its pick kept", key, kept)
			}
			if got := picked(app, ""); got != "" {
				t.Fatalf("after clearing %s the app sees %q, want attn's own back", key, got)
			}
		}
	})
}

func TestAModuleTileKeepsItsSubjectAndRefusesAnotherOrAnOversizedOne(t *testing.T) {
	inWorld(t, func(t *testing.T, w *world) {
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

func TestTheAttnAndPullRequestsModulesAreBuiltIn(t *testing.T) {
	inWorld(t, func(t *testing.T, w *world) {
		app, cli := w.App(), w.Client()
		placeSessions(t, w, app, cli, "s1")
		mark := len(app.Log())
		setSetting(t, app, "modules_enabled", "true")
		loaded := awaitEveryModule(app, mark)
		about := loadedModule(t, loaded, "about", 0)
		if !protocol.Deref(about.BuiltIn) || about.Title != "attn" || len(about.Screens) != 1 || about.Screens[0].Name != "attn" {
			t.Fatalf("about source = %+v, want built_in title attn with screen attn", about)
		}
		prs := loadedModule(t, loaded, "pull-requests", 0)
		if !protocol.Deref(prs.BuiltIn) || prs.Title != "Pull requests" || len(prs.Screens) != 1 || prs.Screens[0].Name != "pull-requests" {
			t.Fatalf("pull-requests source = %+v, want built_in title Pull requests with screen pull-requests", prs)
		}
		if _, ok := listedModule(t, cli, "about"); !ok {
			t.Fatal("about is not listed while modules_enabled is on")
		}
		if _, ok := listedModule(t, cli, "pull-requests"); !ok {
			t.Fatal("pull-requests is not listed while modules_enabled is on")
		}

		if logo := openedFile(t, w.TrustedApp(), testworld.ModuleFile("about", "logo.png")); logo.MediaType != "image/png" {
			t.Fatalf("about logo.png opens as %+v, want a PNG", logo)
		}

		setSetting(t, app, "whats_new.dismissed", "2026-12")
		if got := w.App().Initial.Settings["whats_new.dismissed"]; got != "2026-12" {
			t.Fatalf("whats_new.dismissed = %v, want 2026-12", got)
		}
	})
}

func TestHomeIsADesktopOfModuleScreensOnlyWhileModulesAreOn(t *testing.T) {
	inWorld(t, func(t *testing.T, w *world) {
		app, cli := w.App(), w.Client()
		placeSessions(t, w, app, cli, "s1")
		profileID := protocol.Deref(w.App().Initial.SelectedProfileID)
		ownTiles := []string{"tile-module-about-attn", "tile-module-pull-requests-pull-requests", "tile-module-sessions-home"}
		homeTiles := func() (protocol.Desktop, []string) {
			desktops := w.App().Initial.Desktops
			at := slices.IndexFunc(desktops, func(d protocol.Desktop) bool { return d.Kind == protocol.DesktopKindHome })
			if at < 0 {
				return protocol.Desktop{}, nil
			}
			var ids []string
			for id, tile := range desktopTree(t, desktops[at]).tiles() {
				if tile.TileKind != "module" {
					t.Fatalf("Home tile %s = %+v, want a module's screen", id, tile)
				}
				ids = append(ids, id)
			}
			slices.Sort(ids)
			return desktops[at], ids
		}
		requireHome := func(when string, want []string) protocol.Desktop {
			t.Helper()
			home, tiles := homeTiles()
			if !slices.Equal(tiles, want) {
				t.Fatalf("%s, Home shows %v, want %v", when, tiles, want)
			}
			return home
		}

		requireHome("with modules_enabled off", nil)
		setSetting(t, app, "modules_enabled", "true")
		home := requireHome("with modules_enabled on", ownTiles)

		const sidebar = "tile-module-sessions-sessions"
		docked := dockOnDesktop(app, home, protocol.DesktopDockTileMessage{
			TileID: sidebar, TileKind: "module",
			TileParams: protocol.Ptr(`{"module":"sessions","screen":"sessions"}`), Edge: protocol.LayoutDockEdgeRight,
		})
		if !docked.Success {
			t.Fatalf("dock the Sessions module on Home: %s", protocol.Deref(docked.Error))
		}
		const resetReq = "reset-home"
		reset := testworld.Request(app, protocol.DesktopResetHomeMessage{
			Cmd: protocol.CmdDesktopResetHome, ProfileID: profileID, RequestID: resetReq,
		}, protocol.EventProfileActionResult, func(m protocol.ProfileActionResultMessage) bool { return m.RequestID == resetReq })
		if !reset.Success {
			t.Fatalf("reset Home: %s", protocol.Deref(reset.Error))
		}
		requireHome("after a reset", append(slices.Clone(ownTiles), sidebar))

		setSetting(t, app, "modules_enabled", "false")
		requireHome("with modules_enabled off again", nil)
		moved := desktopTree(t, currentDesktop(t, w)).tiles()
		if moved[sidebar].TileKind != "module" || len(moved) != 1 {
			t.Fatalf("the current desktop's tiles are %+v once Home is hidden, want only the screen the person added", moved)
		}

		setSetting(t, app, "modules_enabled", "true")
		requireHome("with modules_enabled on again", ownTiles)
	})
}
