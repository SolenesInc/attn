package store

import (
	"cmp"
	"database/sql"
	"errors"
	"fmt"
	"time"
)

type UpdateRun struct {
	ID          string
	TargetBuild string
	InstallKind string
	Phase       string
	Outcome     string
	LogPath     string
	CreatedAt   time.Time
	FinishedAt  time.Time
	Requesters  []string
	Outposts    []UpdateRunOutpost
}

const (
	UpdateOutpostStaging = "staging"
)

const (
	UpdateRoleOutpost = "outpost"
)

type UpdateRunOutpost struct {
	ID     string
	Name   string
	Role   string
	State  string
	Detail string
	Build  string
	Reason string
	Action string
}

func (r UpdateRun) Open() bool { return r.FinishedAt.IsZero() }

func (s *Store) CreateUpdateRun(id, installKind, phase, logPath string, now time.Time) (UpdateRun, error) {
	run := UpdateRun{ID: id, InstallKind: installKind, Phase: phase, LogPath: logPath, CreatedAt: now.UTC()}
	if _, err := s.home.db.Exec(
		`INSERT INTO update_runs (id, install_kind, phase, log_path, created_at) VALUES (?, ?, ?, ?, ?)`,
		run.ID, run.InstallKind, run.Phase, run.LogPath, run.CreatedAt.Format(sortableTimeFormat),
	); err != nil {
		return UpdateRun{}, fmt.Errorf("store: create update run: %w", err)
	}
	return run, nil
}

func (s *Store) SetUpdateRunTarget(id, target string) error {
	_, err := s.home.db.Exec(`UPDATE update_runs SET target_build = ? WHERE id = ?`, target, id)
	return err
}

func (s *Store) LatestUpdateRun() (*UpdateRun, error) {
	var run UpdateRun
	var created, finished string
	err := s.home.db.QueryRow(
		`SELECT id, target_build, install_kind, phase, outcome, log_path, created_at, finished_at
		 FROM update_runs ORDER BY created_at DESC, id DESC LIMIT 1`,
	).Scan(&run.ID, &run.TargetBuild, &run.InstallKind, &run.Phase, &run.Outcome, &run.LogPath, &created, &finished)
	if errors.Is(err, sql.ErrNoRows) {
		return nil, nil
	}
	if err != nil {
		return nil, fmt.Errorf("store: latest update run: %w", err)
	}
	run.CreatedAt = parseUpdateRunTime(created)
	run.FinishedAt = parseUpdateRunTime(finished)
	if run.Requesters, err = s.updateRunRequesters(run.ID); err != nil {
		return nil, err
	}
	if run.Outposts, err = s.updateRunOutposts(run.ID); err != nil {
		return nil, err
	}
	return &run, nil
}

func (s *Store) SetUpdateRunOutpost(runID string, outpost UpdateRunOutpost) error {
	_, err := s.home.db.Exec(
		`INSERT INTO update_run_outposts (run_id, outpost_id, name, role, state, detail, build, reason, action) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)
		 ON CONFLICT (run_id, outpost_id) DO UPDATE SET name = excluded.name, role = excluded.role, state = excluded.state, detail = excluded.detail, build = excluded.build, reason = excluded.reason, action = excluded.action`,
		runID, outpost.ID, outpost.Name, cmp.Or(outpost.Role, UpdateRoleOutpost), outpost.State, outpost.Detail, outpost.Build, outpost.Reason, outpost.Action,
	)
	if err != nil {
		return fmt.Errorf("store: set update run outpost: %w", err)
	}
	return nil
}

func (s *Store) updateRunOutposts(runID string) ([]UpdateRunOutpost, error) {
	rows, err := s.home.db.Query(`SELECT outpost_id, name, role, state, detail, build, reason, action FROM update_run_outposts WHERE run_id = ?
		 ORDER BY CASE role WHEN 'home' THEN 0 WHEN 'app_machine' THEN 1 ELSE 2 END, name, outpost_id`, runID)
	if err != nil {
		return nil, fmt.Errorf("store: update run outposts: %w", err)
	}
	defer rows.Close()
	var outposts []UpdateRunOutpost
	for rows.Next() {
		var outpost UpdateRunOutpost
		if err := rows.Scan(&outpost.ID, &outpost.Name, &outpost.Role, &outpost.State, &outpost.Detail, &outpost.Build, &outpost.Reason, &outpost.Action); err != nil {
			return nil, err
		}
		outposts = append(outposts, outpost)
	}
	return outposts, rows.Err()
}

func parseUpdateRunTime(value string) time.Time {
	parsed, err := time.Parse(sortableTimeFormat, value)
	if err != nil {
		return time.Time{}
	}
	return parsed
}

func (s *Store) updateRunRequesters(runID string) ([]string, error) {
	rows, err := s.home.db.Query(
		`SELECT DISTINCT requester FROM update_requests WHERE run_id = ? AND requester != '' ORDER BY requester`, runID)
	if err != nil {
		return nil, fmt.Errorf("store: update run requesters: %w", err)
	}
	defer rows.Close()
	var requesters []string
	for rows.Next() {
		var requester string
		if err := rows.Scan(&requester); err != nil {
			return nil, err
		}
		requesters = append(requesters, requester)
	}
	return requesters, rows.Err()
}
