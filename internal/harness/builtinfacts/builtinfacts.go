// Package builtinfacts answers what each harness built into attn is, without the code that runs them, so packages
// below the harnesses, such as the terminal layer, can read it.
package builtinfacts

import (
	"strings"

	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/harness/internal/acpdef"
	"github.com/victorarias/attn/internal/harness/internal/claude"
	"github.com/victorarias/attn/internal/harness/internal/codex"
	"github.com/victorarias/attn/internal/harness/internal/opencode"
)

type builtin struct {
	harness  harness.Harness
	adapters map[harness.Kind]harness.AdapterFacts
}

// NewSessionAdapter is what the adapter a new session of the built-in harness id runs in states: its terminal
// adapter's, else its chat adapter's.
func NewSessionAdapter(id harness.ID) (harness.AdapterFacts, bool) {
	b, ok := find(id)
	for _, kind := range harness.Kinds {
		if facts, has := b.adapters[kind]; ok && has {
			return facts, true
		}
	}
	return harness.AdapterFacts{}, false
}

// Adapter is what the built-in harness id's adapter for sessions of kind states, when it has one.
func Adapter(id harness.ID, kind harness.Kind) (harness.AdapterFacts, bool) {
	b, ok := find(id)
	facts, has := b.adapters[kind]
	return facts, ok && has
}

func Has(id harness.ID) bool {
	_, ok := find(id)
	return ok
}

func IDs() []harness.ID {
	all := builtins()
	ids := make([]harness.ID, len(all))
	for i, b := range all {
		ids[i] = b.harness.ID
	}
	return ids
}

func find(id harness.ID) (builtin, bool) {
	id = strings.TrimSpace(strings.ToLower(id))
	for _, b := range builtins() {
		if b.harness.ID == id {
			return b, true
		}
	}
	return builtin{}, false
}

func builtins() []builtin {
	terminals := map[harness.ID]harness.AdapterFacts{claude.Harness().ID: claude.Facts(), codex.Harness().ID: codex.Facts(), acpdef.OpenCode.ID(): opencode.Facts()}
	all := make([]builtin, 0, len(acpdef.Definitions))
	for _, def := range acpdef.Definitions {
		adapters := map[harness.Kind]harness.AdapterFacts{harness.Chat: def.Facts()}
		if facts, ok := terminals[def.ID()]; ok {
			adapters[harness.Terminal] = facts
		}
		all = append(all, builtin{def.Harness, adapters})
	}
	return all
}

// CallerEnvs are the environment variables every built-in adapter's server sets for its tool callers.
func CallerEnvs() []harness.CallerEnv {
	var callers []harness.CallerEnv
	for _, b := range builtins() {
		for _, facts := range b.adapters {
			if caller := facts.Caller; caller != (harness.CallerEnv{}) {
				callers = append(callers, caller)
			}
		}
	}
	return callers
}
