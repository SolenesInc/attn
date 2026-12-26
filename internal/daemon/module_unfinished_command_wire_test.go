package daemon_test

import (
	"maps"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/command"
	"github.com/victorarias/attn/internal/protocol"
)

const (
	handledManifest = `name  = "desk"
title = "Desk"

[program.worker]
run  = ["./worker"]
when = "on-call"

[command.preview]
title   = "Preview the desk"
effect  = "read"
allow   = ["person"]
program = "worker"
`
	handledBy = "program = \"worker\"\n"
)

func namesPreviewsMissingProgram(text string) bool {
	return strings.Contains(text, "command.preview: program is required") && strings.Contains(text, "[command.preview]")
}

func TestACommandWithoutAProgramNeverReplacesTheRunningModule(t *testing.T) {
	w, app, cli := newModulesWorld(t)
	w.closeWatchWindows()
	copied := w.Path("copies", "desk")
	unfinished := map[string]string{
		"no program":   strings.Replace(handledManifest, handledBy, "", 1),
		"an empty one": strings.Replace(handledManifest, handledBy, "program = \"\"\n", 1),
		"a blank one":  strings.Replace(handledManifest, handledBy, "program = \" \\t\"\n", 1),
	}
	refused := func(what string) {
		t.Helper()
		code, message := refusedModule(t, cli, "module push", command.ModulePushArgs{Folder: copied})
		if code != "bad_manifest" || !namesPreviewsMissingProgram(message) {
			t.Fatalf("a push of a command with %s = %s %q, want bad_manifest naming command.preview and its program", what, code, message)
		}
	}
	for what, manifest := range unfinished {
		writeModuleFiles(t, copied, map[string]string{"module.toml": manifest})
		refused(what)
		if listed, ok := listedModule(t, cli, "desk"); ok {
			t.Fatalf("a first version whose command has %s left %+v, want no module", what, listed)
		}
	}

	good := map[string]string{"module.toml": handledManifest}
	writeModuleFiles(t, copied, good)
	pushModule(t, cli, copied)
	folder := moduleFolder(t, cli, "desk")
	for what, manifest := range unfinished {
		writeModuleFiles(t, copied, map[string]string{"module.toml": manifest})
		refused(what)
		if shown := shownModule(t, cli, "desk"); shown.Running != 1 || shown.Changed || !maps.Equal(readModuleFiles(t, folder), good) {
			t.Fatalf("a refused push of a command with %s left %+v, want version 1 and its files", what, shown)
		}
	}

	mark := len(app.Log())
	saved := map[string]string{"module.toml": unfinished["no program"]}
	writeModuleFiles(t, folder, saved)
	problems := awaitModuleFolder(app, mark, "desk", hasProblems).Problems
	if len(problems) != 1 || protocol.Deref(problems[0].File) != "module.toml" || !namesPreviewsMissingProgram(problems[0].Text) {
		t.Fatalf("a save of a command with no program has the problems %+v, want one in module.toml naming command.preview", problems)
	}
	if shown := shownModule(t, cli, "desk"); shown.Running != 1 || len(shown.Versions) != 1 || !maps.Equal(readModuleFiles(t, folder), saved) {
		t.Fatalf("after that save module show says %+v, want version 1 running and the save still in the folder", shown)
	}

	mark = len(app.Log())
	writeModuleFiles(t, folder, map[string]string{"module.toml": strings.Replace(handledManifest, "Preview the desk", "Preview it", 1)})
	if offered := awaitModuleSource(app, mark, "desk", 2).Commands; len(offered) != 1 || offered[0].Title != "Preview it" {
		t.Fatalf("the corrected save offers the app %+v, want preview", offered)
	}
}

func TestAModuleRunningACommandWithoutAProgramStaysAcrossAnUpgrade(t *testing.T) {
	w, app, cli := newModulesWorld(t)
	w.closeWatchWindows()
	copied := w.Path("copies", "desk")
	writeModuleFiles(t, copied, map[string]string{"module.toml": handledManifest})
	pushModule(t, cli, copied)
	second := strings.Replace(handledManifest, "\"Desk\"", "\"Desk 2\"", 1)
	writeModuleFiles(t, copied, map[string]string{"module.toml": second})
	pushModule(t, cli, copied)
	folder := moduleFolder(t, cli, "desk")
	unfinished := strings.Replace(second, handledBy, "", 1)

	w.stop()
	changeStoredFile(t, folder, second, unfinished)
	writeModuleFiles(t, folder, map[string]string{"module.toml": unfinished})
	w.start()
	app, cli = w.App(), w.Client()
	placeSessions(t, w, app, cli, "s1")

	if offered := loadedModule(t, awaitEveryModule(app, 0), "desk", 2).Commands; len(offered) != 0 {
		t.Fatalf("the version an earlier attn took offers the app %+v, want no command", offered)
	}
	if code, message := refusedModule(t, cli, "module run", command.ModuleRunArgs{Module: "desk", Command: "preview"}); code != "not_declared" {
		t.Fatalf("a run of that command = %s %q, want not_declared", code, message)
	}
	shown := shownModule(t, cli, "desk")
	if shown.Running != 2 || len(shown.Problems) != 1 || !namesPreviewsMissingProgram(shown.Problems[0].Text) {
		t.Fatalf("after the upgrade module show says %+v, want version 2 running and its folder's problem", shown)
	}
	if kept := readModuleFiles(t, folder)["module.toml"]; kept != unfinished {
		t.Fatalf("after the upgrade the folder holds %q, want the person's file", kept)
	}

	mark := len(app.Log())
	undone := runModule[protocol.ModuleUndoResult](t, cli, "module undo", command.ModuleUndoArgs{Module: "desk"}).Module
	if undone.Running != 1 || len(undone.Problems) != 0 {
		t.Fatalf("undo = %+v, want version 1 running with no problem", undone)
	}
	if offered := awaitModuleSource(app, mark, "desk", 1).Commands; len(offered) != 1 {
		t.Fatalf("after undo the app is offered %+v, want preview", offered)
	}
}
