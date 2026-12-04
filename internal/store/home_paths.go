package store

import (
	"database/sql"
	"encoding/json"
	"fmt"
	"maps"
	"path/filepath"
	"slices"
	"strconv"
	"strings"

	"github.com/victorarias/attn/internal/automation"
	"github.com/victorarias/attn/internal/crew"
	"github.com/victorarias/attn/internal/profiles"
	"github.com/victorarias/attn/internal/setting"
)

const (
	HomeBoundCrew       = "crew"
	HomeBoundAutomation = "automation"
	HomeBoundSetting    = "setting"
)

// HomeBoundPath is a path in the home's own records that means "on the home's machine".
type HomeBoundPath struct {
	Record  string
	ID      string
	Name    string
	Field   string
	Path    string
	Profile string
}

type homeBoundField struct {
	HomeBoundPath
	table    string
	jsonPath string
}

// HomeBoundPaths lists every home-bound path the home's records hold, as stored.
func (s *Store) HomeBoundPaths() ([]HomeBoundPath, error) {
	s.mu.RLock()
	defer s.mu.RUnlock()
	if s.db == nil {
		return nil, profiles.Errorf(profiles.CodeUnavailable, "home-bound paths need the SQLite store")
	}
	fields, err := readHomeBoundFields(s.db)
	if err != nil {
		return nil, err
	}
	paths := make([]HomeBoundPath, len(fields))
	for i, field := range fields {
		paths[i] = field.HomeBoundPath
	}
	return paths, nil
}

type homeBoundReader interface {
	rowQuerier
	rowsQuerier
}

func readHomeBoundFields(q homeBoundReader) ([]homeBoundField, error) {
	crewFields, err := readCrewHomeBoundFields(q)
	if err != nil {
		return nil, err
	}
	automationFields, err := readAutomationHomeBoundFields(q)
	if err != nil {
		return nil, err
	}
	settingFields, err := readSettingHomeBoundFields(q)
	if err != nil {
		return nil, err
	}
	return append(append(crewFields, automationFields...), settingFields...), nil
}

func readCrewHomeBoundFields(q homeBoundReader) ([]homeBoundField, error) {
	_, table, found, err := readCollection(q, crew.Namespace, crew.CollectionMembers)
	if err != nil || !found {
		return nil, err
	}
	rows, err := q.Query(`SELECT d.id, d.body, COALESCE(m.name, ''), COALESCE(m.profile_id, '') FROM ` + table + ` d LEFT JOIN crew_members m ON m.member_key = d.id ORDER BY d.id`)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	var fields []homeBoundField
	for rows.Next() {
		var id, body, name, profile string
		if err := rows.Scan(&id, &body, &name, &profile); err != nil {
			return nil, err
		}
		member, err := crew.Decode([]byte(body))
		if err != nil {
			return nil, fmt.Errorf("crew member %s: %w", id, err)
		}
		if name == "" {
			name = crew.NameFromKey(id)
		}
		add := func(field, path string) {
			if path != "" {
				fields = append(fields, homeBoundField{HomeBoundPath{HomeBoundCrew, id, name, field, path, profile}, table, "$." + field})
			}
		}
		add("home_dir", member.Home)
		add("cwd", member.CWD)
		for i, dir := range member.AwarenessDirs {
			add("awareness_dirs["+strconv.Itoa(i)+"]", dir)
		}
	}
	return fields, rows.Err()
}

func readAutomationHomeBoundFields(q homeBoundReader) ([]homeBoundField, error) {
	rows, err := q.Query(`SELECT id, name, spec_json, profile_id FROM automation_definitions WHERE deleted_at = '' ORDER BY id`)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	var fields []homeBoundField
	for rows.Next() {
		var (
			id                  int
			name, body, profile string
			spec                automation.DefinitionSpec
		)
		if err := rows.Scan(&id, &name, &body, &profile); err != nil {
			return nil, err
		}
		if err := json.Unmarshal([]byte(body), &spec); err != nil {
			return nil, fmt.Errorf("automation %d: %w", id, err)
		}
		add := func(field, jsonPath, path string) {
			if path != "" {
				fields = append(fields, homeBoundField{HomeBoundPath{HomeBoundAutomation, strconv.Itoa(id), name, field, path, profile}, "automation_definitions", jsonPath})
			}
		}
		sources := spec.Location.RepositorySources
		add("location.path", "$.location.path", spec.Location.Path)
		add("repository_sources.default.path", "$.location.repository_sources.default.path", sources.Default.Path)
		for _, repo := range slices.Sorted(maps.Keys(sources.Overrides)) {
			add("repository_sources.overrides."+repo+".path", "$.location.repository_sources.overrides."+strconv.Quote(repo)+".path", sources.Overrides[repo].Path)
		}
		add("launch.executable", "$.launch.executable", spec.Launch.Executable)
	}
	return fields, rows.Err()
}

func readSettingHomeBoundFields(q homeBoundReader) ([]homeBoundField, error) {
	key := setting.ProjectsDirectory.Key
	var value string
	err := q.QueryRow(`SELECT COALESCE(value, '') FROM settings WHERE key = ? AND copied_from = ''`, key).Scan(&value)
	if err == sql.ErrNoRows || value == "" {
		return nil, nil
	}
	if err != nil {
		return nil, err
	}
	return []homeBoundField{{HomeBoundPath{HomeBoundSetting, key, key, key, value, ""}, "settings", ""}}, nil
}

// rewriteHomeBoundPaths moves each home-bound path inside a Notebook folder the remaps name into the target's copy
// of that folder. A path already in a copy lies in no remap's From, so a second run changes nothing.
func rewriteHomeBoundPaths(tx *sql.Tx, remaps []PathRemap, sourceHome string) error {
	if len(remaps) == 0 {
		return nil
	}
	fields, err := readHomeBoundFields(tx)
	if err != nil {
		return err
	}
	for _, field := range fields {
		moved, ok := FollowNotebook(ExpandFromHome(field.Path, sourceHome), remaps)
		if !ok {
			continue
		}
		switch field.Record {
		case HomeBoundCrew:
			_, err = tx.Exec(`UPDATE `+field.table+` SET body = json_set(body, ?, ?) WHERE id = ?`, field.jsonPath, moved, field.ID)
		case HomeBoundAutomation:
			_, err = tx.Exec(`UPDATE automation_definitions SET spec_json = json_set(spec_json, ?, ?) WHERE id = ?`, field.jsonPath, moved, field.ID)
		case HomeBoundSetting:
			_, err = tx.Exec(`UPDATE settings SET value = ? WHERE key = ? AND copied_from = ''`, moved, field.ID)
		}
		if err != nil {
			return fmt.Errorf("%s %s %s: %w", field.Record, field.Name, field.Field, err)
		}
	}
	return nil
}

// ExpandFromHome expands a leading ~/ (or bare ~) against homeDir, leaving other paths unchanged.
func ExpandFromHome(path, homeDir string) string {
	if homeDir == "" {
		return path
	}
	if path == "~" {
		return homeDir
	}
	if rest, ok := strings.CutPrefix(path, "~/"); ok {
		return filepath.Join(homeDir, rest)
	}
	return path
}

// FollowNotebook is path inside the target's copy of the Notebook folder that holds it, when a remap names one.
func FollowNotebook(path string, remaps []PathRemap) (string, bool) {
	for _, remap := range remaps {
		rel, err := filepath.Rel(remap.From, path)
		if err != nil || !filepath.IsAbs(path) || rel == ".." || strings.HasPrefix(rel, ".."+string(filepath.Separator)) {
			continue
		}
		return filepath.Join(remap.To, rel), true
	}
	return "", false
}
