package timeline

import (
	"cmp"
	"context"
	"slices"

	"github.com/victorarias/attn/internal/chatlog"
	"github.com/victorarias/attn/internal/courier"
	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/setting"
)

// readPage is how many entries one read of the log takes when the timeline pages through it.
const readPage = 256

// Harnesses answers what the timeline shows of a harness and its log does not hold.
type Harnesses struct {
	CompactThreshold func(harness, model string, window int64) int64
	Permission       func(harness string, picked protocol.ChatPermissionMode) *protocol.ChatPermission
	// Shows is bot_chat_shows in a bot's own chat, and empty in every other chat.
	Shows func() string
}

func Source(chat *chatlog.Chat, conversation string, harnesses Harnesses) courier.Source {
	s := &source{chat: chat, view: view{conversation: conversation, harnesses: harnesses}}
	return s.pull
}

type source struct {
	chat *chatlog.Chat
	view view
	held *Timeline
}

func (s *source) pull(ctx context.Context) ([]byte, bool, error) {
	if s.held == nil {
		if err := s.view.open(ctx, s.chat); err != nil {
			return nil, false, err
		}
		t, err := s.view.timeline(ctx, s.chat)
		if err != nil {
			return nil, false, err
		}
		s.held = &t
		load, err := Start(t)
		return load, true, err
	}
	for {
		if _, err := s.chat.Wait(ctx, s.view.position); err != nil {
			return nil, false, err
		}
		read, err := s.chat.Changed(ctx, s.view.position)
		if err != nil {
			return nil, false, err
		}
		s.view.apply(read)
		t, err := s.view.timeline(ctx, s.chat)
		if err != nil {
			return nil, false, err
		}
		ops := Diff(*s.held, t)
		s.held = &t
		if len(ops) > 0 {
			load, err := Change(ops)
			return load, false, err
		}
	}
}

type view struct {
	conversation     string
	harnesses        Harnesses
	position         int64
	window           []chatlog.Entry
	before           int64
	newest           int64
	tokens           map[int64]int64
	context          int64
	contextAt        int64
	compactedAt      int64
	size             int64
	compactsAt       int64
	compacting       *compacting
	run              runStart
	windowRun        runStart
	desired          chatlog.Desired
	applied          chatlog.Applied
	appliedAgentRuns bool
	showsAtOpen      string
	background       []chatlog.BackgroundTask
	commandsHarness  string
	wireCommands     []protocol.ChatSlashCommand
}

type compacting struct {
	seq   int64
	since int64
	cause chatlog.CompactTrigger
}

func (v *view) open(ctx context.Context, chat *chatlog.Chat) error {
	v.tokens = map[int64]int64{}
	newest, err := chat.Page(ctx, 0, 1)
	if err != nil {
		return err
	}
	v.position = newest.Position
	v.desired, v.applied, v.appliedAgentRuns, v.background = newest.Desired, newest.Applied, newest.AppliedAgentRuns, newest.Background
	if v.harnesses.Shows != nil {
		v.showsAtOpen = v.harnesses.Shows()
	}
	for _, e := range newest.Entries {
		v.newest = e.Seq
	}
	marks, err := chat.Marks(ctx, v.newest+1)
	if err != nil {
		return err
	}
	for _, e := range marks.Entries {
		v.learn(e)
	}
	if v.run, err = runBefore(ctx, chat, v.newest+1); err != nil {
		return err
	}
	if err := v.openWindow(ctx, chat); err != nil {
		return err
	}
	v.windowRun, err = runBefore(ctx, chat, v.before+1)
	return err
}

// openWindow reads back to the newest WindowMin entries that show. It holds every entry of an open run that shows
// nothing yet, because one word makes them all show.
func (v *view) openWindow(ctx context.Context, chat *chatlog.Chat) error {
	var run []chatlog.Entry
	showing, open, silent := 0, true, v.run.speech.Waits()
	closeRun := func() {
		slices.Reverse(run)
		shows := chatlog.Shown(run)
		showing += len(shows)
		if !open {
			run = shows
		}
		slices.Reverse(run)
		v.window, run = append(v.window, run...), nil
	}
	defer func() { slices.Reverse(v.window) }()
	size := WindowMin
	for next := v.newest + 1; next > 1; size = readPage {
		page, err := chat.Page(ctx, next, size)
		if err != nil {
			return err
		}
		if len(page.Entries) == 0 {
			break
		}
		for _, e := range slices.Backward(page.Entries) {
			if end, ok := e.Data.(chatlog.End); ok {
				closeRun()
				open, silent = false, end.Outcome == chatlog.NoReply
			}
			if showing >= WindowMin {
				v.before = e.Seq
				return nil
			}
			if silent {
				run = append(run, e)
				continue
			}
			v.window = append(v.window, e)
			showing++
		}
		next = page.Entries[0].Seq
	}
	closeRun()
	return nil
}

func (v *view) learn(e chatlog.Entry) {
	v.run.learn(e)
	switch d := e.Data.(type) {
	case chatlog.End:
		v.tokens[e.Seq] = spent(d.Usage)
		if d.Context != nil && e.Seq >= v.contextAt {
			v.context, v.contextAt = d.Context.Used, e.Seq
			v.sized(d)
		}
	case chatlog.Notice:
		v.compaction(e.Seq, d)
		if d.Event == chatlog.NoticeCommands && d.Commands != nil {
			v.applyCommands(d.Commands)
		}
	}
}

func (v *view) sized(d chatlog.End) {
	if d.Context.Size <= 0 {
		return
	}
	v.size, v.compactsAt = d.Context.Size, 0
	if v.harnesses.CompactThreshold != nil {
		v.compactsAt = v.harnesses.CompactThreshold(d.Harness, d.Model, d.Context.Size)
	}
}

func (v *view) compaction(seq int64, d chatlog.Notice) {
	switch {
	case d.Compacting():
		v.compacting = &compacting{seq: seq, since: d.At, cause: d.Compaction.Trigger}
		return
	case v.compacting != nil && v.compacting.seq == seq:
		v.compacting = nil
	}
	if d.Event != chatlog.NoticeCompacted || seq < v.compactedAt {
		return
	}
	v.compactedAt = seq
	if c := d.Compaction; c != nil && c.After > 0 && seq >= v.contextAt {
		v.context, v.contextAt = c.After, seq
	}
}

func (v *view) activeHarness() string {
	if v.desired.Harness != "" {
		return string(v.desired.Harness)
	}
	return string(v.applied.Harness)
}

func (v *view) syncCommandsHarness() {
	if active := v.activeHarness(); active != "" && v.commandsHarness != "" && active != v.commandsHarness {
		v.setCommands("", nil)
	}
}

func (v *view) applyCommands(c *chatlog.SlashCommands) {
	if active := v.activeHarness(); active != "" && c.Harness != "" && c.Harness != active {
		return
	}
	v.setCommands(c.Harness, c.Items)
}

func (v *view) setCommands(harness string, cmds []chatlog.SlashCommand) {
	v.commandsHarness = harness
	if len(cmds) == 0 {
		v.wireCommands = nil
		return
	}
	wire := make([]protocol.ChatSlashCommand, len(cmds))
	for i, cmd := range cmds {
		wire[i] = protocol.ChatSlashCommand{
			Name:        cmd.Name,
			Description: optional(cmd.Description),
			Hint:        optional(cmd.Hint),
		}
		if cmd.Kind != "" {
			wire[i].Kind = protocol.Ptr(cmd.Kind)
		}
	}
	v.wireCommands = wire
}

// unseen counts the newest entries of the window that belong to an open run that shows nothing yet.
func (v *view) unseen() int {
	if !v.run.speech.Waits() {
		return 0
	}
	start, _ := v.find(v.run.entry)
	return len(v.window) - start
}

func (v *view) find(seq int64) (int, bool) {
	return slices.BinarySearchFunc(v.window, seq, func(held chatlog.Entry, seq int64) int { return int(held.Seq - seq) })
}

func (v *view) apply(read chatlog.Read) {
	v.position = read.Position
	v.desired, v.applied, v.appliedAgentRuns, v.background = read.Desired, read.Applied, read.AppliedAgentRuns, read.Background
	v.syncCommandsHarness()
	for _, e := range read.Entries {
		if e.Seq <= v.newest {
			switch d := e.Data.(type) {
			case chatlog.End:
				v.tokens[e.Seq] = spent(d.Usage)
			case chatlog.Notice:
				v.compaction(e.Seq, d)
				if d.Event == chatlog.NoticeCommands && d.Commands != nil {
					v.applyCommands(d.Commands)
				}
			}
			if v.run.entry != 0 && e.Seq > v.run.entry {
				v.run.speech.Hear(e.Data)
			}
			if i, found := v.find(e.Seq); found {
				v.window[i] = e
			}
			continue
		}
		v.newest = e.Seq
		v.learn(e)
		v.window = append(v.window, e)
		if end, ok := e.Data.(chatlog.End); ok && end.Outcome == chatlog.NoReply {
			var cut bool
			if v.window, cut = chatlog.WithoutSilentRuns(v.window); cut {
				v.windowRun = runStart{}
			}
		}
	}
	if seen := len(v.window) - v.unseen(); seen > WindowMax {
		leave := seen - WindowMin
		v.before = v.window[leave-1].Seq
		for _, e := range v.window[:leave] {
			v.windowRun.learn(e)
		}
		v.window = slices.Delete(v.window, 0, leave)
	}
}

func (v *view) timeline(ctx context.Context, chat *chatlog.Chat) (Timeline, error) {
	inputs, err := chat.Stored(ctx)
	if err != nil {
		return Timeline{}, err
	}
	return Timeline{Conversation: v.conversation, Rows: Rows(v.window, Options{Live: true, run: v.windowRun, hides: hidden(v.run.speech), tail: chatlog.Texts{Value: v.applied.Shows}}), Before: v.before, State: v.state(inputs)}, nil
}

func (v *view) state(inputs []chatlog.Input) protocol.ChatState {
	state := protocol.ChatState{Status: protocol.ChatStatusIdle}
	switch {
	case v.compacting != nil:
		state.Status = protocol.ChatStatusCompacting
		state.Since = nonzero(v.compacting.since)
		state.Compaction = protocol.Ptr(protocol.ChatCompactionCause(v.compacting.cause))
	case v.run.entry != 0:
		state.Status = protocol.ChatStatusWorking
		state.Since = nonzero(v.run.at)
		state.Silent = truthy(v.run.speech.Unseen())
	}
	switch {
	case v.run.entry != 0:
		state.StopTarget = &protocol.ChatStopTarget{Conversation: v.conversation, Entry: int(v.run.entry)}
	case v.compacting != nil:
		state.StopTarget = &protocol.ChatStopTarget{Conversation: v.conversation, Entry: int(v.compacting.seq)}
	}
	var tokens int64
	for _, spent := range v.tokens {
		tokens += spent
	}
	state.Tokens = nonzero(tokens)
	if m := currentModel(v.desired, v.applied); m != nil {
		state.Model = m
	}
	state.Shows = v.shows()
	if v.harnesses.Permission != nil {
		state.Permission = v.harnesses.Permission(v.activeHarness(), v.desired.PermissionMode)
	}
	if v.contextAt >= v.compactedAt && v.context > 0 {
		state.Context = nonzero(v.context)
	}
	state.ContextWindow, state.CompactThreshold = nonzero(v.size), nonzero(v.compactsAt)
	for _, in := range inputs {
		if in.Compact != "" {
			continue
		}
		state.Inbox = append(state.Inbox, protocol.ChatQueuedInput{Input: optional(in.ID), Author: author(&in.Author), Text: cmp.Or(in.Shown, in.Text), Pictures: in.Pictures, From: in.From, Steer: v.run.entry != 0 && in.Turn == harness.Steer})
	}
	state.Commands = v.wireCommands
	for _, task := range v.background {
		state.Background = append(state.Background, protocol.ChatBackgroundTask{ID: task.ID, Kind: protocol.ChatBackgroundKind(task.Kind), Description: optional(task.Description), Since: nonzero(task.Started)})
	}
	return state
}

// shows is the value the chat's agent runs with, or will start with. A log that an older attn wrote holds neither: its
// agent ran as all.
func (v *view) shows() *protocol.ChatShows {
	shows := cmp.Or(v.desired.Shows, v.showsAtOpen)
	if shows != "" && v.appliedAgentRuns {
		shows = cmp.Or(v.applied.Shows, setting.BotChatShowsAll)
	}
	if shows == "" {
		return nil
	}
	return protocol.Ptr(protocol.ChatShows(shows))
}

func currentModel(d chatlog.Desired, a chatlog.Applied) *protocol.ChatModelSelection {
	switch {
	case d.Harness != "":
		model, effort := d.Model, d.Effort
		if a.Harness == d.Harness {
			if model == "" {
				model = a.Model
			}
			if effort == "" {
				effort = a.Effort
			}
		}
		return &protocol.ChatModelSelection{Harness: string(d.Harness), Model: optional(model), Effort: optional(effort)}
	case a.Harness != "":
		return &protocol.ChatModelSelection{Harness: string(a.Harness), Model: optional(a.Model), Effort: optional(a.Effort)}
	default:
		return nil
	}
}

func spent(u *chatlog.Usage) int64 {
	if u == nil {
		return 0
	}
	return u.Input + u.Output + u.CachedRead + u.CachedWrite
}

func startedAt(d chatlog.Data) int64 {
	switch d := d.(type) {
	case chatlog.User:
		return d.At
	case chatlog.Attn:
		return d.At
	case chatlog.Assistant:
		return d.At
	case chatlog.Reasoning:
		return d.At
	case chatlog.Call:
		return d.Started
	}
	return 0
}
