package acp

import (
	"context"
	"math"
	"os"

	acpconn "github.com/victorarias/attn/internal/acp"
	"github.com/victorarias/attn/internal/chatlog"
	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/sessioncost"
	"github.com/victorarias/attn/internal/tooldetect"
)

// usageSource is the one source of a chat's cost, whichever harness runs it, so a report of any of them replaces the
// last.
const usageSource = "chat"

// reportUsage tells attn what each run of the chat spent, read whole from its ends, so a report replaces the last.
func (h *handler) reportUsage(ctx context.Context) {
	marks, err := h.c.log.Marks(ctx, math.MaxInt64)
	if err != nil {
		h.c.h.host.Logf("%s: chat %s: read what its runs spent: %v", h.c.h.def.ID(), h.c.id, err)
		return
	}
	if spent := spentBy(marks.Entries); len(spent) > 0 {
		h.c.h.host.Events().Usage(h.c.id, usageSource, true, spent)
	}
}

// spentBy is one observation for each run that spent tokens or money. An end's cost is its harness's session's so
// far, as ACP's usage_update defines it, so a run's is what it adds to the last one counted of that harness; a lower
// one is a new session, which starts from nothing.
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

// reportTool tells attn the markdown files a returned call edited and the pull requests it opened, by what the call
// does rather than what its agent names its tool.
func (h *handler) reportTool(call chatlog.Call) {
	home, _ := os.UserHomeDir()
	var use harness.ToolUse
	switch call.Tool {
	case chatlog.ToolEdit:
		if call.Name != acpconn.ToolEdit {
			break
		}
		use.EditedFiles = tooldetect.MarkdownFiles(call.Paths, h.cwd(), home)
		if len(call.Paths) == 0 {
			use.EditedFiles = tooldetect.MarkdownEdits("edit", call.Input, h.cwd(), home)
		}
	case chatlog.ToolExecute:
		use.PullRequests = tooldetect.PullRequestsCreated("shell", call.Input, call.Output.Text)
	}
	if len(use.EditedFiles) == 0 && len(use.PullRequests) == 0 {
		return
	}
	if err := h.c.h.host.Events().Tool(h.c.id, use); err != nil {
		h.c.h.host.Logf("%s: chat %s: record what call %s did: %v", h.c.h.def.ID(), h.c.id, call.Name, err)
	}
}
