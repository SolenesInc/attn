package chat

import (
	"math"
	"testing"

	"github.com/victorarias/attn/internal/chatlog"
)

func TestARunCostsWhatItsEndAddsToTheSessionsCostSoFar(t *testing.T) {
	tokens := &chatlog.Usage{Input: 10, Output: 5}
	usd := func(amount float64) *chatlog.Cost { return &chatlog.Cost{Amount: amount, Currency: "USD"} }
	for _, tc := range []struct {
		name string
		ends []chatlog.End
		want map[string]float64
	}{
		{"each run costs what it added", []chatlog.End{{Model: "m", Usage: tokens, Cost: usd(0.01)}, {Usage: tokens, Cost: usd(0.03)}}, map[string]float64{"0": 0.01, "1": 0.02}},
		{"a run with no tokens carries its cost to the next run", []chatlog.End{{Model: "m", Usage: tokens, Cost: usd(0.01)}, {Cost: usd(0.02)}, {Usage: tokens, Cost: usd(0.05)}}, map[string]float64{"0": 0.01, "2": 0.04}},
		{"a lower cost is a new session", []chatlog.End{{Model: "m", Usage: tokens, Cost: usd(0.05)}, {Usage: tokens, Cost: usd(0.01)}}, map[string]float64{"0": 0.05, "1": 0.01}},
		{"a run before any model is named counts in the first run that has one", []chatlog.End{{Usage: tokens, Cost: usd(0.01)}, {Model: "m", Usage: tokens, Cost: usd(0.03)}}, map[string]float64{"1": 0.03}},
		{"a cost in another currency is not counted", []chatlog.End{{Model: "m", Usage: tokens, Cost: &chatlog.Cost{Amount: 7, Currency: "EUR"}}}, map[string]float64{"0": 0}},
		{"a run with no tokens and no cost spent nothing", []chatlog.End{{Model: "m"}}, map[string]float64{}},
		{"each harness's session costs from its own last run", []chatlog.End{{Harness: "claude", Model: "m", Usage: tokens, Cost: usd(0.01)}, {Harness: "codex", Model: "m", Usage: tokens, Cost: usd(0.04)}, {Harness: "claude", Usage: tokens, Cost: usd(0.03)}}, map[string]float64{"0": 0.01, "1": 0.04, "2": 0.02}},
	} {
		t.Run(tc.name, func(t *testing.T) {
			var entries []chatlog.Entry
			for i, end := range tc.ends {
				entries = append(entries, chatlog.Entry{Seq: int64(i + 1), ID: string(rune('0' + i)), Data: end})
				entries = append(entries, chatlog.Entry{Seq: int64(i + 100), ID: "n", Data: chatlog.Notice{}})
			}
			got := map[string]float64{}
			for _, o := range spentBy(entries) {
				if o.Model != "m" {
					t.Errorf("run %s spent on model %q, want m", o.ObservationID, o.Model)
				}
				got[o.ObservationID] = o.Usage.ReportedCostUSD
			}
			if len(got) != len(tc.want) {
				t.Fatalf("runs that spent: %v, want %v", got, tc.want)
			}
			for id, want := range tc.want {
				if math.Abs(got[id]-want) > 1e-12 {
					t.Errorf("run %s cost %v, want %v", id, got[id], want)
				}
			}
		})
	}
}
