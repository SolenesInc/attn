package daemon

import (
	"context"
	"encoding/json"
	"fmt"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"time"

	"github.com/google/uuid"

	"github.com/victorarias/attn/internal/automation"
	"github.com/victorarias/attn/internal/chatlog"
	"github.com/victorarias/attn/internal/config"
	"github.com/victorarias/attn/internal/crew"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/sessionmonitor"
	"github.com/victorarias/attn/internal/setting"
	"github.com/victorarias/attn/internal/store"
)

const routineQuietMarker = "NO_REPLY"

// OpenBot's handoff limits (src/backend/agent/handoff-history.ts:12-13 at 90d4bb5d61b8), taken as they are.
const (
	routineExcerptMessages   = 40
	routineExcerptChars      = 8000
	routineExcerptEntryChars = 2000
)

var routineRunNamespace = uuid.MustParse("6f1d0c52-0b7e-4b8a-9d3e-2a6f1c9e7b41")

func routineRunSessionID(definitionID int) protocol.SessionID {
	return protocol.SessionID(uuid.NewSHA1(routineRunNamespace, []byte(fmt.Sprintf("routine-run/%d", definitionID))).String())
}

func routinePostPrefix(definitionID int) string {
	return fmt.Sprintf("routine/%d/", definitionID)
}

const routineNoteDomain = "routine-note"

func routineNoteID(definitionID int, runID string) string {
	return fmt.Sprintf("%s/%d/%s", routineNoteDomain, definitionID, runID)
}

type routineWay string

const (
	routineWayPost     routineWay = "post"
	routineWayNote     routineWay = "note"
	routineWayNoteBare routineWay = "note-bare"
)

func currentRoutineWay(definitionID int) routineWay {
	raw, err := os.ReadFile(filepath.Join(config.DataDir(), fmt.Sprintf("spike-routine-way-%d", definitionID)))
	if err != nil {
		return routineWayNote
	}
	switch way := routineWay(strings.TrimSpace(string(raw))); way {
	case routineWayPost, routineWayNoteBare:
		return way
	}
	return routineWayNote
}

func (d *Daemon) routineRunMember(sessionID protocol.SessionID) (crew.Member, bool) {
	definitions, err := d.store.ListAutomationDefinitions()
	if err != nil {
		return crew.Member{}, false
	}
	for _, definition := range definitions {
		if routineRunSessionID(definition.ID) != sessionID {
			continue
		}
		var spec automation.DefinitionSpec
		if json.Unmarshal([]byte(definition.SpecJSON), &spec) != nil || spec.Member == "" {
			return crew.Member{}, false
		}
		key, err := automationMemberKey(spec.Member)
		if err != nil {
			return crew.Member{}, false
		}
		member, _, err := d.crewMember(key.String())
		return member, err == nil
	}
	return crew.Member{}, false
}

type routineRun struct {
	runID      string
	definition store.AutomationDefinition
	brief      string
	member     crew.Member
	firedAt    time.Time
	way        routineWay
}

func (d *Daemon) startRoutineRun(run *store.AutomationRun, req automation.WorkRequest, definition *store.AutomationDefinition, member crew.Member) error {
	if err := d.store.MarkAutomationRunDelivered(run.ID, time.Now()); err != nil {
		return err
	}
	d.broadcastAutomationsChanged(run.DefinitionID)
	r := routineRun{runID: run.ID, definition: *definition, brief: req.Prompt, member: member, firedAt: time.Now(), way: currentRoutineWay(definition.ID)}
	d.life.Go("routineRun", func() {
		if err := d.runRoutine(d.life.Context(), r); err != nil {
			d.logf("routine %d run %s: %v", r.definition.ID, r.runID, err)
		}
	})
	return nil
}

func (d *Daemon) runRoutine(ctx context.Context, r routineRun) error {
	bot := protocol.TrimID(r.member.BindingSession)
	if bot == "" || d.store.Get(bot) == nil {
		return fmt.Errorf("%s has no chat to post into", r.member.Name)
	}
	log, err := d.chatLog()
	if err != nil {
		return err
	}
	excerpt, err := routineExcerpt(ctx, log.Chat(string(bot)), r.definition.ID)
	if err != nil {
		return fmt.Errorf("read %s's chat: %w", r.member.Name, err)
	}
	session := routineRunSessionID(r.definition.ID)
	if d.store.Get(session) == nil {
		if err := d.spawnRoutineRun(session, r); err != nil {
			return err
		}
	}
	runLog := log.Chat(string(session))
	head, err := runLog.Head(ctx)
	if err != nil {
		return err
	}
	last, err := runLog.Page(ctx, 0, 1)
	if err != nil {
		return err
	}
	var lastSeq int64
	if len(last.Entries) > 0 {
		lastSeq = last.Entries[0].Seq
	}
	prompt := routineRunPrompt(r, excerpt)
	d.logf("routine %d run %s (%s): prompt %d chars, excerpt %d chars, %s after the schedule fired", r.definition.ID, r.runID, r.way, len(prompt), len(excerpt), time.Since(r.firedAt).Round(time.Millisecond))
	attempt := d.placeDelivery(ctx, session, sessionmonitor.ComposedInput("routine/"+r.runID, prompt))
	if attempt.Stage != sessionmonitor.Placed {
		return fmt.Errorf("hand the routine to its run: %v", attempt.Err)
	}
	end, answer, err := routineAnswer(ctx, runLog, lastSeq, head.Position)
	if err != nil {
		return err
	}
	took := time.Since(r.firedAt).Round(time.Millisecond)
	if end.Outcome != chatlog.Answered {
		return fmt.Errorf("the run ended %s after %s: %s", end.Outcome, took, end.Message)
	}
	if quiet := strings.TrimSpace(answer); quiet == "" || quiet == routineQuietMarker {
		d.logf("routine %d run %s: nothing to report, %s after the schedule fired", r.definition.ID, r.runID, took)
		return nil
	}
	if r.way != routineWayPost {
		return d.tellRoutineNote(ctx, r, bot, session, answer, took)
	}
	chat, err := d.chatOf(bot)
	if err != nil {
		return err
	}
	if err := chat.Post(ctx, bot, routinePostPrefix(r.definition.ID)+r.runID+"/"+string(routineRunSessionID(r.definition.ID)), answer); err != nil {
		return err
	}
	d.logf("routine %d run %s: posted %d chars into %s's chat, %s after the schedule fired", r.definition.ID, r.runID, len(answer), r.member.Name, took)
	return nil
}

func (d *Daemon) tellRoutineNote(ctx context.Context, r routineRun, bot, run protocol.SessionID, answer string, took time.Duration) error {
	note := routineNote(r, run, answer)
	id := routineNoteID(r.definition.ID, r.runID)
	domain, key, _ := strings.Cut(id, "/")
	log, err := d.chatLog()
	if err != nil {
		return err
	}
	botLog := log.Chat(string(bot))
	last, err := botLog.Page(ctx, 0, 1)
	if err != nil {
		return err
	}
	var lastSeq int64
	if len(last.Entries) > 0 {
		lastSeq = last.Entries[0].Seq
	}
	head, err := botLog.Head(ctx)
	if err != nil {
		return err
	}
	delivery := sessionmonitor.MaintenanceInput(sessionmonitor.Maintenance(domain), key, note, sessionmonitor.AtTurnBoundary)
	for {
		attempt := d.placeDelivery(ctx, bot, delivery)
		if attempt.Stage == sessionmonitor.Placed {
			break
		}
		if attempt.Stage == sessionmonitor.Failed {
			return fmt.Errorf("hand the routine's note to %s's chat: %v", r.member.Name, attempt.Err)
		}
		wait, ok := sessionmonitor.RetryDelay(attempt.Err)
		if !ok {
			wait = 2 * time.Second
		}
		d.logf("routine %d run %s: note deferred (%v), retry in %s", r.definition.ID, r.runID, attempt.Err, wait)
		select {
		case <-ctx.Done():
			return ctx.Err()
		case <-time.After(wait):
		}
	}
	d.logf("routine %d run %s: note of %d chars (answer %d) placed into %s's chat, %s after the schedule fired (run ended at %s)", r.definition.ID, r.runID, len(note), len(answer), r.member.Name, time.Since(r.firedAt).Round(time.Millisecond), took)
	taken, end, message, err := routineNoteAnswer(ctx, botLog, lastSeq, head.Position, "u/"+id)
	if err != nil {
		return err
	}
	d.logf("routine %d run %s: %s's chat took the note %s and ended %s with a message of %d chars, %s after the schedule fired", r.definition.ID, r.runID, r.member.Name, time.UnixMilli(taken).Format("15:04:05.000"), end.Outcome, len(message), time.Since(r.firedAt).Round(time.Millisecond))
	return nil
}

func routineNoteAnswer(ctx context.Context, log *chatlog.Chat, after, position int64, entryID string) (int64, chatlog.End, string, error) {
	for {
		read, err := log.From(ctx, after+1, 10_000)
		if err != nil {
			return 0, chatlog.End{}, "", err
		}
		var taken int64
		message := ""
		for _, entry := range read.Entries {
			if entry.ID == entryID {
				taken = entry.Data.(chatlog.User).At
				continue
			}
			if taken == 0 {
				continue
			}
			switch data := entry.Data.(type) {
			case chatlog.Assistant:
				message = strings.TrimSpace(message + "\n\n" + data.Text)
			case chatlog.End:
				return taken, data, message, nil
			}
		}
		if position, err = log.Wait(ctx, max(position, read.Position)); err != nil {
			return 0, chatlog.End{}, "", err
		}
	}
}

func routineNote(r routineRun, run protocol.SessionID, answer string) string {
	at := r.firedAt.In(routineZone(r.definition)).Format("15:04")
	var b strings.Builder
	fmt.Fprintf(&b, "From your routine %q, run at %s.\n\n", r.definition.Name, at)
	b.WriteString("This is not the user's message, and the user has not seen it. The run was you: you worked through the routine in a conversation of your own, in your folder, and this is what you found there. Treat it as your own work.")
	if r.way == routineWayNote {
		fmt.Fprintf(&b, " That conversation is session %s; read all of it with: attn session transcript %s", run, run)
	}
	b.WriteString("\n\n<routine-result>\n" + answer + "\n</routine-result>\n\n")
	b.WriteString("Now tell the user what in this matters to them, in your own words, as your next message in this conversation. Fit it to what you and the user were just talking about: if it changes something you told them, say so plainly. Do not copy the report or its layout, and leave out what does not need them.")
	return b.String()
}

func (d *Daemon) spawnRoutineRun(session protocol.SessionID, r routineRun) error {
	agent, kind := r.member.Harness(), r.member.SessionKind()
	directory, err := d.crewLaunchDir(r.member)
	if err != nil {
		return err
	}
	_, rejection := d.runSpawnPipelineReporting(&protocol.SpawnSessionMessage{
		Cmd:       protocol.CmdSpawnSession,
		ID:        session,
		Cwd:       directory,
		ProfileID: r.member.ProfileID,
		Agent:     agent,
		Kind:      protocol.Ptr(kind),
		Model:     d.crewStartModel(r.member, agent, kind),
		Effort:    d.crewStartEffort(r.member, agent, kind),
		Cols:      80,
		Rows:      24,
		Label:     protocol.Ptr(r.member.Name + " · " + r.definition.Name),
	}, internalSpawnPolicy{launchPlacement: &launchPlacement{kind: "automation", itemID: fmt.Sprint(r.definition.ID)}, unplaced: d.on(setting.SpikeBotWorkerTiles)})
	if rejection != nil {
		return fmt.Errorf("start the run's chat: %w", rejection.reason())
	}
	return nil
}

func routineAnswer(ctx context.Context, log *chatlog.Chat, after, position int64) (chatlog.End, string, error) {
	for {
		read, err := log.From(ctx, after+1, 10_000)
		if err != nil {
			return chatlog.End{}, "", err
		}
		answer := ""
		for _, entry := range read.Entries {
			switch data := entry.Data.(type) {
			case chatlog.Assistant:
				answer = strings.TrimSpace(answer + "\n\n" + data.Text)
			case chatlog.Call, chatlog.User:
				answer = ""
			case chatlog.End:
				return data, answer, nil
			}
		}
		if position, err = log.Wait(ctx, max(position, read.Position)); err != nil {
			return chatlog.End{}, "", err
		}
	}
}

func routineExcerpt(ctx context.Context, log *chatlog.Chat, definitionID int) (string, error) {
	var told []string
	chars := 0
	for before := int64(0); ; {
		page, err := log.Page(ctx, before, 200)
		if err != nil {
			return "", err
		}
		for i := len(page.Entries) - 1; i >= 0; i-- {
			entry := page.Entries[i]
			if strings.HasPrefix(entry.ID, "post/"+routinePostPrefix(definitionID)) || strings.HasPrefix(entry.ID, fmt.Sprintf("u/%s/%d/", routineNoteDomain, definitionID)) {
				return routineExcerptText(told), nil
			}
			line := routineExcerptLine(entry.Data)
			if line == "" {
				continue
			}
			if len(told) == routineExcerptMessages || chars+len(line) > routineExcerptChars {
				return routineExcerptText(told), nil
			}
			told = append(told, line)
			chars += len(line)
		}
		if len(page.Entries) < 200 {
			return routineExcerptText(told), nil
		}
		before = page.Entries[0].Seq
	}
}

func routineExcerptLine(data chatlog.Data) string {
	cut := func(text string) string {
		text = strings.TrimSpace(text)
		if len(text) > routineExcerptEntryChars {
			text = text[:routineExcerptEntryChars] + " […]"
		}
		return text
	}
	switch d := data.(type) {
	case chatlog.User:
		if text := cut(d.Text); text != "" {
			return "<user>\n" + text + "\n</user>"
		}
	case chatlog.Assistant:
		if text := cut(d.Text); text != "" {
			return "<assistant>\n" + text + "\n</assistant>"
		}
	}
	return ""
}

func routineExcerptText(told []string) string {
	slices.Reverse(told)
	return strings.Join(told, "\n\n")
}

func routineRunPrompt(r routineRun, excerpt string) string {
	var b strings.Builder
	fmt.Fprintf(&b, "Your routine %q is due (%s). This conversation is where you run it. The user does not see it.\n\n", r.definition.Name, r.firedAt.In(routineZone(r.definition)).Format("Mon 2 Jan 2006 15:04 MST"))
	switch r.way {
	case routineWayPost:
		b.WriteString("When you finish, attn posts your final answer into your chat with the user as your own message, so write it to the user. If there is nothing the user needs to know, answer exactly " + routineQuietMarker + " and nothing else; then the user sees nothing.\n\n")
	default:
		b.WriteString("When you finish, your final answer is handed to you in your chat with the user, as a note from this routine, and there you tell the user what matters in your own words. So write the answer as a short report for yourself: one line for each thing the user should know, most urgent first. If there is nothing the user needs to know, answer exactly " + routineQuietMarker + " and nothing else; then the user sees nothing.\n\n")
	}
	if r.way == routineWayNote {
		b.WriteString("At the end of each line, in square brackets, put what fetches that one thing again: the mail's file path, or the seed's id.\n\n")
	}
	b.WriteString("Your chat with the user goes on while you run, in another conversation of yours. It and this one work in the same folder and can change the same files.\n\n")
	if excerpt == "" {
		b.WriteString("Nothing new was said in your chat with the user since the last run of this routine.\n\n")
	} else {
		b.WriteString("The newest part of your chat with the user since the last run of this routine, oldest first:\n\n" + excerpt + "\n\n")
	}
	b.WriteString("The routine:\n\n" + r.brief)
	return b.String()
}

func routineZone(definition store.AutomationDefinition) *time.Location {
	var spec automation.DefinitionSpec
	if json.Unmarshal([]byte(definition.SpecJSON), &spec) != nil || spec.Trigger.Schedule == nil {
		return time.Local
	}
	zone, err := time.LoadLocation(spec.Trigger.Schedule.TimeZone)
	if err != nil {
		return time.Local
	}
	return zone
}
