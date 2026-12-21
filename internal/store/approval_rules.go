package store

import (
	"database/sql"
	"errors"
	"time"

	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/shortid"
)

const approvalRuleColumns = "id, tool, pattern, scope, made_in, made_at"

func (s *Store) ApprovalRules(profile string) ([]protocol.ApprovalRule, error) {
	return s.approvalRules("WHERE profile_id = ?", profile)
}

func (s *Store) ApprovalRulesInScope(profile string, session protocol.SessionID) ([]protocol.ApprovalRule, error) {
	return s.approvalRules("WHERE profile_id = ? AND (scope = 'always' OR made_in = ?)", profile, session)
}

func (s *Store) approvalRules(where string, args ...any) ([]protocol.ApprovalRule, error) {
	s.mu.RLock()
	defer s.mu.RUnlock()
	if s.db == nil {
		return nil, sql.ErrConnDone
	}
	var rules []protocol.ApprovalRule
	seen := make(map[string]bool)
	queryDB := func(db *sql.DB) error {
		rows, err := db.Query("SELECT "+approvalRuleColumns+" FROM approval_rules "+where+" ORDER BY rowid", args...)
		if err != nil {
			return err
		}
		defer rows.Close()
		for rows.Next() {
			var r protocol.ApprovalRule
			if err := rows.Scan(&r.ID, &r.Tool, &r.Pattern, &r.Scope, &r.MadeIn, &r.MadeAt); err != nil {
				return err
			}
			if !seen[r.ID] {
				seen[r.ID] = true
				rules = append(rules, r)
			}
		}
		return rows.Err()
	}
	if err := queryDB(s.db); err != nil {
		return nil, err
	}
	if s.hasMirror.Load() && s.mirrorDB != nil {
		if err := queryDB(s.mirrorDB); err != nil {
			return nil, err
		}
	}
	return rules, nil
}

func (s *Store) KeepApprovalRules(profile string, madeIn protocol.SessionID, scope protocol.ApprovalRuleScope, tool string, patterns []string, now time.Time) ([]protocol.ApprovalRule, error) {
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.db == nil {
		return nil, sql.ErrConnDone
	}
	tx, err := s.db.Begin()
	if err != nil {
		return nil, err
	}
	defer tx.Rollback()
	kept := make([]protocol.ApprovalRule, 0, len(patterns))
	for _, pattern := range patterns {
		id, err := shortid.New("rule-")
		if err != nil {
			return nil, err
		}
		if _, err := tx.Exec(`INSERT INTO approval_rules (id, profile_id, tool, pattern, scope, made_in, made_at) VALUES (?, ?, ?, ?, ?, ?, ?) ON CONFLICT DO NOTHING`,
			id, profile, tool, pattern, scope, madeIn, string(protocol.NewTimestamp(now))); err != nil {
			return nil, err
		}
		var r protocol.ApprovalRule
		if err := tx.QueryRow("SELECT "+approvalRuleColumns+` FROM approval_rules
			WHERE profile_id = ? AND scope = ? AND (scope = 'always' OR made_in = ?) AND tool = ? AND pattern = ?`,
			profile, scope, madeIn, tool, pattern).Scan(&r.ID, &r.Tool, &r.Pattern, &r.Scope, &r.MadeIn, &r.MadeAt); err != nil {
			return nil, err
		}
		kept = append(kept, r)
	}
	return kept, tx.Commit()
}

func (s *Store) ApprovalRuleProfile(id string) (string, bool, error) {
	s.mu.RLock()
	defer s.mu.RUnlock()
	if s.db == nil {
		return "", false, sql.ErrConnDone
	}
	var profileID string
	err := s.db.QueryRow("SELECT profile_id FROM approval_rules WHERE id = ?", id).Scan(&profileID)
	if errors.Is(err, sql.ErrNoRows) {
		return "", false, nil
	}
	if err != nil {
		return "", false, err
	}
	return profileID, true, nil
}

var ErrNoApprovalRule = errors.New("no approval rule has that id in this profile")

func (s *Store) RevokeApprovalRule(profile, id string) error {
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.db == nil {
		return sql.ErrConnDone
	}
	res, err := s.db.Exec("DELETE FROM approval_rules WHERE profile_id = ? AND id = ?", profile, id)
	if err != nil {
		return err
	}
	if n, _ := res.RowsAffected(); n == 0 {
		return ErrNoApprovalRule
	}
	return nil
}
