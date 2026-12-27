package store

import (
	"database/sql"
	"errors"
	"fmt"
	"log"
	"strings"
	"sync"
	"time"

	"github.com/victorarias/attn/internal/sessioncost"
	"github.com/victorarias/attn/internal/stepclock"

	"github.com/victorarias/attn/internal/protocol"
)

type Store struct {
	mu      sync.RWMutex
	home    *HomeStore
	machine *MachineStore
	mirror  *MirrorStore

	sessions         map[protocol.SessionID]*protocol.Session
	turnStamps       map[protocol.SessionID]TurnStamps
	sessionCosts     map[protocol.SessionID]sessioncost.Checkpoint
	agentDriverRuns  map[protocol.SessionID]AgentDriverReportCursor
	sessionCloses    map[protocol.SessionID]sessionCloseMark
	agentMetadata    map[protocol.SessionID]string
	touchedAt        map[protocol.SessionID]time.Time
	costMu           sync.Mutex
	liveCosts        map[protocol.SessionID]*sessionCostEntry
	profilesSeq      int64
	profileMoves     map[string]*moveBatch
	emptyDesktop     func(emptiedAt time.Time)
	terminalBindings func([]TerminalBinding)
	keychainOf       string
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
	homeSettings, copies, err := readSettings(db)
	if err != nil {
		closeAll()
		return nil, err
	}
	var machineSettings map[string]string
	if machineDB != nil {
		machineSettings, err = readMachineSettings(machineDB)
		if err != nil {
			closeAll()
			return nil, err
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
	s := &Store{}
	s.home = &HomeStore{
		mu:           &s.mu,
		db:           db,
		dbPath:       dbPath,
		durable:      durable,
		writes:       writes,
		settings:     homeSettings,
		carrySecrets: s.carryKeychainSecrets,
	}
	s.machine = &MachineStore{
		db:        machineDB,
		fallback:  db,
		machineID: machineID,
		settings:  machineSettings,
	}
	s.mirror = &MirrorStore{
		mu:               &s.mu,
		db:               mirrorDB,
		homeDBPath:       dbPath,
		durable:          durable,
		writes:           writes,
		sessions:         make(map[protocol.SessionID]bool),
		runtimes:         make(map[protocol.SessionID]bool),
		settings:         make(map[string]string),
		legacyCopies:     copies,
		copiedSessionSeq: make(map[string]int),
		hooks: mirrorStoreHooks{
			saveUnsavedSessionCostTx: s.saveUnsavedSessionCostTx,
			forgetSessionCost:        s.forgetSessionCost,
			clearAnalyticsOutbox: func() error {
				if s.home.db == nil {
					return nil
				}
				_, err := clearAnalyticsOutbox(s.home.db)
				return err
			},
			homeSettingLocked:        s.homeSettingLocked,
			announceTerminalBindings: s.announceTerminalBindingsLocked,
		},
	}
	if mirrorDB != nil {
		if err := s.mirror.reloadStateLocked(); err != nil {
			closeAll()
			return nil, err
		}
	}
	return s, nil
}

func (s *Store) sessionReadDBLocked(id protocol.SessionID) (*sql.DB, bool) {
	if db := s.mirror.sessionDBLocked(id); db != nil {
		return db, true
	}
	return s.home.db, false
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

func (s *Store) Close() error {
	if s.home.db != nil {
		s.flushSessionCosts()
		return errors.Join(s.mirror.Close(), s.machine.Close(), s.home.Close())
	}
	return nil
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

var sessionOwnedTables = []string{
	"session_runtime",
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

	if s.home.db == nil {
		delete(s.sessions, id)
		delete(s.sessionCloses, id)
		delete(s.turnStamps, id)
		delete(s.agentDriverRuns, id)
		delete(s.agentMetadata, id)
		delete(s.sessionCosts, id)
		return nil
	}
	if s.mirror.hasSessionLocked(id) {
		return nil
	}
	factName := ""
	if len(closedAskFact) > 0 {
		factName = closedAskFact[0]
	}
	asks, err := deleteSessionRows(s.home.db, id, factName)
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
	if err := deleteBotVersions(tx, "session_id", string(id)); err != nil {
		return nil, fmt.Errorf("drop bot_versions: %w", err)
	}
	asks, err := closeSessionAsks(tx, id)
	if err != nil {
		return nil, err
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
	if err := appendFactsForIDs(tx, closedAskFact, asks, stepclock.Process().Wall()); err != nil {
		return nil, err
	}
	if err := tx.Commit(); err != nil {
		return nil, err
	}
	return asks, nil
}

func (s *Store) GetSetting(key string) string {
	if s.machine.HandlesSetting(key) {
		val, _ := s.machine.GetSetting(key)
		return val
	}
	return s.home.GetSetting(key)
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

func boolToInt(b bool) int {
	if b {
		return 1
	}
	return 0
}
