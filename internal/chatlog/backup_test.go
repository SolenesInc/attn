package chatlog_test

import (
	"bytes"
	"context"
	"os"
	"path/filepath"
	"testing"

	"github.com/victorarias/attn/internal/chatlog"
)

func TestASnapshotOfALogNoOneHasOpenHoldsItsUncheckpointedCommitsAndLeavesItAsItWas(t *testing.T) {
	ctx := context.Background()
	dir := t.TempDir()
	live := filepath.Join(dir, "live", chatlog.FileName)
	log, err := chatlog.Open(live)
	if err != nil {
		t.Fatal(err)
	}
	defer log.Close()
	if _, err := log.Chat("c-1").Commit(ctx, chatlog.Batch{AgentSession: "agent-1"}); err != nil {
		t.Fatal(err)
	}
	killed := filepath.Join(dir, "killed", chatlog.FileName)
	if err := os.MkdirAll(filepath.Dir(killed), 0o700); err != nil {
		t.Fatal(err)
	}
	before := map[string][]byte{}
	for _, suffix := range []string{"", "-wal"} {
		data, err := os.ReadFile(live + suffix)
		if err != nil {
			t.Fatal(err)
		}
		if err := os.WriteFile(killed+suffix, data, 0o600); err != nil {
			t.Fatal(err)
		}
		before[suffix] = data
	}

	snapshot := filepath.Join(dir, "snapshot.db")
	if err := chatlog.Snapshot(ctx, killed, snapshot); err != nil {
		t.Fatalf("snapshot a log left by a killed daemon: %v", err)
	}
	for suffix, data := range before {
		if got, err := os.ReadFile(killed + suffix); err != nil || !bytes.Equal(got, data) {
			t.Errorf("the snapshot changed %s (%v)", killed+suffix, err)
		}
	}
	copied, err := chatlog.Open(snapshot)
	if err != nil {
		t.Fatal(err)
	}
	defer copied.Close()
	if head, err := copied.Chat("c-1").Head(ctx); err != nil || head.AgentSession != "agent-1" {
		t.Fatalf("the snapshot holds the chat at %+v (%v), want the commit still in the write-ahead log", head, err)
	}
}
