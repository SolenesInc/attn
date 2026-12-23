package daemon

import (
	"context"
	"slices"
	"strings"
	"time"

	"github.com/victorarias/attn/internal/attention"
	"github.com/victorarias/attn/internal/command"
	"github.com/victorarias/attn/internal/garden"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/sessionmonitor"
	"github.com/victorarias/attn/internal/who"
)

func (d *Daemon) attentionFacts(ctx context.Context, session *protocol.Session, view sessionmonitor.View, hasView bool, now time.Time) attention.Facts {
	facts, _ := d.readAttentionFacts(ctx, session, view, hasView, now)
	return facts
}

func (d *Daemon) readAttentionFacts(ctx context.Context, session *protocol.Session, view sessionmonitor.View, hasView bool, now time.Time) (attention.Facts, error) {
	state := session.State
	since := protocol.Timestamp(session.StateSince).Time()
	reason := protocol.Deref(session.StateReason)
	turn := view.Turn.V
	turnOwed := turn.OpenedAt.After(turn.SettledAt)
	if hasView {
		state = view.State.V.State
		since = view.State.V.Since
		reason = view.State.V.Reason
	} else if session.TurnOpenedAt != nil {
		turnOwed = true
	}
	lastMessage, msgErr := d.readAttentionLastMessage(ctx, session.ID)
	facts := attention.Facts{
		State:        state,
		InStateFor:   attention.AgeOf(since, now),
		RunStartedBy: attention.RunStartedByUser,
		TurnOwed:     turnOwed,
		OpenTool:     openTool(state, reason, since, now),
		Background: attention.Background{
			Reported: d.signalsOf(session.Agent, session.Kind).ReportsBackgroundTasks && view.BackgroundReported.V,
			Tasks:    backgroundFacts(view.BackgroundTasks.V, now),
		},
		Launch:       attention.LaunchedByUser,
		ResultGoesTo: attention.ResultToUser,
		LastMessage:  lastMessage,
	}
	if view.NotificationRun.V || view.NotificationStop.V {
		facts.RunStartedBy = attention.RunStartedByNotification
	}
	if heard := lastHeardFrom(view); !heard.IsZero() {
		facts.SinceModelRequest = protocol.Ptr(attention.AgeOf(heard, now))
	}
	focused := d.sessionFocusedAt(session.ID)
	facts.ReportUnread = !turn.OpenedAt.IsZero() && turn.OpenedAt.After(focused)
	facts.UserFocusedAfterStop = state != protocol.SessionStateWorking && focused.After(since)
	if until := turn.SnoozedUntil; d.snoozing(until) {
		facts.Wakes = append(facts.Wakes, attention.Wake{Kind: attention.WakeSnooze, In: protocol.Ptr(attention.AgeOf(d.clock.Now(), until))})
	}

	seeds := d.attentionGarden(session.ProfileID)
	if dispatch, delegated := d.gardenDispatch(session.ID); delegated {
		facts.Launch = attention.LaunchedByDelegation
		stake, _ := d.gardenDispatchCrown(session.ID)
		facts.ResultGoesTo = d.resultRecipient(session.ID, stake, dispatch)
		if stake != "" {
			facts.Stake = seeds.seed(stake)
		}
	}
	tended := d.attentionTendedSeeds(session)
	for _, id := range tended {
		if facts.Stake == nil || id != facts.Stake.ID {
			if seed := seeds.seed(id); seed != nil {
				facts.Tended = append(facts.Tended, *seed)
			}
		}
		if seed, ok := seeds.byID[id]; ok {
			if row, ok := seeds.read.parties.waits[id]; ok && waitOf(seed, &row) != nil {
				facts.Wakes = append(facts.Wakes, attention.Wake{Kind: attention.WakeWait, Seed: id, In: protocol.Ptr(attention.AgeOf(now, row.Deadline))})
			}
		}
	}
	facts.Wakes = append(facts.Wakes, d.seedWakes(ctx, session, tended, seeds)...)
	facts.Wakes = append(facts.Wakes, d.askWakes(session.ID, now, latest(turn.OpenedAt, turn.SettledAt))...)
	facts.Delegates = d.attentionDelegates(ctx, session.ID)
	facts.WatchedPRs = d.watchedPullRequests(session.ID)
	facts.Automation = d.automationOf(session.ID, now)
	return facts, msgErr
}

func (d *Daemon) automationOf(session protocol.SessionID, now time.Time) *attention.Automation {
	record, err := d.store.GetLatestAutomationProvenanceRecordForSession(session)
	if err != nil {
		d.logf("attention facts: automation of %s: %v", session, err)
	}
	if record == nil {
		return nil
	}
	provenance, spec, err := automationProvenance(*record)
	if err != nil {
		d.logf("attention facts: automation of %s: %v", session, err)
		return nil
	}
	if protocol.Deref(provenance.Superseded) {
		return &attention.Automation{Name: record.DefinitionName, Replaced: true}
	}
	if record.SingletonSessionID != session || spec.Trigger.Schedule == nil {
		return nil
	}
	definition, err := d.store.GetAutomationDefinition(record.DefinitionID)
	if err != nil {
		d.logf("attention facts: automation %d of %s: %v", record.DefinitionID, session, err)
	}
	if definition == nil {
		return nil
	}
	next, due := d.automationNextRun(*definition, *spec.Trigger.Schedule, now)
	if !due {
		return nil
	}
	nextRunIn := attention.AgeOf(now, next)
	return &attention.Automation{Name: record.DefinitionName, NextRunIn: &nextRunIn}
}

func openTool(state protocol.SessionState, reason string, since, now time.Time) *attention.Tool {
	if state != protocol.SessionStatePendingApproval {
		return nil
	}
	return &attention.Tool{Reason: reason, OpenFor: attention.AgeOf(since, now)}
}

func backgroundFacts(tasks []sessionmonitor.BackgroundTask, now time.Time) []attention.Task {
	facts := make([]attention.Task, 0, len(tasks))
	for _, task := range tasks {
		facts = append(facts, attention.Task{
			ID:          protocol.Deref(task.ID),
			Kind:        protocol.Deref(task.Kind),
			Description: protocol.Deref(task.Description),
			Command:     protocol.Deref(task.Command),
			AgentType:   protocol.Deref(task.AgentType),
			Name:        protocol.Deref(task.Name),
			Server:      protocol.Deref(task.Server),
			Tool:        protocol.Deref(task.Tool),
			WakesAgent:  string(protocol.Deref(task.Wakes)),
			Age:         attention.AgeOf(task.StartedAt, now),
		})
	}
	return facts
}

func (d *Daemon) readAttentionLastMessage(ctx context.Context, session protocol.SessionID) (string, error) {
	answer, err := Call[protocol.MonitorLastAssistantResult](ctx, d.router(), protocol.MonitorLastAssistantMessage{Cmd: protocol.CmdMonitorLastAssistant, SessionID: session})
	if err != nil {
		return "", err
	}
	message := []rune(answer.Text)
	return string(message[max(0, len(message)-attention.LastMessageMaxChars):]), nil
}

func (d *Daemon) sessionFocusedAt(session protocol.SessionID) time.Time {
	times, err := d.store.SessionFocusTimes()
	if err != nil {
		d.logf("attention facts: session focus: %v", err)
	}
	return protocol.Timestamp(times[session]).Time()
}

func (d *Daemon) resultRecipient(session protocol.SessionID, stake string, dispatch garden.Execution) attention.Recipient {
	if role := d.sessionDelegationRoles()[session]; role != nil && role.Builtin != nil {
		switch *role.Builtin {
		case protocol.BuiltinDelegationRolePathfinder, protocol.BuiltinDelegationRoleOrchestrator, protocol.BuiltinDelegationRolePrototyper:
			return attention.ResultToUser
		}
	}
	dispatcher, awake := d.dispatcherAwake(dispatch.Dispatcher)
	if !awake || stake == "" {
		return attention.ResultToNobody
	}
	if watching, err := d.store.GardenSeedWatching(d.partyOfSession(dispatcher), stake); err != nil || !watching {
		return attention.ResultToNobody
	}
	return attention.ResultToDispatcher
}

func (d *Daemon) attentionTendedSeeds(session *protocol.Session) []string {
	presence, err := d.presenceWithSeeds(command.Caller{Session: session.ID, Profile: session.ProfileID})
	if err != nil {
		d.logf("attention facts: tended seeds of %s: %v", session.ID, err)
	}
	return presence.SeedIds
}

type attentionSeeds struct {
	read gardenRead
	byID map[string]garden.Seed
}

func (d *Daemon) attentionGarden(profile string) attentionSeeds {
	read, err := d.readGarden(profile)
	if err != nil {
		d.logf("attention facts: garden of %s: %v", profile, err)
	}
	byID := make(map[string]garden.Seed, len(read.seeds))
	for _, seed := range read.seeds {
		byID[seed.ID] = seed
	}
	return attentionSeeds{read: read, byID: byID}
}

func (s attentionSeeds) seed(id string) *attention.Seed {
	seed, ok := s.byID[id]
	if !ok {
		return nil
	}
	tally := s.read.plots.EffectiveCheckTally(id)
	return &attention.Seed{ID: id, Slug: seed.StepSlug, Title: seed.Title, Status: string(seed.Status), ChecksDone: tally.Reported + tally.Confirmed, ChecksTotal: tally.Total}
}

func (d *Daemon) seedWakes(ctx context.Context, session *protocol.Session, tended []string, seeds attentionSeeds) []attention.Wake {
	party := d.partyOfSession(session.ID)
	var wakes []attention.Wake
	watched, err := d.store.GardenSeedsWatchedBy(party)
	if err != nil {
		d.logf("attention facts: seeds watched by %s: %v", session.ID, err)
	}
	for _, id := range watched {
		seed, ok := seeds.byID[id]
		if !ok || slices.Contains(tended, id) || garden.Closed(string(seed.Status)) {
			continue
		}
		wake := attention.Wake{Kind: attention.WakeWatchedSeed, Seed: id, SeedStatus: string(seed.Status)}
		if !seed.Tender.IsZero() {
			wake.TenderLive = protocol.Ptr(d.partyLive(ctx, seed.Tender))
		}
		wakes = append(wakes, wake)
	}
	return wakes
}

func (d *Daemon) partyLive(ctx context.Context, party who.Party) bool {
	if session, ok := party.Session(); ok {
		return d.sessionLive(ctx, session)
	}
	_, live := d.liveSessionOf(party)
	return live
}

func (d *Daemon) askWakes(session protocol.SessionID, now, turnMoved time.Time) []attention.Wake {
	asks, err := d.store.OpenAsksFrom(session)
	if err != nil {
		d.logf("attention facts: asks of %s: %v", session, err)
	}
	wakes := make([]attention.Wake, 0, len(asks))
	for _, ask := range asks {
		wake := attention.Wake{Kind: attention.WakeAsk, Subject: ask.Subject}
		if asked := protocol.Timestamp(ask.CreatedAt).Time(); !asked.IsZero() {
			wake.Waited = protocol.Ptr(attention.AgeOf(asked, now))
			wake.SentSinceTurn = asked.After(turnMoved)
		}
		wakes = append(wakes, wake)
	}
	return wakes
}

func (d *Daemon) attentionDelegates(ctx context.Context, session protocol.SessionID) []attention.Delegate {
	var delegates []attention.Delegate
	for delegate, actor := range d.gardenDispatchersBySession() {
		dispatcher, _ := d.sessionOfActor(actor)
		record := d.store.Get(delegate)
		if dispatcher != session || record == nil {
			continue
		}
		view, hasView := d.sessionRuntimeView(delegate)
		state := record.State
		owesTurn := record.TurnOpenedAt != nil
		if hasView {
			state = view.State.V.State
			owesTurn = view.Turn.V.OpenedAt.After(view.Turn.V.SettledAt)
		}
		entry := attention.Delegate{
			Session:      delegate,
			Live:         d.sessionLive(ctx, delegate),
			State:        state,
			OwesUserTurn: owesTurn,
		}
		if stake, ok := d.gardenDispatchCrown(delegate); ok {
			entry.Stake = stake
			dispatch, _ := d.gardenDispatch(delegate)
			entry.ReportsHere = d.resultRecipient(delegate, stake, dispatch) == attention.ResultToDispatcher
		}
		delegates = append(delegates, entry)
	}
	slices.SortFunc(delegates, func(a, b attention.Delegate) int { return strings.Compare(string(a.Session), string(b.Session)) })
	return delegates
}

func (d *Daemon) watchedPullRequests(session protocol.SessionID) []attention.PR {
	var prs []attention.PR
	for _, pr := range d.sessionPullRequestsTo(session, d.inboxRoleAddresses(session)) {
		if !protocol.Deref(pr.Watching) {
			continue
		}
		prs = append(prs, attention.PR{URL: pr.URL, State: pr.State, CI: protocol.Deref(pr.CIStatus), CheckedAt: protocol.Deref(pr.StatusFetchedAt)})
	}
	return prs
}

func (d *Daemon) dispatcherAwake(dispatcher who.Actor) (protocol.SessionID, bool) {
	if live, ok := d.sessionOfActor(dispatcher); ok {
		return live, true
	}
	party, ok := dispatcher.Party()
	if !ok {
		return "", false
	}
	session, ok := party.Session()
	if !ok {
		return "", false
	}
	stake, ok := d.tendedStakeOf(session)
	if !ok {
		return "", false
	}
	if wait, err := d.seedWait(stake); err != nil || wait == nil {
		return "", false
	}
	return session, true
}
