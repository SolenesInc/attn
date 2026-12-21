package store

import (
	"database/sql"
	"errors"
	"fmt"
	"path"
	"strings"
	"time"
)

var ErrViewExists = errors.New("the profile already keeps a view of that name")

var ErrStaleView = errors.New("the view has a newer version")

type KeptView struct {
	ProfileID       string
	Name            string
	Version         int
	MachineID       string
	Folder          string
	FolderVersion   int
	OverridesPlugin string
	Follows         string
}

const viewFileName = "view.md"

func (v KeptView) ViewFile() string { return path.Join(v.Folder, viewFileName) }

type ViewVersion struct {
	Version      int
	Note         string
	RestoredFrom int
	SavedAt      time.Time
	SavedBy      string
}

func (s *Store) KeepView(profileID, name, machineID string, version ViewVersion, files map[string][]byte) error {
	s.mu.Lock()
	defer s.mu.Unlock()
	tx, err := s.home.db.Begin()
	if err != nil {
		return err
	}
	defer tx.Rollback()
	result, err := tx.Exec(`INSERT INTO views (profile_id, name, version, machine_id) VALUES (?, ?, 1, ?) ON CONFLICT DO NOTHING`, profileID, name, machineID)
	if err != nil {
		return err
	}
	if inserted, err := result.RowsAffected(); err != nil {
		return err
	} else if inserted == 0 {
		return ErrViewExists
	}
	version.Version = 1
	if err := insertViewVersion(tx, profileID, name, version, files); err != nil {
		return err
	}
	return tx.Commit()
}

func (s *Store) OverrideView(profileID, name, machineID, plugin string, shipped ViewVersion, shippedFiles map[string][]byte, edited ViewVersion, editedFiles map[string][]byte) error {
	s.mu.Lock()
	defer s.mu.Unlock()
	tx, err := s.home.db.Begin()
	if err != nil {
		return err
	}
	defer tx.Rollback()
	result, err := tx.Exec(`INSERT INTO views (profile_id, name, version, machine_id, overrides_plugin) VALUES (?, ?, 2, ?, ?) ON CONFLICT DO NOTHING`, profileID, name, machineID, plugin)
	if err != nil {
		return err
	}
	if inserted, err := result.RowsAffected(); err != nil {
		return err
	} else if inserted == 0 {
		return ErrViewExists
	}
	shipped.Version, edited.Version = 1, 2
	if err := insertViewVersion(tx, profileID, name, shipped, shippedFiles); err != nil {
		return err
	}
	if err := insertViewVersion(tx, profileID, name, edited, editedFiles); err != nil {
		return err
	}
	return tx.Commit()
}

func (s *Store) SaveViewVersion(profileID, name string, after int, machineID string, version ViewVersion, files map[string][]byte) (int, error) {
	return s.saveViewVersion(profileID, name, after, "", machineID, version, files)
}

func (s *Store) SaveFollowedViewVersion(profileID, name string, after int, folder, machineID string, version ViewVersion, files map[string][]byte) (int, error) {
	return s.saveViewVersion(profileID, name, after, folder, machineID, version, files)
}

func (s *Store) saveViewVersion(profileID, name string, after int, expectedFollows, machineID string, version ViewVersion, files map[string][]byte) (int, error) {
	s.mu.Lock()
	defer s.mu.Unlock()
	tx, err := s.home.db.Begin()
	if err != nil {
		return 0, err
	}
	defer tx.Rollback()
	var (
		result sql.Result
		query  string
		args   []any
	)
	if expectedFollows != "" {
		query = `UPDATE views SET version = version + 1, machine_id = ?1,
			folder = CASE WHEN machine_id = ?1 THEN folder ELSE '' END, folder_version = CASE WHEN machine_id = ?1 THEN folder_version ELSE 0 END
			WHERE profile_id = ?2 AND name = ?3 AND version = ?4 AND follows = ?5`
		args = []any{machineID, profileID, name, after, expectedFollows}
	} else {
		query = `UPDATE views SET version = version + 1, machine_id = ?1,
			folder = CASE WHEN machine_id = ?1 THEN folder ELSE '' END, folder_version = CASE WHEN machine_id = ?1 THEN folder_version ELSE 0 END
			WHERE profile_id = ?2 AND name = ?3 AND version = ?4`
		args = []any{machineID, profileID, name, after}
	}
	result, err = tx.Exec(query, args...)
	if err != nil {
		return 0, err
	}
	if updated, err := result.RowsAffected(); err != nil {
		return 0, err
	} else if updated == 0 {
		return 0, ErrStaleView
	}
	version.Version = after + 1
	if err := insertViewVersion(tx, profileID, name, version, files); err != nil {
		return 0, err
	}
	return version.Version, tx.Commit()
}

func insertViewVersion(tx *sql.Tx, profileID, name string, version ViewVersion, files map[string][]byte) error {
	if _, err := tx.Exec(`INSERT INTO view_versions (profile_id, name, version, note, restored_from, saved_at, saved_by) VALUES (?, ?, ?, ?, ?, ?, ?)`,
		profileID, name, version.Version, version.Note, version.RestoredFrom, formatStoredTime(version.SavedAt), version.SavedBy); err != nil {
		return err
	}
	for file, content := range files {
		if _, err := tx.Exec(`INSERT INTO view_files (profile_id, name, version, file, content) VALUES (?, ?, ?, ?, ?)`, profileID, name, version.Version, file, content); err != nil {
			return err
		}
	}
	return nil
}

func (s *Store) KeptView(profileID, name string) (KeptView, bool, error) {
	s.mu.RLock()
	defer s.mu.RUnlock()
	view := KeptView{ProfileID: profileID, Name: name}
	err := s.home.db.QueryRow(`SELECT version, machine_id, folder, folder_version, overrides_plugin, follows FROM views WHERE profile_id = ? AND name = ?`, profileID, name).
		Scan(&view.Version, &view.MachineID, &view.Folder, &view.FolderVersion, &view.OverridesPlugin, &view.Follows)
	if errors.Is(err, sql.ErrNoRows) {
		return view, false, nil
	}
	return view, err == nil, err
}

func (s *Store) KeptViewAt(folder string, machineIDs ...string) (KeptView, bool, error) {
	s.mu.RLock()
	defer s.mu.RUnlock()
	view := KeptView{Folder: folder}
	args := []any{folder}
	for _, id := range machineIDs {
		args = append(args, id)
	}
	err := s.home.db.QueryRow(`SELECT profile_id, name, version, machine_id, folder_version, overrides_plugin, follows FROM views WHERE folder = ? AND folder != '' AND machine_id IN (?`+strings.Repeat(", ?", len(machineIDs)-1)+`)`, args...).
		Scan(&view.ProfileID, &view.Name, &view.Version, &view.MachineID, &view.FolderVersion, &view.OverridesPlugin, &view.Follows)
	if errors.Is(err, sql.ErrNoRows) {
		return view, false, nil
	}
	return view, err == nil, err
}

func (s *Store) KeptViews(profileID string) ([]KeptView, error) {
	s.mu.RLock()
	defer s.mu.RUnlock()
	return s.keptViews(`WHERE views.profile_id = ? ORDER BY views.name`, profileID)
}

func (s *Store) FollowedViews() ([]KeptView, error) {
	s.mu.RLock()
	defer s.mu.RUnlock()
	return s.keptViews(`JOIN profiles p ON p.id = views.profile_id WHERE p.deleted_at = '' AND views.follows != '' ORDER BY views.profile_id, views.name`)
}

func (s *Store) keptViews(clause string, args ...any) ([]KeptView, error) {
	rows, err := s.home.db.Query(`SELECT views.profile_id, views.name, views.version, views.machine_id, views.folder, views.folder_version, views.overrides_plugin, views.follows FROM views `+clause, args...)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	var views []KeptView
	for rows.Next() {
		var view KeptView
		if err := rows.Scan(&view.ProfileID, &view.Name, &view.Version, &view.MachineID, &view.Folder, &view.FolderVersion, &view.OverridesPlugin, &view.Follows); err != nil {
			return nil, err
		}
		views = append(views, view)
	}
	return views, rows.Err()
}

func (s *Store) SetViewFollows(profileID, name, folder string) error {
	s.mu.Lock()
	defer s.mu.Unlock()
	_, err := s.home.db.Exec(`UPDATE views SET follows = ? WHERE profile_id = ? AND name = ?`, folder, profileID, name)
	return err
}

func (s *Store) RenameView(profileID, from, to string) error {
	s.mu.Lock()
	defer s.mu.Unlock()
	tx, err := s.home.db.Begin()
	if err != nil {
		return err
	}
	defer tx.Rollback()
	var taken int
	if err := tx.QueryRow(`SELECT COUNT(*) FROM views WHERE profile_id = ? AND name = ?`, profileID, to).Scan(&taken); err != nil {
		return err
	}
	if taken > 0 {
		return ErrViewExists
	}
	for _, statement := range []string{
		`UPDATE views SET name = ?3, folder_version = 0 WHERE profile_id = ?1 AND name = ?2`,
		`UPDATE view_versions SET name = ?3 WHERE profile_id = ?1 AND name = ?2`,
		`UPDATE view_files SET name = ?3 WHERE profile_id = ?1 AND name = ?2`,
	} {
		if _, err := tx.Exec(statement, profileID, from, to); err != nil {
			return err
		}
	}
	return tx.Commit()
}

func (s *Store) ViewVersions(profileID, name string) ([]ViewVersion, error) {
	s.mu.RLock()
	defer s.mu.RUnlock()
	rows, err := s.home.db.Query(`SELECT version, note, restored_from, saved_at, saved_by FROM view_versions WHERE profile_id = ? AND name = ? ORDER BY version`, profileID, name)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	var versions []ViewVersion
	for rows.Next() {
		var version ViewVersion
		var savedAt string
		if err := rows.Scan(&version.Version, &version.Note, &version.RestoredFrom, &savedAt, &version.SavedBy); err != nil {
			return nil, err
		}
		version.SavedAt = parseStoredTime(savedAt)
		versions = append(versions, version)
	}
	return versions, rows.Err()
}

func (s *Store) ViewFile(profileID, name string, version int, file string) ([]byte, error) {
	s.mu.RLock()
	defer s.mu.RUnlock()
	var content []byte
	err := s.home.db.QueryRow(`SELECT content FROM view_files WHERE profile_id = ? AND name = ? AND version = ? AND file = ?`, profileID, name, version, file).Scan(&content)
	if errors.Is(err, sql.ErrNoRows) {
		return nil, fmt.Errorf("the view %s has no %s in version %d", name, file, version)
	}
	return content, err
}

func (s *Store) ViewFiles(profileID, name string, version int) (map[string][]byte, error) {
	s.mu.RLock()
	defer s.mu.RUnlock()
	rows, err := s.home.db.Query(`SELECT file, content FROM view_files WHERE profile_id = ? AND name = ? AND version = ?`, profileID, name, version)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	files := map[string][]byte{}
	for rows.Next() {
		var file string
		var content []byte
		if err := rows.Scan(&file, &content); err != nil {
			return nil, err
		}
		files[file] = content
	}
	if err := rows.Err(); err != nil {
		return nil, err
	}
	if len(files) == 0 {
		return nil, fmt.Errorf("the view %s has no version %d", name, version)
	}
	return files, nil
}

func (s *Store) SetViewFolder(profileID, name, host, folder string, version int) error {
	s.mu.Lock()
	defer s.mu.Unlock()
	tx, err := s.home.db.Begin()
	if err != nil {
		return err
	}
	defer tx.Rollback()
	var was string
	if err := tx.QueryRow(`SELECT folder FROM views WHERE profile_id = ? AND name = ?`, profileID, name).Scan(&was); err != nil {
		return err
	}
	if _, err := tx.Exec(`UPDATE views SET folder = ?, folder_version = ? WHERE profile_id = ? AND name = ?`, folder, version, profileID, name); err != nil {
		return err
	}
	if was != "" && was != folder {
		from, to := path.Join(was, viewFileName), path.Join(folder, viewFileName)
		for _, statement := range []string{
			`UPDATE view_drafts SET path = ?4 WHERE profile_id = ?1 AND host = ?2 AND path = ?3`,
			`UPDATE view_sends SET path = ?4 WHERE profile_id = ?1 AND host = ?2 AND path = ?3`,
			`UPDATE view_started SET view = ?4 WHERE profile_id = ?1 AND machine_id = ?2 AND view = ?3`,
			`UPDATE attachments SET owner_id = ?1 || ':' || ?2 || ':' || ?4 WHERE profile_id = ?1 AND owner_kind = 'view' AND owner_id = ?1 || ':' || ?2 || ':' || ?3`,
		} {
			if _, err := tx.Exec(statement, profileID, host, from, to); err != nil {
				return err
			}
		}
	}
	return tx.Commit()
}

func (s *Store) DeleteView(view KeptView, host string) error {
	s.mu.Lock()
	defer s.mu.Unlock()
	tx, err := s.home.db.Begin()
	if err != nil {
		return err
	}
	defer tx.Rollback()
	file := view.ViewFile()
	for _, statement := range []struct {
		sql  string
		args []any
	}{
		{`DELETE FROM view_files WHERE profile_id = ? AND name = ?`, []any{view.ProfileID, view.Name}},
		{`DELETE FROM view_versions WHERE profile_id = ? AND name = ?`, []any{view.ProfileID, view.Name}},
		{`DELETE FROM views WHERE profile_id = ? AND name = ?`, []any{view.ProfileID, view.Name}},
		{`DELETE FROM view_started WHERE profile_id = ? AND view = ? AND machine_id = ?`, []any{view.ProfileID, file, host}},
		{`DELETE FROM view_drafts WHERE profile_id = ? AND host = ? AND path = ?`, []any{view.ProfileID, host, file}},
		{`DELETE FROM view_sends WHERE profile_id = ? AND host = ? AND path = ?`, []any{view.ProfileID, host, file}},
	} {
		if _, err := tx.Exec(statement.sql, statement.args...); err != nil {
			return err
		}
	}
	return tx.Commit()
}
