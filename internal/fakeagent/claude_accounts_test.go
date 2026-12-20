package fakeagent

import (
	"testing"

	"github.com/victorarias/attn/internal/claudesdk"
)

func TestTheStandInClaudeAnswersTheAccountsThePinnedCLIAnswered(t *testing.T) {
	recorded := RecordedClaudeAccounts()
	if recorded.CLI != claudesdk.Pinned.CLI {
		t.Errorf("journals/claude.accounts.json holds CLI %s's accounts and the pin is CLI %s; record the pinned CLI's with go run ./scripts/sdk-parity account-answers", recorded.CLI, claudesdk.Pinned.CLI)
	}
	for _, name := range []string{SignedInThroughClaudeAI, SignedOutWithNoKey} {
		if len(recorded.Accounts[name]) == 0 {
			t.Errorf("journals/claude.accounts.json has no %s account; record it with go run ./scripts/sdk-parity account-answers", name)
		}
	}
}
