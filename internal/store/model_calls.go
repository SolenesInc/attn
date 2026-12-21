package store

import (
	"time"

	"github.com/victorarias/attn/internal/protocol"
)

const modelCallTimeLayout = "2006-01-02T15:04:05.000Z"

func (s *Store) AddModelCall(profileID, reportID string, call protocol.ModelCall) (added bool, err error) {
	s.mu.Lock()
	defer s.mu.Unlock()
	result, err := s.home.db.Exec(`INSERT OR IGNORE INTO model_calls(profile_id, at, task, sender, purpose, session_id, harness, model, took_ms, model_ms, tokens_in, tokens_out, cost_usd, usd_source, outcome, report_id)
		SELECT ?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,? WHERE EXISTS (SELECT 1 FROM profiles WHERE id = ? AND deleted_at = '')`,
		profileID, call.At, call.Task, protocol.Deref(call.Sender), protocol.Deref(call.Purpose), string(protocol.Deref(call.SessionID)), call.Harness, call.Model,
		call.TookMs, protocol.Deref(call.ModelMs), call.TokensIn, call.TokensOut, protocol.Deref(call.CostUsd), string(call.UsdSource), string(call.Outcome), reportID, profileID)
	if err != nil {
		return false, err
	}
	rows, err := result.RowsAffected()
	return rows > 0, err
}

func ModelCallTime(at time.Time) string {
	return at.UTC().Format(modelCallTimeLayout)
}

type ModelCallFilter struct {
	Sender string
	Task   string
	Since  time.Time
	Limit  int
}

func (s *Store) ModelCalls(profileID string, filter ModelCallFilter) ([]protocol.ModelCall, error) {
	since, limit := "", -1
	if !filter.Since.IsZero() {
		since = ModelCallTime(filter.Since)
	}
	if filter.Limit > 0 {
		limit = filter.Limit
	}
	s.mu.RLock()
	defer s.mu.RUnlock()
	rows, err := s.home.db.Query(`SELECT at, task, sender, purpose, session_id, harness, model, took_ms, model_ms, tokens_in, tokens_out, cost_usd, usd_source, outcome FROM model_calls
		WHERE profile_id = ? AND (? = '' OR sender = ?) AND (? = '' OR task = ?) AND at >= ? ORDER BY at DESC, id DESC LIMIT ?`,
		profileID, filter.Sender, filter.Sender, filter.Task, filter.Task, since, limit)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	calls := []protocol.ModelCall{}
	for rows.Next() {
		var call protocol.ModelCall
		var sender, purpose, session, usdSource, outcome string
		var modelMs int
		var cost float64
		if err := rows.Scan(&call.At, &call.Task, &sender, &purpose, &session, &call.Harness, &call.Model, &call.TookMs, &modelMs, &call.TokensIn, &call.TokensOut, &cost, &usdSource, &outcome); err != nil {
			return nil, err
		}
		if sender != "" {
			call.Sender, call.Purpose = protocol.Ptr(sender), protocol.Ptr(purpose)
		}
		if session != "" {
			call.SessionID = protocol.Ptr(protocol.SessionID(session))
		}
		if modelMs > 0 {
			call.ModelMs = protocol.Ptr(modelMs)
		}
		call.UsdSource = protocol.ModelCallUsdSource(usdSource)
		if call.UsdSource != protocol.ModelCallUsdSourceUnpriced {
			call.CostUsd = protocol.Ptr(cost)
		}
		call.Outcome = protocol.ModelCallOutcome(outcome)
		calls = append(calls, call)
	}
	return calls, rows.Err()
}

func (s *Store) TaskCosts(profileID string, since time.Time) ([]protocol.TaskCost, error) {
	s.mu.RLock()
	defer s.mu.RUnlock()
	rows, err := s.home.db.Query(`SELECT task, purpose, COUNT(*), SUM(tokens_in), SUM(tokens_out),
		TOTAL(CASE WHEN usd_source != 'unpriced' THEN cost_usd END) AS usd, MAX(usd_source = 'unpriced')
		FROM model_calls WHERE profile_id = ? AND at >= ?
		GROUP BY task, purpose ORDER BY usd DESC, COUNT(*) DESC, task, purpose`,
		profileID, ModelCallTime(since))
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	costs := []protocol.TaskCost{}
	for rows.Next() {
		var cost protocol.TaskCost
		var purpose string
		if err := rows.Scan(&cost.Task, &purpose, &cost.Calls, &cost.TokensIn, &cost.TokensOut, &cost.CostUsd, &cost.HasUnpricedUsage); err != nil {
			return nil, err
		}
		if purpose != "" {
			cost.Purpose = protocol.Ptr(purpose)
		}
		costs = append(costs, cost)
	}
	return costs, rows.Err()
}

func (s *Store) PruneModelCalls(before time.Time) (int64, error) {
	s.mu.Lock()
	defer s.mu.Unlock()
	result, err := s.home.db.Exec(`DELETE FROM model_calls WHERE at < ?`, ModelCallTime(before))
	if err != nil {
		return 0, err
	}
	return result.RowsAffected()
}
