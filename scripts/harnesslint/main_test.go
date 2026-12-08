package main

import (
	"slices"
	"testing"

	"github.com/victorarias/attn/internal/harness/builtinfacts"
)

func TestBuiltinHarnessIDsMatchRegistry(t *testing.T) {
	registered := builtinfacts.IDs()
	want := make([]string, len(registered))
	for i, id := range registered {
		want[i] = string(id)
	}
	got := slices.Clone(builtinHarnessIDs)
	slices.Sort(want)
	slices.Sort(got)
	if !slices.Equal(got, want) {
		t.Fatalf("builtinHarnessIDs %v does not match builtinfacts.IDs() %v", got, want)
	}
}
