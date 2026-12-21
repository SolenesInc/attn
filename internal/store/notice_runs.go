package store

import (
	"time"

	"github.com/victorarias/attn/internal/protocol"
)

func (s *Store) AddNoticeRun(profileID, reportID string, run protocol.NoticeRun) error {
	s.mu.Lock()
	defer s.mu.Unlock()
	_, err := s.home.db.Exec(`INSERT OR IGNORE INTO notice_runs(profile_id, ended_at, session_id, tokens_in, tokens_out, usd, report_id)
		SELECT ?,?,?,?,?,?,? WHERE EXISTS (SELECT 1 FROM profiles WHERE id = ? AND deleted_at = '')`,
		profileID, run.EndedAt, string(run.SessionID), run.TokensIn, run.TokensOut, run.Usd, reportID, profileID)
	return err
}

func (s *Store) NoticeRunCost(profileID string, since time.Time) (protocol.NoticeRunCost, error) {
	s.mu.RLock()
	defer s.mu.RUnlock()
	var cost protocol.NoticeRunCost
	err := s.home.db.QueryRow(`SELECT COUNT(*), COUNT(DISTINCT session_id), COALESCE(SUM(tokens_in), 0), COALESCE(SUM(tokens_out), 0),
		TOTAL(usd), COALESCE(MAX(usd IS NULL), 0) FROM notice_runs WHERE profile_id = ? AND ended_at >= ?`,
		profileID, ModelCallTime(since)).Scan(&cost.Runs, &cost.Agents, &cost.TokensIn, &cost.TokensOut, &cost.CostUsd, &cost.HasUnpricedUsage)
	return cost, err
}

func (s *Store) PruneNoticeRuns(before time.Time) (int64, error) {
	s.mu.Lock()
	defer s.mu.Unlock()
	result, err := s.home.db.Exec(`DELETE FROM notice_runs WHERE ended_at < ?`, ModelCallTime(before))
	if err != nil {
		return 0, err
	}
	return result.RowsAffected()
}
