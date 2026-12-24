package store

import (
	"database/sql"
	"encoding/json"
	"errors"
	"fmt"
	"strconv"
	"strings"
	"time"

	"github.com/google/uuid"
	"github.com/victorarias/attn/internal/automation"
	"github.com/victorarias/attn/internal/bot"
	"github.com/victorarias/attn/internal/docstore"
	"github.com/victorarias/attn/internal/protocol"
)

func parseOptionalAutomationTime(value string) *time.Time {
	if value == "" {
		return nil
	}
	parsed := parseStoredTime(value)
	return &parsed
}

const (
	AutomationRunStatePending   = "pending"
	AutomationRunStateDelivered = "delivered"
	AutomationRunStateFailed    = "failed"
	AutomationRunStateCancelled = "cancelled"
)

const (
	AutomationCancelReasonReviewWithdrawn    = "review_withdrawn"
	AutomationCancelReasonDefinitionDisabled = "definition_disabled"
	AutomationCancelReasonDefinitionDeleted  = "definition_deleted"
	AutomationCancelReasonHomeMoved          = "home_moved"
	AutomationCancelReasonRoutineChatBusy    = "routine_chat_busy"
)

const (
	AutomationBindingStatusActive   = "active"
	AutomationBindingStatusReleased = "released"
)
const (
	AutomationBindingReleasedContractRotated   = "contract_rotated"
	AutomationBindingReleasedTicketSwept       = "ticket_swept"
	AutomationBindingReleasedDefinitionDeleted = "definition_deleted"
	AutomationBindingReleasedLaunchFailed      = "launch_failed"
	AutomationBindingReleasedUnresumable       = "unresumable"
	AutomationBindingReleasedOtherMachine      = "other_machine"
)

type AutomationDefinition struct {
	ID                   int
	Name, SpecJSON       string
	ProfileID            string
	Enabled              bool
	Revision             int
	CreatedAt, UpdatedAt time.Time
	DeletedAt            *time.Time
}

type AutomationRun struct {
	ID, OccurrenceID                  string
	DefinitionID                      int
	DefinitionRevision                int
	SnapshotJSON, State, CancelReason string
	Attempts                          int
	LastError                         string
	Fix                               *AutomationRunFix
	SeedID                            string
	SessionID                         protocol.SessionID
	ProfileID                         string
	ResolvedLocationJSON              string
	CreatedAt, UpdatedAt              time.Time
	DeliveredAt, LaunchedAt           *time.Time
	Outcome, Line                     string
	EndedAt                           *time.Time
}

type AutomationRunFix struct {
	Agent, Directory string
}

func automationRunFixFromColumns(agent, directory string) *AutomationRunFix {
	if agent == "" {
		return nil
	}
	return &AutomationRunFix{Agent: agent, Directory: directory}
}

type AutomationContinuityBinding struct {
	ID, ContinuityKey      string
	DefinitionID           int
	SeedID, OriginRunID    string
	SessionID              protocol.SessionID
	ProfileID              string
	Status, ReleasedReason string
	ReleasedAt             *time.Time
	CreatedAt, UpdatedAt   time.Time
}

type AutomationOccurrence struct {
	ID, Provider, OccurrenceKey, SubjectKey, PayloadJSON string
	DefinitionID                                         int
	ObservedAt, CreatedAt                                time.Time
}

const automationSingletonSessionColumn = `COALESCE((
	SELECT session_id FROM automation_continuity_bindings
	WHERE definition_id=r.definition_id AND continuity_key='singleton' AND status='active'
), '')`

type AutomationProvenanceRecord struct {
	RunID, DefinitionName, DefinitionSpecJSON string
	SingletonSessionID                        protocol.SessionID
	DefinitionID                              int
	SessionID                                 protocol.SessionID
	SeedID                                    string
	Provider, SubjectKey, PayloadJSON         string
	CreatedAt                                 time.Time
}

type AutomationRunReservation struct {
	RunID        string
	OccurrenceID string
	SeedID       string
	SessionID    protocol.SessionID
}

type AutomationReviewRequestCandidate struct {
	SubjectKey string
	HeadSHA    string
	Cycle      int
}

type AutomationReviewRequestObservation struct {
	SubjectKey string
	HeadSHA    string
}

func (s *Store) AutomationReviewRequestNeedsClaim(definitionID int, subjectKey string, cycle int) (bool, error) {
	return s.AutomationReviewRequestHeadNeedsClaim(definitionID, subjectKey, cycle, "")
}

func (s *Store) AutomationReviewRequestHeadNeedsClaim(definitionID int, subjectKey string, cycle int, headSHA string) (bool, error) {
	s.mu.RLock()
	defer s.mu.RUnlock()
	if s.home.db == nil {
		return false, errors.New("automation persistence unavailable")
	}
	var active, currentCycle, baselineCycle int
	err := s.home.db.QueryRow(`SELECT active,cycle,baseline_cycle FROM automation_review_request_edges WHERE definition_id=? AND subject_key=?`, definitionID, subjectKey).Scan(&active, &currentCycle, &baselineCycle)
	if err == sql.ErrNoRows {
		return false, nil
	}
	if err != nil {
		return false, err
	}
	if active != 1 || currentCycle != cycle || cycle <= baselineCycle {
		return false, nil
	}
	hasOccurrence, hasPending, matchesHead, err := githubReviewCycleStatus(s.home.db, definitionID, subjectKey, cycle, headSHA)
	return hasPending || !hasOccurrence || !matchesHead, err
}

type automationReviewQueryer interface {
	Query(query string, args ...any) (*sql.Rows, error)
}

func githubReviewOccurrencePrefix(subjectKey string, cycle int) string {
	return fmt.Sprintf("review_requested:%s:%d:", subjectKey, cycle)
}

func githubReviewPayloadHead(payloadJSON string) string {
	var payload struct {
		HeadSHA string `json:"head_sha"`
	}
	if json.Unmarshal([]byte(payloadJSON), &payload) != nil {
		return ""
	}
	return strings.ToLower(strings.TrimSpace(payload.HeadSHA))
}

func githubReviewCycleStatus(q automationReviewQueryer, definitionID int, subjectKey string, cycle int, headSHA string) (hasOccurrence, hasPending, matchesHead bool, err error) {
	prefix := githubReviewOccurrencePrefix(subjectKey, cycle)
	headSHA = strings.ToLower(strings.TrimSpace(headSHA))
	rows, err := q.Query(`
		SELECT o.occurrence_key,r.state
		FROM automation_occurrences o
		JOIN automation_runs r ON r.occurrence_id=o.id
		WHERE o.definition_id=? AND o.provider='github' AND o.subject_key=?
		  AND instr(o.occurrence_key,?)=1
	`, definitionID, subjectKey, prefix)
	if err != nil {
		return false, false, false, err
	}
	defer rows.Close()
	for rows.Next() {
		var occurrenceKey, state string
		if err := rows.Scan(&occurrenceKey, &state); err != nil {
			return false, false, false, err
		}
		hasOccurrence = true
		hasPending = hasPending || state == AutomationRunStatePending
		if headSHA == "" || occurrenceKey == prefix+headSHA {
			matchesHead = true
		}
	}
	return hasOccurrence, hasPending, matchesHead, rows.Err()
}

func (s *Store) UpsertAutomationDefinition(id int, name, specJSON, profileID string, now time.Time) (*AutomationDefinition, error) {
	return s.UpsertAutomationDefinitionWithLaunch(id, name, specJSON, profileID, now, nil, false)
}

func (s *Store) UpsertAutomationDefinitionWithLaunch(id int, name, specJSON, profileID string, now time.Time, launch *LaunchDesktopSetting, restore bool, changedFact ...string) (*AutomationDefinition, error) {
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.home.db == nil {
		return nil, errors.New("automation persistence unavailable")
	}
	tx, err := s.home.db.Begin()
	if err != nil {
		return nil, err
	}
	defer tx.Rollback()
	activation := id == 0
	revision := 1
	enabled := true
	var oldSpec, deletedAt string
	if activation {
		if _, err := loadLiveProfile(tx, profileID); err != nil {
			return nil, err
		}
		result, err := tx.Exec(`INSERT INTO automation_definitions(name,enabled,revision,spec_json,profile_id,created_at,updated_at,deleted_at) VALUES(?,1,1,?,?,?,?,'')`, name, specJSON, profileID, formatStoredTime(now), formatStoredTime(now))
		if err != nil {
			return nil, err
		}
		assigned, err := result.LastInsertId()
		if err != nil {
			return nil, err
		}
		id = int(assigned)
	} else {
		err := tx.QueryRow(`SELECT revision, spec_json, enabled, deleted_at FROM automation_definitions WHERE id=?`, id).Scan(&revision, &oldSpec, &enabled, &deletedAt)
		if errors.Is(err, sql.ErrNoRows) || err == nil && deletedAt != "" && !restore {
			return nil, fmt.Errorf("automation %d does not exist or was deleted; create a new automation without an id", id)
		}
		if err != nil {
			return nil, err
		}
	}
	restored := deletedAt != ""
	changed := activation || restored || oldSpec != specJSON
	if changed && !activation {
		if err := keepUnversionedAutomationSpec(tx, id); err != nil {
			return nil, err
		}
		revision++
	}
	var spec, previous automation.DefinitionSpec
	if err := json.Unmarshal([]byte(specJSON), &spec); err != nil {
		return nil, err
	}
	spec.ID = id
	canonical, err := json.Marshal(spec)
	if err != nil {
		return nil, err
	}
	if _, err := tx.Exec(`UPDATE automation_definitions SET name=?,enabled=?,revision=?,spec_json=?,updated_at=?,deleted_at='' WHERE id=?`, name, enabled, revision, string(canonical), formatStoredTime(now), id); err != nil {
		return nil, err
	}
	if changed {
		if err := recordAutomationVersion(tx, id, now); err != nil {
			return nil, err
		}
	}
	if !activation && json.Unmarshal([]byte(oldSpec), &previous) != nil {
		previous = automation.DefinitionSpec{}
	}
	schedule, before := spec.Trigger.Schedule, previous.Trigger.Schedule
	if schedule != nil && (restored || before == nil || *before != *schedule) {
		if err := setAutomationScheduleCursor(tx, id, scheduleStart(schedule, now)); err != nil {
			return nil, err
		}
	}
	stamp, itemID := now.UTC().Format(sortableTimeFormat), strconv.Itoa(id)
	if !spec.StartsAgent() {
		_, err = tx.Exec(`DELETE FROM launch_desktops WHERE kind = 'automation' AND item_id = ?`, itemID)
	} else if launch != nil {
		err = saveLaunchSetting(tx, stamp, "automation", itemID, *launch, !activation && oldSpec == specJSON)
	} else if activation || restored || !previous.StartsAgent() {
		err = startOnOwnDesktop(tx, "automation", itemID)
	}
	if err != nil {
		return nil, err
	}
	if !activation && spec.StartsAgent() {
		if err := renameEphemeralLaunchDesktop(tx, "automation", itemID, name); err != nil {
			return nil, err
		}
	}
	if enabled && (activation || restored) {
		if err := activateAutomationReviewRequestsTx(tx, id, now); err != nil {
			return nil, err
		}
	} else if enabled {
		if err := fenceAutomationProviderCursorsTx(tx, id, now); err != nil {
			return nil, err
		}
	}
	definition, err := scanAutomationDefinition(tx.QueryRow(`SELECT id,name,enabled,revision,spec_json,profile_id,created_at,updated_at,deleted_at FROM automation_definitions WHERE id=?`, id))
	if err != nil {
		return nil, err
	}
	if fact := firstNonEmpty(changedFact); fact != "" {
		if _, err := appendBusEventWith(tx, BusEvent{Name: fact, Subject: itemID}, now); err != nil {
			return nil, err
		}
	}
	if err := tx.Commit(); err != nil {
		return nil, err
	}
	return definition, nil
}

func activateAutomationReviewRequestsTx(tx *sql.Tx, definitionID int, now time.Time) error {
	if _, err := tx.Exec(`UPDATE automation_review_request_edges SET active=0,updated_at=? WHERE definition_id=?`, formatStoredTime(now), definitionID); err != nil {
		return err
	}
	if _, err := tx.Exec(`DELETE FROM automation_provider_cursors WHERE definition_id=? AND provider='github_review_requested' AND scope<>'*'`, definitionID); err != nil {
		return err
	}
	return fenceAutomationProviderCursorsTx(tx, definitionID, now)
}

func fenceAutomationProviderCursorsTx(tx *sql.Tx, definitionID int, now time.Time) error {
	fence := now.UTC().Format(sortableTimeFormat)
	_, err := tx.Exec(`INSERT INTO automation_provider_cursors(definition_id,provider,scope,observed_at) VALUES(?,'github_review_requested','*',?) ON CONFLICT(definition_id,provider,scope) DO UPDATE SET observed_at=excluded.observed_at`, definitionID, fence)
	return err
}

func (s *Store) SetAutomationEnabled(id int, enabled bool, now time.Time, facts ...BusEvent) (*AutomationDefinition, bool, error) {
	s.mu.Lock()
	locked := true
	defer func() {
		if locked {
			s.mu.Unlock()
		}
	}()
	if s.home.db == nil {
		return nil, false, errors.New("automation persistence unavailable")
	}
	tx, err := s.home.db.Begin()
	if err != nil {
		return nil, false, err
	}
	defer tx.Rollback()
	var oldEnabled int
	var specJSON string
	err = tx.QueryRow(`SELECT enabled, spec_json FROM automation_definitions WHERE id=? AND deleted_at=''`, id).Scan(&oldEnabled, &specJSON)
	if err == sql.ErrNoRows {
		return nil, false, nil
	}
	if err != nil {
		return nil, false, err
	}
	wasEnabled := oldEnabled != 0
	if wasEnabled == enabled {
		tx.Rollback()
		s.mu.Unlock()
		locked = false
		def, getErr := s.GetAutomationDefinition(id)
		return def, false, getErr
	}
	if _, err := tx.Exec(`UPDATE automation_definitions SET enabled=?, updated_at=? WHERE id=?`, enabled, formatStoredTime(now), id); err != nil {
		return nil, false, err
	}
	if enabled {
		if err := activateAutomationReviewRequestsTx(tx, id, now); err != nil {
			return nil, false, err
		}
		var spec automation.DefinitionSpec
		if err := json.Unmarshal([]byte(specJSON), &spec); err != nil {
			return nil, false, err
		}
		if err := restartAutomationScheduleCursor(tx, id, scheduleStart(spec.Trigger.Schedule, now)); err != nil {
			return nil, false, err
		}
	}
	if _, err := appendBusEventsWith(tx, facts, now); err != nil {
		return nil, false, err
	}
	if err := tx.Commit(); err != nil {
		return nil, false, err
	}
	s.mu.Unlock()
	locked = false
	def, getErr := s.GetAutomationDefinition(id)
	return def, true, getErr
}

func scanAutomationDefinition(scanner interface{ Scan(...any) error }) (*AutomationDefinition, error) {
	var d AutomationDefinition
	var enabled int
	var created, updated, deleted string
	if err := scanner.Scan(&d.ID, &d.Name, &enabled, &d.Revision, &d.SpecJSON, &d.ProfileID, &created, &updated, &deleted); err != nil {
		return nil, err
	}
	d.Enabled = enabled != 0
	d.CreatedAt = parseStoredTime(created)
	d.UpdatedAt = parseStoredTime(updated)
	d.DeletedAt = parseOptionalAutomationTime(deleted)
	return &d, nil
}

func (s *Store) GetAutomationDefinition(id int) (*AutomationDefinition, error) {
	s.mu.RLock()
	defer s.mu.RUnlock()
	if s.home.db == nil {
		return nil, nil
	}
	d, err := scanAutomationDefinition(s.home.db.QueryRow(`SELECT id,name,enabled,revision,spec_json,profile_id,created_at,updated_at,deleted_at FROM automation_definitions WHERE id=? AND deleted_at=''`, id))
	if err == sql.ErrNoRows {
		return nil, nil
	}
	return d, err
}

func (s *Store) GetAutomationDefinitionIncludingDeleted(id int) (*AutomationDefinition, error) {
	s.mu.RLock()
	defer s.mu.RUnlock()
	if s.home.db == nil {
		return nil, nil
	}
	d, err := scanAutomationDefinition(s.home.db.QueryRow(`SELECT id,name,enabled,revision,spec_json,profile_id,created_at,updated_at,deleted_at FROM automation_definitions WHERE id=?`, id))
	if err == sql.ErrNoRows {
		return nil, nil
	}
	return d, err
}

const automationContinuityBindingColumns = `id,definition_id,continuity_key,seed_id,origin_run_id,session_id,profile_id,status,released_reason,released_at,created_at,updated_at`

func scanAutomationContinuityBinding(scanner interface{ Scan(...any) error }) (*AutomationContinuityBinding, error) {
	var b AutomationContinuityBinding
	var releasedAt, created, updated string
	if err := scanner.Scan(&b.ID, &b.DefinitionID, &b.ContinuityKey, &b.SeedID, &b.OriginRunID, &b.SessionID, &b.ProfileID, &b.Status, &b.ReleasedReason, &releasedAt, &created, &updated); err != nil {
		return nil, err
	}
	b.ReleasedAt = parseOptionalAutomationTime(releasedAt)
	b.CreatedAt = parseStoredTime(created)
	b.UpdatedAt = parseStoredTime(updated)
	return &b, nil
}

func (s *Store) GetActiveAutomationContinuityBinding(definitionID int, continuityKey string) (*AutomationContinuityBinding, error) {
	s.mu.RLock()
	defer s.mu.RUnlock()
	if s.home.db == nil {
		return nil, errors.New("automation persistence unavailable")
	}
	b, err := scanAutomationContinuityBinding(s.home.db.QueryRow(`SELECT `+automationContinuityBindingColumns+` FROM automation_continuity_bindings WHERE definition_id=? AND continuity_key=? AND status=?`, definitionID, continuityKey, AutomationBindingStatusActive))
	if err == sql.ErrNoRows {
		return nil, nil
	}
	return b, err
}

func (s *Store) OriginAutomationRunIDForSeed(definitionID int, seedID string) (string, error) {
	s.mu.RLock()
	defer s.mu.RUnlock()
	if s.home.db == nil {
		return "", errors.New("automation persistence unavailable")
	}
	var origin string
	err := s.home.db.QueryRow(`SELECT origin_run_id FROM automation_continuity_bindings WHERE definition_id=? AND seed_id=? AND origin_run_id<>'' ORDER BY created_at ASC, id ASC LIMIT 1`, definitionID, seedID).Scan(&origin)
	if err == sql.ErrNoRows {
		return "", nil
	}
	return origin, err
}

func (s *Store) ReleaseAutomationContinuityBinding(definitionID int, continuityKey, reason string, now time.Time) error {
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.home.db == nil {
		return errors.New("automation persistence unavailable")
	}
	_, err := s.home.db.Exec(
		`UPDATE automation_continuity_bindings SET status=?,released_reason=?,released_at=?,updated_at=? WHERE definition_id=? AND continuity_key=? AND status=?`,
		AutomationBindingStatusReleased, reason, formatStoredTime(now), formatStoredTime(now), definitionID, continuityKey, AutomationBindingStatusActive,
	)
	return err
}

func (s *Store) ReleaseAutomationContinuityBindings(definitionID int, reason string, now time.Time) error {
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.home.db == nil {
		return errors.New("automation persistence unavailable")
	}
	_, err := s.home.db.Exec(
		`UPDATE automation_continuity_bindings SET status=?,released_reason=?,released_at=?,updated_at=? WHERE definition_id=? AND status=?`,
		AutomationBindingStatusReleased, reason, formatStoredTime(now), formatStoredTime(now), definitionID, AutomationBindingStatusActive,
	)
	return err
}

func pendingAutomationRunInThreadTx(tx *sql.Tx, definitionID int, provider, subjectKey string) (bool, error) {
	var pending int
	err := tx.QueryRow(`
		SELECT EXISTS(
			SELECT 1
			FROM automation_runs r
			JOIN automation_occurrences o ON o.id=r.occurrence_id
			WHERE r.definition_id=? AND o.provider=? AND (?='' OR o.subject_key=?) AND r.state=?
		)
	`, definitionID, provider, subjectKey, subjectKey, AutomationRunStatePending).Scan(&pending)
	return pending != 0, err
}

func getOrCreateActiveAutomationContinuityBindingTx(tx *sql.Tx, definitionID int, continuityKey, profileID string, ids *AutomationRunReservation, now time.Time) error {
	var bound AutomationRunReservation

	err := tx.QueryRow(
		`SELECT seed_id,session_id FROM automation_continuity_bindings WHERE definition_id=? AND continuity_key=? AND status=?`,
		definitionID, continuityKey, AutomationBindingStatusActive,
	).Scan(&bound.SeedID, &bound.SessionID)
	nowRaw := formatStoredTime(now)
	switch {
	case err == nil:
		ids.SeedID, ids.SessionID = bound.SeedID, bound.SessionID
		return nil
	case err != sql.ErrNoRows:
		return err
	}
	edited, err := seedOfEditedThreadTx(tx, definitionID, continuityKey)
	if err != nil {
		return err
	}
	if edited != "" {
		ids.SeedID = edited
	}
	_, err = tx.Exec(
		`INSERT INTO automation_continuity_bindings(id,definition_id,continuity_key,seed_id,origin_run_id,ticket_id,session_id,profile_id,status,created_at,updated_at) VALUES(?,?,?,?,?,'',?,?,?,?,?)`,
		uuid.NewString(), definitionID, continuityKey, ids.SeedID, ids.RunID, ids.SessionID, profileID, AutomationBindingStatusActive, nowRaw, nowRaw,
	)
	return err
}

func seedOfEditedThreadTx(tx *sql.Tx, definitionID int, continuityKey string) (string, error) {
	var seedID, reason string
	err := tx.QueryRow(
		`SELECT seed_id,released_reason FROM automation_continuity_bindings WHERE definition_id=? AND continuity_key=? ORDER BY created_at DESC, rowid DESC LIMIT 1`,
		definitionID, continuityKey,
	).Scan(&seedID, &reason)
	if err == sql.ErrNoRows || reason != AutomationBindingReleasedContractRotated {
		return "", nil
	}
	return seedID, err
}

func (s *Store) AutomationSessionAwaitsRotatedSeed(definitionID int, seedID string, session, previous protocol.SessionID) (bool, error) {
	s.mu.RLock()
	defer s.mu.RUnlock()
	if s.home.db == nil {
		return false, errors.New("automation persistence unavailable")
	}
	var awaits int
	err := s.home.db.QueryRow(`
		SELECT EXISTS(
			SELECT 1 FROM automation_continuity_bindings
			WHERE definition_id=? AND seed_id=? AND session_id=? AND status=?
		) AND EXISTS(
			SELECT 1 FROM automation_continuity_bindings
			WHERE definition_id=? AND seed_id=? AND session_id=? AND released_reason=?
		) AND NOT EXISTS(
			SELECT 1 FROM automation_runs
			WHERE definition_id=? AND seed_id=? AND session_id=? AND state=?
		)
	`, definitionID, seedID, session, AutomationBindingStatusActive,
		definitionID, seedID, previous, AutomationBindingReleasedContractRotated,
		definitionID, seedID, session, AutomationRunStateDelivered).Scan(&awaits)
	return awaits != 0, err
}

func (s *Store) AutomationSessionHasContinuityBinding(sessionID protocol.SessionID) (bool, error) {
	s.mu.RLock()
	defer s.mu.RUnlock()
	if sessionID == "" {
		return false, nil
	}
	if s.home.db == nil {
		return false, errors.New("automation persistence unavailable")
	}
	var exists int
	err := s.home.db.QueryRow(`SELECT EXISTS(SELECT 1 FROM automation_continuity_bindings WHERE session_id=? AND status=?)`, sessionID, AutomationBindingStatusActive).Scan(&exists)
	if err != nil {
		return false, err
	}
	return exists != 0, nil
}

func (s *Store) DeactivateAutomationReviewRequestEdges(definitionID int, now time.Time) error {
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.home.db == nil {
		return errors.New("automation persistence unavailable")
	}
	_, err := s.home.db.Exec(`UPDATE automation_review_request_edges SET active=0,updated_at=? WHERE definition_id=?`, formatStoredTime(now), definitionID)
	return err
}

func (s *Store) FenceAutomationProviderCursors(definitionID int, now time.Time) error {
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.home.db == nil {
		return errors.New("automation persistence unavailable")
	}
	tx, err := s.home.db.Begin()
	if err != nil {
		return err
	}
	defer tx.Rollback()
	if err := fenceAutomationProviderCursorsTx(tx, definitionID, now); err != nil {
		return err
	}
	return tx.Commit()
}

func (s *Store) DeleteAutomationDefinition(id int, now time.Time, facts ...BusEvent) error {
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.home.db == nil {
		return errors.New("automation persistence unavailable")
	}
	tx, err := s.home.db.Begin()
	if err != nil {
		return err
	}
	defer tx.Rollback()
	if err := keepUnversionedAutomationSpec(tx, id); err != nil {
		return err
	}
	res, err := tx.Exec(`UPDATE automation_definitions SET deleted_at=?, updated_at=?, revision=revision+1 WHERE id=? AND deleted_at=''`, formatStoredTime(now), formatStoredTime(now), id)
	if err != nil {
		return err
	}
	affected, err := res.RowsAffected()
	if err != nil {
		return err
	}
	if affected == 0 {
		return fmt.Errorf("automation %d not found or already deleted", id)
	}
	if err := recordAutomationVersion(tx, id, now); err != nil {
		return err
	}
	if _, err := appendBusEventsWith(tx, facts, now); err != nil {
		return err
	}
	return tx.Commit()
}

func (s *Store) ListAutomationDefinitions() ([]AutomationDefinition, error) {
	s.mu.RLock()
	defer s.mu.RUnlock()
	if s.home.db == nil {
		return nil, nil
	}
	rows, err := s.home.db.Query(`SELECT id,name,enabled,revision,spec_json,profile_id,created_at,updated_at,deleted_at FROM automation_definitions WHERE deleted_at='' ORDER BY id`)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	var out []AutomationDefinition
	for rows.Next() {
		d, err := scanAutomationDefinition(rows)
		if err != nil {
			return nil, err
		}
		out = append(out, *d)
	}
	return out, rows.Err()
}

func (s *Store) ListAutomationDefinitionIDsIncludingDeleted() ([]int, error) {
	s.mu.RLock()
	defer s.mu.RUnlock()
	if s.home.db == nil {
		return nil, nil
	}
	rows, err := s.home.db.Query(`SELECT id FROM automation_definitions ORDER BY id`)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	var out []int
	for rows.Next() {
		var id int
		if err := rows.Scan(&id); err != nil {
			return nil, err
		}
		out = append(out, id)
	}
	return out, rows.Err()
}

func (s *Store) ClaimManualAutomationRun(definitionID int, requestID, subjectKey, payloadJSON string, expectedRevision int, snapshotJSON string, observedAt time.Time, ids AutomationRunReservation) (*AutomationRun, bool, error) {
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.home.db == nil {
		return nil, false, errors.New("automation persistence unavailable")
	}
	tx, err := s.home.db.Begin()
	if err != nil {
		return nil, false, err
	}
	defer tx.Rollback()
	key := "manual:" + requestID
	var existingID string
	err = tx.QueryRow(`SELECT r.id FROM automation_occurrences o JOIN automation_runs r ON r.occurrence_id=o.id WHERE o.definition_id=? AND o.provider='manual' AND o.occurrence_key=?`, definitionID, key).Scan(&existingID)
	if err == nil {
		tx.Rollback()
		run, e := s.getAutomationRunUnlocked(existingID)
		return run, false, e
	}
	if err != sql.ErrNoRows {
		return nil, false, err
	}
	var revision int
	var enabled int
	var profileID string
	if err := tx.QueryRow(`SELECT revision,enabled,profile_id FROM automation_definitions WHERE id=? AND deleted_at=''`, definitionID).Scan(&revision, &enabled, &profileID); err != nil {
		return nil, false, err
	}
	if revision != expectedRevision {
		return nil, false, fmt.Errorf("automation definition changed while starting run")
	}
	if enabled == 0 {
		return nil, false, fmt.Errorf("automation %d is disabled", definitionID)
	}
	now := formatStoredTime(observedAt)
	if _, err = tx.Exec(`INSERT INTO automation_occurrences(id,definition_id,provider,occurrence_key,subject_key,observed_at,payload_json,created_at) VALUES(?,?, 'manual',?,?,?,?,?)`, ids.OccurrenceID, definitionID, key, subjectKey, now, payloadJSON, now); err != nil {
		return nil, false, err
	}
	if _, err = tx.Exec(`INSERT INTO automation_runs(id,definition_id,occurrence_id,definition_revision,snapshot_json,state,seed_id,ticket_id,session_id,profile_id,created_at,updated_at) VALUES(?,?,?,?,?,?,?,'',?,?,?,?)`, ids.RunID, definitionID, ids.OccurrenceID, revision, snapshotJSON, AutomationRunStatePending, ids.SeedID, ids.SessionID, profileID, now, now); err != nil {
		return nil, false, err
	}
	if err = tx.Commit(); err != nil {
		return nil, false, err
	}
	run, e := s.getAutomationRunUnlocked(ids.RunID)
	return run, true, e
}

func (s *Store) ClaimScheduledAutomationRun(definitionID int, occurrenceKey, continuityKey string, expectedRevision int, payloadJSON, snapshotJSON string, observedAt time.Time, reservation AutomationRunReservation, guardCheck *AutomationGuardCheck) (*AutomationRun, bool, error) {
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.home.db == nil {
		return nil, false, errors.New("automation persistence unavailable")
	}
	tx, err := s.home.db.Begin()
	if err != nil {
		return nil, false, err
	}
	defer tx.Rollback()
	var existingID string
	err = tx.QueryRow(`SELECT r.id FROM automation_occurrences o JOIN automation_runs r ON r.occurrence_id=o.id WHERE o.definition_id=? AND o.provider='schedule' AND o.occurrence_key=?`, definitionID, occurrenceKey).Scan(&existingID)
	if err == nil {
		tx.Rollback()
		run, e := s.getAutomationRunUnlocked(existingID)
		return run, false, e
	}
	if err != sql.ErrNoRows {
		return nil, false, err
	}
	var revision, enabled int
	var profileID string
	if err := tx.QueryRow(`SELECT revision,enabled,profile_id FROM automation_definitions WHERE id=? AND deleted_at=''`, definitionID).Scan(&revision, &enabled, &profileID); err != nil {
		return nil, false, err
	}
	if revision != expectedRevision {
		return nil, false, errors.New("automation definition changed while accepting observation")
	}
	if enabled == 0 {
		return nil, false, fmt.Errorf("automation %d is disabled", definitionID)
	}
	ids := reservation
	if continuityKey != "" {
		blocked, err := pendingAutomationRunInThreadTx(tx, definitionID, "schedule", "")
		if err != nil {
			return nil, false, err
		}
		if blocked {
			return nil, false, errors.New("an earlier scheduled automation run for this definition is still pending")
		}
		if err := getOrCreateActiveAutomationContinuityBindingTx(tx, definitionID, continuityKey, profileID, &ids, observedAt); err != nil {
			return nil, false, err
		}
	}
	now := formatStoredTime(observedAt)
	if _, err = tx.Exec(`INSERT INTO automation_occurrences(id,definition_id,provider,occurrence_key,subject_key,observed_at,payload_json,created_at) VALUES(?,?, 'schedule',?,?,?,?,?)`, ids.OccurrenceID, definitionID, occurrenceKey, continuityKey, now, payloadJSON, now); err != nil {
		return nil, false, err
	}
	if _, err = tx.Exec(`INSERT INTO automation_runs(id,definition_id,occurrence_id,definition_revision,snapshot_json,state,seed_id,ticket_id,session_id,profile_id,created_at,updated_at) VALUES(?,?,?,?,?,?,?,'',?,?,?,?)`, ids.RunID, definitionID, ids.OccurrenceID, revision, snapshotJSON, AutomationRunStatePending, ids.SeedID, ids.SessionID, profileID, now, now); err != nil {
		return nil, false, err
	}
	if err = recordAutomationGuardLaunchTx(tx, definitionID, guardCheck, ids.RunID, observedAt); err != nil {
		return nil, false, err
	}
	if err = tx.Commit(); err != nil {
		return nil, false, err
	}
	run, e := s.getAutomationRunUnlocked(ids.RunID)
	return run, true, e
}

func (s *Store) GetAutomationScheduleCursor(definitionID int) (time.Time, bool, error) {
	s.mu.RLock()
	defer s.mu.RUnlock()
	if s.home.db == nil {
		return time.Time{}, false, errors.New("automation persistence unavailable")
	}
	var raw string
	err := s.home.db.QueryRow(`SELECT observed_at FROM automation_provider_cursors WHERE definition_id=? AND provider='schedule' AND scope='*'`, definitionID).Scan(&raw)
	if err == sql.ErrNoRows {
		return time.Time{}, false, nil
	}
	if err != nil {
		return time.Time{}, false, err
	}
	at, err := docstore.ParseTime(raw)
	if err != nil {
		return time.Time{}, false, fmt.Errorf("parse automation schedule cursor: %w", err)
	}
	return at, true, nil
}

func (s *Store) SetAutomationScheduleCursor(definitionID int, at time.Time) error {
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.home.db == nil {
		return errors.New("automation persistence unavailable")
	}
	return setAutomationScheduleCursor(s.home.db, definitionID, at)
}

func scheduleStart(schedule *automation.ScheduleSpec, now time.Time) time.Time {
	if schedule.OneTime() {
		return time.Unix(0, 0)
	}
	return now
}

func restartAutomationScheduleCursor(tx *sql.Tx, definitionID int, at time.Time) error {
	_, err := tx.Exec(`UPDATE automation_provider_cursors SET observed_at=? WHERE definition_id=? AND provider='schedule'`, at.UTC().Format(sortableTimeFormat), definitionID)
	return err
}

func setAutomationScheduleCursor(db execer, definitionID int, at time.Time) error {
	_, err := db.Exec(`INSERT INTO automation_provider_cursors(definition_id,provider,scope,observed_at) VALUES(?,'schedule','*',?) ON CONFLICT(definition_id,provider,scope) DO UPDATE SET observed_at=excluded.observed_at`, definitionID, at.UTC().Format(sortableTimeFormat))
	return err
}

func (s *Store) ReconcileAutomationReviewRequestHeads(definitionID int, host string, observations []AutomationReviewRequestObservation, observedAt time.Time) ([]AutomationReviewRequestCandidate, error) {
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.home.db == nil {
		return nil, errors.New("automation persistence unavailable")
	}
	tx, err := s.home.db.Begin()
	if err != nil {
		return nil, err
	}
	defer tx.Rollback()
	observedRaw := observedAt.UTC().Format(sortableTimeFormat)
	updatedRaw := formatStoredTime(observedAt)
	if stale, err := githubObservationBeforeFence(tx, definitionID, observedRaw); err != nil || stale {
		return nil, err
	}
	var cursorRaw string
	baselining := false
	err = tx.QueryRow(`SELECT observed_at FROM automation_provider_cursors WHERE definition_id=? AND provider='github_review_requested' AND scope=?`, definitionID, host).Scan(&cursorRaw)
	if err == sql.ErrNoRows {
		baselining = true
	} else if err != nil {
		return nil, err
	} else if cursor, parseErr := docstore.ParseTime(cursorRaw); parseErr == nil && observedAt.Before(cursor) {
		return nil, nil
	}
	current := make(map[string]string, len(observations))
	for _, observation := range observations {
		subjectKey := observation.SubjectKey
		if _, exists := current[subjectKey]; subjectKey == "" || exists {
			continue
		}
		current[subjectKey] = strings.ToLower(strings.TrimSpace(observation.HeadSHA))
		var active, cycle int
		err := tx.QueryRow(`SELECT active,cycle FROM automation_review_request_edges WHERE definition_id=? AND subject_key=?`, definitionID, subjectKey).Scan(&active, &cycle)
		switch err {
		case sql.ErrNoRows:
			_, err = tx.Exec(`INSERT INTO automation_review_request_edges(definition_id,subject_key,host,active,cycle,last_observed_at,updated_at) VALUES(?,?,?,1,1,?,?)`, definitionID, subjectKey, host, observedRaw, updatedRaw)
		case nil:
			if active == 0 {
				cycle++
			}
			_, err = tx.Exec(`UPDATE automation_review_request_edges SET host=?,active=1,cycle=?,last_observed_at=?,updated_at=? WHERE definition_id=? AND subject_key=?`, host, cycle, observedRaw, updatedRaw, definitionID, subjectKey)
		}
		if err != nil {
			return nil, err
		}
	}
	rows, err := tx.Query(`SELECT subject_key FROM automation_review_request_edges WHERE definition_id=? AND host=? AND active=1`, definitionID, host)
	if err != nil {
		return nil, err
	}
	var deactivate []string
	for rows.Next() {
		var subjectKey string
		if err := rows.Scan(&subjectKey); err != nil {
			rows.Close()
			return nil, err
		}
		if _, ok := current[subjectKey]; !ok {
			deactivate = append(deactivate, subjectKey)
		}
	}
	if err := rows.Close(); err != nil {
		return nil, err
	}
	for _, subjectKey := range deactivate {
		if _, err := tx.Exec(`UPDATE automation_review_request_edges SET active=0,updated_at=? WHERE definition_id=? AND subject_key=?`, updatedRaw, definitionID, subjectKey); err != nil {
			return nil, err
		}
	}
	if baselining {
		if _, err := tx.Exec(`UPDATE automation_review_request_edges SET baseline_cycle=cycle WHERE definition_id=? AND host=? AND active=1`, definitionID, host); err != nil {
			return nil, err
		}
	}
	rows, err = tx.Query(`SELECT subject_key,cycle,baseline_cycle FROM automation_review_request_edges WHERE definition_id=? AND host=? AND active=1 ORDER BY subject_key`, definitionID, host)
	if err != nil {
		return nil, err
	}
	type activeReviewEdge struct {
		subjectKey string
		cycle      int
		baseline   int
	}
	var activeEdges []activeReviewEdge
	for rows.Next() {
		var edge activeReviewEdge
		if err := rows.Scan(&edge.subjectKey, &edge.cycle, &edge.baseline); err != nil {
			rows.Close()
			return nil, err
		}
		activeEdges = append(activeEdges, edge)
	}
	if err := rows.Close(); err != nil {
		return nil, err
	}
	var candidates []AutomationReviewRequestCandidate
	for _, edge := range activeEdges {
		if edge.cycle <= edge.baseline {
			continue
		}
		headSHA := current[edge.subjectKey]
		hasOccurrence, hasPending, matchesHead, err := githubReviewCycleStatus(tx, definitionID, edge.subjectKey, edge.cycle, headSHA)
		if err != nil {
			return nil, err
		}
		if hasPending || !hasOccurrence || !matchesHead {
			candidates = append(candidates, AutomationReviewRequestCandidate{SubjectKey: edge.subjectKey, HeadSHA: headSHA, Cycle: edge.cycle})
		}
	}
	if _, err := tx.Exec(`INSERT INTO automation_provider_cursors(definition_id,provider,scope,observed_at) VALUES(?,'github_review_requested',?,?) ON CONFLICT(definition_id,provider,scope) DO UPDATE SET observed_at=excluded.observed_at`, definitionID, host, observedRaw); err != nil {
		return nil, err
	}
	if err := tx.Commit(); err != nil {
		return nil, err
	}
	return candidates, nil
}

func (s *Store) ListWithdrawnGitHubReviewUndeliveredRuns(definitionID int, host string) ([]AutomationRun, error) {
	s.mu.RLock()
	defer s.mu.RUnlock()
	if s.home.db == nil {
		return nil, errors.New("automation persistence unavailable")
	}
	rows, err := s.home.db.Query(`
		SELECT `+automationRunColumnsQualified+`
		FROM automation_runs r
		JOIN automation_occurrences o ON o.id=r.occurrence_id
		JOIN automation_review_request_edges e
		  ON e.definition_id=r.definition_id AND e.subject_key=o.subject_key
		WHERE r.definition_id=? AND e.host=? AND e.active=0
		  AND (r.state=? OR (r.state=? AND r.cancel_reason=?))
		  AND o.provider='github'
		  AND instr(o.occurrence_key,('review_requested:' || e.subject_key || ':' || CAST(e.cycle AS TEXT) || ':'))=1
		ORDER BY r.created_at
	`, definitionID, host, AutomationRunStatePending, AutomationRunStateCancelled, AutomationCancelReasonReviewWithdrawn)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	var out []AutomationRun
	for rows.Next() {
		run, err := scanAutomationRun(rows)
		if err != nil {
			return nil, err
		}
		out = append(out, *run)
	}
	return out, rows.Err()
}

func githubObservationBeforeFence(tx *sql.Tx, definitionID int, observedAt string) (bool, error) {
	var stale bool
	err := tx.QueryRow(`SELECT EXISTS (
		SELECT 1 FROM automation_provider_cursors
		WHERE definition_id = ? AND provider = 'github_review_requested' AND scope = '*' AND observed_at > ?
	)`, definitionID, observedAt).Scan(&stale)
	return stale, err
}

func (s *Store) ClaimGitHubReviewAutomationRun(definitionID int, subjectKey string, cycle, expectedRevision int, payloadJSON, snapshotJSON string, observedAt time.Time, reserved AutomationRunReservation) (*AutomationRun, bool, error) {
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.home.db == nil {
		return nil, false, errors.New("automation persistence unavailable")
	}
	tx, err := s.home.db.Begin()
	if err != nil {
		return nil, false, err
	}
	defer tx.Rollback()
	if stale, err := githubObservationBeforeFence(tx, definitionID, observedAt.UTC().Format(sortableTimeFormat)); err != nil || stale {
		return nil, false, err
	}
	var active, currentCycle, baselineCycle int
	if err := tx.QueryRow(`SELECT active,cycle,baseline_cycle FROM automation_review_request_edges WHERE definition_id=? AND subject_key=?`, definitionID, subjectKey).Scan(&active, &currentCycle, &baselineCycle); err != nil {
		return nil, false, err
	}
	if active == 0 || currentCycle != cycle || cycle <= baselineCycle {
		return nil, false, errors.New("review-request edge changed before occurrence claim")
	}
	headSHA := githubReviewPayloadHead(payloadJSON)
	if headSHA == "" {
		return nil, false, fmt.Errorf("review occurrence payload for %s has no head_sha", subjectKey)
	}
	prefix := githubReviewOccurrencePrefix(subjectKey, cycle)
	occurrenceKey := prefix + headSHA
	var existingID string
	err = tx.QueryRow(`
		SELECT r.id
		FROM automation_occurrences o
		JOIN automation_runs r ON r.occurrence_id=o.id
		WHERE o.definition_id=? AND o.provider='github' AND o.subject_key=? AND r.state=?
		  AND instr(o.occurrence_key,?)=1
		ORDER BY r.created_at
		LIMIT 1
	`, definitionID, subjectKey, AutomationRunStatePending, prefix).Scan(&existingID)
	if err == nil {
		tx.Rollback()
		run, e := s.getAutomationRunUnlocked(existingID)
		return run, false, e
	}
	if err != sql.ErrNoRows {
		return nil, false, err
	}
	err = tx.QueryRow(`SELECT r.id FROM automation_occurrences o JOIN automation_runs r ON r.occurrence_id=o.id WHERE o.definition_id=? AND o.provider='github' AND o.occurrence_key=?`, definitionID, occurrenceKey).Scan(&existingID)
	if err == nil {
		tx.Rollback()
		run, e := s.getAutomationRunUnlocked(existingID)
		return run, false, e
	}
	if err != sql.ErrNoRows {
		return nil, false, err
	}
	var revision, enabled int
	var profileID string
	if err := tx.QueryRow(`SELECT revision,enabled,profile_id FROM automation_definitions WHERE id=? AND deleted_at=''`, definitionID).Scan(&revision, &enabled, &profileID); err != nil {
		return nil, false, err
	}
	if revision != expectedRevision {
		return nil, false, errors.New("automation definition changed while accepting observation")
	}
	if enabled == 0 {
		return nil, false, fmt.Errorf("automation %d is disabled", definitionID)
	}
	blocked, err := pendingAutomationRunInThreadTx(tx, definitionID, "github", subjectKey)
	if err != nil {
		return nil, false, err
	}
	if blocked {
		return nil, false, errors.New("an earlier automation run for this subject is still pending")
	}
	ids := reserved
	if err := getOrCreateActiveAutomationContinuityBindingTx(tx, definitionID, subjectKey, profileID, &ids, observedAt); err != nil {
		return nil, false, err
	}
	now := formatStoredTime(observedAt)
	if _, err = tx.Exec(`INSERT INTO automation_occurrences(id,definition_id,provider,occurrence_key,subject_key,observed_at,payload_json,created_at) VALUES(?,?, 'github',?,?,?,?,?)`, ids.OccurrenceID, definitionID, occurrenceKey, subjectKey, now, payloadJSON, now); err != nil {
		return nil, false, err
	}
	if _, err = tx.Exec(`INSERT INTO automation_runs(id,definition_id,occurrence_id,definition_revision,snapshot_json,state,seed_id,ticket_id,session_id,profile_id,created_at,updated_at) VALUES(?,?,?,?,?,?,?,'',?,?,?,?)`, ids.RunID, definitionID, ids.OccurrenceID, revision, snapshotJSON, AutomationRunStatePending, ids.SeedID, ids.SessionID, profileID, now, now); err != nil {
		return nil, false, err
	}
	if err := tx.Commit(); err != nil {
		return nil, false, err
	}
	run, err := s.getAutomationRunUnlocked(ids.RunID)
	return run, true, err
}

func scanAutomationRun(scanner interface{ Scan(...any) error }, more ...any) (*AutomationRun, error) {
	var r AutomationRun
	var created, updated, delivered, launched, fixAgent, fixDirectory, ended string
	err := scanner.Scan(append([]any{&r.ID, &r.DefinitionID, &r.OccurrenceID, &r.DefinitionRevision, &r.SnapshotJSON, &r.State, &r.CancelReason, &r.Attempts, &r.LastError, &r.SeedID, &r.SessionID, &r.ProfileID, &r.ResolvedLocationJSON, &created, &updated, &delivered, &launched, &fixAgent, &fixDirectory, &r.Outcome, &r.Line, &ended}, more...)...)
	if err != nil {
		return nil, err
	}
	r.EndedAt = parseOptionalAutomationTime(ended)
	r.Fix = automationRunFixFromColumns(fixAgent, fixDirectory)
	r.CreatedAt = parseStoredTime(created)
	r.UpdatedAt = parseStoredTime(updated)
	r.DeliveredAt = parseOptionalAutomationTime(delivered)
	r.LaunchedAt = parseOptionalAutomationTime(launched)
	return &r, nil
}

const automationRunColumns = `id,definition_id,occurrence_id,definition_revision,snapshot_json,state,cancel_reason,attempts,last_error,seed_id,session_id,profile_id,resolved_location_json,created_at,updated_at,delivered_at,launched_at,fix_agent,fix_directory,outcome,line,ended_at`

const automationRunColumnsQualified = `r.id,r.definition_id,r.occurrence_id,r.definition_revision,r.snapshot_json,r.state,r.cancel_reason,r.attempts,r.last_error,r.seed_id,r.session_id,r.profile_id,r.resolved_location_json,r.created_at,r.updated_at,r.delivered_at,r.launched_at,r.fix_agent,r.fix_directory,r.outcome,r.line,r.ended_at`

func (s *Store) getAutomationRunUnlocked(id string) (*AutomationRun, error) {
	r, e := scanAutomationRun(s.home.db.QueryRow(`SELECT `+automationRunColumns+` FROM automation_runs WHERE id=?`, id))
	if e == sql.ErrNoRows {
		return nil, nil
	}
	return r, e
}
func (s *Store) GetAutomationRun(id string) (*AutomationRun, error) {
	s.mu.RLock()
	defer s.mu.RUnlock()
	if s.home.db == nil {
		return nil, nil
	}
	return s.getAutomationRunUnlocked(id)
}
func (s *Store) GetManualAutomationRun(definitionID int, requestID string) (*AutomationRun, error) {
	s.mu.RLock()
	defer s.mu.RUnlock()
	if s.home.db == nil {
		return nil, nil
	}
	var runID string
	err := s.home.db.QueryRow(`SELECT r.id FROM automation_occurrences o JOIN automation_runs r ON r.occurrence_id=o.id WHERE o.definition_id=? AND o.provider='manual' AND o.occurrence_key=?`, definitionID, "manual:"+requestID).Scan(&runID)
	if err == sql.ErrNoRows {
		return nil, nil
	}
	if err != nil {
		return nil, err
	}
	return s.getAutomationRunUnlocked(runID)
}
func (s *Store) ListAutomationRuns(definitionID int) ([]AutomationRun, error) {
	s.mu.RLock()
	defer s.mu.RUnlock()
	if s.home.db == nil {
		return nil, nil
	}
	rows, e := s.home.db.Query(`SELECT `+automationRunColumns+` FROM automation_runs WHERE definition_id=? ORDER BY created_at DESC`, definitionID)
	if e != nil {
		return nil, e
	}
	defer rows.Close()
	var out []AutomationRun
	for rows.Next() {
		r, e := scanAutomationRun(rows)
		if e != nil {
			return nil, e
		}
		out = append(out, *r)
	}
	return out, rows.Err()
}

type AutomationRunWithOccurrenceKey struct {
	AutomationRun
	OccurrenceKey string
	Provenance    AutomationProvenanceRecord
}

func scanAutomationRunWithOccurrenceKey(scanner interface{ Scan(...any) error }) (AutomationRunWithOccurrenceKey, error) {
	var occurrenceKey string
	var p AutomationProvenanceRecord
	r, err := scanAutomationRun(scanner, &occurrenceKey, &p.DefinitionName, &p.DefinitionSpecJSON, &p.Provider, &p.SubjectKey, &p.PayloadJSON, &p.SingletonSessionID)
	if err != nil {
		return AutomationRunWithOccurrenceKey{}, err
	}
	p.RunID, p.DefinitionID, p.SessionID, p.SeedID, p.CreatedAt = r.ID, r.DefinitionID, r.SessionID, r.SeedID, r.CreatedAt
	return AutomationRunWithOccurrenceKey{AutomationRun: *r, OccurrenceKey: occurrenceKey, Provenance: p}, nil
}

func (s *Store) ListAutomationRunsWithOccurrenceKeys(definitionID int, limit int) ([]AutomationRunWithOccurrenceKey, error) {
	s.mu.RLock()
	defer s.mu.RUnlock()
	if s.home.db == nil {
		return nil, nil
	}
	rows, err := s.home.db.Query(`
		SELECT `+automationRunColumnsQualified+`,o.occurrence_key,
			d.name,d.spec_json,o.provider,o.subject_key,o.payload_json,`+automationSingletonSessionColumn+`
		FROM automation_runs r
		JOIN automation_occurrences o ON o.id=r.occurrence_id
		JOIN automation_definitions d ON d.id=r.definition_id
		WHERE r.definition_id=?
		ORDER BY r.created_at DESC
		LIMIT ?
	`, definitionID, limit)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	var out []AutomationRunWithOccurrenceKey
	for rows.Next() {
		r, err := scanAutomationRunWithOccurrenceKey(rows)
		if err != nil {
			return nil, err
		}
		out = append(out, r)
	}
	return out, rows.Err()
}

func (s *Store) LatestAutomationRunPerDefinition() (map[int]AutomationRunWithOccurrenceKey, error) {
	s.mu.RLock()
	defer s.mu.RUnlock()
	if s.home.db == nil {
		return nil, nil
	}
	rows, err := s.home.db.Query(`
		SELECT ` + automationRunColumnsQualified + `,o.occurrence_key,
			d.name,d.spec_json,o.provider,o.subject_key,o.payload_json,` + automationSingletonSessionColumn + `
		FROM automation_runs r
		JOIN automation_occurrences o ON o.id=r.occurrence_id
		JOIN automation_definitions d ON d.id=r.definition_id
		WHERE r.id IN (
			SELECT id FROM (
				SELECT id, definition_id,
					ROW_NUMBER() OVER (PARTITION BY definition_id ORDER BY created_at DESC, id DESC) AS rn
				FROM automation_runs
			) WHERE rn = 1
		)
	`)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	out := make(map[int]AutomationRunWithOccurrenceKey)
	for rows.Next() {
		r, err := scanAutomationRunWithOccurrenceKey(rows)
		if err != nil {
			return nil, err
		}
		out[r.DefinitionID] = r
	}
	return out, rows.Err()
}

func (s *Store) ListLatestAutomationProvenanceRecords() ([]AutomationProvenanceRecord, error) {
	s.mu.RLock()
	defer s.mu.RUnlock()
	if s.home.db == nil {
		return nil, nil
	}
	rows, err := s.home.db.Query(`
		SELECT r.id,r.definition_id,d.name,d.spec_json,r.session_id,r.seed_id,
			o.provider,o.subject_key,o.payload_json,r.created_at,` + automationSingletonSessionColumn + `
		FROM automation_runs r
		JOIN automation_occurrences o ON o.id=r.occurrence_id
		JOIN automation_definitions d ON d.id=r.definition_id
		WHERE r.id IN (
			SELECT id FROM (
				SELECT id,
					ROW_NUMBER() OVER (PARTITION BY session_id ORDER BY created_at DESC,id DESC) AS session_rank,
					ROW_NUMBER() OVER (PARTITION BY seed_id ORDER BY created_at DESC,id DESC) AS seed_rank
				FROM automation_runs
			) WHERE session_rank=1 OR seed_rank=1
		)
		ORDER BY r.created_at DESC,r.id DESC
	`)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	var out []AutomationProvenanceRecord
	for rows.Next() {
		var record AutomationProvenanceRecord
		var created string
		if err := rows.Scan(&record.RunID, &record.DefinitionID, &record.DefinitionName, &record.DefinitionSpecJSON, &record.SessionID, &record.SeedID, &record.Provider, &record.SubjectKey, &record.PayloadJSON, &created, &record.SingletonSessionID); err != nil {
			return nil, err
		}
		record.CreatedAt = parseStoredTime(created)
		out = append(out, record)
	}
	return out, rows.Err()
}

func (s *Store) GetAutomationProvenanceRecord(runID string) (*AutomationProvenanceRecord, error) {
	s.mu.RLock()
	defer s.mu.RUnlock()
	if s.home.db == nil {
		return nil, nil
	}
	var record AutomationProvenanceRecord
	var created string
	err := s.home.db.QueryRow(`
		SELECT r.id,r.definition_id,d.name,d.spec_json,r.session_id,r.seed_id,
			o.provider,o.subject_key,o.payload_json,r.created_at,`+automationSingletonSessionColumn+`
		FROM automation_runs r
		JOIN automation_occurrences o ON o.id=r.occurrence_id
		JOIN automation_definitions d ON d.id=r.definition_id
		WHERE r.id=?
	`, runID).Scan(&record.RunID, &record.DefinitionID, &record.DefinitionName, &record.DefinitionSpecJSON, &record.SessionID, &record.SeedID, &record.Provider, &record.SubjectKey, &record.PayloadJSON, &created, &record.SingletonSessionID)
	if err == sql.ErrNoRows {
		return nil, nil
	}
	if err != nil {
		return nil, err
	}
	record.CreatedAt = parseStoredTime(created)
	return &record, nil
}

func (s *Store) GetLatestAutomationProvenanceRecordForSession(sessionID protocol.SessionID) (*AutomationProvenanceRecord, error) {
	return s.getLatestAutomationProvenanceRecord(`r.session_id=?`, string(sessionID))
}

func (s *Store) GetLatestAutomationProvenanceRecordForSeed(seedID string) (*AutomationProvenanceRecord, error) {
	return s.getLatestAutomationProvenanceRecord(`r.seed_id=?`, seedID)
}

func (s *Store) getLatestAutomationProvenanceRecord(where, id string) (*AutomationProvenanceRecord, error) {
	s.mu.RLock()
	defer s.mu.RUnlock()
	if s.home.db == nil || id == "" {
		return nil, nil
	}
	var record AutomationProvenanceRecord
	var created string
	err := s.home.db.QueryRow(`
		SELECT r.id,r.definition_id,d.name,d.spec_json,r.session_id,r.seed_id,
			o.provider,o.subject_key,o.payload_json,r.created_at,`+automationSingletonSessionColumn+`
		FROM automation_runs r
		JOIN automation_occurrences o ON o.id=r.occurrence_id
		JOIN automation_definitions d ON d.id=r.definition_id
		WHERE `+where+`
		ORDER BY r.created_at DESC,r.id DESC
		LIMIT 1
	`, id).Scan(&record.RunID, &record.DefinitionID, &record.DefinitionName, &record.DefinitionSpecJSON, &record.SessionID, &record.SeedID, &record.Provider, &record.SubjectKey, &record.PayloadJSON, &created, &record.SingletonSessionID)
	if err == sql.ErrNoRows {
		return nil, nil
	}
	if err != nil {
		return nil, err
	}
	record.CreatedAt = parseStoredTime(created)
	return &record, nil
}

func (s *Store) ListPendingAutomationRuns() ([]AutomationRun, error) {
	s.mu.RLock()
	defer s.mu.RUnlock()
	if s.home.db == nil {
		return nil, nil
	}
	rows, e := s.home.db.Query(`SELECT `+automationRunColumns+` FROM automation_runs WHERE state=? ORDER BY created_at`, AutomationRunStatePending)
	if e != nil {
		return nil, e
	}
	defer rows.Close()
	var out []AutomationRun
	for rows.Next() {
		r, e := scanAutomationRun(rows)
		if e != nil {
			return nil, e
		}
		out = append(out, *r)
	}
	return out, rows.Err()
}

func (s *Store) AutomationHasPendingRun(definitionID int) (bool, error) {
	s.mu.RLock()
	defer s.mu.RUnlock()
	if s.home.db == nil {
		return false, errors.New("automation persistence unavailable")
	}
	var pending bool
	err := s.home.db.QueryRow(`SELECT EXISTS (SELECT 1 FROM automation_runs WHERE definition_id=? AND state=?)`, definitionID, AutomationRunStatePending).Scan(&pending)
	return pending, err
}

func (s *Store) SetAutomationRunLaunched(id string, now time.Time) error {
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.home.db == nil {
		return errors.New("automation persistence unavailable")
	}
	_, err := s.home.db.Exec(`UPDATE automation_runs SET launched_at=? WHERE id=? AND launched_at=''`, formatStoredTime(now), id)
	return err
}

func (s *Store) MarkAutomationRunDelivered(id string, now time.Time) error {
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.home.db == nil {
		return errors.New("automation persistence unavailable")
	}
	stamp := formatStoredTime(now)
	result, err := s.home.db.Exec(`
		UPDATE automation_runs
		SET state=?, last_error='', attempts=0, updated_at=?, delivered_at=?
		WHERE id=? AND state=?
	`, AutomationRunStateDelivered, stamp, stamp, id, AutomationRunStatePending)
	if err != nil {
		return err
	}
	if changed, err := result.RowsAffected(); err != nil || changed > 0 {
		return err
	}
	var state string
	if err := s.home.db.QueryRow(`SELECT state FROM automation_runs WHERE id=?`, id).Scan(&state); err != nil {
		return err
	}
	if state != AutomationRunStateDelivered {
		return fmt.Errorf("automation run %s is %s, not pending", id, state)
	}
	return nil
}

func (s *Store) MarkAutomationRunDeliveredWithEvent(
	id, resolved string, event BusEvent, now time.Time,
) (int64, bool, error) {
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.home.db == nil {
		return 0, false, errors.New("automation persistence unavailable")
	}
	tx, err := s.home.db.Begin()
	if err != nil {
		return 0, false, err
	}
	defer func() { _ = tx.Rollback() }()
	stamp := formatStoredTime(now)
	result, err := tx.Exec(`
		UPDATE automation_runs
		SET state=?, last_error='', attempts=0, resolved_location_json=?, updated_at=?, delivered_at=?
		WHERE id=? AND state=?
	`, AutomationRunStateDelivered, resolved, stamp, stamp, id, AutomationRunStatePending)
	if err != nil {
		return 0, false, err
	}
	changed, err := result.RowsAffected()
	if err != nil {
		return 0, false, err
	}
	if changed == 0 {
		var state string
		if err := tx.QueryRow(`SELECT state FROM automation_runs WHERE id=?`, id).Scan(&state); err != nil {
			return 0, false, err
		}
		if state != AutomationRunStateDelivered {
			return 0, false, fmt.Errorf("automation run %s is %s, not pending", id, state)
		}
		var seq int64
		err := tx.QueryRow(`
			SELECT event_seq FROM garden_seed_event_sources
			WHERE source_kind='automation_run' AND source_id=? AND event_name=?
		`, id, event.Name).Scan(&seq)
		if err == sql.ErrNoRows {
			return 0, false, fmt.Errorf("automation run %s is delivered without its %s event", id, event.Name)
		}
		if err != nil {
			return 0, false, err
		}
		return seq, false, tx.Commit()
	}
	seq, err := appendBusEventWith(tx, event, now)
	if err != nil {
		return 0, false, err
	}
	if _, err := tx.Exec(`
		INSERT INTO garden_seed_event_sources(source_kind, source_id, event_name, event_seq)
		VALUES ('automation_run', ?, ?, ?)
	`, id, event.Name, seq); err != nil {
		return 0, false, err
	}
	if err := tx.Commit(); err != nil {
		return 0, false, err
	}
	return seq, true, nil
}
func (s *Store) RecordAutomationRunRetryableFailure(id, message string, now time.Time) error {
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.home.db == nil {
		return errors.New("automation persistence unavailable")
	}
	_, err := s.home.db.Exec(`UPDATE automation_runs SET attempts=attempts+1,last_error=?,updated_at=? WHERE id=? AND state=?`, message, formatStoredTime(now), id, AutomationRunStatePending)
	return err
}

func (s *Store) MarkAutomationRunFailed(id, message string, fix *AutomationRunFix, releaseUnstartedBinding bool, now time.Time) error {
	s.mu.Lock()
	defer s.mu.Unlock()
	tx, err := s.home.db.Begin()
	if err != nil {
		return err
	}
	defer tx.Rollback()
	stamp := formatStoredTime(now)
	if fix == nil {
		fix = &AutomationRunFix{}
	}
	if _, err := tx.Exec(`UPDATE automation_runs SET state=?,last_error=?,fix_agent=?,fix_directory=?,updated_at=? WHERE id=?`, AutomationRunStateFailed, message, fix.Agent, fix.Directory, stamp, id); err != nil {
		return err
	}
	if _, err := tx.Exec(`UPDATE automation_runs SET outcome=?,line=?,ended_at=? WHERE id=? AND json_extract(snapshot_json,'$.bot')<>''`, AutomationRunStateFailed, bot.FirstLine(message).Text, now.UTC().Format(sortableTimeFormat), id); err != nil {
		return err
	}
	if releaseUnstartedBinding {
		if _, err := tx.Exec(`
		UPDATE automation_continuity_bindings
		SET status=?,released_reason=?,released_at=?,updated_at=?
		WHERE status=? AND origin_run_id=?
		  AND NOT EXISTS (SELECT 1 FROM sessions WHERE sessions.id=automation_continuity_bindings.session_id)
	`, AutomationBindingStatusReleased, AutomationBindingReleasedLaunchFailed, stamp, stamp, AutomationBindingStatusActive, id); err != nil {
			return err
		}
	}
	return tx.Commit()
}

func (s *Store) MarkAutomationRunCancelled(id, reason string, now time.Time) error {
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.home.db == nil {
		return errors.New("automation persistence unavailable")
	}
	_, err := s.home.db.Exec(`UPDATE automation_runs SET state=?,cancel_reason=?,updated_at=? WHERE id=?`, AutomationRunStateCancelled, reason, formatStoredTime(now), id)
	return err
}

func (s *Store) ListPrunableAutomationRuns(definitionID int, keep int, olderThan time.Time) ([]AutomationRun, error) {
	s.mu.RLock()
	defer s.mu.RUnlock()
	if s.home.db == nil {
		return nil, nil
	}
	rows, err := s.home.db.Query(`
		SELECT `+automationRunColumns+`
		FROM automation_runs
		WHERE definition_id=? AND state IN (?,?,?) AND created_at<?
		  AND id NOT IN (
			SELECT id FROM automation_runs WHERE definition_id=? ORDER BY created_at DESC LIMIT ?
		  )
		  AND id NOT IN (
			SELECT origin_run_id FROM automation_continuity_bindings
			WHERE status=? AND origin_run_id <> ''
		  )
		  AND id NOT IN (
			SELECT id FROM (
				SELECT id FROM automation_runs WHERE definition_id=? AND session_id<>'' ORDER BY created_at DESC LIMIT 1
			)
			WHERE EXISTS (SELECT 1 FROM automation_definitions WHERE id=? AND json_extract(spec_json,'$.bot')<>'')
		  )
		ORDER BY created_at
	`, definitionID, AutomationRunStateDelivered, AutomationRunStateFailed, AutomationRunStateCancelled, formatStoredTime(olderThan), definitionID, keep, AutomationBindingStatusActive, definitionID, definitionID)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	var out []AutomationRun
	for rows.Next() {
		r, err := scanAutomationRun(rows)
		if err != nil {
			return nil, err
		}
		out = append(out, *r)
	}
	return out, rows.Err()
}

func (s *Store) ListTerminalAutomationRuns(definitionID int) ([]AutomationRun, error) {
	s.mu.RLock()
	defer s.mu.RUnlock()
	if s.home.db == nil {
		return nil, nil
	}
	rows, err := s.home.db.Query(`
		SELECT `+automationRunColumns+`
		FROM automation_runs
		WHERE definition_id=? AND state IN (?,?,?)
		ORDER BY created_at
	`, definitionID, AutomationRunStateDelivered, AutomationRunStateFailed, AutomationRunStateCancelled)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	var out []AutomationRun
	for rows.Next() {
		r, err := scanAutomationRun(rows)
		if err != nil {
			return nil, err
		}
		out = append(out, *r)
	}
	return out, rows.Err()
}

func (s *Store) DeleteAutomationRun(runID string) error {
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.home.db == nil {
		return errors.New("automation persistence unavailable")
	}
	tx, err := s.home.db.Begin()
	if err != nil {
		return err
	}
	defer tx.Rollback()
	var occurrenceID string
	err = tx.QueryRow(`SELECT occurrence_id FROM automation_runs WHERE id=?`, runID).Scan(&occurrenceID)
	if err == sql.ErrNoRows {
		return tx.Commit()
	}
	if err != nil {
		return err
	}
	if _, err := tx.Exec(`DELETE FROM garden_seed_event_sources WHERE source_kind='automation_run' AND source_id=?`, runID); err != nil {
		return err
	}
	if _, err := tx.Exec(`DELETE FROM automation_runs WHERE id=?`, runID); err != nil {
		return err
	}
	if _, err := tx.Exec(`DELETE FROM automation_occurrences WHERE id=?`, occurrenceID); err != nil {
		return err
	}
	return tx.Commit()
}

func (s *Store) AutomationOccurrencePayload(id string, out *string) error {
	s.mu.RLock()
	defer s.mu.RUnlock()
	if s.home.db == nil {
		return errors.New("automation persistence unavailable")
	}
	return s.home.db.QueryRow(`SELECT payload_json FROM automation_occurrences WHERE id=?`, id).Scan(out)
}

func (s *Store) GetAutomationOccurrence(id string) (*AutomationOccurrence, error) {
	s.mu.RLock()
	defer s.mu.RUnlock()
	if s.home.db == nil {
		return nil, errors.New("automation persistence unavailable")
	}
	var occurrence AutomationOccurrence
	var observedAt, createdAt string
	err := s.home.db.QueryRow(`SELECT id,definition_id,provider,occurrence_key,subject_key,observed_at,payload_json,created_at FROM automation_occurrences WHERE id=?`, id).Scan(
		&occurrence.ID, &occurrence.DefinitionID, &occurrence.Provider, &occurrence.OccurrenceKey,
		&occurrence.SubjectKey, &observedAt, &occurrence.PayloadJSON, &createdAt,
	)
	if err == sql.ErrNoRows {
		return nil, nil
	}
	if err != nil {
		return nil, err
	}
	occurrence.ObservedAt = parseStoredTime(observedAt)
	occurrence.CreatedAt = parseStoredTime(createdAt)
	return &occurrence, nil
}
