package daemon_test

import (
	"testing"

	"github.com/victorarias/attn/internal/attndoc"
	"github.com/victorarias/attn/internal/daemon"
)

func TestAttributionSpanCoversTextAnAgentStrReplaceInserted(t *testing.T) {
	doc, err := attndoc.ParseStrict([]byte(`{"v":1,"blocks":[{"id":"p1","t":"p","c":["Hello ",["world",[["b"]]]," and more"]}]}`))
	if err != nil {
		t.Fatal(err)
	}
	ops, err := attndoc.PlanStrReplace(doc, "world", "there", attndoc.Guard{})
	if err != nil {
		t.Fatal(err)
	}
	after, committed, err := attndoc.ApplyOps(doc, ops)
	if err != nil {
		t.Fatal(err)
	}
	spans := daemon.AgentAttributionSpans(committed)
	if len(spans) != 1 {
		t.Fatalf("spans = %v, want one", spans)
	}
	got := attndoc.RunsPlainText(after.Blocks[0].C)[spans[0][0]:spans[0][1]]
	if got != "there" {
		t.Fatalf("span %v covers %q, want %q", spans[0], got, "there")
	}
}
