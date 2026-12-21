package store

import (
	"database/sql"
	"errors"
	"log"
	"time"

	"github.com/victorarias/attn/internal/git"
	"github.com/victorarias/attn/internal/protocol"
)

type SessionRuntimeState struct {
	Live                       bool
	State                      protocol.SessionState
	Since                      time.Time
	Updated                    time.Time
	Turn                       TurnStamps
	LastModelRequestAt         time.Time
	Driver                     AgentDriverReportCursor
	DriverMetadata             string
	DriverTranscript           string
	Branch                     git.BranchInfo
	HarnessTitle               string
	LastSeen                   time.Time
	PullRequests               string
	ConversationNativeID       string
	ConversationTranscriptPath string
	ServerCompletion           int64
	Background                 string
	NotificationStop           bool
}

func (s *Store) SaveSessionRuntime(id protocol.SessionID, state SessionRuntimeState) bool {
	_, ok := s.SaveSessionRuntimeWithFacts(id, state, nil, time.Time{})
	return ok
}

func (s *Store) MarkSessionRecoverable(id protocol.SessionID, at time.Time) error {
	s.mu.Lock()
	defer s.mu.Unlock()
	stamp := string(protocol.NewTimestamp(at))
	if s.db == nil {
		if session := s.sessions[id]; session != nil {
			session.State = protocol.SessionStateRecoverable
			session.StateSince = stamp
			session.StateUpdatedAt = stamp
		}
		if s.runtimeRecords == nil {
			s.runtimeRecords = make(map[protocol.SessionID]SessionRuntimeRecords)
		}
		rec := s.runtimeRecords[id]
		rec.Live = false
		s.runtimeRecords[id] = rec
		return nil
	}
	_, err := s.db.Exec(`INSERT INTO session_runtime (session_id, state, state_since, state_updated_at, live)
		VALUES (?, ?, ?, ?, 0)
		ON CONFLICT(session_id) DO UPDATE SET
			state = excluded.state,
			state_since = excluded.state_since,
			state_updated_at = excluded.state_updated_at,
			live = 0`, id, string(protocol.SessionStateRecoverable), stamp, stamp)
	return err
}

func notifyRuntimeCommit(callbacks []func()) {
	for _, fn := range callbacks {
		if fn != nil {
			fn()
		}
	}
}

func (s *Store) SaveSessionRuntimeWithFacts(id protocol.SessionID, state SessionRuntimeState, facts []BusEvent, now time.Time, onCommit ...func()) (bool, bool) {
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.db == nil {
		session := s.sessions[id]
		if session == nil {
			return false, false
		}
		session.State = state.State
		session.StateSince = string(protocol.NewTimestamp(state.Since))
		session.StateUpdatedAt = string(protocol.NewTimestamp(state.Updated))
		labels := s.sessionLabels[id]
		labels.HarnessTitle = state.HarnessTitle
		s.sessionLabels[id] = labels
		session.Label = labels.shown(id, session.Directory, session.Agent)
		session.Branch = nil
		if state.Branch.Branch != "" {
			session.Branch = protocol.Ptr(state.Branch.Branch)
		}
		session.IsWorktree = protocol.Ptr(state.Branch.IsWorktree)
		session.MainRepo = nil
		if state.Branch.MainRepo != "" {
			session.MainRepo = protocol.Ptr(state.Branch.MainRepo)
		}
		session.Repository = nil
		if state.Branch.Repository != "" {
			session.Repository = protocol.Ptr(state.Branch.Repository)
		}
		session.RepositoryOrigin = nil
		if state.Branch.Origin != "" {
			session.RepositoryOrigin = protocol.Ptr(state.Branch.Origin)
		}
		if !state.LastModelRequestAt.IsZero() {
			session.LastModelRequestAt = protocol.Ptr(string(protocol.NewTimestamp(state.LastModelRequestAt)))
		}
		if !state.LastSeen.IsZero() {
			session.LastSeen = string(protocol.NewTimestamp(state.LastSeen))
		}
		s.setTurnStampsLocked(id, state.Turn)
		if s.agentDriverRuns == nil {
			s.agentDriverRuns = make(map[protocol.SessionID]AgentDriverReportCursor)
		}
		s.agentDriverRuns[id] = state.Driver
		s.agentMetadata[id] = state.DriverMetadata
		if s.agentDriverTranscripts == nil {
			s.agentDriverTranscripts = make(map[protocol.SessionID]string)
		}
		s.agentDriverTranscripts[id] = state.DriverTranscript
		if s.runtimeRecords == nil {
			s.runtimeRecords = make(map[protocol.SessionID]SessionRuntimeRecords)
		}
		records := s.runtimeRecords[id]
		records.PullRequests = state.PullRequests
		records.Live = state.Live
		records.Agent = session.Agent
		records.ConversationNativeID = state.ConversationNativeID
		records.ConversationTranscriptPath = state.ConversationTranscriptPath
		records.ServerCompletion = state.ServerCompletion
		records.Background = state.Background
		records.NotificationStop = state.NotificationStop
		s.runtimeRecords[id] = records
		notifyRuntimeCommit(onCommit)
		return true, true
	}
	request := ""
	if !state.LastModelRequestAt.IsZero() {
		request = string(protocol.NewTimestamp(state.LastModelRequestAt))
	}
	lastSeen := ""
	if !state.LastSeen.IsZero() {
		lastSeen = string(protocol.NewTimestamp(state.LastSeen))
	}
	const stmt = `INSERT INTO session_runtime (session_id, state, state_since, state_updated_at,
		turn_opened_at, turn_settled_at, turn_snoozed_until, turn_agent_at, turn_requested_at, turn_capture_at, last_model_request_at,
		agent_driver_plugin_name, agent_driver_run_id, agent_driver_report_seq, agent_metadata, agent_driver_transcript_path, agent_driver_route,
		branch, is_worktree, main_repo, repository, repository_origin, harness_title, last_seen, pull_requests, conversation_native_id, conversation_transcript_path, agent, live, server_completion, background, notification_stop)
		SELECT ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, NULLIF(?, ''), ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, agent, ?, ?, ?, ?
		FROM sessions
		WHERE id = ? AND closed_at = ''
		ON CONFLICT (session_id) DO UPDATE SET state = excluded.state, state_since = excluded.state_since, state_updated_at = excluded.state_updated_at,
		turn_opened_at = excluded.turn_opened_at, turn_settled_at = excluded.turn_settled_at, turn_snoozed_until = excluded.turn_snoozed_until,
		turn_agent_at = excluded.turn_agent_at, turn_requested_at = excluded.turn_requested_at, turn_capture_at = excluded.turn_capture_at, last_model_request_at = excluded.last_model_request_at,
		agent_driver_plugin_name = excluded.agent_driver_plugin_name, agent_driver_run_id = excluded.agent_driver_run_id,
		agent_driver_report_seq = excluded.agent_driver_report_seq, agent_metadata = excluded.agent_metadata, agent_driver_route = excluded.agent_driver_route,
		agent_driver_transcript_path = excluded.agent_driver_transcript_path, branch = excluded.branch, is_worktree = excluded.is_worktree,
		main_repo = excluded.main_repo, repository = excluded.repository, repository_origin = excluded.repository_origin, harness_title = excluded.harness_title,
		last_seen = CASE WHEN excluded.last_seen = '' THEN session_runtime.last_seen ELSE excluded.last_seen END,
		pull_requests = excluded.pull_requests, agent = excluded.agent, live = excluded.live,
		conversation_native_id = excluded.conversation_native_id, conversation_transcript_path = excluded.conversation_transcript_path,
		server_completion = excluded.server_completion, background = excluded.background, notification_stop = excluded.notification_stop`
	args := []any{
		id, string(state.State), string(protocol.NewTimestamp(state.Since)), string(protocol.NewTimestamp(state.Updated)),
		turnStamp(state.Turn.OpenedAt), turnStamp(state.Turn.SettledAt), turnStamp(state.Turn.SnoozedUntil), turnStamp(state.Turn.AgentAt), turnStamp(state.Turn.RequestedAt), turnStamp(state.Turn.CaptureAt), request,
		state.Driver.PluginName, state.Driver.RunID, state.Driver.Seq, state.DriverMetadata, state.DriverTranscript, state.Driver.Route,
		state.Branch.Branch, boolToInt(state.Branch.IsWorktree), state.Branch.MainRepo, state.Branch.Repository, state.Branch.Origin, state.HarnessTitle, lastSeen, state.PullRequests, state.ConversationNativeID, state.ConversationTranscriptPath, boolToInt(state.Live), state.ServerCompletion, state.Background, boolToInt(state.NotificationStop), id,
	}
	targetDB, mirrored := s.sessionReadDBLocked(id)
	if len(facts) == 0 || mirrored {
		result, err := targetDB.Exec(stmt, args...)
		if err != nil {
			log.Printf("[store] save session runtime: session=%s: %v", id, err)
			return false, false
		}
		rows, err := result.RowsAffected()
		if err != nil {
			log.Printf("[store] save session runtime: session=%s: %v", id, err)
			return false, false
		}
		if rows > 0 {
			if mirrored {
				s.mirroredRuntimes[id] = true
				s.hasMirror.Store(true)
			}
			if len(facts) > 0 {
				if _, err := appendBusEventsWith(s.db, facts, now); err != nil {
					log.Printf("[store] save session runtime facts: session=%s: %v", id, err)
					return false, false
				}
			}
			notifyRuntimeCommit(onCommit)
		}
		return rows > 0, true
	}
	tx, err := s.db.Begin()
	if err != nil {
		log.Printf("[store] save session runtime: session=%s: %v", id, err)
		return false, false
	}
	defer func() { _ = tx.Rollback() }()
	result, err := tx.Exec(stmt, args...)
	if err != nil {
		log.Printf("[store] save session runtime: session=%s: %v", id, err)
		return false, false
	}
	rows, err := result.RowsAffected()
	if err != nil {
		log.Printf("[store] save session runtime: session=%s: %v", id, err)
		return false, false
	}
	if rows > 0 {
		if _, err := appendBusEventsWith(tx, facts, now); err != nil {
			log.Printf("[store] save session runtime facts: session=%s: %v", id, err)
			return false, false
		}
	}
	if err := tx.Commit(); err != nil {
		log.Printf("[store] commit session runtime: session=%s: %v", id, err)
		return false, false
	}
	if rows > 0 {
		notifyRuntimeCommit(onCommit)
	}
	return rows > 0, true
}

func (s *Store) SaveSessionFileReports(id protocol.SessionID, reports string) bool {
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.db == nil {
		records, ok := s.runtimeRecords[id]
		if !ok {
			return false
		}
		records.FileReports = reports
		s.runtimeRecords[id] = records
		return true
	}
	targetDB, _ := s.runtimeReadDBLocked(id)
	if _, err := targetDB.Exec(`UPDATE session_runtime SET file_reports = ? WHERE session_id = ?`, reports, id); err != nil {
		log.Printf("[store] save session file reports: session=%s: %v", id, err)
		return false
	}
	return true
}

func turnStamp(at time.Time) string {
	if at.IsZero() {
		return ""
	}
	return at.UTC().Format(sortableTimeFormat)
}

type SessionRuntimeRecords struct {
	Live                       bool
	Agent                      string
	PendingConversations       string
	PullRequests               string
	FileReports                string
	HomeID                     string
	ConversationNativeID       string
	ConversationTranscriptPath string
	ServerCompletion           int64
	Background                 string
	NotificationStop           bool
}

func (s *Store) SessionRuntimeRecords(id protocol.SessionID) SessionRuntimeRecords {
	s.mu.RLock()
	defer s.mu.RUnlock()
	if s.db == nil {
		return s.runtimeRecords[id]
	}
	targetDB, mirrored := s.runtimeReadDBLocked(id)
	var records SessionRuntimeRecords
	err := targetDB.QueryRow(`SELECT pending_conversations, pull_requests, file_reports, agent, live, conversation_native_id, conversation_transcript_path, server_completion, background, notification_stop FROM session_runtime WHERE session_id = ?`, id).Scan(&records.PendingConversations, &records.PullRequests, &records.FileReports, &records.Agent, &records.Live, &records.ConversationNativeID, &records.ConversationTranscriptPath, &records.ServerCompletion, &records.Background, &records.NotificationStop)
	if err != nil {
		if !errors.Is(err, sql.ErrNoRows) {
			log.Printf("[store] session %s runtime records: %v", id, err)
		}
		return records
	}
	if mirrored {
		records.HomeID = s.mirrorHomeID
	}
	return records
}

func (s *Store) HasSessionRuntime(id protocol.SessionID) bool {
	s.mu.RLock()
	defer s.mu.RUnlock()
	if s.db == nil {
		_, ok := s.runtimeRecords[id]
		return ok
	}
	targetDB, _ := s.runtimeReadDBLocked(id)
	var exists bool
	if err := targetDB.QueryRow(`SELECT EXISTS(SELECT 1 FROM session_runtime WHERE session_id = ?)`, id).Scan(&exists); err != nil {
		log.Printf("[store] session %s runtime existence: %v", id, err)
	}
	return exists
}

func (s *Store) SaveSessionPendingConversations(pending map[protocol.SessionID]string) error {
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.db == nil {
		if s.runtimeRecords == nil {
			s.runtimeRecords = make(map[protocol.SessionID]SessionRuntimeRecords)
		}
		for id, chain := range pending {
			saved := s.runtimeRecords[id]
			saved.PendingConversations = chain
			s.runtimeRecords[id] = saved
		}
		return nil
	}
	homePending := make(map[protocol.SessionID]string)
	mirrorPending := make(map[protocol.SessionID]string)
	for id, chain := range pending {
		if s.hasMirroredRuntimeLocked(id) && s.mirrorDB != nil {
			mirrorPending[id] = chain
		} else {
			homePending[id] = chain
		}
	}
	writePending := func(db *sql.DB, items map[protocol.SessionID]string) error {
		if len(items) == 0 {
			return nil
		}
		tx, err := db.Begin()
		if err != nil {
			return err
		}
		defer tx.Rollback()
		for id, chain := range items {
			if _, err := tx.Exec(`INSERT INTO session_runtime(session_id, pending_conversations) VALUES (?, ?) ON CONFLICT(session_id) DO UPDATE SET pending_conversations = excluded.pending_conversations`, id, chain); err != nil {
				return err
			}
		}
		return tx.Commit()
	}
	if err := writePending(s.db, homePending); err != nil {
		return err
	}
	if err := writePending(s.mirrorDB, mirrorPending); err != nil {
		return err
	}
	for id := range mirrorPending {
		s.mirroredRuntimes[id] = true
		s.hasMirror.Store(true)
	}
	return nil
}

func (s *Store) PendingSessionConversations() map[protocol.SessionID]string {
	s.mu.RLock()
	defer s.mu.RUnlock()
	pending := make(map[protocol.SessionID]string)
	if s.db == nil {
		for id, records := range s.runtimeRecords {
			if records.PendingConversations != "" {
				pending[id] = records.PendingConversations
			}
		}
		return pending
	}
	readPending := func(db *sql.DB) {
		rows, err := db.Query(`SELECT session_id, pending_conversations FROM session_runtime WHERE pending_conversations != ''`)
		if err != nil {
			log.Printf("[store] pending conversations: %v", err)
			return
		}
		defer rows.Close()
		for rows.Next() {
			var id protocol.SessionID
			var chain string
			if err := rows.Scan(&id, &chain); err != nil {
				log.Printf("[store] pending conversation: %v", err)
				continue
			}
			pending[id] = chain
		}
	}
	readPending(s.db)
	if s.hasMirror.Load() && s.mirrorDB != nil {
		readPending(s.mirrorDB)
	}
	return pending
}
