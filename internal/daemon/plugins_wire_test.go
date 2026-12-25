package daemon_test

import (
	"io"
	"os"
	"path/filepath"
	"slices"
	"strconv"
	"strings"
	"syscall"
	"testing"
	"time"

	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/stepclock"
	"github.com/victorarias/attn/internal/supervise"
	"github.com/victorarias/attn/internal/testworld"
)

const (
	pluginsIdle  = "#!/bin/sh\nexec sleep 3600\n"
	pluginsCrash = "#!/bin/sh\nexit 17\n"
)

func TestALinkedPluginIsListedAndUninstallingKeepsTheCheckout(t *testing.T) {
	w := newWorld(t)
	app := w.App()
	checkout := pluginsCheckout(t, w.Path("checkouts", "worktree-provider"), "worktree-provider", "0.1.0", pluginsIdle)

	pluginsAct(t, app, protocol.InstallPluginMessage{Cmd: protocol.CmdInstallPlugin, Source: checkout, Link: protocol.Ptr(true)}, "link", "worktree-provider")
	pluginsListed(app, "worktree-provider linked to its checkout", func(plugins []protocol.PluginInfo) bool {
		p, ok := pluginsNamed(plugins, "worktree-provider")
		return ok && protocol.Deref(p.LinkTarget) == checkout && p.Running
	})

	pluginsAct(t, app, protocol.UninstallPluginMessage{Cmd: protocol.CmdUninstallPlugin, Name: "worktree-provider"}, "uninstall", "worktree-provider")
	pluginsListed(app, "no worktree-provider", func(plugins []protocol.PluginInfo) bool {
		_, ok := pluginsNamed(plugins, "worktree-provider")
		return !ok
	})
	if _, err := os.Lstat(filepath.Join(w.Dir, "plugins", "worktree-provider")); !os.IsNotExist(err) {
		t.Errorf("the link survived the uninstall: %v", err)
	}
	if _, err := os.Stat(filepath.Join(checkout, "attn-plugin.toml")); err != nil {
		t.Errorf("uninstalling touched the checkout: %v", err)
	}
}

func TestAPluginsPriorityOrdersTheListAndSurvivesARestart(t *testing.T) {
	w := newWorld(t)
	app := w.App()
	for _, name := range []string{"alpha-provider", "beta-provider"} {
		checkout := pluginsCheckout(t, w.Path("checkouts", name), name, "0.1.0", pluginsIdle)
		pluginsAct(t, app, protocol.InstallPluginMessage{Cmd: protocol.CmdInstallPlugin, Source: checkout, Link: protocol.Ptr(true)}, "link", name)
	}
	betaFirst := func(plugins []protocol.PluginInfo) bool {
		return len(plugins) == 2 && plugins[0].Name == "beta-provider" && plugins[0].Priority == 50 && plugins[1].Name == "alpha-provider"
	}

	pluginsAct(t, app, protocol.SetPluginPriorityMessage{Cmd: protocol.CmdSetPluginPriority, Name: "beta-provider", Priority: 50}, "set_priority", "beta-provider")
	pluginsListed(app, "beta-provider first at priority 50", betaFirst)

	w.restart()
	pluginsListed(w.App(), "beta-provider still first at priority 50 after a restart", betaFirst)
}

func TestAPluginThatNeverStaysUpIsParkedWithACriticalNotificationThatSurvivesARestart(t *testing.T) {
	advancesInStepsOf(t, time.Second)
	inWorld(t, func(t *testing.T, w *world) {
		app := w.App()
		checkout := pluginsCheckout(t, w.Path("checkouts", "looper"), "looper", "0.1.0", pluginsCrash)
		pluginsAct(t, app, protocol.InstallPluginMessage{Cmd: protocol.CmdInstallPlugin, Source: checkout, Link: protocol.Ptr(true)}, "link", "looper")
		backingOff := testworld.Await(app, protocol.EventPluginsUpdated, func(m protocol.PluginsUpdatedMessage) bool {
			p, ok := pluginsNamed(m.Plugins, "looper")
			return ok && protocol.Deref(p.RuntimePhase) == "backoff"
		})
		if p, _ := pluginsNamed(backingOff.Plugins, "looper"); protocol.Deref(p.RestartAttempt) != 1 || protocol.Deref(p.NextRestartAt) == "" || !strings.Contains(protocol.Deref(p.LastExit), "exit status 17") || p.RuntimeState != "degraded" {
			t.Errorf("the exited plugin is listed %s on attempt %d, next restart %q, last exit %q; want it degraded on its first backoff with a next restart time and exit status 17", p.RuntimeState, protocol.Deref(p.RestartAttempt), protocol.Deref(p.NextRestartAt), protocol.Deref(p.LastExit))
		}

		w.advance(3 * time.Minute)
		parked := pluginsListed(app, "looper parked", func(plugins []protocol.PluginInfo) bool {
			p, ok := pluginsNamed(plugins, "looper")
			return ok && protocol.Deref(p.RuntimePhase) == "parked"
		})
		if p, _ := pluginsNamed(parked, "looper"); p.RuntimeState != "parked" || p.NextRestartAt != nil {
			t.Errorf("the parked plugin is listed %s with next restart %v, want parked with none scheduled", p.RuntimeState, protocol.Deref(p.NextRestartAt))
		}

		w.restart()
		var notes []protocol.Notification
		for _, n := range listNotifications(w.App()).Notifications {
			if n.Kind == "plugin_parked" {
				notes = append(notes, n)
			}
		}
		if len(notes) != 1 || notes[0].Severity != "critical" || !strings.Contains(notes[0].Title, "looper") || !strings.Contains(notes[0].Detail, "exit status 17") {
			t.Errorf("after a restart the plugin notifications are %+v, want one critical note naming looper and its last exit", notes)
		}
	})
}

func TestAReplacementPluginHasUntilTheStartDeadlineToConnect(t *testing.T) {
	w := newWorld(t)
	app := w.App()
	replacement := pluginsReplacing(t, w, app)

	generation := replacement.awaitStart()
	w.advance(supervise.StartDeadline - time.Second)
	connectPluginWith(t, w, "provider", pluginHelloParams("provider", pluginWireAPIVersion, generation))

	if result := replacement.result(); !result.Success {
		t.Fatalf("replacing a plugin with one that connected 1s before the start deadline answered %q, want success", protocol.Deref(result.Error))
	}
	pluginsListed(app, "provider 0.2.0 connected", func(plugins []protocol.PluginInfo) bool {
		p, ok := pluginsNamed(plugins, "provider")
		return ok && p.Version == "0.2.0" && p.Connected
	})
}

func TestAReplacementPluginThatNeverConnectsIsTakenBackAtTheStartDeadline(t *testing.T) {
	w := newWorld(t)
	app := w.App()
	replacement := pluginsReplacing(t, w, app)

	replacement.awaitStart()
	w.advance(supervise.StartDeadline)
	restored := replacement.awaitStart()
	connectPluginWith(t, w, "provider", pluginHelloParams("provider", pluginWireAPIVersion, restored))

	result := replacement.result()
	reason := protocol.Deref(result.Error)
	if result.Success || !strings.Contains(reason, "stopped after 1m0s without a connection") || !strings.HasSuffix(reason, "; restored the previous copy") {
		t.Fatalf("replacing a plugin with one that never connects answered success=%t %q, want a refusal that names the missing connection and the restored copy", result.Success, reason)
	}
	pluginsListed(app, "provider 0.1.0 connected", func(plugins []protocol.PluginInfo) bool {
		p, ok := pluginsNamed(plugins, "provider")
		return ok && p.Version == "0.1.0" && p.Connected
	})
}

func TestAReplacedPluginAnswersOnceItsRunningSessionTakesInputAgain(t *testing.T) {
	w := newWorld(t)
	app := w.App()
	plugin := pluginsInstalled(t, w, app)
	session := plugin.runSession(app)

	plugin.replace()
	returned := dialStartedDriver(t, w.DialUnix, "provider", plugin.awaitStart())
	w.awaitArmedSince(pluginsHarnessReturnTimer, plugin.armings)
	select {
	case result := <-plugin.answers:
		t.Fatalf("the replacement answered success=%t %q before the new copy registered its harness", result.Success, protocol.Deref(result.Error))
	default:
	}
	returned.register(string(scriptedAgent), pluginsDirectInput)

	if result := plugin.result(); !result.Success {
		t.Fatalf("replacing a plugin whose harness came back answered %q, want success", protocol.Deref(result.Error))
	}
	pluginsTakesInput(t, app, returned, session)
}

func TestAReplacementPluginThatNeverRegistersTheHarnessOfARunningSessionIsTakenBack(t *testing.T) {
	w := newWorld(t)
	app := w.App()
	plugin := pluginsInstalled(t, w, app)
	session := plugin.runSession(app)

	plugin.replace()
	dialStartedDriver(t, w.DialUnix, "provider", plugin.awaitStart())
	w.awaitArmedSince(pluginsHarnessReturnTimer, plugin.armings)
	w.advance(supervise.StartDeadline)
	restored := dialStartedDriver(t, w.DialUnix, "provider", plugin.awaitStart())
	restored.register(string(scriptedAgent), pluginsDirectInput)

	result := plugin.result()
	reason := protocol.Deref(result.Error)
	if result.Success || !strings.Contains(reason, `did not register harness "snipe"`) || !strings.HasSuffix(reason, "; restored the previous copy") {
		t.Fatalf("replacing a plugin with one that never registers its harness answered success=%t %q, want a refusal that names the harness and the restored copy", result.Success, reason)
	}
	pluginsTakesInput(t, app, restored, session)
}

const pluginsHarnessReturnTimer stepclock.Name = "plugin-harness-return"

var pluginsDirectInput = map[string]bool{"state_reporting": true, "message_delivery": true}

func pluginsTakesInput(t *testing.T, app *testworld.Peer, driver *driverPeer, session string) {
	t.Helper()
	request := sendFeedback(app, session, "check the rounding")
	var input deliveredMessage
	driver.answer(driver.asked("driver.deliver_message", &input), map[string]bool{"ok": true})
	if result := feedbackResult(app, request); !result.Success || input.Text != "check the rounding" {
		t.Fatalf("the running session answered success=%t %q and its plugin was given %q, want the input delivered", result.Success, protocol.Deref(result.Error), input.Text)
	}
}

type pluginReplacement struct {
	t       *testing.T
	w       *world
	starts  string
	script  string
	armings uint64
	answers chan protocol.PluginActionResultMessage
}

// pluginsReplacing installs provider 0.1.0 and asks the daemon to replace it with 0.2.0. Both copies report the
// generation attn started them as, and connect only when the test does it for them.
func pluginsReplacing(t *testing.T, w *world, app *testworld.Peer) *pluginReplacement {
	t.Helper()
	r := pluginsInstalled(t, w, app)
	r.awaitStart()
	r.replace()
	return r
}

func pluginsInstalled(t *testing.T, w *world, app *testworld.Peer) *pluginReplacement {
	t.Helper()
	starts := filepath.Join(t.TempDir(), "starts")
	if err := syscall.Mkfifo(starts, 0o600); err != nil {
		t.Fatal(err)
	}
	script := "#!/bin/sh\necho \"$ATTN_PLUGIN_GENERATION\" >'" + starts + "'\nexec sleep 3600\n"
	r := &pluginReplacement{t: t, w: w, starts: starts, script: script, armings: w.clock.Armings(), answers: make(chan protocol.PluginActionResultMessage, 1)}
	pluginsAct(t, app, protocol.InstallPluginMessage{Cmd: protocol.CmdInstallPlugin, Source: pluginsCheckout(t, w.Path("checkouts", "old"), "provider", "0.1.0", script)}, "install", "provider")
	return r
}

func (r *pluginReplacement) replace() {
	r.t.Helper()
	replacement := pluginsCheckout(r.t, r.w.Path("checkouts", "new"), "provider", "0.2.0", r.script)
	installer := r.w.App()
	go func() {
		r.answers <- pluginsRequest(installer, protocol.InstallPluginMessage{Cmd: protocol.CmdInstallPlugin, Source: replacement}, "install")
	}()
}

// runSession connects the installed copy as a harness and leaves one session running on it.
func (r *pluginReplacement) runSession(app *testworld.Peer) string {
	r.t.Helper()
	driver := dialStartedDriver(r.t, r.w.DialUnix, "provider", r.awaitStart())
	driver.register(string(scriptedAgent), pluginsDirectInput)
	awaitDriverAvailable(app, string(scriptedAgent))
	session, run := spawnDriven(r.w, app, driver, r.w.Path("shop"))
	awaitingInput(r.t, app, driver, session, run)
	return session
}

// awaitStart waits until the next copy runs and its start deadline is armed, and returns its generation.
func (r *pluginReplacement) awaitStart() uint64 {
	r.t.Helper()
	start := pluginsHolding(r.t, r.starts)
	line, err := io.ReadAll(start)
	_ = start.Close()
	if err != nil {
		r.t.Fatal(err)
	}
	generation, err := strconv.ParseUint(strings.TrimSpace(string(line)), 10, 64)
	if err != nil {
		r.t.Fatalf("the plugin reported generation %q: %v", line, err)
	}
	r.w.awaitArmedSince(stepclock.Name(supervise.TimerStartDeadline), r.armings)
	r.armings = r.w.clock.Armings()
	return generation
}

func (r *pluginReplacement) result() protocol.PluginActionResultMessage {
	r.t.Helper()
	select {
	case result := <-r.answers:
		return result
	case <-time.After(fakeagent.HangGuard):
		r.t.Fatalf("the daemon did not answer the replacement within %s", fakeagent.HangGuard)
		return protocol.PluginActionResultMessage{}
	}
}

func TestInstallingAndRemovingAPluginFromGit(t *testing.T) {
	alive := filepath.Join(t.TempDir(), "alive")
	if err := syscall.Mkfifo(alive, 0o600); err != nil {
		t.Fatal(err)
	}
	repo := pluginsGitRepo(t, "#!/bin/sh\nexec sleep 3600 3>'"+alive+"'\n")
	w := &world{World: prepareWorld(t)}
	w.Vars = append(w.Vars, "GIT_CONFIG_COUNT=1", "GIT_CONFIG_KEY_0=url.file://"+filepath.Dir(repo)+"/.insteadOf", "GIT_CONFIG_VALUE_0=https://plugins.example/")
	w.start()
	app := w.App()

	pluginsAct(t, app, protocol.InstallPluginMessage{Cmd: protocol.CmdInstallPlugin, Source: "https://plugins.example/" + filepath.Base(repo)}, "install", "attn-snipe")
	pluginsListed(app, "attn-snipe installed and running", func(plugins []protocol.PluginInfo) bool {
		p, ok := pluginsNamed(plugins, "attn-snipe")
		return ok && p.Running && p.LinkTarget == nil
	})
	installed := filepath.Join(w.Dir, "plugins", "attn-snipe")
	if _, err := os.Stat(filepath.Join(installed, "attn-plugin.toml")); err != nil {
		t.Fatalf("the installed plugin has no manifest: %v", err)
	}

	running := pluginsHolding(t, alive)

	pluginsAct(t, app, protocol.RemovePluginMessage{Cmd: protocol.CmdRemovePlugin, Name: "attn-snipe"}, "remove", "attn-snipe")
	pluginsAwaitExit(t, running)
	pluginsListed(app, "no attn-snipe", func(plugins []protocol.PluginInfo) bool {
		_, ok := pluginsNamed(plugins, "attn-snipe")
		return !ok
	})
	if _, err := os.Stat(installed); !os.IsNotExist(err) {
		t.Errorf("the removed plugin's files are still there: %v", err)
	}
}

func TestAHelperThatAPluginStartedEndsWithThePlugin(t *testing.T) {
	w := newWorld(t)
	app := w.App()
	for _, end := range []struct{ name, leader string }{
		{"removed", "exec sleep 3600 3>&-"},
		{"crashed", "exit 17"},
	} {
		alive := filepath.Join(t.TempDir(), "alive")
		if err := syscall.Mkfifo(alive, 0o600); err != nil {
			t.Fatal(err)
		}
		script := "#!/bin/sh\nexec 3>'" + alive + "'\nsleep 3600 &\n" + end.leader + "\n"
		checkout := pluginsCheckout(t, w.Path("checkouts", end.name), end.name, "0.1.0", script)
		pluginsAct(t, app, protocol.InstallPluginMessage{Cmd: protocol.CmdInstallPlugin, Source: checkout, Link: protocol.Ptr(true)}, "link", end.name)
		helper := pluginsHolding(t, alive)
		if end.name == "removed" {
			pluginsAct(t, app, protocol.UninstallPluginMessage{Cmd: protocol.CmdUninstallPlugin, Name: end.name}, "uninstall", end.name)
		}
		pluginsAwaitExit(t, helper)
	}
}

func pluginsCheckout(t *testing.T, dir, name, version, script string) string {
	t.Helper()
	if err := os.MkdirAll(dir, 0o755); err != nil {
		t.Fatal(err)
	}
	manifest := "name = \"" + name + "\"\nversion = \"" + version + "\"\nattn_api_version = 7\n\n[plugin]\nkind = \"executable\"\npath = \"run\"\n"
	if err := os.WriteFile(filepath.Join(dir, "attn-plugin.toml"), []byte(manifest), 0o644); err != nil {
		t.Fatal(err)
	}
	if err := fakeagent.WriteExecutable(filepath.Join(dir, "run"), []byte(script), 0o755); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(dir, "package.json"), []byte(`{"name":"`+name+`","private":true}`), 0o644); err != nil {
		t.Fatal(err)
	}
	return dir
}

func pluginsGitRepo(t *testing.T, script string) string {
	t.Helper()
	repo := filepath.Join(t.TempDir(), "attn-snipe.git")
	pluginsCheckout(t, repo, "attn-snipe", "0.1.0", script)
	runGit(t, repo, "init", "-q", "-b", "main")
	runGit(t, repo, "add", ".")
	runGit(t, repo, "commit", "-q", "-m", "plugin")
	return repo
}

func pluginsHolding(t *testing.T, fifo string) *os.File {
	t.Helper()
	opened := make(chan *os.File, 1)
	go func() {
		f, err := os.Open(fifo)
		if err != nil {
			t.Error(err)
		}
		opened <- f
	}()
	select {
	case f := <-opened:
		if f == nil {
			t.FailNow()
		}
		t.Cleanup(func() { _ = f.Close() })
		return f
	case <-time.After(fakeagent.HangGuard):
		t.Fatalf("the plugin never opened %s after %s", fifo, fakeagent.HangGuard)
		return nil
	}
}

func pluginsAwaitExit(t *testing.T, held *os.File) {
	t.Helper()
	closed := make(chan error, 1)
	go func() {
		_, err := io.ReadAll(held)
		closed <- err
	}()
	select {
	case err := <-closed:
		if err != nil {
			t.Errorf("reading the plugin's pipe: %v", err)
		}
	case <-time.After(fakeagent.HangGuard):
		t.Fatalf("a process of the plugin still holds its pipe after %s", fakeagent.HangGuard)
	}
}

func pluginsAct(t *testing.T, app *testworld.Peer, cmd any, action, name string) {
	t.Helper()
	result := pluginsRequest(app, cmd, action)
	if !result.Success || protocol.Deref(result.Name) != name {
		t.Fatalf("%s answered %q, want success for %s", action, protocol.Deref(result.Error), name)
	}
}

func pluginsRefused(t *testing.T, app *testworld.Peer, cmd any, action, refusal string) {
	t.Helper()
	if result := pluginsRequest(app, cmd, action); result.Success || !strings.Contains(protocol.Deref(result.Error), refusal) {
		t.Errorf("%s answered %+v, want a refusal mentioning %q", action, result, refusal)
	}
}

func pluginsRequest(app *testworld.Peer, cmd any, action string) protocol.PluginActionResultMessage {
	app.T.Helper()
	return testworld.Request(app, cmd, protocol.EventPluginActionResult, func(r protocol.PluginActionResultMessage) bool { return r.Action == action })
}

func pluginsListed(app *testworld.Peer, want string, match func([]protocol.PluginInfo) bool) []protocol.PluginInfo {
	app.T.Helper()
	app.Send(protocol.ListPluginsMessage{Cmd: protocol.CmdListPlugins})
	return testworld.Await(app, protocol.EventPluginsUpdated, func(m protocol.PluginsUpdatedMessage) bool { return match(m.Plugins) }).Plugins
}

func pluginsNamed(plugins []protocol.PluginInfo, name string) (protocol.PluginInfo, bool) {
	i := slices.IndexFunc(plugins, func(p protocol.PluginInfo) bool { return p.Name == name })
	if i < 0 {
		return protocol.PluginInfo{}, false
	}
	return plugins[i], true
}
