package store

import (
	"database/sql"
	"encoding/json"
	"fmt"
	"log"

	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/sessioncost"
)

type sessionCostEntry struct {
	state   sessioncost.Checkpoint
	unsaved bool
}

func (s *Store) forgetSessionCost(sessionID protocol.SessionID) {
	s.costMu.Lock()
	delete(s.liveCosts, sessionID)
	s.costMu.Unlock()
}

func (s *Store) writeSessionCost(sessionID protocol.SessionID, state sessioncost.Checkpoint) error {
	encoded, err := json.Marshal(state)
	if err != nil {
		return fmt.Errorf("encode session cost for %s: %w", sessionID, err)
	}
	targetDB, mirrored := s.sessionReadDBLocked(sessionID)
	res, err := targetDB.Exec(upsertRuntimeCost+" AND closed_at = ''"+onRuntimeCostConflict, sessionID, string(encoded), sessionID)
	if err == nil && mirrored {
		if n, _ := res.RowsAffected(); n > 0 {
			s.mirror.markRuntimeLocked(sessionID)
		}
	}
	return err
}

func (s *Store) flushSessionCosts() {
	s.mu.Lock()
	defer s.mu.Unlock()
	s.costMu.Lock()
	defer s.costMu.Unlock()
	for sessionID, entry := range s.liveCosts {
		if !entry.unsaved {
			continue
		}
		if err := s.writeSessionCost(sessionID, entry.state); err != nil {
			log.Printf("[store] session cost: saving %s: %v", sessionID, err)
			continue
		}
		entry.unsaved = false
	}
}

func (s *Store) saveUnsavedSessionCostTx(tx *sql.Tx, sessionID protocol.SessionID) error {
	s.costMu.Lock()
	entry := s.liveCosts[sessionID]
	s.costMu.Unlock()
	if entry == nil || !entry.unsaved {
		return nil
	}
	encoded, err := json.Marshal(entry.state)
	if err != nil {
		return fmt.Errorf("encode session cost for %s: %w", sessionID, err)
	}
	_, err = tx.Exec(upsertRuntimeCost+onRuntimeCostConflict, sessionID, string(encoded), sessionID)
	return err
}

const upsertRuntimeCost = `INSERT INTO session_runtime (session_id, session_cost_json)
	SELECT ?, ? WHERE EXISTS (SELECT 1 FROM sessions WHERE id = ?`

const onRuntimeCostConflict = `) ON CONFLICT (session_id) DO UPDATE SET session_cost_json = excluded.session_cost_json`
