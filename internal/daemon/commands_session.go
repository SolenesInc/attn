package daemon

import (
	"context"
	"errors"
	"fmt"
	"slices"
	"sort"
	"strconv"
	"strings"
	"time"

	"github.com/victorarias/attn/internal/bus"
	"github.com/victorarias/attn/internal/command"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/stepclock"
	"github.com/victorarias/attn/internal/store"
)

const (
	sessionWaitDefaultSeconds                = 20
	sessionWaitMaxSeconds                    = 20
	sessionWaitTimer          stepclock.Name = "session-wait"
)

func (d *Daemon) sessionCommands() map[string]command.Handler {
	return map[string]command.Handler{
		"session transcript": command.Typed(d.runSessionTranscript),
		"session list":       command.Typed(d.runSessionList),
		"session show":       command.Typed(d.runSessionShow),
		"session wait":       command.Typed(d.runSessionWait),
		"session priority":   command.Typed(d.runSessionPriority),
		"session snooze":     command.Typed(d.runSessionSnooze),
		"session unsnooze": command.Typed(func(ctx context.Context, c command.Caller, a command.SessionUnsnoozeArgs) (any, error) {
			return d.snoozeEach(c, a.Ids, nil), nil
		}),
		"session rename":  command.Typed(d.runSessionRename),
		"session routing": command.Typed(d.runSessionRouting),
		"session bell":    command.Typed(d.runSessionBell),
		"session reopen":  command.Typed(d.runSessionReopen),
	}
}

func (d *Daemon) ledgerEntryInScope(c command.Caller, id string, resolve func(ref, profileID string) (sessionMatch, error)) (*protocol.SessionLedgerEntry, error) {
	id = strings.TrimSpace(id)
	notFound := command.Refuse(command.CodeSessionNotFound, "no session %q in the ledger", id)
	match, err := resolve(id, c.Profile)
	if err != nil {
		return nil, sessionRefusal(id, err, notFound)
	}
	entry := d.profileStore(match.ProfileID()).SessionLedgerEntry(match.ID())
	if entry == nil || !c.Sees(entry.ProfileID) {
		return nil, notFound
	}
	return entry, nil
}

func (d *Daemon) liveSessionInScope(c command.Caller, id protocol.SessionID) (protocol.SessionID, error) {
	session, err := d.resolveLiveTargetSession(string(id), c.Profile)
	if err != nil {
		return "", sessionRefusal(string(id), err, fmt.Errorf("unknown live session %s", id))
	}
	if !c.Sees(session.ProfileID) {
		return "", fmt.Errorf("unknown live session %s", id)
	}
	return session.ID, nil
}

var sessionListPresets = map[string]int{"today": 0, "yesterday": 1, "7d": 6, "30d": 29}

func (d *Daemon) runSessionList(ctx context.Context, c command.Caller, a command.SessionListArgs) (any, error) {
	if a.Tree {
		set := []struct {
			name string
			on   bool
		}{{"closed", a.Closed}, {"all", a.All}, {"limit", a.Limit != nil}, {"before", a.Before != ""}, {"repository", a.Repository != ""}, {"last", a.Last != ""}, {"since", a.Since != ""}, {"until", a.Until != ""}, {"reopen", a.Reopen}}
		for _, arg := range set {
			if arg.on {
				return nil, command.Usage("{tree} supports only {profile}; omit {%s} to see complete live delegation chains", arg.name)
			}
		}
		return d.sessionTree(ctx, c, strings.TrimSpace(a.Profile))
	}
	if a.Closed && a.All {
		return nil, command.Usage("{closed} and {all} ask for different lists; pass one")
	}
	msg := &protocol.SessionListMessage{Cmd: protocol.CmdSessionList}
	if a.Closed {
		msg.Closed = protocol.Ptr(true)
	}
	if a.All {
		msg.All = protocol.Ptr(true)
	}
	if a.Limit != nil {
		if *a.Limit < 0 {
			return nil, command.Usage("{limit} %d is not a number of rows", *a.Limit)
		}
		if *a.Limit > 0 {
			msg.Limit = protocol.Ptr(int(*a.Limit))
		}
	}
	profile := strings.TrimSpace(a.Profile)
	if scope := c.Profile; scope != "" {
		if profile != "" && profile != scope {
			return &protocol.SessionListResult{Entries: []protocol.SessionLedgerEntry{}}, nil
		}
		profile = scope
	} else {
		var err error
		profile, err = d.resolveLedgerProfile(profile)
		if err != nil {
			return nil, err
		}
	}
	before := strings.TrimSpace(a.Before)
	if before != "" {
		match, err := d.resolveSession(before, profile)
		switch {
		case err == nil:
			before = string(match.ID())
		case !errors.Is(err, errSessionNotFound):
			return nil, sessionRefusal(before, err, nil)
		}
	}
	for field, value := range map[**string]string{&msg.Before: before, &msg.ProfileID: profile, &msg.Repository: a.Repository} {
		if value = strings.TrimSpace(value); value != "" {
			*field = protocol.Ptr(value)
		}
	}
	if a.Reopen {
		msg.Reopen = protocol.Ptr(true)
	}
	since, until, err := sessionListWindow(a, d.clock.Wall())
	if err != nil {
		return nil, err
	}
	if since != "" {
		msg.Since = protocol.Ptr(since)
	}
	if until != "" {
		msg.Until = protocol.Ptr(until)
	}
	result, err := d.sessionLedgerPage(msg, false)
	var unknown *store.ErrUnknownLedgerCursor
	if errors.As(err, &unknown) {
		return nil, command.Refuse(command.CodeUnknownSession, "%s", err.Error())
	}
	if err != nil {
		return nil, err
	}
	return result, nil
}

func sessionListWindow(a command.SessionListArgs, now time.Time) (string, string, error) {
	if preset := strings.TrimSpace(a.Last); preset != "" {
		if strings.TrimSpace(a.Since) != "" || strings.TrimSpace(a.Until) != "" {
			return "", "", command.Usage("{last} already names a window; pass {since}/{until} instead, not both")
		}
		back, known := sessionListPresets[preset]
		if !known {
			names := make([]string, 0, len(sessionListPresets))
			for name := range sessionListPresets {
				names = append(names, name)
			}
			sort.Strings(names)
			return "", "", command.Usage("{last} %q is not a preset; pass one of: %s", preset, strings.Join(names, ", "))
		}
		since := localDayStart(now, back)
		if preset == "yesterday" {
			return since.Format(time.RFC3339), localDayStart(now, 0).Format(time.RFC3339), nil
		}
		return since.Format(time.RFC3339), "", nil
	}
	since, err := sessionListInstant("since", a.Since, now)
	if err != nil {
		return "", "", err
	}
	until, err := sessionListInstant("until", a.Until, now)
	return since, until, err
}

func localDayStart(now time.Time, daysBack int) time.Time {
	day := time.Date(now.Year(), now.Month(), now.Day()-daysBack, 12, 0, 0, 0, time.UTC)
	start := time.Date(day.Year(), day.Month(), day.Day(), 0, 0, 0, 0, now.Location())
	if start.Day() != day.Day() {
		_, dayBegins := start.ZoneBounds()
		return dayBegins
	}
	return start
}

func sessionListInstant(name, raw string, now time.Time) (string, error) {
	raw = strings.TrimSpace(raw)
	if raw == "" {
		return "", nil
	}
	if day, err := time.ParseInLocation("2006-01-02", raw, now.Location()); err == nil {
		return day.Format(time.RFC3339), nil
	}
	if at, err := time.Parse(time.RFC3339, raw); err == nil {
		return at.Format(time.RFC3339), nil
	}
	return "", command.Usage("{%s} %q is neither a date like 2026-09-05 nor an RFC3339 instant", name, raw)
}

func (d *Daemon) runSessionShow(ctx context.Context, c command.Caller, a command.SessionShowArgs) (any, error) {
	entry, err := d.ledgerEntryInScope(c, a.ID, d.resolveTargetSession)
	if err != nil {
		return nil, err
	}
	result := &protocol.SessionShowResult{Entry: *entry}
	d.decorateLedgerEntryWithUsage(&result.Entry)
	d.decorateLedgerEntryHidden(&result.Entry)
	d.decorateLedgerEntryWithTitle(&result.Entry)
	verdict, err := d.resolveReopen(ctx, *entry)
	if err != nil {
		d.logf("session show: resolve reopen eligibility for session %s: %v", entry.ID, err)
	} else {
		result.Reopen = verdict.toProtocol()
	}
	return result, nil
}

func sessionTarget(c command.Caller, target string) (protocol.SessionID, error) {
	if id := protocol.SessionID(strings.TrimSpace(target)); id != "" {
		return id, nil
	}
	if c.Session != "" {
		return c.Session, nil
	}
	return "", command.Refuse(command.CodeNoSession, "no session: pass {target} or run inside an attn session")
}

func (d *Daemon) runSessionPriority(ctx context.Context, c command.Caller, a command.SessionPriorityArgs) (any, error) {
	if a.Priority != "on" && a.Priority != "off" {
		return nil, command.Usage("priority is on or off, not %q", a.Priority)
	}
	id, err := sessionTarget(c, a.Target)
	if err != nil {
		return nil, err
	}
	if id, err = d.liveSessionInScope(c, id); err != nil {
		return nil, err
	}
	if err := d.setSessionPriority(&protocol.SetSessionPriorityMessage{SessionID: id, Priority: a.Priority == "on"}); err != nil {
		return nil, err
	}
	return fmt.Sprintf("%s priority %s", shortSessionID(id), a.Priority), nil
}

func (d *Daemon) runSessionRename(ctx context.Context, c command.Caller, a command.SessionRenameArgs) (any, error) {
	id, err := sessionTarget(c, a.Target)
	if err != nil {
		return nil, err
	}
	if id, err = d.liveSessionInScope(c, id); err != nil {
		return nil, err
	}
	if c.Principal == command.PrincipalClient {
		_, isBot := d.botOfSession(id)
		_, isRoutine := d.routineChatOfSession(id)
		if isBot || isRoutine {
			return nil, command.Refuse("not_allowed", "%s is the chat of a bot or a routine, and external clients cannot rename those", shortSessionID(id))
		}
	}
	name := strings.TrimSpace(a.Name)
	if err := d.renameSession(&protocol.RenameSessionMessage{SessionID: id, Label: name}, c.Session); err != nil {
		return nil, err
	}
	return fmt.Sprintf("%s renamed to %s", shortSessionID(id), strconv.Quote(name)), nil
}

func (d *Daemon) runSessionRouting(ctx context.Context, c command.Caller, a command.SessionRoutingArgs) (any, error) {
	routing := strings.TrimSpace(a.Routing)
	if a.Clear == (routing != "") {
		return nil, command.Refuse(command.CodeNoRouting, "pass a routing, or {clear} to remove the session's routing")
	}
	id, err := d.liveSessionInScope(c, protocol.SessionID(a.Target))
	if err != nil {
		return nil, err
	}
	stored, err := d.setSessionRouting(id, routing)
	if err != nil {
		return nil, err
	}
	if stored == "" {
		return fmt.Sprintf("%s routing cleared; the chain above or delegation.routing decides", shortSessionID(id)), nil
	}
	return fmt.Sprintf("%s delegates to %s", shortSessionID(id), stored), nil
}

func (d *Daemon) runSessionBell(ctx context.Context, c command.Caller, a command.SessionBellArgs) (any, error) {
	level := strings.TrimSpace(a.Level)
	rawUntil := strings.TrimSpace(a.Until)
	if a.Clear && (level != "" || rawUntil != "") {
		return nil, command.Usage("{clear} does not take a level or {until}")
	}
	if level == "" && rawUntil != "" {
		return nil, command.Usage("{until} requires a level (all, attention or none)")
	}
	id, err := d.liveSessionInScope(c, protocol.SessionID(a.Target))
	if err != nil {
		return nil, err
	}
	scope := c.Profile
	if scope == "" {
		scope, _ = d.store.SessionProfileID(id)
	}
	ps := d.profileStore(scope)
	session := ps.GetSession(id)
	if session == nil {
		return nil, fmt.Errorf("unknown live session %s", id)
	}
	if a.Clear {
		if _, err := d.clearSessionPushBell(session.ProfileID, "", id); err != nil {
			return nil, err
		}
		return fmt.Sprintf("%s bell cleared", shortSessionID(id)), nil
	}
	if level == "" {
		bells, err := ps.LiveSessionPhonePushBells(string(id), d.clock.Now())
		if err != nil {
			return nil, err
		}
		bell, ok := store.EffectivePhonePushBell(bells, "")
		if !ok {
			return fmt.Sprintf("%s bell default", shortSessionID(id)), nil
		}
		if !bell.Until.IsZero() {
			return fmt.Sprintf("%s bell %s until %s", shortSessionID(id), bell.Level, bell.Until.UTC().Format(time.RFC3339)), nil
		}
		return fmt.Sprintf("%s bell %s", shortSessionID(id), bell.Level), nil
	}
	if !store.ValidPhonePushLevel(level) {
		return nil, command.Usage("bell level is all, attention or none, not %q", level)
	}
	var until *time.Time
	if rawUntil != "" {
		at, err := sessionSnoozeInstant(rawUntil, d.clock.Now())
		if err != nil {
			return nil, err
		}
		utc := at.UTC()
		until = &utc
	}
	if err := d.setSessionPushBell(session.ProfileID, "", id, level, until); err != nil {
		return nil, err
	}
	if until != nil {
		return fmt.Sprintf("%s bell %s until %s", shortSessionID(id), level, until.Format(time.RFC3339)), nil
	}
	return fmt.Sprintf("%s bell %s", shortSessionID(id), level), nil
}

func (d *Daemon) runSessionSnooze(ctx context.Context, c command.Caller, a command.SessionSnoozeArgs) (any, error) {
	if strings.TrimSpace(a.Until) == "" {
		return nil, command.Usage("{until} is required")
	}
	until, err := sessionSnoozeInstant(a.Until, d.clock.Now())
	if err != nil {
		return nil, err
	}
	return d.snoozeEach(c, a.Ids, &until), nil
}

func (d *Daemon) snoozeEach(c command.Caller, ids []string, until *time.Time) protocol.SessionSnoozeResult {
	action := "unsnooze"
	if until != nil {
		action = "snooze"
	}
	result := protocol.SessionSnoozeResult{Outcomes: []protocol.SessionSnoozeOutcome{}}
	for _, raw := range ids {
		id := protocol.TrimID(protocol.SessionID(raw))
		outcome := protocol.SessionSnoozeOutcome{SessionID: id}
		live, err := d.liveSessionInScope(c, id)
		if err == nil {
			id, outcome.SessionID = live, live
			err = d.authorizeSnoozeCaller(c, id, action)
		}
		if err == nil && until != nil {
			stamp := until.UTC().Format(time.RFC3339Nano)
			if err = d.handleSnoozeTurn(&protocol.SnoozeTurnMessage{SessionID: id, Until: stamp}); err == nil {
				outcome.Until = protocol.Ptr(stamp)
			}
		} else if err == nil {
			err = d.handleWakeTurn(&protocol.WakeTurnMessage{SessionID: id})
		}
		if err != nil {
			outcome.Error = protocol.Ptr(err.Error())
		}
		result.Outcomes = append(result.Outcomes, outcome)
	}
	return result
}

func sessionSnoozeInstant(raw string, now time.Time) (time.Time, error) {
	raw = strings.TrimSpace(raw)
	if at, err := time.Parse(time.RFC3339Nano, raw); err == nil {
		if !at.After(now) {
			return time.Time{}, command.Refuse(command.CodeBadUntil, "{until} %q is in the past; choose a future instant", raw)
		}
		return at, nil
	}
	if duration, err := protocol.ParseDuration(raw); err == nil {
		if duration <= 0 {
			return time.Time{}, command.Refuse(command.CodeBadUntil, "{until} %q must be a positive duration", raw)
		}
		return now.Add(duration), nil
	}
	shape := command.Refuse(command.CodeBadUntil, "{until} %q must be an RFC3339 instant, a duration like 1h, or tomorrow, saturday or monday (optionally HH:MM)", raw)
	parts := strings.Fields(strings.ToLower(raw))
	if len(parts) == 0 || len(parts) > 2 {
		return time.Time{}, shape
	}
	hour, minute := 9, 0
	if len(parts) == 2 {
		clock, err := time.Parse("15:04", parts[1])
		if err != nil {
			return time.Time{}, command.Refuse(command.CodeBadUntil, "{until} %q: use HH:MM for the local time", raw)
		}
		hour, minute = clock.Hour(), clock.Minute()
	}
	days := 1
	switch parts[0] {
	case "tomorrow":
	case "saturday", "monday":
		weekday := time.Monday
		if parts[0] == "saturday" {
			weekday = time.Saturday
		}
		days = (int(weekday) - int(now.Weekday()) + 7) % 7
	default:
		return time.Time{}, shape
	}
	at := time.Date(now.Year(), now.Month(), now.Day()+days, hour, minute, 0, 0, now.Location())
	if !at.After(now) {
		at = at.AddDate(0, 0, 7)
	}
	return at, nil
}

func (d *Daemon) runSessionReopen(ctx context.Context, c command.Caller, a command.SessionReopenArgs) (any, error) {
	actions := []protocol.SessionReopenAction{protocol.SessionReopenActionReopen, protocol.SessionReopenActionRecreateWorktreeAndReopen, protocol.SessionReopenActionFetchRecreateAndReopen}
	action := protocol.SessionReopenAction(strings.TrimSpace(a.Action))
	if action != "" && !slices.Contains(actions, action) {
		names := make([]string, len(actions))
		for i, known := range actions {
			names[i] = string(known)
		}
		return nil, command.Refuse(command.CodeUnknownAction, "%q is not a reopen action; the actions are %s", string(action), strings.Join(names, ", "))
	}
	entry, err := d.ledgerEntryInScope(c, a.ID, d.resolveSession)
	if err != nil {
		return nil, err
	}
	outcome, err := d.reopenSession(entry.ID, action, nil)
	if err != nil {
		return nil, err
	}
	return sessionReopenResult(outcome), nil
}

func sessionWaitStateNotable(state string) bool {
	switch state {
	case string(protocol.SessionStateWaitingInput),
		string(protocol.SessionStatePendingApproval),
		string(protocol.SessionStateIdle),
		"closed":
		return true
	default:
		return false
	}
}

func (d *Daemon) runSessionWait(ctx context.Context, c command.Caller, a command.SessionWaitArgs) (any, error) {
	if len(a.Targets) == 0 {
		return nil, command.Usage("pass at least one session in {targets}")
	}
	timeout := int64(sessionWaitDefaultSeconds)
	if a.Timeout != nil {
		if *a.Timeout <= 0 || *a.Timeout > sessionWaitMaxSeconds {
			return nil, command.Usage("{timeout} must be between 1 and %d seconds", sessionWaitMaxSeconds)
		}
		timeout = *a.Timeout
	}
	waitPast := strings.TrimSpace(a.WaitPast)

	type waitTarget struct {
		id             protocol.SessionID
		profile        store.ProfileStore
		label          string
		initialState   string
		initialOpenAsk bool
	}

	targets := make([]waitTarget, 0, len(a.Targets))
	targetIDs := make(map[string]bool, len(a.Targets))
	for _, raw := range a.Targets {
		ref := strings.TrimSpace(raw)
		if ref == "" {
			return nil, command.Usage("{targets} contains an empty session reference")
		}
		notFound := command.Refuse(command.CodeSessionNotFound, "no session %q", ref)
		match, err := d.resolveTargetSession(ref, c.Profile)
		if err != nil {
			return nil, sessionRefusal(ref, err, notFound)
		}
		if !c.Sees(match.ProfileID()) {
			return nil, notFound
		}
		profile := d.profileStore(match.ProfileID())
		label := ""
		if entry := profile.SessionLedgerEntry(match.ID()); entry != nil {
			label = entry.Label
		}
		targets = append(targets, waitTarget{id: match.ID(), profile: profile, label: label})
		targetIDs[string(match.ID())] = true
	}

	wake := make(chan struct{}, 1)
	unsubscribe := d.eventBus.Subscribe(bus.Filter{
		FactSessionStateChanged,
		FactSessionClosed,
		FactSessionUnregistered,
		FactSessionPTYExited,
		FactSessionTerminated,
		FactAskOpened,
	}, func(ev bus.Event) {
		if ev.Name != FactAskOpened && !targetIDs[ev.Subject] {
			return
		}
		select {
		case wake <- struct{}{}:
		default:
		}
	})
	defer unsubscribe()

	snapshot := func(initial bool) ([]protocol.SessionWaitEntry, bool, error) {
		entries := make([]protocol.SessionWaitEntry, len(targets))
		ready := false
		for i := range targets {
			t := &targets[i]
			live := t.profile.GetSession(t.id)
			entry := protocol.SessionWaitEntry{ID: t.id}
			if live == nil {
				entry.Closed = true
				entry.State = "closed"
				if t.label != "" {
					entry.Label = protocol.Ptr(t.label)
				}
			} else {
				entry.State = string(live.State)
				label := live.Label
				if label == "" {
					label = t.label
				} else {
					t.label = label
				}
				if label != "" {
					entry.Label = protocol.Ptr(label)
				}
				hasAsk, err := d.store.HasOpenAskFrom(live.ID)
				if err != nil {
					return nil, false, err
				}
				entry.OpenAsk = hasAsk
			}
			if initial {
				t.initialState = entry.State
				t.initialOpenAsk = entry.OpenAsk
			}
			entry.Changed = entry.State != t.initialState || entry.OpenAsk != t.initialOpenAsk
			entries[i] = entry
			switch {
			case entry.Closed, entry.OpenAsk:
				ready = true
			case waitPast != "":
				if entry.State != waitPast {
					ready = true
				}
			case sessionWaitStateNotable(entry.State), entry.Changed:
				ready = true
			}
		}
		return entries, ready, nil
	}

	entries, ready, err := snapshot(true)
	if err != nil {
		return nil, err
	}
	if ready {
		return &protocol.SessionWaitResult{Entries: entries, TimedOut: false}, nil
	}

	timedOut := make(chan struct{})
	timer := d.clock.AfterFunc(sessionWaitTimer, time.Duration(timeout)*time.Second, func() {
		close(timedOut)
	})
	defer timer.Stop()

	for {
		select {
		case <-wake:
			entries, ready, err := snapshot(false)
			if err != nil {
				return nil, err
			}
			if ready {
				return &protocol.SessionWaitResult{Entries: entries, TimedOut: false}, nil
			}
		case <-timedOut:
			entries, ready, err := snapshot(false)
			if err != nil {
				return nil, err
			}
			return &protocol.SessionWaitResult{Entries: entries, TimedOut: !ready}, nil
		case <-ctx.Done():
			return nil, ctx.Err()
		case <-d.life.Done():
			return nil, errDaemonStopping
		}
	}
}
