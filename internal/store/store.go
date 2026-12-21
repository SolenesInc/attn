package store

import (
	"database/sql"
	"encoding/json"
	"errors"
	"fmt"
	"log"
	"os"
	"path/filepath"
	"reflect"
	"sort"
	"strings"
	"sync"
	"sync/atomic"
	"time"

	"github.com/google/uuid"

	"github.com/victorarias/attn/internal/sessioncost"
	"github.com/victorarias/attn/internal/who"

	"github.com/victorarias/attn/internal/git"
	"github.com/victorarias/attn/internal/launchcontract"
	"github.com/victorarias/attn/internal/protocol"
)

type Store struct {
	copiedSessionSeq map[string]int
	mu               sync.RWMutex
	db               *sql.DB
	machineDB        *sql.DB
	mirrorDB         *sql.DB
	dbPath           string
	machineID        string
	hasMirror        atomic.Bool
	mirrorHomeID     string
	mirroredSessions map[protocol.SessionID]bool
	mirroredRuntimes map[protocol.SessionID]bool

	durable bool

	sessions               map[protocol.SessionID]*protocol.Session
	turnStamps             map[protocol.SessionID]TurnStamps
	activityCursors        map[protocol.SessionID]string
	sessionCosts           map[protocol.SessionID]sessioncost.Checkpoint
	sessionLabels          map[protocol.SessionID]SessionLabels
	agentDriverRuns        map[protocol.SessionID]AgentDriverReportCursor
	agentDriverTranscripts map[protocol.SessionID]string
	teardownIntents        map[protocol.SessionID]SessionTeardownIntent
	sessionCloses          map[protocol.SessionID]sessionCloseMark
	agentMetadata          map[protocol.SessionID]string
	recentLocations        map[recentLocationKey]*protocol.RecentLocation
	settings               map[string]string
	settingCopies          map[string]map[string]string
	writes                 *tableWrites
	delegationChanges      changeSignal
	sessionRows            sessionRows
	touchedAt              map[protocol.SessionID]time.Time
	runtimeRecords         map[protocol.SessionID]SessionRuntimeRecords
	costMu                 sync.Mutex
	liveCosts              map[protocol.SessionID]*sessionCostEntry
	profilesSeq            int64
	emptyDesktop           func(emptiedAt time.Time)
	homeListed             atomic.Bool
	homeModules            atomic.Bool
	terminalBindings       func([]TerminalBinding)
	keychainOf             string
	secretWrites           sync.Mutex
}

type AgentDriverReportCursor struct {
	Route      string
	TerminalID protocol.TerminalID
	PluginName string
	RunID      string
	Seq        uint64
}

type SessionTeardownIntent struct {
	RequestedAt time.Time
	DriverRun   AgentDriverReportCursor
}

type ActiveAgentDriverRun struct {
	SessionID  protocol.SessionID
	RunID      string
	Metadata   string
	Seq        uint64
	PluginName string
}

type TerminalCommand struct {
	Argv      []string `json:"argv"`
	OutpostID string   `json:"outpost_id,omitempty"`
}

type LaunchIntent struct {
	Command          *TerminalCommand                    `json:"command,omitempty"`
	YoloMode         bool                                `json:"yolo_mode,omitempty"`
	ApprovalRoute    launchcontract.ApprovalRoute        `json:"approval_route,omitempty"`
	Executable       string                              `json:"executable,omitempty"`
	Model            string                              `json:"model,omitempty"`
	Effort           string                              `json:"effort,omitempty"`
	Asks             bool                                `json:"asks,omitempty"`
	AgentTools       bool                                `json:"agent_tools,omitempty"`
	Vent             bool                                `json:"vent,omitempty"`
	ToolVents        bool                                `json:"tool_vents,omitempty"`
	Experimental     []string                            `json:"experimental,omitempty"`
	UnattendedLaunch launchcontract.UnattendedLaunchSpec `json:"unattended_launch,omitzero"`
}

type ChatHarness struct {
	Agent      string
	Model      string
	Effort     string
	AgentTools bool
}

func (i LaunchIntent) Switched(to ChatHarness) LaunchIntent {
	i.Model, i.Effort, i.Executable, i.AgentTools = to.Model, to.Effort, "", to.AgentTools
	if !i.UnattendedLaunch.IsZero() {
		i.UnattendedLaunch.Agent, i.UnattendedLaunch.Model, i.UnattendedLaunch.Effort, i.UnattendedLaunch.Advisor, i.UnattendedLaunch.Executable = to.Agent, to.Model, to.Effort, "", ""
	}
	return i
}

func New() *Store {
	db, machineDB, mirrorDB, writes, _, err := openUpgradedStore(":memory:")
	if err != nil {
		return newMapBackedStore()
	}
	s, err := newDBStore(db, machineDB, mirrorDB, writes, "", false)
	if err != nil {
		return newMapBackedStore()
	}
	return s
}

func newDBStore(db, machineDB, mirrorDB *sql.DB, writes *tableWrites, dbPath string, durable bool) (*Store, error) {
	closeAll := func() {
		if mirrorDB != nil {
			_ = mirrorDB.Close()
		}
		if machineDB != nil && machineDB != db {
			_ = machineDB.Close()
		}
		_ = db.Close()
	}
	settings, copies, err := readSettings(db)
	if err != nil {
		closeAll()
		return nil, err
	}
	if machineDB != nil {
		machineSettings, err := readMachineSettings(machineDB)
		if err != nil {
			closeAll()
			return nil, err
		}
		for key, value := range machineSettings {
			settings[key] = value
		}
	}
	var machineID string
	if machineDB != nil {
		ident, ok, err := readMachineIdentity(machineDB)
		if err != nil {
			closeAll()
			return nil, err
		}
		if ok {
			machineID = ident.id
		}
	}
	if machineID == "" {
		machineID, err = readSelfMachineID(db)
		if err != nil {
			closeAll()
			return nil, err
		}
	}
	s := &Store{
		db:               db,
		machineDB:        machineDB,
		mirrorDB:         mirrorDB,
		dbPath:           dbPath,
		machineID:        machineID,
		durable:          durable,
		settings:         settings,
		settingCopies:    copies,
		writes:           writes,
		copiedSessionSeq: make(map[string]int),
		mirroredSessions: make(map[protocol.SessionID]bool),
		mirroredRuntimes: make(map[protocol.SessionID]bool),
	}
	if mirrorDB != nil {
		if err := s.reloadMirrorStateLocked(); err != nil {
			closeAll()
			return nil, err
		}
	}
	return s, nil
}

func (s *Store) machineSQL() *sql.DB {
	if s.machineDB != nil {
		return s.machineDB
	}
	return s.db
}

func (s *Store) ensureMirrorDBLocked() (*sql.DB, error) {
	if s.mirrorDB != nil {
		return s.mirrorDB, nil
	}
	path := ":memory:"
	if s.durable && s.dbPath != "" && s.dbPath != ":memory:" {
		path = MirrorDBPath(s.dbPath)
	}
	db, err := openMirrorDB(path, s.writes)
	if err != nil {
		return nil, err
	}
	s.mirrorDB = db
	return db, nil
}

func (s *Store) isMirroredSessionLocked(id protocol.SessionID) bool {
	return s.hasMirror.Load() && s.mirroredSessions[id]
}

func (s *Store) hasMirroredRuntimeLocked(id protocol.SessionID) bool {
	return s.hasMirror.Load() && (s.mirroredSessions[id] || s.mirroredRuntimes[id])
}

func (s *Store) sessionReadDBLocked(id protocol.SessionID) (*sql.DB, bool) {
	if s.isMirroredSessionLocked(id) && s.mirrorDB != nil {
		return s.mirrorDB, true
	}
	return s.db, false
}

func (s *Store) runtimeReadDBLocked(id protocol.SessionID) (*sql.DB, bool) {
	if s.hasMirroredRuntimeLocked(id) && s.mirrorDB != nil {
		return s.mirrorDB, true
	}
	return s.db, false
}

func (s *Store) reloadMirrorStateLocked() error {
	state, err := loadMirrorState(s.mirrorDB)
	if err != nil {
		return err
	}
	s.mirrorHomeID = state.homeID
	s.mirroredSessions = state.sessions
	s.mirroredRuntimes = state.runtimeSessions
	s.hasMirror.Store(state.hasData)
	copies := make(map[string]map[string]string)
	if state.homeID != "" && len(state.settings) > 0 {
		copies[state.homeID] = state.settings
	}
	s.settingCopies = copies
	return nil
}

func (s *Store) hasMirroredSettingLocked(key string) bool {
	if s.mirrorHomeID == "" {
		return false
	}
	_, ok := s.settingCopies[s.mirrorHomeID][key]
	return ok
}

func newMapBackedStore() *Store {
	s := &Store{
		machineID:        uuid.NewString(),
		copiedSessionSeq: make(map[string]int),
		sessions:         make(map[protocol.SessionID]*protocol.Session),
		agentDriverRuns:  make(map[protocol.SessionID]AgentDriverReportCursor),
		teardownIntents:  make(map[protocol.SessionID]SessionTeardownIntent),
		sessionCloses:    make(map[protocol.SessionID]sessionCloseMark),
		sessionCosts:     make(map[protocol.SessionID]sessioncost.Checkpoint),
		sessionLabels:    make(map[protocol.SessionID]SessionLabels),
		agentMetadata:    make(map[protocol.SessionID]string),
		recentLocations:  make(map[recentLocationKey]*protocol.RecentLocation),
	}
	return s
}

func cloneSession(session *protocol.Session) *protocol.Session {
	if session == nil {
		return nil
	}
	cloned := *session
	if session.Branch != nil {
		cloned.Branch = protocol.Ptr(protocol.Deref(session.Branch))
	}
	if session.IsWorktree != nil {
		value := protocol.Deref(session.IsWorktree)
		cloned.IsWorktree = protocol.Ptr(value)
	}
	if session.MainRepo != nil {
		cloned.MainRepo = protocol.Ptr(protocol.Deref(session.MainRepo))
	}
	if session.ContextWindowCap != nil {
		cloned.ContextWindowCap = protocol.Ptr(protocol.Deref(session.ContextWindowCap))
	}
	if session.ParentSessionID != nil {
		cloned.ParentSessionID = protocol.Ptr(protocol.Deref(session.ParentSessionID))
	}
	if session.Succeeds != nil {
		cloned.Succeeds = protocol.Ptr(protocol.Deref(session.Succeeds))
	}
	if session.Activity != nil {
		cloned.Activity = protocol.Ptr(protocol.Deref(session.Activity))
	}
	if session.ActivityAt != nil {
		cloned.ActivityAt = protocol.Ptr(protocol.Deref(session.ActivityAt))
	}
	if session.Repository != nil {
		cloned.Repository = protocol.Ptr(protocol.Deref(session.Repository))
	}
	if session.RepositoryOrigin != nil {
		cloned.RepositoryOrigin = protocol.Ptr(protocol.Deref(session.RepositoryOrigin))
	}
	if session.LastModelRequestAt != nil {
		cloned.LastModelRequestAt = protocol.Ptr(protocol.Deref(session.LastModelRequestAt))
	}
	if session.TurnOpenedAt != nil {
		cloned.TurnOpenedAt = protocol.Ptr(protocol.Deref(session.TurnOpenedAt))
	}
	if session.Priority != nil {
		cloned.Priority = protocol.Ptr(protocol.Deref(session.Priority))
	}
	if session.TurnSnoozedUntil != nil {
		cloned.TurnSnoozedUntil = protocol.Ptr(protocol.Deref(session.TurnSnoozedUntil))
	}
	return &cloned
}

func NewWithDB(dbPath string) (*Store, error) {
	store, _, err := Open(dbPath)
	return store, err
}

func Open(dbPath string) (*Store, SchemaUpgrade, error) {
	db, machineDB, mirrorDB, writes, upgrade, err := openUpgradedStore(dbPath)
	if err != nil {
		return nil, upgrade, err
	}
	store, err := newDBStore(db, machineDB, mirrorDB, writes, dbPath, true)
	return store, upgrade, err
}

func OpenCurrent(dbPath string) (*Store, error) {
	db, machineDB, mirrorDB, writes, err := openCurrentStore(dbPath)
	if err != nil {
		return nil, err
	}
	return newDBStore(db, machineDB, mirrorDB, writes, dbPath, true)
}

func (s *Store) DatabasePath() string {
	if s == nil {
		return ""
	}
	return s.dbPath
}

func (s *Store) execLog(query string, args ...interface{}) {
	if _, err := s.db.Exec(query, args...); err != nil {
		log.Printf("[store] exec error: %v (query: %.50s...)", err, query)
	}
}

func (s *Store) execMachineLog(query string, args ...interface{}) {
	if _, err := s.machineSQL().Exec(query, args...); err != nil {
		log.Printf("[store] machine exec error: %v (query: %.50s...)", err, query)
	}
}

func (s *Store) Close() error {
	if s.db != nil {
		s.flushSessionCosts()
		var err error
		if s.mirrorDB != nil {
			err = errors.Join(err, s.mirrorDB.Close())
		}
		if s.machineDB != nil && s.machineDB != s.db {
			err = errors.Join(err, s.machineDB.Close())
		}
		err = errors.Join(err, s.db.Close())
		return err
	}
	return nil
}

func (s *Store) Add(session *protocol.Session, userLabel string) {
	if err := s.AddChecked(session, userLabel); err != nil {
		log.Printf("[store] Add: failed to insert session %s: %v", session.ID, err)
	}
}

func (s *Store) AddChecked(session *protocol.Session, userLabel string) error {
	s.mu.Lock()
	defer s.mu.Unlock()
	return s.addCheckedLocked(session, userLabel, false)
}

func (s *Store) AddCheckedUnlessTeardown(session *protocol.Session, userLabel string) error {
	s.mu.Lock()
	defer s.mu.Unlock()
	return s.addCheckedLocked(session, userLabel, true)
}

func (s *Store) addCheckedLocked(session *protocol.Session, userLabel string, rejectTeardown bool) error {
	if s.db == nil {
		if _, closing := s.teardownIntents[session.ID]; rejectTeardown && closing {
			return fmt.Errorf("session %s is closing", session.ID)
		}
		if _, closed := s.sessionCloses[session.ID]; closed {
			return fmt.Errorf("add session %s: %w", session.ID, ErrSessionClosed)
		}
		if s.sessions == nil {
			s.sessions = make(map[protocol.SessionID]*protocol.Session)
		}
		stored := cloneSession(session)
		if stored.LastModelRequestAt == nil && stored.StateUpdatedAt != "" {
			stored.LastModelRequestAt = protocol.Ptr(stored.StateUpdatedAt)
		}
		if existing := s.sessions[session.ID]; existing != nil {
			stored.Priority = existing.Priority
			if existing.ProfileID != "" {
				stored.ProfileID = existing.ProfileID
			}
			if existing.LastModelRequestAt != nil {
				stored.LastModelRequestAt = protocol.Ptr(protocol.Deref(existing.LastModelRequestAt))
			}
			if existing.ContextWindowCap != nil {
				stored.ContextWindowCap = protocol.Ptr(protocol.Deref(existing.ContextWindowCap))
			}
			if existing.Activity != nil {
				stored.Activity = protocol.Ptr(protocol.Deref(existing.Activity))
				stored.ActivityAt = protocol.Ptr(protocol.Deref(existing.ActivityAt))
			}
		}
		labels := s.sessionLabels[session.ID]
		if s.sessions[session.ID] == nil {
			labels = SessionLabels{UserLabel: userLabel}
		}
		s.sessionLabels[session.ID] = labels
		stored.Label = labels.shown(stored.ID, stored.Directory, stored.Agent)
		s.sessions[session.ID] = stored
		return nil
	}
	return s.addCheckedIn(s.db, session, userLabel, rejectTeardown)
}

type sessionWriter interface {
	execer
	rowQuerier
}

func (s *Store) addCheckedIn(q sessionWriter, session *protocol.Session, userLabel string, rejectTeardown bool) error {
	if rejectTeardown {
		var closing int
		if err := q.QueryRow("SELECT EXISTS(SELECT 1 FROM session_teardown_tombstones WHERE session_id = ?)", session.ID).Scan(&closing); err != nil {
			return fmt.Errorf("check session %s teardown before insert: %w", session.ID, err)
		}
		if closing == 1 {
			return fmt.Errorf("session %s is closing", session.ID)
		}
	}

	if sessionClosedIn(q, session.ID) {
		return fmt.Errorf("add session %s: %w", session.ID, ErrSessionClosed)
	}
	if err := refuseJoiningDeletedProfileIn(q, session); err != nil {
		return fmt.Errorf("add session %s: %w", session.ID, err)
	}

	normalizedAgent := strings.TrimSpace(strings.ToLower(session.Agent))
	if normalizedAgent == "" {
		return fmt.Errorf("add session %s: it names no agent", session.ID)
	}
	session.Agent = protocol.SessionAgent(normalizedAgent)
	if session.Kind == "" {
		session.Kind = protocol.SessionKindTerminal
	}
	_, err := q.Exec(`
		INSERT INTO sessions
		(id, user_label, agent, kind, directory, profile_id, parent_session_id, priority, created_at, host, command_terminal)
		VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
		ON CONFLICT(id) DO UPDATE SET
			agent = excluded.agent,
			directory = excluded.directory,
			profile_id = CASE WHEN sessions.profile_id = '' THEN excluded.profile_id ELSE sessions.profile_id END,
			parent_session_id = excluded.parent_session_id`,
		session.ID,
		userLabel,
		session.Agent,
		session.Kind,
		session.Directory,
		session.ProfileID,
		protocol.Deref(session.ParentSessionID),
		boolToInt(protocol.Deref(session.Priority)),
		string(protocol.TimestampNow()),
		s.StoredHost(session.Host),
		boolToInt(protocol.Deref(session.CommandTerminal)),
	)
	if err != nil {
		return fmt.Errorf("insert session %s: %w", session.ID, err)
	}
	return nil
}

func refuseJoiningDeletedProfileIn(q rowQuerier, session *protocol.Session) error {
	if session.ProfileID == "" {
		return nil
	}
	var current string
	err := q.QueryRow(`SELECT profile_id FROM sessions WHERE id = ?`, session.ID).Scan(&current)
	if err != nil && !errors.Is(err, sql.ErrNoRows) {
		return err
	}
	if current != "" {
		return nil
	}
	_, err = loadLiveProfile(q, session.ProfileID)
	return err
}

func (s *Store) Get(id protocol.SessionID) *protocol.Session {
	s.mu.RLock()
	defer s.mu.RUnlock()
	session, _ := s.openSessionLocked(id)
	return session
}

func (s *Store) openSessionLocked(id protocol.SessionID) (*protocol.Session, bool) {
	if s.db == nil {
		session := cloneSession(s.sessions[id])
		if session != nil {
			ApplyTurnStamps(session, s.turnStamps[id])
		}
		return session, false
	}

	gen, cached := s.sessionsGeneration()
	if cached {
		if session, copied, ok := s.sessionRows.session(id, gen); ok {
			return session, copied
		}
	}

	var session protocol.Session
	var labels SessionLabels
	var stateSince, stateUpdatedAt, lastSeen string
	var turnOpenedAt, turnSettledAt, turnSnoozedUntil, turnAgentAt, succeeds, host string
	var isWorktree, priority, commandTerminal int
	var conversationStarted bool
	var contextWindowCap int
	var branch, mainRepo, repository, repositoryOrigin, parentSessionID, activity, activityAt, lastModelRequestAt sql.NullString

	q, copied := s.sessionReadDBLocked(id)
	err := q.QueryRow(`
		SELECT id, user_label, harness_title, agent, kind, directory, profile_id, branch, is_worktree, main_repo, repository, repository_origin, state, state_since, state_updated_at, last_model_request_at, context_window_cap, parent_session_id, activity, activity_at, last_seen, turn_opened_at, turn_settled_at, turn_snoozed_until, turn_agent_at, succeeds, priority, host, command_terminal, (transcript_path != '' OR agent_driver_transcript_path != '')
		FROM sessions_with_runtime WHERE id = ? AND closed_at = ''`, id).Scan(
		&session.ID,
		&labels.UserLabel,
		&labels.HarnessTitle,
		&session.Agent,
		&session.Kind,
		&session.Directory,
		&session.ProfileID,
		&branch,
		&isWorktree,
		&mainRepo,
		&repository,
		&repositoryOrigin,
		&session.State,
		&stateSince,
		&stateUpdatedAt,
		&lastModelRequestAt,
		&contextWindowCap,
		&parentSessionID,
		&activity,
		&activityAt,
		&lastSeen,
		&turnOpenedAt,
		&turnSettledAt,
		&turnSnoozedUntil,
		&turnAgentAt,
		&succeeds,
		&priority,
		&host,
		&commandTerminal,
		&conversationStarted,
	)
	if errors.Is(err, sql.ErrNoRows) && cached {
		s.sessionRows.putSession(id, gen, nil, false)
	}
	if err != nil {
		return nil, false
	}
	session.Label = labels.shown(session.ID, session.Directory, session.Agent)
	ApplyTurnStamps(&session, TurnStamps{
		OpenedAt:     parseTurnStamp(turnOpenedAt),
		SettledAt:    parseTurnStamp(turnSettledAt),
		SnoozedUntil: parseTurnStamp(turnSnoozedUntil),
		AgentAt:      parseTurnStamp(turnAgentAt),
	})

	if commandTerminal != 0 {
		session.CommandTerminal = protocol.Ptr(true)
	}
	if conversationStarted {
		session.ConversationStarted = protocol.Ptr(true)
	}
	if priority != 0 {
		session.Priority = protocol.Ptr(true)
	}
	if contextWindowCap > 0 {
		session.ContextWindowCap = protocol.Ptr(contextWindowCap)
	}
	if parentSessionID.Valid && parentSessionID.String != "" {
		session.ParentSessionID = protocol.Ptr(protocol.SessionID(parentSessionID.String))
	}
	if succeeds != "" {
		session.Succeeds = protocol.Ptr(protocol.SessionID(succeeds))
	}
	session.Host = s.WireHost(host)
	applyActivity(&session, activity.String, activityAt.String)

	if branch.Valid && branch.String != "" {
		session.Branch = protocol.Ptr(branch.String)
	}
	if isWorktree == 1 {
		session.IsWorktree = protocol.Ptr(true)
	}
	if mainRepo.Valid && mainRepo.String != "" {
		session.MainRepo = protocol.Ptr(mainRepo.String)
	}
	if repository.Valid && repository.String != "" {
		session.Repository = protocol.Ptr(repository.String)
	}
	if repositoryOrigin.Valid && repositoryOrigin.String != "" {
		session.RepositoryOrigin = protocol.Ptr(repositoryOrigin.String)
	}
	session.StateSince = stateSince
	session.StateUpdatedAt = stateUpdatedAt
	if lastModelRequestAt.Valid && lastModelRequestAt.String != "" {
		session.LastModelRequestAt = protocol.Ptr(lastModelRequestAt.String)
	}
	session.LastSeen = lastSeen

	if cached {
		s.sessionRows.putSession(id, gen, &session, copied)
	}
	return &session, copied
}

var sessionOwnedTables = []string{
	"session_runtime",
	"session_annotation_drafts",
	"session_exit_screens",
	"session_focus",
	"session_launches",
	"inbox_doorbells",
	"phone_push_bells",
	"bots",
}

func (s *Store) Remove(id protocol.SessionID, closedAskFact ...string) []string {
	s.mu.Lock()
	defer s.mu.Unlock()

	if s.db == nil {
		delete(s.sessions, id)
		delete(s.sessionCloses, id)
		delete(s.turnStamps, id)
		delete(s.agentDriverRuns, id)
		delete(s.agentMetadata, id)
		delete(s.sessionCosts, id)
		return nil
	}
	if s.isMirroredSessionLocked(id) {
		return nil
	}
	factName := ""
	if len(closedAskFact) > 0 {
		factName = closedAskFact[0]
	}
	asks, err := deleteSessionRows(s.db, id, factName)
	if err != nil {
		log.Printf("[store] Remove: session %s: %v", id, err)
		return nil
	}
	delete(s.touchedAt, id)
	s.forgetSessionCost(id)
	s.unplaceSessionsLocked("Remove", "session_id = ?", id)
	s.announceTerminalBindingsLocked()
	return asks
}

func deleteSessionRows(db *sql.DB, id protocol.SessionID, closedAskFact string) ([]string, error) {
	tx, err := db.Begin()
	if err != nil {
		return nil, err
	}
	defer tx.Rollback()
	statements := []struct {
		table, query string
		args         []any
	}{
		{"terminal_bindings", "DELETE FROM terminal_bindings WHERE session_id = ?", []any{id}},
		{"sessions", "DELETE FROM sessions WHERE id = ?", []any{id}},
		{"session_pull_requests", `DELETE FROM session_pull_requests WHERE session_id=? AND NOT EXISTS(SELECT 1 FROM pull_request_watches w WHERE w.session_id=session_pull_requests.session_id AND w.pr_id=session_pull_requests.pr_id AND w.address NOT LIKE 'session:%')`, []any{id}},
		{"pull_request_watches", `DELETE FROM pull_request_watches WHERE address=?`, []any{"session:" + id}},
		{"approval_rules", "DELETE FROM approval_rules WHERE scope = 'session' AND made_in = ?", []any{id}},
	}
	for _, table := range sessionOwnedTables {
		statements = append(statements, struct {
			table, query string
			args         []any
		}{table, "DELETE FROM " + table + " WHERE session_id = ?", []any{id}})
	}
	for _, statement := range statements {
		if _, err := tx.Exec(statement.query, statement.args...); err != nil {
			return nil, fmt.Errorf("drop %s: %w", statement.table, err)
		}
	}
	asks, err := closeAsksTo(tx, who.ToSession(id))
	if err != nil {
		return nil, err
	}
	if err := appendFactsForIDs(tx, closedAskFact, asks, time.Now()); err != nil {
		return nil, err
	}
	if err := tx.Commit(); err != nil {
		return nil, err
	}
	return asks, nil
}

func (s *Store) ListForProfile(profileID, stateFilter string) []*protocol.Session {
	if profileID == "" {
		return nil
	}
	all := s.List(stateFilter)
	filtered := make([]*protocol.Session, 0, len(all))
	for _, session := range all {
		if session.ProfileID == profileID {
			filtered = append(filtered, session)
		}
	}
	return filtered
}

func (s *Store) List(stateFilter string) []*protocol.Session {
	s.mu.RLock()
	defer s.mu.RUnlock()

	if s.db == nil {
		result := make([]*protocol.Session, 0, len(s.sessions))
		for _, session := range s.sessions {
			if stateFilter != "" && string(session.State) != stateFilter {
				continue
			}
			clone := cloneSession(session)
			ApplyTurnStamps(clone, s.turnStamps[clone.ID])
			result = append(result, clone)
		}
		sort.Slice(result, func(i, j int) bool {
			if result[i].Label == result[j].Label {
				return result[i].ID < result[j].ID
			}
			return result[i].Label < result[j].Label
		})
		return result
	}

	result := s.queryOpenSessionsLocked(s.db, stateFilter)
	if s.hasMirror.Load() && s.mirrorDB != nil {
		seen := make(map[protocol.SessionID]bool, len(result))
		for _, session := range result {
			seen[session.ID] = true
		}
		for _, session := range s.queryOpenSessionsLocked(s.mirrorDB, stateFilter) {
			if !seen[session.ID] {
				result = append(result, session)
			}
		}
	}

	sort.Slice(result, func(i, j int) bool {
		if result[i].Label == result[j].Label {
			return result[i].ID < result[j].ID
		}
		return result[i].Label < result[j].Label
	})
	return result
}

func (s *Store) queryOpenSessionsLocked(db *sql.DB, stateFilter string) []*protocol.Session {
	var rows *sql.Rows
	var err error

	if stateFilter == "" {
		rows, err = db.Query(`
			SELECT id, user_label, harness_title, agent, kind, directory, profile_id, branch, is_worktree, main_repo, repository, repository_origin, state, state_since, state_updated_at, last_model_request_at, context_window_cap, parent_session_id, activity, activity_at, last_seen, turn_opened_at, turn_settled_at, turn_snoozed_until, turn_agent_at, succeeds, priority, host, command_terminal, (transcript_path != '' OR agent_driver_transcript_path != '')
			FROM sessions_with_runtime WHERE closed_at = '' ORDER BY id`)
	} else {
		rows, err = db.Query(`
			SELECT id, user_label, harness_title, agent, kind, directory, profile_id, branch, is_worktree, main_repo, repository, repository_origin, state, state_since, state_updated_at, last_model_request_at, context_window_cap, parent_session_id, activity, activity_at, last_seen, turn_opened_at, turn_settled_at, turn_snoozed_until, turn_agent_at, succeeds, priority, host, command_terminal, (transcript_path != '' OR agent_driver_transcript_path != '')
			FROM sessions_with_runtime WHERE state = ? AND closed_at = '' ORDER BY id`, stateFilter)
	}
	if err != nil {
		return nil
	}
	defer rows.Close()

	var result []*protocol.Session
	for rows.Next() {
		var session protocol.Session
		var labels SessionLabels
		var stateSince, stateUpdatedAt, lastSeen string
		var turnOpenedAt, turnSettledAt, turnSnoozedUntil, turnAgentAt, succeeds, host string
		var isWorktree, priority, commandTerminal int
		var conversationStarted bool
		var contextWindowCap int
		var branch, mainRepo, repository, repositoryOrigin, parentSessionID, activity, activityAt, lastModelRequestAt sql.NullString

		err := rows.Scan(
			&session.ID,
			&labels.UserLabel,
			&labels.HarnessTitle,
			&session.Agent,
			&session.Kind,
			&session.Directory,
			&session.ProfileID,
			&branch,
			&isWorktree,
			&mainRepo,
			&repository,
			&repositoryOrigin,
			&session.State,
			&stateSince,
			&stateUpdatedAt,
			&lastModelRequestAt,
			&contextWindowCap,
			&parentSessionID,
			&activity,
			&activityAt,
			&lastSeen,
			&turnOpenedAt,
			&turnSettledAt,
			&turnSnoozedUntil,
			&turnAgentAt,
			&succeeds,
			&priority,
			&host,
			&commandTerminal,
			&conversationStarted,
		)
		if err != nil {
			continue
		}
		session.Label = labels.shown(session.ID, session.Directory, session.Agent)
		ApplyTurnStamps(&session, TurnStamps{
			OpenedAt:     parseTurnStamp(turnOpenedAt),
			SettledAt:    parseTurnStamp(turnSettledAt),
			SnoozedUntil: parseTurnStamp(turnSnoozedUntil),
			AgentAt:      parseTurnStamp(turnAgentAt),
		})

		if commandTerminal != 0 {
			session.CommandTerminal = protocol.Ptr(true)
		}
		if conversationStarted {
			session.ConversationStarted = protocol.Ptr(true)
		}
		if priority != 0 {
			session.Priority = protocol.Ptr(true)
		}
		if contextWindowCap > 0 {
			session.ContextWindowCap = protocol.Ptr(contextWindowCap)
		}
		if parentSessionID.Valid && parentSessionID.String != "" {
			session.ParentSessionID = protocol.Ptr(protocol.SessionID(parentSessionID.String))
		}
		if succeeds != "" {
			session.Succeeds = protocol.Ptr(protocol.SessionID(succeeds))
		}
		session.Host = s.WireHost(host)
		applyActivity(&session, activity.String, activityAt.String)

		if branch.Valid && branch.String != "" {
			session.Branch = protocol.Ptr(branch.String)
		}
		if isWorktree == 1 {
			session.IsWorktree = protocol.Ptr(true)
		}
		if mainRepo.Valid && mainRepo.String != "" {
			session.MainRepo = protocol.Ptr(mainRepo.String)
		}
		if repository.Valid && repository.String != "" {
			session.Repository = protocol.Ptr(repository.String)
		}
		if repositoryOrigin.Valid && repositoryOrigin.String != "" {
			session.RepositoryOrigin = protocol.Ptr(repositoryOrigin.String)
		}
		session.StateSince = stateSince
		session.StateUpdatedAt = stateUpdatedAt
		if lastModelRequestAt.Valid && lastModelRequestAt.String != "" {
			session.LastModelRequestAt = protocol.Ptr(lastModelRequestAt.String)
		}
		session.LastSeen = lastSeen

		result = append(result, &session)
	}
	return result
}

func (s *Store) StartedConversationDirectories(profileID string) []string {
	s.mu.RLock()
	defer s.mu.RUnlock()
	if s.db == nil {
		return nil
	}
	rows, err := s.db.Query(`
		SELECT DISTINCT s.directory FROM sessions s LEFT JOIN session_runtime r ON r.session_id = s.id
		WHERE s.profile_id = ? AND s.agent != ? AND (s.transcript_path != '' OR r.agent_driver_transcript_path != '')`, profileID, protocol.AgentShellValue)
	if err != nil {
		return nil
	}
	defer rows.Close()
	var directories []string
	for rows.Next() {
		var directory string
		if rows.Scan(&directory) == nil {
			directories = append(directories, directory)
		}
	}
	return directories
}

func (s *Store) StartedRepositoryOrigins(profileID string) []string {
	s.mu.RLock()
	defer s.mu.RUnlock()
	if s.db == nil {
		return nil
	}
	rows, err := s.db.Query(`
		SELECT DISTINCT r.repository_origin FROM sessions s JOIN session_runtime r ON r.session_id = s.id
		WHERE s.profile_id = ? AND s.agent != ? AND r.repository_origin != '' AND (s.transcript_path != '' OR r.agent_driver_transcript_path != '')`, profileID, protocol.AgentShellValue)
	if err != nil {
		return nil
	}
	defer rows.Close()
	var origins []string
	for rows.Next() {
		var origin string
		if rows.Scan(&origin) == nil {
			origins = append(origins, origin)
		}
	}
	return origins
}

func (s *Store) HasSessionInDirectory(directory string) bool {
	s.mu.RLock()
	defer s.mu.RUnlock()

	if s.db == nil {
		for id, session := range s.sessions {
			if _, closed := s.sessionCloses[id]; closed {
				continue
			}
			if session.Directory == directory && session.State != protocol.SessionStateIdle {
				return true
			}
		}
		return false
	}

	var count int
	err := s.db.QueryRow(`SELECT COUNT(*) FROM sessions_with_runtime WHERE directory = ? AND state != ? AND closed_at = ''`, directory, string(protocol.SessionStateIdle)).Scan(&count)
	if err == nil && count > 0 {
		return true
	}
	if s.hasMirror.Load() && s.mirrorDB != nil {
		if err := s.mirrorDB.QueryRow(`SELECT COUNT(*) FROM sessions_with_runtime WHERE directory = ? AND state != ? AND closed_at = ''`, directory, string(protocol.SessionStateIdle)).Scan(&count); err == nil && count > 0 {
			return true
		}
	}
	return false
}

func (s *Store) UpdateSessionLabel(id protocol.SessionID, label string, facts ...BusEvent) error {
	s.mu.Lock()
	defer s.mu.Unlock()

	if s.db == nil {
		if session := s.sessions[id]; session != nil {
			labels := s.sessionLabels[id]
			labels.UserLabel = label
			s.sessionLabels[id] = labels
			session.Label = labels.shown(id, session.Directory, session.Agent)
		}
		return nil
	}

	if len(facts) == 0 {
		if _, err := s.db.Exec(`UPDATE sessions SET user_label = ? WHERE id = ? AND closed_at = ''`, label, id); err != nil {
			log.Printf("[store] UpdateSessionLabel: failed for session %s: %v", id, err)
			return err
		}
		return nil
	}
	tx, err := s.db.Begin()
	if err != nil {
		return err
	}
	defer func() { _ = tx.Rollback() }()
	res, err := tx.Exec(`UPDATE sessions SET user_label = ? WHERE id = ? AND closed_at = ''`, label, id)
	if err != nil {
		return err
	}
	if n, err := res.RowsAffected(); err != nil {
		return err
	} else if n > 0 {
		if _, err := appendBusEventsWith(tx, facts, time.Now()); err != nil {
			return err
		}
	}
	return tx.Commit()
}

var ErrTerminalKeepsItsHarness = errors.New("a terminal session keeps its harness")

func (s *Store) SetSessionAgent(id protocol.SessionID, to ChatHarness, facts ...BusEvent) error {
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.db == nil {
		return errors.New("a chat's harness requires a database")
	}
	tx, err := s.db.Begin()
	if err != nil {
		return err
	}
	defer func() { _ = tx.Rollback() }()
	var was, kind, intentJSON string
	err = tx.QueryRow(`SELECT agent, kind, launch_intent FROM sessions WHERE id = ? AND closed_at = ''`, id).Scan(&was, &kind, &intentJSON)
	if errors.Is(err, sql.ErrNoRows) {
		return fmt.Errorf("session %s: %w", id, ErrSessionClosed)
	}
	if err != nil {
		return err
	}
	if protocol.SessionKind(kind) != protocol.SessionKindChat {
		return fmt.Errorf("session %s: %w", id, ErrTerminalKeepsItsHarness)
	}
	if was == to.Agent {
		return nil
	}
	var intent LaunchIntent
	if strings.TrimSpace(intentJSON) != "" {
		if err := json.Unmarshal([]byte(intentJSON), &intent); err != nil {
			return fmt.Errorf("session %s's launch intent: %w", id, err)
		}
	}
	replaced, err := json.Marshal(intent.Switched(to))
	if err != nil {
		return err
	}
	if _, err := tx.Exec(`UPDATE sessions SET agent = ?, launch_intent = ? WHERE id = ?`, to.Agent, string(replaced), id); err != nil {
		return err
	}
	if _, err := appendBusEventsWith(tx, facts, time.Now()); err != nil {
		return err
	}
	return tx.Commit()
}

func (s *Store) SetResumeSessionID(id protocol.SessionID, resumeSessionID string) {
	s.mu.Lock()
	defer s.mu.Unlock()

	if s.db == nil {
		return
	}

	resumeSessionID = strings.TrimSpace(resumeSessionID)
	_, err := s.db.Exec(`
		UPDATE sessions
		SET resume_session_id = ?,
			transcript_path = CASE
				WHEN ? != '' AND resume_session_id = ? THEN transcript_path
				ELSE ''
			END
		WHERE id = ? AND closed_at = ''`, resumeSessionID, resumeSessionID, resumeSessionID, id)
	if err != nil {
		log.Printf("[store] SetResumeSessionID: failed for session %s: %v", id, err)
	}
}

func (s *Store) GetResumeSessionID(id protocol.SessionID) string {
	return s.GetSessionConversation(id).NativeID
}

func (s *Store) GetSessionTranscriptPath(id protocol.SessionID) string {
	return s.GetSessionConversation(id).TranscriptPath
}

func (s *Store) SetLaunchIntent(id protocol.SessionID, intent LaunchIntent) error {
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.db == nil {
		return errors.New("launch intent requires a database")
	}
	intentJSON, err := json.Marshal(intent)
	if err != nil {
		return err
	}
	result, err := s.db.Exec("UPDATE sessions SET launch_intent = ?, command_terminal = ? WHERE id = ? AND closed_at = ''", string(intentJSON), intent.Command != nil, id)
	if err != nil {
		return err
	}
	changed, err := result.RowsAffected()
	if err != nil {
		return err
	}
	if changed == 0 {
		return fmt.Errorf("session %s is no longer open", id)
	}
	return nil
}

func (s *Store) ClearLaunchIntent(id protocol.SessionID) {
	s.mu.Lock()
	defer s.mu.Unlock()

	if s.db == nil {
		return
	}
	if _, err := s.db.Exec("UPDATE sessions SET launch_intent = '', command_terminal = 0 WHERE id = ? AND closed_at = ''", id); err != nil {
		log.Printf("[store] ClearLaunchIntent: failed for session %s: %v", id, err)
	}
}

func (s *Store) LaunchIntent(id protocol.SessionID) (LaunchIntent, bool) {
	s.mu.RLock()
	defer s.mu.RUnlock()

	if s.db == nil {
		return LaunchIntent{}, false
	}

	var intentJSON string
	q, _ := s.sessionReadDBLocked(id)
	if err := q.QueryRow("SELECT launch_intent FROM sessions WHERE id = ?", id).Scan(&intentJSON); err != nil {
		return LaunchIntent{}, false
	}
	if strings.TrimSpace(intentJSON) == "" {
		return LaunchIntent{}, false
	}

	var intent LaunchIntent
	if err := json.Unmarshal([]byte(intentJSON), &intent); err != nil {
		log.Printf("[store] LaunchIntent: failed to unmarshal launch intent for session %s: %v", id, err)
		return LaunchIntent{}, false
	}
	return intent, true
}

func (s *Store) MarkSessionIntentionalClose(id protocol.SessionID, now time.Time) error {
	s.mu.Lock()
	defer s.mu.Unlock()

	if s.db == nil {
		if s.teardownIntents == nil {
			s.teardownIntents = make(map[protocol.SessionID]SessionTeardownIntent)
		}
		intent := s.teardownIntents[id]
		intent.RequestedAt = now
		s.teardownIntents[id] = intent
		return nil
	}

	_, err := s.db.Exec(`INSERT INTO session_teardown_tombstones (session_id, requested_at)
		VALUES (?, ?) ON CONFLICT(session_id) DO UPDATE SET requested_at = excluded.requested_at`,
		id, now.Format(time.RFC3339Nano))
	if err != nil {
		return fmt.Errorf("mark session %s intentional close: %w", id, err)
	}
	return nil
}

func (s *Store) SessionCloseIntentionalChecked(id protocol.SessionID) (bool, error) {
	s.mu.RLock()
	defer s.mu.RUnlock()

	if s.db == nil {
		_, ok := s.teardownIntents[id]
		return ok, nil
	}

	var found int
	if err := s.db.QueryRow("SELECT EXISTS(SELECT 1 FROM session_teardown_tombstones WHERE session_id = ?)", id).Scan(&found); err != nil {
		return false, fmt.Errorf("read session %s teardown intent: %w", id, err)
	}
	return found == 1, nil
}

func (s *Store) SessionCloseIntentional(id protocol.SessionID) bool {
	intentional, err := s.SessionCloseIntentionalChecked(id)
	if err != nil {
		log.Printf("[store] SessionCloseIntentional: %v", err)
		return true
	}
	return intentional
}

func (s *Store) PrepareSessionTeardown(id protocol.SessionID, terminalID protocol.TerminalID, current AgentDriverReportCursor, now time.Time) (AgentDriverReportCursor, error) {
	run, _, err := s.prepareSessionTeardown(id, terminalID, &current, now, true)
	return run, err
}

func (s *Store) PrepareExistingSessionTeardown(id protocol.SessionID, now time.Time) (AgentDriverReportCursor, bool, error) {
	return s.prepareSessionTeardown(id, "", nil, now, false)
}

func (s *Store) prepareSessionTeardown(id protocol.SessionID, terminalID protocol.TerminalID, current *AgentDriverReportCursor, now time.Time, create bool) (AgentDriverReportCursor, bool, error) {
	s.mu.Lock()
	defer s.mu.Unlock()

	if s.db == nil {
		if s.teardownIntents == nil {
			if !create {
				return AgentDriverReportCursor{}, false, nil
			}
			s.teardownIntents = make(map[protocol.SessionID]SessionTeardownIntent)
		}
		intent, found := s.teardownIntents[id]
		if !found && !create {
			return AgentDriverReportCursor{}, false, nil
		}
		if intent.DriverRun.RunID == "" {
			intent.DriverRun = s.agentDriverRuns[id]
			if current != nil {
				intent.DriverRun = *current
			}
		}
		if intent.DriverRun.TerminalID == "" {
			intent.DriverRun.TerminalID = terminalID
		}
		intent.RequestedAt = now
		s.teardownIntents[id] = intent
		return intent.DriverRun, true, nil
	}

	tx, err := s.db.Begin()
	if err != nil {
		return AgentDriverReportCursor{}, false, fmt.Errorf("begin session %s teardown: %w", id, err)
	}
	defer tx.Rollback()

	var run AgentDriverReportCursor
	err = tx.QueryRow(`SELECT driver_plugin_name, driver_run_id, driver_report_seq, driver_terminal_id
		FROM session_teardown_tombstones WHERE session_id = ?`, id).Scan(&run.PluginName, &run.RunID, &run.Seq, &run.TerminalID)
	if err != nil && !errors.Is(err, sql.ErrNoRows) {
		return AgentDriverReportCursor{}, false, fmt.Errorf("read session %s teardown owner: %w", id, err)
	}
	found := err == nil
	if !found && !create {
		return AgentDriverReportCursor{}, false, nil
	}
	if run.RunID == "" && current != nil {
		run.PluginName, run.RunID, run.Seq, run.Route = current.PluginName, current.RunID, current.Seq, current.Route
	} else if run.RunID == "" {
		err = tx.QueryRow(`SELECT agent_driver_plugin_name, agent_driver_run_id, agent_driver_report_seq, agent_driver_route
			FROM sessions_with_runtime WHERE id = ?`, id).Scan(&run.PluginName, &run.RunID, &run.Seq, &run.Route)
		if err != nil && !errors.Is(err, sql.ErrNoRows) {
			return AgentDriverReportCursor{}, false, fmt.Errorf("read session %s driver owner: %w", id, err)
		}
	}
	if run.TerminalID == "" {
		run.TerminalID = terminalID
	}
	run.PluginName = strings.TrimSpace(run.PluginName)
	run.RunID = strings.TrimSpace(run.RunID)
	if _, err := tx.Exec(`INSERT INTO session_teardown_tombstones
		(session_id, requested_at, driver_plugin_name, driver_run_id, driver_report_seq, driver_terminal_id)
		VALUES (?, ?, ?, ?, ?, ?)
		ON CONFLICT(session_id) DO UPDATE SET requested_at = excluded.requested_at,
 driver_terminal_id = CASE WHEN session_teardown_tombstones.driver_terminal_id = '' THEN excluded.driver_terminal_id ELSE session_teardown_tombstones.driver_terminal_id END,
			driver_plugin_name = CASE WHEN session_teardown_tombstones.driver_run_id = '' THEN excluded.driver_plugin_name ELSE session_teardown_tombstones.driver_plugin_name END,
			driver_run_id = CASE WHEN session_teardown_tombstones.driver_run_id = '' THEN excluded.driver_run_id ELSE session_teardown_tombstones.driver_run_id END,
			driver_report_seq = CASE WHEN session_teardown_tombstones.driver_run_id = '' THEN excluded.driver_report_seq ELSE session_teardown_tombstones.driver_report_seq END`,
		id, now.Format(time.RFC3339Nano), run.PluginName, run.RunID, run.Seq, run.TerminalID); err != nil {
		return AgentDriverReportCursor{}, false, fmt.Errorf("persist session %s teardown owner: %w", id, err)
	}
	if err := tx.Commit(); err != nil {
		return AgentDriverReportCursor{}, false, fmt.Errorf("commit session %s teardown: %w", id, err)
	}
	return run, true, nil
}

func (s *Store) SessionTeardownIntentIDs() []protocol.SessionID {
	s.mu.RLock()
	defer s.mu.RUnlock()

	if s.db == nil {
		ids := make([]protocol.SessionID, 0, len(s.teardownIntents))
		for id := range s.teardownIntents {
			ids = append(ids, id)
		}
		return ids
	}

	rows, err := s.db.Query("SELECT session_id FROM session_teardown_tombstones")
	if err != nil {
		return nil
	}
	defer rows.Close()
	var ids []protocol.SessionID
	for rows.Next() {
		var id protocol.SessionID
		if rows.Scan(&id) == nil {
			ids = append(ids, id)
		}
	}
	return ids
}

func (s *Store) ClaimSessionTeardownDriverRun(id protocol.SessionID, runID string) (bool, error) {
	s.mu.Lock()
	defer s.mu.Unlock()

	if s.db == nil {
		intent := s.teardownIntents[id]
		if intent.DriverRun.RunID != runID || runID == "" {
			return false, nil
		}
		intent.DriverRun = AgentDriverReportCursor{}
		s.teardownIntents[id] = intent
		return true, nil
	}

	result, err := s.db.Exec(`UPDATE session_teardown_tombstones
		SET driver_plugin_name = '', driver_run_id = '', driver_report_seq = 0
		WHERE session_id = ? AND driver_run_id = ?`, id, runID)
	if err != nil {
		return false, fmt.Errorf("claim session %s teardown driver run: %w", id, err)
	}
	updated, err := result.RowsAffected()
	return err == nil && updated == 1, err
}

func (s *Store) CancelSessionTeardown(id protocol.SessionID) error {
	s.mu.Lock()
	defer s.mu.Unlock()

	if s.db == nil {
		delete(s.teardownIntents, id)
		return nil
	}
	_, err := s.db.Exec("DELETE FROM session_teardown_tombstones WHERE session_id = ?", id)
	return err
}

func (s *Store) ClearSessionIntentionalClose(id protocol.SessionID) {
	s.mu.Lock()
	defer s.mu.Unlock()

	if s.db == nil {
		delete(s.teardownIntents, id)
		return
	}

	_, err := s.db.Exec("DELETE FROM session_teardown_tombstones WHERE session_id = ?", id)
	if err != nil {
		log.Printf("[store] ClearSessionIntentionalClose: failed for session %s: %v", id, err)
	}
}

func (s *Store) GetAgentMetadata(id protocol.SessionID) string {
	s.mu.RLock()
	defer s.mu.RUnlock()

	if s.db == nil {
		return strings.TrimSpace(s.agentMetadata[id])
	}

	var metadata string
	q, _ := s.runtimeReadDBLocked(id)
	if err := q.QueryRow("SELECT agent_metadata FROM sessions_with_runtime WHERE id = ?", id).Scan(&metadata); err != nil {
		return ""
	}
	return strings.TrimSpace(metadata)
}

func (s *Store) ListAgentDriverRuns(pluginName string) []ActiveAgentDriverRun {
	s.mu.RLock()
	defer s.mu.RUnlock()

	pluginName = strings.TrimSpace(pluginName)
	if pluginName == "" {
		return nil
	}
	if s.db == nil {
		var runs []ActiveAgentDriverRun
		for sessionID, cursor := range s.agentDriverRuns {
			if cursor.PluginName != pluginName || strings.TrimSpace(cursor.RunID) == "" || s.sessions[sessionID] == nil {
				continue
			}
			runs = append(runs, ActiveAgentDriverRun{
				SessionID: sessionID,
				RunID:     strings.TrimSpace(cursor.RunID),
				Metadata:  strings.TrimSpace(s.agentMetadata[sessionID]),
				Seq:       cursor.Seq,
			})
		}
		sort.Slice(runs, func(i, j int) bool { return runs[i].SessionID < runs[j].SessionID })
		return runs
	}

	runs := queryAgentDriverRuns(s.db, pluginName)
	if s.hasMirror.Load() && s.mirrorDB != nil {
		runs = append(runs, queryAgentDriverRuns(s.mirrorDB, pluginName)...)
		sort.Slice(runs, func(i, j int) bool { return runs[i].SessionID < runs[j].SessionID })
	}
	return runs
}

func queryAgentDriverRuns(db *sql.DB, pluginName string) []ActiveAgentDriverRun {
	rows, err := db.Query(`
		SELECT id, agent_driver_run_id, agent_metadata, agent_driver_report_seq
		FROM sessions_with_runtime
		WHERE agent_driver_plugin_name = ? AND agent_driver_run_id <> '' AND closed_at = ''
		ORDER BY id`, pluginName)
	if err != nil {
		return nil
	}
	defer rows.Close()
	var runs []ActiveAgentDriverRun
	for rows.Next() {
		var run ActiveAgentDriverRun
		if err := rows.Scan(&run.SessionID, &run.RunID, &run.Metadata, &run.Seq); err != nil {
			return nil
		}
		run.RunID = strings.TrimSpace(run.RunID)
		run.Metadata = strings.TrimSpace(run.Metadata)
		runs = append(runs, run)
	}
	return runs
}

func (s *Store) ListPluginDriverRuns() []ActiveAgentDriverRun {
	s.mu.RLock()
	defer s.mu.RUnlock()

	if s.db == nil {
		var runs []ActiveAgentDriverRun
		for sessionID, cursor := range s.agentDriverRuns {
			if strings.TrimSpace(cursor.PluginName) == "" || strings.TrimSpace(cursor.RunID) == "" || s.sessions[sessionID] == nil {
				continue
			}
			runs = append(runs, ActiveAgentDriverRun{
				SessionID:  sessionID,
				RunID:      strings.TrimSpace(cursor.RunID),
				Metadata:   strings.TrimSpace(s.agentMetadata[sessionID]),
				Seq:        cursor.Seq,
				PluginName: strings.TrimSpace(cursor.PluginName),
			})
		}
		sort.Slice(runs, func(i, j int) bool { return runs[i].SessionID < runs[j].SessionID })
		return runs
	}

	runs := queryPluginDriverRuns(s.db)
	if s.hasMirror.Load() && s.mirrorDB != nil {
		runs = append(runs, queryPluginDriverRuns(s.mirrorDB)...)
		sort.Slice(runs, func(i, j int) bool { return runs[i].SessionID < runs[j].SessionID })
	}
	return runs
}

func queryPluginDriverRuns(db *sql.DB) []ActiveAgentDriverRun {
	rows, err := db.Query(`
		SELECT id, agent_driver_run_id, agent_metadata, agent_driver_report_seq, agent_driver_plugin_name
		FROM sessions_with_runtime
		WHERE agent_driver_plugin_name <> '' AND agent_driver_run_id <> '' AND closed_at = ''
		ORDER BY id`)
	if err != nil {
		return nil
	}
	defer rows.Close()
	var runs []ActiveAgentDriverRun
	for rows.Next() {
		var run ActiveAgentDriverRun
		if err := rows.Scan(&run.SessionID, &run.RunID, &run.Metadata, &run.Seq, &run.PluginName); err != nil {
			return nil
		}
		run.RunID = strings.TrimSpace(run.RunID)
		run.Metadata = strings.TrimSpace(run.Metadata)
		run.PluginName = strings.TrimSpace(run.PluginName)
		runs = append(runs, run)
	}
	return runs
}

func (s *Store) GetAgentDriverTranscriptPath(id protocol.SessionID) string {
	s.mu.RLock()
	defer s.mu.RUnlock()

	if s.db == nil {
		return strings.TrimSpace(s.agentDriverTranscripts[id])
	}
	var path string
	q, _ := s.runtimeReadDBLocked(id)
	if err := q.QueryRow(
		"SELECT agent_driver_transcript_path FROM sessions_with_runtime WHERE id = ?", id,
	).Scan(&path); err != nil {
		return ""
	}
	return strings.TrimSpace(path)
}

func (s *Store) GetAgentDriverRun(id protocol.SessionID) AgentDriverReportCursor {
	s.mu.RLock()
	defer s.mu.RUnlock()

	if s.db == nil {
		return s.agentDriverRuns[id]
	}
	gen, cached := s.sessionsGeneration()
	if cached {
		if cursor, ok := s.sessionRows.driver(id, gen); ok {
			return cursor
		}
	}
	var cursor AgentDriverReportCursor
	q, _ := s.runtimeReadDBLocked(id)
	if err := q.QueryRow(
		"SELECT agent_driver_plugin_name, agent_driver_run_id, agent_driver_report_seq, agent_driver_route FROM sessions_with_runtime WHERE id = ?",
		id,
	).Scan(&cursor.PluginName, &cursor.RunID, &cursor.Seq, &cursor.Route); err != nil {
		return AgentDriverReportCursor{}
	}
	cursor.PluginName = strings.TrimSpace(cursor.PluginName)
	cursor.RunID = strings.TrimSpace(cursor.RunID)
	if cached {
		s.sessionRows.putDriver(id, gen, cursor)
	}
	return cursor
}

const selectPRs = `SELECT id, host, repo, number, title, url, author, role, state, reason,
	muted, details_fetched, details_fetched_at,
	mergeable, mergeable_state, ci_status, review_status, head_sha, head_branch, comment_count,
	approved_by_me, heat_state, last_heat_activity_at, merge_queue_state, merge_queue_position
	FROM prs`

type PRChanges struct {
	Appeared    []string
	Updated     []string
	Disappeared []string
}

func queryPRRecords(tx *sql.Tx) ([]*protocol.PR, error) {
	rows, err := tx.Query(selectPRs + ` ORDER BY id`)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	var prs []*protocol.PR
	for rows.Next() {
		pr, err := scanPRRecord(rows)
		if err != nil {
			return nil, err
		}
		prs = append(prs, pr)
	}
	return prs, rows.Err()
}

func comparePRRecords(before, after []*protocol.PR) PRChanges {
	beforeByID := make(map[string]*protocol.PR, len(before))
	for _, pr := range before {
		beforeByID[pr.ID] = pr
	}
	var changes PRChanges
	for _, pr := range after {
		previous, existed := beforeByID[pr.ID]
		switch {
		case !existed:
			changes.Appeared = append(changes.Appeared, pr.ID)
		case !reflect.DeepEqual(previous, pr):
			changes.Updated = append(changes.Updated, pr.ID)
		}
		delete(beforeByID, pr.ID)
	}
	for _, pr := range before {
		if _, gone := beforeByID[pr.ID]; gone {
			changes.Disappeared = append(changes.Disappeared, pr.ID)
		}
	}
	return changes
}

func (s *Store) ReplacePRsOfHosts(prsByHost map[string][]*protocol.PR) (PRChanges, error) {
	s.mu.Lock()
	defer s.mu.Unlock()

	if s.db == nil {
		return PRChanges{}, nil
	}

	tx, err := s.db.Begin()
	if err != nil {
		return PRChanges{}, err
	}
	defer tx.Rollback()

	before, err := queryPRRecords(tx)
	if err != nil {
		return PRChanges{}, err
	}
	existing := make(map[string]*protocol.PR, len(before))
	for _, pr := range before {
		existing[pr.ID] = pr
	}

	for _, prs := range prsByHost {
		for _, pr := range prs {
			normalizePRIdentity(pr)
			if ex, ok := existing[pr.ID]; ok {
				pr.Muted = ex.Muted
				pr.ApprovedByMe = ex.ApprovedByMe
				if pr.Host == "" {
					pr.Host = ex.Host
				}
				if ex.DetailsFetched {
					pr.DetailsFetched = ex.DetailsFetched
					pr.DetailsFetchedAt = ex.DetailsFetchedAt
					pr.Mergeable = ex.Mergeable
					pr.MergeableState = ex.MergeableState
					pr.CIStatus = ex.CIStatus
					pr.ReviewStatus = ex.ReviewStatus
				}
				if protocol.Deref(pr.HeadSHA) == "" {
					pr.HeadSHA = ex.HeadSHA
				}
				if protocol.Deref(pr.HeadBranch) == "" {
					pr.HeadBranch = ex.HeadBranch
				}
				if pr.HeatState == nil || *pr.HeatState == protocol.HeatStateCold {
					pr.HeatState = ex.HeatState
					pr.LastHeatActivityAt = ex.LastHeatActivityAt
				}
			}

			if err := savePR(tx, pr); err != nil {
				return PRChanges{}, err
			}
			delete(existing, pr.ID)
		}
	}
	for id, pr := range existing {
		if _, observed := prsByHost[pr.Host]; !observed {
			continue
		}
		if _, err := tx.Exec("DELETE FROM prs WHERE id = ?", id); err != nil {
			return PRChanges{}, err
		}
	}
	after, err := queryPRRecords(tx)
	if err != nil {
		return PRChanges{}, err
	}
	if err := tx.Commit(); err != nil {
		return PRChanges{}, err
	}
	return comparePRRecords(before, after), nil
}

func (s *Store) ForgetPRsOfHostsOtherThan(hosts map[string]bool) ([]string, error) {
	s.mu.Lock()
	defer s.mu.Unlock()

	if s.db == nil {
		return nil, nil
	}

	tx, err := s.db.Begin()
	if err != nil {
		return nil, err
	}
	defer tx.Rollback()

	rows, err := tx.Query("SELECT id, host FROM prs")
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	var forgotten []string
	for rows.Next() {
		var id, host string
		if err := rows.Scan(&id, &host); err != nil {
			return nil, err
		}
		if !hosts[host] {
			forgotten = append(forgotten, id)
		}
	}
	if err := rows.Err(); err != nil {
		return nil, err
	}
	if err := rows.Close(); err != nil {
		return nil, err
	}
	for _, id := range forgotten {
		if _, err := tx.Exec("DELETE FROM prs WHERE id = ?", id); err != nil {
			return nil, err
		}
	}
	return forgotten, tx.Commit()
}

func (s *Store) AddPR(pr *protocol.PR) {
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.db == nil {
		return
	}
	tx, err := s.db.Begin()
	if err == nil {
		defer tx.Rollback()
		err = savePR(tx, pr)
		if err == nil {
			err = tx.Commit()
		}
	}
	if err != nil {
		log.Printf("[store] AddPR: %v", err)
	}
}

func savePR(tx *sql.Tx, pr *protocol.PR) error {
	normalizePRIdentity(pr)
	var mergeableVal *int
	if pr.Mergeable != nil {
		v := boolToInt(*pr.Mergeable)
		mergeableVal = &v
	}

	heatState := protocol.DerefOr(pr.HeatState, protocol.HeatStateCold)

	_, err := tx.Exec(`
		INSERT INTO prs (id, host, repo, number, title, url, author, role, state, reason, muted, details_fetched, details_fetched_at, mergeable, mergeable_state, ci_status, review_status, head_sha, head_branch, comment_count, approved_by_me, heat_state, last_heat_activity_at, merge_queue_state, merge_queue_position)
		VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
		ON CONFLICT(id) DO UPDATE SET
			host=excluded.host,
			repo=excluded.repo,
			number=excluded.number,
			title=excluded.title,
			url=excluded.url,
			author=excluded.author,
			role=excluded.role,
			state=excluded.state,
			reason=excluded.reason,
			muted=excluded.muted,
			details_fetched=excluded.details_fetched,
			details_fetched_at=excluded.details_fetched_at,
			mergeable=excluded.mergeable,
			mergeable_state=excluded.mergeable_state,
			ci_status=excluded.ci_status,
			review_status=excluded.review_status,
			head_sha=excluded.head_sha,
			head_branch=excluded.head_branch,
			comment_count=excluded.comment_count,
			approved_by_me=excluded.approved_by_me,
			heat_state=excluded.heat_state,
			last_heat_activity_at=excluded.last_heat_activity_at,
			merge_queue_state=excluded.merge_queue_state,
			merge_queue_position=excluded.merge_queue_position
		WHERE prs.host IS NOT excluded.host OR
			prs.repo IS NOT excluded.repo OR
			prs.number IS NOT excluded.number OR
			prs.title IS NOT excluded.title OR
			prs.url IS NOT excluded.url OR
			prs.author IS NOT excluded.author OR
			prs.role IS NOT excluded.role OR
			prs.state IS NOT excluded.state OR
			prs.reason IS NOT excluded.reason OR
			prs.muted IS NOT excluded.muted OR
			prs.details_fetched IS NOT excluded.details_fetched OR
			prs.details_fetched_at IS NOT excluded.details_fetched_at OR
			prs.mergeable IS NOT excluded.mergeable OR
			prs.mergeable_state IS NOT excluded.mergeable_state OR
			prs.ci_status IS NOT excluded.ci_status OR
			prs.review_status IS NOT excluded.review_status OR
			prs.head_sha IS NOT excluded.head_sha OR
			prs.head_branch IS NOT excluded.head_branch OR
			prs.comment_count IS NOT excluded.comment_count OR
			prs.approved_by_me IS NOT excluded.approved_by_me OR
			prs.heat_state IS NOT excluded.heat_state OR
			prs.last_heat_activity_at IS NOT excluded.last_heat_activity_at OR
			prs.merge_queue_state IS NOT excluded.merge_queue_state OR
			prs.merge_queue_position IS NOT excluded.merge_queue_position`,
		pr.ID, pr.Host, pr.Repo, pr.Number, pr.Title, pr.URL, pr.Author, string(pr.Role), pr.State, pr.Reason,
		boolToInt(pr.Muted), boolToInt(pr.DetailsFetched), nullPtrString(pr.DetailsFetchedAt),
		mergeableVal, nullPtrString(pr.MergeableState), nullPtrString(pr.CIStatus), nullPtrString(pr.ReviewStatus),
		nullPtrString(pr.HeadSHA), nullPtrString(pr.HeadBranch), protocol.Deref(pr.CommentCount), boolToInt(pr.ApprovedByMe),
		string(heatState), nullPtrString(pr.LastHeatActivityAt), nullPtrString(pr.MergeQueueState), nullPtrInt(pr.MergeQueuePosition),
	)
	return err
}

func (s *Store) ListPRs(stateFilter string) []*protocol.PR {
	s.mu.RLock()
	defer s.mu.RUnlock()

	if s.db == nil {
		return nil
	}

	var rows *sql.Rows
	var err error

	if stateFilter == "" {
		rows, err = s.db.Query(selectPRs)
	} else {
		rows, err = s.db.Query(selectPRs+` WHERE state = ?`, stateFilter)
	}
	if err != nil {
		return nil
	}
	defer rows.Close()

	var result []*protocol.PR
	for rows.Next() {
		pr := scanPR(rows)
		if pr != nil {
			result = append(result, pr)
		}
	}
	rows.Close()

	seen := s.prsLastSeenByUser()
	for _, pr := range result {
		if last, ok := seen[pr.ID]; ok {
			pr.HasNewChanges = last.differsFrom(pr)
		}
	}

	sort.Slice(result, func(i, j int) bool {
		return result[i].ID < result[j].ID
	})

	return result
}

type prLastSeen struct {
	sha          string
	commentCount int
	ciStatus     string
}

func (s *Store) prsLastSeenByUser() map[string]prLastSeen {
	seen := make(map[string]prLastSeen)
	rows, err := s.db.Query(`SELECT pr_id, last_seen_sha, last_seen_comment_count, last_seen_ci_status FROM pr_interactions`)
	if err != nil {
		log.Printf("[store] ListPRs: failed to read pr_interactions: %v", err)
		return seen
	}
	defer rows.Close()
	for rows.Next() {
		var prID string
		var sha, ciStatus sql.NullString
		var commentCount sql.NullInt64
		if err := rows.Scan(&prID, &sha, &commentCount, &ciStatus); err != nil {
			log.Printf("[store] ListPRs: failed to scan pr_interactions: %v", err)
			continue
		}
		seen[prID] = prLastSeen{sha: sha.String, commentCount: int(commentCount.Int64), ciStatus: ciStatus.String}
	}
	return seen
}

func (last prLastSeen) differsFrom(pr *protocol.PR) bool {
	headSHA := protocol.Deref(pr.HeadSHA)
	if headSHA != "" && last.sha != "" && headSHA != last.sha {
		return true
	}
	if protocol.Deref(pr.CommentCount) > last.commentCount {
		return true
	}
	ciStatus := protocol.Deref(pr.CIStatus)
	ciSettled := ciStatus == "success" || ciStatus == "failure"
	return (pr.Role == protocol.PRRoleAuthor || pr.ApprovedByMe) && last.ciStatus == "pending" && ciSettled
}

func (s *Store) ToggleMutePR(id string) {
	s.mu.Lock()
	defer s.mu.Unlock()

	if s.db == nil {
		return
	}

	_, err := s.db.Exec("UPDATE prs SET muted = NOT muted WHERE id = ?", id)
	if err != nil {
		log.Printf("[store] ToggleMutePR: failed for PR %s: %v", id, err)
	}
}

func (s *Store) GetPR(id string) *protocol.PR {
	s.mu.RLock()
	defer s.mu.RUnlock()

	if s.db == nil {
		return nil
	}

	row := s.db.QueryRow(selectPRs+` WHERE id = ?`, id)
	return scanPR(row)
}

func (s *Store) UpdatePRDetails(id string, mergeable *bool, mergeableState, ciStatus, reviewStatus, headSHA, headBranch string) (bool, error) {
	s.mu.Lock()
	defer s.mu.Unlock()

	if s.db == nil {
		return false, errors.New("PR details need a database")
	}

	var mergeableVal *int
	if mergeable != nil {
		v := boolToInt(*mergeable)
		mergeableVal = &v
	}
	now := time.Now().Format(time.RFC3339)

	tx, err := s.db.Begin()
	if err != nil {
		return false, fmt.Errorf("update details for %s: %w", id, err)
	}
	defer tx.Rollback()

	if _, err := tx.Exec(`UPDATE prs SET heat_state = ?, last_heat_activity_at = ? WHERE id = ? AND head_sha IS NOT NULL AND head_sha != '' AND head_sha IS NOT ?`,
		protocol.HeatStateHot, now, id, headSHA); err != nil {
		return false, fmt.Errorf("heat %s on a new head: %w", id, err)
	}
	if _, err := tx.Exec(`UPDATE prs SET details_fetched_at = ? WHERE id = ?`, now, id); err != nil {
		return false, fmt.Errorf("stamp details for %s: %w", id, err)
	}
	result, err := tx.Exec(`UPDATE prs SET details_fetched = 1, mergeable = ?1, mergeable_state = ?2, ci_status = ?3, review_status = ?4, head_sha = ?5, head_branch = ?6
		WHERE id = ?7 AND NOT (details_fetched = 1 AND mergeable IS ?1 AND mergeable_state IS ?2 AND ci_status IS ?3 AND review_status IS ?4 AND head_sha IS ?5 AND head_branch IS ?6)`,
		mergeableVal, mergeableState, ciStatus, reviewStatus, headSHA, headBranch, id)
	if err != nil {
		return false, fmt.Errorf("update details for %s: %w", id, err)
	}
	updated, err := result.RowsAffected()
	if err != nil {
		return false, fmt.Errorf("update details for %s: %w", id, err)
	}
	if err := tx.Commit(); err != nil {
		return false, fmt.Errorf("update details for %s: %w", id, err)
	}
	return updated == 1, nil
}

func (s *Store) ListPRsByRepo(repo string) []*protocol.PR {
	s.mu.RLock()
	defer s.mu.RUnlock()

	if s.db == nil {
		return nil
	}

	rows, err := s.db.Query(selectPRs+` WHERE repo = ?`, repo)
	if err != nil {
		return nil
	}
	defer rows.Close()

	var result []*protocol.PR
	for rows.Next() {
		pr := scanPR(rows)
		if pr != nil {
			result = append(result, pr)
		}
	}
	return result
}

func (s *Store) ListPRsByRepoHost(repo, host string) []*protocol.PR {
	s.mu.RLock()
	defer s.mu.RUnlock()

	if s.db == nil {
		return nil
	}

	rows, err := s.db.Query(selectPRs+` WHERE repo = ? AND host = ?`, repo, host)
	if err != nil {
		return nil
	}
	defer rows.Close()

	var result []*protocol.PR
	for rows.Next() {
		pr := scanPR(rows)
		if pr != nil {
			result = append(result, pr)
		}
	}
	return result
}

func (s *Store) GetRepoState(repo string) *protocol.RepoState {
	s.mu.RLock()
	defer s.mu.RUnlock()

	if s.db == nil {
		return nil
	}

	var state protocol.RepoState
	var muted, collapsed int

	err := s.db.QueryRow("SELECT repo, muted, collapsed FROM repos WHERE repo = ?", repo).Scan(
		&state.Repo, &muted, &collapsed,
	)
	if err != nil {
		return nil
	}

	state.Muted = muted == 1
	state.Collapsed = collapsed == 1
	return &state
}

func (s *Store) ToggleMuteRepo(repo string) {
	s.mu.Lock()
	defer s.mu.Unlock()

	if s.db == nil {
		return
	}

	s.execLog("INSERT OR IGNORE INTO repos (repo, muted, collapsed) VALUES (?, 0, 0)", repo)
	s.execLog("UPDATE repos SET muted = NOT muted WHERE repo = ?", repo)
}

func (s *Store) SetRepoCollapsed(repo string, collapsed bool) {
	s.mu.Lock()
	defer s.mu.Unlock()

	if s.db == nil {
		return
	}

	s.execLog("INSERT OR IGNORE INTO repos (repo, muted, collapsed) VALUES (?, 0, 0)", repo)
	s.execLog("UPDATE repos SET collapsed = ? WHERE repo = ?", boolToInt(collapsed), repo)
}

func (s *Store) ListRepoStates() []*protocol.RepoState {
	s.mu.RLock()
	defer s.mu.RUnlock()

	if s.db == nil {
		return nil
	}

	rows, err := s.db.Query("SELECT repo, muted, collapsed FROM repos")
	if err != nil {
		return nil
	}
	defer rows.Close()

	var result []*protocol.RepoState
	for rows.Next() {
		var state protocol.RepoState
		var muted, collapsed int

		err := rows.Scan(&state.Repo, &muted, &collapsed)
		if err != nil {
			continue
		}

		state.Muted = muted == 1
		state.Collapsed = collapsed == 1
		result = append(result, &state)
	}
	return result
}

func (s *Store) ToggleMuteAuthor(author string) {
	s.mu.Lock()
	defer s.mu.Unlock()

	if s.db == nil {
		return
	}

	s.execLog("INSERT OR IGNORE INTO authors (author, muted) VALUES (?, 0)", author)
	s.execLog("UPDATE authors SET muted = NOT muted WHERE author = ?", author)
}

func (s *Store) ListAuthorStates() []*protocol.AuthorState {
	s.mu.RLock()
	defer s.mu.RUnlock()

	if s.db == nil {
		return nil
	}

	rows, err := s.db.Query("SELECT author, muted FROM authors")
	if err != nil {
		return nil
	}
	defer rows.Close()

	var result []*protocol.AuthorState
	for rows.Next() {
		var state protocol.AuthorState
		var muted int

		err := rows.Scan(&state.Author, &muted)
		if err != nil {
			continue
		}

		state.Muted = muted == 1
		result = append(result, &state)
	}
	return result
}

func (s *Store) MarkPRVisited(prID string) {
	s.mu.Lock()
	defer s.mu.Unlock()

	if s.db == nil {
		return
	}

	var headSHA, ciStatus sql.NullString
	var commentCount int
	err := s.db.QueryRow("SELECT head_sha, comment_count, ci_status FROM prs WHERE id = ?", prID).Scan(&headSHA, &commentCount, &ciStatus)
	if err != nil {
		return
	}

	now := time.Now().Format(time.RFC3339)
	s.execLog(`
		INSERT INTO pr_interactions (pr_id, last_visited_at, last_seen_sha, last_seen_comment_count, last_seen_ci_status)
		VALUES (?, ?, ?, ?, ?)
		ON CONFLICT(pr_id) DO UPDATE SET
			last_visited_at = excluded.last_visited_at,
			last_seen_sha = excluded.last_seen_sha,
			last_seen_comment_count = excluded.last_seen_comment_count,
			last_seen_ci_status = excluded.last_seen_ci_status`,
		prID, now, headSHA.String, commentCount, ciStatus.String,
	)
}

func (s *Store) MarkPRApproved(prID string) {
	s.mu.Lock()
	defer s.mu.Unlock()

	if s.db == nil {
		return
	}

	var headSHA, ciStatus sql.NullString
	var commentCount int
	err := s.db.QueryRow("SELECT head_sha, comment_count, ci_status FROM prs WHERE id = ?", prID).Scan(&headSHA, &commentCount, &ciStatus)
	if err != nil {
		return
	}

	now := time.Now().Format(time.RFC3339)
	s.execLog(`
		INSERT INTO pr_interactions (pr_id, last_visited_at, last_approved_at, last_seen_sha, last_seen_comment_count, last_seen_ci_status)
		VALUES (?, ?, ?, ?, ?, ?)
		ON CONFLICT(pr_id) DO UPDATE SET
			last_visited_at = excluded.last_visited_at,
			last_approved_at = excluded.last_approved_at,
			last_seen_sha = excluded.last_seen_sha,
			last_seen_comment_count = excluded.last_seen_comment_count,
			last_seen_ci_status = excluded.last_seen_ci_status`,
		prID, now, now, headSHA.String, commentCount, ciStatus.String,
	)

	s.execLog("UPDATE prs SET approved_by_me = 1 WHERE id = ?", prID)
}

func (s *Store) SetPRHot(prID string) {
	s.mu.Lock()
	defer s.mu.Unlock()

	if s.db == nil {
		return
	}

	now := time.Now().Format(time.RFC3339)
	s.execLog(`UPDATE prs SET heat_state = ?, last_heat_activity_at = ? WHERE id = ?`,
		protocol.HeatStateHot, now, prID)
}

func (s *Store) DecayHeatStates() {
	s.mu.Lock()
	defer s.mu.Unlock()

	if s.db == nil {
		return
	}

	now := time.Now()
	warmThreshold := now.Add(-protocol.HeatHotDuration).Format(time.RFC3339)
	coldThreshold := now.Add(-protocol.HeatWarmDuration).Format(time.RFC3339)

	s.execLog(`UPDATE prs SET heat_state = ? WHERE heat_state = ? AND last_heat_activity_at < ?`,
		protocol.HeatStateWarm, protocol.HeatStateHot, warmThreshold)

	s.execLog(`UPDATE prs SET heat_state = ? WHERE heat_state = ? AND last_heat_activity_at < ?`,
		protocol.HeatStateCold, protocol.HeatStateWarm, coldThreshold)
}

func (s *Store) GetPRsNeedingDetailRefresh() []*protocol.PR {
	s.mu.RLock()
	defer s.mu.RUnlock()

	if s.db == nil {
		return nil
	}

	mutedRepos := make(map[string]bool)
	repoRows, err := s.db.Query("SELECT repo FROM repos WHERE muted = 1")
	if err != nil {
		log.Printf("[store] GetPRsNeedingDetailRefresh: failed to query muted repos: %v", err)
	} else {
		defer repoRows.Close()
		for repoRows.Next() {
			var repo string
			if err := repoRows.Scan(&repo); err != nil {
				log.Printf("[store] GetPRsNeedingDetailRefresh: failed to scan repo: %v", err)
				continue
			}
			mutedRepos[repo] = true
		}
	}

	now := time.Now()
	var result []*protocol.PR

	rows, err := s.db.Query(selectPRs + ` WHERE muted = 0`)
	if err != nil {
		return nil
	}
	defer rows.Close()

	for rows.Next() {
		pr := scanPR(rows)
		if pr == nil {
			continue
		}

		if mutedRepos[pr.Repo] {
			continue
		}

		detailsFetchedAt := protocol.Timestamp(protocol.Deref(pr.DetailsFetchedAt)).Time()
		elapsed := now.Sub(detailsFetchedAt)
		needsRefresh := false

		heatState := protocol.DerefOr(pr.HeatState, protocol.HeatStateCold)
		switch heatState {
		case protocol.HeatStateHot:
			needsRefresh = elapsed > protocol.HeatHotInterval
		case protocol.HeatStateWarm:
			needsRefresh = elapsed > protocol.HeatWarmInterval
		default:
			needsRefresh = elapsed > protocol.HeatColdInterval
		}

		if !pr.DetailsFetched {
			needsRefresh = true
		}

		if needsRefresh {
			result = append(result, pr)
		}
	}

	return result
}

func (s *Store) GetSetting(key string) string {
	s.mu.RLock()
	defer s.mu.RUnlock()

	if s.db == nil {
		return ""
	}
	return s.settings[key]
}

func (s *Store) SetSetting(key, value string) {
	if err := s.SetSettingChecked(key, value); err != nil {
		log.Printf("[store] SetSetting: %v", err)
	}
}

func (s *Store) SetSettingChecked(key, value string, facts ...BusEvent) error {
	s.mu.Lock()
	defer s.mu.Unlock()

	if s.db == nil {
		return errors.New("settings database is unavailable")
	}
	if s.hasMirroredSettingLocked(key) {
		return fmt.Errorf("set setting %q: cannot write copied settings row %s", key, key)
	}

	if s.machineDB != nil && isMachineSetting(key) {
		if _, err := s.machineDB.Exec(`INSERT OR REPLACE INTO machine_settings (key, value) VALUES (?, ?)`, key, value); err != nil {
			return fmt.Errorf("set setting %q: %w", key, err)
		}
		if len(facts) > 0 {
			if _, err := appendBusEventsWith(s.db, facts, time.Now()); err != nil {
				return fmt.Errorf("set setting %q: %w", key, err)
			}
		}
		s.settings[key] = value
		return nil
	}

	if len(facts) == 0 {
		_, err := s.db.Exec(`
			INSERT OR REPLACE INTO settings (key, value) VALUES (?, ?)`,
			key, value)
		if err != nil {
			return fmt.Errorf("set setting %q: %w", key, err)
		}
		s.settings[key] = value
		return nil
	}
	tx, err := s.db.Begin()
	if err != nil {
		return fmt.Errorf("set setting %q: %w", key, err)
	}
	defer func() { _ = tx.Rollback() }()
	if _, err := tx.Exec(`INSERT OR REPLACE INTO settings (key, value) VALUES (?, ?)`, key, value); err != nil {
		return fmt.Errorf("set setting %q: %w", key, err)
	}
	if _, err := appendBusEventsWith(tx, facts, time.Now()); err != nil {
		return fmt.Errorf("set setting %q: %w", key, err)
	}
	if err := tx.Commit(); err != nil {
		return fmt.Errorf("set setting %q: %w", key, err)
	}
	s.settings[key] = value
	return nil
}

func (s *Store) DeleteSetting(key string) {
	s.mu.Lock()
	defer s.mu.Unlock()

	if s.db == nil || s.hasMirroredSettingLocked(key) {
		return
	}

	if s.machineDB != nil && isMachineSetting(key) {
		if _, err := s.machineDB.Exec(`DELETE FROM machine_settings WHERE key = ?`, key); err != nil {
			log.Printf("[store] DeleteSetting %q: %v", key, err)
			return
		}
		delete(s.settings, key)
		return
	}

	query := `DELETE FROM settings WHERE key = ?`
	if s.machineDB == nil {
		query += ` AND copied_from = ''`
	}
	if _, err := s.db.Exec(query, key); err != nil {
		log.Printf("[store] DeleteSetting %q: %v", key, err)
		return
	}
	delete(s.settings, key)
}

func (s *Store) GetAllSettings() map[string]string {
	s.mu.RLock()
	defer s.mu.RUnlock()

	result := make(map[string]string, len(s.settings))
	for key, value := range s.settings {
		result[key] = value
	}
	return result
}

func readSettings(db *sql.DB) (map[string]string, map[string]map[string]string, error) {
	rows, err := db.Query("SELECT * FROM settings")
	if err != nil {
		return nil, nil, fmt.Errorf("read settings: %w", err)
	}
	defer rows.Close()
	columns, err := rows.Columns()
	if err != nil {
		return nil, nil, err
	}
	settings := make(map[string]string)
	copies := make(map[string]map[string]string)
	for rows.Next() {
		var key string
		var value, origin sql.NullString
		targets := []any{&key, &value}
		if len(columns) == 3 {
			targets = append(targets, &origin)
		}
		if err := rows.Scan(targets...); err != nil {
			return nil, nil, fmt.Errorf("read settings: %w", err)
		}
		home := origin.String
		if home == "" {
			settings[key] = value.String
		} else {
			if copies[home] == nil {
				copies[home] = make(map[string]string)
			}
			copies[home][key] = value.String
		}
	}
	return settings, copies, rows.Err()
}

func (s *Store) CopiedSetting(key, home string) string {
	s.mu.RLock()
	defer s.mu.RUnlock()
	return s.settingCopies[home][key]
}

func (s *Store) CopiedSettings(home string) map[string]string {
	s.mu.RLock()
	defer s.mu.RUnlock()
	result := make(map[string]string, len(s.settingCopies[home]))
	for key, value := range s.settingCopies[home] {
		result[key] = value
	}
	return result
}

func recentLocationTarget(path string) (string, string) {
	for dir := filepath.Clean(path); ; {
		if _, err := os.Lstat(filepath.Join(dir, ".git")); err == nil {
			if mainRepo := git.GetMainRepoFromWorktree(dir); mainRepo != "" {
				return mainRepo, mainRepo
			}
			return path, dir
		}
		parent := filepath.Dir(dir)
		if parent == dir {
			return path, ""
		}
		dir = parent
	}
}

func resolveRecentLocationPath(path string) string {
	resolved, _ := recentLocationTarget(path)
	return resolved
}

func frecencyScore(useCount int, lastSeen string, now time.Time) float64 {
	count := float64(useCount)
	t, err := time.Parse(time.RFC3339, lastSeen)
	if err != nil {
		return count * 0.25
	}
	switch age := now.Sub(t); {
	case age < time.Hour:
		return count * 4
	case age < 24*time.Hour:
		return count * 2
	case age < 7*24*time.Hour:
		return count * 0.5
	default:
		return count * 0.25
	}
}

type recentLocationKey struct{ profileID, host, path string }

func (s *Store) UpsertRecentLocation(profileID, host, path, repoRoot string) {
	if profileID == "" {
		return
	}
	if host == s.MachineID() {
		path, repoRoot = resolveRecentLocationPath(path), ""
	}
	key := recentLocationKey{profileID, host, path}

	s.mu.Lock()
	defer s.mu.Unlock()

	now := time.Now().Format(time.RFC3339)
	if s.db == nil {
		if s.recentLocations == nil {
			s.recentLocations = make(map[recentLocationKey]*protocol.RecentLocation)
		}
		if existing := s.recentLocations[key]; existing != nil {
			existing.LastSeen = now
			existing.UseCount++
			existing.RepoRoot = nonEmptyPtr(repoRoot)
			return
		}
		s.recentLocations[key] = &protocol.RecentLocation{
			Host:     s.WireHost(host),
			Path:     path,
			RepoRoot: nonEmptyPtr(repoRoot),
			LastSeen: now,
			UseCount: 1,
		}
		return
	}

	s.execLog(`
		INSERT INTO recent_locations (profile_id, host, path, repo_root, last_seen, use_count)
		VALUES (?, ?, ?, NULLIF(?, ''), ?, 1)
		ON CONFLICT(profile_id, host, path) DO UPDATE SET
			repo_root = excluded.repo_root,
			last_seen = excluded.last_seen,
			use_count = use_count + 1`,
		profileID, host, path, repoRoot, now)
}

func nonEmptyPtr(value string) *string {
	if value == "" {
		return nil
	}
	return protocol.Ptr(value)
}

func (s *Store) GetRecentLocations(profileID string, limit int, homeOnly bool) []*protocol.RecentLocation {
	if profileID == "" {
		return nil
	}
	return s.getRecentLocations(profileID, limit, homeOnly)
}

func (s *Store) GetAllRecentLocations(limit int, homeOnly bool) []*protocol.RecentLocation {
	return s.getRecentLocations("", limit, homeOnly)
}

func (s *Store) getRecentLocations(profileID string, limit int, homeOnly bool) []*protocol.RecentLocation {
	if limit <= 0 {
		limit = 20
	}

	s.mu.RLock()
	var raw []*protocol.RecentLocation
	if s.db == nil {
		raw = make([]*protocol.RecentLocation, 0, len(s.recentLocations))
		for key, loc := range s.recentLocations {
			if profileID != "" && key.profileID != profileID {
				continue
			}
			if homeOnly && key.host != s.MachineID() {
				continue
			}
			cloned := *loc
			raw = append(raw, &cloned)
		}
	} else {
		var (
			rows *sql.Rows
			err  error
		)
		if profileID != "" {
			rows, err = s.db.Query(`
				SELECT host, path, COALESCE(repo_root, ''), last_seen, use_count
				FROM recent_locations
				WHERE profile_id = ? AND (host = ? OR NOT ?)`, profileID, s.MachineID(), homeOnly)
		} else {
			rows, err = s.db.Query(`
				SELECT host, path, COALESCE(repo_root, ''), last_seen, use_count
				FROM recent_locations
				WHERE host = ? OR NOT ?`, s.MachineID(), homeOnly)
		}
		if err != nil {
			s.mu.RUnlock()
			return nil
		}
		for rows.Next() {
			var loc protocol.RecentLocation
			var host, repoRoot string
			if err := rows.Scan(&host, &loc.Path, &repoRoot, &loc.LastSeen, &loc.UseCount); err != nil {
				continue
			}
			loc.Host, loc.RepoRoot = s.WireHost(host), nonEmptyPtr(repoRoot)
			raw = append(raw, &loc)
		}
		rows.Close()
	}
	s.mu.RUnlock()

	var missingHere []string
	merged := make(map[HostPath]*protocol.RecentLocation, len(raw))
	for _, loc := range raw {
		if loc.Host == nil {
			if _, err := os.Stat(loc.Path); os.IsNotExist(err) {
				missingHere = append(missingHere, loc.Path)
				continue
			}
			resolved, repoRoot := recentLocationTarget(loc.Path)
			loc.Path, loc.RepoRoot = resolved, nonEmptyPtr(repoRoot)
		}
		key := HostPath{Host: protocol.Deref(loc.Host), Path: loc.Path}
		if existing := merged[key]; existing != nil {
			existing.UseCount += loc.UseCount
			if loc.LastSeen > existing.LastSeen {
				existing.LastSeen = loc.LastSeen
			}
			continue
		}
		merged[key] = loc
	}

	result := make([]*protocol.RecentLocation, 0, len(merged))
	for _, loc := range merged {
		result = append(result, loc)
	}
	now := time.Now()
	sort.Slice(result, func(i, j int) bool {
		si := frecencyScore(result[i].UseCount, result[i].LastSeen, now)
		sj := frecencyScore(result[j].UseCount, result[j].LastSeen, now)
		if si != sj {
			return si > sj
		}
		if result[i].LastSeen != result[j].LastSeen {
			return result[i].LastSeen > result[j].LastSeen
		}
		if result[i].Path != result[j].Path {
			return result[i].Path < result[j].Path
		}
		return protocol.Deref(result[i].Host) < protocol.Deref(result[j].Host)
	})
	if len(result) > limit {
		result = result[:limit]
	}

	if len(missingHere) > 0 && s.db != nil {
		go func() {
			s.mu.Lock()
			defer s.mu.Unlock()
			for _, path := range missingHere {
				if profileID != "" {
					s.execLog("DELETE FROM recent_locations WHERE profile_id = ? AND host = ? AND path = ?", profileID, s.MachineID(), path)
				} else {
					s.execLog("DELETE FROM recent_locations WHERE host = ? AND path = ?", s.MachineID(), path)
				}
			}
		}()
	}

	return result
}

func boolToInt(b bool) int {
	if b {
		return 1
	}
	return 0
}

func nullPtrString[T ~string](s *T) interface{} {
	if s == nil || *s == "" {
		return nil
	}
	return *s
}

func nullPtrInt(n *int) interface{} {
	if n == nil {
		return nil
	}
	return *n
}

func normalizePRIdentity(pr *protocol.PR) {
	if pr == nil {
		return
	}

	if pr.Host == "" || !strings.Contains(pr.ID, ":") {
		if host, repo, number, err := protocol.ParsePRID(pr.ID); err == nil {
			if pr.Host == "" {
				pr.Host = host
			}
			if pr.Repo == "" {
				pr.Repo = repo
			}
			if pr.Number == 0 {
				pr.Number = number
			}
			if !strings.Contains(pr.ID, ":") {
				pr.ID = protocol.FormatPRID(pr.Host, pr.Repo, pr.Number)
			}
		}
	}

	if pr.Host == "" {
		pr.Host = "github.com"
	}
	if pr.ID == "" && pr.Repo != "" && pr.Number != 0 {
		pr.ID = protocol.FormatPRID(pr.Host, pr.Repo, pr.Number)
	}
}

func scanPR(row interface{ Scan(...any) error }) *protocol.PR {
	pr, _ := scanPRRecord(row)
	return pr
}

func scanPRRecord(row interface{ Scan(...any) error }) (*protocol.PR, error) {
	var pr protocol.PR
	var muted, detailsFetched, approvedByMe int
	var detailsFetchedAt, mergeableState, ciStatus, reviewStatus, headSHA, headBranch sql.NullString
	var heatState, lastHeatActivityAt sql.NullString
	var mergeable, mergeQueuePosition sql.NullInt64
	var mergeQueueState sql.NullString
	var commentCount int

	err := row.Scan(
		&pr.ID, &pr.Host, &pr.Repo, &pr.Number, &pr.Title, &pr.URL, &pr.Author, &pr.Role, &pr.State, &pr.Reason,
		&muted, &detailsFetched, &detailsFetchedAt,
		&mergeable, &mergeableState, &ciStatus, &reviewStatus,
		&headSHA, &headBranch, &commentCount, &approvedByMe,
		&heatState, &lastHeatActivityAt, &mergeQueueState, &mergeQueuePosition,
	)
	if err != nil {
		return nil, err
	}

	if mergeQueueState.Valid {
		pr.MergeQueueState = protocol.Ptr(mergeQueueState.String)
	}
	pr.MergeQueuePosition = nullableInt(mergeQueuePosition)
	pr.Muted = muted == 1
	pr.DetailsFetched = detailsFetched == 1
	if detailsFetchedAt.Valid {
		pr.DetailsFetchedAt = protocol.Ptr(detailsFetchedAt.String)
	}
	if mergeable.Valid {
		m := mergeable.Int64 == 1
		pr.Mergeable = &m
	}
	if mergeableState.Valid {
		pr.MergeableState = protocol.Ptr(mergeableState.String)
	}
	if ciStatus.Valid {
		pr.CIStatus = protocol.Ptr(ciStatus.String)
	}
	if reviewStatus.Valid {
		pr.ReviewStatus = protocol.Ptr(reviewStatus.String)
	}
	if headSHA.Valid {
		pr.HeadSHA = protocol.Ptr(headSHA.String)
	}
	if headBranch.Valid {
		pr.HeadBranch = protocol.Ptr(headBranch.String)
	}
	pr.CommentCount = protocol.Ptr(commentCount)
	pr.ApprovedByMe = approvedByMe == 1
	if heatState.Valid && heatState.String != "" {
		hs := protocol.HeatState(heatState.String)
		pr.HeatState = &hs
	} else {
		pr.HeatState = protocol.Ptr(protocol.HeatStateCold)
	}
	if lastHeatActivityAt.Valid {
		pr.LastHeatActivityAt = protocol.Ptr(lastHeatActivityAt.String)
	}

	normalizePRIdentity(&pr)
	return &pr, nil
}
