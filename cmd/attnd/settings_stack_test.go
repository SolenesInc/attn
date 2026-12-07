package main_test

import (
	"testing"

	"github.com/victorarias/attn/internal/testworld"
)

func TestEverySettingAnOutpostChangesTogetherIsNamedToItsApp(t *testing.T) {
	t.Parallel()
	home, outpost := testworld.NewStack(t, testworld.WithoutAgentKit()), testworld.NewStack(t, testworld.WithoutAgentKit())
	pair := testworld.PrepareOutpostPair(t, home, outpost)
	pair.Start()
	remote := outpost.App()
	mark := remote.EventCount()
	disconnectOutpost(pair)
	awaitChanged(remote, mark, "outpost_state")
	awaitChanged(remote, mark, "outpost_last_error")
}
