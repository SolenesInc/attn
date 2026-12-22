package daemon_test

import (
	"encoding/json"
	"errors"
	"fmt"
	"maps"
	"os"
	"path/filepath"
	"reflect"
	"slices"
	"strings"
	"syscall"
	"testing"
	"time"

	"github.com/victorarias/attn/internal/client"
	"github.com/victorarias/attn/internal/command"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func screenScript(text string) string {
	return fmt.Sprintf("local ui = require(\"@rune/ui\")\n\nreturn {\n\trender = function()\n\t\treturn ui.text(%q)\n\tend,\n}\n", text)
}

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

func makeModule(t *testing.T, cli *client.Client, name string) (folder string) {
	t.Helper()
	made := runModule[protocol.ModuleResult](t, cli, "module new", command.ModuleNewArgs{Module: name}).Module
	if made.Running != 1 || len(made.Problems) != 0 {
		t.Fatalf("module new %s = %+v, want version 1 running", name, made)
	}
	return protocol.Deref(made.Folder)
}

func awaitModuleFolder(app *testworld.Peer, mark int, module string, match func([]protocol.ModuleProblem) bool) protocol.ModuleFolderEvent {
	app.T.Helper()
	return testworld.AwaitSince(app, mark, protocol.EventModuleFolder, func(m protocol.ModuleFolderEvent) bool {
		return m.Module == module && match(m.Problems)
	})
}

func hasProblems(problems []protocol.ModuleProblem) bool  { return len(problems) > 0 }
func hasNoProblem(problems []protocol.ModuleProblem) bool { return len(problems) == 0 }

func madeBy(module protocol.ModuleListing) []string {
	var makers []string
	for _, version := range module.Versions {
		makers = append(makers, strings.TrimSpace(string(version.MadeBy.Kind)+" "+protocol.Deref(version.MadeBy.SessionID)))
	}
	return makers
}

const heldScript = "waits in the stand-in checker"

// standInChecker takes the place of attn-module-check: it logs the name of each module it checks,
// and holds the check of a script with heldScript in it until the test lets it go.
type standInChecker struct {
	t        *testing.T
	log      string
	holding  string
	released string
}

func useStandInChecker(t *testing.T) standInChecker {
	t.Helper()
	dir := t.TempDir()
	c := standInChecker{t: t, log: filepath.Join(dir, "log"), holding: filepath.Join(dir, "holding"), released: filepath.Join(dir, "released")}
	for _, fifo := range []string{c.holding, c.released} {
		if err := syscall.Mkfifo(fifo, 0o600); err != nil {
			t.Fatal(err)
		}
	}
	checker := filepath.Join(dir, "checker")
	script := fmt.Sprintf("#!/bin/sh\necho \"$2\" >> %q\ngrep -q '%s' \"$1/$2.luau\" || exit 0\necho \"$2\" > %q\nread -r _ < %q\n", c.log, heldScript, c.holding, c.released)
	if err := os.WriteFile(checker, []byte(script), 0o755); err != nil {
		t.Fatal(err)
	}
	t.Setenv("ATTN_MODULE_CHECK_BIN", checker)
	return c
}

func (c standInChecker) awaitHolding() {
	c.t.Helper()
	c.meet("held no check", func() error { _, err := os.ReadFile(c.holding); return err })
}

func (c standInChecker) release() {
	c.t.Helper()
	c.meet("held no check to let go", func() error { return os.WriteFile(c.released, []byte("go\n"), 0o600) })
}

// meet runs one side of a fifo, which waits for the checker to open the other.
func (c standInChecker) meet(missed string, side func() error) {
	c.t.Helper()
	met := make(chan error, 1)
	go func() { met <- side() }()
	select {
	case err := <-met:
		if err != nil {
			c.t.Fatal(err)
		}
	case <-time.After(fakeagent.HangGuard):
		c.t.Fatalf("the stand-in checker %s within %s", missed, fakeagent.HangGuard)
	}
}

func (c standInChecker) checks(module string) int {
	c.t.Helper()
	content, err := os.ReadFile(c.log)
	if err != nil {
		c.t.Fatal(err)
	}
	return strings.Count(string(content), module+"\n")
}

func TestModulesRunASaveWithNoCommandAndKeepTheVersionBeforeABrokenOne(t *testing.T) {
	requireModuleChecker(t)
	w, app, cli := newModulesWorld(t)
	second := w.App()
	folder := makeModule(t, cli, "board")
	w.closeWatchWindows()

	script := screenScript("saved")
	writeModuleFiles(t, folder, map[string]string{"board.luau": script})
	for _, peer := range []*testworld.Peer{app, second} {
		if got := awaitModuleSource(peer, 0, "board", 2).Files["board.luau"]; got != script {
			t.Fatalf("an app received board.luau %q, want the saved script", got)
		}
	}
	if got, want := madeBy(shownModule(t, cli, "board")), []string{"agent s1", "folder"}; !slices.Equal(got, want) {
		t.Fatalf("module show says the versions were made by %q, want %q", got, want)
	}

	mark := len(app.Log())
	writeModuleFiles(t, folder, map[string]string{"board.luau": "local ui = require(\"@rune/ui\")\nlocal x = = 1\nreturn {}\n"})
	broken := awaitModuleFolder(app, mark, "board", hasProblems)
	if len(broken.Problems) != 1 || broken.Folder != folder {
		t.Fatalf("a broken save sent %+v, want one problem in %s", broken, folder)
	}
	problem := broken.Problems[0]
	if protocol.Deref(problem.File) != "board.luau" || protocol.Deref(problem.Line) != 2 || !strings.HasPrefix(problem.Text, "Expected identifier") {
		t.Fatalf("a broken save sent the problem %s, want board.luau line 2 and what is wrong there", jsonOf(t, problem))
	}
	shown := shownModule(t, cli, "board")
	listed, _ := listedModule(t, cli, "board")
	for command, module := range map[string]protocol.ModuleListing{"show": shown, "ls": listed} {
		if module.Running != 2 || len(module.Versions) != 2 || !module.Changed || protocol.Deref(module.Folder) != folder || !reflect.DeepEqual(module.Problems, broken.Problems) {
			t.Fatalf("after a broken save module %s says %s, want version 2 running and the problem", command, jsonOf(t, module))
		}
	}
	fresh := w.App()
	if got := awaitLoadedModule(fresh, 0, "board", 2).Files["board.luau"]; got != script {
		t.Fatalf("an app connecting after the broken save received board.luau %q, want version 2's", got)
	}
	awaitModuleFolder(fresh, 0, "board", func(p []protocol.ModuleProblem) bool { return reflect.DeepEqual(p, broken.Problems) })
	awaitModuleFolder(fresh, 0, "sessions", hasNoProblem)

	at := func(file string, line int) func([]protocol.ModuleProblem) bool {
		return func(p []protocol.ModuleProblem) bool {
			return len(p) == 1 && protocol.Deref(p[0].File) == file && protocol.Deref(p[0].Line) == line
		}
	}
	mark = len(app.Log())
	writeModuleFiles(t, folder, map[string]string{"board.luau": "local nothing = nil\nlocal here = nothing.here\nreturn {}\n"})
	awaitModuleFolder(app, mark, "board", at("board.luau", 2))
	mark = len(app.Log())
	writeModuleFiles(t, folder, map[string]string{"rows.luau": "return {}\n\nlocal = 1\n"})
	awaitModuleFolder(app, mark, "board", at("rows.luau", 3))

	mark = len(app.Log())
	writeModuleFiles(t, folder, map[string]string{"rows.luau": "return {}\n"})
	awaitModuleFolder(app, mark, "board", at("board.luau", 2))
	mark = len(app.Log())
	writeModuleFiles(t, folder, map[string]string{"board.luau": screenScript("fixed")})
	awaitModuleFolder(app, mark, "board", hasNoProblem)
	awaitModuleSource(app, mark, "board", 3)

	manifest := readModuleFiles(t, folder)["module.toml"]
	mark = len(app.Log())
	writeModuleFiles(t, folder, map[string]string{"module.toml": manifest + "\n[screen.gone]\nscript = \"gone.luau\"\nplace = \"window\"\n"})
	wrong := awaitModuleFolder(app, mark, "board", hasProblems).Problems
	if len(wrong) != 2 || !strings.Contains(wrong[0].Text, "gone.luau") || !strings.Contains(wrong[1].Text, "window") {
		t.Fatalf("a module.toml with two problems sent %s, want both", jsonOf(t, wrong))
	}
	for _, problem := range wrong {
		if protocol.Deref(problem.File) != "module.toml" {
			t.Fatalf("a problem of module.toml names the file %q", protocol.Deref(problem.File))
		}
	}
	mark = len(app.Log())
	writeModuleFiles(t, folder, map[string]string{"module.toml": manifest + "\nbroken = = 1\n"})
	line := strings.Count(manifest, "\n") + 2
	awaitModuleFolder(app, mark, "board", at("module.toml", line))

	mark = len(app.Log())
	writeModuleFiles(t, folder, map[string]string{"module.toml": manifest})
	awaitModuleFolder(app, mark, "board", hasNoProblem)
	if shown := shownModule(t, cli, "board"); shown.Running != 3 || len(shown.Versions) != 3 || shown.Changed {
		t.Fatalf("with version 3's files back module show says %s, want version 3 and no version 4", jsonOf(t, shown))
	}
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

func TestModuleSavesDuringATakeEndInOneMoreVersion(t *testing.T) {
	checker := useStandInChecker(t)
	w, app, cli := newModulesWorld(t)
	folder := makeModule(t, cli, "board")
	w.closeWatchWindows()
	awaitsTurn := w.PassesOf(pausepoint.ModuleAwaitsTurn)

	writeModuleFiles(t, folder, map[string]string{"board.luau": screenScript(heldScript)})
	checker.awaitHolding()
	writeModuleFiles(t, folder, map[string]string{"board.luau": screenScript("between")})
	awaitPass(t, awaitsTurn)
	writeModuleFiles(t, folder, map[string]string{"board.luau": screenScript("last")})
	checker.release()

	if got := awaitModuleSource(app, 0, "board", 2).Files["board.luau"]; got != screenScript(heldScript) {
		t.Fatalf("version 2 holds %q, want the save that was being taken", got)
	}
	if got := awaitModuleSource(app, 0, "board", 3).Files["board.luau"]; got != screenScript("last") {
		t.Fatalf("version 3 holds %q, want the last save", got)
	}
	writeModuleFiles(t, folder, map[string]string{"board.luau": screenScript("after")})
	if got := awaitModuleSource(app, 0, "board", 4).Files["board.luau"]; got != screenScript("after") {
		t.Fatalf("version 4 holds %q, want the save after the takes", got)
	}
	if checks := checker.checks("board"); checks != 4 {
		t.Fatalf("the four versions took %d checks, want 4", checks)
	}
}

func TestAModulesVersionLeavesOutWhatIsNoPartOfIt(t *testing.T) {
	useStandInChecker(t)
	w, app, cli := newModulesWorld(t)
	folder := makeModule(t, cli, "board")
	w.closeWatchWindows()

	writeModuleFiles(t, folder, map[string]string{
		".DS_Store": "finder", "notes~": "copy", "#notes#": "copy", ".git/HEAD": "ref", "parts/.row.luau.swp": "vim", "parts/row.luau~": "copy",
	})
	writeModuleFiles(t, folder, map[string]string{"parts/row.luau": "return {}\n"})
	writeModuleFiles(t, folder, map[string]string{".luaurc": "{\"languageMode\":\"strict\"}"})
	taken := testworld.Await(app, protocol.EventModuleSource, func(m protocol.ModuleSourceEvent) bool {
		return m.Module == "board" && m.Files[".luaurc"] != nil
	})
	names := slices.Sorted(maps.Keys(taken.Files))
	if want := []string{".luaurc", "board.luau", "module.toml", "parts/row.luau"}; !slices.Equal(names, want) {
		t.Fatalf("the version made by a save of .luaurc holds %q, want %q", names, want)
	}
}

func TestACommandThatNamesAModuleTakesAFolderTheHomeDoesNotWatch(t *testing.T) {
	useStandInChecker(t)
	w, app, cli := newModulesWorld(t)
	board := makeModule(t, cli, "board")
	copied := filepath.Join(filepath.Dir(board), "copied")
	files := func(text string) map[string]string {
		return map[string]string{"copied.luau": screenScript(text), "module.toml": strings.ReplaceAll(readModuleFiles(t, board)["module.toml"], "board", "copied")}
	}
	w.closeWatchWindows()

	writeModuleFiles(t, copied, files("first"))
	if shown := shownModule(t, cli, "copied"); shown.Running != 1 || !slices.Equal(madeBy(shown), []string{"folder"}) {
		t.Fatalf("module show of a folder copied in by hand says %s, want its version 1 running", jsonOf(t, shown))
	}
	writeModuleFiles(t, copied, map[string]string{"copied.luau": screenScript("second")})
	awaitModuleSource(app, 0, "copied", 2)

	if err := os.RemoveAll(copied); err != nil {
		t.Fatal(err)
	}
	if shown := shownModule(t, cli, "copied"); shown.Running != 2 || shown.Folder != nil || shown.Changed || len(shown.Problems) != 0 {
		t.Fatalf("with its folder deleted module show says %s, want version 2 running and no folder", jsonOf(t, shown))
	}
	awaitLoadedModule(w.App(), 0, "copied", 2)

	writeModuleFiles(t, copied, files("third"))
	if shown := shownModule(t, cli, "copied"); shown.Running != 3 || protocol.Deref(shown.Folder) != copied {
		t.Fatalf("with its folder made again module show says %s, want version 3 running from %s", jsonOf(t, shown), copied)
	}
	writeModuleFiles(t, copied, map[string]string{"copied.luau": screenScript("fourth")})
	awaitModuleSource(app, 0, "copied", 4)
}

func TestAModuleFolderReplacedAtOnceIsTakenByItsNextCommandAndWatched(t *testing.T) {
	useStandInChecker(t)
	w, app, cli := newModulesWorld(t)
	board := makeModule(t, cli, "board")
	replacement := filepath.Join(t.TempDir(), "board")
	writeModuleFiles(t, replacement, readModuleFiles(t, board))
	writeModuleFiles(t, replacement, map[string]string{"board.luau": screenScript("replaced")})

	if err := os.Rename(board, filepath.Join(t.TempDir(), "board")); err != nil {
		t.Fatal(err)
	}
	if err := os.Rename(replacement, board); err != nil {
		t.Fatal(err)
	}
	if shown := shownModule(t, cli, "board"); shown.Running != 2 {
		t.Fatalf("with another folder in its place module show says %s, want version 2 running", jsonOf(t, shown))
	}
	w.closeWatchWindows()
	writeModuleFiles(t, board, map[string]string{"board.luau": screenScript("saved since")})
	awaitModuleSource(app, 0, "board", 3)
}

func TestAModuleFolderMovedAwayAndBackIsWatchedAgain(t *testing.T) {
	useStandInChecker(t)
	w, app, cli := newModulesWorld(t)
	board := makeModule(t, cli, "board")
	w.closeWatchWindows()
	away := filepath.Join(t.TempDir(), "board")
	for _, move := range [][2]string{{board, away}, {away, board}} {
		if err := os.Rename(move[0], move[1]); err != nil {
			t.Fatal(err)
		}
	}
	if shown := shownModule(t, cli, "board"); shown.Running != 1 || protocol.Deref(shown.Folder) != board {
		t.Fatalf("with its folder moved away and back module show says %s, want version 1 running from %s", jsonOf(t, shown), board)
	}
	writeModuleFiles(t, board, map[string]string{"board.luau": screenScript("saved since")})
	awaitModuleSource(app, 0, "board", 2)
}

func TestASaveRightAfterARestoreRuns(t *testing.T) {
	useStandInChecker(t)
	w, app, cli := newModulesWorld(t)
	folder := awaitModuleFolder(app, 0, "sessions", hasNoProblem).Folder
	w.closeWatchWindows()
	writeModuleFiles(t, folder, map[string]string{"sessions.luau": screenScript("the person's")})
	awaitModuleSource(app, 0, "sessions", 1)
	mark := len(app.Log())
	runModule[protocol.ModuleUndoResult](t, cli, "module restore", command.ModuleRestoreArgs{Module: "sessions"})
	writeModuleFiles(t, folder, map[string]string{"sessions.luau": screenScript("saved since")})
	testworld.AwaitSince(app, mark, protocol.EventModuleSource, func(m protocol.ModuleSourceEvent) bool {
		return m.Module == "sessions" && m.Files["sessions.luau"] == screenScript("saved since")
	})
}

func TestWhatWaitedForAModuleWhileModulesWereTurnedOffDoesNothing(t *testing.T) {
	checker := useStandInChecker(t)
	w, app, cli := newModulesWorld(t)
	folder := makeModule(t, cli, "board")
	w.closeWatchWindows()
	awaitsTurn := w.PassesOf(pausepoint.ModuleAwaitsTurn)
	writeModuleFiles(t, folder, map[string]string{"board.luau": screenScript(heldScript)})
	checker.awaitHolding()
	checked := checker.checks("board")
	writeModuleFiles(t, folder, map[string]string{"board.luau": screenScript("saved meanwhile")})
	awaitPass(t, awaitsTurn)
	undone := make(chan error, 1)
	go func() {
		undone <- cli.RunCommand("module undo", "s1", command.ModuleUndoArgs{Module: "board"}, &protocol.ModuleUndoResult{})
	}()
	awaitPass(t, awaitsTurn)

	setSetting(t, app, "modules_enabled", "false")
	checker.release()
	if err := <-undone; err == nil {
		t.Fatal("an undo that waited while modules were turned off was not refused")
	} else if code, message := docRefusal(err); !strings.Contains(message, "modules_enabled") {
		t.Fatalf("an undo that waited while modules were turned off was refused with %s: %s, want modules_enabled named", code, message)
	}
	if now := checker.checks("board"); now != checked {
		t.Fatalf("with modules off the save that waited was checked: %d checks, want %d", now, checked)
	}
}

// titledAdapter logs the title of the module.toml it was started beside, and puts inbox/up once it has.
const titledAdapter = `#!/bin/sh
grep '^title' module.toml >> %q
printf '{"put":["inbox","up"],"value":true}\n'
while IFS= read -r line; do :; done
`

func titledManifest(title string) string {
	return fmt.Sprintf("name = \"feed\"\ntitle = %q\n\n[screen.feed]\nscript = \"feed.luau\"\nplace = \"tile\"\n\n[data.inbox]\n\n[program.adapter]\nrun = [\"./adapter\"]\nwhen = \"always\"\n", title)
}

func TestAModuleEditedWhileTheHomeWasStoppedIsTakenBeforeItsProgramsStart(t *testing.T) {
	checker := useStandInChecker(t)
	w, app, cli := newModulesWorld(t)
	folder := makeModule(t, cli, "feed")
	log := w.Path("titles")
	writeModuleFiles(t, folder, map[string]string{"module.toml": titledManifest("Before"), "adapter": fmt.Sprintf(titledAdapter, log)})
	if err := os.Chmod(filepath.Join(folder, "adapter"), 0o755); err != nil {
		t.Fatal(err)
	}
	runModule[protocol.ModuleApplyResult](t, cli, "module apply", command.ModuleApplyArgs{Module: "feed"})
	up := func(app *testworld.Peer, mark int) {
		t.Helper()
		testworld.AwaitSince(app, mark, protocol.EventModuleDataChanged, func(m protocol.ModuleDataChangedEvent) bool {
			return m.Module == "feed" && slices.ContainsFunc(m.Changes, func(c protocol.ModuleDataChange) bool { return c.Path[0] == "inbox" && c.Value != nil })
		})
	}
	upAsItConnects := func(app *testworld.Peer) {
		t.Helper()
		for _, loaded := range awaitEveryModule(app, 0) {
			if inbox, _ := loaded.Data["inbox"].(map[string]any); loaded.Module == "feed" && inbox["up"] == true {
				return
			}
		}
		up(app, 0)
	}
	titles := func() string {
		t.Helper()
		content, err := os.ReadFile(log)
		if err != nil {
			t.Fatal(err)
		}
		return strings.Join(strings.Fields(strings.ReplaceAll(string(content), "title = ", "")), " ")
	}
	mark := len(app.Log())
	asPerson[protocol.ModuleProgramsResult](t, cli, "module start", command.ModuleStartArgs{Module: "feed", Program: "adapter"})
	up(app, mark)

	w.stop()
	writeModuleFiles(t, folder, map[string]string{"module.toml": titledManifest("While-stopped")})
	w.start()
	app, cli = w.App(), w.Client()
	upAsItConnects(app)
	if got, want := titles(), `"Before" "While-stopped"`; got != want {
		t.Fatalf("the program started beside the titles %s, want %s: the home took the edit first", got, want)
	}
	asPerson[protocol.ModuleProgramsResult](t, cli, "module stop", command.ModuleStopArgs{Module: "feed", Program: "adapter"})

	w.stop()
	writeModuleFiles(t, folder, map[string]string{"module.toml": titledManifest("Asked-meanwhile"), "feed.luau": screenScript(heldScript)})
	w.start()
	checker.awaitHolding()
	cli = w.Client()
	awaitsTurn := w.PassesOf(pausepoint.ModuleAwaitsTurn)
	started := make(chan error, 1)
	go func() {
		started <- cli.RunCommand("module start", "", command.ModuleStartArgs{Module: "feed", Program: "adapter"}, &protocol.ModuleProgramsResult{})
	}()
	awaitPass(t, awaitsTurn)
	checker.release()
	if err := <-started; err != nil {
		t.Fatalf("a start asked while the home took the edit: %v", err)
	}
	upAsItConnects(w.App())
	if got, want := titles(), `"Before" "While-stopped" "Asked-meanwhile"`; got != want {
		t.Fatalf("the program started beside the titles %s, want %s: the start waited for the take", got, want)
	}

	w.closeWatchWindows()
	writeModuleFiles(t, folder, map[string]string{"feed.luau": screenScript(heldScript + " again")})
	checker.awaitHolding()
	asked := make(chan error, 2)
	for _, ask := range []struct {
		command string
		args    any
	}{
		{"module start", command.ModuleStartArgs{Module: "feed", Program: "adapter"}},
		{"module stop", command.ModuleStopArgs{Module: "feed", Program: "adapter"}},
	} {
		go func() { asked <- cli.RunCommand(ask.command, "", ask.args, &protocol.ModuleProgramsResult{}) }()
		awaitPass(t, awaitsTurn)
	}
	checker.release()
	for range 2 {
		if err := <-asked; err != nil {
			t.Fatal(err)
		}
	}
	if listed := asPerson[protocol.ModuleProgramsResult](t, cli, "module programs", command.ModuleProgramsArgs{Module: "feed"}).Programs; listed[0].State != protocol.ModuleProgramStateStopped {
		t.Fatalf("a start and then a stop asked during a take left %s, want it stopped", jsonOf(t, listed))
	}
}

// An older attn's Sessions module as it left it in a profile: its files, and versions.json with
// their hash. A home reads both after an update, so the hash of the same files must never change.
var olderSessions = map[string]string{
	"module.toml":   "name = \"sessions\"\ntitle = \"Sessions of an older attn\"\n\n[screen.sessions]\nscript = \"sessions.luau\"\nplace = \"sidebar\"\n",
	"sessions.luau": "return { render = function() end }\n",
}

const olderSessionsHistory = `{"running": 0, "versions": [], "shipped": "92a52e47553ff1fa5975d989dc1e5d7d464ba95273aef19951ef5c32f0888e32"}`

func TestABuiltInModulesFolderFollowsAttnUntilItIsChanged(t *testing.T) {
	useStandInChecker(t)
	w := newWorld(t)
	app, cli := w.App(), w.Client()
	placeSessions(t, w, app, cli, "s1")
	mark := len(app.Log())
	setSetting(t, app, "modules_enabled", "true")
	folder := awaitModuleFolder(app, mark, "sessions", hasNoProblem).Folder
	shipped := readModuleFiles(t, folder)
	if source := awaitLoadedModule(app, mark, "sessions", 0); source.Files["sessions.luau"] != shipped["sessions.luau"] {
		t.Fatal("turning modules on wrote another sessions.luau into the profile than the one attn ships")
	}
	inSessions := func(files map[string]string) {
		t.Helper()
		if err := os.RemoveAll(folder); err != nil {
			t.Fatal(err)
		}
		writeModuleFiles(t, folder, files)
		writeModuleFiles(t, filepath.Join(filepath.Dir(folder), ".versions", "sessions"), map[string]string{"versions.json": olderSessionsHistory})
	}
	expect := func(when string, running, versions int, files map[string]string) {
		t.Helper()
		shown := shownModule(t, cli, "sessions")
		if shown.Running != running || len(shown.Versions) != versions || shown.Changed {
			t.Fatalf("%s module show says %s, want version %d of %d", when, jsonOf(t, shown), running, versions)
		}
		if got := readModuleFiles(t, folder); !reflect.DeepEqual(got, files) {
			t.Fatalf("%s the folder holds %v", when, got)
		}
	}
	restart := func(change func()) {
		t.Helper()
		w.stop()
		change()
		w.start()
		app, cli = w.App(), w.Client()
		placeSessions(t, w, app, cli, "s1")
	}

	restart(func() {
		if err := os.RemoveAll(folder); err != nil {
			t.Fatal(err)
		}
	})
	expect("after a start without the folder", 0, 0, shipped)

	git := filepath.Join(folder, ".git")
	restart(func() {
		inSessions(olderSessions)
		if err := os.Mkdir(git, 0o755); err != nil {
			t.Fatal(err)
		}
	})
	if err := os.Remove(git); err != nil {
		t.Fatalf("bringing the folder to the shipped files dropped the person's .git: %v", err)
	}
	expect("after a start on the untouched folder of an older attn", 0, 0, shipped)

	changed := map[string]string{"module.toml": olderSessions["module.toml"], "sessions.luau": olderSessions["sessions.luau"] + "-- mine\n"}
	restart(func() { inSessions(changed) })
	expect("after a start on the changed folder of an older attn", 1, 1, changed)
	restart(func() {})
	expect("after one more start", 1, 1, changed)

	w.closeWatchWindows()
	mark = len(app.Log())
	writeModuleFiles(t, folder, shipped)
	awaitModuleSource(app, mark, "sessions", 0)
	runModule[protocol.ModuleApplyResult](t, cli, "module apply", command.ModuleApplyArgs{Module: "sessions"})
	if shown := shownModule(t, cli, "sessions"); shown.Running != 0 || shown.Changed {
		t.Fatalf("with the shipped files back module show says %s, want the built-in", jsonOf(t, shown))
	}
}

func TestTurningModulesOnTakesAFolderBeforeItsProgramsStart(t *testing.T) {
	useStandInChecker(t)
	w, app, cli := newModulesWorld(t)
	folder := makeModule(t, cli, "board")
	setSetting(t, app, "modules_enabled", "false")
	writeModuleFiles(t, folder, map[string]string{"board.luau": screenScript("while off")})
	mark := len(app.Log())
	setSetting(t, app, "modules_enabled", "true")
	if got := awaitModuleSource(app, mark, "board", 2).Files["board.luau"]; got != screenScript("while off") {
		t.Fatalf("turning modules on ran %q, want what was saved while they were off", got)
	}
	w.closeWatchWindows()
	writeModuleFiles(t, folder, map[string]string{"board.luau": screenScript("while on")})
	awaitModuleSource(app, mark, "board", 3)

	work := createProfile(app, "Work")
	theirs := awaitModuleFolder(w.AppOn(work.ID), 0, "sessions", hasNoProblem).Folder
	if _, err := os.Stat(filepath.Join(theirs, "sessions.luau")); err != nil || !strings.Contains(theirs, work.ID) {
		t.Fatalf("a new profile's Sessions folder is %q (%v), want one of its own", theirs, err)
	}
}

func TestADeletedProfilesModuleFoldersDoNotComeBackWhenTheHomeStarts(t *testing.T) {
	w, app, _ := newModulesWorld(t)
	work := createProfile(app, "Work")
	onWork := w.AppOn(work.ID)
	theirs := filepath.Dir(awaitModuleFolder(onWork, 0, "sessions", hasNoProblem).Folder)
	for _, current := range onWork.Initial.Profiles {
		if current.ID == work.ID {
			work = current
		}
	}
	deleted := profileRequest(app, protocol.ProfileDeleteMessage{Cmd: protocol.CmdProfileDelete, RequestID: "delete-work", ProfileID: work.ID, ExpectedRevision: work.Revision}, "delete-work")
	if !deleted.Success {
		t.Fatalf("delete the profile: %+v", deleted)
	}

	w.stop()
	w.start()
	awaitModuleFolder(w.App(), 0, "sessions", hasNoProblem)
	w.stop()
	if _, err := os.Stat(theirs); !errors.Is(err, os.ErrNotExist) {
		t.Fatalf("after a restart the deleted profile's modules folder %s is back (%v)", theirs, err)
	}
}

func TestAnUntouchedCopyOfAPluginsModuleFollowsThePluginAndAChangedOneStays(t *testing.T) {
	useStandInChecker(t)
	w, app, cli := newModulesWorld(t)
	setSetting(t, app, "surfaces_enabled", "true")
	manifest := func(title string) string {
		return fmt.Sprintf("name = \"acme\"\ntitle = %q\n\n[screen.acme]\nscript = \"acme.luau\"\nplace = \"tile\"\n", title)
	}
	checkout := writeDeclarativePlugin(t, w.Path("checkouts", "acme-kit"), "name = \"acme-kit\"\nversion = \"0.1.0\"\nattn_api_version = 7\ndescription = \"Acme\"\n\n[[modules]]\nname = \"acme\"\npath = \"modules/acme\"\n", map[string]string{
		"modules/acme/module.toml": manifest("One"), "modules/acme/acme.luau": screenScript("acme"),
		"modules/acme/notes~": "an editor's copy",
	})
	mark := len(app.Log())
	pluginsAct(t, app, protocol.InstallPluginMessage{Cmd: protocol.CmdInstallPlugin, Source: checkout, Link: protocol.Ptr(true)}, "link", "acme-kit")
	awaitModuleSource(app, mark, "acme", 0)
	folder := protocol.Deref(runModule[protocol.ModuleResult](t, cli, "module edit", command.ModuleEditArgs{Module: "acme"}).Module.Folder)

	update := func(title string) {
		t.Helper()
		writeModuleFiles(t, filepath.Join(checkout, "modules", "acme"), map[string]string{"module.toml": manifest(title)})
		pluginsAct(t, app, protocol.ReloadPluginMessage{Cmd: protocol.CmdReloadPlugin, Name: "acme-kit"}, "reload", "acme-kit")
	}
	expect := func(when, title string, running int) {
		t.Helper()
		shown := shownModule(t, cli, "acme")
		if shown.Running != running || protocol.Deref(shown.Title) != title || shown.Changed || readModuleFiles(t, folder)["module.toml"] != manifest(title) {
			t.Fatalf("%s module show says %s and the copy holds %q, want %s at version %d", when, jsonOf(t, shown), readModuleFiles(t, folder)["module.toml"], title, running)
		}
	}
	expect("after module edit", "One", 0)
	update("Two")
	expect("after an update of the plugin", "Two", 0)

	enable := func(app *testworld.Peer, enabled bool, act string) {
		t.Helper()
		pluginsAct(t, app, protocol.SetPluginEnabledMessage{Cmd: protocol.CmdSetPluginEnabled, Name: "acme-kit", Enabled: enabled}, act, "acme-kit")
	}
	enable(app, false, "disable")
	w.stop()
	w.start()
	app, cli = w.App(), w.Client()
	placeSessions(t, w, app, cli, "s1")
	if shown := shownModule(t, cli, "acme"); shown.Running != 0 || len(shown.Versions) != 0 || shown.Title != nil {
		t.Fatalf("with the plugin disabled module show says %s, want nothing running and no version", jsonOf(t, shown))
	}
	enable(app, true, "enable")
	expect("with the plugin enabled again", "Two", 0)

	writeModuleFiles(t, folder, map[string]string{"module.toml": manifest("Mine")})
	runModule[protocol.ModuleApplyResult](t, cli, "module apply", command.ModuleApplyArgs{Module: "acme"})
	update("Three")
	expect("after an update beside a changed copy", "Mine", 1)
	runModule[protocol.ModuleUndoResult](t, cli, "module restore", command.ModuleRestoreArgs{Module: "acme"})
	expect("after restore", "Three", 0)
	update("Four")
	expect("after an update of the plugin whose copy was restored", "Four", 0)
}

func TestWhileAModuleIsCheckedOthersAnswerAndItsUndoWaits(t *testing.T) {
	checker := useStandInChecker(t)
	w, app, cli := newModulesWorld(t)
	board, other := makeModule(t, cli, "board"), makeModule(t, cli, "other")
	w.closeWatchWindows()
	awaitsTurn := w.PassesOf(pausepoint.ModuleAwaitsTurn)

	mark := len(app.Log())
	writeModuleFiles(t, board, map[string]string{"board.luau": screenScript(heldScript)})
	checker.awaitHolding()

	if listed, ok := listedModule(t, cli, "board"); !ok || listed.Running != 1 {
		t.Fatalf("while board is checked module ls says %+v, want version 1 running", listed)
	}
	writeModuleFiles(t, other, map[string]string{"other.luau": screenScript("taken meanwhile")})
	awaitModuleSource(app, mark, "other", 2)

	undone := make(chan error, 1)
	var result protocol.ModuleUndoResult
	go func() {
		undone <- cli.RunCommand("module undo", "s1", command.ModuleUndoArgs{Module: "board"}, &result)
	}()
	awaitPass(t, awaitsTurn)
	checker.release()
	if err := <-undone; err != nil {
		t.Fatalf("an undo asked while the module was checked: %v", err)
	}
	if result.Module.Running != 1 || len(result.Module.Versions) != 2 {
		t.Fatalf("the undo answered %s, want version 1 again after version 2 was made", jsonOf(t, result))
	}
	awaitModuleSource(app, mark, "board", 2)
	awaitModuleSource(app, mark, "board", 1)
	if got := readModuleFiles(t, board)["board.luau"]; strings.Contains(got, heldScript) {
		t.Fatalf("after the undo the folder holds %q, want version 1's script", got)
	}
}

func undoModule(t *testing.T, cli *client.Client, args command.ModuleUndoArgs) protocol.ModuleUndoResult {
	t.Helper()
	return runModule[protocol.ModuleUndoResult](t, cli, "module undo", args)
}

// notRun is the numbers of the versions module show lists as not run.
func notRun(module protocol.ModuleListing) []int {
	var numbers []int
	for _, version := range module.Versions {
		if !version.Ran {
			numbers = append(numbers, version.Version)
		}
	}
	return numbers
}

func TestUndoWritesTheVersionsFilesAndGoesBackAndForth(t *testing.T) {
	useStandInChecker(t)
	w, app, cli := newModulesWorld(t)
	folder := makeModule(t, cli, "board")
	first := readModuleFiles(t, folder)
	writeModuleFiles(t, folder, map[string]string{"board.luau": screenScript("second"), "rows.luau": "return {}\n"})
	runModule[protocol.ModuleApplyResult](t, cli, "module apply", command.ModuleApplyArgs{Module: "board"})
	w.closeWatchWindows()
	second := readModuleFiles(t, folder)
	versions := len(shownModule(t, cli, "board").Versions)

	for _, step := range []struct {
		to      *int64
		running int
		files   map[string]string
	}{
		{nil, 1, first},
		{protocol.Ptr(int64(versions)), versions, second},
		{nil, 1, first},
	} {
		mark := len(app.Log())
		undone := undoModule(t, cli, command.ModuleUndoArgs{Module: "board", To: step.to})
		if !undone.Ran || undone.Module.Running != step.running || undone.Module.Changed || !reflect.DeepEqual(readModuleFiles(t, folder), step.files) {
			t.Fatalf("undo to %v = %s and the folder holds %v, want version %d and its files", step.to, jsonOf(t, undone), readModuleFiles(t, folder), step.running)
		}
		awaitModuleSource(app, mark, "board", step.running)
		if taken := runModule[protocol.ModuleApplyResult](t, cli, "module apply", command.ModuleApplyArgs{Module: "board"}); taken.Applied || len(taken.Module.Versions) != versions {
			t.Fatalf("a take after the undo = %s, want nothing new to run", jsonOf(t, taken))
		}
	}
	for args, want := range map[command.ModuleUndoArgs]string{
		{Module: "board"}: "nothing_to_undo",
		{Module: "board", To: protocol.Ptr(int64(99))}: "not_found",
		{Module: "board", To: protocol.Ptr(int64(0))}:  "not_built_in",
	} {
		if code, _ := refusedModule(t, cli, "module undo", args); code != want {
			t.Errorf("undo to %v was refused with %s, want %s", args.To, code, want)
		}
	}
}

func TestUndoKeepsABrokenSaveAndPutsItBackWithItsProblem(t *testing.T) {
	requireModuleChecker(t)
	w, app, cli := newModulesWorld(t)
	folder := makeModule(t, cli, "board")
	good := readModuleFiles(t, folder)["board.luau"]
	w.closeWatchWindows()
	broken := "local ui = require(\"@rune/ui\")\nlocal x = = 1\nreturn {}\n"
	writeModuleFiles(t, folder, map[string]string{"board.luau": broken, ".env": "KEY=1"})
	awaitModuleFolder(app, 0, "board", hasProblems)

	expect := func(when string, undone protocol.ModuleUndoResult, script string, problems int) {
		t.Helper()
		files := readModuleFiles(t, folder)
		if undone.Ran || undone.Module.Running != 1 || !slices.Equal(notRun(undone.Module), []int{2}) || len(undone.Module.Problems) != problems || files["board.luau"] != script || files[".env"] != "KEY=1" {
			t.Fatalf("%s = %s and the folder holds %v, want version 1 running, version 2 not run and %d problems", when, jsonOf(t, undone), files, problems)
		}
	}
	mark := len(app.Log())
	cleared := undoModule(t, cli, command.ModuleUndoArgs{Module: "board", To: protocol.Ptr(int64(1))})
	expect("undo to the version that runs", cleared, good, 0)
	if protocol.Deref(cleared.Kept) != 2 {
		t.Fatalf("undo over the broken save = %s, want it to say that version 2 holds the files", jsonOf(t, cleared))
	}
	awaitModuleFolder(app, mark, "board", hasNoProblem)

	mark = len(app.Log())
	back := undoModule(t, cli, command.ModuleUndoArgs{Module: "board", To: protocol.Ptr(int64(2))})
	expect("undo to the broken save", back, broken, 1)
	if back.Kept != nil {
		t.Fatalf("undo over version 1's files = %s, want nothing new kept", jsonOf(t, back))
	}
	if problem := back.Module.Problems[0]; protocol.Deref(problem.File) != "board.luau" || protocol.Deref(problem.Line) != 2 {
		t.Fatalf("undo to the broken save lists the problem %s, want board.luau line 2", jsonOf(t, problem))
	}
	awaitModuleFolder(app, mark, "board", hasProblems)
}

func TestFilesKeptBeforeTheyRanRunOnlyAfterTheirCheck(t *testing.T) {
	checker := useStandInChecker(t)
	w, app, cli := newModulesWorld(t)
	folder := makeModule(t, cli, "board")
	first := readModuleFiles(t, folder)
	kept := map[string]string{"board.luau": screenScript("kept before it ran")}
	writeModuleFiles(t, folder, kept)
	if undone := undoModule(t, cli, command.ModuleUndoArgs{Module: "board", To: protocol.Ptr(int64(1))}); !slices.Equal(notRun(undone.Module), []int{2}) || !reflect.DeepEqual(readModuleFiles(t, folder), first) {
		t.Fatalf("undo over a save not yet taken = %s, want it kept as version 2 that did not run", jsonOf(t, undone))
	}
	checked := checker.checks("board")

	w.closeWatchWindows()
	mark := len(app.Log())
	writeModuleFiles(t, folder, kept)
	awaitModuleSource(app, mark, "board", 2)
	shown := shownModule(t, cli, "board")
	if now := checker.checks("board"); now != checked+1 || len(shown.Versions) != 2 || len(notRun(shown)) != 0 {
		t.Fatalf("the kept files ran after %d checks as %s, want one check and version 2 marked as run", now-checked, jsonOf(t, shown))
	}
}

func TestRestoreKeepsTheProfilesVersionsAndTheFolderFollowsAttnAgain(t *testing.T) {
	useStandInChecker(t)
	w, app, cli := newModulesWorld(t)
	folder := awaitModuleFolder(app, 0, "sessions", hasNoProblem).Folder
	shipped := readModuleFiles(t, folder)
	mine := maps.Clone(shipped)
	mine["sessions.luau"] += "-- mine\n"
	writeModuleFiles(t, folder, mine)
	runModule[protocol.ModuleApplyResult](t, cli, "module apply", command.ModuleApplyArgs{Module: "sessions"})

	expect := func(when string, module protocol.ModuleListing, running int, files map[string]string) {
		t.Helper()
		if module.Running != running || len(module.Versions) != 1 || module.Changed || !reflect.DeepEqual(readModuleFiles(t, folder), files) {
			t.Fatalf("%s module show says %s, want version %d of 1 and its files in the folder", when, jsonOf(t, module), running)
		}
	}
	restore := func() protocol.ModuleListing {
		t.Helper()
		return runModule[protocol.ModuleUndoResult](t, cli, "module restore", command.ModuleRestoreArgs{Module: "sessions"}).Module
	}
	mark := len(app.Log())
	expect("after restore", restore(), 0, shipped)
	awaitModuleSource(app, mark, "sessions", 0)
	expect("after undo to the changed version", undoModule(t, cli, command.ModuleUndoArgs{Module: "sessions", To: protocol.Ptr(int64(1))}).Module, 1, mine)
	expect("after a second restore", restore(), 0, shipped)

	w.stop()
	asAnOlderAttnRestoredIt(t, folder)
	w.start()
	app, cli = w.App(), w.Client()
	placeSessions(t, w, app, cli, "s1")
	expect("after an update of attn", shownModule(t, cli, "sessions"), 0, shipped)
}

// asAnOlderAttnRestoredIt gives the restored folder of Sessions the files an older attn shipped, and
// their hash where the home keeps the one it wrote.
func asAnOlderAttnRestoredIt(t *testing.T, folder string) {
	t.Helper()
	if err := os.RemoveAll(folder); err != nil {
		t.Fatal(err)
	}
	writeModuleFiles(t, folder, olderSessions)
	path := filepath.Join(filepath.Dir(folder), ".versions", "sessions", "versions.json")
	var kept, older map[string]any
	content, err := os.ReadFile(path)
	if err != nil {
		t.Fatal(err)
	}
	if err := errors.Join(json.Unmarshal(content, &kept), json.Unmarshal([]byte(olderSessionsHistory), &older)); err != nil {
		t.Fatal(err)
	}
	kept["shipped"] = older["shipped"]
	writeModuleFiles(t, filepath.Dir(path), map[string]string{"versions.json": jsonOf(t, kept)})
}

func TestListingModulesReadsNoFolder(t *testing.T) {
	useStandInChecker(t)
	_, _, cli := newModulesWorld(t)
	folder := makeModule(t, cli, "board")
	writeModuleFiles(t, folder, map[string]string{"board.luau": screenScript("saved and not yet taken")})
	for _, name := range []string{"board", "sessions"} {
		if listed, ok := listedModule(t, cli, name); !ok || listed.Changed || len(listed.Problems) != 0 {
			t.Fatalf("module ls says %+v of %s, want what the last take found", listed, name)
		}
	}
	if applied := runModule[protocol.ModuleApplyResult](t, cli, "module apply", command.ModuleApplyArgs{Module: "board"}); !applied.Applied || !slices.Equal(madeBy(applied.Module), []string{"agent s1", "agent s1"}) {
		t.Fatalf("module apply = %s, want version 2 made by the agent that asked", jsonOf(t, applied))
	}
}
