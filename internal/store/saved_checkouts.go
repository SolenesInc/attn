package store

import (
	"encoding/json"
	"errors"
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
}

const savedCheckoutColumns = `generation, main_repo, path, branch, phase, ref, git_commit, head, git_dir, ignored, failure, created_at`

var errNoDatabase = errors.New("saved checkouts need the database")

func scanSavedCheckout(scan func(...any) error) (SavedCheckout, error) {
	var saved SavedCheckout
	var ignored, createdAt string
	if err := scan(&saved.Generation, &saved.MainRepo, &saved.Path, &saved.Branch, &saved.Phase, &saved.Ref,
		&saved.Commit, &saved.Head, &saved.GitDir, &ignored, &saved.Failure, &createdAt); err != nil {
		return SavedCheckout{}, err
	}
	if err := json.Unmarshal([]byte(ignored), &saved.Ignored); err != nil {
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
	_, err := s.db.Exec(`INSERT INTO saved_checkouts (generation, main_repo, path, branch, phase, ref, created_at, updated_at)
		VALUES (?, ?, ?, ?, ?, ?, ?, ?)`, saved.Generation, saved.MainRepo, saved.Path, saved.Branch, SavedCheckoutSaving, saved.Ref, at, at)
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

// MoveSavedCheckout changes a generation's phase only from the phase given, so one caller wins.
func (s *Store) MoveSavedCheckout(generation string, from, to SavedCheckoutPhase, failure string, now time.Time) (bool, error) {
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.db == nil {
		return false, errNoDatabase
	}
	result, err := s.db.Exec(`UPDATE saved_checkouts SET phase = ?, failure = ?, updated_at = ? WHERE generation = ? AND phase = ?`,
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

func (s *Store) updateSavedCheckout(query string, args ...any) error {
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.db == nil {
		return errNoDatabase
	}
	_, err := s.db.Exec(query, args...)
	return err
}

// SavedCheckoutsFor lists the generations saved at path or of branch in mainRepo, oldest first.
func (s *Store) SavedCheckoutsFor(mainRepo, path, branch string) ([]SavedCheckout, error) {
	return s.querySavedCheckouts(`WHERE path = ? OR (main_repo = ? AND branch = ?)`, path, mainRepo, branch)
}

// UnsettledSavedCheckouts lists the generations a save or a restore was still moving when it stopped.
func (s *Store) UnsettledSavedCheckouts() ([]SavedCheckout, error) {
	return s.querySavedCheckouts(`WHERE phase IN (?, ?)`, SavedCheckoutSaving, SavedCheckoutRestoring)
}

func (s *Store) querySavedCheckouts(where string, args ...any) ([]SavedCheckout, error) {
	s.mu.RLock()
	defer s.mu.RUnlock()
	if s.db == nil {
		return nil, nil
	}
	rows, err := s.db.Query(`SELECT `+savedCheckoutColumns+` FROM saved_checkouts `+where+` ORDER BY created_at, generation`, args...)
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
