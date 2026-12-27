package fakeagent

import (
	"encoding/json"
	"testing"

	"github.com/victorarias/attn/internal/sdkparity/corpus"
)

func TestTheStandInClaudeAnswersTheAccountsThePinnedCLIAnswered(t *testing.T) {
	data, err := corpus.FS.ReadFile("pin.json")
	if err != nil {
		t.Fatal(err)
	}
	var pin struct {
		CLI string `json:"cli"`
	}
	if err := json.Unmarshal(data, &pin); err != nil {
		t.Fatal(err)
	}
	recorded := RecordedClaudeAccounts()
	if recorded.CLI != pin.CLI {
		t.Errorf("journals/claude.accounts.json holds CLI %s's accounts and the pin is CLI %s; record the pinned CLI's with go run ./scripts/sdk-parity account-answers", recorded.CLI, pin.CLI)
	}
	for _, name := range []string{SignedInThroughClaudeAI, SignedOutWithNoKey} {
		if len(recorded.Accounts[name]) == 0 {
			t.Errorf("journals/claude.accounts.json has no %s account; record it with go run ./scripts/sdk-parity account-answers", name)
		}
	}
}
