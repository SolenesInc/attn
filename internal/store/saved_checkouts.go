package store

import (
	"database/sql"
	"encoding/json"
	"errors"
	"fmt"
	"time"
)

type SavedCheckoutPhase string

const (
	SavedCheckoutSaving    SavedCheckoutPhase = "saving"
	SavedCheckoutSaved     SavedCheckoutPhase = "saved"
	SavedCheckoutRestoring SavedCheckoutPhase = "restoring"
)

type SavedCheckout struct {
	Generation string
	MainRepo   string
	Path       string
	Branch     string
	Phase      SavedCheckoutPhase
	Ref        string
	Commit     string
	Head       string
	GitDir     string
	Ignored    []string
	Failure    string
	CreatedAt  time.Time
	Owner      string
	Plugins    WorktreeSetup
	Setup      []PluginSetup
}

type PluginSetup struct {
	Plugin      string          `json:"plugin"`
	Setup       json.RawMessage `json:"setup,omitempty"`
	Rebuildable []Rebuildable   `json:"rebuildable,omitempty"`
}

type Rebuildable struct {
	Path   string `json:"path"`
	From   string `json:"from,omitempty"`
	Sha256 string `json:"sha256,omitempty"`
}

const savedCheckoutColumns = `generation, main_repo, path, branch, phase, ref, git_commit, head, git_dir, ignored, failure, created_at, setup_plugins, setup, owner_profile`

var errNoDatabase = errors.New("saved checkouts need the database")

func scanSavedCheckout(scan func(...any) error) (SavedCheckout, error) {
	var saved SavedCheckout
	var ignored, createdAt, setup string
	var plugins sql.NullString
	if err := scan(&saved.Generation, &saved.MainRepo, &saved.Path, &saved.Branch, &saved.Phase, &saved.Ref,
		&saved.Commit, &saved.Head, &saved.GitDir, &ignored, &saved.Failure, &createdAt, &plugins, &setup, &saved.Owner); err != nil {
		return SavedCheckout{}, err
	}
	if err := json.Unmarshal([]byte(ignored), &saved.Ignored); err != nil {
		return SavedCheckout{}, err
	}
	if err := json.Unmarshal([]byte(setup), &saved.Setup); err != nil {
		return SavedCheckout{}, err
	}
	var err error
	if saved.Plugins, err = scanWorktreeSetup(plugins); err != nil {
		return SavedCheckout{}, err
	}
	at, err := time.Parse(time.RFC3339Nano, createdAt)
	if err != nil {
		return SavedCheckout{}, err
	}
	saved.CreatedAt = at
	return saved, nil
}

func (s *Store) BeginSavingCheckout(saved SavedCheckout, now time.Time) error {
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.db == nil {
		return errNoDatabase
	}
	at := now.UTC().Format(time.RFC3339Nano)
	setup, err := json.Marshal(append([]PluginSetup{}, saved.Setup...))
	if err != nil {
		return err
	}
	_, err = s.machineSQL().Exec(`INSERT INTO saved_checkouts (generation, main_repo, path, branch, phase, ref, setup_plugins, setup, owner_profile, created_at, updated_at)
		VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)`, saved.Generation, saved.MainRepo, saved.Path, saved.Branch, SavedCheckoutSaving, saved.Ref, saved.Plugins.column(), string(setup), saved.Owner, at, at)
	return err
}

func (s *Store) RecordSavedCheckout(saved SavedCheckout, now time.Time) error {
	ignored, err := json.Marshal(saved.Ignored)
	if err != nil {
		return err
	}
	if saved.Ignored == nil {
		ignored = []byte("[]")
	}
	return s.updateSavedCheckout(`UPDATE saved_checkouts SET git_commit = ?, head = ?, git_dir = ?, ignored = ?, updated_at = ? WHERE generation = ?`,
		saved.Commit, saved.Head, saved.GitDir, string(ignored), now.UTC().Format(time.RFC3339Nano), saved.Generation)
}

func (s *Store) MoveSavedCheckout(generation string, from, to SavedCheckoutPhase, failure string, now time.Time) (bool, error) {
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.db == nil {
		return false, errNoDatabase
	}
	result, err := s.machineSQL().Exec(`UPDATE saved_checkouts SET phase = ?, failure = ?, updated_at = ? WHERE generation = ? AND phase = ?`,
		to, failure, now.UTC().Format(time.RFC3339Nano), generation, from)
	if err != nil {
		return false, err
	}
	moved, err := result.RowsAffected()
	return moved == 1, err
}

func (s *Store) NoteSavedCheckoutFailure(generation, failure string, now time.Time) error {
	return s.updateSavedCheckout(`UPDATE saved_checkouts SET failure = ?, updated_at = ? WHERE generation = ?`,
		failure, now.UTC().Format(time.RFC3339Nano), generation)
}

func (s *Store) ForgetSavedCheckout(generation string) error {
	return s.updateSavedCheckout(`DELETE FROM saved_checkouts WHERE generation = ?`, generation)
}

func (s *Store) SetSavedCheckoutOwner(generation, ownerProfile string, now time.Time) error {
	return s.updateSavedCheckout(`UPDATE saved_checkouts SET owner_profile = ?, updated_at = ? WHERE generation = ?`,
		ownerProfile, now.UTC().Format(time.RFC3339Nano), generation)
}

func (s *Store) updateSavedCheckout(query string, args ...any) error {
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.db == nil {
		return errNoDatabase
	}
	_, err := s.machineSQL().Exec(query, args...)
	return err
}

func (s *Store) SavedCheckoutsFor(mainRepo, path, branch string) ([]SavedCheckout, error) {
	return s.querySavedCheckouts(`WHERE path = ? OR (main_repo = ? AND branch = ?)`, path, mainRepo, branch)
}

func (s *Store) MarkSavedCheckoutRemoved(generation string, now time.Time) ([]string, error) {
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.db == nil {
		return nil, errNoDatabase
	}
	tx, err := s.machineSQL().Begin()
	if err != nil {
		return nil, err
	}
	defer func() { _ = tx.Rollback() }()
	result, err := tx.Exec(`UPDATE saved_checkouts SET phase = ?, failure = '', updated_at = ? WHERE generation = ? AND phase = ?`,
		SavedCheckoutSaved, now.UTC().Format(time.RFC3339Nano), generation, SavedCheckoutSaving)
	if err != nil {
		return nil, err
	}
	if moved, err := result.RowsAffected(); err != nil {
		return nil, err
	} else if moved != 1 {
		return nil, fmt.Errorf("generation %s was not being saved", generation)
	}
	rows, err := tx.Query(`DELETE FROM saved_checkouts WHERE generation <> ?1
		AND (main_repo, path, branch) = (SELECT main_repo, path, branch FROM saved_checkouts WHERE generation = ?1)
		RETURNING ref`, generation)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	var superseded []string
	for rows.Next() {
		var ref string
		if err := rows.Scan(&ref); err != nil {
			return nil, err
		}
		superseded = append(superseded, ref)
	}
	if err := errors.Join(rows.Err(), rows.Close()); err != nil {
		return nil, err
	}
	if _, err := tx.Exec(`UPDATE saved_checkouts SET phase = ?1, failure = '', updated_at = ?2 WHERE phase = ?3
		AND (main_repo, path) = (SELECT main_repo, path FROM saved_checkouts WHERE generation = ?4)`,
		SavedCheckoutSaved, now.UTC().Format(time.RFC3339Nano), SavedCheckoutRestoring, generation); err != nil {
		return nil, err
	}
	return superseded, tx.Commit()
}

func (s *Store) UnsettledSavedCheckouts() ([]SavedCheckout, error) {
	return s.querySavedCheckouts(`WHERE phase IN (?, ?)`, SavedCheckoutSaving, SavedCheckoutRestoring)
}

func (s *Store) querySavedCheckouts(where string, args ...any) ([]SavedCheckout, error) {
	s.mu.RLock()
	defer s.mu.RUnlock()
	if s.db == nil {
		return nil, nil
	}
	rows, err := s.machineSQL().Query(`SELECT `+savedCheckoutColumns+` FROM saved_checkouts `+where+` ORDER BY created_at, generation`, args...)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	var out []SavedCheckout
	for rows.Next() {
		saved, err := scanSavedCheckout(rows.Scan)
		if err != nil {
			return nil, err
		}
		out = append(out, saved)
	}
	return out, rows.Err()
}

func (s *Store) SavedCheckouts(mainRepo string) ([]SavedCheckout, error) {
	if mainRepo == "" {
		return s.querySavedCheckouts(``)
	}
	return s.querySavedCheckouts(`WHERE main_repo = ?`, mainRepo)
}
