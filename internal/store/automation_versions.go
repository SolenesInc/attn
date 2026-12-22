package store

import (
	"database/sql"
	"time"
)

const automationVersionsKept = 10

type AutomationVersion struct {
	Revision int
	SpecJSON string
	Removed  bool
	SavedAt  time.Time
}

func keepUnversionedAutomationSpec(tx *sql.Tx, definitionID int) error {
	_, err := tx.Exec(`INSERT INTO automation_definition_versions(definition_id,revision,spec_json,removed,saved_at)
		SELECT id,revision,spec_json,deleted_at<>'',updated_at FROM automation_definitions
		WHERE id=? AND NOT EXISTS (SELECT 1 FROM automation_definition_versions WHERE definition_id=?)`, definitionID, definitionID)
	return err
}

func recordAutomationVersion(tx *sql.Tx, definitionID int, now time.Time) error {
	if _, err := tx.Exec(`INSERT INTO automation_definition_versions(definition_id,revision,spec_json,removed,saved_at)
		SELECT id,revision,spec_json,deleted_at<>'',? FROM automation_definitions WHERE id=?`, formatStoredTime(now), definitionID); err != nil {
		return err
	}
	_, err := tx.Exec(`DELETE FROM automation_definition_versions WHERE definition_id=? AND revision NOT IN (
		SELECT revision FROM automation_definition_versions WHERE definition_id=? ORDER BY revision DESC LIMIT ?)`, definitionID, definitionID, automationVersionsKept)
	return err
}

func (s *Store) ListAutomationVersions(definitionID int) ([]AutomationVersion, error) {
	s.mu.RLock()
	defer s.mu.RUnlock()
	if s.home.db == nil {
		return nil, nil
	}
	rows, err := s.home.db.Query(`SELECT revision,spec_json,removed,saved_at FROM automation_definition_versions WHERE definition_id=? ORDER BY revision DESC`, definitionID)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	var out []AutomationVersion
	for rows.Next() {
		var version AutomationVersion
		var savedAt string
		if err := rows.Scan(&version.Revision, &version.SpecJSON, &version.Removed, &savedAt); err != nil {
			return nil, err
		}
		version.SavedAt = parseStoredTime(savedAt)
		out = append(out, version)
	}
	return out, rows.Err()
}

func (p ProfileStore) ListAutomationDefinitionsIncludingDeleted() ([]AutomationDefinition, error) {
	if !p.valid() {
		return nil, ErrProfileRequired
	}
	return p.store.automationDefinitionsWhere(`profile_id=? ORDER BY id`, p.profileID)
}

func (s *Store) ListExpiredAutomationDefinitionIDs(cutoff time.Time) ([]int, error) {
	s.mu.RLock()
	defer s.mu.RUnlock()
	if s.home.db == nil {
		return nil, nil
	}
	before := formatStoredTime(cutoff)
	rows, err := s.home.db.Query(`SELECT id FROM automation_definitions d
		WHERE d.deleted_at<>'' AND d.deleted_at<=?
		  AND NOT EXISTS (SELECT 1 FROM automation_runs r WHERE r.definition_id=d.id AND r.created_at>?)
		ORDER BY d.id`, before, before)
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

func (s *Store) DeleteExpiredAutomationDefinition(definitionID int, cutoff time.Time) error {
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.home.db == nil {
		return nil
	}
	tx, err := s.home.db.Begin()
	if err != nil {
		return err
	}
	defer tx.Rollback()
	result, err := tx.Exec(`DELETE FROM automation_definitions
		WHERE id=? AND deleted_at<>'' AND deleted_at<=? AND NOT EXISTS (SELECT 1 FROM automation_runs WHERE definition_id=?)`,
		definitionID, formatStoredTime(cutoff), definitionID)
	if err != nil {
		return err
	}
	if deleted, err := result.RowsAffected(); err != nil || deleted == 0 {
		return err
	}
	for _, table := range automationDefinitionTables {
		if _, err := tx.Exec(`DELETE FROM `+table+` WHERE definition_id=?`, definitionID); err != nil {
			return err
		}
	}
	return tx.Commit()
}

var automationDefinitionTables = []string{
	"automation_continuity_bindings",
	"automation_definition_versions",
	"automation_guard_checks",
	"automation_occurrences",
	"automation_provider_cursors",
	"automation_review_request_edges",
}
