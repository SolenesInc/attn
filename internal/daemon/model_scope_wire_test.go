package daemon_test

import (
	"os"
	"path/filepath"
	"sync"
	"testing"

	"github.com/google/uuid"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func agentCatalog(app *testworld.Peer, msg protocol.AgentCatalogMessage) protocol.AgentCatalogResultMessage {
	id := uuid.NewString()
	msg.Cmd, msg.RequestID = protocol.CmdAgentCatalog, protocol.Ptr(id)
	return testworld.Request(app, msg, protocol.EventAgentCatalogResult, func(r protocol.AgentCatalogResultMessage) bool {
		return protocol.Deref(r.RequestID) == id
	})
}

func TestEachProfileDiscoversItsOwnModelsAndAForgedOrUnscopedReadFilesUnderItsCaller(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	first := w.App()
	second := w.AppOn(string(createProfile(first, "Second").ID))
	discovered := func(step string, want int, read func()) {
		t.Helper()
		before := w.ModelDiscoveries()
		read()
		if got := w.ModelDiscoveries() - before; got != want {
			t.Fatalf("%s asked claude for its models %d times, want %d", step, got, want)
		}
	}
	read := func(app *testworld.Peer, refresh bool) func() {
		return func() {
			if r := harnessCatalog(app, "claude", protocol.SessionKindTerminal, refresh); !r.Success || len(r.Models) != len(fakeagent.ClaudeExactModels()) {
				t.Errorf("catalog = %+v, want the %d models claude reports", r, len(fakeagent.ClaudeExactModels()))
			}
		}
	}

	discovered("the first profile's first read", 1, read(first, false))
	discovered("the first profile's second read", 0, read(first, false))
	discovered("another profile's read naming the first profile", 1, func() {
		r := agentCatalog(second, protocol.AgentCatalogMessage{ModelsFor: protocol.Ptr("claude"), ProfileID: protocol.Ptr(protocol.ProfileID(first.SelectedProfile()))})
		if !r.Success || r.Catalog == nil || len(r.Catalog.Models) != len(fakeagent.ClaudeExactModels()) {
			t.Fatalf("agent catalog = %+v", r)
		}
	})
	discovered("the second profile's own read after its forged one", 0, read(second, false))
	discovered("a machine-wide setting check", 1, func() {
		setSetting(t, first, "activity.config", `{"agent":"claude","model":"claude-haiku-fake"}`)
	})
	discovered("a refresh in the first profile", 1, read(first, true))
	discovered("the second profile's read after the first refreshed", 0, read(second, false))

	discovered("concurrent reads of both profiles after the executable changed", 2, func() {
		setSetting(t, first, "claude_terminal_executable", filepath.Join(w.Dir, "bin", "claude"))
		apps := []*testworld.Peer{first, second, w.AppOn(first.SelectedProfile()), w.AppOn(second.SelectedProfile())}
		var reads sync.WaitGroup
		for _, app := range apps {
			reads.Go(read(app, false))
		}
		reads.Wait()
	})
	discovered("a read after claude updated in place", 1, func() {
		updateInPlace(t, filepath.Join(w.Dir, "bin", "claude"))
		read(first, false)()
	})
	discovered("the next read of the updated claude", 0, read(first, false))
}

func updateInPlace(t *testing.T, link string) {
	t.Helper()
	target, err := os.Readlink(link)
	if err != nil {
		t.Fatal(err)
	}
	data, err := os.ReadFile(target)
	if err != nil {
		t.Fatal(err)
	}
	updated := filepath.Join(t.TempDir(), filepath.Base(target))
	if err := fakeagent.WriteExecutable(updated, data, 0o755); err != nil {
		t.Fatal(err)
	}
	if err := os.Symlink(updated, link+".next"); err != nil {
		t.Fatal(err)
	}
	if err := os.Rename(link+".next", link); err != nil {
		t.Fatal(err)
	}
}

func TestAnOutpostListsModelsForTheProfileOfTheAppThatAskedNotOneTheAppNames(t *testing.T) {
	inPreparedWorld(t, prepareWorld(t, fakeagent.Claude), func(t *testing.T, w *world) {
		app := w.App()
		o := startRoutedOutpost(t, w, app, true)
		for len(o.catalogs) > 0 {
			<-o.catalogs
		}
		other := createProfile(app, "Second")
		for _, named := range []*protocol.ProfileID{nil, protocol.Ptr(other.ID)} {
			if r := agentCatalog(app, protocol.AgentCatalogMessage{Host: o.id, ModelsFor: protocol.Ptr("claude"), ProfileID: named}); !r.Success {
				t.Fatalf("agent catalog of the outpost = %+v", r)
			}
			asked := <-o.catalogs
			if got := protocol.Deref(asked.ProfileID); string(got) != app.SelectedProfile() || protocol.Deref(asked.ModelsFor) != "claude" {
				t.Errorf("the app naming profile %q asked the outpost for %q models of profile %q, want the app's profile %q", protocol.Deref(named), protocol.Deref(asked.ModelsFor), got, app.SelectedProfile())
			}
		}
	})
}

func TestASettingEveryProfileSharesPicksFromTheCatalogItsSaveChecks(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	first := w.App()
	second := w.AppOn(string(createProfile(first, "Second").ID))
	discovered := func(step string, want int, read func()) {
		t.Helper()
		before := w.ModelDiscoveries()
		read()
		if got := w.ModelDiscoveries() - before; got != want {
			t.Fatalf("%s asked claude for its models %d times, want %d", step, got, want)
		}
	}
	machine := func(app *testworld.Peer) func() {
		return func() {
			id := uuid.NewString()
			r := testworld.Request(app, protocol.HarnessModelsMessage{Cmd: protocol.CmdHarnessModels, Harness: "claude", Kind: protocol.SessionKindTerminal, RequestID: id, MachineModels: protocol.Ptr(true)},
				protocol.EventHarnessModelsResult, func(r protocol.HarnessModelsResultMessage) bool { return r.RequestID == id })
			if !r.Success || len(r.Models) != len(fakeagent.ClaudeExactModels()) {
				t.Fatalf("machine catalog = %+v", r)
			}
		}
	}

	discovered("the first profile's own read", 1, func() { harnessCatalog(first, "claude", protocol.SessionKindTerminal, false) })
	discovered("the Models page's machine read", 1, machine(first))
	discovered("the same page in another profile", 0, machine(second))
	discovered("saving the background agent the page picked", 0, func() {
		setSetting(t, second, "activity.config", `{"agent":"claude","model":"claude-haiku-fake"}`)
	})
	discovered("a machine read through the agent catalog", 0, func() {
		if r := agentCatalog(second, protocol.AgentCatalogMessage{ModelsFor: protocol.Ptr("claude"), MachineModels: protocol.Ptr(true)}); !r.Success || r.Catalog == nil || len(r.Catalog.Models) != len(fakeagent.ClaudeExactModels()) {
			t.Fatalf("agent catalog = %+v", r)
		}
	})
}

func TestModelRefreshInvalidatesAcrossMachineAndProfileScopesForBuiltInAndPluginHarnesses(t *testing.T) {
	t.Setenv(fakeagent.PlugCapabilitiesEnv, "model_discovery")
	t.Setenv(fakeagent.PlugModelsEnv, `{"models":[{"harness":"plug","id":"plug-fast","name":"Plug Fast","effort_support":"unsupported","access":"supported"}],"detail":"Plug models"}`)
	w := newWorld(t, fakeagent.Claude, fakeagent.Codex, fakeagent.Plug)
	first := w.App()
	second := w.AppOn(string(createProfile(first, "Second").ID))
	awaitAgentAvailable(first, string(fakeagent.Plug))

	machine := func(app *testworld.Peer, harness string, refresh bool) protocol.HarnessModelsResultMessage {
		id := uuid.NewString()
		return testworld.Request(app, protocol.HarnessModelsMessage{
			Cmd:           protocol.CmdHarnessModels,
			Harness:       harness,
			Kind:          protocol.SessionKindTerminal,
			RequestID:     id,
			Refresh:       protocol.Ptr(refresh),
			MachineModels: protocol.Ptr(true),
		}, protocol.EventHarnessModelsResult, func(r protocol.HarnessModelsResultMessage) bool { return r.RequestID == id })
	}
	discovered := func(step string, want int, read func()) {
		t.Helper()
		before := w.ModelDiscoveries()
		read()
		if got := w.ModelDiscoveries() - before; got != want {
			t.Fatalf("%s discovered models %d times, want %d", step, got, want)
		}
	}

	same := w.AppOn(first.SelectedProfile())
	discovered("refresh asks again while the first read waits", 2, func() {
		reading := w.HoldNextModelDiscovery()
		first.Send(protocol.HarnessModelsMessage{Cmd: protocol.CmdHarnessModels, RequestID: "reading", Harness: "claude", Kind: protocol.SessionKindTerminal})
		reading.Await()
		if r := harnessCatalog(same, "claude", protocol.SessionKindTerminal, true); !r.Success || len(r.Models) == 0 {
			t.Fatalf("claude refresh = %+v", r)
		}
		reading.Release()
		r := testworld.Await(first, protocol.EventHarnessModelsResult, func(m protocol.HarnessModelsResultMessage) bool { return m.RequestID == "reading" })
		if !r.Success || len(r.Models) == 0 {
			t.Fatalf("claude profile 1 catalog = %+v", r)
		}
	})
	discovered("claude initial profile 2 and machine reads", 2, func() {
		if r := harnessCatalog(second, "claude", protocol.SessionKindTerminal, false); !r.Success || len(r.Models) == 0 {
			t.Fatalf("claude profile 2 catalog = %+v", r)
		}
		if r := machine(first, "claude", false); !r.Success || len(r.Models) == 0 {
			t.Fatalf("claude machine catalog = %+v", r)
		}
	})
	discovered("claude profile 1 refresh", 1, func() {
		if r := harnessCatalog(first, "claude", protocol.SessionKindTerminal, true); !r.Success {
			t.Fatalf("claude profile 1 refresh = %+v", r)
		}
	})
	discovered("claude profile 2 stays cached after profile 1 refresh", 0, func() {
		harnessCatalog(second, "claude", protocol.SessionKindTerminal, false)
	})
	discovered("claude machine scope re-discovers after profile 1 refresh", 1, func() {
		machine(first, "claude", false)
	})
	discovered("claude machine refresh", 1, func() {
		if r := machine(first, "claude", true); !r.Success {
			t.Fatalf("claude machine refresh = %+v", r)
		}
	})
	discovered("claude profile 1 and profile 2 both re-discover after machine refresh", 2, func() {
		harnessCatalog(first, "claude", protocol.SessionKindTerminal, false)
		harnessCatalog(second, "claude", protocol.SessionKindTerminal, false)
	})

	if r := harnessCatalog(first, "codex", protocol.SessionKindTerminal, false); !r.Success || len(r.Models) == 0 {
		t.Fatalf("codex initial profile catalog = %+v", r)
	}
	if r := harnessCatalog(first, "codex", protocol.SessionKindTerminal, true); !r.Success || len(r.Models) == 0 {
		t.Fatalf("codex refreshed profile catalog = %+v", r)
	}
	if r := machine(first, "codex", true); !r.Success || len(r.Models) == 0 {
		t.Fatalf("codex refreshed machine catalog = %+v", r)
	}

	if r := harnessCatalog(first, string(fakeagent.Plug), protocol.SessionKindTerminal, false); !r.Success || len(r.Models) != 1 || r.Models[0].ID != "plug-fast" {
		t.Fatalf("plugin initial profile catalog = %+v", r)
	}
	if r := machine(first, string(fakeagent.Plug), false); !r.Success || len(r.Models) != 1 || r.Models[0].ID != "plug-fast" {
		t.Fatalf("plugin initial machine catalog = %+v", r)
	}
	if r := harnessCatalog(first, string(fakeagent.Plug), protocol.SessionKindTerminal, true); !r.Success || len(r.Models) != 1 || r.Models[0].ID != "plug-fast" {
		t.Fatalf("plugin refreshed profile catalog = %+v", r)
	}
	if r := machine(first, string(fakeagent.Plug), true); !r.Success || len(r.Models) != 1 || r.Models[0].ID != "plug-fast" {
		t.Fatalf("plugin refreshed machine catalog = %+v", r)
	}
}
