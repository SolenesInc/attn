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
)

const (
	HomeBoundCrew       = "crew"
	HomeBoundAutomation = "automation"
)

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

func (s *Store) HomeBoundPaths() ([]HomeBoundPath, error) {
	s.mu.RLock()
	defer s.mu.RUnlock()
	if s.home.db == nil {
		return nil, profiles.Errorf(profiles.CodeUnavailable, "home-bound paths need the SQLite store")
	}
	fields, err := readHomeBoundFields(s.home.db)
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
	return append(crewFields, automationFields...), nil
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
		for _, named := range automationSpecPaths(spec) {
			fields = append(fields, homeBoundField{HomeBoundPath{HomeBoundAutomation, strconv.Itoa(id), name, named.field, named.path, profile}, "automation_definitions", named.jsonPath})
		}
	}
	return fields, rows.Err()
}

type automationSpecPath struct{ field, jsonPath, path string }

func automationSpecPaths(spec automation.DefinitionSpec) []automationSpecPath {
	sources := spec.Location.RepositorySources
	paths := []automationSpecPath{
		{"location.path", "$.location.path", spec.Location.Path},
		{"repository_sources.default.path", "$.location.repository_sources.default.path", sources.Default.Path},
	}
	for _, repo := range slices.Sorted(maps.Keys(sources.Overrides)) {
		paths = append(paths, automationSpecPath{"repository_sources.overrides." + repo + ".path", "$.location.repository_sources.overrides." + strconv.Quote(repo) + ".path", sources.Overrides[repo].Path})
	}
	paths = append(paths, automationSpecPath{"launch.executable", "$.launch.executable", spec.Launch.Executable})
	return slices.DeleteFunc(paths, func(p automationSpecPath) bool { return p.path == "" })
}

func rewriteAutomationVersionPaths(tx *sql.Tx, remaps []PathRemap, sourceHome string) error {
	rows, err := tx.Query(`SELECT definition_id, revision, spec_json FROM automation_definition_versions`)
	if err != nil {
		return err
	}
	defer rows.Close()
	type rewrite struct {
		definitionID, revision int
		jsonPath, moved        string
	}
	var rewrites []rewrite
	for rows.Next() {
		var (
			at   rewrite
			body string
			spec automation.DefinitionSpec
		)
		if err := rows.Scan(&at.definitionID, &at.revision, &body); err != nil {
			return err
		}
		if err := json.Unmarshal([]byte(body), &spec); err != nil {
			return fmt.Errorf("automation %d version %d: %w", at.definitionID, at.revision, err)
		}
		for _, named := range automationSpecPaths(spec) {
			if moved, ok := FollowNotebook(ExpandFromHome(named.path, sourceHome), remaps); ok {
				rewrites = append(rewrites, rewrite{at.definitionID, at.revision, named.jsonPath, moved})
			}
		}
	}
	if err := rows.Err(); err != nil {
		return err
	}
	for _, r := range rewrites {
		if _, err := tx.Exec(`UPDATE automation_definition_versions SET spec_json = json_set(spec_json, ?, ?) WHERE definition_id = ? AND revision = ?`, r.jsonPath, r.moved, r.definitionID, r.revision); err != nil {
			return fmt.Errorf("automation %d version %d: %w", r.definitionID, r.revision, err)
		}
	}
	return nil
}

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
		}
		if err != nil {
			return fmt.Errorf("%s %s %s: %w", field.Record, field.Name, field.Field, err)
		}
	}
	return rewriteAutomationVersionPaths(tx, remaps, sourceHome)
}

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
