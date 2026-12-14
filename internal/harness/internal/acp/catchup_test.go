package acp

import (
	"context"
	"fmt"
	"path/filepath"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/chatlog"
)

// chatOf commits data to a new chat in order, and gives each entry's seq.
func chatOf(t *testing.T, data ...chatlog.Data) (*chatlog.Chat, []int64) {
	t.Helper()
	log, err := chatlog.Open(filepath.Join(t.TempDir(), "chatlog.db"))
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { log.Close() })
	chat := log.Chat("c")
	var seqs []int64
	for i, d := range data {
		if _, err := chat.Commit(context.Background(), chatlog.Batch{Entries: []chatlog.Change{chatlog.Add{ID: fmt.Sprint("e", i), Data: d}}}); err != nil {
			t.Fatal(err)
		}
		e, found, err := chat.Entry(context.Background(), fmt.Sprint("e", i))
		if err != nil || !found {
			t.Fatalf("entry %d: found %v, %v", i, found, err)
		}
		seqs = append(seqs, e.Seq)
	}
	return chat, seqs
}

func requireInOrder(t *testing.T, got string, want ...string) {
	t.Helper()
	at := 0
	for _, w := range want {
		i := strings.Index(got[at:], w)
		if i < 0 {
			t.Fatalf("the catch-up is %q, want %q in it after what came before", got, w)
		}
		at += i + len(w)
	}
}

func TestACatchUpTellsTheMessagesAndCallsSinceTheHarnessLastTookPartAndNoReasoning(t *testing.T) {
	chat, seqs := chatOf(t,
		chatlog.User{Text: "before the switch"},
		chatlog.Assistant{Text: "answered before"},
		chatlog.User{Text: "find the flaky test"},
		chatlog.Reasoning{Text: "thinking it through"},
		chatlog.Call{Name: "Bash", Status: chatlog.CallDone, Subject: "go test ./checkout", Output: chatlog.Output{Text: "FAIL TestCheckout"}},
		chatlog.Call{Name: "Edit", Status: chatlog.CallFailed, Subject: "checkout.go", Paths: []string{"checkout.go", "checkout_test.go"}},
		chatlog.Assistant{Text: ""},
		chatlog.Assistant{Text: "the retry races the timeout"},
		chatlog.Notice{Event: chatlog.NoticeReset},
	)
	for _, tools := range []bool{false, true} {
		got, err := renderCatchUp(context.Background(), chat, seqs[1], catchUpChars, tools)
		if err != nil {
			t.Fatal(err)
		}
		requireInOrder(t, got,
			"switched to you from another harness",
			"<user>\nfind the flaky test\n</user>",
			"<call name=\"Bash\" status=\"done\">\ngo test ./checkout\n<output>\nFAIL TestCheckout\n</output>\n</call>",
			"<call name=\"Edit\" status=\"failed\">\ncheckout.go\ncheckout_test.go\n</call>",
			"<assistant>\nthe retry races the timeout\n</assistant>",
		)
		for _, absent := range []string{"before the switch", "answered before", "thinking it through", "left out", "<assistant>\n\n"} {
			if strings.Contains(got, absent) {
				t.Fatalf("the catch-up is %q, want no %q in it", got, absent)
			}
		}
		if strings.Contains(got, "session_transcript") != tools {
			t.Fatalf("with attn's tools %v the catch-up is %q, want it to name session_transcript only for a harness that takes them", tools, got)
		}
	}
}

func TestACatchUpOverItsBudgetKeepsTheFirstMessageAndTheNewestAndCountsWhatItLeftOut(t *testing.T) {
	data := []chatlog.Data{chatlog.User{Text: "the first ask"}}
	for i := range 40 {
		data = append(data, chatlog.Assistant{Text: fmt.Sprintf("answer %02d %s", i, strings.Repeat("x", 80))}, chatlog.Reasoning{Text: "thinking"})
	}
	chat, _ := chatOf(t, data...)
	whole, err := renderCatchUp(context.Background(), chat, 0, catchUpChars, false)
	if err != nil {
		t.Fatal(err)
	}
	for _, budget := range []int{0, 50, 400, 1000, 2500} {
		got, err := renderCatchUp(context.Background(), chat, 0, budget, false)
		if err != nil {
			t.Fatal(err)
		}
		kept := strings.Count(got, "<assistant>")
		requireInOrder(t, got, "<user>\nthe first ask\n</user>", fmt.Sprintf("[%d entries left out here]", 40-kept))
		if kept > 0 {
			requireInOrder(t, got, fmt.Sprintf("answer %02d", 40-kept), "answer 39")
		}
		if strings.Contains(got, "thinking") {
			t.Fatalf("with budget %d the catch-up is %q, want no reasoning", budget, got)
		}
	}
	if strings.Contains(whole, "left out") || strings.Count(whole, "<assistant>") != 40 {
		t.Fatalf("within its budget the catch-up is %q, want all 40 answers and nothing left out", whole)
	}
}

func TestACatchUpCutsACallsLongOutputAndSaysHowMuch(t *testing.T) {
	output := strings.Repeat("é", catchUpOutputChars)
	chat, _ := chatOf(t, chatlog.User{Text: "read it"}, chatlog.Call{Name: "Read", Status: chatlog.CallDone, Output: chatlog.Output{Text: output}})
	got, err := renderCatchUp(context.Background(), chat, 0, catchUpChars, false)
	if err != nil {
		t.Fatal(err)
	}
	requireInOrder(t, got, "<output>\n"+output[:catchUpOutputChars], fmt.Sprintf("\n[%d more characters cut]\n</output>", len(output)-catchUpOutputChars))
}
