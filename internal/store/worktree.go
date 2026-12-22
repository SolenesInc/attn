package store

import (
	"database/sql"
	"encoding/json"
	"log"
	"time"

	"github.com/google/uuid"
)

type WorktreeOrigin string

const (
	WorktreeOriginUnknown WorktreeOrigin = ""
	WorktreeOriginAttn    WorktreeOrigin = "attn"
	WorktreeOriginGit     WorktreeOrigin = "git"
)

type WorktreeSweepStatus string

const (
	WorktreeSweepUnknown         WorktreeSweepStatus = ""
	WorktreeSweepScheduled       WorktreeSweepStatus = "scheduled"
	WorktreeSweepPinned          WorktreeSweepStatus = "pinned"
	WorktreeSweepKeptDirty       WorktreeSweepStatus = "kept_dirty"
	WorktreeSweepKeptUnmerged    WorktreeSweepStatus = "kept_unmerged"
	WorktreeSweepKeptUnpushed    WorktreeSweepStatus = "kept_unpushed"
	WorktreeSweepKeptDetached    WorktreeSweepStatus = "kept_detached"
	WorktreeSweepKeptLiveSession WorktreeSweepStatus = "kept_live_session"
	WorktreeSweepKeptOpenSeed    WorktreeSweepStatus = "kept_open_seed"
	WorktreeSweepKeptStale       WorktreeSweepStatus = "kept_stale"
	WorktreeSweepKeptUnsaveable  WorktreeSweepStatus = "kept_unsaveable"
	WorktreeSweepKeptInUse       WorktreeSweepStatus = "kept_in_use"
	WorktreeSweepKeptOutsideAttn WorktreeSweepStatus = "kept_outside_attn"
	WorktreeSweepRemoved         WorktreeSweepStatus = "removed"
)

type MergedSignal string

const (
	MergedSignalNone        MergedSignal = ""
	MergedSignalPullRequest MergedSignal = "pull_request"
	MergedSignalAncestor    MergedSignal = "ancestor"
	MergedSignalTree        MergedSignal = "tree"
	MergedSignalPatch       MergedSignal = "patch"
)

type Worktree struct {
	Path      string         `json:"path"`
	Branch    string         `json:"branch"`
	MainRepo  string         `json:"main_repo"`
	CreatedAt time.Time      `json:"created_at"`
	Origin    WorktreeOrigin `json:"origin"`
	PinnedAt  string         `json:"pinned_at,omitempty"`

	ObservedAt     string       `json:"observed_at,omitempty"`
	HeadSHA        string       `json:"head_sha,omitempty"`
	Detached       bool         `json:"detached,omitempty"`
	Dirty          bool         `json:"dirty,omitempty"`
	DirtyFiles     int          `json:"dirty_files,omitempty"`
	Stashes        int          `json:"stashes,omitempty"`
	Unpushed       int          `json:"unpushed,omitempty"`
	MergedSignal   MergedSignal `json:"merged_signal,omitempty"`
	Prunable       bool         `json:"prunable,omitempty"`
	LastActivityAt string       `json:"last_activity_at,omitempty"`
	RefreshError   string       `json:"refresh_error,omitempty"`

	SweepStatus WorktreeSweepStatus `json:"sweep_status,omitempty"`
	SweepReason string              `json:"sweep_reason,omitempty"`
	SweepAt     string              `json:"sweep_at,omitempty"`

	Setup WorktreeSetup `json:"-"`
}

type WorktreeSetup struct {
	Known   bool
	Plugins []string
}

func (s WorktreeSetup) column() any {
	if !s.Known {
		return nil
	}
	plugins, _ := json.Marshal(append([]string{}, s.Plugins...))
	return string(plugins)
}

func scanWorktreeSetup(column sql.NullString) (WorktreeSetup, error) {
	if !column.Valid {
		return WorktreeSetup{}, nil
	}
	setup := WorktreeSetup{Known: true}
	return setup, json.Unmarshal([]byte(column.String), &setup.Plugins)
}

func (w *Worktree) Pinned() bool { return w != nil && w.PinnedAt != "" }

type WorktreeObservation struct {
	Branch         string
	HeadSHA        string
	Detached       bool
	Dirty          bool
	DirtyFiles     int
	Stashes        int
	Unpushed       int
	MergedSignal   MergedSignal
	Prunable       bool
	LastActivityAt time.Time
	Error          string
}

const worktreeColumns = `path, branch, main_repo, created_at, origin, pinned_at,
	observed_at, head_sha, detached, dirty, dirty_files, stashes, unpushed, merged_signal,
	prunable, last_activity_at, sweep_status, sweep_reason, sweep_at, refresh_error, setup_plugins`

func (m *MachineStore) AddWorktree(wt *Worktree) bool {
	m.mu.Lock()
	defer m.mu.Unlock()

	db := m.sql()
	if db == nil {
		return false
	}

	tx, err := db.Begin()
	if err != nil {
		log.Printf("[store] add worktree %s: %v", wt.Path, err)
		return false
	}
	defer tx.Rollback()
	if _, err := tx.Exec(`
		INSERT INTO worktrees (path, branch, main_repo, created_at, origin, pinned_at, setup_plugins)
		VALUES (?, ?, ?, ?, ?, CASE WHEN ? = ? THEN COALESCE((SELECT pinned_at FROM forgotten_worktree_pins WHERE path = ?), '') ELSE '' END, ?)
		ON CONFLICT(path) DO UPDATE SET
			branch = excluded.branch,
			main_repo = excluded.main_repo,
			setup_plugins = COALESCE(excluded.setup_plugins, worktrees.setup_plugins)`,
		wt.Path, wt.Branch, wt.MainRepo, wt.CreatedAt.Format(time.RFC3339), string(wt.Origin),
		string(wt.Origin), string(WorktreeOriginGit), wt.Path, wt.Setup.column(),
	); err != nil {
		log.Printf("[store] add worktree %s: %v", wt.Path, err)
		return false
	}
	if _, err := tx.Exec(`DELETE FROM forgotten_worktree_pins WHERE path = ?`, wt.Path); err != nil {
		log.Printf("[store] add worktree %s: %v", wt.Path, err)
		return false
	}
	if err := tx.Commit(); err != nil {
		log.Printf("[store] add worktree %s: %v", wt.Path, err)
		return false
	}
	return true
}

func (s *Store) AddWorktree(wt *Worktree, facts ...BusEvent) bool {
	if !s.machine.AddWorktree(wt) {
		return false
	}
	if len(facts) > 0 {
		s.mu.Lock()
		err := s.home.appendBusEvents(facts)
		s.mu.Unlock()
		if err != nil {
			log.Printf("[store] add worktree %s facts: %v", wt.Path, err)
		}
	}
	return true
}

func (m *MachineStore) GetWorktree(path string) *Worktree {
	m.mu.RLock()
	defer m.mu.RUnlock()

	db := m.sql()
	if db == nil {
		return nil
	}

	row := db.QueryRow(`SELECT `+worktreeColumns+` FROM worktrees WHERE path = ?`, path)
	wt, err := scanWorktree(row)
	if err != nil {
		return nil
	}
	return wt
}

func (s *Store) GetWorktree(path string) *Worktree {
	return s.machine.GetWorktree(path)
}

func (m *MachineStore) RemoveWorktree(path string) bool {
	m.mu.Lock()
	defer m.mu.Unlock()

	db := m.sql()
	if db == nil {
		return false
	}

	if _, err := db.Exec("DELETE FROM worktrees WHERE path = ?", path); err != nil {
		log.Printf("[store] remove worktree %s: %v", path, err)
		return false
	}
	return true
}

func (s *Store) RemoveWorktree(path string, facts ...BusEvent) bool {
	if !s.machine.RemoveWorktree(path) {
		return false
	}
	if len(facts) > 0 {
		s.mu.Lock()
		err := s.home.appendBusEvents(facts)
		s.mu.Unlock()
		if err != nil {
			log.Printf("[store] remove worktree %s facts: %v", path, err)
		}
	}
	return true
}

func (m *MachineStore) ListWorktreesByRepo(mainRepo string) []*Worktree {
	return m.queryWorktrees(`SELECT `+worktreeColumns+` FROM worktrees WHERE main_repo = ? ORDER BY path`, mainRepo)
}

func (s *Store) ListWorktreesByRepo(mainRepo string) []*Worktree {
	return s.machine.ListWorktreesByRepo(mainRepo)
}

func (m *MachineStore) ListWorktrees() []*Worktree {
	return m.queryWorktrees(`SELECT ` + worktreeColumns + ` FROM worktrees ORDER BY main_repo, path`)
}

func (s *Store) ListWorktrees() []*Worktree {
	return s.machine.ListWorktrees()
}

func (m *MachineStore) MonitorWorktreeRepository(mainRepo string) {
	m.mu.Lock()
	defer m.mu.Unlock()

	if m.sql() == nil {
		return
	}

	m.execLog(`INSERT INTO monitored_worktree_repositories (main_repo) VALUES (?) ON CONFLICT DO NOTHING`, mainRepo)
}

func (s *Store) MonitorWorktreeRepository(mainRepo string) {
	s.machine.MonitorWorktreeRepository(mainRepo)
}

func (m *MachineStore) ForgetWorktreeRepository(mainRepo string) {
	m.mu.Lock()
	defer m.mu.Unlock()

	db := m.sql()
	if db == nil {
		return
	}

	tx, err := db.Begin()
	if err != nil {
		log.Printf("[store] forget worktree repository %s: %v", mainRepo, err)
		return
	}
	defer tx.Rollback()
	for _, statement := range []string{
		`INSERT INTO forgotten_worktree_pins (path, main_repo, pinned_at)
			SELECT path, main_repo, pinned_at FROM worktrees WHERE main_repo = ? AND pinned_at != ''
			ON CONFLICT(path) DO UPDATE SET main_repo = excluded.main_repo, pinned_at = excluded.pinned_at`,
		`DELETE FROM worktrees WHERE main_repo = ?`,
		`DELETE FROM monitored_worktree_repositories WHERE main_repo = ?`,
	} {
		if _, err := tx.Exec(statement, mainRepo); err != nil {
			log.Printf("[store] forget worktree repository %s: %v", mainRepo, err)
			return
		}
	}
	if err := tx.Commit(); err != nil {
		log.Printf("[store] forget worktree repository %s: %v", mainRepo, err)
	}
}

func (s *Store) ForgetWorktreeRepository(mainRepo string) {
	s.machine.ForgetWorktreeRepository(mainRepo)
}

func (m *MachineStore) DiscardForgottenWorktreePins(mainRepo string) {
	m.mu.Lock()
	defer m.mu.Unlock()

	if m.sql() == nil {
		return
	}

	m.execLog(`DELETE FROM forgotten_worktree_pins WHERE main_repo = ?`, mainRepo)
}

func (s *Store) DiscardForgottenWorktreePins(mainRepo string) {
	s.machine.DiscardForgottenWorktreePins(mainRepo)
}

func (m *MachineStore) MonitoredWorktreeRepositories() []string {
	m.mu.RLock()
	defer m.mu.RUnlock()

	db := m.sql()
	if db == nil {
		return nil
	}

	rows, err := db.Query(`SELECT main_repo FROM monitored_worktree_repositories ORDER BY main_repo`)
	if err != nil {
		return nil
	}
	defer rows.Close()

	var repos []string
	for rows.Next() {
		var repo string
		if err := rows.Scan(&repo); err != nil {
			continue
		}
		repos = append(repos, repo)
	}
	return repos
}

func (s *Store) MonitoredWorktreeRepositories() []string {
	return s.machine.MonitoredWorktreeRepositories()
}

func (m *MachineStore) queryWorktrees(query string, args ...interface{}) []*Worktree {
	m.mu.RLock()
	defer m.mu.RUnlock()

	db := m.sql()
	if db == nil {
		return nil
	}

	rows, err := db.Query(query, args...)
	if err != nil {
		return nil
	}
	defer rows.Close()

	var result []*Worktree
	for rows.Next() {
		wt, err := scanWorktree(rows)
		if err != nil {
			continue
		}
		result = append(result, wt)
	}
	return result
}

func scanWorktree(row rowScanner) (*Worktree, error) {
	var wt Worktree
	var createdAt, origin, mergedSignal, sweepStatus string
	var setup sql.NullString
	err := row.Scan(
		&wt.Path, &wt.Branch, &wt.MainRepo, &createdAt, &origin, &wt.PinnedAt,
		&wt.ObservedAt, &wt.HeadSHA, &wt.Detached, &wt.Dirty, &wt.DirtyFiles, &wt.Stashes,
		&wt.Unpushed, &mergedSignal, &wt.Prunable, &wt.LastActivityAt,
		&sweepStatus, &wt.SweepReason, &wt.SweepAt, &wt.RefreshError, &setup,
	)
	if err != nil {
		return nil, err
	}
	if wt.Setup, err = scanWorktreeSetup(setup); err != nil {
		return nil, err
	}
	wt.CreatedAt, _ = time.Parse(time.RFC3339, createdAt)
	wt.Origin = WorktreeOrigin(origin)
	wt.MergedSignal = MergedSignal(mergedSignal)
	wt.SweepStatus = WorktreeSweepStatus(sweepStatus)
	return &wt, nil
}

func (m *MachineStore) ApplyWorktreeInventory(path, branch, head string, detached, prunable bool) {
	m.mu.Lock()
	defer m.mu.Unlock()

	if m.sql() == nil {
		return
	}

	m.execLog(`UPDATE worktrees SET branch = ?, head_sha = ?, detached = ?, prunable = ? WHERE path = ?`,
		branch, head, detached, prunable, path)
}

func (s *Store) ApplyWorktreeInventory(path, branch, head string, detached, prunable bool) {
	s.machine.ApplyWorktreeInventory(path, branch, head, detached, prunable)
}

func (m *MachineStore) RecordWorktreeObservation(path string, obs WorktreeObservation, now time.Time) {
	m.mu.Lock()
	defer m.mu.Unlock()

	if m.sql() == nil {
		return
	}

	lastActivity := ""
	if !obs.LastActivityAt.IsZero() {
		lastActivity = obs.LastActivityAt.Format(time.RFC3339)
	}
	m.execLog(`
		UPDATE worktrees SET
			branch = ?, head_sha = ?, detached = ?, dirty = ?, dirty_files = ?, stashes = ?,
			unpushed = ?, merged_signal = ?, prunable = ?, last_activity_at = ?,
			observed_at = ?, refresh_error = ?
		WHERE path = ?`,
		obs.Branch, obs.HeadSHA, obs.Detached, obs.Dirty, obs.DirtyFiles, obs.Stashes,
		obs.Unpushed, string(obs.MergedSignal), obs.Prunable, lastActivity,
		now.Format(time.RFC3339), "", path,
	)
}

func (s *Store) RecordWorktreeObservation(path string, obs WorktreeObservation, now time.Time) {
	s.machine.RecordWorktreeObservation(path, obs, now)
}

func (m *MachineStore) RecordWorktreeRefreshError(path, message string) {
	m.mu.Lock()
	defer m.mu.Unlock()

	if m.sql() == nil {
		return
	}
	m.execLog(`UPDATE worktrees SET refresh_error = ? WHERE path = ?`, message, path)
}

func (s *Store) RecordWorktreeRefreshError(path, message string) {
	s.machine.RecordWorktreeRefreshError(path, message)
}

func (m *MachineStore) SetWorktreeSweep(path string, status WorktreeSweepStatus, reason string, at time.Time) {
	m.mu.Lock()
	defer m.mu.Unlock()

	if m.sql() == nil {
		return
	}

	stamp := ""
	if !at.IsZero() {
		stamp = at.Format(time.RFC3339)
	}
	m.execLog(`UPDATE worktrees SET sweep_status = ?, sweep_reason = ?, sweep_at = ? WHERE path = ?`,
		string(status), reason, stamp, path)
}

func (s *Store) SetWorktreeSweep(path string, status WorktreeSweepStatus, reason string, at time.Time) {
	s.machine.SetWorktreeSweep(path, status, reason, at)
}

func (m *MachineStore) SetWorktreePin(path string, pinned bool, now time.Time) bool {
	m.mu.Lock()
	defer m.mu.Unlock()

	db := m.sql()
	if db == nil {
		return false
	}

	stamp := ""
	if pinned {
		stamp = now.Format(time.RFC3339)
	}
	result, err := db.Exec(`UPDATE worktrees SET pinned_at = ? WHERE path = ?`, stamp, path)
	if err != nil {
		return false
	}
	affected, err := result.RowsAffected()
	return err == nil && affected > 0
}

func (s *Store) SetWorktreePin(path string, pinned bool, now time.Time) bool {
	return s.machine.SetWorktreePin(path, pinned, now)
}

type WorktreeSweepLogEntry struct {
	ID       string `json:"id"`
	Path     string `json:"path"`
	MainRepo string `json:"main_repo"`
	Branch   string `json:"branch,omitempty"`
	Action   string `json:"action"`
	Reason   string `json:"reason,omitempty"`
	At       string `json:"at"`
}

func (m *MachineStore) AppendWorktreeSweepLog(entry WorktreeSweepLogEntry, now time.Time) string {
	m.mu.Lock()
	defer m.mu.Unlock()

	if m.sql() == nil {
		return ""
	}

	id := entry.ID
	if id == "" {
		id = uuid.NewString()
	}
	at := entry.At
	if at == "" {
		at = now.Format(time.RFC3339Nano)
	}
	m.execLog(`
		INSERT OR REPLACE INTO worktree_sweep_log (id, path, main_repo, branch, action, reason, at)
		VALUES (?, ?, ?, ?, ?, ?, ?)`,
		id, entry.Path, entry.MainRepo, entry.Branch, entry.Action, entry.Reason, at)
	return id
}

func (s *Store) AppendWorktreeSweepLog(entry WorktreeSweepLogEntry, now time.Time) string {
	return s.machine.AppendWorktreeSweepLog(entry, now)
}

func (m *MachineStore) WorktreeSweepLog(mainRepo string, limit int) ([]WorktreeSweepLogEntry, int) {
	m.mu.RLock()
	defer m.mu.RUnlock()

	db := m.sql()
	if db == nil {
		return nil, 0
	}

	where := ""
	var args []interface{}
	if mainRepo != "" {
		where = " WHERE main_repo = ?"
		args = append(args, mainRepo)
	}

	var total int
	if err := db.QueryRow(`SELECT COUNT(*) FROM worktree_sweep_log`+where, args...).Scan(&total); err != nil {
		return nil, 0
	}

	rows, err := db.Query(`
		SELECT id, path, main_repo, branch, action, reason, at
		FROM worktree_sweep_log`+where+`
		ORDER BY at DESC, id DESC LIMIT ?`, append(args, limit)...)
	if err != nil {
		return nil, 0
	}
	defer rows.Close()

	var entries []WorktreeSweepLogEntry
	for rows.Next() {
		var entry WorktreeSweepLogEntry
		if err := rows.Scan(&entry.ID, &entry.Path, &entry.MainRepo, &entry.Branch,
			&entry.Action, &entry.Reason, &entry.At); err != nil {
			continue
		}
		entries = append(entries, entry)
	}

	omitted := total - len(entries)
	if omitted < 0 {
		omitted = 0
	}
	return entries, omitted
}

func (s *Store) WorktreeSweepLog(mainRepo string, limit int) ([]WorktreeSweepLogEntry, int) {
	return s.machine.WorktreeSweepLog(mainRepo, limit)
}

type RepoIntegrationBranch struct {
	MainRepo   string `json:"main_repo"`
	Branch     string `json:"branch"`
	Source     string `json:"source"`
	ResolvedAt string `json:"resolved_at"`
}

func (m *MachineStore) SetRepoIntegrationBranch(mainRepo, branch, source string, now time.Time) {
	m.mu.Lock()
	defer m.mu.Unlock()

	if m.sql() == nil {
		return
	}

	m.execLog(`
		INSERT OR REPLACE INTO repo_integration_branches (main_repo, branch, source, resolved_at)
		VALUES (?, ?, ?, ?)`,
		mainRepo, branch, source, now.Format(time.RFC3339))
}

func (s *Store) SetRepoIntegrationBranch(mainRepo, branch, source string, now time.Time) {
	s.machine.SetRepoIntegrationBranch(mainRepo, branch, source, now)
}

func (m *MachineStore) RepoIntegrationBranch(mainRepo string) *RepoIntegrationBranch {
	m.mu.RLock()
	defer m.mu.RUnlock()

	db := m.sql()
	if db == nil {
		return nil
	}

	var record RepoIntegrationBranch
	err := db.QueryRow(`
		SELECT main_repo, branch, source, resolved_at
		FROM repo_integration_branches WHERE main_repo = ?`, mainRepo).Scan(
		&record.MainRepo, &record.Branch, &record.Source, &record.ResolvedAt)
	if err != nil {
		return nil
	}
	return &record
}

func (s *Store) RepoIntegrationBranch(mainRepo string) *RepoIntegrationBranch {
	return s.machine.RepoIntegrationBranch(mainRepo)
}

func (s *Store) RememberGitHubHost(host string) {
	s.home.RememberGitHubHost(host)
}

func (s *Store) IsGitHubHost(host string) bool {
	return s.home.IsGitHubHost(host)
}

type MergedBranch struct {
	Branch   string `json:"branch"`
	MergedAt string `json:"merged_at,omitempty"`
	Number   int    `json:"number,omitempty"`
	URL      string `json:"url,omitempty"`
	HeadSHA  string `json:"head_sha,omitempty"`
}

func (m *MachineStore) RecordRepoMergedBranches(mainRepo string, branches []MergedBranch, now time.Time) {
	m.mu.Lock()
	defer m.mu.Unlock()

	if m.sql() == nil || len(branches) == 0 {
		return
	}

	stamp := now.Format(time.RFC3339)
	for _, branch := range branches {
		if branch.Branch == "" {
			continue
		}
		m.execLog(`
			INSERT OR REPLACE INTO repo_merged_branches (main_repo, branch, merged_at, number, url, head_sha, observed_at)
			VALUES (?, ?, ?, ?, ?, ?, ?)`,
			mainRepo, branch.Branch, branch.MergedAt, branch.Number, branch.URL, branch.HeadSHA, stamp)
	}
}

func (s *Store) RecordRepoMergedBranches(mainRepo string, branches []MergedBranch, now time.Time) {
	s.machine.RecordRepoMergedBranches(mainRepo, branches, now)
}

func (m *MachineStore) RepoMergedBranches(mainRepo string) map[string]MergedBranch {
	m.mu.RLock()
	defer m.mu.RUnlock()

	db := m.sql()
	if db == nil {
		return nil
	}

	rows, err := db.Query(`
		SELECT branch, merged_at, number, url, head_sha
		FROM repo_merged_branches WHERE main_repo = ?`, mainRepo)
	if err != nil {
		return nil
	}
	defer rows.Close()

	merged := make(map[string]MergedBranch)
	for rows.Next() {
		var branch MergedBranch
		if err := rows.Scan(&branch.Branch, &branch.MergedAt, &branch.Number, &branch.URL, &branch.HeadSHA); err != nil {
			continue
		}
		merged[branch.Branch] = branch
	}
	return merged
}

func (s *Store) RepoMergedBranches(mainRepo string) map[string]MergedBranch {
	return s.machine.RepoMergedBranches(mainRepo)
}

func (s *Store) MergedSessionPullRequestBranches() map[string]MergedBranch {
	s.mu.RLock()
	defer s.mu.RUnlock()

	if s.home.db == nil {
		return nil
	}

	rows, err := s.home.db.Query(`
		SELECT head_branch, number, url, head_sha FROM session_pull_requests
		WHERE state = 'merged' AND head_branch != ''`)
	if err != nil {
		return nil
	}
	defer rows.Close()

	branches := make(map[string]MergedBranch)
	for rows.Next() {
		var branch MergedBranch
		if err := rows.Scan(&branch.Branch, &branch.Number, &branch.URL, &branch.HeadSHA); err != nil {
			continue
		}
		branches[branch.Branch] = branch
	}
	return branches
}
