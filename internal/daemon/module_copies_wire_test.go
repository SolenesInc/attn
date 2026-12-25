package daemon_test

import (
	"bytes"
	"encoding/base64"
	"fmt"
	"image"
	"image/png"
	"io/fs"
	"maps"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/client"
	"github.com/victorarias/attn/internal/command"
	"github.com/victorarias/attn/internal/modules"
	"github.com/victorarias/attn/internal/protocol"
)

func pullModule(t *testing.T, cli *client.Client, name, to string) string {
	t.Helper()
	pulled := runModule[protocol.ModulePullResult](t, cli, "module pull", command.ModulePullArgs{Module: name, To: to})
	if pulled.Folder != to {
		t.Fatalf("module pull %s wrote %s, want %s", name, pulled.Folder, to)
	}
	return pulled.Folder
}

func pushModule(t *testing.T, cli *client.Client, folder string) protocol.ModulePushResult {
	t.Helper()
	return runModule[protocol.ModulePushResult](t, cli, "module push", command.ModulePushArgs{Folder: folder})
}

// copyShippedModule gives the profile a folder of its own for a module that a plugin ships, with the
// files the plugin ships.
func copyShippedModule(t *testing.T, w *world, cli *client.Client, name string) (folder string) {
	t.Helper()
	pushModule(t, cli, pullModule(t, cli, name, w.Path("copies", name)))
	return moduleFolder(t, cli, name)
}

func pathsUnder(t *testing.T, dir string) []string {
	t.Helper()
	var paths []string
	err := filepath.WalkDir(dir, func(at string, _ fs.DirEntry, err error) error {
		paths = append(paths, at)
		return err
	})
	if err != nil {
		t.Fatal(err)
	}
	return paths
}

func boardFiles(text string) map[string]string {
	return map[string]string{
		"module.toml": "name  = \"board\"\ntitle = \"Board\"\n\n[screen.board]\nscript = \"board.luau\"\nplace  = \"tile\"\n",
		"board.luau":  screenScript(text),
	}
}

func TestModulesRunAWholePushedFolderOrChangeNothing(t *testing.T) {
	requireModuleChecker(t)
	w, app, cli := newModulesWorld(t)
	w.closeWatchWindows()
	kept := w.Path("repository", "a-board")
	writeModuleFiles(t, kept, boardFiles("one"))
	made := pushModule(t, cli, kept)
	if !made.Made || !made.Ran || made.Module != "board" || made.Version != 1 || made.Kept != nil {
		t.Fatalf("a push of a name the profile lacks = %s, want version 1 of board", jsonOf(t, made))
	}
	folder := protocol.Deref(shownModule(t, cli, "board").Folder)
	unchanged := func(what, folder string, want map[string]string, code string, said ...string) {
		t.Helper()
		before := shownModule(t, cli, "board")
		got, message := refusedModule(t, cli, "module push", command.ModulePushArgs{Folder: folder})
		if got != code || slices.ContainsFunc(said, func(want string) bool { return !strings.Contains(message, want) }) {
			t.Fatalf("a push %s: %s %q, want %s saying %q", what, got, message, code, said)
		}
		after := shownModule(t, cli, "board")
		if jsonOf(t, after) != jsonOf(t, before) || !maps.Equal(readModuleFiles(t, protocol.Deref(after.Folder)), want) {
			t.Fatalf("a refused push %s left %s holding %q, want %s", what, jsonOf(t, after), readModuleFiles(t, protocol.Deref(after.Folder)), jsonOf(t, before))
		}
	}

	stale := pullModule(t, cli, "board", w.Path("stale"))
	if code, _ := refusedModule(t, cli, "module pull", command.ModulePullArgs{Module: "board", To: stale}); code != "exists" {
		t.Fatalf("a pull over a pulled copy is refused as %s, want exists", code)
	}
	mark := len(app.Log())
	writeModuleFiles(t, folder, map[string]string{"board.luau": "local x = = 1\n"})
	awaitModuleFolder(app, mark, "board", hasProblems)
	broken := boardFiles("one")
	broken["board.luau"] = "local x = = 1\n"
	writeModuleFiles(t, stale, map[string]string{"board.luau": screenScript("from a stale copy")})
	unchanged("after a save in the folder that does not run", stale, broken, "stale_pull", "board changed")

	replaced := pushModule(t, cli, kept)
	if replaced.Made || replaced.Ran || replaced.Version != 1 || protocol.Deref(replaced.Kept) != 2 {
		t.Fatalf("a push of a folder no pull wrote = %s, want version 1 as before and the broken save kept as version 2", jsonOf(t, replaced))
	}
	if shown := shownModule(t, cli, "board"); shown.Changed || len(shown.Problems) != 0 || shown.Versions[1].Ran || !maps.Equal(readModuleFiles(t, folder), boardFiles("one")) {
		t.Fatalf("after that push module show says %s, want version 1's files in the folder and no problem", jsonOf(t, shown))
	}

	copied := pullModule(t, cli, "board", w.Path("copy"))
	writeModuleFiles(t, copied, map[string]string{"board.luau": "local ui = require(\"@rune/ui\")\nlocal x = = 1\nreturn {}\n"})
	unchanged("with a broken script", copied, boardFiles("one"), "bad_script", "board.luau:2")
	writeModuleFiles(t, copied, map[string]string{"board.luau": screenScript("two"), "module.toml": strings.Replace(boardFiles("")["module.toml"], "tile", "window", 1)})
	unchanged("with a place that is none", copied, boardFiles("one"), "bad_manifest", "module.toml", "window")
	writeModuleFiles(t, copied, map[string]string{"module.toml": strings.Replace(boardFiles("")["module.toml"], "\"board\"", "\"other\"", 1)})
	unchanged("of a pull renamed", copied, boardFiles("one"), "bad_manifest", "pulled from board")
	writeModuleFiles(t, copied, boardFiles("two"))
	if second := pushModule(t, cli, copied); !second.Made || second.Version != 3 || second.Kept != nil {
		t.Fatalf("a push of a changed copy = %s, want version 3", jsonOf(t, second))
	}
	writeModuleFiles(t, copied, boardFiles("three"))
	if third := pushModule(t, cli, copied); !third.Made || third.Version != 4 {
		t.Fatalf("a second push from the same copy = %s, want version 4", jsonOf(t, third))
	}
	if again := pushModule(t, cli, kept); again.Made || !again.Ran || again.Version != 1 {
		t.Fatalf("a push of version 1's files = %s, want version 1 running again", jsonOf(t, again))
	}
	if got, want := madeBy(shownModule(t, cli, "board")), []string{"agent s1", "folder", "agent s1", "agent s1"}; !slices.Equal(got, want) {
		t.Fatalf("the versions were made by %q, want %q", got, want)
	}

	store := filepath.Dir(filepath.Dir(folder))
	before := pathsUnder(t, store)
	for _, name := range []string{"../x", "attn", "Board", ""} {
		named := w.Path("named")
		writeModuleFiles(t, named, map[string]string{"module.toml": fmt.Sprintf("name = %q\ntitle = \"X\"\n", name)})
		if code, _ := refusedModule(t, cli, "module push", command.ModulePushArgs{Folder: named}); code != "bad_name" {
			t.Fatalf("a push of a module named %q is refused as %s, want bad_name", name, code)
		}
	}
	if after := pathsUnder(t, store); !slices.Equal(after, before) {
		t.Fatalf("a push with a bad name changed the home's module folders from %q to %q", before, after)
	}

	writeModuleFiles(t, kept, map[string]string{"model.bin": strings.Repeat("x", modules.MaxCopyBytes)})
	unchanged("over the size limit", kept, boardFiles("one"), "too_large", "attn module files")
	writeModuleFiles(t, folder, map[string]string{"model.bin": strings.Repeat("x", modules.MaxCopyBytes)})
	if code, _ := refusedModule(t, cli, "module pull", command.ModulePullArgs{Module: "board", To: w.Path("large")}); code != "too_large" {
		t.Fatalf("a pull over the size limit is refused as %s, want too_large", code)
	}
}

func TestModulesReplaceNoFolderThatHoldsWhatIsNoPartOfThem(t *testing.T) {
	requireModuleChecker(t)
	w, app, cli := newModulesWorld(t)
	w.closeWatchWindows()
	withFile, withFolder := boardFiles("one"), boardFiles("one")
	withFile["parts"] = "one file\n"
	withFolder["parts/row.txt"] = "a row\n"
	flat, nested := w.Path("flat"), w.Path("nested")
	writeModuleFiles(t, flat, withFile)
	writeModuleFiles(t, nested, withFolder)
	pushModule(t, cli, flat)
	pushModule(t, cli, nested)
	folder := protocol.Deref(shownModule(t, cli, "board").Folder)
	store := filepath.Dir(filepath.Dir(folder))
	newer := maps.Clone(withFile)
	newer["parts"] = "another file\n"
	writeModuleFiles(t, flat, newer)

	for left, leave := range map[string]func(string) error{
		"parts/.DS_Store": func(at string) error { return os.WriteFile(at, []byte("finder"), 0o644) },
		"parts/empty":     func(at string) error { return os.Mkdir(at, 0o755) },
	} {
		at := filepath.Join(folder, filepath.FromSlash(left))
		if err := leave(at); err != nil {
			t.Fatal(err)
		}
		shown, paths := jsonOf(t, shownModule(t, cli, "board")), pathsUnder(t, store)
		for command, args := range map[string]any{
			"module push": command.ModulePushArgs{Folder: flat},
			"module undo": command.ModuleUndoArgs{Module: "board"},
		} {
			if code, message := refusedModule(t, cli, command, args); code != "bad_folder" || !strings.Contains(message, left) {
				t.Fatalf("%s of a file parts over a folder that holds %s: %s %q, want bad_folder naming it", command, left, code, message)
			}
			if after := jsonOf(t, shownModule(t, cli, "board")); after != shown {
				t.Fatalf("the refused %s left %s, want %s", command, after, shown)
			}
			if after := pathsUnder(t, store); !slices.Equal(after, paths) {
				t.Fatalf("the refused %s changed the home's module folders from %q to %q", command, paths, after)
			}
		}
		if err := os.Remove(at); err != nil {
			t.Fatal(err)
		}
	}

	if err := os.WriteFile(filepath.Join(folder, "parts", ".DS_Store"), []byte("finder"), 0o644); err != nil {
		t.Fatal(err)
	}
	refusedModule(t, cli, "module push", command.ModulePushArgs{Folder: flat})
	mark := len(app.Log())
	writeModuleFiles(t, folder, map[string]string{"board.luau": screenScript("saved after")})
	awaitModuleSource(app, mark, "board", 3)
}

func TestModulesStartAProgramAgainOnlyWhenThePersonPushedItsChange(t *testing.T) {
	w := newWorld(t)
	app, cli := w.App(), w.Client()
	placeSessions(t, w, app, cli, "s1")
	setSetting(t, app, "modules_enabled", "true")
	ctl := w.Path("adapter-control")
	folder := w.Path("feed")
	if err := os.MkdirAll(ctl, 0o755); err != nil {
		t.Fatal(err)
	}
	save := func(note string) {
		t.Helper()
		writeModuleFiles(t, folder, map[string]string{
			"module.toml": feedManifest + "\n[program.sweeper]\nrun  = [\"./adapter\"]\nwhen = \"always\"\n",
			"adapter":     fmt.Sprintf(feedAdapter, ctl) + "# " + note + "\n",
		})
		if err := os.Chmod(filepath.Join(folder, "adapter"), 0o755); err != nil {
			t.Fatal(err)
		}
	}
	save("one")
	if first := asPerson[protocol.ModulePushResult](t, cli, "module push", command.ModulePushArgs{Folder: folder}); !slices.Equal(first.Waiting, []string{"adapter", "sweeper"}) || len(first.Started) != 0 {
		t.Fatalf("the first push = %s, want both programs waiting for the person", jsonOf(t, first))
	}
	mark := len(app.Log())
	asPerson[protocol.ModuleProgramsResult](t, cli, "module start", command.ModuleStartArgs{Module: "feed", Program: "adapter"})
	pid := awaitAdapterPID(app, mark)

	save("two")
	mark = len(app.Log())
	byPerson := asPerson[protocol.ModulePushResult](t, cli, "module push", command.ModulePushArgs{Folder: folder})
	if !slices.Equal(byPerson.Started, []string{"adapter"}) || !slices.Equal(byPerson.Waiting, []string{"sweeper"}) {
		t.Fatalf("a push by the person = %s, want adapter started again and sweeper waiting", jsonOf(t, byPerson))
	}
	if next := awaitAdapterPID(app, mark); next == pid {
		t.Fatalf("after a push by the person the adapter still runs as pid %d, on the files before", pid)
	}

	save("three")
	byAgent := pushModule(t, cli, folder)
	if len(byAgent.Started) != 0 || !slices.Equal(byAgent.Waiting, []string{"adapter", "sweeper"}) {
		t.Fatalf("a push by an agent = %s, want both programs waiting for the person", jsonOf(t, byAgent))
	}
	states := map[string]protocol.ModuleProgramState{}
	for _, program := range asPerson[protocol.ModuleProgramsResult](t, cli, "module programs", command.ModuleProgramsArgs{Module: "feed"}).Programs {
		states[program.Program] = program.State
	}
	if want := map[string]protocol.ModuleProgramState{"adapter": protocol.ModuleProgramStateChanged, "sweeper": protocol.ModuleProgramStateStopped}; !maps.Equal(states, want) {
		t.Fatalf("after a push by an agent the programs are %v, want %v", states, want)
	}

	save("four")
	if after := asPerson[protocol.ModulePushResult](t, cli, "module push", command.ModulePushArgs{Folder: folder}); len(after.Started) != 0 {
		t.Fatalf("the person's push after an agent's = %s, want the agent's changed program still waiting", jsonOf(t, after))
	}
}

func TestModulesOpenAScreenOnTheCurrentDesktopOnce(t *testing.T) {
	inWorld(t, func(t *testing.T, w *world) {
		app, cli := w.TrustedApp(), w.Client()
		placeSessions(t, w, app, cli, "s1")
		here, _ := placedPane(t, w, "s1")
		setSetting(t, app, "modules_enabled", "true")
		screen := func(name, place string) string {
			return fmt.Sprintf("\n[screen.%s]\nsurface = \"shown\"\nplace = %q\n", name, place)
		}
		one, two := w.Path("one"), w.Path("two")
		writeModuleFiles(t, one, map[string]string{"module.toml": "name = \"one\"\ntitle = \"One\"\n[data.shown]\n" + screen("list", "sidebar") + screen("bar", "title-bar")})
		writeModuleFiles(t, two, map[string]string{"module.toml": "name = \"two\"\ntitle = \"Two\"\n[data.shown]\n" + screen("left", "tile") + screen("right", "tile")})
		pushModule(t, cli, one)
		pushModule(t, cli, two)

		open := func(args command.ModuleOpenArgs) protocol.ModuleOpenResult {
			t.Helper()
			return runModule[protocol.ModuleOpenResult](t, cli, "module open", args)
		}
		first := open(command.ModuleOpenArgs{Module: "one"})
		if !first.Added || first.Screen != "one/list" || first.DesktopID != here.ID {
			t.Fatalf("module open one = %+v, want one/list on the current desktop %s", first, here.ID)
		}
		arranged := currentDesktop(t, w)
		if arranged.ID != here.ID || arranged.ActivePaneID != here.ActivePaneID {
			t.Fatalf("module open moved the user from pane %s to %s", here.ActivePaneID, arranged.ActivePaneID)
		}
		if again := open(command.ModuleOpenArgs{Module: "one", Screen: "list"}); again.Added || again.TileID != first.TileID {
			t.Fatalf("module open one again = %+v, want the tile %s", again, first.TileID)
		}
		if now := currentDesktop(t, w); jsonOf(t, now) != jsonOf(t, arranged) {
			t.Fatalf("a second open changed the desktop from %s to %s", jsonOf(t, arranged), jsonOf(t, now))
		}

		for _, refused := range []struct {
			args command.ModuleOpenArgs
			code string
			said []string
		}{
			{command.ModuleOpenArgs{Module: "two"}, "no_target", []string{"left", "right"}},
			{command.ModuleOpenArgs{Module: "one", Screen: "bar"}, "not_allowed", []string{"one/bar", "list"}},
			{command.ModuleOpenArgs{Module: "one", Screen: "gone"}, "not_found", []string{"gone", "list"}},
			{command.ModuleOpenArgs{Module: "gone"}, "not_found", []string{"gone"}},
		} {
			code, message := refusedModule(t, cli, "module open", refused.args)
			if code != refused.code || slices.ContainsFunc(refused.said, func(want string) bool { return !strings.Contains(message, want) }) {
				t.Fatalf("module open %+v: %s %q, want %s saying %q", refused.args, code, message, refused.code, refused.said)
			}
		}

		elsewhere := createDesktop(app, app.SelectedProfile())
		switchDesktop(app, app.SelectedProfile(), here.ID)
		away := open(command.ModuleOpenArgs{Module: "two", Screen: "left", Desktop: elsewhere.ID})
		if !away.Added || away.DesktopID != elsewhere.ID || currentDesktop(t, w).ID != here.ID {
			t.Fatalf("module open two left on another desktop = %+v, want it on %s with %s still current", away, elsewhere.ID, here.ID)
		}

		ours, other := app.SelectedProfile(), createProfile(app, "Other")
		selectProfile(app, other.ID)
		theirs := createDesktop(app, other.ID)
		selectProfile(app, ours)
		if _, message := refusedModule(t, cli, "module open", command.ModuleOpenArgs{Module: "two", Screen: "left", Desktop: theirs.ID}); !strings.Contains(message, `belongs to profile "Other"`) {
			t.Fatalf("module open on a desktop of another profile: %q, want it refused with that profile's name", message)
		}

		var encoded bytes.Buffer
		if err := png.Encode(&encoded, image.NewRGBA(image.Rect(0, 0, 3, 2))); err != nil {
			t.Fatal(err)
		}
		windows := appShowingTile(app, base64.StdEncoding.EncodeToString(encoded.Bytes()), nil)
		done := make(chan error, 1)
		go func() {
			done <- w.Client().RunCommand("surface shot", "s1", command.SurfaceShotArgs{Surface: first.Screen, To: filepath.Join(t.TempDir(), "one.png")}, &protocol.SurfaceShotResult{})
		}()
		windows(first.TileID, 1)
		if err := <-done; err != nil {
			t.Fatalf("surface shot %s: %v", first.Screen, err)
		}
	})
}

func TestModulesThePersonMakesOpenTheirStartingScreen(t *testing.T) {
	requireModuleChecker(t)
	w, _, cli := newModulesWorld(t)
	here, _ := placedPane(t, w, "s1")
	made := asPerson[protocol.ModuleResult](t, cli, "module new", command.ModuleNewArgs{Module: "mine"})
	if made.Opened == nil || !made.Opened.Added || made.Opened.Screen != "mine/mine" || made.Opened.DesktopID != here.ID {
		t.Fatalf("module new by the person = %s, want mine/mine opened on the current desktop %s", jsonOf(t, made), here.ID)
	}
	arranged := currentDesktop(t, w)
	if made := runModule[protocol.ModuleResult](t, cli, "module new", command.ModuleNewArgs{Module: "theirs"}); made.Opened != nil {
		t.Fatalf("module new by an agent = %s, want nothing opened", jsonOf(t, made))
	}
	if now := currentDesktop(t, w); jsonOf(t, now) != jsonOf(t, arranged) {
		t.Fatalf("module new by an agent changed the desktop from %s to %s", jsonOf(t, arranged), jsonOf(t, now))
	}
}
