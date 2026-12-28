package daemon_test

import (
	"encoding/json"
	"os"
	"path/filepath"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/client"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

type pluginWorktreeSetup struct {
	MainRepo string          `json:"main_repo"`
	Path     string          `json:"path"`
	Branch   string          `json:"branch"`
	Tip      string          `json:"tip"`
	Setup    json.RawMessage `json:"setup"`
}

type pluginRebuildable struct {
	Path string `json:"path"`
	From string `json:"from,omitempty"`
}

type pluginCaptured struct {
	Status      string              `json:"status"`
	Setup       any                 `json:"setup,omitempty"`
	Rebuildable []pluginRebuildable `json:"rebuildable,omitempty"`
	Error       string              `json:"error,omitempty"`
}

var setupSurfaces = []string{"worktree.after_create", "worktree.capture", "worktree.restore"}

// depsRepo is a repository whose worktrees get node_modules/ installed from package.json and the
// main clone's ignored .env copied in by a plugin, and a tracked web/ folder to work in.
func depsRepo(t *testing.T) (repo, env string) {
	t.Helper()
	repo = newRepo(t, "shop")
	commitFile(t, repo, ".gitignore", "node_modules/\n.env\nprivate.txt\nnotes/\n")
	commitFile(t, repo, "package.json", "{}\n")
	if err := os.MkdirAll(filepath.Join(repo, "web"), 0o755); err != nil {
		t.Fatal(err)
	}
	commitFile(t, repo, "web/app.txt", "first\n")
	pluginWorktreeOrigin(t, repo)
	env = filepath.Join(repo, ".env")
	writeFile(t, env, "TOKEN=main\n")
	return repo, env
}

func writeFile(t *testing.T, path, body string) {
	t.Helper()
	if err := os.MkdirAll(filepath.Dir(path), 0o755); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(path, []byte(body), 0o644); err != nil {
		t.Fatal(err)
	}
}

func installDeps(t *testing.T, path, env string) {
	t.Helper()
	if _, err := os.Stat(filepath.Join(path, "web", "app.txt")); err != nil {
		t.Errorf("the plugin set up %s before its files were there: %v", path, err)
	}
	writeFile(t, filepath.Join(path, "node_modules", ".package-lock.json"), "{}\n")
	writeFile(t, filepath.Join(path, "node_modules", "left-pad", "index.js"), "module.exports = 1\n")
	body, err := os.ReadFile(env)
	if err != nil {
		t.Fatal(err)
	}
	writeFile(t, filepath.Join(path, ".env"), string(body))
}

// createSetUpWorktree makes branch's worktree through attn while plugin's after_create hook installs
// its dependencies.
func createSetUpWorktree(t *testing.T, app *testworld.Peer, plugin *pluginPeer, repo, branch, env string) string {
	t.Helper()
	path := filepath.Join(filepath.Dir(repo), filepath.Base(repo)+"--"+branch)
	app.Send(protocol.CreateWorktreeMessage{Cmd: protocol.CmdCreateWorktree, MainRepo: repo, Branch: branch, Path: protocol.Ptr(path)})
	var created pluginWorktreeCreated
	id := plugin.expect("worktree.after_create", &created)
	installDeps(t, created.Path, env)
	plugin.answer(id, struct{}{})
	result := testworld.Await(app, protocol.EventCreateWorktreeResult, func(r protocol.CreateWorktreeResultMessage) bool { return protocol.Deref(r.Path) == path })
	if !result.Success {
		t.Fatalf("create worktree %s: %s", branch, protocol.Deref(result.Error))
	}
	return path
}

func deleteAnswering(t *testing.T, app *testworld.Peer, plugin *pluginPeer, path string, capture func(pluginWorktreeSetup) pluginCaptured) protocol.DeleteWorktreeResultMessage {
	t.Helper()
	app.Send(protocol.DeleteWorktreeMessage{Cmd: protocol.CmdDeleteWorktree, Path: path})
	var asked pluginWorktreeSetup
	id := plugin.expect("worktree.capture", &asked)
	if asked.Path != path {
		t.Errorf("the plugin was asked to capture %s, want %s", asked.Path, path)
	}
	plugin.answer(id, capture(asked))
	return testworld.Await(app, protocol.EventDeleteWorktreeResult, func(r protocol.DeleteWorktreeResultMessage) bool { return r.Path == path })
}

func putBackAt(app *testworld.Peer, repo, branch, path string) {
	app.Send(protocol.CreateWorktreeFromBranchMessage{Cmd: protocol.CmdCreateWorktreeFromBranch, MainRepo: repo, Branch: branch, Path: protocol.Ptr(path)})
}

func awaitPutBack(app *testworld.Peer, path string) protocol.CreateWorktreeResultMessage {
	return testworld.Await(app, protocol.EventCreateWorktreeResult, func(r protocol.CreateWorktreeResultMessage) bool {
		return protocol.Deref(r.Path) == path || (!r.Success && protocol.Deref(r.Path) == "")
	})
}

func TestAPluginThatSetAWorktreeUpSavesItsSetupAndSetsItUpAgainOnReturn(t *testing.T) {
	w := newWorld(t)
	app := w.App()
	repo, env := depsRepo(t)
	plugin := connectPlugin(t, w, "deps", setupSurfaces...)
	path := createSetUpWorktree(t, app, plugin, repo, "feat/deps", env)
	tip := strings.TrimSpace(runGit(t, path, "rev-parse", "HEAD"))

	deleted := deleteAnswering(t, app, plugin, path, func(asked pluginWorktreeSetup) pluginCaptured {
		if asked.MainRepo != repo || asked.Branch != "feat/deps" || asked.Tip != tip {
			t.Errorf("capture was asked %+v, want %s on feat/deps at %s", asked, repo, tip)
		}
		return pluginCaptured{Status: "handled", Setup: map[string]string{"lockfile": "abc"},
			Rebuildable: []pluginRebuildable{{Path: "node_modules"}, {Path: ".env", From: env}}}
	})
	if !deleted.Success {
		t.Fatalf("deleting the set-up worktree answered %+v (%s), want it saved and removed", deleted, protocol.Deref(deleted.Error))
	}
	if _, err := os.Stat(path); !os.IsNotExist(err) {
		t.Fatalf("the removed worktree is still on disk: %v", err)
	}
	if refs := savedCheckoutRefs(t, repo); len(refs) != 1 {
		t.Fatalf("saved checkout refs = %v, want one", refs)
	}

	putBackAt(app, repo, "feat/deps", path)
	var restore pluginWorktreeSetup
	id := plugin.expect("worktree.restore", &restore)
	if restore.Path != path || restore.Branch != "feat/deps" || restore.Tip != tip || string(restore.Setup) != `{"lockfile":"abc"}` {
		t.Errorf("restore was asked %+v (setup %s), want %s on feat/deps at %s with the captured setup", restore, restore.Setup, path, tip)
	}
	installDeps(t, path, env)
	plugin.answer(id, map[string]string{"status": "handled"})
	if result := awaitPutBack(app, path); !result.Success {
		t.Fatalf("putting the worktree back answered %s", protocol.Deref(result.Error))
	}
	for name, want := range map[string]string{"web/app.txt": "first\n", ".env": "TOKEN=main\n", "node_modules/left-pad/index.js": "module.exports = 1\n"} {
		if body, err := os.ReadFile(filepath.Join(path, name)); err != nil || string(body) != want {
			t.Errorf("%s came back as %q, %v; want %q", name, body, err, want)
		}
	}
	if refs := savedCheckoutRefs(t, repo); len(refs) != 0 {
		t.Errorf("saved checkout refs after the return = %v, want none", refs)
	}

	again := deleteAnswering(t, app, plugin, path, func(pluginWorktreeSetup) pluginCaptured {
		return pluginCaptured{Status: "handled", Rebuildable: []pluginRebuildable{{Path: "node_modules"}, {Path: ".env", From: env}}}
	})
	if !again.Success {
		t.Errorf("the returned worktree no longer names the plugin that set it up: deleting it answered %s", protocol.Deref(again.Error))
	}
}

func TestAFailedSetupNeverHandsOverAHalfReturnedWorktreeAndTheNextUseReplaysIt(t *testing.T) {
	w := newWorld(t)
	app := w.App()
	repo, env := depsRepo(t)
	plugin := connectPlugin(t, w, "deps", setupSurfaces...)
	path := createSetUpWorktree(t, app, plugin, repo, "feat/flaky", env)
	if deleted := deleteAnswering(t, app, plugin, path, func(pluginWorktreeSetup) pluginCaptured {
		return pluginCaptured{Status: "handled", Rebuildable: []pluginRebuildable{{Path: "node_modules"}, {Path: ".env", From: env}}}
	}); !deleted.Success {
		t.Fatalf("delete: %s", protocol.Deref(deleted.Error))
	}

	for _, fail := range []struct {
		name, reason string
		source       func()
		answer       func(id json.RawMessage)
	}{
		{name: "an error answer", answer: func(id json.RawMessage) {
			plugin.answer(id, map[string]string{"status": "error", "error": "registry unreachable"})
		}},
		{name: "a decline", answer: func(id json.RawMessage) { plugin.answer(id, map[string]string{"status": "decline"}) }},
		{name: "a failed call", answer: func(id json.RawMessage) { plugin.fail(id, "boom") }},
		{name: "a handled answer that did not make node_modules again", answer: func(id json.RawMessage) {
			installDeps(t, path, env)
			if err := os.RemoveAll(filepath.Join(path, "node_modules")); err != nil {
				t.Fatal(err)
			}
			plugin.answer(id, map[string]string{"status": "handled"})
		}},
		{name: "a handled answer that left .env different", answer: func(id json.RawMessage) {
			writeFile(t, filepath.Join(path, ".env"), "TOKEN=other\n")
			plugin.answer(id, map[string]string{"status": "handled"})
		}},
		{name: "a source deleted since the removal", reason: env + " is gone",
			source: func() {
				if err := os.Remove(env); err != nil {
					t.Fatal(err)
				}
			},
			answer: func(id json.RawMessage) {
				writeFile(t, filepath.Join(path, "node_modules", ".package-lock.json"), "{}\n")
				plugin.answer(id, map[string]string{"status": "handled"})
			}},
	} {
		if fail.source != nil {
			fail.source()
		}
		putBackAt(app, repo, "feat/flaky", path)
		id := plugin.expect("worktree.restore", nil)
		writeFile(t, filepath.Join(path, "node_modules", "half", "index.js"), "half\n")
		fail.answer(id)
		if result := awaitPutBack(app, path); result.Success || !strings.Contains(protocol.Deref(result.Error), "stays saved") ||
			!strings.Contains(protocol.Deref(result.Error), fail.reason) {
			t.Errorf("%s: putting it back answered %+v (%s), want it refused and still saved, saying %q", fail.name, result, protocol.Deref(result.Error), fail.reason)
		}
		writeFile(t, env, "TOKEN=main\n")
		if _, err := os.Stat(path); !os.IsNotExist(err) {
			t.Errorf("%s: a half set-up worktree was left at %s: %v", fail.name, path, err)
		}
		if refs := savedCheckoutRefs(t, repo); len(refs) != 1 {
			t.Errorf("%s: saved checkout refs = %v, want the one saved", fail.name, refs)
		}
		if _, listed := pluginWorktreeListedOn(app, repo, path); listed {
			t.Errorf("%s: the app lists the half-returned worktree", fail.name)
		}
	}

	putBackAt(app, repo, "feat/flaky", path)
	id := plugin.expect("worktree.restore", nil)
	installDeps(t, path, env)
	plugin.answer(id, map[string]string{"status": "handled"})
	if result := awaitPutBack(app, path); !result.Success {
		t.Fatalf("the replayed return answered %s", protocol.Deref(result.Error))
	}
	if body, err := os.ReadFile(filepath.Join(path, "web", "app.txt")); err != nil || string(body) != "first\n" {
		t.Errorf("web/app.txt came back as %q, %v", body, err)
	}
	if _, err := os.Stat(filepath.Join(path, "node_modules", "half")); !os.IsNotExist(err) {
		t.Errorf("a failed attempt's files survived into the returned worktree: %v", err)
	}
}

func TestAWorktreeStaysWhenItsSetupCannotBeSavedWhole(t *testing.T) {
	w := newWorld(t)
	app := w.App()
	repo, env := depsRepo(t)
	installPluginTheTestPlays(t, w, "deps")
	plugin := connectPlugin(t, w, "deps", setupSurfaces...)
	outside := filepath.Join(filepath.Dir(repo), "outside")
	if err := os.MkdirAll(outside, 0o755); err != nil {
		t.Fatal(err)
	}
	full := []pluginRebuildable{{Path: "node_modules"}, {Path: ".env", From: env}}

	for _, row := range []struct {
		name, reason string
		prepare      func(path string)
		capture      pluginCaptured
		captureAt    func(path string) pluginCaptured
	}{
		{name: "a decline from the plugin that set it up", reason: "declined",
			capture: pluginCaptured{Status: "decline"}},
		{name: "an error", reason: "lockfile unreadable",
			capture: pluginCaptured{Status: "error", Error: "lockfile unreadable"}},
		{name: "an ignored file no one makes again", reason: "ignored private.txt",
			prepare: func(path string) { writeFile(t, filepath.Join(path, "private.txt"), "mine\n") },
			capture: pluginCaptured{Status: "handled", Rebuildable: full}},
		{name: "a rebuildable folder of private files", reason: "ignored notes/",
			prepare: func(path string) { writeFile(t, filepath.Join(path, "notes", "secret.txt"), "mine\n") },
			capture: pluginCaptured{Status: "handled", Rebuildable: append([]pluginRebuildable{{Path: "notes"}}, full...)}},
		{name: "a rebuildable file with no source", reason: "names no source",
			capture: pluginCaptured{Status: "handled", Rebuildable: []pluginRebuildable{{Path: "node_modules"}, {Path: ".env"}}}},
		{name: "a source holding other bytes", reason: "same bytes",
			prepare: func(path string) { writeFile(t, filepath.Join(path, ".env"), "TOKEN=edited\n") },
			capture: pluginCaptured{Status: "handled", Rebuildable: full}},
		{name: "a file that is its own source", reason: "inside the checkout",
			captureAt: func(path string) pluginCaptured {
				return pluginCaptured{Status: "handled", Rebuildable: []pluginRebuildable{{Path: "node_modules"}, {Path: ".env", From: filepath.Join(path, ".env")}}}
			}},
		{name: "a path outside the checkout", reason: "not a path inside the checkout",
			capture: pluginCaptured{Status: "handled", Rebuildable: append([]pluginRebuildable{{Path: "../outside"}}, full...)}},
		{name: "a path through a link", reason: "through the link",
			prepare: func(path string) {
				if err := os.Symlink(outside, filepath.Join(path, "node_modules", "cache")); err != nil {
					t.Fatal(err)
				}
			},
			capture: pluginCaptured{Status: "handled", Rebuildable: append([]pluginRebuildable{{Path: "node_modules/cache/x"}}, full...)}},
	} {
		branch := "feat/" + strings.ReplaceAll(row.name, " ", "-")
		path := createSetUpWorktree(t, app, plugin, repo, branch, env)
		if row.prepare != nil {
			row.prepare(path)
		}
		result := deleteAnswering(t, app, plugin, path, func(pluginWorktreeSetup) pluginCaptured {
			if row.captureAt != nil {
				return row.captureAt(path)
			}
			return row.capture
		})
		if result.Success || result.ReasonKind != "kept" || !strings.Contains(protocol.Deref(result.Error), row.reason) {
			t.Errorf("%s: deleting answered %+v (%s), want it kept saying %q", row.name, result, protocol.Deref(result.Error), row.reason)
		}
		if _, err := os.Stat(filepath.Join(path, "node_modules", "left-pad", "index.js")); err != nil {
			t.Errorf("%s: the kept worktree lost its dependencies: %v", row.name, err)
		}
		if refs := savedCheckoutRefs(t, repo); len(refs) != 0 {
			t.Errorf("%s: the kept worktree left saved checkout refs %v", row.name, refs)
		}
	}

	path := createSetUpWorktree(t, app, plugin, repo, "feat/plugin-gone", env)
	plugin.hangUp()
	awaitPluginShown(app, "deps", func(p protocol.PluginInfo) bool { return !p.Connected })
	result := deleteThroughAttn(t, app, path)
	if result.Success || result.ReasonKind != "kept" || !strings.Contains(protocol.Deref(result.Error), "not connected") {
		t.Errorf("deleting while the plugin that set it up is gone answered %+v (%s), want it kept until the plugin is back", result, protocol.Deref(result.Error))
	}
	if _, err := os.Stat(path); err != nil {
		t.Errorf("the kept worktree is gone: %v", err)
	}
}

func TestAPluginThatCannotSetAWorktreeUpAgainKeepsOnlyWhatItMayHaveSetUp(t *testing.T) {
	t.Setenv("ATTN_WORKTREE_SWEEP_IDLE_DAYS", "0")
	w := newWorld(t, fakeagent.Codex)
	app, cli := w.App(), w.Client()
	repo := newRepo(t, "shop")
	pluginWorktreeOrigin(t, repo)
	madeBefore := filepath.Join(filepath.Dir(repo), "made-by-hand")
	runGit(t, repo, "worktree", "add", "-q", "-b", "feat/by-hand", madeBefore)
	w.SetCodexFolderTrust(madeBefore, "trusted")
	worked := w.Spawn(app, fakeagent.Codex, madeBefore)
	w.Launched(worked)
	closeSession(t, cli, worked, "done for now")
	awaitClosed(app, worked)
	provider := connectPlugin(t, w, "custom-delete-provider", "worktree.delete")
	attnMade := createWorktree(t, app, repo, "feat-attn-made")
	refreshWorktrees(t, cli)
	swept := testworld.Await(app, protocol.EventWorktreeSwept, func(e protocol.WebSocketEvent) bool {
		return e.SweepEntry != nil && e.SweepEntry.Path == attnMade
	}).SweepEntry
	if swept.Action != "removed" {
		t.Errorf("the sweep recorded %s (%s) for the worktree attn made without the plugin, want it removed", swept.Action, protocol.Deref(swept.Reason))
	}
	kept := sweepAwaitState(app, madeBefore, func(wt protocol.Worktree) bool { return protocol.Deref(wt.SweepStatus) == "kept_unsaveable" })
	if !strings.Contains(protocol.Deref(kept.SweepReason), "does not handle worktree.capture") {
		t.Errorf("the sweep keeps the worktree attn did not make for %q, want the plugin that may have set it up named", protocol.Deref(kept.SweepReason))
	}
	result := deleteThroughAttn(t, app, madeBefore)
	if result.Success || result.ReasonKind != "kept" || !strings.Contains(protocol.Deref(result.Error), "does not handle worktree.capture") {
		t.Errorf("deleting a worktree attn did not see made answered %+v (%s), want it kept for the plugin that may have set it up", result, protocol.Deref(result.Error))
	}
	if _, err := os.Stat(madeBefore); err != nil {
		t.Errorf("the kept worktree is gone: %v", err)
	}
	select {
	case asked := <-provider.inbox:
		t.Errorf("the delete provider was asked %s %s; want it never asked", asked.Method, asked.Params)
	default:
	}
}

func TestAReturnCopiesASourceThatChangedSinceTheSaveAndSaysSo(t *testing.T) {
	w := newWorld(t, fakeagent.Codex)
	app, cli := w.App(), w.Client()
	repo := reopenRepoWithOrigin(t)
	commitFile(t, repo, ".gitignore", ".env\n")
	runGit(t, repo, "push", "-q", "origin", "main")
	env := filepath.Join(repo, ".env")
	writeFile(t, env, "TOKEN=main\n")
	plugin := connectPlugin(t, w, "deps", setupSurfaces...)
	saved := closedNestedSession(t, w.World, app, cli, repo, "feat/rotated")
	writeFile(t, filepath.Join(saved.worktree, ".env"), "TOKEN=main\n")
	if deleted := deleteAnswering(t, app, plugin, saved.worktree, func(pluginWorktreeSetup) pluginCaptured {
		return pluginCaptured{Status: "handled", Rebuildable: []pluginRebuildable{{Path: ".env", From: env}}}
	}); !deleted.Success {
		t.Fatalf("delete: %s", protocol.Deref(deleted.Error))
	}

	writeFile(t, env, "TOKEN=rotated\n")
	want := ".env comes back with the current bytes of " + env + ", which changed since the worktree was saved"
	if verdict := reopenVerdict(t, cli, saved.session); !verdict.Reopenable || !strings.Contains(protocol.Deref(verdict.Warning), want) {
		t.Errorf("verdict after the source changed: %+v (warning %q), want a reopen warning %q", verdict, protocol.Deref(verdict.Warning), want)
	}
	reopened := make(chan error, 1)
	go func() {
		_, err := cli.SessionReopen(client.SessionReopenOptions{SessionID: protocol.SessionID(saved.session)})
		reopened <- err
	}()
	id := plugin.expect("worktree.restore", nil)
	writeFile(t, filepath.Join(saved.worktree, ".env"), "TOKEN=rotated\n")
	plugin.answer(id, map[string]string{"status": "handled"})
	if err := <-reopened; err != nil {
		t.Fatalf("reopen after the source changed: %v", err)
	}
	if resumed := w.Launched(saved.session); resumed.Cwd != saved.cwd {
		t.Errorf("resumed in %s, want %s", resumed.Cwd, saved.cwd)
	}
	if body, err := os.ReadFile(filepath.Join(saved.worktree, ".env")); err != nil || string(body) != "TOKEN=rotated\n" {
		t.Errorf(".env came back as %q, %v; want the source's current bytes", body, err)
	}
}
