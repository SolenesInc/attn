package main_test

import (
	"os"
	"testing"

	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func TestAnOutpostDisablesAndEnablesItsOwnPlugins(t *testing.T) {
	t.Parallel()
	home, outpost := testworld.NewStack(t), testworld.NewStack(t)
	pair := testworld.PrepareOutpostPair(t, home, outpost)
	pair.Start()
	installAcmePlugin(t, home)
	installAcmePlugin(t, outpost)
	run := func(machine *testworld.Stack, verb string) {
		t.Helper()
		if got := machine.Attn("plugin", verb, "acme"); got.Code != 0 {
			t.Fatalf("plugin %s = %+v", verb, got)
		}
	}
	expect := func(phase string, homeDisabled, outpostDisabled bool) {
		t.Helper()
		for _, side := range []struct {
			name    string
			machine *testworld.Stack
			want    bool
		}{{"home", home, homeDisabled}, {"outpost", outpost, outpostDisabled}} {
			if got := acmeDisabled(t, side.machine); got != side.want {
				t.Errorf("%s: acme on the %s is disabled=%v, want %v", phase, side.name, got, side.want)
			}
		}
	}

	run(outpost, "disable")
	expect("outpost disable", false, true)
	outpost.Stop()
	outpost.Start()
	expect("outpost restart", false, true)
	run(outpost, "enable")
	expect("outpost enable", false, false)
	run(home, "disable")
	expect("home disable", true, false)
}

func TestADisabledPluginStaysDisabledOnTheNewHome(t *testing.T) {
	t.Parallel()
	m := newMovingPair(t, nil)
	home, outpost := m.Home, m.Outpost
	installPlugin(t, home, "acme")
	if got := home.Attn("plugin", "disable", "acme"); got.Code != 0 {
		t.Fatalf("plugin disable acme = %+v", got)
	}
	installPlugin(t, outpost, "beta")
	if got := outpost.Attn("plugin", "disable", "beta"); got.Code != 0 {
		t.Fatalf("plugin disable beta = %+v", got)
	}

	awaitMachineNotebook(t, m.App, m.Host, protocol.OutpostNotebookStateInSync)
	if move := homeMoveJSON(t, home, "move", "outpost", "--via", "oldhome"); move.Step != "committed" || move.Error != nil {
		t.Fatalf("move: %s", describeMove(move))
	}
	home.AwaitStopped()
	outpost.AwaitStopped()
	m.SSH.Fail("oldhome", "ssh: connect to host oldhome port 22: No route to host")
	m.SSH.Fail(m.Destination, "ssh: connect to host outpost port 22: No route to host")
	outpost.CrashWhileStartingAt("home-move-apply-roots")
	home.Start()
	outpost.Start()

	if !pluginDisabled(t, outpost, "acme") {
		t.Error("the plugin disabled before the move is enabled on the new home")
	}
	installPlugin(t, home, "acme")
	if pluginDisabled(t, home, "acme") {
		t.Error("a plugin installed on the old home after the move starts disabled")
	}

	if back := homeMoveJSON(t, home, "rollback"); back.Step != "rolling-back" {
		t.Fatalf("rollback: %s", describeMove(back))
	}
	home.AwaitStopped()
	home.Start()
	redialOnce(home, func() { m.SSH.Restore(m.Destination) })
	outpost.AwaitStopped()
	outpost.Start()

	if !pluginDisabled(t, home, "acme") {
		t.Error("rolling back the move did not restore the old home's disabled plugin")
	}
	if !pluginDisabled(t, outpost, "beta") {
		t.Error("rolling back the move did not restore the target's disabled plugin")
	}
}

func installAcmePlugin(t *testing.T, machine *testworld.Stack) {
	t.Helper()
	installPlugin(t, machine, "acme")
}

func installPlugin(t *testing.T, machine *testworld.Stack, name string) {
	t.Helper()
	source := machine.Path(name)
	if err := os.MkdirAll(source, 0o755); err != nil {
		t.Fatal(err)
	}
	manifest := "name = \"" + name + "\"\nversion = \"0.1.0\"\nattn_api_version = 7\n[[mcp_servers]]\nname = \"" + name + "\"\nurl = \"https://mcp." + name + ".example/v1\"\n"
	if err := os.WriteFile(machine.Path(name, "attn-plugin.toml"), []byte(manifest), 0o644); err != nil {
		t.Fatal(err)
	}
	if installed := machine.Attn("plugin", "install", source); installed.Code != 0 {
		t.Fatalf("plugin install %s = %+v", name, installed)
	}
}

func acmeDisabled(t *testing.T, machine *testworld.Stack) bool {
	t.Helper()
	return pluginDisabled(t, machine, "acme")
}

func pluginDisabled(t *testing.T, machine *testworld.Stack, name string) bool {
	t.Helper()
	var listing struct {
		Plugins []struct {
			Name     string `json:"name"`
			Disabled bool   `json:"disabled"`
		} `json:"plugins"`
	}
	machine.Attn("plugin", "list").JSON(t, &listing)
	if len(listing.Plugins) != 1 || listing.Plugins[0].Name != name {
		t.Fatalf("plugins = %+v, want %s alone", listing.Plugins, name)
	}
	return listing.Plugins[0].Disabled
}
