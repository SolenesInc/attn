package query_test

import (
	"testing"
	"testing/synctest"

	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/sdkparity"
	"github.com/victorarias/attn/internal/sdkparity/corpus"
	"github.com/victorarias/attn/internal/sdkparity/portdriver"
)

// TestInForceScenariosReplayInProcess is the process replay tier: the port's query driver runs each scenario in force
// against the player, or the scripted CLI for a scenario with a cli script, and every replay channel must match the
// reference's recording. On the bubble's clock a timing scenario's lifecycle delays must match the recording's too.
func TestInForceScenariosReplayInProcess(t *testing.T) {
	for _, e := range corpus.InForce(t) {
		t.Run(e.Name, func(t *testing.T) {
			synctest.Test(t, func(t *testing.T) {
				got := portdriver.WithoutSpawnHook(portdriver.Run(t, e.Scenario, standIn(e)))
				sdkparity.Compare(t, portdriver.WithoutSpawnHook(*e.Recording), got, sdkparity.Replay)
				if e.Scenario.Has(sdkparity.TagTiming) {
					sdkparity.CompareTiming(t, *e.Recording, got)
				}
			})
		})
	}
}

func standIn(e corpus.Entry) *fakeagent.ClaudeCLI {
	if e.Scenario.CLI != nil {
		return fakeagent.ScriptClaude(e.Scenario)
	}
	return fakeagent.PlayClaude(e.Scenario, *e.Recording)
}
