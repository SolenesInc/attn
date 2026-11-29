package daemon_test

import (
	"slices"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/bridge"
	"github.com/victorarias/attn/internal/client"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func TestAWaitWhoseTendersOutpostIsUnreachableIsAtRiskUntilItIsBack(t *testing.T) {
	home := testworld.NewStack(t, testworld.WithAgents(fakeagent.Claude))
	outpost := testworld.NewStack(t, testworld.WithAgents(fakeagent.Claude))
	recovered := home.PauseEvery(pausepoint.OutpostRecoveryApplied)
	pair := testworld.PrepareOutpostPair(t, home, outpost)
	pair.Start()
	recovered.Await()
	recovered.Release()
	app, cli := pair.App, home.Client()
	testworld.Await(app, protocol.EventOutpostsUpdated, func(m protocol.OutpostsUpdatedMessage) bool {
		return slices.ContainsFunc(m.Outposts, func(row protocol.OutpostInfo) bool {
			return row.ID == pair.Host && row.Notebook != nil && row.Notebook.State == protocol.OutpostNotebookStateInSync
		})
	})

	tender := home.Spawn(app, fakeagent.Claude, outpost.Path("far"), func(m *protocol.SpawnSessionMessage) {
		m.Host = protocol.Ptr(pair.Host)
	})
	outpost.LaunchedCarrying(app.Terminal(tender))
	seed := plantSeedAs(t, cli, tender, "Wait on the outpost")
	moveDelegationSeed(t, cli, tender, seed, "tend", "")
	if _, err := cli.WithGardenProfile("", protocol.SessionID(tender)).SeedWait(seed, client.SeedWaitOptions{Note: waitNote, In: "6h", Stay: true}); err != nil {
		t.Fatalf("seed wait on the outpost: %v", err)
	}
	wakesOK(t, cli, seed, "the wait was set")

	checked := func(mark int, holds func(protocol.WakeCheck) bool) {
		t.Helper()
		testworld.AwaitSince(app, mark, protocol.EventGardenSeedsChanged, func(m protocol.GardenSeedsChangedMessage) bool {
			return slices.ContainsFunc(m.Seeds, func(s protocol.Seed) bool {
				return s.ID == seed && s.Wait != nil && s.Wait.Check != nil && holds(*s.Wait.Check)
			})
		})
	}
	reason := "outpost \"outpost\" is unreachable"
	mark := len(app.Log())
	pair.Disconnect()
	checked(mark, func(c protocol.WakeCheck) bool { return strings.Contains(protocol.Deref(c.Reason), reason) })
	atRisk(t, cli, seed, reason)

	mark = len(app.Log())
	pair.Reconnect()
	stopRetries := home.FireTimers(bridge.RetryTimer)
	recovered.Await()
	recovered.Release()
	stopRetries()
	checked(mark, func(c protocol.WakeCheck) bool { return c.State == protocol.WakeCheckStateOk })
	wakesOK(t, cli, seed, "the outpost came back")
}
