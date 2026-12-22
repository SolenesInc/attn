package store

import (
	"database/sql"
	"encoding/json"
	"errors"
	"fmt"
	"log"
	"sort"
	"strings"
	"time"

	"github.com/victorarias/attn/internal/faultpoint"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/sessionref"
	"github.com/victorarias/attn/internal/stepclock"
	"github.com/victorarias/attn/internal/who"
)

const SessionLedgerDefaultLimit = 20

const SessionLedgerMaxLimit = 1000

var ErrSessionClosed = errors.New("session is closed")

type SessionClose struct {
	By            who.Actor
	Reason        string
	FallbackLabel string
	BotRemoved    string
}

type SessionLedgerScope string

const (
	SessionLedgerLive   SessionLedgerScope = "live"
	SessionLedgerClosed SessionLedgerScope = "closed"
	SessionLedgerAll    SessionLedgerScope = "all"
)

type SessionLedgerQuery struct {
	Scope      SessionLedgerScope
	Limit      int
	Before     string
	ProfileID  string
	Repository string
	Since      time.Time
	Until      time.Time
	Facets     bool
}

type SessionLedgerPage struct {
	Entries    []protocol.SessionLedgerEntry
	Omitted    int
	NextBefore string
	Facets     *protocol.SessionLedgerFacets
}

type ErrUnknownLedgerCursor struct{ ID string }

func (e *ErrUnknownLedgerCursor) Error() string {
	return fmt.Sprintf("no session %q in the ledger to page from", e.ID)
}

type ErrLedgerLimitTooLarge struct{ Asked, Max int }

func (e *ErrLedgerLimitTooLarge) Error() string {
	return fmt.Sprintf("asked for %d rows but one page holds at most %d; ask for %d or fewer and paginate with the last row's id",
		e.Asked, e.Max, e.Max)
}

type SessionClosure struct {
	Recorded             bool
	Asks                 []string
	ReleasedConversation string
}

func (s *Store) CloseSession(id protocol.SessionID, closed SessionClose, now time.Time, closedAskFact ...string) (SessionClosure, error) {
	s.mu.Lock()
	defer s.mu.Unlock()

	by := closed.By
	if by.IsZero() {
		by = who.User()
	}
	at := now.UTC().Format(time.RFC3339Nano)
	delete(s.touchedAt, id)

	if s.home.db == nil {
		session := s.sessions[id]
		if session == nil {
			return SessionClosure{}, nil
		}
		if s.sessionCloses == nil {
			s.sessionCloses = make(map[protocol.SessionID]sessionCloseMark)
		}
		if _, already := s.sessionCloses[id]; already {
			return SessionClosure{}, nil
		}
		if rec, ok := s.runtimeRecords[id]; ok {
			rec.Live = false
			s.runtimeRecords[id] = rec
		}
		if session.Agent == protocol.AgentShellValue && session.Label == "" {
			session.Label = closed.FallbackLabel
		}
		delete(s.sessions, id)
		s.sessionCloses[id] = sessionCloseMark{At: at, By: by, Reason: strings.TrimSpace(closed.Reason), session: session}
		if cost, tracked := s.sessionCosts[id]; tracked {
			finalizeSessionCost(&cost)
			s.sessionCosts[id] = cost
		}
		return SessionClosure{Recorded: true}, nil
	}

	tx, err := s.home.db.Begin()
	if err != nil {
		return SessionClosure{}, fmt.Errorf("close session %s: %w", id, err)
	}
	defer tx.Rollback()
	closed.By = by
	askFact := ""
	if len(closedAskFact) > 0 {
		askFact = closedAskFact[0]
	}
	closedNow, emptied, asks, err := s.closeSessionTx(tx, id, closed, at, askFact)
	if err != nil || !closedNow {
		return SessionClosure{}, err
	}
	released, err := conversationReleasedByTx(tx, id)
	if err != nil {
		return SessionClosure{}, fmt.Errorf("close session %s: %w", id, err)
	}
	if err := tx.Commit(); err != nil {
		return SessionClosure{}, fmt.Errorf("close session %s: %w", id, err)
	}
	s.announceTerminalBindingsLocked()
	if emptied {
		s.announceEmptyDesktop(now)
	}
	s.forgetSessionCost(id)
	return SessionClosure{Recorded: true, Asks: asks, ReleasedConversation: released}, nil
}

func conversationReleasedByTx(tx *sql.Tx, id protocol.SessionID) (string, error) {
	var conversation string
	err := tx.QueryRow(`SELECT closed.resume_session_id FROM sessions AS closed
		WHERE closed.id = ? AND TRIM(closed.resume_session_id) != ''
		AND NOT EXISTS (SELECT 1 FROM sessions AS other WHERE other.resume_session_id = closed.resume_session_id AND other.host = closed.host AND other.agent = closed.agent AND other.closed_at = '' AND other.id != closed.id)`, id).Scan(&conversation)
	if errors.Is(err, sql.ErrNoRows) {
		return "", nil
	}
	return strings.TrimSpace(conversation), err
}

func (s *Store) closeSessionTx(tx *sql.Tx, id protocol.SessionID, closed SessionClose, at, closedAskFact string) (bool, bool, []string, error) {
	result, err := tx.Exec(`UPDATE sessions SET closed_at = ?, closed_by = ?, close_reason = ?,
		user_label = CASE WHEN agent = 'shell' AND user_label = '' THEN ? ELSE user_label END
		WHERE id = ? AND closed_at = ''`, at, closed.By, strings.TrimSpace(closed.Reason), closed.FallbackLabel, id)
	if err != nil {
		return false, false, nil, fmt.Errorf("close session %s: %w", id, err)
	}
	affected, err := result.RowsAffected()
	if err != nil {
		return false, false, nil, fmt.Errorf("close session %s: %w", id, err)
	}
	if affected != 1 {
		return false, false, nil, nil
	}
	if err := s.saveUnsavedSessionCostTx(tx, id); err != nil {
		return false, false, nil, fmt.Errorf("close session %s: %w", id, err)
	}
	if err := finalizeSessionCostTx(tx, id); err != nil {
		return false, false, nil, fmt.Errorf("close session %s: %w", id, err)
	}
	unplacedAt := stepclock.Process().Wall().UTC().Format(sortableTimeFormat)
	if err := unplaceClosingSession(tx, unplacedAt, id); err != nil {
		return false, false, nil, fmt.Errorf("close session %s: %w", id, err)
	}
	if err := settleOwedTurnsTx(tx, unplacedAt, `?`, id); err != nil {
		return false, false, nil, fmt.Errorf("close session %s turn: %w", id, err)
	}
	if _, err := tx.Exec(`UPDATE session_runtime SET live = 0 WHERE session_id = ?`, id); err != nil {
		return false, false, nil, fmt.Errorf("close session %s runtime live: %w", id, err)
	}
	if _, err := tx.Exec(`DELETE FROM terminal_bindings WHERE session_id = ?`, id); err != nil {
		return false, false, nil, fmt.Errorf("close session %s terminal bindings: %w", id, err)
	}
	if _, err := tx.Exec(`DELETE FROM phone_push_bells WHERE session_id = ?`, id); err != nil {
		return false, false, nil, fmt.Errorf("close session %s phone push bells: %w", id, err)
	}
	if _, err := tx.Exec(`DELETE FROM approval_rules WHERE scope = 'session' AND made_in = ?`, id); err != nil {
		return false, false, nil, fmt.Errorf("close session %s approval rules: %w", id, err)
	}
	asks, err := closeAsksTo(tx, who.ToSession(id))
	if err != nil {
		return false, false, nil, fmt.Errorf("close session %s asks: %w", id, err)
	}
	if err := appendFactsForIDs(tx, closedAskFact, asks, stepclock.Process().Wall()); err != nil {
		return false, false, nil, fmt.Errorf("close session %s ask facts: %w", id, err)
	}
	if err := removeSessionBotTx(tx, id, closed.BotRemoved, stepclock.Process().Wall()); err != nil {
		return false, false, nil, fmt.Errorf("close session %s bot: %w", id, err)
	}
	emptied, err := stampEmptyDesktops(tx, unplacedAt)
	if err != nil {
		return false, false, nil, fmt.Errorf("close session %s: %w", id, err)
	}
	return true, emptied, asks, nil
}

func finalizeSessionCostTx(tx *sql.Tx, id protocol.SessionID) error {
	var raw string
	if err := tx.QueryRow("SELECT session_cost_json FROM sessions_with_runtime AS sessions WHERE id = ?", id).Scan(&raw); err != nil {
		return err
	}
	state, err := decodeSessionMonitorCost(raw)
	if err != nil {
		return err
	}
	if !finalizeSessionCost(&state) {
		return nil
	}
	encoded, err := json.Marshal(state)
	if err != nil {
		return err
	}
	_, err = tx.Exec(upsertRuntimeCost+onRuntimeCostConflict, id, string(encoded), id)
	return err
}

func (s *Store) ReopenSession(id protocol.SessionID) error {
	s.mu.Lock()
	defer s.mu.Unlock()

	if s.home.db == nil {
		mark, closed := s.sessionCloses[id]
		if !closed {
			return nil
		}
		s.sessions[id] = mark.session
		delete(s.sessionCloses, id)
		if rec, ok := s.runtimeRecords[id]; ok {
			rec.Live = false
			s.runtimeRecords[id] = rec
		}
		return nil
	}

	tx, err := s.home.db.Begin()
	if err != nil {
		return fmt.Errorf("reopen session %s: %w", id, err)
	}
	defer tx.Rollback()

	var profileID string
	err = tx.QueryRow("SELECT profile_id FROM sessions WHERE id = ? AND closed_at <> ''", id).
		Scan(&profileID)
	if errors.Is(err, sql.ErrNoRows) {
		return nil
	}
	if err != nil {
		return fmt.Errorf("reopen session %s: %w", id, err)
	}
	if profileID != "" {
		if _, err := loadLiveProfile(tx, profileID); err != nil {
			return fmt.Errorf("reopen session %s: %w", id, err)
		}
	}
	if _, err := tx.Exec(`UPDATE sessions SET closed_at = '', closed_by = '', close_reason = '' WHERE id = ?`, id); err != nil {
		return fmt.Errorf("reopen session %s: %w", id, err)
	}
	if _, err := tx.Exec(`UPDATE session_runtime SET live = 0 WHERE session_id = ?`, id); err != nil {
		return fmt.Errorf("reopen session %s runtime live: %w", id, err)
	}
	if err := tx.Commit(); err != nil {
		return fmt.Errorf("reopen session %s: %w", id, err)
	}
	return nil
}

func (s *Store) SessionClosed(id protocol.SessionID) bool {
	s.mu.RLock()
	defer s.mu.RUnlock()
	return s.sessionClosedLocked(id)
}

func (s *Store) sessionClosedLocked(id protocol.SessionID) bool {
	if s.home.db == nil {
		_, closed := s.sessionCloses[id]
		return closed
	}
	q, _ := s.sessionReadDBLocked(id)
	return sessionClosedIn(q, id)
}

func sessionClosedIn(q rowQuerier, id protocol.SessionID) bool {
	var closedAt string
	if err := q.QueryRow("SELECT closed_at FROM sessions WHERE id = ?", id).Scan(&closedAt); err != nil {
		return false
	}
	return closedAt != ""
}

func (s *Store) SessionLedgerEntry(id protocol.SessionID) *protocol.SessionLedgerEntry {
	s.mu.RLock()
	defer s.mu.RUnlock()

	if s.home.db == nil {
		return s.ledgerEntryMemoryLocked(id)
	}

	q, selectClause := s.home.db, ledgerSelect
	if mdb := s.mirror.sessionDBLocked(id); mdb != nil {
		q, selectClause = mdb, mirrorLedgerSelect
	}
	row := q.QueryRow(selectClause+" FROM sessions_with_runtime AS sessions WHERE "+ledgerVisible+" AND id = ?", id)
	entry, err := s.scanLedgerEntry(row)
	if err != nil {
		return nil
	}
	return &entry
}

func (s *Store) ClosedSessionsNamed(ref, profileID string, limit int) ([]protocol.SessionLedgerEntry, error) {
	s.mu.RLock()
	defer s.mu.RUnlock()

	var matches []protocol.SessionLedgerEntry
	if s.home.db == nil {
		for id := range s.sessionCloses {
			entry := s.ledgerEntryMemoryLocked(id)
			if sessionref.Names(ref, id) && (profileID == "" || entry.ProfileID == profileID) && len(matches) < limit {
				matches = append(matches, *entry)
			}
		}
		return matches, nil
	}

	rows, err := s.home.db.Query(ledgerSelect+" FROM sessions_with_runtime AS sessions WHERE "+ledgerVisible+
		" AND closed_at <> '' AND id >= ?1 AND id < ?1 || char(0x10FFFF) AND (?2 = '' OR profile_id = ?2)", sessionref.IDPrefix(ref), profileID)
	if err != nil {
		return nil, fmt.Errorf("read closed sessions matching %s: %w", ref, err)
	}
	defer rows.Close()
	for len(matches) < limit && rows.Next() {
		entry, err := s.scanLedgerEntry(rows)
		if err != nil {
			return nil, fmt.Errorf("read closed sessions matching %s: %w", ref, err)
		}
		if sessionref.Names(ref, entry.ID) {
			matches = append(matches, entry)
		}
	}
	if err := rows.Err(); err != nil {
		return nil, fmt.Errorf("read closed sessions matching %s: %w", ref, err)
	}
	return matches, nil
}

func (s *Store) SessionLedger(query SessionLedgerQuery) (SessionLedgerPage, error) {
	limit := query.Limit
	if limit <= 0 {
		limit = SessionLedgerDefaultLimit
	}
	if limit > SessionLedgerMaxLimit {
		return SessionLedgerPage{}, &ErrLedgerLimitTooLarge{Asked: limit, Max: SessionLedgerMaxLimit}
	}

	s.mu.RLock()
	defer s.mu.RUnlock()

	if s.home.db == nil {
		return s.sessionLedgerMemory(query, limit)
	}
	return s.sessionLedgerDB(query, limit)
}

const ledgerSelect = `SELECT member_key, COALESCE((SELECT name FROM crew_members WHERE crew_members.member_key = sessions.member_key), ''), id, user_label, harness_title, agent, kind, directory, profile_id, priority,
	COALESCE((SELECT name FROM profiles WHERE profiles.id = sessions.profile_id), ''),
	COALESCE((SELECT deleted_at FROM profiles WHERE profiles.id = sessions.profile_id), ''),
	branch, is_worktree, main_repo, repository, state, last_seen, closed_at, closed_by, close_reason, turn_snoozed_until, host,
 COALESCE((SELECT pinned_at FROM kept_conversation_pins p WHERE p.agent=sessions.agent AND p.resume_id=sessions.resume_session_id), '')`

const mirrorLedgerSelect = `SELECT member_key, '', id, user_label, harness_title, agent, kind, directory, profile_id, priority,
	'', '',
	branch, is_worktree, main_repo, repository, state, last_seen, closed_at, closed_by, close_reason, turn_snoozed_until, host,
	''`

const ledgerAt = `CASE WHEN closed_at <> '' THEN closed_at ELSE last_seen END`

const ledgerVisible = "command_terminal = 0"

const ledgerListsOnlyLiveShells = "(sessions.agent <> 'shell' OR sessions.closed_at = '')"

const ledgerOneRowPerMember = `(sessions.member_key = '' OR sessions.closed_at = '' OR sessions.id = (SELECT latest_session FROM crew_members WHERE crew_members.member_key = sessions.member_key))`

const mirrorOneRowPerMember = `(sessions.member_key = '' OR sessions.closed_at = '')`

func (q SessionLedgerQuery) scopeAndWindow() ([]string, []any) {
	return q.scopeAndWindowFor(true)
}

func (q SessionLedgerQuery) scopeAndWindowFor(includeCrew bool) ([]string, []any) {
	memberFilter := ledgerOneRowPerMember
	if !includeCrew {
		memberFilter = mirrorOneRowPerMember
	}
	where := []string{ledgerVisible, ledgerListsOnlyLiveShells, memberFilter}
	var args []any
	switch q.Scope {
	case SessionLedgerClosed:
		where = append(where, "closed_at <> ''")
	case SessionLedgerAll:
	default:
		where = append(where, "closed_at = ''")
	}
	if !q.Since.IsZero() {
		where = append(where, ledgerAt+" >= ?")
		args = append(args, q.Since.UTC().Format(time.RFC3339Nano))
	}
	if !q.Until.IsZero() {
		where = append(where, ledgerAt+" < ?")
		args = append(args, q.Until.UTC().Format(time.RFC3339Nano))
	}
	return where, args
}

func (q SessionLedgerQuery) selection() ([]string, []any) {
	return q.selectionFor(true)
}

func (q SessionLedgerQuery) selectionFor(includeCrew bool) ([]string, []any) {
	where, args := q.scopeAndWindowFor(includeCrew)
	if profileID := strings.TrimSpace(q.ProfileID); profileID != "" {
		where = append(where, "profile_id = ?")
		args = append(args, profileID)
	}
	if repository := strings.TrimSpace(q.Repository); repository != "" {
		where = append(where, "repository = ?")
		args = append(args, repository)
	}
	return where, args
}

func whereClause(where []string) string {
	if len(where) == 0 {
		return ""
	}
	return " WHERE " + strings.Join(where, " AND ")
}

func (s *Store) queryLedgerEntries(db *sql.DB, selectClause string, where []string, args []any, limit int) ([]protocol.SessionLedgerEntry, int, error) {
	clause := whereClause(where)
	var matching int
	if err := db.QueryRow("SELECT COUNT(*) FROM sessions_with_runtime AS sessions"+clause, args...).Scan(&matching); err != nil {
		return nil, 0, fmt.Errorf("count ledger rows: %w", err)
	}
	if matching == 0 {
		return nil, 0, nil
	}
	rows, err := db.Query(selectClause+" FROM sessions_with_runtime AS sessions"+clause+
		" ORDER BY "+ledgerAt+" DESC, id DESC LIMIT ?", append(args, limit)...)
	if err != nil {
		return nil, 0, fmt.Errorf("read ledger rows: %w", err)
	}
	defer rows.Close()

	var entries []protocol.SessionLedgerEntry
	for rows.Next() {
		entry, err := s.scanLedgerEntry(rows)
		if err != nil {
			return nil, 0, fmt.Errorf("read ledger row: %w", err)
		}
		entries = append(entries, entry)
	}
	if err := rows.Err(); err != nil {
		return nil, 0, fmt.Errorf("read ledger rows: %w", err)
	}
	return entries, matching, nil
}

func (s *Store) sessionLedgerDB(query SessionLedgerQuery, limit int) (SessionLedgerPage, error) {
	mirrorDB := s.mirror.activeDBLocked()
	hasMirror := mirrorDB != nil
	where, args := query.selection()
	var mirrorWhere []string
	var mirrorArgs []any
	if hasMirror {
		mirrorWhere, mirrorArgs = query.selectionFor(false)
	}

	if cursor := strings.TrimSpace(query.Before); cursor != "" {
		var at string
		lookup, lookupArgs := "SELECT "+ledgerAt+" FROM sessions_with_runtime AS sessions WHERE id = ?", []any{cursor}
		if profileID := strings.TrimSpace(query.ProfileID); profileID != "" {
			lookup, lookupArgs = lookup+" AND profile_id = ?", append(lookupArgs, profileID)
		}
		err := s.home.db.QueryRow(lookup, lookupArgs...).Scan(&at)
		if errors.Is(err, sql.ErrNoRows) && hasMirror {
			err = mirrorDB.QueryRow(lookup, lookupArgs...).Scan(&at)
		}
		if errors.Is(err, sql.ErrNoRows) {
			return SessionLedgerPage{}, &ErrUnknownLedgerCursor{ID: cursor}
		}
		if err != nil {
			return SessionLedgerPage{}, fmt.Errorf("read ledger cursor %s: %w", cursor, err)
		}
		cursorFilter := "(" + ledgerAt + " < ? OR (" + ledgerAt + " = ? AND id < ?))"
		where = append(where, cursorFilter)
		args = append(args, at, at, cursor)
		if hasMirror {
			mirrorWhere = append(mirrorWhere, cursorFilter)
			mirrorArgs = append(mirrorArgs, at, at, cursor)
		}
	}

	entries, matching, err := s.queryLedgerEntries(s.home.db, ledgerSelect, where, args, limit)
	if err != nil {
		return SessionLedgerPage{}, err
	}
	if hasMirror {
		mirrorEntries, mirrorMatching, err := s.queryLedgerEntries(mirrorDB, mirrorLedgerSelect, mirrorWhere, mirrorArgs, limit)
		if err != nil {
			return SessionLedgerPage{}, err
		}
		if len(mirrorEntries) > 0 {
			seen := make(map[protocol.SessionID]struct{}, len(entries)+len(mirrorEntries))
			merged := make([]protocol.SessionLedgerEntry, 0, len(entries)+len(mirrorEntries))
			for _, entry := range entries {
				seen[entry.ID] = struct{}{}
				merged = append(merged, entry)
			}
			for _, entry := range mirrorEntries {
				if _, dup := seen[entry.ID]; !dup {
					merged = append(merged, entry)
				}
			}
			sort.Slice(merged, func(i, j int) bool {
				left, right := ledgerInstant(merged[i]), ledgerInstant(merged[j])
				if left == right {
					return merged[i].ID > merged[j].ID
				}
				return left > right
			})
			if len(merged) > limit {
				merged = merged[:limit]
			}
			entries = merged
		}
		matching += mirrorMatching
	}

	page := finishLedgerPage(SessionLedgerPage{Entries: entries}, matching)

	if query.Facets {
		facets, err := s.ledgerFacetsDB(query)
		if err != nil {
			return SessionLedgerPage{}, err
		}
		page.Facets = facets
	}
	return page, nil
}

func (s *Store) ledgerFacetsDB(query SessionLedgerQuery) (*protocol.SessionLedgerFacets, error) {
	where, args := query.scopeAndWindow()
	if profileID := strings.TrimSpace(query.ProfileID); profileID != "" {
		where = append(where, "profile_id = ?")
		args = append(args, profileID)
	}
	clause := whereClause(where)

	countFrom := func(db *sql.DB, column, whereSQL string, queryArgs []any) (map[string]int, error) {
		rows, err := db.Query("SELECT "+column+", COUNT(*) FROM sessions_with_runtime AS sessions"+whereSQL+
			" GROUP BY "+column+" ORDER BY "+column, queryArgs...)
		if err != nil {
			return nil, fmt.Errorf("count ledger %s: %w", column, err)
		}
		defer rows.Close()
		counts := map[string]int{}
		for rows.Next() {
			var value sql.NullString
			var total int
			if err := rows.Scan(&value, &total); err != nil {
				return nil, fmt.Errorf("count ledger %s: %w", column, err)
			}
			if !value.Valid || value.String == "" {
				continue
			}
			counts[value.String] += total
		}
		return counts, rows.Err()
	}

	repoCounts, err := countFrom(s.home.db, "repository", clause, args)
	if err != nil {
		return nil, err
	}
	profileFacets, err := s.ledgerProfileFacetsDB(clause, args)
	if err != nil {
		return nil, err
	}

	if mirrorDB := s.mirror.activeDBLocked(); mirrorDB != nil {
		mirrorWhere, mirrorArgs := query.scopeAndWindowFor(false)
		if profileID := strings.TrimSpace(query.ProfileID); profileID != "" {
			mirrorWhere = append(mirrorWhere, "profile_id = ?")
			mirrorArgs = append(mirrorArgs, profileID)
		}
		mirrorClause := whereClause(mirrorWhere)
		mirrorRepos, err := countFrom(mirrorDB, "repository", mirrorClause, mirrorArgs)
		if err != nil {
			return nil, err
		}
		for repo, total := range mirrorRepos {
			repoCounts[repo] += total
		}
		mirrorProfiles, err := countFrom(mirrorDB, "profile_id", mirrorClause, mirrorArgs)
		if err != nil {
			return nil, err
		}
		if len(mirrorProfiles) > 0 {
			byID := make(map[string]protocol.SessionLedgerProfileFacet, len(profileFacets)+len(mirrorProfiles))
			for _, facet := range profileFacets {
				byID[facet.ProfileID] = facet
			}
			for id, total := range mirrorProfiles {
				facet := byID[id]
				facet.ProfileID = id
				facet.Count += total
				byID[id] = facet
			}
			profileFacets = make([]protocol.SessionLedgerProfileFacet, 0, len(byID))
			for _, facet := range byID {
				profileFacets = append(profileFacets, facet)
			}
			sort.Slice(profileFacets, func(i, j int) bool {
				if profileFacets[i].Name == profileFacets[j].Name {
					return profileFacets[i].ProfileID < profileFacets[j].ProfileID
				}
				return profileFacets[i].Name < profileFacets[j].Name
			})
		}
	}

	return &protocol.SessionLedgerFacets{Repositories: sortedFacets(repoCounts), Profiles: profileFacets}, nil
}

func (s *Store) ledgerProfileFacetsDB(clause string, args []any) ([]protocol.SessionLedgerProfileFacet, error) {
	rows, err := s.home.db.Query(`SELECT counted.profile_id, COALESCE(p.name, ''), COALESCE(p.deleted_at, ''), counted.total
		FROM (SELECT profile_id, COUNT(*) AS total FROM sessions_with_runtime AS sessions`+clause+` GROUP BY profile_id) counted
		LEFT JOIN profiles p ON p.id = counted.profile_id
		WHERE counted.profile_id <> ''
		ORDER BY COALESCE(p.name, ''), counted.profile_id`, args...)
	if err != nil {
		return nil, fmt.Errorf("count ledger profiles: %w", err)
	}
	defer rows.Close()
	facets := []protocol.SessionLedgerProfileFacet{}
	for rows.Next() {
		var facet protocol.SessionLedgerProfileFacet
		var deletedAt string
		if err := rows.Scan(&facet.ProfileID, &facet.Name, &deletedAt, &facet.Count); err != nil {
			return nil, fmt.Errorf("count ledger profiles: %w", err)
		}
		if deletedAt != "" {
			facet.Deleted = protocol.Ptr(true)
		}
		facets = append(facets, facet)
	}
	return facets, rows.Err()
}

func (q SessionLedgerQuery) matches(entry protocol.SessionLedgerEntry) bool {
	if profileID := strings.TrimSpace(q.ProfileID); profileID != "" && entry.ProfileID != profileID {
		return false
	}
	if repository := strings.TrimSpace(q.Repository); repository != "" && protocol.Deref(entry.Repository) != repository {
		return false
	}
	return q.withinWindow(entry)
}

func (q SessionLedgerQuery) withinWindow(entry protocol.SessionLedgerEntry) bool {
	at := ledgerInstant(entry)
	if !q.Since.IsZero() && at < q.Since.UTC().Format(time.RFC3339Nano) {
		return false
	}
	if !q.Until.IsZero() && at >= q.Until.UTC().Format(time.RFC3339Nano) {
		return false
	}
	return true
}

func (s *Store) sessionLedgerMemory(query SessionLedgerQuery, limit int) (SessionLedgerPage, error) {
	scoped := make([]protocol.SessionLedgerEntry, 0, len(s.sessions)+len(s.sessionCloses))
	if query.Scope != SessionLedgerClosed {
		for id := range s.sessions {
			scoped = append(scoped, *s.ledgerEntryMemoryLocked(id))
		}
	}
	if query.Scope == SessionLedgerClosed || query.Scope == SessionLedgerAll {
		for _, mark := range s.sessionCloses {
			if mark.session.Agent != protocol.AgentShellValue {
				scoped = append(scoped, ledgerEntryFromSession(mark.session, mark))
			}
		}
	}

	windowed := scoped[:0]
	for _, entry := range scoped {
		if query.withinWindow(entry) {
			windowed = append(windowed, entry)
		}
	}

	entries := make([]protocol.SessionLedgerEntry, 0, len(windowed))
	for _, entry := range windowed {
		if query.matches(entry) {
			entries = append(entries, entry)
		}
	}
	sort.Slice(entries, func(i, j int) bool {
		left, right := ledgerInstant(entries[i]), ledgerInstant(entries[j])
		if left == right {
			return entries[i].ID > entries[j].ID
		}
		return left > right
	})

	if cursor := strings.TrimSpace(query.Before); cursor != "" {
		entry := s.ledgerEntryMemoryLocked(protocol.SessionID(cursor))
		if entry == nil || query.ProfileID != "" && entry.ProfileID != strings.TrimSpace(query.ProfileID) {
			return SessionLedgerPage{}, &ErrUnknownLedgerCursor{ID: cursor}
		}
		at := ledgerInstant(*entry)
		kept := entries[:0]
		for _, entry := range entries {
			instant := ledgerInstant(entry)
			if instant < at || (instant == at && string(entry.ID) < cursor) {
				kept = append(kept, entry)
			}
		}
		entries = kept
	}

	matching := len(entries)
	if len(entries) > limit {
		entries = entries[:limit]
	}
	page := finishLedgerPage(SessionLedgerPage{Entries: entries}, matching)
	if query.Facets {
		inProfile := windowed
		if profileID := strings.TrimSpace(query.ProfileID); profileID != "" {
			inProfile = nil
			for _, entry := range windowed {
				if entry.ProfileID == profileID {
					inProfile = append(inProfile, entry)
				}
			}
		}
		page.Facets = ledgerFacetsMemory(inProfile)
	}
	return page, nil
}

func ledgerFacetsMemory(entries []protocol.SessionLedgerEntry) *protocol.SessionLedgerFacets {
	repositories := map[string]int{}
	profileCounts := map[string]int{}
	for _, entry := range entries {
		if repository := protocol.Deref(entry.Repository); repository != "" {
			repositories[repository]++
		}
		if entry.ProfileID != "" {
			profileCounts[entry.ProfileID]++
		}
	}
	profileFacets := []protocol.SessionLedgerProfileFacet{}
	for _, facet := range sortedFacets(profileCounts) {
		profileFacets = append(profileFacets, protocol.SessionLedgerProfileFacet{ProfileID: facet.Value, Count: facet.Count})
	}
	return &protocol.SessionLedgerFacets{Repositories: sortedFacets(repositories), Profiles: profileFacets}
}

func sortedFacets(counts map[string]int) []protocol.SessionLedgerFacet {
	facets := make([]protocol.SessionLedgerFacet, 0, len(counts))
	for value, count := range counts {
		facets = append(facets, protocol.SessionLedgerFacet{Value: value, Count: count})
	}
	sort.Slice(facets, func(i, j int) bool { return facets[i].Value < facets[j].Value })
	return facets
}

func (s *Store) sessionIsLiveLocked(id protocol.SessionID) bool {
	_, live := s.sessions[id]
	return live
}

func (s *Store) ledgerEntryMemoryLocked(id protocol.SessionID) *protocol.SessionLedgerEntry {
	if mark, closed := s.sessionCloses[id]; closed {
		entry := ledgerEntryFromSession(mark.session, mark)
		return &entry
	}
	session := s.sessions[id]
	if session == nil {
		return nil
	}
	live := *session
	ApplyTurnStamps(&live, s.turnStampsLocked(id))
	entry := ledgerEntryFromSession(&live, sessionCloseMark{})
	return &entry
}

func finishLedgerPage(page SessionLedgerPage, matching int) SessionLedgerPage {
	page.Omitted = matching - len(page.Entries)
	if page.Omitted > 0 && len(page.Entries) > 0 {
		page.NextBefore = string(page.Entries[len(page.Entries)-1].ID)
	}
	return page
}

func ledgerInstant(entry protocol.SessionLedgerEntry) string {
	if closedAt := protocol.Deref(entry.ClosedAt); closedAt != "" {
		return closedAt
	}
	return entry.LastSeen
}

type sessionCloseMark struct {
	At      string
	By      who.Actor
	Reason  string
	session *protocol.Session
}

func ledgerEntryFromSession(session *protocol.Session, mark sessionCloseMark) protocol.SessionLedgerEntry {
	entry := protocol.SessionLedgerEntry{
		ID:         session.ID,
		Label:      session.Label,
		Agent:      session.Agent,
		Kind:       session.Kind,
		Directory:  session.Directory,
		Host:       session.Host,
		ProfileID:  session.ProfileID,
		Priority:   session.Priority,
		Branch:     session.Branch,
		IsWorktree: session.IsWorktree,
		MainRepo:   session.MainRepo,
		Repository: session.Repository,
		State:      session.State,
		LastSeen:   session.LastSeen,
	}
	if until, err := time.Parse(time.RFC3339Nano, protocol.Deref(session.TurnSnoozedUntil)); err == nil && until.After(stepclock.Process().Wall()) && mark.At == "" {
		entry.TurnSnoozedUntil = protocol.Ptr(until.UTC().Format(time.RFC3339Nano))
	}
	if mark.At != "" {
		entry.ClosedAt = protocol.Ptr(mark.At)
		entry.ClosedBy = protocol.Ptr(closedByWire(mark.By))
		if mark.Reason != "" {
			entry.CloseReason = protocol.Ptr(mark.Reason)
		}
	}
	return entry
}

func closedByWire(by who.Actor) string {
	if party, ok := by.Party(); ok {
		if id, ok := party.Session(); ok {
			return string(id)
		}
	}
	return by.String()
}

type ledgerScanner interface {
	Scan(dest ...any) error
}

func (s *Store) scanLedgerEntry(row ledgerScanner) (protocol.SessionLedgerEntry, error) {
	var entry protocol.SessionLedgerEntry
	var labels SessionLabels
	var isWorktree, priority int
	var branch, mainRepo, repository sql.NullString
	var (
		profileDeletedAt string
		closedAt         string
		closedBy         who.Actor
		closeReason      string
		pinnedAt         string
		snoozedUntil     string
		host             string
	)

	var memberKey, memberName string
	err := row.Scan(
		&memberKey,
		&memberName,
		&entry.ID,
		&labels.UserLabel,
		&labels.HarnessTitle,
		&entry.Agent,
		&entry.Kind,
		&entry.Directory,
		&entry.ProfileID,
		&priority,
		&entry.ProfileName,
		&profileDeletedAt,
		&branch,
		&isWorktree,
		&mainRepo,
		&repository,
		&entry.State,
		&entry.LastSeen,
		&closedAt,
		&closedBy,
		&closeReason,
		&snoozedUntil,
		&host,
		&pinnedAt,
	)
	if err != nil {
		return protocol.SessionLedgerEntry{}, err
	}
	entry.Host = s.WireHost(host)
	entry.Label = labels.shown(entry.ID, entry.Directory, entry.Agent)
	if memberKey != "" {
		entry.MemberKey = protocol.Ptr(memberKey)
		entry.MemberName = protocol.Ptr(memberName)
	}
	if until, err := time.Parse(time.RFC3339Nano, snoozedUntil); err == nil && until.After(stepclock.Process().Wall()) && closedAt == "" {
		entry.TurnSnoozedUntil = protocol.Ptr(until.UTC().Format(time.RFC3339Nano))
	}
	if priority != 0 {
		entry.Priority = protocol.Ptr(true)
	}
	if pinnedAt != "" {
		entry.ConversationPinnedAt = protocol.Ptr(pinnedAt)
	}
	if profileDeletedAt != "" {
		entry.ProfileDeleted = protocol.Ptr(true)
	}
	if branch.Valid && branch.String != "" {
		entry.Branch = protocol.Ptr(branch.String)
	}
	if isWorktree == 1 {
		entry.IsWorktree = protocol.Ptr(true)
	}
	if mainRepo.Valid && mainRepo.String != "" {
		entry.MainRepo = protocol.Ptr(mainRepo.String)
	}
	if repository.Valid && repository.String != "" {
		entry.Repository = protocol.Ptr(repository.String)
	}
	if closedAt != "" {
		entry.ClosedAt = protocol.Ptr(closedAt)
		entry.ClosedBy = protocol.Ptr(closedByWire(closedBy))
		if closeReason != "" {
			entry.CloseReason = protocol.Ptr(closeReason)
		}
	}
	return entry, nil
}

func unplaceClosingSession(tx *sql.Tx, now string, id protocol.SessionID) error {
	if _, err := tx.Exec(`SAVEPOINT unplace_closing_session`); err != nil {
		return err
	}
	if _, err := removeSessionPlacement(tx, now, id); err != nil {
		log.Printf("[store] close session %s: its pane stays on the desktop because removing it failed: %v", id, err)
		_, rollbackErr := tx.Exec(`ROLLBACK TO unplace_closing_session`)
		return rollbackErr
	}
	_, err := tx.Exec(`RELEASE unplace_closing_session`)
	return err
}

type SessionDirectoryUse struct {
	Directory, Host, Profile string
	LastAt                   time.Time
}

func (s *Store) SessionDirectoryUses() ([]SessionDirectoryUse, error) {
	s.mu.RLock()
	defer s.mu.RUnlock()
	if faultpoint.On(faultpoint.SessionDirectoryReads) {
		return nil, errors.New("session directory read refused")
	}
	if s.home.db == nil {
		var uses []SessionDirectoryUse
		for _, session := range s.sessions {
			seen, _ := time.Parse(time.RFC3339, session.LastSeen)
			uses = append(uses, SessionDirectoryUse{Directory: session.Directory, Host: protocol.Deref(session.Host), Profile: session.ProfileID, LastAt: seen})
		}
		return uses, nil
	}
	uses, err := querySessionDirectoryUses(s.home.db)
	if err != nil {
		return nil, err
	}
	if mirrorDB := s.mirror.activeDBLocked(); mirrorDB != nil {
		mirrorUses, err := querySessionDirectoryUses(mirrorDB)
		if err != nil {
			return nil, err
		}
		if len(mirrorUses) > 0 {
			type key struct{ directory, host, profile string }
			index := make(map[key]int, len(uses)+len(mirrorUses))
			for i, use := range uses {
				index[key{use.Directory, use.Host, use.Profile}] = i
			}
			for _, use := range mirrorUses {
				k := key{use.Directory, use.Host, use.Profile}
				if i, ok := index[k]; ok {
					if use.LastAt.After(uses[i].LastAt) {
						uses[i].LastAt = use.LastAt
					}
					continue
				}
				index[k] = len(uses)
				uses = append(uses, use)
			}
		}
	}
	return uses, nil
}

func querySessionDirectoryUses(db *sql.DB) ([]SessionDirectoryUse, error) {
	rows, err := db.Query(`SELECT directory, host, profile_id, MAX(last_seen), MAX(closed_at), MAX(activity_at) FROM sessions_with_runtime GROUP BY directory, host, profile_id`)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	var uses []SessionDirectoryUse
	for rows.Next() {
		var use SessionDirectoryUse
		var seen, closed, active sql.NullString
		if err := rows.Scan(&use.Directory, &use.Host, &use.Profile, &seen, &closed, &active); err != nil {
			return nil, err
		}
		for _, stamp := range []sql.NullString{seen, closed, active} {
			if at, err := time.Parse(time.RFC3339Nano, stamp.String); err == nil && at.After(use.LastAt) {
				use.LastAt = at
			}
		}
		uses = append(uses, use)
	}
	return uses, rows.Err()
}
