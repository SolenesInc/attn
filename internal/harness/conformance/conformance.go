// Package conformance is the suite every registered harness adapter passes, each run under its harness and kind against its fake.
package conformance

import (
	"context"
	"reflect"
	"testing"

	"github.com/victorarias/attn/internal/harness"
)

// Home is the home folder the suite resolves each adapter's skill folders in, with no environment variables set.
const Home = "/home/conformance"

// Profile is the profile the suite asks each adapter's server terminal for.
const Profile = "conformance"

// Row is what one adapter states while its fake is installed, with who its harness is. Harness leaves SkillDirs and the
// adapters unset: SkillDirs is what the harness's SkillDirs answers for Home, and ServerTerminal what the adapter's
// Facts.ServerTerminal answers for Profile, or "" when it states none.
type Row struct {
	Harness        harness.Harness
	Kind           harness.Kind
	Facts          harness.AdapterFacts
	SkillDirs      []string
	ServerTerminal harness.TerminalID
	Offered        bool
	OneShot        bool
}

type rowKey struct {
	harness harness.ID
	kind    harness.Kind
}

func requireChatsRunInTheServer(t *testing.T, id harness.ID, a harness.ChatAdapter) {
	t.Helper()
	for _, reason := range []harness.Reason{harness.Start, harness.Resume, harness.Reload} {
		for _, stored := range []harness.Lifetime{"", harness.InServer} {
			planned, err := a.Plan(harness.LaunchRequest{Reason: reason, Session: "conformance", Profile: Profile, Lifetime: stored})
			if err != nil || planned.Lifetime != harness.InServer {
				t.Errorf("the chat adapter of %q plans a %s launch of a chat stored in %q to run in %q (%v), want %q", id, reason, stored, planned.Lifetime, err, harness.InServer)
			}
		}
	}
}

// Run checks that the registered adapters and the table name the same harnesses and kinds, and that each adapter
// answers its row.
func Run(t *testing.T, registered []harness.Harness, table []Row) {
	t.Helper()
	rows := make(map[rowKey]Row, len(table))
	for _, row := range table {
		rows[rowKey{row.Harness.ID, row.Kind}] = row
	}
	for _, h := range registered {
		adapters := 0
		for kind, a := range h.Adapters() {
			adapters++
			key := rowKey{h.ID, kind}
			row, listed := rows[key]
			delete(rows, key)
			t.Run(h.ID+"/"+string(kind), func(t *testing.T) {
				if !listed {
					t.Fatalf("the %s adapter of %q has no row in the facts table", kind, h.ID)
				}
				requireHarness(t, h, row)
				requireAdapter(t, h, kind, a, row)
			})
		}
		if adapters == 0 {
			t.Errorf("the harness %q registers no adapter", h.ID)
		}
	}
	for key := range rows {
		t.Errorf("the facts table names the %s adapter of %q, which no harness registers", key.kind, key.harness)
	}
}

func requireHarness(t *testing.T, h harness.Harness, row Row) {
	t.Helper()
	if h.DisplayName == "" {
		t.Errorf("the harness %q states no display name", h.ID)
	}
	if h.SkillDirs == nil {
		t.Errorf("the harness %q states no skill folders", h.ID)
	} else if dirs, err := h.SkillDirs(func(string) string { return "" }, Home); err != nil {
		t.Errorf("the harness %q refuses its skill folders: %v", h.ID, err)
	} else if !reflect.DeepEqual(dirs, row.SkillDirs) {
		t.Errorf("the harness %q puts skills in %q, want %q", h.ID, dirs, row.SkillDirs)
	}
	who := h
	who.SkillDirs, who.Terminal, who.Chat = nil, nil, nil
	if !reflect.DeepEqual(who, row.Harness) {
		t.Errorf("the harness %q states\n  %+v\nwant\n  %+v", h.ID, who, row.Harness)
	}
}

func requireAdapter(t *testing.T, h harness.Harness, kind harness.Kind, a harness.Adapter, row Row) {
	t.Helper()
	facts := a.Facts()
	var anchor harness.TerminalID
	if facts.ServerTerminal != nil {
		anchor = facts.ServerTerminal(Profile)
	}
	if anchor != row.ServerTerminal {
		t.Errorf("the %s adapter of %q anchors a server session's monitor on %q, want %q", kind, h.ID, anchor, row.ServerTerminal)
	}
	facts.ServerTerminal = nil
	if !reflect.DeepEqual(facts, row.Facts) {
		t.Errorf("the %s adapter of %q states\n  %+v\nwant\n  %+v", kind, h.ID, facts, row.Facts)
	}
	health := a.Health(context.Background())
	if health.Installation == harness.Missing {
		t.Errorf("the %s adapter of %q reports its fake missing: %s", kind, h.ID, health.Reason)
	}
	if health.Offered != row.Offered {
		t.Errorf("the %s adapter of %q reports offered %v, want %v", kind, h.ID, health.Offered, row.Offered)
	}
	if kind == harness.Chat {
		if facts.Recovery != harness.ByServer || !facts.ConversationIsSession {
			t.Errorf("the chat adapter of %q, which no terminal runs, states no recovery by server or no conversation that is the session", h.ID)
		}
		requireChatsRunInTheServer(t, h.ID, h.Chat)
	}
	if _, answers := harness.As[harness.OneShot](a); answers != row.OneShot {
		t.Errorf("the %s adapter of %q answers one-shot calls: %v, want %v", kind, h.ID, answers, row.OneShot)
	}
	unreached := a.Conversation(harness.SessionFacts{Harness: h.ID})
	if custody := unreached.Deliver(context.Background(), harness.Input{ID: "conformance"}); custody.Outcome == harness.Taken || custody.Outcome == harness.Held {
		t.Errorf("the %s adapter of %q takes input for a session it has no channel to: %+v", kind, h.ID, custody)
	}
	if err := unreached.CanCompact(); err == nil || err.Error() == "" {
		t.Errorf("the %s adapter of %q offers to compact a session it has no channel to, or refuses with no sentence", kind, h.ID)
	}
}
