package daemon_test

import (
	"errors"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"testing"

	"github.com/google/uuid"
	"github.com/victorarias/attn/internal/client"
	"github.com/victorarias/attn/internal/command"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func TestTheAppsStartNamingNoProgramStartsAChangedProgramAndLeavesARunningOneAsItIs(t *testing.T) {
	w := newWorld(t)
	app, cli := w.App(), w.Client()
	placeSessions(t, w, app, cli, "s1")
	setSetting(t, app, "modules_enabled", "true")
	ctl := newFeedModule(t, w, cli)
	folder := protocol.Deref(runModule[protocol.ModuleResult](t, cli, "module edit", command.ModuleEditArgs{Module: "feed"}).Module.Folder)
	writeModuleFiles(t, folder, map[string]string{"module.toml": feedManifest + pollProgram, "poll": pollScript})
	if err := os.Chmod(filepath.Join(folder, "poll"), 0o755); err != nil {
		t.Fatal(err)
	}
	runModule[protocol.ModuleApplyResult](t, cli, "module apply", command.ModuleApplyArgs{Module: "feed"})
	mark := len(app.Log())
	asPerson[protocol.ModuleProgramsResult](t, cli, "module start", command.ModuleStartArgs{Module: "feed"})
	pid := awaitAdapterPID(app, mark)
	awaitPolled(app, mark)

	mark = len(app.Log())
	writeModuleFiles(t, folder, map[string]string{"module.toml": feedManifest + strings.Replace(pollProgram, `"1m"`, `"2m"`, 1)})
	runModule[protocol.ModuleApplyResult](t, cli, "module apply", command.ModuleApplyArgs{Module: "feed"})
	awaitScreenPrograms(app, mark, screenPrograms{"adapter": protocol.ModuleProgramStatusStarted, "poll": protocol.ModuleProgramStatusChanged})

	mark = len(app.Log())
	requestID := uuid.NewString()
	started := testworld.Request(app, protocol.ModuleProgramSetMessage{Cmd: protocol.CmdModuleProgramSet, Module: "feed", Running: true, RequestID: protocol.Ptr(requestID)},
		protocol.EventModuleProgramSetResult, func(m protocol.ModuleProgramSetResultEvent) bool { return protocol.Deref(m.RequestID) == requestID })
	if !started.Success {
		t.Fatalf("module_program_set naming no program = %+v, want it to start feed's programs", started)
	}
	awaitScreenPrograms(app, mark, screenPrograms{"adapter": protocol.ModuleProgramStatusStarted, "poll": protocol.ModuleProgramStatusStarted})
	awaitPolled(app, mark)
	if alive := alivePIDs(t, ctl); !slices.Equal(alive, []int{pid}) {
		t.Fatalf("adapter processes after the start = %v, want the one that ran before, %d, and no other", alive, pid)
	}
}

func TestModuleFilesNamesTheFolderAProgramFindsAlsoBeforeItExistsAndRefusesAnUnknownModule(t *testing.T) {
	w := newWorld(t)
	app, cli := w.App(), w.Client()
	placeSessions(t, w, app, cli, "s1")
	setSetting(t, app, "modules_enabled", "true")
	newFeedModule(t, w, cli)

	files := runModule[protocol.ModuleFilesResult](t, cli, "module files", command.ModuleFilesArgs{Module: "feed"}).Path
	if _, err := os.Stat(files); !errors.Is(err, os.ErrNotExist) {
		t.Fatalf("stat %s before any program ran = %v, want it not made yet", files, err)
	}

	mark := len(app.Log())
	asPerson[protocol.ModuleProgramsResult](t, cli, "module start", command.ModuleStartArgs{Module: "feed", Program: "adapter"})
	awaitAdapterPID(app, mark)
	if found := programFiles(t, cli); found != files {
		t.Fatalf("the program found ATTN_MODULE_FILES = %q, want what module files printed, %q", found, files)
	}

	var out protocol.ModuleFilesResult
	err := cli.RunCommand("module files", "", command.ModuleFilesArgs{Module: "nope"}, &out)
	var refusal *client.DaemonError
	if !errors.As(err, &refusal) || refusal.Code != "not_found" {
		t.Fatalf("module files nope = %v, want a not_found refusal", err)
	}
}
