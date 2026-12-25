package daemon

import (
	"cmp"
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"slices"
	"strconv"
	"strings"
	"sync"
	"time"

	"github.com/google/uuid"

	"github.com/victorarias/attn/internal/automation"
	"github.com/victorarias/attn/internal/bot"
	"github.com/victorarias/attn/internal/bus"
	"github.com/victorarias/attn/internal/chatlog"
	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/prompts"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/sessionmonitor"
	"github.com/victorarias/attn/internal/statemarker"
	"github.com/victorarias/attn/internal/stepclock"
	"github.com/victorarias/attn/internal/store"
)

const (
	routineClock    = "15:04"
	limitResetClock = "Mon 2 Jan 15:04"
	talkPage        = 64
	excerptMarker   = "…"
)

// OpenBot hands a routine the same 40 messages, 8,000 characters and 2,000 per message
// (src/backend/agent/handoff-history.ts:12-13 at 90d4bb5d61b8). The excerpts measured in the trial of the run's
// prompt were 0 to 1,380 characters long.
const (
	excerptMessages     = 40
	excerptChars        = 8_000
	excerptMessageChars = 2_000
)

type routineHandoffs struct {
	mu      sync.Mutex
	settled map[protocol.SessionID]int64
	retries map[string]stepclock.Timer
}

func routinePrompt(run string) string { return string(sessionmonitor.RoutineRun) + "/" + run }

func routineResult(run string, end chatlog.End) string {
	return run + "/" + strconv.FormatInt(end.At, 10) + "/"
}

func (d *Daemon) deliverRoutineRun(ctx context.Context, run *store.AutomationRun, req automation.WorkRequest) error {
	if err := d.botsRefusal(); err != nil {
		return err
	}
	if err := d.refuseDisabledAutomation(req.DefinitionID); err != nil {
		return err
	}
	definition, err := d.store.GetAutomationDefinition(req.DefinitionID)
	if err != nil {
		return err
	}
	b, found, err := d.botWithID(req.Bot)
	if err != nil {
		return err
	}
	if !found {
		return errors.New("the bot was removed")
	}
	log, err := d.chatLog()
	if err != nil {
		return err
	}
	session, open, err := d.routineChatFor(run)
	if err != nil {
		return err
	}
	placed, err := log.Chat(string(session)).InputsWithPrefix(ctx, routinePrompt(run.ID))
	if err != nil {
		return err
	}
	if len(placed) > 0 {
		return d.routineRunDelivered(run)
	}
	if open && d.chatWorks(session) {
		return d.cancelRoutineRun(run)
	}
	if err := d.store.SetAutomationRunSession(run.ID, session, d.clock.Now()); err != nil {
		return err
	}
	if open {
		err = d.matchBotChat(ctx, log, session, protocol.SessionID(b.SessionID))
	} else if err = d.startRoutineChat(ctx, log, session, b, definition.Name); err != nil {
		err = errors.Join(err, d.store.SetAutomationRunSession(run.ID, "", d.clock.Now()))
	}
	if err != nil {
		return err
	}
	talk, instructions, err := d.talkSinceLastRun(ctx, log, session, definition.ID)
	if err != nil {
		return err
	}
	due := d.routineRunDue(*run).In(homeLocation())
	prompt := sessionmonitor.MaintenanceInput(sessionmonitor.RoutineRun, run.ID, prompts.RenderText("automation", "routine-run", prompts.Values{
		"definition": definition.Name, "due": due.Format(automation.DueFormat), "newest": talk, "brief": strings.TrimSpace(req.Prompt),
	}), sessionmonitor.AtTurnBoundary)
	prompt.From, prompt.BotInstructions = routineSource(definition.ID, definition.Name), &instructions
	attempt := d.placeDelivery(ctx, session, prompt)
	switch {
	case attempt.Stage == sessionmonitor.Placed:
		pausepoint.At(pausepoint.RoutinePromptPlaced)
		return d.routineRunDelivered(run)
	case sessionmonitor.TargetRunningTurn(attempt.Err), errors.Is(attempt.Err, sessionmonitor.ErrSessionStopped), errors.Is(attempt.Err, sessionmonitor.ErrSessionClosing):
		return d.cancelRoutineRun(run)
	}
	return attempt.Err
}

func routineSource(routine int, name string) *protocol.ChatFrom {
	return &protocol.ChatFrom{Kind: protocol.ChatFromKindAutomation, ID: protocol.Ptr(strconv.Itoa(routine)), Name: name}
}

func (d *Daemon) routineRunDelivered(run *store.AutomationRun) error {
	if err := d.store.MarkAutomationRunDelivered(run.ID, d.clock.Now()); err != nil {
		return err
	}
	d.broadcastAutomationsChanged(run.DefinitionID)
	return nil
}

func (d *Daemon) cancelRoutineRun(run *store.AutomationRun) error {
	_, err := d.cancelAutomationRun(run, store.AutomationCancelReasonRoutineChatBusy, "the routine chat still worked")
	return err
}

func (d *Daemon) chatWorks(session protocol.SessionID) bool {
	view, ok := d.sessionRuntimeView(session)
	return ok && (view.State.V.State == protocol.SessionStateWorking || view.State.V.State == protocol.SessionStatePendingApproval)
}

func (d *Daemon) routineChatFor(run *store.AutomationRun) (session protocol.SessionID, open bool, err error) {
	if run.SessionID != "" {
		return run.SessionID, d.store.Get(run.SessionID) != nil, nil
	}
	chat, found, err := d.store.RoutineChatOf(run.DefinitionID)
	if err != nil {
		return "", false, err
	}
	if found && d.store.Get(chat.Session) != nil {
		return chat.Session, true, nil
	}
	return protocol.SessionID(uuid.NewString()), false, nil
}

func (d *Daemon) startRoutineChat(ctx context.Context, log *chatlog.Log, session protocol.SessionID, b bot.Bot, name string) error {
	head, err := log.Chat(b.SessionID).Head(ctx)
	if err != nil {
		return err
	}
	_, rejection := d.runSpawnPipelineReporting(&protocol.SpawnSessionMessage{
		Cmd:       protocol.CmdSpawnSession,
		ID:        session,
		Cwd:       d.botFolder(b),
		ProfileID: b.ProfileID,
		Kind:      protocol.Ptr(protocol.SessionKindChat),
		Agent:     cmp.Or(string(head.Desired.Harness), d.agentOf(protocol.SessionID(b.SessionID))),
		Model:     optional(head.Desired.Model),
		Effort:    optional(head.Desired.Effort),
		Cols:      80,
		Rows:      24,
		Label:     protocol.Ptr(name),
	}, internalSpawnPolicy{offDesktop: true})
	if rejection != nil {
		return rejection.reason()
	}
	d.pushMonitorPolicies()
	return nil
}

func (d *Daemon) matchBotChat(ctx context.Context, log *chatlog.Log, session, botChat protocol.SessionID) error {
	d.syncChatDesired(session)
	wanted, err := log.Chat(string(botChat)).Head(ctx)
	if err != nil {
		return err
	}
	current, err := log.Chat(string(session)).Head(ctx)
	if err != nil {
		return err
	}
	to := harness.Choice{Harness: wanted.Desired.Harness, Model: wanted.Desired.Model, Effort: wanted.Desired.Effort}
	if to.Harness == "" || to == (harness.Choice{Harness: current.Desired.Harness, Model: current.Desired.Model, Effort: current.Desired.Effort}) {
		return nil
	}
	choice := protocol.ChatModelMessage{SessionID: session, Harness: protocol.Ptr(string(to.Harness)), Model: to.Model, Effort: protocol.Ptr(to.Effort)}
	if _, err := d.chooseChatModel(ctx, choice); err != nil {
		return err
	}
	return d.switchChat(ctx, session, to)
}

type talkPart struct {
	seq  int64
	text string
}

// talkSinceLastRun is the newest part of the bot chat, with what others changed in the routine and in the bot's
// instructions, and the version of the instructions that it tells of.
func (d *Daemon) talkSinceLastRun(ctx context.Context, log *chatlog.Log, routineChat protocol.SessionID, routine int) (string, int, error) {
	b, found := d.botRunning(routineChat)
	if !found {
		return "", 0, errors.New("the bot was removed")
	}
	runs, botChat := log.Chat(string(routineChat)), log.Chat(b.SessionID)
	last, ran, err := runs.EntryBefore(ctx, chatlog.Newest, chatlog.HandedEntry+string(sessionmonitor.RoutineRun)+"/")
	if err != nil {
		return "", 0, err
	}
	var since int64
	var had *int
	if ran {
		since = saidAt(last.Data)
		told, err := runs.BotTold(ctx, &last.Seq)
		if err != nil {
			return "", 0, err
		}
		had = told.Instructions
	}
	talk, instructions, err := newestTalk(ctx, botChat, since)
	if err != nil {
		return "", 0, err
	}
	routineChanged, err := d.othersChangedRoutine(ctx, botChat, routine, since)
	if err != nil {
		return "", 0, err
	}
	if had == nil {
		had = instructionsAtStart(talk, instructions)
	}
	note, newest, err := d.othersChangedInstructions(b, had)
	if err != nil {
		return "", 0, err
	}
	return inPlace(talk, routineChanged, talkPart{seq: instructions[newest], text: note}), b.InstructionsVersion, nil
}

// instructionsAtStart is the version of the bot's instructions when the oldest message of talk was said, nil when none
// changed them after it. Changed holds the entry of each change's card by the version it made.
func instructionsAtStart(talk []talkPart, changed map[int]int64) *int {
	var before *int
	for version, seq := range changed {
		if len(talk) > 0 && seq > talk[len(talk)-1].seq && (before == nil || version <= *before) {
			before = new(version - 1)
		}
	}
	return before
}

func inPlace(talk []talkPart, notes ...talkPart) string {
	parts := slices.DeleteFunc(slices.Concat(talk, notes), func(part talkPart) bool { return part.text == "" })
	slices.SortFunc(parts, func(a, b talkPart) int { return cmp.Compare(a.seq, b.seq) })
	texts := make([]string, 0, len(parts))
	for _, part := range parts {
		texts = append(texts, part.text)
	}
	return strings.Join(texts, "\n")
}

// newestTalk is what was said in the bot chat after since, newest first, as far as a run's prompt takes it, and the entry of
// each change's card that it passes by the version of the instructions that the change made.
func newestTalk(ctx context.Context, botChat *chatlog.Chat, since int64) (talk []talkPart, instructions map[int]int64, err error) {
	instructions = map[int]int64{}
	speech, err := botChat.Speech(ctx)
	if err != nil {
		return nil, nil, err
	}
	texts, err := botChat.OpenTexts(ctx)
	if err != nil {
		return nil, nil, err
	}
	held := speech.HoldsWords()
	room, before := excerptChars, chatlog.Newest
	for {
		page, err := botChat.Page(ctx, before, talkPage)
		if err != nil {
			return nil, nil, err
		}
		for _, entry := range slices.Backward(page.Entries) {
			if at := saidAt(entry.Data); at > 0 && at <= since {
				return talk, instructions, nil
			}
			if version, ok := instructionsVersion(entry.Data); ok {
				instructions[version] = entry.Seq
			}
			if _, ended := entry.Data.(chatlog.End); ended {
				held = false
				if texts, err = botChat.TextsUntil(ctx, entry); err != nil {
					return nil, nil, err
				}
			}
			line := talkLine(entry.Data)
			if line == "" || entry.Data.Kind() == chatlog.KindAssistant && (held || !texts.Message(entry)) {
				continue
			}
			size := len([]rune(line)) + 1
			if len(talk) == excerptMessages || size > room {
				return talk, instructions, nil
			}
			room -= size
			talk = append(talk, talkPart{seq: entry.Seq, text: line})
		}
		if len(page.Entries) < talkPage {
			return talk, instructions, nil
		}
		before = page.Entries[0].Seq
	}
}

func instructionsVersion(data chatlog.Data) (int, bool) {
	card, ok := data.(chatlog.Card)
	if !ok || card.Module != botsModule || card.Screen != botChangeScreen {
		return 0, false
	}
	var change struct {
		What    string `json:"what"`
		Version int    `json:"version"`
	}
	err := json.Unmarshal(card.Subject, &change)
	return change.Version, err == nil && change.What == bot.Instructions
}

func saidAt(data chatlog.Data) int64 {
	switch data := data.(type) {
	case chatlog.User:
		return data.At
	case chatlog.Attn:
		return data.At
	case chatlog.Assistant:
		return data.At
	case chatlog.End:
		return data.At
	}
	return 0
}

func talkLine(data chatlog.Data) string {
	speaker, text := "", ""
	switch data := data.(type) {
	case chatlog.User:
		speaker, text = "User: ", data.Text
	case chatlog.Assistant:
		speaker, text = "You: ", statemarker.Strip(data.Text)
	}
	text = strings.TrimSpace(text)
	if text == "" {
		return ""
	}
	if message := []rune(text); len(message) > excerptMessageChars {
		text = string(message[:excerptMessageChars-len([]rune(excerptMarker))]) + excerptMarker
	}
	return speaker + text
}

func (d *Daemon) subscribeRoutineRuns() {
	d.home.routineRunsUnsubscribe = d.eventBus.Subscribe(bus.Filter{FactSessionStateChanged}, func(ev bus.Event) {
		session := protocol.SessionID(ev.Subject)
		switch policy := d.monitors().monitor(session).Policy(); {
		case policy.Routine:
			if view, ok := d.sessionEventView(session, ev); ok && view.State.V.State == protocol.SessionStateWorking {
				d.life.Go("routineAgentStarted", func() { d.routineAgentStarted(session) })
			}
			d.life.Go("settleRoutineChat", func() { d.settleRoutines(func(chat store.RoutineChat) bool { return chat.Session == session }) })
		case policy.Bot:
			d.life.Go("settleBotRoutines", func() {
				if b, ok := d.botOfSession(session); ok {
					d.settleRoutinesOf(b.ID)
				}
			})
		}
	})
}

func (d *Daemon) unsubscribeRoutineRuns() {
	if d.home.routineRunsUnsubscribe != nil {
		d.home.routineRunsUnsubscribe()
		d.home.routineRunsUnsubscribe = nil
	}
}

func (d *Daemon) settleRoutinesOf(botID string) {
	d.settleRoutines(func(chat store.RoutineChat) bool { return chat.Bot == botID })
}

func (d *Daemon) settleAllRoutines() {
	d.settleRoutines(func(store.RoutineChat) bool { return true })
}

func (d *Daemon) settleRoutines(which func(store.RoutineChat) bool) {
	if d.store == nil || !d.home.Active() {
		return
	}
	h := &d.home.routineHandoffs
	h.mu.Lock()
	defer h.mu.Unlock()
	chats, err := d.store.RoutineChats()
	if err != nil {
		d.logf("routines: read the routine chats: %v", err)
		return
	}
	for _, chat := range chats {
		if !which(chat) {
			continue
		}
		if err := d.settleRoutineLocked(d.life.Context(), chat); err != nil {
			d.logf("routines: settle the runs of %d: %v", chat.Routine, err)
		}
	}
}

func (d *Daemon) settleRoutineLocked(ctx context.Context, chat store.RoutineChat) error {
	log, err := d.chatLog()
	if err != nil {
		return err
	}
	h, record := &d.home.routineHandoffs, log.Chat(string(chat.Session))
	ends, err := record.Ends(ctx, h.settled[chat.Session])
	if err != nil || len(ends.Entries) == 0 {
		return err
	}
	b, hasBot, err := d.botWithID(chat.Bot)
	if err != nil {
		return err
	}
	newest := map[string]endedRun{}
	settled, owing := h.settled[chat.Session], false
	for _, entry := range ends.Entries {
		ended, ok, err := d.endedRunAt(ctx, record, entry)
		if err != nil {
			return err
		}
		if ok {
			newest[ended.run.ID] = ended
			if hasBot && ended.report != "" {
				handed, err := d.handRoutineResult(ctx, log, chat, b, ended)
				if err != nil {
					return err
				}
				owing = owing || !handed
			}
		}
		if !owing {
			settled = entry.Seq
		}
	}
	for _, ended := range newest {
		if hasBot && ended.newlyFailed() {
			pausepoint.At(pausepoint.RoutineRunFailing)
			if err := d.announceFailedRun(ctx, b, ended.definition, ended.run, ended.failure()); err != nil {
				return err
			}
			pausepoint.At(pausepoint.RoutineRunAnnounced)
		}
	}
	if err := d.recordRoutineOutcomes(newest); err != nil {
		return err
	}
	if h.settled == nil {
		h.settled = map[protocol.SessionID]int64{}
	}
	h.settled[chat.Session] = settled
	return nil
}

type endedRun struct {
	run        store.AutomationRun
	definition store.AutomationDefinition
	end        chatlog.End
	outcome    chatlog.Outcome
	report     string
	words      string
	neverBegan bool
}

func (e endedRun) newlyFailed() bool {
	unannounced := e.run.Outcome == "" || e.run.Outcome == string(chatlog.Interrupted)
	return unannounced && couldNotFinish(string(e.outcome))
}

func (d *Daemon) endedRunAt(ctx context.Context, record *chatlog.Chat, entry chatlog.Entry) (endedRun, bool, error) {
	end, ok := entry.Data.(chatlog.End)
	if !ok {
		return endedRun{}, false, nil
	}
	started := chatlog.HandedEntry + string(sessionmonitor.RoutineRun) + "/"
	prompt, found, err := record.EntryBefore(ctx, entry.Seq, started)
	if err != nil || !found {
		return endedRun{}, false, err
	}
	run, err := d.store.GetAutomationRun(strings.TrimPrefix(prompt.ID, started))
	if err != nil || run == nil {
		return endedRun{}, false, err
	}
	definition, err := d.store.GetAutomationDefinitionIncludingDeleted(run.DefinitionID)
	if err != nil || definition == nil {
		return endedRun{}, false, err
	}
	ended := endedRun{run: *run, definition: *definition, end: end, outcome: end.Outcome}
	if end.NotStarted {
		ends, err := record.Ends(ctx, prompt.Seq)
		if err != nil {
			return endedRun{}, false, err
		}
		ended.neverBegan = failedToStart(ends.Entries[0])
	}
	ended.report, ended.words, err = saidInRun(ctx, record, entry.Seq)
	if end.Outcome.Completed() {
		ended.outcome = chatlog.NoReply
		if ended.report != "" {
			ended.outcome = chatlog.Answered
		}
	}
	return ended, true, err
}

func failedToStart(entry chatlog.Entry) bool {
	end, ok := entry.Data.(chatlog.End)
	return ok && end.NotStarted && end.Outcome == chatlog.Failed
}

func saidInRun(ctx context.Context, record *chatlog.Chat, end int64) (report, words string, err error) {
	before := end
	for {
		page, err := record.Page(ctx, before, talkPage)
		if err != nil {
			return "", "", err
		}
		for _, entry := range slices.Backward(page.Entries) {
			switch data := entry.Data.(type) {
			case chatlog.End:
				return report, words, nil
			case chatlog.Notice:
				if data.Event == chatlog.NoticeReported {
					report = data.Text
				}
			case chatlog.Assistant:
				if words == "" {
					words = strings.TrimSpace(statemarker.Strip(data.Text))
				}
			}
		}
		if len(page.Entries) < talkPage {
			return report, words, nil
		}
		before = page.Entries[0].Seq
	}
}

func (e endedRun) failure() runFailure {
	if e.neverBegan {
		return runFailure{notStarted: true, why: e.end.Message}
	}
	return runFailure{why: e.line()}
}

// oldNothingToReport is the answer of a run whose routine's own prompt, written before routine_report, still asks for it.
const oldNothingToReport = "NO_REPLY"

func (e endedRun) line() string {
	switch e.outcome {
	case chatlog.Answered:
		return bot.FirstLine(e.report).Text
	case chatlog.NoReply:
		if e.words == oldNothingToReport {
			return ""
		}
		return bot.FirstLine(e.words).Text
	case chatlog.Failed, chatlog.CutShort:
		message := bot.FirstLine(e.end.Why()).Text
		if reset := e.limitReset(); reset != "" {
			return strings.TrimPrefix(message+" · "+reset, " · ")
		}
		return cmp.Or(message, "The run failed")
	}
	return ""
}

func (e endedRun) limitReset() string {
	limit := e.end.RateLimit
	if limit == nil {
		return ""
	}
	if limit.ResetsAt == 0 {
		return cmp.Or(limit.Name, "Usage limit") + " reached"
	}
	return cmp.Or(limit.Name, "Usage limit") + " resets at " + time.Unix(limit.ResetsAt, 0).In(homeLocation()).Format(limitResetClock)
}

func (d *Daemon) recordRoutineOutcomes(newest map[string]endedRun) error {
	written := false
	for _, ended := range newest {
		at := time.UnixMilli(ended.end.At)
		if ended.run.Outcome != "" && ended.run.EndedAt != nil && ended.run.EndedAt.Equal(at) {
			continue
		}
		if err := d.store.SetAutomationRunOutcome(ended.run.ID, string(ended.outcome), ended.line(), at, d.clock.Now(), busFact(FactAutomationChanged, strconv.Itoa(ended.run.DefinitionID))); err != nil {
			return err
		}
		written = true
	}
	if written {
		d.announceCommitted()
	}
	return nil
}

func (d *Daemon) handRoutineResult(ctx context.Context, log *chatlog.Log, chat store.RoutineChat, b bot.Bot, ended endedRun) (handed bool, err error) {
	key := routineResult(ended.run.ID, ended.end)
	notes, err := log.Chat(b.SessionID).InputsWithPrefix(ctx, string(sessionmonitor.RoutineResult)+"/"+key)
	if err != nil {
		return false, err
	}
	for _, note := range notes {
		switch note.State {
		case chatlog.InputStored:
			return false, nil
		case chatlog.InputWithdrawn:
		default:
			return true, nil
		}
	}
	pausepoint.At(pausepoint.RoutineResultHanding)
	due := d.routineRunDue(ended.run).In(homeLocation())
	note := sessionmonitor.MaintenanceInput(sessionmonitor.RoutineResult, key+strconv.Itoa(len(notes)+1), prompts.RenderText("automation", "routine-result", prompts.Values{
		"definition": chat.Name, "at": due.Format(routineClock), "session": string(chat.Session), "report": ended.report,
	}), sessionmonitor.AtTurnBoundary)
	note.From = routineSource(chat.Routine, chat.Name)
	note.From.Session = protocol.Ptr(chat.Session)
	attempt := d.placeDelivery(ctx, protocol.SessionID(b.SessionID), note)
	pausepoint.At(pausepoint.RoutineResultPlaced)
	if delay, retry := sessionmonitor.RetryDelay(attempt.Err); retry {
		d.settleAfterLocked(b.ID, delay)
	}
	if attempt.Stage == sessionmonitor.Failed {
		return false, fmt.Errorf("hand the result of run %s to %s: %w", ended.run.ID, b.Name, attempt.Err)
	}
	return false, nil
}

func (d *Daemon) settleAfterLocked(botID string, delay time.Duration) {
	h := &d.home.routineHandoffs
	if waiting := h.retries[botID]; waiting != nil {
		waiting.Stop()
	}
	if h.retries == nil {
		h.retries = map[string]stepclock.Timer{}
	}
	h.retries[botID] = d.life.AfterFunc(d.clock, "routineHandoff", delay, func() { d.settleRoutinesOf(botID) })
}
