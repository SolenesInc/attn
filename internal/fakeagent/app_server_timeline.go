package fakeagent

import (
	"encoding/json"
	"fmt"
	"time"
)

const (
	methodTimelineHeld        = "timeline_held"
	methodTimelineCaughtUp    = "timeline_caught_up"
	methodTimelineUnwatched   = "timeline_unwatched"
	methodTimelineEnd         = "timeline_end"
	methodTimelineWatches     = "timeline_watches"
	methodTimelineRowsHold    = "timeline_rows_hold"
	methodTimelineRowsArrived = "timeline_rows_arrived"
	methodTimelineRowsRelease = "timeline_rows_release"
	timelineRowsDefaultLimit  = 40
)

type timelineWatcher struct {
	conn         *appServerConn
	id           uint64
	conversation string
	rows         int
	status       string
	jobs         string
	awaiting     bool
	sent         int
}

func (w *timelineWatcher) send(item any) {
	w.sent++
	w.conn.send(map[string]any{"jsonrpc": "2.0", "chunk": true, "id": w.id, "result": []any{item}})
}

func timelineRow(entry serverEntry) map[string]any {
	return map[string]any{"_tag": "entry", "id": "e" + itoa(int(entry.ID)), "entry": entry.ID, "kind": entry.Kind, "of": entry}
}

func timelineRows(entries []serverEntry) []any {
	rows := make([]any, 0, len(entries))
	for _, entry := range entries {
		rows = append(rows, timelineRow(entry))
	}
	return rows
}

func (s *appServer) conversationStatusLocked(conversation string) string {
	if conv := s.convs[conversation]; conv != nil {
		return conv.Status
	}
	return ""
}

func (s *appServer) watchTimelineLocked(c *appServerConn, id uint64, conversation string) string {
	if s.convs[conversation] == nil {
		return "NoSuchConversation"
	}
	if s.timelineCount == nil {
		s.timelineCount = make(map[string]int)
	}
	s.timelineCount[conversation]++
	if s.timelineCut[conversation] {
		c.send(map[string]any{"jsonrpc": "2.0", "id": id, "result": nil})
		s.timelineMovedLocked()
		return ""
	}
	entries := s.transcriptLocked(conversation).Entries
	w := &timelineWatcher{conn: c, id: id, conversation: conversation, rows: len(entries), status: s.conversationStatusLocked(conversation), jobs: s.jobsKeyLocked(conversation), awaiting: true}
	s.timelines = append(s.timelines, w)
	w.send(map[string]any{"_tag": "timeline", "timeline": map[string]any{"conversation": conversation, "rows": timelineRows(entries), "state": map[string]any{"status": w.status, "jobs": s.jobsStateLocked(conversation)}}})
	s.timelineMovedLocked()
	return ""
}

func (s *appServer) pushTimelinesLocked(conversation string) {
	for _, w := range s.timelines {
		if w.conversation == conversation {
			s.pushTimelineLocked(w)
		}
	}
	s.timelineMovedLocked()
}

func (s *appServer) pushTimelineLocked(w *timelineWatcher) {
	if w.awaiting {
		return
	}
	var ops []any
	if entries := s.transcriptLocked(w.conversation).Entries; len(entries) > w.rows {
		ops = append(ops, []any{"p", []any{"rows"}, w.rows, 0, timelineRows(entries[w.rows:])})
		w.rows = len(entries)
	}
	if status := s.conversationStatusLocked(w.conversation); status != w.status {
		ops = append(ops, []any{"s", []any{"state", "status"}, status})
		w.status = status
	}
	if jobs := s.jobsKeyLocked(w.conversation); jobs != w.jobs {
		ops = append(ops, []any{"s", []any{"state", "jobs"}, s.jobsStateLocked(w.conversation)})
		w.jobs = jobs
	}
	if len(ops) == 0 {
		return
	}
	w.awaiting = true
	w.send(map[string]any{"_tag": "change", "ops": ops})
}

func (s *appServer) timelineAcked(c *appServerConn, params json.RawMessage) {
	var acked struct {
		RequestID uint64 `json:"requestId"`
	}
	if json.Unmarshal(params, &acked) != nil {
		return
	}
	s.mu.Lock()
	defer s.mu.Unlock()
	for _, w := range s.timelines {
		if w.conn == c && w.id == acked.RequestID {
			w.awaiting = false
			s.pushTimelineLocked(w)
		}
	}
	s.timelineMovedLocked()
}

func (s *appServer) unwatchTimelinesLocked(c *appServerConn, id *uint64) {
	kept := s.timelines[:0]
	for _, w := range s.timelines {
		if w.conn != c || (id != nil && w.id != *id) {
			kept = append(kept, w)
		}
	}
	s.timelines = kept
	s.timelineMovedLocked()
}

func (s *appServer) timelineMovedLocked() {
	if s.timelineMoved != nil {
		close(s.timelineMoved)
	}
	s.timelineMoved = make(chan struct{})
}

func (s *appServer) awaitTimeline(what string, met func() bool) error {
	deadline := time.After(HangGuard)
	for {
		s.mu.Lock()
		if met() {
			s.mu.Unlock()
			return nil
		}
		if s.timelineMoved == nil {
			s.timelineMoved = make(chan struct{})
		}
		moved := s.timelineMoved
		s.mu.Unlock()
		select {
		case <-moved:
		case <-deadline:
			return fmt.Errorf("%s within %s", what, HangGuard)
		}
	}
}

func (s *appServer) timelineBehindLocked(w *timelineWatcher) bool {
	return len(s.transcriptLocked(w.conversation).Entries) > w.rows || s.conversationStatusLocked(w.conversation) != w.status || s.jobsKeyLocked(w.conversation) != w.jobs
}

func (s *appServer) timelineHeldLocked(conversation string) *timelineWatcher {
	for _, w := range s.timelines {
		if w.conversation == conversation && w.awaiting && s.timelineBehindLocked(w) {
			return w
		}
	}
	return nil
}

func (s *appServer) timelineCaughtUpLocked(conversation string) bool {
	for _, w := range s.timelines {
		if w.conversation == conversation && !w.awaiting && !s.timelineBehindLocked(w) {
			return true
		}
	}
	return false
}

func (s *appServer) timelineWatchedLocked(conversation string) bool {
	for _, w := range s.timelines {
		if w.conversation == conversation {
			return true
		}
	}
	return false
}

type heldRowsRead struct {
	conn   *appServerConn
	id     uint64
	params json.RawMessage
}

type timelineRowsParams struct {
	Conversation string `json:"conversation"`
	From         int64  `json:"from"`
	To           int64  `json:"to"`
	Limit        int    `json:"limit"`
	Work         string `json:"work"`
}

func (s *appServer) timelineRowsLocked(raw json.RawMessage) (any, string) {
	var p timelineRowsParams
	if json.Unmarshal(raw, &p) != nil {
		return nil, "InvalidParams"
	}
	if s.convs[p.Conversation] == nil {
		return nil, "NoSuchConversation"
	}
	var picked []serverEntry
	var before int64
	for _, entry := range s.transcriptLocked(p.Conversation).Entries {
		if p.To > 0 && entry.ID > p.To {
			break
		}
		if p.From > 0 && entry.ID < p.From {
			continue
		}
		picked = append(picked, entry)
	}
	if p.From == 0 {
		limit := p.Limit
		if limit < 1 {
			limit = timelineRowsDefaultLimit
		}
		if len(picked) > limit {
			before = picked[len(picked)-limit-1].ID
			picked = picked[len(picked)-limit:]
		}
	}
	rows := timelineRows(picked)
	if p.Work != "" {
		for _, row := range rows {
			row.(map[string]any)["_tag"], row.(map[string]any)["work"] = "call", p.Work
		}
	}
	answer := map[string]any{"rows": rows}
	if before > 0 {
		answer["before"] = before
	}
	return answer, ""
}

func (s *appServer) handleTimelineKit(method string, raw json.RawMessage) (any, error, bool) {
	var p serverKitParams
	if err := json.Unmarshal(raw, &p); err != nil {
		return nil, err, true
	}
	switch method {
	case methodTimelineHeld:
		sent := 0
		err := s.awaitTimeline("no timeline watch of "+p.ThreadID+" held a change for an acknowledgement", func() bool {
			if w := s.timelineHeldLocked(p.ThreadID); w != nil {
				sent = w.sent
				return true
			}
			return false
		})
		return sent, err, true
	case methodTimelineEnd:
		s.mu.Lock()
		defer s.mu.Unlock()
		if p.Text == "at_once" {
			if s.timelineCut == nil {
				s.timelineCut = make(map[string]bool)
			}
			s.timelineCut[p.ThreadID] = true
		}
		kept := s.timelines[:0]
		for _, w := range s.timelines {
			if w.conversation == p.ThreadID {
				w.conn.send(map[string]any{"jsonrpc": "2.0", "id": w.id, "result": nil})
				continue
			}
			kept = append(kept, w)
		}
		s.timelines = kept
		s.timelineMovedLocked()
		return struct{}{}, nil, true
	case methodTimelineCaughtUp:
		return struct{}{}, s.awaitTimeline("no timeline watch of "+p.ThreadID+" had its watcher acknowledge all it sent", func() bool { return s.timelineCaughtUpLocked(p.ThreadID) }), true
	case methodTimelineWatches:
		s.mu.Lock()
		defer s.mu.Unlock()
		return s.timelineCount[p.ThreadID], nil, true
	case methodTimelineRowsHold:
		s.mu.Lock()
		defer s.mu.Unlock()
		s.holdRows = true
		return struct{}{}, nil, true
	case methodTimelineRowsArrived:
		return struct{}{}, s.awaitTimeline("no timeline/rows read arrived to hold", func() bool { return s.heldRows != nil }), true
	case methodTimelineRowsRelease:
		s.mu.Lock()
		defer s.mu.Unlock()
		if held := s.heldRows; held != nil {
			s.heldRows = nil
			answer, failure := s.timelineRowsLocked(held.params)
			held.conn.reply(held.id, answer, failure)
		}
		return struct{}{}, nil, true
	case methodTimelineUnwatched:
		return struct{}{}, s.awaitTimeline("a timeline watch of "+p.ThreadID+" stayed open", func() bool { return !s.timelineWatchedLocked(p.ThreadID) }), true
	}
	return nil, nil, false
}

// TimelineHeld waits until a timeline watch of the conversation has a change it sends only once its watcher
// acknowledges what it sent before, and returns how many items the watch has sent.
func (s *AppServer) TimelineHeld(conversation string) int {
	s.t.Helper()
	var sent int
	s.call(methodTimelineHeld, serverKitParams{ThreadID: conversation}, &sent)
	return sent
}

// TimelineCaughtUp waits until a timeline watch of the conversation has sent the conversation as it stands and its
// watcher acknowledged all of it.
func (s *AppServer) TimelineCaughtUp(conversation string) {
	s.t.Helper()
	s.call(methodTimelineCaughtUp, serverKitParams{ThreadID: conversation}, nil)
}

// TimelineUnwatched waits until no client watches the conversation's timeline.
func (s *AppServer) TimelineUnwatched(conversation string) {
	s.t.Helper()
	s.call(methodTimelineUnwatched, serverKitParams{ThreadID: conversation}, nil)
}

// EndTimeline ends every timeline watch of the conversation as the server does when it stops watching it, and with
// atOnce ends each later watch of it too before sending anything.
func (s *AppServer) EndTimeline(conversation string, atOnce bool) {
	s.t.Helper()
	text := ""
	if atOnce {
		text = "at_once"
	}
	s.call(methodTimelineEnd, serverKitParams{ThreadID: conversation, Text: text}, nil)
}

// TimelineWatches is how many timeline watches of the conversation this server process was asked for.
func (s *AppServer) TimelineWatches(conversation string) int {
	s.t.Helper()
	var count int
	s.call(methodTimelineWatches, serverKitParams{ThreadID: conversation}, &count)
	return count
}

// HoldNextRows keeps the answer to the next timeline/rows read until release. arrived waits until that read came.
func (s *AppServer) HoldNextRows() (arrived, release func()) {
	s.t.Helper()
	s.call(methodTimelineRowsHold, serverKitParams{}, nil)
	return func() {
			s.t.Helper()
			s.call(methodTimelineRowsArrived, serverKitParams{}, nil)
		}, func() {
			s.t.Helper()
			s.call(methodTimelineRowsRelease, serverKitParams{}, nil)
		}
}
