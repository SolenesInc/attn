package chat

import (
	"context"
	"math"

	"github.com/victorarias/attn/internal/chatlog"
	"github.com/victorarias/attn/internal/sessioncost"
)

// usageSource is the one source of a chat's cost, whichever harness runs it, so a report of any of them replaces the
// last.
const usageSource = "chat"

func (c *Chat) ReportUsage(ctx context.Context) {
	marks, err := c.log.Marks(ctx, math.MaxInt64)
	if err != nil {
		c.h.host.Logf("%s: chat %s: read what its runs spent: %v", c.h.def.ID(), c.id, err)
		return
	}
	if spent := spentBy(marks.Entries); len(spent) > 0 {
		c.h.host.Events().Usage(c.id, usageSource, true, spent)
	}
}

func spentBy(entries []chatlog.Entry) []sessioncost.Observation {
	var spent []sessioncost.Observation
	models, paidBy := map[string]string{}, map[string]float64{}
	for _, e := range entries {
		end, ok := e.Data.(chatlog.End)
		if !ok {
			continue
		}
		if end.Model != "" {
			models[end.Harness] = end.Model
		}
		model, paid := models[end.Harness], paidBy[end.Harness]
		var usage sessioncost.Usage
		if u := end.Usage; u != nil {
			usage = sessioncost.Usage{InputTokens: u.Input, OutputTokens: u.Output, CacheReadInputTokens: u.CachedRead, UnclassifiedCacheWriteTokens: u.CachedWrite}
		}
		counted := paid
		if c := end.Cost; c != nil && c.Currency == "USD" {
			usage.ReportedCostUSD, counted = c.Amount-paid, c.Amount
			if c.Amount < paid {
				usage.ReportedCostUSD = c.Amount
			}
		}
		if model == "" || !usage.HasUsage() {
			continue
		}
		paidBy[end.Harness] = counted
		spent = append(spent, sessioncost.Observation{ObservationID: e.ID, Model: model, Purpose: sessioncost.PurposeAgent, Usage: usage})
	}
	return spent
}
