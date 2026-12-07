package main

import (
	"testing"

	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func updateStatus(t *testing.T, stack *testworld.Stack) protocol.UpdateStatus {
	t.Helper()
	result := stack.Attn("update", "status", "--json")
	if result.Code != 0 {
		t.Fatalf("attn update status: %+v", result)
	}
	t.Log(result.Stdout)
	var status protocol.UpdateStatus
	result.JSON(t, &status)
	return status
}

func TestUpdateStatusOnAnOutpostAnswersFromTheHome(t *testing.T) {
	t.Parallel()
	home, outpost := testworld.NewStack(t, testworld.WithoutAgentKit()), testworld.NewStack(t, testworld.WithoutAgentKit())
	pair := testworld.PrepareOutpostPair(t, home, outpost)
	pair.Start()
	result := outpost.Attn("update", "status", "--json")
	if result.Code != 0 {
		t.Fatalf("attn update status on the outpost: %+v", result)
	}
	t.Log(result.Stdout)
	var status protocol.UpdateStatus
	result.JSON(t, &status)
	if status.Kind != "outpost" || protocol.Deref(status.Outpost) != "outpost" || protocol.Deref(status.HomeKind) != "unknown" {
		t.Fatalf("status from the outpost = %+v", status)
	}
}
