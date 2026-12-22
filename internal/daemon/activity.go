package daemon

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"strings"
	"time"

	"github.com/victorarias/attn/internal/activity"
	"github.com/victorarias/attn/internal/bus"
	"github.com/victorarias/attn/internal/command"
	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/headless"
	"github.com/victorarias/attn/internal/jobs"
	"github.com/victorarias/attn/internal/modeltiers"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/store"
	"github.com/victorarias/attn/internal/transcript"
)

const sessionActivityTimeout = time.Minute

const sessionActivityBudgetUSD = "0.50"

const sessionActivityConcurrency = 3

const activityMaxTurns = 2

const activityStartCursor = "start"

const (
	sessionActivityScanKind     = "session_activity_scan"
	sessionActivityScanInterval = 30 * time.Second
	sessionActivityScanTimeout  = 30 * time.Second
)

type sessionActivityRun struct {
	ObservedAt time.Time
	SpentAt    time.Time
	Err        string
}

func (d *Daemon) sessionActivityRunRecord(sessionID protocol.SessionID) sessionActivityRun {
	d.home.sessionActivityRunsMu.Lock()
	defer d.home.sessionActivityRunsMu.Unlock()
	return d.home.sessionActivityRuns[sessionID]
}

func (d *Daemon) noteSessionActivityRun(sessionID protocol.SessionID, mutate func(*sessionActivityRun)) {
	d.home.sessionActivityRunsMu.Lock()
	defer d.home.sessionActivityRunsMu.Unlock()
	if d.home.sessionActivityRuns == nil {
		d.home.sessionActivityRuns = make(map[protocol.SessionID]sessionActivityRun)
	}
	record := d.home.sessionActivityRuns[sessionID]
	mutate(&record)
	d.home.sessionActivityRuns[sessionID] = record
}

func (d *Daemon) forgetSessionActivityRuns(live map[protocol.SessionID]struct{}) {
	d.home.sessionActivityRunsMu.Lock()
	defer d.home.sessionActivityRunsMu.Unlock()
	for id := range d.home.sessionActivityRuns {
		if _, ok := live[id]; !ok {
			delete(d.home.sessionActivityRuns, id)
		}
	}
}

func latest(a, b time.Time) time.Time {
	if a.After(b) {
		return a
	}
	return b
}

func (d *Daemon) sessionActivityScanHandler(context.Context, *jobs.Job) (any, error) {
	if !d.activityEnabled() {
		return nil, nil
	}
	tier := d.PresenceTier()
	interval := d.activityInterval(tier)
	if interval <= 0 {
		return nil, nil
	}

	now := d.clock.Wall()
	live := make(map[protocol.SessionID]struct{})
	var due []string
	for _, session := range d.store.List("") {
		live[session.ID] = struct{}{}
		if d.unreachableSessionHost(session.ID) != "" {
			continue
		}
		if !d.sessionGeneratesActivity(session) {
			continue
		}
		stored := d.store.GetSessionActivity(session.ID)
		run := d.sessionActivityRunRecord(session.ID)
		spent := latest(stored.At, run.SpentAt)
		if !spent.IsZero() && now.Sub(spent) < interval {
			continue
		}
		if !d.transcriptMovedSince(session, latest(stored.At, run.ObservedAt)) {
			continue
		}
		due = append(due, string(session.ID))
	}
	d.forgetSessionActivityRuns(live)
	if len(due) == 0 {
		return nil, nil
	}
	if _, err := d.activityConfigured(); err != nil {
		d.logf("session_activity: enabled but not runnable: %v", err)
		return nil, nil
	}
	for _, sessionID := range due {
		d.enqueueSessionActivity(protocol.SessionID(sessionID))
	}
	return nil, nil
}

func (d *Daemon) transcriptMovedSince(session *protocol.Session, since time.Time) bool {
	if since.IsZero() {
		return true
	}
	result, err := d.transcriptActivity(context.Background(), session.ID, "modified", "")
	if err != nil || !result.Available {
		return false
	}
	modified, err := time.Parse(time.RFC3339Nano, protocol.Deref(result.ModifiedAt))
	return err == nil && modified.After(since)
}

type sessionActivityPayload struct {
	ResumeID string `json:"resume_id,omitempty"`
}

func (d *Daemon) enqueueSessionActivity(sessionID protocol.SessionID) {
	sessionID = protocol.TrimID(sessionID)
	if sessionID == "" {
		return
	}
	if !d.activityEnabled() {
		return
	}
	if d.PresenceTier() == PresenceAway {
		return
	}
	session := d.store.Get(sessionID)
	if session == nil || !d.sessionGeneratesActivity(session) {
		return
	}
	resumeID := strings.TrimSpace(d.store.GetResumeSessionID(sessionID))
	if result, err := d.transcriptActivity(context.Background(), sessionID, "modified", ""); err != nil || !result.Available {
		return
	}
	runner := d.jobQueueRef()
	if runner == nil || runner.Disabled() {
		return
	}
	if _, err := runner.Enqueue(sessionActivityKind, jobs.EnqueueOptions{
		UniqueKey: string(sessionID),
		Payload:   sessionActivityPayload{ResumeID: resumeID},
	}); err != nil {
		d.logf("session_activity: enqueue %s: %v", sessionID, err)
	}
}

func (d *Daemon) sessionGeneratesActivity(session *protocol.Session) bool {
	if session == nil {
		return false
	}
	if session.ParentSessionID != nil && protocol.TrimID(*session.ParentSessionID) != "" {
		return false
	}
	return d.adapterOf(session.Agent, session.Kind).Facts().Activity
}

func (d *Daemon) sessionActivityHandler(ctx context.Context, job *jobs.Job) (any, error) {
	if !d.activityEnabled() || d.PresenceTier() == PresenceAway {
		return nil, nil
	}
	sessionID := protocol.SessionID(strings.TrimSpace(jobSubject(job)))
	if sessionID == "" {
		return nil, errors.New("session_activity requires a session id")
	}
	session := d.store.Get(sessionID)
	if session == nil {
		return nil, nil
	}

	var carried sessionActivityPayload
	if err := job.DecodePayload(&carried); err != nil {
		return nil, err
	}
	resumeID := strings.TrimSpace(carried.ResumeID)

	d.noteSessionActivityRun(sessionID, func(run *sessionActivityRun) {
		run.ObservedAt = d.clock.Wall()
	})

	stored := d.store.GetSessionActivity(sessionID)
	if stored.Cursor == "" {
		return nil, d.reseedSessionActivity(ctx, sessionID, resumeID)
	}
	readCursor := stored.Cursor
	if readCursor == activityStartCursor {
		readCursor = ""
	}
	read, err := d.transcriptActivity(ctx, sessionID, "events", readCursor)
	if err == nil && !read.Available {
		return nil, nil
	}
	if err == nil {
		err = activityReadError(read)
	}
	var window activity.Window
	if err == nil {
		err = json.Unmarshal([]byte(protocol.Deref(read.Window)), &window)
	}
	switch {
	case err == nil:
	case errors.Is(err, transcript.ErrCursorMismatch) ||
		errors.Is(err, transcript.ErrCursorPastEnd) ||
		errors.Is(err, transcript.ErrInvalidCursor) ||
		errors.Is(err, activity.ErrDeltaTooLarge):
		return nil, d.reseedSessionActivity(ctx, sessionID, resumeID)
	default:
		return nil, fmt.Errorf("session_activity: read %s: %w", sessionID, err)
	}

	if window.Empty() {
		return nil, d.advanceSessionActivityCursor(sessionID, resumeID, stored, window.NextCursor)
	}
	config, err := d.activityConfigured()
	if err != nil {
		return nil, err
	}
	call, err := d.headless(headless.TaskSessionActivity, config.Agent, sessionID)
	if errors.Is(err, headless.ErrRefused) {
		return nil, d.advanceSessionActivityCursor(sessionID, resumeID, stored, window.NextCursor)
	}
	if err != nil {
		return nil, err
	}
	config.Model = d.resolveTierModel(ctx, session.ProfileID, config.Agent, modeltiers.Light, config.Model, d.factsOrNone(config.Agent, harness.Terminal).Tiers[modeltiers.Light].Model)

	prompt := activity.Render(activity.Input{
		State:       string(session.State),
		StateReason: protocol.Deref(session.StateReason),
		Window:      window.Render(),
		Previous:    stored.Line,
	})

	workDir, err := headlessScratchCwd()
	if err != nil {
		return nil, fmt.Errorf("session_activity: resolve scratch cwd: %w", err)
	}

	d.noteSessionActivityRun(sessionID, func(record *sessionActivityRun) {
		record.SpentAt = d.clock.Wall()
	})
	result, err := call.Run(ctx, harness.OneShotRequest{
		Model:  config.Model,
		Effort: config.Effort,
		Input:  prompt.User,
		System: prompt.System,
		Dir:    workDir,
		Bound:  harness.Bound{MaxTurns: activityMaxTurns, MaxCostUSD: sessionActivityBudgetUSD},
	})
	if err != nil {
		d.noteSessionActivityRun(sessionID, func(record *sessionActivityRun) {
			record.Err = err.Error()
		})
		cause := fmt.Errorf("session_activity: run agent: %w (%s)", err, result.Diagnostics)
		return nil, jobs.WithDiagnostic(cause, result.FailureOutput)
	}

	line, ok := activity.Sanitize(result.Text)
	if !ok {
		d.logf("session_activity: session=%s produced no usable line (%s)", sessionID, result.Diagnostics)
		d.noteSessionActivityRun(sessionID, func(record *sessionActivityRun) {
			record.Err = "the agent answered with nothing usable"
		})
		return nil, d.advanceSessionActivityCursor(sessionID, resumeID, stored, window.NextCursor)
	}
	d.noteSessionActivityRun(sessionID, func(record *sessionActivityRun) { record.Err = "" })

	if note := window.Report.String(); note != "" {
		d.logf("session_activity: session=%s window truncated: %s", sessionID, note)
	}
	if !d.activityEnabled() {
		return nil, nil
	}
	if !d.store.UpdateSessionActivityForConversation(sessionID, resumeID, line, d.clock.Wall(), window.NextCursor) {
		return nil, nil
	}
	d.publishFact(FactSessionActivityChanged, string(sessionID), nil)
	d.logf("session_activity: session=%s agent=%s model=%s line=%q", sessionID, config.Agent, config.Model, line)
	return nil, nil
}

func (d *Daemon) reseedSessionActivity(ctx context.Context, sessionID protocol.SessionID, resumeID string) error {
	result, err := d.transcriptActivity(ctx, sessionID, "head", "")
	if err != nil {
		return fmt.Errorf("session_activity: seed cursor for %s: %w", sessionID, err)
	}
	if result.Available {
		d.store.SetSessionActivityCursorForConversation(sessionID, resumeID, protocol.Deref(result.Head))
	}
	return nil
}

func (d *Daemon) transcriptActivity(ctx context.Context, session protocol.SessionID, kind, cursor string) (protocol.TranscriptActivityResult, error) {
	return Call[protocol.TranscriptActivityResult](ctx, d.router(), protocol.TranscriptActivityMessage{Cmd: protocol.CmdTranscriptActivity, SessionID: session, Kind: protocol.TranscriptActivityKind(kind), Cursor: protocol.Ptr(cursor)})
}

func activityReadError(result protocol.TranscriptActivityResult) error {
	switch protocol.Deref(result.ErrorKind) {
	case protocol.MonitorReadErrorKindInvalidCursor:
		return transcript.ErrInvalidCursor
	case protocol.MonitorReadErrorKindCursorMismatch:
		return transcript.ErrCursorMismatch
	case protocol.MonitorReadErrorKindCursorPastEnd:
		return transcript.ErrCursorPastEnd
	case protocol.MonitorReadErrorKindDeltaTooLarge:
		return activity.ErrDeltaTooLarge
	}
	if result.Error != nil {
		return errors.New(*result.Error)
	}
	return nil
}

func (d *Daemon) advanceSessionActivityCursor(sessionID protocol.SessionID, resumeID string, stored store.SessionActivity, next string) error {
	if next == "" || next == stored.Cursor {
		return nil
	}
	d.store.SetSessionActivityCursorForConversation(sessionID, resumeID, next)
	return nil
}

func (d *Daemon) clearAllSessionActivity() {
	var facts []bus.Event
	for _, session := range d.store.List("") {
		stored := d.store.GetSessionActivity(session.ID)
		if stored.Line == "" && stored.Cursor == "" {
			continue
		}
		d.store.UpdateSessionActivity(session.ID, "", time.Time{}, "")
		if stored.Line != "" {
			facts = append(facts, bus.Event{Name: FactSessionActivityChanged, Subject: string(session.ID)})
		}
	}
	d.publishFacts(facts)
}

func (d *Daemon) runActivity(ctx context.Context, c command.Caller, a command.ActivityArgs) (any, error) {
	result := protocol.ActivityStatusResult{
		PresenceTier: d.PresenceTier().String(),
		Enabled:      d.activityEnabled(),
		Sessions:     []protocol.ActivityStatusSession{},
	}
	if _, err := d.activityConfigured(); err != nil {
		result.Error = protocol.Ptr(err.Error())
	}
	for _, session := range d.sessionsForCaller(c) {
		if !c.Sees(session.ProfileID) || !d.sessionGeneratesActivity(session) {
			continue
		}
		entry := protocol.ActivityStatusSession{ID: session.ID, Label: session.Label}
		if run := d.sessionActivityRunRecord(session.ID); run.Err != "" {
			entry.Error = protocol.Ptr(run.Err)
		}
		if stored := d.profileStore(session.ProfileID).GetSessionActivity(session.ID); stored.Line != "" {
			entry.Activity = protocol.Ptr(stored.Line)
			if !stored.At.IsZero() {
				entry.ActivityAt = protocol.Ptr(string(protocol.NewTimestamp(stored.At)))
			}
		}
		result.Sessions = append(result.Sessions, entry)
	}
	return result, nil
}

func (d *Daemon) runActivityClear(ctx context.Context, c command.Caller, a command.ActivityClearArgs) (any, error) {
	notFound := command.Refuse(command.CodeSessionNotFound, "no session %q; pass a name, short id, full id or unique prefix", a.ID)
	session, err := d.resolveLiveTargetSession(a.ID, c.Profile)
	if err != nil {
		return nil, sessionRefusal(a.ID, err, notFound)
	}
	if !c.Sees(session.ProfileID) || !d.store.UpdateSessionActivity(session.ID, "", time.Time{}, "") {
		return nil, notFound
	}
	d.publishFact(FactSessionActivityChanged, string(session.ID), nil)
	return fmt.Sprintf("cleared the activity line for %s", session.ID), nil
}
