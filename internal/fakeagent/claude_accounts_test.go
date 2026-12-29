package fakeagent

import (
	"encoding/json"
	"testing"

	"github.com/victorarias/attn/internal/sdkparity/corpus"
	"golang.org/x/mod/semver"
)

func TestTheStandInClaudeAnswersRecordedAccounts(t *testing.T) {
	data, err := corpus.FS.ReadFile("pin.json")
	if err != nil {
		t.Fatal(err)
	}
	var pin struct {
		Floor string `json:"floor"`
	}
	if err := json.Unmarshal(data, &pin); err != nil {
		t.Fatal(err)
	}
	recorded := RecordedClaudeAccounts()
	if recorded.CLI == "" {
		t.Error("journals/claude.accounts.json names no CLI; record one with go run ./scripts/sdk-parity account-answers")
	} else if pin.Floor != "" && semver.Compare("v"+recorded.CLI, "v"+pin.Floor) < 0 {
		t.Errorf("journals/claude.accounts.json holds CLI %s, below floor %s (fakeagent.ClaudeVersion reports it); re-record with go run ./scripts/sdk-parity account-answers", recorded.CLI, pin.Floor)
	}
	for _, name := range []string{SignedInThroughClaudeAI, SignedOutWithNoKey} {
		if len(recorded.Accounts[name]) == 0 {
			t.Errorf("journals/claude.accounts.json has no %s account; record it with go run ./scripts/sdk-parity account-answers", name)
		}
	}
}
