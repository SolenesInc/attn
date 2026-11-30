package store

import (
	"time"

	"github.com/victorarias/attn/internal/protocol"
)

func (s *Store) AddNoticeRun(profileID, reportID string, run protocol.NoticeRun) error {
	s.mu.Lock()
	defer s.mu.Unlock()
	_, err := s.db.Exec(`INSERT OR IGNORE INTO notice_runs(profile_id, ended_at, session_id, tokens_in, tokens_out, usd, report_id)
		SELECT ?,?,?,?,?,?,? WHERE EXISTS (SELECT 1 FROM profiles WHERE id = ? AND deleted_at = '')`,
		profileID, run.EndedAt, string(run.SessionID), run.TokensIn, run.TokensOut, run.Usd, reportID, profileID)
	return err
}

func (s *Store) PruneNoticeRuns(before time.Time) (int64, error) {
	s.mu.Lock()
	defer s.mu.Unlock()
	result, err := s.db.Exec(`DELETE FROM notice_runs WHERE ended_at < ?`, ModelCallTime(before))
	if err != nil {
		return 0, err
	}
	return result.RowsAffected()
}
