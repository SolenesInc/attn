package chat

import (
	"context"
	"math"
	"os"

	"github.com/victorarias/attn/internal/chatlog"
	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/sessioncost"
	"github.com/victorarias/attn/internal/tooldetect"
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
			usage = sessioncost.Usage{InputTokens: u.Input, OutputTokens: u.Output, CacheReadInputTokens: u.CachedRead}
			if end.Cost == nil {
				usage.CacheWrite5mInputTokens = u.CachedWrite
			} else {
				usage.UnclassifiedCacheWriteTokens = u.CachedWrite
			}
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

func (c *Chat) ReportTool(call chatlog.Call) {
	home, _ := os.UserHomeDir()
	cwd := ""
	if session := c.h.host.Sessions().Get(c.id); session != nil {
		cwd = session.Directory
	}
	var use harness.ToolUse
	switch call.Tool {
	case chatlog.ToolEdit:
		use.EditedFiles = tooldetect.MarkdownFiles(call.Paths, cwd, home)
		if len(call.Paths) == 0 {
			use.EditedFiles = tooldetect.MarkdownEdits("edit", call.Input, cwd, home)
		}
	case chatlog.ToolExecute:
		use.PullRequests = tooldetect.PullRequestsCreated("shell", call.Input, call.Output.Text)
	}
	if len(use.EditedFiles) == 0 && len(use.PullRequests) == 0 {
		return
	}
	if err := c.h.host.Events().Tool(c.id, use); err != nil {
		c.h.host.Logf("%s: chat %s: record what call %s did: %v", c.h.def.ID(), c.id, call.Name, err)
	}
}
