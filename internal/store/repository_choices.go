package store

// RepositoryChoice is what the person chose for one repository on one machine: a pin, a default clone, or both.
type RepositoryChoice struct {
	Identity     string
	Host         string
	Pinned       bool
	DefaultClone string
}

func (s *Store) RepositoryChoices() ([]RepositoryChoice, error) {
	s.mu.RLock()
	defer s.mu.RUnlock()
	rows, err := s.db.Query(`SELECT identity, host, pinned, COALESCE(default_clone, '') FROM repository_choices ORDER BY identity, host`)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	var choices []RepositoryChoice
	for rows.Next() {
		var choice RepositoryChoice
		if err := rows.Scan(&choice.Identity, &choice.Host, &choice.Pinned, &choice.DefaultClone); err != nil {
			return nil, err
		}
		choices = append(choices, choice)
	}
	return choices, rows.Err()
}

// PinRepository pins identity to host, moving any other pin it had; an empty host unpins it.
func (s *Store) PinRepository(identity, host string) error {
	s.mu.Lock()
	defer s.mu.Unlock()
	tx, err := s.db.Begin()
	if err != nil {
		return err
	}
	defer tx.Rollback()
	if _, err := tx.Exec(`UPDATE repository_choices SET pinned = 0 WHERE identity = ?`, identity); err != nil {
		return err
	}
	if host != "" {
		if _, err := tx.Exec(`INSERT INTO repository_choices (identity, host, pinned) VALUES (?, ?, 1)
			ON CONFLICT (identity, host) DO UPDATE SET pinned = 1`, identity, host); err != nil {
			return err
		}
	}
	if err := forgetEmptyRepositoryChoices(tx); err != nil {
		return err
	}
	return tx.Commit()
}

// SetRepositoryDefaultClone makes path the clone of identity a start uses on host; an empty path clears it.
func (s *Store) SetRepositoryDefaultClone(identity, host, path string) error {
	s.mu.Lock()
	defer s.mu.Unlock()
	tx, err := s.db.Begin()
	if err != nil {
		return err
	}
	defer tx.Rollback()
	if _, err := tx.Exec(`INSERT INTO repository_choices (identity, host, default_clone) VALUES (?, ?, NULLIF(?, ''))
		ON CONFLICT (identity, host) DO UPDATE SET default_clone = excluded.default_clone`, identity, host, path); err != nil {
		return err
	}
	if err := forgetEmptyRepositoryChoices(tx); err != nil {
		return err
	}
	return tx.Commit()
}

func forgetEmptyRepositoryChoices(tx execer) error {
	_, err := tx.Exec(`DELETE FROM repository_choices WHERE pinned = 0 AND default_clone IS NULL`)
	return err
}
