package store

import (
	"database/sql"
	"encoding/json"
	"fmt"
)

func init() {
	registerMigration(migration{
		version: 1798680000262946,
		desc:    "session runtime standing verdict and proposal",
		apply:   applyMigration1798680000262946,
	})
}

type backfilledStandingVerdict struct {
	Claim       string `json:"claim"`
	ObservedAt  string `json:"observed_at"`
	ReplyAt     string `json:"reply_at,omitempty"`
	TurnApplied bool   `json:"turn_applied"`
	AppliedAt   string `json:"applied_at"`
}

func applyMigration1798680000262946(tx *sql.Tx) error {
	for _, stmt := range []string{
		`ALTER TABLE session_runtime ADD COLUMN standing_verdict TEXT NOT NULL DEFAULT ''`,
		`ALTER TABLE session_runtime ADD COLUMN proposal TEXT NOT NULL DEFAULT ''`,
	} {
		if _, err := tx.Exec(stmt); err != nil {
			return err
		}
	}
	return backfillStandingVerdicts(tx)
}

func backfillStandingVerdicts(tx *sql.Tx) error {
	rows, err := tx.Query(`
SELECT r.session_id, r.state_since, COALESCE(r.judged_through, '')
FROM session_runtime r
JOIN sessions s ON s.id = r.session_id
WHERE r.standing_verdict = ''
  AND r.state = 'waiting_input'
  AND s.closed_at = ''
  AND s.kind = 'terminal'
  AND r.failure = ''
  AND r.agent_driver_run_id = ''
  AND r.state_since != ''
  AND (s.transcript_path != '' OR r.conversation_transcript_path != '' OR r.judged_through != '')`)
	if err != nil {
		return fmt.Errorf("query waiting session_runtime rows for standing_verdict backfill: %w", err)
	}
	type candidate struct {
		sessionID     string
		stateSince    string
		judgedThrough string
	}
	var candidates []candidate
	for rows.Next() {
		var c candidate
		if err := rows.Scan(&c.sessionID, &c.stateSince, &c.judgedThrough); err != nil {
			rows.Close()
			return err
		}
		candidates = append(candidates, c)
	}
	if err := rows.Close(); err != nil {
		return err
	}
	if err := rows.Err(); err != nil {
		return err
	}
	for _, c := range candidates {
		encoded, err := json.Marshal(backfilledStandingVerdict{
			Claim:       "waiting",
			ObservedAt:  c.stateSince,
			ReplyAt:     c.judgedThrough,
			TurnApplied: true,
			AppliedAt:   c.stateSince,
		})
		if err != nil {
			return fmt.Errorf("marshal standing_verdict for %s: %w", c.sessionID, err)
		}
		if _, err := tx.Exec(
			`UPDATE session_runtime SET standing_verdict = ? WHERE session_id = ? AND standing_verdict = ''`,
			string(encoded),
			c.sessionID,
		); err != nil {
			return fmt.Errorf("backfill standing_verdict for %s: %w", c.sessionID, err)
		}
	}
	return nil
}
