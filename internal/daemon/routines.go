package daemon

import (
	"cmp"
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"strconv"
	"strings"
	"time"

	"github.com/google/uuid"

	"github.com/victorarias/attn/internal/automation"
	"github.com/victorarias/attn/internal/bot"
	"github.com/victorarias/attn/internal/chatlog"
	"github.com/victorarias/attn/internal/command"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/store"
)

const (
	routineNoBot            = "no_bot"
	routineBotNotFound      = "bot_not_found"
	routineNotFound         = "not_found"
	routineExists           = "exists"
	routineBadSchedule      = "bad_schedule"
	routinePassed           = "passed"
	routineInvalid          = "invalid"
	routineNothingToSet     = "nothing_to_set"
	routineRevisionConflict = "revision_conflict"
	routineOff              = "off"
	routineWorking          = "working"
	routineNothingToRevert  = "nothing_to_revert"
	routineNotInRun         = "not_in_a_run"
)

const (
	routineRunsListed = 1
	routineRunsShown  = 10
)

type routineNameTaken struct{ bot, name string }

func (e routineNameTaken) Error() string {
	return fmt.Sprintf("the bot %s has the routine %s already", e.bot, e.name)
}

type routineChange struct {
	name     *string
	cron     *string
	at       *string
	timeZone *string
	catchUp  *string
	prompt   *string
	enabled  *bool
	revision *int
}

func (c routineChange) changesSpec() bool {
	return c.name != nil || c.cron != nil || c.at != nil || c.timeZone != nil || c.catchUp != nil || c.prompt != nil
}

func (d *Daemon) routineCommands() map[string]command.Handler {
	return map[string]command.Handler{
		"routine ls":     command.Typed(d.runRoutineLs),
		"routine show":   command.Typed(d.runRoutineShow),
		"routine new":    command.Typed(d.runRoutineNew),
		"routine set":    command.Typed(d.runRoutineSet),
		"routine remove": command.Typed(d.runRoutineRemove),
		"routine run":    command.Typed(d.runRoutineRun),
		"routine revert": command.Typed(d.runRoutineRevert),
		"routine report": command.Typed(d.runRoutineReport),
	}
}

type routineScope struct {
	profile string
	by      protocol.SessionID
	bot     bot.Bot
	hasBot  bool
}

func (d *Daemon) routineScopeOf(c command.Caller, ref string) (routineScope, error) {
	profile, err := d.botsProfile(c)
	if err != nil {
		return routineScope{}, err
	}
	if strings.TrimSpace(ref) != "" {
		b, err := d.routineBot(profile, ref)
		return routineScope{profile: profile, by: c.Session, bot: b, hasBot: true}, err
	}
	b, ok := d.botRunning(c.Session)
	return routineScope{profile: profile, by: c.Session, bot: b, hasBot: ok}, nil
}

func (d *Daemon) routineBot(profile, ref string) (bot.Bot, error) {
	b, err := d.botNamed(profile, ref)
	var refusal *command.Refusal
	if errors.As(err, &refusal) && refusal.Code == botNotFound {
		return bot.Bot{}, command.Refuse(routineBotNotFound, "%s", refusal.Message)
	}
	return b, err
}

func (s routineScope) requireBot() error {
	if s.hasBot {
		return nil
	}
	return command.Refuse(routineNoBot, "name the bot")
}

func (d *Daemon) routineNamed(scope routineScope, ref string, removedToo bool) (store.AutomationDefinition, error) {
	ref = strings.TrimSpace(ref)
	if scope.hasBot {
		routines, err := d.store.ListRoutines(scope.bot.ID)
		if err != nil {
			return store.AutomationDefinition{}, err
		}
		for _, routine := range routines {
			if strings.EqualFold(routine.Name, ref) {
				return routine, nil
			}
		}
	}
	id, err := strconv.Atoi(ref)
	if err != nil {
		if err := scope.requireBot(); err != nil {
			return store.AutomationDefinition{}, err
		}
		return store.AutomationDefinition{}, command.Refuse(routineNotFound, "the bot %s has no routine %s", scope.bot.Name, ref)
	}
	routine, err := d.routineByID(scope.profile, id, removedToo)
	if err != nil {
		return store.AutomationDefinition{}, err
	}
	if scope.hasBot && routineSpec(routine).Bot != scope.bot.ID {
		return store.AutomationDefinition{}, command.Refuse(routineNotFound, "the bot %s has no routine %d", scope.bot.Name, id)
	}
	return routine, nil
}

func (d *Daemon) routineByID(profile string, id int, removedToo bool) (store.AutomationDefinition, error) {
	read := d.profileStore(profile).GetAutomationDefinition
	if removedToo {
		read = d.profileStore(profile).GetAutomationDefinitionIncludingDeleted
	}
	definition, err := read(id)
	if err != nil {
		return store.AutomationDefinition{}, err
	}
	if definition == nil || routineSpec(*definition).Bot == "" {
		return store.AutomationDefinition{}, command.Refuse(routineNotFound, "this profile has no routine %d", id)
	}
	return *definition, nil
}

func routineSpec(definition store.AutomationDefinition) automation.DefinitionSpec {
	var spec automation.DefinitionSpec
	_ = json.Unmarshal([]byte(definition.SpecJSON), &spec)
	return spec
}

func (d *Daemon) runRoutineLs(_ context.Context, c command.Caller, a command.RoutineLsArgs) (any, error) {
	scope, err := d.routineScopeOf(c, a.Bot)
	if err == nil {
		err = scope.requireBot()
	}
	if err != nil {
		return nil, err
	}
	routines, err := d.store.ListRoutines(scope.bot.ID)
	if err != nil {
		return nil, err
	}
	result := protocol.RoutineListResult{Routines: make([]protocol.Routine, 0, len(routines))}
	for _, routine := range routines {
		wire, err := d.routineWire(routine, routineRunsListed)
		if err != nil {
			return nil, err
		}
		result.Routines = append(result.Routines, wire)
	}
	return result, nil
}

func (d *Daemon) runRoutineShow(_ context.Context, c command.Caller, a command.RoutineShowArgs) (any, error) {
	_, routine, err := d.routineAsked(c, a.Bot, a.Routine, true)
	if err != nil {
		return nil, err
	}
	return d.routineWire(routine, routineRunsShown)
}

func (d *Daemon) routineAsked(c command.Caller, botRef, ref string, removedToo bool) (routineScope, store.AutomationDefinition, error) {
	scope, err := d.routineScopeOf(c, botRef)
	if err != nil {
		return scope, store.AutomationDefinition{}, err
	}
	routine, err := d.routineNamed(scope, ref, removedToo)
	return scope, routine, err
}

func (d *Daemon) runRoutineNew(ctx context.Context, c command.Caller, a command.RoutineNewArgs) (any, error) {
	scope, err := d.routineScopeOf(c, a.Bot)
	if err == nil {
		err = scope.requireBot()
	}
	if err != nil {
		return nil, err
	}
	return d.routineAnswer(d.newRoutine(ctx, scope, a.Name, a.Prompt, automation.ScheduleSpec{Cron: a.Cron, At: a.At, TimeZone: a.TimeZone}, a.CatchUp))
}

func (d *Daemon) runRoutineSet(ctx context.Context, c command.Caller, a command.RoutineSetArgs) (any, error) {
	scope, routine, err := d.routineAsked(c, a.Bot, a.Routine, false)
	if err != nil {
		return nil, err
	}
	return d.routineAnswer(d.setRoutine(ctx, scope, routine, routineChange{
		name: optional(a.Name), cron: optional(a.Cron), at: optional(a.At), timeZone: a.TimeZone,
		catchUp: optional(a.CatchUp), prompt: optional(a.Prompt), enabled: a.Enabled,
	}))
}

func (d *Daemon) runRoutineRemove(ctx context.Context, c command.Caller, a command.RoutineRemoveArgs) (any, error) {
	scope, routine, err := d.routineAsked(c, a.Bot, a.Routine, false)
	if err != nil {
		return nil, err
	}
	return d.routineAnswer(d.removeRoutine(ctx, scope, routine, nil))
}

func (d *Daemon) runRoutineReport(ctx context.Context, c command.Caller, a command.RoutineReportArgs) (any, error) {
	report := strings.TrimSpace(a.Report)
	if report == "" {
		return nil, command.Usage("{report} is empty")
	}
	notInRun := command.Refuse(routineNotInRun, "{attn routine report} works only in a routine's run.")
	if _, ok := d.routineChatOfSession(c.Session); !ok {
		return nil, notInRun
	}
	err := d.noteOnRun(ctx, c.Session, chatlog.Notice{Event: chatlog.NoticeReported, Text: report})
	if errors.Is(err, chatlog.ErrNotRunning) {
		return nil, notInRun
	}
	return protocol.RoutineReportResult{Outcome: protocol.RoutineReportOutcomeHandedAtEnd}, err
}

func (d *Daemon) noteOnRun(ctx context.Context, session protocol.SessionID, notice chatlog.Notice) error {
	log, err := d.chatLog()
	if err != nil {
		return err
	}
	notice.At = d.clock.Now().UnixMilli()
	_, err = log.Chat(string(session)).Commit(ctx, chatlog.Batch{Entries: []chatlog.Change{chatlog.Note{Notice: notice}}})
	return err
}

func (d *Daemon) runRoutineRun(ctx context.Context, c command.Caller, a command.RoutineRunArgs) (any, error) {
	scope, routine, err := d.routineAsked(c, a.Bot, a.Routine, false)
	if err != nil {
		return nil, err
	}
	run, err := d.runRoutineNow(ctx, scope.profile, routine)
	if err != nil {
		return nil, err
	}
	return d.routineRunWire(*run), nil
}

func (d *Daemon) runRoutineRevert(ctx context.Context, c command.Caller, a command.RoutineRevertArgs) (any, error) {
	scope, routine, err := d.routineAsked(c, a.Bot, a.Routine, true)
	if err != nil {
		return nil, err
	}
	return d.routineAnswer(d.revertRoutine(ctx, scope, routine, nil))
}

func (d *Daemon) routineAnswer(routine store.AutomationDefinition, err error) (any, error) {
	if err != nil {
		return nil, err
	}
	return d.routineWire(routine, 0)
}

func (d *Daemon) newRoutine(ctx context.Context, scope routineScope, name, prompt string, schedule automation.ScheduleSpec, catchUp string) (store.AutomationDefinition, error) {
	return d.saveRoutine(ctx, scope, automation.DefinitionSpec{
		APIVersion: automation.APIVersion,
		Name:       strings.TrimSpace(name),
		Bot:        scope.bot.ID,
		Prompt:     prompt,
		Trigger:    automation.TriggerSpec{Type: "scheduled", Schedule: &schedule, CatchUp: cmp.Or(catchUp, "latest")},
	}, nil)
}

func (d *Daemon) setRoutine(ctx context.Context, scope routineScope, routine store.AutomationDefinition, change routineChange) (store.AutomationDefinition, error) {
	if !change.changesSpec() && change.enabled == nil {
		return routine, command.Refuse(routineNothingToSet, "nothing to change")
	}
	if change.cron != nil && change.at != nil {
		return routine, command.Refuse(routineBadSchedule, "a routine has a cron or an at, not both")
	}
	if change.revision != nil && routine.Revision != *change.revision {
		return routine, routineMoved(routine)
	}
	if change.changesSpec() {
		spec := routineSpec(routine)
		change.applyTo(&spec)
		saved, err := d.saveRoutine(ctx, scope, spec, &routine.Revision)
		if err != nil {
			return routine, err
		}
		routine = saved
	}
	if change.enabled != nil {
		switched, err := d.automationSetEnabled(ctx, scope.profile, routine.ID, *change.enabled)
		if err != nil {
			return routine, err
		}
		routine = *switched
	}
	return routine, nil
}

func (c routineChange) applyTo(spec *automation.DefinitionSpec) {
	if c.name != nil {
		spec.Name = strings.TrimSpace(*c.name)
	}
	if c.prompt != nil {
		spec.Prompt = *c.prompt
	}
	if c.catchUp != nil {
		spec.Trigger.CatchUp = *c.catchUp
	}
	schedule := *spec.Trigger.Schedule
	if c.cron != nil {
		schedule.Cron, schedule.At = *c.cron, ""
	}
	if c.at != nil {
		schedule.Cron, schedule.At = "", *c.at
	}
	if c.timeZone != nil {
		schedule.TimeZone = *c.timeZone
	}
	spec.Trigger.Schedule = &schedule
}

func (d *Daemon) saveRoutine(ctx context.Context, scope routineScope, spec automation.DefinitionSpec, revision *int) (store.AutomationDefinition, error) {
	raw, err := json.Marshal(spec)
	if err != nil {
		return store.AutomationDefinition{}, err
	}
	checked, canonical, err := d.validateAutomationSpec(string(raw), scope.profile)
	if err != nil {
		return store.AutomationDefinition{}, routineRefusal(&automationRefusal{Code: automationErrCodeValidation, Err: err})
	}
	unmoved := func(existing *store.AutomationDefinition) error {
		if revision != nil && (existing == nil || existing.DeletedAt != nil || existing.Revision != *revision) {
			return &automationRefusal{Code: automationErrCodeRevisionConflict, Err: errors.New("the routine changed while you were changing it")}
		}
		return nil
	}
	saved, err := d.saveAutomation(ctx, checked, canonical, scope.profile, unmoved, nil, false, automationChange{by: scope.by})
	if err != nil {
		return store.AutomationDefinition{}, routineRefusal(err)
	}
	return *saved, nil
}

func (d *Daemon) removeRoutine(ctx context.Context, scope routineScope, routine store.AutomationDefinition, revision *int) (store.AutomationDefinition, error) {
	unmoved := func(existing *store.AutomationDefinition) error {
		if revision != nil && existing.Revision != *revision {
			return routineMoved(*existing)
		}
		return nil
	}
	if err := d.automationRemove(ctx, scope.profile, routine.ID, unmoved, automationChange{by: scope.by}); err != nil {
		return routine, err
	}
	return d.routineByID(scope.profile, routine.ID, true)
}

func (d *Daemon) revertRoutine(ctx context.Context, scope routineScope, routine store.AutomationDefinition, revision *int) (store.AutomationDefinition, error) {
	if revision != nil && routine.Revision != *revision {
		return routine, routineMoved(routine)
	}
	reverted, err := d.automationRevert(ctx, scope.profile, routine.ID, scope.by)
	if err != nil {
		return routine, routineRefusal(err)
	}
	return *reverted, nil
}

func (d *Daemon) runRoutineNow(ctx context.Context, profile string, routine store.AutomationDefinition) (*store.AutomationRun, error) {
	if !routine.Enabled {
		return nil, command.Refuse(routineOff, "the routine %s is off", routine.Name)
	}
	run, err := d.automationRun(ctx, profile, routine.ID, uuid.NewString(), "{}", true)
	if err != nil {
		return nil, err
	}
	if run.CancelReason == store.AutomationCancelReasonRoutineChatBusy {
		return nil, command.Refuse(routineWorking, "the last run of the routine %s still works, or was just stopped", routine.Name)
	}
	return run, nil
}

func routineMoved(routine store.AutomationDefinition) error {
	return command.Refuse(routineRevisionConflict, "the routine %s is at revision %d now", routine.Name, routine.Revision)
}

func routineRefusal(err error) error {
	var refusal *automationRefusal
	if !errors.As(err, &refusal) {
		return err
	}
	message := refusal.Error()
	var taken routineNameTaken
	switch {
	case refusal.Code == automationErrCodeRevisionConflict:
		return command.Refuse(routineRevisionConflict, "%s", message)
	case refusal.Code == automationErrCodeNothingToRevert:
		return command.Refuse(routineNothingToRevert, "the routine has no earlier version")
	case errors.As(err, &taken):
		return command.Refuse(routineExists, "%s", message)
	case errors.Is(err, automation.ErrTimePassed):
		return command.Refuse(routinePassed, "%s", message)
	case strings.HasPrefix(message, "schedule"):
		return command.Refuse(routineBadSchedule, "%s", strings.ReplaceAll(message, "schedule.", ""))
	}
	return command.Refuse(routineInvalid, "%s", message)
}

func (d *Daemon) handleRoutineMessage(client *wsClient, msg any) {
	profile, ctx := client.selectedProfile(), d.life.Context()
	scope := routineScope{profile: profile}
	var requestID string
	var act func() error
	onRoutine := func(id int, removedToo bool, change func(store.AutomationDefinition) error) func() error {
		return func() error {
			routine, err := d.routineByID(profile, id, removedToo)
			if err != nil {
				return err
			}
			return change(routine)
		}
	}
	switch m := msg.(type) {
	case *protocol.RoutineNewMessage:
		requestID = m.RequestID
		act = func() error {
			b, err := d.routineBot(profile, m.Bot)
			if err != nil {
				return err
			}
			schedule := automation.ScheduleSpec{Cron: protocol.Deref(m.Cron), At: protocol.Deref(m.At), TimeZone: protocol.Deref(m.TimeZone)}
			_, err = d.newRoutine(ctx, routineScope{profile: profile, bot: b}, m.Name, m.Prompt, schedule, string(protocol.Deref(m.CatchUp)))
			return err
		}
	case *protocol.RoutineSetMessage:
		requestID = m.RequestID
		change := routineChange{name: m.Name, cron: m.Cron, at: m.At, timeZone: m.TimeZone, prompt: m.Prompt, enabled: m.Enabled, revision: m.Revision}
		if m.CatchUp != nil {
			change.catchUp = protocol.Ptr(string(*m.CatchUp))
		}
		act = onRoutine(m.Routine, false, func(routine store.AutomationDefinition) error {
			_, err := d.setRoutine(ctx, scope, routine, change)
			return err
		})
	case *protocol.RoutineRemoveMessage:
		requestID = m.RequestID
		act = onRoutine(m.Routine, false, func(routine store.AutomationDefinition) error {
			_, err := d.removeRoutine(ctx, scope, routine, m.Revision)
			return err
		})
	case *protocol.RoutineRunMessage:
		requestID = m.RequestID
		act = onRoutine(m.Routine, false, func(routine store.AutomationDefinition) error {
			_, err := d.runRoutineNow(ctx, profile, routine)
			return err
		})
	case *protocol.RoutineRevertMessage:
		requestID = m.RequestID
		act = onRoutine(m.Routine, true, func(routine store.AutomationDefinition) error {
			_, err := d.revertRoutine(ctx, scope, routine, m.Revision)
			return err
		})
	}
	err := d.botsRefusal()
	if err == nil {
		err = act()
	}
	d.answerCommand(client, &requestID, err)
}

func (d *Daemon) routineWire(definition store.AutomationDefinition, runs int) (protocol.Routine, error) {
	spec := routineSpec(definition)
	if spec.Trigger.Schedule == nil {
		return protocol.Routine{}, fmt.Errorf("routine %d has no schedule", definition.ID)
	}
	schedule := *spec.Trigger.Schedule
	wire := protocol.Routine{
		ID:       definition.ID,
		Name:     definition.Name,
		Bot:      spec.Bot,
		Cron:     optional(schedule.Cron),
		At:       optional(schedule.At),
		TimeZone: optional(schedule.TimeZone),
		CatchUp:  protocol.RoutineCatchUp(spec.Trigger.CatchUp),
		When:     triggerWords(spec),
		Prompt:   spec.Prompt,
		Enabled:  definition.Enabled,
		Revision: definition.Revision,
		Removed:  definition.DeletedAt != nil,
	}
	if next, due := d.automationNextRun(definition, schedule, d.clock.Now()); due && !wire.Removed {
		wire.NextRunAt = protocol.Ptr(next.Format(time.RFC3339))
	}
	if chat, ok, err := d.store.RoutineChatOf(definition.ID); err != nil {
		return protocol.Routine{}, err
	} else if ok && d.profileStore(definition.ProfileID).GetSession(chat.Session) != nil {
		wire.Session = protocol.Ptr(chat.Session)
	}
	if runs == 0 {
		return wire, nil
	}
	newest, err := d.store.ListRoutineRuns(definition.ID, runs)
	if err != nil {
		return protocol.Routine{}, err
	}
	wire.Runs = make([]protocol.RoutineRun, 0, len(newest))
	for _, run := range newest {
		wire.Runs = append(wire.Runs, d.routineRunWire(run))
	}
	return wire, nil
}

func (d *Daemon) routineRunWire(run store.AutomationRun) protocol.RoutineRun {
	return protocol.RoutineRun{
		ID:      run.ID,
		At:      d.routineRunDue(run).In(homeLocation()).Format(time.RFC3339),
		State:   run.State,
		Outcome: optional(run.Outcome),
		Line:    optional(run.Line),
	}
}

func homeTimeZone() string {
	zone, _ := automation.MachineTimeZone()
	return zone
}

func runLocation(spec automation.DefinitionSpec) *time.Location {
	switch {
	case spec.Bot != "":
		return homeLocation()
	case spec.Trigger.Schedule != nil:
		return locationOf(spec.Trigger.Schedule.TimeZone)
	}
	return time.UTC
}

func homeLocation() *time.Location { return locationOf(homeTimeZone()) }

func locationOf(zone string) *time.Location {
	location, err := time.LoadLocation(zone)
	if err != nil {
		return time.UTC
	}
	return location
}

func (d *Daemon) routineRunDue(run store.AutomationRun) time.Time {
	occurrence, err := d.store.GetAutomationOccurrence(run.OccurrenceID)
	if err != nil || occurrence == nil {
		return run.CreatedAt
	}
	var scheduled automation.ScheduledInput
	if json.Unmarshal([]byte(occurrence.PayloadJSON), &scheduled) != nil {
		return run.CreatedAt
	}
	due, err := time.Parse(time.RFC3339, scheduled.IntendedAt)
	if err != nil {
		return run.CreatedAt
	}
	return due
}

func (d *Daemon) requireRoutineInProfile(profile string, id int) error {
	_, err := d.routineByID(profile, id, true)
	return err
}

func (d *Daemon) requireRoutineNameFree(b bot.Bot, name string, except int) error {
	routines, err := d.store.ListRoutines(b.ID)
	if err != nil {
		return err
	}
	for _, routine := range routines {
		if routine.ID != except && strings.EqualFold(routine.Name, name) {
			return routineNameTaken{bot: b.Name, name: routine.Name}
		}
	}
	return nil
}

func (d *Daemon) addressRoutine(spec automation.DefinitionSpec, canonical []byte, existing *store.AutomationDefinition, profile string, launch *launchDesktopWrite) (automation.DefinitionSpec, []byte, error) {
	was := ""
	if existing != nil {
		was = routineSpec(*existing).Bot
	}
	if spec.Bot == "" && was == "" {
		return spec, canonical, nil
	}
	if spec.Bot != "" {
		if launch != nil && (launch.ref != nil || launch.setting != nil) {
			return spec, nil, errors.New("an automation that runs as a bot opens no desktop; leave out the launch desktop")
		}
		addressed, canonicalBot, b, err := d.addressAutomationBot(spec, profile)
		if err != nil {
			return spec, nil, err
		}
		if err := d.requireRoutineNameFree(b, addressed.Name, addressed.ID); err != nil {
			return spec, nil, err
		}
		spec, canonical = addressed, canonicalBot
	}
	if existing != nil && was != spec.Bot {
		return spec, nil, errors.New("an automation keeps the bot it was made with; make a new one instead")
	}
	return spec, canonical, nil
}

func (d *Daemon) addressAutomationBot(spec automation.DefinitionSpec, profile string) (automation.DefinitionSpec, []byte, bot.Bot, error) {
	if err := d.botsRefusal(); err != nil {
		return spec, nil, bot.Bot{}, err
	}
	b, err := d.botNamed(profile, spec.Bot)
	if err != nil {
		return spec, nil, b, fmt.Errorf("bot: %w", err)
	}
	spec.Bot = b.ID
	canonical, err := json.Marshal(spec)
	return spec, canonical, b, err
}

func (d *Daemon) botWithID(id string) (bot.Bot, bool, error) {
	bots, err := d.store.AllBots()
	if err != nil {
		return bot.Bot{}, false, err
	}
	for _, b := range bots {
		if b.ID == id {
			return b, true, nil
		}
	}
	return bot.Bot{}, false, nil
}

func (d *Daemon) botRunning(session protocol.SessionID) (bot.Bot, bool) {
	if session == "" || d.store == nil {
		return bot.Bot{}, false
	}
	if b, ok := d.botOfSession(session); ok {
		return b, true
	}
	chat, ok := d.routineChatOfSession(session)
	if !ok {
		return bot.Bot{}, false
	}
	b, ok, err := d.botWithID(chat.Bot)
	if err != nil {
		d.logf("routines: read the bot of session %s: %v", session, err)
	}
	return b, ok
}

func (d *Daemon) sameBotRuns(one, other protocol.SessionID) bool {
	a, ok := d.botRunning(one)
	if !ok {
		return false
	}
	b, ok := d.botRunning(other)
	return ok && a.ID == b.ID
}

func (d *Daemon) routineChatOfSession(session protocol.SessionID) (store.RoutineChat, bool) {
	if d.store == nil {
		return store.RoutineChat{}, false
	}
	chat, ok, err := d.store.RoutineChatOfSession(session)
	if err != nil {
		d.logf("routines: read the routine of session %s: %v", session, err)
	}
	return chat, ok
}

func (d *Daemon) renameRoutineChat(definition store.AutomationDefinition) {
	chat, ok, err := d.store.RoutineChatOf(definition.ID)
	if err != nil || !ok {
		return
	}
	session := d.profileStore(definition.ProfileID).GetSession(chat.Session)
	if session == nil || session.Label == definition.Name {
		return
	}
	if err := d.profileStore(definition.ProfileID).UpdateSessionLabel(session.ID, definition.Name, busFact(FactSessionRenamed, string(session.ID))); err != nil {
		d.logf("routines: rename the routine chat of %d: %v", definition.ID, err)
		return
	}
	d.announceCommitted()
	d.linkRenamed(session.ID, definition.Name)
}

func (d *Daemon) closeRoutineChat(chat store.RoutineChat, reason string) error {
	if d.store.Get(chat.Session) == nil {
		return nil
	}
	closing, err := d.beginSessionClose(chat.Session, store.SessionClose{Reason: reason}, nil)
	if err != nil {
		return err
	}
	d.finishSessionClose(chat.Session, closing)
	return nil
}

func (d *Daemon) closeRemovedRoutineChat(routine int) error {
	chat, found, err := d.store.RoutineChatOf(routine)
	if err != nil || !found {
		return err
	}
	return d.closeRoutineChat(chat, "the routine "+chat.Name+" was removed")
}

func (d *Daemon) removeRoutinesOf(b bot.Bot) error {
	routines, err := d.store.ListRoutines(b.ID)
	if err != nil {
		return err
	}
	for _, routine := range routines {
		if _, err := d.removeAutomation(d.life.Context(), b.ProfileID, routine.ID, nil); err != nil {
			return err
		}
	}
	chats, err := d.store.RoutineChats()
	if err != nil {
		return err
	}
	for _, chat := range chats {
		if chat.Bot != b.ID {
			continue
		}
		if err := d.closeRoutineChat(chat, "the bot "+b.Name+" was removed"); err != nil {
			return err
		}
	}
	return nil
}
