package daemon

import (
	"strings"
	"sync"
	"time"

	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/sessioncost"
	"github.com/victorarias/attn/internal/stepclock"
)

// SessionCostFactWindow spaces one session's session.cost.changed facts. A working agent's usage grows about every
// 8 s (p50 on the production bus, 2026-11-01); replaying that bus's 24 h to 2026-11-29 through a 30 s window cut its
// cost facts from 19,976 to 7,320 and its busiest hour from 2,493 to 949.
const SessionCostFactWindow = 30 * time.Second

const SessionCostFactTimer stepclock.Name = "session-cost-fact"

type sessionCostWindows struct {
	mu   sync.Mutex
	open map[protocol.SessionID]*costWindow
}

type costWindow struct{ grew bool }

func (d *Daemon) publishSessionCostChanged(session protocol.SessionID) {
	windows := &d.costWindows
	windows.mu.Lock()
	if window := windows.open[session]; window != nil {
		window.grew = true
		windows.mu.Unlock()
		return
	}
	if windows.open == nil {
		windows.open = make(map[protocol.SessionID]*costWindow)
	}
	windows.open[session] = &costWindow{}
	windows.mu.Unlock()
	d.publishCostAndOpenWindow(session)
}

func (d *Daemon) publishCostAndOpenWindow(session protocol.SessionID) {
	d.publishFact(FactSessionCostChanged, string(session), nil)
	d.clock.AfterFunc(SessionCostFactTimer, SessionCostFactWindow, func() {
		d.life.Go("sessionCostWindowEnd", func() { d.endSessionCostWindow(session) })
	})
}

func (d *Daemon) endSessionCostWindow(session protocol.SessionID) {
	windows := &d.costWindows
	windows.mu.Lock()
	window := windows.open[session]
	if window == nil || !window.grew {
		delete(windows.open, session)
		windows.mu.Unlock()
		return
	}
	window.grew = false
	windows.mu.Unlock()
	d.publishCostAndOpenWindow(session)
}

func (d *Daemon) decorateSessionWithCost(session *protocol.Session) {
	if session == nil || d.store == nil {
		return
	}
	state, err := d.store.SessionCost(session.ID)
	if err != nil {
		return
	}
	cost := sessioncost.Totals{UsageUnavailable: state.UsageUnavailable, MeasurementIncomplete: state.MeasurementIncomplete, Ledger: state.Ledger}
	if usage := sessionUsage(cost, d.settingValues()); usage != nil {
		session.Usage = usage
	}
}

func (d *Daemon) decorateLedgerEntriesWithUsage(entries []protocol.SessionLedgerEntry) {
	ids := make([]protocol.SessionID, len(entries))
	for i, entry := range entries {
		ids[i] = entry.ID
	}
	costs, err := d.store.SessionCostUsages(ids)
	if err != nil {
		d.logf("session ledger: read usage: %v", err)
		return
	}
	settings := d.settingValues()
	for i := range entries {
		entries[i].Usage = sessionUsage(costs[entries[i].ID], settings)
	}
}

func (d *Daemon) decorateLedgerEntryWithUsage(entry *protocol.SessionLedgerEntry) {
	if entry == nil {
		return
	}
	costs, err := d.store.SessionCostUsages([]protocol.SessionID{entry.ID})
	if err != nil {
		d.logf("session ledger: read usage for %s: %v", entry.ID, err)
		return
	}
	entry.Usage = sessionUsage(costs[entry.ID], d.settingValues())
}

func sessionUsage(state sessioncost.Totals, settings map[string]string) *protocol.SessionUsage {
	if state.UsageUnavailable {
		return nil
	}
	summary := sessioncost.Summarize(state.Ledger, settings)
	if !summary.HasUsage || !summary.Valid {
		return nil
	}
	usage := &protocol.SessionUsage{
		TotalTokens:      int(summary.TotalTokens),
		HasUnpricedUsage: summary.HasUnpricedUsage,
		Models:           make([]protocol.SessionUsageModel, 0, len(summary.Models)),
	}
	if state.MeasurementIncomplete {
		usage.MeasurementIncomplete = protocol.Ptr(true)
	}
	if summary.CostUSD != nil {
		usage.CostUsd = protocol.Ptr(*summary.CostUSD)
	}
	for _, row := range summary.Models {
		model := protocol.SessionUsageModel{
			Model:                        row.Model,
			Purpose:                      row.Purpose,
			InputTokens:                  int(row.Usage.InputTokens),
			OutputTokens:                 int(row.Usage.OutputTokens),
			CacheReadTokens:              int(row.Usage.CacheReadInputTokens),
			CacheWrite5MTokens:           int(row.Usage.CacheWrite5mInputTokens),
			CacheWrite1HTokens:           int(row.Usage.CacheWrite1hInputTokens),
			CacheWriteUnclassifiedTokens: int(row.Usage.UnclassifiedCacheWriteTokens),
			TotalTokens:                  int(row.TotalTokens),
			HasUnpricedUsage:             row.HasUnpricedUsage,
		}
		if row.CostUSD != nil {
			model.CostUsd = protocol.Ptr(*row.CostUSD)
		}
		if row.UnpricedReason != "" {
			model.UnpricedReason = protocol.Ptr(row.UnpricedReason)
		}
		usage.Models = append(usage.Models, model)
	}
	return usage
}

func isSessionCostPriceSetting(key string) bool {
	return strings.HasPrefix(key, sessioncost.SessionCostPricePrefix) ||
		strings.HasPrefix(key, sessioncost.SessionCostBilledAsPrefix)
}

func (d *Daemon) publishSessionCostReprices() {
	for _, session := range d.store.List("") {
		state, err := d.store.SessionCost(session.ID)
		if err != nil {
			continue
		}
		summary := sessioncost.Summarize(state.Ledger, nil)
		if summary.HasUsage || state.UsageUnavailable {
			d.publishFact(FactSessionCostChanged, string(session.ID), nil)
		}
	}
}
