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

func (s *Store) SaveSessionRuntimeWithFacts(id protocol.SessionID, state SessionRuntimeState, facts []BusEvent, now time.Time) (bool, bool) {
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
		branch, is_worktree, main_repo, repository, repository_origin, harness_title, last_seen, pull_requests, conversation_native_id, conversation_transcript_path, home_id, agent, live, server_completion, background, notification_stop)
		SELECT ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, NULLIF(?, ''), ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, copied_from, agent, ?, ?, ?, ?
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
		pull_requests = excluded.pull_requests, home_id = excluded.home_id, agent = excluded.agent, live = excluded.live,
		conversation_native_id = excluded.conversation_native_id, conversation_transcript_path = excluded.conversation_transcript_path,
		server_completion = excluded.server_completion, background = excluded.background, notification_stop = excluded.notification_stop`
	args := []any{
		id, string(state.State), string(protocol.NewTimestamp(state.Since)), string(protocol.NewTimestamp(state.Updated)),
		turnStamp(state.Turn.OpenedAt), turnStamp(state.Turn.SettledAt), turnStamp(state.Turn.SnoozedUntil), turnStamp(state.Turn.AgentAt), turnStamp(state.Turn.RequestedAt), turnStamp(state.Turn.CaptureAt), request,
		state.Driver.PluginName, state.Driver.RunID, state.Driver.Seq, state.DriverMetadata, state.DriverTranscript, state.Driver.Route,
		state.Branch.Branch, boolToInt(state.Branch.IsWorktree), state.Branch.MainRepo, state.Branch.Repository, state.Branch.Origin, state.HarnessTitle, lastSeen, state.PullRequests, state.ConversationNativeID, state.ConversationTranscriptPath, boolToInt(state.Live), state.ServerCompletion, state.Background, boolToInt(state.NotificationStop), id,
	}
	if len(facts) == 0 {
		result, err := s.db.Exec(stmt, args...)
		if err != nil {
			log.Printf("[store] save session runtime: session=%s: %v", id, err)
			return false, false
		}
		rows, err := result.RowsAffected()
		return rows > 0, err == nil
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
	if _, err := s.db.Exec(`UPDATE session_runtime SET file_reports = ? WHERE session_id = ?`, reports, id); err != nil {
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
	ServerEntry                int64
	ServerUsageBaseline        string
	Background                 string
	NotificationStop           bool
}

func (s *Store) SessionRuntimeRecords(id protocol.SessionID) SessionRuntimeRecords {
	s.mu.RLock()
	defer s.mu.RUnlock()
	if s.db == nil {
		return s.runtimeRecords[id]
	}
	var records SessionRuntimeRecords
	if err := s.db.QueryRow(`SELECT pending_conversations, pull_requests, file_reports, home_id, agent, live, conversation_native_id, conversation_transcript_path, server_completion, background, notification_stop FROM session_runtime WHERE session_id = ?`, id).Scan(&records.PendingConversations, &records.PullRequests, &records.FileReports, &records.HomeID, &records.Agent, &records.Live, &records.ConversationNativeID, &records.ConversationTranscriptPath, &records.ServerCompletion, &records.Background, &records.NotificationStop); err != nil && !errors.Is(err, sql.ErrNoRows) {
		log.Printf("[store] session %s runtime records: %v", id, err)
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
	var exists bool
	if err := s.db.QueryRow(`SELECT EXISTS(SELECT 1 FROM session_runtime WHERE session_id = ?)`, id).Scan(&exists); err != nil {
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
	tx, err := s.db.Begin()
	if err != nil {
		return err
	}
	defer tx.Rollback()
	for id, chain := range pending {
		if _, err := tx.Exec(`INSERT INTO session_runtime(session_id, pending_conversations, home_id) VALUES (?, ?, COALESCE((SELECT copied_from FROM sessions WHERE id = ?), '')) ON CONFLICT(session_id) DO UPDATE SET pending_conversations = excluded.pending_conversations`, id, chain, id); err != nil {
			return err
		}
	}
	return tx.Commit()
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
	rows, err := s.db.Query(`SELECT session_id, pending_conversations FROM session_runtime WHERE pending_conversations != ''`)
	if err != nil {
		log.Printf("[store] pending conversations: %v", err)
		return pending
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
	return pending
}

type ServerFeed struct {
	Entry         int64
	UsageBaseline string
}

type subagentFeedKey struct {
	session      protocol.SessionID
	conversation string
}

func (s *Store) SubagentServerFeed(id protocol.SessionID, conversation string) ServerFeed {
	s.mu.RLock()
	defer s.mu.RUnlock()
	if s.db == nil {
		return s.subagentFeeds[subagentFeedKey{session: id, conversation: conversation}]
	}
	var feed ServerFeed
	if err := s.db.QueryRow(`SELECT server_entry, server_usage_baseline FROM session_subagent_feeds WHERE session_id = ? AND conversation_id = ?`, id, conversation).Scan(&feed.Entry, &feed.UsageBaseline); err != nil && !errors.Is(err, sql.ErrNoRows) {
		log.Printf("[store] session %s subagent %s server feed: %v", id, conversation, err)
	}
	return feed
}

func (s *Store) SaveSubagentServerFeedEntry(id protocol.SessionID, conversation string, entry int64) {
	s.saveSubagentServerFeedColumn(id, conversation, "server_entry", entry, func(feed *ServerFeed) { feed.Entry = entry })
}

func (s *Store) SaveSubagentServerUsageBaseline(id protocol.SessionID, conversation, baseline string) {
	s.saveSubagentServerFeedColumn(id, conversation, "server_usage_baseline", baseline, func(feed *ServerFeed) { feed.UsageBaseline = baseline })
}

func (s *Store) saveSubagentServerFeedColumn(id protocol.SessionID, conversation, column string, value any, inMemory func(*ServerFeed)) {
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.db == nil {
		if s.subagentFeeds == nil {
			s.subagentFeeds = make(map[subagentFeedKey]ServerFeed)
		}
		key := subagentFeedKey{session: id, conversation: conversation}
		feed := s.subagentFeeds[key]
		inMemory(&feed)
		s.subagentFeeds[key] = feed
		return
	}
	if _, err := s.db.Exec(`INSERT INTO session_subagent_feeds(session_id, conversation_id, `+column+`) VALUES (?, ?, ?) ON CONFLICT(session_id, conversation_id) DO UPDATE SET `+column+` = excluded.`+column, id, conversation, value); err != nil {
		log.Printf("[store] save session %s subagent %s %s: %v", id, conversation, column, err)
	}
}

func (s *Store) ServerFeed(id protocol.SessionID) ServerFeed {
	s.mu.RLock()
	defer s.mu.RUnlock()
	if s.db == nil {
		records := s.runtimeRecords[id]
		return ServerFeed{Entry: records.ServerEntry, UsageBaseline: records.ServerUsageBaseline}
	}
	var feed ServerFeed
	if err := s.db.QueryRow(`SELECT server_entry, server_usage_baseline FROM session_runtime WHERE session_id = ?`, id).Scan(&feed.Entry, &feed.UsageBaseline); err != nil && !errors.Is(err, sql.ErrNoRows) {
		log.Printf("[store] session %s server feed: %v", id, err)
	}
	return feed
}

func (s *Store) SaveServerFeedEntry(id protocol.SessionID, entry int64) {
	s.saveServerFeedColumn(id, "server_entry", entry, func(records *SessionRuntimeRecords) { records.ServerEntry = entry })
}

func (s *Store) SaveServerUsageBaseline(id protocol.SessionID, baseline string) {
	s.saveServerFeedColumn(id, "server_usage_baseline", baseline, func(records *SessionRuntimeRecords) { records.ServerUsageBaseline = baseline })
}

func (s *Store) saveServerFeedColumn(id protocol.SessionID, column string, value any, inMemory func(*SessionRuntimeRecords)) {
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.db == nil {
		if s.runtimeRecords == nil {
			s.runtimeRecords = make(map[protocol.SessionID]SessionRuntimeRecords)
		}
		records := s.runtimeRecords[id]
		inMemory(&records)
		s.runtimeRecords[id] = records
		return
	}
	if _, err := s.db.Exec(`INSERT INTO session_runtime(session_id, `+column+`, home_id) VALUES (?, ?, COALESCE((SELECT copied_from FROM sessions WHERE id = ?), '')) ON CONFLICT(session_id) DO UPDATE SET `+column+` = excluded.`+column, id, value, id); err != nil {
		log.Printf("[store] save session %s %s: %v", id, column, err)
	}
}

func (s *Store) ServerConversationSeen(conversation string) bool {
	s.mu.RLock()
	defer s.mu.RUnlock()
	if s.db == nil {
		return false
	}
	var seen bool
	if err := s.db.QueryRow(`SELECT EXISTS (SELECT 1 FROM sessions s JOIN session_runtime r ON r.session_id = s.id WHERE s.resume_session_id = ? AND r.server_entry > 0)`, conversation).Scan(&seen); err != nil {
		log.Printf("[store] server conversation %s seen: %v", conversation, err)
	}
	return seen
}
