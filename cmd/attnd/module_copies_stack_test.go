package main_test

import (
	"io/fs"
	"maps"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

// moduleFolder maps each file of a folder to its content, with a * after the name of an executable.
func moduleFolder(t *testing.T, dir string) map[string]string {
	t.Helper()
	files := map[string]string{}
	err := filepath.WalkDir(dir, func(at string, entry fs.DirEntry, err error) error {
		if err != nil || entry.IsDir() {
			return err
		}
		info, err := entry.Info()
		if err != nil {
			return err
		}
		name, _ := filepath.Rel(dir, at)
		if info.Mode()&0o111 != 0 {
			name += "*"
		}
		files[name] = string(readFile(t, at))
		return nil
	})
	if err != nil {
		t.Fatal(err)
	}
	return files
}

func saveModuleFile(t *testing.T, path, content string, mode os.FileMode) {
	t.Helper()
	if err := os.MkdirAll(filepath.Dir(path), 0o755); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(path, []byte(content), mode); err != nil {
		t.Fatal(err)
	}
}

func TestAnAgentOnAnotherMachineChangesAModuleWithPullAndPush(t *testing.T) {
	t.Parallel()
	o := newOutpostTools(t, fakeagent.Claude)
	requireStdout(t, o.home.Attn("settings", "set", "modules_enabled", "true"), "true")
	manifest := "name = \"feed\"\ntitle = \"Feed\"\n\n[data.inbox]\n\n[data.kept]\nsaved = true\nallow = [\"person\", \"agent\"]\n\n[data.fetched]\nallow = []\n\n[data.filter]\nin = \"window\"\n\n[data.folded]\nin = \"machine\"\n\n[program.fetch]\nrun = [\"bin/fetch\"]\nwhen = \"on-call\"\n"
	source := o.home.Path("source")
	saveModuleFile(t, filepath.Join(source, "module.toml"), manifest, 0o644)
	saveModuleFile(t, filepath.Join(source, "bin", "fetch"), "#!/bin/sh\nexit 0\n", 0o755)
	saveModuleFile(t, filepath.Join(source, "bin", "data", "bytes"), "\x00\xff", 0o644)
	requireStdout(t, o.home.Attn("module", "push", source), "feed: version 1 runs now", "waits for the person: attn module start feed fetch")
	requireStdout(t, o.home.Attn("module", "show", "feed"),
		"  inbox: in memory at the home until it restarts, allow person\n",
		"  kept: saved at the home, allow person, agent\n",
		"  fetched: in memory at the home until it restarts, only its programs write it\n",
		"  filter: kept in the window until it closes or switches profile\n",
		"  folded: saved on the machine that shows it\n")
	var listed protocol.ModuleProgramsResult
	o.home.Attn("module", "programs", "feed", "--json").JSON(t, &listed)
	requireStdout(t, o.home.Attn("module", "programs", "feed"), "LOG", listed.Programs[0].Log)
	pulled := map[string]string{"module.toml": manifest, "bin/fetch*": "#!/bin/sh\nexit 0\n", "bin/data/bytes": "\x00\xff"}

	work := o.outpost.Path("work")
	session, claude := o.spawn(fakeagent.Claude, work)
	tools := claudeToolEndpoint(t, claude)
	cli := func(args ...string) string {
		t.Helper()
		ran := o.outpost.Run(testworld.Invocation{Args: args, Terminal: o.pair.App.Terminal(session), Dir: work})
		if ran.Code != 0 {
			t.Fatalf("attn %q on the outpost exited %d: %s", args, ran.Code, ran.Stderr)
		}
		return ran.Stdout
	}
	ways := []struct {
		name string
		pull func()
		push func()
	}{
		{"cli", func() { cli("module", "pull", "feed", "--to", "cli") }, func() { cli("module", "push", "cli") }},
		{"tool", func() {
			tools.structured(t, "module_pull", map[string]any{"module": "feed", "to": "tool"}, &protocol.ModulePullResult{})
		}, func() {
			tools.structured(t, "module_push", map[string]any{"folder": "tool"}, &protocol.ModulePushResult{})
		}},
	}
	version := 1
	for _, way := range ways {
		copied := filepath.Join(work, way.name)
		way.pull()
		got := moduleFolder(t, copied)
		if record := got[".attn-pull"]; !strings.Contains(record, "\"feed\"") {
			t.Fatalf("the %s's pull recorded %q in .attn-pull, want the module", way.name, record)
		}
		delete(got, ".attn-pull")
		if !maps.Equal(got, pulled) {
			t.Fatalf("the %s's pull wrote %q, want %q", way.name, got, pulled)
		}
		for _, change := range []string{"first", "second"} {
			saveModuleFile(t, filepath.Join(copied, "bin", "fetch"), "#!/bin/sh\n# "+way.name+" "+change+"\n", 0o755)
			way.push()
			version++
			var shown protocol.ModuleShowResult
			o.home.Attn("module", "show", "feed", "--json").JSON(t, &shown)
			newest := shown.Module.Versions[len(shown.Module.Versions)-1]
			if shown.Module.Running != version || newest.Version != version || newest.MadeBy.Kind != protocol.ModuleMakerKindAgent || protocol.Deref(newest.MadeBy.SessionID) != session {
				t.Fatalf("after the %s's %s push the home runs version %d, made by %+v; want version %d by session %s", way.name, change, shown.Module.Running, newest.MadeBy, version, session)
			}
			pulled["bin/fetch*"] = "#!/bin/sh\n# " + way.name + " " + change + "\n"
			if held := moduleFolder(t, protocol.Deref(shown.Module.Folder)); !maps.Equal(held, pulled) {
				t.Fatalf("after the %s's %s push the home's folder holds %q, want exactly the pushed files %q", way.name, change, slices.Sorted(maps.Keys(held)), slices.Sorted(maps.Keys(pulled)))
			}
		}
	}

	stale := o.outpost.Run(testworld.Invocation{Args: []string{"module", "push", "cli"}, Terminal: o.pair.App.Terminal(session), Dir: work})
	if stale.Code == 0 || !strings.Contains(stale.Stderr, "feed changed since this folder was pulled") {
		t.Fatalf("a push of the copy the tool's push overtook exited %d with %q, want a refusal", stale.Code, stale.Stderr)
	}
}
