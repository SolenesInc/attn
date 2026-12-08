// Package builtinfacts answers what each harness built into attn is, without the code that runs them, so packages
// below the harnesses, such as the terminal layer, can read it.
package builtinfacts

import (
	"strings"

	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/harness/internal/acpdef"
	"github.com/victorarias/attn/internal/harness/internal/claude"
	"github.com/victorarias/attn/internal/harness/internal/codex"
	"github.com/victorarias/attn/internal/harness/internal/sigma"
)

func FactsFor(id harness.ID) (harness.Facts, bool) {
	id = strings.TrimSpace(strings.ToLower(id))
	for _, f := range allFacts() {
		if f.ID == id {
			return f, true
		}
	}
	return harness.Facts{}, false
}

func Has(id harness.ID) bool {
	_, ok := FactsFor(id)
	return ok
}

func IDs() []harness.ID {
	all := allFacts()
	ids := make([]harness.ID, len(all))
	for i, f := range all {
		ids[i] = f.ID
	}
	return ids
}

func allFacts() []harness.Facts {
	facts := []harness.Facts{claude.Facts(), codex.Facts(), sigma.Facts()}
	for _, def := range acpdef.Definitions {
		facts = append(facts, def.Facts())
	}
	return facts
}

func CallerEnvs() []harness.CallerEnv {
	var callers []harness.CallerEnv
	for _, f := range allFacts() {
		if caller := f.Caller; caller != (harness.CallerEnv{}) {
			callers = append(callers, caller)
		}
	}
	return callers
}
